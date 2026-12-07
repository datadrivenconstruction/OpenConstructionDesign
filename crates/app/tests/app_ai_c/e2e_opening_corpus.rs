// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Regression corpus of doors and windows: every case is made once by hand (the ribbon command
//! or the plan tool) and once by the assistant (its tool through the real worker) on the same
//! house. Both must leave the same model, keep each opening cut into its host wall, and undo
//! back to the house as it was.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::fake::ScriptedProvider;
use ddc_app::editor::{Editor, Sel};
use ddc_app::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::OpeningSpec;
use serde_json::{json, Value as J};

/// A closed 8 x 6 m house: south wall with a door at 2 m, east wall with a window at 2.5 m.
struct House {
    ed: Editor,
    w: Vec<i64>,
    door: i64,
    win: i64,
}

fn house() -> House {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let w: Vec<i64> = (0..4).map(|k| add_wall(&mut ed, ground, pts[k], pts[(k + 1) % 4])).collect();
    let door = add_door(&mut ed, w[0], 2.0);
    let spec = OpeningSpec { along: 2.5, width: 1.2, sill: 0.9, height: 1.4, kind: "window".to_string() };
    let win = ed.model.add_opening(w[1], &spec).unwrap();
    ed.reload().unwrap();
    House { ed, w, door, win }
}

/// One assistant call as a chat turn, applied as the card offers it (one undo step, checked).
fn by_ai(ed: &mut Editor, name: &str, args: J) {
    let provider = ScriptedProvider::new(script(vec![tool(name, args)]));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    let res = tool_results(&provider);
    assert_eq!(res.len(), 1, "{res:?}");
    assert!(!res[0].1, "{name} refused: {}", res[0].0);
    apply_and_check(&mut s, ed);
}

/// The hand edit is one undo step that goes back to the house exactly, and forward again.
fn by_hand(ed: &mut Editor, edit: impl FnOnce(&mut Editor)) {
    let before = dump_except(&ed.model, NOT_MODEL);
    let steps = ed.undo_len();
    edit(ed);
    assert_eq!(ed.undo_len(), steps + 1, "the hand edit is one undo step");
    let after = dump_except(&ed.model, NOT_MODEL);
    assert_ne!(after, before, "the hand edit changed nothing");
    ed.undo();
    assert_same(&dump_except(&ed.model, NOT_MODEL), &before, "undo of the hand edit");
    ed.redo();
    assert_same(&dump_except(&ed.model, NOT_MODEL), &after, "redo of the hand edit");
}

/// Hand and assistant end on the same model.
fn same_model(hand: &Editor, ai: &Editor) {
    assert_same(&dump_except(&ai.model, NOT_MODEL), &dump_except(&hand.model, NOT_MODEL), "assistant differs from the hand edit");
}

fn opening(ed: &Editor, id: i64) -> (i64, f64, f64) {
    ed.model
        .sql()
        .query_row("SELECT wall, along, width FROM opening WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
}

fn near(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-6, "{what}: {a} != {b}");
}

/// Booleans: every opening voids its own host wall in the IFC (one IfcRelVoidsElement and one
/// IfcRelFillsElement each) and lies within the wall's length.
fn cut_into_hosts(ed: &Editor) {
    let n: i64 = ed.model.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get(0)).unwrap();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    assert_eq!(ifc.matches("IFCRELVOIDSELEMENT(").count() as i64, n, "a void per opening");
    assert_eq!(ifc.matches("IFCRELFILLSELEMENT(").count() as i64, n, "a filling per opening");
    let rows: Vec<(i64, f64, f64, f64)> = {
        let mut st = ed
            .model
            .sql()
            .prepare(
                "SELECT o.id, o.along, o.width, sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay))
                 FROM opening o JOIN wall w ON w.id=o.wall",
            )
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(rows.len() as i64, n, "an opening without its wall");
    for (id, along, width, len) in rows {
        assert!(along >= -1e-6 && along + width / 2.0 <= len + 1e-6, "opening {id}: along {along} width {width} on {len} m");
    }
}

/// The same flip by the ribbon (selection + edit.flip_*) and by `flip_openings`.
fn flip_case(hand: bool) -> (House, House) {
    let mut h = house();
    let was = h.ed.model.opening_swing(h.door).unwrap();
    let door = h.door;
    by_hand(&mut h.ed, |ed| {
        ed.selection = vec![Sel::Opening(door)];
        assert_eq!(ddc_app::grips_opening::flip_selected(ed, hand), 1);
    });
    let mut a = house();
    let flip = if hand { "hand" } else { "facing" };
    by_ai(&mut a.ed, "flip_openings", json!({"title": "Flip", "target": {"refs": [format!("door:{}", a.door)]}, "flip": flip}));
    same_model(&h.ed, &a.ed);
    for x in [&h, &a] {
        let s = x.ed.model.opening_swing(x.door).unwrap();
        assert_eq!(s.hinge, was.hinge != hand, "hinge side");
        assert_eq!(s.side, was.side == hand, "facing");
        near(opening(&x.ed, x.door).1, 2.0, "a flip keeps the door in place");
        cut_into_hosts(&x.ed);
    }
    (h, a)
}

#[test]
fn flipping_a_door_hand_is_the_same_by_hand_and_by_the_assistant() {
    flip_case(true);
}

#[test]
fn flipping_a_door_facing_is_the_same_by_hand_and_by_the_assistant() {
    flip_case(false);
}

#[test]
fn moving_the_host_wall_of_a_door_is_the_same_by_hand_and_by_the_assistant() {
    let mut h = house();
    let south = h.w[0];
    by_hand(&mut h.ed, |ed| {
        ed.selection = vec![Sel::Wall(south)];
        assert!(ddc_app::interact::script::arm(ed, "MV"));
        ed.handle(Event::Click(v2(8.0, 0.0)));
        ed.handle(Event::Click(v2(8.0, -1.0)));
    });
    let mut a = house();
    by_ai(&mut a.ed, "move_elements", json!({"title": "Out", "target": {"refs": [format!("wall:{}", a.w[0])]}, "by": [0.0, -1.0]}));
    same_model(&h.ed, &a.ed);
    for x in [&h, &a] {
        let ay: f64 = x.ed.model.sql().query_row("SELECT ay FROM wall WHERE id=?1", [x.w[0]], |r| r.get(0)).unwrap();
        near(ay, -1.0, "the wall moved");
        let (wall, along, _) = opening(&x.ed, x.door);
        assert_eq!(wall, x.w[0], "the door stays in its wall");
        near(along, 2.0, "the door keeps its place along the wall");
        assert_eq!(opening(&x.ed, x.win).0, x.w[1], "the window stays in the east wall");
        near(opening(&x.ed, x.win).1, 3.5, "the window keeps its place on the plan");
        cut_into_hosts(&x.ed);
    }
}

#[test]
fn a_flipped_door_in_a_moved_wall_keeps_its_swing_and_its_cut() {
    let (mut h, mut a) = flip_case(true);
    let flipped = h.ed.model.opening_swing(h.door).unwrap();
    let south = h.w[0];
    by_hand(&mut h.ed, |ed| {
        ed.selection = vec![Sel::Wall(south)];
        assert!(ddc_app::interact::script::arm(ed, "MV"));
        ed.handle(Event::Click(v2(8.0, 0.0)));
        ed.handle(Event::Click(v2(8.0, -1.0)));
    });
    by_ai(&mut a.ed, "move_elements", json!({"title": "Out", "target": {"refs": [format!("wall:{}", a.w[0])]}, "by": [0.0, -1.0]}));
    same_model(&h.ed, &a.ed);
    for x in [&h, &a] {
        assert_eq!(x.ed.model.opening_swing(x.door).unwrap(), flipped, "the move keeps the flip");
        cut_into_hosts(&x.ed);
    }
}
