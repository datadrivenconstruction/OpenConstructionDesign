// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Diagnostic run, never merged: fails on purpose to print its findings.

#[path = "../bench/suite.rs"]
mod suite;

use ddc_gen::project::fire::measure;
use ddc_gen::project::nav::exit_distances;
use ddc_gen::project::{build_project, check_project, parse_spec, GProject, ProjectSpec};
use ddc_geom::probe::{FACES, NO_EAST, ROOF};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::Ordering::SeqCst;

type Faces = Vec<(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>)>;

fn take() -> Faces {
    std::mem::take(&mut *FACES.lock().unwrap())
}

fn facts(o: &mut String, tag: &str, s: &ProjectSpec, p: &GProject) {
    let r = |id: &str| s.rules.get(id);
    let fire = measure(s, p);
    let _ = writeln!(o, "[{tag}] limits: max_travel {} dead_end {} stair_per_person {}", r("egress.max_travel"), r("egress.dead_end"), r("egress.stair_per_person"));
    for (k, st) in p.storeys.iter().enumerate() {
        let d = exit_distances(st, k);
        let far = d.iter().flatten().fold(0.0f64, |a, &b| a.max(b));
        let unreach = d.iter().zip(&st.rooms).filter(|(x, m)| x.is_none() && !matches!(format!("{:?}", m.kind).as_str(), "Stair" | "Lift")).count();
        let w: Vec<f64> = st.layout.stairs.iter().map(|g| g.width).collect();
        let f = &fire[k];
        let _ = writeln!(
            o,
            "[{tag}] storey {k}: travel {far:.2} unreached {unreach} people {} exits {}/{} exit_width {:.2} stair_flight {:?} need {:.2} stairs {} widths {:?} dead_end {:.2} rooms {}",
            f.people, f.exits, f.need, f.exit_width, f.stair_width, f64::from(f.people) * r("egress.stair_per_person"), w.len(), w, f.dead_end, st.rooms.len()
        );
    }
    let g = check_project(s, p);
    let _ = writeln!(o, "[{tag}] failures {:?}\n[{tag}] warnings {:?}", g.failures, g.warnings);
}

/// Fixtures by (room kind, family).
fn fixtures(p: &GProject) -> BTreeMap<(String, &'static str), i64> {
    let mut m = BTreeMap::new();
    for st in &p.storeys {
        for f in &st.layout.fixtures {
            let room = st.layout.rooms.iter().zip(&st.rooms).find(|(g, _)| suite::inside(f.at, &g.polygon) || suite::dist_poly(f.at, &g.polygon) < 0.05);
            let kind = room.map_or("none".to_string(), |(_, r)| format!("{:?}", r.kind));
            *m.entry((kind, f.family)).or_insert(0) += 1;
        }
    }
    m
}

fn rooms_by_kind(p: &GProject) -> BTreeMap<String, i64> {
    let mut m = BTreeMap::new();
    for st in &p.storeys {
        for r in &st.rooms {
            *m.entry(format!("{:?}", r.kind)).or_insert(0) += 1;
        }
    }
    m
}

/// Largest distance from a point of one face to the nearest point of the other.
fn apart(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    let one = |a: &[(f64, f64)], b: &[(f64, f64)]| a.iter().map(|p| b.iter().map(|q| (p.0 - q.0).hypot(p.1 - q.1)).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
    one(a, b).max(one(b, a))
}

#[test]
fn probe_red211() {
    let mut o = String::new();
    let b = suite::load_briefs().into_iter().find(|b| b.name == "form_ziggurat").unwrap();
    let mut seen = vec![];
    for (roof, tag) in [(1, "zig roof-2.1.0"), (2, "zig roof-9fbe67acf"), (3, "zig roof-3985de061"), (0, "zig roof-2.1.1")] {
        ROOF.store(roof, SeqCst);
        take();
        let row = suite::measure(&b);
        let _ = writeln!(o, "[{tag}] refused {:?} metrics {:?}", row.refused, row.metrics);
        take();
        let s = parse_spec(&suite::spec_of(&b)).unwrap();
        let p = build_project(&s).unwrap();
        facts(&mut o, tag, &s, &p);
        let rooms: Vec<Vec<String>> = p
            .storeys
            .iter()
            .map(|st| st.layout.rooms.iter().zip(&st.rooms).map(|(g, m)| format!("{:?} {} {:.3} @{:.2},{:.2}", m.kind, m.number, suite::area(&g.polygon), g.polygon[0].0, g.polygon[0].1)).collect())
            .collect();
        seen.push((take(), rooms));
    }
    ROOF.store(0, SeqCst);
    for f in std::mem::take(&mut *ddc_geom::probe::FAILS.lock().unwrap()) {
        let _ = writeln!(o, "[fail] roof {} {} ring {:?}", f.0, f.2, f.1);
    }
    let (a, b2) = (&seen[0], &seen[3]);
    let _ = writeln!(o, "[ties] skeletons built: old {} new {}", a.0.len(), b2.0.len());
    let mut shown = 0;
    for (i, (x, y)) in a.0.iter().zip(&b2.0).enumerate() {
        for (k, (f, g)) in x.1.iter().zip(&y.1).enumerate() {
            let d = apart(f, g);
            let first = f.first().zip(g.first()).map_or(0.0, |(p, q)| (p.0 - q.0).hypot(p.1 - q.1));
            if (f.len() != g.len() || d > 1e-9 || first > 1e-6) && shown < 24 {
                shown += 1;
                let _ = writeln!(o, "[ties] skeleton {i} edge {k}: ring_same {} points {} vs {} apart {d:e} start_apart {first:.3}\n  old {f:?}\n  new {g:?}", x.0 == y.0, f.len(), g.len());
            }
        }
    }
    for (k, (x, y)) in a.1.iter().zip(&b2.1).enumerate() {
        let only = |a: &[String], b: &[String]| a.iter().filter(|r| !b.contains(r)).take(8).cloned().collect::<Vec<_>>();
        if x != y {
            let _ = writeln!(o, "[ties] storey {k}: rooms {} vs {}; old only {:?}; new only {:?}", x.len(), y.len(), only(x, y), only(y, x));
        }
    }

    let school: J = serde_json::from_str(include_str!("data/school.json")).unwrap();
    let office_l = json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}});
    for (name, v) in [("data_school", school), ("office_l", office_l)] {
        let mut got = vec![];
        for before in [true, false] {
            NO_EAST.store(before, SeqCst);
            let tag = format!("{name} {}", if before { "before" } else { "after" });
            let s = parse_spec(&v).unwrap();
            let p = build_project(&s).unwrap();
            facts(&mut o, &tag, &s, &p);
            got.push((fixtures(&p), rooms_by_kind(&p)));
        }
        NO_EAST.store(false, SeqCst);
        let keys: std::collections::BTreeSet<_> = got[0].0.keys().chain(got[1].0.keys()).collect();
        for k in keys {
            let (x, y) = (got[0].0.get(k).copied().unwrap_or(0), got[1].0.get(k).copied().unwrap_or(0));
            if x != y {
                let _ = writeln!(o, "[{name} fixtures] {} / {}: {x} -> {y}", k.0, k.1);
            }
        }
        let _ = writeln!(o, "[{name} rooms] before {:?}\n[{name} rooms] after {:?}", got[0].1, got[1].1);
    }
    let s = parse_spec(&json!({"typology": "apartment_section", "floors": 5})).unwrap();
    let p = build_project(&s).unwrap();
    let _ = writeln!(o, "[section_5] storeys {} rooms {:?}", p.storeys.len(), rooms_by_kind(&p));
    panic!("probe findings\n{o}");
}
