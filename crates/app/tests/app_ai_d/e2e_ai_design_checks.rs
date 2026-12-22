// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design checks a person asks for in chat, on small models with known defects: every finding
//! names its element and room, the measured value, the limit and the norm's document and clause,
//! and carries the reference a pill selects.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_geom::member::Shape as Member;
use ddc_model::{BeamJoin, BeamSpec, OpeningSpec, RoomSpec, SlabSpec, StairSpec};
use e2e_ai_common::*;
use rusqlite::types::Value;
use serde_json::{json, Value as J};

fn results(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(J, bool)> {
    let (_s, p) = run(ed, calls.into_iter().map(|(n, a)| tool(n, a)).collect());
    tool_results(&p).into_iter().map(|(t, e)| (parsed(&t), e)).collect()
}

/// A closed box of four walls on `level`; walls south, east, north, west.
fn boxed(ed: &mut Editor, level: i64, x0: f64, y0: f64, x1: f64, y1: f64) -> [i64; 4] {
    [
        add_wall(ed, level, (x0, y0), (x1, y0)),
        add_wall(ed, level, (x1, y0), (x1, y1)),
        add_wall(ed, level, (x1, y1), (x0, y1)),
        add_wall(ed, level, (x0, y1), (x0, y0)),
    ]
}

fn room(ed: &mut Editor, level: i64, name: &str, at: (f64, f64)) -> i64 {
    let id = ed
        .model
        .add_room(&RoomSpec { level, name: name.into(), number: "1".into(), point: at, height: 2.7 })
        .unwrap();
    ed.reload().unwrap();
    id
}

fn opening(ed: &mut Editor, wall: i64, kind: &str, along: f64, width: f64) -> i64 {
    let (sill, height) = if kind == "window" { (0.9, 1.2) } else { (0.0, 2.1) };
    let id = ed.model.add_opening(wall, &OpeningSpec { along, width, sill, height, kind: kind.into() }).unwrap();
    ed.reload().unwrap();
    id
}

fn prop(ed: &mut Editor, room: i64, key: &str, v: Value) {
    ed.model.set_prop("room", room, key, Some((v, ""))).unwrap();
    ed.reload().unwrap();
}

fn findings<'a>(r: &'a J, rule: &str) -> Vec<&'a J> {
    r["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == rule).collect()
}

fn refs_of(f: &J) -> Vec<String> {
    f["refs"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

/// Located: the first place is the first ref, with a plan point; the line names the element,
/// the finding cites document and clause, unclipped.
fn assert_located(f: &J) {
    let place = &f["where"][0];
    assert_eq!(place["ref"], f["refs"][0], "{f}");
    assert!(place["at"].as_array().is_some_and(|a| a.len() >= 2), "no point: {f}");
    let text = f["text"].as_str().unwrap();
    assert!(text.contains(f["refs"][0].as_str().unwrap()) && !text.contains("chars cut"), "{text:?}");
    for k in ["document", "clause"] {
        let v = f[k].as_str().unwrap();
        assert!(!v.trim().is_empty() && !v.contains("chars cut"), "{k}: {f}");
    }
}

#[test]
fn escape_distance_counts_from_the_far_corner_of_a_room() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    // 36 m office with its only exit in the west wall; a 10 m office beside it
    let long = boxed(&mut ed, l, 0.0, 0.0, 36.0, 6.0);
    opening(&mut ed, long[3], "door", 2.5, 0.9);
    let far = room(&mut ed, l, "Office", (18.0, 3.0));
    let short = boxed(&mut ed, l, 50.0, 0.0, 60.0, 6.0);
    opening(&mut ed, short[3], "door", 2.5, 0.9);
    let near = room(&mut ed, l, "Office", (55.0, 3.0));
    let before = live_hash(&ed.model);
    let r = results(&mut ed, vec![("norms_check", json!({"pack": "generic", "discipline": "fire"}))]);
    assert!(!r[0].1, "{:?}", r[0]);
    let f = findings(&r[0].0, "generic.egress.distance");
    // the centre is 18 m from the door: only the far corner (about 36 m) breaks the 30 m
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(refs_of(f[0]), [format!("room:{far}")]);
    let m = f[0]["measured"].as_f64().unwrap();
    assert!(m > 35.0 && m < 37.0, "{m}");
    assert_eq!((f[0]["required"].as_f64(), f[0]["unit"].as_str()), (Some(30.0), Some("m")));
    assert_eq!((f[0]["document"].as_str(), f[0]["clause"].as_str()), (Some("International baseline defaults"), Some("egress.travel_max")));
    assert_eq!(f[0]["where"][0]["name"], "Office");
    assert!(f[0]["text"].as_str().unwrap().contains("allows at most 30 m"), "{}", f[0]["text"]);
    assert_located(f[0]);
    assert!(!r[0].0.to_string().contains(&format!("\"room:{near}\"")), "the short office is within reach");
    assert_eq!(live_hash(&ed.model), before, "read only");
}

#[test]
fn wheelchair_doors_follow_the_clear_width_of_the_country() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let w = boxed(&mut ed, l, 0.0, 0.0, 10.0, 6.0);
    let narrow = opening(&mut ed, w[0], "door", 1.0, 0.7);
    let mid = opening(&mut ed, w[0], "door", 4.0, 0.85);
    let wide = opening(&mut ed, w[0], "door", 7.0, 0.95);
    room(&mut ed, l, "Office", (5.0, 3.0));
    let r = results(
        &mut ed,
        vec![
            ("norms_check", json!({"pack": "de", "discipline": "access"})),
            ("norms_check", json!({"pack": "us", "discipline": "access"})),
        ],
    );
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    let de = findings(&r[0].0, "generic.access.door_width");
    let got: Vec<String> = de.iter().map(|f| f["refs"][0].as_str().unwrap().to_string()).collect();
    assert_eq!(got, [format!("opening:{narrow}"), format!("opening:{mid}")], "0.9 m in de");
    for f in &de {
        assert_eq!(f["required"].as_f64(), Some(0.9), "{f}");
        assert!(f["document"].as_str().unwrap().contains("Landesbauordnung"), "the German source: {f}");
        assert_eq!(f["where"][0]["kind"], "door");
        assert_eq!(f["fix"], json!({"tool": "update_elements", "set": {"width": 0.9}}));
        assert_located(f);
    }
    let us = findings(&r[1].0, "generic.access.door_width");
    assert_eq!(us.len(), 1, "0.813 m in the us: only the 0.7 m door: {us:?}");
    assert_eq!(refs_of(us[0]), [format!("opening:{narrow}")]);
    assert!(us[0]["document"].as_str().unwrap().contains("ADA"), "{}", us[0]);
    assert!(!r[1].0.to_string().contains(&format!("opening:{wide}")));
}

#[test]
fn rooms_without_windows_are_found_per_level() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    let l2 = add_level(&mut ed, "L2", 3.0);
    let mut dark = vec![];
    for l in [l1, l2] {
        let lit = boxed(&mut ed, l, 0.0, 0.0, 4.0, 3.5);
        opening(&mut ed, lit[0], "window", 1.0, 1.6);
        opening(&mut ed, lit[3], "door", 1.0, 0.9);
        room(&mut ed, l, "Bedroom", (2.0, 1.75));
        let unlit = boxed(&mut ed, l, 6.0, 0.0, 10.0, 3.5);
        opening(&mut ed, unlit[3], "door", 1.0, 0.9);
        dark.push(room(&mut ed, l, "Bedroom", (8.0, 1.75)));
    }
    let r = results(
        &mut ed,
        vec![
            ("norms_check", json!({"pack": "generic", "discipline": "arch"})),
            ("norms_check", json!({"pack": "generic", "discipline": "arch", "scope": {"level": l2}})),
        ],
    );
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    let all = findings(&r[0].0, "generic.room.daylight");
    let got: Vec<String> = all.iter().map(|f| f["refs"][0].as_str().unwrap().to_string()).collect();
    assert_eq!(got, dark.iter().map(|d| format!("room:{d}")).collect::<Vec<_>>(), "only the rooms with no window");
    for f in &all {
        assert_eq!((f["measured"].as_f64(), f["required"].as_f64(), f["unit"].as_str()), (Some(0.0), Some(0.125), Some("ratio")));
        assert_eq!(f["where"][0]["name"], "Bedroom");
        assert_located(f);
    }
    let one = findings(&r[1].0, "generic.room.daylight");
    assert_eq!(one.len(), 1, "{one:?}");
    assert_eq!(refs_of(one[0]), [format!("room:{}", dark[1])]);
    assert_eq!(one[0]["where"][0]["level"], "L2");
}

#[test]
fn stair_riser_and_tread_cite_the_country_clause() {
    let mut ed = Editor::new_in_memory().unwrap();
    let top = add_level(&mut ed, "L2", 3.0);
    let mut steep = StairSpec::straight(ed.level, top, (1.0, 1.0), 0.0);
    steep.max_riser = 0.22;
    steep.tread = Some(0.22);
    let steep = ed.model.add_stair(&steep).unwrap();
    let mut easy = StairSpec::straight(ed.level, top, (1.0, 8.0), 0.0);
    easy.max_riser = 0.16;
    easy.tread = Some(0.3);
    let easy = ed.model.add_stair(&easy).unwrap();
    ed.reload().unwrap();
    let r = results(&mut ed, vec![("norms_check", json!({"pack": "uk", "typology": "office"}))]);
    assert!(!r[0].1, "{:?}", r[0]);
    let riser = findings(&r[0].0, "uk.off.riser");
    assert_eq!(riser.len(), 1, "{riser:?}");
    assert_eq!(refs_of(riser[0]), [format!("stair:{steep}")]);
    let m = riser[0]["measured"].as_f64().unwrap();
    assert!(m > 0.2 && m <= 0.22, "{m}");
    assert_eq!((riser[0]["required"].as_f64(), riser[0]["hard"].as_bool()), (Some(0.17), Some(true)));
    assert!(riser[0]["clause"].as_str().unwrap().contains("170 mm"), "{}", riser[0]);
    assert!(riser[0]["text"].as_str().unwrap().contains("allows at most 0.17 m"), "{}", riser[0]);
    let tread = findings(&r[0].0, "uk.off.tread");
    assert_eq!(tread.len(), 1, "{tread:?}");
    assert_eq!(refs_of(tread[0]), [format!("stair:{steep}")]);
    assert!((tread[0]["measured"].as_f64().unwrap() - 0.22).abs() < 1e-6, "{}", tread[0]);
    assert_eq!(tread[0]["required"].as_f64(), Some(0.25));
    for f in riser.iter().chain(&tread) {
        assert_located(f);
        assert!(f["where"][0]["level"].is_string(), "{f}");
    }
    let uk_rules = r[0].0["findings"].as_array().unwrap().iter().filter(|f| f["rule"].as_str().unwrap().starts_with("uk.off."));
    assert!(uk_rules.clone().all(|f| f["refs"][0] != format!("stair:{easy}")), "the easy stair passes: {:?}", uk_rules.collect::<Vec<_>>());
}

#[test]
fn stair_headroom_under_an_uncut_floor_is_found() {
    let mut ed = Editor::new_in_memory().unwrap();
    let top = add_level(&mut ed, "L2", 3.0);
    let stair = ed.model.add_stair(&StairSpec::straight(ed.level, top, (1.0, 1.0), 0.0)).unwrap();
    let st = ed.model.add_slab_type("S200", &concrete(0.2)).unwrap();
    let ring = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    ed.model.add_slab(&SlabSpec { level: top, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    ed.reload().unwrap();
    let r = results(&mut ed, vec![("norms_check", json!({"pack": "generic"}))]);
    assert!(!r[0].1, "{:?}", r[0]);
    let f = findings(&r[0].0, "generic.stair.headroom");
    assert_eq!(f.len(), 1, "{:?}", r[0].0);
    assert_eq!(refs_of(f[0]), [format!("stair:{stair}")]);
    let h = f[0]["measured"].as_f64().unwrap();
    assert!(h > 0.0 && h < 2.0, "{h}");
    assert_eq!(f[0]["required"].as_f64(), Some(2.0));
    assert!(f[0]["text"].as_str().unwrap().contains("needs at least 2 m"), "{}", f[0]["text"]);
    assert_located(f[0]);
}

#[test]
fn duct_and_beam_clashes_are_found_on_the_asked_level_only() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    add_level(&mut ed, "L2", 3.0);
    let l3 = add_level(&mut ed, "L3", 6.0);
    let ipe = Member::I { h: 0.3, b: 0.15, tw: 0.0071, tf: 0.0107 };
    let t = ed.model.add_member_type("IPE 300", &ipe, "S355").unwrap();
    let beam = |level: i64| BeamSpec {
        top_level: None,
        level,
        member_type: t,
        a: (0.0, 0.0, 2.8),
        b: (10.0, 0.0, 2.8),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    ed.model.add_beam(&beam(l1)).unwrap();
    let b3 = ed.model.add_beam(&beam(l3)).unwrap();
    let sys = ed.model.add_mep_system("Supply", ddc_model::SystemKind::SupplyAir).unwrap();
    let mut run = |level: i64, pts: Vec<(f64, f64, f64)>| {
        let duct = ddc_geom::mep::Section::new(ddc_geom::mep::Domain::Duct, ddc_geom::mep::Shape::Round { d: 0.3 });
        ed.model.add_mep_run(&ddc_model::RunSpec::new(sys, level, duct, pts)).unwrap()
    };
    run(l1, vec![(5.0, -3.0, 2.8), (5.0, 3.0, 2.8)]);
    let d3 = run(l3, vec![(5.0, -3.0, 8.8), (5.0, 3.0, 8.8)]);
    run(l3, vec![(0.0, 4.0, 8.8), (10.0, 4.0, 8.8)]);
    ed.reload().unwrap();
    let r = results(
        &mut ed,
        vec![("clash", json!({"a": {"cats": ["ducts"], "level": l3}, "b": {"cats": ["beams"], "level": l3}, "tolerance": 0}))],
    );
    assert!(!r[0].1, "{:?}", r[0]);
    let hits = r[0].0["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "one crossing on L3: {hits:?}");
    let mut pair = [hits[0]["a"].as_str().unwrap(), hits[0]["b"].as_str().unwrap()];
    pair.sort();
    // the run is named by its kind; the pill maps it to the run (ui::md tests)
    assert_eq!(pair, [format!("beam:{b3}").as_str(), format!("duct:{d3}").as_str()]);
    let at = hits[0]["at"].as_array().unwrap();
    let xyz: Vec<f64> = at.iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((xyz[0] - 5.0).abs() < 0.3 && xyz[1].abs() < 0.3 && xyz[2] > 8.0 && xyz[2] < 9.5, "{xyz:?}");
    assert!(hits[0]["depth"].as_f64().unwrap() > 0.0);
}

#[test]
fn rooms_over_their_occupancy_are_found_with_exits_and_door_width() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    // meeting room of about 28 m2 for 60 people with one door
    let a = boxed(&mut ed, l, 0.0, 0.0, 6.0, 5.0);
    let a_door = opening(&mut ed, a[3], "door", 2.0, 0.9);
    let meeting = room(&mut ed, l, "Meeting", (3.0, 2.5));
    prop(&mut ed, meeting, "RoomKind", Value::Text("meeting".into()));
    prop(&mut ed, meeting, "Occupants", Value::Integer(60));
    // hall of about 110 m2 for 200 people, two 0.5 m doors
    let b = boxed(&mut ed, l, 10.0, 0.0, 22.0, 10.0);
    opening(&mut ed, b[3], "door", 2.0, 0.5);
    opening(&mut ed, b[1], "door", 2.0, 0.5);
    let hall = room(&mut ed, l, "Conference", (16.0, 5.0));
    prop(&mut ed, hall, "RoomKind", Value::Text("meeting".into()));
    prop(&mut ed, hall, "Occupants", Value::Text("200".into()));
    // an office as planned: nothing to say
    let c = boxed(&mut ed, l, 30.0, 0.0, 35.0, 4.0);
    opening(&mut ed, c[3], "door", 1.0, 0.9);
    let office = room(&mut ed, l, "Office", (32.5, 2.0));
    let before = live_hash(&ed.model);
    let r = results(&mut ed, vec![("norms_check", json!({"pack": "us", "discipline": "fire"}))]);
    assert!(!r[0].1, "{:?}", r[0]);
    let f = findings(&r[0].0, "generic.egress.occupancy");
    let of = |room: i64, what: &str| -> Vec<&J> {
        f.iter().copied().filter(|x| x["refs"][0] == format!("room:{room}") && x["what"] == what).collect()
    };
    let over = of(meeting, "occupants_over");
    assert_eq!(over.len(), 1, "{f:?}");
    let held = over[0]["required"].as_f64().unwrap();
    assert_eq!(over[0]["measured"].as_f64(), Some(60.0));
    assert!(held > 15.0 && held < 22.0, "about 28 m2 / 1.39 m2 a person: {held}");
    assert!(over[0]["document"].as_str().unwrap().contains("International Building Code"), "{}", over[0]);
    assert!(over[0]["clause"].as_str().unwrap().contains("1004.5"), "{}", over[0]);
    assert!(over[0]["text"].as_str().unwrap().contains("60 occupants stated"), "{}", over[0]["text"]);
    let exits = of(meeting, "exits_min");
    assert_eq!(exits.len(), 1, "60 people need a second door over the one-exit 50: {f:?}");
    assert_eq!((exits[0]["measured"].as_f64(), exits[0]["required"].as_f64()), (Some(1.0), Some(2.0)));
    assert_eq!(refs_of(exits[0]), [format!("room:{meeting}"), format!("opening:{a_door}")]);
    assert!(exits[0]["clause"].as_str().unwrap().contains("1006"), "{}", exits[0]);
    assert_eq!(of(hall, "occupants_over").len(), 1, "{f:?}");
    assert!(of(hall, "exits_min").is_empty(), "two doors: {f:?}");
    let width = of(hall, "exit_width");
    assert_eq!(width.len(), 1, "200 x 5.1 mm is more than 1.0 m of doors: {f:?}");
    assert_eq!(width[0]["measured"].as_f64(), Some(1.0));
    assert!(width[0]["required"].as_f64().unwrap() > 1.0);
    assert!(f.iter().all(|x| x["refs"][0] != format!("room:{office}")), "{f:?}");
    for x in &f {
        assert_located(x);
    }
    assert_eq!(live_hash(&ed.model), before, "read only");
}

#[test]
fn an_unknown_typology_or_pack_is_an_error_not_a_clean_check() {
    let mut ed = Editor::new_in_memory().unwrap();
    let r = results(
        &mut ed,
        vec![
            ("norms_check", json!({"pack": "generic", "typology": "spaceport"})),
            ("norms_check", json!({"pack": "xx"})),
        ],
    );
    assert!(r[0].1 && r[1].1, "{r:?}");
}
