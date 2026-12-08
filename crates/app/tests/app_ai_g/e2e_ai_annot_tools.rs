// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's `add_dims`, `tag_elements` and `add_annotation`: a draft leaves the model
//! alone, Apply is one undo step, the answer reads the result back, and the model ends as after
//! the Annotate tab's tool (or the model call it makes) on a twin: dimensions, tags, numbers,
//! notes and detail lines. A refusal names the allowed values.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::ai::UiSession;
use ddc_app::annot_text::{arm, Kind};
use ddc_app::editor::Editor;
use ddc_app::modify_tools::dims::{Attach, DimMode, DimOut, DimTool};
use ddc_app::modify_tools::tags::{AnnMode, AnnOut, AnnTool, NumCat};
use ddc_app::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_model::{AnnoShape, AnnoView, DimRef, Leader, LeaderHead, RegionFill, TagCat, RoomSpec, TagHost, TextNote, WallSpec};
use ddc_ui::i18n::Lang;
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

/// A half-circle wall from (15, 0) to (9, 0), clear of the room; its id.
fn arc_wall(ed: &mut Editor) -> i64 {
    let spec = WallSpec {
        a: (15.0, 0.0),
        b: (9.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    let id = ed.model.add_arc_wall(&spec, 1.0).unwrap();
    ed.reload().unwrap();
    id
}

/// Moves to and clicks each plan point, as the hand does.
fn clicks(ed: &mut Editor, pts: &[(f64, f64)]) {
    for p in pts {
        ed.handle(Event::Move(v2(p.0, p.1)));
        ed.handle(Event::Click(v2(p.0, p.1)));
    }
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
    ];
    let answers: Vec<J> = calls.into_iter().map(|c| apply(&mut ed, "add_annotation", c)).collect();
    assert_eq!(answers[0]["annotations"][0]["text"], "Fire door", "{}", answers[0]);
    assert_eq!(ed.model.annos(AnnoView::Plan(level)).unwrap().len(), 3);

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
    ];
    for s in &shapes {
        twin.model.add_anno(AnnoView::Plan(level), s, None, None).unwrap();
    }
    same(&ed, &twin, "annotations");

    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "arrow"}));
    assert!(t.contains("text, leader, line, region"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "region", "ring": [[0.0, 0.0], [1.0, 0.0]]}));
    assert!(t.contains("3 or more"), "{t}");
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "text", "at": [0.0, 0.0], "text": "a", "head": "star"}));
    assert!(t.contains("arrow, dot, tick, none"), "{t}");
}

#[test]
fn radial_and_chain_dims_are_the_dimension_tools_dims() {
    let (mut ed, ids) = room();
    let arc = arc_wall(&mut ed);
    let r = apply(&mut ed, "add_dims", json!({"title": "Radius", "mode": "radial", "walls": [format!("wall:{arc}")]}));
    let v = values(&r);
    assert!(v.len() == 1 && v[0] > 2.5 && v[0] < 3.5, "the arc's radius, about 3 m: {r}");
    let c = apply(&mut ed, "add_dims", json!({"title": "Chain", "mode": "chain", "walls": [format!("wall:{}", ids[0])]}));
    assert!(!values(&c).is_empty(), "{c}");

    // the ribbon tools: Radial picks the arc wall, Chain is armed and clicks the wall
    let (mut twin, _) = room();
    arc_wall(&mut twin);
    let mut t = DimTool::new(DimMode::Radial);
    assert!(matches!(t.click(&mut twin, v2(12.0, 0.0), 0.1), DimOut::Done(1)));
    arm(&mut twin, Kind::DimChain, Lang::En);
    clicks(&mut twin, &[(3.0, 0.0)]);
    twin.set_mode(Mode::Select);
    same(&ed, &twin, "add_dims radial then chain");
}

/// A room whose bottom wall has doors at 1, 3 and 5 m; the third already carries D2.
fn three_doors() -> (Editor, [i64; 3], i64) {
    let (mut ed, ids) = room();
    let d = [1.0, 3.0, 5.0].map(|x| add_door(&mut ed, ids[0], x));
    ed.model.set_mark(TagHost::Opening(d[2]), "D2").unwrap();
    ed.reload().unwrap();
    (ed, d, ids[1])
}

#[test]
fn numbering_from_the_assistant_is_the_number_tool_s() {
    let (mut ed, d, wall) = three_doors();
    let target = json!({"refs": [format!("door:{}", d[0]), format!("door:{}", d[1])]});
    let a = apply(&mut ed, "tag_elements", json!({"title": "Numbers", "mode": "number", "target": target, "start": "D1"}));
    let want = json!([
        {"host": format!("opening:{}", d[0]), "mark": "D1"},
        {"host": format!("opening:{}", d[1]), "mark": "D3"},
    ]);
    assert_eq!(a["marks"], want, "D2 is in use, so the second door takes D3: {a}");
    assert_eq!(ed.model.mark(TagHost::Opening(d[1])).unwrap(), "D3");

    // the Number tool: start D1, click the two doors
    let (mut twin, dt, _) = three_doors();
    let mut t = AnnTool::new(AnnMode::Number);
    t.next = "D1".into();
    for x in [1.45, 3.45] {
        assert!(matches!(t.click(&mut twin, v2(x, 0.0), 0.1), AnnOut::Done(_)));
    }
    assert_eq!(t.next, "D4");
    assert_eq!(twin.model.mark(TagHost::Opening(dt[1])).unwrap(), "D3");
    same(&ed, &twin, "numbering");

    let w = json!({"refs": [format!("wall:{wall}")]});
    let t = refused(&mut ed, "tag_elements", json!({"title": "x", "mode": "number", "target": w, "start": "W1"}));
    assert!(t.contains("doors, windows and rooms"), "{t}");
    let one = json!({"refs": [format!("door:{}", d[0])]});
    let t = refused(&mut ed, "tag_elements", json!({"title": "x", "mode": "number", "target": one, "start": "  "}));
    assert!(t.contains("1..=20"), "{t}");
}

#[test]
fn a_detail_line_from_the_assistant_is_the_detail_line_tool_s() {
    let (mut ed, _) = room();
    let level = ed.level;
    let pts = [(1.0, 1.0), (3.0, 1.0), (3.0, 2.0)];
    let points: Vec<J> = pts.iter().map(|p| json!([p.0, p.1])).collect();
    let a = apply(&mut ed, "add_annotation", json!({"title": "Line", "kind": "line", "points": points}));
    assert_eq!(a["annotations"][0]["kind"], "line", "{a}");
    let ring = json!([[4.0, 1.0], [5.0, 1.0], [5.0, 2.0]]);
    apply(&mut ed, "add_annotation", json!({"title": "Closed", "kind": "line", "points": ring, "closed": true}));
    assert_eq!(ed.model.annos(AnnoView::Plan(level)).unwrap().len(), 2);

    // the Detail line tool: click the points, Enter ends it
    let (mut twin, _) = room();
    arm(&mut twin, Kind::DetailLine, Lang::En);
    clicks(&mut twin, &pts);
    twin.handle(Event::Key(Key::Enter));
    twin.set_mode(Mode::Select);
    let drawn = twin.model.annos(AnnoView::Plan(level)).unwrap();
    assert!(
        matches!(&drawn[..], [n] if n.shape == AnnoShape::Line { pts: pts.to_vec(), closed: false }),
        "the tool's line: {:?}",
        drawn.iter().map(|n| &n.shape).collect::<Vec<_>>()
    );
    // a closed line: the same tool, ended with Close
    arm(&mut twin, Kind::DetailLine, Lang::En);
    clicks(&mut twin, &[(4.0, 1.0), (5.0, 1.0), (5.0, 2.0)]);
    twin.handle(Event::Key(Key::Close));
    twin.set_mode(Mode::Select);
    let closed = AnnoShape::Line { pts: vec![(4.0, 1.0), (5.0, 1.0), (5.0, 2.0)], closed: true };
    let drawn = twin.model.annos(AnnoView::Plan(level)).unwrap();
    assert!(drawn.len() == 2 && drawn[1].shape == closed, "the tool's closed line: {:?}", drawn.iter().map(|n| &n.shape).collect::<Vec<_>>());
    same(&ed, &twin, "detail lines");

    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "line", "points": [[0.0, 0.0]]}));
    assert!(t.contains("2 or more"), "{t}");
    let two = json!([[0.0, 0.0], [1.0, 0.0]]);
    let t = refused(&mut ed, "add_annotation", json!({"title": "x", "kind": "line", "points": two, "closed": true}));
    assert!(t.contains("3 or more"), "{t}");
}

/// The 6 x 4 room split by walls at x = 2 and 4 into three rooms; the third is numbered 102.
fn three_rooms() -> (Editor, [i64; 3], i64) {
    let (mut ed, ids) = room();
    let level = ed.level;
    for x in [2.0, 4.0] {
        add_wall(&mut ed, level, (x, 0.0), (x, 4.0));
    }
    let r = [(1.0, "", ""), (3.0, "", ""), (5.0, "Store", "102")].map(|(x, name, number)| {
        let spec = RoomSpec { level, name: name.into(), number: number.into(), point: (x, 2.0), height: 2.7 };
        ed.model.add_room(&spec).unwrap()
    });
    ed.reload().unwrap();
    assert_eq!(ed.rooms.len(), 3, "three closed rooms");
    (ed, r, ids[0])
}

#[test]
fn room_numbering_from_the_assistant_is_the_number_tool_s() {
    let (mut ed, r, _) = three_rooms();
    let target = json!({"refs": [format!("room:{}", r[0]), format!("room:{}", r[1])]});
    let a = apply(&mut ed, "tag_elements", json!({"title": "Rooms", "mode": "number", "target": target, "start": "101"}));
    let want = json!([
        {"host": format!("room:{}", r[0]), "mark": "101"},
        {"host": format!("room:{}", r[1]), "mark": "103"},
    ]);
    assert_eq!(a["marks"], want, "102 is in use, so the second room takes 103: {a}");

    // the Number tool on rooms: start 101, click inside the two rooms
    let (mut twin, rt, _) = three_rooms();
    let mut t = AnnTool::new(AnnMode::Number);
    t.cat = NumCat::Room;
    t.next = "101".into();
    for x in [1.0, 3.0] {
        assert!(matches!(t.click(&mut twin, v2(x, 2.0), 0.1), AnnOut::Done(_)));
    }
    assert_eq!(t.next, "104");
    assert_eq!(twin.model.mark(TagHost::Room(rt[1])).unwrap(), "103");
    same(&ed, &twin, "room numbering");
}
