// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Service risers stay inside every slab they pass through: the live office tower and the
//! wet-wall apartment block that failed with "slab hole is outside the slab".

use ddc_gen::project::{build_project, check_project, parse_spec};
use serde_json::{json, Value};

fn inside(r: &[(f64, f64)], p: (f64, f64)) -> bool {
    let n = r.len();
    let mut odd = false;
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

#[test]
fn riser_holes_inside_slabs() {
    use std::io::Write;
    for floors in [14, 40] {
        let b: Value = json!({"typology": "office", "floors": floors, "floor_height": 3.6,
            "footprint": {"width": 50.0, "depth": 24.0}, "lift": true, "services": true});
        let _ = writeln!(std::io::stderr(), "PROBE building office {floors} floors");
        let at = web_time::Instant::now();
        let done = parse_spec(&b).map_err(|e| e.to_string()).and_then(|s| build_project(&s).map(|p| (p, s)).map_err(|e| e.to_string()));
        let took = at.elapsed();
        let note = match &done {
            Ok((p, s)) => format!("{} storeys, gates {}", p.storeys.len(), if check_project(s, p).passed() { "ok" } else { "FAIL" }),
            Err(e) => e.clone(),
        };
        let _ = writeln!(std::io::stderr(), "PROBE office {floors}: generation {took:?}; {note}");
    }
    panic!("probe: read the log");
}
