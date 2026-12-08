// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `check_layout` on small built models: a clean layout has no findings, a room behind no door,
//! furniture in front of a door and a narrow room are each named.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::{CompHost, CompSpec, RoomSpec, SlabSpec};
use serde_json::{json, Value as J};

struct Flat {
    ed: Editor,
    left: i64,
    right: i64,
    entrance: i64,
}

fn room(ed: &mut Editor, at: (f64, f64)) -> i64 {
    let spec = RoomSpec { level: ed.level, name: "R".into(), number: String::new(), point: at, height: 2.7 };
    let id = ed.model.add_room(&spec).unwrap();
    ed.reload().unwrap();
    id
}

/// Two 4 x 6 rooms side by side; the left one has the entrance door, the right one a door
/// to the left one when `inner_door` is set.
fn flat(inner_door: bool) -> Flat {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let (a, b, c) = ((0.0, 0.0), (4.0, 0.0), (8.0, 0.0));
    let (d, e, f) = ((8.0, 6.0), (4.0, 6.0), (0.0, 6.0));
    let w0 = add_wall(&mut ed, l, a, b);
    for (p, q) in [(b, c), (c, d), (d, e), (e, f), (f, a)] {
        add_wall(&mut ed, l, p, q);
    }
    let mid = add_wall(&mut ed, l, (4.0, 0.0), (4.0, 6.0));
    let entrance = add_door(&mut ed, w0, 1.0);
    if inner_door {
        add_door(&mut ed, mid, 2.5);
    }
    let left = room(&mut ed, (2.0, 3.0));
    let right = room(&mut ed, (6.0, 3.0));
    Flat { ed, left, right, entrance }
}

fn check(ed: &mut Editor, args: J) -> J {
    let (_s, provider) = run(ed, vec![tool("check_layout", args)]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(!err, "{text}");
    parsed(&text)
}

fn rules(r: &J) -> Vec<String> {
    r["findings"]
        .as_array()
        .map(|a| a.iter().map(|f| f["rule"].as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn table_at(ed: &mut Editor, x: f64, y: f64) -> i64 {
    let m = &mut ed.model;
    let fam = m.load_library_family("Table").unwrap();
    let ct = m.comp_types(fam).unwrap()[0].0;
    let id = m.add_component(&CompSpec::at(ed.level, ct, x, y)).unwrap();
    ed.reload().unwrap();
    id
}

#[test]
fn a_clean_layout_has_no_findings() {
    let mut f = flat(true);
    table_at(&mut f.ed, 2.0, 4.5);
    let r = check(&mut f.ed, json!({}));
    assert_eq!(r["total"], json!(0), "{r}");
    assert!(rules(&r).is_empty());
}

#[test]
fn a_room_behind_no_door_is_unreachable() {
    let mut f = flat(false);
    let r = check(&mut f.ed, json!({}));
    assert_eq!(rules(&r), vec!["room_unreachable"], "{r}");
    assert_eq!(r["findings"][0]["refs"], json!([format!("room:{}", f.right)]));
    assert_ne!(f.left, f.right);
}

#[test]
fn furniture_in_front_of_a_door_blocks_it() {
    let mut f = flat(true);
    let table = table_at(&mut f.ed, 1.4, 0.5);
    let level = f.ed.level;
    let r = check(&mut f.ed, json!({ "level": level }));
    assert_eq!(rules(&r), vec!["door_blocked"], "{r}");
    let refs = r["findings"][0]["refs"].as_array().unwrap().clone();
    assert!(refs.contains(&json!(format!("door:{}", f.entrance))), "{refs:?}");
    assert!(refs.contains(&json!(format!("comp:{table}"))), "{refs:?}");
}

#[test]
fn a_narrow_room_is_flagged_by_min_width() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let pts = [(0.0, 0.0), (6.0, 0.0), (6.0, 1.1), (0.0, 1.1)];
    for i in 0..4 {
        add_wall(&mut ed, l, pts[i], pts[(i + 1) % 4]);
    }
    let id = room(&mut ed, (3.0, 0.55));
    let wide = check(&mut ed, json!({"min_width": 5.0}));
    let found: Vec<&J> = wide["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == "room_narrow").collect();
    assert_eq!(found.len(), 1, "{wide}");
    assert_eq!(found[0]["refs"], json!([format!("room:{id}")]));
    let slim = check(&mut ed, json!({"min_width": 0.3}));
    assert!(!rules(&slim).contains(&"room_narrow".to_string()), "{slim}");
}

#[test]
fn a_wall_that_meets_nothing_is_named_at_both_ends() {
    let mut f = flat(true);
    let l = f.ed.level;
    let loose = add_wall(&mut f.ed, l, (10.0, 0.0), (12.0, 0.0));
    let r = check(&mut f.ed, json!({}));
    let ends: Vec<&J> = r["findings"].as_array().unwrap().iter().filter(|x| x["rule"] == "wall_end_free").collect();
    assert_eq!(ends.len(), 2, "{r}");
    assert!(ends.iter().all(|x| x["refs"] == json!([format!("wall:{loose}")])), "{r}");
    assert_eq!(r["total"], json!(2), "only the loose wall is found: {r}");
}

#[test]
fn a_storey_without_a_stair_is_named_and_a_stair_ends_the_finding() {
    let mut f = flat(true);
    let up = add_level(&mut f.ed, "Up", 3.0);
    for (p, q) in [((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 4.0)), ((4.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
        add_wall(&mut f.ed, up, p, q);
    }
    let r = check(&mut f.ed, json!({}));
    let named: Vec<&J> = r["findings"].as_array().unwrap().iter().filter(|x| x["rule"] == "level_no_stair").collect();
    assert_eq!(named.len(), 1, "{r}");
    assert_eq!(named[0]["level"], json!(up), "{r}");
    let ground = f.ed.level;
    f.ed.model.add_stair(&ddc_model::StairSpec::straight(ground, up, (1.0, 1.0), 0.0)).unwrap();
    f.ed.reload().unwrap();
    let r = check(&mut f.ed, json!({}));
    assert!(!rules(&r).contains(&"level_no_stair".to_string()), "{r}");
}

#[test]
fn an_unknown_level_is_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, provider) = run(&mut ed, vec![tool("check_layout", json!({"level": 9999}))]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(err && text.contains("no level"), "{text}");
}

/// The level is named the way create_elements takes it: id, level:ID or the full name.
#[test]
fn a_level_given_by_name_or_level_ref_checks_that_level() {
    let mut f = flat(false);
    let (id, name) = {
        let l = f.ed.model.level_list().unwrap().into_iter().find(|l| l.0 == f.ed.level).unwrap();
        (l.0, l.1)
    };
    let by_id = rules(&check(&mut f.ed, json!({"level": id})));
    assert!(by_id.contains(&"room_unreachable".to_string()), "{by_id:?}");
    assert_eq!(rules(&check(&mut f.ed, json!({"level": name}))), by_id);
    assert_eq!(rules(&check(&mut f.ed, json!({"level": format!("level:{id}")}))), by_id);
    let (_s, provider) = run(&mut f.ed, vec![tool("check_layout", json!({"level": "No such floor"}))]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(err && text.contains("list_levels"), "{text}");
}

/// Width and depth of the body of a placed component, m.
fn extent(ed: &Editor, id: i64) -> (f64, f64) {
    let b = ed.model.clash_element_bounds(&[("comp".to_string(), id)]).unwrap().remove(0).expect("a body");
    (b.max.x - b.min.x, b.max.y - b.min.y)
}

/// Every other angle of the chat (rotate_elements, place, elem_set) is in degrees: a table
/// asked to turn 90 stands a quarter turn, not 90 radians (116.6 degrees), and keeps its room.
#[test]
fn a_table_asked_to_turn_90_stands_a_quarter_turn_in_its_room() {
    let mut f = flat(true);
    let level = f.ed.level;
    let fam = f.ed.model.load_library_family("Table").unwrap();
    let ct = f.ed.model.comp_types(fam).unwrap()[0].0;
    f.ed.reload().unwrap();
    let ty = format!("comp_type:{ct}");
    let items = json!([
        {"type": ty, "at": [2.0, 4.5], "rotation": 90},
        {"type": ty, "at": [6.0, 4.5]},
        {"type": ty, "at": [6.0, 1.5], "rotation": -90}
    ]);
    let (mut s, provider) = run(&mut f.ed, vec![tool("create_elements", json!({"title": "Tables", "cat": "comp", "level": level, "items": items}))]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut f.ed);
    let ids = f.ed.model.components(Some(level)).unwrap();
    assert_eq!(ids.len(), 3);
    let want = [(std::f64::consts::FRAC_PI_2, true), (0.0, false), (-std::f64::consts::FRAC_PI_2, true)];
    for (id, (rot, turned)) in ids.iter().zip(want) {
        let sp = f.ed.model.component(*id).unwrap();
        assert!((sp.rotation - rot).abs() < 1e-9, "comp {id}: rotation {} rad, want {rot}", sp.rotation);
        let (w, d) = extent(&f.ed, *id);
        let (long, short) = if turned { (d, w) } else { (w, d) };
        assert!(long > short + 0.3, "comp {id}: {w:.2} x {d:.2} m is not a table turned {turned}");
        assert!(sp.at.0 > 0.0 && sp.at.0 < 8.0 && sp.at.1 > 0.0 && sp.at.1 < 6.0);
    }
    // turned a quarter, a table of 1.6 x 0.8 m still stands between the walls of its room
    let r = check(&mut f.ed, json!({}));
    assert_eq!(r["total"], json!(0), "{r}");
}

/// Lowest point of the body of a placed component, m.
fn bottom(ed: &Editor, id: i64) -> f64 {
    ed.model.clash_element_bounds(&[("comp".to_string(), id)]).unwrap().remove(0).expect("a body").min.z
}

/// A floor piece named without a host stands on the slab top under it (level + slab offset),
/// as the same piece hosted by hand does, not at the bare level elevation.
#[test]
fn a_table_without_a_host_stands_on_the_slab_top() {
    let mut f = flat(true);
    let level = f.ed.level;
    let st = f.ed.model.add_slab_type("S100", &concrete(0.1)).unwrap();
    let slab = f
        .ed
        .model
        .add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.05,
            outer: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
            holes: vec![],
        })
        .unwrap();
    let fam = f.ed.model.load_library_family("Table").unwrap();
    let ct = f.ed.model.comp_types(fam).unwrap()[0].0;
    let mut by_hand = CompSpec::at(level, ct, 2.0, 4.5);
    by_hand.host = CompHost::Floor(slab);
    let hand = f.ed.model.add_component(&by_hand).unwrap();
    f.ed.reload().unwrap();
    let want = bottom(&f.ed, hand);
    assert!(want > 0.04, "a hosted table stands on the slab top: {want}");
    let items = json!([{"type": format!("comp_type:{ct}"), "at": [6.0, 4.5]}]);
    let (mut s, provider) = run(&mut f.ed, vec![tool("create_elements", json!({"title": "Table", "cat": "comp", "level": level, "items": items}))]);
    assert!(!tool_results(&provider)[0].1);
    apply_and_check(&mut s, &mut f.ed);
    let id = *f.ed.model.components(Some(level)).unwrap().iter().find(|i| **i != hand).unwrap();
    let z = bottom(&f.ed, id);
    assert!((z - want).abs() < 1e-6, "table stands at z={z:.3} m, on the slab top it is {want:.3} m");
}

/// A column turned 90 in the chat stands a quarter turn, not 90 radians.
#[test]
fn a_column_asked_to_turn_90_stands_a_quarter_turn() {
    let mut f = flat(true);
    let level = f.ed.level;
    let items = json!([{"at": [2.0, 3.0], "rotation": 90}]);
    let (mut s, provider) = run(&mut f.ed, vec![tool("create_elements", json!({"title": "Column", "cat": "column", "level": level, "items": items}))]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut f.ed);
    let rot: f64 = f.ed.model.sql().query_row("SELECT rotation FROM col", [], |r| r.get(0)).unwrap();
    assert!((rot - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "column rotation {rot} rad, want pi/2");
}
