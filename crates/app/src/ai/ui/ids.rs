// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! buildingSMART IDS on the Checks tab: load a `.ids` file (kept with the project), check, see
//! per specification how many elements pass and per element what is missing or wrong. The
//! assistant's `check_ids` runs the same check.
//!
//! The tab checks a copy of the project off the UI thread, with a task card and Cancel. The browser
//! has no threads: there it runs in steps between frames, but three of them are one piece each and
//! the page waits for them: the IFC export and its reading, needed for an IDS that asks for
//! quantities, and the collecting of the element rows. The tab names the step before it begins.

use crate::off_why::Why as _;
use super::kit::{self, space, Button, Tone};
use super::requirements::{hot_row, wrapped};
use super::{Action, Cx, PanelUi};
use crate::ai::ids_out::{self, Fmt};
use crate::shell::EditorApp;
use ddc_io::ids::{self, Reason, Report, SpecResult};
use ddc_model::{ElKey, Model};
use ddc_ui::theme::Role;
use ddc_ui::notify::Level;
use ddc_ui::{Catalog, Theme};
use egui::Ui;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Title and stages of the check in the task card.
const TITLE: &str = "job.title.checks";
const STAGES: &[&str] =
    &["save.stage.snapshot", "job.stage.requant", "job.stage.parse", "job.stage.plan", "job.stage.check"];

/// Failing elements listed under an opened specification; the assistant lists more.
const ELEMS_MAX: usize = ddc_ai::limits::IDS_FAILS_UI.us();

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Load,
    Check,
    /// Save the report as a file.
    Export(Fmt),
    /// One issue per failing specification.
    Issues,
    /// The issues of the last run as a BCF file.
    SaveBcf,
    /// Failing elements red and passing ones green in the views.
    Colour,
    /// The editor of specifications: a new working copy, the project's IDS, the form, keep, save.
    EditNew,
    EditLoad,
    EditAdd,
    EditApply,
    EditSave,
}

/// Which specifications the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Failing,
    Passing,
}

/// Whether the list shows `s` under the filter and the name search.
pub fn visible(s: &SpecResult, f: Filter, q: &str) -> bool {
    let by_state = match f {
        Filter::All => true,
        Filter::Failing => !s.ok(),
        Filter::Passing => s.ok(),
    };
    let q = q.trim();
    by_state && (q.is_empty() || s.name.to_lowercase().contains(&q.to_lowercase()))
}

/// A finished check and the state of the model it saw.
struct Checked {
    report: Result<Report, String>,
    at: Option<ids::State>,
}

/// The stage of a check at work, and whether the page stands still during it in the browser.
type Stage = Arc<Mutex<Option<(&'static str, bool)>>>;

/// Stage, its share of the bar from and to.
fn stage_of(step: ids::Step) -> (&'static str, f32, f32) {
    match step {
        ids::Step::Export => (STAGES[1], 0.1, 0.5),
        ids::Step::Read => (STAGES[2], 0.5, 0.7),
        ids::Step::Elements => (STAGES[3], 0.7, 0.85),
        ids::Step::Specs => (STAGES[4], 0.85, 1.0),
    }
}

/// The steps of the assistant's check on the card of its call `tool`.
pub(crate) fn tell_call(card: &ddc_io::job::Progress, tool: &str, step: ids::Step, done: usize, total: usize) {
    card.set_detail(&format!("{tool}|{}", stage_of(step).0));
    card.set_total(total as u64);
    card.set(done as u64);
}

fn state_of(m: &Model) -> Option<ids::State> {
    ids::State::of(m, &crate::project::DERIVED)
}

/// Only the project's IDS, read from the model.
fn stored(m: &Model) -> Result<ids::Ids, String> {
    let (_, xml) = ids::stored(m)?.ok_or("no IDS")?;
    ids::parse(&xml)
}

#[derive(Default)]
pub struct IdsState {
    /// File name of the project's IDS; read again after a load.
    source: Option<Option<String>>,
    /// Why the last load was refused.
    refused: Option<String>,
    report: Option<Result<Report, String>>,
    /// The state of the model `report` was made from.
    at: Option<ids::State>,
    /// The model is no longer in that state; looked up again when the editor's cache key moves.
    stale: bool,
    seen: Option<(u64, u64)>,
    kept: ids::Kept,
    /// Where a check at work leaves its result; the job holds the other end.
    inbox: Arc<Mutex<Option<Checked>>>,
    stage: Stage,
    /// The end a stopped check still holds: the next one waits for it.
    leaving: std::sync::Weak<Mutex<Option<Checked>>>,
    /// Check as soon as the job at work has ended.
    due: bool,
    /// The project all of this is of.
    project: Option<u64>,
    /// Specifications opened to their failing elements.
    open: Vec<usize>,
    filter: Filter,
    search: String,
    /// Issues of the last "Issues from failures", for the BCF file.
    issues: Vec<i64>,
    pub edit: super::ids_edit::EditState,
    /// Pictures only: scroll the section into view on the next frame.
    reveal: u8,
}

impl IdsState {
    fn source(&mut self, m: &Model) -> Option<String> {
        self.source
            .get_or_insert_with(|| ids::stored(m).ok().flatten().map(|(n, _)| n))
            .clone()
    }

    /// The check at once, on this thread: pictures and tests.
    fn check(&mut self, m: &mut Model) {
        let at = state_of(m);
        let report = stored(m).and_then(|d| {
            ddc_io::sheets::finish(ids::check_steps(m, &d, &self.kept, at.clone(), &|_, _, _| {}))
        });
        self.show(Checked { report, at });
    }

    fn show(&mut self, c: Checked) {
        self.open.clear();
        self.issues.clear();
        (self.report, self.at, self.seen) = (Some(c.report), c.at, None);
    }

    /// Another IDS: the result of the last one goes.
    fn forget(&mut self) {
        self.open.clear();
        self.issues.clear();
        (self.report, self.at) = (None, None);
        if self.running() {
            self.leaving = Arc::downgrade(&std::mem::take(&mut self.inbox));
        }
        self.inbox = Default::default();
        self.stage = Default::default();
    }

    fn running(&self) -> bool {
        Arc::strong_count(&self.inbox) > 1
    }

    /// Another project than `project`: the result and the elements kept for a next check go.
    pub(super) fn follow(&mut self, project: u64) {
        if self.project.replace(project).is_some_and(|p| p != project) {
            let leaving = match self.running() {
                true => Arc::downgrade(&self.inbox),
                false => std::mem::take(&mut self.leaving),
            };
            *self = IdsState { project: Some(project), leaving, ..Default::default() };
        }
    }

    /// The elements of the last check, for the assistant's.
    pub(super) fn kept(&self) -> ids::Kept {
        self.kept.clone()
    }

    /// Takes the result of a finished check and looks whether the one on show is out of date.
    fn update(&mut self, ed: &crate::editor::Editor) {
        let done = self.inbox.lock().unwrap_or_else(|e| e.into_inner()).take();
        let key = ed.cache_key();
        if done.is_none() && (self.report.is_none() || self.seen == Some(key)) {
            return;
        }
        let now = state_of(&ed.model);
        if let Some(c) = done {
            // another project was opened meanwhile
            let other = matches!((&c.at, &now), (Some(a), Some(b)) if !a.same_model(b));
            if !other {
                self.show(c);
            }
        }
        (self.stale, self.seen) = (now.is_none() || self.at != now, Some(key));
    }
}

/// Starts the check on a copy of the project. The result on show stays until it ends, also when it
/// is cancelled. While another job runs the check is due after it; one of an earlier IDS is stopped.
fn start(s: &mut IdsState, app: &mut EditorApp) {
    if s.running() {
        return;
    }
    if app.export_job.is_some() || app.big.busy() {
        if s.leaving.strong_count() > 0 {
            crate::export_job::cancel(app);
        } else if !s.due {
            app.ed.status = Some(app.sh.cat.t("job.busy"));
        }
        s.due = true;
        return;
    }
    s.due = false;
    let (at, kept, inbox) = (state_of(&app.ed.model), s.kept.clone(), s.inbox.clone());
    s.stage = Default::default();
    let named = s.stage.clone();
    crate::export_job::start_copy_steps(
        app,
        TITLE,
        STAGES,
        None,
        move |mut ed, c| {
            let work = async move {
                // the copy of a file is made on the worker: undoing a settings step written
                // before that would bring the state `at` back, but not what was copied
                let at = at.filter(|a| state_of(&ed.model).is_some_and(|c| c.same_settings(a)));
                let d = stored(&ed.model)?;
                let card = c.clone();
                let tell = move |step: ids::Step, done: usize, total: usize| {
                    let (stage, lo, hi) = stage_of(step);
                    let stands = step != ids::Step::Specs && total == 0;
                    *named.lock().unwrap_or_else(|e| e.into_inner()) = Some((stage, stands));
                    if card.stage() != stage {
                        card.phase(stage, lo, hi);
                    }
                    card.set_total(total as u64);
                    card.set(done as u64);
                };
                let report = ids::check_steps(&mut ed.model, &d, &kept, at.clone(), &tell).await;
                Ok::<_, String>(Checked { report: Ok(report?), at })
            };
            Box::pin(crate::sheet_view::Paced(Box::pin(work)))
        },
        move |_, r| {
            let c = r.unwrap_or_else(|e| Checked { report: Err(e), at: None });
            *inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
        },
    );
}

impl IdsState {
    /// A result is on show: the tab gives the sections its whole height.
    pub(super) fn has_report(&self) -> bool {
        self.report.is_some()
    }
}

/// A reason in the person's words; the facet stays in IFC words.
pub fn reason_line(cat: &Catalog, r: &Reason) -> String {
    let key = match r.code {
        "missing" => "ids.why.missing",
        "on_parts" => "ids.why.on_parts",
        "unread" => "ids.why.unread",
        "prohibited" => "ids.why.prohibited",
        _ => "ids.why.wrong",
    };
    let found = if r.found.is_empty() { cat.t("ids.found_none") } else { r.found.join(", ") };
    cat.tf(key, &[("facet", &r.facet), ("found", &found)])
}

fn spec_block(
    ui: &mut Ui,
    (th, cat): (&Theme, &Catalog),
    i: usize,
    s: &SpecResult,
    open: &mut Vec<usize>,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let badge = if s.ok() {
        (Tone::Success, cat.t("ids.pass"))
    } else {
        (Tone::Warning, cat.t("ids.fail"))
    };
    let name = if s.name.is_empty() { cat.t("ids.unnamed") } else { s.name.clone() };
    let counts = cat.tf(
        "ids.spec_counts",
        &[("ok", &s.passed().to_string()), ("n", &s.applicable.len().to_string())],
    );
    let keys: Vec<ElKey> = s.fails.iter().map(|f| f.key.clone()).collect();
    hot_row(ui, (th, cat), &format!("{name} \u{2014} {counts}"), Some(badge), keys, acts, hot);
    let note = match s.card {
        ids::Card::Required if s.applicable.is_empty() => Some(cat.t("ids.none_required")),
        ids::Card::Prohibited if !s.applicable.is_empty() => Some(cat.t("ids.prohibited_found")),
        _ => None,
    };
    ui.horizontal(|ui| {
        ui.add_space(space::MD);
        crate::ui_kit::column(ui, |ui| {
            kit::caption(ui, th, &cat.tf("ids.applies", &[("what", &s.applies_to)]));
            if let Some(n) = note {
                kit::caption(ui, th, &n);
            }
            if !s.instructions.is_empty() {
                kit::caption(ui, th, &s.instructions);
            }
            if !s.unknown.is_empty() {
                kit::warn_note(ui, th, &cat.tf("ids.unknown", &[("what", &s.unknown.join(", "))]));
            }
            if s.fails.is_empty() {
                return;
            }
            let shown = open.contains(&i);
            let label = if shown {
                cat.t("ids.hide")
            } else {
                cat.tf("ids.show", &[("n", &s.fails.len().to_string())])
            };
            if Button::quiet(&label).small().show(ui, th).clicked() {
                if shown {
                    open.retain(|x| *x != i);
                } else {
                    open.push(i);
                }
            }
            if !shown {
                return;
            }
            for f in s.fails.iter().take(ELEMS_MAX) {
                let why: Vec<String> = f.reasons.iter().map(|r| reason_line(cat, r)).collect();
                let text = format!("{} \u{2014} {}", f.label, why.join("; "));
                hot_row(ui, (th, cat), &text, None, vec![f.key.clone()], acts, hot);
            }
            if s.fails.len() > ELEMS_MAX {
                let more = (s.fails.len() - ELEMS_MAX).to_string();
                kit::caption(ui, th, &cat.tf("ids.more", &[("n", &more)]));
            }
        });
    });
}

pub fn section(ui: &mut Ui, st: &mut IdsState, cx: &Cx<'_>, acts: &mut Vec<Action>, hot: &mut Option<Vec<ElKey>>) {
    st.update(cx.ed);
    let source = st.source(&cx.ed.model);
    view(ui, st, source.as_deref(), (cx.th, cx.cat), acts, hot);
}

/// The section without the editor.
fn view(
    ui: &mut Ui,
    st: &mut IdsState,
    source: Option<&str>,
    (th, cat): (&Theme, &Catalog),
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    kit::section_title(ui, th, &cat.t("ids.title"));
    // a few frames: the scroll area settles its size before an offset holds
    if st.reveal > 0 {
        st.reveal -= 1;
        ui.scroll_to_cursor(Some(egui::Align::TOP));
    }
    ui.horizontal(|ui| {
        if Button::secondary(&cat.t("ids.load")).small().tooltip(&cat.t("ids.load_tip"), "").show(ui, th).clicked()
            || crate::file_pick::ready("ui:ids")
        {
            acts.push(Action::Ids(Do::Load));
        }
        let busy = st.running() || st.due;
        let tip = cat.t(match source {
            _ if busy => "job.busy",
            Some(_) => "ids.check_tip",
            None => "ids.check_off",
        });
        if Button::secondary(&cat.t("ids.check"))
            .small()
            .enabled(source.is_some() && !busy)
            .tooltip(&tip, "")
            .show(ui, th).why_text(&tip)
            .clicked()
        {
            acts.push(Action::Ids(Do::Check));
        }
    });
    // refused quietly while a job runs, taken up on the first frame after it
    if st.due {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        acts.push(Action::Ids(Do::Check));
    }
    let stage = st.running().then(|| *st.stage.lock().unwrap_or_else(|e| e.into_inner())).flatten();
    if let Some((stage, stands)) = stage {
        kit::caption(ui, th, &cat.t(stage));
        if stands && cfg!(any(target_arch = "wasm32", test)) {
            kit::caption(ui, th, &cat.t("ids.page_waits"));
        }
    }
    tools(ui, st, (th, cat), acts);
    super::ids_edit::section(ui, &mut st.edit, source, (th, cat), acts);
    if let Some(e) = &st.refused {
        kit::error_note(ui, th, &cat.tf("ids.refused", &[("why", e)]));
    }
    match source {
        Some(n) => kit::caption(ui, th, &cat.tf("ids.loaded", &[("name", n)])),
        None => kit::caption(ui, th, &cat.t("ids.none")),
    };
    match &st.report {
        None => {}
        Some(Err(e)) => kit::error_note(ui, th, &cat.tf("ids.failed", &[("why", e)])),
        Some(Ok(rep)) => {
            ui.add_space(space::XS);
            if st.stale {
                kit::warn_note(ui, th, &cat.t("ms.show.old"));
            }
            let total = cat.tf(
                "ids.total",
                &[
                    ("ok", &rep.passed_specs().to_string()),
                    ("n", &rep.specs.len().to_string()),
                    ("els", &rep.elements.to_string()),
                ],
            );
            wrapped(ui, th, &total, Role::BodyStrong, "text.primary");
            if !rep.unread.is_empty() {
                kit::warn_note(ui, th, &cat.tf("ids.unread", &[("what", &rep.unread.join("; "))]));
            }
            filter_bar(ui, (&mut st.filter, &mut st.search), (th, cat));
            let mut shown = 0;
            for (i, s) in rep.specs.iter().enumerate().filter(|(_, s)| visible(s, st.filter, &st.search)) {
                shown += 1;
                spec_block(ui, (th, cat), i, s, &mut st.open, acts, hot);
                ui.add_space(space::XS);
            }
            if shown == 0 {
                kit::caption(ui, th, &cat.t("ids.no_match"));
            }
        }
    }
    kit::caption(ui, th, &cat.t("ids.basis"));
}

fn filter_bar(ui: &mut Ui, (filter, search): (&mut Filter, &mut String), (th, cat): (&Theme, &Catalog)) {
    ui.horizontal(|ui| {
        for (f, key, tip) in [
            (Filter::All, "ids.filter_all", "ids.filter_all_tip"),
            (Filter::Failing, "ids.filter_fail", "ids.filter_fail_tip"),
            (Filter::Passing, "ids.filter_pass", "ids.filter_pass_tip"),
        ] {
            let label = cat.t(key);
            let b = if *filter == f { Button::secondary(&label) } else { Button::quiet(&label) };
            if b.small().tooltip(&cat.t(tip), "").show(ui, th).clicked() {
                *filter = f;
            }
        }
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text(cat.t("ids.search"))
                .desired_width(160.0),
        )
        .on_hover_text(cat.t("ids.search_tip"));
    });
}

/// Report, issues and colour buttons; each says on hover what it does, or why it is off.
fn tools(ui: &mut Ui, st: &IdsState, (th, cat): (&Theme, &Catalog), acts: &mut Vec<Action>) {
    let Some(Ok(rep)) = &st.report else { return };
    let failing = rep.specs.iter().any(|s| !s.ok());
    let none_key = if failing { "" } else { "ids.issues_off" };
    ui.horizontal_wrapped(|ui| {
        for (f, key) in [(Fmt::Html, "ids.export_html"), (Fmt::Xlsx, "ids.export_xlsx"), (Fmt::Pdf, "ids.export_pdf")] {
            let (label, tip) = (cat.t(key), cat.t("ids.export_tip"));
            if Button::secondary(&label).small().tooltip(&tip, "").show(ui, th).clicked() {
                acts.push(Action::Ids(Do::Export(f)));
            }
        }
        let tip = if failing { cat.t("ids.issues_tip") } else { cat.t(none_key) };
        if Button::secondary(&cat.t("ids.issues"))
            .small()
            .enabled(failing)
            .tooltip(&tip, "")
            .show(ui, th).why_off("empty")
            .clicked()
        {
            acts.push(Action::Ids(Do::Issues));
        }
        let have = !st.issues.is_empty();
        let tip = if have { cat.t("ids.bcf_tip") } else { cat.t("ids.bcf_off") };
        if Button::secondary(&cat.t("ids.bcf")).small().enabled(have).tooltip(&tip, "").show(ui, th).why_text(&tip).clicked() {
            acts.push(Action::Ids(Do::SaveBcf));
        }
        if Button::secondary(&cat.t("ids.colour"))
            .small()
            .tooltip(&cat.t("ids.colour_tip"), "")
            .show(ui, th)
            .clicked()
        {
            acts.push(Action::Ids(Do::Colour));
        }
    });
}

/// Reads the file at `path` and keeps it with the project; a refusal stays on show. True when there
/// is an IDS to check.
fn load(st: &mut IdsState, m: &Model, path: &Path) -> bool {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let r = ddc_model::fs::metadata(path)
        .map_err(|e| e.to_string())
        .and_then(|md| {
            if md.len() > ids::MAX_BYTES as u64 {
                Err(format!("larger than {} MB", ids::MAX_BYTES >> 20))
            } else {
                ddc_model::fs::read_to_string(path).map_err(|e| e.to_string())
            }
        })
        .and_then(|xml| ids::store(m, &name, &xml));
    match r {
        Ok(_) => {
            st.refused = None;
            st.source = None;
            st.forget();
            true
        }
        Err(e) => {
            st.refused = Some(e);
            false
        }
    }
}

fn toast(app: &mut EditorApp, level: Level, text: String) {
    app.sh.toasts.push(level, text, None);
}

/// The IDS file's name without its extension, for the names of files made from it.
fn stem(source: &str) -> String {
    let s = Path::new(source).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if s.is_empty() {
        "ids".to_string()
    } else {
        s
    }
}

fn export(app: &mut EditorApp, rep: &Report, source: &str, f: Fmt) {
    let file = format!("{}.{}", stem(source), f.ext());
    let Some(path) = crate::file_pick::Dlg::new()
        .add_filter(f.ext().to_uppercase(), &[f.ext()])
        .set_file_name(file)
        .save_file()
    else {
        return;
    };
    let l = ids_out::labels(&app.sh.cat);
    match ids_out::write_report(rep, source, f, &l, &path) {
        Ok(()) => {
            let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let text = app.sh.cat.tf("ids.exported", &[("name", &name)]);
            toast(app, Level::Success, text);
        }
        Err(e) => {
            let text = app.sh.cat.tf("ids.export_failed", &[("why", &e)]);
            toast(app, Level::Warning, text);
        }
    }
}

pub(super) fn act(st: &mut PanelUi, app: &mut EditorApp, d: Do) {
    let s = &mut st.checks.ids;
    s.update(&app.ed);
    match d {
        Do::Load => {
            let Some(path) = crate::file_pick::Dlg::new().add_filter("IDS", &["ids", "xml"]).pick_file_for("ui:ids") else {
                return;
            };
            if load(s, &app.ed.model, &path) {
                start(s, app);
            }
        }
        Do::Check => start(s, app),
        Do::EditNew => {
            s.edit.ids = Some(ids::Ids::default());
            s.edit.failed = None;
        }
        Do::EditLoad => {
            s.edit.ids = ids::stored(&app.ed.model).ok().flatten().and_then(|(_, xml)| ids::parse(&xml).ok());
            s.edit.failed = None;
        }
        Do::EditAdd => s.edit.add(),
        Do::EditApply => {
            let Some(d) = s.edit.ids.clone() else { return };
            let name = s.source(&app.ed.model).unwrap_or_else(|| "specifications.ids".to_string());
            match ids::store(&app.ed.model, &name, &ids::to_xml(&d)) {
                Ok(_) => {
                    s.edit.failed = None;
                    s.refused = None;
                    s.source = None;
                    s.forget();
                    start(s, app);
                }
                Err(e) => s.edit.failed = Some(e),
            }
        }
        Do::EditSave => {
            let Some(d) = s.edit.ids.clone() else { return };
            let name = s.source(&app.ed.model).unwrap_or_else(|| "specifications.ids".to_string());
            let Some(path) = crate::file_pick::Dlg::new()
                .add_filter("IDS", &["ids"])
                .set_file_name(format!("{}.ids", stem(&name)))
                .save_file()
            else {
                return;
            };
            match ddc_io::fsutil::replace_durably_bytes(&path, ids::to_xml(&d).as_bytes()) {
                Ok(()) => {
                    let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    let text = app.sh.cat.tf("ids.exported", &[("name", &file)]);
                    toast(app, Level::Success, text);
                }
                Err(e) => {
                    let text = app.sh.cat.tf("ids.export_failed", &[("why", &e)]);
                    toast(app, Level::Warning, text);
                }
            }
        }
        Do::Export(_) | Do::Issues | Do::SaveBcf | Do::Colour => {
            let Some(Ok(rep)) = s.report.clone() else { return };
            let source = s.source(&app.ed.model).unwrap_or_default();
            match d {
                Do::Export(f) => export(app, &rep, &source, f),
                Do::Issues => {
                    let l = ids_out::labels(&app.sh.cat);
                    match ids_out::make_issues(&mut app.ed, &rep, &source, &l, &crate::issues_ui::author()) {
                        Ok(made) => {
                            crate::issues_ui::mark_dirty();
                            let text = app.sh.cat.tf(
                                "ids.issues_done",
                                &[("new", &made.created.to_string()), ("old", &made.existing.to_string())],
                            );
                            s.issues = made.ids;
                            // the issues are a step of the project, not a change to what was checked
                            if !s.stale {
                                s.at = state_of(&app.ed.model);
                            }
                            toast(app, Level::Success, text);
                        }
                        Err(e) => {
                            let text = app.sh.cat.tf("ids.issues_failed", &[("why", &e)]);
                            toast(app, Level::Warning, text);
                        }
                    }
                }
                Do::SaveBcf => {
                    let ids = s.issues.clone();
                    let Some(path) = crate::file_pick::Dlg::new()
                        .add_filter("BCF", &["bcf", "bcfzip"])
                        .set_file_name(format!("{}.bcf", stem(&source)))
                        .save_file()
                    else {
                        return;
                    };
                    match ids_out::write_bcf(&app.ed.model, &ids, &path) {
                        Ok(_) => {
                            let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            let text = app.sh.cat.tf("ids.exported", &[("name", &name)]);
                            toast(app, Level::Success, text);
                        }
                        Err(e) => {
                            let text = app.sh.cat.tf("ids.export_failed", &[("why", &e)]);
                            toast(app, Level::Warning, text);
                        }
                    }
                }
                _ => match ids_out::colour_legend(&rep, &ids_out::labels(&app.sh.cat)) {
                    Some(lg) => {
                        crate::ai::view_state::apply(app, &crate::ai::view_tools::ViewCmd::Color(std::sync::Arc::new(lg)));
                    }
                    None => {
                        let text = app.sh.cat.t("ids.colour_none");
                        toast(app, Level::Info, text);
                    }
                },
            }
        }
    }
}

/// The hand-written IDS of the pictures: two specifications the sample house meets, one it fails.
const DEMO_IDS: &str = include_str!("../../../../../tests/shots/ids-pro/house.ids");

/// `ids-demo report|fails|colour|editor`: the Checks tab with the sample IDS kept and checked.
/// `report`: every specification open; `fails`: only the failing ones; `colour`: the views coloured
/// by result; `editor`: the specification editor open on a working copy.
pub fn demo(app: &mut EditorApp, which: &str) -> Result<(), String> {
    if !["report", "fails", "colour", "editor"].contains(&which) {
        return Err("ids-demo report|fails|colour|editor".into());
    }
    super::with(|st| {
        st.init(app);
        st.watch_project(app);
        if st.modes.cur.is_some() {
            st.modes.leave();
        }
        st.set_open(app, true);
        // the report needs the room of the side panel, not the small floating card
        st.card.prefs.mode = super::card::Mode::Pinned;
        st.tab = 1;
        st.checks_alone = true;
        st.checks.run_on(&app.ed);
        let s = &mut st.checks.ids;
        s.source = None;
        ids::store(&app.ed.model, "house.ids", DEMO_IDS)?;
        s.check(&mut app.ed.model);
        s.reveal = 6;
        let Some(Ok(rep)) = &s.report else { return Err("the sample IDS did not check".to_string()) };
        let failing: Vec<usize> = rep.specs.iter().enumerate().filter(|(_, x)| !x.ok()).map(|(i, _)| i).collect();
        match which {
            "report" => s.open = (0..rep.specs.len()).collect(),
            "fails" => {
                s.open = failing;
                s.filter = Filter::Failing;
            }
            "editor" => {
                s.edit.ids = ids::stored(&app.ed.model).ok().flatten().and_then(|(_, xml)| ids::parse(&xml).ok());
                s.edit.demo();
            }
            _ => {}
        }
        Ok(())
    })?;
    if which == "colour" {
        let rep = super::with(|st| st.checks.ids.report.clone());
        let Some(Ok(rep)) = rep else { return Err("no report".into()) };
        let lg = ids_out::colour_legend(&rep, &ids_out::labels(&app.sh.cat)).ok_or("nothing to colour")?;
        crate::ai::view_state::apply(app, &crate::ai::view_tools::ViewCmd::Color(std::sync::Arc::new(lg)));
    }
    Ok(())
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;
