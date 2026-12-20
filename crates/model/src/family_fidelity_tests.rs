// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::io::Write;

use super::*;
use crate::family_compose::prepare;
use crate::Model;
use ddc_geom::component::facts::expect::{check, Score};
use ddc_geom::component::Family;

/// Share of all spec items the bench must meet together.
const FLOOR: f64 = 0.965;

fn score(src: &str) -> Option<Score> {
    let v: serde_json::Value = serde_json::from_str(src).unwrap();
    // a request whose operation is still being built waits for it
    if v.get("pending").is_some() {
        return None;
    }
    let refused = |e: String| Score { met: 0, total: 1, misses: vec![e] };
    let p = prepare(&v["family"]);
    if !p.ok() {
        return Some(refused(p.problems_text()));
    }
    let mut m = Model::open(":memory:").unwrap();
    Some(match m.define_family_json(&p.def.to_string()).unwrap() {
        Ok((id, _)) => check(&Family::parse(&m.family_def(id).unwrap()).unwrap(), &v["expect"]),
        Err(e) => refused(e.to_string()),
    })
}

#[test]
fn the_bench_builds_what_its_requests_measure() {
    let (mut met, mut total, mut lines, mut pending) = (0, 0, vec![], 0);
    for (key, src) in SET {
        let Some(s) = score(src) else {
            pending += 1;
            lines.push(format!("FIDELITY {key} pending"));
            continue;
        };
        lines.push(format!("FIDELITY {key} {}/{}: {}", s.met, s.total, s.misses.join(" | ")));
        // every request weighs the same, however many items its spec has
        met += (s.share() * 1000.0).round() as usize;
        total += 1000;
    }
    let share = met as f64 / total as f64;
    let report = format!("FIDELITY total {:.1} % of {} requests, {pending} pending\n{}", share * 100.0, total / 1000, lines.join("\n"));
    // straight to stderr, past the test capture: the scores show in every run, green or red
    let _ = writeln!(std::io::stderr(), "{report}");
    assert!(share >= FLOOR, "{report}");
}
