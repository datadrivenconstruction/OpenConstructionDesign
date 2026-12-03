// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ERP page: the second page of the right dock. It shows what is ready for the ERP, what is
//! missing, what changed and what would be sent. It opens no window of its own, so it covers nothing.
//! Checking works in every build; sending needs the `link` feature and two presses.

pub mod mark;
pub mod page;
pub mod ready;

#[cfg(test)]
mod tests;

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use ddc_model::ElKey;

use crate::project::{stand, Stand};
use crate::shell::EditorApp;
use ready::Report;

pub const CMD_PANEL: &str = "erp.panel";
pub const CMD_CHECK: &str = "erp.check";
/// A model up to this size is checked when the page opens; a bigger one on a press.
const AUTO_MAX: i64 = 4 << 20;

/// Added, changed and removed elements against the last package kept on this computer.
pub type Changed = [usize; 3];

struct Outcome {
    report: Report,
    changed: Option<Changed>,
}

#[derive(Default)]
pub struct State {
    /// The right dock shows this page instead of Properties; for this session only.
    pub shown: bool,
    pub report: Option<Report>,
    pub changed: Option<Changed>,
    pub failed: Option<String>,
    /// The model state the report was made from, and the state now.
    at: Option<Stand>,
    now: Option<Stand>,
    /// The model state the running check reads.
    next: Option<Stand>,
    job: Option<Receiver<Result<Outcome, String>>>,
    /// The list of what goes is open: the first of the two presses.
    pub review: bool,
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

/// Checks a copy of the model on a worker. The open model is not changed and nothing is sent.
pub fn start_check(a: &mut EditorApp) {
    if a.erp_page.job.is_some() {
        return;
    }
    a.erp_page.failed = None;
    a.erp_page.review = false;
    a.erp_page.next = stand(&a.ed.model);
    let bytes = match a.ed.model.to_bytes() {
        Ok(b) => b,
        Err(e) => {
            a.erp_page.failed = Some(e.to_string());
            return;
        }
    };
    let kept = kept_package(a);
    let (tx, rx) = channel();
    let work = move || run(&bytes, kept.as_deref());
    // no threads in the browser: the check runs now, its result waits in the channel
    #[cfg(target_arch = "wasm32")]
    let started: std::io::Result<()> = {
        let _ = tx.send(work());
        Ok(())
    };
    #[cfg(not(target_arch = "wasm32"))]
    let lost = tx.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let started = crate::jobs::spawn_guarded(
        "ddc-erp-ready",
        move || {
            let _ = tx.send(work());
        },
        move |why| {
            let _ = lost.send(Err(why));
        },
    );
    match started {
        Ok(_) => a.erp_page.job = Some(rx),
        Err(e) => a.erp_page.failed = Some(e.to_string()),
    }
}

fn run(bytes: &[u8], kept: Option<&std::path::Path>) -> Result<Outcome, String> {
    let (report, rows) = ready::check_rows(bytes)?;
    let changed = kept.and_then(|p| changed_since(p, &rows));
    Ok(Outcome { report, changed })
}

#[cfg(feature = "link")]
fn changed_since(kept: &std::path::Path, now: &[ddc_io::elements_parquet::ElementRow]) -> Option<Changed> {
    let mut files = crate::link::package::read_all(kept).ok()?;
    let old = ddc_io::elements_parquet::read_parquet(files.remove("elements.parquet")?).ok()?;
    let d = crate::link::diff::diff("", None, &old, now);
    let n = |k: &str| d[k].as_array().map_or(0, Vec::len);
    Some([n("added"), n("changed"), n("removed")])
}

#[cfg(not(feature = "link"))]
fn changed_since(_: &std::path::Path, _: &[ddc_io::elements_parquet::ElementRow]) -> Option<Changed> {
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
    let Some(rx) = &a.erp_page.job else {
        auto_check(a);
        return;
    };
    let done = match rx.try_recv() {
        Ok(d) => d,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
            return;
        }
        Err(TryRecvError::Disconnected) => Err(String::new()),
    };
    a.erp_page.job = None;
    match done {
        Ok(o) => {
            a.erp_page.report = Some(o.report);
            a.erp_page.at = a.erp_page.next.take();
            a.erp_page.now = stand(&a.ed.model);
            a.erp_page.changed = o.changed;
        }
        Err(e) => a.erp_page.failed = Some(e),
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
        Err(e) => a.ed.status = Some(crate::tr("edst.not_changed", &[("e", &e.to_string())])),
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

/// Throw-away: the states of the page for pictures.
pub fn demo(a: &mut EditorApp, what: &str) {
    let wait = |a: &mut EditorApp| {
        let ctx = egui::Context::default();
        while a.erp_page.checking() || crate::link::panel::demo_busy(a, &ctx) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            frame(a, &ctx);
        }
    };
    if !["empty", "linked", "left", "copy", "unknown"].contains(&what) {
        use crate::wall_tool::{Event, Mode};
        a.ed.set_mode(Mode::Rect);
        a.ed.handle(Event::Press(ddc_geom::v2(0.0, 0.0)));
        a.ed.handle(Event::Release(ddc_geom::v2(9.0, 6.0)));
        a.ed.set_mode(Mode::Select);
        a.plan.fit(&a.ed);
    }
    a.erp_page.auto_done = true;
    show(a);
    match what {
        "check" | "many" => {
            start_check(a);
            wait(a);
            let Some(r) = a.erp_page.report.as_mut() else { return };
            if what == "many" {
                let row = |i: i64| ready::LackRow {
                    el: ("wall".into(), i),
                    name: "A very long element name that an import may give ".repeat(3),
                    lacks: vec![ready::Lack::Quantity, ready::Lack::Material, ready::Lack::Code],
                };
                (r.lacks, r.total) = ((1..=10_000).map(row).collect(), 10_000);
            }
        }
        "ask" | "askresume" | "linked" | "left" | "copy" | "unknown" => {
            let erp = Box::leak(Box::new(ddc_link::mock::MockErp::start()));
            let d = std::env::temp_dir().join("ddc_shot_link");
            let _ = std::fs::create_dir_all(&d);
            let f = d.join("project.ddclink");
            let _ = std::fs::write(&f, erp.link_file("new", None));
            crate::link::panel::demo_tokens(a);
            if what == "askresume" {
                crate::link::ask::before_connect(a, "https://erp.example.org:8443/design", "erp_ask.resume", |_| {});
                return;
            }
            let _ = crate::link::panel::take_links(a, vec![f]);
            if what != "ask" {
                crate::link::ask::answer(a, true);
                wait(a);
                crate::link::panel::demo_change(a, what);
                show(a);
            }
        }
        _ => {}
    }
}
