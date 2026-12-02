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

/// Comps on each level whose point lies in a room of that level, and those outside every room.
fn in_rooms(ed: &Editor, families: &[&str]) -> (usize, usize) {
    let sem = gen_import::import(&ed.model).unwrap();
    let mut inside = 0;
    let mut outside = 0;
    for id in comps_of(&ed.model, families) {
        let (level, x, y, wall): (i64, f64, f64, Option<i64>) = ed
            .model
            .sql()
            .query_row("SELECT level, x, y, host_wall FROM comp WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        // a wall-hosted piece stores its distance along the wall axis and its offset to the left
        let (x, y) = match wall {
            Some(w) => {
                let (ax, ay, bx, by): (f64, f64, f64, f64) = ed
                    .model
                    .sql()
                    .query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [w], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                    .unwrap();
                let len = (bx - ax).hypot(by - ay);
                let (tx, ty) = ((bx - ax) / len, (by - ay) / len);
                (ax + tx * x - ty * y, ay + ty * x + tx * y)
            }
            None => (x, y),
        };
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
