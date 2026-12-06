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
    a.sh.toasts.live.iter().filter(|t| t.text == want).count()
        + a.sh.toasts.live.iter().filter(|t| t.text == want).map(|t| t.count as usize - 1).sum::<usize>()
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
