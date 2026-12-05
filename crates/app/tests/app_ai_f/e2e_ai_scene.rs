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
    // Ground reuses the empty Level 1
    assert_eq!(now[0], before[0] + 2, "{now:?}");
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

#[test]
fn replace_refuses_a_level_it_cannot_clear_whole() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| r.get(0)).unwrap();
    let a = json!({"title": "A", "rooms": [{"level": level, "name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, reply, err) = call(&mut ed, a);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    let top = ed.model.add_level("Stair top", 3.0).unwrap();
    ed.model.add_stair(&ddc_model::StairSpec::straight(ed.level, top, (20.0, 20.0), 0.0)).unwrap();
    let before = counts(&ed);
    let b = json!({"title": "B", "levels": [{"name": level, "mode": "replace"}],
        "rooms": [{"name": "B", "polygon": rect(0.0, 0.0, 5.0, 3.0)}]});
    let (_s, reply, err) = call(&mut ed, b);
    let text = reply.to_string();
    assert!(err && text.contains("args.levels[0].mode") && text.contains("stair (1)"), "{text}");
    assert_eq!(counts(&ed), before, "nothing is cleared");
}

#[test]
fn the_final_check_names_every_difference() {
    use ddc_app::ai::plan::{ElRef, IdOrNew, NewElem};
    use ddc_app::ai::scene_cmd::{differences, Scene};
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let wt: i64 = ed.model.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
    let wall = |b: (f64, f64)| ddc_model::WallSpec {
        a: (0.0, 0.0),
        b,
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    let ws = ed.model.add_walls(&[wall((5.0, 0.0)), wall((0.0, 5.0))]).unwrap();
    let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let o = ed.model.add_opening(ws[0], &door).unwrap();
    let item = |level, b, height| NewElem::Wall {
        level,
        a: (0.0, 0.0),
        b,
        bulge: 0.0,
        base_offset: 0.0,
        height,
        wtype: None,
    };
    let open = |slot| NewElem::Opening {
        wall: ElRef { cat: "wall".into(), id: IdOrNew::New(slot) },
        along: 1.0,
        width: 0.9,
        height: 2.1,
        sill: 0.0,
        kind: "door".into(),
    };
    let slots = [(1, ws[0]), (2, ws[1]), (3, o)].into_iter().collect();
    let mut s = Scene {
        new_levels: vec![],
        replace: vec![],
        slot0: 1,
        items: vec![item(lv, (5.0, 0.0), 3.0), item(lv, (0.0, 5.0), 3.0), open(1)],
    };
    assert_eq!(differences(&ed.model, &s, &slots), vec![]);
    s.items = vec![
        item(lv, (6.0, 0.0), 3.0),
        item(lv + 1, (0.0, 5.0), 2.5),
        open(2),
        item(lv, (9.0, 9.0), 3.0),
    ];
    let got: Vec<String> = differences(&ed.model, &s, &slots).into_iter().map(|d| d.0).collect();
    for want in ["wall 0.bx", "wall 1.height", "wall 1.level", "2.wall", "wall 3"] {
        assert!(got.iter().any(|g| g.ends_with(want)), "{want} in {got:?}");
    }
    s.items.truncate(1);
    s.replace = vec![lv];
    let got = differences(&ed.model, &s, &slots);
    assert!(got.iter().any(|d| d.0 == format!("level:{lv} wall")), "{got:?}");
}

#[test]
fn overlapping_rooms_are_refused_with_the_room_they_overlap() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let args = json!({"title": "Overlap", "rooms": [
        {"name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)},
        {"name": "B", "polygon": rect(2.0, 0.0, 6.0, 4.0)},
        {"name": "C", "polygon": rect(0.0, 0.0, 4.0, 4.0)},
        {"name": "D", "polygon": rect(1.0, 1.0, 2.0, 2.0)},
        {"name": "E", "polygon": rect(6.0, 0.0, 9.0, 4.0)}
    ]});
    let (_s, reply, err) = call(&mut ed, args);
    let text = reply.to_string();
    assert!(err, "{text}");
    // B runs along A's edges, C is A again, D lies inside A; E only shares B's edge
    for path in ["args.rooms[1].polygon", "args.rooms[2].polygon", "args.rooms[3].polygon"] {
        assert!(text.contains(path), "{path} in {text}");
    }
    assert!(text.contains("overlaps rooms[0]"), "{text}");
    assert!(!text.contains("args.rooms[4]"), "{text}");
    assert_eq!(counts(&ed), before, "nothing is written");
}

#[test]
fn the_reply_lists_what_the_building_still_lacks() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut args = house();
    args["rooms"].as_array_mut().unwrap().push(json!({"level": "Ground", "name": "Store", "polygon": rect(10.0, 0.0, 12.0, 5.0)}));
    args["slabs"].as_array_mut().unwrap().truncate(1);
    let (mut s, reply, err) = call(&mut ed, args);
    assert!(!err, "{reply}");
    let lacks: Vec<&str> = reply["lacks"].as_array().unwrap_or_else(|| panic!("no lacks: {reply}")).iter().filter_map(J::as_str).collect();
    assert_eq!(lacks.len(), 3, "{lacks:?}");
    assert!(lacks[0].starts_with("rooms[4] (Store) has no door"), "{lacks:?}");
    assert!(lacks[1].starts_with("no stair joins levels \"Ground\" and \"First\""), "{lacks:?}");
    assert!(lacks[2].starts_with("level \"First\" has rooms but no floor slab"), "{lacks:?}");
    for tool in ["create_elements"] {
        assert!(lacks[1].contains(tool) && ddc_ai::catalog::find(tool).is_some(), "{tool}");
    }
    apply_and_check(&mut s, &mut ed);
    // a porch the living room's door already opens into and a shed with its own door lack nothing
    let more = json!({"title": "More", "levels": [{"name": "Ground"}], "rooms": [
        {"name": "Porch", "polygon": [[0, -2], [6, -2], [6, 0], [0, 0]]},
        {"name": "Shed", "polygon": rect(12.0, 0.0, 14.0, 5.0), "doors": [{"edge": 3}]}
    ]});
    let (_s, reply, err) = call(&mut ed, more);
    assert!(!err, "{reply}");
    assert!(reply.get("lacks").is_none(), "{reply}");
}

#[test]
fn an_unknown_family_names_a_tool_that_lists_them() {
    let mut ed = Editor::new_in_memory().unwrap();
    let args = json!({"title": "Chair", "families": [{"family": "No such chair", "at": [1, 1]}]});
    let (_s, reply, err) = call(&mut ed, args);
    let text = reply.to_string();
    assert!(err && text.contains("args.families[0].family"), "{text}");
    let tool = text.split("in the project: ").nth(1).and_then(|t| t.split_whitespace().next()).unwrap_or_default();
    assert!(ddc_ai::catalog::find(tool).is_some(), "{tool:?} is no tool: {text}");
}

/// A tower of `n` storeys in one call: a 4.2 m ground floor, then a series of typical floors at
/// 3.6 m, each with four rooms, their doors and windows and a floor slab.
fn tower(n: i64) -> J {
    let typical: Vec<J> = (0..4)
        .map(|i| {
            let x = f64::from(i) * 5.0;
            json!({"level": "Level {n}", "name": format!("Flat {}", i + 1), "use": "living",
                "polygon": rect(x, 0.0, x + 5.0, 8.0), "doors": [{"edge": 0}], "windows": [{"edge": 2}]})
        })
        .collect();
    let mut rooms = vec![json!({"level": "Ground", "name": "Lobby", "use": "corridor", "polygon": rect(0.0, 0.0, 20.0, 8.0),
        "doors": [{"edge": 0, "width": 1.8}]})];
    rooms.extend(typical);
    json!({
        "title": format!("Tower of {n}"),
        "levels": [
            {"name": "Ground", "elevation": 0, "height": 4.2},
            {"name": "Level {n}", "elevation": 4.2, "height": 3.6, "count": n - 1, "number": 1}
        ],
        "rooms": rooms,
        "slabs": [{"level": "Ground", "polygon": rect(0.0, 0.0, 20.0, 8.0)},
                  {"level": "Level {n}", "polygon": rect(0.0, 0.0, 20.0, 8.0)}]
    })
}

fn storeys_in_one_step(n: i64, budget_s: f64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    assert_eq!(before[0], 1, "a fresh project has its one empty level");
    let t = std::time::Instant::now();
    let (mut s, reply, err) = call(&mut ed, tower(n));
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    let took = t.elapsed().as_secs_f64();
    let now = counts(&ed);
    assert_eq!(now[0], n, "the empty level is taken over: {n} storeys, {n} levels");
    let lv = ed.model.level_list().unwrap();
    let mut zs: Vec<(String, f64)> = lv.iter().map(|l| (l.1.clone(), l.2)).collect();
    zs.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(zs[0], ("Ground".to_string(), 0.0));
    for (k, (name, z)) in zs.iter().enumerate().skip(1) {
        assert_eq!(name, &format!("Level {k}"));
        assert!((z - (4.2 + 3.6 * (k as f64 - 1.0))).abs() < 1e-9, "{name} at {z}");
    }
    assert_eq!(now[4] - before[4], 1 + 4 * (n - 1), "rooms: {now:?}");
    assert_eq!(now[3] - before[3], n, "slabs: {now:?}");
    let per: Vec<i64> = {
        let mut st = ed.model.sql().prepare("SELECT count(*) FROM room GROUP BY level ORDER BY level").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(per.len() as i64, n);
    assert!(per.iter().filter(|c| **c == 4).count() as i64 == n - 1, "{per:?}");
    eprintln!("TOWER n={n} levels={} walls={} openings={} rooms={} took={took:.2}s", now[0], now[1], now[2], now[4]);
    assert!(took < budget_s, "{n} storeys took {took:.2} s, budget {budget_s} s");
    ed.undo();
    assert_eq!(counts(&ed), before, "one undo takes the whole tower back");
}

#[test]
fn three_storeys_are_one_call_one_undo_step_and_reuse_the_empty_level() {
    storeys_in_one_step(3, 10.0);
}

#[test]
fn thirty_storeys_from_a_typical_floor_series_are_one_undo_step() {
    storeys_in_one_step(30, 30.0);
}

#[test]
fn a_hundred_storeys_from_a_typical_floor_series_are_one_undo_step_within_budget() {
    storeys_in_one_step(100, 90.0);
}

#[test]
fn a_level_with_elements_at_the_same_height_is_refused_a_mezzanine_and_uneven_levels_are_new() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| r.get(0)).unwrap();
    let a = json!({"title": "A", "rooms": [{"level": level, "name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, _, _) = call(&mut ed, a);
    apply_and_check(&mut s, &mut ed);
    let before = counts(&ed);
    // 2 cm off the occupied level: the same storey under another name
    let twin = json!({"title": "Twin", "levels": [{"name": "Ground", "elevation": 0.02}],
        "rooms": [{"level": "Ground", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (_s, reply, err) = call(&mut ed, twin);
    let text = reply.to_string();
    assert!(err && text.contains("args.levels[0].elevation") && text.contains(&level), "{text}");
    assert_eq!(counts(&ed), before, "nothing is written");
    let both = json!({"title": "Both", "levels": [{"name": "A", "elevation": 3}, {"name": "B", "elevation": 3.01}],
        "rooms": [{"level": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (_s, reply, err) = call(&mut ed, both);
    assert!(err && reply.to_string().contains("args.levels[1].elevation"), "{reply}");
    // a mezzanine at 1.6 m and storeys 3.0, 7.5 and 10.2 m apart are levels of their own
    let uneven = json!({"title": "Uneven", "levels": [
            {"name": "Mezzanine", "elevation": 1.6}, {"name": "First", "elevation": 3.0},
            {"name": "Hall", "elevation": 7.5}, {"name": "Top", "elevation": 10.2}],
        "rooms": [{"level": "Mezzanine", "polygon": rect(0.0, 0.0, 2.0, 4.0)}, {"level": "Hall", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, reply, err) = call(&mut ed, uneven);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed, "level"), before[0] + 4);
    let hall: f64 = ed.model.sql().query_row("SELECT r.height FROM room r JOIN level l ON l.id=r.level WHERE l.name='Hall'", [], |r| r.get(0)).unwrap();
    assert!((hall - 2.7).abs() < 1e-9, "the hall is as tall as the gap to the level above: {hall}");
}

#[test]
fn a_bad_series_is_refused_with_its_path() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    for (lv, path) in [
        (json!({"name": "Level", "elevation": 3, "height": 3, "count": 5}), "args.levels[0].name"),
        (json!({"name": "Level {n}", "elevation": 3, "count": 5}), "args.levels[0].height"),
        (json!({"name": "Level {n}", "elevation": 3, "height": 3, "count": 500}), "args.levels[0].count"),
    ] {
        let args = json!({"title": "S", "levels": [lv], "rooms": [{"level": "Level {n}", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
        let (_s, reply, err) = call(&mut ed, args);
        assert!(err && reply.to_string().contains(path), "{path}: {reply}");
    }
    let one = json!({"title": "S", "levels": [{"name": "L{n}", "elevation": 3, "height": 3, "count": 3}],
        "structure": {"columns": [{"level": "L1", "at": [0, 0], "top_level": "L{n}"}]}});
    let (_s, reply, err) = call(&mut ed, one);
    assert!(err && reply.to_string().contains("args.structure.columns[0].top_level"), "{reply}");
    assert_eq!(counts(&ed), before);
}
