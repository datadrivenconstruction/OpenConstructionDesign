// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Door hands asked and read back in words that do not depend on how the walls were drawn, the
//! model compared with a room schedule, and arcs in outlines.
use super::*;
use serde_json::{json, Value as J};

fn call(r: &mut PureRun, tool: &str, args: J) -> String {
    let o = r.call(tool, &args);
    assert!(!o.is_error, "{tool}: {}", o.text);
    o.text.clone()
}

/// Two rooms, 101 west and 102 east, with every wall drawn "backwards".
fn two_rooms(r: &mut PureRun) {
    two_rooms_named(r, "Hall", "Study");
}

fn two_rooms_named(r: &mut PureRun, west: &str, east: &str) {
    let w = |a: [f64; 2], b: [f64; 2]| json!({"a": a, "b": b});
    let walls = [
        w([8.0, 0.0], [0.0, 0.0]),
        w([0.0, 0.0], [0.0, 5.0]),
        w([0.0, 5.0], [8.0, 5.0]),
        w([8.0, 5.0], [8.0, 0.0]),
        w([4.0, 5.0], [4.0, 0.0]),
    ];
    call(r, "create_elements", json!({"title": "walls", "cat": "wall", "items": walls}));
    let rooms = [json!({"point": [2.0, 2.5], "name": west, "number": "101"}), json!({"point": [6.0, 2.5], "name": east, "number": "102"})];
    call(r, "create_elements", json!({"title": "rooms", "cat": "room", "items": rooms}));
}

fn swings(ed: &Editor) -> Vec<(bool, bool)> {
    let ids = crate::ai::hand::openings(&ed.model);
    ids.iter().map(|o| ed.model.opening_swing(o.0).map(|s| (s.side, s.hinge)).unwrap()).collect()
}

fn applied(mut ed: Editor, r: PureRun) -> Editor {
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    ed
}

#[test]
fn a_door_is_hung_by_compass_and_room_whatever_way_its_wall_runs() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand");
    two_rooms(&mut r);
    // wall:n5 is the partition (drawn southward), wall:n1 the south wall (drawn westward)
    let doors = [
        json!({"wall": "wall:n5", "along": 2.0, "hinge": "south", "opens_into": "101"}),
        json!({"wall": "wall:n1", "along": 5.6, "hinge": "west", "opens_into": "Hall"}),
        json!({"wall": "wall:n1", "along": 1.5, "hinge": "east", "opens_into": "outside"}),
    ];
    let said = call(&mut r, "create_elements", json!({"title": "doors", "cat": "door", "items": doors}));
    for line in ["opens west into 101 Hall, hinge south", "opens north into 101 Hall, hinge west", "opens south outside, hinge east"] {
        assert!(said.contains(line), "{line}: {said}");
    }
    assert_eq!(swings(&applied(ed, r)), [(true, true), (true, true), (false, false)]);
}

#[test]
fn words_that_do_not_fit_add_no_door_and_say_what_would() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand_bad");
    two_rooms(&mut r);
    for (field, word, hint) in [("opens_into", "102", "101 Hall"), ("hinge", "north", "give west or east")] {
        let mut door = json!({"wall": "wall:n1", "along": 5.6});
        door[field] = json!(word);
        let o = r.call("create_elements", &json!({"title": "d", "cat": "door", "items": [door]}));
        assert!(o.is_error && o.text.contains(hint), "{}", o.text);
    }
    assert!(swings(&applied(ed, r)).is_empty());
}

#[test]
fn flip_openings_takes_the_wanted_state_per_door_and_still_toggles() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand_each");
    two_rooms(&mut r);
    let doors = [json!({"wall": "wall:n5", "along": 2.0}), json!({"wall": "wall:n1", "along": 5.6})];
    call(&mut r, "create_elements", json!({"title": "doors", "cat": "door", "items": doors}));
    let each = [
        json!({"ref": "door:n8", "opens_into": "101"}),
        json!({"ref": "door:n9", "opens_into": "101", "hinge": "west"}),
    ];
    let said = call(&mut r, "flip_openings", json!({"title": "as drawn", "each": each}));
    assert!(said.contains("opens west into 101 Hall") && said.contains("opens north into 101 Hall, hinge west"), "{said}");
    let said = call(&mut r, "flip_openings", json!({"title": "toggle", "target": {"refs": ["door:n9"]}, "flip": "hand"}));
    assert!(said.contains("hinge east"), "{said}");
    assert_eq!(swings(&applied(ed, r)), [(true, false), (true, false)]);
}

#[test]
fn a_room_and_a_scene_take_door_hands_too() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand_room");
    let door = json!({"wall_side": "south", "hinge": "east", "opens_into": "outside"});
    let said = call(&mut r, "create_room", json!({"title": "room", "level": "Level 1", "rect": [0, 0, 4, 3], "doors": [door]}));
    assert!(said.contains("opens south outside, hinge east"), "{said}");
    let room = json!({"name": "Store", "polygon": [[10, 0], [14, 0], [14, 3], [10, 3]], "doors": [{"edge": 0, "hinge": "west", "opens_into": "Store"}]});
    let said = call(&mut r, "author_scene", json!({"title": "scene", "rooms": [room]}));
    assert!(said.contains("into ") && said.contains("Store, hinge west"), "{said}");
}

#[test]
fn check_layout_compares_the_rooms_with_the_schedule_and_lists_the_hands() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "as_drawn");
    two_rooms(&mut r);
    call(&mut r, "create_elements", json!({"title": "d", "cat": "door", "items": [{"wall": "wall:n5", "along": 2.0}]}));
    let expect = [json!({"room": "101", "area": 30.0}), json!({"room": "103", "area": 5.0})];
    let said = call(&mut r, "check_layout", json!({"inventory": true, "expect": expect}));
    let v: J = serde_json::from_str(&said).unwrap();
    let lines = v["differences"].to_string();
    for part in ["101:", "expected 30.00", "no room 103", "not in the schedule: 102 Study"] {
        assert!(lines.contains(part), "{part}: {said}");
    }
    assert!(v["doors"].to_string().contains("opens east into 102 Study"), "{said}");
    assert!(said.contains("\"doors\":1") && said.contains("\"furniture_and_fixtures\":0"), "{said}");
}

#[test]
fn an_arc_in_a_floor_outline_curves_that_edge() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "arc_floor");
    let outer = json!([[0, 0], [4, 0], {"arc": [6, 2]}, [4, 4], [0, 4]]);
    call(&mut r, "create_elements", json!({"title": "terrace", "cat": "floor", "items": [{"outer": outer}]}));
    let ed = applied(ed, r);
    let q = "SELECT count(*) FROM slab";
    assert_eq!(ed.model.sql().query_row(q, [], |x| x.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn a_room_name_on_both_sides_of_a_door_picks_neither() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand_twins");
    two_rooms_named(&mut r, "Bedroom", "Bedroom");
    let door = json!([{"wall": "wall:n5", "along": 2.0, "opens_into": "Bedroom"}]);
    let o = r.call("create_elements", &json!({"title": "d", "cat": "door", "items": door}));
    assert!(o.is_error && o.text.contains("both sides") && o.text.contains("101") && o.text.contains("102"), "{}", o.text);
}

#[test]
fn the_item_that_hangs_the_doors_is_named_and_goes_with_them() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hand_item");
    two_rooms(&mut r);
    let doors = [json!({"wall": "wall:n5", "along": 2.0, "opens_into": "101"})];
    let said = call(&mut r, "create_elements", json!({"title": "doors", "cat": "door", "items": doors}));
    assert!(said.contains("hands_item"), "{said}");
    let items = &mut r.core_mut().plan.items;
    let at = items.len() - 2;
    items[at].checked = false;
    r.core_mut().replan().unwrap();
    assert!(swings(&applied(ed, r)).is_empty());
}

#[test]
fn a_cut_list_of_check_layout_names_its_total() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "cut");
    two_rooms(&mut r);
    let expect: Vec<J> = (0..130).map(|i| json!({"room": format!("R{i}"), "area": 1.0})).collect();
    let said = call(&mut r, "check_layout", json!({"expect": expect}));
    assert!(said.contains("differences_total") && said.contains("132 in all"), "{said}");
}
