// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cases from practice for the edit tools the assistant and the person share: each one goes
//! through the chat's own tool path (a scripted model, the real worker), and what it asserts is
//! what the person would check on the plan afterwards. A refusal leaves the model untouched.

use crate::e2e_ai_common::*;
use crate::e2e_common::{count, dump_except};
use ddc_ai::fake::ScriptedProvider;
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::{OpeningSpec, WallSpec};
use serde_json::{json, Value as J};

/// The calls as one chat turn: one model step per call, the limits raised to fit them.
fn turn_of(ed: &mut Editor, calls: Vec<(&str, J)>) -> (UiSession, Vec<(String, bool)>) {
    let n = calls.len() as u32;
    let provider = ScriptedProvider::new(script(calls.into_iter().map(|(t, a)| tool(t, a)).collect()));
    let mut c = cfg(provider.clone());
    c.limits.max_steps = c.limits.max_steps.max(n + 1);
    c.limits.max_tool_calls = c.limits.max_tool_calls.max(n + 1);
    let mut s = start(ed, c);
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    let res = tool_results(&provider);
    assert_eq!(res.len(), n as usize, "{res:?}");
    (s, res)
}

/// Every call runs; Apply is one undo step, undone and redone exactly. The replies, parsed.
fn ok(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<J> {
    let (mut s, res) = turn_of(ed, calls);
    for (t, e) in &res {
        assert!(!e, "{t}");
    }
    apply_and_check(&mut s, ed);
    res.iter().map(|(t, _)| parsed(t)).collect()
}

/// A turn the model must not change: whatever the card offers is applied, as a person might.
fn refused(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(String, bool)> {
    let before = dump_except(&ed.model, NOT_MODEL);
    let (mut s, res) = turn_of(ed, calls);
    if s.plan().is_some_and(|p| !p.items.is_empty()) && s.can_apply() {
        s.apply(ed).unwrap();
        assert!(s.wait_idle(ed, WAIT));
    }
    crate::e2e_common::assert_same(&dump_except(&ed.model, NOT_MODEL), &before, "a refused edit changed the model");
    assert!(res.iter().any(|r| r.1), "no call was refused: {res:?}");
    res
}

fn f(ed: &Editor, q: &str) -> f64 {
    ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{q}: {e}"))
}

fn i(ed: &Editor, q: &str) -> i64 {
    ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{q}: {e}"))
}

fn s(ed: &Editor, q: &str) -> String {
    ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{q}: {e}"))
}

fn near(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-6, "{what}: {a} != {b}");
}

/// No opening, room or wall points to a wall or level that is gone.
fn no_orphans(ed: &Editor) {
    for (t, q) in [
        ("opening", "SELECT count(*) FROM opening WHERE wall NOT IN (SELECT id FROM wall)"),
        ("wall", "SELECT count(*) FROM wall WHERE level NOT IN (SELECT id FROM level)"),
        ("room", "SELECT count(*) FROM room WHERE level NOT IN (SELECT id FROM level)"),
        ("slab", "SELECT count(*) FROM slab WHERE level NOT IN (SELECT id FROM level)"),
    ] {
        assert_eq!(i(ed, q), 0, "orphan {t} rows");
    }
}

/// A closed 8 x 6 m house on the ground level: south wall with a door at 2 m, east wall with a
/// window at 2.5 m, an empty level "Upper" at 3 m.
struct Fx {
    ed: Editor,
    ground: i64,
    upper: i64,
    w: Vec<i64>,
    door: i64,
    win: i64,
}

fn house() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let w: Vec<i64> = (0..4).map(|k| add_wall(&mut ed, ground, pts[k], pts[(k + 1) % 4])).collect();
    let door = add_door(&mut ed, w[0], 2.0);
    let spec = OpeningSpec { along: 2.5, width: 1.2, sill: 0.9, height: 1.4, kind: "window".to_string() };
    let win = ed.model.add_opening(w[1], &spec).unwrap();
    ed.reload().unwrap();
    let upper = add_level(&mut ed, "Upper", 3.0);
    Fx { ed, ground, upper, w, door, win }
}

fn r(kind: &str, id: i64) -> String {
    format!("{kind}:{id}")
}

fn refs(v: &[String]) -> J {
    json!({ "refs": v })
}

/// A room in the house; its id.
fn room(fx: &mut Fx) -> i64 {
    ok(
        &mut fx.ed,
        vec![("create_elements", json!({"title": "Room", "cat": "room",
            "items": [{"point": [4.0, 3.0], "name": "Living", "level": r("level", fx.ground)}]}))],
    );
    i(&fx.ed, "SELECT max(id) FROM room")
}

fn room_area(ed: &Editor, room: i64) -> f64 {
    f(ed, &format!("SELECT area FROM room_qty WHERE room={room}"))
}

/// `n` free walls 5 m long, 1 m apart, on the first level.
fn many_walls(n: usize) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wt = ed.types[0].id;
    let specs: Vec<WallSpec> = (0..n)
        .map(|k| WallSpec {
            a: (0.0, k as f64),
            b: (5.0, k as f64),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .collect();
    ed.model.add_walls(&specs).unwrap();
    ed.reload().unwrap();
    ed
}

fn opening_on(ed: &Editor, id: i64) -> (i64, f64, f64) {
    ed.model
        .sql()
        .query_row("SELECT wall, along, width FROM opening WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
}

fn wall_len(ed: &Editor, id: i64) -> f64 {
    f(ed, &format!("SELECT sqrt((bx-ax)*(bx-ax)+(by-ay)*(by-ay)) FROM wall WHERE id={id}"))
}

/// The opening lies inside its wall, whether `along` is its start or its centre.
fn fits(ed: &Editor, id: i64) {
    let (wall, along, width) = opening_on(ed, id);
    let len = wall_len(ed, wall);
    assert!(along >= -1e-6 && along + width / 2.0 <= len + 1e-6, "opening {id}: along {along} width {width} on a {len} m wall");
}

// ---- moving walls and openings ----

#[test]
fn moving_a_wall_with_a_door_a_window_and_a_room_keeps_them_all() {
    let mut fx = house();
    let rm = room(&mut fx);
    let area = room_area(&fx.ed, rm);
    ok(&mut fx.ed, vec![("move_elements", json!({"title": "Out", "target": refs(&[r("wall", fx.w[0])]), "by": [0.0, -1.0]}))]);
    let ed = &fx.ed;
    near(f(ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[0])), -1.0, "the wall moved");
    let (wall, along, _) = opening_on(ed, fx.door);
    assert_eq!(wall, fx.w[0], "the door stays in its wall");
    near(along, 2.0, "the door keeps its place along the wall");
    assert_eq!(opening_on(ed, fx.win).0, fx.w[1], "the window stays in its wall");
    // the joined side walls follow the moved one: the house stays closed
    near(f(ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[1])), -1.0, "east wall start follows");
    near(f(ed, &format!("SELECT by FROM wall WHERE id={}", fx.w[3])), -1.0, "west wall end follows");
    near(opening_on(ed, fx.win).1, 3.5, "the window keeps its place on the plan");
    let grown = room_area(ed, rm) - area;
    assert!(grown > 7.0 && grown < 8.5, "the room grows by about 8 m2: {grown}");
    no_orphans(ed);
}

#[test]
fn moving_a_door_slides_it_along_its_wall() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("move_elements", json!({"title": "Door", "target": refs(&[r("door", fx.door)]), "by": [1.0, 0.5]}))]);
    let (wall, along, _) = opening_on(&fx.ed, fx.door);
    assert_eq!(wall, fx.w[0]);
    near(along, 3.0, "only the part along the wall applies");
}

#[test]
fn moving_a_door_past_the_wall_end_never_leaves_it_hanging() {
    let mut fx = house();
    let (mut ss, res) = turn_of(&mut fx.ed, vec![("move_elements", json!({"title": "Door", "target": refs(&[r("door", fx.door)]), "by": [20.0, 0.0]}))]);
    if !res[0].1 && ss.can_apply() {
        ss.apply(&mut fx.ed).unwrap();
        assert!(ss.wait_idle(&mut fx.ed, WAIT));
    }
    fits(&fx.ed, fx.door);
}

#[test]
fn a_move_by_nothing_is_refused() {
    let mut fx = house();
    refused(&mut fx.ed, vec![("move_elements", json!({"title": "Zero", "target": refs(&[r("wall", fx.w[0])]), "by": [0.0, 0.0]}))]);
}

#[test]
fn a_move_a_million_km_away_is_refused() {
    let mut fx = house();
    refused(&mut fx.ed, vec![("move_elements", json!({"title": "Far", "target": refs(&[r("wall", fx.w[0])]), "by": [1.0e9, 0.0]}))]);
}

#[test]
fn rotating_the_house_keeps_openings_and_the_room_area() {
    let mut fx = house();
    let rm = room(&mut fx);
    let area = room_area(&fx.ed, rm);
    let mut all: Vec<String> = fx.w.iter().map(|w| r("wall", *w)).collect();
    all.extend([r("door", fx.door), r("window", fx.win), r("room", rm)]);
    ok(&mut fx.ed, vec![("rotate_elements", json!({"title": "Turn", "target": refs(&all), "center": [0.0, 0.0], "angle": 90.0}))]);
    let ed = &fx.ed;
    near(f(ed, &format!("SELECT bx FROM wall WHERE id={}", fx.w[0])), 0.0, "south wall now runs north");
    near(f(ed, &format!("SELECT by FROM wall WHERE id={}", fx.w[0])), 8.0, "south wall now runs north");
    let (wall, along, _) = opening_on(ed, fx.door);
    assert_eq!(wall, fx.w[0]);
    near(along, 2.0, "door along");
    assert!((room_area(ed, rm) - area).abs() < 1e-3, "room area kept");
    no_orphans(ed);
}

#[test]
fn scaling_the_house_by_half_keeps_every_opening_inside_its_wall() {
    let mut fx = house();
    let all: Vec<String> = fx.w.iter().map(|w| r("wall", *w)).collect();
    ok(&mut fx.ed, vec![("scale_elements", json!({"title": "Half", "target": refs(&all), "center": [0.0, 0.0], "factor": 0.5}))]);
    near(wall_len(&fx.ed, fx.w[0]), 4.0, "south wall halves");
    fits(&fx.ed, fx.door);
    fits(&fx.ed, fx.win);
}

#[test]
fn mirroring_a_wall_with_its_door_as_a_copy_puts_a_door_in_the_copy() {
    let mut fx = house();
    let (walls, openings) = (count(&fx.ed.model, "wall"), count(&fx.ed.model, "opening"));
    ok(&mut fx.ed, vec![("mirror_elements", json!({"title": "Mirror", "target": refs(&[r("wall", fx.w[0]), r("door", fx.door)]),
        "a": [0.0, -2.0], "b": [8.0, -2.0], "copy": true}))]);
    assert_eq!(count(&fx.ed.model, "wall"), walls + 1);
    assert_eq!(count(&fx.ed.model, "opening"), openings + 1, "the copy has its door");
    assert_eq!(opening_on(&fx.ed, fx.door).0, fx.w[0], "the original keeps its door");
    let copy = i(&fx.ed, "SELECT max(id) FROM wall");
    assert_eq!(i(&fx.ed, &format!("SELECT count(*) FROM opening WHERE wall={copy}")), 1);
    near(f(&fx.ed, &format!("SELECT ay FROM wall WHERE id={copy}")), -4.0, "mirrored across y=-2");
}

#[test]
fn an_offset_copy_of_a_wall_leaves_the_original_door_alone() {
    let mut fx = house();
    let walls = count(&fx.ed.model, "wall");
    ok(&mut fx.ed, vec![("offset_wall", json!({"title": "Offset", "target": refs(&[r("wall", fx.w[0])]), "distance": 1.5, "side": "right"}))]);
    assert_eq!(count(&fx.ed.model, "wall"), walls + 1);
    assert_eq!(opening_on(&fx.ed, fx.door).0, fx.w[0]);
}

#[test]
fn splitting_a_wall_keeps_the_door_in_the_part_it_stands_in() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("split_wall", json!({"title": "Split", "target": refs(&[r("wall", fx.w[0])]), "at": [5.0, 0.0]}))]);
    let (wall, along, _) = opening_on(&fx.ed, fx.door);
    let (ax, bx): (f64, f64) = fx.ed.model.sql()
        .query_row("SELECT ax, bx FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(ax.min(bx) <= 2.0 && ax.max(bx) >= 2.9, "the door's wall runs {ax}..{bx}");
    near(ax.min(bx) + along, 2.0, "the door stays where it was on the plan");
    fits(&fx.ed, fx.door);
    no_orphans(&fx.ed);
}

#[test]
fn splitting_a_wall_through_a_door_never_cuts_the_door() {
    let mut fx = house();
    let (mut ss, res) = turn_of(&mut fx.ed, vec![("split_wall", json!({"title": "Split", "target": refs(&[r("wall", fx.w[0])]), "at": [2.3, 0.0]}))]);
    if !res[0].1 && ss.can_apply() {
        ss.apply(&mut fx.ed).unwrap();
        assert!(ss.wait_idle(&mut fx.ed, WAIT));
    }
    assert_eq!(count(&fx.ed.model, "opening"), 2, "the door is still there");
    fits(&fx.ed, fx.door);
}

// ---- types ----

#[test]
fn changing_the_type_of_a_wall_with_openings_keeps_them() {
    let mut fx = house();
    ok(&mut fx.ed, vec![
        ("create_type", json!({"title": "Type", "cat": "wall", "name": "W300", "fields": {"layers": [{"material": "Concrete", "thickness": 0.3}]}})),
        ("replace_type", json!({"title": "Retype", "target": refs(&[r("wall", fx.w[0])]), "to": "wall_type:n1"})),
    ]);
    let wt = i(&fx.ed, &format!("SELECT wtype FROM wall WHERE id={}", fx.w[0]));
    assert_eq!(s(&fx.ed, &format!("SELECT name FROM wall_type WHERE id={wt}")), "W300");
    assert_eq!(opening_on(&fx.ed, fx.door), (fx.w[0], 2.0, 0.9));
}

#[test]
fn a_thicker_wall_type_keeps_the_openings_of_every_wall() {
    let mut fx = house();
    let wt = i(&fx.ed, &format!("SELECT wtype FROM wall WHERE id={}", fx.w[0]));
    ok(&mut fx.ed, vec![("edit_wall_type", json!({"title": "Thicker", "type": r("wall_type", wt), "action": "resize", "layer": 1, "thickness": 0.4}))]);
    assert_eq!(count(&fx.ed.model, "opening"), 2);
    assert_eq!(opening_on(&fx.ed, fx.door).0, fx.w[0]);
    assert_eq!(opening_on(&fx.ed, fx.win).0, fx.w[1]);
}

#[test]
fn renaming_a_type_used_by_500_walls_keeps_them_on_it() {
    let mut ed = many_walls(500);
    let wt = ed.types[0].id;
    ok(&mut ed, vec![("update_elements", json!({"title": "Rename", "target": refs(&[r("wall_type", wt)]), "set": {"name": "Exterior 300"}}))]);
    assert_eq!(s(&ed, &format!("SELECT name FROM wall_type WHERE id={wt}")), "Exterior 300");
    assert_eq!(i(&ed, &format!("SELECT count(*) FROM wall WHERE wtype={wt}")), 500);
}

#[test]
fn retyping_500_walls_by_a_filter_is_one_step() {
    let mut ed = many_walls(500);
    ok(&mut ed, vec![
        ("create_type", json!({"title": "Type", "cat": "wall", "name": "W300", "fields": {"layers": [{"material": "Concrete", "thickness": 0.3}]}})),
        ("replace_type", json!({"title": "Retype", "target": {"filter": "category=wall"}, "to": "wall_type:n1"})),
    ]);
    let wt = i(&ed, "SELECT id FROM wall_type WHERE name='W300'");
    assert_eq!(i(&ed, &format!("SELECT count(*) FROM wall WHERE wtype={wt}")), 500);
}

// ---- levels ----

#[test]
fn deleting_a_level_with_elements_is_refused() {
    let mut fx = house();
    let up = fx.upper;
    add_wall(&mut fx.ed, up, (0.0, 0.0), (4.0, 0.0));
    refused(&mut fx.ed, vec![("delete_level", json!({"title": "Drop", "level": r("level", up)}))]);
    no_orphans(&fx.ed);
}

#[test]
fn deleting_an_empty_level_works() {
    let mut fx = house();
    let n = count(&fx.ed.model, "level");
    ok(&mut fx.ed, vec![("delete_level", json!({"title": "Drop", "level": r("level", fx.upper)}))]);
    assert_eq!(count(&fx.ed.model, "level"), n - 1);
    no_orphans(&fx.ed);
}

#[test]
fn deleting_the_last_level_is_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    refused(&mut ed, vec![("delete_level", json!({"title": "Drop", "level": r("level", l)}))]);
}

#[test]
fn a_pinned_level_keeps_its_elevation_and_is_not_deleted() {
    let mut fx = house();
    let up = r("level", fx.upper);
    ok(&mut fx.ed, vec![("pin_elements", json!({"title": "Pin", "target": refs(&[up.clone()]), "pinned": true}))]);
    refused(&mut fx.ed, vec![("delete_level", json!({"title": "Drop", "level": up.clone()}))]);
    refused(&mut fx.ed, vec![("edit_level", json!({"title": "Raise", "level": up, "elevation": 3.5}))]);
}

#[test]
fn raising_a_level_keeps_its_walls_on_it() {
    let mut fx = house();
    let up = fx.upper;
    let wall = add_wall(&mut fx.ed, up, (0.0, 0.0), (4.0, 0.0));
    ok(&mut fx.ed, vec![("edit_level", json!({"title": "Raise", "level": r("level", up), "elevation": 3.5}))]);
    near(f(&fx.ed, &format!("SELECT elevation FROM level WHERE id={up}")), 3.5, "elevation");
    assert_eq!(i(&fx.ed, &format!("SELECT level FROM wall WHERE id={wall}")), up);
}

#[test]
fn elem_set_on_a_level_renames_it_as_edit_level_does() {
    // UQ rename_upper: the model wrote elem_set {ref: level:N, name: Name}
    let mut fx = house();
    let up = fx.upper;
    ok(&mut fx.ed, vec![("elem_set", json!({"title": "Rename", "ref": r("level", up), "name": "Name", "value": "First floor"}))]);
    assert_eq!(s(&fx.ed, &format!("SELECT name FROM level WHERE id={up}")), "First floor");
    ok(&mut fx.ed, vec![("elem_set", json!({"title": "Raise", "ref": r("level", up), "name": "Elevation", "value": "3.5"}))]);
    near(f(&fx.ed, &format!("SELECT elevation FROM level WHERE id={up}")), 3.5, "elevation");
    refused(&mut fx.ed, vec![("elem_set", json!({"title": "X", "ref": r("level", up), "name": "Colour", "value": "red"}))]);
}

#[test]
fn elem_describe_on_a_level_names_it_and_edit_level() {
    // UQ rename_upper: elem_describe {ref: level:N} was refused as an unknown kind
    let mut fx = house();
    let up = fx.upper;
    let (_s, res) = turn_of(&mut fx.ed, vec![("elem_describe", json!({"ref": r("level", up)}))]);
    assert!(!res[0].1 && res[0].0.contains("Upper") && res[0].0.contains("edit_level"), "{res:?}");
}

#[test]
fn update_elements_on_a_level_renames_it_as_edit_level_does() {
    // UQ rename_upper: update_elements {target: {refs: [level:N]}, set: {name}} was refused
    let mut fx = house();
    let up = fx.upper;
    ok(&mut fx.ed, vec![("update_elements", json!({"title": "Rename", "target": refs(&[r("level", up)]), "set": {"name": "First floor"}}))]);
    assert_eq!(s(&fx.ed, &format!("SELECT name FROM level WHERE id={up}")), "First floor");
    // the answer says what happens, as changed counts only elements
    let (_s, res) = turn_of(&mut fx.ed, vec![("edit_level", json!({"title": "R", "level": r("level", up), "name": "Mezzanine"})),
        ("describe_category", json!({"cat": "level"}))]);
    assert!(res.iter().all(|x| !x.1), "{res:?}");
    assert!(res[0].0.contains("name Mezzanine on Apply") && res[1].0.contains("edit_level"), "{res:?}");
}

#[test]
fn edit_level_takes_a_bare_level_id_as_text() {
    // UQ rename_upper: {"level": "2"} was refused as no level 2
    let mut fx = house();
    let up = fx.upper;
    ok(&mut fx.ed, vec![("edit_level", json!({"title": "Rename", "level": up.to_string(), "name": "First floor"}))]);
    assert_eq!(s(&fx.ed, &format!("SELECT name FROM level WHERE id={up}")), "First floor");
}

#[test]
fn renaming_a_level_to_a_name_in_use_is_refused() {
    let mut fx = house();
    let name = s(&fx.ed, &format!("SELECT name FROM level WHERE id={}", fx.ground));
    refused(&mut fx.ed, vec![("edit_level", json!({"title": "Rename", "level": r("level", fx.upper), "name": name}))]);
}

#[test]
fn a_floor_is_copied_to_20_levels_above() {
    let mut fx = house();
    for k in 2..=20 {
        add_level(&mut fx.ed, &format!("Floor {k}"), 3.0 * k as f64);
    }
    let mut all: Vec<String> = fx.w.iter().map(|w| r("wall", *w)).collect();
    all.extend([r("door", fx.door), r("window", fx.win)]);
    let offsets: Vec<J> = (1..=20).map(|k| json!([0.0, 0.0, 3.0 * k as f64])).collect();
    ok(&mut fx.ed, vec![("copy_elements", json!({"title": "Floors", "target": refs(&all), "offsets": offsets}))]);
    let per_level = "SELECT l.elevation, (SELECT count(*) FROM wall w WHERE w.level=l.id), \
        (SELECT count(*) FROM opening o JOIN wall w ON o.wall=w.id WHERE w.level=l.id) FROM level l ORDER BY l.elevation";
    let mut q = fx.ed.model.sql().prepare(per_level).unwrap();
    let rows: Vec<(f64, i64, i64)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|x| x.unwrap()).collect();
    assert_eq!(rows.len(), 21, "{rows:?}");
    for (el, walls, openings) in rows {
        assert_eq!((walls, openings), (4, 2), "level at {el}");
    }
}

#[test]
fn a_wall_is_arrayed_fifty_times() {
    let mut fx = house();
    let free = add_wall(&mut fx.ed, fx.ground, (20.0, 0.0), (25.0, 0.0));
    let n = count(&fx.ed.model, "wall");
    ok(&mut fx.ed, vec![("array_elements", json!({"title": "Array", "target": refs(&[r("wall", free)]), "mode": "linear", "count": 50, "step": [0.0, 1.0]}))]);
    assert_eq!(count(&fx.ed.model, "wall"), n + 49);
}

// ---- stairs, floors, shafts ----

#[test]
fn mirroring_a_stair_turns_its_run_around() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("create_elements", json!({"title": "Stair", "cat": "stair", "items": [{"origin": [1.0, 1.0], "angle": 0,
        "shape": "straight", "level": r("level", fx.ground), "top_level": r("level", fx.upper)}]}))]);
    let st = i(&fx.ed, "SELECT max(id) FROM stair");
    ok(&mut fx.ed, vec![("mirror_elements", json!({"title": "Mirror", "target": refs(&[r("stair", st)]), "a": [4.0, -5.0], "b": [4.0, 10.0], "copy": false}))]);
    let (x, y, a): (f64, f64, f64) = fx.ed.model.sql()
        .query_row("SELECT x, y, angle FROM stair WHERE id=?1", [st], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    near(x, 7.0, "origin mirrored across x=4");
    near(y, 1.0, "origin y kept");
    let deg = if a.abs() > 7.0 { a } else { a.to_degrees() };
    assert!(((deg.rem_euclid(360.0)) - 180.0).abs() < 1e-6, "the run now points west: angle {a}");
}

#[test]
fn a_floor_with_a_shaft_cannot_be_split_by_the_wall_tool() {
    let mut fx = house();
    ok(&mut fx.ed, vec![
        ("create_elements", json!({"title": "Floor", "cat": "floor", "items": [{"outer": [[0.0, 0.0], [8.0, 0.0], [8.0, 6.0], [0.0, 6.0]], "level": r("level", fx.ground)}]})),
        ("create_elements", json!({"title": "Shaft", "cat": "shaft", "items": [{"ring": [[3.0, 2.0], [4.0, 2.0], [4.0, 3.0], [3.0, 3.0]],
            "level": r("level", fx.ground), "top_level": r("level", fx.upper)}]})),
    ]);
    let slab = i(&fx.ed, "SELECT max(id) FROM slab");
    refused(&mut fx.ed, vec![("split_wall", json!({"title": "Split", "target": refs(&[r("floor", slab)]), "at": [4.0, 3.0]}))]);
}

#[test]
fn a_new_outline_of_a_floor_keeps_its_hole() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("create_elements", json!({"title": "Floor", "cat": "floor", "items": [{"outer": [[0.0, 0.0], [8.0, 0.0], [8.0, 6.0], [0.0, 6.0]],
        "holes": [[[3.0, 2.0], [4.0, 2.0], [4.0, 3.0], [3.0, 3.0]]], "level": r("level", fx.ground)}]}))]);
    let slab = i(&fx.ed, "SELECT max(id) FROM slab");
    let holes = i(&fx.ed, &format!("SELECT count(*) FROM slab_vertex WHERE slab={slab} AND ring>0"));
    assert_eq!(holes, 4);
    ok(&mut fx.ed, vec![("update_elements", json!({"title": "Bigger", "target": refs(&[r("floor", slab)]),
        "set": {"outer": [[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]]}}))]);
    assert_eq!(i(&fx.ed, &format!("SELECT count(*) FROM slab_vertex WHERE slab={slab} AND ring>0")), holes);
    near(f(&fx.ed, &format!("SELECT max(x) FROM slab_vertex WHERE slab={slab} AND ring=0")), 10.0, "outline");
}

// ---- deleting ----

#[test]
fn deleting_a_wall_takes_its_door_with_it() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("delete_elements", json!({"title": "Drop", "target": refs(&[r("wall", fx.w[0])])}))]);
    assert_eq!(count(&fx.ed.model, "opening"), 1);
    no_orphans(&fx.ed);
}

#[test]
fn a_wall_moved_then_deleted_in_one_plan_is_gone_with_its_door() {
    let mut fx = house();
    let w = refs(&[r("wall", fx.w[0])]);
    ok(&mut fx.ed, vec![
        ("move_elements", json!({"title": "Move", "target": w.clone(), "by": [0.0, -1.0]})),
        ("delete_elements", json!({"title": "Drop", "target": w})),
    ]);
    assert_eq!(i(&fx.ed, &format!("SELECT count(*) FROM wall WHERE id={}", fx.w[0])), 0);
    no_orphans(&fx.ed);
}

#[test]
fn the_same_wall_deleted_twice_in_one_plan_is_deleted_once() {
    let mut fx = house();
    let w = refs(&[r("wall", fx.w[2])]);
    let (mut ss, res) = turn_of(&mut fx.ed, vec![
        ("delete_elements", json!({"title": "Drop", "target": w})),
        ("delete_elements", json!({"title": "Drop again", "target": w})),
    ]);
    assert!(!res[0].1, "{}", res[0].0);
    assert!(ss.can_apply(), "{:?}", ss.plan().map(|p| p.issues.clone()));
    ss.apply(&mut fx.ed).unwrap();
    assert!(ss.wait_idle(&mut fx.ed, WAIT));
    assert_eq!(count(&fx.ed.model, "wall"), 3);
    no_orphans(&fx.ed);
}

// ---- pinned ----

#[test]
fn a_pinned_wall_is_neither_moved_nor_deleted_until_unpinned() {
    let mut fx = house();
    let w = refs(&[r("wall", fx.w[0])]);
    ok(&mut fx.ed, vec![("pin_elements", json!({"title": "Pin", "target": w.clone(), "pinned": true}))]);
    refused(&mut fx.ed, vec![("move_elements", json!({"title": "Move", "target": w.clone(), "by": [0.0, -1.0]}))]);
    refused(&mut fx.ed, vec![("delete_elements", json!({"title": "Drop", "target": w}))]);
    refused(&mut fx.ed, vec![("rotate_elements", json!({"title": "Turn", "target": w.clone(), "center": [0.0, 0.0], "angle": 10.0}))]);
    ok(&mut fx.ed, vec![("pin_elements", json!({"title": "Unpin", "target": w.clone(), "pinned": false}))]);
    ok(&mut fx.ed, vec![("move_elements", json!({"title": "Move", "target": w.clone(), "by": [0.0, -1.0]}))]);
    near(f(&fx.ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[0])), -1.0, "moved after unpin");
}

#[test]
fn a_filter_that_takes_a_pinned_wall_moves_only_the_free_ones() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("pin_elements", json!({"title": "Pin", "target": refs(&[r("wall", fx.w[0])]), "pinned": true}))]);
    let (ax, ay) = (f(&fx.ed, &format!("SELECT ax FROM wall WHERE id={}", fx.w[0])), f(&fx.ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[0])));
    let (mut ss, _) = turn_of(&mut fx.ed, vec![("move_elements", json!({"title": "All", "target": {"filter": "category=wall"}, "by": [5.0, 0.0]}))]);
    if ss.can_apply() {
        ss.apply(&mut fx.ed).unwrap();
        assert!(ss.wait_idle(&mut fx.ed, WAIT));
    }
    near(f(&fx.ed, &format!("SELECT ax FROM wall WHERE id={}", fx.w[0])), ax, "the pinned wall stays");
    near(f(&fx.ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[0])), ay, "the pinned wall stays");
}

// ---- linked models ----

#[test]
fn moving_every_wall_leaves_a_linked_model_where_it_is() {
    let mut fx = house();
    let link = fx.ed.model.add_link("other.ifc", "Neighbour", ddc_model::links::Transform::default()).unwrap();
    fx.ed.reload().unwrap();
    ok(&mut fx.ed, vec![("move_elements", json!({"title": "All", "target": {"filter": "category=wall"}, "by": [1.0, 0.0]}))]);
    near(f(&fx.ed, &format!("SELECT dx FROM model_link WHERE id={link}")), 0.0, "the link stays");
    near(f(&fx.ed, &format!("SELECT ax FROM wall WHERE id={}", fx.w[0])), 1.0, "host walls moved");
}

// ---- units and values ----

#[test]
fn an_imperial_project_still_moves_by_metres() {
    let mut fx = house();
    fx.ed.tool.units = ddc_app::units::Units::Imperial;
    ok(&mut fx.ed, vec![("move_elements", json!({"title": "Move", "target": refs(&[r("wall", fx.w[0])]), "by": [0.0, -1.0]}))]);
    near(f(&fx.ed, &format!("SELECT ay FROM wall WHERE id={}", fx.w[0])), -1.0, "one metre, not one foot");
}

#[test]
fn heights_take_units_percent_and_factors() {
    let mut fx = house();
    let h = |ed: &Editor, w: i64| f(ed, &format!("SELECT height FROM wall WHERE id={w}"));
    ok(&mut fx.ed, vec![
        ("update_elements", json!({"title": "a", "target": refs(&[r("wall", fx.w[0])]), "set": {"height": "+0.5 m"}})),
        ("update_elements", json!({"title": "b", "target": refs(&[r("wall", fx.w[1])]), "set": {"height": "-10%"}})),
        ("update_elements", json!({"title": "c", "target": refs(&[r("wall", fx.w[2])]), "set": {"height": "x1.2"}})),
    ]);
    near(h(&fx.ed, fx.w[0]), 3.5, "+0.5 m");
    near(h(&fx.ed, fx.w[1]), 2.7, "-10%");
    near(h(&fx.ed, fx.w[2]), 3.6, "x1.2");
}

#[test]
fn an_imperial_project_takes_a_height_in_feet() {
    let mut fx = house();
    fx.ed.tool.units = ddc_app::units::Units::Imperial;
    ok(&mut fx.ed, vec![("update_elements", json!({"title": "Ten feet", "target": refs(&[r("wall", fx.w[0])]), "set": {"height": "10 ft"}}))]);
    near(f(&fx.ed, &format!("SELECT height FROM wall WHERE id={}", fx.w[0])), 3.048, "10 ft");
}

#[test]
fn a_negative_wall_height_is_refused() {
    let mut fx = house();
    refused(&mut fx.ed, vec![("update_elements", json!({"title": "Neg", "target": refs(&[r("wall", fx.w[0])]), "set": {"height": -3.0}}))]);
}

// ---- names ----

#[test]
fn a_level_name_of_80_characters_is_kept_whole_and_81_is_refused() {
    let mut fx = house();
    let long = "L".repeat(80);
    ok(&mut fx.ed, vec![("create_level", json!({"title": "Long", "name": long, "elevation": 6.0}))]);
    assert_eq!(i(&fx.ed, &format!("SELECT count(*) FROM level WHERE name='{long}'")), 1);
    refused(&mut fx.ed, vec![("create_level", json!({"title": "Longer", "name": "M".repeat(81), "elevation": 9.0}))]);
}

#[test]
fn a_very_long_room_name_is_kept_whole_or_refused_never_cut() {
    let mut fx = house();
    let long = "Conference room of the eastern wing ".repeat(14);
    let (mut ss, res) = turn_of(&mut fx.ed, vec![("create_elements", json!({"title": "Room", "cat": "room",
        "items": [{"point": [4.0, 3.0], "name": long, "level": r("level", fx.ground)}]}))]);
    if res[0].1 {
        assert_eq!(count(&fx.ed.model, "room"), 0);
        return;
    }
    assert!(ss.can_apply());
    ss.apply(&mut fx.ed).unwrap();
    assert!(ss.wait_idle(&mut fx.ed, WAIT));
    assert_eq!(s(&fx.ed, "SELECT name FROM room"), long);
}

#[test]
fn names_in_other_scripts_are_kept_as_written() {
    let mut fx = house();
    let (lv, rm) = ("الطابق الثاني", "リビング・ダイニング");
    ok(&mut fx.ed, vec![
        ("edit_level", json!({"title": "Rename", "level": r("level", fx.upper), "name": lv})),
        ("create_elements", json!({"title": "Room", "cat": "room", "items": [{"point": [4.0, 3.0], "name": rm, "level": r("level", fx.ground)}]})),
    ]);
    assert_eq!(s(&fx.ed, &format!("SELECT name FROM level WHERE id={}", fx.upper)), lv);
    assert_eq!(s(&fx.ed, "SELECT name FROM room"), rm);
}

#[test]
fn a_type_name_already_in_use_is_not_made_twice() {
    let mut fx = house();
    let name = s(&fx.ed, &format!("SELECT name FROM wall_type WHERE id={}", fx.ed.types[0].id));
    let types = count(&fx.ed.model, "wall_type");
    let (mut ss, res) = turn_of(&mut fx.ed, vec![("create_type", json!({"title": "Dup", "cat": "wall", "name": name,
        "fields": {"layers": [{"material": "Concrete", "thickness": 0.3}]}}))]);
    if !res[0].1 && ss.can_apply() {
        ss.apply(&mut fx.ed).unwrap();
        assert!(ss.wait_idle(&mut fx.ed, WAIT));
    }
    let same = i(&fx.ed, &format!("SELECT count(*) FROM wall_type WHERE name='{}'", name.replace('\'', "''")));
    assert_eq!(same, 1, "one type of that name");
    assert!(count(&fx.ed.model, "wall_type") <= types + 1);
}

// ---- empty and big models ----

#[test]
fn an_empty_model_refuses_moving_and_deleting_nothing() {
    let mut ed = Editor::new_in_memory().unwrap();
    refused(&mut ed, vec![("move_elements", json!({"title": "Move", "target": {"filter": "category=wall"}, "by": [1.0, 0.0]}))]);
    refused(&mut ed, vec![("delete_elements", json!({"title": "Drop", "target": {"filter": "category=wall"}}))]);
}

#[test]
fn an_empty_model_takes_its_first_wall() {
    let mut ed = Editor::new_in_memory().unwrap();
    ok(&mut ed, vec![("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}))]);
    assert_eq!(count(&ed.model, "wall"), 1);
}

#[test]
fn ten_thousand_walls_take_a_new_height_in_one_step() {
    let mut ed = many_walls(10_000);
    ok(&mut ed, vec![("update_elements", json!({"title": "Taller", "target": {"filter": "category=wall"}, "set": {"height": 3.5}}))]);
    assert_eq!(i(&ed, "SELECT count(*) FROM wall WHERE abs(height-3.5)<1e-9"), 10_000);
}

#[test]
fn ten_thousand_walls_of_one_level_are_deleted_in_one_undo_step() {
    let mut ed = many_walls(10_000);
    let upper = add_level(&mut ed, "Upper", 3.0);
    let kept = add_wall(&mut ed, upper, (0.0, 0.0), (5.0, 0.0));
    let (mut ss, res) = turn_of(&mut ed, vec![("delete_elements", json!({"title": "Clear", "target": {"filter": "category=wall level=1"}}))]);
    assert!(!res[0].1, "{}", res[0].0);
    // a mass delete waits for the card's "Allow large", as the person would press it
    ss.allow_large(true);
    assert!(ss.wait_idle(&mut ed, WAIT));
    apply_and_check(&mut ss, &mut ed);
    assert_eq!(count(&ed.model, "wall"), 1);
    assert_eq!(i(&ed, "SELECT id FROM wall"), kept);
}

#[test]
fn deleting_every_element_of_the_model_is_left_to_the_person() {
    let mut ed = many_walls(10_000);
    let before = live_hash(&ed.model);
    let (mut ss, res) = turn_of(&mut ed, vec![("delete_elements", json!({"title": "Clear", "target": {"filter": "category=wall"}}))]);
    assert!(!res[0].1, "{}", res[0].0);
    ss.allow_large(true);
    assert!(ss.wait_idle(&mut ed, WAIT));
    assert!(!ss.can_apply(), "Allow large never lifts a wipe");
    let p = ss.plan().expect("a plan").clone();
    assert!(p.issues.iter().any(|i| i.text_key == "ai.issue.wipe"), "{:?}", p.issues);
    assert_eq!(live_hash(&ed.model), before);
}

// ---- undo and drafts ----

#[test]
fn undo_after_two_applies_goes_back_one_and_a_new_apply_drops_the_redo() {
    let mut ed = Editor::new_in_memory().unwrap();
    let wall = |y: f64| ("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0.0, y], "b": [5.0, y]}]}));
    ok(&mut ed, vec![wall(0.0)]);
    ok(&mut ed, vec![wall(2.0)]);
    ed.undo();
    assert_eq!(count(&ed.model, "wall"), 1, "undo takes back the second apply only");
    ok(&mut ed, vec![wall(4.0)]);
    ed.redo();
    assert_eq!(count(&ed.model, "wall"), 2, "the undone apply does not come back after a new one");
    ed.undo();
    ed.undo();
    assert_eq!(count(&ed.model, "wall"), 0);
}

#[test]
fn a_hand_edit_made_while_a_draft_waits_survives_its_apply() {
    let mut fx = house();
    let (mut ss, res) = turn_of(&mut fx.ed, vec![("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0.0, 10.0], "b": [5.0, 10.0]}]}))]);
    assert!(!res[0].1, "{}", res[0].0);
    let g = fx.ground;
    let mine = add_wall(&mut fx.ed, g, (0.0, 20.0), (5.0, 20.0));
    if ss.apply(&mut fx.ed).is_ok() {
        assert!(ss.wait_idle(&mut fx.ed, WAIT));
        assert_eq!(i(&fx.ed, "SELECT count(*) FROM wall WHERE abs(ay-10)<1e-9"), 1, "the draft's wall");
    }
    assert_eq!(i(&fx.ed, &format!("SELECT count(*) FROM wall WHERE id={mine}")), 1, "the person's wall stays");
}

#[test]
fn a_failed_call_in_the_middle_keeps_the_good_ones() {
    let mut ed = Editor::new_in_memory().unwrap();
    let wall = |y: f64| ("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0.0, y], "b": [5.0, y]}]}));
    let (mut ss, res) = turn_of(&mut ed, vec![
        wall(0.0),
        ("move_elements", json!({"title": "Ghost", "target": {"refs": ["wall:999999"]}, "by": [1.0, 0.0]})),
        wall(3.0),
    ]);
    assert_eq!(res.iter().map(|r| r.1).collect::<Vec<_>>(), [false, true, false], "{res:?}");
    assert!(ss.can_apply(), "{:?}", ss.plan().map(|p| p.issues.clone()));
    apply_and_check(&mut ss, &mut ed);
    assert_eq!(count(&ed.model, "wall"), 2);
}

#[test]
fn a_draft_built_on_a_wall_of_the_same_plan_applies_in_order() {
    let mut ed = Editor::new_in_memory().unwrap();
    ok(&mut ed, vec![
        ("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]})),
        ("create_elements", json!({"title": "Door", "cat": "door", "items": [{"wall": "wall:n1", "along": 1.0}]})),
        ("move_elements", json!({"title": "Move", "target": {"refs": ["wall:n1"]}, "by": [0.0, 2.0]})),
    ]);
    let w = i(&ed, "SELECT id FROM wall");
    near(f(&ed, &format!("SELECT ay FROM wall WHERE id={w}")), 2.0, "moved");
    assert_eq!(opening_on(&ed, i(&ed, "SELECT id FROM opening")).0, w);
}

#[test]
fn a_floor_splits_by_a_line_and_each_part_keeps_its_opening() {
    let mut fx = house();
    ok(&mut fx.ed, vec![("create_elements", json!({"title": "Floor", "cat": "floor", "items": [{"outer": [[0.0, 0.0], [8.0, 0.0], [8.0, 6.0], [0.0, 6.0]],
        "holes": [[[1.0, 2.0], [2.0, 2.0], [2.0, 3.0], [1.0, 3.0]], [[6.0, 2.0], [7.0, 2.0], [7.0, 3.0], [6.0, 3.0]]],
        "level": r("level", fx.ground)}]}))]);
    let slab = i(&fx.ed, "SELECT max(id) FROM slab");
    ok(&mut fx.ed, vec![("split_wall", json!({"title": "Split floor", "target": refs(&[r("floor", slab)]), "at": [4.0, -1.0], "to": [4.0, 7.0]}))]);
    assert_eq!(i(&fx.ed, "SELECT count(*) FROM slab"), 2);
    assert_eq!(i(&fx.ed, "SELECT count(DISTINCT stype) FROM slab"), 1, "both parts keep the type");
    for (id, holes) in [(slab, 1), (i(&fx.ed, "SELECT max(id) FROM slab"), 1)] {
        assert_eq!(i(&fx.ed, &format!("SELECT count(DISTINCT ring) FROM slab_vertex WHERE slab={id} AND ring>0")), holes, "slab {id}");
    }
    near(f(&fx.ed, &format!("SELECT max(x) FROM slab_vertex WHERE slab={slab} AND ring=0")) - f(&fx.ed, &format!("SELECT min(x) FROM slab_vertex WHERE slab={slab} AND ring=0")), 4.0, "half width");
    // a cut through an opening is refused
    refused(&mut fx.ed, vec![("split_wall", json!({"title": "Split", "target": refs(&[r("floor", slab)]), "at": [6.5, -1.0], "to": [6.5, 7.0]}))]);
}

#[test]
fn a_long_note_is_kept_whole_and_wraps() {
    let mut fx = house();
    let long = "Fire stopping to be checked at every penetration of the slab before the ceiling closes. ".repeat(4);
    let long = long.trim_end().to_string();
    ok(&mut fx.ed, vec![("create_elements", json!({"title": "Note", "cat": "anno", "items": [{"kind": "text", "at": [1.0, 1.0], "text": long, "level": r("level", fx.ground)}]}))]);
    let id = i(&fx.ed, "SELECT max(id) FROM anno");
    let ddc_model::AnnoShape::Text(n) = fx.ed.model.anno(id).unwrap().shape else { panic!("not a text note") };
    assert_eq!(n.text, long, "never cut");
    assert!(n.wrap_mm.is_some(), "a long note wraps onto new lines");
}
