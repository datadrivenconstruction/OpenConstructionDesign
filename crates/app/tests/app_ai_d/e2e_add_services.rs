// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generator systems on a building the assistant drew by hand: sprinklers in rooms of any
//! outline without a corridor, furniture by room kind, no new check errors, and a second run
//! that leaves the model as the first one did.

use crate::e2e_ai_common;
use crate::e2e_sem_import::hand_office;

use ddc_app::ai::gen_import;
use ddc_app::editor::Editor;
use ddc_gen::project::RoomKind;
use ddc_model::{ClashParams, ClashSide};
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

fn office() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.replace_model(hand_office()).unwrap();
    ed.reload().unwrap();
    ed
}

/// Error findings of every check, counted by rule.
fn errors(ed: &mut Editor) -> BTreeMap<String, usize> {
    let (_s, provider) = run(ed, vec![tool("run_checks", json!({}))]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    let mut out = BTreeMap::new();
    for f in parsed(&r[0].0)["findings"].as_array().into_iter().flatten() {
        if f["severity"] == "error" {
            *out.entry(f["rule"].as_str().unwrap_or("").to_string()).or_default() += 1;
        }
    }
    out
}

fn add(ed: &mut Editor) -> J {
    let args = json!({"title": "spr", "systems": ["sprinkler", "furnish"]});
    let (mut s, provider) = run(ed, vec![tool("add_services", args)]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    let j = parsed(&r[0].0);
    if j["unchanged"] != json!(true) {
        apply_and_check(&mut s, ed);
    }
    j
}

/// Plan point of a comp; a wall-hosted one stores x, y along its wall and stands on the face,
/// so its point is taken 5 cm into the room it looks into.
const PLAN_POINT: &str = "SELECT c.level, q.wx, q.wy, q.wrot, c.host_wall IS NOT NULL      FROM comp c JOIN comp_qty q ON q.comp=c.id WHERE c.id=?1";

/// Comps on each level whose point lies in a room of that level, and those outside every room.
fn in_rooms(ed: &Editor, families: &[&str]) -> (usize, usize) {
    let sem = gen_import::import(&ed.model).unwrap();
    let mut inside = 0;
    let mut outside = 0;
    for id in comps_of(&ed.model, families) {
        let (level, x, y): (i64, f64, f64) = ed
            .model
            .sql()
            .query_row(PLAN_POINT, [id], |r| {
                let (x, y, rot): (f64, f64, f64) = (r.get(1)?, r.get(2)?, r.get(3)?);
                let d = if r.get::<_, bool>(4)? { 0.05 } else { 0.0 };
                Ok((r.get(0)?, x - d * rot.sin(), y + d * rot.cos()))
            })
            .unwrap();
        let k = sem.levels.iter().position(|l| *l == level).expect("a comp on a storey level");
        let s = sem.project.storeys.get(k).or_else(|| sem.project.basements.get(k - sem.project.storeys.len())).unwrap();
        let hit = s.layout.rooms.iter().any(|r| contains(&r.polygon, (x, y)));
        if hit {
            inside += 1;
        } else {
            outside += 1;
        }
    }
    (inside, outside)
}

fn contains(r: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut c = false;
    let n = r.len();
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            c = !c;
        }
    }
    c
}

#[test]
fn sprinklers_and_furniture_go_into_a_hand_drawn_building() {
    let mut ed = office();
    let before = errors(&mut ed);
    let sem = gen_import::import(&ed.model).unwrap();
    let spaces = sem
        .project
        .storeys
        .iter()
        .flat_map(|s| &s.rooms)
        .filter(|r| !matches!(r.kind, RoomKind::Stair | RoomKind::Lift))
        .count();
    let comps_before = comps_of(&ed.model, &["Sprinkler Head"]).len();
    assert_eq!(comps_before, 0);

    let j = add(&mut ed);
    let heads = comps_of(&ed.model, &["Sprinkler Head"]).len();
    assert!(heads >= spaces, "{heads} heads for {spaces} spaces: {j}");
    assert_eq!(j["sprinkler_heads"], json!(heads), "{j}");
    let runs: i64 = ed.model.sql().query_row("SELECT COUNT(*) FROM mep_run", [], |r| r.get(0)).unwrap();
    assert!(runs > 0, "the heads are piped: {j}");
    let all: i64 = ed.model.sql().query_row("SELECT COUNT(*) FROM comp", [], |r| r.get(0)).unwrap();
    let furniture = all as usize - heads;
    assert!(furniture >= spaces / 2, "{furniture} pieces of furniture: {j}");
    let fams: Vec<String> = j["fixtures"].as_object().unwrap().keys().filter(|k| *k != "Sprinkler Head").cloned().collect();
    let fams: Vec<&str> = fams.iter().map(String::as_str).collect();
    let (inside, outside) = in_rooms(&ed, &fams);
    assert!(inside > 0 && outside == 0, "{inside} pieces in rooms, {outside} outside");

    let after = errors(&mut ed);
    for (rule, n) in &after {
        assert!(*n <= before.get(rule).copied().unwrap_or(0), "new {rule} errors: {after:?} over {before:?}");
    }

    // a second run reads the model without what the first placed: nothing changes
    let snap = live_hash(&ed.model);
    let again = add(&mut ed);
    assert_eq!(again["unchanged"], json!(true), "{again}");
    assert_eq!(live_hash(&ed.model), snap);
}

#[test]
fn an_unknown_system_is_refused() {
    let mut ed = office();
    let (_s, provider) = run(&mut ed, vec![tool("add_services", json!({"title": "x", "systems": ["teleport"]}))]);
    let r = tool_results(&provider);
    assert!(r[0].1 && r[0].0.contains("teleport"), "{}", r[0].0);
}

/// A building with an angled east wall and no corridor: two rooms along the west side, one
/// pentagonal room on the east.
fn angled() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let level = ed.level;
    for (a, b) in [
        ((0.0, 0.0), (12.0, 0.0)),
        ((12.0, 0.0), (12.0, 5.0)),
        ((12.0, 5.0), (8.0, 9.0)),
        ((8.0, 9.0), (0.0, 9.0)),
        ((0.0, 9.0), (0.0, 0.0)),
        ((6.0, 0.0), (6.0, 9.0)),
        ((0.0, 4.5), (6.0, 4.5)),
    ] {
        add_wall(&mut ed, level, a, b);
    }
    let room = |p: (f64, f64), name: &str, kind: &str| json!({"level": level, "point": [p.0, p.1], "name": name, "kind": kind});
    let items = vec![room((3.0, 2.0), "Office 1", "office"), room((3.0, 7.0), "WC", "wc"), room((9.0, 3.0), "Studio", "office")];
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", json!({"title": "Rooms", "cat": "room", "items": items}))]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    ed
}

#[test]
fn an_angled_room_without_a_corridor_gets_heating_air_water_and_power() {
    let mut ed = angled();
    let args = json!({"title": "all", "systems": ["furnish", "water", "electrical", "heating", "hvac"]});
    let (mut s, provider) = run(&mut ed, vec![tool("add_services", args)]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    let j = parsed(&r[0].0);
    apply_and_check(&mut s, &mut ed);

    let count = |fam: &[&str]| comps_of(&ed.model, fam).len();
    assert!(count(&["Radiator"]) >= 3, "a radiator in each room: {j}");
    assert!(count(&["Supply Diffuser"]) >= 3 && count(&["Exhaust Grille"]) >= 3, "air terminals in each room: {j}");
    assert!(count(&["Air Handling Unit"]) >= 1, "{j}");
    let runs = |domain: &str, kind: &str| -> i64 {
        ed.model
            .sql()
            .query_row("SELECT COUNT(*) FROM mep_run r JOIN mep_system s ON s.id=r.system WHERE r.domain=?1 AND s.kind=?2", [domain, kind], |r| r.get(0))
            .unwrap()
    };
    assert!(runs("pipe", "heating") > 0, "radiators are piped");
    assert!(runs("duct", "supply_air") > 0 && runs("duct", "exhaust_air") + runs("duct", "return_air") > 0, "terminals are ducted");
    assert!(runs("pipe", "cold_water") > 0, "the WC has water");
    assert!(runs("conduit", "power") + runs("cable_tray", "power") > 0, "the rooms have power");

    let hard = ClashParams {
        a: ClashSide::cats(&["pipe", "duct", "tray", "conduit"]),
        b: ClashSide::cats(&["wall", "slab", "column", "comp", "pipe", "duct", "tray", "conduit"]),
        tolerance: 0.02,
        clearance: false,
    };
    let hits = ed.model.clash_find(&hard).unwrap();
    assert!(hits.is_empty(), "{} hard clashes, first {:?}", hits.len(), hits.first());
}
