// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! buildingSMART IDS on the Checks tab: load a `.ids` file (kept with the project), check, see
//! per specification how many elements pass and per element what is missing or wrong. The
//! assistant's `check_ids` runs the same check.

use super::kit::{self, space, Button, Tone};
use super::requirements::{hot_row, wrapped};
use super::{Action, Cx, PanelUi};
use crate::shell::EditorApp;
use ddc_io::ids::{self, Reason, Report, SpecResult};
use ddc_model::{ElKey, Model};
use ddc_ui::theme::Role;
use ddc_ui::{Catalog, Theme};
use egui::Ui;
use std::path::Path;

/// Failing elements listed under an opened specification; the assistant lists more.
const ELEMS_MAX: usize = ddc_ai::limits::IDS_FAILS_UI.us();

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Load,
    Check,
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
        self.report = Some(match ids::stored(m) {
            Ok(Some((_, xml))) => ids::parse(&xml).and_then(|d| ids::check(m, &d)),
            Ok(None) => Err("no IDS".into()),
            Err(e) => Err(e),
        });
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
        ui.vertical(|ui| {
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
            .show(ui, th)
            .clicked()
        {
            acts.push(Action::Ids(Do::Check));
        }
    });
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
            for (i, s) in rep.specs.iter().enumerate() {
                spec_block(ui, (th, cat), i, s, &mut st.open, acts, hot);
                ui.add_space(space::XS);
            }
        }
    }
    kit::caption(ui, th, &cat.t("ids.basis"));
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
    }
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;
