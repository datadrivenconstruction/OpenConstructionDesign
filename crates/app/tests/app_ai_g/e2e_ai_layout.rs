// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `check_layout` on small built models: a clean layout has no findings, a room behind no door,
//! furniture in front of a door and a narrow room are each named.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::{CompSpec, RoomSpec};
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

fn wc_at(ed: &mut Editor, x: f64, y: f64) -> i64 {
    let m = &mut ed.model;
    let fam = m.load_library_family("WC").unwrap();
    let ct = m.comp_type_id(fam, "Floor 650").unwrap().unwrap();
    let id = m.add_component(&CompSpec::at(ed.level, ct, x, y)).unwrap();
    ed.reload().unwrap();
    id
}

#[test]
fn a_clean_layout_has_no_findings() {
    let mut f = flat(true);
    wc_at(&mut f.ed, 2.0, 4.5);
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
    let wc = wc_at(&mut f.ed, 1.5, 0.6);
    let level = f.ed.level;
    let r = check(&mut f.ed, json!({ "level": level }));
    assert_eq!(rules(&r), vec!["door_blocked"], "{r}");
    let refs = r["findings"][0]["refs"].as_array().unwrap().clone();
    assert!(refs.contains(&json!(format!("door:{}", f.entrance))), "{refs:?}");
    assert!(refs.contains(&json!(format!("comp:{wc}"))), "{refs:?}");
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
fn an_unknown_level_is_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, provider) = run(&mut ed, vec![tool("check_layout", json!({"level": 9999}))]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(err && text.contains("no level"), "{text}");
}
