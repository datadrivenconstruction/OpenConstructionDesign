// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Air on footprint plans: the risers stand in a shaft of the core, which keeps its place on
//! every storey however the plates turn, and the mains run round the corridor ring.

use ddc_gen::project::{build_project, duct_faults, parse_spec, GProject};
use ddc_gen::ShaftKind;
use serde_json::{json, Value as J};

fn built(v: &J) -> GProject {
    let s = parse_spec(v).unwrap_or_else(|e| panic!("{e}"));
    build_project(&s).unwrap_or_else(|e| panic!("{e}"))
}

fn metric(p: &GProject, k: &str) -> f64 {
    p.metrics.iter().filter(|m| m.0 == k).map(|m| m.1).sum()
}

fn said(p: &GProject) -> String {
    let m: Vec<String> = p.metrics.iter().filter(|m| m.0.starts_with("hvac") || m.0.starts_with("power") || m.0.starts_with("water")).map(|m| format!("{}={}", m.0, m.1)).collect();
    m.join(" ")
}

/// The hero towers of the promo brief: a square plate, and a plate that turns storey by storey.
fn heroes() -> Vec<(&'static str, J)> {
    let sv = json!({"hvac": true, "water": true, "electrical": true});
    vec![
        ("square", json!({"typology": "office", "floors": 8, "footprint": {"shape": "rectangle", "width": 48, "depth": 48}, "services": sv})),
        ("twisted", json!({"typology": "office", "floors": 10, "footprint": {"shape": "rectangle", "width": 44, "depth": 32}, "design": {"twist": 4}, "services": sv})),
    ]
}

#[test]
fn plate_towers_take_air_through_their_core() {
    for (name, v) in heroes() {
        let p = built(&v);
        let mut dry = v.clone();
        dry["services"]["hvac"] = json!(false);
        let q = built(&dry);
        let refused: f64 = p.metrics.iter().filter(|m| m.0.starts_with("hvac_refused")).map(|m| m.1).sum();
        assert!(p.hvac.ducts.len() > 0 && refused == 0.0, "{name}: {} ducts, {}", p.hvac.ducts.len(), said(&p));
        // every storey's terminals hang on the air, and most rooms are served
        let terms = metric(&p, "hvac_terminals");
        let lost = metric(&p, "hvac_unserved");
        assert!(lost <= terms * 0.05, "{name}: {lost} of {terms} terminals lost: {}", said(&p));
        let stories: std::collections::BTreeSet<usize> = p.hvac.ducts.iter().map(|d| d.storey).filter(|&k| k < p.storeys.len()).collect();
        assert_eq!(stories.len(), p.storeys.len(), "{name}: air on storeys {stories:?}");
        // one duct shaft at one place on every storey
        let shaft = |k: usize| p.storeys[k].layout.shafts.iter().find(|s| s.kind == ShaftKind::Duct).map(|s| s.ring.clone());
        assert!(shaft(0).is_some() && (1..p.storeys.len()).all(|k| shaft(k) == shaft(0)), "{name}: no stacked duct shaft");
        let faults = duct_faults(&p);
        assert!(faults.is_empty(), "{name}: {} duct faults: {:?}", faults.len(), &faults[..faults.len().min(6)]);
        // the air leaves the ceiling void to the power carriers: no room loses its power to it
        let (with, without) = (metric(&p, "power_unserved_rooms"), metric(&q, "power_unserved_rooms"));
        assert!(with <= without, "{name}: power unserved {with} with air, {without} without: {}", said(&p));
    }
}
