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

const _: usize = SITES.len();

#[test]
fn tie_sites() {
    let briefs: Vec<_> = suite::load_briefs()
        .into_iter()
        .filter(|b| b.spec["footprint"].is_object() && b.name != "x")
        .collect();
    let v = 1u64 << 33 | 1 << 34;
    let runs = [
        ("v u first c first", v, 1),
        ("v u last c first", v | 1 << 35, 1),
        ("v u first c last", v | 1 << 36, 1),
        ("v u last c last", v | 1 << 35 | 1 << 36, 1),
        ("v u first c raw", v | 1 << 1, 1),
        ("v close minus", 1 << 34, 1),
    ];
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
            let Some(w) = b.spec["footprint"]["width"].as_f64() else { continue };
            for d in [1e-12, -1e-12, 1e-9, -1e-9] {
                let mut c = b.clone();
                c.spec["footprint"]["width"] = (w + d).into();
                let q = suite::measure(&c);
                let moved: Vec<String> = suite::METRICS
                    .iter()
                    .filter(|m| m.id != suite::RUNTIME && r.get(m.id) != q.get(m.id))
                    .map(|m| format!("{} {:?}->{:?}", m.id, r.get(m.id), q.get(m.id)))
                    .collect();
                if !moved.is_empty() {
                    println!("TIE|{name}|MOVED {} {d:e}|{}", b.name, moved.join("; "));
                }
            }
        }
    }
}

/// Which call of the platform math gives the ellipse of main.
#[test]
fn tie_ellipse() {
    use ddc_geom::pm::probe::{At, Std, SEEN, STD};
    let b = suite::load_briefs().into_iter().find(|b| b.name == "form_ellipse_twist").unwrap();
    let show = |name: &str, std: Std, w: f64| {
        STD.with(|s| *s.borrow_mut() = std);
        let mut c = b.clone();
        c.spec["footprint"]["width"] = w.into();
        let r = suite::measure(&c);
        let m: Vec<String> = ["area_efficiency", "circulation_ratio", "egress_max", "norm_findings", "programme_error"]
            .iter()
            .map(|k| format!("{k}={}", r.get(k).unwrap_or(-1.0)))
            .collect();
        println!("ELL|{name}|{}", m.join(" "));
    };
    tie_probe((1u64 << 33) - 1, 1);
    for w in [50.0, 50.0 + 1e-12, 50.0 - 1e-12, 50.0 + 1e-9, 50.0 - 1e-9, 50.0 + 1e-6, 50.0 - 1e-6, 50.0 + 1e-3, 50.0 - 1e-3] {
        show(&format!("std all {w:?}"), Std::All, w);
        show(&format!("portable {w:?}"), Std::None, w);
    }
    let seen: Vec<At> = SEEN.with(|s| s.borrow().iter().copied().collect());
    println!("ELL|{} sites|", seen.len());
    for at in seen {
        show(&format!("std only {at:?}"), Std::Only(at), 50.0);
        show(&format!("portable only {at:?}"), Std::AllBut(at), 50.0);
    }
}
