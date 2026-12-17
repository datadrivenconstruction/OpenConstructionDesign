// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Furnishing and ceiling services from a chat request, through the universal `place_fixtures`
//! and `route_mep`: furniture by room use, a meeting table for a number of seats, an even grid
//! of sprinklers, lights and diffusers on a floor, and a duct from a shaft to named rooms.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::json;

/// Level 2 of an office: 16 x 8 m, offices 2.01 and 2.02, meeting room 2.03, a door into each
/// from the south, a riser shaft in the meeting room's north-east corner. Level 2 and the shaft.
fn office_floor() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let l2 = add_level(&mut ed, "Level 2", 3.5);
    let p = [(0.0, 0.0), (16.0, 0.0), (16.0, 8.0), (0.0, 8.0)];
    let outer: Vec<i64> = (0..4).map(|i| add_wall(&mut ed, l2, p[i], p[(i + 1) % 4])).collect();
    add_wall(&mut ed, l2, (6.0, 0.0), (6.0, 8.0));
    add_wall(&mut ed, l2, (12.0, 0.0), (12.0, 8.0));
    for along in [2.0, 8.0, 13.0] {
        add_door(&mut ed, outer[0], along);
    }
    for (name, number, x) in [("Office", "2.01", 3.0), ("Office", "2.02", 9.0), ("Meeting", "2.03", 14.0)] {
        let r = ddc_model::RoomSpec { level: l2, name: name.into(), number: number.into(), point: (x, 4.0), height: 2.8 };
        ed.model.add_room(&r).unwrap();
    }
    let ring = vec![(14.8, 6.8), (15.6, 6.8), (15.6, 7.6), (14.8, 7.6)];
    let shaft = ed.model.add_shaft(&ddc_model::ShaftSpec { level: ground, top_level: l2, base_offset: 0.0, top_offset: 3.0, ring }).unwrap();
    ed.reload().unwrap();
    (ed, l2, shaft)
}

/// Placed instances of `family` as (x, y, world z), from the derived placement.
fn placed(m: &Model, family: &str) -> Vec<(f64, f64, f64)> {
    let q = "SELECT c.x, c.y, q.wz FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             JOIN comp_qty q ON q.comp=c.id WHERE f.name=?1 ORDER BY c.id";
    let mut st = m.sql().prepare(q).unwrap();
    let rows = st.query_map([family], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn ok_calls(p: &ddc_ai::fake::ScriptedProvider) -> Vec<String> {
    let r = tool_results(p);
    assert!(r.iter().all(|x| !x.1), "refused: {r:?}");
    r.into_iter().map(|x| x.0).collect()
}

#[test]
fn furnish_the_offices_on_level_2() {
    let (mut ed, _, _) = office_floor();
    let call = json!({"title": "Offices", "level": "Level 2", "furnish": {"rooms": ["offices"]}});
    let (mut s, p) = run(&mut ed, vec![tool("place_fixtures", call)]);
    let replies = ok_calls(&p);
    assert!(replies[0].contains("2.01 Office") && replies[0].contains("2.02 Office"), "{}", replies[0]);
    apply_and_check(&mut s, &mut ed);
    let desks = placed(&ed.model, "Desk");
    assert_eq!(placed(&ed.model, "Chair").len(), desks.len(), "a chair per desk");
    for (lo, hi) in [(0.0, 6.0), (6.0, 12.0)] {
        assert!(desks.iter().any(|d| d.0 > lo && d.0 < hi), "office {lo}..{hi} has desks: {desks:?}");
    }
    assert!(desks.iter().all(|d| d.0 < 12.0), "the meeting room is no office: {desks:?}");
}

#[test]
fn a_meeting_table_for_8_in_room_2_03() {
    let (mut ed, l2, _) = office_floor();
    let call = json!({"title": "Meeting table", "level": l2, "furnish": {"rooms": "2.03", "set": "meeting", "seats": 8}});
    let (mut s, p) = run(&mut ed, vec![tool("place_fixtures", call)]);
    ok_calls(&p);
    apply_and_check(&mut s, &mut ed);
    let chairs = placed(&ed.model, "Chair");
    let tables = placed(&ed.model, "Table");
    assert_eq!(chairs.len(), 8, "{chairs:?}");
    assert!(!tables.is_empty());
    assert!(chairs.iter().chain(&tables).all(|c| c.0 > 12.0 && c.0 < 16.0 && c.1 > 0.0 && c.1 < 8.0), "inside 2.03");
    // too many seats for the room: refused with what the table needs, nothing drafted
    let (_, p) = run(&mut ed, vec![tool("place_fixtures", json!({"title": "Big", "level": l2, "furnish": {"rooms": "2.03", "set": "meeting", "seats": 30}}))]);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("fewer seats"), "{r:?}");
}

#[test]
fn sprinklers_lights_and_diffusers_on_this_floor() {
    let (mut ed, _, _) = office_floor();
    let fill = |family: &str, area: f64| {
        tool("place_fixtures", json!({"title": family, "level": "Level 2", "fill": {"family": family, "max_area_m2": area, "wall_clear_m": 0.6}}))
    };
    let (mut s, p) = run(&mut ed, vec![fill("Sprinkler Head", 12.0), fill("Ceiling Light", 6.0), fill("Supply Diffuser", 10.0)]);
    ok_calls(&p);
    apply_and_check(&mut s, &mut ed);
    // each room on its own: 48, 48 and 32 m² gross, a little less inside the walls
    for (family, area, least) in [("Sprinkler Head", 12.0, 9), ("Ceiling Light", 6.0, 18), ("Supply Diffuser", 10.0, 11)] {
        let v = placed(&ed.model, family);
        assert!(v.len() >= least, "{family}: {} for {area} m² each", v.len());
        assert!(v.iter().all(|c| c.2 > 3.5 + 2.0 && c.2 < 3.5 + 3.0), "{family} hangs at the ceiling: {v:?}");
        for x in [6.0, 12.0] {
            assert!(v.iter().all(|c| (c.0 - x).abs() >= 0.6 - 1e-6), "{family} keeps clear of the wall at x={x}");
        }
    }
}

#[test]
fn a_supply_duct_from_the_shaft_to_the_offices() {
    let (mut ed, _, shaft) = office_floor();
    let diffusers = json!({"title": "Diffusers", "level": "Level 2", "fill": {"family": "Supply Diffuser", "type": "300x300", "rooms": ["2.01", "2.02"], "max_area_m2": 24}});
    let route = json!({"title": "Supply air", "kind": "supply_air", "level": "Level 2", "from": {"shaft": format!("shaft:{shaft}")}, "room": "2.01, 2.02"});
    let (mut s, p) = run(&mut ed, vec![tool("place_fixtures", diffusers), tool("route_mep", route)]);
    ok_calls(&p);
    apply_and_check(&mut s, &mut ed);
    let runs: i64 = ed.model.sql().query_row("SELECT count(*) FROM mep_run", [], |r| r.get(0)).unwrap();
    assert!(runs >= 2, "a main and branches: {runs}");
    assert!(placed(&ed.model, "Supply Diffuser").iter().all(|c| c.0 < 12.0), "diffusers only in the offices");
}

#[test]
fn place_fixtures_refuses_two_ways_at_once_and_says_the_shapes() {
    let (mut ed, _, _) = office_floor();
    let both = json!({"title": "x", "items": [{"family": "Desk", "at": [1, 1]}], "fill": {"family": "Ceiling Light"}});
    let bad_set = json!({"title": "x", "level": "Level 2", "furnish": {"set": "garage"}});
    let no_room = json!({"title": "x", "level": "Level 2", "furnish": {"rooms": ["laboratory"], "set": "office"}});
    let (_, p) = run(&mut ed, vec![tool("place_fixtures", both), tool("place_fixtures", bad_set), tool("place_fixtures", no_room)]);
    let r = tool_results(&p);
    assert!(r.iter().all(|x| x.1), "{r:?}");
    assert!(r[0].0.contains("fill (an even grid"), "{}", r[0].0);
    assert!(r[1].0.contains("office, meeting, kitchen"), "{}", r[1].0);
    assert!(r[2].0.contains("2.03 Meeting"), "names the rooms there are: {}", r[2].0);
}
