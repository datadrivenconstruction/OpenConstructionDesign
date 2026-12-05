// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exports that read the whole model (glTF, STL, OBJ, STEP, 3MF) off the UI thread. The worker
//! takes a consistent copy of the project, opens it in an editor of its own and writes the file,
//! reporting through the shared [`Progress`]; the status bar and the task card show it with
//! Cancel and Esc. The project itself is only read, so a Cancel leaves it as it was.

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
}

fn temp_copy() -> PathBuf {
    let ns = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("ddc-export-{}-{ns}.ddc", std::process::id()))
}

fn check(c: &Progress) -> Result<(), String> {
    if c.is_cancelled() {
        Err(CANCELLED.to_string())
    } else {
        Ok(())
    }
}

/// Starts `work` on a copy of the project; `finish` gets its result on the UI thread. `file` is
/// the name the card shows. False when another export or a file job runs (the status says so).
pub fn start<T, W, F>(a: &mut EditorApp, file: Option<String>, work: W, finish: F) -> bool
where
    T: Send + 'static,
    W: FnOnce(&mut Editor, &Arc<Progress>) -> Result<T, String> + Send + 'static,
    F: FnOnce(&mut EditorApp, Result<T, String>) + 'static,
{
    if a.export_job.is_some() || a.big.busy() {
        a.ed.status = Some(a.sh.cat.t("job.busy"));
        return false;
    }
    // a file project is copied by the worker; one in memory only this thread can reach
    let (source, temp) = match a.ed.project.work_path() {
        Some(w) => (Some(w.to_path_buf()), None),
        None => {
            let t = temp_copy();
            if let Err(e) = a.ed.model.snapshot_to(&t) {
                ddc_model::remove_db_files(&t);
                a.ed.status = Some(e.to_string());
                return false;
            }
            (None, Some(t))
        }
    };
    let (units, mark) = (crate::units::active_units(), crate::units::ui_decimal_mark());
    let units_ed = a.ed.tool.units;
    let ready = temp.clone();
    #[cfg(test)]
    let go = HOLD.with(|h| h.borrow_mut().take());
    let job = Job::spawn("job.title.export", move |c: &Arc<Progress>| {
        crate::units::set_active_units(units);
        crate::units::set_ui_decimal_mark(mark);
        c.phase("save.stage.snapshot", 0.0, 0.1);
        #[cfg(test)]
        hold(c, go);
        let own = match source {
            Some(src) => {
                let t = temp_copy();
                let m = ddc_model::Model::open_copy(&src.to_string_lossy()).map_err(|e| e.to_string())?;
                let copied = m.snapshot_to(&t).map_err(|e| e.to_string());
                drop(m);
                if let Err(e) = copied {
                    ddc_model::remove_db_files(&t);
                    return Err(e);
                }
                Some(t)
            }
            None => None,
        };
        let path = own.clone().or(ready).ok_or_else(crate::jobs::internal_error)?;
        let out = (|| {
            check(c)?;
            let m = ddc_model::Model::open_copy(&path.to_string_lossy()).map_err(|e| e.to_string())?;
            let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
            ed.replace_model(m).map_err(|e| e.to_string())?;
            ed.set_units(units_ed);
            c.phase("job.stage.meshes", 0.1, 0.85);
            let r = work(&mut ed, c)?;
            c.finish();
            Ok(Box::new(r) as Box<dyn Any + Send>)
        })();
        if let Some(t) = own {
            ddc_model::remove_db_files(&t);
        }
        // a kernel loop that saw the cancel reports it in its own words: still a cancel
        match out {
            Err(_) if c.is_cancelled() => Err(CANCELLED.to_string()),
            out => out,
        }
    });
    let finish: Finish = Box::new(move |a: &mut EditorApp, r: Result<Box<dyn Any + Send>, String>| {
        let r = r.and_then(|v| v.downcast::<T>().map(|v| *v).map_err(|_| crate::jobs::internal_error()));
        finish(a, r);
    });
    a.export_job = Some(ExportJob {
        job,
        finish: Some(finish),
        temp,
        file,
    });
    true
}

#[cfg(test)]
thread_local! {
    /// Test-only: the next export of this thread waits on its worker until the flag is set.
    pub static HOLD: std::cell::RefCell<Option<Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn hold(c: &Progress, go: Option<Arc<std::sync::atomic::AtomicBool>>) {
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

pub fn view(a: &EditorApp) -> Option<JobView> {
    let x = a.export_job.as_ref()?;
    Some(x.job.view(STAGES, x.file.clone()))
}

pub fn cancel(a: &mut EditorApp) {
    if let Some(x) = &a.export_job {
        x.job.cancel();
    }
}

#[cfg(test)]
#[path = "export_job_tests.rs"]
mod tests;
