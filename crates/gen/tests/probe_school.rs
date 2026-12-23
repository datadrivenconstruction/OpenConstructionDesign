// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Diagnostic run, never merged: fails on purpose to print why school circuits are stepped up.

use ddc_gen::project::{build_project, design_current, parse_spec, voltage_drop, CircuitUse};
use ddc_geom::ampacity::{amps, Cable, Laying, Metal};
use serde_json::json;
use std::fmt::Write;

#[test]
fn probe_school() {
    let p = build_project(&parse_spec(&json!({"typology": "school", "floors": 3, "services": true})).unwrap()).unwrap();
    let sv = &p.services;
    let mut o = String::new();
    let mut odd = vec![];
    for c in &sv.circuits {
        let light = matches!(c.use_, CircuitUse::Lighting | CircuitUse::Emergency);
        let want = if light { 1.5 } else { 2.5 };
        if c.use_ == CircuitUse::Feeder || c.use_ == CircuitUse::Appliance || c.section == want {
            continue;
        }
        odd.push(c.board);
        let cable = Cable { metal: Metal::Copper, section: want, loaded: if c.poles > 1 { 3 } else { 2 }, laying: Laying::Conduit, ambient_c: 30.0, grouped: 1 };
        let up = sv.circuits.iter().find(|f| f.use_ == CircuitUse::Feeder && (f.devices[0].0, f.devices[0].1) == c.board).map_or(0.0, |f| f.drop_total);
        let ib = design_current(c.poles, c.demand);
        let _ = writeln!(
            o,
            "[odd] {} board {:?} {:.1} m {} on {} breaker {} load {} demand {} | at {want}: alone {:?} beside {:?} drop {:.3} of {:.3} | together {:?}",
            c.name, c.board, c.length, c.protection(), c.cable(), c.breaker, c.load, c.demand,
            amps(&cable), ddc_geom::cable_group::amps(&cable, c.breaker, &c.together),
            voltage_drop(c.poles, c.length, ib, want), 5.0 - up, c.together
        );
    }
    for c in sv.circuits.iter().filter(|c| odd.contains(&c.board)) {
        let _ = writeln!(o, "[board {:?}] {:?} {} {:.1} m {} {} load {} together {:?}", c.board, c.use_, c.name, c.length, c.protection(), c.cable(), c.load, c.together);
    }
    panic!("probe findings\n{o}");
}
