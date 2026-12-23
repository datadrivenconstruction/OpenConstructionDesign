// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which circuits of the model share their runs (`ddc_geom::cable_group`) and what that does to a
//! circuit. A circuit is judged at its breaker rating, its neighbours by the heat of their own
//! section at their design current (at their rating where no load is known).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ddc_geom::ampacity::{self, Cable, Laying, Metal};
use ddc_geom::cable_group::{Carrier, Graph, Route, Runs, Stretch, Together, Tree};
use ddc_geom::math::{v3, V3};
use ddc_geom::mep::{Domain, Shape};

use super::circuit::input;
use super::{read_run, CableRules, CircuitSpec, Conductor, MepBuild, RunSpec, Standard};
use crate::{Error, Model};

/// Per circuit id the groups its cable runs in.
pub(crate) type Groups = HashMap<i64, Vec<Together>>;

/// Circuits between two words to the caller that waits.
const TOLD: usize = 256;

#[cfg(test)]
thread_local! {
    /// Shortest-path trees built on this thread.
    pub(super) static TREES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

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

/// `s` where its cable carries least: as stored, or beside one of the groups it runs in.
pub fn as_routed(rules: &CableRules, standard: Standard, s: &CircuitSpec, together: &[Together]) -> CircuitSpec {
    let holds = |c: &CircuitSpec| rules.derated(&input(standard, c, 0.0, 0.0, None)).ok();
    let mut best = CircuitSpec { beside: None, ..s.clone() };
    let Some(mut least) = holds(&best) else { return best };
    for t in together {
        let mut c = CircuitSpec { beside: Some(*t), ..s.clone() };
        match t.laying {
            Laying::Surface => c.laying = "tray".into(),
            Laying::Conduit => c.laying = "conduit_wall".into(),
            Laying::Ground => {}
        }
        if let Some(a) = holds(&c).filter(|a| *a <= least) {
            (best, least) = (c, a);
        }
    }
    best
}

/// Heat, W/m, the circuit gives off beside others while it takes `load` W.
fn gives_off(s: &CircuitSpec, load: f64) -> f64 {
    let amps = CableRules::current(s.poles, s.voltage, s.cos_phi, load);
    let amps = if amps > 0.0 { amps.min(s.breaker) } else { s.breaker };
    let c = Cable {
        metal: match s.conductor {
            Conductor::Cu => Metal::Copper,
            Conductor::Al => Metal::Aluminium,
        },
        section: s.cable,
        loaded: loaded(s),
        laying: Laying::Conduit,
        ambient_c: s.ambient_c,
        grouped: 1,
    };
    ampacity::loss(&c, amps)
}

fn loaded(s: &CircuitSpec) -> u32 {
    if s.poles == 3 {
        3
    } else {
        2
    }
}

/// Stops the work of a caller that no longer waits.
fn waited_for() -> Result<(), Error> {
    if ddc_geom::cancel::requested() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// The shortest-path trees of the carriers of some systems, one per system and board.
struct Ways<'g> {
    graphs: &'g HashMap<i64, Graph>,
    trees: HashMap<(i64, i64), Option<Tree<'g>>>,
}

impl<'g> Ways<'g> {
    fn new(graphs: &'g HashMap<i64, Graph>) -> Self {
        Ways { graphs, trees: HashMap::new() }
    }

    fn of(&mut self, m: &Model, system: i64, panel: i64) -> Result<Option<&Tree<'g>>, Error> {
        let graphs = self.graphs;
        let tree = match self.trees.entry((system, panel)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let ports = m.component_ports(Some(panel))?;
                let main = ports.iter().find(|p| matches!(p.domain, Domain::Conduit | Domain::CableTray));
                let tree = graphs.get(&system).zip(main).map(|(g, p)| g.tree(pv(p.at)));
                #[cfg(test)]
                TREES.set(TREES.get() + usize::from(tree.is_some()));
                e.insert(tree)
            }
        };
        Ok(tree.as_ref())
    }
}

/// Routes, loads and heat of circuits, in step.
#[derive(Default)]
struct Laid {
    routes: Vec<Route>,
    watts: Vec<f64>,
}

impl Model {
    /// The groups of every routed circuit, worked out once per model state.
    pub(crate) fn circuit_groups(&self) -> Result<Arc<Groups>, Error> {
        let (kept, key) = self.groups_at()?;
        if let Some(g) = kept {
            return Ok(g);
        }
        let rules = self.cable_rules()?;
        let circuits = self.circuits(None)?;
        let graphs = self.carrier_graphs(circuits.iter().filter_map(|c| c.spec.system))?;
        let mut ways = Ways::new(&graphs);
        let tick = crate::tick::current();
        let mut ids = vec![];
        let mut laid = Laid::default();
        for (n, c) in circuits.iter().enumerate() {
            waited_for()?;
            if let Some(t) = tick.as_ref().filter(|_| n % TOLD == 0) {
                t("circuits", n as u64, circuits.len() as u64);
            }
            let Some(sys) = c.spec.system else { continue };
            let (stretches, _) = self.cable_pieces(ways.of(self, sys, c.spec.panel)?, &c.spec)?;
            ids.push(c.id);
            self.lay(&rules, &c.spec, stretches, &mut laid)?;
        }
        let together = Runs::new(&laid.routes).together(&laid.watts);
        waited_for()?;
        let groups: Arc<Groups> = Arc::new(ids.into_iter().zip(together).collect());
        self.groups_keep(key, groups.clone());
        Ok(groups)
    }

    fn carrier_graphs(&self, systems: impl Iterator<Item = i64>) -> Result<HashMap<i64, Graph>, Error> {
        let mut graphs = HashMap::new();
        for sys in systems {
            if let std::collections::hash_map::Entry::Vacant(e) = graphs.entry(sys) {
                let mut carriers = vec![];
                for run in self.mep_runs(Some(sys))? {
                    carriers.extend(carrier(&read_run(&self.db, run)?));
                }
                e.insert(Graph::new(&carriers));
            }
        }
        Ok(graphs)
    }

    /// The pieces of carrier from the panel to the devices, and the longest way to one of them, m.
    fn cable_pieces(&self, tree: Option<&Tree>, s: &CircuitSpec) -> Result<(Vec<Stretch>, f64), Error> {
        let Some(tree) = tree else { return Ok((vec![], 0.0)) };
        let mut at = vec![];
        for d in &s.devices {
            at.extend(self.component_ports(Some(d.comp))?.iter().filter(|p| p.name == d.connector).map(|p| pv(p.at)));
        }
        let far = at.iter().map(|&p| tree.route(&[p]).iter().map(|s| (s.b - s.a).len()).sum::<f64>()).fold(0.0, f64::max);
        Ok((tree.route(&at), far))
    }

    /// Adds a circuit to `laid`; its load, W.
    fn lay(&self, rules: &CableRules, s: &CircuitSpec, stretches: Vec<Stretch>, laid: &mut Laid) -> Result<f64, Error> {
        let mut load = 0.0;
        for d in &s.devices {
            load += self.device_load(d)?;
        }
        let ground = rules.thermal_laying(&s.laying) == Some(Laying::Ground);
        laid.routes.push(Route { stretches, ambient_c: s.ambient_c, loaded: loaded(s), ground });
        laid.watts.push(gives_off(s, load));
        Ok(load)
    }

    /// Raises the sections of planned circuits for the circuits that share their runs, those of
    /// the plan and those that stand already. Only planned cables change and the breakers stand.
    /// A section a step at a time until every planned cable holds: neighbours only get cooler as
    /// they get thicker, so this ends within as many rounds as there are sections. A circuit no
    /// section holds in the crowd grows too, to heat its neighbours less; its check says so.
    /// One no section holds even alone stays.
    pub(super) fn size_planned(&self, build: &mut MepBuild) -> Result<(), Error> {
        let rules = self.cable_rules()?;
        let standard = self.elec_standard()?;
        let mut laid = Laid::default();
        // circuits that stand, less the devices the plan takes over
        let taken: HashSet<(i64, &str)> = build.circuits.iter().flat_map(|c| c.1.devices.iter().map(|d| (d.comp, d.connector.as_str()))).collect();
        let standing = self.circuits(None)?;
        let graphs = self.carrier_graphs(standing.iter().filter_map(|c| c.spec.system))?;
        let mut ways = Ways::new(&graphs);
        for c in &standing {
            waited_for()?;
            let Some(sys) = c.spec.system else { continue };
            let mut s = c.spec.clone();
            s.devices.retain(|d| !taken.contains(&(d.comp, d.connector.as_str())));
            if s.devices.is_empty() {
                continue;
            }
            let (stretches, _) = self.cable_pieces(ways.of(self, sys, s.panel)?, &s)?;
            self.lay(&rules, &s, stretches, &mut laid)?;
        }
        drop(taken);
        let first = laid.routes.len();
        let carriers: Vec<Carrier> = build.runs.iter().filter_map(|r| carrier(&r.1)).collect();
        // the plan is one network, whatever system each circuit of it goes to
        let planned = HashMap::from([(0, Graph::new(&carriers))]);
        let mut ways = Ways::new(&planned);
        let mut loads = vec![];
        for (_, s) in &mut build.circuits {
            waited_for()?;
            let (stretches, far) = self.cable_pieces(ways.of(self, 0, s.panel)?, s)?;
            let load = self.lay(&rules, s, stretches, &mut laid)?;
            // the drop first, as if alone
            let length = rules.cable_length(&s.laying, far).unwrap_or(far);
            if let Some(z) = rules.size_from(&input(standard, s, load, length, None), s.breaker) {
                s.cable = s.cable.max(z.section);
            }
            if let Some(w) = laid.watts.last_mut() {
                *w = gives_off(s, load);
            }
            loads.push(load);
        }
        let runs = Runs::new(&laid.routes);
        for _ in 0..=rules.sections.len() {
            let together = runs.together(&laid.watts);
            waited_for()?;
            let mut grown = false;
            for (k, (_, s)) in build.circuits.iter_mut().enumerate() {
                let eff = as_routed(&rules, standard, s, &together[first + k]);
                let want = input(standard, &eff, 0.0, 0.0, None);
                let alone = input(standard, s, 0.0, 0.0, None);
                if rules.derated(&want).is_ok_and(|a| a + 1e-9 >= s.breaker) || rules.size_from(&alone, s.breaker).is_none() {
                    continue;
                }
                if let Some(&up) = rules.sections.iter().find(|x| **x > s.cable + 1e-9) {
                    s.cable = up;
                    laid.watts[first + k] = gives_off(s, loads[k]);
                    grown = true;
                }
            }
            if !grown {
                break;
            }
        }
        Ok(())
    }
}
