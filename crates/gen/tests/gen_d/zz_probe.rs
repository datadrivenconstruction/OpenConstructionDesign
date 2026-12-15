// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnostics.

use ddc_gen::project::{build_project, parse_spec};
use serde_json::json;

#[test]
fn zz_tower_plan() {
    let v = json!({"typology": "office", "floors": 40, "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}, "lifts": 8, "features": ["curtain wall", "sprinklers"]});
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    let mut out = vec![];
    for k in [0usize, 1] {
        let st = &p.storeys[k];
        for (i, (r, g)) in st.rooms.iter().zip(&st.layout.rooms).enumerate() {
            let poly: Vec<String> = g.polygon.iter().map(|q| format!("({:.2},{:.2})", q.0, q.1)).collect();
            out.push(format!("s{k} {i} {:?} {}", r.kind, poly.join("")));
        }
        let doors: Vec<String> = st.layout.openings.iter().filter(|o| o.door).map(|o| { let w = &st.layout.walls[o.wall]; let c = w.at(o.along + o.width / 2.0); format!("({:.2},{:.2}){:?}", c.0, c.1, w.role) }).collect();
        out.push(format!("s{k} doors {}", doors.join(" ")));
    }
    panic!("PROBE plan\n{}", out.join("\n"));
}
