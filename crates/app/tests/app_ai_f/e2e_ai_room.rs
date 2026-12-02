// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_room` end to end: walls, floor, room and openings drafted in one plan item, applied
//! as one undo step; a shared edge reuses the neighbour's wall; openings keep off the corners.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn count(ed: &Editor, table: &str) -> i64 {
    ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn counts(ed: &Editor) -> [i64; 4] {
    ["wall", "slab", "room", "opening"].map(|t| count(ed, t))
}

/// Runs one create_room call and applies it; the reply.
fn build(ed: &mut Editor, args: J) -> J {
    let (mut s, provider) = run(ed, vec![tool("create_room", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, ed);
    parsed(&results[0].0)
}

fn level(ed: &Editor) -> String {
    format!("level:{}", ed.level)
}

/// (along, width, kind) of every opening, by id.
fn openings(ed: &Editor) -> Vec<(i64, f64, f64, String)> {
    let mut st = ed.model.sql().prepare("SELECT wall, along, width, kind FROM opening ORDER BY id").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn room_area(ed: &Editor) -> Vec<f64> {
    let ids: Vec<i64> = {
        let mut st = ed.model.sql().prepare("SELECT id FROM room ORDER BY id").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    ids.iter().map(|id| ed.model.room_quantities(*id).unwrap().expect("a closed room").area).collect()
}

#[test]
fn a_rectangular_room_is_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = level(&ed);
    let before = counts(&ed);
    let args = json!({"title": "Office", "level": lv, "rect": [0, 0, 6, 4], "height": 3.0,
        "use": "office", "doors": [{"wall_side": "south"}], "windows": [{"wall_side": "north", "preset": "wide"}]});
    let reply = build(&mut ed, args);
    assert_eq!(counts(&ed), [before[0] + 4, before[1] + 1, before[2] + 1, before[3] + 2], "{reply}");
    // the walls chain: each ends where the next starts
    let w: Vec<[f64; 4]> = {
        let mut st = ed.model.sql().prepare("SELECT ax, ay, bx, by FROM wall ORDER BY id").unwrap();
        let rows = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
        rows.map(Result::unwrap).collect()
    };
    for i in 0..4 {
        let (a, b) = (w[i], w[(i + 1) % 4]);
        assert!((a[2] - b[0]).abs() < 1e-9 && (a[3] - b[1]).abs() < 1e-9, "wall {i} ends apart: {w:?}");
    }
    let ops = openings(&ed);
    assert_eq!(ops[0].3, "door");
    assert!((ops[0].1 - (3.0 - 0.45)).abs() < 1e-9, "a door is centred: {ops:?}");
    assert!((ops[1].2 - 1.8).abs() < 1e-9 && ops[1].3 == "window", "wide window: {ops:?}");
    // the room is measured inside the wall faces: 6 x 4 m axes less half a wall each side
    let area = room_area(&ed)[0];
    assert!(area > 21.0 && area < 24.0, "{area}");
    ed.undo();
    assert_eq!(counts(&ed), before, "one undo takes the whole room back");
}

#[test]
fn an_l_shaped_room_gets_six_walls_and_its_own_area() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = level(&ed);
    let poly = json!([[0, 0], [6, 0], [6, 3], [3, 3], [3, 6], [0, 6]]);
    build(&mut ed, json!({"title": "L", "level": lv, "polygon": poly, "height": 3.0,
        "doors": [{"wall_index": 3}]}));
    assert_eq!(counts(&ed), [6, 1, 1, 1]);
    let area = room_area(&ed)[0];
    assert!(area > 24.0 && area < 27.0, "the L, not its 36 m² box: {area}");
}

#[test]
fn a_neighbour_reuses_the_shared_wall_and_hosts_its_door_on_it() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = level(&ed);
    build(&mut ed, json!({"title": "A", "level": lv, "rect": [0, 0, 4, 4], "height": 3.0}));
    let shared: i64 = ed.model.sql().query_row("SELECT id FROM wall WHERE ax=4 AND bx=4", [], |r| r.get(0)).unwrap();
    build(&mut ed, json!({"title": "B", "level": lv, "rect": [4, 0, 8, 4], "height": 3.0,
        "doors": [{"wall_side": "west"}]}));
    assert_eq!(counts(&ed), [7, 2, 2, 1], "three new walls, the shared one is kept");
    let ops = openings(&ed);
    assert_eq!(ops[0].0, shared, "the door is in the shared wall");
    assert!((ops[0].1 - 1.55).abs() < 1e-9, "{ops:?}");
    assert_eq!(room_area(&ed).len(), 2);
}

#[test]
fn a_door_asked_at_a_corner_is_clamped_clear_of_it() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = level(&ed);
    build(&mut ed, json!({"title": "Store", "level": lv, "rect": [0, 0, 4, 3], "height": 3.0,
        "doors": [{"wall_side": "south", "offset": 0}, {"wall_side": "east", "offset": 10, "preset": "narrow"}]}));
    let ops = openings(&ed);
    let clear = ddc_app::ai::room_cmd::CORNER_CLEARANCE;
    assert!((ops[0].1 - clear).abs() < 1e-9, "{ops:?}");
    assert!((ops[1].1 + ops[1].2 - (3.0 - clear)).abs() < 1e-9, "{ops:?}");
}
