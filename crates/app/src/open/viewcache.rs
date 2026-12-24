// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where view files ([`ddc_render::viewfile`]) are kept: one per content, in the app's own folder,
//! never in the project. Nothing depends on one: missing, damaged, old or unwritable means the
//! scene is composed as always. Trimmed least recently used first, like the import cache.
//! Beside each file a `.src` note names its project: when the project is gone, or has a newer
//! view file, the geometry goes too, and clearing the import cache clears these as well.
//!
//! The scene of a view file has no table of pick targets, so the editor does not open from it
//! yet; only the bench does (`DDC_BENCH_VIEW_CACHE`).

use super::cache::plan_eviction;
use crate::edit3d::pick::{Cat, Target};
use crate::edit3d::scene3d;
use crate::editor::Editor;
use ddc_render::viewfile::{self, FileSource, ReadAt, ViewFile};
use ddc_render::Scene;
use std::path::{Path, PathBuf};
use web_time::{Duration, SystemTime};

/// Cache size cap, bytes.
pub const CAP: u64 = 2 << 30;
/// The note beside a view file.
const NOTE: &str = "src";
/// A half-written file this old was left by a run that died.
const STALE: Duration = Duration::from_secs(600);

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
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
                let _ = f.set_modified(ddc_model::wtime::to_std(SystemTime::now()));
            }
            Some(s)
        }
        Err(viewfile::Error::Io(_)) => None,
        Err(_) => {
            remove(p);
            None
        }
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

fn read_targets(b: &[u8]) -> Option<Vec<Target>> {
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

/// The write of a view file in the background; finished before the program ends.
#[derive(Default)]
pub struct Writing(Option<std::thread::JoinHandle<Option<bool>>>);

impl Writing {
    pub fn wait(&mut self) -> bool {
        self.0.take().and_then(|h| h.join().ok().flatten()).unwrap_or(false)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        self.wait();
    }
}

/// What must not have changed between reading a scene and drawing it, without reading the file
/// again.
pub fn stamp(ed: &Editor) -> Stamp {
    let path = ed.project.path().map(Path::to_path_buf);
    (ed.revision, ed.level, ed.elevation.to_bits(), ed.scene_one_level, ed.big.plants_fine, ed.rooms3d_pref, path)
}

/// A cached scene waiting for the first 3D frame, with its stamp.
pub type Opening = (Stamp, Scene, Vec<Target>);
/// Revision, level, elevation, one level or all, plant detail, rooms in 3D, project file.
pub type Stamp = (u64, i64, u64, bool, bool, bool, Option<PathBuf>);

/// The first picture of an opening.
pub struct First {
    pub scene: Scene,
    pub targets: Vec<Target>,
    /// Read from the view file: nothing was composed.
    pub cached: bool,
    pub writing: Writing,
}

/// The first 3D scene of the open project: from the view file when nothing it follows changed,
/// otherwise composed as always and written in the background for the next opening. A project
/// without a file of its own leaves nothing behind.
pub fn first_scene(ed: &mut Editor, c: &mut scene3d::Cache) -> First {
    let dir = if cfg!(target_arch = "wasm32") { None } else { dir() };
    first_scene_in(dir, ed, c)
}

fn first_scene_in(dir: Option<PathBuf>, ed: &mut Editor, c: &mut scene3d::Cache) -> First {
    let source = ed.project.path().map(Path::to_path_buf);
    let place = dir.zip(source).and_then(|(dir, source)| {
        sweep(&dir);
        Some((key(ed).ok()?, dir, source))
    });
    if let Some((key, dir, _)) = &place {
        let p = path(dir, *key);
        let read = FileSource::open(&p).ok().and_then(|f| read_from(f, &p, *key));
        if let Some((scene, targets)) = read.and_then(|(s, x)| Some((s, read_targets(&x)?))) {
            scene3d::connect();
            // nothing was composed, so the textures and set colours are still unpublished
            crate::mat_tex::layers(ed);
            return First { scene, targets, cached: true, writing: Writing::default() };
        }
    }
    let (scene, targets) = scene3d::compose_with(ed, c);
    // storeys still on their way are not in the scene yet: such a picture is not kept
    let whole = !ed.big.storeys.busy() && !ed.big.storeys.unfinished();
    let writing = match place {
        Some((key, dir, source)) if whole => {
            let (s, x) = (scene.clone(), put_targets(&targets));
            let work = move || store_bytes(&dir, key, &viewfile::encode_extra(&s, key, &x), &source, CAP);
            Writing(crate::jobs::spawn_guarded("view-file", work, |_| {}).ok())
        }
        _ => Writing::default(),
    };
    First { scene, targets, cached: false, writing }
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
        let mut first = first_scene_in(Some(views.clone()), &mut a, &mut Default::default());
        assert!(!first.cached);
        assert!(first.writing.wait(), "not written");
        drop(a);
        let mut b = open();
        let second = first_scene_in(Some(views.clone()), &mut b, &mut Default::default());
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
                assert!(first_scene_in(Some(views.clone()), &mut c, &mut Default::default()).cached);
                crate::mat_tex::published_layers()
            });
            again.join().unwrap()
        });
        assert!(published > 0, "no layers were published");
        let mut b = open();
        // a change composes again
        b.elevation += 3.0;
        assert!(!first_scene_in(Some(views), &mut b, &mut Default::default()).cached);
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
}
