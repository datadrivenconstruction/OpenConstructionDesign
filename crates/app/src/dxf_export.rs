// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model as one DXF drawing: a plan per level, two sections and the 3D faces. File > Export
//! (`data.export_dxf`), the assistant's `export_dxf` and `ddc open --export dxf` share [`prepare`]
//! and [`Prepared::text`]. In the editor the bodies are gathered on the UI thread (the model
//! lives there) and the drawing is cut and written on a worker; a window shows the phase, the
//! time and Cancel, and nothing is written when the export is cancelled.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ddc_io::meshx::{MeshSet, Units};
use ddc_io::mesh_dxf::DxfOptions;
use ddc_ui::notify::Level;
use web_time::Instant;

use crate::editor::Editor;
use crate::jobs::{Job, JobView, Poll, CANCELLED};
use crate::mesh_io::Report;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// The bodies and the cuts of one export, ready for the worker.
pub struct Prepared {
    set: MeshSet,
    opts: DxfOptions,
    issues: Vec<String>,
}

/// Gathers the bodies of the model (`only`: these element keys) and lays out the cuts.
pub fn prepare(ed: &mut Editor, title: &str, units: Units, only: Option<&HashSet<String>>) -> Result<Prepared, String> {
    let (set, issues) = crate::mesh_io::mesh_set(ed, title, only)?;
    if set.parts.is_empty() {
        return Err(match only {
            Some(_) => "nothing to export: the selection has no 3D body".into(),
            None => "nothing to export: the model has no 3D body".into(),
        });
    }
    let levels: Vec<(String, f64)> =
        ed.model.level_list().map_err(|e| e.to_string())?.into_iter().map(|l| (l.1, l.2)).collect();
    let opts = DxfOptions::standard(&set, &levels, units).with_blocks();
    Ok(Prepared { set, opts, issues })
}

impl Prepared {
    /// The DXF text and what it holds.
    pub fn text(&self) -> Result<(String, Report), String> {
        let (text, st) = ddc_io::mesh_dxf::write_string(&self.set, &self.opts)?;
        let mut issues = self.issues.clone();
        if st.lines == 0 {
            issues.push("no plan or section line: the cuts miss every body".into());
        }
        let r = Report { parts: self.set.parts.len(), triangles: self.set.triangle_count(), issues, ..Report::default() };
        Ok((text, r))
    }

    /// Writes the file whole or not at all; a target held open elsewhere gets a free name beside it.
    pub fn write(&self, path: &Path, cancelled: impl Fn() -> bool) -> Result<Written, String> {
        let (text, report) = self.text()?;
        if cancelled() {
            return Err(CANCELLED.to_string());
        }
        let (path, beside) = crate::dwg_export::put(path, text.as_bytes(), cancelled)?;
        Ok(Written { path, bytes: text.len() as u64, report, beside })
    }
}

/// The file written.
pub struct Written {
    pub path: PathBuf,
    pub bytes: u64,
    pub report: Report,
    pub beside: bool,
}

pub enum End {
    Done(Written),
    Failed(String),
    Cancelled,
}

struct Request {
    title: String,
    units: Units,
    only: Option<HashSet<String>>,
}

enum Stage {
    Gather(Request),
    Write(Job<Written>),
    Ended,
}

pub struct Run {
    stage: Stage,
    path: PathBuf,
    began: Instant,
    cancelling: bool,
    end: Option<End>,
}

impl Run {
    /// The export of the model (`only`: these element keys) to `path`; the bodies are gathered
    /// at the first [`Run::step`], after its window is up.
    pub fn start(title: String, units: Units, only: Option<HashSet<String>>, path: PathBuf) -> Run {
        Run {
            stage: Stage::Gather(Request { title, units, only }),
            path,
            began: Instant::now(),
            cancelling: false,
            end: None,
        }
    }

    pub fn end(&self) -> Option<&End> {
        self.end.as_ref()
    }

    pub fn finished(&self) -> bool {
        self.end.is_some()
    }

    /// Stops at the next check: before the cut, or before the file replaces the old one.
    pub fn cancel(&mut self) {
        self.cancelling = true;
        if let Stage::Write(j) = &self.stage {
            j.cancel();
        }
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancelling && self.end.is_none()
    }

    /// Catalog key of the phase.
    pub fn phase(&self) -> &'static str {
        match &self.stage {
            Stage::Gather(_) => "dxf.stage.gather",
            _ => "dxf.stage.write",
        }
    }

    /// One frame: gathers the bodies once the window has been drawn, then follows the writer.
    pub fn step(&mut self, ed: &mut Editor, shown: bool) {
        if self.end.is_some() {
            return;
        }
        match std::mem::replace(&mut self.stage, Stage::Ended) {
            Stage::Gather(_) if self.cancelling => self.end = Some(End::Cancelled),
            Stage::Gather(r) if !shown => self.stage = Stage::Gather(r),
            Stage::Gather(r) => match prepare(ed, &r.title, r.units, r.only.as_ref()) {
                Ok(p) => self.stage = Stage::Write(spawn_write(p, self.path.clone())),
                Err(e) => self.end = Some(End::Failed(e)),
            },
            Stage::Write(mut j) => match j.poll_finished() {
                Poll::Running => self.stage = Stage::Write(j),
                Poll::Done(w) => self.end = Some(End::Done(w)),
                Poll::Failed(e) => self.end = Some(End::Failed(e)),
                Poll::Cancelled => self.end = Some(End::Cancelled),
            },
            Stage::Ended => {}
        }
    }

    fn view(&self) -> JobView {
        JobView {
            elapsed: self.began.elapsed().as_secs_f64(),
            indeterminate: true,
            cancellable: true,
            cancelling: self.cancelling,
            ..Default::default()
        }
    }
}

fn spawn_write(p: Prepared, path: PathBuf) -> Job<Written> {
    Job::spawn("dxf.title", move |c| {
        c.phase("dxf.stage.write", 0.0, 1.0);
        p.write(&path, || c.is_cancelled())
    })
}

/// How an ended run is told: a toast (it also lands in the status line). Notes go to the log.
fn tell(a: &mut EditorApp, end: &End) {
    let c = &a.sh.cat;
    let (level, text) = match end {
        End::Done(w) => {
            for n in &w.report.issues {
                eprintln!("DXF: {n}");
            }
            let (path, n) = (w.path.display().to_string(), w.report.parts.to_string());
            let mut text = match w.report.issues.first() {
                None => c.tf("dxf.done", &[("path", &path), ("n", &n)]),
                Some(first) => c.tf(
                    "dxf.done_notes",
                    &[("path", &path), ("n", &n), ("w", &w.report.issues.len().to_string()), ("first", first)],
                ),
            };
            if w.beside {
                text = format!("{text} {}", c.t("dwg.beside"));
            }
            (if w.report.issues.is_empty() && !w.beside { Level::Success } else { Level::Warning }, text)
        }
        End::Failed(e) => (Level::Error, c.tf("dxf.failed", &[("error", e)])),
        End::Cancelled => (Level::Info, c.t("dxf.cancelled")),
    };
    a.sh.toasts.push(level, text, None);
}

/// Every frame: the run moves on, and its window shows the phase, the time and Cancel.
pub fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut run) = a.data.dxf.take() else {
        return;
    };
    let shown = a.data.dxf_shown;
    run.step(&mut a.ed, shown);
    a.data.dxf_shown = true;
    match run.end() {
        Some(End::Failed(_)) => {}
        Some(end) => {
            tell(a, end);
            a.data.dxf_shown = false;
            return;
        }
        None => ctx.request_repaint_after(Duration::from_millis(30)),
    }
    let (mut open, mut cancel, mut close) = (true, false, false);
    {
        let (c, th) = (&a.sh.cat, &a.sh.theme);
        kit::Dialog::new("dxf", c.t("dxf.title"), kit::DialogSize::Form)
            .id(egui::Id::new("ddc.dxf"))
            .stable()
            .esc_closes(false)
            .open(&mut open)
            .show(ctx, |ui| match run.end() {
                Some(End::Failed(e)) => {
                    let t = ddc_ui::rtl::display(&c.tf("dxf.failed", &[("error", e)])).into_owned();
                    ui.add(egui::Label::new(egui::RichText::new(t).color(th.c("danger"))).wrap());
                    kit::dialog_footer(ui, |ui| close = kit::primary_click(ui, c.t("load.close"), None));
                }
                _ => {
                    ui.label(egui::RichText::new(ddc_ui::rtl::display(&c.t(run.phase())).into_owned()).strong());
                    ddc_ui::widgets::progress(ui, th, None, "");
                    ui.add_space(ddc_ui::sem::space::XS);
                    let time = crate::shell::load_win::time_text(c, &run.view());
                    ui.label(egui::RichText::new(ddc_ui::rtl::display(&time).into_owned()).color(th.sem().text_secondary));
                    kit::dialog_footer(ui, |ui| {
                        let text = c.t(if run.is_cancelling() { "job.cancelling" } else { "job.cancel" });
                        let off = run.is_cancelling();
                        cancel = ui.add_enabled_ui(!off, |ui| kit::secondary_button(ui, text)).inner.clicked();
                    });
                }
            });
    }
    if cancel || (!open && !run.finished()) {
        run.cancel();
    }
    if close || (!open && run.finished()) {
        a.data.dxf_shown = false;
        return;
    }
    a.data.dxf = Some(run);
}

#[cfg(test)]
#[path = "dxf_export_tests.rs"]
mod tests;
