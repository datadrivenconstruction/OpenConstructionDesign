// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: what each tie site changes in the plate projects.

#[path = "../../bench/suite.rs"]
#[allow(dead_code)]
mod suite;

use ddc_gen::project::{build_project, check_project, parse_spec, tie_probe};
use ddc_gen::WallRole;
use serde_json::json;

const SITES: [&str; 33] = [
    "plate.rs:fits:255",
    "plate.rs:central:306",
    "plate.rs:band_seat:431",
    "plate.rs:band_seat:444",
    "plate.rs:band_seat:472",
    "plate.rs:band_seat:508",
    "plate.rs:close:779",
    "plate.rs:flat:882",
    "plate.rs:flat:893",
    "plate.rs:corner_fill:1073",
    "plate.rs:chord_ring:1400",
    "plate.rs:douglas:1451",
    "plate.rs:free_slot:1664",
    "plate.rs:door:1679",
    "plate.rs:windows:1705",
    "plate.rs:windows:1713",
    "plate.rs:windows:1717",
    "plate.rs:windows:1721",
    "plate.rs:windows:1722",
    "plate.rs:windows:1737",
    "plate.rs:windows:1740",
    "plate.rs:label_point:1754",
    "plate.rs:union_outer:1812",
    "plate.rs:longest:1934",
    "plate.rs:longest:1935",
    "plate.rs:match_rooms:2773",
    "grid.rs:axis_at:63",
    "grid.rs:dominant:92",
    "grid.rs:dominant:102",
    "grid.rs:choose:147",
    "grid.rs:columns:352",
    "shape.rs:clip_half:90",
    "loop start and end stair: last of equal",
];

#[test]
fn tie_sites() {
    let briefs: Vec<_> = suite::load_briefs()
        .into_iter()
        .filter(|b| b.spec["footprint"].is_object() && b.name != "x")
        .collect();
    let all = (1u64 << SITES.len()) - 1;
    let mut runs = vec![("all raw".to_string(), all, 1), ("all near".into(), 0, 1), ("near, 4 plans".into(), 0, 4), ("near, 16 plans".into(), 0, 16)];
    for (k, s) in SITES.iter().enumerate() {
        runs.push((format!("raw only {s}"), 1 << k, 1));
        runs.push((format!("near only {s}"), all & !(1 << k), 1));
    }
    for (name, mask, plans) in runs {
        tie_probe(mask, plans);
        let sq = json!({"typology": "office", "floors": 40, "lifts": 8, "features": ["curtain wall", "sprinklers"],
            "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}});
        let s = parse_spec(&sq).unwrap();
        match build_project(&s) {
            Ok(p) => {
                let g = check_project(&s, &p);
                let l = &p.storeys[0].layout;
                let out = l.openings.iter().filter(|o| o.door && l.walls[o.wall].role == WallRole::Exterior).count();
                let f: Vec<_> = g.failures.iter().take(2).collect();
                println!("TIE|{name}|square_45|failures {} findings {} outer {out} {f:?}", g.failures.len(), g.warnings.len());
            }
            Err(e) => println!("TIE|{name}|square_45|refused {e}"),
        }
        for b in &briefs {
            let r = suite::measure(b);
            let m: Vec<String> = suite::METRICS
                .iter()
                .filter(|m| m.id != suite::RUNTIME)
                .filter_map(|m| r.get(m.id).map(|v| format!("{}={v}", m.id)))
                .collect();
            println!("TIE|{name}|{}|{} {:?}", b.name, m.join(" "), r.refused);
        }
    }
}
