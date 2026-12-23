// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The steps of a layout: fixtures, demand of every room, risers, plant, terminals, routes; and
//! the tool that asks for it.

use super::*;
use crate::ai::fmt::{self, Out};
use crate::ai::mep_plan::MepOp;
use crate::ai::plan::PlanOp;
use crate::ai::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;

/// Rooms a plant stands in, best first.
fn plant_rank(r: &Room) -> Option<u8> {
    use RoomKind::*;
    if r.core() {
        return None;
    }
    Some(match () {
        _ if r.is(&[Technical]) => 0,
        _ if r.is(&[Storage]) => 1,
        _ if r.is(&[Parking, Workshop]) => 2,
        _ if r.wet() => 3,
        _ if r.hall() => 4,
        _ => 5,
    })
}

/// Demand of one room in the units its terminals take.
#[derive(Clone, Copy, Default)]
struct Need {
    supply: f64,
    extract: f64,
    radiators: usize,
    cassettes: usize,
    heads: usize,
    lights: usize,
    sockets: usize,
}

fn ceil(v: f64) -> usize {
    (v - 1e-6).ceil().max(0.0) as usize
}

/// Air unit by flow, m3/h: type, length, width, height.
fn air_unit(q: f64) -> (&'static str, f64, f64, f64) {
    match q {
        q if q <= 600.0 => ("900x600", 0.9, 0.6, 0.5),
        q if q <= 5000.0 => ("2000x1000", 2.0, 1.0, 1.4),
        q if q <= 14000.0 => ("3000x1400", 3.0, 1.4, 1.8),
        _ => ("6000x2200", 6.0, 2.2, 2.2),
    }
}

/// A unit of the plant: family and type, its plan size and height, the flow of its connectors
/// and the height it hangs at when it goes on a wall.
struct Unit<'a> {
    family: &'a str,
    ty: &'a str,
    size: (f64, f64, f64),
    flow: f64,
    what: String,
    wall: Option<f64>,
    /// It stands where the site network comes in: at an outer wall of the lowest storey, where
    /// one has the place.
    outer: bool,
}

/// Rooms with an air unit of their own: the ending of its systems' names, the storey it stands
/// on where it needs no riser, its air in m3/h.
struct AirPart {
    label: String,
    level: Option<usize>,
    flow: f64,
    rooms: Vec<usize>,
}

/// The systems a terminal or board belongs to; None: a unit of the plant.
fn group_of(role: &str) -> Option<&'static str> {
    match role {
        "supply" | "extract" => Some("ventilation"),
        "sprinkler" => Some("sprinklers"),
        "radiator" => Some("heating"),
        "cooling" => Some("cooling"),
        "light" | "socket" | "board" => Some("power"),
        _ => None,
    }
}

fn flow_of<'a>(m: &Model, of: impl Iterator<Item = &'a (i64, String)>) -> Result<f64, PlanError> {
    let mut q = 0.0;
    for t in of {
        q += m.mep_port_flow(t.0, &t.1)?;
    }
    Ok(q)
}

/// Air of these rooms, m3/h: the larger of supply and extract.
fn air_of(rooms: &[usize], needs: &[Need]) -> f64 {
    let (s, e) = rooms.iter().fold((0.0, 0.0), |a, i| {
        (a.0 + needs[*i].supply, a.1 + needs[*i].extract)
    });
    f64::max(s, e)
}

impl Run<'_, '_, '_> {
    /// Rooms that need water and have no fixture yet get the fixtures of their use.
    fn fixtures(&mut self) -> Result<(), PlanError> {
        let ports = self.cx.ed.model.component_ports(None)?;
        let mut puts = vec![];
        let put = |spec: DeviceSpec, room: usize| Put {
            spec,
            room: Some(room),
            role: "fixture",
        };
        for i in 0..self.b.rooms.len() {
            let r = &self.b.rooms[i];
            let (li, z) = (r.level, self.b.levels[r.level].z);
            let has = ports.iter().any(|p| {
                let at = (p.at.0, p.at.1);
                matches!(p.system, Some(SystemKind::Sanitary | SystemKind::ColdWater))
                    && (-0.5..3.0).contains(&(p.at.2 - z))
                    && (r.area.contains(at) || r.area.clearance(at) < 0.3)
            });
            if has {
                continue;
            }
            let bath = r.is(&[RoomKind::Bath]);
            let kitchen = r.is(&[RoomKind::Kitchen]);
            if r.wet() {
                // a public toilet of some size gets a row
                let n = if bath {
                    1
                } else {
                    ceil(r.area.area / 8.0).clamp(1, 6)
                };
                for s in self.b.spread(i, n, (0.8, 0.95), &WC, &[]) {
                    puts.extend(
                        self.b
                            .on_wall(li, "WC", "Floor 650", &s, 0.0)
                            .map(|d| put(d, i)),
                    );
                }
                for s in self.b.spread(i, n.div_ceil(2), (0.7, 0.75), &BASIN, &[]) {
                    puts.extend(
                        self.b
                            .on_wall(li, "Washbasin", "500", &s, 0.0)
                            .map(|d| put(d, i)),
                    );
                }
                if bath {
                    for s in self.b.spread(
                        i,
                        1,
                        (0.9, 0.95),
                        &Fit {
                            drain: Some(0.5),
                            ..Fit::default()
                        },
                        &[],
                    ) {
                        puts.push(put(
                            self.b.on_floor(li, "Shower Tray", "900x900", &s, 0.9),
                            i,
                        ));
                    }
                }
            } else if kitchen {
                for s in self.b.spread(
                    i,
                    1,
                    (0.9, 0.6),
                    &Fit {
                        drain: Some(0.3),
                        ..Fit::default()
                    },
                    &[],
                ) {
                    puts.push(put(self.b.on_floor(li, "Sink", "800x500", &s, 0.5), i));
                }
            }
        }
        let n = puts.len();
        self.place(&puts)?;
        if n > 0 {
            self.rep.assumed.push(format!(
                "{n} fixtures placed in wet rooms and kitchens that had none"
            ));
        }
        Ok(())
    }

    fn needs(&self) -> Vec<Need> {
        use RoomKind::*;
        let homes = self
            .b
            .rooms
            .iter()
            .filter(|r| r.is(&[Living, Bedroom]))
            .count();
        let dwelling = homes * 3 >= self.b.rooms.len();
        let named = !self.spec.systems.is_empty();
        let mut out: Vec<Need> = self
            .b
            .rooms
            .iter()
            .map(|r| {
                let mut n = Need::default();
                let overhead = r.drop.is_some();
                let a = r.area.area;
                if r.core() || a < 1.5 {
                    return n;
                }
                let wet = r.wet() || r.is(&[Kitchen]);
                let tall = r.height() > assume::TALL;
                if !overhead {
                } else if wet {
                    n.extract = assume::WET_EXTRACT.max(a * 5.0);
                } else if !r.hall() && !r.is(&[Parking, Technical]) {
                    n.supply = r.air.max(a * assume::AIR_M2).max(30.0);
                }
                if r.conditioned && !tall && r.heat > 100.0 {
                    n.radiators = ceil(r.heat / assume::RADIATOR_W).min(30);
                }
                // cooling named by the person goes to every room, else to those that run hot
                let hot = named || (r.cool / a >= assume::COOL_FROM && !dwelling);
                if r.conditioned && overhead && !tall && !wet && !r.hall() && hot {
                    n.cassettes = ceil(r.cool / assume::CASSETTE_W);
                }
                n.heads = if overhead {
                    ceil(a / assume::HEAD_M2)
                } else {
                    0
                };
                let work = [
                    Office, Meeting, Classroom, Lab, Staff, Ward, Workshop, Retail, Kitchen,
                ];
                let lux = if r.kinds.is_empty() || r.is(&work) {
                    assume::LUX_WORK
                } else {
                    assume::LUX
                };
                n.lights = if overhead {
                    ceil(a * lux / (assume::LIGHT_LM * assume::UPKEEP))
                } else {
                    0
                };
                if !r.wet() && a > 4.0 {
                    n.sockets = ceil(a / assume::SOCKET_M2).clamp(1, 16);
                }
                n
            })
            .collect();
        // the wet rooms draw their air through the rooms around them; the rest goes back where
        // it came in, so the building takes in what it gives out
        let supply: f64 = out.iter().map(|n| n.supply).sum();
        let wet: f64 = out.iter().map(|n| n.extract).sum();
        if supply > 0.0 && wet > supply {
            out.iter_mut().for_each(|n| n.supply *= wet / supply);
        } else if supply - wet > 0.05 * supply {
            let back = (supply - wet) / supply;
            out.iter_mut()
                .filter(|n| n.supply > 0.0)
                .for_each(|n| n.extract = n.supply * back);
        }
        out
    }

    /// Points for risers of these half sizes through every storey, in the rooms `first` if they
    /// fit there; the places are taken. The room is None when they stand in the given shaft.
    #[allow(clippy::type_complexity)]
    fn bank(
        &mut self,
        half: &[f64],
        first: &[usize],
    ) -> Result<Option<(Option<usize>, Vec<P>)>, PlanError> {
        let top = self
            .b
            .levels
            .iter()
            .map(|l| l.under)
            .fold(f64::MIN, f64::max);
        let z = (self.b.levels[0].z, top);
        let rooms = &self.b.rooms;
        let mut order: Vec<usize> = (0..rooms.len()).filter(|i| !rooms[*i].core()).collect();
        let key = |i: usize| {
            let at = first.iter().position(|f| *f == i).unwrap_or(usize::MAX);
            (at, plant_rank(&rooms[i]), rooms[i].level)
        };
        order.sort_by(|a, b| {
            key(*a)
                .cmp(&key(*b))
                .then(rooms[*b].area.area.total_cmp(&rooms[*a].area.area))
        });
        let mut zones: Vec<(Option<usize>, Vec<P>)> = order
            .iter()
            .take(24)
            .map(|i| (Some(*i), rooms[*i].area.outer.clone()))
            .collect();
        if let Some(s) = self.spec.shaft.clone() {
            zones.insert(0, (None, s));
        }
        let mut avoid: Vec<(P, P)> = vec![];
        for l in &self.b.levels {
            avoid.extend(l.floor.iter().copied());
            avoid.extend(l.doors.iter().map(|(d, h)| {
                let r = h + 0.25;
                ((d.0 - r, d.1 - r), (d.0 + r, d.1 + r))
            }));
        }
        let storeys: Vec<Vec<Vec<P>>> = (0..self.b.levels.len())
            .map(|i| {
                rooms
                    .iter()
                    .filter(|r| r.level == i && !r.core())
                    .map(|r| r.area.outer.clone())
                    .collect()
            })
            .collect();
        let rings: Vec<Vec<P>> = zones.iter().map(|z| z.1.clone()).collect();
        let hit = self
            .cx
            .ed
            .model
            .mep_riser_bank(half, z, &rings, &avoid, &storeys)?;
        let Some((k, pts)) = hit else { return Ok(None) };
        for (p, r) in pts.iter().zip(half) {
            let bx = (
                (p.0 - r - 0.1, p.1 - r - 0.1),
                (p.0 + r + 0.1, p.1 + r + 0.1),
            );
            for l in &mut self.b.levels {
                l.floor.push(bx);
                l.ceiling.push(bx);
            }
        }
        Ok(Some((zones[k].0, pts)))
    }

    /// Stands a unit in the first of `rooms` with the place for it; its index in `puts`.
    fn unit(&mut self, rooms: &[usize], puts: &mut Vec<Put>, u: Unit<'_>) -> Option<usize> {
        let (w, d, h) = u.size;
        // where the site comes in: the outer walls of the lowest storey, else any wall
        let ground: Vec<usize> = rooms
            .iter()
            .copied()
            .filter(|i| self.b.rooms[*i].level == 0)
            .collect();
        let mut tries = vec![(false, rooms.to_vec())];
        if u.outer {
            tries.insert(0, (true, ground));
        }
        let mut hit = None;
        for (outer, i) in tries
            .into_iter()
            .flat_map(|(o, l)| l.into_iter().map(move |i| (o, i)))
        {
            if self.b.rooms[i].drop.unwrap_or(0.0).max(2.4) < h + 0.2 {
                continue;
            }
            let fit = Fit {
                hosted: u.wall.is_some(),
                outer,
                riser: u.wall.map(|_| 0.3),
                ..Fit::default()
            };
            if let Some(s) = self.b.spread(i, 1, (w, d), &fit, &[]).first() {
                hit = Some((i, *s));
                break;
            }
        }
        let Some((room, s)) = hit else {
            self.rep.not_done.push(format!(
                "{}: no room has the place for the {}",
                u.what, u.family
            ));
            return None;
        };
        let li = self.b.rooms[room].level;
        let mut spec = match u.wall {
            Some(z) => self.b.on_wall(li, u.family, u.ty, &s, z)?,
            None => self.b.on_floor(li, u.family, u.ty, &s, d),
        };
        spec.flow = (u.flow > 0.0).then_some(u.flow);
        self.rep.plant.push(json!({
            "unit": u.family, "type": u.ty, "room": self.b.rooms[room].area.label,
            "level": self.b.levels[li].name, "for": u.what,
        }));
        puts.push(Put {
            spec,
            room: None,
            role: "plant",
        });
        Some(puts.len() - 1)
    }

    /// A place outside the lowest storey, beside the room `plant`, for a unit `w` long and `d`
    /// deep whose front faces the building: centre and rotation.
    fn outside(&self, plant: usize, w: f64, d: f64) -> Option<(P, f64)> {
        use std::f64::consts::PI;
        let li = self.b.rooms[plant].level;
        let rings = self
            .b
            .rooms
            .iter()
            .filter(|r| r.level == li)
            .flat_map(|r| r.area.outer.iter().copied());
        let (lo, hi) = bounds(&rings.collect::<Vec<P>>());
        let (a, b) = bounds(&self.b.rooms[plant].area.outer);
        let c = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let off = d / 2.0 + 1.5;
        let mut all: Vec<(P, f64)> = vec![];
        for k in [0.0, 3.0, -3.0, 6.0, -6.0, 9.0, -9.0] {
            all.push(((c.0 + k, lo.1 - off), PI));
            all.push(((c.0 + k, hi.1 + off), 0.0));
            all.push(((lo.0 - off, c.1 + k), PI / 2.0));
            all.push(((hi.0 + off, c.1 + k), -PI / 2.0));
        }
        let doors = &self.b.levels[li].doors;
        all.retain(|(p, _)| doors.iter().all(|(q, h)| dist(*q, *p) > w / 2.0 + h + 2.0));
        all.into_iter()
            .min_by(|x, y| dist(x.0, c).total_cmp(&dist(y.0, c)))
    }

    /// Drains gathered into stacks: those near each other in plan share one through all storeys.
    fn stacks(&mut self, drains: &[(i64, String, P, f64)]) -> Result<Vec<Net>, PlanError> {
        let mut groups: Vec<Vec<usize>> = vec![];
        for i in 0..drains.len() {
            let near = |g: &Vec<usize>| {
                g.iter()
                    .any(|j| dist(drains[*j].2, drains[i].2) <= assume::STACK_REACH)
            };
            let (close, mut far): (Vec<_>, Vec<_>) = groups.into_iter().partition(near);
            let mut own: Vec<usize> = close.into_iter().flatten().collect();
            own.push(i);
            far.push(own);
            groups = far;
        }
        let mut out = vec![];
        for g in groups {
            let first: Vec<usize> = (0..self.b.rooms.len())
                .filter(|i| {
                    let r = &self.b.rooms[*i];
                    let z = self.b.levels[r.level].z;
                    g.iter().any(|j| {
                        let d = &drains[*j];
                        (d.3 - z).abs() < 2.0
                            && (r.area.contains(d.2) || r.area.clearance(d.2) < 0.3)
                    })
                })
                .collect();
            let Some((_, at)) = self.bank(&[0.07], &first)? else {
                self.rep.not_done.push(format!(
                    "drainage of {} fixtures: no place for a stack free on every storey",
                    g.len()
                ));
                continue;
            };
            let mut n = Net::new("drainage", "Waste", SystemKind::Sanitary, 0.07, 0.0);
            n.riser = at.first().copied();
            n.to = g
                .iter()
                .map(|j| (drains[*j].0, drains[*j].1.clone()))
                .collect();
            out.push(n);
        }
        Ok(out)
    }

    /// Gives the nets their risers: side by side in one place, else each where it finds room.
    /// The room they stand in, if any.
    fn risers(&mut self, nets: &mut Vec<Net>) -> Result<Option<usize>, PlanError> {
        let half: Vec<f64> = nets.iter().map(|n| n.half).collect();
        let mut home = None;
        if let Some((room, at)) = self.bank(&half, &[])? {
            home = room;
            nets.iter_mut().zip(at).for_each(|(n, p)| n.riser = Some(p));
        } else {
            for n in nets.iter_mut() {
                match self.bank(&[n.half], &[])? {
                    Some((room, at)) => {
                        home = home.or(room);
                        n.riser = at.first().copied();
                    }
                    None => self.rep.not_done.push(format!(
                        "{}: no place for a riser free on every storey; keep a shaft free and give it as shaft",
                        n.name
                    )),
                }
            }
            nets.retain(|n| n.riser.is_some());
        }
        for n in nets.iter() {
            if let Some(p) = n.riser {
                self.rep
                    .risers
                    .push(json!({"system": n.name, "at": [fmt::num(p.0), fmt::num(p.1)]}));
            }
        }
        Ok(home)
    }

    /// Divides the rooms among air units by the space their mains need. Rooms of a storey where
    /// nothing fits lose their air terminals: the reply names the storey and the missing height.
    fn divide_air(&mut self, needs: &mut [Need]) -> Vec<AirPart> {
        let on = |li: usize| -> Vec<usize> {
            (0..self.b.rooms.len())
                .filter(|i| self.b.rooms[*i].level == li)
                .collect()
        };
        let storeys: Vec<air::Storey> = self
            .b
            .levels
            .iter()
            .enumerate()
            .map(|(li, l)| {
                let clear = l.soffit - l.z;
                air::Storey {
                    name: l.name.clone(),
                    void: clear - drop_of(clear).unwrap_or(clear),
                    lowered: (clear - assume::CLEAR).max(0.0),
                    area: on(li).iter().map(|i| self.b.rooms[*i].area.area).sum(),
                    flow: air_of(&on(li), needs),
                    wide: if clear > assume::TALL { 1.2 } else { 0.8 },
                }
            })
            .collect();
        if storeys.iter().all(|s| s.flow <= 0.0) {
            return vec![];
        }
        let c = air::choose(&storeys);
        self.rep.assumed.push(c.why.clone());
        for li in &c.lower {
            for r in self
                .b
                .rooms
                .iter_mut()
                .filter(|r| r.level == *li && r.hall())
            {
                r.drop = r.drop.map(|_| assume::CLEAR);
            }
            self.b.levels[*li].drop = assume::CLEAR;
        }
        for (li, text) in &c.missing {
            self.rep.not_done.push(text.clone());
            for (n, _) in needs
                .iter_mut()
                .zip(&self.b.rooms)
                .filter(|(_, r)| r.level == *li)
            {
                (n.supply, n.extract) = (0.0, 0.0);
            }
        }
        let flow = |rooms: &[usize]| air_of(rooms, needs);
        let all: Vec<usize> = (0..self.b.rooms.len()).collect();
        let mut out = vec![];
        match c.way {
            air::Way::One => out.push(AirPart {
                label: String::new(),
                level: None,
                flow: flow(&all),
                rooms: all,
            }),
            air::Way::Zones(k) => {
                for (i, rooms) in self.bands(&all, k, needs).into_iter().enumerate() {
                    out.push(AirPart {
                        label: format!(", zone {}", i + 1),
                        level: None,
                        flow: flow(&rooms),
                        rooms,
                    });
                }
            }
            air::Way::Storeys => {
                for (li, n) in c.units.iter().enumerate() {
                    let here: Vec<usize> = all
                        .iter()
                        .copied()
                        .filter(|i| self.b.rooms[*i].level == li)
                        .collect();
                    let name = &self.b.levels[li].name;
                    for (i, rooms) in self.bands(&here, *n, needs).into_iter().enumerate() {
                        let label = if *n == 1 {
                            format!(", {name}")
                        } else {
                            format!(", {name}, zone {}", i + 1)
                        };
                        out.push(AirPart {
                            label,
                            level: Some(li),
                            flow: flow(&rooms),
                            rooms,
                        });
                    }
                }
            }
        }
        out.retain(|p| p.flow > 0.0);
        out
    }

    /// Rooms in `k` bands across the longer side of the building with about the same air each.
    fn bands(&self, rooms: &[usize], k: usize, needs: &[Need]) -> Vec<Vec<usize>> {
        let mid = |i: usize| {
            let (a, b) = bounds(&self.b.rooms[i].area.outer);
            ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
        };
        let points: Vec<P> = rooms
            .iter()
            .flat_map(|i| self.b.rooms[*i].area.outer.iter().copied())
            .collect();
        let (lo, hi) = bounds(&points);
        let along = |i: usize| {
            if hi.0 - lo.0 >= hi.1 - lo.1 {
                mid(i).0
            } else {
                mid(i).1
            }
        };
        let mut order = rooms.to_vec();
        order.sort_by(|a, b| along(*a).total_cmp(&along(*b)).then(a.cmp(b)));
        let air = |i: usize| needs[i].supply.max(needs[i].extract);
        let total: f64 = rooms.iter().map(|i| air(*i)).sum();
        let mut out = vec![vec![]; k.max(1)];
        let mut sum = 0.0;
        for i in order {
            let at = ((sum + air(i) / 2.0) / total.max(1e-9) * k as f64) as usize;
            out[at.min(k.max(1) - 1)].push(i);
            sum += air(i);
        }
        out
    }

    pub(super) fn lay(&mut self) -> Result<(), PlanError> {
        if self.wants("water") || self.wants("drainage") {
            self.fixtures()?;
        }
        let mut needs = self.needs();
        let parts = if self.wants("ventilation") {
            self.divide_air(&mut needs)
        } else {
            vec![]
        };
        let mut low: Vec<&str> = self
            .b
            .rooms
            .iter()
            .filter(|r| r.drop.is_none() && !r.core())
            .map(|r| r.area.label.as_str())
            .collect();
        if !low.is_empty() {
            let n = low.len();
            low.truncate(LOW_NAMED);
            let more = if n > LOW_NAMED {
                format!(" and {} more", n - LOW_NAMED)
            } else {
                String::new()
            };
            self.rep.not_done.push(format!(
                "ceiling services of {}{more}: less than {:.2} m under the slab or beams, nothing fits over {} m",
                low.join(", "),
                assume::CLEAR + assume::VOID,
                assume::CLEAR
            ));
        }
        let many = self.b.levels.len() > 1;
        let air: f64 = needs.iter().map(|n| n.supply).sum();
        let heads: usize = needs.iter().map(|n| n.heads).sum();
        let wet_ports = self.cx.ed.model.component_ports(None)?;
        let taps = |k: SystemKind| -> Vec<(i64, String)> {
            wet_ports
                .iter()
                .filter(|p| p.system == Some(k))
                .map(|p| (p.comp, p.name.clone()))
                .collect()
        };
        let drains: Vec<(i64, String, P, f64)> = wet_ports
            .iter()
            .filter(|p| p.system == Some(SystemKind::Sanitary))
            .map(|p| (p.comp, p.name.clone(), (p.at.0, p.at.1), p.at.2))
            .collect();
        let (cold, hot) = (taps(SystemKind::ColdWater), taps(SystemKind::HotWater));
        let both = || self.b.rooms.iter().zip(&needs);
        let heat: f64 = both()
            .filter(|(_, n)| n.radiators > 0)
            .map(|(r, _)| r.heat)
            .sum();
        let cool: f64 = both()
            .filter(|(_, n)| n.cassettes > 0)
            .map(|(r, _)| r.cool)
            .sum();
        let vent = self.wants("ventilation") && air > 0.0;
        let heating = self.wants("heating") && heat > 0.0;
        let cooling = self.wants("cooling") && cool > 0.0;
        let sprink = self.wants("sprinklers") && heads > 0;
        let water = self.wants("water") && !cold.is_empty();
        let power = self.wants("power");
        if self.wants("heating")
            && both().any(|(r, n)| r.conditioned && n.radiators == 0 && r.heat > 1000.0)
        {
            self.rep.not_done.push(
                "heating of tall rooms: they need unit heaters or heated air, not radiators".into(),
            );
        }
        if self.wants("drainage") && drains.is_empty() {
            self.rep.not_done.push(
                "water and drainage: no fixtures, and no wet room or kitchen to put them in".into(),
            );
        }
        let mut waste = if self.wants("drainage") {
            self.stacks(&drains)?
        } else {
            vec![]
        };
        // widest first: the narrow risers fill what is left of the place
        let mut nets = vec![];
        for p in parts.iter().filter(|_| vent) {
            for (name, kind) in [
                ("Supply air", SystemKind::SupplyAir),
                ("Extract air", SystemKind::ReturnAir),
            ] {
                let mut n = Net::new(
                    "ventilation",
                    &format!("{name}{}", p.label),
                    kind,
                    radius(p.flow),
                    0.0,
                );
                n.rooms = Some(p.rooms.iter().copied().collect());
                nets.push(n);
            }
        }
        if sprink {
            nets.push(Net::new(
                "sprinklers",
                "Sprinkler",
                SystemKind::Sprinkler,
                0.06,
                0.12,
            ));
        }
        if heating {
            nets.push(Net::new(
                "heating",
                "Heating",
                SystemKind::Heating,
                0.07,
                0.42,
            ));
            nets.push(Net::new(
                "heating",
                "Heating return",
                SystemKind::Heating,
                0.07,
                0.55,
            ));
        }
        if cooling {
            nets.push(Net::new(
                "cooling",
                "Chilled water",
                SystemKind::ChilledWater,
                0.1,
                0.42,
            ));
            nets.push(Net::new(
                "cooling",
                "Chilled water return",
                SystemKind::ChilledWater,
                0.1,
                0.55,
            ));
        }
        if water {
            nets.push(Net::new(
                "water",
                "Cold water",
                SystemKind::ColdWater,
                0.05,
                0.5,
            ));
            if !hot.is_empty() {
                nets.push(Net::new(
                    "water",
                    "Hot water",
                    SystemKind::HotWater,
                    0.06,
                    0.38,
                ));
            }
        }
        if power {
            nets.push(Net::new("power", "Power", SystemKind::Power, 0.07, 0.06));
        }
        // a unit on its own storey needs no riser
        let own = if parts.iter().all(|p| p.level.is_none()) {
            0
        } else {
            nets.iter().filter(|n| n.group == "ventilation").count()
        };
        let mut rising = nets.split_off(own);
        let home = if many && !rising.is_empty() {
            self.risers(&mut rising)?
        } else {
            None
        };
        nets.append(&mut rising);

        // the plant: one room near the risers, its neighbours when it is full
        let want = self.spec.plant.clone().map(|p| p.to_lowercase());
        let corner = |i: usize| bounds(&self.b.rooms[i].area.outer).0;
        let mut rooms: Vec<usize> = (0..self.b.rooms.len())
            .filter(|i| plant_rank(&self.b.rooms[*i]).is_some())
            .collect();
        rooms.sort_by(|a, b| {
            let key = |i: usize| {
                let r = &self.b.rooms[i];
                let asked = want
                    .as_ref()
                    .is_some_and(|w| r.area.label.to_lowercase().contains(w.as_str()));
                let rank = plant_rank(r);
                (!asked, rank != Some(0), r.level, rank)
            };
            let far =
                |i: usize| home.map_or(-self.b.rooms[i].area.area, |h| dist(corner(i), corner(h)));
            key(*a).cmp(&key(*b)).then(far(*a).total_cmp(&far(*b)))
        });
        let mut puts: Vec<Put> = vec![];
        // (index in `puts`, net it feeds, connector)
        let mut sources: Vec<(usize, String, &str)> = vec![];
        let groups: HashSet<&str> = nets.iter().map(|n| n.group).collect();
        let has = |g: &str| groups.contains(g);
        for p in parts.iter().filter(|_| vent) {
            let supply = format!("Supply air{}", p.label);
            let Some(riser) = nets.iter().find(|n| n.name == supply).map(|n| n.riser) else {
                continue;
            };
            let (ty, l, w, h) = air_unit(p.flow);
            let what = format!("supply and extract air{} {} m3/h", p.label, p.flow.round());
            let u = Unit {
                family: "Air Handling Unit",
                ty,
                size: (l, w + 0.1, h),
                flow: p.flow,
                what,
                wall: None,
                outer: false,
            };
            // in the rooms it serves, beside its riser; a common one in the plant room
            let mut near: Vec<usize> = rooms.clone();
            if !p.label.is_empty() {
                near.retain(|i| {
                    p.level
                        .map_or(self.b.rooms[*i].level == 0, |l| l == self.b.rooms[*i].level)
                });
                let far = |i: usize| {
                    riser.map_or(0.0, |r| dist(bounds(&self.b.rooms[i].area.outer).0, r))
                };
                near.sort_by(|a, b| {
                    let key = |i: usize| (!p.rooms.contains(&i), plant_rank(&self.b.rooms[i]));
                    key(*a).cmp(&key(*b)).then(far(*a).total_cmp(&far(*b)))
                });
            }
            if let Some(i) = self.unit(&near, &mut puts, u) {
                sources.extend([
                    (i, supply, "Supply"),
                    (i, format!("Extract air{}", p.label), "Return"),
                ]);
            }
        }
        if has("heating") {
            let flow = heat / (4186.0 * assume::HEAT_DT);
            let what = format!("heating {:.1} kW", heat / 1000.0);
            let u = Unit {
                family: "Heat Generator",
                ty: "Floor unit",
                size: (0.8, 0.8, 1.5),
                flow,
                what,
                wall: None,
                outer: false,
            };
            if let Some(i) = self.unit(&rooms, &mut puts, u) {
                sources.extend([
                    (i, "Heating".into(), "Supply"),
                    (i, "Heating return".into(), "Return"),
                ]);
            }
        }
        let mut pump = None;
        if has("sprinklers") {
            let flow = heads.min(assume::HEADS) as f64 * 1.5;
            let what = format!("sprinklers {flow:.0} l/s");
            let u = Unit {
                family: "Fire Pump",
                ty: "Booster",
                size: (2.4, 0.9, 0.8),
                flow,
                what,
                wall: None,
                outer: false,
            };
            if let Some(i) = self.unit(&rooms, &mut puts, u) {
                sources.push((i, "Sprinkler".into(), "Outlet"));
                let entry = Unit {
                    family: "Fire Water Entry",
                    ty: "DN100",
                    size: (0.6, 0.35, 1.2),
                    flow,
                    what: format!("water of the sprinkler pump {flow:.0} l/s"),
                    wall: Some(0.9),
                    outer: true,
                };
                // the rooms beside the pump first
                let at = (puts[i].spec.place.at.0, puts[i].spec.place.at.1);
                let mut near: Vec<usize> = rooms.clone();
                near.sort_by(|a, b| {
                    let far = |i: usize| {
                        (self.b.rooms[i].area.clearance(at) * 10.0).round() as i64
                            * i64::from(!self.b.rooms[i].area.contains(at))
                    };
                    self.b.rooms[*a]
                        .level
                        .cmp(&self.b.rooms[*b].level)
                        .then(far(*a).cmp(&far(*b)))
                });
                if let Some(e) = self.unit(&near, &mut puts, entry) {
                    // short and wide: it finds no way through what is laid already
                    nets.insert(
                        0,
                        Net::new("sprinklers", FIRE_WATER, SystemKind::Sprinkler, 0.06, 0.3),
                    );
                    sources.push((e, FIRE_WATER.into(), "Outlet"));
                    pump = Some(i);
                }
            }
        }
        if has("water") {
            let u = Unit {
                family: "Water Entry",
                ty: "Metered",
                size: (0.6, 0.35, 1.2),
                flow: 0.0,
                what: "cold water supply".into(),
                wall: Some(0.9),
                outer: true,
            };
            if let Some(i) = self.unit(&rooms, &mut puts, u) {
                sources.push((i, "Cold water".into(), "Outlet"));
            }
        }
        if nets.iter().any(|n| n.kind == SystemKind::HotWater) {
            let u = Unit {
                family: "Water Heater",
                ty: "150 l",
                // both its water connectors look down: their pipes part beside it
                size: (1.0, 0.65, 2.1),
                flow: 0.0,
                what: "hot water".into(),
                wall: Some(0.0),
                outer: false,
            };
            if let Some(i) = self.unit(&rooms, &mut puts, u) {
                puts[i].role = "heater";
                sources.push((i, "Hot water".into(), "Hot"));
            }
        }
        if has("cooling") {
            let kw = cool / 1000.0;
            let (ty, l, w) = match kw {
                k if k <= 500.0 => ("Chiller 500 kW", 4.5, 2.3),
                k if k <= 1000.0 => ("Chiller 1000 kW", 6.0, 2.3),
                _ => ("Chiller 1500 kW", 8.0, 2.4),
            };
            let base = rooms.iter().copied().find(|i| self.b.rooms[*i].level == 0);
            match base.and_then(|r| self.outside(r, l, w)) {
                Some((p, turn)) => {
                    let mut spec = self.b.device(0, "Chiller", ty, p, 0.0);
                    spec.place.rotation = turn;
                    spec.flow = Some(cool / (4186.0 * assume::COOL_DT));
                    self.rep.plant.push(json!({
                        "unit": "Chiller", "type": ty, "room": "outdoors",
                        "level": self.b.levels[0].name, "for": format!("cooling {kw:.1} kW"),
                    }));
                    puts.push(Put {
                        spec,
                        room: None,
                        role: "plant",
                    });
                    let i = puts.len() - 1;
                    sources.extend([
                        (i, "Chilled water".into(), "CHWS"),
                        (i, "Chilled water return".into(), "CHWR"),
                    ]);
                }
                None => self
                    .rep
                    .not_done
                    .push("chiller: no free place beside the building".into()),
            }
        }
        if power {
            let near: Vec<P> = nets
                .iter()
                .find(|n| n.group == "power")
                .and_then(|n| n.riser)
                .into_iter()
                .collect();
            for li in 0..self.b.levels.len() {
                let mut on: Vec<usize> = rooms
                    .iter()
                    .copied()
                    .filter(|i| self.b.rooms[*i].level == li && !self.b.rooms[*i].wet())
                    .collect();
                on.sort_by_key(|i| plant_rank(&self.b.rooms[*i]));
                let spot = on
                    .iter()
                    .find_map(|i| self.b.along(*i, 1, 0.5, 0.9, true, &near).first().copied());
                match spot
                    .and_then(|s| self.b.on_wall(li, "Distribution Board", "600x800", &s, 1.0))
                {
                    Some(spec) => puts.push(Put {
                        spec,
                        room: None,
                        role: "board",
                    }),
                    None => self.rep.not_done.push(format!(
                        "power on {}: no wall for a board",
                        self.b.levels[li].name
                    )),
                }
            }
        }
        // terminals, the wide ceiling ones first
        for (i, n) in needs.iter().enumerate() {
            stopped()?;
            let li = self.b.rooms[i].level;
            let (cool, heat) = (self.b.rooms[i].cool, self.b.rooms[i].heat);
            if cooling && n.cassettes > 0 {
                let q = cool / (4186.0 * assume::COOL_DT);
                self.hang(
                    &mut puts,
                    i,
                    n.cassettes,
                    0.35,
                    ("Cooling Cassette", "600x600"),
                    q,
                    "cooling",
                );
            }
            if vent && n.supply > 0.0 {
                let (per, half, ty) = if n.supply >= 300.0 {
                    (400.0, 0.3, "600x600")
                } else {
                    (150.0, 0.15, "300x300")
                };
                self.hang(
                    &mut puts,
                    i,
                    ceil(n.supply / per),
                    half,
                    ("Supply Diffuser", ty),
                    n.supply,
                    "supply",
                );
            }
            if vent && n.extract > 0.0 {
                let (per, half, ty) = if n.extract >= 150.0 {
                    (400.0, 0.2, "400x400")
                } else {
                    (150.0, 0.1, "200x200")
                };
                self.hang(
                    &mut puts,
                    i,
                    ceil(n.extract / per),
                    half,
                    ("Exhaust Grille", ty),
                    n.extract,
                    "extract",
                );
            }
            if power {
                self.hang(
                    &mut puts,
                    i,
                    n.lights,
                    0.6,
                    ("Ceiling Panel Light", "600x1200"),
                    0.0,
                    "light",
                );
            }
            if sprink {
                self.hang(
                    &mut puts,
                    i,
                    n.heads,
                    0.06,
                    ("Sprinkler Head", "Pendent"),
                    0.0,
                    "sprinkler",
                );
            }
            if heating && n.radiators > 0 {
                let r = &self.b.rooms[i];
                let under: Vec<P> = self.b.levels[li]
                    .windows
                    .iter()
                    .map(|w| w.0)
                    .filter(|w| r.area.clearance(*w) < 0.5)
                    .collect();
                let spots = self.b.spread(i, n.radiators, (1.0, 0.2), &RADIATOR, &under);
                let q = heat / (4186.0 * assume::HEAT_DT) / spots.len().max(1) as f64;
                for s in &spots {
                    if let Some(mut spec) = self.b.on_wall(li, "Radiator", "1000x500", s, 0.0) {
                        spec.flow = Some(q);
                        puts.push(Put {
                            spec,
                            room: Some(i),
                            role: "radiator",
                        });
                    }
                }
            }
            if power && n.sockets > 0 {
                for s in self.b.spread(i, n.sockets, (0.2, 0.05), &SOCKET, &[]) {
                    let spec = self.b.on_wall(li, "Socket Outlet", "Double", &s, 0.3);
                    puts.extend(spec.map(|spec| Put {
                        spec,
                        room: Some(i),
                        role: "socket",
                    }));
                }
            }
        }
        let ids = self.place(&puts)?;
        for (i, name, port) in sources {
            if let Some(n) = nets.iter_mut().find(|n| n.name == name) {
                n.source = Some((ids[i], port.to_string()));
            }
            if port == "Hot" {
                if let Some(n) = nets.iter_mut().find(|n| n.kind == SystemKind::ColdWater) {
                    n.to.push((ids[i], "Cold".to_string()));
                }
            }
        }
        let mut room_of: HashMap<i64, usize> = puts
            .iter()
            .zip(&ids)
            .filter_map(|(p, id)| p.room.map(|r| (*id, r)))
            .collect();
        for p in &wet_ports {
            let at = (p.at.0, p.at.1);
            let here = self.b.rooms.iter().position(|r| {
                (-0.5..3.0).contains(&(p.at.2 - self.b.levels[r.level].z))
                    && (r.area.contains(at) || r.area.clearance(at) < 0.3)
            });
            if let Some(r) = here {
                room_of.insert(p.comp, r);
            }
        }
        let with = |role: &str, port: &str| -> Vec<(i64, String)> {
            puts.iter()
                .zip(&ids)
                .filter(|(p, _)| p.role == role)
                .map(|(_, id)| (*id, port.to_string()))
                .collect()
        };
        let of = |rooms: &Option<HashSet<usize>>, all: Vec<(i64, String)>| -> Vec<(i64, String)> {
            let here = |t: &(i64, String)| {
                rooms
                    .as_ref()
                    .is_none_or(|r| room_of.get(&t.0).is_some_and(|i| r.contains(i)))
            };
            all.into_iter().filter(here).collect()
        };
        for n in &mut nets {
            n.to.extend(match n.name.as_str() {
                _ if n.kind == SystemKind::SupplyAir => of(&n.rooms, with("supply", "Air")),
                _ if n.kind == SystemKind::ReturnAir => of(&n.rooms, with("extract", "Air")),
                "Sprinkler" => with("sprinkler", "Inlet"),
                FIRE_WATER => pump
                    .map(|i: usize| (ids[i], "Inlet".to_string()))
                    .into_iter()
                    .collect(),
                "Heating" => with("radiator", "Supply"),
                "Heating return" => with("radiator", "Return"),
                "Chilled water" => with("cooling", "CHWS"),
                "Chilled water return" => with("cooling", "CHWR"),
                "Cold water" => cold.clone(),
                "Hot water" => hot.clone(),
                _ => vec![],
            });
            n.heads = (n.name == "Sprinkler").then_some(assume::HEADS);
        }
        // a system nothing was placed for may be asked for again once the building has its ends
        let with_ends = waste
            .iter()
            .chain(&nets)
            .filter(|n| !n.to.is_empty() || n.source.is_some())
            .map(|n| n.group);
        let took: HashSet<&str> = with_ends
            .chain(puts.iter().filter_map(|p| group_of(p.role)))
            .collect();
        self.rep.asked = self
            .asked
            .iter()
            .filter(|g| took.contains(g.as_str()))
            .cloned()
            .collect();
        // the devices of the power net are gathered storey by storey
        nets.retain(|n| !n.to.is_empty() || n.kind == SystemKind::Power);
        waste.append(&mut nets);
        self.route(waste, puts, ids, &room_of)
    }

    /// Hangs `count` of a family over a room, the flow of the room shared among them.
    #[allow(clippy::too_many_arguments)]
    fn hang(
        &mut self,
        puts: &mut Vec<Put>,
        room: usize,
        count: usize,
        half: f64,
        (family, ty): (&str, &str),
        flow: f64,
        role: &'static str,
    ) {
        let li = self.b.rooms[room].level;
        let Some(drop) = self.b.rooms[room].drop else {
            return;
        };
        let pts = self.b.ceiling(room, count, half);
        let share = (flow / pts.len().max(1) as f64 * 1000.0).round() / 1000.0;
        for p in &pts {
            let mut spec = self.b.device(li, family, ty, *p, drop);
            spec.flow = (share > 0.0).then_some(share);
            puts.push(Put {
                spec,
                room: Some(room),
                role,
            });
        }
    }

    /// The order the nets are routed in: one after another, but air systems of different storeys
    /// together, as long as none passes an earlier one of its own storey.
    fn waves(&self, nets: &[Net]) -> Result<Vec<Vec<usize>>, PlanError> {
        let air = |n: &Net| ddc_geom::mep::Domain::Duct == n.kind.domains()[0];
        let mut left: Vec<(usize, HashSet<i64>)> = vec![];
        for (k, n) in nets.iter().enumerate() {
            let on = if air(n) {
                self.requests(n)?.iter().map(|r| r.level).collect()
            } else {
                HashSet::new()
            };
            left.push((k, on));
        }
        let mut out = vec![];
        while !left.is_empty() {
            let mut wave = vec![left[0].0];
            let mut met = left[0].1.clone();
            if air(&nets[wave[0]]) {
                for (k, on) in left[1..].iter().take_while(|l| air(&nets[l.0])) {
                    if on.len() == 1 && left[0].1.len() == 1 && on.is_disjoint(&met) {
                        wave.push(*k);
                    }
                    met.extend(on);
                }
            }
            left.retain(|l| !wave.contains(&l.0));
            out.push(wave);
        }
        Ok(out)
    }

    /// Routes the nets in order, drains first, each clear of those before it and of the risers
    /// still to come.
    fn route(
        &mut self,
        mut nets: Vec<Net>,
        mut puts: Vec<Put>,
        mut ids: Vec<i64>,
        room_of: &HashMap<i64, usize>,
    ) -> Result<(), PlanError> {
        let levels: Vec<i64> = self.b.levels.iter().map(|l| l.id).collect();
        let mut served: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
        let mut wants: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
        // the stacks of one system are reported together
        let mut waste = (
            Net::new("drainage", "Waste", SystemKind::Sanitary, 0.07, 0.0),
            RouteMetrics::default(),
            vec![],
        );
        let total: usize = nets.iter().map(|n| n.to.len()).sum();
        if tracing() {
            ddc_model::perf::enable(true);
            split("placing");
        }
        let mut done = 0;
        let mut laid: HashSet<usize> = HashSet::new();
        // net, its ends, what was laid of it and why not all, its steps
        let mut came = vec![];
        for wave in self.waves(&nets)? {
            stopped()?;
            let first = &nets[wave[0]];
            // a system never keeps clear of its own riser, so the wave itself may be named too
            let ahead: Vec<&Net> = nets
                .iter()
                .enumerate()
                .filter(|(i, _)| !laid.contains(i))
                .map(|(_, n)| n)
                .collect();
            laid.extend(&wave);
            let mut keep: Vec<(String, i64, P, f64)> = ahead
                .iter()
                .filter_map(|o| o.riser.map(|p| (o, p)))
                .flat_map(|(o, p)| {
                    levels
                        .iter()
                        .map(move |l| (o.name.to_string(), *l, p, o.half))
                })
                .collect();
            // the connectors of plant still to be joined keep the way up or down free
            for (o, (comp, port)) in ahead
                .iter()
                .filter_map(|o| o.source.as_ref().map(|s| (o, s)))
            {
                let p = self.cx.ed.model.component_ports(Some(*comp))?;
                if let Some(p) = p.iter().find(|p| p.name == *port && p.dir.2.abs() > 0.5) {
                    keep.push((
                        o.name.to_string(),
                        self.level_of(*comp),
                        (p.at.0, p.at.1),
                        p.size / 2.0 + 0.05,
                    ));
                }
            }
            let t0 = web_time::Instant::now();
            let mut got = Got::new();
            let start = self.out.len();
            let own = wave.iter().map(|k| nets[*k].to.len()).sum();
            let of = phase(
                first.kind,
                (done, own, total),
                || -> Result<Vec<Vec<(i64, String)>>, PlanError> {
                    if first.kind == SystemKind::Power {
                        let (sum, why) = got.entry(first.name.clone()).or_default();
                        return Ok(vec![self.power(first, &puts, &ids, sum, why)?]);
                    }
                    let mut all = vec![];
                    for n in wave.iter().map(|k| &nets[*k]) {
                        let reqs = self.requests(n)?;
                        if reqs.is_empty() {
                            let (sum, why) = got.entry(n.name.clone()).or_default();
                            sum.failed.extend(n.to.iter().cloned());
                            why.push("no start: its plant is not on the storey of its ends and it has no riser".into());
                        }
                        all.extend(reqs);
                    }
                    if !all.is_empty() {
                        self.build(all, &keep, &mut got)?;
                    }
                    Ok(wave.iter().map(|k| nets[*k].to.clone()).collect())
                },
            )?;
            let names: Vec<&str> = wave.iter().map(|k| nets[*k].name.as_str()).collect();
            trace(&names.join(" + "), t0);
            for (k, to) in wave.iter().zip(of) {
                let (sum, why) = got.remove(&nets[*k].name).unwrap_or_default();
                done += nets[*k].to.len();
                came.push((*k, to, sum, why, start..self.out.len()));
            }
        }
        // a system the end came before is taken out whole: the next call lays it from its plant on
        let begun = |g: &str| {
            came.iter().any(|(k, _, sum, ..)| {
                nets[*k].group == g && nets[*k].name != FIRE_WATER && sum.runs > 0
            })
        };
        let left: BTreeSet<&'static str> = came
            .iter()
            .filter(|(k, _, _, why, _)| why.iter().any(|w| w == LATE) && !begun(nets[*k].group))
            .map(|(k, ..)| nets[*k].group)
            .collect();
        if !left.is_empty() {
            if left.len()
                == came
                    .iter()
                    .map(|(k, ..)| nets[*k].group)
                    .collect::<BTreeSet<_>>()
                    .len()
            {
                return Err(PlanError(NOTHING_IN_TIME.to_string()));
            }
            let steps = came
                .iter()
                .filter(|c| left.contains(nets[c.0].group))
                .map(|c| c.4.clone())
                .collect();
            self.take_out(&left, &nets, &mut puts, &mut ids, steps)?;
            came.retain(|c| !left.contains(nets[c.0].group));
        }
        for (k, to, sum, why, _) in came {
            let n = &nets[k];
            for t in &to {
                if let Some(r) = room_of.get(&t.0) {
                    wants.entry(n.group.to_string()).or_default().insert(*r);
                    if !sum.failed.contains(t) {
                        served.entry(n.group.to_string()).or_default().insert(*r);
                    }
                }
            }
            if n.kind == SystemKind::Sanitary {
                waste.0.to.extend(to);
                metrics(&mut waste.1, &sum);
                waste.2.extend(why);
                continue;
            }
            if n.source.is_none() && n.kind != SystemKind::Power {
                self.rep
                    .not_done
                    .push(format!("{}: it has no plant to come from", n.name));
            }
            let mut shown = Net::new(n.group, &n.name, n.kind, n.half, n.depth);
            shown.source = n.source.clone();
            shown.to = to;
            self.note(&shown, &sum, &why);
        }
        if !waste.0.to.is_empty() {
            self.note(&waste.0, &waste.1, &waste.2);
        }
        nets.retain(|n| !left.contains(n.group));
        self.left_open(&ids)?;
        self.unfed(&nets, &puts, &ids)?;
        self.site_points(&nets, &puts, &ids)?;
        self.crossings()?;
        self.rep.rooms = self.b.rooms.iter().filter(|r| !r.core()).count();
        self.rep.served = served.into_iter().map(|(k, v)| (k, v.len())).collect();
        for (g, all) in wants {
            let got = self.rep.served.get(&g).copied().unwrap_or(0);
            if got < all.len() {
                self.rep.not_done.push(format!(
                    "{g}: {got} of {} rooms with terminals are connected",
                    all.len()
                ));
            }
        }
        Ok(())
    }

    /// Takes the systems of `left` out of the draft and of the report: their terminals and plant,
    /// and the runs their `steps` made.
    fn take_out(
        &mut self,
        left: &BTreeSet<&'static str>,
        nets: &[Net],
        puts: &mut Vec<Put>,
        ids: &mut Vec<i64>,
        steps: Vec<std::ops::Range<usize>>,
    ) -> Result<(), PlanError> {
        let mut gone: Vec<(&'static str, i64)> = vec![];
        for s in steps.into_iter().flatten() {
            if let ModelStep::Mep { expect, .. } = &self.out[s] {
                gone.extend(
                    expect
                        .iter()
                        .filter(|k| matches!(k.0, "mep_run" | "opening")),
                );
            }
        }
        let feeds = |id: i64| {
            nets.iter()
                .find(|n| n.source.as_ref().is_some_and(|s| s.0 == id))
                .map(|n| n.group)
        };
        let group = |p: &Put, id: i64| group_of(p.role).or_else(|| feeds(id));
        let stays: Vec<bool> = puts
            .iter()
            .zip(&*ids)
            .map(|(p, id)| group(p, *id).is_none_or(|g| !left.contains(g)))
            .collect();
        // the plant of the report stands in the order of its units
        let mut units = puts
            .iter()
            .zip(&stays)
            .filter(|(p, _)| matches!(p.role, "plant" | "heater"))
            .map(|(_, s)| *s);
        self.rep.plant.retain(|_| units.next().unwrap_or(true));
        gone.extend(
            ids.iter()
                .zip(&stays)
                .filter(|(_, s)| !**s)
                .map(|(id, _)| ("comp", *id)),
        );
        let mut keep = stays.iter();
        puts.retain(|_| *keep.next().unwrap_or(&true));
        let mut keep = stays.iter();
        ids.retain(|_| *keep.next().unwrap_or(&true));
        for (table, id) in gone {
            stopped()?;
            push(self.cx, self.out, ModelStep::Delete { table, id })?;
        }
        let names: HashSet<&str> = nets
            .iter()
            .filter(|n| left.contains(n.group))
            .map(|n| n.name.as_str())
            .collect();
        self.rep
            .risers
            .retain(|r| r["system"].as_str().is_none_or(|s| !names.contains(s)));
        self.rep.left.extend(left.iter().map(|g| g.to_string()));
        self.asked.retain(|g| !left.contains(g.as_str()));
        self.rep.asked.retain(|g| !left.contains(g.as_str()));
        Ok(())
    }

    /// The connectors of what was placed that nothing joined and no system has named yet.
    fn left_open(&mut self, ids: &[i64]) -> Result<(), PlanError> {
        let m = &self.cx.ed.model;
        let placed: HashSet<i64> = ids.iter().copied().collect();
        let nodes = m.mep_network(None)?.nodes;
        let joined: HashSet<(i64, String)> = nodes
            .into_iter()
            .filter(|n| !n.arms.is_empty())
            .filter_map(|n| n.port)
            .collect();
        let rest: BTreeSet<(i64, String)> = m
            .component_ports(None)?
            .into_iter()
            .filter(|p| placed.contains(&p.comp))
            .map(|p| (p.comp, p.name))
            .filter(|p| !joined.contains(p) && !self.open.contains(p))
            .collect();
        if !rest.is_empty() {
            self.rep.open.insert("no network".to_string(), named(&rest));
        }
        self.rep.ends = self.open.iter().cloned().chain(rest).collect();
        Ok(())
    }

    /// Where water comes in, drains leave and power is taken from the site: what is laid up to
    /// there, its size and its flow.
    fn site_points(&mut self, nets: &[Net], puts: &[Put], ids: &[i64]) -> Result<(), PlanError> {
        let m = &self.cx.ed.model;
        let net = m.mep_network(None)?;
        let mut out = vec![];
        let level = |z: f64| {
            self.b
                .levels
                .iter()
                .rev()
                .find(|l| l.z <= z + 0.5)
                .unwrap_or(&self.b.levels[0])
                .name
                .clone()
        };
        for n in nets
            .iter()
            .filter(|n| n.name == "Cold water" || n.name == FIRE_WATER)
        {
            let Some(src) = &n.source else { continue };
            let Some(node) = net
                .nodes
                .iter()
                .find(|x| x.port.as_ref() == Some(src) && !x.arms.is_empty())
            else {
                continue;
            };
            let flow = match n.kind {
                SystemKind::Sprinkler => format!("{:.0} l/s", flow_of(m, n.to.iter())?),
                // the hot water is heated cold water
                _ => {
                    let hot = nets
                        .iter()
                        .filter(|o| o.kind == SystemKind::HotWater)
                        .flat_map(|o| &o.to);
                    format!(
                        "{:.1} l/s with every tap open",
                        flow_of(m, n.to.iter().chain(hot))?
                    )
                }
            };
            let size = m.mep_run(node.arms[0].0)?.size_label();
            let what = ("comp".to_string(), src.0);
            out.push(SitePoint {
                system: n.name.clone(),
                size,
                flow,
                what,
                level: level(node.at.2),
                at: node.at,
            });
        }
        let systems = m.mep_systems()?;
        for n in nets.iter().filter(|n| n.kind == SystemKind::Sanitary) {
            let (Some(p), Some(sys)) = (n.riser, systems.iter().find(|s| s.name == n.name)) else {
                continue;
            };
            let mut low: Option<(f64, i64)> = None;
            for id in m.mep_runs(Some(sys.id))? {
                for q in m.mep_run(id)?.points {
                    if dist((q.0, q.1), p) < 0.5 && low.is_none_or(|l| q.2 < l.0) {
                        low = Some((q.2, id));
                    }
                }
            }
            let Some((z, id)) = low else { continue };
            let flow = format!(
                "{:.1} l/s from {} fixtures",
                flow_of(m, n.to.iter())?,
                n.to.len()
            );
            let size = m.mep_run(id)?.size_label();
            let what = ("mep_run".to_string(), id);
            out.push(SitePoint {
                system: n.name.clone(),
                size,
                flow,
                what,
                level: self.b.levels[0].name.clone(),
                at: (p.0, p.1, z),
            });
        }
        if let Some((b, id)) = puts.iter().zip(ids).find(|(p, _)| p.role == "board") {
            let fed: Vec<(i64, String)> = puts
                .iter()
                .zip(ids)
                .filter(|(p, _)| p.powered())
                .map(|(_, id)| (*id, "Power".to_string()))
                .collect();
            let at = m
                .component_ports(Some(*id))?
                .iter()
                .find(|p| p.name == "Main")
                .map(|p| p.at);
            let flow = format!("{:.1} kW connected", flow_of(m, fed.iter())? / 1000.0);
            let (what, level) = (
                ("comp".to_string(), *id),
                self.b.levels.iter().find(|l| l.id == b.spec.place.level),
            );
            if let (Some(at), Some(l)) = (at, level) {
                out.push(SitePoint {
                    system: "Power".into(),
                    size: String::new(),
                    flow,
                    what,
                    level: l.name.clone(),
                    at,
                });
            }
        }
        self.rep.site = out;
        Ok(())
    }

    /// Parts of a system that hang together without its source: pipes and ducts that lead nowhere.
    /// Drains run to the ground and need none.
    fn unfed(&mut self, nets: &[Net], puts: &[Put], ids: &[i64]) -> Result<(), PlanError> {
        let m = &self.cx.ed.model;
        let mine: HashSet<i64> = ids
            .iter()
            .copied()
            .chain(nets.iter().flat_map(|n| n.to.iter().map(|t| t.0)))
            .collect();
        let sources: HashSet<&(i64, String)> =
            nets.iter().filter_map(|n| n.source.as_ref()).collect();
        // a board feeds its circuits; the boards themselves hang on the lowest one
        let boards: Vec<i64> = puts
            .iter()
            .zip(ids)
            .filter(|(p, _)| p.role == "board")
            .map(|(_, id)| *id)
            .collect();
        let feeds = |p: &(i64, String)| {
            sources.contains(p)
                || (boards.contains(&p.0) && (p.1 != "Main" || boards.first() == Some(&p.0)))
        };
        for s in m
            .mep_systems()?
            .into_iter()
            .filter(|s| s.kind != SystemKind::Sanitary)
        {
            let net = m.mep_network(Some(s.id))?;
            let mut up: Vec<usize> = (0..net.nodes.len()).collect();
            let root = |up: &[usize], mut i: usize| {
                while up[i] != i {
                    i = up[i];
                }
                i
            };
            for (_, a, b) in &net.edges {
                let (a, b) = (root(&up, *a), root(&up, *b));
                up[a.max(b)] = a.min(b);
            }
            let mut parts: BTreeMap<usize, (bool, Vec<(i64, String)>)> = BTreeMap::new();
            for (i, n) in net
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| !n.arms.is_empty())
            {
                let part = parts.entry(root(&up, i)).or_default();
                if let Some(p) = &n.port {
                    part.0 |= feeds(p);
                    part.1.push(p.clone());
                }
            }
            let cut: BTreeSet<(i64, String)> = parts
                .into_values()
                .filter(|p| !p.0)
                .flat_map(|p| p.1)
                .filter(|p| mine.contains(&p.0))
                .collect();
            if !cut.is_empty() {
                self.rep.unfed.insert(s.name, cut);
            }
        }
        Ok(())
    }

    /// Every place where the services lie in each other or in a beam or column.
    fn crossings(&mut self) -> Result<(), PlanError> {
        let t0 = web_time::Instant::now();
        let m = &self.cx.ed.model;
        let names: HashMap<i64, String> = m
            .mep_systems()?
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect();
        let side = |k: &(String, i64)| -> Result<(String, (String, i64)), PlanError> {
            Ok(match k.0.as_str() {
                "beam" => ("beam".into(), k.clone()),
                "wall" | "slab" => (k.0.clone(), k.clone()),
                "column" => ("column".into(), ("col".into(), k.1)),
                _ => (
                    names
                        .get(&m.mep_run(k.1)?.system)
                        .cloned()
                        .unwrap_or_default(),
                    ("mep_run".into(), k.1),
                ),
            })
        };
        for h in m.mep_crossings()? {
            let mut two = [side(&h.a)?, side(&h.b)?];
            two.sort();
            let [(sa, a), (sb, b)] = two;
            if tracing() {
                for (table, id) in [&a, &b] {
                    let run = (table == "mep_run").then(|| m.mep_run(*id).ok()).flatten();
                    eprintln!(
                        "MEP-CROSS {sa} / {sb} {:.2?} {table}:{id} {:?}",
                        h.at(),
                        run.map(|r| (r.section.shape, r.points))
                    );
                }
            }
            self.rep.crossings.push(Crossing {
                systems: format!("{sa} / {sb}"),
                level: h.level,
                a,
                b,
                at: h.at(),
            });
        }
        trace("crossings", t0);
        Ok(())
    }

    fn level_of(&self, comp: i64) -> i64 {
        let q = "SELECT level FROM comp WHERE id=?1";
        self.cx
            .ed
            .model
            .sql()
            .query_row(q, [comp], |r| r.get(0))
            .unwrap_or(0)
    }

    /// Power of every storey: its board on the common riser, lights and sockets in circuits.
    fn power(
        &mut self,
        n: &Net,
        puts: &[Put],
        ids: &[i64],
        sum: &mut RouteMetrics,
        why: &mut Vec<String>,
    ) -> Result<Vec<(i64, String)>, PlanError> {
        let mut all = vec![];
        let boards: Vec<(i64, i64)> = puts
            .iter()
            .zip(ids)
            .filter(|(p, _)| p.role == "board")
            .map(|(p, id)| (p.spec.place.level, *id))
            .collect();
        // every load of the storey: what this layout put, and what stood there before (appliances,
        // fittings) with a power connector no circuit holds yet
        let model = &self.cx.ed.model;
        let linked: HashSet<(i64, String)> = model
            .mep_port_links(None)?
            .into_iter()
            .filter(|l| l.system.is_some())
            .map(|l| (l.comp, l.connector))
            .collect();
        let mut on: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        for (p, id) in puts.iter().zip(ids).filter(|(p, _)| p.powered()) {
            on.entry(p.spec.place.level)
                .or_default()
                .push((*id, "Power".to_string()));
        }
        for (level, _) in &boards {
            let have = on.entry(*level).or_default();
            for t in model.mep_targets(*level, SystemKind::Power, None)? {
                if !linked.contains(&t) && !have.contains(&t) {
                    have.push(t);
                }
            }
        }
        // the board with the greatest load sizes the feeders
        let mut load: HashMap<i64, f64> = HashMap::new();
        for (level, d) in &on {
            for (id, port) in d {
                *load.entry(*level).or_default() += model.mep_port_flow(*id, port)?;
            }
        }
        let peak = load.values().copied().fold(0.0, f64::max);
        let feeder = n.riser.filter(|_| boards.len() > 1);
        let mut storeys = vec![];
        for (i, (level, board)) in boards.iter().enumerate() {
            let devices: Vec<(i64, String)> = on.get(level).cloned().unwrap_or_default();
            all.extend(devices.iter().cloned());
            let Some(l) = self
                .b
                .levels
                .iter()
                .find(|l| l.id == *level)
                .filter(|_| !devices.is_empty())
            else {
                continue;
            };
            let part = LayoutPart {
                layer: l.soffit - n.depth,
                hops: vec![l.under - 0.12, l.soffit - 0.2, l.soffit - 0.35],
                ceiling: l.under,
                soffit: l.soffit,
                riser: (0.0, peak, boards.len()),
                lowest: i == 0,
                ..LayoutPart::default()
            };
            storeys.push((*board, devices, *level, part));
        }
        let served = match feeder {
            Some(p) if storeys.len() > 1 => self.power_together(n, p, &storeys, sum)?,
            _ => HashSet::new(),
        };
        for (board, devices, level, part) in storeys.iter().filter(|s| !served.contains(&s.2)) {
            let mut left = vec![devices.clone()];
            let mut built = false;
            while let Some(d) = left.pop() {
                stopped()?;
                // the board is on the riser after the first part
                let riser = feeder.map(|p| (n.name.as_str(), p, !built));
                let planned = self.in_time(1, |m| {
                    m.mep_plan_power_in(*board, &d, *level, 0, Some(part.clone()), riser)
                });
                let done = match planned {
                    Ok(None) => {
                        sum.failed.extend(d);
                        if !why.iter().any(|w| w == LATE) {
                            why.push(LATE.to_string());
                        }
                        continue;
                    }
                    Ok(Some(p)) => {
                        let m = p.metrics;
                        if tracing() {
                            lost("Power", *level, &m);
                            eprintln!("  Power level {level} try 0 of {} ends: runs, missed {:?}, places and searches given up {:?}", d.len(), (m.runs, m.failed.len()), m.tried);
                        }
                        let r = push(self.cx, self.out, step(p.build));
                        if r.is_ok() {
                            self.declare();
                        }
                        r.map(|_| m)
                    }
                    Err(e) => Err(e),
                };
                stopped()?;
                match done {
                    Ok(m) => {
                        metrics(sum, &m);
                        built = true;
                    }
                    // one device the network cannot take must not leave the storey dark
                    Err(_) if d.len() > 1 && (feeder.is_some() || !built) => {
                        let (a, b) = d.split_at(d.len() / 2);
                        left.push(b.to_vec());
                        left.push(a.to_vec());
                    }
                    Err(e) => {
                        sum.failed.extend(d);
                        if !why.contains(&e.0) {
                            why.push(e.0);
                        }
                    }
                }
            }
        }
        Ok(all)
    }

    /// The boards of all storeys in one step; the levels that were built. The others, or all when
    /// the model refuses the step, are tried one by one afterwards.
    fn power_together(
        &mut self,
        n: &Net,
        riser: P,
        storeys: &[(i64, Vec<(i64, String)>, i64, LayoutPart)],
        sum: &mut RouteMetrics,
    ) -> Result<HashSet<i64>, PlanError> {
        let planned = self.in_time(storeys.len(), |m| {
            m.mep_plan_power_storeys(storeys, (n.name.as_str(), riser))
        });
        stopped()?;
        // the storey that cannot be planned names its reason when it is tried alone
        let Ok(Some((b, notes))) = planned else {
            return Ok(HashSet::new());
        };
        if b.runs.is_empty() || push(self.cx, self.out, step(b)).is_err() {
            stopped()?;
            return Ok(HashSet::new());
        }
        self.declare();
        let mut served = HashSet::new();
        for ((_, d, level, _), m) in storeys.iter().zip(notes) {
            let Ok(m) = m else { continue };
            if tracing() {
                lost("Power", *level, &m);
                eprintln!("  Power level {level} try 0 of {} ends: runs, missed {:?}, places and searches given up {:?}", d.len(), (m.runs, m.failed.len()), m.tried);
            }
            metrics(sum, &m);
            served.insert(*level);
        }
        Ok(served)
    }

    pub(super) fn assumptions(&mut self) {
        let mut v = vec![];
        let from = if self.b.guessed {
            "areas, 50 W/m2 heating and 60 W/m2 cooling, as the model gives no loads"
        } else {
            "the design loads of the rooms (room_loads)"
        };
        v.push(format!("demand from {from}"));
        if self.wants("ventilation") {
            v.push(format!(
                "outdoor air of the room loads, at least {} m3/h per m2; wet rooms and kitchens extract 5 m3/h per m2, at least {} m3/h; ducts at 5 m/s",
                assume::AIR_M2,
                assume::WET_EXTRACT
            ));
        }
        if self.wants("heating") {
            v.push(format!(
                "radiators of {} W, heating water {} K drop, pipes at 1.2 m/s",
                assume::RADIATOR_W,
                assume::HEAT_DT
            ));
        }
        if self.wants("cooling") {
            v.push(format!(
                "cassettes of {} W in rooms from {} W/m2, chilled water {} K rise",
                assume::CASSETTE_W,
                assume::COOL_FROM,
                assume::COOL_DT
            ));
        }
        if self.wants("sprinklers") {
            v.push(format!(
                "one sprinkler per {} m2, {} open together at 1.5 l/s, pipes at 4 m/s",
                assume::HEAD_M2,
                assume::HEADS
            ));
        }
        if self.wants("drainage") {
            v.push(format!(
                "drains fall {} %; stacks are capped at the top and below the lowest floor",
                assume::FALL
            ));
        }
        if self.wants("power") {
            v.push(format!(
                "cables fill conduits and trays {:.0} % at most; above a 32 mm conduit a cable tray",
                ddc_model::cable_fill_limit() * 100.0
            ));
        }
        if self.wants("power") {
            v.push(format!(
                "lighting {} lx in work rooms and {} lx elsewhere; one double socket per {} m2",
                assume::LUX_WORK,
                assume::LUX,
                assume::SOCKET_M2
            ));
        }
        self.rep.assumed.extend(v);
    }
}

/// Lays the services out on the draft and fills the report of the op.
pub(super) fn compile(
    cx: &mut CompileCx<'_>,
    op: &Layout,
    b: Building,
    out: &mut Vec<ModelStep>,
    end: End,
) -> Result<(), PlanError> {
    let area: f64 = b.rooms.iter().map(|r| r.area.area).sum();
    let mut asked = op.spec.systems.clone();
    if asked.is_empty() {
        let big = area >= assume::SPRINKLER_M2 || b.levels.len() >= assume::SPRINKLER_STOREYS;
        asked = SYSTEMS
            .iter()
            .filter(|s| big || **s != "sprinklers")
            .map(|s| s.to_string())
            .collect();
    }
    // laid out again: what an earlier end left out may be another item by now
    let left = op.report.lock().map(|r| r.left.clone()).unwrap_or_default();
    asked.retain(|s| !left.contains(s));
    if tracing() {
        eprintln!(
            "layout of {} levels, {} rooms, {area:.0} m2: {asked:?}",
            b.levels.len(),
            b.rooms.len()
        );
    }
    let from = out.len();
    let rep = Report {
        left,
        ..Report::default()
    };
    let mut run = Run {
        cx,
        out,
        b,
        rep,
        asked,
        spec: op.spec.clone(),
        open: BTreeSet::new(),
        end,
        from,
    };
    run.lay()?;
    run.assumptions();
    let rep = run.rep;
    if rep.systems.is_empty() {
        return Err(PlanError(format!(
            "nothing to lay out: {}",
            rep.not_done.join("; ")
        )));
    }
    if let Ok(mut r) = op.report.lock() {
        *r = rep;
    }
    Ok(())
}

/// Rooms without the height for services named in the reply.
const LOW_NAMED: usize = 12;
/// Crossings of one pair of systems named in the reply; the card shows all of them.
const CROSSINGS_NAMED: usize = 5;
const UNFINISHED: &str = "not finished: tell the person which systems are left (systems_left) and how many crossings, open ends and ends no plant feeds (no_source) are left, by system, and that the card shows them; never call the services complete";
const FIRE_WATER: &str = "Fire water";
const NOTHING_IN_TIME: &str = "the time of one call was over before a system was laid: name one system in systems, or lay it storey by storey with place_fixtures and route_mep";
/// How to go on after a call whose time was over.
const GO_ON: &str = "the time of this call was over: nothing of these is in the draft yet. Call layout_services again with systems set to this list; what is laid stays";
const PRELIMINARY: &str =
    "preliminary sizing from the assumptions below; a services engineer must verify it";
/// What no layout covers; the reply says so each time.
const LEFT: &str = "outdoor air intake, discharge and drain vents through the roof, condensate drains, valves, dampers, controls, the fuel or heat supply of the heat generator and the site networks beyond the points in site_connections";

/// Why a layout of `systems` (empty: what the building needs) is refused at once: the draft holds
/// one of them already, and a second would lie in the first after minutes of routing around it.
fn laid_already(items: &[crate::ai::plan::PlanItem], systems: &[String]) -> Option<String> {
    for i in items.iter().filter(|i| i.checked) {
        let Some((had, left)) = layout_of(&i.op).and_then(|l| {
            l.report
                .lock()
                .ok()
                .map(|r| (r.asked.clone(), r.left.clone()))
        }) else {
            continue;
        };
        let twice: Vec<&str> = had
            .iter()
            .filter(|h| systems.is_empty() || systems.contains(h))
            .map(String::as_str)
            .collect();
        if !twice.is_empty() {
            let rest = if left.is_empty() {
                String::new()
            } else {
                format!(" ({} it left)", left.join(", "))
            };
            return Some(format!(
                "item {} of the draft already lays out {}; to lay them out anew drop_item {} first, for other systems{rest} name them in systems",
                i.id,
                twice.join(", "),
                i.id
            ));
        }
    }
    None
}

/// Plan: the services of the whole building from one call.
pub fn layout_services(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if !crate::ai::mep_gate::is_on_now(&c.ed.model) {
        return Err(crate::ai::mep_gate::refused("layout_services"));
    }
    let mut systems: Vec<String> = vec![];
    for s in a["systems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
    {
        if !SYSTEMS.contains(&s) {
            return Err(CmdError::wire(
                ErrorCode::InvalidArgs,
                format!("systems: one of {}", SYSTEMS.join(", ")),
            ));
        }
        if !systems.iter().any(|x| x == s) {
            systems.push(s.to_string());
        }
    }
    if let Some(no) = laid_already(&c.plan.items, &systems) {
        return Err(CmdError::wire(ErrorCode::Conflict, no));
    }
    let shaft = match a["shaft"].as_str() {
        None => None,
        Some(s) => {
            let id = s.strip_prefix("shaft:").and_then(|s| s.parse::<i64>().ok());
            let id = id.ok_or("shaft: a placed shaft such as shaft:3")?;
            Some(c.ed.model.shaft(id).map_err(|e| e.to_string())?.ring)
        }
    };
    let plant = a["plant_room"]
        .as_str()
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty());
    // half of the call, from its start: writing, checking and showing the rest cannot be cut short
    let spent =
        crate::ai::tool_progress::running(&c.tools_now).map_or_else(Default::default, |r| r.1);
    let time = (crate::ai::tool_progress::time_of("layout_services") / 2).saturating_sub(spent);
    let end = match crate::ai::tool_progress::layout_plans(&c.tools_now) {
        Some(plans) => End::After(plans),
        None => End::At(web_time::Instant::now() + time),
    };
    let op = Layout::new(Spec {
        systems,
        plant,
        shaft,
    })
    .ending(end);
    let report = op.report.clone();
    let title = a["title"]
        .as_str()
        .map(fmt::text)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Building services".into());
    let why = crate::ai::tools_write::why_of(a);
    let live = crate::ai::tool_progress::current(&c.tools_now);
    let r = with_live(live, || {
        c.add_item(
            title,
            why,
            PlanOp::Mep(MepOp::Layout(Box::new(op))),
            cx.actor,
        )
    })?;
    let rep = report
        .lock()
        .map_err(|_| "the layout did not finish")?
        .clone();
    let mut out = Out::new(c.max_chars);
    out.put("item", &json!(r.0));
    out.put(
        "changes",
        &json!({"created": r.1 .0, "changed": r.1 .1, "deleted": r.1 .2}),
    );
    out.put("status", &json!(PRELIMINARY));
    if !rep.left.is_empty() {
        out.put(
            "systems_left",
            &json!({"systems": rep.left, "go_on": GO_ON}),
        );
    }
    if !rep.left.is_empty()
        || !rep.crossings.is_empty()
        || !rep.ends.is_empty()
        || !rep.unfed.is_empty()
    {
        out.put("unfinished", &json!(UNFINISHED));
    }
    let crossed: Vec<J> = rep
        .crossed()
        .into_iter()
        .map(|(s, n)| {
            let at: Vec<String> = rep
                .crossings
                .iter()
                .filter(|c| c.systems == s)
                .take(CROSSINGS_NAMED)
                .map(|c| {
                    let [x, y, z] = c.at.map(|v| (v * 100.0).round() / 100.0);
                    format!("{}:{} x {}:{} at {x}, {y}, {z}", c.a.0, c.a.1, c.b.0, c.b.1)
                })
                .collect();
            json!({"systems": s, "count": n, "at": at})
        })
        .collect();
    out.put("crossings", &json!(crossed));
    out.put("rooms", &json!({"total": rep.rooms, "served": rep.served}));
    out.put("not_done", &json!(rep.not_done));
    // component ids by system and connector; before the lists, which a short reply cuts
    out.put("not_connected", &json!(rep.open));
    if !rep.unfed.is_empty() {
        let cut: BTreeMap<&str, J> = rep
            .unfed
            .iter()
            .map(|(s, e)| (s.as_str(), json!({"ends": e.len(), "at": named(e)})))
            .collect();
        out.put("no_source", &json!(cut));
    }
    out.list("systems", &rep.systems);
    out.list("plant", &rep.plant);
    out.put("assumptions", &json!(rep.assumed));
    let site: Vec<J> = rep
        .site
        .iter()
        .map(|s| {
            let at = [fmt::num(s.at.0), fmt::num(s.at.1), fmt::num(s.at.2)];
            let mut o = json!({"system": s.system, "flow": s.flow, "level": s.level, "at": at, "id": format!("{}:{}", s.what.0, s.what.1)});
            if !s.size.is_empty() {
                o["size"] = json!(s.size);
            }
            o
        })
        .collect();
    out.put("site_connections", &json!(site));
    out.put("not_drawn", &json!(LEFT));
    out.list("risers", &rep.risers);
    Ok(out.finish().into())
}
