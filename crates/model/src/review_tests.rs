// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{CalcRun, LayerSpec, RoomSpec, WallSpec};
use serde_json::json;

fn run(hash: &str) -> CalcRun {
    CalcRun {
        id: 0,
        created: 0,
        input_hash: hash.into(),
        fem_version: "fem 0.1".into(),
        status: "ok".into(),
        stats: json!({}),
        pinned: false,
        src: "manual".into(),
        note: String::new(),
    }
}

fn names() -> crate::room_loads::LoadParamNames {
    crate::room_loads::LoadParamNames {
        heating: "Heating load".into(),
        cooling: "Cooling load".into(),
        heating_per_area: "Heating load per area".into(),
        outdoor_air: "Outdoor air".into(),
        review: "Engineer check".into(),
        group: "HVAC".into(),
    }
}

fn house() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    for (k, v) in [
        ("outdoor.heating_temp", -10.0),
        ("indoor.heating_temp", 20.0),
        ("outdoor.cooling_temp", 32.0),
        ("indoor.cooling_temp", 24.0),
    ] {
        m.set_hvac_value(k, Some(v)).unwrap();
    }
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    for k in 0..4 {
        let s = WallSpec { a: c[k], b: c[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&s).unwrap();
    }
    m.add_room(&RoomSpec { level: lv, name: "R".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 }).unwrap();
    m
}

#[test]
fn a_new_run_is_unchecked_and_a_mark_binds_to_that_result() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.add_calc_run(&run("h1"), &[]).unwrap();
    let scope = scope_run(id);
    assert_eq!(m.review_items().unwrap()[0].state, ReviewState::Unchecked);
    m.review_mark(&scope, "A. Engineer", "2026-12-20", "h1").unwrap();
    let st = m.review_state(&scope, "h1").unwrap();
    assert_eq!(st, ReviewState::Checked { by: "A. Engineer".into(), date: "2026-12-20".into() });
    assert_eq!(m.review_items().unwrap()[0].state, st);
    // the same scope against a different result is never "checked"
    assert_eq!(m.review_state(&scope, "h2").unwrap().code(), "changed_since_check");
    let j = m.review_json().unwrap();
    assert_eq!(j[0]["status"], "checked");
    assert_eq!(j[0]["by"], "A. Engineer");
}

#[test]
fn the_review_of_a_run_says_why_it_is_suspect_and_that_it_is_old() {
    let m = Model::open(":memory:").unwrap();
    let mut r = run("h1");
    r.status = "suspect".into();
    r.stats = serde_json::json!({ "lost": 17280.0, "balanced": true, "modal": { "modes": [] } });
    m.add_calc_run(&r, &[]).unwrap();
    let j = m.review_json().unwrap();
    assert_eq!(j[0]["run_status"], "suspect");
    let notes = j[0]["notes"].as_array().unwrap();
    assert!(notes[0].as_str().unwrap().starts_with("Out of date"), "{notes:?}");
    assert!(notes[1].as_str().unwrap().contains("17.3 t"), "{notes:?}");
    assert_eq!(notes.len(), 2, "{notes:?}");
}

#[test]
fn a_suspect_run_names_the_slabs_its_edges_take_and_nothing_else() {
    let mut r = run("h1");
    r.status = "suspect".into();
    r.stats = serde_json::json!({ "lost": 0.0, "balanced": true, "edge_slabs": [7, 9] });
    let n = r.notes();
    assert_eq!(n.iter().map(|x| x.key).collect::<Vec<_>>(), ["calc.suspect_edges"]);
    assert!(n[0].english().contains("slabs #7, #9 go"), "{}", n[0].english());
    r.stats["edge_slabs"] = (1..=20).collect::<Vec<i64>>().into();
    assert!(r.notes()[0].english().contains("#12, (+8) go"), "{}", r.notes()[0].english());
}

#[test]
fn a_mark_needs_a_name_and_a_date() {
    let mut m = Model::open(":memory:").unwrap();
    for (by, date) in [("", "2026-12-20"), ("  ", "2026-12-20"), ("A", ""), ("A\nB", "2026-12-20")] {
        assert!(m.review_mark("calc.1", by, date, "h").is_err(), "{by:?} {date:?}");
    }
    assert!(m.review_mark("bad scope", "A", "2026-12-20", "h").is_err());
    assert_eq!(m.review_state("calc.1", "h").unwrap(), ReviewState::Unchecked);
}

#[test]
fn a_mark_cannot_be_written_or_deleted_through_the_generic_setting() {
    let mut m = Model::open(":memory:").unwrap();
    m.review_mark("heating", "A", "2026-12-20", "h").unwrap();
    for key in ["review.heating", "review_log.heating", "review.calc.9"] {
        assert!(m.set_calc_setting(key, None).is_err(), "{key}");
        assert!(m.set_calc_setting(key, Some(&json!({ "by": "B" }))).is_err(), "{key}");
    }
    assert!(m.review_state("heating", "h").unwrap().is_checked());
}

#[test]
fn removing_a_mark_needs_a_reason_and_is_logged() {
    let mut m = Model::open(":memory:").unwrap();
    assert!(m.review_clear("heating", "A", "2026-12-20", "why").is_err(), "nothing to remove");
    m.review_mark("heating", "A", "2026-12-20", "h").unwrap();
    assert!(m.review_clear("heating", "B", "2026-12-21", "  ").is_err());
    assert!(m.review_state("heating", "h").unwrap().is_checked());
    m.review_clear("heating", "B", "2026-12-21", "wrong building").unwrap();
    assert_eq!(m.review_state("heating", "h").unwrap(), ReviewState::Unchecked);
    let log = m.review_log("heating").unwrap();
    let acts: Vec<_> = log.iter().map(|e| (e.action.as_str(), e.by.as_str(), e.note.as_str())).collect();
    assert_eq!(acts, [("check", "A", ""), ("clear", "B", "wrong building")]);
}

#[test]
fn a_mark_and_its_removal_are_undo_steps() {
    let mut m = Model::open(":memory:").unwrap();
    m.review_mark("heating", "A", "2026-12-20", "h").unwrap();
    m.review_clear("heating", "B", "2026-12-21", "r").unwrap();
    assert_eq!(m.review_log("heating").unwrap().len(), 2);
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.review_log("heating").unwrap().len(), 1);
    assert!(m.review_state("heating", "h").unwrap().is_checked());
}

#[test]
fn heating_loads_start_unchecked_and_a_new_result_voids_the_mark() {
    let mut m = house();
    assert!(m.review_items().unwrap().is_empty(), "nothing calculated yet");
    m.write_room_loads(&names(), None).unwrap();
    let h1 = m.heating_result_hash().unwrap().unwrap();
    let it = m.review_items().unwrap();
    assert_eq!((it[0].kind, it[0].state.clone()), ("heating", ReviewState::Unchecked));
    m.review_mark(SCOPE_HEATING, "A", "2026-12-20", &h1).unwrap();
    assert!(m.review_items().unwrap()[0].state.is_checked());
    // same inputs, same numbers: still the checked result
    m.write_room_loads(&names(), None).unwrap();
    assert!(m.review_items().unwrap()[0].state.is_checked());
    // a changed design value gives other numbers: the old mark no longer counts
    m.set_hvac_value("outdoor.heating_temp", Some(-20.0)).unwrap();
    m.write_room_loads(&names(), None).unwrap();
    let st = m.review_items().unwrap()[0].state.clone();
    assert_eq!(st.code(), "changed_since_check");
    assert_eq!(st.by_date(), Some(("A", "2026-12-20")));
}

#[test]
fn the_status_travels_as_a_room_parameter_into_schedules_and_exports() {
    let mut m = house();
    m.write_room_loads(&names(), None).unwrap();
    let p = m.param_by_name("Engineer check").unwrap().expect("review parameter");
    let room: i64 = m.sql().query_row("SELECT id FROM room", [], |r| r.get(0)).unwrap();
    let get = |m: &Model| match m.param_value(p.id, "room", room).unwrap() {
        Some(crate::PVal::Text(t)) => t,
        v => panic!("{v:?}"),
    };
    assert_eq!(get(&m), "unchecked");
    let h = m.heating_result_hash().unwrap().unwrap();
    m.review_mark(SCOPE_HEATING, "A", "2026-12-20", &h).unwrap();
    m.sync_heating_review().unwrap();
    assert_eq!(get(&m), "checked: A, 2026-12-20");
    m.set_hvac_value("outdoor.heating_temp", Some(-20.0)).unwrap();
    m.write_room_loads(&names(), None).unwrap();
    assert_eq!(get(&m), "changed_since_check: A, 2026-12-20");
    m.review_clear(SCOPE_HEATING, "B", "2026-12-21", "redo").unwrap();
    m.sync_heating_review().unwrap();
    assert_eq!(get(&m), "unchecked");
}

#[test]
fn hash_is_stable_and_order_sensitive() {
    let a = result_hash(&["x".into(), "y".into()]);
    assert_eq!(a, result_hash(&["x".into(), "y".into()]));
    assert_ne!(a, result_hash(&["y".into(), "x".into()]));
    assert_ne!(result_hash(&["xy".into()]), result_hash(&["x".into(), "y".into()]));
}
