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
    let names = |ed: &Editor| -> Vec<String> {
        let mut st = ed.model.sql().prepare("SELECT name FROM level ORDER BY elevation, id").unwrap();
        let all: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        all
    };
    let fresh = names(&ed);
    assert_eq!(fresh.len(), 1, "a fresh project has one empty level: {fresh:?}");
    let (mut s, reply, err) = call(&mut ed, house());
    assert!(!err, "{reply}");
    assert!(reply.get("achieved").is_none(), "the step holds what was asked: {reply}");
    apply_and_check(&mut s, &mut ed);
    let now = counts(&ed);
    // levels, walls (7 per storey: the shared wall once, the 10 m facades cut where it meets
    // them), openings, slabs, rooms, roof
    // the fresh project's empty level at 0 becomes Ground: no unnamed level stands beside it
    assert_eq!(now[0], before[0] + 2, "{now:?}");
    assert_eq!(names(&ed), ["Ground", "First", "Roof"]);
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
    assert_eq!(names(&ed), fresh, "the reused level gets its name back");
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
        flips: vec![],
        hands: vec![],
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

/// A door on an edge that merged into another wall line but runs off it is named, not dropped.
#[test]
fn a_door_whose_wall_line_is_not_found_is_a_problem() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    // B's south edge leans 0.9e-6 and starts 1.5 mm above y = 0: it joins A's line y = 0
    // (angle and offset at its start within tolerance) while its middle lies off that line
    let (y0, y1) = (0.0015, 0.0015 + 4.0 * 0.9e-6);
    let b = json!([[1000.0, y0], [1004.0, y1], [1004.0, 4.0], [1000.0, 4.0]]);
    let args = json!({"title": "Lean", "rooms": [
        {"name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)},
        {"name": "B", "polygon": b, "doors": [{"edge": 0}]}
    ]});
    let (_s, reply, err) = call(&mut ed, args);
    let text = reply.to_string();
    assert!(err && text.contains("rooms[1].doors[0].edge"), "{text}");
    assert_eq!(counts(&ed), before);
}

/// A merged level's rooms count in the overlap check, not only the rooms of the call.
#[test]
fn a_room_over_a_room_already_on_a_merged_level_is_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| r.get(0)).unwrap();
    let first = json!({"title": "A", "levels": [{"name": level}],
        "rooms": [{"name": "A", "polygon": rect(0.0, 0.0, 4.0, 4.0)}]});
    let (mut s, reply, err) = call(&mut ed, first);
    assert!(!err, "{reply}");
    apply_and_check(&mut s, &mut ed);
    let a: i64 = ed.model.sql().query_row("SELECT id FROM room", [], |r| r.get(0)).unwrap();
    let before = counts(&ed);
    let over = json!({"title": "B", "levels": [{"name": level, "mode": "merge"}],
        "rooms": [{"name": "B", "polygon": rect(-1.0, -1.0, 5.0, 5.0)}]});
    let (_s, reply, err) = call(&mut ed, over);
    let text = reply.to_string();
    assert!(err && text.contains("args.rooms[0].polygon") && text.contains(&format!("room:{a}")), "{text}");
    assert_eq!(counts(&ed), before);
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

#[test]
fn a_stair_in_the_scene_joins_the_storeys_and_opens_the_floor_above() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = (count(&ed, "stair"), count(&ed, "shaft"), counts(&ed));
    let mut args = house();
    args["levels"][0]["stair"] = json!([1.5, 0.4, 1.5, 4.0]);
    let (mut s, reply, err) = call(&mut ed, args);
    assert!(!err, "{reply}");
    assert!(reply.get("achieved").is_none(), "the step holds what was asked: {reply}");
    let lacks: Vec<&str> = reply["lacks"].as_array().map(|a| a.iter().filter_map(J::as_str).collect()).unwrap_or_default();
    assert!(!lacks.iter().any(|l| l.starts_with("no stair")), "the scene's stair joins the storeys: {lacks:?}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed, "stair"), before.0 + 1);
    assert!(count(&ed, "shaft") > before.1, "the floor above gets the stair's well");
    let q = "SELECT a.name, b.name FROM stair s JOIN level a ON a.id=s.level JOIN level b ON b.id=s.top_level";
    let got: (String, String) = ed.model.sql().query_row(q, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(got, ("Ground".to_string(), "First".to_string()));
    let angle: f64 = ed.model.sql().query_row("SELECT angle FROM stair", [], |r| r.get(0)).unwrap();
    assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "it climbs toward the second point: {angle}");
    ed.undo();
    assert_eq!((count(&ed, "stair"), count(&ed, "shaft"), counts(&ed)), before, "one undo takes the stair and its well back too");
    // the top level has nothing above it to climb to: refused with its path, nothing written
    let mut args = house();
    args["levels"][2]["stair"] = json!([1.5, 0.4, 1.5, 4.0]);
    let (_s, reply, err) = call(&mut ed, args);
    assert!(err && reply.to_string().contains("levels[2].stair"), "{reply}");
    assert_eq!(counts(&ed), before.2, "nothing is written");
}

/// Every column of every row of `table`, as text.
fn rows(ed: &Editor, table: &str) -> Vec<String> {
    let mut st = ed.model.sql().prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
    let n = st.column_count();
    st.query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_roof_or_mode_word_a_model_writes_builds_what_the_listed_word_builds() {
    let built = |kind: &str, mode: &str| {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut h = house();
        h["roofs"][0]["kind"] = json!(kind);
        h["levels"][0]["mode"] = json!(mode);
        let (mut s, reply, err) = call(&mut ed, h);
        assert!(!err, "{kind}, {mode}: {reply}");
        apply_and_check(&mut s, &mut ed);
        ([rows(&ed, "roof"), rows(&ed, "roof_vertex")].concat(), counts(&ed))
    };
    let want = built("gable", "merge");
    assert_eq!(built("Gabled", "Merge"), want);
    assert_eq!(built("pitched roof", "merge"), want);
    assert_ne!(built("hipped", "merge").0, want.0, "hipped is a hip roof, not a gable");
    assert_eq!(built("hipped", "merge"), built("hip", "merge"));
}

fn program(extra: J) -> J {
    let mut p = json!({
        "level": "Ground",
        "rooms": [
            {"name": "Living", "area": 24}, {"name": "Kitchen", "area": 12}, {"name": "Bedroom", "area": 14},
            {"name": "Bath", "area": 6}, {"name": "Hall", "area": 8}
        ],
        "adjacent": [["Hall", "Living"], ["Hall", "Bath"], ["Hall", "Bedroom"], ["Living", "Kitchen"]],
        "entry": "Hall"
    });
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    json!({"title": "Flat", "levels": [{"name": "Ground", "elevation": 0, "height": 3}], "program": p})
}

#[test]
fn a_room_program_becomes_closed_rooms_with_their_doors_in_one_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let (mut s, reply, err) = call(&mut ed, program(json!({})));
    assert!(!err, "{reply}");
    assert!(reply.get("warnings").is_none(), "{reply}");
    apply_and_check(&mut s, &mut ed);
    let now = counts(&ed);
    assert_eq!(now[4] - before[4], 5, "{now:?}");
    assert_eq!(now[2] - before[2], 5, "four neighbour doors and the entrance: {now:?}");
    let mut st = ed.model.sql().prepare("SELECT id, name FROM room ORDER BY id").unwrap();
    let rooms: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    drop(st);
    let target = |n: &str| match n {
        "Living" => 24.0,
        "Kitchen" => 12.0,
        "Bedroom" => 14.0,
        "Bath" => 6.0,
        _ => 8.0,
    };
    for (id, name) in &rooms {
        let a = ed.model.room_quantities(*id).unwrap().unwrap_or_else(|| panic!("{name} is not closed")).area;
        // net of the default wall type: the axis layout itself is held to 10 % in ddc-model
        assert!(a > 0.7 * target(name) && a <= target(name) + 1e-6, "{name}: {a}");
    }
    ed.undo();
    assert_eq!(counts(&ed), before, "one undo takes the whole layout back");
}

#[test]
fn a_room_program_with_an_outline_far_from_its_areas_says_so() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, reply, err) = call(&mut ed, program(json!({"width": 10, "depth": 8})));
    assert!(!err, "{reply}");
    let w = reply["warnings"].to_string();
    assert!(w.contains("+25%"), "{reply}");
}

#[test]
fn a_room_program_that_cannot_hold_its_neighbours_is_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let all: Vec<J> = ["A", "B", "C", "D", "E", "F"]
        .iter()
        .flat_map(|a| ["A", "B", "C", "D", "E", "F"].iter().filter(move |b| a < *b).map(move |b| json!([a, b])))
        .collect();
    let rooms: Vec<J> = ["A", "B", "C", "D", "E", "F"].iter().map(|n| json!({"name": n, "area": 12})).collect();
    let (_s, reply, err) = call(&mut ed, program(json!({"rooms": rooms, "adjacent": all, "entry": null})));
    assert!(err, "{reply}");
    assert!(reply.to_string().contains("program"), "{reply}");
    assert_eq!(counts(&ed), before);
}

/// "3-storey family house 160 m², 4 bedrooms, open kitchen" as the AI writes it.
fn family_house(variant: u32) -> J {
    json!({"title": "Family house", "program": {"variant": variant, "storeys": [
        {"rooms": [{"name": "Living-kitchen", "area": 32}, {"name": "WC", "area": 3}, {"name": "Study", "area": 10}],
         "adjacent": [["Living-kitchen", "Study"]]},
        {"rooms": [{"name": "Bedroom 1", "area": 16}, {"name": "Bath 1", "area": 6}, {"name": "Bedroom 2", "area": 13}],
         "adjacent": [["Bedroom 1", "Bath 1"]]},
        {"rooms": [{"name": "Bedroom 3", "area": 13}, {"name": "Bedroom 4", "area": 12}, {"name": "Bath 2", "area": 5}]}
    ]}})
}

#[test]
fn a_house_program_builds_every_storey_with_stairs_slabs_and_roof_in_one_step() {
    for variant in [0, 1, 2] {
        let mut ed = Editor::new_in_memory().unwrap();
        let before = counts(&ed);
        let (mut s, reply, err) = call(&mut ed, family_house(variant));
        assert!(!err, "{reply}");
        let lacks = reply["lacks"].to_string();
        for bad in ["no door", "no stair", "no floor slab"] {
            assert!(!lacks.contains(bad), "v{variant}: {bad}: {reply}");
        }
        apply_and_check(&mut s, &mut ed);
        let now = counts(&ed);
        let made = |t: &str| now[TABLES.iter().position(|x| *x == t).unwrap()] - before[TABLES.iter().position(|x| *x == t).unwrap()];
        assert!(made("room") >= 12, "three halls, nine rooms and any open space: {now:?}");
        assert_eq!(made("slab"), 3, "{now:?}");
        assert_eq!(made("roof"), 1, "{now:?}");
        assert_eq!(made("level") + 1, 3, "the ground storey reuses the level at 0: {now:?}");
        assert_eq!(count(&ed, "stair"), 2, "v{variant}: a stair up from each storey but the top");
        assert!(made("opening") >= 12 + 9, "v{variant}: doors and windows: {now:?}");
        let mut st = ed.model.sql().prepare("SELECT id, name FROM room").unwrap();
        let rooms: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        drop(st);
        for (id, name) in &rooms {
            assert!(ed.model.room_quantities(*id).unwrap().is_some(), "v{variant}: {name} is not closed");
        }
        ed.undo();
        assert_eq!(counts(&ed), before, "one undo takes the whole house back");
    }
}

#[test]
fn a_house_program_that_cannot_work_is_refused_with_the_reason() {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let mut a = family_house(0);
    a["program"]["roof"] = json!("dome");
    let (_s, reply, err) = call(&mut ed, a);
    assert!(err && reply.to_string().contains("gable, hip or flat"), "{reply}");
    assert_eq!(counts(&ed), before);
}

#[test]
fn a_house_series_compares_its_variants_and_builds_the_one_asked() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut a = family_house(0);
    a["program"]["variant"] = J::Null;
    a["program"]["variants"] = json!(3);
    let (_s, reply, err) = call(&mut ed, a.clone());
    assert!(!err, "{reply}");
    let lines: Vec<&str> = reply["variants"].as_array().unwrap().iter().filter_map(J::as_str).collect();
    assert_eq!(lines.len(), 3, "{reply}");
    assert_eq!(lines.iter().filter(|l| l.ends_with("(built)")).count(), 1, "{lines:?}");
    let mut ed = Editor::new_in_memory().unwrap();
    a["program"]["variant"] = json!(2);
    let (_s, reply, _) = call(&mut ed, a.clone());
    assert!(reply["variants"][2].as_str().unwrap().ends_with("(built)"), "{reply}");
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    a["program"]["variant"] = json!(4);
    let (_s, reply, err) = call(&mut ed, a);
    assert!(err && reply.to_string().contains("the series has 0 to 2"), "{reply}");
    assert_eq!(counts(&ed), before);
}

#[test]
fn a_house_plan_card_names_its_check_findings_before_apply() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut a = family_house(0);
    a["program"]["storeys"][1]["rooms"][0] = json!({"name": "Bedroom 1", "area": 150, "use": "bedroom"});
    let (s, reply, err) = call(&mut ed, a);
    assert!(!err, "{reply}");
    let why = s.plan().unwrap().items[0].why.clone();
    assert!(why.starts_with("checks: "), "{why}");
    let lacks: Vec<&str> = reply["lacks"].as_array().unwrap().iter().filter_map(J::as_str).collect();
    assert!(lacks.iter().any(|l| l.contains("room.area_max") && l.contains("Bedroom 1")), "{lacks:#?}");
    // the card's reason is clipped, so it shows the findings from the first one on
    assert!(why.starts_with(&format!("checks: {}", &lacks[0][..lacks[0].len().min(40)])), "{why}");
}
