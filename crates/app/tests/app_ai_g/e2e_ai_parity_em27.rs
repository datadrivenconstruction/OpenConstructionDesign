// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Footings, strip footings, rafts and terrains edited by the assistant and by hand end the same:
//! move, copy, turn, mirror and delete through the ribbon tools and the Delete key on one twin and
//! the modify calls on the other; panel values through the structure panel and update_elements.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::{Editor, OpFn};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::{FootingSpec, FootingStep, RaftSpec, StripFootingSpec, TopoSpec};
use serde_json::{json, Value as J};
use std::sync::Arc;

const KINDS: [&str; 4] = ["iso_footing", "strip_footing", "raft", "toposolid"];

fn add(ed: &mut Editor, table: &str) -> i64 {
    let level = ed.level;
    let material = || "Concrete".to_string();
    let square = vec![(2.0, 2.0), (8.0, 2.0), (8.0, 6.0), (2.0, 6.0)];
    let m = &mut ed.model;
    match table {
        "iso_footing" => m.add_footing(&FootingSpec {
            level,
            column: None,
            at: (4.0, 3.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 1.2, l: 1.2, h: 0.5 }],
            top_offset: 0.0,
            material: material(),
        }),
        "strip_footing" => m
            .add_strip_footings(&[StripFootingSpec {
                level,
                wall: None,
                a: (2.0, 3.0),
                b: (8.0, 3.0),
                bulge: 0.0,
                width: 0.6,
                depth: 0.4,
                ecc: 0.0,
                top_offset: 0.0,
                material: material(),
            }])
            .map(|v| v[0]),
        "raft" => m.add_raft(&RaftSpec {
            level,
            ring: square,
            thickness: 0.4,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: 0.0,
            material: material(),
        }),
        _ => m.add_toposolid(&TopoSpec {
            name: "Ground".into(),
            thickness: 2.0,
            material: "earth".into(),
            points: vec![(2.0, 2.0, 0.0), (8.0, 2.0, 0.5), (8.0, 6.0, 1.0), (2.0, 6.0, 0.0)],
            ..Default::default()
        }),
    }
    .unwrap()
}

fn fixture(table: &str) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = add(&mut ed, table);
    ed.reload().unwrap();
    (ed, id)
}

fn target(table: &str, id: i64) -> J {
    json!({"refs": [format!("{table}:{id}")]})
}

fn select(ed: &mut Editor, table: &str, id: i64) {
    let sel = ddc_app::elem::by_table(table).and_then(|f| f.sel(id)).expect("selectable");
    ed.selection = vec![sel];
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(table: &str, name: &str, args: J, hand: impl Fn(&mut Editor, i64)) {
    let what = format!("{table} {name}");
    let (mut ed, id) = fixture(table);
    let before = live_hash(&ed.model);
    let mut args = args;
    args["target"] = target(table, id);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{what}: {results:?}");
    assert!(!results[0].1, "{what}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{what}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tid) = fixture(table);
    assert_eq!(id, tid);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tid);
    assert_ne!(live_hash(&twin.model), untouched, "{what}: the hand path changed nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), &what);
}

fn two_clicks(ed: &mut Editor, table: &str, id: i64, tool: &str) {
    select(ed, table, id);
    assert!(ddc_app::interact::script::arm(ed, tool), "{tool}");
    ed.handle(Event::Click(v2(1.0, 1.0)));
    ed.handle(Event::Click(v2(1.0, 9.0)));
}

#[test]
fn moving_footings_rafts_and_terrains_matches_the_move_tool() {
    for t in KINDS {
        let args = json!({"title": "Move", "by": [0.0, 8.0]});
        same_as_hand(t, "move_elements", args, |ed, id| two_clicks(ed, t, id, "MV"));
    }
}

#[test]
fn copying_footings_rafts_and_terrains_matches_the_copy_tool() {
    for t in KINDS {
        let args = json!({"title": "Copy", "offsets": [[0.0, 8.0]]});
        same_as_hand(t, "copy_elements", args, |ed, id| two_clicks(ed, t, id, "CO"));
    }
}

#[test]
fn mirroring_footings_rafts_and_terrains_matches_the_mirror_tool() {
    for t in KINDS {
        // the drawn axis keeps the original, as the ribbon's mirror does by default
        let args = json!({"title": "Mirror", "a": [1.0, 1.0], "b": [1.0, 9.0], "copy": true});
        same_as_hand(t, "mirror_elements", args, |ed, id| two_clicks(ed, t, id, "mod.mirror_draw"));
    }
}

#[test]
fn turning_footings_rafts_and_terrains_matches_the_rotate_tool() {
    for t in KINDS {
        let args = json!({"title": "Turn", "center": [0.0, 0.0], "angle": 90.0});
        same_as_hand(t, "rotate_elements", args, |ed, id| {
            select(ed, t, id);
            assert!(ddc_app::interact::script::arm(ed, "RO"));
            ed.handle(Event::Click(v2(0.0, 0.0)));
            ed.handle(Event::Click(v2(1.0, 0.0)));
            // the angle typed, as the assistant gives it: a third click turns by atan2, ulps away
            for c in "90".chars() {
                ed.handle(Event::Char(c));
            }
            ed.handle(Event::Key(Key::Enter));
        });
    }
}

#[test]
fn deleting_footings_rafts_and_terrains_matches_the_delete_key() {
    for t in KINDS {
        let args = json!({"title": "Delete"});
        same_as_hand(t, "delete_elements", args, |ed, id| {
            select(ed, t, id);
            ed.delete_selection();
        });
    }
}

/// The structure panel commits every field of the kind at once through `struct_props::apply`.
fn panel(ed: &mut Editor, kind: &'static str, id: i64, at: usize, v: f64) {
    let mut vals = ddc_app::struct_props::values(&ed.model, kind, id).unwrap();
    vals[at] = v;
    let op = OpFn(Arc::new(move |m: &mut ddc_model::Model| ddc_app::struct_props::apply(m, kind, id, &vals)));
    ed.run_op(op).unwrap();
}

/// (table, panel kind, field the assistant sets, panel field index, value)
const PANEL: &[(&str, &str, &str, usize, f64)] = &[
    ("iso_footing", "footing", "rotation", 0, 30.0),
    ("iso_footing", "footing", "top_offset", 1, -0.3),
    ("strip_footing", "strip_footing", "width", 0, 0.9),
    ("strip_footing", "strip_footing", "depth", 1, 0.6),
    ("strip_footing", "strip_footing", "offset", 2, 0.1),
    ("strip_footing", "strip_footing", "top_offset", 3, -0.2),
    ("raft", "raft", "thickness", 0, 0.6),
    ("raft", "raft", "edge_width", 1, 0.5),
    ("raft", "raft", "edge_depth", 2, 0.3),
    ("raft", "raft", "top_offset", 3, -0.1),
];

#[test]
fn footing_and_raft_values_set_by_the_ai_match_the_structure_panel() {
    for &(t, kind, field, at, v) in PANEL {
        let args = json!({"title": "Size", "set": {field: v}});
        same_as_hand(t, "update_elements", args, |ed, id| panel(ed, kind, id, at, v));
    }
}

#[test]
fn a_terrain_renamed_by_the_ai_matches_the_site_window() {
    let args = json!({"title": "Name", "set": {"name": "Site", "material": "grass"}});
    same_as_hand("toposolid", "update_elements", args, |ed, id| {
        let s = ed.model.toposolid(id).unwrap();
        let op = OpFn(Arc::new(move |m: &mut ddc_model::Model| m.set_topo_props(id, "Site", s.thickness, "grass")));
        ed.run_op(op).unwrap();
    });
}
