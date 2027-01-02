// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A model file opens as a new project built on a worker (section 3.2 of the open/save
//! contract): the worker makes its own working file, reads and commits under bulk pragmas, builds
//! the mesh cache, stores the import cache entry, and hands the finished model over. The current
//! project is replaced only at the end, after the unsaved-work question; cancel in any stage
//! drops the worker's files and leaves the current project as it was.
//!
//! Also here: drawings read on a worker (cancellable) before they are placed.
use crate::fault::Said as _;
use crate::editor::{default_level, imported_level, Editor};
use crate::jobs::{Job, JobView, Poll, Progress, CANCELLED};
use crate::project::{set_nothing_to_save, WorkFile};
use crate::shell::drawing_win::LevelPick;
use crate::shell::EditorApp;
use ddc_io::bridge::{RunOptions, TrustStore};
use ddc_model::source::file::{stat_of, Stat};
use ddc_model::Model;
use ddc_ui::notify::Level;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::cache;

pub const STAGES_IFC: &[&str] = &[
    "job.stage.read",
    "job.stage.plan",
    "job.stage.commit",
    "job.stage.meshes",
    "job.stage.prepare",
];
pub const STAGES_RVT: &[&str] = &[
    "job.stage.bridge",
    "job.stage.commit",
    "job.stage.meshes",
    "job.stage.prepare",
];
const STAGES_READ: &[&str] = &["job.stage.read"];
/// One drawing alone; several count files.
const STAGES_DRAWING: &[&str] = &["job.stage.read", "job.stage.parse", "job.stage.meshes"];
const STAGES_TERRAIN: &[&str] = &["job.stage.read", "job.stage.parse"];
pub const STAGES_MESH: &[&str] = &[
    "job.stage.read",
    "job.stage.parse",
    "job.stage.plan",
    "job.stage.commit",
    "job.stage.meshes",
    "job.stage.prepare",
];

/// A drawing read by the worker: file, level choice, underlay with its unit.
pub type UnderlayRead = (
    PathBuf,
    LevelPick,
    Result<(ddc_io::drawing_model::Underlay, f64), String>,
);

/// How a finished build reports itself.
pub enum Done {
    Ifc,
    /// The module's own summary line.
    Rvt(String),
}

/// A finished project, not yet the editor's. Field order matters: the model closes before its
/// working file is removed.
pub struct Built {
    pub model: Model,
    /// `None` in the browser, where the model is in memory only.
    pub work: Option<WorkFile>,
    pub source: PathBuf,
    pub level: Option<i64>,
    pub done: Done,
    /// Came from the import cache: nothing was read.
    pub cached: bool,
}

impl Built {
    /// A project built by the browser's worker.
    pub fn in_memory(model: Model, source: PathBuf) -> Self {
        let level = imported_level(&model).or_else(|| crate::bigfile::open_level(&model));
        Self { model, work: None, source, level, done: Done::Ifc, cached: false }
    }
}

/// The model file `path` as the model of a new project, for the browser's worker.
pub fn in_memory(path: &Path, c: &Arc<Progress>) -> Result<Model, String> {
    let shared = Arc::default();
    let read = if matches!(super::decide::ext(path).as_str(), "ifc" | "ifczip") { build_ifc } else { build_mesh };
    read(path.to_path_buf(), shared, c).map(|b| b.model)
}

enum Kind {
    Ifc,
    Rvt { dir: PathBuf, trust: TrustStore },
    Mesh,
}

pub struct BuildTask {
    job: Job<Built>,
    stages: &'static [&'static str],
}

pub struct UnderlayTask {
    job: Job<Vec<UnderlayRead>>,
    /// Back into the form when the read is cancelled or fails.
    files: Vec<(PathBuf, LevelPick)>,
    /// PDF files of several pages: name, page placed, pages in the file.
    pages: PdfPages,
    /// The drawing the file is a newer version of.
    swap: Option<u64>,
}

type PdfPages = Arc<std::sync::Mutex<Vec<(String, usize, usize)>>>;

/// The running job of the open flow, kept by `bigfile` next to the other jobs.
pub enum Task {
    Build(Box<BuildTask>),
    Underlay(Box<UnderlayTask>),
    /// A drawing read for the terrain import window.
    Terrain(Box<Job<crate::topo::ImportDlg>>),
}

impl Task {
    pub fn view(&self, file: Option<String>) -> JobView {
        match self {
            Task::Build(b) => b.job.view(b.stages, file),
            Task::Underlay(u) => {
                let cad = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf") || e.eq_ignore_ascii_case("dwg"));
                let stages = match u.files.as_slice() {
                    [(p, _)] if cad(p) => STAGES_DRAWING,
                    _ => STAGES_READ,
                };
                u.job.view(stages, file)
            }
            Task::Terrain(j) => j.view(STAGES_TERRAIN, file),
        }
    }

    pub fn cancel(&self) {
        match self {
            Task::Build(b) => {
                b.job.cancel();
                // a busy worker hears nothing: it is ended
                #[cfg(target_arch = "wasm32")]
                crate::web_worker::cancel();
            }
            Task::Underlay(u) => u.job.cancel(),
            Task::Terrain(j) => j.cancel(),
        }
    }

    /// Stage of the running build, if it is one.
    pub fn stage(&self) -> &'static str {
        match self {
            Task::Build(b) => b.job.stage(),
            Task::Underlay(u) => u.job.stage(),
            Task::Terrain(j) => j.stage(),
        }
    }
}

fn check(c: &Progress) -> Result<(), String> {
    if c.is_cancelled() {
        Err(CANCELLED.to_string())
    } else {
        Ok(())
    }
}

fn step(c: &Progress, done: u64, total: u64) -> Result<(), ddc_model::Error> {
    c.set_total(total);
    c.set(done);
    if c.is_cancelled() {
        Err(ddc_model::Error::Invalid(CANCELLED.into()))
    } else {
        Ok(())
    }
}

/// The page cache of the coming bulk commit gets an eighth of the free memory (16..256 MiB):
/// on the working file SQLite spills the rest to the WAL instead of growing in RAM.
fn bound_cache() {
    if let Some(m) = ddc_io::bridge::limit::memory() {
        Model::set_bulk_cache_budget(m.available / 8);
    }
}

/// Time and process peak memory per import stage, written to the log.
struct Stages {
    file: String,
    at: web_time::Instant,
}

impl Stages {
    fn new(path: &Path) -> Self {
        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self { file, at: web_time::Instant::now() }
    }

    fn mark(&mut self, stage: &str) {
        let ms = self.at.elapsed().as_millis();
        let mib = crate::headless_file::peak_memory()
            .map_or("?".into(), |b| format!("{:.1}", b as f64 / 1048576.0));
        eprintln!("import {}: {stage} {ms} ms, peak {mib} MiB", self.file);
        self.at = web_time::Instant::now();
    }
}

/// A new working file with an empty seeded model. The model is declared after the file so that
/// on any early return it closes first.
pub(crate) fn fresh(shared: &Mutex<Option<PathBuf>>) -> Result<(Option<WorkFile>, Model, i64), String> {
    bound_cache();
    if cfg!(target_arch = "wasm32") {
        let mut model = Model::open(":memory:").map_err(|e| e.to_string())?;
        let level = Editor::seed_model(&mut model).map_err(|e| e.to_string())?;
        return Ok((None, model, level));
    }
    let work = WorkFile::create().map_err(|e| e.to_string())?;
    // a crash in the middle must not offer this half-built file as lost work
    set_nothing_to_save(work.path(), true);
    let path = work.path().to_str().ok_or("non-UTF-8 path")?.to_string();
    let mut model = Model::open_working(&path).map_err(|e| e.to_string())?;
    let level = Editor::seed_model(&mut model).map_err(|e| e.to_string())?;
    if let Ok(mut s) = shared.lock() {
        *s = Some(work.path().to_path_buf());
    }
    Ok((Some(work), model, level))
}

/// The default level goes when the file brought its own, and a model without views gets the
/// default sections and elevations; returns the level to show.
pub(crate) fn tidy(model: &mut Model, seeded: i64) -> Option<i64> {
    let shown = imported_level(model);
    if let Some(l) = shown {
        if l != seeded && default_level(model, seeded) {
            // refused while anything stands on it: then it simply stays
            if model.delete_level(seeded).is_ok() {
                // not an edit of the file's levels: a save may still patch the original
                if let Err(e) = model.renew_shared_base() {
                    eprintln!("import: the record of levels and types is stale: {e}");
                }
            }
        }
    }
    // an imported model gets the sections and elevations a drawn one would have
    if let Err(e) = ddc_io::sheets::add_default_views(model) {
        eprintln!("import: default views not added: {e}");
    }
    shown
        .or_else(|| crate::bigfile::open_level(model))
}

fn has_meshes(model: &Model) -> bool {
    model
        .sql()
        .query_row("SELECT EXISTS(SELECT 1 FROM mesh)", [], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false)
}

/// Instances and levels of detail, so the first frames draw without a build in the UI. Skipped
/// under memory pressure (the user can run it later from the command).
fn mesh_stage(c: &Progress, model: &mut Model) -> Result<(), String> {
    if !has_meshes(model) {
        return Ok(());
    }
    if ddc_io::bridge::limit::memory().is_some_and(|m| m.available < super::memory::LOW) {
        return Ok(());
    }
    let mut go = |d: u64, t: u64| {
        c.set_total(t);
        c.set(d);
        !c.is_cancelled()
    };
    let r = model.mesh_cache_build(&mut go);
    check(c)?;
    // a failed cache costs speed, not the project
    drop(r);
    Ok(())
}

/// Hash of the source for the cache key: from the index when size and mtime match, else read
/// now (only when there is something in the cache to hit).
fn source_hash(c: &Progress, dir: &Path, path: &Path, stat: Stat) -> Option<String> {
    if let Some(h) = cache::hash_hint(dir, path, stat) {
        return Some(h);
    }
    if cache::entries(dir).is_empty() {
        return None;
    }
    c.phase("job.stage.read", 0.0, 0.1);
    let h = ddc_model::source::file::hash_file(path, &|| c.is_cancelled()).ok()?;
    cache::remember(dir, path, stat, &h);
    Some(h)
}

/// A cached build, copied to a new working file; `None` when the entry is unusable (it is
/// removed so the next open rebuilds).
fn from_cache(
    c: &Arc<Progress>,
    hit: &Path,
    source: &Path,
    stat: Stat,
    shared: &Mutex<Option<PathBuf>>,
) -> Result<Option<Built>, String> {
    c.phase("job.stage.prepare", 0.0, 1.0);
    let work = WorkFile::create().map_err(|e| e.to_string())?;
    set_nothing_to_save(work.path(), true);
    let mut on = |d: u64, t: u64| step(c, d, t);
    let copy = match ddc_model::open_project_copy(hit, work.path(), false, &mut on) {
        Ok(copy) => copy,
        Err(_) if c.is_cancelled() => return Err(CANCELLED.to_string()),
        Err(_) => {
            let _ = std::fs::remove_file(hit);
            return Ok(None);
        }
    };
    if let Ok(mut s) = shared.lock() {
        *s = Some(work.path().to_path_buf());
    }
    let mut model = copy.model;
    // the same bytes may be at another path now: the project follows the file
    let key = ddc_io::bridge::file_identity(source);
    let here = source.to_string_lossy().into_owned();
    for f in model.source_files().unwrap_or_default() {
        if f.path != here {
            let _ = model.rebind_source(&f.source, &here, &key, None);
        }
        let _ = model.refresh_source_stat(&f.source, &stat);
    }
    let level = imported_level(&model)
        .or_else(|| crate::bigfile::open_level(&model));
    let done = if model
        .source_files()
        .unwrap_or_default()
        .iter()
        .any(|f| f.format != "ifc")
    {
        Done::Rvt(String::new())
    } else {
        Done::Ifc
    };
    Ok(Some(Built {
        model,
        work: Some(work),
        source: source.to_path_buf(),
        level,
        done,
        cached: true,
    }))
}

/// Stores the finished build for the next open of the same bytes.
fn remember(
    c: &Arc<Progress>,
    dir: &Path,
    hash: &str,
    reader: &str,
    path: &Path,
    stat: Stat,
    m: &Model,
) {
    c.phase("job.stage.prepare", 0.9, 1.0);
    let key = cache::key(hash, reader, ddc_model::SCHEMA_VERSION);
    let mut on = |d: u64, t: u64| step(c, d, t);
    if cache::store(dir, &key, m, &mut on).is_ok() {
        cache::remember(dir, path, stat, hash);
        cache::trim(dir, cache::CAP);
    }
}

pub(crate) fn build_ifc(
    path: PathBuf,
    shared: Arc<Mutex<Option<PathBuf>>>,
    c: &Arc<Progress>,
) -> Result<Built, String> {
    let stat = stat_of(&path).map_err(|e| e.to_string())?;
    // stops the job before the machine runs out; the current project is not touched
    let _guard = ddc_io::mem_guard::MemoryGuard::watch(c);
    check(c)?;
    let cdir = cache::dir();
    if let Some(dir) = &cdir {
        if let Some(h) = source_hash(c, dir, &path, stat) {
            let key = cache::key(&h, cache::READER_IFC, ddc_model::SCHEMA_VERSION);
            if let Some(hit) = cache::lookup(dir, &key) {
                if let Some(b) = from_cache(c, &hit, &path, stat, &shared)? {
                    return Ok(b);
                }
            }
        }
    }
    check(c)?;
    let mut st = Stages::new(&path);
    // before the plan: its mesh spool takes the same share of the free memory
    bound_cache();
    let pl = ddc_io::words::saying_in(crate::ui_lang().code(), || ddc_io::ifc::plan_file(&path, c)).map_err(|e| e.to_string())?;
    check(c)?;
    st.mark("read");
    let hash = pl.file.as_ref().map(|f| f.stamp.hash.clone());
    c.phase("job.stage.commit", 0.9, 0.95);
    let (work, mut model, seeded) = fresh(&shared)?;
    let rep = ddc_io::ifc::commit_plan_ctl(&mut model, &pl, c).map_err(|e| e.to_string())?;
    drop(pl);
    check(c)?;
    let level = tidy(&mut model, seeded);
    st.mark("commit");
    #[cfg(test)]
    pause(c);
    c.phase("job.stage.meshes", 0.95, 0.97);
    mesh_stage(c, &mut model)?;
    st.mark("meshes");
    c.phase("job.stage.prepare", 0.97, 1.0);
    let mut notes = ddc_io::words::saying_in(crate::ui_lang().code(), || rep.changes());
    notes.extend(rep.not_native().into_iter().map(|(class, n, why)| format!("{n} {class}: {why}")));
    notes.extend(rep.warnings.iter().cloned());
    super::summary::record(&mut model, &path, rep.skipped.clone(), &notes, notes.len());
    if let (Some(dir), Some(h)) = (&cdir, &hash) {
        remember(c, dir, h, cache::READER_IFC, &path, stat, &model);
    }
    st.mark("prepare");
    check(c)?;
    c.finish();
    Ok(Built {
        model,
        work,
        source: path,
        level,
        done: Done::Ifc,
        cached: false,
    })
}

/// A glTF/STEP/STL/OBJ file as a new project: generic meshes with their materials.
pub(crate) fn build_mesh(
    path: PathBuf,
    shared: Arc<Mutex<Option<PathBuf>>>,
    c: &Arc<Progress>,
) -> Result<Built, String> {
    check(c)?;
    let mut st = Stages::new(&path);
    let (set, notes) = ddc_io::meshx::read_file(&path, Some(c))?;
    check(c)?;
    st.mark("read");
    let (work, mut model, seeded) = fresh(&shared)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ddc_io::meshx::import_into(&mut model, &set, &name, Some(c))?;
    drop(set);
    check(c)?;
    let level = tidy(&mut model, seeded);
    st.mark("commit");
    c.phase("job.stage.meshes", 0.95, 0.97);
    mesh_stage(c, &mut model)?;
    st.mark("meshes");
    c.phase("job.stage.prepare", 0.97, 1.0);
    super::summary::record(&mut model, &path, Vec::new(), &notes, notes.len());
    st.mark("prepare");
    check(c)?;
    c.finish();
    Ok(Built {
        model,
        work,
        source: path,
        level,
        done: Done::Ifc,
        cached: false,
    })
}

pub(crate) fn build_rvt(
    path: PathBuf,
    module: PathBuf,
    trust: TrustStore,
    shared: Arc<Mutex<Option<PathBuf>>>,
    c: &Arc<Progress>,
) -> Result<Built, String> {
    let stat = stat_of(&path).map_err(|e| e.to_string())?;
    let cdir = cache::dir();
    let reader = cache::rvt_reader(&module);
    if let Some(dir) = &cdir {
        if let Some(h) = source_hash(c, dir, &path, stat) {
            let key = cache::key(&h, &reader, ddc_model::SCHEMA_VERSION);
            if let Some(hit) = cache::lookup(dir, &key) {
                if let Some(b) = from_cache(c, &hit, &path, stat, &shared)? {
                    return Ok(b);
                }
            }
        }
    }
    check(c)?;
    c.phase("job.stage.bridge", 0.0, 0.8);
    let mut st = Stages::new(&path);
    let o = RunOptions {
        cancel: Some(c.cancel_flag()),
        memory_limit: super::memory::child_limit(),
        ..Default::default()
    };
    let frames = ddc_io::bridge::collect_trusted(&module, &trust, &path, &o, &mut |pr| {
        c.set_total(pr.total);
        c.set(pr.done);
    })
    .map_err(|e| e.to_string())?;
    check(c)?;
    st.mark("bridge");
    c.phase("job.stage.commit", 0.8, 0.9);
    let (work, mut model, seeded) = fresh(&shared)?;
    // the frames move into the build file; nothing keeps a copy
    let rep = ddc_io::bridge::import_frames_ctl(&mut model, &path, frames, c)
        .map_err(|e| e.to_string())?;
    check(c)?;
    let level = tidy(&mut model, seeded);
    st.mark("commit");
    c.phase("job.stage.meshes", 0.9, 0.94);
    mesh_stage(c, &mut model)?;
    st.mark("meshes");
    c.phase("job.stage.prepare", 0.94, 1.0);
    super::summary::record(
        &mut model,
        &path,
        rep.skipped.clone(),
        &rep.warnings,
        rep.warning_count,
    );
    let hash = model
        .source_files()
        .ok()
        .and_then(|f| f.into_iter().next())
        .map(|f| f.content_hash)
        .filter(|h| !h.is_empty());
    if let (Some(dir), Some(h)) = (&cdir, &hash) {
        remember(c, dir, h, &reader, &path, stat, &model);
    }
    check(c)?;
    c.finish();
    // before `model` moves into the result
    let done = Done::Rvt(crate::import::summary(&model, &rep));
    Ok(Built {
        model,
        work,
        source: path,
        level,
        done,
        cached: false,
    })
}

fn status(a: &mut EditorApp, key: &str) {
    a.ed.status = Some(a.sh.cat.t(key));
}

/// Opens `path` (`.ifc`, `.ifczip`, `.rvt`, a mesh file) as a new project built on a worker. The current
/// project stays as it is until the build is ready. False when nothing started.
pub fn start(a: &mut EditorApp, path: PathBuf) -> bool {
    if super::jobs(a).running() {
        status(a, "job.busy");
        return false;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = match ext.as_str() {
        "ifc" | "ifczip" => Kind::Ifc,
        e if ddc_io::meshx::READ_EXTS.contains(&e) => Kind::Mesh,
        "rvt" => {
            let br = crate::import::Bridges::load();
            let entries = crate::import::entries(&br.list);
            let Some(dir) = crate::import::entry_for(&entries, &path).and_then(|e| e.dir.clone())
            else {
                super::no_module(a);
                return false;
            };
            Kind::Rvt {
                dir,
                trust: br.trust,
            }
        }
        _ => {
            status(a, "job.unsupported");
            return false;
        }
    };
    if crate::web_io::unread(&path) && crate::bigfile::file_size(&path).is_some_and(|n| n > crate::web_io::MAX_WORKER) {
        let size = crate::bigfile::file_size(&path).unwrap_or(0);
        crate::web_io::too_big(a, &path, size, crate::web_io::MAX_WORKER);
        return false;
    }
    a.open.early.reset();
    let shared = a.open.early.path.clone();
    let p = path.clone();
    let (job, stages) = match kind {
        #[cfg(target_arch = "wasm32")]
        Kind::Ifc => (crate::web_worker::start(p), STAGES_IFC),
        #[cfg(target_arch = "wasm32")]
        Kind::Mesh => (crate::web_worker::start(p), STAGES_MESH),
        #[cfg(not(target_arch = "wasm32"))]
        Kind::Ifc => {
            #[cfg(test)]
            let held = HOLD.with(|h| h.borrow_mut().take());
            let job = Job::spawn("job.title.import", move |c: &Arc<Progress>| {
                #[cfg(test)]
                PAUSE.with(|h| *h.borrow_mut() = held);
                build_ifc(p, shared, c)
            });
            (job, STAGES_IFC)
        }
        #[cfg(not(target_arch = "wasm32"))]
        Kind::Mesh => (
            Job::spawn("job.title.import", move |c: &Arc<Progress>| {
                build_mesh(p, shared, c)
            }),
            STAGES_MESH,
        ),
        Kind::Rvt { dir, trust } => (
            Job::spawn("job.title.import", move |c: &Arc<Progress>| {
                build_rvt(p, dir, trust, shared, c)
            }),
            STAGES_RVT,
        ),
    };
    // a file chosen in the page has no path to come back to
    if !crate::web_files::in_browser() {
        a.prefs.touch_recent(&path.to_string_lossy());
        a.prefs.save();
    }
    a.big.set_open(
        Task::Build(Box::new(BuildTask { job, stages })),
        path.file_name().map(|n| n.to_string_lossy().into_owned()),
    );
    a.big.set_size(crate::bigfile::file_size(&path));
    true
}

/// Reads drawings on a worker, then places them (`EditorApp::place_read`).
pub fn start_underlay(
    a: &mut EditorApp,
    files: Vec<(PathBuf, LevelPick)>,
    unit: Option<f64>,
    ratio: f64,
    page: usize,
) {
    read_files(a, files, unit, ratio, page, None);
}

/// Reads `path` on a worker as a newer version of drawing `id` (`EditorApp::swap_read`).
pub fn start_swap(a: &mut EditorApp, id: u64, path: PathBuf) {
    let Some(d) = a.plan.drawings.list.iter().find(|d| d.id == id) else {
        return;
    };
    // a PDF page or a picture is read at the scale the drawing has now
    let (level, ratio) = (d.level, d.unit * 1000.0);
    let page = d.kept.page.unwrap_or(a.drawing_form.pdf_page.max(1.0) as usize - 1);
    read_files(a, vec![(path, LevelPick::Existing(level))], None, ratio, page, Some(id));
}

fn read_files(
    a: &mut EditorApp,
    files: Vec<(PathBuf, LevelPick)>,
    unit: Option<f64>,
    ratio: f64,
    page: usize,
    swap: Option<u64>,
) {
    if files.is_empty() {
        return;
    }
    if a.io_busy() {
        status(a, "job.busy");
        if swap.is_none() {
            a.drawing_form.files = files;
        }
        return;
    }
    let work = files.clone();
    let name = files[0]
        .0
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let pages = PdfPages::default();
    let said = pages.clone();
    let job = Job::spawn("job.title.import", move |c: &Arc<Progress>| {
        c.phase("job.stage.read", 0.0, 1.0);
        c.set_total(work.len() as u64);
        let one = work.len() == 1;
        let mut out: Vec<UnderlayRead> = Vec::with_capacity(work.len());
        for (i, (p, pick)) in work.into_iter().enumerate() {
            check(c)?;
            c.set_detail(&p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
            // a file alone shows its own bytes
            let part = (!one).then(|| c.child());
            let r = crate::drawing::read_underlay_with(&p, unit, ratio, page, part.as_ref().unwrap_or(c));
            if let (true, Some(n)) = (r.is_ok(), crate::drawing::pdf_pages(&p).filter(|n| *n > 0)) {
                let name = p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                said.lock().unwrap_or_else(|e| e.into_inner()).push((name, page.min(n - 1) + 1, n));
            }
            check(c)?;
            if !one {
                c.set(i as u64 + 1);
            }
            out.push((p, pick, r));
        }
        c.finish();
        Ok(out)
    });
    let size = files.iter().filter_map(|f| crate::bigfile::file_size(&f.0)).sum();
    a.big
        .set_open(Task::Underlay(Box::new(UnderlayTask { job, files, pages, swap })), name);
    a.big.set_size(Some(size));
}

/// Pictures (`task-demo open` of ui-shot): an IFC open that reads its elements at a steady pace
/// and stops only on Cancel, with the stages, counts and times of a real one.
pub fn demo_open(a: &mut EditorApp, file: &str) {
    let job = Job::spawn("job.title.import", move |c: &Arc<Progress>| {
        c.phase("job.stage.read", 0.0, 0.3);
        c.set_bytes(true);
        c.set_total(186 << 20);
        c.set(186 << 20);
        c.phase("job.stage.plan", 0.3, 0.9);
        c.set_detail("job.kind.wall");
        c.set_total(100_000);
        let mut done = 12_400;
        while !c.is_cancelled() {
            c.set(done.min(99_000));
            done += 150;
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err(crate::jobs::CANCELLED.to_string())
    });
    a.big.set_open(
        Task::Build(Box::new(BuildTask { job, stages: STAGES_IFC })),
        Some(file.to_string()),
    );
    a.big.set_size(Some(186 << 20));
}

/// Test-only: (reached, go). The next IFC open of this thread stops on its worker after the
/// commit, sets `reached`, and goes on when `go` is set or the job is cancelled.
#[cfg(test)]
type Hold = Option<(Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::atomic::AtomicBool>)>;

#[cfg(test)]
thread_local! {
    pub(crate) static HOLD: std::cell::RefCell<Hold> = const { std::cell::RefCell::new(None) };
    static PAUSE: std::cell::RefCell<Hold> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn pause(c: &Progress) {
    use std::sync::atomic::Ordering::Relaxed;
    if let Some((reached, go)) = PAUSE.with(|h| h.borrow_mut().take()) {
        reached.store(true, Relaxed);
        while !go.load(Relaxed) && !c.is_cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

/// A build that waits for `release`, for tests of the busy rules.
#[cfg(test)]
pub(crate) fn parked_task(release: Arc<std::sync::atomic::AtomicBool>) -> Task {
    let job = Job::spawn("job.title.import", move |_c: &Arc<Progress>| {
        while !release.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(Vec::new())
    });
    Task::Underlay(Box::new(UnderlayTask {
        job,
        files: Vec::new(),
        pages: Default::default(),
        swap: None,
    }))
}

fn failed(a: &mut EditorApp, detail: &str) {
    let ru = a.sh.cat.lang == ddc_ui::Lang::Ru;
    let text = format!(
        "{}: {}",
        a.sh.cat.t("job.failed"),
        crate::ui_err::humanize(detail, ru)
    );
    a.ed.status = Some(text.clone());
    a.sh.toasts.push(Level::Warning, text, None);
}

/// The memory guard stopped the job: said in full, and it stays in the log of notices.
pub(crate) fn starved(a: &mut EditorApp, ctl: &Progress) {
    let text = match ctl.shortfall() {
        Some((need, free)) => a.sh.cat.tf(
            "job.memory.need",
            &[("need", &need.to_string()), ("free", &free.to_string())],
        ),
        None => a.sh.cat.t("job.memory.stopped").to_string(),
    };
    a.ed.status = Some(text.clone());
    a.sh.toasts.push(Level::Warning, text, None);
}

/// Polls the job: gives it back while it runs, otherwise applies the outcome.
pub fn finish(a: &mut EditorApp, t: Task) -> Option<Task> {
    match t {
        Task::Build(mut b) => {
            // a cancel is honoured at once: the worker unwinds on its own and removes its files
            let r = if b.job.ctl.is_cancelled() {
                Poll::Cancelled
            } else {
                b.job.poll()
            };
            match r {
                Poll::Running => return Some(Task::Build(b)),
                Poll::Cancelled if b.job.ctl.out_of_memory() => starved(a, &b.job.ctl),
                Poll::Cancelled => status(a, "job.cancelled"),
                Poll::Failed(e) => failed(a, &e),
                Poll::Done(built) => crate::project_ui::hand_built(a, built),
            }
            a.open.early.reset();
            None
        }
        Task::Underlay(mut u) => {
            let r = if u.job.ctl.is_cancelled() {
                Poll::Cancelled
            } else {
                u.job.poll()
            };
            match r {
                Poll::Running => return Some(Task::Underlay(u)),
                Poll::Cancelled => {
                    if u.swap.is_none() {
                        a.drawing_form.files = u.files;
                    }
                    if u.job.ctl.out_of_memory() {
                        starved(a, &u.job.ctl);
                    } else {
                        status(a, "job.cancelled");
                    }
                }
                Poll::Failed(e) => {
                    if u.swap.is_none() {
                        a.drawing_form.files = u.files;
                    }
                    failed(a, &e);
                }
                Poll::Done(read) => {
                    let pages = std::mem::take(&mut *u.pages.lock().unwrap_or_else(|e| e.into_inner()));
                    match u.swap {
                        Some(id) => a.swap_read(id, read, pages.first().map(|p| (p.1 - 1, p.2))),
                        None => {
                            let from = a.plan.drawings.list.len();
                            a.place_read(read);
                            a.plan.drawings.note_pages(from, &pages);
                        }
                    }
                    if u.swap.is_none() || a.plan.drawings.swap_asks().is_none() {
                        a.say_pdf_pages(pages);
                    }
                }
            }
            None
        }
        Task::Terrain(mut j) => {
            let r = if j.ctl.is_cancelled() {
                Poll::Cancelled
            } else {
                j.poll()
            };
            match r {
                Poll::Running => return Some(Task::Terrain(j)),
                Poll::Cancelled if j.ctl.out_of_memory() => starved(a, &j.ctl),
                Poll::Cancelled => status(a, "job.cancelled"),
                Poll::Failed(e) => crate::topo::import_error(&mut a.ed, &e),
                Poll::Done(form) => a.ed.topo.import = Some(form),
            }
            None
        }
    }
}

/// The finished build becomes the project (after the unsaved-work question).
pub fn adopt(a: &mut EditorApp, b: Built) {
    let Built {
        model,
        work,
        source,
        level,
        done,
        cached,
    } = b;
    // from here a crash leaves a recoverable untitled project
    if let Some(w) = &work {
        set_nothing_to_save(w.path(), false);
    }
    if let Err(e) = a.ed.adopt_built(model, work, level) {
        failed(a, &e.in_words());
        return;
    }
    crate::project_ui::after_swap(a);
    super::summary::show_stored(a);
    a.welcome_closed = true;
    if a.chrome.start.open {
        a.close_start();
    }
    a.ed.status = Some(match done {
        Done::Rvt(s) if !s.is_empty() => s,
        _ => a.sh.cat.t("job.done"),
    });
    if cached {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let msg = a.sh.cat.tf("open_guard.from_cache", &[("name", name.as_str())]);
        a.sh.toasts.push(Level::Info, msg, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_without_enough_free_memory_stops_before_it_reads() {
        let p = std::env::temp_dir().join(format!("ddc-starved-{}.ifc", std::process::id()));
        std::fs::write(&p, "ISO-10303-21;\n").unwrap();
        let c = Progress::new();
        // no machine has this much free: the smallest possible budget
        c.set_memory_floor(u64::MAX);
        assert!(build_ifc(p.clone(), Arc::default(), &c).is_err());
        assert!(c.out_of_memory() && c.is_cancelled());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_drawing_refused_for_memory_says_so_and_stays_in_the_form() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "t".into());
        let job: Job<Vec<UnderlayRead>> = Job::spawn("job.title.import", |_c: &Arc<Progress>| Ok(Vec::new()));
        job.ctl.refuse_memory(700, 300);
        let files = vec![(PathBuf::from("a.dxf"), LevelPick::New)];
        let t = Task::Underlay(Box::new(UnderlayTask { job, files, pages: Default::default(), swap: None }));
        assert!(finish(&mut a, t).is_none());
        let said = a.ed.status.clone().unwrap_or_default();
        assert!(said.contains("700") && said.contains("300"), "{said}");
        assert_eq!(a.drawing_form.files.len(), 1);
    }

    #[test]
    fn stage_lists_end_with_the_preparation() {
        assert_eq!(STAGES_IFC.last(), Some(&"job.stage.prepare"));
        assert_eq!(STAGES_RVT.last(), Some(&"job.stage.prepare"));
        assert!(STAGES_IFC.contains(&"job.stage.read") && STAGES_IFC.contains(&"job.stage.plan"));
    }

    /// A small IFC of its own (unique level name: no cached build answers for it).
    fn ifc_file(tag: &str) -> PathBuf {
        use ddc_model::{LayerSpec, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level(&format!("imp1 {tag} {}", std::process::id()), 0.0).unwrap();
        let layer = LayerSpec {
            material: "masonry".into(),
            thickness: 0.2,
        };
        let t = m.add_wall_type("W", &[layer]).unwrap();
        for k in 0..5 {
            let y = k as f64 * 3.0;
            let w = WallSpec {
                a: (0.0, y),
                b: (6.0, y),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            };
            m.add_wall(&w).unwrap();
        }
        let text = ddc_io::ifc::export_ifc(&m).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-imp1-{tag}-{}.ifc", std::process::id()));
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn an_ifc_build_walks_every_stage_in_order_up_to_one() {
        let p = ifc_file("build");
        let c = Progress::new();
        let shared = Arc::new(Mutex::new(None));
        let b = build_ifc(p.clone(), shared, &c).unwrap();
        assert_eq!(c.trail(), STAGES_IFC.to_vec());
        assert!((c.fraction() - 1.0).abs() < 1e-6);
        let walls: i64 = b
            .model
            .sql()
            .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
            .unwrap();
        assert_eq!(walls, 5);
        drop(b);
        let _ = std::fs::remove_file(&p);
    }

    /// The share a person sees only rises while the worker walks the stages.
    #[test]
    fn an_ifc_build_reports_a_share_that_only_rises() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let p = ifc_file("rises");
        let c = Progress::new();
        let (seen, stop) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicBool::new(false)));
        let (s2, st2, c2) = (seen.clone(), stop.clone(), c.clone());
        let sampler = std::thread::spawn(move || {
            while !st2.load(Relaxed) {
                s2.lock().unwrap().push(c2.fraction());
                std::thread::yield_now();
            }
        });
        let b = build_ifc(p.clone(), Arc::new(Mutex::new(None)), &c).unwrap();
        stop.store(true, Relaxed);
        sampler.join().unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.windows(2).all(|w| w[1] >= w[0]), "the bar went back");
        assert_eq!(c.trail(), STAGES_IFC.to_vec());
        drop(b);
        let _ = std::fs::remove_file(&p);
    }

    /// Open returns at once; Cancel after the worker wrote its copy leaves the open project as it
    /// was: same content, same history, nothing to undo.
    #[test]
    fn a_cancelled_ifc_open_leaves_the_open_project_as_it_was() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::time::Duration;
        use web_time::Instant;
        crate::layout_contract::own_folder();
        let p = ifc_file("cancel-mid");
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        a.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(4.0, 0.0))]);
        let before = a.ed.model.content_hash().unwrap();
        let (head, undo) = (a.ed.model.change_head(), a.ed.undo_len());
        let (reached, go) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        HOLD.with(|h| *h.borrow_mut() = Some((reached.clone(), go.clone())));
        let t = Instant::now();
        assert!(start(&mut a, p.clone()));
        // the worker is held before it hands back: the open project is still the one on screen
        assert_eq!(a.ed.model.content_hash().unwrap(), before, "the UI thread opened the file");
        assert_eq!((a.ed.model.change_head(), a.ed.undo_len()), (head, undo));
        while !reached.load(Relaxed) {
            assert!(t.elapsed() < Duration::from_secs(60), "the build never got past its commit");
            std::thread::sleep(Duration::from_millis(2));
        }
        let v = crate::shell::tasks_ui::current(&a).expect("the open shows");
        assert_eq!(v.stage, "job.stage.commit");
        crate::shell::tasks_ui::cancel(&mut a);
        go.store(true, Relaxed);
        let ctx = ddc_ui::theme::headless_ctx();
        while a.big.busy() {
            assert!(t.elapsed() < Duration::from_secs(60), "the cancel never ended");
            let _ = ctx.run(egui::RawInput::default(), |c| crate::bigfile::frame(&mut a, c));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()));
        assert_eq!(a.ed.model.content_hash().unwrap(), before);
        assert_eq!((a.ed.model.change_head(), a.ed.undo_len()), (head, undo));
        let _ = std::fs::remove_file(&p);
    }

    /// The file breaks off inside the plan, so nothing after the plan can have set the budget.
    #[test]
    fn the_memory_budget_is_set_before_the_file_is_planned() {
        let p = std::env::temp_dir().join(format!("ddc-imp1-budget-{}.ifczip", std::process::id()));
        std::fs::write(&p, b"PK\x03\x04 broken").unwrap();
        let old = Model::bulk_cache_budget();
        // the least budget there is; only a machine with more free memory than that can tell
        Model::set_bulk_cache_budget(0);
        let least = Model::bulk_cache_budget();
        let r = build_ifc(p.clone(), Arc::new(Mutex::new(None)), &Progress::new());
        let got = Model::bulk_cache_budget();
        Model::set_bulk_cache_budget(old);
        let _ = std::fs::remove_file(&p);
        assert!(r.is_err(), "a broken archive is refused");
        if ddc_io::bridge::limit::memory().is_some_and(|m| m.available / 8 > 2 * least) {
            assert!(got > least, "planned with a budget that was never measured");
        }
    }

    /// Opening a file drops the empty default level; a save must not take that for an edit of the
    /// file's levels, which the patch of the original refuses.
    #[test]
    fn a_file_just_opened_has_no_changed_levels_or_types() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("Its own level", 1.25).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-own-level-{}.ifc", std::process::id()));
        std::fs::write(&p, ddc_io::ifc::export_ifc(&m).unwrap()).unwrap();
        let b = build_ifc(p.clone(), Arc::new(Mutex::new(None)), &Progress::new()).unwrap();
        let _ = std::fs::remove_file(&p);
        let names: Vec<String> = b.model.level_list().unwrap().into_iter().map(|l| l.1).collect();
        assert_eq!(names, ["Its own level"], "the default level went");
        let key = b.model.sources().unwrap().remove(0).source;
        assert_eq!(b.model.shared_rows_changed(&key).unwrap(), Some(false));
        let l = b.model.level_list().unwrap()[0].0;
        b.model.sql().execute("UPDATE level SET elevation=2 WHERE id=?1", [l]).unwrap();
        assert_eq!(b.model.shared_rows_changed(&key).unwrap(), Some(true), "a real edit still counts");
    }

    #[test]
    fn an_imported_model_gets_default_sections_and_elevations() {
        let p = ifc_file("views");
        let b = build_ifc(p.clone(), Arc::new(Mutex::new(None)), &Progress::new()).unwrap();
        let views = b.model.view_defs().unwrap();
        let count = |k| views.iter().filter(|v| v.1.kind == k).count();
        assert_eq!(
            (count(ddc_model::ViewKind::Section), count(ddc_model::ViewKind::Elevation)),
            (2, 4),
            "{views:?}"
        );
        // a second pass adds nothing
        let mut m = b.model;
        assert_eq!(ddc_io::sheets::add_default_views(&mut m).unwrap(), 0);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_cancelled_build_hands_nothing_over() {
        let p = ifc_file("cancel");
        let c = Progress::new();
        c.cancel();
        let r = build_ifc(p.clone(), Arc::new(Mutex::new(None)), &c);
        assert!(r.is_err());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn tidy_drops_the_default_level_when_the_file_brought_levels() {
        let mut m = Model::open(":memory:").unwrap();
        let seeded = Editor::seed_model(&mut m).unwrap();
        assert_eq!(
            tidy(&mut m, seeded),
            Some(seeded),
            "nothing imported: the default stays"
        );
        assert_eq!(m.level_list().unwrap().len(), 1);
    }

    #[test]
    fn cancelled_step_reports_the_marker() {
        let c = Progress::new();
        assert!(step(&c, 1, 2).is_ok());
        c.cancel();
        assert!(matches!(step(&c, 2, 2), Err(ddc_model::Error::Invalid(m)) if m == CANCELLED));
        assert_eq!(check(&c), Err(CANCELLED.to_string()));
    }

    #[test]
    fn worker_build_of_a_cancelled_job_leaves_no_file() {
        // the working file goes with the value, whatever stage the worker stops in
        let shared = Mutex::new(None);
        let path = {
            let (work, model, _) = fresh(&shared).map(|(w, m, l)| (w.unwrap(), m, l)).unwrap();
            let p = work.path().to_path_buf();
            assert!(p.exists());
            drop(model);
            drop(work);
            p
        };
        assert!(!path.exists());
        assert_eq!(shared.lock().unwrap().as_deref(), Some(path.as_path()));
    }
}
