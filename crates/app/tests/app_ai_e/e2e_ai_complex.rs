// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Complex model elements from chat: scripted assistant turns (tests/ai_complex, drawn in 3D by
//! tests/shots/ai-complex) build facades, stairs, railings, roofs and free forms through the
//! editor tools. Every call is taken, the plan has no blocking or clash issue, Apply is one exact
//! undo step, the asked rows are there, and railings follow the stair, ramp or slab edge they
//! are drawn along.

use crate::e2e_ai_common::*;
use crate::e2e_common::count;
use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use ddc_app::ai::validate::IssueLevel;
use ddc_app::editor::Editor;
use ddc_geom::math::V3;
use serde_json::Value as J;

const CLASH: [&str; 6] = [
    "ai.issue.wall_warning",
    "ai.issue.opening_overlap",
    "ai.issue.opening_outside",
    "ai.issue.room_open",
    "ai.issue.room_dup",
    "ai.issue.integrity",
];

macro_rules! case_text {
    ($n:literal) => {
        include_str!(concat!("../../../../tests/ai_complex/", $n, ".json"))
    };
}

/// Runs the case on an empty project, applies it and checks the shared invariants.
fn build(name: &str, text: &str) -> Editor {
    let doc: J = serde_json::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (prompt, turns) = ddc_app::ai::ui::demo::script_of(text).unwrap_or_else(|e| panic!("{name}: {e}"));
    let calls = turns.len() - 1;
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let integrity = ed.model.check_integrity().unwrap().len();
    let provider = ScriptedProvider::new(turns);
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, &prompt, Mode::Propose);
    let results = tool_results(&provider);
    let refused: Vec<String> = results
        .iter()
        .enumerate()
        .filter(|(_, r)| r.1)
        .map(|(i, r)| format!("call {}: {}", i + 1, r.0.chars().take(600).collect::<String>()))
        .collect();
    assert!(refused.is_empty() && results.len() == calls, "{name}: {} of {calls} calls answered, refused: {refused:#?}", results.len());
    let plan = plan_of(&s);
    let bad: Vec<_> = plan
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Block || CLASH.contains(&i.text_key))
        .collect();
    assert!(bad.is_empty(), "{name}: plan issues {bad:?}");
    apply_and_check(&mut s, &mut ed);
    let mut wrong = vec![];
    for (table, n) in doc["expect"].as_object().expect("expect") {
        let got = count(&ed.model, table);
        if got != n.as_i64().unwrap() {
            wrong.push(format!("{table}: {got}, want {n}"));
        }
    }
    assert!(wrong.is_empty(), "{name}: {wrong:?}");
    let now = ed.model.check_integrity().unwrap();
    assert!(now.len() <= integrity, "{name}: new integrity issues {now:?}");
    drop(s);
    ed
}

fn ids(ed: &Editor, table: &str) -> Vec<i64> {
    let mut st = ed.model.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

fn rail(ed: &Editor, id: i64) -> Vec<V3> {
    let p = ed.model.railing_geom(id).unwrap_or_else(|e| panic!("railing {id}: {e}")).path;
    assert!(p.len() >= 2, "railing {id}: {p:?}");
    assert!(ed.model.railing_quantities(id).unwrap().posts >= 2, "railing {id} has no posts");
    p
}

fn climbs(p: &[V3], z0: f64, z1: f64, what: &str) {
    assert!(p.windows(2).all(|w| w[1].z >= w[0].z - 1e-6), "{what} does not climb: {p:?}");
    assert!((p[0].z - z0).abs() < 0.25 && (p[p.len() - 1].z - z1).abs() < 1e-3, "{what} runs {} to {}, want {z0} to {z1}", p[0].z, p[p.len() - 1].z);
}

fn flat(p: &[V3], z: f64, what: &str) {
    assert!(p.iter().all(|q| (q.z - z).abs() < 1e-6), "{what} is not on the slab top {z}: {p:?}");
}

fn length(p: &[V3]) -> f64 {
    p.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum()
}

#[test]
fn c01_curtain_facade_has_its_grid_doors_and_vents() {
    let ed = build("01", case_text!("01_curtain_facade"));
    let cw = ids(&ed, "curtain_wall")[0];
    let l = ed.model.curtain_layout(cw).unwrap();
    let kinds = |k: ddc_model::PanelKind| l.panels.iter().filter(|p| p.kind == k).count();
    assert_eq!(kinds(ddc_model::PanelKind::Door), 2, "doors");
    assert_eq!(kinds(ddc_model::PanelKind::Window), 2, "vents");
    assert_eq!(kinds(ddc_model::PanelKind::Solid), 2, "solid panels");
    assert_eq!(l.panels.len(), 24, "8 bays by 3 rows");
}

#[test]
fn c02_curved_curtain_wall_keeps_its_arc() {
    let ed = build("02", case_text!("02_curtain_curved"));
    let b: f64 = ed.model.sql().query_row("SELECT bulge FROM curtain_wall", [], |r| r.get(0)).unwrap();
    assert!((b - 0.3).abs() < 1e-9, "bulge {b}");
}

#[test]
fn c03_spiral_stair_railing_winds_up_and_the_opening_balustrade_leaves_the_arrival_open() {
    let ed = build("03", case_text!("03_spiral_stair"));
    let r = ids(&ed, "railing");
    let stair = rail(&ed, r[0]);
    climbs(&stair, 0.18, 3.6, "stair railing");
    for q in &stair {
        assert!((q.x.hypot(q.y) - 1.6).abs() < 1e-6, "stair railing leaves the outer edge: {q:?}");
    }
    let well = rail(&ed, r[1]);
    flat(&well, 3.6, "opening balustrade");
    assert!(well.iter().all(|q| (q.x.hypot(q.y) - 1.8).abs() < 0.03), "{well:?}");
    let full = 2.0 * std::f64::consts::PI * 1.8;
    assert!(length(&well) > 0.8 * full && length(&well) < 0.95 * full, "balustrade {} of the {full} loop", length(&well));
}

#[test]
fn c04_u_stair_railings_follow_both_flights_and_the_landing() {
    let ed = build("04", case_text!("04_u_stair"));
    let r = ids(&ed, "railing");
    for &id in &r[..2] {
        climbs(&rail(&ed, id), 0.18, 3.2, &format!("stair railing {id}"));
    }
    let well = rail(&ed, r[2]);
    flat(&well, 3.2, "well balustrade");
    // round the 2.6 x 4 m well but the 1.2 m the upper flight arrives by, 0.05 m back on the floor
    assert!((length(&well) - 12.3).abs() < 0.1, "well balustrade {}", length(&well));
}

#[test]
fn c05_ramp_railings_follow_the_runs_and_round_the_corner_landing() {
    let ed = build("05", case_text!("05_ramp_railings"));
    let ramp = ids(&ed, "ramp")[0];
    let lay = ed.model.ramp_layout(ramp).unwrap();
    let end = lay.end();
    assert!((end.x - 7.0).abs() < 0.01 && (end.y - 8.0).abs() < 0.01, "the ramp meets the terrace edge at 7, 8: {end:?}");
    let r = ids(&ed, "railing");
    let (left, right) = (rail(&ed, r[0]), rail(&ed, r[1]));
    climbs(&left, 0.0, 0.9, "left ramp railing");
    climbs(&right, 0.0, 0.9, "right ramp railing");
    assert!(length(&right) > length(&left), "the outer edge is the longer one");
    flat(&rail(&ed, r[2]), 0.9, "terrace balustrade");
}

#[test]
fn c06_balcony_balustrade_runs_along_its_open_edges_only() {
    let ed = build("06", case_text!("06_balcony_edge"));
    let p = rail(&ed, ids(&ed, "railing")[0]);
    flat(&p, 3.2, "balcony balustrade");
    assert!(p.iter().all(|q| q.y < 0.01 && q.x > 1.9 && q.x < 8.1), "{p:?}");
    assert!((length(&p) - 9.8).abs() < 0.2, "balustrade {}", length(&p));
}

#[test]
fn c07_hip_and_gable_roofs_with_a_dormer() {
    let ed = build("07", case_text!("07_hip_gable_dormer"));
    let dormers: i64 = ed.model.sql().query_row("SELECT count(*) FROM host_opening WHERE dormer=1", [], |r| r.get(0)).unwrap_or(-1);
    assert_eq!(dormers, 1, "dormer opening");
    let gable = ids(&ed, "roof")[1];
    for &w in &ids(&ed, "wall")[8..] {
        let top: Option<i64> = ed.model.sql().query_row("SELECT top_roof FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        assert_ne!(top, Some(gable), "the main roof cuts down dormer wall {w}");
    }
}

#[test]
fn c08_mansard_and_gambrel_roofs() {
    build("08", case_text!("08_mansard_gambrel"));
}

#[test]
fn c09_barrel_vault_and_sawtooth_roofs_with_north_lights() {
    let ed = build("09", case_text!("09_vault_sawtooth"));
    let up: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall WHERE top_roof IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(up, 11, "the vault's end walls and every bay's side walls rise to their roof");
}

#[test]
fn c10_fins_brise_soleil_and_perforated_screen() {
    let ed = build("10", case_text!("10_facade_fins"));
    let rows = |t: &str| -> i64 { ed.model.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap_or(0) };
    let made: Vec<(&str, i64)> = ["solid", "mass", "beam", "brace", "col", "comp", "slab", "wall"].into_iter().map(|t| (t, rows(t))).collect();
    assert!(made.iter().map(|m| m.1).sum::<i64>() > 60, "{made:?}");
}

#[test]
fn c11_atrium_balustrades_ring_the_opening_on_every_floor() {
    let ed = build("11", case_text!("11_atrium_skylight"));
    for (id, z) in ids(&ed, "railing").into_iter().zip([3.5, 7.0]) {
        let p = rail(&ed, id);
        flat(&p, z, "atrium balustrade");
        // round the 6 x 6 m opening, 0.05 m back on the floor
        assert!((length(&p) - 24.4).abs() < 0.05, "atrium balustrade {}", length(&p));
    }
}

#[test]
fn c12_curved_walls_free_form_slab_and_dome() {
    let ed = build("12", case_text!("12_curved_freeform"));
    let arcs = ids(&ed, "wall").into_iter().filter(|&w| ed.model.wall_bulge(w).unwrap().abs() > 0.4).count();
    assert_eq!(arcs, 4, "curved walls");
}

/// A roof's walls name walls: a slot that made a door is refused, not taken for a wall of its id.
#[test]
fn roof_walls_refuse_a_slot_that_is_not_a_wall() {
    let text = serde_json::json!({"prompt": "Walls up to the roof", "calls": [
        ["create_elements", {"title": "Walls", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0], "height": 3.0}, {"a": [0, 4], "b": [6, 4], "height": 3.0}]}],
        ["create_elements", {"title": "Door", "cat": "door", "items": [{"wall": "wall:n1", "along": 1.0, "width": 0.9, "height": 2.1}]}],
        ["create_elements", {"title": "Roof", "cat": "roof", "items": [{"ring": [[0, 0], [6, 0], [6, 4], [0, 4]], "slope": 30}]}],
        ["update_elements", {"title": "Attach", "target": {"refs": ["roof:n4"]}, "set": {"walls": "wall:n3"}}]
    ]})
    .to_string();
    let (prompt, turns) = ddc_app::ai::ui::demo::script_of(&text).unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let provider = ScriptedProvider::new(turns);
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, &prompt, Mode::Propose);
    let r = tool_results(&provider);
    assert_eq!(r.iter().map(|x| x.1).collect::<Vec<_>>(), [false, false, false, true], "{r:?}");
    assert!(r[3].0.contains("wall:n3 is not a wall"), "{}", r[3].0);
}

/// The balustrade of a sloped slab stands on its top: 0 at x = 0, 0.6 m higher at x = 6.
#[test]
fn a_balustrade_climbs_with_a_sloped_slab() {
    let mut ed = build("sloped", &serde_json::json!({"prompt": "A slab", "expect": {"slab": 1}, "calls": [
        ["create_elements", {"title": "Slab", "cat": "floor", "items": [{"outer": [[0, 0], [6, 0], [6, 4], [0, 4]]}]}]
    ]}).to_string());
    let slab = ids(&ed, "slab")[0];
    let slope = ddc_geom::slope::Plane::arrow(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.6);
    ed.model.set_slab_slope(slab, slope).unwrap();
    ed.reload().unwrap();
    let call = serde_json::json!({"title": "Balustrade", "cat": "railing", "items": [{"floor": format!("floor:{slab}")}]});
    let (prompt, turns) =
        ddc_app::ai::ui::demo::script_of(&serde_json::json!({"prompt": "Add it", "calls": [["create_elements", call]]}).to_string()).unwrap();
    let provider = ScriptedProvider::new(turns);
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, &prompt, Mode::Propose);
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let p = rail(&ed, ids(&ed, "railing")[0]);
    let z0 = p[0].z - p[0].x * 0.1;
    assert!(p.iter().all(|q| (q.z - z0 - q.x * 0.1).abs() < 1e-6), "{p:?}");
    let (lo, hi) = p.iter().fold((f64::MAX, f64::MIN), |(l, h), q| (l.min(q.z), h.max(q.z)));
    assert!((hi - lo - 0.59).abs() < 0.01, "{lo} to {hi}");
}
