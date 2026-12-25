// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where view files ([`ddc_render::viewfile`]) are kept: one per content, in the app's own folder,
//! never in the project. Nothing depends on one: missing, damaged, old or unwritable means the
//! scene is composed as always. Trimmed least recently used first, like the import cache.
//! Beside each file a `.src` note names its project: when the project is gone, or has a newer
//! view file, the geometry goes too, and clearing the import cache clears these as well.
//!
//! The editor opens from it: a large view shows the boxes of its largest elements at once and
//! swaps in the parts when a worker has read them.

use super::cache::plan_eviction;
use crate::edit3d::pick::{Cat, Target};
use crate::edit3d::scene3d;
use crate::editor::{Editor, Sel};
use crate::jobs::{JobView, Progress, Watch};
use ddc_render::viewfile::{self, FileSource, ReadAt, ViewFile};
use ddc_render::Scene;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use web_time::{Duration, SystemTime};

/// Cache size cap, bytes.
pub const CAP: u64 = 2 << 30;
/// The note beside a view file.
const NOTE: &str = "src";
/// A half-written file this old was left by a run that died.
const STALE: Duration = Duration::from_secs(600);
/// Above this many triangles the boxes are shown first and the parts follow.
pub const PARTS_ABOVE: u64 = 3_000_000;

pub fn dir() -> Option<PathBuf> {
    if std::env::var_os("DDC_NO_IMPORT_CACHE").is_some() {
        return None;
    }
    Some(crate::project::app_dir()?.join("view_cache"))
}

/// This build of the program: two builds of one version may compose differently.
fn build_mark() -> String {
    let exe = std::env::current_exe().and_then(std::fs::metadata);
    let file = exe.map(|m| format!("{}:{:?}", m.len(), m.modified().ok())).unwrap_or_default();
    format!("{}:{file}", env!("CARGO_PKG_VERSION"))
}

/// Tables left out of the key: logs, import source, run results, pictures and memos of what the
/// model already holds. Every other table counts, so that a new one errs towards recomposing.
fn outside_the_scene(t: &str) -> bool {
    t.starts_with("sqlite_")
        || t.starts_with("src_")
        || t.starts_with("ai_")
        || t.ends_with("_qty")
        || matches!(
            t,
            "op" | "gid_gen" | "calc_run" | "calc_blob" | "join_cache" | "mass_cache" | "comp_thumb" | "attachment"
        )
}

/// Everything the composed scene follows: the content, the tables and settings its checksum
/// leaves out (mesh materials and joins among them), the view (active level, its elevation, one
/// level or all, plant detail) and the build.
pub fn key(ed: &Editor) -> Result<u64, String> {
    let err = |e: &dyn std::fmt::Display| e.to_string();
    let head = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        ed.model.content_hash().map_err(|e| err(&e))?,
        ed.level,
        ed.elevation.to_bits(),
        ed.scene_one_level,
        ed.big.plants_fine,
        ed.rooms3d_pref,
        build_mark(),
    );
    let mut h = viewfile::sum64(head.as_bytes());
    let db = ed.model.sql();
    let names: Vec<String> = db
        .prepare("SELECT name FROM main.sqlite_master WHERE type='table' ORDER BY name")
        .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| err(&e))?;
    for t in names.iter().filter(|t| !outside_the_scene(t)) {
        let mut st = db
            .prepare(&format!("SELECT * FROM main.\"{}\"", t.replace('"', "\"\"")))
            .map_err(|e| err(&e))?;
        let width = st.column_count();
        let mut rows = st.query([]).map_err(|e| err(&e))?;
        let mut row = vec![];
        while let Some(r) = rows.next().map_err(|e| err(&e))? {
            row.clear();
            row.extend_from_slice(&h.to_le_bytes());
            row.extend_from_slice(t.as_bytes());
            for i in 0..width {
                put_value(&mut row, r.get_ref(i).map_err(|e| err(&e))?);
            }
            h = viewfile::sum64(&row);
        }
    }
    Ok(h)
}

/// A value with its type and length, so that neighbours cannot trade bytes.
fn put_value(out: &mut Vec<u8>, v: rusqlite::types::ValueRef<'_>) {
    use rusqlite::types::ValueRef as V;
    match v {
        V::Null => out.push(0),
        V::Integer(i) => {
            out.push(1);
            out.extend_from_slice(&i.to_le_bytes());
        }
        V::Real(f) => {
            out.push(2);
            out.extend_from_slice(&f.to_le_bytes());
        }
        V::Text(b) | V::Blob(b) => {
            out.push(if matches!(v, V::Text(_)) { 3 } else { 4 });
            out.extend_from_slice(&(b.len() as u64).to_le_bytes());
            out.extend_from_slice(b);
        }
    }
}

pub fn path(dir: &Path, key: u64) -> PathBuf {
    dir.join(format!("{key:016x}-f{}.{}", viewfile::FORMAT, viewfile::EXT))
}

/// The cached scene for `key`; a file that is wrong is removed, one that cannot be read now stays.
pub fn load(dir: &Path, key: u64) -> Option<Scene> {
    let p = path(dir, key);
    load_from(FileSource::open(&p).ok()?, &p, key)
}

fn load_from(src: impl ReadAt, p: &Path, key: u64) -> Option<Scene> {
    read_from(src, p, key).map(|(s, _)| s)
}

/// The scene and the caller's bytes of the file at `p`.
fn read_from(src: impl ReadAt, p: &Path, key: u64) -> Option<(Scene, Vec<u8>)> {
    let read = ViewFile::open(src, Some(key)).and_then(|f| Ok((f.load_all()?, f.extra()?)));
    match read {
        Ok(s) => {
            touch(p);
            Some(s)
        }
        Err(viewfile::Error::Io(_)) => None,
        Err(_) => {
            remove(p);
            None
        }
    }
}

/// Marks the file as just used: the cap trims the least recently used first.
fn touch(p: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
        let _ = f.set_modified(ddc_model::wtime::to_std(SystemTime::now()));
    }
}

fn remove(view: &Path) -> u64 {
    let size = std::fs::metadata(view).map_or(0, |m| m.len());
    let _ = std::fs::remove_file(view.with_extension(NOTE));
    if std::fs::remove_file(view).is_ok() {
        size
    } else {
        0
    }
}

/// Writes the view file of `scene`, made from the project at `source`; `false` when the place
/// cannot be written or the file alone would not fit the cap.
pub fn store(dir: &Path, key: u64, scene: &Scene, source: &Path) -> bool {
    store_capped(dir, key, scene, source, CAP)
}

fn store_capped(dir: &Path, key: u64, scene: &Scene, source: &Path, cap: u64) -> bool {
    store_bytes(dir, key, &viewfile::encode(scene, key), source, cap)
}

fn store_bytes(dir: &Path, key: u64, bytes: &[u8], source: &Path, cap: u64) -> bool {
    let to = path(dir, key);
    let tmp = to.with_extension(format!("partial{}", ddc_model::process_id()));
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    if bytes.len() as u64 > cap {
        return false;
    }
    // older pictures of this project show what may since have been deleted
    for (view, source_of) in entries(dir) {
        if source_of.as_deref() == Some(source) {
            remove(&view);
        }
    }
    let done = std::fs::write(to.with_extension(NOTE), source.to_string_lossy().as_bytes()).is_ok()
        && std::fs::write(&tmp, bytes).is_ok()
        && std::fs::rename(&tmp, &to).is_ok();
    if done {
        trim(dir, cap);
    } else {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(to.with_extension(NOTE));
    }
    done
}

/// The view files of `dir` and the project each was made from.
fn entries(dir: &Path) -> Vec<(PathBuf, Option<PathBuf>)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == viewfile::EXT))
        .map(|p| {
            let source = std::fs::read_to_string(p.with_extension(NOTE)).ok().map(PathBuf::from);
            (p, source)
        })
        .collect()
}

fn is_partial(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.to_string_lossy().starts_with("partial"))
}

/// Removes what must not stay: half-written files of dead runs, and pictures of projects that are
/// gone or unknown.
pub fn sweep(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let age = e
            .metadata()
            .ok()
            .and_then(|m| ddc_model::wtime::modified(&m).ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        if is_partial(&p) && age.is_some_and(|a| a > STALE) {
            let _ = std::fs::remove_file(&p);
        }
    }
    for (view, source) in entries(dir) {
        // only a definite "not there": a drive that does not answer keeps its picture
        let kept = source.is_some_and(|s| !matches!(s.try_exists(), Ok(false)));
        if !kept {
            remove(&view);
        }
    }
}

pub fn trim(dir: &Path, cap: u64) {
    sweep(dir);
    let files: Vec<_> = entries(dir)
        .into_iter()
        .filter_map(|(p, _)| {
            let md = std::fs::metadata(&p).ok()?;
            Some((p, md.len(), ddc_model::wtime::modified(&md).ok()?))
        })
        .collect();
    for p in plan_eviction(&files, cap) {
        remove(&p);
    }
}

/// Removes every view file and half-written one; returns the bytes freed.
pub fn clear(dir: &Path) -> u64 {
    let mut freed: u64 = entries(dir).iter().map(|(p, _)| remove(p)).sum();
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if is_partial(&p) {
            freed += std::fs::metadata(&p).map_or(0, |m| m.len());
            let _ = std::fs::remove_file(&p);
        }
    }
    freed
}

const CATS: [Cat; 15] = [
    Cat::Wall,
    Cat::Opening,
    Cat::Curtain,
    Cat::Panel,
    Cat::Slab,
    Cat::Roof,
    Cat::Ceiling,
    Cat::Column,
    Cat::Beam,
    Cat::Stair,
    Cat::Railing,
    Cat::Comp,
    Cat::Room,
    Cat::Mep,
    Cat::Mesh,
];
/// A target: category, number of a provider's own category, element, part.
const TARGET: usize = 1 + 2 + 8 + 4;

/// What picking needs to know about the parts of a cached scene.
fn put_targets(v: &[Target]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * TARGET);
    for t in v {
        let (cat, ext) = match t.cat {
            Cat::Ext(n) => (CATS.len(), n),
            c => (CATS.iter().position(|x| *x == c).unwrap_or(CATS.len()), 0),
        };
        out.push(cat as u8);
        out.extend_from_slice(&ext.to_le_bytes());
        out.extend_from_slice(&t.id.to_le_bytes());
        out.extend_from_slice(&t.sub.to_le_bytes());
    }
    out
}

pub(super) fn read_targets(b: &[u8]) -> Option<Vec<Target>> {
    if b.len() % TARGET != 0 {
        return None;
    }
    b.chunks_exact(TARGET)
        .map(|c| {
            let ext = u16::from_le_bytes(c[1..3].try_into().ok()?);
            let cat = match usize::from(c[0]) {
                n if n == CATS.len() => Cat::Ext(ext),
                n => *CATS.get(n)?,
            };
            let id = i64::from_le_bytes(c[3..11].try_into().ok()?);
            let sub = u32::from_le_bytes(c[11..15].try_into().ok()?);
            Some(Target { cat, id, sub })
        })
        .collect()
}

const SEL: usize = 4 + 1 + 8 + 4;

/// Which element of the model each number of the editor's own meshes stands for: until the
/// editor has composed, hide, isolate and picking on a cached scene go by this.
fn scene_sels(ed: &Editor, scene: &Scene) -> Vec<(u32, Sel)> {
    let mut seen = std::collections::HashSet::new();
    let meshes = scene.meshes.iter().map(|m| m.element);
    let placed = scene.instanced.iter().flat_map(|g| g.inst.iter().map(|i| i.element));
    meshes
        .chain(placed)
        .filter(|e| seen.insert(*e))
        .filter_map(|e| Some((e, ed.sel_of_element(e)?)))
        .collect()
}

/// The targets, and behind them the editor's own elements.
fn put_extra(targets: &[Target], sels: &[(u32, Sel)]) -> Vec<u8> {
    let mut out = (targets.len() as u32).to_le_bytes().to_vec();
    out.extend(put_targets(targets));
    out.extend(put_looks(&crate::mat_tex::parts()));
    for &(e, s) in sels {
        let (tag, id, k) = match s {
            Sel::Wall(id) => (0u8, id, 0),
            Sel::Opening(id) => (1, id, 0),
            Sel::Curtain(id) => (2, id, 0),
            Sel::Panel(id, k) => (3, id, k),
            Sel::Slab(id) => (4, id, 0),
            Sel::Mep(id) => (5, id, 0),
            Sel::Comp(id) => (6, id, 0),
            // the rest is found by the model or by the targets
            _ => continue,
        };
        out.extend_from_slice(&e.to_le_bytes());
        out.push(tag);
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&k.to_le_bytes());
    }
    out
}

/// Looks of component parts: a cached opening composes nothing that would note them.
fn put_looks(looks: &[crate::mat_tex::LookTex]) -> Vec<u8> {
    let mut out = (looks.len() as u32).to_le_bytes().to_vec();
    for l in looks {
        out.push(l.texture.len() as u8);
        out.extend_from_slice(l.texture.as_bytes());
        out.extend_from_slice(&l.rgb);
        for v in [l.tile_m, l.roughness, l.metallic] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// The looks at the start of `b` and what follows them.
fn read_looks(b: &[u8]) -> Option<(Vec<crate::mat_tex::LookTex>, &[u8])> {
    let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?);
    let mut b = &b[4..];
    let mut out = Vec::new();
    for _ in 0..n {
        let len = usize::from(*b.first()?);
        let name = b.get(1..1 + len)?;
        let v = b.get(1 + len..1 + len + 15)?;
        let f = |i: usize| Some(f32::from_le_bytes(v.get(i..i + 4)?.try_into().ok()?));
        let texture = ddc_model::material_look::LOOKS.iter().find(|l| l.texture.as_bytes() == name)?.texture;
        out.push(crate::mat_tex::LookTex { texture, rgb: [v[0], v[1], v[2]], tile_m: f(3)?, roughness: f(7)?, metallic: f(11)? });
        b = &b[1 + len + 15..];
    }
    Some((out, b))
}

pub(super) fn read_extra(b: &[u8]) -> Option<(Vec<Target>, HashMap<u32, Sel>)> {
    let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let end = n.checked_mul(TARGET)?.checked_add(4)?;
    let targets = read_targets(b.get(4..end)?)?;
    let (looks, rest) = read_looks(&b[end..])?;
    if rest.len() % SEL != 0 {
        return None;
    }
    let sels = rest
        .chunks_exact(SEL)
        .map(|c| {
            let e = u32::from_le_bytes(c[..4].try_into().ok()?);
            let id = i64::from_le_bytes(c[5..13].try_into().ok()?);
            let k = u32::from_le_bytes(c[13..17].try_into().ok()?);
            let s = match c[4] {
                0 => Sel::Wall(id),
                1 => Sel::Opening(id),
                2 => Sel::Curtain(id),
                3 => Sel::Panel(id, k),
                4 => Sel::Slab(id),
                5 => Sel::Mep(id),
                6 => Sel::Comp(id),
                _ => return None,
            };
            Some((e, s))
        })
        .collect::<Option<_>>()?;
    crate::mat_tex::note_looks(&looks);
    Some((targets, sels))
}

/// Work beside the window on a cached opening: it says how far it is and can be stopped.
/// Dropping it stops it without waiting.
struct Task<T> {
    watch: Watch,
    handle: Option<std::thread::JoinHandle<Option<T>>>,
}

impl<T: Send + 'static> Task<T> {
    fn spawn(
        title: &'static str,
        stage: &'static str,
        work: impl FnOnce(&Progress) -> T + Send + 'static,
    ) -> Option<Self> {
        let ctl = Progress::new();
        ctl.phase(stage, 0.0, 1.0);
        let watch = Watch::new(title, ctl.clone());
        let run = move || {
            let out = work(&ctl);
            // the window draws the frame that takes the result
            ddc_render::perf::wake();
            out
        };
        // the window's deep stack is not a worker's default
        let handle = crate::jobs::spawn_guarded_sized("view-file", Some(64 << 20), run, |_| {}).ok()?;
        Some(Self { watch, handle: Some(handle) })
    }
}

impl<T> Task<T> {
    fn running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }
    fn view(&self, stages: &'static [&'static str]) -> Option<JobView> {
        self.running().then(|| self.watch.view(stages, None))
    }
    /// The result; waits for it.
    fn take(&mut self) -> Option<T> {
        self.handle.take().and_then(|h| h.join().ok().flatten())
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.watch.ctl.cancel();
    }
}

fn counted(c: &Progress, done: usize, total: usize) -> bool {
    c.set_total(total as u64);
    c.set(done as u64);
    !c.is_cancelled()
}

const WRITE_STAGES: &[&str] = &["job.stage.meshes"];
const READ_STAGES: &[&str] = &["job.stage.read"];
const MODEL_STAGES: &[&str] = &["job.stage.meshes"];

/// The write of a view file in the background; closing the window stops it, and the next
/// opening writes the file then.
#[derive(Default)]
pub struct Writing(Option<Task<bool>>);

impl Writing {
    fn start(dir: PathBuf, key: u64, scene: Scene, extra: Vec<u8>, source: PathBuf) -> Self {
        Writing(Task::spawn("job.title.meshes", WRITE_STAGES[0], move |c| {
            let bytes = viewfile::encode_watched(&scene, key, &extra, &mut |d, t| counted(c, d, t));
            bytes.is_some_and(|b| !c.is_cancelled() && store_bytes(&dir, key, &b, &source, CAP))
        }))
    }

    /// The picture of the write for the status bar, while it runs.
    pub fn view(&self) -> Option<JobView> {
        self.0.as_ref().and_then(|t| t.view(WRITE_STAGES))
    }

    pub fn cancel(&self) {
        if let Some(t) = &self.0 {
            t.watch.ctl.cancel();
        }
    }

    /// Waits for the write; whether the file is there.
    pub fn wait(&mut self) -> bool {
        self.0.take().and_then(|mut t| t.take()).unwrap_or(false)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        self.cancel();
        self.wait();
    }
}

/// What must not have changed between reading a scene and drawing it, without reading the file
/// again.
pub fn stamp(ed: &Editor) -> Stamp {
    let doc = ed.model.serial();
    (ed.revision, ed.level, ed.elevation.to_bits(), ed.scene_one_level, ed.big.plants_fine, ed.rooms3d_pref, doc)
}

/// Revision, level, elevation, one level or all, plant detail, rooms in 3D, project file.
pub type Stamp = (u64, i64, u64, bool, bool, bool, u64);

/// The parts of a cached view not yet in the scene.
pub struct Parts {
    file: Option<ViewFile<FileSource>>,
    path: PathBuf,
    reading: Option<Task<Option<Scene>>>,
}

/// All parts; a file that turns out damaged is removed.
fn read_parts(f: &ViewFile<FileSource>, path: &Path, go: &mut dyn FnMut(usize, usize) -> bool) -> Option<Scene> {
    match f.load_watched(go) {
        Ok(s) => s,
        Err(viewfile::Error::Io(_)) => None,
        Err(_) => {
            remove(path);
            None
        }
    }
}

/// A cached scene waiting for the 3D view; for a large one the boxes of its largest elements,
/// until the parts have been read.
pub struct Opening {
    stamp: Stamp,
    scene: Scene,
    targets: Vec<Target>,
    parts: Option<Parts>,
}

impl Opening {
    pub fn new(stamp: Stamp, scene: Scene, targets: Vec<Target>, parts: Option<Parts>) -> Self {
        Opening { stamp, scene, targets, parts }
    }

    /// The parts are still on their way.
    pub fn pending(&self) -> bool {
        self.parts.is_some()
    }

    pub fn view(&self) -> Option<JobView> {
        let read = self.parts.as_ref().and_then(|p| p.reading.as_ref())?;
        read.view(READ_STAGES).map(|v| JobView { cancellable: false, ..v })
    }
}

/// What the 3D view does with a cached opening on this frame.
pub enum Frame {
    /// There is none: compose as always.
    Compose,
    /// The cached one could not be read: compose now.
    Rebuild,
    /// The boxes on screen stay.
    Wait,
    /// Draw this; `parts` when the same opening is already on screen: the camera stays.
    Show { scene: Scene, targets: Vec<Target>, parts: bool },
}

/// One frame of a cached opening. `full`: the view is rebuilding anyway; `worker`: the window
/// reads the parts beside itself, everything else reads them here.
pub fn frame(slot: &mut Option<Opening>, now: &Stamp, full: bool, worker: bool) -> Frame {
    let Some(mut o) = slot.take() else { return Frame::Compose };
    if o.stamp != *now {
        return Frame::Compose;
    }
    let Some(mut p) = o.parts.take() else {
        return Frame::Show { scene: o.scene, targets: o.targets, parts: false };
    };
    if let Some(file) = p.file.take() {
        if !worker {
            return match read_parts(&file, &p.path, &mut |_, _| true) {
                Some(scene) => Frame::Show { scene, targets: o.targets, parts: false },
                None => Frame::Rebuild,
            };
        }
        let path = p.path.clone();
        p.reading = Task::spawn("job.title.open", READ_STAGES[0], move |c| {
            read_parts(&file, &path, &mut |d, t| counted(c, d, t))
        });
        let boxes = Frame::Show { scene: o.scene.clone(), targets: o.targets.clone(), parts: false };
        o.parts = Some(p);
        *slot = Some(o);
        return boxes;
    }
    match p.reading.as_mut() {
        Some(t) if t.running() => {
            let out = if full {
                Frame::Show { scene: o.scene.clone(), targets: o.targets.clone(), parts: true }
            } else {
                Frame::Wait
            };
            o.parts = Some(p);
            *slot = Some(o);
            out
        }
        t => match t.and_then(Task::take).flatten() {
            Some(scene) => Frame::Show { scene, targets: o.targets, parts: true },
            None => Frame::Rebuild,
        },
    }
}

/// What a compose depends on besides the model.
struct Snap {
    level: i64,
    height: f64,
    elevation: f64,
    one_level: bool,
    detail: ddc_geom::detail::rules::DetailRules,
    cuts: Arc<crate::wall_cuts::WallCuts>,
    rooms: bool,
    lang: Option<ddc_ui::Lang>,
    plants_fine: bool,
    tex: crate::mat_tex::Layers,
    #[cfg(test)]
    delay: std::time::Duration,
}

/// A scene composed on a copy of the model, with the caches that compose filled.
struct Built {
    big: crate::mep3d::Big,
    cache: scene3d::Cache,
    scene: Scene,
    targets: Vec<Target>,
    looks: Vec<crate::mat_tex::LookTex>,
}

fn build(copy: ddc_model::WorkerCopy, s: Snap, c: &Progress) -> Option<Built> {
    crate::mat_tex::fix_layers(s.tex);
    let mut ed = Editor::new_in_memory().ok()?;
    ed.model = copy.open().ok()?;
    (ed.level, ed.height, ed.underlay_on) = (s.level, s.height, false);
    ed.reload().ok()?;
    (ed.elevation, ed.scene_one_level, ed.detail, ed.wall_cuts) = (s.elevation, s.one_level, s.detail, s.cuts);
    (ed.rooms3d_pref, ed.big.lang, ed.big.plants_fine) = (s.rooms, s.lang, s.plants_fine);
    #[cfg(test)]
    {
        ed.compose_delay = s.delay;
    }
    let mut cache = scene3d::Cache::default();
    // as the window composes: repeated meshes as instances, which the adopted cache carries
    cache.inst.enable();
    let (scene, targets) = ddc_geom::cancel::scope(&c.token(), || {
        let mut out = scene3d::compose_with(&mut ed, &mut cache);
        // those of a large model come from a reader of their own
        while cache.inst.loading() && !c.is_cancelled() {
            if cache.inst.poll() {
                out = scene3d::compose_with(&mut ed, &mut cache);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        out
    });
    // a stopped kernel loop gives half a scene
    (!c.is_cancelled()).then(|| {
        let looks = crate::mat_tex::parts();
        Built { big: std::mem::take(&mut ed.big), cache, scene, targets, looks }
    })
}

struct Building {
    /// Model change the copy was taken at.
    head: u64,
    task: Task<Option<Built>>,
}

/// Up to here a compose from nothing is short enough for the window: an edit does it at once
/// instead of waiting for the worker.
const IN_PLACE: usize = 500_000;

/// The compose caches of a cached opening, filled on a worker: until they are there the cached
/// picture stays, and then only what an edit touched is built again.
pub struct Warm {
    stamp: Stamp,
    /// Model change the cached picture shows.
    head: u64,
    scene: Scene,
    targets: Vec<Target>,
    building: Option<Building>,
    /// Model change the last stopped build was answered for.
    tried: u64,
    /// Stopped and nothing is waiting: the next edit starts a build again.
    pub(crate) halted: bool,
    /// Stopped with an edit the picture does not show: said on it until a build is done.
    behind: bool,
    /// Triangles below which an edit composes on the window.
    pub(crate) in_place: usize,
}

impl Warm {
    pub fn new(stamp: Stamp, head: u64, scene: Scene, targets: Vec<Target>) -> Self {
        Warm { stamp, head, scene, targets, building: None, tried: head, halted: false, behind: false, in_place: IN_PLACE }
    }

    /// Only the caches and the composed scene are wanted, another picture stays on screen:
    /// an edit never composes on the window.
    pub fn base(stamp: Stamp, head: u64) -> Self {
        Warm { in_place: 0, ..Warm::new(stamp, head, Scene::default(), Vec::new()) }
    }

    /// The worker is still to be started.
    pub fn asked(&self) -> bool {
        self.building.is_none() && !self.halted
    }

    /// A build ended without a result. An edit it left waiting gets one new build; with none,
    /// or stopped again, the picture stays until the next edit. The window never composes it.
    fn stopped(&mut self, head: u64) {
        (self.halted, self.tried) = (head == self.tried, head);
        self.behind |= self.halted && head != self.head;
    }

    /// The picture no longer matches the model; `true` when a build can be asked for.
    pub fn stale(&self) -> Option<bool> {
        self.behind.then_some(self.halted)
    }

    pub fn rebuild(&mut self) {
        self.halted = false;
    }

    pub fn view(&self) -> Option<JobView> {
        self.building.as_ref().and_then(|b| b.task.view(MODEL_STAGES))
    }

    /// The build under way composes another state of the model than the picture shows.
    pub(crate) fn other_state(&self) -> bool {
        self.building.as_ref().is_some_and(|b| b.head != self.head)
    }

    pub fn cancel(&self) {
        if let Some(b) = &self.building {
            b.task.watch.ctl.cancel();
        }
    }
}

/// What the 3D view does while the caches are filled.
pub enum Warmed {
    /// Nothing to wait for: compose as always.
    Idle,
    /// The picture on screen stays.
    Wait,
    /// The cached scene once more: what it shows of itself changed.
    Again { scene: Scene, targets: Vec<Target> },
    /// The worker's scene, which is the model as it is.
    Show { scene: Scene, targets: Vec<Target> },
    /// The caches are in and the model moved meanwhile: compose what changed. The worker's
    /// scene is the model as it was before.
    Compose { scene: Scene, targets: Vec<Target> },
}

/// One frame of the warm build. `refilter`: hiding, phases or view graphics changed.
pub fn warm(slot: &mut Option<Warm>, ed: &mut Editor, cache: &mut scene3d::Cache, refilter: bool) -> Warmed {
    let now = stamp(ed);
    let Some(mut w) = slot.take() else { return Warmed::Idle };
    // another model, the same file included: nothing of this one is wanted
    if w.stamp.6 != now.6 {
        return Warmed::Idle;
    }
    if ed.model.change_head() != w.head && w.scene.triangle_count() < w.in_place {
        return Warmed::Idle;
    }
    // another view of the model: the build starts again
    if (w.stamp.1, w.stamp.2, w.stamp.3, w.stamp.4, w.stamp.5)
        != (now.1, now.2, now.3, now.4, now.5) {
        (w.stamp, w.building, w.halted) = (now, None, false);
    }
    if w.halted && ed.model.change_head() != w.tried {
        (w.halted, w.tried) = (false, ed.model.change_head());
    }
    let still = |w: &Warm| match refilter {
        true => Warmed::Again { scene: w.scene.clone(), targets: w.targets.clone() },
        false => Warmed::Wait,
    };
    let Some(mut b) = w.building.take() else {
        // a draft in a transaction is not the model yet
        if !w.halted && ed.model.sql().is_autocommit() {
            let head = ed.model.change_head();
            let Ok(copy) = ed.model.worker_copy() else {
                w.stopped(head);
                let out = still(&w);
                *slot = Some(w);
                return out;
            };
            let s = Snap {
                level: ed.level,
                height: ed.height,
                elevation: ed.elevation,
                one_level: ed.scene_one_level,
                detail: ed.detail,
                cuts: ed.wall_cuts.clone(),
                rooms: ed.rooms3d_pref,
                lang: ed.big.lang,
                plants_fine: ed.big.plants_fine,
                tex: (*crate::mat_tex::layers(ed)).clone(),
                #[cfg(test)]
                delay: ed.compose_delay,
            };
            match Task::spawn("job.title.view", MODEL_STAGES[0], move |c| build(copy, s, c)) {
                Some(task) => w.building = Some(Building { head, task }),
                None => w.stopped(head),
            }
        }
        let out = still(&w);
        *slot = Some(w);
        return out;
    };
    if b.task.running() {
        w.building = Some(b);
        let out = still(&w);
        *slot = Some(w);
        return out;
    }
    // stopped by the person or failed
    let Some(mut built) = b.task.take().flatten() else {
        w.stopped(ed.model.change_head());
        let out = still(&w);
        *slot = Some(w);
        return out;
    };
    built.big.rebase(b.head);
    crate::mat_tex::note_looks(&built.looks);
    built.big.lang = ed.big.lang;
    built.big.edit = ed.big.edit.take();
    ed.big = built.big;
    cache.adopt(built.cache, b.head);
    if ed.model.change_head() == b.head {
        Warmed::Show { scene: built.scene, targets: built.targets }
    } else {
        Warmed::Compose { scene: built.scene, targets: built.targets }
    }
}

/// The first picture of an opening.
pub struct First {
    pub scene: Scene,
    pub targets: Vec<Target>,
    /// Read from the view file: nothing was composed.
    pub cached: bool,
    /// `scene` is only the boxes; these bring the rest.
    pub parts: Option<Parts>,
    pub writing: Writing,
    /// A cached scene too large to hold whole: `scene` is its overview.
    pub paged: Option<Box<super::paged::Paged>>,
}

/// The first 3D scene of the open project: from the view file when nothing it follows changed,
/// otherwise composed as always and written in the background for the next opening. A project
/// without a file of its own leaves nothing behind.
pub fn first_scene(ed: &mut Editor, c: &mut scene3d::Cache) -> First {
    let dir = if cfg!(target_arch = "wasm32") { None } else { dir() };
    first_scene_in(dir, PARTS_ABOVE, ed, c)
}

type Cached = (Scene, Vec<Target>, HashMap<u32, Sel>, Option<Parts>);

/// The cached first picture at `p`: the whole scene, or the boxes and what brings the rest.
fn cached(p: &Path, key: u64, parts_above: u64) -> Option<Cached> {
    let large = FileSource::open(p)
        .ok()
        .and_then(|f| ViewFile::open(f, Some(key)).ok())
        .filter(|f| f.triangles() > parts_above);
    if let Some(file) = large {
        let extra = file.extra().ok().and_then(|x| read_extra(&x));
        if let (Some((targets, sels)), Ok(boxes)) = (extra, file.overview()) {
            touch(p);
            let parts = Parts { file: Some(file), path: p.to_path_buf(), reading: None };
            return Some((boxes, targets, sels, Some(parts)));
        }
    }
    // small, or something is wrong with it: read whole, which also drops a bad file
    let (scene, extra) = read_from(FileSource::open(p).ok()?, p, key)?;
    let (targets, sels) = read_extra(&extra)?;
    Some((scene, targets, sels, None))
}

fn first_scene_in(dir: Option<PathBuf>, parts_above: u64, ed: &mut Editor, c: &mut scene3d::Cache) -> First {
    let source = ed.project.path().map(Path::to_path_buf);
    let place = dir.zip(source).and_then(|(dir, source)| {
        sweep(&dir);
        Some((key(ed).ok()?, dir, source))
    });
    if let Some((key, dir, _)) = &place {
        let p = path(dir, *key);
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > super::paged::PAGE_ABOVE) {
            if let Some((paged, scene, sels)) = super::paged::Paged::open(&p, *key, stamp(ed), ed.model.change_head()) {
                ed.big.cached = sels;
                scene3d::connect();
                crate::mat_tex::layers(ed);
                let targets = paged.targets.clone();
                let (writing, paged) = (Writing::default(), Some(Box::new(paged)));
                return First { scene, targets, cached: true, parts: None, writing, paged };
            }
        }
        if let Some((scene, targets, sels, parts)) = cached(&path(dir, *key), *key, parts_above) {
            ed.big.cached = sels;
            // the editor is left as after composing: every element body provider is connected
            scene3d::connect();
            // nothing was composed, so the textures and set colours are still unpublished
            crate::mat_tex::layers(ed);
            return First { scene, targets, cached: true, parts, writing: Writing::default(), paged: None };
        }
    }
    let (scene, targets) = scene3d::compose_with(ed, c);
    // storeys still on their way are not in the scene yet: such a picture is not kept
    let whole = !ed.big.storeys.busy() && !ed.big.storeys.unfinished();
    let writing = match place {
        Some((key, dir, source)) if whole => {
            let extra = put_extra(&targets, &scene_sels(ed, &scene));
            Writing::start(dir, key, scene.clone(), extra, source)
        }
        _ => Writing::default(),
    };
    First { scene, targets, cached: false, parts: None, writing, paged: None }
}

/// The 3D scene of the open project at `source`: from the cache, otherwise composed and cached.
pub fn scene(ed: &mut Editor, source: &Path) -> Result<Scene, String> {
    let compose = |ed: &mut Editor| crate::edit3d::scene3d::compose(ed).0;
    let Some(dir) = dir() else { return Ok(compose(ed)) };
    sweep(&dir);
    let key = key(ed)?;
    if let Some(s) = load(&dir, key) {
        crate::mat_tex::layers(ed);
        return Ok(s);
    }
    let s = compose(ed);
    store(&dir, key, &s, source);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::SceneMesh;
    use web_time::Instant;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-viewcache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn one() -> Scene {
        Scene::new(vec![SceneMesh {
            element: 3,
            tag: 0,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        }])
    }

    /// A project file that exists, for the note beside a view file.
    fn project(d: &Path, name: &str) -> PathBuf {
        let p = d.join(name);
        std::fs::write(&p, b"p").unwrap();
        p
    }

    #[test]
    fn viewcache_a_damaged_file_is_dropped_and_written_again() {
        let d = tmp("damaged");
        let p = project(&d, "a.ddc");
        assert!(load(&d, 5).is_none());
        assert!(store(&d, 5, &one(), &p));
        assert_eq!(load(&d, 5).unwrap().meshes[0].element, 3);
        assert!(load(&d, 6).is_none());
        std::fs::write(path(&d, 5), b"not a view file").unwrap();
        assert!(load(&d, 5).is_none());
        assert!(!path(&d, 5).exists());
        assert!(store(&d, 5, &one(), &p));
        assert!(load(&d, 5).is_some());
    }

    #[test]
    fn viewcache_a_read_error_keeps_the_file() {
        struct Broken;
        impl ReadAt for Broken {
            fn size(&self) -> std::io::Result<u64> {
                Err(std::io::ErrorKind::Interrupted.into())
            }
            fn read_at(&self, _: u64, _: usize) -> std::io::Result<Vec<u8>> {
                Err(std::io::ErrorKind::Interrupted.into())
            }
        }
        let d = tmp("broken");
        assert!(store(&d, 5, &one(), &project(&d, "a.ddc")));
        assert!(load_from(Broken, &path(&d, 5), 5).is_none());
        assert!(path(&d, 5).exists());
    }

    #[test]
    fn viewcache_no_geometry_outlives_its_project() {
        let d = tmp("privacy");
        let (a, b) = (project(&d, "a.ddc"), project(&d, "b.ddc"));
        assert!(store(&d, 1, &one(), &a) && store(&d, 2, &one(), &b));
        assert!(store(&d, 3, &one(), &a), "a newer picture of a");
        assert!(!path(&d, 1).exists() && path(&d, 2).exists() && path(&d, 3).exists());
        std::fs::remove_file(&a).unwrap();
        let dead = path(&d, 9).with_extension("partial1");
        let live = path(&d, 8).with_extension("partial2");
        std::fs::write(&dead, b"x").unwrap();
        std::fs::write(&live, b"x").unwrap();
        let old = SystemTime::now() - STALE * 2;
        let f = std::fs::OpenOptions::new().write(true).open(&dead).unwrap();
        f.set_modified(ddc_model::wtime::to_std(old)).unwrap();
        drop(f);
        sweep(&d);
        assert!(!path(&d, 3).exists() && !path(&d, 3).with_extension(NOTE).exists());
        assert!(path(&d, 2).exists() && !dead.exists() && live.exists());
        assert!(clear(&d) > 0);
        assert!(!path(&d, 2).exists() && !live.exists() && b.exists());
    }

    #[test]
    fn viewcache_clearing_the_import_cache_clears_the_view_files() {
        let root = tmp("clear");
        let views = root.join("view_cache");
        assert!(store(&views, 1, &one(), &project(&root, "a.ddc")));
        crate::open::cache::clear(&root.join("import_cache"));
        assert!(!path(&views, 1).exists());
    }

    #[test]
    fn viewcache_an_unwritable_place_and_the_cap() {
        let d = tmp("place");
        let file = project(&d, "taken");
        assert!(!store(&file, 1, &one(), &file));
        assert!(!store_capped(&d, 4, &one(), &file, 10), "larger than the cap: not written");
        assert!(!path(&d, 4).exists());
        assert!(store(&d, 1, &one(), &file) && store(&d, 2, &one(), &project(&d, "other")));
        trim(&d, 0);
        assert!(!path(&d, 1).exists() && !path(&d, 2).exists());
        assert!(file.exists(), "only view files are trimmed");
    }

    #[test]
    fn viewcache_the_second_opening_shows_what_the_first_did() {
        let d = tmp("open");
        let file = d.join("house.ddc");
        let mut ed = Editor::new_in_memory().unwrap();
        crate::shot_scenes::build(&mut ed, "all3d").unwrap();
        ed.model.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        let open = || {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            ed
        };
        let views = d.join("view_cache");
        let mut a = open();
        let mut first = first_scene_in(Some(views.clone()), PARTS_ABOVE, &mut a, &mut Default::default());
        assert!(!first.cached);
        assert!(first.writing.wait(), "not written");
        drop(a);
        let mut b = open();
        let second = first_scene_in(Some(views.clone()), PARTS_ABOVE, &mut b, &mut Default::default());
        assert!(second.cached, "the same project must be found again");
        assert_eq!(ids(&first.scene), ids(&second.scene));
        assert_eq!(first.scene.triangle_count(), second.scene.triangle_count());
        assert_eq!(first.targets, second.targets);
        // nothing was composed, yet the textures and set colours reach the renderer; the thread
        // is new so that the first opening's publication cannot stand in
        drop(b); // the project file is locked while open
        let published = std::thread::scope(|s| {
            let again = s.spawn(|| {
                let mut c = open();
                assert!(first_scene_in(Some(views.clone()), PARTS_ABOVE, &mut c, &mut Default::default()).cached);
                crate::mat_tex::published_layers()
            });
            again.join().unwrap()
        });
        assert!(published > 0, "no layers were published");
        let mut b = open();
        // a change composes again
        b.elevation += 3.0;
        assert!(!first_scene_in(Some(views), PARTS_ABOVE, &mut b, &mut Default::default()).cached);
    }

    #[test]
    fn viewcache_a_large_view_shows_boxes_and_then_every_part() {
        let d = tmp("parts");
        let file = d.join("house.ddc");
        let mut ed = Editor::new_in_memory().unwrap();
        crate::shot_scenes::build(&mut ed, "all3d").unwrap();
        ed.model.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        let open = || {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            ed
        };
        let views = d.join("view_cache");
        let mut a = open();
        let mut first = first_scene_in(Some(views.clone()), 0, &mut a, &mut Default::default());
        assert!(first.writing.wait(), "not written");
        drop(a);
        let waiting = || {
            let mut b = open();
            let s = first_scene_in(Some(views.clone()), 0, &mut b, &mut Default::default());
            assert!(s.cached && s.parts.is_some(), "boxes first");
            assert!(ids(&s.scene).iter().all(|e| ids(&first.scene).contains(e)));
            let now = stamp(&b);
            (Some(Opening::new(now, s.scene, s.targets, s.parts)), now)
        };
        // without a worker the whole scene is there on the first frame
        let (mut slot, now) = waiting();
        let Frame::Show { scene, targets, parts: false } = frame(&mut slot, &now, true, false) else {
            panic!("no scene")
        };
        assert_eq!(ids(&scene), ids(&first.scene));
        assert_eq!(scene.triangle_count(), first.scene.triangle_count());
        assert_eq!(targets, first.targets);
        assert!(slot.is_none());
        // with one the boxes come first and the parts replace them
        let (mut slot, now) = waiting();
        assert!(matches!(frame(&mut slot, &now, true, true), Frame::Show { parts: false, .. }));
        let got = loop {
            match frame(&mut slot, &now, false, true) {
                Frame::Wait => std::thread::yield_now(),
                Frame::Show { scene, parts: true, .. } => break scene,
                _ => panic!("the parts did not come"),
            }
        };
        assert_eq!(ids(&got), ids(&first.scene));
        assert_eq!(got.triangle_count(), first.scene.triangle_count());
        assert!(slot.is_none());
        // an edit meanwhile composes anew
        let (mut slot, mut now) = waiting();
        assert!(matches!(frame(&mut slot, &now, true, true), Frame::Show { .. }));
        now.0 += 1;
        assert!(matches!(frame(&mut slot, &now, true, true), Frame::Compose));
        assert!(slot.is_none());
    }

    #[test]
    fn viewcache_a_cut_or_half_written_file_is_never_read() {
        let d = tmp("cut");
        let p = project(&d, "a.ddc");
        assert!(store(&d, 5, &one(), &p));
        let whole = std::fs::read(path(&d, 5)).unwrap();
        for len in [0, 7, 63, 64, whole.len() / 2, whole.len() - 1] {
            std::fs::write(path(&d, 5), &whole[..len]).unwrap();
            assert!(load(&d, 5).is_none(), "{len}");
        }
        // what a write that died leaves has another name
        std::fs::write(path(&d, 6).with_extension("partial7"), &whole).unwrap();
        assert!(load(&d, 6).is_none());
    }

    #[test]
    fn viewcache_the_first_edit_after_a_cached_opening_rebuilds_what_any_edit_does() {
        use crate::elem::big_model::{storey, types};
        use crate::shell::EditorApp;
        let d = tmp("warm");
        let file = d.join("rooms.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let walls: Vec<Vec<i64>> = (0..3)
            .map(|k| {
                let lv = m.add_level(&format!("L{k}"), f64::from(k) * 3.5).unwrap();
                storey(&mut m, lv, ty, 3, 2)
            })
            .collect();
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let app = || {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            let mut a = EditorApp::new(ed, None, "t".into());
            a.view3d = true;
            a
        };
        let frame = |a: &mut EditorApp| a.prepare_3d(None, &crate::ui_kit::light());
        let edit = |a: &mut EditorApp| {
            assert!(crate::shell::panels::edit_walls(&mut a.ed, &walls[0][..1], None, Some(4.0)));
        };
        let built = |a: &EditorApp| {
            let mut v = a.view.e3.cache.rebuilt.clone();
            v.sort_unstable();
            v
        };
        let shape = |a: &EditorApp| -> Vec<String> {
            let one = |m: &std::sync::Arc<SceneMesh>| {
                let el = a.ed.sel_of_element(m.element).map_or(format!("{}", m.element), |s| format!("{s:?}"));
                format!("{el} {} {:?} {:?}", m.tag, m.positions, m.triangles)
            };
            a.scene.meshes.iter().map(one).collect()
        };
        // composed from the start: what an edit rebuilds as a rule
        let mut a = app();
        assert!(a.opening.is_none(), "nothing cached yet");
        let everything = a.view.e3.cache.rebuilt.len();
        assert!(a.view_write.wait(), "not written");
        frame(&mut a);
        edit(&mut a);
        frame(&mut a);
        let (want_built, want) = (built(&a), shape(&a));
        assert!(want_built.len() < everything, "{want_built:?}");
        drop(a);
        // opened from the cache, with a build that takes long and an edit while it runs
        const BUDGET: Duration = Duration::from_millis(1000);
        let opened = |edit_meanwhile: bool| {
            let mut b = app();
            assert!(b.opening.is_some(), "not from the cache");
            b.ed.bg = true;
            b.ed.compose_delay = 2 * BUDGET;
            frame(&mut b);
            assert!(b.warm.is_some() && b.view.e3.cache.rebuilt.is_empty(), "composed before the picture");
                // as a model too large to compose on the window
            b.warm.as_mut().expect("no warm build").in_place = 0;
            let (mut waited, start) = (0, Instant::now());
            loop {
                let t = Instant::now();
                frame(&mut b);
                assert!(t.elapsed() < BUDGET, "a step of the window took {:?}", t.elapsed());
                if b.warm.is_none() {
                    break;
                }
                assert!(b.view.e3.cache.rebuilt.is_empty(), "composed on the window");
                if waited == 0 && edit_meanwhile {
                    edit(&mut b);
                }
                waited += 1;
                assert!(start.elapsed() < Duration::from_secs(120), "the build never came");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(waited > 0);
            b
        };
        // without an edit meanwhile: the next one is an ordinary edit
        let mut b = opened(false);
        edit(&mut b);
        frame(&mut b);
        assert_eq!(built(&b), want_built, "the first edit rebuilt more than an edit does");
        assert!(shape(&b) == want, "not the scene of a full build");
        drop(b);
        // an edit during the build is in the result, and only what it touched was built again
        let b = opened(true);
        assert_eq!(built(&b), want_built, "the edit rebuilt more than an edit does");
        assert!(shape(&b) == want, "the edit is lost");
        // and that is the scene of a build from nothing: the edit first, then the window
        let sorted = |mut v: Vec<String>| {
            v.sort_unstable();
            v
        };
        let got = sorted(shape(&b));
        drop(b);
        let mut ed = Editor::new_in_memory().unwrap();
        ed.open_project(&file).unwrap();
        assert!(crate::shell::panels::edit_walls(&mut ed, &walls[0][..1], None, Some(4.0)));
        let mut c = EditorApp::new(ed, None, "t".into());
        c.view3d = true;
        assert!(c.opening.is_none(), "an edited model is composed");
        frame(&mut c);
        assert!(got == sorted(shape(&c)), "not the scene of a full rebuild");
    }

    #[test]
    fn viewcache_while_the_caches_build_hide_edit_and_another_model_show_at_once() {
        use crate::elem::big_model::{storey, types};
        use crate::shell::EditorApp;
        let d = tmp("warm-now");
        let file = d.join("rooms.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        let walls = storey(&mut m, lv, ty, 3, 2);
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let app = || {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            let mut a = EditorApp::new(ed, None, "t".into());
            a.view3d = true;
            a
        };
        let frame = |a: &mut EditorApp| a.prepare_3d(None, &crate::ui_kit::light());
        let shown = |a: &EditorApp, id: i64| {
            a.scene.meshes.iter().filter(|m| a.ed.sel_of_element(m.element) == Some(Sel::Wall(id))).count()
        };
        let mut a = app();
        assert!(a.view_write.wait(), "not written");
        drop(a);
        // the cached picture, the worker still busy
        let waiting = || {
            let mut b = app();
            assert!(b.opening.is_some(), "not from the cache");
            b.ed.bg = true;
            b.ed.compose_delay = Duration::from_secs(2);
            frame(&mut b);
            frame(&mut b);
            assert!(b.warm.is_some() && b.view.e3.cache.rebuilt.is_empty());
            b
        };
        let mut b = waiting();
        assert!(shown(&b, walls[0]) > 0, "a cached wall is not known");
        b.plan.b.vis.hide(&[Sel::Wall(walls[0])]);
        frame(&mut b);
        assert_eq!(shown(&b, walls[0]), 0, "the hide waits for the build");
        assert!(shown(&b, walls[1]) > 0);
        assert!(b.warm.is_some() && b.view.e3.cache.rebuilt.is_empty(), "composed for a hide");
        // the same file opened again is another model
        b.ed.open_project_read_only(&file).unwrap();
        frame(&mut b);
        assert!(b.warm.is_none() && !b.view.e3.cache.rebuilt.is_empty(), "caches of the old model");
        drop(b);
        // a small model composes an edit at once
        let mut c = waiting();
        assert!(crate::shell::panels::edit_walls(&mut c.ed, &walls[..1], None, Some(4.0)));
        frame(&mut c);
        assert!(c.warm.is_none() && !c.view.e3.cache.rebuilt.is_empty(), "the edit waits for the build");
    }

    #[test]
    fn viewcache_a_paged_opening_shows_the_edit_after_a_cancelled_build() {
        use crate::elem::big_model::{storey, types};
        use crate::shell::EditorApp;
        let d = tmp("paged-cancel");
        let file = d.join("rooms.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        let walls = storey(&mut m, lv, ty, 3, 2);
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let mut ed = Editor::new_in_memory().unwrap();
        ed.open_project(&file).unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.view3d = true;
        let frame = |a: &mut EditorApp| a.prepare_3d(None, &crate::ui_kit::light());
        let top = |a: &EditorApp| {
            let of = |m: &&std::sync::Arc<SceneMesh>| a.ed.sel_of_element(m.element) == Some(Sel::Wall(walls[0]));
            a.scene.meshes.iter().filter(of).flat_map(|m| m.positions.iter().map(|p| p[2])).fold(f32::MIN, f32::max)
        };
        frame(&mut a);
        let before = top(&a);
        assert!(before > 0.0 && before < 3.9, "{before}");
        // the same picture as a view file, opened in pages
        let (scene, targets) = scene3d::compose_with(&mut a.ed, &mut Default::default());
        let extra = put_extra(&targets, &scene_sels(&a.ed, &scene));
        let view = d.join("paged.view");
        std::fs::write(&view, ddc_render::viewfile::encode_extra(&scene, 7, &extra)).unwrap();
        a.ed.bg = true;
        a.ed.compose_delay = Duration::from_millis(500);
        let head = a.ed.model.change_head();
        let (paged, _, sels) =
            crate::open::paged::Paged::open(&view, 7, stamp(&a.ed), head).expect("paged");
        a.ed.big.cached = sels;
        a.paged = Some(Box::new(paged));
        frame(&mut a);
        let running = |a: &EditorApp| {
            a.paged.as_ref().and_then(|p| p.warm.as_ref()).is_some_and(|w| w.view().is_some())
        };
        assert!(running(&a), "no build behind the pages");
        assert!(crate::shell::panels::edit_walls(&mut a.ed, &walls[..1], None, Some(4.0)));
        a.paged.as_ref().and_then(|p| p.warm.as_ref()).expect("build").cancel();
        let start = Instant::now();
        while a.paged.as_ref().is_some_and(|p| p.warm.is_some()) {
            assert!(start.elapsed() < Duration::from_secs(120), "the build never came");
            std::thread::sleep(Duration::from_millis(10));
            frame(&mut a);
        }
        frame(&mut a);
        assert!((top(&a) - before) > 0.5, "the wall is drawn at its old place: {} {before}", top(&a));
    }

    #[test]
    fn viewcache_a_stopped_build_never_composes_a_waiting_edit_on_the_window() {
        use crate::elem::big_model::{storey, types};
        use crate::shell::EditorApp;
        const BUDGET: Duration = Duration::from_millis(1000);
        let d = tmp("warm-stop");
        let file = d.join("rooms.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        let walls = storey(&mut m, lv, ty, 3, 2);
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let app = || {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            let mut a = EditorApp::new(ed, None, "t".into());
            a.view3d = true;
            a
        };
        let mut a = app();
        assert!(a.view_write.wait(), "not written");
        drop(a);
        let wall = |a: &EditorApp| -> Vec<String> {
            let of = |m: &&std::sync::Arc<SceneMesh>| a.ed.sel_of_element(m.element) == Some(Sel::Wall(walls[0]));
            a.scene.meshes.iter().filter(of).map(|m| format!("{:?}", m.positions)).collect()
        };
        // one frame of the window: short, and nothing composed on it while the build is owed
        let frame = |a: &mut EditorApp| {
            let t = Instant::now();
            a.prepare_3d(None, &crate::ui_kit::light());
            assert!(t.elapsed() < BUDGET, "a step of the window took {:?}", t.elapsed());
            assert!(a.warm.is_none() || a.view.e3.cache.rebuilt.is_empty(), "composed on the window");
        };
        let until = |a: &mut EditorApp, done: &dyn Fn(&EditorApp) -> bool| {
            let start = Instant::now();
            while !done(a) {
                assert!(start.elapsed() < Duration::from_secs(120), "never came");
                std::thread::sleep(Duration::from_millis(10));
                frame(a);
            }
        };
        let edit = |a: &mut EditorApp| assert!(crate::shell::panels::edit_walls(&mut a.ed, &walls[..1], None, Some(4.0)));
        // a click on the line's button, through the whole window
        let press = |a: &mut EditorApp| {
            a.chrome.start.open = false;
            a.chrome.onboard.quiet = true;
            let ctx = egui::Context::default();
            let mut at = 0.0;
            let mut run = |a: &mut EditorApp, events| {
                at += 0.1;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    time: Some(at),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |c| a.ui(c, None));
            };
            for _ in 0..4 {
                run(a, vec![]);
            }
            let pos = a.view.nav.stale_button.expect("no button on the line").center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(a, vec![egui::Event::PointerMoved(pos)]);
            run(a, vec![button(true)]);
            run(a, vec![button(false)]);
            run(a, vec![]);
        };
        let running = |a: &EditorApp| a.warm.as_ref().is_some_and(|w| w.view().is_some());
        let cancel = |a: &EditorApp| a.warm.as_ref().expect("no build").cancel();
        // the cached picture of a large model, its build running
        let waiting = || {
            let mut b = app();
            assert!(b.opening.is_some(), "not from the cache");
            b.ed.bg = true;
            b.ed.compose_delay = 2 * BUDGET;
            frame(&mut b);
            b.warm.as_mut().expect("no warm build").in_place = 0;
            frame(&mut b);
            assert!(running(&b));
            b
        };
        // an edit waits when the build is cancelled: it gets a build of its own
        let mut b = waiting();
        let before = wall(&b);
        assert!(!before.is_empty());
        edit(&mut b);
        frame(&mut b);
        cancel(&b);
        until(&mut b, &|a| !running(a));
        // the next build is a visible one again
        until(&mut b, &running);
        assert_eq!(b.view.nav.stale, None, "said before the second cancel");
        until(&mut b, &|a| a.warm.is_none());
        assert_ne!(wall(&b), before, "the edit is lost");
        drop(b);
        // nothing waits: the picture stays, and the next edit starts a build; cancelled again,
        // it stays until another edit
        let mut b = waiting();
        cancel(&b);
        until(&mut b, &|a| a.warm.as_ref().is_some_and(|w| w.halted));
        for _ in 0..3 {
            frame(&mut b);
        }
        assert!(!running(&b) && wall(&b) == before);
        edit(&mut b);
        frame(&mut b);
        frame(&mut b);
        assert!(running(&b), "no build for the new edit");
        cancel(&b);
        until(&mut b, &|a| a.warm.as_ref().is_some_and(|w| w.halted));
        assert!(wall(&b) == before);
        frame(&mut b);
        assert_eq!(b.view.nav.stale, Some(true), "an old picture without a word");
        press(&mut b);
        assert!(running(&b), "the button started nothing");
        assert_eq!(b.view.nav.stale, Some(false), "the line left before the build was done");
        until(&mut b, &|a| a.warm.is_none());
        frame(&mut b);
        assert_eq!(b.view.nav.stale, None, "the line stayed");
        assert_ne!(wall(&b), before, "the edit is lost");
    }

    #[test]
    fn viewcache_targets_come_back() {
        let v: Vec<Target> = CATS
            .iter()
            .copied()
            .chain([Cat::Ext(513)])
            .enumerate()
            .map(|(k, cat)| Target { cat, id: -(k as i64) - 1, sub: k as u32 })
            .collect();
        assert_eq!(read_targets(&put_targets(&v)), Some(v));
        assert_eq!(read_targets(&[0; TARGET - 1]), None);
    }

    #[test]
    fn viewcache_the_key_follows_the_view_the_scene_is_composed_for() {
        let mut ed = Editor::new_in_memory().unwrap();
        let first = key(&ed).unwrap();
        assert_eq!(first, key(&ed).unwrap());
        ed.level += 1;
        let level = key(&ed).unwrap();
        ed.elevation += 3.0;
        let elevation = key(&ed).unwrap();
        ed.scene_one_level = true;
        let alone = key(&ed).unwrap();
        assert!(first != level && level != elevation && elevation != alone);
        // what the content checksum leaves out, and the view settings
        let db = |ed: &Editor, sql: &str| ed.model.sql().execute_batch(sql).unwrap();
        db(
            &ed,
            "CREATE TABLE IF NOT EXISTS mesh_material(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, \
             key TEXT NOT NULL, material TEXT NOT NULL, UNIQUE(scope, key))",
        );
        let mut last = key(&ed).unwrap();
        for sql in [
            "INSERT INTO mesh_material(scope, key, material) VALUES('mesh', '1', 'a')",
            "UPDATE mesh_material SET material = 'b'",
            "INSERT INTO geom_join VALUES('wall', 1, 'floor', 2)",
            "UPDATE geom_join SET winner_kind = 'floor', winner = 2, loser_kind = 'wall', loser = 1",
            "DELETE FROM geom_join",
            "INSERT OR REPLACE INTO meta(key, value) VALUES('view_setting_probe', '1')",
        ] {
            db(&ed, sql);
            let next = key(&ed).unwrap();
            assert_ne!(last, next, "{sql}");
            last = next;
        }
        ed.big.plants_fine = !ed.big.plants_fine;
        assert_ne!(last, key(&ed).unwrap(), "plant detail");
    }

    fn ids(s: &Scene) -> Vec<u32> {
        let mut v: Vec<u32> = s.meshes.iter().map(|m| m.element).collect();
        v.extend(s.instanced.iter().flat_map(|g| g.inst.iter().map(|i| i.element)));
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Times and sizes on real projects of `DDC_VIEW_ELEMENTS` elements, left in `DDC_VIEW_OUT`
    /// for the bench of the application.
    /// The largest memory held since the last reset, MB (Linux; elsewhere 0).
    fn peak_mb() -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = s.lines().find_map(|l| l.strip_prefix("VmHWM:"));
        let kb = kb.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
        kb.unwrap_or(0) >> 10
    }

    #[test]
    #[ignore = "heavy, release: perf.yml with view_file set"]
    fn view_file_at_scale() {
        use std::io::Write as _;
        use crate::elem::big_model::{count, storey, types, NX, NY};
        let out = std::env::var_os("DDC_VIEW_OUT").map_or_else(|| tmp("scale"), PathBuf::from);
        std::fs::create_dir_all(&out).unwrap();
        let sizes = std::env::var("DDC_VIEW_ELEMENTS").unwrap_or_else(|_| "90000".into());
        let ms = |t: Instant| (t.elapsed().as_secs_f64() * 1e3).round();
        // one line as each phase ends, so that a run that runs out of time still says where
        let phase = |n: i64, what: &str, t: Instant| {
            println!("VIEWFILE-PHASE want={n} {what} ms={} peak_mb={}", ms(t), peak_mb());
            std::io::stdout().flush().ok();
            // the next phase has its own peak
            std::fs::write("/proc/self/clear_refs", "5").ok();
        };
        for want in sizes.split(',').filter_map(|s| s.trim().parse::<i64>().ok()) {
            let file = out.join(format!("m{want}.ddc"));
            let t = Instant::now();
            let mut m = ddc_model::Model::open(":memory:").unwrap();
            let ty = types(&mut m);
            let mut k = 0;
            while count(&m) < want {
                let lv = m.add_level(&format!("L{k}"), f64::from(k) * 3.5).unwrap();
                storey(&mut m, lv, ty, NX, NY);
                k += 1;
            }
            let elements = count(&m);
            m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
            drop(m);
            phase(want, "generate", t);

            let t = Instant::now();
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            let open_ms = ms(t);
            phase(want, "open", t);
            let t = Instant::now();
            let live = crate::edit3d::scene3d::compose(&mut ed).0;
            let compose_ms = ms(t);
            phase(want, "compose", t);
            let t = Instant::now();
            let key = key(&ed).unwrap();
            let key_ms = ms(t);
            phase(want, "key", t);
            let t = Instant::now();
            assert!(store(&out, key, &live, &file), "not written: over the cap of {CAP} bytes?");
            let write_ms = ms(t);
            phase(want, "write", t);
            let p = path(&out, key);
            let t = Instant::now();
            let vf = ViewFile::open(FileSource::open(&p).unwrap(), Some(key)).unwrap();
            let first = vf.overview().unwrap();
            let first_ms = ms(t);
            phase(want, "overview", t);
            let t = Instant::now();
            let full = vf.load_all().unwrap();
            let full_ms = ms(t);
            phase(want, "full", t);
            assert!(!first.meshes.is_empty());
            assert_eq!(ids(&live), ids(&full));
            assert_eq!(live.triangle_count(), full.triangle_count());
            println!(
                "VIEWFILE elements={elements} ddc={} view={} open_ms={open_ms} compose_ms={compose_ms} \
                 key_ms={key_ms} write_ms={write_ms} overview_ms={first_ms} full_ms={full_ms} chunks={}",
                std::fs::metadata(&file).unwrap().len(),
                std::fs::metadata(&p).unwrap().len(),
                vf.chunks.len(),
            );
            std::io::stdout().flush().ok();
            let t = Instant::now();
            let e = crate::gltf_export::build(&mut ed, "m").unwrap();
            let glb = ddc_io::gltf::write_glb(&e.gltf).unwrap().len();
            phase(want, "glb", t);
            println!("VIEWFILE-GLB elements={elements} glb={glb}");
        }
    }

    /// A small project's app with a paged opening of its own picture, as a large file gives it.
    fn paged_app(tag: &str, rooms3d: bool) -> crate::shell::EditorApp {
        use crate::elem::big_model::{storey, types};
        let d = tmp(tag);
        let file = d.join("walls.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        storey(&mut m, lv, ty, 3, 2);
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let mut ed = Editor::new_in_memory().unwrap();
        ed.open_project(&file).unwrap();
        let mut a = crate::shell::EditorApp::with_rooms(ed, None, "t".into(), rooms3d);
        a.view3d = true;
        let (scene, targets) = scene3d::compose_with(&mut a.ed, &mut Default::default());
        let extra = put_extra(&targets, &scene_sels(&a.ed, &scene));
        let view = d.join("paged.view");
        std::fs::write(&view, ddc_render::viewfile::encode_extra(&scene, 7, &extra)).unwrap();
        let head = a.ed.model.change_head();
        let (paged, _, sels) = crate::open::paged::Paged::open(&view, 7, stamp(&a.ed), head).expect("paged");
        a.ed.big.cached = sels;
        a.opening = None;
        a.paged = Some(Box::new(paged));
        a
    }

    #[test]
    fn paged_pages_stay_with_rooms_in_3d_on() {
        let mut a = paged_app("paged-rooms", true);
        let revision = a.ed.revision;
        let start = Instant::now();
        while a.paged.as_ref().is_some_and(|p| !p.exact()) {
            assert!(start.elapsed() < Duration::from_secs(120), "the build never came");
            a.prepare_3d(None, &crate::ui_kit::light());
            std::thread::sleep(Duration::from_millis(10));
        }
        a.prepare_3d(None, &crate::ui_kit::light());
        assert_eq!(a.ed.revision, revision, "the preference was applied after the reading");
        assert!(a.paged.is_some(), "the pages were dropped");
    }

    #[test]
    fn a_browsers_saved_rooms_choice_is_in_the_first_scene() {
        use crate::{prefs::Prefs, shell::EditorApp};
        for on in [true, false] {
            let saved = Prefs { rooms_3d: on, ..Prefs::default() }.text();
            let mut a = EditorApp::with_saved(Editor::new_in_memory().unwrap(), None, "t".into(), Some(&saved));
            assert_eq!(a.prefs.rooms_3d, on);
            a.view3d = true;
            let revision = a.ed.revision;
            a.prepare_3d(None, &crate::ui_kit::light());
            assert_eq!(a.ed.revision, revision, "rooms {on}: applied after the first scene");
            assert_eq!(a.ed.rooms3d_pref, on);
        }
    }

    /// Gives every wall layer material a colour of its own.
    fn colour_the_walls(a: &mut crate::shell::EditorApp) {
        for (_, name) in a.ed.model.all_wall_layer_materials().unwrap() {
            let spec = ddc_model::MaterialSpec {
                name: name.clone(),
                color: Some(0x1F_9A_3C),
                hatch: "none".into(),
                density: None,
                conductivity: None,
                specific_heat: None,
                note: String::new(),
            };
            let row = a.ed.model.material(&name).ok().map(|r| ddc_model::MaterialSpec { color: spec.color, ..r.spec });
            match row {
                Some(r) => a.ed.model.set_material(&name, &r).map(drop),
                None => a.ed.model.add_material(&spec).map(drop),
            }
            .unwrap();
        }
        a.ed.reload().unwrap();
    }

    #[test]
    fn paged_a_colour_set_during_the_build_is_published_when_the_model_comes() {
        let mut a = paged_app("paged-colour-build", false);
        a.ed.bg = true;
        a.ed.compose_delay = Duration::from_millis(500);
        a.prepare_3d(None, &crate::ui_kit::light());
        let before = crate::mat_tex::published_keys();
        colour_the_walls(&mut a);
        let start = Instant::now();
        while a.paged.as_ref().is_some_and(|p| !p.exact()) {
            assert!(start.elapsed() < Duration::from_secs(120), "the build never came");
            std::thread::sleep(Duration::from_millis(10));
            a.prepare_3d(None, &crate::ui_kit::light());
        }
        // no `layers` call here: the frames themselves have to publish
        assert_ne!(crate::mat_tex::published_keys(), before, "the old set stayed");
    }

    #[test]
    fn paged_view_only_keeps_its_colours_after_a_material_edit() {
        let mut a = paged_app("paged-colour", false);
        let p = a.paged.as_mut().expect("paged");
        (p.warm, p.view_only) = (None, Some(1));
        a.prepare_3d(None, &crate::ui_kit::light());
        let before = crate::mat_tex::published_keys();
        assert!(!before.is_empty(), "nothing published");
        colour_the_walls(&mut a);
        a.prepare_3d(None, &crate::ui_kit::light());
        crate::mat_tex::layers(&a.ed);
        assert!(a.paged.is_some(), "the pages were dropped");
        assert_eq!(crate::mat_tex::published_keys(), before, "old pages under new numbers");
        a.paged = None;
        a.prepare_3d(None, &crate::ui_kit::light());
        crate::mat_tex::layers(&a.ed);
        assert_ne!(crate::mat_tex::published_keys(), before, "the edit never arrived");
    }

    #[test]
    fn viewcache_a_cached_opening_knows_the_looks_of_component_parts() {
        let d = tmp("part-looks");
        let file = d.join("table.ddc");
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let family = m.load_library_family("Table").unwrap();
        let ty = m.comp_types(family).unwrap()[0].0;
        m.add_component(&ddc_model::CompSpec::at(lv, ty, 1.0, 1.0)).unwrap();
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        drop(m);
        let views = d.join("view_cache");
        // a thread of its own each time: the looks noted are kept per thread
        let opening = |cached: bool| {
            let open = || {
                let mut ed = Editor::new_in_memory().unwrap();
                ed.open_project(&file).unwrap();
                let mut first = first_scene_in(Some(views.clone()), PARTS_ABOVE, &mut ed, &mut Default::default());
                assert_eq!(first.cached, cached);
                assert!(cached || first.writing.wait(), "not written");
                crate::mat_tex::parts()
            };
            std::thread::scope(|s| s.spawn(open).join().unwrap())
        };
        let fresh = opening(false);
        assert!(!fresh.is_empty(), "the table has no look");
        assert_eq!(opening(true), fresh);
    }
}
