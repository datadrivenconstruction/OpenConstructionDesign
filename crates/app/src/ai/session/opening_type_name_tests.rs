// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door or window takes another library type by its name: any letter case, or the start of
//! one name; an unknown or ambiguous name changes nothing and names the candidates.
use super::*;
use crate::ai::session::pure_exec::PureRun;
use ddc_geom::component::gen::{door, window, DoorKind, WindowKind};
use serde_json::json;

fn width_of(r: &mut PureRun, id: i64) -> f64 {
    let rows = crate::elem::api::describe(&r.core_mut().ed.model, "opening", id).unwrap();
    rows.into_iter().find(|x| x.name == "width").and_then(|x| x.value?.parse().ok()).expect("width")
}

fn setup() -> (PureRun, i64, i64) {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let wt = ed.model.add_wall_type("W200", &[ddc_model::LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
    let w = ddc_model::WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    ed.model.add_wall(&w).unwrap();
    ed.model.load_family(&door(DoorKind::Double)).unwrap();
    ed.model.load_family(&door(DoorKind::Sliding)).unwrap();
    ed.model.load_family(&window(WindowKind::Casement)).unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "opening_type_name");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "door", "items": [{"wall": "wall:1", "along": 2.0}]}));
    assert!(!o.is_error, "{}", o.text);
    let o2 = r.call("create_elements", &json!({"title": "t", "cat": "window", "items": [{"wall": "wall:1", "along": 6.0}]}));
    assert!(!o2.is_error, "{}", o2.text);
    let id = |o: &ToolOutcome| -> i64 {
        let v: J = serde_json::from_str(&o.text).unwrap();
        v["created"][0].as_str().unwrap().rsplit(':').next().unwrap().parse().unwrap()
    };
    let (d, w) = (id(&o), id(&o2));
    (r, d, w)
}

fn set(r: &mut PureRun, id: i64, name: &str) -> ToolOutcome {
    r.call("elem_set_type", &json!({"title": "t", "ref": format!("opening:{id}"), "type": name}))
}

#[test]
fn a_door_takes_a_library_type_by_name_in_one_undo_step_and_undo_restores() {
    let (mut r, d, _) = setup();
    let (was_ty, was_w) = (r.core_mut().ed.model.opening_type(d).unwrap(), width_of(&mut r, d));
    let o = set(&mut r, d, "2400 X 2200");
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().ed.model.opening_type(d).unwrap();
    assert_ne!(now, was_ty);
    assert!((width_of(&mut r, d) - 2.4).abs() < 1e-9);
    r.core_mut().ed.model.undo().unwrap();
    assert_eq!(r.core_mut().ed.model.opening_type(d).unwrap(), was_ty);
    assert!((width_of(&mut r, d) - was_w).abs() < 1e-9);
}

#[test]
fn a_unique_start_of_a_name_picks_the_type() {
    let (mut r, d, _) = setup();
    let o = set(&mut r, d, "2400");
    assert!(!o.is_error, "{}", o.text);
    assert!((width_of(&mut r, d) - 2.4).abs() < 1e-9);
}

#[test]
fn an_unknown_or_ambiguous_name_changes_nothing_and_names_the_candidates() {
    let (mut r, d, _) = setup();
    let (ty, w) = (r.core_mut().ed.model.opening_type(d).unwrap(), width_of(&mut r, d));
    let o = set(&mut r, d, "nonesuch");
    assert!(o.is_error && o.text.contains("no type") && o.text.contains("Door Sliding: 2400 x 2200"), "{}", o.text);
    let o = set(&mut r, d, "door");
    assert!(o.is_error && o.text.contains("ambiguous") && o.text.contains("Door Double") && o.text.contains("Door Sliding"), "{}", o.text);
    assert_eq!(r.core_mut().ed.model.opening_type(d).unwrap(), ty);
    assert!((width_of(&mut r, d) - w).abs() < 1e-9);
}

#[test]
fn a_window_takes_a_library_type_by_name_and_a_door_type_is_not_offered() {
    let (mut r, _, win) = setup();
    let o = set(&mut r, win, "1800 x 1500");
    assert!(!o.is_error, "{}", o.text);
    assert!((width_of(&mut r, win) - 1.8).abs() < 1e-9);
    let o = set(&mut r, win, "2400 x 2200");
    assert!(o.is_error && o.text.contains("no type"), "{}", o.text);
}

#[test]
fn the_hand_command_resolves_names_with_the_same_function() {
    let (mut r, d, _) = setup();
    let ed = &mut r.core_mut().ed;
    ed.reload().unwrap();
    ed.set_opening_type_named(d, "door sliding: 2400 x 2200").unwrap();
    assert!((ed.opening(d).unwrap().width - 2.4).abs() < 1e-9);
    assert!(ed.set_opening_type_named(d, "nonesuch").is_err());
    assert!(ed.set_opening_type_named(d, "door").is_err());
    ed.undo();
    assert!((ed.opening(d).unwrap().width - 0.9).abs() < 1e-9);
}
