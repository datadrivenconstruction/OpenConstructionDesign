// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plot limits (`kind: "zoning"`) on a two-storey 6 x 4 m house: walls by their outer faces on
//! x 0..6, y 0..4, 3 m high per storey, a 6 x 4 m floor slab on each storey.
use super::*;
use crate::views::tests::room_6x4;
use crate::{LayerSpec, SlabSpec, WallSpec};
use serde_json::json;

fn house() -> Model {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let brick = || {
        vec![LayerSpec {
            material: "Brick".into(),
            thickness: 0.2,
        }]
    };
    let st = m.add_slab_type("Floor", &brick()).unwrap();
    let wt = m.add_wall_type("Upper", &brick()).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let walls: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec {
            a: c[k],
            b: c[(k + 1) % 4],
            level: l2,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        })
        .collect();
    m.add_walls(&walls).unwrap();
    for level in [lv, l2] {
        m.add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer: c.to_vec(),
            holes: vec![],
        })
        .unwrap();
    }
    m
}

/// The plot 12 x 10 m around the house: 3 m on every side, 120 m2.
const PLOT: [[f64; 2]; 4] = [[-3.0, -3.0], [9.0, -3.0], [9.0, 7.0], [-3.0, 7.0]];

fn check(m: &mut Model, limits: serde_json::Value) -> Vec<Finding> {
    let rule = json!([{"id": "plot", "title": "Plot", "severity": "error", "scope": {"cats": []},
        "check": limits}]);
    let defs = load_pack(&rule.to_string()).expect("a zoning rule is a rule definition");
    m.save_rule(&defs[0]).unwrap();
    run_all(m, Some(&["company_rules"]), &CheckScope::All, 1000).unwrap()
}

fn of<'a>(found: &'a [Finding], msg: &str) -> Vec<&'a Finding> {
    found.iter().filter(|f| f.msg_key == msg).collect()
}

#[test]
fn a_house_inside_its_plot_limits_has_no_finding() {
    let mut m = house();
    let found = check(
        &mut m,
        json!({"kind": "zoning", "plot": PLOT, "setback_min": 3.0,
        "coverage_max": 0.2, "far_max": 0.4, "height_max": 6.0}),
    );
    assert!(found.is_empty(), "{found:#?}");
}

/// 2.8 m is a stair of 16 risers, 0.5 m a ramp of 6 m. With their top under their base they are not
/// built, and their stand-ins, 3 m and more over the plot line, are no part of the building.
#[test]
fn a_stair_and_a_ramp_that_cannot_be_built_do_not_count_against_the_plot() {
    let mut m = house();
    let lv = m.level_list().unwrap()[0].0;
    let top = m.add_level("Top", 2.8).unwrap();
    let deck = m.add_level("Deck", 0.5).unwrap();
    m.add_stair(&crate::StairSpec::straight(lv, top, (8.0, 0.0), 0.0)).unwrap();
    m.add_ramp(&crate::RampSpec::new(lv, Some(deck), vec![(8.0, 2.0), (14.0, 2.0)])).unwrap();
    let limits = || json!({"kind": "zoning", "plot": PLOT, "setback_min": 1.0});
    assert!(!of(&check(&mut m, limits()), "ai.check.rule.zoning_setback").is_empty(), "built, they pass the line");
    m.update_level(top, "Top", -1.0).unwrap();
    m.update_level(deck, "Deck", -1.5).unwrap();
    let unbuilt = m.cut_warnings().unwrap().iter().filter(|w| w.table == "stair").count();
    assert_eq!((unbuilt, m.ramp_warnings().unwrap().len()), (1, 1));
    let found = check(&mut m, limits());
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn every_broken_plot_limit_is_a_finding_with_its_measure() {
    let mut m = house();
    let found = check(
        &mut m,
        json!({"kind": "zoning", "plot": PLOT, "setback_min": 3.5,
        "coverage_max": 0.15, "far_max": 0.3, "height_max": 5.0}),
    );
    let one = |msg: &str| {
        let v = of(&found, msg);
        assert_eq!(v.len(), 1, "{msg}: {found:#?}");
        (v[0].measure.unwrap(), v[0].elements.clone())
    };
    // ground floor 24 m2 of 120 m2; both floors 48 m2
    let (cov, _) = one("ai.check.rule.zoning_coverage");
    assert!(
        (cov.value - 0.2).abs() < 1e-9 && cov.limit == 0.15 && cov.unit == "ratio",
        "{cov:?}"
    );
    let (far, _) = one("ai.check.rule.zoning_far");
    assert!(
        (far.value - 0.4).abs() < 1e-9 && far.limit == 0.3 && far.unit == "ratio",
        "{far:?}"
    );
    // the upper walls end 6 m above ground
    let (h, els) = one("ai.check.rule.zoning_height");
    assert!(
        (h.value - 6.0).abs() < 1e-9 && h.limit == 5.0 && h.unit == "m",
        "{h:?}"
    );
    assert_eq!(els.len(), 1);
    assert_eq!(els[0].0, "wall");
    // every wall and slab stands 3 m from the boundary, half a metre short
    let near = of(&found, "ai.check.rule.zoning_setback");
    let tables: std::collections::BTreeMap<&str, usize> =
        near.iter().fold(Default::default(), |mut t, f| {
            *t.entry(f.elements[0].0.as_str()).or_default() += 1;
            t
        });
    assert_eq!(
        tables,
        std::collections::BTreeMap::from([("slab", 2), ("wall", 8)]),
        "{near:#?}"
    );
    for f in &near {
        let ms = f.measure.unwrap();
        assert!(
            (ms.value - 3.0).abs() < 1e-6 && ms.limit == 3.5 && ms.unit == "m",
            "{f:?}"
        );
        let at = f.at.expect("a set-back finding points at the place");
        assert!(at.iter().all(|x| x.is_finite()), "{at:?}");
    }
    assert!(found
        .iter()
        .all(|f| f.args[1].1 == "Plot" && f.severity == Severity::Error));
}

#[test]
fn a_house_over_the_plot_boundary_is_found_without_a_setback_limit() {
    let mut m = house();
    // the plot starts 1 m east of the west walls
    let plot = [[1.0, -3.0], [9.0, -3.0], [9.0, 7.0], [1.0, 7.0]];
    let found = check(
        &mut m,
        json!({"kind": "zoning", "plot": plot, "height_max": 100.0}),
    );
    let out = of(&found, "ai.check.rule.zoning_setback");
    assert_eq!(
        found.len(),
        out.len(),
        "only the boundary is broken: {found:#?}"
    );
    // west walls of both storeys, the south and north walls that start there, both slabs
    assert_eq!(out.len(), 8, "{out:#?}");
    // a wall trimmed at its corner join starts at most one wall thickness further in
    for f in &out {
        let ms = f.measure.unwrap();
        assert!(
            ms.value < -0.8 + 1e-6 && ms.value > -1.0 - 1e-6 && ms.limit == 0.0,
            "{f:?}"
        );
    }
    assert!(
        (out[0].measure.unwrap().value + 1.0).abs() < 1e-6,
        "the worst first: {out:#?}"
    );
    // the same model on the whole plot keeps it
    let found = check(
        &mut m,
        json!({"kind": "zoning", "plot": PLOT, "height_max": 100.0}),
    );
    assert!(found.is_empty(), "{found:#?}");
    // a storey more breaks the floor-area ratio after the edit, as the person sees it
    let l3 = m.add_level("L3", 6.0).unwrap();
    let wt: i64 =
        m.db.query_row("SELECT id FROM wall_type WHERE name='Upper'", [], |r| {
            r.get(0)
        })
        .unwrap();
    m.add_wall(&WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: l3,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: Some(0.0),
    })
    .unwrap();
    let st: i64 =
        m.db.query_row("SELECT id FROM slab_type WHERE name='Floor'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let c = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    m.add_slab(&SlabSpec {
        level: l3,
        slab_type: st,
        offset: 0.0,
        outer: c,
        holes: vec![],
    })
    .unwrap();
    let found = check(&mut m, json!({"kind": "zoning", "plot": PLOT, "far_max": 0.5}));
    let far = of(&found, "ai.check.rule.zoning_far");
    assert_eq!(far.len(), 1, "{found:#?}");
    assert!((far[0].measure.unwrap().value - 0.6).abs() < 1e-9);
}

#[test]
fn a_slab_alone_on_a_level_or_below_ground_is_no_floor() {
    let mut m = house();
    let st: i64 =
        m.db.query_row("SELECT id FROM slab_type WHERE name='Floor'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let c = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    // a flat roof slab on a level without walls, and a basement floor
    for (name, z) in [("Roof", 6.0), ("Basement", -3.0)] {
        let l = m.add_level(name, z).unwrap();
        let wt: i64 =
            m.db.query_row("SELECT id FROM wall_type WHERE name='Upper'", [], |r| {
                r.get(0)
            })
            .unwrap();
        if z < 0.0 {
            m.add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .unwrap();
        }
        m.add_slab(&SlabSpec {
            level: l,
            slab_type: st,
            offset: 0.0,
            outer: c.clone(),
            holes: vec![],
        })
        .unwrap();
    }
    let found = check(
        &mut m,
        json!({"kind": "zoning", "plot": PLOT, "coverage_max": 0.2, "far_max": 0.4}),
    );
    assert!(
        found.is_empty(),
        "two floors above ground stay 48 m2, the ground floor 24 m2: {found:#?}"
    );
}

#[test]
fn plot_limits_judge_the_whole_model_only() {
    let mut m = house();
    let lv: i64 =
        m.db.query_row("SELECT id FROM level WHERE name='L1'", [], |r| r.get(0))
            .unwrap();
    check(
        &mut m,
        json!({"kind": "zoning", "plot": PLOT, "coverage_max": 0.1}),
    );
    let wall: i64 =
        m.db.query_row("SELECT min(id) FROM wall", [], |r| r.get(0))
            .unwrap();
    for scope in [
        CheckScope::Level(lv),
        CheckScope::Elements(vec![("wall".to_string(), wall)]),
    ] {
        let found = run_all(&m, Some(&["company_rules"]), &scope, 100).unwrap();
        assert!(found.is_empty(), "{scope:?}: {found:#?}");
    }
    let all = run_all(&m, Some(&["company_rules"]), &CheckScope::All, 100).unwrap();
    assert_eq!(of(&all, "ai.check.rule.zoning_coverage").len(), 1);
}

#[test]
fn zoning_definitions_round_trip_and_bad_ones_are_refused() {
    let mut m = Model::open(":memory:").unwrap();
    let good =
        json!({"kind": "zoning", "plot": PLOT, "setback_min": 0.0, "far_max": 2.5, "ground": 0.5});
    check(&mut m, good.clone());
    let saved = m.project_rules().unwrap();
    let again =
        load_pack(&serde_json::Value::Array(vec![rule_json(&saved[0])]).to_string()).unwrap();
    assert_eq!(again, saved, "a saved zoning rule reads back the same");
    let back = rule_json(&saved[0]);
    assert_eq!(
        (
            back["check"]["far_max"].as_f64(),
            back["check"]["ground"].as_f64()
        ),
        (Some(2.5), Some(0.5))
    );
    assert!(back["check"]["coverage_max"].is_null());
    let line = [[0.0, 0.0], [10.0, 0.0]];
    let flat = [[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]];
    for (why, bad) in [
        (
            "two points",
            json!({"kind": "zoning", "plot": line, "far_max": 1.0}),
        ),
        (
            "no area",
            json!({"kind": "zoning", "plot": flat, "far_max": 1.0}),
        ),
        ("no plot", json!({"kind": "zoning", "far_max": 1.0})),
        (
            "bad point",
            json!({"kind": "zoning", "plot": [[0.0, 0.0], [5.0, "x"], [5.0, 5.0]], "far_max": 1.0}),
        ),
        ("no limit", json!({"kind": "zoning", "plot": PLOT})),
        (
            "coverage over 1",
            json!({"kind": "zoning", "plot": PLOT, "coverage_max": 1.5}),
        ),
        (
            "negative set-back",
            json!({"kind": "zoning", "plot": PLOT, "setback_min": -1.0}),
        ),
        (
            "zero height",
            json!({"kind": "zoning", "plot": PLOT, "height_max": 0.0}),
        ),
        (
            "zero ratio",
            json!({"kind": "zoning", "plot": PLOT, "far_max": 0.0}),
        ),
    ] {
        let pack = json!([{"id": "z", "title": "t", "severity": "error", "scope": {"cats": []}, "check": bad}]);
        assert!(load_pack(&pack.to_string()).is_err(), "{why}");
    }
}
