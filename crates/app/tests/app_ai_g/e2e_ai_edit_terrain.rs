// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_terrain` against the terrain tools: each action is a draft, its Apply one undo step,
//! and the model ends where the tool's own `Model` call leaves a twin; bad arguments come back
//! as coded `invalid_args` naming the argument, the model untouched.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_app::topo::{arm, handle, Tool};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::TopoSpec;
use serde_json::{json, Value as J};

/// A 20 x 20 m terrain with its boundary on the four corners and one point in the middle
/// (point numbers 0..=4, the middle one is 4).
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let spec = TopoSpec {
        name: "Ground".into(),
        thickness: 2.0,
        material: "Earth".into(),
        points: vec![(0.0, 0.0, 0.0), (20.0, 0.0, 1.0), (20.0, 20.0, 2.0), (0.0, 20.0, 1.0), (10.0, 10.0, 3.0)],
        breaklines: vec![],
        boundary: vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)],
    };
    let id = ed.model.add_toposolid(&spec).unwrap();
    (ed, id)
}

fn call(id: i64, extra: J) -> J {
    let mut a = json!({"title": "Ground", "terrain": format!("toposolid:{id}")});
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(name: &str, extra: J, hand: impl Fn(&mut Editor, i64)) {
    let (mut ed, id) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool("edit_terrain", call(id, extra))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tid) = fixture();
    assert_eq!(id, tid);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tid);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

#[test]
fn adding_points_matches_the_points_tool() {
    let extra = json!({"action": "add_points", "points": [[5.0, 5.0, 2.0], [15.0, 5.0, 1.5]]});
    same_as_hand("add_points", extra, |ed, id| {
        ed.model.add_topo_points(id, &[(5.0, 5.0, 2.0), (15.0, 5.0, 1.5)]).unwrap();
    });
}

/// The points tool does not check the boundary: a point outside it is taken by both.
#[test]
fn a_point_outside_the_boundary_is_taken_as_the_points_tool_takes_it() {
    let extra = json!({"action": "add_points", "points": [[30.0, 10.0, 0.5]]});
    same_as_hand("add_points outside", extra, |ed, id| {
        ed.model.add_topo_points(id, &[(30.0, 10.0, 0.5)]).unwrap();
    });
}

/// New positions per point, as entering an elevation for the picked points writes them.
#[test]
fn moving_points_to_positions_matches_the_elevation_entry() {
    let extra = json!({"action": "move_points", "indices": [4, 1], "to": [[10.0, 10.0, 6.0], [20.0, 0.0, 4.0]]});
    same_as_hand("move_points to", extra, |ed, id| {
        ed.model.move_topo_points(id, &[(4, (10.0, 10.0, 6.0)), (1, (20.0, 0.0, 4.0))]).unwrap();
    });
}

/// An offset in plan keeps the height, as dragging a point does.
#[test]
fn moving_a_point_by_an_offset_matches_the_drag() {
    let extra = json!({"action": "move_points", "indices": [4], "by": [2.0, 1.0]});
    same_as_hand("move_points by", extra, |ed, id| {
        ed.model.move_topo_point(id, 4, (12.0, 11.0, 3.0)).unwrap();
    });
}

#[test]
fn deleting_points_matches_delete_on_the_picked_points() {
    let extra = json!({"action": "delete_points", "indices": [4]});
    same_as_hand("delete_points", extra, |ed, id| {
        ed.model.delete_topo_points(id, &[4]).unwrap();
    });
}

#[test]
fn setting_the_boundary_matches_the_boundary_tool() {
    let ring = [(1.0, 1.0), (19.0, 1.0), (19.0, 19.0), (1.0, 19.0)];
    let extra = json!({"action": "set_boundary", "boundary": [[1.0, 1.0], [19.0, 1.0], [19.0, 19.0], [1.0, 19.0]]});
    same_as_hand("set_boundary", extra, |ed, id| {
        ed.model.set_topo_boundary(id, &ring).unwrap();
    });
}

/// The smooth or flatten tool draws `REGION` on the terrain and closes it with Enter.
fn by_tool(ed: &mut Editor, tool: Tool, set: impl FnOnce(&mut Editor)) {
    ed.reload().unwrap();
    arm(ed, tool, ddc_app::ui_lang());
    assert_eq!(ed.topo.tool, Some(tool), "the tool is armed on the terrain");
    set(ed);
    for p in REGION {
        assert!(handle(ed, Event::Click(v2(p.0, p.1))));
    }
    assert!(handle(ed, Event::Key(Key::Enter)));
}

/// Around the middle point only.
const REGION: [(f64, f64); 4] = [(5.0, 5.0), (15.0, 5.0), (15.0, 15.0), (5.0, 15.0)];

fn region() -> J {
    J::from(REGION.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>())
}

#[test]
fn smoothing_a_region_matches_the_smooth_tool() {
    let extra = json!({"action": "smooth", "region": region()});
    same_as_hand("smooth default passes", extra, |ed, _| by_tool(ed, Tool::Smooth, |_| {}));
    let extra = json!({"action": "smooth", "region": region(), "passes": 7});
    same_as_hand("smooth 7 passes", extra, |ed, _| by_tool(ed, Tool::Smooth, |ed| ed.topo.opts.passes = 7));
}

#[test]
fn flattening_a_region_matches_the_flatten_tool() {
    let extra = json!({"action": "flatten", "region": region(), "z": 1.25});
    same_as_hand("flatten", extra, |ed, _| by_tool(ed, Tool::Flatten, |ed| ed.topo.opts.flat_z = 1.25));
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

fn path_of(text: &str) -> Option<String> {
    registry::error_of(&ToolOutcome::error(text)).and_then(|e| e.path)
}

/// Unknown terrain, unknown point, too few points left, a short boundary or region, passes out
/// of range or no height to flatten to: a coded `invalid_args` naming the argument, no item,
/// the model untouched.
#[test]
fn bad_terrain_edits_are_coded_and_name_the_argument() {
    let cases: Vec<(J, &str)> = vec![
        (json!({"terrain": "toposolid:999", "action": "delete_points", "indices": [4]}), "args.terrain"),
        (json!({"action": "move_points", "indices": [42], "by": [1.0, 0.0]}), "args.indices[0]"),
        (json!({"action": "move_points", "indices": [4, 42], "to": [[1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]}), "args.indices[1]"),
        (json!({"action": "move_points", "indices": [4], "to": [[1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]}), "args.to"),
        (json!({"action": "delete_points", "indices": [42]}), "args.indices[0]"),
        (json!({"action": "delete_points", "indices": [0, 1, 2]}), "args.indices"),
        (json!({"action": "set_boundary", "boundary": [[0.0, 0.0], [20.0, 0.0]]}), "args.boundary"),
        (json!({"action": "add_points", "points": []}), "args.points"),
        (json!({"action": "smooth", "region": [[0.0, 0.0], [5.0, 0.0]]}), "args.region"),
        (json!({"action": "smooth", "region": region(), "passes": 0}), "args.passes"),
        (json!({"action": "smooth", "region": region(), "passes": 51}), "args.passes"),
        (json!({"action": "flatten", "region": region()}), "args.z"),
        (json!({"action": "flatten", "z": 1.0}), "args.region"),
    ];
    for (extra, path) in cases {
        let (mut ed, id) = fixture();
        let before = live_hash(&ed.model);
        let args = call(id, extra.clone());
        let (s, provider) = run(&mut ed, vec![tool("edit_terrain", args.clone())]);
        let results = tool_results(&provider);
        assert_eq!(results.len(), 1, "{args}: {results:?}");
        assert!(results[0].1, "{args}: {results:?}");
        assert_eq!(code_of(&results[0].0), ErrorCode::InvalidArgs, "{args}: {}", results[0].0);
        assert_eq!(path_of(&results[0].0).as_deref(), Some(path), "{args}: {}", results[0].0);
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{args}: no item stays");
        assert_eq!(live_hash(&ed.model), before, "{args}");
    }
}
