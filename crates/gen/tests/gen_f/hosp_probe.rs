// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe of hospital wing briefs: prints what each builds.

use ddc_gen::project::{build_project, check_project, parse_spec};
use serde_json::{json, Value as J};
use std::fmt::Write;

fn one(out: &mut String, label: &str, v: &J) {
    let _ = writeln!(out, "== {label}: {v}");
    let s = match parse_spec(v) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(out, "   PARSE ERR {e}");
            return;
        }
    };
    let _ = writeln!(out, "   notes {:?}", s.notes);
    let _ = writeln!(out, "   width {:?} depth {:?} band {} corridor {} lift {} lifts {:?} structure {:?}", s.width, s.depth, s.band_depth, s.corridor, s.lift, s.lifts, s.design.structure);
    let _ = writeln!(out, "   ground_rooms {:?}", s.ground_rooms.iter().map(|r| format!("{}:{:?}x{}", r.name, r.kind, r.count)).collect::<Vec<_>>());
    let p = match build_project(&s) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(out, "   BUILD ERR {e}");
            return;
        }
    };
    let g = check_project(&s, &p);
    let _ = writeln!(out, "   footprint {:?} copies {} gates {:?}", p.footprint, p.copies, g.failures);
    let _ = writeln!(out, "   warnings {:?}", g.warnings);
    for (k, st) in p.storeys.iter().enumerate() {
        let kinds: Vec<String> = st.layout.shafts.iter().map(|x| format!("{:?}", x.kind)).collect();
        let _ = writeln!(out, "   st{k}: rooms {} cols {} stairs {} fixtures {} shafts {} {:?}", st.layout.rooms.len(), st.layout.columns.len(), st.layout.stairs.len(), st.layout.fixtures.len(), st.layout.shafts.len(), kinds);
    }
    let _ = writeln!(out, "   metrics {:?}", p.metrics.iter().filter(|m| ["program_shared", "rooms", "gross_floor_area", "columns", "width", "depth"].contains(&m.0) || m.0.starts_with("hvac_zone")).collect::<Vec<_>>());
    let r = ddc_gen::project::brief::check(&s, &p).report;
    let _ = writeln!(out, "   typology {} rooms_by_kind {}", r["typology"], r["rooms_by_kind"]);
}

#[test]
fn probe_hospital_wing() {
    let mut out = String::new();
    let h = |extra: J| {
        let mut v = json!({"typology": "hospital_wing"});
        ddc_gen::project::merge_patch(&mut v, &extra);
        v
    };
    one(&mut out, "u default", &h(json!({"design": {"massing": "u"}})));
    one(&mut out, "u 84x60", &h(json!({"floors": 4, "footprint": {"width": 84, "depth": 60}, "design": {"massing": "u"}})));
    one(&mut out, "u 84x22", &h(json!({"floors": 4, "footprint": {"width": 84, "depth": 22}, "design": {"massing": "u"}})));
    one(&mut out, "courtyard 84x22", &h(json!({"floors": 4, "footprint": {"width": 84, "depth": 22}, "design": {"massing": "courtyard"}})));
    one(&mut out, "u 120x66", &h(json!({"floors": 4, "footprint": {"width": 120, "depth": 66}, "design": {"massing": "u"}})));
    one(&mut out, "l 7 floors", &h(json!({"floors": 7, "design": {"massing": "l"}})));
    panic!("PROBE\n{out}");
}
