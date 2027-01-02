// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Collaboration: merging with a colleague's file, version comparison, version history,
//! project options.
//! The logic is in `ddc_model` (`merge`, `compare`, `options`); this module holds windows, background jobs and display.

pub(crate) mod diff_ghost;
pub(crate) mod diff_report;
pub mod diff_view;
mod job;
mod merge_win;
mod merge_words;
pub(crate) mod options_win;
pub(crate) mod versions_win;
mod workdir;

use std::collections::HashSet;
use std::path::PathBuf;

use ddc_model::HiddenByOption;

use crate::grips::Kind;
use crate::isolate::Part;
use crate::shell::EditorApp;
pub(crate) use merge_win::{offer, MergeOffer};
pub(crate) use workdir::work_dir;

#[derive(Default)]
pub struct State {
    merge: merge_win::MergeWin,
    diff: diff_view::DiffWin,
    options: options_win::OptionsWin,
    versions: versions_win::VersionsWin,
}

pub fn register(a: &mut EditorApp) {
    a.register_command("data.merge_file", merge_win::start);
    a.register_command("data.compare_version", diff_view::start);
    a.register_command("mgr.design_options", options_win::open);
    a.register_command("file.versions", versions_win::start);
}

/// What a collab window shows right now (read-only view for e2e runs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WinProbe {
    Closed,
    Working,
    /// Refused or failed, with the worded reason.
    Refused(String),
    /// Result on screen: the other file, the conflicts (merge) or differences (compare).
    Shown { source: PathBuf, count: usize },
}

/// State of the merge window and of the compare window.
pub fn probe(a: &EditorApp) -> (WinProbe, WinProbe) {
    (merge_win::probe(&a.collab.merge), diff_view::probe(&a.collab.diff))
}

/// The merge window's current picks per conflict (read-only view for e2e runs).
pub fn merge_picks(a: &EditorApp) -> Vec<(String, i64, ddc_model::source::Pick)> {
    merge_win::picks(&a.collab.merge)
}

/// Presses Apply on the merge review, as the button does; true when it applied and closed.
pub fn press_merge_apply(a: &mut EditorApp) -> bool {
    let mut st = std::mem::take(&mut a.collab);
    let mut done = merge_win::press_apply(&mut st.merge, a);
    // the caller goes on with the merged model: the write is waited for
    crate::ai::apply_job::settle(a);
    done |= merge_win::finish(&mut st.merge, a);
    a.collab = st;
    done
}

/// Opens the merge window on `path` at the next frame.
pub(crate) fn merge_with(a: &mut EditorApp, path: PathBuf) {
    merge_win::with(&mut a.collab.merge, path);
}

/// Another project is open: what the windows prepared for the old one goes.
pub(crate) fn project_changed(a: &mut EditorApp) {
    let mut st = std::mem::take(&mut a.collab);
    merge_win::project_changed(&mut st.merge, a);
    a.collab = st;
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut st = std::mem::take(&mut a.collab);
    merge_win::frame(&mut st.merge, a, ctx);
    versions_win::frame(&mut st.versions, &mut st.diff, a, ctx);
    diff_view::frame(&mut st.diff, a, ctx);
    options_win::frame(&mut st.options, a, ctx);
    a.collab = st;
    crate::reveal::controls(a, ctx);
}

fn pick_project(a: &EditorApp, title: &str) -> Option<PathBuf> {
    crate::file_pick::Dlg::new()
        .set_title(a.sh.cat.t(title))
        .add_filter("DDC", &["ddc"])
        .pick_file()
}

fn file_label(p: &std::path::Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn kind_label(a: &EditorApp, table: &str) -> String {
    let cat = &a.sh.cat;
    crate::phase_ui::kind_key(table).map_or_else(|| crate::export_job::kind_word(cat, table), |k| cat.t(k))
}

/// A number in a table column: right-aligned.
fn num(ui: &mut egui::Ui, n: usize) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(n.to_string());
    });
}

/// Long text: truncated, with the full version in a tooltip.
fn elided(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(text).truncate())
        .on_hover_text(text);
}

/// Parts without `Sel` (columns, roofs...) hidden by options.
pub fn option_parts(hidden: &HiddenByOption) -> HashSet<Part> {
    let kinds = [
        ("wall", Kind::Wall),
        ("slab", Kind::Slab),
        ("ceiling", Kind::Ceiling),
        ("roof", Kind::Roof),
        ("column", Kind::Column),
        ("beam", Kind::Beam),
        ("stair", Kind::Stair),
        ("railing", Kind::Railing),
        ("comp", Kind::Comp),
        ("mep_run", Kind::Mep),
    ];
    let mut out = HashSet::new();
    for (t, k) in kinds {
        if let Some(ids) = hidden.get(t) {
            out.extend(ids.iter().map(|i| (k, *i)));
        }
    }
    out
}

/// Select a model element by table and id, if it is among the selectable ones.
fn select(a: &mut EditorApp, table: &str, id: i64) -> bool {
    let found = crate::selection::all(&a.ed)
        .into_iter()
        .find(|s| crate::phase_ui::sel_ref(*s) == Some((table, id)));
    if let Some(s) = found {
        a.ed.selection = vec![s];
    }
    found.is_some()
}

/// The file as a newer program leaves it that lets this one read on; the format it then has.
#[cfg(test)]
pub(crate) fn claim_newer(db: &rusqlite::Connection) -> i64 {
    let (next, own) = (ddc_model::SCHEMA_VERSION + 1, ddc_model::SCHEMA_VERSION);
    let sql = format!(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', {next}), ('min_reader', {own}), ('min_reader_for', {next})"
    );
    db.execute_batch(&sql).unwrap();
    next
}

/// The words of a refusal that name the format it needs.
#[cfg(test)]
pub(crate) fn newer_words(next: i64) -> String {
    format!("version {next} is newer than supported {}", ddc_model::SCHEMA_VERSION)
}

#[cfg(test)]
mod kind_tests {
    use super::*;
    use ddc_ui::i18n::Lang;

    #[test]
    fn element_kinds_are_named_in_the_interface_language() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(Lang::De);
        assert_eq!(kind_label(&a, "wall"), "W\u{e4}nde");
    }
}
