// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What carries cables: a conduit while the cables fill it no more than the limit of the table,
//! above the largest conduit a cable tray. The table holds typical sizes and a usual limit, not
//! the figures of one norm; whoever sizes by it says so.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ddc_geom::mep::{Domain, Section, Shape, SystemKind};

use super::cable::{CableInput, CableRules};
use super::circuit::{shortest_tree, CircuitKind, CircuitSpec};
use crate::{Error, Model};

#[derive(serde::Deserialize)]
struct Table {
    /// Cables take at most this part of the inside of a conduit or tray.
    fill: f64,
    /// (outside, inside) diameter, mm.
    conduit_mm: Vec<(f64, f64)>,
    /// (width, side height), mm.
    tray_mm: Vec<(f64, f64)>,
    /// (conductor section, mm2; outside diameter of the cable with 3 and with 5 cores, mm).
    cable_od_mm: Vec<(f64, f64, f64)>,
}

fn table() -> &'static Table {
    static T: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../../data/route_rules.json")).expect("route_rules.json is valid");
        serde_json::from_value(all["cables"].clone()).expect("route_rules.json holds the cable table")
    })
}

/// The part of the inside cables may take.
pub fn cable_fill_limit() -> f64 {
    table().fill
}

/// Outside diameter of the largest conduit before a tray takes over, m.
pub(super) fn largest_conduit() -> f64 {
    table().conduit_mm.last().map_or(0.032, |c| c.0 / 1000.0)
}

/// Space a cable takes, mm2; a section past the table counts as the largest of it, grown in
/// proportion.
pub(super) fn cable_area(section: f64, poles: u32) -> f64 {
    let t = &table().cable_od_mm;
    let row = t.iter().find(|r| r.0 + 1e-9 >= section).or(t.last());
    let Some(r) = row else { return 0.0 };
    let od = if poles > 1 { r.2 } else { r.1 };
    std::f64::consts::PI * od * od / 4.0 * (section / r.0).max(1.0)
}

/// The conduit or tray for cables that take `area` mm2 together.
pub(super) fn carrier(area: f64) -> Section {
    let t = table();
    let round = |id: f64| std::f64::consts::PI * id * id / 4.0;
    if let Some(c) = t.conduit_mm.iter().find(|c| area <= t.fill * round(c.1) + 1e-6) {
        return Section::new(Domain::Conduit, Shape::Round { d: c.0 / 1000.0 });
    }
    let (w, h) = t
        .tray_mm
        .iter()
        .copied()
        .find(|s| area <= t.fill * s.0 * s.1 + 1e-6)
        .unwrap_or_else(|| {
            // wider than the table: by whole 100 mm at its greatest height
            let h = t.tray_mm.last().map_or(100.0, |s| s.1);
            ((area / (t.fill * h) / 100.0).ceil() * 100.0, h)
        });
    Section::new(Domain::CableTray, Shape::Rect { w: w / 1000.0, h: h / 1000.0 })
}

/// Clear area inside a conduit or tray, mm2.
fn inside(s: &Section) -> f64 {
    match s.shape {
        Shape::Round { d } => {
            let d = d * 1000.0;
            let id = table().conduit_mm.iter().find(|c| (c.0 - d).abs() < 0.5).map_or(0.86 * d, |c| c.1);
            std::f64::consts::PI * id * id / 4.0
        }
        Shape::Rect { w, h } | Shape::Oval { w, h } => w * h * 1e6,
    }
}

/// Cables side by side a feeder is split into at most.
const MOST_PARALLEL: u32 = 20;

/// Breakers above the list of the rules, A: the preferred numbers of the R10 series.
const LARGE_BREAKERS: [f64; 13] =
    [315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3200.0, 4000.0, 5000.0];

/// Space of the cables that feed a board of `load` W: five cores, three phases, 400 V; one cable,
/// or the fewest equal ones in parallel on a tray. One breaker protects them all, so together
/// they carry its rating, not only the load. An error when they do not.
pub(super) fn feeder_area(m: &Model, load: f64) -> Result<f64, Error> {
    let f = feeder(m, load)?;
    Ok(f64::from(f.cables) * cable_area(f.section, 3))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FeederCables {
    cables: u32,
    section: f64,
    breaker: f64,
    /// What one cable carries as laid, A.
    amps: f64,
}

fn feeder(m: &Model, load: f64) -> Result<FeederCables, Error> {
    let spec = CircuitSpec::new(0, CircuitKind::Power, vec![]);
    let rules = m.cable_rules()?;
    let want = CableInput {
        kind: CircuitKind::Power,
        standard: m.elec_standard()?,
        voltage: 400.0,
        poles: 3,
        load,
        cos_phi: spec.cos_phi,
        material: spec.conductor,
        length: 30.0,
        breaker: spec.breaker,
        section: spec.cable,
        laying: spec.laying,
        ambient_c: spec.ambient_c,
        beside: None,
        grouped: 1,
        max_drop: None,
        measured_drop: None,
    };
    let load = load.max(1.0);
    let amps = CableRules::current(want.poles, want.voltage, want.cos_phi, load);
    let breaker = rules.breakers.iter().chain(&LARGE_BREAKERS).copied().find(|b| *b + 1e-9 >= amps);
    (1..=MOST_PARALLEL)
        .find_map(|n| {
            let laying = if n == 1 { want.laying.clone() } else { "tray".into() };
            let part = CableInput { load: load / f64::from(n), grouped: n, laying, ..want.clone() };
            let breaker = breaker?;
            let (section, _) = rules.section_for(&part, breaker / f64::from(n))?;
            let amps = rules.derated(&CableInput { section, ..part }).ok()?;
            Some(FeederCables { cables: n, section, breaker, amps })
        })
        .ok_or_else(|| {
            Error::Invalid(format!(
                "no cable for the feeder of a board of {:.0} kW: {MOST_PARALLEL} in parallel do not carry it; \
                 split the load between boards or use a busbar",
                load / 1000.0
            ))
        })
}

/// The cables of a network to plan: which circuit each target hangs on, and the space of each.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Cabling {
    /// By target; None is the board the circuits come from.
    pub of: Vec<Option<usize>>,
    pub areas: Vec<f64>,
    /// Feeders between the board and the riser.
    pub feeder: f64,
    /// Feeders in the riser.
    pub riser: f64,
}

impl Cabling {
    /// Everything at once: no piece carries more.
    pub fn all(&self) -> f64 {
        self.areas.iter().sum::<f64>() + self.feeder
    }

    /// The most a riser carries: where the board and the main leave it at two places, the
    /// circuits of the storey pass between them beside the feeders.
    pub fn in_riser(&self) -> f64 {
        self.areas.iter().sum::<f64>() + self.riser
    }

    /// What passes a piece of the tree with the targets `down` beyond it: the circuits that
    /// serve them, or, with the board itself beyond, its feeder and the circuits serving others.
    pub fn carried(&self, down: &[usize]) -> f64 {
        let beyond: BTreeSet<usize> = down.iter().copied().collect();
        let board = beyond.iter().any(|t| self.of[*t].is_none());
        let circuits: BTreeSet<usize> =
            (0..self.of.len()).filter(|t| beyond.contains(t) != board).filter_map(|t| self.of[t]).collect();
        circuits.iter().map(|c| self.areas[*c]).sum::<f64>() + if board { self.feeder } else { 0.0 }
    }
}

/// A piece of conduit or tray with cables in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CableFill {
    pub run: i64,
    pub domain: Domain,
    /// Circuits and feeders that pass.
    pub cables: usize,
    /// Part of the inside they take.
    pub fill: f64,
}

/// The cables in the conduits and trays of a model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CableFills {
    pub runs: Vec<CableFill>,
    /// Boards no cable feeds, with the reason: their feeder is in no run.
    pub no_feeder: Vec<(i64, String)>,
    /// The circuits in a conduit or tray filled past the limit: (circuit, that piece).
    pub over: Vec<(i64, CableFill)>,
}

impl Model {
    /// How full the conduits and trays are: each circuit followed from its board to its devices
    /// along the built network, and the feeder of each board from the lowest board of its network.
    pub fn mep_cable_fill(&self) -> Result<CableFills, Error> {
        let mut out = CableFills::default();
        let circuits = self.circuits(None)?;
        let height: HashMap<i64, f64> = self.level_list()?.into_iter().map(|l| (l.0, l.2)).collect();
        for sys in self.mep_systems()?.into_iter().filter(|s| s.kind == SystemKind::Power) {
            let net = self.mep_network(Some(sys.id))?;
            let mut adj: Vec<Vec<(usize, f64)>> = vec![vec![]; net.nodes.len()];
            let mut edge: HashMap<(usize, usize), usize> = HashMap::new();
            for (i, &(_, a, b)) in net.edges.iter().enumerate() {
                let (p, q) = (net.nodes[a].at, net.nodes[b].at);
                let l = ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2)).sqrt();
                adj[a].push((b, l));
                adj[b].push((a, l));
                edge.insert((a.min(b), a.max(b)), i);
            }
            let at: HashMap<(i64, &str), usize> = net
                .nodes
                .iter()
                .enumerate()
                .filter_map(|(i, n)| n.port.as_ref().map(|p| ((p.0, p.1.as_str()), i)))
                .collect();
            let mut boards: BTreeMap<i64, (usize, f64)> = BTreeMap::new();
            for (i, n) in net.nodes.iter().enumerate() {
                let Some((comp, _)) = &n.port else { continue };
                let mut own = circuits.iter().filter(|c| c.spec.panel == *comp).peekable();
                if own.peek().is_none() {
                    continue;
                }
                let mut load = 0.0;
                for d in own.flat_map(|c| &c.spec.devices) {
                    load += match d.load {
                        Some(w) => w,
                        None => self.mep_port_flow(d.comp, &d.connector)?,
                    };
                }
                boards.insert(*comp, (i, load));
            }
            // (cables, their space) by edge
            let mut full: Vec<(usize, f64)> = vec![(0, 0.0); net.edges.len()];
            let mut through: Vec<Vec<i64>> = vec![vec![]; net.edges.len()];
            let mut lay = |root: usize, ends: &[usize], area: f64, circuit: Option<i64>| {
                let parent = shortest_tree(&adj, root);
                let mut used = BTreeSet::new();
                for e in ends {
                    let mut n = *e;
                    while let Some((p, _)) = parent[n] {
                        used.extend(edge.get(&(p.min(n), p.max(n))).copied());
                        n = p;
                    }
                }
                for e in used {
                    full[e].0 += 1;
                    full[e].1 += area;
                    through[e].extend(circuit);
                }
            };
            for c in &circuits {
                let Some((root, _)) = boards.get(&c.spec.panel) else { continue };
                let ends: Vec<usize> =
                    c.spec.devices.iter().filter_map(|d| at.get(&(d.comp, d.connector.as_str())).copied()).collect();
                lay(*root, &ends, cable_area(c.spec.cable, c.spec.poles), Some(c.id));
            }
            let mut order = vec![];
            for (comp, b) in &boards {
                let q = "SELECT level FROM comp WHERE id=?1";
                let l: i64 = self.db.query_row(q, [comp], |r| r.get(0))?;
                order.push((height.get(&l).copied().unwrap_or(0.0), *comp, *b));
            }
            order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if let Some((first, rest)) = order.split_first() {
                for (_, board, (node, load)) in rest {
                    match feeder_area(self, *load) {
                        Ok(area) => lay(first.2 .0, &[*node], area, None),
                        Err(Error::Invalid(why)) => out.no_feeder.push((*board, why)),
                        Err(e) => return Err(e),
                    }
                }
            }
            for (i, (run, ..)) in net.edges.iter().enumerate() {
                if full[i].0 > 0 {
                    let s = self.mep_run(*run)?.section;
                    let f = CableFill { run: *run, domain: s.domain, cables: full[i].0, fill: full[i].1 / inside(&s) };
                    if f.fill > cable_fill_limit() + 1e-6 {
                        out.over.extend(through[i].iter().map(|c| (*c, f)));
                    }
                    out.runs.push(f);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_carrier_is_filled_past_the_limit() {
        for n in 1..=400 {
            let area = n as f64 * cable_area(2.5, 1);
            let s = carrier(area);
            assert!(area <= cable_fill_limit() * inside(&s) + 1e-6, "{n} cables in {s:?}");
            assert_eq!(s.domain == Domain::Conduit, n <= 3, "{n} cables: {s:?}");
        }
    }

    #[test]
    fn a_feeder_has_a_real_section_or_none_is_assumed() {
        let mut m = Model::open(":memory:").unwrap();
        for std in [crate::Standard::Iec, crate::Standard::Pue] {
            m.set_elec_standard(std).unwrap();
            // 5 kW: 8.5 A, a 10 A breaker, 2.5 mm2, one conduit
            let small = feeder_area(&m, 5_000.0).unwrap();
            assert_eq!(small, cable_area(2.5, 3), "{std:?}");
            assert_eq!(carrier(small).domain, Domain::Conduit, "{std:?}");
            // 186 kW at cos 0.85: 316 A, so a breaker of 400 A: the cables hold that, not the load
            assert_eq!(feeder(&m, 186_000.0).unwrap().breaker, 400.0, "{std:?}");
            for kw in [40.0, 100.0, 140.0, 186.0, 300.0, 500.0] {
                let f = feeder(&m, kw * 1000.0).unwrap();
                assert!(f64::from(f.cables) * f.amps + 1e-6 >= f.breaker, "{std:?} {kw} kW: {f:?}");
            }
            let why = feeder_area(&m, 5_000_000.0).unwrap_err().to_string();
            assert!(why.contains("5000 kW") && why.contains("feeder"), "{why}");
        }
    }

    #[test]
    fn a_piece_carries_the_circuits_that_pass_it() {
        // board, two devices of circuit 0, one of circuit 1
        let c = Cabling { of: vec![None, Some(0), Some(0), Some(1)], areas: vec![10.0, 100.0], feeder: 1000.0, riser: 0.0 };
        assert_eq!(c.carried(&[1]), 10.0);
        assert_eq!(c.carried(&[1, 2]), 10.0);
        assert_eq!(c.carried(&[2, 3]), 110.0);
        // the board beyond: its feeder, and the circuits with a device on this side
        assert_eq!(c.carried(&[0]), 1110.0);
        assert_eq!(c.carried(&[0, 1]), 1110.0);
        assert_eq!(c.carried(&[0, 1, 2]), 1100.0);
        assert_eq!(c.carried(&[0, 1, 2, 3]), 1000.0);
    }
}
