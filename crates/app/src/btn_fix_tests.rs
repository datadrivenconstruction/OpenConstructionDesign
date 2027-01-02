// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Button audit fixes (crates/app): each button does what its label says and answers visibly.

use crate::editor::Sel;
use crate::shell::EditorApp;
use crate::tools::Kind;
use ddc_ui::Lang;

fn app() -> EditorApp {
    crate::shot_press::set_screenshot_mode(true);
    let mut a = crate::layout_contract::app_in(Lang::En);
    a.prefs.path = None;
    a
}

fn walled() -> EditorApp {
    let mut a = app();
    room(&mut a);
    a
}

// the app starts in Select; the room is typed with the wall tool
fn room(a: &mut EditorApp) {
    a.ed.set_mode(crate::wall_tool::Mode::Polyline);
    crate::schedule::test_room(&mut a.ed);
    a.ed.set_mode(crate::wall_tool::Mode::Select);
}

fn toast_has(a: &EditorApp, key: &str) -> bool {
    let want = a.sh.cat.t(key);
    a.sh.toasts.live.iter().any(|t| t.text == want)
}

#[test]
fn unpin_with_nothing_pinned_says_so_in_plain_words() {
    let mut a = walled();
    let w = a.ed.walls[0].id;
    a.ed.selection = vec![Sel::Wall(w)];
    assert!(a.run("mod.unpin"));
    assert_eq!(a.ed.status.as_deref(), Some(crate::tr("cmd_buttons.unpin.none", &[]).as_str()));
    // pinned: the same button unpins
    assert!(a.run("mod.pin"));
    assert!(a.ed.model.is_pinned("wall", w).unwrap());
    assert!(a.run("mod.unpin"));
    assert!(!a.ed.model.is_pinned("wall", w).unwrap());
}

#[test]
fn change_type_works_on_the_selection_not_on_the_type_editor() {
    use crate::shell::panels::type_library::with_swap;
    let mut a = walled();
    with_swap(|s| *s = None);
    a.ed.selection.clear();
    assert!(a.run("mod.change_type"));
    assert!(with_swap(|s| s.is_none()), "nothing selected: no dialog");
    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("cmd_buttons.change_type.none").as_str()));
    a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
    assert!(a.run("mod.change_type"));
    assert!(with_swap(|s| s.is_some()), "walls selected: the swap dialog");
    with_swap(|s| *s = None);
}

#[test]
fn units_press_opens_the_dialog_and_changes_nothing_yet() {
    let mut a = app();
    let (before, steps, toasts) = (a.ed.tool.units, a.ed.undo_len(), a.sh.toasts.live.len());
    assert!(!crate::units_win::is_open());
    assert!(a.run("mgr.units"));
    assert!(crate::units_win::is_open(), "the press opens the project units dialog");
    assert_eq!(a.ed.tool.units, before, "only the dialog's OK switches the whole project");
    assert_eq!((a.ed.undo_len(), a.sh.toasts.live.len()), (steps, toasts));
    // a second press keeps the dialog and the units
    assert!(a.run("mgr.units"));
    assert_eq!(a.ed.tool.units, before);
}

#[test]
fn underlay_press_gives_feedback_both_ways() {
    let mut a = app();
    assert!(a.ed.underlay_on);
    assert!(a.run("view.underlay"));
    assert!(!a.ed.underlay_on);
    assert!(toast_has(&a, "cmd_buttons.underlay.off"));
    assert!(a.run("view.underlay"));
    assert!(a.ed.underlay_on);
    assert!(toast_has(&a, "cmd_buttons.underlay.none") || toast_has(&a, "cmd_buttons.underlay.on"));
}

#[test]
fn workplane_sentence_always_names_the_level() {
    let a = app();
    let said = crate::edit3d::wp_win::describe(&a.view.e3, &a.ed, &a.sh.cat);
    let name = a.ed.level_name();
    assert!(!name.is_empty());
    assert!(said.contains(&name), "{said}");
    assert!(!said.starts_with(','), "{said}");
}

#[test]
fn purge_offers_everything_but_preselects_nothing() {
    let mut a = app();
    a.ed.model
        .add_wall_type("spare", &[ddc_model::LayerSpec { material: "m".into(), thickness: 0.1 }])
        .unwrap();
    a.ed.model
        .add_wall_type("spare 2", &[ddc_model::LayerSpec { material: "m".into(), thickness: 0.1 }])
        .unwrap();
    assert!(a.run("mgr.purge"));
    let items = a.data.purge.as_ref().expect("window open");
    assert!(items.len() >= 2);
    assert!(items.iter().all(|i| !i.1), "no tick the person did not make");
}

#[test]
fn equipment_arms_its_own_tool_with_equipment_families_only() {
    let mut a = app();
    assert!(a.run("mep.equipment"));
    let t = a.ed.model_tool().expect("tool armed");
    assert_eq!(t.kind, Kind::Equipment);
    assert_ne!(t.kind, Kind::Component);
    assert!(!t.types.is_empty(), "the library has equipment");
    let lib = ddc_model::library().unwrap();
    for label in &t.types {
        let fam = label.split(" : ").next().unwrap();
        let f = lib.iter().find(|f| f.name == fam).expect("family of the label");
        assert_eq!(f.category, ddc_model::CompCategory::Equipment, "{label}");
    }
    assert!(a.run("arch.component"));
    assert_eq!(a.ed.model_tool().unwrap().kind, Kind::Component);
}

#[test]
fn duplicate_buttons_are_one_command() {
    let mut a = app();
    for (dup, one) in [
        ("mgr.coords", "mgr.project_info"),
        ("mep.check_system", "mep.system"),
    ] {
        assert_eq!(a.sh.reg.resolve(dup), one, "{dup}");
        assert!(a.sh.ribbon.enabled(&a.sh.reg, dup), "{dup} still runs");
    }
    assert!(a.run("mgr.coords"));
    assert!(crate::data_ui::info_open(), "same window as project info");
}

#[test]
fn level_delete_with_content_asks_once_without_a_second_answer() {
    let mut a = app();
    let upper = a.ed.add_level("Upper", 3.0).unwrap();
    a.ed.set_level(upper);
    room(&mut a);
    a.ed.status = None;
    let before = a.ed.levels().len();
    assert!(a.run("mgr.level_delete"));
    assert_eq!(a.ed.levels().len(), before, "nothing is deleted before the answer");
    assert!(
        a.ed.status.as_deref().is_none_or(|s| !s.to_lowercase().contains("nothing was deleted")),
        "the window carries the summary: {:?}",
        a.ed.status
    );
}

#[test]
fn place_with_sheets_opens_the_first_instead_of_asking_for_a_new_one() {
    let mut a = app();
    let id = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "a")).unwrap();
    crate::sheet_view::deactivate();
    assert!(a.run("view.place"));
    assert_eq!(crate::sheet_view::active(), Some(id));
    assert!(!toast_has(&a, "shv.open_a_sheet_or_create_one"), "no toast over the opened sheet");
    crate::sheet_view::deactivate();
}

#[test]
fn data_table_toast_says_a_table_opened() {
    let mut a = app();
    assert!(a.run("data.table"));
    assert!(toast_has(&a, "cmd_buttons.table.opened"));
    assert!(
        a.sh.toasts.live.iter().any(|t| t.command.as_deref() == Some("ui.layout.back")),
        "the way back stays"
    );
}

#[test]
fn fitting_button_selects_the_fittings_of_the_level_when_no_run_is_selected() {
    let mut a = app();
    a.ed.selection.clear();
    assert!(a.run("mep.fitting"));
    // an empty model has no fitting: the hint stays, the selection stays empty
    assert!(a.ed.selection.is_empty());
    assert!(a.ed.status.is_some());
}

fn with_door(kind: &str) -> (EditorApp, i64) {
    let mut a = walled();
    let spec = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: kind.into() };
    let id = a.ed.model.add_opening(a.ed.walls[0].id, &spec).unwrap();
    a.ed.reload().unwrap();
    a.ed.selection = vec![Sel::Opening(id)];
    (a, id)
}

#[test]
fn a_door_and_a_window_get_the_buttons_made_for_them() {
    for kind in ["door", "window"] {
        let (a, id) = with_door(kind);
        let (cat, name) = a.selection_category().unwrap();
        assert_eq!(cat, kind);
        assert!(!name.contains('.'), "raw key: {name}");
        let ids: Vec<_> = a.sh.reg.contextual(&cat).into_iter().map(|c| c.id.clone()).collect();
        for want in ["mod.wall_edit", "mod.distribute", "mod.demolish"] {
            assert!(ids.iter().any(|x| x == want), "{kind}: no {want} on the ribbon");
        }
        let menu = crate::quick::menu::items(&a.ed, &a.sh.reg, None, false, 0, &|_| true);
        assert!(menu.iter().any(|x| x == "edit.flip_hand"), "{kind}: no flip in the menu: {menu:?}");
        assert!(!menu.iter().any(|x| x == "mod.family_make"), "{kind}: a family from an opening");
        let said = crate::elem::panel_rule::kinds(&a.ed, &[Sel::Opening(id)]);
        assert!(!said.contains('.'), "raw key in a refusal: {said}");
    }
}

#[test]
fn a_command_names_only_categories_a_selection_can_have() {
    let a = app();
    let mut bad = vec![];
    for c in a.sh.reg.all() {
        for k in &c.context {
            let k = k.trim_start_matches('!');
            if k != "*" && !crate::selection::CATEGORIES.contains(&k) {
                bad.push(format!("{}: {k}", c.id));
            }
        }
    }
    assert!(bad.is_empty(), "never shown for these: {bad:?}");
}

#[test]
fn a_3d_tool_pressed_from_the_plan_starts_and_is_not_switched_off() {
    let mut a = walled();
    for id in ["e3d.wall", "e3d.measure.angle"] {
        assert!(a.run(id));
        let lit = a.active_command();
        assert!(lit.is_some(), "{id}: no tool in 3D");
        assert!(a.run("view.plan"));
        assert!(a.run(id));
        assert!(a.view3d, "{id}: still the plan");
        assert_eq!(a.active_command(), lit, "{id}: the second press left no tool");
    }
    // in sight, a second press of the button ends the tool as before
    assert!(a.run("e3d.wall"));
    assert_eq!(a.active_command(), Some("e3d.wall"));
    assert!(a.run("e3d.wall"));
    assert_eq!(a.active_command(), None);
}

#[test]
fn a_form_stays_in_3d_and_says_why_the_plan_opens_over_a_sheet() {
    let mut a = walled();
    a.view3d = true;
    assert!(a.run("mass.push_pull"));
    assert!(a.view3d, "a tool that picks in 3D stays there");
    assert!(!toast_has(&a, "status.mass.plan_opened"));
    assert!(a.run("mass.extrude"));
    assert!(a.view3d, "an outline is drawn in 3D as in the plan");
    assert!(!toast_has(&a, "status.mass.plan_opened"));
    a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-103", "b")).unwrap();
    assert!(a.run("view.place"));
    assert!(crate::sheet_view::active().is_some());
    a.view3d = true;
    assert!(a.run("mass.blend"));
    assert!(!a.view3d);
    assert!(toast_has(&a, "status.mass.plan_opened"));
    crate::sheet_view::deactivate();
}

#[test]
fn a_drawing_tool_does_not_start_behind_an_open_sheet() {
    let mut a = walled();
    let sheet = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-102", "b")).unwrap();
    let mut hidden = vec![];
    for id in ["arch.wall", "arch.door", "arch.floor", "mass.extrude", "mass.push_pull", "e3d.wall", "e3d.wp_level"] {
        crate::sheet_view::deactivate();
        assert!(a.run("view.place"));
        assert_eq!(crate::sheet_view::active(), Some(sheet));
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        a.ed.opening_mode = false;
        crate::quick::defaults::track(&mut a);
        assert!(a.run(id), "{id}");
        crate::quick::defaults::track(&mut a);
        if crate::sheet_view::active().is_some() {
            hidden.push(id);
        }
    }
    crate::sheet_view::deactivate();
    assert!(hidden.is_empty(), "the sheet covers the tool: {hidden:?}");
}

#[test]
fn a_refused_group_edit_keeps_its_list() {
    let mut a = walled();
    let w: Vec<i64> = a.ed.walls.iter().map(|w| w.id).collect();
    a.ed.model.group_create("A", &[("wall", w[0])]).unwrap();
    a.ed.model.group_create("B", &[("wall", w[2])]).unwrap();
    a.ed.reload().unwrap();
    a.ed.selection = vec![Sel::Wall(w[0])];
    assert!(a.run("mod.group_edit"));
    a.ed.selection.clear();
    assert!(a.run("mod.group_add"));
    assert_eq!(a.ed.status, Some(crate::tr("clip.nothing_selected", &[])));
    // a member of another group is refused; the edit goes on
    a.ed.selection = vec![Sel::Wall(w[2])];
    assert!(a.run("mod.group_add"));
    assert!(a.run("mod.group_finish"));
    assert_ne!(a.ed.status, Some(crate::tr("clip.group_updated", &[])));
    assert!(a.run("mod.group_remove"));
    assert_eq!(a.ed.status, Some(crate::tr("clip.member_removed", &[])), "the edit was lost");
    assert!(a.run("mod.group_finish"));
    assert_eq!(a.ed.status, Some(crate::tr("clip.group_updated", &[])));
}

#[test]
fn show_reinforcement_answers_when_the_model_has_none() {
    let mut a = walled();
    let on = a.ed.hosted.rebar;
    assert!(a.run("str.rebar_toggle"));
    assert_eq!(a.ed.status, Some(crate::tr("rebar.schedule.empty", &[])));
    assert_eq!(a.ed.hosted.rebar, on, "nothing to show or hide, so the switch stays");
}
