// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which circuits of the model share their runs (`ddc_geom::cable_group`) and what that does to a
//! circuit: the check judges every cable as it runs, and planned circuits are sized so.

use std::collections::HashMap;
use std::sync::Arc;

use ddc_geom::ampacity::{Laying, MOST_CIRCUITS};
use ddc_geom::cable_group::{self, Carrier, Graph, Route, Stretch, Together};
use ddc_geom::math::{v3, V3};
use ddc_geom::mep::{Domain, Shape};

use super::circuit::input;
use super::{read_run, CableRules, CircuitSpec, MepBuild, RunSpec, Standard};
use crate::{Error, Model};

/// Per circuit id the groups its cable runs in.
pub(crate) type Groups = HashMap<i64, Vec<Together>>;

fn pv(p: (f64, f64, f64)) -> V3 {
    v3(p.0, p.1, p.2)
}

fn carrier(r: &RunSpec) -> Option<Carrier> {
    let tray = match r.section.domain {
        Domain::CableTray => true,
        Domain::Conduit => false,
        _ => return None,
    };
    let (width, height) = match r.section.shape {
        Shape::Round { d } => (d, d),
        Shape::Rect { w, h } | Shape::Oval { w, h } => (w, h),
    };
    Some(Carrier { points: r.points.iter().map(|&p| pv(p)).collect(), width, height, tray })
}

/// `s` where its cable carries least: as stored, or in one of the groups it runs in. A group past
/// the thermal model counts as its largest.
pub fn as_routed(rules: &CableRules, standard: Standard, s: &CircuitSpec, together: &[Together]) -> CircuitSpec {
    let holds = |c: &CircuitSpec| rules.derated(&input(standard, c, 0.0, 0.0, None)).ok();
    let mut best = s.clone();
    let Some(mut least) = holds(s) else { return best };
    for t in together {
        let mut c = s.clone();
        match t.laying {
            Laying::Surface => c.laying = "tray".into(),
            Laying::Conduit => c.laying = "conduit_wall".into(),
            Laying::Ground => {}
        }
        c.grouped = t.circuits.min(MOST_CIRCUITS).max(s.grouped);
        if let Some(a) = holds(&c).filter(|a| *a < least) {
            (best, least) = (c, a);
        }
    }
    best
}

impl Model {
    /// The groups of every routed circuit, worked out once per model state.
    pub(crate) fn circuit_groups(&self) -> Result<Arc<Groups>, Error> {
        let (kept, key) = self.groups_at()?;
        if let Some(g) = kept {
            return Ok(g);
        }
        let rules = self.cable_rules()?;
        let mut graphs: HashMap<i64, Graph> = HashMap::new();
        let mut ids = vec![];
        let mut routes = vec![];
        for c in self.circuits(None)? {
            let s = &c.spec;
            let Some(sys) = s.system else { continue };
            if let std::collections::hash_map::Entry::Vacant(e) = graphs.entry(sys) {
                let mut carriers = vec![];
                for run in self.mep_runs(Some(sys))? {
                    carriers.extend(carrier(&read_run(&self.db, run)?));
                }
                e.insert(Graph::new(&carriers));
            }
            let devices: Vec<(i64, &str)> = s.devices.iter().map(|d| (d.comp, d.connector.as_str())).collect();
            let stretches = self.cable_pieces(&graphs[&sys], s.panel, &devices)?.0;
            ids.push(c.id);
            routes.push(route_of(&rules, s, stretches));
        }
        let groups: Arc<Groups> = Arc::new(ids.into_iter().zip(cable_group::together(&routes)).collect());
        self.groups_keep(key, groups.clone());
        Ok(groups)
    }

    /// The pieces of carrier from the panel to the devices, and the longest way to one of them, m.
    fn cable_pieces(&self, graph: &Graph, panel: i64, devices: &[(i64, &str)]) -> Result<(Vec<Stretch>, f64), Error> {
        let mut at = vec![];
        for &(comp, connector) in devices {
            at.extend(self.component_ports(Some(comp))?.iter().filter(|p| p.name == connector).map(|p| pv(p.at)));
        }
        let ports = self.component_ports(Some(panel))?;
        let Some(main) = ports.iter().find(|p| matches!(p.domain, Domain::Conduit | Domain::CableTray)) else {
            return Ok((vec![], 0.0));
        };
        let tree = graph.tree(pv(main.at));
        let far = at.iter().map(|&p| tree.route(&[p]).iter().map(|s| (s.b - s.a).len()).sum::<f64>()).fold(0.0, f64::max);
        Ok((tree.route(&at), far))
    }

    /// Raises the sections of planned circuits for the circuits of the plan that share their runs.
    /// The breakers stand. A circuit no section holds stays, and its check says so.
    pub(super) fn size_planned(&self, build: &mut MepBuild) -> Result<(), Error> {
        let rules = self.cable_rules()?;
        let standard = self.elec_standard()?;
        let carriers: Vec<Carrier> = build.runs.iter().filter_map(|r| carrier(&r.1)).collect();
        let graph = Graph::new(&carriers);
        let mut routes = vec![];
        let mut measured = vec![];
        for (_, s) in &build.circuits {
            let devices: Vec<(i64, &str)> = s.devices.iter().map(|d| (d.comp, d.connector.as_str())).collect();
            let (stretches, far) = self.cable_pieces(&graph, s.panel, &devices)?;
            let mut load = 0.0;
            for d in &s.devices {
                load += match d.load {
                    Some(l) => l,
                    None => self.mep_port_flow(d.comp, &d.connector)?,
                };
            }
            measured.push((load, rules.cable_length(&s.laying, far).unwrap_or(far)));
            routes.push(route_of(&rules, s, stretches));
        }
        let groups = cable_group::together(&routes);
        for ((_, s), (together, (load, length))) in build.circuits.iter_mut().zip(groups.iter().zip(measured)) {
            if together.is_empty() {
                continue;
            }
            let eff = as_routed(&rules, standard, s, together);
            if let Some(z) = rules.size_from(&input(standard, &eff, load, length, None), s.breaker) {
                s.cable = s.cable.max(z.section);
            }
        }
        Ok(())
    }
}

fn route_of(rules: &CableRules, s: &CircuitSpec, stretches: Vec<Stretch>) -> Route {
    Route {
        stretches,
        ambient_c: s.ambient_c,
        loaded: if s.poles == 3 { 3 } else { 2 },
        ground: rules.thermal_laying(&s.laying) == Some(Laying::Ground),
    }
}
