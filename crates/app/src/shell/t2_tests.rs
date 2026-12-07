// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! T2: one toast per action, a command without effect says why.
use crate::shell::EditorApp;
use ddc_ui::Lang;

fn app() -> EditorApp {
    crate::shot_press::set_screenshot_mode(true);
    let mut a = crate::layout_contract::app_in(Lang::En);
    a.prefs.path = None;
    a
}

fn toasts_with(a: &EditorApp, key: &str) -> usize {
    let want = a.sh.cat.t(key);
    a.sh.toasts.live.iter().filter(|t| t.text == want).map(|t| t.count as usize).sum()
}

/// T2.1: the units and underlay commands show one toast, not the explicit one and the status one.
#[test]
fn units_and_underlay_show_one_toast_each() {
    let mut a = app();
    assert!(a.run("mgr.units"));
    a.status_to_toast();
    let n: usize = ["cmd_buttons.units.imperial", "cmd_buttons.units.metric"].iter().map(|k| toasts_with(&a, k)).sum();
    assert_eq!(n, 1, "units: one toast");
    assert!(a.run("view.underlay"));
    a.status_to_toast();
    assert_eq!(toasts_with(&a, "cmd_buttons.underlay.off"), 1, "underlay: one toast");
}

/// T2.2: the plan command in the plan view answers instead of doing nothing.
#[test]
fn the_plan_command_in_the_plan_view_says_why_it_did_nothing() {
    let mut a = app();
    crate::sheet_view::deactivate();
    crate::drafting_view::deactivate();
    a.view3d = false;
    a.section = None;
    assert!(a.run("view.plan"));
    a.status_to_toast();
    assert_eq!(toasts_with(&a, "cmd_buttons.plan.already"), 1);
}

/// What a command can visibly change: the model, the status line, a toast, the view, an open window.
fn fingerprint(a: &mut EditorApp) -> String {
    a.status_to_toast();
    format!(
        "{:?}",
        (
            a.ed.model.change_head(),
            a.ed.status_seq,
            a.sh.toasts.history.len(),
            a.view3d,
            a.section,
            a.layout.clone(),
            (a.import_open, a.settings_open, a.warnings_open, a.autosave_open, a.xlsx_offer, a.force_chooser),
            a.sh.palette.open,
            (a.ed.selection.len(), a.ed.level, a.ed.underlay_on, a.ed.tool.units),
            (
                a.ed.is_busy(),
                a.ed.model_tool().is_some(),
                (crate::sheet_view::active(), crate::drafting_view::active()),
                a.chrome.full,
            ),
        )
    )
}

/// Commands the sweep leaves out: they ask the system (file dialogs, quit, network) or are not
/// the view and data commands of the ribbon.
fn sweep_skips(id: &str) -> bool {
    ["open", "save", "export", "import", "quit", "exit", "close", "ai.", "update", "print", "link"]
        .iter()
        .any(|w| id.contains(w))
}

/// T2.2: a command either changes something or answers with a reason. All offenders at once.
#[test]
fn every_mapped_command_changes_something_or_says_why() {
    let mut ids: Vec<String> = super::WIRED.iter().map(|s| s.to_string()).collect();
    let probe = app();
    ids.extend(
        probe
            .handlers
            .keys()
            .filter(|k| ["view.", "data.", "gen.", "mgr."].iter().any(|p| k.starts_with(p)))
            .cloned(),
    );
    ids.sort();
    ids.dedup();
    let mut silent = vec![];
    for id in ids.iter().filter(|i| !sweep_skips(i)) {
        let mut a = app();
        let before = fingerprint(&mut a);
        let ran = a.run(id);
        let after = fingerprint(&mut a);
        if ran && before == after && !OPENS_A_WINDOW.contains(&id.as_str()) {
            silent.push(id.clone());
        }
    }
    assert!(silent.is_empty(), "commands that ran and changed nothing visible: {silent:?}");
}

/// Commands that open a window of their own: the window is the answer.
const OPENS_A_WINDOW: &[&str] = &["gen.rules"];

/// T2.3: the palette does not open over a dialog window, and opens again once it is gone.
#[test]
fn the_palette_does_not_open_over_a_dialog() {
    let mut a = app();
    crate::ui_kit::set_modal_up(true);
    assert!(a.run("app.palette"));
    let over = a.sh.palette.open;
    crate::ui_kit::set_modal_up(false);
    assert!(!over, "a dialog is up: the palette stays shut");
    assert!(a.run("app.palette"));
    assert!(a.sh.palette.open);
}

/// T2.2: the table command with the table already shown answers.
#[test]
fn the_table_command_with_the_table_shown_says_so() {
    let mut a = app();
    assert!(a.run("data.table"));
    a.status_to_toast();
    assert!(a.run("data.table"));
    a.status_to_toast();
    assert_eq!(toasts_with(&a, "cmd_buttons.table.already"), 1);
}
