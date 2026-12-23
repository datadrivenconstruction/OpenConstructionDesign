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
    rows.into_iter()
        .find(|x| x.name == "width")
        .and_then(|x| x.value?.parse().ok())
        .expect("width")
}

fn setup_ed() -> (crate::editor::Editor, i64, i64) {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let wt = ed
        .model
        .add_wall_type(
            "W200",
            &[ddc_model::LayerSpec {
                material: "masonry".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let w = ddc_model::WallSpec {
        a: (0.0, 0.0),
        b: (8.0, 0.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    let wall = ed.model.add_wall(&w).unwrap();
    ed.model.load_family(&door(DoorKind::Double)).unwrap();
    ed.model.load_family(&door(DoorKind::Sliding)).unwrap();
    ed.model.load_family(&window(WindowKind::Casement)).unwrap();
    let spec = |along, width, sill, height, kind: &str| ddc_model::OpeningSpec {
        along,
        width,
        sill,
        height,
        kind: kind.into(),
    };
    let d = ed
        .model
        .add_opening_typed(
            wall,
            &spec(1.55, 0.9, 0.0, 2.1, "door"),
            ddc_model::Swing::default(),
            None,
        )
        .unwrap()
        .0;
    let win = ed
        .model
        .add_opening_typed(
            wall,
            &spec(5.4, 1.2, 0.9, 1.2, "window"),
            ddc_model::Swing::default(),
            None,
        )
        .unwrap()
        .0;
    ed.level = lv;
    ed.reload().unwrap();
    (ed, d, win)
}

fn setup() -> (PureRun, i64, i64) {
    let (ed, d, win) = setup_ed();
    (PureRun::of_editor(&ed, "opening_type_name"), d, win)
}

fn set(r: &mut PureRun, id: i64, name: &str) -> ToolOutcome {
    r.call(
        "elem_set_type",
        &json!({"title": "t", "ref": format!("opening:{id}"), "type": name}),
    )
}

#[test]
fn a_door_takes_a_library_type_by_name_in_one_undo_step_and_undo_restores() {
    let (mut r, d, _) = setup();
    let (was_ty, was_w) = (
        r.core_mut().ed.model.opening_type(d).unwrap(),
        width_of(&mut r, d),
    );
    let o = set(&mut r, d, "2400 X 2200");
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().ed.model.opening_type(d).unwrap();
    assert_ne!(now, was_ty);
    assert!((width_of(&mut r, d) - 2.4).abs() < 1e-9);
    // the hand command is one undo step too
    let (mut ed, d, _) = setup_ed();
    let (was_ty, was_w) = (
        ed.model.opening_type(d).unwrap(),
        ed.opening(d).unwrap().width,
    );
    ed.set_opening_type_named(d, "2400 X 2200").unwrap();
    assert_ne!(ed.model.opening_type(d).unwrap(), was_ty);
    ed.undo();
    assert_eq!(ed.model.opening_type(d).unwrap(), was_ty);
    assert!((ed.opening(d).unwrap().width - was_w).abs() < 1e-9);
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
    let (ty, w) = (
        r.core_mut().ed.model.opening_type(d).unwrap(),
        width_of(&mut r, d),
    );
    let o = set(&mut r, d, "nonesuch");
    assert!(
        o.is_error && o.text.contains("no type") && o.text.contains("Door Sliding: 2400 x 2200"),
        "{}",
        o.text
    );
    let o = set(&mut r, d, "door");
    assert!(
        o.is_error
            && o.text.contains("ambiguous")
            && o.text.contains("Door Double")
            && o.text.contains("Door Sliding"),
        "{}",
        o.text
    );
    assert_eq!(r.core_mut().ed.model.opening_type(d).unwrap(), ty);
    assert!((width_of(&mut r, d) - w).abs() < 1e-9);
}

#[test]
fn a_window_takes_a_library_type_by_name_and_a_door_type_is_not_offered() {
    let (mut r, _, win) = setup();
    let o = set(&mut r, win, "window casement: 1800 x 1500");
    assert!(!o.is_error, "{}", o.text);
    assert!((width_of(&mut r, win) - 1.8).abs() < 1e-9);
    let o = set(&mut r, win, "2400 x 2200");
    assert!(o.is_error && o.text.contains("no type"), "{}", o.text);
}

#[test]
fn the_hand_command_resolves_names_with_the_same_function() {
    let (mut ed, d, _) = setup_ed();
    ed.set_opening_type_named(d, "door sliding: 2400 x 2200")
        .unwrap();
    assert!((ed.opening(d).unwrap().width - 2.4).abs() < 1e-9);
    assert!(ed.set_opening_type_named(d, "nonesuch").is_err());
    assert!(ed.set_opening_type_named(d, "door").is_err());
    ed.undo();
    assert!((ed.opening(d).unwrap().width - 0.9).abs() < 1e-9);
}

#[test]
fn a_door_and_a_component_swap_to_a_loaded_family_by_its_name() {
    let (mut r, d, _) = setup();
    let o = set(&mut r, d, "door sliding");
    assert!(!o.is_error, "{}", o.text);
    let m = &r.core_mut().ed.model;
    let fam = m.family_id("Door Sliding").unwrap().unwrap();
    let ty = m.opening_type(d).unwrap().unwrap();
    assert!(
        m.comp_types(fam).unwrap().iter().any(|t| t.0 == ty),
        "the door is of the sliding family"
    );
    // a free component: a chair becomes a table where it stands
    let (mut ed, ..) = setup_ed();
    let table = ed.model.load_library_family("Table").unwrap();
    let chair = ed.model.load_library_family("Chair").unwrap();
    let ct = ed.model.comp_types(chair).unwrap()[0].0;
    let c = ed
        .model
        .add_component(&ddc_model::CompSpec::at(ed.level, ct, 2.0, 3.0))
        .unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "family_swap_name");
    let o = r.call(
        "elem_set_type",
        &json!({"title": "t", "ref": format!("comp:{c}"), "type": "TABLE"}),
    );
    assert!(!o.is_error, "{}", o.text);
    let m = &r.core_mut().ed.model;
    let s = m.component(c).unwrap();
    assert!(
        m.comp_types(table).unwrap().iter().any(|t| t.0 == s.ctype),
        "now a table"
    );
    assert_eq!((s.at.0, s.at.1), (2.0, 3.0));
}

#[test]
fn a_component_swaps_to_a_library_family_that_is_loaded_on_the_way() {
    let (mut ed, ..) = setup_ed();
    let chair = ed.model.load_library_family("Chair").unwrap();
    let ct = ed.model.comp_types(chair).unwrap()[0].0;
    let c = ed
        .model
        .add_component(&ddc_model::CompSpec::at(ed.level, ct, 2.0, 3.0))
        .unwrap();
    ed.reload().unwrap();
    assert_eq!(ed.model.family_id("Table").unwrap(), None, "not loaded yet");
    let mut r = PureRun::of_editor(&ed, "family_swap_library");
    let o = r.call(
        "elem_set_type",
        &json!({"title": "t", "ref": format!("comp:{c}"), "type": "table"}),
    );
    assert!(!o.is_error, "{}", o.text);
    let m = &r.core_mut().ed.model;
    let table = m.family_id("Table").unwrap().expect("loaded by the swap");
    let s = m.component(c).unwrap();
    assert!(
        m.comp_types(table).unwrap().iter().any(|t| t.0 == s.ctype),
        "now a table"
    );
    assert_eq!((s.at.0, s.at.1), (2.0, 3.0));
    let o = r.call(
        "elem_set_type",
        &json!({"title": "t", "ref": format!("comp:{c}"), "type": "No Such Family"}),
    );
    assert!(o.is_error, "an unknown name still refuses: {}", o.text);
}

#[test]
fn elem_set_swaps_a_nested_part_on_one_instance() {
    let (mut ed, ..) = setup_ed();
    let def = "family Tbl\ncategory furniture\nnest L1 Leg type(A) at(0, 0, 0)\nbegin\nfamily Leg\ncategory furniture\nparam S length type 50mm\nextrude P rect(0, 0, S, S) z(0, S)\ntype \"A\" S=40mm\ntype \"B\" S=60mm\nend\ntype \"T\"\n";
    let fid = ed.model.load_family(def).unwrap();
    let t = ed.model.comp_types(fid).unwrap()[0].0;
    let c = ed
        .model
        .add_component(&ddc_model::CompSpec::at(ed.level, t, 0.0, 0.0))
        .unwrap();
    let other = ed
        .model
        .add_component(&ddc_model::CompSpec::at(ed.level, t, 2.0, 0.0))
        .unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "nest_swap");
    let o = r.call("elem_describe", &json!({"ref": format!("comp:{c}")}));
    assert!(
        o.text.contains("nest:L1") && o.text.contains("Leg:B"),
        "{}",
        o.text
    );
    let o = r.call(
        "elem_set",
        &json!({"title": "t", "ref": format!("comp:{c}"), "name": "nest:L1", "value": "leg:b"}),
    );
    assert!(!o.is_error, "{}", o.text);
    let m = &r.core_mut().ed.model;
    assert_eq!(m.nest_parts(c).unwrap()[0].target, "Leg:B");
    assert_eq!(
        m.nest_parts(other).unwrap()[0].target,
        "Leg:A",
        "only this instance"
    );
    assert_eq!(m.component(c).unwrap().ctype, t, "the type stays");
    let o = r.call(
        "elem_set",
        &json!({"title": "t", "ref": format!("comp:{c}"), "name": "nest:L1", "value": "Leg:Z"}),
    );
    assert!(
        o.is_error && o.text.contains("Leg:A"),
        "refusal lists the choices: {}",
        o.text
    );
    let o = r.call(
        "elem_set",
        &json!({"title": "t", "ref": format!("comp:{c}"), "name": "nest:L1", "value": ""}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert!(!r.core_mut().ed.model.nest_parts(c).unwrap()[0].swapped);
}
