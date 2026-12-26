// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! buildingSMART IDS on the Checks tab: load a `.ids` file (kept with the project), check, see
//! per specification how many elements pass and per element what is missing or wrong. The
//! assistant's `check_ids` runs the same check.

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

#[derive(Default)]
pub struct IdsState {
    /// File name of the project's IDS; read again after a load.
    source: Option<Option<String>>,
    /// Why the last load was refused.
    refused: Option<String>,
    report: Option<Result<Report, String>>,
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

    /// The project's IDS against the model, through the same check as `check_ids`.
    pub fn check(&mut self, m: &mut Model) {
        self.open.clear();
        self.issues.clear();
        self.report = Some(match ids::stored(m) {
            Ok(Some((_, xml))) => ids::parse(&xml).and_then(|d| ids::check(m, &d)),
            Ok(None) => Err("no IDS".into()),
            Err(e) => Err(e),
        });
    }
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
        let tip = if source.is_some() { cat.t("ids.check_tip") } else { cat.t("ids.check_off") };
        if Button::secondary(&cat.t("ids.check"))
            .small()
            .enabled(source.is_some())
            .tooltip(&tip, "")
            .show(ui, th).why_off("empty")
            .clicked()
        {
            acts.push(Action::Ids(Do::Check));
        }
    });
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
            let total = cat.tf(
                "ids.total",
                &[
                    ("ok", &rep.passed_specs().to_string()),
                    ("n", &rep.specs.len().to_string()),
                    ("els", &rep.elements.to_string()),
                ],
            );
            wrapped(ui, th, &total, Role::BodyStrong, "text.primary");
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

/// Reads the file at `path`, keeps it with the project and checks; a refusal stays on show.
pub fn load(st: &mut IdsState, m: &mut Model, path: &Path) {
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
            st.check(m);
        }
        Err(e) => st.refused = Some(e),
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
    match d {
        Do::Load => {
            let Some(path) = crate::file_pick::Dlg::new().add_filter("IDS", &["ids", "xml"]).pick_file_for("ui:ids") else {
                return;
            };
            load(s, &mut app.ed.model, &path);
        }
        Do::Check => s.check(&mut app.ed.model),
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
                    s.check(&mut app.ed.model);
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
