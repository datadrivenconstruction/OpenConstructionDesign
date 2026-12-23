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
    // the units command opens its window: the window is the answer, not a toast
    assert!(a.run("mgr.units"));
    a.status_to_toast();
    assert!(crate::units_win::is_open(), "units: its window opens");
    let n: usize = ["cmd_buttons.units.imperial", "cmd_buttons.units.metric"].iter().map(|k| toasts_with(&a, k)).sum();
    assert_eq!(n, 0, "units: no toast besides the window");
    assert!(a.run("view.underlay"));
    a.status_to_toast();
    assert_eq!(toasts_with(&a, "cmd_buttons.underlay.off"), 1, "underlay: one toast");
}

/// T2.2: the plan command in the plan view answers instead of doing nothing.
#[test]
fn live_join_opens_its_form_and_touches_nothing_else() {
    let mut a = app();
    let head = a.ed.model.change_head();
    assert!(!crate::collab::live_win::join_open(&a));
    assert!(a.run("data.live_join"));
    assert!(crate::collab::live_win::join_open(&a), "the join form opens");
    assert_eq!(a.ed.model.change_head(), head, "joining is not an edit");
}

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
            // by the part before the dot: a gen-dot prefix literal would count every gen.* text as used
            .filter(|k| matches!(k.split('.').next(), Some("view" | "data" | "gen" | "mgr")))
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
        let known = [OPENS_A_WINDOW, FLIPS_A_SETTING, STILL_SILENT].iter().any(|l| l.contains(&id.as_str()));
        if ran && before == after && !known {
            silent.push(id.clone());
        }
    }
    assert!(silent.is_empty(), "commands that ran and changed nothing visible: {silent:?}");
}

/// Commands that open a window of their own: the window is the answer.
const OPENS_A_WINDOW: &[&str] = &[
    "data.check", "data.clash", "data.clash_report", "data.classify", "data.compare_version", "data.issue_new",
    "data.issues", "data.live_join", "data.merge_file", "data.mesh_convert", "data.mesh_edit", "data.query", "data.src_conflicts",
    "data.src_panel", "gen.rules", "mgr.coords", "mgr.units", "mgr.design_options", "mgr.family_editor", "mgr.family_flex",
    "mgr.family_new", "mgr.keymap", "mgr.level", "mgr.level_rename", "mgr.library", "mgr.load", "mgr.materials", "mgr.pointcloud",
    "mgr.object_styles", "mgr.params", "mgr.phases", "mgr.project_info", "mgr.project_params", "mgr.purge",
    "mgr.schedules", "mgr.scope", "mgr.scripts", "mgr.types", "mgr.workplane", "view.drawing_set", "view.filters",
    "view.goto", "view.range", "view.sheet", "view.sheet_set", "view.template", "view.perf_stats",
];

/// Commands that flip a setting or the camera: the control that shows it is the answer.
const FLIPS_A_SETTING: &[&str] = &[
    "view.gfx_auto", "view.gfx_balanced", "view.gfx_lite", "view.gfx_quality", "view.gfx_speed", "view.grid_toggle",
    "view.ortho_toggle", "view.snap_toggle", "view.section_caps", "view.reveal_3d", "view.zoom_fit",
];

/// No command may stay silent without a reason: this list is empty on purpose.
const STILL_SILENT: &[&str] = &[];

/// A command with something to act on and nothing to say about it: the sweep's state.
#[test]
fn the_empty_commands_answer_in_a_model_with_nothing_to_act_on() {
    let mut a = app();
    for id in ["edit.select_all", "mod.delete", "view.level_up", "view.level_down"] {
        let before = a.ed.status_seq;
        assert!(a.run(id), "{id}");
        assert_ne!(a.ed.status_seq, before, "{id} says why it did nothing");
    }
}

/// T2.5: after Esc the options bar must not keep the name of a tool that has ended.
#[test]
fn no_tool_name_stays_after_esc() {
    use crate::wall_tool::{Event, Key};
    for id in ["mod.align", "mod.move", "mod.copy", "mod.rotate", "mod.mirror", "mod.offset", "mod.trim"] {
        let mut a = crate::layout_contract::app_in(Lang::En);
        if !a.run(id) {
            continue;
        }
        for _ in 0..4 {
            a.ed.handle(Event::Key(Key::Escape));
        }
        assert!(a.active_command().is_none(), "{id} still names itself after Esc: {:?}", a.active_command());
    }
}

const ALIGN: &str = "mod.align";

/// T2.5 rendered: after Esc on Align the window shows no tool title or step hint of it.
#[test]
fn the_window_after_esc_on_align_shows_no_align_title_or_hint() {
    use crate::wall_tool::{Event, Key};
    let draw = |a: &mut EditorApp| {
        let p = crate::layout_contract::probe_on(egui::Id::new("t25"), (1600.0, 900.0), |ctx| a.ui(ctx, None));
        p.text
    };
    let mut a = crate::layout_contract::app_in(Lang::De);
    a.prefs.path = None;
    crate::layout_contract::select_room_walls(&mut a);
    let name = a.label(ALIGN);
    let mut saved = a.ed.selection.clone();
    let selected = draw(&mut a);
    a.ed.selection.clear();
    let before = draw(&mut a);
    a.ed.selection = std::mem::take(&mut saved);
    let _ = selected;
    assert!(a.run(ALIGN));
    let during = draw(&mut a);
    assert!(during.iter().any(|t| t.starts_with(&format!("{name}:"))), "the step hint shows while the tool runs: {during:?}");
    for _ in 0..4 {
        a.ed.handle(Event::Key(Key::Escape));
    }
    // the recent-commands strip names the command for a few seconds: that is not the tool's text
    a.sbar.recent = Default::default();
    let after = draw(&mut a);
    let n = |v: &[String]| v.iter().filter(|t| t.starts_with(&name)).count();
    assert_eq!(n(&after), n(&before), "'{name}' texts after Esc: {:?}", after.iter().filter(|t| t.starts_with(&name)).collect::<Vec<_>>());
}
