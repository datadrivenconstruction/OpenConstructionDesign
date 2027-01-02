// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The drafting and editing tools (`add_dims`, `add_annotation`, `match_properties`,
//! `paste_elements`, and a void cut through `join_geometry`): a draft leaves the model alone, Apply is one undo step
//! (`apply_and_check`), the answer reads the result back, the model ends as after the model call
//! the ribbon command makes on a twin, and a refusal changes nothing and names the allowed values.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_app::modify_tools::dims::{DimMode, DimOut, DimTool};
use ddc_geom::v2;
use ddc_model::{AnnoShape, AnnoView, Leader, LeaderHead, RegionFill, SpotKind, TextNote, WallSpec};
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

/// Calls one tool in a draft: (session, answer text, was an error). The model is not changed.
fn ask(ed: &mut Editor, name: &str, args: J) -> (UiSession, String, bool) {
    let before = live_hash(&ed.model);
    let (s, provider) = run(ed, vec![tool(name, args)]);
    let (text, is_error) = tool_results(&provider).remove(0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft leaves the model alone");
    (s, text, is_error)
}

/// A call that must work: the answer as JSON, and Apply as one undo step.
fn apply(ed: &mut Editor, name: &str, args: J) -> J {
    let (mut s, text, is_error) = ask(ed, name, args);
    assert!(!is_error, "{name}: {text}");
    apply_and_check(&mut s, ed);
    parsed(&text)
}

/// A call that must be refused: its text, with the model untouched.
fn refused(ed: &mut Editor, name: &str, args: J) -> String {
    let (_s, text, is_error) = ask(ed, name, args);
    assert!(is_error, "{name} should be refused: {text}");
    text
}

fn same(a: &Editor, b: &Editor, what: &str) {
    assert_same(&dump_except(&a.model, NOT_MODEL), &dump_except(&b.model, NOT_MODEL), what);
}

/// Three vertical walls at x = 0, 3 and 7; their ids.
fn three_walls() -> (Editor, [i64; 3]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let ids = [0.0, 3.0, 7.0].map(|x| add_wall(&mut ed, level, (x, 0.0), (x, 4.0)));
    (ed, ids)
}

/// A 6 x 4 room of four walls; their ids.
fn room() -> (Editor, [i64; 4]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let pts = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let ids = [0, 1, 2, 3].map(|i| add_wall(&mut ed, level, pts[i], pts[(i + 1) % 4]));
    (ed, ids)
}

fn values(j: &J, key: &str) -> Vec<f64> {
    let mut v: Vec<f64> = j[key].as_array().unwrap().iter().map(|d| d["value"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

#[test]
fn linear_dims_chain_reads_back_and_matches_the_dimension_tool() {
    let (mut ed, w) = three_walls();
    let level = ed.level;
    let refs: Vec<J> = w.iter().map(|id| json!({"wall": format!("wall:{id}"), "end": "start", "face": "axis"})).collect();
    let a = apply(&mut ed, "add_dims", json!({"title": "Chain", "mode": "linear", "refs": refs, "at": [3.5, -1.0]}));
    assert_eq!(values(&a, "dims"), vec![3.0, 4.0], "{a}");
    assert_eq!(a["dims"][0]["unit"], "m");
    assert_eq!(ed.model.dims(level).unwrap().len(), 2);

    // the ribbon tool: pick the three wall ends, then the line
    let (mut twin, _) = three_walls();
    let mut t = DimTool::new(DimMode::Linear);
    t.attach = ddc_app::modify_tools::dims::Attach::Axis;
    for x in [0.0, 3.0, 7.0] {
        assert!(matches!(t.click(&mut twin, v2(x, 0.3), 0.1), DimOut::Nothing));
    }
    assert!(matches!(t.click(&mut twin, v2(3.5, -1.0), 0.1), DimOut::Done(2)));
    same(&ed, &twin, "add_dims linear");
}

#[test]
fn angular_and_automatic_dims_match_the_model_calls() {
    let (mut ed, ids) = room();
    let level = ed.level;
    let a = apply(
        &mut ed,
        "add_dims",
        json!({"title": "Angle", "mode": "angular", "walls": [format!("wall:{}", ids[0]), format!("wall:{}", ids[1])]}),
    );
    assert_eq!(a["dims"][0]["unit"], "deg", "{a}");
    assert!((a["dims"][0]["value"].as_f64().unwrap() - 90.0).abs() < 1e-6, "{a}");
    let b = apply(&mut ed, "add_dims", json!({"title": "Auto", "mode": "auto"}));
    assert!(!b["dims"].as_array().unwrap().is_empty(), "{b}");

    let (mut twin, ids) = room();
    twin.model
        .add_dims(&[DimTool::angular_spec(
            level,
            ddc_model::DimRef::AxisLine { wall: ids[0] },
            ddc_model::DimRef::AxisLine { wall: ids[1] },
        )])
        .unwrap();
    twin.model.auto_dimension(level).unwrap();
    same(&ed, &twin, "angular then auto");

    // a chain along two walls
    let c = apply(
        &mut ed,
        "add_dims",
        json!({"title": "Chain", "mode": "chain", "walls": [format!("wall:{}", ids[0]), format!("wall:{}", ids[2])]}),
    );
    assert!(c["created"].is_array(), "{c}");
}

#[test]
fn automatic_dims_hold_the_door_of_a_partition_as_the_ribbon_does() {
    let build = || {
        let (mut ed, _) = room();
        let level = ed.level;
        let part = add_wall(&mut ed, level, (3.0, 0.3), (3.0, 3.7));
        let door = add_door(&mut ed, part, 1.0);
        (ed, door)
    };
    let (mut ed, door) = build();
    apply(&mut ed, "add_dims", json!({"title": "Auto", "mode": "auto"}));
    let held = ed
        .model
        .dims(ed.level)
        .unwrap()
        .iter()
        .any(|d| d.spec.refs.iter().any(|r| matches!(r, ddc_model::DimRef::OpeningEdge { opening, .. } if *opening == door)));
    assert!(held, "the partition door has a dimension");

    let (mut twin, _) = build();
    let level = twin.level;
    twin.model.dimension_level(level).unwrap();
    same(&ed, &twin, "auto with a partition");
}

#[test]
fn dims_refusals_name_the_allowed_values() {
    let (mut ed, ids) = room();
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "diagonal"}));
    assert!(t.contains("linear, angular, radial, auto, chain"), "{t}");
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "angular", "walls": [format!("wall:{}", ids[0])]}));
    assert!(t.contains("exactly 2"), "{t}");
    let refs = json!([{"wall": format!("wall:{}", ids[0]), "end": "middle"}, [1.0, 1.0]]);
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "linear", "refs": refs, "at": [0.0, 1.0]}));
    assert!(t.contains("start, end"), "{t}");
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "linear", "refs": [[0.0, 0.0]], "at": [0.0, 1.0]}));
    assert!(t.contains("2..=50"), "{t}");
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "radial", "walls": [format!("wall:{}", ids[0])]}));
    assert!(!t.is_empty());
}

fn door_in(ed: &mut Editor, wall: i64, along: f64) -> i64 {
    add_door(ed, wall, along)
}

#[test]
fn annotations_read_back_and_match_the_model_call() {
    let (mut ed, _) = room();
    let level = ed.level;
    let calls = [
        json!({"title": "Note", "kind": "text", "text": "Fire door", "at": [1.0, 2.0], "align": "center"}),
        json!({"title": "Leader", "kind": "leader", "text": "Check", "at": [2.0, 3.0], "to": [1.0, 1.0], "elbow": [1.5, 2.0], "head": "dot"}),
        json!({"title": "Region", "kind": "region", "ring": [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]], "fill": "solid", "gray": 200}),
        json!({"title": "Spot", "kind": "spot_elevation", "at": [1.0, 1.0], "label_at": [2.0, 2.0]}),
        json!({"title": "Coord", "kind": "spot_coordinate", "at": [1.0, 1.0], "label_at": [3.0, 2.0]}),
    ];
    let mut answers = vec![];
    for c in calls {
        answers.push(apply(&mut ed, "add_annotation", c));
    }
    assert_eq!(answers[0]["annotations"][0]["text"], "Fire door", "{}", answers[0]);
    assert_eq!(ed.model.annos(AnnoView::Plan(level)).unwrap().len(), 5);

    let (mut twin, _) = room();
    let view = AnnoView::Plan(level);
    let mut note = TextNote::new((1.0, 2.0), "Fire door");
    note.align = ddc_model::TextAlign::Center;
    let mut lead = TextNote::new((2.0, 3.0), "Check");
    lead.head = LeaderHead::Dot;
    lead.leaders.push(Leader { to: (1.0, 1.0), elbow: Some((1.5, 2.0)) });
    let shapes = [
        AnnoShape::Text(note),
        AnnoShape::Text(lead),
        AnnoShape::Region { rings: vec![vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)]], fill: RegionFill::Solid { gray: 200 }, boundary: true },
        AnnoShape::Spot { kind: SpotKind::Elevation, at: (1.0, 1.0), head: (2.0, 2.0) },
        AnnoShape::Spot { kind: SpotKind::Coordinate, at: (1.0, 1.0), head: (3.0, 2.0) },
    ];
    for s in &shapes {
        twin.model.add_anno(view, s, None, None).unwrap();
    }
    same(&ed, &twin, "annotations");

    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "arrow"}));
    assert!(t.contains("text, leader, region, spot_elevation, spot_coordinate"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "region", "ring": [[0.0, 0.0], [1.0, 0.0]]}));
    assert!(t.contains("3 or more"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "text", "at": [0.0, 0.0], "text": "a", "head": "star"}));
    assert!(t.contains("arrow, dot, tick, none"), "{t}");
}

#[test]
fn match_properties_copies_from_the_sample_like_the_ribbon() {
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let a = add_wall(&mut ed, level, (0.0, 0.0), (5.0, 0.0));
        // through the model, so its quantities match its height
        let spec = WallSpec { a: (0.0, 3.0), b: (5.0, 3.0), level, base_offset: 0.0, height: 4.5, wall_type: ed.types[0].id, offset0: None };
        let b = ed.model.add_walls(&[spec]).unwrap()[0];
        ed.reload().unwrap();
        (ed, a, b)
    };
    let (mut ed, a, b) = build();
    apply(&mut ed, "match_properties", json!({"title": "Match", "sample": format!("wall:{a}"), "target": {"refs": [format!("wall:{b}")]}}));
    let h: f64 = ed.model.sql().query_row("SELECT height FROM wall WHERE id=?1", [b], |r| r.get(0)).unwrap();
    assert_eq!(h, 3.0, "the target takes the sample's height");
    let (mut twin, a, b) = build();
    twin.model.match_properties(("wall", a), &[("wall", b)]).unwrap();
    same(&ed, &twin, "match properties");

    let door = door_in(&mut ed, a, 1.0);
    let t = refused(&mut ed, "match_properties", json!({"title": "x", "sample": format!("wall:{a}"), "target": {"refs": [format!("door:{door}")]}}));
    assert!(t.contains("category"), "{t}");
}

#[test]
fn paste_elements_puts_a_floor_on_other_levels_in_one_undo_step() {
    let build = || {
        let (mut ed, ids) = room();
        let l2 = add_level(&mut ed, "Level 2", 3.0);
        let l3 = add_level(&mut ed, "Level 3", 6.0);
        (ed, ids, l2, l3)
    };
    let (mut ed, ids, l2, l3) = build();
    let level = ed.level;
    let refs: Vec<String> = ids.iter().map(|i| format!("wall:{i}")).collect();
    let a = apply(
        &mut ed,
        "paste_elements",
        json!({"title": "Floors", "target": {"refs": refs}, "levels": [format!("level:{l2}"), "Level 3"]}),
    );
    assert_eq!(a["created"].as_array().unwrap().len(), 8, "four walls on two levels: {a}");
    for l in [l2, l3] {
        let n: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall WHERE level=?1", [l], |r| r.get(0)).unwrap();
        assert_eq!(n, 4);
    }

    let (mut twin, ids, l2, l3) = build();
    let items: Vec<(&str, i64)> = ids.iter().map(|i| ("wall", *i)).collect();
    let clip = twin.model.clip_copy_at(&items, level).unwrap();
    twin.model.clip_paste_levels(&clip, &[l2, l3]).unwrap();
    same(&ed, &twin, "paste to levels");

    // an offset on the same level
    let (mut ed, ids, ..) = build();
    let one = format!("wall:{}", ids[0]);
    let b = apply(&mut ed, "paste_elements", json!({"title": "Aside", "target": {"refs": [one]}, "by": [0.0, 10.0]}));
    assert_eq!(b["created"].as_array().unwrap().len(), 1, "{b}");

    let one = format!("wall:{}", ids[0]);
    let t = refused(&mut ed, "paste_elements", json!({"title": "x", "target": {"refs": [one.clone()]}, "levels": ["Level 9"]}));
    assert!(t.contains("list_levels"), "{t}");
    let t = refused(&mut ed, "paste_elements", json!({"title": "x", "target": {"refs": [one]}, "levels": ["Level 2"], "by": [1.0, 0.0]}));
    assert!(t.contains("levels or by"), "{t}");
}

#[test]
fn a_void_mass_cuts_a_wall_through_join_geometry() {
    let (mut ed, plain, _) = masses();
    let wall: i64 = ed.model.sql().query_row("SELECT id FROM wall ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
    apply(&mut ed, "join_geometry", json!({"title": "Cut", "action": "cut", "first": format!("mass:{plain}"), "second": format!("wall:{wall}")}));
    let (mut twin, plain, _) = masses();
    twin.model.cut_geometry(("mass", plain), ("wall", wall)).unwrap();
    same(&ed, &twin, "cut geometry");
    let t = refused(&mut ed, "join_geometry", json!({"title": "x", "action": "cut", "first": format!("wall:{wall}"), "second": format!("wall:{wall}")}));
    assert!(!t.is_empty());

}

/// Two of four walls are demolished in "Strip out": two levels get 2 x 2 standing copies of them,
/// three new storeys 3 x 2, and a wall without the mark has nothing to tell.
#[test]
fn a_paste_tells_the_demolition_mark_it_leaves_behind() {
    let build = || {
        let (mut ed, ids) = room();
        let ph = ed.model.phases().unwrap();
        let d = ph.iter().find(|p| p.key.as_deref() == Some("demolition")).unwrap().id;
        ed.model.rename_phase(d, "Strip out").unwrap();
        let two = [("wall", ids[0]), ("wall", ids[1])];
        ed.model.set_element_phases(&two, Some(ph[0].id), Some(Some(d))).unwrap();
        ed.reload().unwrap();
        (ed, ids.map(|i| format!("wall:{i}")))
    };
    let told = |j: &J| j["demolition_dropped"]["phases"].clone();

    let (mut ed, refs) = build();
    let l2 = add_level(&mut ed, "Level 2", 3.0);
    let l3 = add_level(&mut ed, "Level 3", 6.0);
    let to = [format!("level:{l2}"), format!("level:{l3}")];
    let a = apply(&mut ed, "paste_elements", json!({"title": "Floors", "target": {"refs": refs}, "levels": to}));
    assert_eq!(told(&a), json!([{"phase": "Strip out", "elements": 4}]), "{a}");
    let a = apply(&mut ed, "paste_elements", json!({"title": "Aside", "target": {"refs": [refs[2]]}, "by": [0.0, 10.0]}));
    assert!(a["demolition_dropped"].is_null(), "{a}");

    let (mut ed, refs) = build();
    let args = json!({"title": "Storeys", "target": {"refs": refs}, "count": 3, "step": 3.2});
    let a = apply(&mut ed, "repeat_storey", args);
    assert_eq!(told(&a), json!([{"phase": "Strip out", "elements": 6}]), "{a}");
}
