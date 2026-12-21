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
    let v = 1u64 << 33 | 1 << 37 | 1 << 36;
    let runs = [
        ("w 1 plan", v, 1),
        ("w 2 plans", v, 2),
        ("w 4 plans", v, 4),
        ("w 4 plans no merge", v | 1 << 39, 4),
        ("w 4 plans no passage", v | 1 << 38, 4),
    ];
    for (name, mask, plans) in runs {
        tie_probe(mask, plans);
        let clock = std::time::Instant::now();
        let sq = json!({"typology": "office", "floors": 40, "lifts": 8, "features": ["curtain wall", "sprinklers"],
            "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}});
        let s = parse_spec(&sq).unwrap();
        let built = build_project(&s);
        println!("TIME|{name}|square_45|{:.2} s", clock.elapsed().as_secs_f64());
        match built {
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
            let clock = std::time::Instant::now();
            let r = suite::measure(b);
            println!("TIME|{name}|{}|{:.2} s", b.name, clock.elapsed().as_secs_f64());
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

fn rooms(b: &suite::Brief, d: f64) -> Vec<(usize, String, f64)> {
    let mut v = b.spec.clone();
    if d != 0.0 {
        let w = v["footprint"]["width"].as_f64().unwrap();
        v["footprint"]["width"] = (w + d).into();
    }
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    let mut out = vec![];
    for (k, st) in p.storeys.iter().enumerate() {
        for (r, m) in st.layout.rooms.iter().zip(&st.rooms) {
            let (q, n) = (&r.polygon, r.polygon.len());
            let a: f64 = (0..n).map(|i| q[i].0 * q[(i + 1) % n].1 - q[(i + 1) % n].0 * q[i].1).sum();
            out.push((k, format!("{} {:?}", m.number, m.kind), a.abs() / 2.0));
        }
    }
    out
}

/// Where the ellipse loses its area, and what moves in the triangle.
#[test]
fn tie_rooms() {
    let briefs = suite::load_briefs();
    let v = 1u64 << 33 | 1 << 37 | 1 << 36;
    let ell = briefs.iter().find(|b| b.name == "form_ellipse_twist").unwrap();
    for (name, mask) in [("passage", v), ("no merge", v | 1 << 39), ("no passage", v | 1 << 38)] {
        tie_probe(mask, 1);
        for k in 0..3 {
            let mut by = std::collections::BTreeMap::<String, (usize, f64)>::new();
            for r in rooms(ell, 0.0).into_iter().filter(|r| r.0 == k) {
                let e = by.entry(r.1.split(' ').last().unwrap().to_string()).or_default();
                *e = (e.0 + 1, e.1 + r.2);
            }
            println!("ELL|{name}|storey {k} {by:.1?}");
        }
    }
    tie_probe(v, 1);
    let tri = briefs.iter().find(|b| b.name == "site_triangle_office").unwrap();
    let (a, c) = (rooms(tri, 0.0), rooms(tri, 1e-12));
    println!("ELL|triangle|{} {} rooms", a.len(), c.len());
    for (x, y) in a.iter().zip(&c).filter(|(x, y)| x.1 != y.1 || (x.2 - y.2).abs() > 1e-6).take(12) {
        println!("ELL|triangle|{x:?} {y:?}");
    }
}
