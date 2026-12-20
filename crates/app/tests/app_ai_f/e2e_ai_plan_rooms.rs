// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `plan_rooms` end to end: a list of rooms becomes a measured plan, `author_scene` builds it by its
//! id, a correction keeps the rest, a refusal says what does not fit.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn scene(name: &str) -> Vec<(String, J)> {
    let all: J = serde_json::from_str(include_str!("../../src/ai/ui/demo_buildings.json")).unwrap();
    let calls = all[name]["turns"][0].as_array().unwrap_or_else(|| panic!("no scene {name}")).clone();
    calls.iter().map(|c| (c[0].as_str().unwrap().to_string(), c[1].clone())).collect()
}

/// The calls in one turn; the session and the reply of each.
fn play(ed: &mut Editor, calls: &[(String, J)]) -> (ddc_app::ai::UiSession, Vec<(J, bool)>) {
    let (s, provider) = run(ed, calls.iter().map(|(n, a)| tool(n, a.clone())).collect());
    let out = tool_results(&provider).into_iter().map(|(t, e)| (serde_json::from_str(&t).unwrap_or(J::String(t)), e)).collect();
    (s, out)
}

fn count(ed: &Editor, what: &str) -> i64 {
    ed.model.sql().query_row(&format!("SELECT count(*) FROM {what}"), [], |r| r.get(0)).unwrap()
}

#[test]
fn six_briefs_are_planned_and_built_in_two_calls() {
    for name in ["plan_clinic", "plan_office", "plan_school", "plan_house", "plan_hotel", "plan_flats"] {
        let mut ed = Editor::new_in_memory().unwrap();
        let (mut s, r) = play(&mut ed, &scene(name));
        assert_eq!(r.len(), 2, "{name}: {r:?}");
        assert!(!r[0].1, "{name}: {}", r[0].0);
        let best = &r[0].0["plans"][0];
        assert_eq!((&best["id"], &best["unreachable"], &best["door_clashes"]), (&json!("L1.A"), &json!(0), &json!(0)), "{name}: {best}");
        assert!(!r[1].1, "{name}: {}", r[1].0);
        assert!(r[1].0.get("achieved").is_none(), "{name}: {}", r[1].0);
        apply_and_check(&mut s, &mut ed);
        let storeys = best["storeys"].as_i64().unwrap();
        assert_eq!(count(&ed, "(SELECT DISTINCT level FROM room)"), storeys, "{name}");
        assert_eq!(count(&ed, "stair"), best["stairs"].as_i64().unwrap() * (storeys - 1), "{name}");
        assert_eq!(count(&ed, "shaft WHERE top_level<>level"), i64::from(best["lift"] == true), "{name}");
        assert!(count(&ed, "opening WHERE kind='door'") >= best["rooms"].as_i64().unwrap(), "{name}");
    }
}

#[test]
fn every_door_of_a_plan_opens_into_its_room() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, r) = play(&mut ed, &scene("plan_clinic"));
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    apply_and_check(&mut s, &mut ed);
    let flipped = count(&ed, "opening WHERE kind='door' AND swing_side=1 AND swing_hinge=1");
    assert!(flipped > 0 && flipped < count(&ed, "opening WHERE kind='door'"), "{flipped} doors turned over");
    assert_eq!(count(&ed, "opening WHERE swing_side<>swing_hinge"), 0);
}

#[test]
fn plans_on_bent_and_stepped_outlines_are_scenes_the_tool_accepts() {
    let outlines = [
        json!([[0, 0], [24.3, 0], [44.45, 8.05], [39.6, 20.2], [21.75, 13], [0, 13]]),
        json!([[0, 0], [24.3, 0], [43.09, -10.85], [50.14, 1.36], [27.97, 14.1], [0, 12.6]]),
        json!([[0, 0], [20, 0], [20, 1.5], [41, 1.5], [41, 14.5], [20, 14.5], [20, 13], [0, 13]]),
    ];
    let mut built = 0;
    for outline in outlines {
        let rooms = json!([{"name": "Office", "use": "office", "area": 19, "count": 17}, {"name": "WC", "use": "wc", "area": 6, "count": 2},
            {"name": "Store", "use": "storage", "area": 9}]);
        let mut ed = Editor::new_in_memory().unwrap();
        let calls = [("plan_rooms".to_string(), json!({"outline": outline, "rooms": rooms})), ("author_scene".to_string(), json!({"title": "Offices", "program": {"layout": "L1.A"}}))];
        let (_s, r) = play(&mut ed, &calls);
        // an outline without a plan is refused by plan_rooms, never by author_scene
        if r[0].1 {
            continue;
        }
        assert!(!r[1].1, "{outline}: {}", r[1].0);
        built += 1;
    }
    assert!(built >= 2, "{built} of 3 built");
}

#[test]
fn a_larger_waiting_room_keeps_the_rest() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, r) = play(&mut ed, &scene("plan_clinic_fix"));
    assert_eq!(r.len(), 3, "{r:?}");
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    assert_eq!(r[1].0["base"], "L1.A");
    assert!(r[1].0["moved"].as_array().unwrap().len() <= 4, "{}", r[1].0);
    apply_and_check(&mut s, &mut ed);
}

#[test]
fn what_does_not_fit_and_unknown_plans_are_refused() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut calls = scene("plan_clinic");
    calls[0].1["rooms"][0]["area"] = json!(150);
    let (_s, r) = play(&mut ed, &calls);
    assert!(r[0].1 && r[0].0.to_string().contains("m2 too much"), "{}", r[0].0);
    assert!(r[1].1 && r[1].0.to_string().contains("plan_rooms first"), "{}", r[1].0);
}
