// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `author_scene` end to end: a described building checked in full, written as one plan item
//! and applied as one undo step; a merged level keeps what it holds.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

const TABLES: [&str; 8] = ["level", "wall", "opening", "slab", "room", "roof", "col", "beam"];

fn count(ed: &Editor, table: &str) -> i64 {
    ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn counts(ed: &Editor) -> Vec<i64> {
    TABLES.iter().map(|t| count(ed, t)).collect()
}

/// One author_scene call; its reply and whether it was refused.
fn call(ed: &mut Editor, args: J) -> (ddc_app::ai::UiSession, J, bool) {
    let (s, provider) = run(ed, vec![tool("author_scene", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    let (text, err) = results[0].clone();
    (s, serde_json::from_str(&text).unwrap_or(J::String(text)), err)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> J {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

fn house() -> J {
    json!({
        "title": "House",
        "levels": [
            {"name": "Ground", "elevation": 0, "height": 3},
            {"name": "First", "elevation": 3, "height": 3},
            {"name": "Roof", "elevation": 6}
        ],
        "rooms": [
            {"level": "Ground", "name": "Living", "use": "living", "polygon": rect(0.0, 0.0, 6.0, 5.0),
             "doors": [{"edge": 0}, {"edge": 1, "offset": 2.5}], "windows": [{"edge": 3}, {"edge": 2, "offset": 2}]},
            {"level": "Ground", "name": "Kitchen", "use": "kitchen", "polygon": rect(6.0, 0.0, 10.0, 5.0),
             "windows": [{"edge": 0}, {"edge": 1}]},
            {"level": "First", "name": "Bedroom", "use": "bedroom", "polygon": rect(0.0, 0.0, 6.0, 5.0),
             "doors": [{"edge": 1, "offset": 1.5}], "windows": [{"edge": 2}]},
            {"level": "First", "name": "Bath", "use": "bath", "polygon": rect(6.0, 0.0, 10.0, 5.0),
             "windows": [{"edge": 1, "width": 0.6, "height": 0.6, "sill": 1.5}]}
        ],
        "slabs": [
            {"level": "Ground", "polygon": rect(0.0, 0.0, 10.0, 5.0)},
            {"level": "First", "polygon": rect(0.0, 0.0, 10.0, 5.0)}
        ],
        "roofs": [{"level": "Roof", "polygon": rect(0.0, 0.0, 10.0, 5.0), "kind": "gable", "slope": 35, "overhang": 0.4}]
    })
}

#[test]
fn a_two_storey_house_is_one_call_and_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let (mut s, reply, err) = call(&mut ed, house());
    assert!(!err, "{reply}");
    assert!(reply.get("achieved").is_none(), "the step holds what was asked: {reply}");
    apply_and_check(&mut s, &mut ed);
    let now = counts(&ed);
    // levels, walls (7 per storey: the shared wall once, the 10 m facades cut where it meets
    // them), openings, slabs, rooms, roof
    assert_eq!(now[0], before[0] + 3, "{now:?}");
    assert_eq!(now[1] - before[1], 14, "{now:?}");
    assert_eq!(now[2..6].to_vec(), vec![before[2] + 9, before[3] + 2, before[4] + 4, before[5] + 1]);
    let kitchen: (f64, String) = ed
        .model
        .sql()
        .query_row("SELECT r.height, l.name FROM room r JOIN level l ON l.id=r.level WHERE r.name='Kitchen'", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(kitchen, (3.0, "Ground".to_string()));
    let areas: Vec<f64> = {
        let mut st = ed.model.sql().prepare("SELECT id FROM room ORDER BY id").unwrap();
        let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        ids.iter().map(|id| ed.model.room_quantities(*id).unwrap().expect("a closed room").area).collect()
    };
    assert!(areas.iter().all(|a| *a > 15.0 && *a < 30.0), "every room is closed by its own walls: {areas:?}");
    ed.undo();
    assert_eq!(counts(&ed), before, "one undo takes the whole house back");
}

#[test]
fn an_invalid_scene_answers_every_problem_and_writes_nothing() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let args = json!({
        "title": "Bad",
        "levels": [{"name": "Upper"}],
        "rooms": [
            {"level": "Upper", "polygon": rect(0.0, 0.0, 4.0, 4.0)},
            {"level": "Nowhere", "polygon": rect(0.0, 0.0, 4.0, 4.0)},
            {"polygon": [[0, 0], [4, 4], [4, 0], [0, 4]]},
            {"polygon": rect(10.0, 0.0, 14.0, 3.0), "use": "spaceship",
             "doors": [{"edge": 0, "offset": 9}, {"edge": 7}], "windows": [{"edge": 1, "height": 2.8}]}
        ],
        "roofs": [{"polygon": rect(0.0, 0.0, 4.0, 4.0), "kind": "dome"}]
    });
    let (_s, reply, err) = call(&mut ed, args);
    assert!(err, "{reply}");
    let text = reply.to_string();
    for path in [
        "args.levels[0].elevation",
        "args.rooms[1].level",
        "args.rooms[2].polygon",
        "args.rooms[3].use",
        "args.rooms[3].doors[0].offset",
        "args.rooms[3].doors[1].edge",
        "args.rooms[3].windows[0].height",
        "args.roofs[0].kind",
    ] {
        assert!(text.contains(path), "{path} in {text}");
    }
    assert!(text.contains("invalid_args"), "{text}");
    assert_eq!(counts(&ed), before, "nothing is written");
}

#[test]
fn merge_adds_a_room_to_an_existing_level_and_reuses_its_wall() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| r.get(0)).unwrap();
    let first = json!({"title": "A", "levels": [{"name": level}],
        "rooms": [{"name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, reply, err) = call(&mut ed, first);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    let shared: i64 = ed.model.sql().query_row("SELECT id FROM wall WHERE ax=4 AND bx=4", [], |r| r.get(0)).unwrap();
    let before = counts(&ed);
    let second = json!({"title": "B", "levels": [{"name": level, "mode": "merge"}],
        "rooms": [{"name": "B", "polygon": rect(4.0, 0.0, 8.0, 4.0), "doors": [{"edge": 3}]}]});
    let (mut s, reply, err) = call(&mut ed, second);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    let now = counts(&ed);
    assert_eq!((now[1] - before[1], now[4] - before[4], now[0]), (3, 1, before[0]), "three new walls, one room");
    let host: i64 = ed.model.sql().query_row("SELECT wall FROM opening", [], |r| r.get(0)).unwrap();
    assert_eq!(host, shared, "the door is in the wall room A already had");
    // the same name again on that level is a problem, not a second room
    let again = json!({"title": "B", "rooms": [{"level": level, "name": "B", "polygon": rect(8.0, 0.0, 12.0, 4.0)}]});
    let (_s, reply, err) = call(&mut ed, again);
    assert!(err && reply.to_string().contains("args.rooms[0].name"), "{reply}");
}

#[test]
fn replace_clears_the_level_first() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| r.get(0)).unwrap();
    let a = json!({"title": "A", "rooms": [{"level": level, "name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, _, _) = call(&mut ed, a);
    apply_and_check(&mut s, &mut ed);
    let b = json!({"title": "B", "levels": [{"name": level, "mode": "replace"}],
        "rooms": [{"name": "A", "polygon": rect(0.0, 0.0, 5.0, 3.0)}]});
    let (mut s, reply, err) = call(&mut ed, b);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!((count(&ed, "wall"), count(&ed, "room")), (4, 1));
}
