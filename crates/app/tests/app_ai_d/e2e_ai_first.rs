// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an assistant reads must not pass for more than it is: a filter key no element has is
//! refused, a one-level schedule says so, a cost without rates is no 0, and a moved stair takes
//! its shaft, railing and floor hole along.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_model::{RailingHost, RailingSpec, ShaftSpec, SlabSpec, StairSpec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn results(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(J, bool, String)> {
    let (_s, p) = run(ed, calls.into_iter().map(|(n, a)| tool(n, a)).collect());
    tool_results(&p).into_iter().map(|(t, e)| (parsed(&t), e, t)).collect()
}

/// A closed 10 x 8 box with a partition: a door in the outer wall and one in the partition.
fn box_with_doors() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let outer: Vec<i64> = (0..4).map(|i| add_wall(&mut ed, l, p[i], p[(i + 1) % 4])).collect();
    let inner = add_wall(&mut ed, l, (5.0, 0.0), (5.0, 8.0));
    let out_door = add_door(&mut ed, outer[0], 2.0);
    let in_door = add_door(&mut ed, inner, 3.0);
    (ed, out_door, in_door)
}

#[test]
fn a_filter_key_no_element_has_is_refused_with_the_valid_keys() {
    let (mut ed, _, _) = box_with_doors();
    let r = results(&mut ed, vec![("query_elements", json!({"filter": "door colour=red"}))]);
    assert!(r[0].1, "{}", r[0].2);
    assert!(r[0].2.contains("unknown filter key colour") && r[0].2.contains("Valid keys") && r[0].2.contains("width"), "{}", r[0].2);
}

#[test]
fn a_door_in_an_outer_wall_is_exterior_and_one_in_a_partition_interior() {
    let (mut ed, out_door, in_door) = box_with_doors();
    let r = results(
        &mut ed,
        vec![
            ("query_elements", json!({"filter": "door interior=true"})),
            ("query_elements", json!({"filter": "door is_external=true"})),
        ],
    );
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    let refs = |j: &J| j.to_string();
    assert_eq!(r[0].0["total"], 1, "{}", r[0].2);
    assert!(refs(&r[0].0).contains(&format!("door:{in_door}")), "{}", r[0].2);
    assert_eq!(r[1].0["total"], 1, "{}", r[1].2);
    assert!(refs(&r[1].0).contains(&format!("door:{out_door}")), "{}", r[1].2);
}

#[test]
fn a_schedule_of_one_level_names_it_and_one_of_the_building_counts_all() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    let l2 = add_level(&mut ed, "L2", 3.0);
    let w1 = add_wall(&mut ed, l1, (0.0, 0.0), (30.0, 0.0));
    add_door(&mut ed, w1, 2.0);
    let w2 = add_wall(&mut ed, l2, (0.0, 0.0), (30.0, 0.0));
    for i in 0..12 {
        add_door(&mut ed, w2, 1.5 + 2.2 * f64::from(i));
    }
    ed.level = l1;
    let r = results(&mut ed, vec![("create_schedule", json!({"cat": "door"}))]);
    assert!(!r[0].1, "{}", r[0].2);
    // no `levels`: the whole building, since every schedule has a scope
    let scope = &r[0].0["scope"];
    assert_eq!(scope["covers"], "building", "{}", r[0].2);
    assert_eq!(r[0].0["of"], 13, "{}", r[0].2);
    assert!(scope["note"].is_null(), "{}", r[0].2);
    for tool in ["create_schedule", "schedule"] {
        let r = results(&mut ed, vec![(tool, json!({"cat": "door", "levels": ["Level 1"]}))]);
        assert!(!r[0].1, "{}", r[0].2);
        let scope = &r[0].0["scope"];
        assert_eq!(scope["covers"], "levels", "{}", r[0].2);
        assert_eq!(scope["in_model"], 13, "{}", r[0].2);
        assert!(scope["note"].as_str().is_some_and(|n| n.contains("1 of 13")), "{}", r[0].2);
    }
}

#[test]
fn a_cost_without_rates_is_unknown_not_zero() {
    let (mut ed, _, _) = box_with_doors();
    let r = results(&mut ed, vec![("quantities", json!({"target": "wall", "group_by": "cost"}))]);
    assert!(!r[0].1, "{}", r[0].2);
    let o = &r[0].0;
    assert_eq!(o["status"], "no_rates", "{}", r[0].2);
    assert!(o["total"].is_null(), "{}", r[0].2);
    assert!(o["without_rate"].as_array().is_some_and(|v| !v.is_empty()), "{}", r[0].2);
}

/// A straight stair from L1 to L2 in a shaft, a railing on it, and the L2 floor with a hole over it.
fn stair_in_shaft() -> (Editor, i64, i64, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    let l2 = add_level(&mut ed, "L2", 3.0);
    let stair = ed.model.add_stair(&StairSpec::straight(l1, l2, (2.0, 2.0), 0.0)).unwrap();
    let rail = ed.model.add_railing(&RailingSpec::new(l1, RailingHost::Stair { stair, side: 0 })).unwrap();
    let hole = vec![(1.0, 1.0), (9.0, 1.0), (9.0, 4.0), (1.0, 4.0)];
    let shaft = ed
        .model
        .add_shaft(&ShaftSpec { level: l1, top_level: l1, base_offset: 0.0, top_offset: 2.5, ring: hole.clone() })
        .unwrap();
    let stype: i64 = ed.model.sql().query_row("SELECT id FROM slab_type ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
    let outer = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (0.0, 10.0)];
    let slab = ed.model.add_slab(&SlabSpec { level: l2, slab_type: stype, offset: 0.0, outer, holes: vec![hole] }).unwrap();
    ed.reload().unwrap();
    (ed, stair, rail, shaft, slab)
}

#[test]
fn a_moved_stair_takes_its_shaft_railing_and_floor_hole_along() {
    let (mut ed, stair, rail, shaft, slab) = stair_in_shaft();
    let before = results(&mut ed, vec![("run_checks", json!({"rules": ["clashes"]}))]);
    assert!(!before[0].2.contains(&format!("stair:{stair}")), "{}", before[0].2);
    let y0: f64 = ed.model.sql().query_row("SELECT y FROM stair WHERE id=?1", [stair], |r| r.get(0)).unwrap();
    let (mut s, p) = run(
        &mut ed,
        vec![
            tool("query_elements", json!({"filter": format!("stair id={stair}"), "fields": ["x", "y", "angle"]})),
            tool("move_elements", json!({"title": "Stair north", "target": {"refs": [format!("stair:{stair}")]}, "by": [0.0, 4.0]})),
        ],
    );
    let r: Vec<(String, bool)> = tool_results(&p);
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    // the stair's place is readable before the move
    let q = parsed(&r[0].0);
    assert_eq!(q["cols"], json!(["ref", "type", "lvl", "x", "y", "angle"]), "{}", r[0].0);
    assert_eq!(q["rows"][0][4].as_f64(), Some(y0), "{}", r[0].0);
    let moved = parsed(&r[1].0);
    let carried = moved["carried"].to_string();
    for k in [format!("railing:{rail}"), format!("shaft:{shaft}"), format!("floor:{slab}")] {
        assert!(carried.contains(&k), "{k} not carried: {}", r[1].0);
    }
    apply_and_check(&mut s, &mut ed);
    let y1: f64 = ed.model.sql().query_row("SELECT y FROM stair WHERE id=?1", [stair], |r| r.get(0)).unwrap();
    assert!((y1 - y0 - 4.0).abs() < 1e-9);
    let ring = ed.model.shaft_ring(shaft).unwrap();
    assert!(ring.iter().all(|q| q.1 >= 5.0 - 1e-9), "{ring:?}");
    let holes = ed.model.slab_rings(slab).unwrap();
    assert!(holes[1].iter().all(|q| q.1 >= 5.0 - 1e-9), "{holes:?}");
    let after = results(&mut ed, vec![("run_checks", json!({"rules": ["clashes"]}))]);
    assert!(!after[0].2.contains(&format!("stair:{stair}")), "{}", after[0].2);
}
