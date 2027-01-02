// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ERP page: the second page of the right dock. It shows what is ready for the ERP, what is
//! missing, what changed and what would be sent. It opens no window of its own, so it covers nothing.
//! Checking works in every build; sending needs the `link` feature and two presses.

pub mod changes;
pub mod mark;
pub mod page;
pub mod ready;

#[cfg(test)]
mod tests;

use crate::fault::Said as _;
use crate::jobs::{Job, Poll};

use ddc_model::ElKey;

use crate::project::{stand, Stand};
use crate::shell::EditorApp;
use changes::Changes;
use ready::Report;

pub const CMD_PANEL: &str = "erp.panel";
pub const CMD_CHECK: &str = "erp.check";
/// A model up to this size is checked when the page opens; a bigger one on a press.
const AUTO_MAX: i64 = 4 << 20;

type Known = std::collections::HashMap<ElKey, String>;

struct Outcome {
    report: Report,
    /// Against the last package kept on this computer; `None`: there is none.
    changed: Option<Changes>,
    /// The thread that serialised the model.
    #[cfg(test)]
    serialised_on: Option<std::thread::ThreadId>,
}

#[derive(Default)]
pub struct State {
    /// The right dock shows this page instead of Properties; for this session only.
    pub shown: bool,
    pub report: Option<Report>,
    pub changed: Option<Changes>,
    pub failed: Option<String>,
    /// The model state the report was made from, and the state now.
    at: Option<Stand>,
    now: Option<Stand>,
    /// The model state the running check reads.
    next: Option<Stand>,
    pub(crate) job: Option<Job<Outcome>>,
    /// The thread that serialised the model for the last check.
    #[cfg(test)]
    pub(crate) serialised_on: Option<std::thread::ThreadId>,
    /// The list of what goes is open: the first of the two presses.
    pub review: bool,
    /// Review was pressed before a fresh check: the list opens when the check it started ends.
    pub review_next: bool,
    /// Presses on "Show more": each adds `page::ROWS` rows.
    pub more: usize,
    /// The page did its automatic check for this model file.
    auto_done: bool,
    /// The element a press on the mark asked for; the list scrolls to it once.
    pub focus: Option<ElKey>,
    /// The project file the report belongs to.
    file: Option<std::path::PathBuf>,
    sections: Vec<Section>,
    badges: Vec<BadgeFn>,
}

/// A part of the page owned by another module; nothing to say: draws nothing.
#[derive(Clone, Copy)]
pub struct Section {
    pub id: &'static str,
    pub draw: fn(&mut egui::Ui, &mut EditorApp),
}

/// What another module says about one element, beside the readiness in Properties.
pub struct Badge {
    pub sign: &'static str,
    pub text: String,
    pub rgb: [u8; 3],
}

pub type BadgeFn = fn(&EditorApp, &ElKey) -> Option<Badge>;

pub fn add_section(a: &mut EditorApp, s: Section) {
    a.erp_page.sections.push(s);
}

pub fn add_badge(a: &mut EditorApp, f: BadgeFn) {
    a.erp_page.badges.push(f);
}

impl State {
    fn forget(&mut self, file: Option<std::path::PathBuf>) {
        *self = State {
            file,
            shown: self.shown,
            sections: std::mem::take(&mut self.sections),
            badges: std::mem::take(&mut self.badges),
            ..State::default()
        };
    }
    pub fn checking(&self) -> bool {
        self.job.is_some()
    }
    /// The report belongs to an older state of the model.
    pub fn stale(&self) -> bool {
        self.report.is_some() && (self.at.is_none() || self.at != self.now)
    }
}

/// Opens the page in the right dock, unfolding the dock when needed.
pub fn show(a: &mut EditorApp) {
    a.erp_page.shown = true;
    a.unfold_props();
}

fn h_panel(a: &mut EditorApp) {
    if a.erp_page.shown && a.props_expanded() {
        a.erp_page.shown = false;
    } else {
        show(a);
    }
}

fn h_check(a: &mut EditorApp) {
    show(a);
    start_check(a);
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD_PANEL, h_panel);
    a.register_command(CMD_CHECK, h_check);
}

/// The Review press of the page: the list of what goes, after a check when one is due.
pub(crate) fn review(a: &mut EditorApp) {
    page::run(a, page::Act::Review);
}

#[cfg(test)]
pub(crate) fn send_reason(a: &EditorApp) -> Option<String> {
    page::send_block(a)
}

/// Why Review is off now.
pub(crate) fn review_off(a: &EditorApp) -> Option<String> {
    page::review_block(a)
}

/// Title and stage of the check in the task card.
pub const TITLE: &str = "cmd.erp.check";
pub const STAGES: &[&str] = &["save.stage.snapshot", "job.stage.check"];

/// The running check for the status bar and the task card.
pub fn view(a: &EditorApp) -> Option<crate::jobs::JobView> {
    a.erp_page.job.as_ref().map(|j| j.view(STAGES, None))
}

/// Cancel: the check's result is dropped; the model was never changed.
pub fn cancel(a: &mut EditorApp) {
    if let Some(j) = &a.erp_page.job {
        j.cancel();
    }
}

/// Checks a copy of the model on a worker, with the shared task card and Cancel. The open model
/// is not changed and nothing is sent.
pub fn start_check(a: &mut EditorApp) {
    if a.erp_page.job.is_some() {
        return;
    }
    a.erp_page.failed = None;
    a.erp_page.review = false;
    a.erp_page.next = stand(&a.ed.model);
    let kept = kept_package(a);
    // the model is copied and serialised by the worker: this frame only starts it
    let job = crate::export_job::copy_job(a, TITLE, STAGES, move |ed, c| {
        let bytes = ed.model.to_bytes().map_err(|e| e.to_string())?;
        if c.is_cancelled() {
            return Err(crate::jobs::CANCELLED.into());
        }
        #[allow(unused_mut)]
        let mut o = run(&bytes, kept.as_deref())?;
        #[cfg(test)]
        {
            o.serialised_on = Some(std::thread::current().id());
        }
        Ok(o)
    });
    match job {
        Ok(j) => a.erp_page.job = Some(j),
        Err(e) => a.erp_page.failed = Some(e),
    }
}

fn run(bytes: &[u8], kept: Option<&std::path::Path>) -> Result<Outcome, String> {
    let (report, rows) = ready::check_rows(bytes)?;
    let changed = kept.and_then(|p| changed_since(p, &rows, &report.known));
    Ok(Outcome {
        report,
        changed,
        #[cfg(test)]
        serialised_on: None,
    })
}

#[cfg(feature = "link")]
fn changed_since(kept: &std::path::Path, now: &[ddc_io::elements_parquet::ElementRow], known: &Known) -> Option<Changes> {
    let mut files = crate::link::package::read_all(kept).ok()?;
    let old = ddc_io::elements_parquet::read_parquet(files.remove("elements.parquet")?).ok()?;
    Some(changes::between(&old, now, known))
}

#[cfg(not(feature = "link"))]
fn changed_since(_: &std::path::Path, _: &[ddc_io::elements_parquet::ElementRow], _: &Known) -> Option<Changes> {
    None
}

#[cfg(feature = "link")]
fn kept_package(a: &EditorApp) -> Option<std::path::PathBuf> {
    crate::link::panel::kept_package(a)
}

#[cfg(not(feature = "link"))]
fn kept_package(_: &EditorApp) -> Option<std::path::PathBuf> {
    None
}

/// Once per frame: takes a finished check, starts the automatic one.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let file = a.ed.project.path().map(std::path::Path::to_path_buf);
    if a.erp_page.file != file {
        if a.erp_page.report.is_some() && fresh(a).is_some() {
            // the same model under a new name
            a.erp_page.file = file;
        } else {
            a.erp_page.forget(file);
        }
    }
    if a.erp_page.report.is_some() {
        a.erp_page.now = stand(&a.ed.model);
    }
    let Some(j) = &mut a.erp_page.job else {
        auto_check(a);
        return;
    };
    let done = match j.poll() {
        Poll::Running => {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
            return;
        }
        Poll::Done(o) => Ok(o),
        Poll::Failed(e) => Err(e),
        Poll::Cancelled => {
            a.erp_page.job = None;
            a.erp_page.review_next = false;
            a.erp_page.next = None;
            a.ed.status = Some(a.sh.cat.t("job.cancelled"));
            return;
        }
    };
    a.erp_page.job = None;
    match done {
        Ok(o) => {
            a.erp_page.report = Some(o.report);
            a.erp_page.at = a.erp_page.next.take();
            a.erp_page.now = stand(&a.ed.model);
            a.erp_page.changed = o.changed;
            if std::mem::take(&mut a.erp_page.review_next) {
                a.erp_page.review = page::send_block(a).is_none();
            }
            #[cfg(test)]
            {
                a.erp_page.serialised_on = o.serialised_on;
            }
        }
        Err(e) => {
            a.erp_page.review_next = false;
            a.erp_page.failed = Some(e);
        }
    }
}

/// The first look at the page checks a small model by itself, once per session.
fn auto_check(a: &mut EditorApp) {
    if !a.erp_page.shown || a.erp_page.auto_done || a.erp_page.report.is_some() {
        return;
    }
    a.erp_page.auto_done = true;
    if model_size(&a.ed.model).is_some_and(|n| n <= AUTO_MAX) {
        start_check(a);
    }
}

fn model_size(m: &ddc_model::Model) -> Option<i64> {
    let get = |q: &str| m.sql().query_row(q, [], |r| r.get::<_, i64>(0)).ok();
    Some(get("PRAGMA page_count")? * get("PRAGMA page_size")?)
}

/// Selects elements and brings them into view.
pub fn show_elements(a: &mut EditorApp, els: &[ElKey]) {
    let sel: Vec<_> = els.iter().filter_map(|e| crate::ai::preview::hide_of(e).0.or_else(|| ext_sel(e))).collect();
    if sel.is_empty() {
        return;
    }
    a.ed.selection = sel;
    crate::open::summary::frame_selection(a);
}

/// Tables whose rows have a selection of their own kind.
const EXT: [&str; 4] = ["roof", "stair", "railing", "solid"];

fn ext_sel(el: &ElKey) -> Option<crate::editor::Sel> {
    let cat = *EXT.iter().find(|t| **t == el.0)?;
    crate::ai::rows::sel_of(crate::ai::sets::Key { cat, id: el.1 })
}

/// The report, when the model is still the one it was made from.
fn fresh(a: &EditorApp) -> Option<&Report> {
    let p = &a.erp_page;
    p.report.as_ref().filter(|_| p.at.is_some() && p.at == stand(&a.ed.model))
}

/// The one-press fix of a stopping finding: one undo step, then the check again.
pub fn fix(a: &mut EditorApp, at: usize) {
    let Some(f) = a.erp_page.report.as_ref().and_then(|r| r.stops.get(at)).cloned() else {
        return;
    };
    if fresh(a).is_none() {
        return;
    }
    match crate::ai::fix::fix_now(&mut a.ed, &f) {
        Ok(()) => start_check(a),
        Err(e) => a.ed.status = Some(crate::tr("edst.not_changed", &[("e", &e.in_words())])),
    }
}

/// The page, scrolled to one element.
pub fn show_at(a: &mut EditorApp, el: ElKey) {
    show(a);
    let at = a.erp_page.report.as_ref().and_then(|r| r.lacks.iter().position(|l| l.el == el)).unwrap_or(0);
    a.erp_page.more = a.erp_page.more.max(at / page::ROWS);
    a.erp_page.focus = Some(el);
}

/// Model key of a selection.
pub fn key_of(s: crate::editor::Sel) -> Option<ElKey> {
    crate::ai::preview::key_of(s).or_else(|| {
        let crate::editor::Sel::Ext(_, id) = s else { return None };
        EXT.iter().find(|t| ext_sel(&(t.to_string(), id)) == Some(s)).map(|t| (t.to_string(), id))
    })
}

/// One line for the AI result card; the card draws it and calls [`card_act`] for its buttons.
pub struct CardLine {
    pub tone: ddc_ui::widgets::Tone,
    pub text: String,
    pub ready: usize,
    pub total: usize,
    /// Label of "show the ones that are not ready"; `None`: no button.
    pub show: Option<String>,
    pub show_tip: String,
    /// Label of "let the AI fill them"; `None` until the chat offers a way to fill its input.
    pub fill: Option<String>,
    pub fill_tip: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAct {
    Show,
    Fill,
}

/// Reads a finished check only; `None` when there is none or the model changed since.
pub fn card_line(a: &EditorApp) -> Option<CardLine> {
    let r = a.erp_page.report.as_ref().filter(|r| !a.erp_page.stale() && r.total > 0)?;
    let c = &a.sh.cat;
    let open = r.not_ready().len();
    let tone = if !r.stops.is_empty() {
        ddc_ui::widgets::Tone::Danger
    } else if open > 0 {
        ddc_ui::widgets::Tone::Warning
    } else {
        ddc_ui::widgets::Tone::Success
    };
    Some(CardLine {
        tone,
        text: c.tf("erp_panel.card", &[("ready", &r.ready.to_string()), ("total", &r.total.to_string())]),
        ready: r.ready,
        total: r.total,
        show: (open > 0).then(|| c.t("erp_panel.show_them")),
        show_tip: c.t("erp_panel.show_them_tip"),
        fill: None,
        fill_tip: String::new(),
    })
}

pub fn card_act(a: &mut EditorApp, act: CardAct) {
    if act == CardAct::Show {
        let els = a.erp_page.report.as_ref().map(Report::not_ready).unwrap_or_default();
        show_elements(a, &els);
    }
}
