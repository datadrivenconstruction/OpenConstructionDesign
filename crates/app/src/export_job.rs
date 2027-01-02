// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work that reads the whole model off the UI thread: exports (glTF, STL, OBJ, STEP, 3MF), the
//! drawing set's layout, a BCF read. [`start_copy`] gives the worker a consistent copy of the
//! project in an editor of its own; [`start_plain`] runs work that needs no model. Both report
//! through the shared [`Progress`]; the status bar and the task card show them with Cancel and
//! Esc, and the result comes back to the UI thread. The project is only read meanwhile, so a
//! Cancel leaves it as it was.

use crate::jobs::LocalFuture;
use ddc_ui::i18n::Catalog;
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::editor::Editor;
use crate::jobs::{Job, JobView, Poll, Progress, CANCELLED};
use crate::shell::EditorApp;

/// Stages of an export in the task card.
pub const STAGES: &[&str] = &["save.stage.snapshot", "job.stage.meshes", "save.stage.write"];

type Finish = Box<dyn FnOnce(&mut EditorApp, Result<Box<dyn Any + Send>, String>)>;

/// The export running now (one at a time).
pub struct ExportJob {
    job: Job<Box<dyn Any + Send>>,
    finish: Option<Finish>,
    /// Copy of an in-memory project taken on the UI thread, removed when the job leaves.
    temp: Option<PathBuf>,
    file: Option<String>,
    stages: &'static [&'static str],
    /// `project_id` at the start: a result goes only into that project.
    of: u64,
    /// The result goes into the project; a file export does not and is finished anyway.
    writes: bool,
}

fn temp_copy() -> PathBuf {
    let ns = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    // the counter keeps two copies made in the same clock tick apart
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ddc_model::temp_dir().join(format!("ddc-export-{}-{ns}-{n}.ddc", ddc_model::process_id()))
}

/// Snapshot into `t`; Windows may still hold the file for a moment (virus scan, a handle just closed).
fn snapshot_retry(m: &ddc_model::Model, t: &std::path::Path) -> Result<(), String> {
    let mut r = m.snapshot_to(t).map_err(|e| e.to_string());
    for _ in 0..5 {
        if r.is_ok() || !cfg!(windows) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        ddc_model::remove_db_files(t);
        r = m.snapshot_to(t).map_err(|e| e.to_string());
    }
    r
}

/// Where the worker's copy comes from.
enum Src {
    /// The project's working file, copied by the worker.
    #[allow(dead_code)]
    File(PathBuf),
    /// A snapshot this thread took of a project in memory.
    #[allow(dead_code)]
    Temp(PathBuf),
    /// The model as bytes (the browser).
    #[allow(dead_code)]
    Bytes(Vec<u8>),
}

/// A project file a worker may copy: kept on disk until it has.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum Kept {
    Work(Arc<crate::project::WorkFile>),
    /// A copy of a project in memory, removed after use.
    Temp(PathBuf),
}

#[cfg(not(target_arch = "wasm32"))]
impl Kept {
    pub(crate) fn in_memory(m: &ddc_model::Model) -> Result<Self, String> {
        let t = temp_copy();
        match snapshot_retry(m, &t) {
            Ok(()) => Ok(Kept::Temp(t)),
            Err(e) => {
                ddc_model::remove_db_files(&t);
                Err(e)
            }
        }
    }
}

/// `f` on an editor of this thread's own copy of the project. For workers.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_copy<R>(
    src: Kept,
    units: crate::units::Units,
    c: &Progress,
    f: impl FnOnce(&Editor) -> R,
) -> Result<R, String> {
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            ddc_model::remove_db_files(&self.0);
        }
    }
    let t = match src {
        Kept::Temp(t) => Gone(t),
        Kept::Work(w) => {
            let t = Gone(temp_copy());
            let m = ddc_model::Model::open_copy(&w.path().to_string_lossy()).map_err(|e| e.to_string())?;
            snapshot_retry(&m, &t.0)?;
            t
        }
    };
    check(&c)?;
    let m = ddc_model::Model::open_copy(&t.0.to_string_lossy()).map_err(|e| e.to_string())?;
    let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
    ed.replace_model(m).map_err(|e| e.to_string())?;
    ed.set_units(units);
    check(&c)?;
    Ok(f(&ed))
}

fn check(c: &Progress) -> Result<(), String> {
    if c.is_cancelled() {
        Err(CANCELLED.to_string())
    } else {
        Ok(())
    }
}

/// An export: [`start_copy`] with the export's title and stages.
pub fn start<T, W, F>(a: &mut EditorApp, file: Option<String>, work: W, finish: F) -> bool
where
    T: Send + 'static,
    W: FnOnce(&mut Editor, &Arc<Progress>) -> Result<T, String> + Send + 'static,
    F: FnOnce(&mut EditorApp, Result<T, String>) + 'static,
{
    start_copy(a, "job.title.export", STAGES, file, work, finish)
}

fn refused(a: &mut EditorApp) -> bool {
    let busy = a.export_job.is_some() || a.big.busy();
    if busy {
        a.ed.status = Some(a.sh.cat.t("job.busy"));
    }
    busy
}

/// Starts `work` on a copy of the project; `finish` gets its result on the UI thread. `title` and
/// `stages` are catalog keys: the copy is the first stage, `work` runs in the second. `file` is
/// the name the card shows. False when another such job or a file job runs (the status says so).
pub fn start_copy<T, W, F>(
    a: &mut EditorApp,
    title: &'static str,
    stages: &'static [&'static str],
    file: Option<String>,
    work: W,
    finish: F,
) -> bool
where
    T: Send + 'static,
    W: FnOnce(&mut Editor, &Arc<Progress>) -> Result<T, String> + Send + 'static,
    F: FnOnce(&mut EditorApp, Result<T, String>) + 'static,
{
    start_copy_steps(a, title, stages, file, move |mut ed, c| Box::pin(async move { work(&mut ed, &c) }), finish)
}

/// [`start_copy`] for work in steps, see [`copy_job_steps`].
pub fn start_copy_steps<T, W, F>(
    a: &mut EditorApp,
    title: &'static str,
    stages: &'static [&'static str],
    file: Option<String>,
    work: W,
    finish: F,
) -> bool
where
    T: Send + 'static,
    W: FnOnce(Editor, Arc<Progress>) -> LocalFuture<T> + Send + 'static,
    F: FnOnce(&mut EditorApp, Result<T, String>) + 'static,
{
    if refused(a) {
        return false;
    }
    let work = move |ed: Editor, c: Arc<Progress>| -> LocalFuture<Box<dyn Any + Send>> {
        let out = work(ed, c);
        Box::pin(async move { out.await.map(|v| Box::new(v) as Box<dyn Any + Send>) })
    };
    let job = match copy_job_steps(a, title, stages, work) {
        Ok(j) => j,
        Err(e) => {
            a.ed.status = Some(e);
            return false;
        }
    };
    keep(a, job, finish, None, file, stages);
    true
}

/// A job on a consistent copy of the project in an editor of its own, without the shared slot:
/// for a caller that keeps its own job (the drawing set preview, the ERP check). The copy is
/// the first stage, `work` runs in the second; the worker removes the copy when it ends.
pub fn copy_job<T, W>(a: &EditorApp, title: &'static str, stages: &'static [&'static str], work: W) -> Result<Job<T>, String>
where
    T: Send + 'static,
    W: FnOnce(&mut Editor, &Arc<Progress>) -> Result<T, String> + Send + 'static,
{
    copy_job_steps(a, title, stages, move |mut ed, c| Box::pin(async move { work(&mut ed, &c) }))
}

/// [`copy_job`] for work in steps: `work` owns the copy and may give the frame back.
pub fn copy_job_steps<T, W>(a: &EditorApp, title: &'static str, stages: &'static [&'static str], work: W) -> Result<Job<T>, String>
where
    T: Send + 'static,
    W: FnOnce(Editor, Arc<Progress>) -> LocalFuture<T> + Send + 'static,
{
    let (first, during) = (stages[0], stages.get(1).copied().unwrap_or("job.stage.kernel"));
    // a file project is copied by the worker; one in memory only this thread can reach
    #[cfg(not(target_arch = "wasm32"))]
    let src = match a.ed.project.work_path() {
        Some(w) => Src::File(w.to_path_buf()),
        None => {
            let t = temp_copy();
            if let Err(e) = snapshot_retry(&a.ed.model, &t) {
                ddc_model::remove_db_files(&t);
                return Err(e);
            }
            Src::Temp(t)
        }
    };
    // the browser has no files: the model goes over as bytes, read on the job's own frame
    #[cfg(target_arch = "wasm32")]
    let src = Src::Bytes(a.ed.model.to_bytes().map_err(|e| e.to_string())?);
    let look = crate::units::Look::now();
    let units_ed = a.ed.tool.units;
    let held = a.ed.project.work_hold();
    #[cfg(test)]
    let go = HOLD.with(|h| h.borrow_mut().take());
    let job = Job::spawn_local(title, move |c: Arc<Progress>| Box::pin(Looked(look, Box::pin(async move {
        let _held = held;
        c.phase(first, 0.0, 0.1);
        #[cfg(test)]
        hold(&c, go);
        let mut gone: Vec<PathBuf> = vec![];
        let out: Result<T, String> = async {
            let m = match src {
                Src::File(f) => {
                    let t = temp_copy();
                    gone.push(t.clone());
                    let m = ddc_model::Model::open_copy(&f.to_string_lossy()).map_err(|e| e.to_string())?;
                    snapshot_retry(&m, &t)?;
                    drop(m);
                    check(&c)?;
                    ddc_model::Model::open_copy(&t.to_string_lossy())
                }
                Src::Temp(t) => {
                    gone.push(t.clone());
                    check(&c)?;
                    ddc_model::Model::open_copy(&t.to_string_lossy())
                }
                Src::Bytes(b) => {
                    check(&c)?;
                    ddc_model::Model::from_bytes(&b)
                }
            }
            .map_err(|e| e.to_string())?;
            let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
            ed.replace_model(m).map_err(|e| e.to_string())?;
            ed.set_units(units_ed);
            c.phase(during, 0.1, 0.85);
            let r = work(ed, c.clone()).await?;
            c.finish();
            Ok(r)
        }
        .await;
        for t in gone {
            ddc_model::remove_db_files(&t);
        }
        // a kernel loop that saw the cancel reports it in its own words: still a cancel
        match out {
            Err(_) if c.is_cancelled() => Err(CANCELLED.to_string()),
            out => out,
        }
    }))));
    Ok(job)
}

fn keep<T: 'static>(
    a: &mut EditorApp,
    job: Job<Box<dyn Any + Send>>,
    finish: impl FnOnce(&mut EditorApp, Result<T, String>) + 'static,
    temp: Option<PathBuf>,
    file: Option<String>,
    stages: &'static [&'static str],
) {
    let finish: Finish = Box::new(move |a: &mut EditorApp, r: Result<Box<dyn Any + Send>, String>| {
        let r = r.and_then(|v| v.downcast::<T>().map(|v| *v).map_err(|_| crate::jobs::internal_error()));
        finish(a, r);
    });
    a.export_job = Some(ExportJob {
        of: a.ed.project_id(),
        writes: false,
        job,
        finish: Some(finish),
        temp,
        file,
        stages,
    });
}

/// Starts `work`, which needs no model (a file read and parsed); `finish` gets its result on
/// the UI thread. Same refusals as [`start_copy`].
pub fn start_plain<T, W, F>(
    a: &mut EditorApp,
    title: &'static str,
    stages: &'static [&'static str],
    file: Option<String>,
    work: W,
    finish: F,
) -> bool
where
    T: Send + 'static,
    W: FnOnce(&Arc<Progress>) -> Result<T, String> + Send + 'static,
    F: FnOnce(&mut EditorApp, Result<T, String>) + 'static,
{
    if refused(a) {
        return false;
    }
    #[cfg(test)]
    let go = HOLD.with(|h| h.borrow_mut().take());
    let job = Job::spawn(title, move |c: &Arc<Progress>| {
        c.phase(stages[0], 0.0, 1.0);
        #[cfg(test)]
        hold(c, go);
        check(&c)?;
        let r = work(c);
        match r {
            Err(_) if c.is_cancelled() => Err(CANCELLED.to_string()),
            Ok(v) => {
                c.finish();
                Ok(Box::new(v) as Box<dyn Any + Send>)
            }
            Err(e) => Err(e),
        }
    });
    keep(a, job, finish, None, file, stages);
    true
}

#[cfg(test)]
thread_local! {
    /// Test-only: the next export of this thread waits on its worker until the flag is set.
    pub static HOLD: std::cell::RefCell<Option<Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn hold(c: &Progress, go: Option<Arc<std::sync::atomic::AtomicBool>>) {
    while let Some(g) = &go {
        if g.load(std::sync::atomic::Ordering::Relaxed) || c.is_cancelled() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Pictures (`task-demo export` of ui-shot): a glTF export building its levels at a steady
/// pace until Cancel, its card open at once.
pub fn demo(a: &mut EditorApp, file: &str) {
    a.chrome.tasks.expanded = true;
    start(
        a,
        Some(file.to_string()),
        |_ed: &mut Editor, c: &Arc<Progress>| -> Result<(), String> {
            c.set_total(12);
            c.set_detail("Level 3");
            let mut done = 3;
            while !c.is_cancelled() {
                c.set(done.min(11));
                done += 1;
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            Err(CANCELLED.to_string())
        },
        |_a: &mut EditorApp, _r: Result<(), String>| {},
    );
}

/// Stages of a file written from a copy of the project.
pub const FILE_STAGES: &[&str] = &["save.stage.snapshot", "save.stage.write"];

/// Writes `path` on a worker from a copy of the project: the card shows the file, `total` rows or
/// items and the time; Cancel keeps what stood at `path`.
pub(crate) fn start_file(
    a: &mut EditorApp,
    path: PathBuf,
    total: usize,
    work: impl FnOnce(&mut Editor, &Arc<Progress>, &Path) -> Result<(), String> + Send + 'static,
    done: impl FnOnce(&mut EditorApp, Result<(), String>) + 'static,
) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    start_copy(
        a,
        "job.title.export",
        FILE_STAGES,
        name,
        move |ed, c| {
            c.set_total(total as u64);
            write_beside(&path, Some(c), |to| work(ed, c, to))?;
            c.set(total as u64);
            Ok(())
        },
        done,
    )
}

/// How long a finished file waits for another program to let go of the one it replaces.
const PLACE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Writes through a folder beside `dest`: `write` gets `dest`'s name inside it, and what it wrote
/// moves over only when it ends well and `ctl` was not cancelled meanwhile. A cancelled or failed
/// export leaves no new file and keeps the old one as it was.
pub(crate) fn write_beside<R>(
    dest: &Path,
    ctl: Option<&Progress>,
    write: impl FnOnce(&Path) -> Result<R, String>,
) -> Result<R, String> {
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = dest.file_name().ok_or_else(|| format!("{}: no file name", dest.display()))?;
    let into = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let folder = Folder(into.join(format!(".ddc-export-{}-{n}", ddc_model::process_id())));
    std::fs::create_dir(&folder.0).map_err(|e| format!("{}: {e}", into.display()))?;
    let out = write(&folder.0.join(name))?;
    if ctl.is_some_and(|c| c.is_cancelled()) {
        return Err(CANCELLED.to_string());
    }
    let written = std::fs::read_dir(&folder.0).map_err(|e| e.to_string())?;
    for f in written {
        let f = f.map_err(|e| e.to_string())?;
        let to = into.join(f.file_name());
        ddc_model::replace_file(&f.path(), &to, PLACE_WAIT, &mut |_, _| Ok(()))
            .map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(out)
}

/// Says that a job's result was not applied.
pub(crate) fn say_stale(a: &mut EditorApp) {
    let text = a.sh.cat.t("job.stale");
    a.sh.toasts.push(ddc_ui::notify::Level::Warning, text.clone(), None);
    a.ed.status = Some(text);
}

/// Says that the job just `started` writes its result into the project; returns `started`.
pub(crate) fn writes_project(a: &mut EditorApp, started: bool) -> bool {
    if let (true, Some(x)) = (started, a.export_job.as_mut()) {
        x.writes = true;
    }
    started
}

/// Stops and drops a job that writes into the project if another one is open now.
pub(crate) fn project_changed(a: &mut EditorApp) {
    if a.export_job.as_ref().is_none_or(|x| !x.writes || x.of == a.ed.project_id()) {
        return;
    }
    let Some(x) = a.export_job.take() else {
        return;
    };
    x.job.cancel();
    if let Some(t) = &x.temp {
        ddc_model::remove_db_files(t);
    }
    say_stale(a);
}

/// Per frame: finishes an export that left its worker.
pub fn pump(a: &mut EditorApp) {
    project_changed(a);
    let Some(x) = a.export_job.as_mut() else {
        return;
    };
    // a file already written is reported even when Cancel came too late to stop it
    let r = match x.job.poll_finished() {
        Poll::Running => return,
        Poll::Done(v) => Some(Ok(v)),
        Poll::Failed(e) => Some(Err(e)),
        Poll::Cancelled => None,
    };
    let Some(mut x) = a.export_job.take() else {
        return;
    };
    if let Some(t) = x.temp.take() {
        ddc_model::remove_db_files(&t);
    }
    match (r, x.finish.take()) {
        (Some(r), Some(f)) => f(a, r),
        _ => a.ed.status = Some(a.sh.cat.t("job.cancelled")),
    }
}

/// A job with this title runs.
pub fn runs(a: &EditorApp, title: &str) -> bool {
    a.export_job.as_ref().is_some_and(|x| x.job.title == title)
}

pub fn view(a: &EditorApp) -> Option<JobView> {
    let x = a.export_job.as_ref()?;
    Some(x.job.view(x.stages, x.file.clone()))
}

pub fn cancel(a: &mut EditorApp) {
    if let Some(x) = &a.export_job {
        x.job.cancel();
    }
}

/// A table's name in the interface language, else as it is.
pub(crate) fn kind_word(cat: &Catalog, table: &str) -> String {
    let key = format!("view_gfx.cat.{}", table.replace(' ', "_"));
    let said = cat.t(&key);
    if said == key {
        table.to_string()
    } else {
        said
    }
}

/// A writer's line on something left out, in the interface language; any other line as it is.
/// The writers' lines stay English: reports, the command line and [`left_out`] read them.
pub(crate) fn in_words(cat: &Catalog, line: &str) -> String {
    let what = |key: &str, what: String| cat.tf(key, &[("what", &what)]);
    if let Some((n, kind)) = line.strip_suffix(" element(s) are left out of the IFC file").and_then(|s| s.split_once(' ')) {
        return what("data_export.left.items", format!("{} \u{d7} {n}", kind_word(cat, kind)));
    }
    let cut = line
        .split_once("the cut by a joined element is left out: ")
        .or_else(|| line.split_once("the change of a cut by a joined element is left out: "));
    if let Some((head, ids)) = cut {
        if let Some((_, kind)) = head.split_once(" element(s) ").and_then(|(s, _)| s.split_once(' ')) {
            return what("data_export.left.cut", format!("{} {ids}", kind_word(cat, kind)));
        }
    }
    if let Some(n) = line.strip_suffix(" reinforcement set(s) are left out: IFC carries them") {
        return cat.tf("data_export.left.rebar", &[("n", n)]);
    }
    if let Some((id, _)) = line.strip_prefix("solid ").and_then(|s| s.split_once(": ")) {
        if id.parse::<i64>().is_ok() {
            return what("data_export.left.items", format!("{} {id}", kind_word(cat, "solid")));
        }
    }
    if let Some((name, _)) = line.split_once(": not watertight (") {
        return what("data_export.left.open", name.to_string());
    }
    line.to_string()
}

/// The first of what a finished export left out, short enough for the status line.
pub(crate) fn named(cat: &Catalog, items: &[String]) -> String {
    const SHOWN: usize = 2;
    let first = items.iter().take(SHOWN).map(|l| in_words(cat, l)).collect::<Vec<_>>().join("; ");
    match items.len().saturating_sub(SHOWN) {
        0 => first,
        more => format!("{first} (+{more})"),
    }
}

/// The writer's warnings that say part of the model is not in the file.
pub(crate) fn left_out(warnings: &[String]) -> Vec<String> {
    warnings.iter().filter(|w| w.contains("left out")).cloned().collect()
}

/// Puts the names after the outcome already on the status line.
pub(crate) fn say_named(status: &mut Option<String>, cat: &Catalog, items: &[String]) {
    if !items.is_empty() {
        say_also(status, &named(cat, items));
    }
}

/// One more sentence on the status line.
pub(crate) fn say_also(status: &mut Option<String>, more: &str) {
    if let Some(said) = status.as_mut() {
        said.push_str(" \u{b7} ");
        said.push_str(more);
    }
}

/// The note that the linked models switched on in the project are not in a model file.
pub(crate) fn links_note(cat: &Catalog, m: &ddc_model::Model) -> Option<String> {
    let names: Vec<String> = m.links().ok()?.into_iter().filter(|l| l.visible).map(|l| l.name).collect();
    let more = if names.len() > 3 { ", ..." } else { "" };
    let list = format!("{}{more}", names[..names.len().min(3)].join(", "));
    (!names.is_empty()).then(|| cat.tf("data_export.links_left", &[("names", &list)]))
}

#[cfg(test)]
#[path = "export_job_tests.rs"]
mod tests;

/// The job's units and number format, entered for each poll and left again, so that in the
/// browser the frames in between keep their own.
struct Looked<T>(crate::units::Look, LocalFuture<T>);

impl<T> std::future::Future for Looked<T> {
    type Output = Result<T, String>;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        let _look = self.0.enter();
        self.1.as_mut().poll(cx)
    }
}
