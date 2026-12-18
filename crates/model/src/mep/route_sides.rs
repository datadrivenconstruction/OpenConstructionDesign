// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which connectors a route takes when none are named. A supply duct feeds inlets only, an
//! extract duct collects from outlets only, and a flow pipe and a return pipe stay two networks.

use std::collections::hash_map::{Entry, HashMap};
use std::sync::OnceLock;

use ddc_geom::component::{Family, Lod, PortSide};
use ddc_geom::mep::SystemKind;
use rusqlite::OptionalExtension;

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

/// Connector sides of the library families by uid, read once per process.
fn library_sides(uid: &str) -> Option<&'static [(String, Option<PortSide>)]> {
    static ALL: OnceLock<HashMap<String, Vec<(String, Option<PortSide>)>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        crate::components::library_sources()
            .into_iter()
            .filter_map(|s| {
                count_parse();
                let f = Family::parse(s).ok()?;
                let sides = f.connectors.into_iter().map(|c| (c.name, c.side)).collect();
                Some((f.meta.uid?, sides))
            })
            .collect()
    });
    all.get(uid).map(Vec::as_slice)
}

#[cfg(test)]
thread_local! {
    pub(super) static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts the library texts parsed here, for the tests.
fn count_parse() {
    #[cfg(test)]
    PARSED.with(|c| c.set(c.get() + 1));
}

/// What one connector says about itself.
#[derive(Clone, Copy, Default)]
struct Says {
    side: Option<PortSide>,
    system: Option<SystemKind>,
    /// The component feeds its networks instead of being fed.
    source: bool,
}

/// Sides as the families declare them, each kind of component read once.
struct Sides<'a> {
    m: &'a Model,
    seen: HashMap<(i64, String), HashMap<String, Says>>,
}

impl<'a> Sides<'a> {
    fn new(m: &'a Model) -> Self {
        Sides { m, seen: HashMap::new() }
    }

    fn says(&mut self, comp: i64, connector: &str) -> Result<Says, Error> {
        let key: Option<(i64, String)> = self
            .m
            .db
            .query_row(concat!("SELECT ctype, ", "(comp.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=comp.host_wall), ''))", " FROM comp WHERE id=?1"), [comp], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some(key) = key else { return Ok(Says::default()) };
        if !self.seen.contains_key(&key) {
            let (fam, res, _) = self.m.component_built(comp, Lod::Coarse)?;
            let source = res.num("Source").is_some_and(|v| v > 0.5);
            let mut all: HashMap<String, Says> = fam
                .connectors
                .iter()
                .map(|c| (c.name.clone(), Says { side: c.side, system: c.system, source }))
                .collect();
            if !all.is_empty() && all.values().all(|s| s.side.is_none()) {
                // a project may hold a library family from before connectors had sides
                let lib = fam.meta.uid.as_deref().and_then(library_sides);
                for (name, side) in lib.unwrap_or_default() {
                    if let Some(s) = all.get_mut(name) {
                        s.side = *side;
                    }
                }
            }
            self.seen.insert(key.clone(), all);
        }
        Ok(self.seen.get(&key).and_then(|s| s.get(connector).copied()).unwrap_or_default())
    }

    fn of(&mut self, comp: i64, connector: &str) -> Result<Option<PortSide>, Error> {
        Ok(self.says(comp, connector)?.side)
    }

    /// The side of the network of `kind` this connector is on, named by what the network serves:
    /// the supply of an air unit is on the side of the diffusers, not of the grilles.
    fn net(&mut self, kind: SystemKind, p: &(i64, String)) -> Result<Option<PortSide>, Error> {
        let s = self.says(p.0, &p.1)?;
        Ok(match (s.side, air_side(kind)) {
            (Some(_), Some(air)) if s.system == Some(kind) => Some(air),
            (side, _) if s.source => side.map(PortSide::opposite),
            (side, _) => side,
        })
    }

    /// The one side of all these connectors that declare one; None when none does or they differ.
    fn common(&mut self, kind: SystemKind, ports: &[(i64, String)]) -> Result<Option<PortSide>, Error> {
        let mut found = None;
        for p in ports {
            match (self.net(kind, p)?, found) {
                (Some(a), Some(b)) if a != b => return Ok(None),
                (Some(a), _) => found = Some(a),
                _ => {}
            }
        }
        Ok(found)
    }

    /// Both sides in one network. In two-pipe water connectors of one name are one pipe: the
    /// `CHWS` a chiller gives and the `CHWS` a cooling unit takes.
    fn mixed(&mut self, kind: SystemKind, ports: &[(i64, String)]) -> Result<bool, Error> {
        let mut seen = [false; 2];
        let mut names: Vec<String> = vec![];
        for p in ports {
            match self.net(kind, p)? {
                Some(PortSide::Inlet) => seen[0] = true,
                Some(PortSide::Outlet) => seen[1] = true,
                None => continue,
            }
            let n = p.1.to_lowercase();
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Ok(seen == [true; 2] && !(two_pipe(kind) && names.len() == 1))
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
        if let RouteFrom::Port { comp, connector } = from {
            return Ok(sides.of(*comp, connector)?.map(PortSide::opposite));
        }
        sides.common(kind, &self.served_from(kind, from, system)?)
    }

    /// What the network a route joins serves already.
    fn served_from(
        &self,
        kind: SystemKind,
        from: &RouteFrom,
        system: &str,
    ) -> Result<Vec<(i64, String)>, Error> {
        let sys = match from {
            RouteFrom::Port { .. } => None,
            RouteFrom::Run(id) => Some(self.mep_run(*id)?.system),
            RouteFrom::Riser { .. } => self
                .mep_systems()?
                .into_iter()
                .find(|s| s.kind == kind && s.name == system)
                .map(|s| s.id),
        };
        sys.map_or(Ok(vec![]), |s| self.served(s))
    }

    /// The side these connectors of a network of `kind` are on, None when nothing tells.
    pub fn mep_ports_side(
        &self,
        kind: SystemKind,
        ports: &[(i64, String)],
    ) -> Result<Option<PortSide>, Error> {
        Sides::new(self).common(kind, ports)
    }

    fn served(&self, system: i64) -> Result<Vec<(i64, String)>, Error> {
        let links = self.mep_port_links(Some(system))?;
        Ok(links.into_iter().map(|l| (l.comp, l.connector)).collect())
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
        if want.is_none() && two_pipe(kind) {
            // the sides do not tell, the one connector name the network has does
            let had = self.served_from(kind, from, system)?;
            let same = |n: &str| had.iter().all(|h| h.1.eq_ignore_ascii_case(n));
            if !had.is_empty() && all.iter().any(|t| same(&t.1)) {
                all.retain(|t| same(&t.1));
            }
        }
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
            if unsure.is_empty() && sides.mixed(kind, &out)? {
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

    /// Networks that would join inlets and outlets of what they serve are refused: that is
    /// supply with extract, or flow with return. What a system serves already counts.
    pub(super) fn check_one_side(&self, reqs: &[NetReq]) -> Result<(), Error> {
        let mut sides = Sides::new(self);
        let mut served: HashMap<&str, Vec<(i64, String)>> = HashMap::new();
        let systems = self.mep_systems()?;
        for req in reqs {
            let kind = req.kind;
            if !(two_pipe(kind) || air_side(kind).is_some()) {
                continue;
            }
            let mut to = req.to.clone();
            if let RouteFrom::Port { comp, connector } = &req.from {
                if sides.says(*comp, connector)?.source {
                    to.push((*comp, connector.clone()));
                }
            }
            if sides.mixed(kind, &to)? {
                return invalid(format!(
                    "one {} network cannot serve both inlets and outlets ({}): route each on its \
                     own, or start from the connector of the unit that feeds the others",
                    kind.name(),
                    names(&to)
                ));
            }
            let had = match served.entry(req.name.as_str()) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(
                    match systems.iter().find(|s| s.name == req.name && s.kind == kind) {
                        Some(s) => self.served(s.id)?,
                        None => vec![],
                    },
                ),
            };
            if !sides.mixed(kind, had)? {
                let all: Vec<_> = had.iter().chain(&to).cloned().collect();
                if sides.mixed(kind, &all)? {
                    return invalid(format!(
                        "system \"{}\" serves the other side already ({}) and cannot take {}: give \
                         this route a system of its own",
                        req.name,
                        names(had),
                        names(&to)
                    ));
                }
            }
            had.extend(to);
        }
        Ok(())
    }
}
