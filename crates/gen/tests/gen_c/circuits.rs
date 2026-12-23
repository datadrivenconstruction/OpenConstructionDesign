// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The circuits of the power design checked as an engineer checks a circuit list: every device
//! on one circuit, points and load within the limits, the cable holding its breaker, voltage
//! drop within budget, residual current devices where the norms ask, and the derived drawings.

use std::collections::HashMap;
use std::sync::OnceLock;

use ddc_gen::project::{build_project, design_current, parse_spec, schedule_csv, svc_ports, voltage_drop, CircuitUse, GCircuit, GProject, GRun, SvcSys};
use serde_json::{json, Value};

fn briefs() -> Vec<Value> {
    vec![
        json!({"typology": "house", "floors": 2, "services": true}),
        json!({"typology": "apartment_section", "floors": 5, "services": true}),
        json!({"typology": "office", "floors": 4, "services": true}),
        json!({"typology": "school", "floors": 3, "services": true}),
    ]
}

fn projects() -> &'static Vec<(String, GProject)> {
    static P: OnceLock<Vec<(String, GProject)>> = OnceLock::new();
    P.get_or_init(|| briefs().into_iter().map(|b| (b["typology"].as_str().unwrap().to_string(), build_project(&parse_spec(&b).unwrap()).unwrap())).collect())
}

fn housing(t: &str) -> bool {
    t == "house" || t == "apartment_section"
}

fn family<'a>(p: &'a GProject, d: &(usize, usize, &str)) -> &'a str {
    p.storeys[d.0].layout.fixtures[d.1].family
}

/// Current of copper PVC cable in air of 30 C, by the thermal model: a feeder on a tray, a final
/// circuit in a conduit.
fn iz(section: f64, c: &GCircuit) -> f64 {
    use ddc_geom::ampacity::{amps, Cable, Laying, Metal};
    let (poles, feeder) = (c.poles, c.use_ == CircuitUse::Feeder);
    let laying = if feeder { Laying::Surface } else { Laying::Conduit };
    let loaded = if poles > 1 { 3 } else { 2 };
    amps(&Cable { metal: Metal::Copper, section, loaded, laying, ambient_c: 30.0, grouped: 1 }).unwrap()
}

/// `iz` beside the circuits sharing the run of `c`, which holds its breaker.
fn iz_in_its_run(section: f64, c: &GCircuit) -> f64 {
    use ddc_geom::ampacity::{Cable, Laying, Metal};
    let laying = if c.use_ == CircuitUse::Feeder { Laying::Surface } else { Laying::Conduit };
    let loaded = if c.poles > 1 { 3 } else { 2 };
    ddc_geom::cable_group::amps(&Cable { metal: Metal::Copper, section, loaded, laying, ambient_c: 30.0, grouped: 1 }, c.breaker, &c.together).unwrap()
}

/// The figures per typology: boards, circuits, cable sections of the final circuits and of the
/// feeders, worst drop, rooms and devices left without power.
#[test]
fn every_figure_summed() {
    eprintln!("| typology | boards | circuits (final) | final sections | feeder sections | worst dU % | unserved rooms | devices left |");
    for (t, p) in projects() {
        let c = &p.services.circuits;
        let fin: Vec<&GCircuit> = c.iter().filter(|c| c.use_ != CircuitUse::Feeder).collect();
        let worst = fin.iter().map(|c| c.drop_total).fold(0.0, f64::max);
        let hist = |feed: bool| {
            let mut h: Vec<(String, usize)> = vec![];
            let mut xs: Vec<f64> = c.iter().filter(|c| (c.use_ == CircuitUse::Feeder) == feed).map(|c| c.section).collect();
            xs.sort_by(f64::total_cmp);
            for x in xs {
                match h.last_mut() {
                    Some(l) if l.0 == x.to_string() => l.1 += 1,
                    _ => h.push((x.to_string(), 1)),
                }
            }
            h.iter().map(|(s, n)| format!("{s}:{n}")).collect::<Vec<_>>().join(" ")
        };
        let unserved = p.metrics.iter().find(|m| m.0 == "power_unserved_rooms").map_or(-1.0, |m| m.1);
        let left = p.services.issues.iter().filter(|i| i.contains("unpowered") || i.contains("unlit")).count();
        eprintln!("| {t} | {} | {} ({}) | {} | {} | {worst:.2} | {unserved} | {left} |", p.services.boards.len(), c.len(), fin.len(), hist(false), hist(true));
    }
}

/// Self-check 3: every device in exactly one circuit, every circuit on a board that exists.
#[test]
fn every_device_is_on_exactly_one_circuit() {
    for (t, p) in projects() {
        let sv = &p.services;
        let mut on: HashMap<(usize, usize, &str), usize> = HashMap::new();
        for c in &sv.circuits {
            assert!(!c.devices.is_empty(), "{t}: circuit {} has no device", c.name);
            assert!(sv.boards.iter().any(|b| b.at == c.board), "{t}: circuit {} on no board", c.name);
            for d in &c.devices {
                *on.entry(*d).or_default() += 1;
            }
        }
        let main: Vec<(usize, usize)> = sv.boards.iter().filter(|b| b.parent.is_none()).map(|b| b.at).collect();
        assert_eq!(main.len(), 1, "{t}: one main board");
        for l in sv.links.iter().filter(|l| l.sys == SvcSys::Power) {
            if main.contains(&(l.storey, l.fixture)) {
                continue;
            }
            let n = on.get(&(l.storey, l.fixture, l.connector)).copied().unwrap_or(0);
            let f = &p.storeys[l.storey].layout.fixtures[l.fixture];
            assert_eq!(n, 1, "{t}: st{} {} {} {} on {n} circuits", l.storey, f.family, f.ty, l.connector);
        }
        // and nothing on a circuit that is not linked
        for d in on.keys() {
            assert!(sv.links.iter().any(|l| (l.storey, l.fixture, l.connector) == *d), "{t}: {d:?} unlinked");
        }
        // ways numbered 1..n per board
        for b in &sv.boards {
            let mut w: Vec<u32> = sv.circuits.iter().filter(|c| c.board == b.at).map(|c| c.number).collect();
            w.sort();
            assert_eq!(w, (1..=w.len() as u32).collect::<Vec<_>>(), "{t}: ways of {}", b.label);
        }
    }
}

/// Self-check 5: points per circuit and the diversified load within 0.9 U In; lighting and
/// sockets never share a circuit; dedicated appliances alone.
#[test]
fn circuits_keep_their_points_and_load_limits() {
    for (t, p) in projects() {
        let sock_max = if housing(t) { 8 } else { 6 };
        for c in &p.services.circuits {
            let fams: Vec<&str> = c.devices.iter().map(|d| family(p, d)).collect();
            let lum = fams.iter().filter(|f| **f == "Ceiling Light").count();
            let sock = fams.iter().filter(|f| **f == "Socket Outlet").count();
            match c.use_ {
                CircuitUse::Lighting | CircuitUse::Emergency => {
                    assert!(lum <= 12 && sock == 0, "{t}: {} has {lum} luminaires {sock} sockets", c.name);
                    assert!(c.demand <= 1500.0 + 1e-6, "{t}: {} {} W", c.name, c.demand);
                    assert!(fams.iter().all(|f| *f == "Ceiling Light" || *f == "Light Switch"), "{t}: {} {fams:?}", c.name);
                }
                CircuitUse::Sockets | CircuitUse::Worktop | CircuitUse::Wet | CircuitUse::Essential => {
                    assert!(sock <= sock_max && lum == 0, "{t}: {} has {sock} sockets", c.name);
                    assert_eq!(c.points, sock, "{t}: {}", c.name);
                }
                CircuitUse::Appliance => assert_eq!(c.devices.len(), 1, "{t}: {}", c.name),
                CircuitUse::Feeder => {}
            }
            let v = if c.poles > 1 { 400.0 * 3f64.sqrt() } else { 230.0 };
            assert!(c.demand <= 0.9 * v * c.breaker + 1e-6, "{t}: {} {} W on {}", c.name, c.demand, c.protection());
            assert!(c.demand <= c.load + 1e-6, "{t}: {} demand above load", c.name);
        }
    }
}

/// Self-check 6: voltage drop at the design current, the diversified load of the circuit, within
/// 3 % from the main board to the last device of a dwelling and 5 % from the origin elsewhere,
/// each feeder within 0.5 %; the drop is the one of the length, current and section.
#[test]
fn voltage_drop_stays_within_the_budget() {
    // the ABB length table at 3 %, 230 V, 16 A: 1.5 mm2 17 m, 2.5 mm2 28 m
    assert!((voltage_drop(1, 17.0, 16.0, 1.5) - 3.0).abs() < 0.2, "{}", voltage_drop(1, 17.0, 16.0, 1.5));
    assert!((voltage_drop(1, 28.0, 16.0, 2.5) - 3.0).abs() < 0.2, "{}", voltage_drop(1, 28.0, 16.0, 2.5));
    assert!((voltage_drop(3, 34.0, 16.0, 1.5) - 3.0).abs() < 0.2, "{}", voltage_drop(3, 34.0, 16.0, 1.5));
    assert!((design_current(1, 2300.0) - 10.0).abs() < 1e-9 && (design_current(3, 400.0 * 3f64.sqrt() * 10.0) - 10.0).abs() < 1e-9);
    for (t, p) in projects() {
        let sv = &p.services;
        let feeder_to = |b: (usize, usize)| sv.circuits.iter().find(|c| c.use_ == CircuitUse::Feeder && (c.devices[0].0, c.devices[0].1) == b);
        let budget = if housing(t) { 3.0 } else { 5.0 };
        for c in &sv.circuits {
            assert!(c.length > 0.0, "{t}: {} has no route", c.name);
            if c.use_ == CircuitUse::Feeder {
                assert!(c.drop <= 0.5 + 1e-9, "{t}: {} drops {:.2} %", c.name, c.drop);
            } else {
                assert!(c.drop_total <= budget + 1e-9, "{t}: {} drops {:.2} % over {:.1} m on {}", c.name, c.drop_total, c.length, c.cable());
            }
            let want = voltage_drop(c.poles, c.length, design_current(c.poles, c.demand), c.section);
            assert!((c.drop - want).abs() < 1e-9, "{t}: {} drop not at its design current", c.name);
            let up = feeder_to(c.board).map_or(0.0, |f| f.drop_total);
            assert!((c.drop_total - up - c.drop).abs() < 1e-9, "{t}: {} total drop does not add up", c.name);
        }
    }
}

/// Self-check 5: 30 mA RCDs on the socket and appliance circuits, every final circuit of a
/// dwelling; bathroom circuits on their own RCD, a refrigerator on its own; no more than 6
/// circuits behind a four-pole RCD and 2 behind a two-pole one; none on the safety supply.
#[test]
fn rcds_guard_sockets_and_wet_rooms() {
    for (t, p) in projects() {
        let sv = &p.services;
        for b in &sv.boards {
            let on = |n: u32| sv.circuits.iter().filter(|c| c.board == b.at && c.rcd == Some(n)).collect::<Vec<_>>();
            for r in &b.rcds {
                let cs = on(r.number);
                assert!(!cs.is_empty(), "{t}: {} RCD{} guards nothing", b.label, r.number);
                assert!(r.ma <= 30.0, "{t}: {} RCD{} {} mA", b.label, r.number, r.ma);
                let cap = if r.poles == 4 { 6 } else { 2 };
                assert!(cs.len() <= cap, "{t}: {} RCD{} {}P guards {}", b.label, r.number, r.poles, cs.len());
                assert!(r.poles == 4 || cs.iter().all(|c| c.poles == 1), "{t}: {} RCD{} two-pole on three phases", b.label, r.number);
                let wet = cs.iter().filter(|c| c.use_ == CircuitUse::Wet).count();
                assert!(wet == 0 || wet == cs.len(), "{t}: {} RCD{} mixes bathroom circuits", b.label, r.number);
                let cold = cs.iter().filter(|c| c.use_ == CircuitUse::Appliance && family(p, &c.devices[0]) == "Refrigerator").count();
                assert!(cold == 0 || cs.len() == 1, "{t}: {} RCD{} shares a refrigerator", b.label, r.number);
            }
        }
        for c in &sv.circuits {
            let must = match c.use_ {
                CircuitUse::Sockets | CircuitUse::Worktop | CircuitUse::Wet | CircuitUse::Appliance => true,
                CircuitUse::Lighting => housing(t),
                _ => false,
            };
            let never = matches!(c.use_, CircuitUse::Feeder | CircuitUse::Emergency);
            assert!(!must || c.rcd.is_some(), "{t}: {} has no RCD", c.name);
            assert!(!never || c.rcd.is_none(), "{t}: {} behind an RCD", c.name);
            if let Some(n) = c.rcd {
                let b = sv.boards.iter().find(|b| b.at == c.board).unwrap();
                assert!(b.rcds.iter().any(|r| r.number == n), "{t}: {} on a missing RCD", c.name);
            }
        }
    }
}

/// The cable holds its breaker (Iz >= In), the breaker the design current; lighting on 1.5 mm2
/// at least, the rest on 2.5; the cooker on three phases, NYM-J 5x2.5 behind 3xB16.
#[test]
fn cables_are_sized_for_their_protection() {
    let mut cookers = 0;
    for (t, p) in projects() {
        for c in &p.services.circuits {
            assert!(iz(c.section, c) >= c.breaker, "{t}: {} {} on {}", c.name, c.protection(), c.cable());
            assert_eq!(c.cores, c.poles + 2, "{t}: {}", c.name);
            let light = matches!(c.use_, CircuitUse::Lighting | CircuitUse::Emergency);
            assert!(c.section >= if light { 1.5 } else { 2.5 }, "{t}: {} {}", c.name, c.cable());
            assert!(c.breaker >= if light { 10.0 } else { 16.0 }, "{t}: {} {}", c.name, c.protection());
            if c.use_ == CircuitUse::Feeder {
                assert!(c.breaker >= 63.0 && c.poles == 3, "{t}: {} {}", c.name, c.protection());
            }
            if c.use_ == CircuitUse::Appliance && family(p, &c.devices[0]) == "Cooker" {
                cookers += 1;
                assert_eq!((c.poles, c.protection().as_str()), (3, "3xB16"), "{t}: {}", c.name);
                assert!(c.cable().starts_with("NYM-J 5x"), "{t}: {}", c.cable());
            }
            if c.use_ == CircuitUse::Lighting && c.section == 1.5 {
                assert_eq!(c.cable(), "NYM-J 3x1.5");
            }
        }
    }
    assert!(cookers > 0, "no cooker circuit");
}

/// The size rule: a section is the least that holds the breaker, stepped up only while the
/// design current drops more than the budget left; so the school's final circuits stay on
/// 1.5 mm2 for lighting and 2.5 mm2 for sockets, larger ones only on feeders and special loads.
#[test]
fn sections_step_up_only_for_the_drop() {
    let sections = [1.5, 2.5, 4.0, 6.0, 10.0, 16.0, 25.0, 35.0, 50.0, 70.0, 95.0, 120.0];
    for (t, p) in projects() {
        let sv = &p.services;
        let feeder_to = |b: (usize, usize)| sv.circuits.iter().find(|c| c.use_ == CircuitUse::Feeder && (c.devices[0].0, c.devices[0].1) == b);
        for c in &sv.circuits {
            let feeder = c.use_ == CircuitUse::Feeder;
            let light = matches!(c.use_, CircuitUse::Lighting | CircuitUse::Emergency);
            let least = sections.iter().copied().find(|s| *s >= if light { 1.5 } else { 2.5 } && iz_in_its_run(*s, c) >= c.breaker).unwrap();
            assert!(c.section >= least, "{t}: {} {} below its breaker", c.name, c.cable());
            if c.section > least {
                let down = sections.iter().copied().filter(|s| *s < c.section).last().unwrap();
                let up = feeder_to(c.board).map_or(0.0, |f| f.drop_total);
                let left = if feeder { 0.5 } else if housing(t) { 3.0 - up } else { 5.0 - up };
                let at_down = voltage_drop(c.poles, c.length, design_current(c.poles, c.demand), down);
                assert!(at_down > left, "{t}: {} on {} where {down} mm2 drops {at_down:.2} % of {left:.2} %", c.name, c.cable());
            }
        }
        if t == "school" {
            school_final_sections(p);
        }
    }
}

/// The school's final circuits: on the smallest cable that holds its breaker beside the circuits
/// laid with it, and never thicker for the drop. Counted and rated here from the laid runs.
fn school_final_sections(p: &GProject) {
    let runs = laid_runs(p);
    let faults = section_faults(p, &runs, &p.services.circuits);
    assert!(faults.is_empty(), "school:\n{}", faults.join("\n"));
    // the check itself: red for cables chosen as if each ran alone, and for one size too many
    let mut alone = p.services.circuits.clone();
    alone.iter_mut().filter(|c| base_section(c).is_some()).for_each(|c| c.section = base_section(c).unwrap());
    assert!(!section_faults(p, &runs, &alone).is_empty(), "no shared run thickens a school cable");
    let mut thick = p.services.circuits.clone();
    let c = thick.iter_mut().find(|c| base_section(c).is_some()).unwrap();
    c.section = SECTIONS.iter().copied().find(|s| *s > c.section).unwrap();
    assert!(!section_faults(p, &runs, &thick).is_empty(), "an oversized cable passes");
}

const SECTIONS: [f64; 12] = [1.5, 2.5, 4.0, 6.0, 10.0, 16.0, 25.0, 35.0, 50.0, 70.0, 95.0, 120.0];

/// Least section of a final circuit of lights or sockets; others are not judged here.
fn base_section(c: &GCircuit) -> Option<f64> {
    match c.use_ {
        CircuitUse::Lighting | CircuitUse::Emergency => Some(1.5),
        CircuitUse::Feeder | CircuitUse::Appliance => None,
        _ => Some(2.5),
    }
}

fn section_faults(p: &GProject, runs: &LaidRuns, all: &[GCircuit]) -> Vec<String> {
    let sv = &p.services;
    let heat: Vec<f64> = all.iter().map(heat_given_off).collect();
    let mut out = vec![];
    for (i, c) in all.iter().enumerate() {
        let Some(base) = base_section(c) else { continue };
        let want = SECTIONS.iter().copied().find(|s| *s >= base && capacity_laid(*s, i, c, runs, &heat) >= c.breaker);
        if want != Some(c.section) {
            let shared = runs.used[i].iter().map(|&e| runs.on[e].len()).max().unwrap_or(0);
            out.push(format!("{} on {}: {want:?} mm2 wanted, {shared} circuits in one run", c.name, c.cable()));
        }
        let up = sv.circuits.iter().find(|f| f.use_ == CircuitUse::Feeder && (f.devices[0].0, f.devices[0].1) == c.board).map_or(0.0, |f| f.drop_total);
        let at_base = voltage_drop(c.poles, c.length, design_current(c.poles, c.demand), base);
        if at_base > 5.0 - up {
            out.push(format!("{}: {base} mm2 drops {at_base:.2} % of {:.2} %", c.name, 5.0 - up));
        }
    }
    out
}

/// Heat, W/m, of a circuit at the current of its connected load, at most its breaker.
fn heat_given_off(c: &GCircuit) -> f64 {
    use ddc_geom::ampacity::{loss, Cable, Laying, Metal};
    let rules: Value = serde_json::from_str(include_str!("../../../model/data/cable_rules.json")).unwrap();
    let light = matches!(c.use_, CircuitUse::Lighting | CircuitUse::Emergency);
    let kind = &rules["kinds"][if light { "lighting" } else { "power" }]["load_type"];
    let cos = rules["load_types"].as_array().unwrap().iter().find(|t| &t["id"] == kind).unwrap()["cos_phi"].as_f64().unwrap();
    let amps = design_current(c.poles, c.load) / cos;
    let amps = if c.use_ == CircuitUse::Feeder || amps <= 0.0 { c.breaker } else { amps.min(c.breaker) };
    let loaded = if c.poles > 1 { 3 } else { 2 };
    loss(&Cable { metal: Metal::Copper, section: c.section, loaded, laying: Laying::Conduit, ambient_c: 30.0, grouped: 1 }, amps)
}

/// Current of `section` for circuit `i`: in a conduit alone, and on each way of laying beside the
/// most heat its neighbours put along a length the conductors cannot carry away.
fn capacity_laid(section: f64, i: usize, c: &GCircuit, runs: &LaidRuns, heat: &[f64]) -> f64 {
    use ddc_geom::ampacity::{amps, amps_beside, healing_length, Cable, Laying, Metal, LEAST_SECTION};
    let loaded = if c.poles > 1 { 3 } else { 2 };
    let cable = Cable { metal: Metal::Copper, section, loaded, laying: Laying::Conduit, ambient_c: 30.0, grouped: 1 };
    let counts_from = healing_length(&Cable { section: LEAST_SECTION, ..cable }).unwrap();
    let mut least = amps(&cable).unwrap();
    for (tray, laying) in [(false, Laying::Conduit), (true, Laying::Surface)] {
        let mut beside: Vec<(f64, f64)> = runs.used[i]
            .iter()
            .filter(|&&e| runs.tray[e] == tray && runs.on[e].len() > 1)
            .map(|&e| (runs.on[e].iter().filter(|&&j| j != i).map(|&j| heat[j]).sum(), runs.length[e]))
            .collect();
        beside.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut length = 0.0;
        if let Some(&(watts, _)) = beside.iter().find(|b| {
            length += b.1;
            length >= counts_from
        }) {
            least = least.min(amps_beside(&Cable { laying, ..cable }, c.breaker, watts).unwrap());
        }
    }
    least
}

/// The pieces of the trays and conduits, the circuits laid in each, and each circuit's pieces.
struct LaidRuns {
    length: Vec<f64>,
    tray: Vec<bool>,
    on: Vec<Vec<usize>>,
    used: Vec<Vec<usize>>,
}

fn laid_runs(p: &GProject) -> LaidRuns {
    use ddc_geom::mep::Domain;
    let key = |q: (f64, f64, f64)| ((q.0 * 200.0).round() as i64, (q.1 * 200.0).round() as i64, (q.2 * 200.0).round() as i64);
    let sub = |a: (f64, f64, f64), b: (f64, f64, f64)| (a.0 - b.0, a.1 - b.1, a.2 - b.2);
    let dot = |a: (f64, f64, f64), b: (f64, f64, f64)| a.0 * b.0 + a.1 * b.1 + a.2 * b.2;
    let carriers: Vec<&GRun> = p.services.elec.iter().filter(|r| matches!(r.section.domain, Domain::CableTray | Domain::Conduit)).collect();
    let ends: Vec<(f64, f64, f64)> = carriers.iter().flat_map(|r| [r.points[0], *r.points.last().unwrap()]).collect();
    let (mut length, mut tray) = (vec![], vec![]);
    let mut adj: HashMap<(i64, i64, i64), Vec<((i64, i64, i64), usize)>> = HashMap::new();
    for r in &carriers {
        for w in r.points.windows(2) {
            let (a, d) = (w[0], sub(w[1], w[0]));
            let len = dot(d, d).sqrt();
            if len < 5e-3 {
                continue;
            }
            // cut where another run ends on this one
            let mut at = vec![(0.0, w[0]), (len, w[1])];
            for &e in &ends {
                let t = dot(sub(e, a), d) / len;
                let off = sub(sub(e, a), (d.0 * t / len, d.1 * t / len, d.2 * t / len));
                if t > 5e-3 && t < len - 5e-3 && dot(off, off).sqrt() < 5e-3 {
                    at.push((t, e));
                }
            }
            at.sort_by(|x, y| x.0.total_cmp(&y.0));
            at.dedup_by(|x, y| (x.0 - y.0).abs() < 5e-3);
            for s in at.windows(2) {
                let (u, v, e) = (key(s[0].1), key(s[1].1), length.len());
                adj.entry(u).or_default().push((v, e));
                adj.entry(v).or_default().push((u, e));
                length.push(s[1].0 - s[0].0);
                tray.push(r.section.domain == Domain::CableTray);
            }
        }
    }
    let port = |k: usize, i: usize, n: &str| {
        let st = &p.storeys[k];
        svc_ports(&st.layout.fixtures[i]).into_iter().find(|c| c.name == n).map(|c| key((c.at.0, c.at.1, st.elevation + c.at.2)))
    };
    let mut on = vec![vec![]; length.len()];
    let mut used = vec![];
    for (i, c) in p.services.circuits.iter().enumerate() {
        // shortest paths from the board
        let mut back: HashMap<(i64, i64, i64), ((i64, i64, i64), usize)> = HashMap::new();
        if let Some(root) = port(c.board.0, c.board.1, "Main") {
            let mut dist = HashMap::from([(root, 0.0f64)]);
            let mut open = vec![root];
            while let Some(u) = open.pop() {
                for &(v, e) in adj.get(&u).into_iter().flatten() {
                    let d = dist[&u] + length[e];
                    if dist.get(&v).is_none_or(|&old| d < old - 1e-9) {
                        dist.insert(v, d);
                        back.insert(v, (u, e));
                        open.push(v);
                    }
                }
            }
        }
        let mut mine = std::collections::BTreeSet::new();
        for d in &c.devices {
            let Some(mut n) = port(d.0, d.1, d.2) else { continue };
            while let Some(&(m, e)) = back.get(&n) {
                mine.insert(e);
                n = m;
            }
        }
        mine.iter().for_each(|&e| on[e].push(i));
        used.push(mine.into_iter().collect());
    }
    LaidRuns { length, tray, on, used }
}

/// Final circuits are named by the rooms they serve.
#[test]
fn circuits_are_named_by_room() {
    for (t, p) in projects() {
        for c in p.services.circuits.iter().filter(|c| matches!(c.use_, CircuitUse::Lighting | CircuitUse::Sockets)) {
            let names: Vec<&str> = c.devices.iter().filter_map(|d| {
                let l = &p.storeys[d.0].layout;
                let f = &l.fixtures[d.1];
                l.rooms.iter().find(|r| {
                    let (xs, ys): (Vec<f64>, Vec<f64>) = r.polygon.iter().copied().unzip();
                    let inside = |v: &[f64], q: f64| q > v.iter().copied().fold(f64::MAX, f64::min) && q < v.iter().copied().fold(f64::MIN, f64::max);
                    inside(&xs, f.at.0) && inside(&ys, f.at.1)
                }).map(|r| r.name.as_str())
            }).collect();
            assert!(names.iter().any(|n| !n.is_empty() && c.name.contains(n)), "{t}: {} names none of {names:?}", c.name);
        }
    }
}

/// The circuit list of every board: a row per circuit with protection, RCD and cable.
#[test]
fn the_schedule_lists_every_circuit() {
    for (t, p) in projects() {
        let csv = schedule_csv(p);
        let rows: Vec<Vec<&str>> = csv.lines().skip(1).map(|l| l.split(';').collect()).collect();
        assert_eq!(rows.len(), p.services.circuits.len(), "{t}");
        assert!(rows.iter().all(|r| r.len() == 13), "{t}: ragged rows");
        for c in &p.services.circuits {
            let b = p.services.boards.iter().find(|b| b.at == c.board).unwrap();
            let r = rows.iter().find(|r| r[0] == b.label && r[1] == c.number.to_string()).unwrap_or_else(|| panic!("{t}: {} not listed", c.name));
            assert_eq!((r[2], r[4], r[6]), (c.name.as_str(), c.protection().as_str(), c.cable().as_str()), "{t}");
            assert_eq!(r[5].is_empty(), c.rcd.is_none(), "{t}: {}", c.name);
        }
    }
}

/// Circuit lines on the plans: one home run per circuit and storey from its first device
/// towards the board, with the board and circuit label and a tick per conductor, and a line
/// to every further device; none with the wires switched off.
#[test]
fn plans_draw_home_runs_and_circuit_lines() {
    for (t, p) in projects() {
        let sv = &p.services;
        for (ci, c) in sv.circuits.iter().enumerate().filter(|c| c.1.use_ != CircuitUse::Feeder) {
            let w: Vec<_> = sv.wires.iter().filter(|w| w.circuit == ci).collect();
            let mut storeys: Vec<usize> = c.devices.iter().map(|d| d.0).collect();
            storeys.sort();
            storeys.dedup();
            let homes: Vec<_> = w.iter().filter(|w| w.home).collect();
            assert_eq!(homes.len(), storeys.len(), "{t}: {} home runs", c.name);
            let b = sv.boards.iter().find(|b| b.at == c.board).unwrap();
            let tag = c.name.split(' ').next().unwrap();
            for h in &homes {
                assert_eq!(h.label, format!("{} / {tag}", b.label), "{t}");
                assert_eq!(h.ticks, c.cores, "{t}: {}", c.name);
                let l = (h.points[1].0 - h.points[0].0).hypot(h.points[1].1 - h.points[0].1);
                assert!(l > 0.0 && l <= 1.0 + 1e-9, "{t}: home run {l} m");
            }
            // a line per further device unless two share a point
            let lines = w.len() - homes.len();
            assert!(lines < c.devices.len() && lines + storeys.len() + 2 >= c.devices.len(), "{t}: {} {lines} lines for {} devices", c.name, c.devices.len());
            for x in &w {
                assert!(x.points.iter().all(|q| q.0.is_finite() && q.1.is_finite()) && x.points.len() >= 2, "{t}");
            }
        }
    }
    let off = build_project(&parse_spec(&json!({"typology": "house", "floors": 2, "services": {"wires": false}})).unwrap()).unwrap();
    assert!(off.services.wires.is_empty() && !off.services.circuits.is_empty());
}

/// A feeder is sized for a tray, so every piece it runs through is drawn as one: the way from the
/// board that feeds it, the riser and the drop, down to the board of a storey, a flat or a zone.
#[test]
fn a_feeder_runs_in_the_laying_it_is_sized_for() {
    use ddc_geom::mep::Domain;
    let on = |r: &GRun, q: (f64, f64, f64)| {
        r.points.windows(2).any(|w| {
            let (a, d) = (w[0], (w[1].0 - w[0].0, w[1].1 - w[0].1, w[1].2 - w[0].2));
            let l2 = d.0 * d.0 + d.1 * d.1 + d.2 * d.2;
            let s = if l2 > 0.0 { (((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1 + (q.2 - a.2) * d.2) / l2).clamp(0.0, 1.0) } else { 0.0 };
            ((a.0 + d.0 * s - q.0).powi(2) + (a.1 + d.1 * s - q.1).powi(2) + (a.2 + d.2 * s - q.2).powi(2)).sqrt() < 5e-3
        })
    };
    let (mut upper, mut within) = (0, 0);
    for mut b in briefs() {
        let t = b["typology"].as_str().unwrap().to_string();
        b["services"] = json!({"traces": true});
        let p = build_project(&parse_spec(&b).unwrap()).unwrap();
        for (i, c) in p.services.circuits.iter().enumerate().filter(|(_, c)| c.use_ == CircuitUse::Feeder) {
            let tr = p.services.traces.iter().find(|t| t.circuit == i).unwrap_or_else(|| panic!("{t}: {} has no route", c.name));
            for w in tr.points.windows(2) {
                let mid = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0, (w[0].2 + w[1].2) / 2.0);
                let tray = p.services.elec.iter().any(|r| r.section.domain == Domain::CableTray && on(r, mid));
                assert!(tray, "{t}: {} leaves the tray between {:?} and {:?}", c.name, w[0], w[1]);
            }
            if c.board.0 == c.devices[0].0 { within += 1 } else { upper += 1 }
        }
    }
    assert!(upper > 0 && within > 0, "{upper} feeders to other storeys, {within} on their own");
}

/// Cable traces in 3D are off unless asked; asked, each circuit gets one from its board's
/// connector along the carriers to a device connector, every vertex on a power run.
#[test]
fn traces_follow_the_carriers_from_the_board() {
    let (_, house) = &projects()[0];
    assert!(house.services.traces.is_empty(), "traces on by default");
    let p = build_project(&parse_spec(&json!({"typology": "house", "floors": 2, "services": {"traces": true}})).unwrap()).unwrap();
    let sv = &p.services;
    assert_eq!(sv.circuits, house.services.circuits, "traces change the circuits");
    assert_eq!(sv.traces.len(), sv.circuits.len());
    let on_run = |q: (f64, f64, f64)| {
        sv.elec.iter().any(|r| r.points.windows(2).any(|w| {
            let (a, b) = (w[0], w[1]);
            let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
            let l2 = d.0 * d.0 + d.1 * d.1 + d.2 * d.2;
            let s = if l2 > 0.0 { (((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1 + (q.2 - a.2) * d.2) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let e = (a.0 + d.0 * s - q.0, a.1 + d.1 * s - q.1, a.2 + d.2 * s - q.2);
            (e.0 * e.0 + e.1 * e.1 + e.2 * e.2).sqrt() < 5e-3
        }))
    };
    let port = |k: usize, i: usize, n: &str| {
        let st = &p.storeys[k];
        svc_ports(&st.layout.fixtures[i]).into_iter().find(|c| c.name == n).map(|c| (c.at.0, c.at.1, st.elevation + c.at.2)).unwrap()
    };
    let near = |a: (f64, f64, f64), b: (f64, f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt() < 5e-3;
    for tr in &sv.traces {
        let c = &sv.circuits[tr.circuit];
        assert!(near(tr.points[0], port(c.board.0, c.board.1, "Main")), "{} trace starts off the board", c.name);
        let end = *tr.points.last().unwrap();
        assert!(c.devices.iter().any(|d| near(end, port(d.0, d.1, d.2))), "{} trace ends off its devices", c.name);
        for q in &tr.points {
            assert!(on_run(*q), "{} trace leaves the carriers at {q:?}", c.name);
        }
        let len: f64 = tr.points.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2) + (w[1].2 - w[0].2).powi(2)).sqrt()).sum();
        assert!(len <= c.length + 1e-6, "{} trace {len} m longer than the route {} m", c.name, c.length);
    }
}

/// services.elec.zone_reach: a school or office room far from its floor board is served from a
/// sub-board fed by that floor board; housing keeps its unit boards and gets none.
#[test]
fn far_rooms_hang_on_a_sub_board_of_their_floor_board() {
    for (t, p) in projects() {
        let sv = &p.services;
        let zones: Vec<_> = sv.boards.iter().filter(|b| b.label.starts_with("SDB")).collect();
        if housing(t) {
            assert!(zones.is_empty(), "{t}: housing gets no sub-board");
            continue;
        }
        assert!(!zones.is_empty(), "{t}: a long floor gets a sub-board");
        for z in &zones {
            let parent = z.parent.unwrap_or_else(|| panic!("{t}: {} has no feed", z.label));
            assert_eq!(parent.0, z.at.0, "{t}: {} is fed on its own storey", z.label);
            assert!(sv.circuits.iter().any(|c| c.board == z.at && c.use_ != CircuitUse::Feeder), "{t}: {} serves a final circuit", z.label);
            assert!(sv.circuits.iter().any(|c| c.board == parent && c.use_ == CircuitUse::Feeder && c.devices[0] == (z.at.0, z.at.1, "Main")), "{t}: {} has its feeder", z.label);
        }
    }
}

/// A room side walled only in part (a lobby open to the corridor) gets no wall device on its
/// bare stretch: every socket, switch and board has the wall it hangs on.
#[test]
fn wall_devices_sit_on_a_wall() {
    let lobby = |area: f64| {
        json!({"typology": "office", "floors": 2, "services": true,
               "rooms": [{"kind": "office", "area": 30, "count": 4}, {"kind": "wc", "area": 4, "count": 2}],
               "ground_rooms": [{"kind": "lobby", "area": area}, {"kind": "office", "area": 30, "count": 3},
                                {"kind": "wc", "area": 4, "count": 2}]})
    };
    let mut briefs = briefs();
    briefs.extend([lobby(40.0), lobby(60.0), lobby(120.0)]);
    briefs.push(json!({"typology": "office", "floors": 1, "services": true,
                       "rooms": [{"kind": "lobby", "area": 60}, {"kind": "kitchen", "area": 25},
                                 {"kind": "storage", "area": 10}, {"kind": "wc", "area": 4, "count": 2}]}));
    for b in briefs {
        let p = build_project(&parse_spec(&b).unwrap()).unwrap();
        for (k, st) in p.storeys.iter().enumerate() {
            let l = &st.layout;
            for f in &l.fixtures {
                if !matches!(f.family, "Socket Outlet" | "Light Switch" | "Distribution Board") {
                    continue;
                }
                let Some(w) = f.wall else { panic!("{b}: storey {k} {} at {:?} has no wall", f.family, f.at) };
                let wl = &l.walls[w];
                let (dx, dy) = (wl.b.0 - wl.a.0, wl.b.1 - wl.a.1);
                let t = ((f.at.0 - wl.a.0) * dx + (f.at.1 - wl.a.1) * dy) / (dx * dx + dy * dy);
                assert!((-1e-6..=1.0 + 1e-6).contains(&t), "{b}: storey {k} {} at {:?} past its wall", f.family, f.at);
            }
        }
    }
}
