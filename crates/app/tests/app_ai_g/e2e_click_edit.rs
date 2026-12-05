// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A roof the assistant built, then changed by hand through the bar over the selection
//! (`click_edit`): slope, slope per edge, overhang, type, walls up to it, move, turn, copy,
//! delete. Every change is one undo step and runs the assistant's own steps.

use crate::e2e_ai_common::*;
use ddc_app::ai::modify_plan::ModifyAct;
use ddc_app::click_edit as ce;
use ddc_app::editor::structx::ROOF_CODE;
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use ddc_model::RoofKind;
use serde_json::json;

fn roofs(ed: &Editor) -> Vec<i64> {
    let mut st = ed.model.sql().prepare("SELECT id FROM roof ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

fn value(ed: &Editor, t: &str, id: i64, name: &str) -> f64 {
    let v = api::own_value(&ed.model, t, id, name).and_then(|r| r.value).unwrap();
    ddc_model::num_text::parse_stored(&v).unwrap_or_else(|| panic!("{t}.{name}: {v}"))
}

fn slopes(ed: &Editor, id: i64) -> Vec<Option<f64>> {
    match ed.model.roof(id).unwrap().kind {
        RoofKind::Footprint { slopes, .. } => slopes,
        _ => panic!("footprint roof"),
    }
}

fn ring(ed: &Editor, id: i64) -> Vec<(f64, f64)> {
    match ed.model.roof(id).unwrap().kind {
        RoofKind::Footprint { ring, .. } => ring,
        _ => panic!("footprint roof"),
    }
}

/// One change through the bar's steps: exactly one more undo step.
fn change(ed: &mut Editor, steps: Vec<ddc_app::ai::modify_plan::ToolStep>, what: &str) {
    assert!(!steps.is_empty(), "{what}: nothing to change");
    let n = ed.undo_len();
    ce::run(ed, steps).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(ed.undo_len(), n + 1, "{what}: one undo step");
}

#[test]
fn a_roof_the_assistant_built_is_changed_by_hand_moved_deleted_and_undone() {
    let mut ed = walls();
    let call = json!({"title": "Roof", "cat": "roof",
        "items": [{"ring": [[0, 0], [10, 0], [10, 6], [0, 6]], "slope": 30, "overhang": 0.5, "offset": 3}]});
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", call)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "create_elements: {}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    let id = *roofs(&ed).last().expect("the assistant's roof");
    let built = ed.undo_len();
    let r_built = ring(&ed, id);

    // a click selects it: the bar reads one roof and its values
    ed.selection = vec![Sel::Ext(ROOF_CODE, id)];
    let items = ce::items(&ed.selection);
    assert_eq!(items, vec![("roof", id)]);
    let fs = ce::fields(&ed.model, &items);
    let names: Vec<&str> = fs.iter().map(|f| f.name).collect();
    assert_eq!(&names[..2], ["slope", "overhang"], "roofs: slope first");
    assert!((value(&ed, "roof", id, "slope") - 30.0).abs() < 1e-6);

    let steps = ce::set_steps(&ed.model, &items, "slope", "35");
    change(&mut ed, steps, "slope");
    assert!(slopes(&ed, id).iter().all(|s| s.is_some_and(|d| (d - 35.0).abs() < 1e-6)));
    // the short edges become gables, the long ones keep 35
    let e = ce::roof_edges(&ed.model, &items).unwrap();
    assert_eq!(e.len(), 4);
    let gabled = vec![Some(35.0), None, Some(35.0), None];
    change(&mut ed, vec![ce::edges_step(id, &gabled)], "edges");
    assert_eq!(slopes(&ed, id), gabled);
    let steps = ce::set_steps(&ed.model, &items, "overhang", "0.8");
    change(&mut ed, steps, "overhang");
    assert!((value(&ed, "roof", id, "overhang") - 0.8).abs() < 1e-6);
    if let Some(t) = ce::types(&ed.model, &items) {
        if let Some(other) = t.options.iter().find(|o| Some(o.0) != t.current) {
            let steps = ce::type_steps(&ed.model, &items, other.0);
            change(&mut ed, steps, "type");
            assert_eq!(ce::types(&ed.model, &items).unwrap().current, Some(other.0));
        }
    }

    // the walls under it run up to it, as a group of two
    let walls: Vec<(&'static str, i64)> = ed.walls.iter().map(|w| ("wall", w.id)).collect();
    assert_eq!(walls.len(), 2);
    let attached: std::collections::HashMap<i64, Option<i64>> =
        walls.iter().map(|&(_, w)| (w, ed.model.wall_top_roof(w).unwrap())).collect();
    // a roof built over walls may already hold them: let them go first, then attach as a group
    if walls.iter().any(|&(_, w)| ed.model.wall_top_roof(w).unwrap().is_some()) {
        let steps = ce::set_steps(&ed.model, &walls, "top_roof", "null");
        change(&mut ed, steps, "walls off the roof");
        assert!(walls.iter().all(|&(_, w)| ed.model.wall_top_roof(w).unwrap().is_none()));
    }
    let steps = ce::set_steps(&ed.model, &walls, "top_roof", &id.to_string());
    change(&mut ed, steps, "walls to the roof");
    for &(_, w) in &walls {
        assert_eq!(ed.model.wall_top_roof(w).unwrap(), Some(id));
    }

    // move, turn and copy: the modify step the assistant compiles to
    let r0 = ring(&ed, id);
    change(&mut ed, vec![ce::act_step(&items, ModifyAct::Move { by: (2.0, 1.0, 0.0) }).unwrap()], "move");
    assert!((ring(&ed, id)[0].0 - r0[0].0 - 2.0).abs() < 1e-9);
    change(
        &mut ed,
        vec![ce::act_step(&items, ModifyAct::Rotate { center: (7.0, 4.0), deg: 90.0, copy: false }).unwrap()],
        "rotate",
    );
    assert_ne!(ring(&ed, id), r0);
    let n = roofs(&ed).len();
    change(&mut ed, vec![ce::act_step(&items, ModifyAct::Copy { by: vec![(20.0, 0.0, 0.0)] }).unwrap()], "copy");
    assert_eq!(roofs(&ed).len(), n + 1);

    // delete, the bar's last button, is the editor's delete: one step back
    ed.selection = vec![Sel::Ext(ROOF_CODE, id)];
    let before = ed.undo_len();
    ed.delete_selection();
    assert!(!roofs(&ed).contains(&id), "deleted");
    assert_eq!(ed.undo_len(), before + 1);
    ed.undo();
    assert!(roofs(&ed).contains(&id), "undo brings it back");

    // every hand change undoes one by one, back to the roof the assistant built
    while ed.undo_len() > built {
        ed.undo();
    }
    assert_eq!(roofs(&ed), vec![id]);
    assert!((value(&ed, "roof", id, "slope") - 30.0).abs() < 1e-6);
    assert!((value(&ed, "roof", id, "overhang") - 0.5).abs() < 1e-6);
    assert_eq!(ring(&ed, id), r_built);
    for &(_, w) in &walls {
        assert_eq!(ed.model.wall_top_roof(w).unwrap(), attached[&w], "wall {w} back as built");
    }
}
