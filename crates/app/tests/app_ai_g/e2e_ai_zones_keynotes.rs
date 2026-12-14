// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Zones, keynotes and `build_state` through the assistant's tools: each write is a draft, its
//! Apply is one undo step, and the model ends as the model calls the hand tools use leave it.

use crate::e2e_ai_common;

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_model::{LayerSpec, RoofKind, RoofSpec, RoomSpec, ZoneSpec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    add_wall(&mut ed, level, (0.0, 0.0), (10.0, 0.0));
    (ed, level)
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

/// Calls in one draft; the replies, then the draft applied.
fn run_all(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(String, bool)> {
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(ed, calls.into_iter().map(|c| tool(c.0, c.1)).collect());
    let results = tool_results(&provider);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, ed);
    results
}

fn room(m: &mut ddc_model::Model, level: i64, x: f64) -> i64 {
    m.add_room(&RoomSpec { level, name: "R".into(), number: "1".into(), point: (x, 1.0), height: 2.7 }).unwrap()
}

#[test]
fn a_zone_is_made_typed_changed_and_deleted_each_in_one_step() {
    let (mut ed, level) = fixture();
    let (a, b) = (room(&mut ed.model, level, 1.0), room(&mut ed.model, level, 3.0));
    let calls = vec![(
        "edit_zones",
        json!({"title": "Zone", "action": "create", "name": "Wing", "rooms": [format!("room:{a}"), format!("room:{b}")], "kind": "fire"}),
    )];
    let r = run_all(&mut ed, calls);
    assert!(!r[0].1, "{}", r[0].0);
    let reply = parsed(&r[0].0);
    assert_eq!(reply["zone"]["kind"], json!("fire"), "{reply}");
    let zones = ed.model.zones().unwrap();
    assert_eq!(zones.len(), 1);
    let id = zones[0].0;
    assert_eq!(zones[0].1, ZoneSpec { name: "Wing".into(), rooms: vec![a, b] });
    assert_eq!(ed.model.zone_kind(id).unwrap().as_deref(), Some("fire"));
    // the zone's type and name change, its parameter is the generic one of the element
    let upd = json!({"title": "Type", "action": "update", "zone": format!("zone:{id}"), "kind": "acoustic", "name": "Quiet"});
    let r = run_all(&mut ed, vec![("edit_zones", upd)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert_eq!(ed.model.zone_kind(id).unwrap().as_deref(), Some("acoustic"));
    assert_eq!(ed.model.zone(id).unwrap().name, "Quiet");
    let del = json!({"title": "Drop", "action": "delete", "zone": "Quiet"});
    let r = run_all(&mut ed, vec![("edit_zones", del)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(ed.model.zones().unwrap().is_empty());
    assert_eq!(ed.model.zone_kind(id).unwrap(), None);
    assert_eq!(ed.model.sql().query_row("SELECT count(*) FROM room", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn a_bad_zone_kind_names_the_allowed_ones_and_a_room_has_one_zone() {
    let (mut ed, level) = fixture();
    let a = room(&mut ed.model, level, 1.0);
    let r = format!("room:{a}");
    let bad = json!({"title": "x", "action": "create", "rooms": [r.clone()], "kind": "noisy"});
    let ok = json!({"title": "x", "action": "create", "rooms": [r.clone()]});
    let (_s, p) = run(&mut ed, vec![tool("edit_zones", bad), tool("edit_zones", ok.clone()), tool("edit_zones", ok)]);
    let res = tool_results(&p);
    assert_eq!(code_of(&res[0].0), ErrorCode::InvalidArgs, "{}", res[0].0);
    assert!(res[0].0.contains("fire, climate, acoustic"), "{}", res[0].0);
    assert!(!res[1].1, "{}", res[1].0);
    assert_eq!(code_of(&res[2].0), ErrorCode::Conflict, "{}", res[2].0);
}

#[test]
fn keynotes_are_defined_assigned_tagged_and_an_unknown_code_names_the_table() {
    let (mut ed, level) = fixture();
    let calls = vec![
        ("edit_keynotes", json!({"title": "Bad", "action": "assign", "code": "09.21", "refs": ["wall:1"]})),
        ("edit_keynotes", json!({"title": "Def", "action": "define", "code": "09.21", "text": "Gypsum board"})),
        ("edit_keynotes", json!({"title": "Put", "action": "assign", "code": "09.21", "refs": ["wall:1"]})),
        ("edit_keynotes", json!({"title": "Tag", "action": "tag", "refs": ["wall:1"]})),
    ];
    let r = run_all(&mut ed, calls);
    assert_eq!(code_of(&r[0].0), ErrorCode::NotFound, "{}", r[0].0);
    assert!(!r[1].1 && !r[2].1 && !r[3].1, "{r:?}");
    assert_eq!(parsed(&r[2].0)["elements"][0]["keynote"], json!("09.21"), "{}", r[2].0);
    assert_eq!(ed.model.keynote_of("wall", 1).unwrap().as_deref(), Some("09.21"));
    assert_eq!(ed.model.keynotes().unwrap(), vec![("09.21".to_string(), "Gypsum board".to_string())]);
    let tags = ed.model.tags(level).unwrap();
    assert_eq!(tags.len(), 1);
    let clear = json!({"title": "Off", "action": "clear", "refs": ["wall:1"]});
    let r = run_all(&mut ed, vec![("edit_keynotes", clear)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert_eq!(ed.model.keynote_of("wall", 1).unwrap(), None);
}

#[test]
fn a_zone_made_by_the_tool_equals_the_one_the_model_calls_make() {
    let (mut ed, level) = fixture();
    let (a, b) = (room(&mut ed.model, level, 1.0), room(&mut ed.model, level, 3.0));
    let (mut twin, tl) = fixture();
    let (ta, tb) = (room(&mut twin.model, tl, 1.0), room(&mut twin.model, tl, 3.0));
    let args = json!({"title": "Zone", "action": "create", "name": "Wing", "rooms": [format!("room:{a}"), format!("room:{b}")], "kind": "climate"});
    let r = run_all(&mut ed, vec![("edit_zones", args)]);
    assert!(!r[0].1, "{}", r[0].0);
    let id = twin.model.add_zone(&ZoneSpec { name: "Wing".into(), rooms: vec![ta, tb] }).unwrap();
    twin.model.set_zone_kind(id, Some("climate")).unwrap();
    assert_eq!(ed.model.zones().unwrap(), twin.model.zones().unwrap());
    assert_eq!(ed.model.zone_kind(id).unwrap(), twin.model.zone_kind(id).unwrap());
}

#[test]
fn build_state_reads_a_roof_back_with_its_slopes_in_degrees() {
    let (mut ed, level) = fixture();
    let st = ed.model.add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                slopes: vec![Some(45.0), Some(45.0), None, Some(45.0)],
                mansard: None,
            },
        })
        .unwrap();
    ed.reload().unwrap();
    let (_s, p) = run(&mut ed, vec![tool("build_state", json!({"what": "roofs"})), tool("build_state", json!({"what": "decks"}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    let roofs = &parsed(&r[0].0)["roofs"];
    assert_eq!(roofs[0]["ref"], json!(format!("roof:{roof}")), "{roofs}");
    assert_eq!(roofs[0]["shape"], json!("footprint"), "{roofs}");
    let slopes: Vec<Option<f64>> = roofs[0]["edge_slopes_deg"].as_array().unwrap().iter().map(J::as_f64).collect();
    assert_eq!(slopes, vec![Some(45.0), Some(45.0), None, Some(45.0)], "{roofs}");
    assert_eq!(code_of(&r[1].0), ErrorCode::InvalidArgs, "{}", r[1].0);
}
