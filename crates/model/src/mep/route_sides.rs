// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which connectors a route takes when none are named. A supply duct feeds inlets only, an
//! extract duct collects from outlets only, and a flow pipe and a return pipe stay two networks.

use std::collections::HashMap;

use ddc_geom::component::{Connector, Family, Lod, PortSide};
use ddc_geom::mep::SystemKind;

use super::{invalid, NetReq, RouteFrom};
use crate::{Error, Model};

/// Kinds that run in two pipes, a flow and a return, under one system kind.
fn two_pipe(kind: SystemKind) -> bool {
    matches!(kind, SystemKind::Heating | SystemKind::ChilledWater)
}

/// The side every target of an air network is on.
fn air_side(kind: SystemKind) -> Option<PortSide> {
    match kind {
        SystemKind::SupplyAir => Some(PortSide::Inlet),
        SystemKind::ReturnAir | SystemKind::ExhaustAir => Some(PortSide::Outlet),
        _ => None,
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Connectors of the library family this one is a copy of.
fn library_connectors(fam: &Family) -> Vec<Connector> {
    if fam.meta.uid.is_none() {
        return vec![];
    }
    #[cfg(test)]
    PARSED.with(|c| c.set(c.get() + 1));
    crate::components::library_source(&fam.name)
        .and_then(|s| Family::parse(s).ok())
        .filter(|l| l.meta.uid == fam.meta.uid)
        .map_or(vec![], |l| l.connectors)
}

/// Sides as the families declare them, each component read once.
struct Sides<'a> {
    m: &'a Model,
    seen: HashMap<i64, HashMap<String, Option<PortSide>>>,
}

impl<'a> Sides<'a> {
    fn new(m: &'a Model) -> Self {
        Sides { m, seen: HashMap::new() }
    }

    fn of(&mut self, comp: i64, connector: &str) -> Result<Option<PortSide>, Error> {
        if !self.seen.contains_key(&comp) {
            let (fam, _, _) = self.m.component_built(comp, Lod::Coarse)?;
            let mut all: HashMap<String, Option<PortSide>> =
                fam.connectors.iter().map(|c| (c.name.clone(), c.side)).collect();
            if !all.is_empty() && all.values().all(Option::is_none) {
                // a project may hold a library family from before connectors had sides
                for c in library_connectors(&fam) {
                    if let Some(side) = all.get_mut(&c.name) {
                        *side = c.side;
                    }
                }
            }
            self.seen.insert(comp, all);
        }
        Ok(self.seen.get(&comp).and_then(|s| s.get(connector).copied()).flatten())
    }

    /// The one side of all these connectors that declare one; None when none does or they differ.
    fn common(&mut self, ports: &[(i64, String)]) -> Result<Option<PortSide>, Error> {
        let mut found = None;
        for (c, n) in ports {
            match (self.of(*c, n)?, found) {
                (Some(a), Some(b)) if a != b => return Ok(None),
                (Some(a), _) => found = Some(a),
                _ => {}
            }
        }
        Ok(found)
    }

    fn mixed(&mut self, ports: &[(i64, String)]) -> Result<bool, Error> {
        let mut seen = [false; 2];
        for (c, n) in ports {
            match self.of(*c, n)? {
                Some(PortSide::Inlet) => seen[0] = true,
                Some(PortSide::Outlet) => seen[1] = true,
                None => {}
            }
        }
        Ok(seen == [true; 2])
    }
}

/// `comp:3/Supply, comp:3/Return`, the first few.
fn names(ports: &[(i64, String)]) -> String {
    let l: Vec<String> = ports.iter().take(4).map(|(c, n)| format!("comp:{c}/{n}")).collect();
    let more = if ports.len() > l.len() { ", ..." } else { "" };
    format!("{}{more}", l.join(", "))
}

impl Model {
    /// The side of its targets a route of `kind` serves, None when nothing tells: air by its
    /// kind, two-pipe water by the connector it starts at or by what its system already serves.
    pub fn mep_route_side(
        &self,
        kind: SystemKind,
        from: &RouteFrom,
        system: &str,
    ) -> Result<Option<PortSide>, Error> {
        if let Some(s) = air_side(kind) {
            return Ok(Some(s));
        }
        if !two_pipe(kind) {
            return Ok(None);
        }
        let mut sides = Sides::new(self);
        let sys = match from {
            RouteFrom::Port { comp, connector } => {
                return Ok(sides.of(*comp, connector)?.map(PortSide::opposite));
            }
            RouteFrom::Run(id) => Some(self.mep_run(*id)?.system),
            RouteFrom::Riser { .. } => self
                .mep_systems()?
                .into_iter()
                .find(|s| s.kind == kind && s.name == system)
                .map(|s| s.id),
        };
        let Some(sys) = sys else { return Ok(None) };
        let mut served = vec![];
        for l in self.mep_port_links(Some(sys))? {
            if !self.port_defaults(l.comp)?.values().any(|d| d.1) {
                served.push((l.comp, l.connector));
            }
        }
        sides.common(&served)
    }

    /// Connectors on a level (in a room) a route of `kind` from `from` serves when none are
    /// named. Refused where a flow pipe and a return pipe cannot be told apart.
    pub fn mep_route_targets(
        &self,
        level: i64,
        kind: SystemKind,
        room: Option<&str>,
        from: &RouteFrom,
        system: &str,
    ) -> Result<Vec<(i64, String)>, Error> {
        let mut all = self.mep_targets(level, kind, room)?;
        if let RouteFrom::Port { comp, .. } = from {
            all.retain(|t| t.0 != *comp);
        }
        let mut sides = Sides::new(self);
        let want = self.mep_route_side(kind, from, system)?;
        let mut out = vec![];
        for t in all {
            let side = sides.of(t.0, &t.1)?;
            if want.is_none() || side.is_none() || side == want {
                out.push(t);
            }
        }
        if two_pipe(kind) {
            let mut unsure: Vec<(i64, String)> = vec![];
            for t in &out {
                let same = out.iter().filter(|o| o.0 == t.0).count() > 1;
                if same && sides.of(t.0, &t.1)?.is_none() {
                    unsure.push(t.clone());
                }
            }
            if unsure.is_empty() && sides.mixed(&out)? {
                unsure = out.clone();
            }
            if !unsure.is_empty() {
                return invalid(format!(
                    "{} has a flow pipe and a return pipe, and here nothing tells which one this \
                     is ({}): start at a connector of the unit, or name the connectors in to",
                    kind.name(),
                    names(&unsure)
                ));
            }
        }
        Ok(out)
    }

    /// A network that would join inlets and outlets of its targets is refused: that is supply
    /// with extract, or flow with return.
    pub(super) fn check_one_side(&self, req: &NetReq) -> Result<(), Error> {
        if !(two_pipe(req.kind) || air_side(req.kind).is_some()) {
            return Ok(());
        }
        if Sides::new(self).mixed(&req.to)? {
            return invalid(format!(
                "one {} network cannot serve both inlets and outlets ({}): route each on its own",
                req.kind.name(),
                names(&req.to)
            ));
        }
        Ok(())
    }
}
