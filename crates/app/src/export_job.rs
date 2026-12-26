// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work that reads the whole model off the UI thread: exports (glTF, STL, OBJ, STEP, 3MF), the
//! drawing set's layout, a BCF read. [`start_copy`] gives the worker a consistent copy of the
//! project in an editor of its own; [`start_plain`] runs work that needs no model. Both report
//! through the shared [`Progress`]; the status bar and the task card show them with Cancel and
//! Esc, and the result comes back to the UI thread. The project is only read meanwhile, so a
//! Cancel leaves it as it was.

use crate::jobs::LocalFuture;
use std::any::Any;
use std::path::PathBuf;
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

/// Per frame: finishes an export that left its worker.
pub fn pump(a: &mut EditorApp) {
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
