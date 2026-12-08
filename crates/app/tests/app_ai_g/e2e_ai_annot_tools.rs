// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's `add_dims`, `tag_elements` and `add_annotation`: a draft leaves the model
//! alone, Apply is one undo step, the answer reads the result back, and the model ends as after
//! the Annotate tab's tool (or the model call it makes) on a twin. A refusal names the allowed
//! values.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_app::modify_tools::dims::{Attach, DimMode, DimOut, DimTool};
use ddc_geom::v2;
use ddc_model::{AnnoShape, AnnoView, DimRef, Leader, LeaderHead, RegionFill, SpotKind, TagCat, TagHost, TextNote};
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

fn values(j: &J) -> Vec<f64> {
    let list = j["dims"].as_array().unwrap_or_else(|| panic!("dims as a list: {j}"));
    let mut v: Vec<f64> = list.iter().map(|d| d["value"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

#[test]
fn a_linear_chain_from_the_assistant_is_the_dimension_tool_s_chain() {
    let (mut ed, w) = three_walls();
    let level = ed.level;
    let refs: Vec<J> = w.iter().map(|id| json!({"wall": format!("wall:{id}"), "end": "start"})).collect();
    let a = apply(&mut ed, "add_dims", json!({"title": "Chain", "mode": "linear", "refs": refs, "at": [3.5, -1.0]}));
    assert_eq!(values(&a), vec![3.0, 4.0], "{a}");
    assert_eq!(a["dims"][0]["unit"], "m");
    assert_eq!(ed.model.dims(level).unwrap().len(), 2);

    // the ribbon tool: pick the three wall ends, then the line
    let (mut twin, _) = three_walls();
    let mut t = DimTool::new(DimMode::Linear);
    t.attach = Attach::Axis;
    for x in [0.0, 3.0, 7.0] {
        assert!(matches!(t.click(&mut twin, v2(x, 0.3), 0.1), DimOut::Nothing));
    }
    assert!(matches!(t.click(&mut twin, v2(3.5, -1.0), 0.1), DimOut::Done(2)));
    same(&ed, &twin, "add_dims linear");
}

#[test]
fn angular_and_automatic_dims_are_the_model_calls_of_the_tools() {
    let (mut ed, ids) = room();
    let level = ed.level;
    let walls = json!([format!("wall:{}", ids[0]), format!("wall:{}", ids[1])]);
    let a = apply(&mut ed, "add_dims", json!({"title": "Angle", "mode": "angular", "walls": walls}));
    assert_eq!(a["dims"][0]["unit"], "deg", "{a}");
    assert!((a["dims"][0]["value"].as_f64().unwrap() - 90.0).abs() < 1e-6, "{a}");
    let b = apply(&mut ed, "add_dims", json!({"title": "Auto", "mode": "auto"}));
    assert!(!values(&b).is_empty(), "{b}");

    let (mut twin, ids) = room();
    let angle = DimTool::angular_spec(level, DimRef::AxisLine { wall: ids[0] }, DimRef::AxisLine { wall: ids[1] });
    twin.model.add_dims(&[angle]).unwrap();
    twin.model.auto_dimension(level).unwrap();
    same(&ed, &twin, "angular then auto");
}

#[test]
fn dims_refusals_name_the_allowed_values() {
    let (mut ed, ids) = room();
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "diagonal"}));
    assert!(t.contains("linear, angular, radial, auto, chain"), "{t}");
    let one = json!([format!("wall:{}", ids[0])]);
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "angular", "walls": one}));
    assert!(t.contains("exactly 2"), "{t}");
    let refs = json!([{"wall": format!("wall:{}", ids[0]), "end": "middle"}, [1.0, 1.0]]);
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "linear", "refs": refs, "at": [0.0, 1.0]}));
    assert!(t.contains("start, end"), "{t}");
    let t = refused(&mut ed, "add_dims", json!({"title": "x", "mode": "linear", "refs": [[0.0, 0.0]], "at": [0.0, 1.0]}));
    assert!(t.contains("2..=50"), "{t}");
}

#[test]
fn tags_from_the_assistant_are_the_tag_tools_tags() {
    let (mut ed, ids) = room();
    let level = ed.level;
    let d1 = add_door(&mut ed, ids[0], 1.0);
    add_door(&mut ed, ids[0], 3.0);
    let target = json!({"refs": [format!("door:{d1}")]});
    let tag = apply(&mut ed, "tag_elements", json!({"title": "Tag", "mode": "tag", "target": target.clone(), "leader": true}));
    let tags = tag["tags"].as_array().unwrap_or_else(|| panic!("tags as a list: {tag}"));
    assert_eq!(tags.len(), 1, "{tag}");
    assert_eq!(tags[0]["host"], format!("opening:{d1}"));

    let t = refused(&mut ed, "tag_elements", json!({"title": "x", "mode": "tag", "target": target}));
    assert!(t.contains("tagged already"), "{t}");
    let t = refused(&mut ed, "tag_elements", json!({"title": "x", "mode": "tag_all", "categories": ["floor"]}));
    assert!(t.contains("door, window, room, wall, comp"), "{t}");

    let all = apply(&mut ed, "tag_elements", json!({"title": "All", "mode": "tag_all", "categories": ["door"]}));
    assert_eq!(all["tags"].as_array().unwrap().len(), 1, "only the second door was left: {all}");

    let (mut twin, ids) = room();
    let d1 = add_door(&mut twin, ids[0], 1.0);
    add_door(&mut twin, ids[0], 3.0);
    twin.model.tag_element(level, TagHost::Opening(d1), true).unwrap();
    twin.model.tag_all(level, &[TagCat::Door], false).unwrap();
    same(&ed, &twin, "tags");
}

#[test]
fn notes_from_the_assistant_are_the_annotate_tools_notes() {
    let (mut ed, _) = room();
    let level = ed.level;
    let calls = [
        json!({"title": "Note", "kind": "text", "text": "Fire door", "at": [1.0, 2.0], "align": "center"}),
        json!({"title": "Leader", "kind": "leader", "text": "Check", "at": [2.0, 3.0], "to": [1.0, 1.0], "elbow": [1.5, 2.0], "head": "dot"}),
        json!({"title": "Region", "kind": "region", "ring": [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]], "fill": "solid", "gray": 200}),
        json!({"title": "Spot", "kind": "spot_elevation", "at": [1.0, 1.0], "label_at": [2.0, 2.0]}),
        json!({"title": "Coord", "kind": "spot_coordinate", "at": [1.0, 1.0], "label_at": [3.0, 2.0]}),
    ];
    let answers: Vec<J> = calls.into_iter().map(|c| apply(&mut ed, "add_annotation", c)).collect();
    assert_eq!(answers[0]["annotations"][0]["text"], "Fire door", "{}", answers[0]);
    assert_eq!(ed.model.annos(AnnoView::Plan(level)).unwrap().len(), 5);

    let (mut twin, _) = room();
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
        twin.model.add_anno(AnnoView::Plan(level), s, None, None).unwrap();
    }
    same(&ed, &twin, "annotations");

    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "arrow"}));
    assert!(t.contains("text, leader, region, spot_elevation, spot_coordinate"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "region", "ring": [[0.0, 0.0], [1.0, 0.0]]}));
    assert!(t.contains("3 or more"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "text", "at": [0.0, 0.0], "text": "a", "head": "star"}));
    assert!(t.contains("arrow, dot, tick, none"), "{t}");
}
