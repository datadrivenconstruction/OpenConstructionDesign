// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Timing gates of the reference scenarios (advisory, release builds only): the functional
//! checks of the same runs are regular tests in `e2e_ai_scenarios`.

use crate::e2e_ai_scenarios::{floor_run, record, round, sphere_run, ts, variant};

use serde_json::json;

const SPHERE_GATE_S: f64 = 10.0;
const BATHROOMS: usize = 12;
const MEP_GATE_S: f64 = 30.0;

/// g2: a steel sphere of about 4500 parts, built and applied, then the radius changed through
/// the stored recipe: each step within ten seconds.
#[test]
#[cfg_attr(debug_assertions, ignore = "timing gate: run with --release")]
fn steel_sphere_builds_and_rebuilds_within_ten_seconds() {
    let r = sphere_run(json!({}));
    let build_s = (r.draft_ms + r.apply_ms) as f64 / 1000.0;
    let rerun_s = r.rerun_ms as f64 / 1000.0;
    record(&json!({
        "ts": ts(), "scenario": "steel_sphere", "gate": "g2", "status": "ok",
        "variant": variant(), "parts": r.parts, "solids": r.solids,
        "draft_ms": r.draft_ms, "apply_ms": r.apply_ms, "build_s": round(build_s),
        "rerun_ms": r.rerun_ms, "gate_s": SPHERE_GATE_S,
        "live_writes_before_apply": r.wrote, "script_cpu_ms": r.cpu_ms,
    }));
    assert!((4300..=4700).contains(&r.parts), "{}", r.parts);
    assert!(build_s <= SPHERE_GATE_S, "build and apply {build_s} s");
    assert!(rerun_s <= SPHERE_GATE_S, "radius change {rerun_s} s");
}

/// g7: water and drains for twelve bathrooms of a floor within 30 s.
#[test]
#[cfg_attr(debug_assertions, ignore = "timing gate: run with --release")]
fn floor_mep_12_bathrooms_routes_water_and_drains_in_thirty_seconds() {
    let r = floor_run(BATHROOMS);
    let total_s = (r.draft_ms + r.apply_ms) as f64 / 1000.0;
    let metrics = &r.metrics;
    record(&json!({
        "ts": ts(), "scenario": "floor_mep_12_bathrooms", "gate": "g7", "status": "ok",
        "variant": variant(), "bathrooms": BATHROOMS, "draft_ms": r.draft_ms,
        "apply_ms": r.apply_ms, "total_s": round(total_s), "gate_s": MEP_GATE_S,
        "runs": metrics["runs"], "length_m": metrics["length_m"], "clashes": metrics["clashes"],
        "failed": metrics["failed"], "min_slope_pct": metrics["min_slope_pct"],
        "live_writes_before_apply": r.wrote,
    }));
    assert!(total_s <= MEP_GATE_S, "water and drains {total_s} s");
}
