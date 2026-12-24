// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe only, never merged.
#[path = "../bench/suite.rs"]
#[allow(dead_code)]
mod suite;

use ddc_gen::project::{build_project, check_project, nav, parse_spec, ProjectSpec, RoomKind};
use std::io::Write;

fn say(s: String) {
    let _ = writeln!(std::io::stderr(), "PROBE {s}");
}

fn bbox(p: &[(f64, f64)]) -> String {
    let b = p.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)]);
    format!("[{:.1},{:.1} .. {:.1},{:.1}]", b[0], b[1], b[2], b[3])
}

fn dump(name: &str, s: &ProjectSpec) {
    let p = build_project(s).unwrap_or_else(|e| panic!("{e}"));
    let g = check_project(s, &p);
    say(format!("== {name} failures {:?}", g.failures));
    say(format!("{name} warnings {:?}", g.warnings));
    for f in nav::check(s, &p) {
        say(format!("{name} finding {} st{:?} hard {} {}", f.rule, f.storey, f.hard, f.msg));
    }
    for (k, st) in p.storeys.iter().enumerate() {
        let l = &st.layout;
        let d = nav::exit_distances(st, k);
        say(format!("{name} st{k} slab {} rooms {} stairs {}", bbox(&l.slab), st.rooms.len(), l.stairs.len()));
        let doors: Vec<(f64, f64, bool)> = l
            .openings
            .iter()
            .filter(|o| o.door)
            .filter_map(|o| {
                let w = l.walls.get(o.wall)?;
                let len = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1).max(1e-9);
                let t = o.along / len;
                Some((w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t, format!("{:?}", w.role) == "Exterior"))
            })
            .collect();
        let outer: Vec<String> = doors.iter().filter(|d| d.2).map(|d| format!("({:.1},{:.1})", d.0, d.1)).collect();
        say(format!("{name} st{k} exterior doors {outer:?}"));
        let far = d.iter().enumerate().filter_map(|(i, t)| t.map(|t| (i, t))).max_by(|a, b| a.1.total_cmp(&b.1));
        for (i, (r, m)) in l.rooms.iter().zip(&st.rooms).enumerate() {
            let stair = matches!(m.kind, RoomKind::Stair | RoomKind::Lift);
            let cut = !stair && d[i].is_none();
            if stair || cut || far.is_some_and(|f| f.0 == i) || m.kind == RoomKind::Corridor {
                say(format!("{name} st{k} room {i} {} {:?} way {:?} {}", m.number, m.kind, d[i], bbox(&r.polygon)));
            }
        }
    }
}

#[test]
fn probe() {
    let z = suite::load_briefs().into_iter().find(|b| b.name == "form_ziggurat").unwrap();
    say(format!("ziggurat spec {}", z.spec));
    dump("ziggurat", &parse_spec(&z.spec).unwrap());
    let o = serde_json::json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}});
    dump("office_l", &parse_spec(&o).unwrap());
    panic!("probe: read the log");
}
