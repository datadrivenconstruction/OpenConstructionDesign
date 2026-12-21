// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe: the findings of the round tower and its rooms, for widths a hair apart.
use ddc_gen::project::{build_project, check_project, parse_spec};
use serde_json::json;

#[test]
fn diag_round() {
    for d in [0.0, 1e-12, -1e-12, 1e-9, -1e-9, 1e-6, -1e-6, 1e-3, -1e-3] {
        let v = json!({"typology": "office", "name": "Round Tower", "floors": 10, "lift": true,
                       "footprint": {"shape": "circle", "width": 36.0 + d}});
        let s = parse_spec(&v).unwrap();
        let p = build_project(&s).unwrap();
        let g = check_project(&s, &p);
        eprintln!("DIAG round d={d:e} failures {} warnings {}", g.failures.len(), g.warnings.len());
        for w in &g.warnings {
            eprintln!("DIAG round   W {w:?}");
        }
        for (k, st) in p.storeys.iter().enumerate() {
            let rooms: Vec<String> = st.layout.rooms.iter().zip(&st.rooms).map(|(r, pr)| {
                let q = &r.polygon;
                let n = q.len();
                let a = (0..n).map(|i| q[i].0 * q[(i + 1) % n].1 - q[(i + 1) % n].0 * q[i].1).sum::<f64>().abs() / 2.0;
                format!("{} {:?} n{} {a:.12}", pr.number, pr.kind, n)
            }).collect();
            if d == 0.0 {
                eprintln!("DIAG round   S{k} {}", rooms.join(" | "));
            }
        }
    }
    panic!("DIAG round end");
}
