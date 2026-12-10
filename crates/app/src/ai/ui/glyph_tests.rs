// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use std::collections::BTreeSet;

/// Icons of the editor's commands (fragment `icon` or the `command_icons` binding).
fn command_icons() -> BTreeSet<String> {
    let reg = ddc_ui::commands::Registry::builtin();
    let mut out: BTreeSet<String> = reg.all().iter().map(|c| c.icon.clone()).filter(|i| !i.is_empty()).collect();
    out.extend(ddc_ui::commands::command_icons().values().cloned());
    out
}

#[test]
fn ai_glyphs_are_embedded() {
    let names = ddc_ui::icons::names();
    for (what, icon) in ALL {
        assert!(names.contains(&icon), "{what}: icon {icon} is not in the embedded set");
    }
}

#[test]
fn ai_controls_do_not_borrow_editor_command_icons() {
    // same meaning as the command: stop/close, Edit > Undo, the undo history panel
    let same = ["step_cancelled", "receipt_undone", "receipt_later"];
    let cmds = command_icons();
    let borrowed: Vec<String> = ALL
        .iter()
        .filter(|(what, icon)| !same.contains(what) && cmds.contains(*icon))
        .map(|(what, icon)| format!("{what}={icon}"))
        .collect();
    assert!(borrowed.is_empty(), "AI controls drawn with an editor command's icon: {borrowed:?}");
}

#[test]
fn ai_glyphs_are_distinct() {
    let set: BTreeSet<&str> = ALL.iter().map(|(_, i)| *i).collect();
    assert_eq!(set.len(), ALL.len(), "two AI controls share one icon: {:?}", ALL);
}

#[test]
fn a_finished_step_shows_a_tick_and_a_failed_one_a_stop_sign() {
    // "check" is the model-check command (a cube with a tick), "warning" means "look", not "failed"
    assert_eq!(STEP_OK, "check-mark");
    assert_eq!(STEP_FAILED, "error");
}
