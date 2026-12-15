// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnostics.

use ddc_gen::project::{build_project, parse_spec, RoomKind};
use serde_json::json;

#[test]
fn zz_school() {
    let mut out = vec![];
    for n in [3, 4] {
        let p = build_project(&parse_spec(&json!({"typology": "school", "floors": n})).unwrap()).unwrap();
        let st = &p.storeys[1];
        let l = &st.layout;
        let (lo, hi) = ((32.343, 9.8), (35.775, 17.0));
        let inb = |q: (f64, f64)| q.0 > lo.0 - 0.6 && q.0 < hi.0 + 0.6 && q.1 > lo.1 - 0.6 && q.1 < hi.1 + 0.6;
        let fx: Vec<String> = l.fixtures.iter().filter(|f| inb(f.at)).map(|f| format!("{}:{}@({:.2},{:.2})r{:.2}", f.family, f.ty, f.at.0, f.at.1, f.rotation)).collect();
        let shafts: Vec<String> = l.shafts.iter().filter(|s| s.ring.iter().any(|q| inb(*q))).map(|s| format!("{:?} {:?}", s.kind, s.ring)).collect();
        let ops: Vec<String> = l.openings.iter().filter(|o| { let w = &l.walls[o.wall]; inb(w.at(o.along)) || inb(w.at(o.along + o.width)) }).map(|o| format!("w{} {:?}->{:?} along {:.2} wd {:.2} door {}", o.wall, l.walls[o.wall].a, l.walls[o.wall].b, o.along, o.width, o.door)).collect();
        let staff = st.rooms.iter().filter(|r| r.kind == RoomKind::Staff).count();
        out.push(format!("floors {n}: staff rooms {staff}\nfx {fx:?}\nshafts {shafts:?}\nopenings {ops:?}"));
    }
    panic!("PROBE school\n{}", out.join("\n"));
}

#[test]
fn zz_bank() {
    let mut out = vec![];
    for w in [26, 28, 30, 32, 34, 36] {
        let v = json!({"typology": "office", "floors": 12, "lift": true, "footprint": {"shape": "circle", "width": w}, "design": {"facade": "curtain"}});
        match build_project(&parse_spec(&v).unwrap()) {
            Ok(p) => out.push(format!("w{w}: cars {} wanted {} issues {:?}", p.lifts.cars, p.lifts.wanted, p.lifts.issues)),
            Err(e) => out.push(format!("w{w}: {e}")),
        }
    }
    panic!("PROBE bank\n{}", out.join("\n"));
}
