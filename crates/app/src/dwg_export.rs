// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The project's sheets as one DWG file. One command, `data.export_dwg`, serves File > Export,
//! the sheets window and the assistant's card; `ddc open --export dwg` writes the same bytes
//! (`ddc_io::sheets::model_to_dwg`). The sheets are composed one per frame on the UI thread
//! (the model lives there), the file is built and written on a worker; a window shows the phase,
//! the sheet count, the time and Cancel, and nothing is written when the export is cancelled.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ddc_io::sheets::DwgBuild;
use ddc_model::SheetDef;
use ddc_ui::notify::Level;
use web_time::Instant;

use crate::jobs::{Eta, Job, JobView, Poll, CANCELLED};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// The command File > Export, the sheets window and the assistant's card run.
pub const CMD: &str = "data.export_dwg";

/// Sheet assembly gets this much time per frame, but never less than one sheet.
#[cfg(not(test))]
const STEP_BUDGET: Duration = Duration::from_millis(30);
/// Tests step one sheet at a time, so an edit can land between two sheets.
#[cfg(test)]
const STEP_BUDGET: Duration = Duration::ZERO;
/// Share of the bar the composing phase fills; the write has no known length.
const COMPOSE_SHARE: f32 = 0.9;

/// What the next run of the command exports and where.
#[derive(Default)]
struct Request {
    ids: Option<Vec<i64>>,
    path: Option<PathBuf>,
}

thread_local! {
    static REQUEST: RefCell<Option<Request>> = const { RefCell::new(None) };
}

/// The next `data.export_dwg` writes these sheets (`None`: all, in project order), to `path`
/// (`None`: the person picks the file). The command takes it once.
pub fn request(ids: Option<Vec<i64>>, path: Option<PathBuf>) {
    REQUEST.with(|r| *r.borrow_mut() = Some(Request { ids, path }));
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, command);
}

/// The file written.
pub struct Written {
    pub path: PathBuf,
    pub sheets: usize,
    pub bytes: u64,
    pub notes: Vec<String>,
    /// The wanted file was held open elsewhere: the file is beside it under another name.
    pub beside: bool,
}

pub enum End {
    Done(Written),
    Failed(String),
    Cancelled,
}

enum Stage {
    Compose(DwgBuild),
    Write(Job<Written>),
    Ended,
}

/// The model as it was when the export began: edits made during the build do not reach it.
struct Snap {
    model: ddc_model::Model,
    /// The copy file of the desktop build; the browser holds the copy in memory only.
    _files: Option<Files>,
}

/// The temporary copy; removed when the export ends, also when opening it failed.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let f = self.0.to_string_lossy().into_owned();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{f}{suffix}"));
        }
    }
}

impl Snap {
    fn take(m: &ddc_model::Model) -> Result<Snap, String> {
        if crate::web_files::in_browser() {
            let bytes = m.to_bytes().map_err(|e| e.to_string())?;
            let model = ddc_model::Model::from_bytes(&bytes).map_err(|e| e.to_string())?;
            return Ok(Snap { model, _files: None });
        }
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = ddc_model::temp_dir().join(format!("ddc_dwg_snap_{}_{n}.ddc", ddc_model::process_id()));
        m.backup_to(&file).map_err(|e| e.to_string())?;
        let files = Files(file);
        let model = ddc_model::Model::open_copy(&files.0.to_string_lossy()).map_err(|e| e.to_string())?;
        Ok(Snap { model, _files: Some(files) })
    }
}

pub struct Run {
    snap: Snap,
    stage: Stage,
    path: PathBuf,
    began: Instant,
    eta: Eta,
    cancelling: bool,
    end: Option<End>,
}

impl Run {
    pub fn start(m: &ddc_model::Model, sheets: Vec<(i64, SheetDef)>, path: PathBuf) -> Result<Run, String> {
        if sheets.is_empty() {
            return Err(ddc_io::sheets::NO_SHEET.into());
        }
        let snap = Snap::take(m)?;
        let build = DwgBuild::new(&snap.model, sheets)?;
        Ok(Run {
            snap,
            stage: Stage::Compose(build),
            path,
            began: Instant::now(),
            eta: Eta::default(),
            cancelling: false,
            end: None,
        })
    }

    /// Headings and schedules of the project (default: English words and no tables).
    pub fn in_words(mut self, words: ddc_io::sheets::Words, tables: std::collections::HashMap<String, ddc_io::sheets::Table>) -> Run {
        self.stage = match self.stage {
            Stage::Compose(b) => Stage::Compose(b.in_words(words, tables)),
            other => other,
        };
        self
    }

    /// Captions and level marks in these units (default metric).
    pub fn in_units(mut self, units: ddc_io::sheets::LengthUnits) -> Run {
        self.stage = match self.stage {
            Stage::Compose(b) => Stage::Compose(b.in_units(units)),
            other => other,
        };
        self
    }

    pub fn end(&self) -> Option<&End> {
        self.end.as_ref()
    }

    pub fn finished(&self) -> bool {
        self.end.is_some()
    }

    /// Stops at the next check: between two sheets, or before the file replaces the old one.
    pub fn cancel(&mut self) {
        self.cancelling = true;
        if let Stage::Write(j) = &self.stage {
            j.cancel();
        }
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancelling && self.end.is_none()
    }

    /// Catalog key of the phase, and the bar: `None` while the length is unknown.
    pub fn phase(&self) -> (&'static str, Option<f32>) {
        match &self.stage {
            Stage::Compose(b) => ("dwg.stage.compose", Some(b.composed() as f32 / b.total().max(1) as f32 * COMPOSE_SHARE)),
            _ => ("dwg.stage.write", None),
        }
    }

    /// (sheets composed, all sheets, the sheet being composed).
    pub fn count(&self) -> (usize, usize, String) {
        match &self.stage {
            Stage::Compose(b) => (b.composed(), b.total(), b.next_label().unwrap_or_default()),
            _ => (0, 0, String::new()),
        }
    }

    /// One frame of work: composes sheets until the frame budget is spent, then follows the writer.
    pub fn step(&mut self) {
        if self.end.is_some() {
            return;
        }
        match std::mem::replace(&mut self.stage, Stage::Ended) {
            Stage::Compose(mut b) => {
                if self.cancelling {
                    self.end = Some(End::Cancelled);
                    return;
                }
                let t0 = Instant::now();
                loop {
                    match b.step(&self.snap.model) {
                        Err(e) => {
                            self.end = Some(End::Failed(e));
                            return;
                        }
                        Ok(true) => {
                            self.eta = Eta::default();
                            if crate::web_files::in_browser() {
                                self.end = Some(match handed_over(b, &self.path) {
                                    Ok(w) => End::Done(w),
                                    Err(e) => End::Failed(e),
                                });
                                return;
                            }
                            self.stage = Stage::Write(spawn_write(b, self.path.clone()));
                            return;
                        }
                        Ok(false) if t0.elapsed() >= STEP_BUDGET => break,
                        Ok(false) => {}
                    }
                }
                let part = b.composed() as f32 / b.total().max(1) as f32;
                self.eta.push(self.began.elapsed().as_secs_f64(), part);
                self.stage = Stage::Compose(b);
            }
            Stage::Write(mut j) => {
                // a file already moved into place counts even if Cancel came a moment later
                match j.poll_finished() {
                    Poll::Running => self.stage = Stage::Write(j),
                    Poll::Done(w) => self.end = Some(End::Done(w)),
                    Poll::Failed(e) => self.end = Some(End::Failed(e)),
                    Poll::Cancelled => self.end = Some(End::Cancelled),
                }
            }
            Stage::Ended => {}
        }
    }

    /// The numbers the shared time line reads.
    fn view(&self) -> JobView {
        let fraction = self.phase().1;
        let elapsed = self.began.elapsed().as_secs_f64();
        JobView {
            elapsed,
            eta: fraction.filter(|f| *f >= 0.1).and_then(|_| self.eta.left()),
            fraction: fraction.unwrap_or_default(),
            indeterminate: fraction.is_none(),
            cancellable: true,
            cancelling: self.cancelling,
            ..Default::default()
        }
    }
}

/// The browser has no disk: the file is built here and handed to the page as a download.
fn handed_over(b: DwgBuild, name: &Path) -> Result<Written, String> {
    let f = b.finish()?;
    let shown = name.file_name().map_or_else(|| "export.dwg".into(), |n| n.to_string_lossy().into_owned());
    crate::web_files::download(&shown, &f.bytes)?;
    Ok(Written { path: PathBuf::from(shown), sheets: f.sheets, bytes: f.bytes.len() as u64, notes: f.notes, beside: false })
}

fn spawn_write(b: DwgBuild, path: PathBuf) -> Job<Written> {
    Job::spawn("dwg.title", move |c| {
        c.phase("dwg.stage.write", 0.0, 1.0);
        let f = b.finish()?;
        if c.is_cancelled() {
            return Err(CANCELLED.to_string());
        }
        let bytes = f.bytes.len() as u64;
        let (path, beside) = put(&path, &f.bytes, || c.is_cancelled())?;
        Ok(Written { path, sheets: f.sheets, bytes, notes: f.notes, beside })
    })
}

/// A name next to `target` that is free.
fn free_name(target: &Path) -> PathBuf {
    let stem = target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|k| target.with_file_name(format!("{stem}-{k}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| target.to_path_buf())
}

/// The file appears whole or not at all: written beside the target, then renamed. A target held
/// open by a CAD viewer keeps its content and the new file goes under a free name (`true`).
pub fn put(target: &Path, bytes: &[u8], cancelled: impl Fn() -> bool) -> Result<(PathBuf, bool), String> {
    let name = target.file_name().map_or_else(|| "export".into(), |n| n.to_string_lossy());
    let tmp = target.with_file_name(format!(".{name}.{}.tmp", ddc_model::process_id()));
    let staged = std::fs::write(&tmp, bytes).map_err(|e| e.to_string());
    let moved = staged.and_then(|()| {
        if cancelled() {
            return Err(CANCELLED.to_string());
        }
        let Err(first) = std::fs::rename(&tmp, target) else {
            return Ok((target.to_path_buf(), false));
        };
        if !target.is_dir() {
            let other = free_name(target);
            if std::fs::rename(&tmp, &other).is_ok() {
                return Ok((other, true));
            }
        }
        Err(format!("{}: {first}", target.display()))
    });
    if moved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    moved
}

fn with_ext(p: PathBuf) -> PathBuf {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dwg")) {
        return p;
    }
    let mut s = p.into_os_string();
    s.push(".dwg");
    s.into()
}

/// The command: starts the run for the requested sheets (all by default).
fn command(a: &mut EditorApp) {
    let req = REQUEST.with(|r| r.borrow_mut().take()).unwrap_or_default();
    if a.data.dwg.is_some() {
        // one export at a time: its window is up
        return;
    }
    let all = a.ed.model.sheets().unwrap_or_default();
    let sheets: Vec<_> = match &req.ids {
        Some(ids) => all.into_iter().filter(|(i, _)| ids.contains(i)).collect(),
        None => all,
    };
    if sheets.is_empty() {
        let m = a.sh.cat.t("shv.the_project_has_no_sheets");
        a.sh.toasts.push(Level::Warning, m, None);
        return;
    }
    let path = match req.path {
        Some(p) => with_ext(p),
        None if crate::web_files::in_browser() => PathBuf::from(crate::web_files::file_name(a, "dwg")),
        None => {
            let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
            let stem = crate::data_ui::safe_stem(&name);
            let Some(p) = crate::file_pick::Dlg::new()
                .set_title(a.sh.cat.t("dwg.title"))
                .add_filter("DWG", &["dwg"])
                .set_file_name(format!("{stem}.dwg"))
                .save_file()
            else {
                return;
            };
            with_ext(p)
        }
    };
    let ids: Vec<i64> = sheets.iter().map(|s| s.0).collect();
    let (words, tables) = crate::sheet_view::dwg_words(&a.ed, &ids);
    match Run::start(&a.ed.model, sheets, path) {
        Ok(run) => a.data.dwg = Some(run.in_units(crate::sheet_view::lu(a.ed.tool.units)).in_words(words, tables)),
        Err(e) => {
            let m = a.sh.cat.tf("dwg.failed", &[("error", &e)]);
            a.sh.toasts.push(Level::Error, m, None);
        }
    }
}

/// How an ended run is told: a toast (it also lands in the status line). Notes go to the log.
fn tell(a: &mut EditorApp, end: &End) {
    let c = &a.sh.cat;
    let (level, text) = match end {
        End::Done(w) => {
            for n in &w.notes {
                eprintln!("DWG: {n}");
            }
            let (path, n) = (w.path.display().to_string(), w.sheets.to_string());
            let mut text = match w.notes.first() {
                None => c.tf("dwg.done", &[("path", &path), ("n", &n)]),
                Some(first) => c.tf(
                    "dwg.done_notes",
                    &[("path", &path), ("n", &n), ("w", &w.notes.len().to_string()), ("first", first)],
                ),
            };
            if w.beside {
                text = format!("{text} {}", c.t("dwg.beside"));
            }
            (if w.notes.is_empty() && !w.beside { Level::Success } else { Level::Warning }, text)
        }
        End::Failed(e) => (Level::Error, c.tf("dwg.failed", &[("error", e)])),
        End::Cancelled => (Level::Info, c.t("dwg.cancelled")),
    };
    a.sh.toasts.push(level, text, None);
}

/// Every frame: the run moves on, and its window shows the phase, count, time and Cancel.
pub fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut run) = a.data.dwg.take() else {
        return;
    };
    run.step();
    match run.end() {
        Some(End::Failed(_)) => {}
        Some(end) => {
            tell(a, end);
            return;
        }
        None => ctx.request_repaint_after(Duration::from_millis(30)),
    }
    let (mut open, mut cancel, mut close) = (true, false, false);
    {
        let (c, th) = (&a.sh.cat, &a.sh.theme);
        kit::Dialog::new("dwg", c.t("dwg.title"), kit::DialogSize::Form)
            .id(egui::Id::new("ddc.dwg"))
            .stable()
            .esc_closes(false)
            .open(&mut open)
            .show(ctx, |ui| match run.end() {
                Some(End::Failed(e)) => {
                    ui.add(egui::Label::new(egui::RichText::new(ddc_ui::rtl::display(&c.tf("dwg.failed", &[("error", e)])).into_owned()).color(th.c("danger"))).wrap());
                    kit::dialog_footer(ui, |ui| close = kit::primary_click(ui, c.t("load.close"), None));
                }
                _ => {
                    let (key, part) = run.phase();
                    ui.label(egui::RichText::new(ddc_ui::rtl::display(&c.t(key)).into_owned()).strong());
                    let (n, of, sheet) = run.count();
                    let label = if of > 0 {
                        c.tf("dwg.progress", &[("n", &(n + 1).min(of).to_string()), ("of", &of.to_string()), ("sheet", &sheet)])
                    } else {
                        String::new()
                    };
                    ddc_ui::widgets::progress(ui, th, part, &label);
                    ui.add_space(ddc_ui::sem::space::XS);
                    let time = crate::shell::load_win::time_text(c, &run.view());
                    ui.label(egui::RichText::new(ddc_ui::rtl::display(&time).into_owned()).color(th.sem().text_secondary));
                    kit::dialog_footer(ui, |ui| {
                        let text = c.t(if run.is_cancelling() { "job.cancelling" } else { "job.cancel" });
                        let off = run.is_cancelling();
                        cancel = crate::off_why::gate(ui, !off, "busy", |ui| kit::secondary_button(ui, text)).inner.clicked();
                    });
                }
            });
    }
    if cancel || (!open && !run.finished()) {
        run.cancel();
    }
    if close || (!open && run.finished()) {
        return;
    }
    a.data.dwg = Some(run);
}

#[cfg(test)]
#[path = "dwg_export_tests.rs"]
mod tests;
