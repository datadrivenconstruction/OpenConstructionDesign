// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Units in the line of a run. A family with two opposite connectors on one axis (a valve, a
//! meter, a damper, an inline pump) is inserted by cutting the run: the unit turns onto the axis
//! and both cut ends sit on its connectors. Taken out again, the two ends meet. A run whose
//! connector has another size gets a short piece of that size, and the network puts the reducer
//! between the two.

use ddc_geom::math::{v3, V3};
use ddc_geom::mep::{apply_slope, part_roll, transition_length, Domain, PipeMaterial, Section, Shape};

use super::check::nominal_mm;
use super::follow::{at, followed, is_held, warn};
use super::manual::{accepts, link_port, same_net};
use super::split::{resized, NewSize};
use super::{invalid, nearest_on, p3, read_run, MepIssue, RunSpec, WorldPort, PORT_TOL, TOL};
use crate::joints::{split_rotation, turn_onto};
use crate::{CompCategory as Category, CompHost, CompSpec, Error, Hosting, Lod, Model, Placement};

/// Shortest straight between a run end and a unit, m.
const END_LEG: f64 = 0.1;
/// Shortest piece laid between a reducer and a connector, m.
const MIN_PIECE: f64 = 0.1;
/// A click this close to a run's axis in plan means the run, m.
const PICK: f64 = 0.15;
/// A connector axis this far above the unit's base, over its own radius: the unit stands on
/// feet, it is not hung by its line, m.
const STANDS: f64 = 0.15;
/// A standing unit takes a run in plan only this close to its connectors in height, m.
const STAND_GAP: f64 = 0.5;

/// Pairs of connectors that sit in one line: same network, facing apart along one axis.
pub(super) fn inline_pairs(ports: &[WorldPort]) -> Vec<(WorldPort, WorldPort)> {
    let mut out = vec![];
    for (i, a) in ports.iter().enumerate() {
        for b in &ports[i + 1..] {
            let line = at(b.at) - at(a.at);
            if a.comp != b.comp || !same_net(a.domain, b.domain) || line.len() <= 2.0 * PORT_TOL {
                continue;
            }
            let (da, db) = (at(a.dir).normalized(), at(b.dir).normalized());
            if da.dot(db) < -0.999 && line.normalized().dot(db) > 0.999 {
                out.push((a.clone(), b.clone()));
            }
        }
    }
    out
}

/// The catalog size of a pipe on a connector: the nearest within 5 %, else the next larger.
fn pipe_dn(s: &RunSpec, port_mm: f64) -> Option<u32> {
    let sizes: Vec<u32> =
        s.material.unwrap_or(PipeMaterial::Steel).sizes().iter().map(|x| x.dn).collect();
    let off = |dn: &u32| (f64::from(*dn) - port_mm).abs();
    let near = sizes.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b)))?;
    if off(&near) <= (0.05 * port_mm).max(1.0) {
        return Some(near);
    }
    sizes.into_iter().filter(|d| f64::from(*d) >= port_mm).min()
}

/// Whether the run's size is that of the connector.
pub(super) fn fits(s: &RunSpec, p: &WorldPort) -> bool {
    let eq = |a: f64, b: f64| (a - b).abs() <= 1e-3 + 1e-9;
    match (s.section.domain, s.section.shape) {
        (Domain::CableTray, _) => true,
        (Domain::Pipe, _) => {
            let (mm, run) = (p.size * 1000.0, nominal_mm(s));
            // a feeder takes the next larger size of its catalog
            (run - mm).abs() <= (0.05 * mm).max(1.0)
                || s.dn.is_some_and(|dn| {
                    f64::from(dn) >= mm
                        && !s
                            .material
                            .unwrap_or(PipeMaterial::Steel)
                            .sizes()
                            .iter()
                            .any(|x| f64::from(x.dn) >= mm && x.dn < dn)
                })
        }
        (_, Shape::Round { d }) => eq(d, p.size),
        (_, sh) => {
            let (w, h) = sh.wh();
            p.height.is_some_and(|ph| (eq(w, p.size) && eq(h, ph)) || (eq(w, ph) && eq(h, p.size)))
        }
    }
}

/// The run's size at the connector, in the run's own shape where the connector allows it.
fn wanted(s: &RunSpec, p: &WorldPort) -> Option<NewSize> {
    if s.section.domain == Domain::Pipe {
        return pipe_dn(s, p.size * 1000.0).map(NewSize::Dn);
    }
    let round = NewSize::Shape(Shape::Round { d: p.size });
    let Some(ph) = p.height else { return Some(round) };
    let (rw, rh) = s.section.shape.wh();
    let (w, h) = if (rw >= rh) == (p.size >= ph) { (p.size, ph) } else { (ph, p.size) };
    Some(match s.section.shape {
        Shape::Round { .. } => round,
        Shape::Oval { .. } => NewSize::Shape(Shape::Oval { w, h }),
        Shape::Rect { .. } => NewSize::Shape(Shape::Rect { w, h }),
    })
}

fn piece_len(a: &Section, b: &Section) -> f64 {
    transition_length(a, b).max(MIN_PIECE)
}

/// The part `v` of the run `s` with axis `whole`: it keeps its fall as a number where the points
/// have it, and its section the turn it had.
fn part_of(s: &RunSpec, whole: &[V3], v: Vec<V3>, caps: (bool, bool)) -> RunSpec {
    let falls = s.slope != 0.0
        && apply_slope(&v, s.slope).iter().zip(&v).all(|(a, b)| (*a - *b).len() < 1e-6);
    RunSpec {
        roll: s.roll.map(|r| part_roll(whole, r, &v)),
        slope: if falls { s.slope } else { 0.0 },
        points: v.into_iter().map(p3).collect(),
        caps,
        ..s.clone()
    }
}

/// One end of a run; `far` is the other end of a straight one.
pub(super) struct RunEnd {
    pub(super) at: V3,
    pub(super) far: Option<V3>,
    pub(super) run: i64,
    dom: Domain,
}

/// Run ends sorted by x, to be asked by place.
pub(super) struct RunEnds(Vec<RunEnd>);

impl RunEnds {
    fn near(&self, p: V3) -> impl Iterator<Item = &RunEnd> {
        let from = self.0.partition_point(|e| e.at.x < p.x - PORT_TOL);
        self.0[from..]
            .iter()
            .take_while(move |e| e.at.x <= p.x + PORT_TOL)
            .filter(move |e| (e.at - p).len() < PORT_TOL)
    }

    /// Ends at `p` of network type `dom`.
    pub(super) fn at(&self, p: V3, dom: Domain) -> impl Iterator<Item = &RunEnd> {
        self.near(p).filter(move |e| same_net(e.dom, dom))
    }

    pub(super) fn any_at(&self, p: V3) -> bool {
        self.near(p).next().is_some()
    }

    /// Runs with an end at `p`, each once, by id.
    pub(super) fn ids(&self, p: V3, dom: Domain) -> Vec<i64> {
        let mut out: Vec<i64> = self.at(p, dom).map(|e| e.run).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Where a unit goes: its connectors, the run and the point of its axis.
struct Seat {
    ports: (WorldPort, WorldPort),
    run: i64,
    system: i64,
    leg: usize,
    q: V3,
}

/// Two run ends a unit stands between: (run, its start is there).
struct Gap {
    system: i64,
    ends: [(i64, bool); 2],
    mid: V3,
}

// the whole-model recompute that seating did before, for the test that compares both
#[cfg(test)]
thread_local!(pub(super) static SEAT_BY_FULL_RECOMPUTE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

impl Model {
    /// The ends of all runs, read once.
    pub(super) fn run_ends(&self) -> Result<RunEnds, Error> {
        let mut out = vec![];
        for run in self.mep_runs(None)? {
            let Ok(s) = read_run(&self.db, run) else { continue };
            let q = s.pts();
            if q.len() < 2 {
                continue;
            }
            let (first, last, dom) = (q[0], q[q.len() - 1], s.section.domain);
            let straight = q.len() == 2;
            out.push(RunEnd { at: first, far: straight.then_some(last), run, dom });
            out.push(RunEnd { at: last, far: straight.then_some(first), run, dom });
        }
        out.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
        Ok(RunEnds(out))
    }

    /// Another run of the system ends on the stretch `a`-`b` of run `run`.
    fn tapped(&self, run: i64, system: i64, a: V3, b: V3) -> Result<bool, Error> {
        for id in self.mep_runs(Some(system))? {
            if id == run {
                continue;
            }
            let p = read_run(&self.db, id)?.pts();
            if p.len() >= 2 && [p[0], p[p.len() - 1]].iter().any(|e| nearest_on(&[a, b], *e).2 < PORT_TOL) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Run `id` with its end at `near` is only the short piece behind a reducer: the run it
    /// continues.
    fn reduced_from(&self, id: i64, s: &RunSpec, near: V3) -> Result<Option<RunSpec>, Error> {
        let p = s.pts();
        if p.len() != 2 {
            return Ok(None);
        }
        let far = if (p[0] - near).len() < (p[1] - near).len() { p[1] } else { p[0] };
        let u = (far - near).normalized();
        let mut found: Option<RunSpec> = None;
        for oid in self.mep_runs(Some(s.system))? {
            if oid == id {
                continue;
            }
            let o = read_run(&self.db, oid)?;
            let q = o.pts();
            if q.len() < 2 {
                continue;
            }
            let last = q.len() - 1;
            for (e, n) in [(q[0], q[1]), (q[last], q[last - 1])] {
                if (e - far).len() >= TOL {
                    continue;
                }
                if found.is_some() || (n - e).normalized().dot(u) < 1.0 - 1e-6 {
                    return Ok(None);
                }
                found = Some(o.clone());
            }
        }
        let len = (far - near).len();
        Ok(found.filter(|o| {
            o.section.shape != s.section.shape && len <= 3.0 * piece_len(&o.section, &s.section)
        }))
    }

    /// Run `id` with an end on `port` takes the connector's size there: a feeder or a piece
    /// behind a reducer as a whole, any other run by a reducer near the connector. Where there is
    /// no room, a run smaller than the connector stays with a warning and a larger one is refused.
    pub(super) fn fit_end(&mut self, id: i64, port: &WorldPort) -> Result<(), Error> {
        let s = read_run(&self.db, id)?;
        if fits(&s, port) {
            return Ok(());
        }
        let near = at(port.at);
        let r = match wanted(&s, port).map(|w| resized(&s, w)) {
            Some(Ok(new)) => self.fit_to(id, &s, &new, near),
            _ => invalid("mep.err.no_size"),
        };
        match r {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(e) => {
                let (port_mm, run_mm) = (port.size * 1000.0, nominal_mm(&s));
                if port_mm <= run_mm {
                    return Err(e);
                }
                warn(s.system, MepIssue::PortSize {
                    comp: port.comp,
                    connector: port.name.clone(),
                    run: id,
                    port_mm,
                    run_mm,
                });
                Ok(())
            }
            ok => ok,
        }
    }

    /// Nominal size of run `id` and of the connector it ends on, mm, while the run is the
    /// larger one and does not fit it: the state [`Model::fit_end`] refuses.
    pub fn mep_misfit(&self, id: i64, comp: i64, connector: &str) -> Option<(f64, f64)> {
        let s = read_run(&self.db, id).ok()?;
        let port = self.world_port(comp, connector).ok()?;
        let pts = s.pts();
        let on = [pts.first()?, pts.last()?].iter().any(|e| (**e - at(port.at)).len() < PORT_TOL);
        let (port_mm, run_mm) = (port.size * 1000.0, nominal_mm(&s));
        (on && !fits(&s, &port) && port_mm <= run_mm).then_some((run_mm, port_mm))
    }

    fn fit_to(&mut self, id: i64, s: &RunSpec, new: &RunSpec, near: V3) -> Result<(), Error> {
        let feeder: i64 =
            self.db.query_row("SELECT count(*) FROM mep_port WHERE stub=?1", [id], |r| r.get(0))?;
        if feeder == 0 && self.reduced_from(id, s, near)?.is_none() {
            match self.reduce_end(id, s, new, near) {
                Err(e) if !matches!(e, Error::Cancelled) && self.is_short(id, s, new, near)? => {}
                r => return r,
            }
        }
        self.mep_group("mep_run_edit", |m| {
            let was_ok = m.net_builds(s.system);
            m.update_mep_run(id, new)?;
            m.mep_valid(s.system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))
        })
    }

    /// Too short for a reducer of its own, free of taps and of another connector.
    fn is_short(&self, id: i64, s: &RunSpec, new: &RunSpec, near: V3) -> Result<bool, Error> {
        let p = s.pts();
        if p.len() != 2 || (p[1] - p[0]).len() > 2.0 * piece_len(&s.section, &new.section) {
            return Ok(false);
        }
        let far = if (p[0] - near).len() < (p[1] - near).len() { p[1] } else { p[0] };
        let u = (far - near).normalized();
        let step = 2.0 * PORT_TOL;
        let on_port = self
            .component_ports(None)?
            .iter()
            .any(|q| same_net(q.domain, s.section.domain) && (at(q.at) - far).len() < PORT_TOL);
        Ok(!on_port && !self.tapped(id, s.system, near + u * step, far - u * step)?)
    }

    /// Cuts the end of run `id` at `near` off as a short piece of the size of `new`; the run
    /// keeps its id.
    fn reduce_end(&mut self, id: i64, s: &RunSpec, new: &RunSpec, near: V3) -> Result<(), Error> {
        let pts = s.pts();
        let last = pts.len() - 1;
        let start = (pts[0] - near).len() <= (pts[last] - near).len();
        let (e, n) = if start { (pts[0], pts[1]) } else { (pts[last], pts[last - 1]) };
        let piece = piece_len(&s.section, &new.section);
        let bend = if last > 1 { s.radius(false).max(s.radius(true)) } else { 0.0 };
        let leg = n - e;
        let u = leg.normalized();
        // half of the reducer lies on each side of the cut
        if leg.len() < 1.5 * piece + bend + 2.0 * PORT_TOL
            || self.tapped(id, s.system, e + u * (2.0 * PORT_TOL), e + u * (1.5 * piece))?
        {
            return invalid("mep.err.no_room");
        }
        let c = e + u * piece;
        let mut rest = pts.clone();
        rest[if start { 0 } else { last }] = c;
        let (cut, caps, own) = if start {
            (vec![e, c], (false, s.caps.1), (s.caps.0, false))
        } else {
            (vec![c, e], (s.caps.0, false), (false, s.caps.1))
        };
        let main = part_of(s, &pts, rest, caps);
        let end = part_of(new, &pts, cut, own);
        self.mep_group("mep_transition", |m| {
            let was_ok = m.net_builds(s.system);
            m.update_mep_run(id, &main)?;
            m.add_mep_run(&end)?;
            m.mep_valid(s.system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))
        })
    }

    /// Adds a component; one that belongs in a line goes into the run it is put on (see
    /// [`Model::mep_place_on`] for `plan`). One undo step.
    pub fn mep_add_component(&mut self, s: &CompSpec, plan: bool) -> Result<i64, Error> {
        self.mep_group("comp_add", |m| {
            let comp = m.add_component(s)?;
            if m.regen.held && m.any_ports(&[comp])? {
                crate::components::regenerate_ids(&m.db, &[comp].into())?;
            }
            m.seat(comp, plan, None)?;
            Ok(comp)
        })
    }

    /// Held derived tables: only these units' connectors are needed to seat them, and a full
    /// recompute for each batch of a large Apply costs seconds.
    fn ports_for_seating(&mut self, comps: &[i64]) -> Result<(), Error> {
        #[cfg(test)]
        if SEAT_BY_FULL_RECOMPUTE.get() {
            return self.place_ports(comps);
        }
        if self.regen.held && self.any_ports(comps)? {
            // the checks of a join read every connector of the model, so none may be left underived
            let mut ids: std::collections::BTreeSet<i64> = comps.iter().copied().collect();
            let mut st = self.db.prepare("SELECT id FROM comp c WHERE NOT EXISTS(SELECT 1 FROM comp_qty q WHERE q.comp=c.id)")?;
            for id in st.query_map([], |r| r.get(0))? {
                ids.insert(id?);
            }
            crate::components::regenerate_ids(&self.db, &ids)?;
        }
        Ok(())
    }

    /// Puts those of `comps` that lie on the axis of a run and belong in a line into that run.
    pub fn mep_seat_inline(&mut self, comps: &[i64]) -> Result<(), Error> {
        if self.mep_runs(None)?.is_empty() {
            return Ok(());
        }
        self.ports_for_seating(comps)?;
        for &c in comps {
            self.seat(c, false, None)?;
        }
        Ok(())
    }

    /// Inserts component `comp` into the run it was put on; the names of the connectors joined,
    /// none when it is no unit for a line or there is no such run. In plan a run without room
    /// refuses; elsewhere the component stays where it was put, with a warning.
    pub(super) fn seat(
        &mut self,
        comp: i64,
        plan: bool,
        system: Option<i64>,
    ) -> Result<Vec<String>, Error> {
        if !self.any_ports(&[comp])? {
            return Ok(vec![]);
        }
        let Some(seat) = self.find_seat(comp, plan, system)? else { return Ok(vec![]) };
        let sys = [seat.system];
        let pre = self.follow_begin(&sys);
        let r = self.mep_group("mep_connect", |m| m.sit(comp, &seat));
        let (a, b) = (seat.ports.0.name, seat.ports.1.name);
        match r {
            Ok(flow_unknown) => {
                if plan {
                    warn(seat.system, MepIssue::RunCut { comp, run: seat.run });
                }
                if flow_unknown {
                    warn(seat.system, MepIssue::FlowCheck { comp, run: seat.run });
                }
                self.follow_end(&sys, pre, true);
                Ok(vec![a, b])
            }
            Err(e) if plan || matches!(e, Error::Cancelled) => {
                self.follow_end(&sys, pre, false);
                Err(e)
            }
            Err(_) => {
                warn(seat.system, MepIssue::NotConnected { comp, connector: a });
                self.follow_end(&sys, pre, true);
                Ok(vec![])
            }
        }
    }

    fn find_seat(&self, comp: i64, plan: bool, system: Option<i64>) -> Result<Option<Seat>, Error> {
        let runs = self.mep_runs(system)?;
        let spec = self.component(comp)?;
        if runs.is_empty() || matches!(spec.host, CompHost::Wall(_)) {
            return Ok(None);
        }
        let pairs = inline_pairs(&self.component_ports(Some(comp))?);
        if pairs.is_empty() {
            return Ok(None);
        }
        let (fam, ..) = self.component_built(comp, Lod::Coarse)?;
        // equipment of the floor stays at it however low its axis; a line accessory is put on a
        // floor by default only and takes the height of its run
        let floor_equipment = fam.hosting == Hosting::Floor && fam.category == Category::Equipment;
        let kinds = self.system_kinds()?;
        let origin = at(self.component_quantities(comp)?.placement.origin);
        let mut best: Option<(f64, Seat)> = None;
        for run in runs {
            let Ok(s) = read_run(&self.db, run) else { continue };
            let pts = s.pts();
            let Some(kind) = kinds.iter().find(|k| k.0 == s.system).map(|k| k.1) else { continue };
            if pts.len() < 2 || is_held(run) || (plan && s.level != spec.level) {
                continue;
            }
            let (w, h) = s.section.outer().wh();
            let body = w.max(h) / 2.0;
            for (a, b) in &pairs {
                if !same_net(a.domain, s.section.domain) || !accepts(a, kind) || !accepts(b, kind) {
                    continue;
                }
                let ends = [pts[0], pts[pts.len() - 1]];
                if ends.iter().any(|e| [a, b].iter().any(|p| (at(p.at) - *e).len() < PORT_TOL)) {
                    // already connected
                    return Ok(None);
                }
                let (leg, q, d, reach) = if plan {
                    let Some((leg, q, d)) = nearest_in_plan(&pts, origin) else { continue };
                    let z = (a.at.2 + b.at.2) / 2.0;
                    let stands = z - origin.z > a.height.unwrap_or(a.size) / 2.0 + STANDS;
                    if (stands || floor_equipment) && (q.z - z).abs() > STAND_GAP {
                        continue;
                    }
                    (leg, q, d, body.max(PICK))
                } else {
                    let (q, leg, d) = nearest_on(&pts, (at(a.at) + at(b.at)) * 0.5);
                    (leg, q, d, body)
                };
                if d <= reach && best.as_ref().is_none_or(|x| d < x.0 - 1e-9) {
                    let ports = (a.clone(), b.clone());
                    best = Some((d, Seat { ports, run, system: s.system, leg, q }));
                }
            }
        }
        Ok(best.map(|x| x.1))
    }

    /// Which of the two connectors a pump, fan or check valve takes the medium in by: Some(true)
    /// the first. None for any other unit; Some(None) when the names do not tell.
    fn inlet(&self, comp: i64, ports: &(WorldPort, WorldPort)) -> Result<Option<Option<bool>>, Error> {
        let (fam, ..) = self.component_built(comp, Lod::Coarse)?;
        if !matches!(fam.ifc.0.as_str(), "IfcPump" | "IfcFan") && fam.ifc.1 != "CHECK" {
            return Ok(None);
        }
        let is = |p: &WorldPort, words: [&str; 2]| {
            let n = p.name.to_ascii_lowercase();
            words.iter().any(|w| n.starts_with(w))
        };
        let (into, out) = (["in", "suction"], ["out", "discharge"]);
        let (a, b) = ports;
        Ok(Some(if is(a, into) || is(b, out) {
            Some(true)
        } else if is(b, into) || is(a, out) {
            Some(false)
        } else {
            None
        }))
    }

    /// Turns the unit onto the run, cuts the run and joins both ends to it. True: the unit has
    /// a flow direction that could not be taken from the system.
    fn sit(&mut self, comp: i64, seat: &Seat) -> Result<bool, Error> {
        let was_ok = self.net_builds(seat.system);
        let s = read_run(&self.db, seat.run)?;
        let pts = s.pts();
        let last = pts.len() - 1;
        let (p0, p1) = (pts[seat.leg], pts[seat.leg + 1]);
        let (u, len) = ((p1 - p0).normalized(), (p1 - p0).len());
        let (a, b) = (at(seat.ports.0.at), at(seat.ports.1.at));
        let half = (b - a).len() / 2.0;
        // a unit put near a bend or an end slides along the leg until it has room
        let bend = s.radius(false).max(s.radius(true)) + END_LEG / 2.0;
        let room = |corner: bool| half + if corner { bend } else { END_LEG };
        let (lo, hi) = (room(seat.leg > 0), len - room(seat.leg + 1 < last));
        if lo > hi {
            return invalid("mep.err.no_room");
        }
        let q = p0 + u * (seat.q - p0).dot(u).clamp(lo, hi);
        let out = (b - a).normalized();
        let mut axis = if out.dot(u) < -1e-6 { u * -1.0 } else { u };
        let mut flow_unknown = false;
        if let Some(first) = self.inlet(comp, &seat.ports)? {
            match (first, self.flow_sense(seat.system, seat.run, seat.q)?) {
                (Some(first), Some(sense)) => axis = u * if first { sense } else { -sense },
                _ => flow_unknown = true,
            }
        }

        let old = self.component_quantities(comp)?.placement;
        let (turn, _) = turn_onto([out.x, out.y, out.z], [axis.x, axis.y, axis.z]);
        let own = Placement { mirror: false, ..old }.matrix();
        let mut r = [[0.0; 3]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, c) in row.iter_mut().enumerate() {
                *c = (0..3).map(|k| turn[i][k] * own[k * 4 + j]).sum();
            }
        }
        let (rotation, tilt) = split_rotation(&r);
        let arm = (a + b) * 0.5 - at(old.origin);
        let to = |k: usize| turn[k][0] * arm.x + turn[k][1] * arm.y + turn[k][2] * arm.z;
        let origin = q - v3(to(0), to(1), to(2));
        let mut spec = self.component(comp)?;
        let floor: f64 =
            self.db.query_row("SELECT elevation FROM level WHERE id=?1", [spec.level], |r| r.get(0))?;
        spec.at = (origin.x, origin.y, origin.z - floor);
        spec.rotation = rotation;
        spec.tilt = tilt;
        spec.host = CompHost::None;
        self.update_component(comp, &spec)?;
        if self.regen.held {
            crate::components::regenerate_ids(&self.db, &[comp].into())?;
        }

        let mut now = [
            self.world_port(comp, &seat.ports.0.name)?,
            self.world_port(comp, &seat.ports.1.name)?,
        ];
        let along = |p: &WorldPort| (at(p.at) - p0).dot(u);
        if along(&now[0]) > along(&now[1]) {
            now.swap(0, 1);
        }
        let (c0, c1) = (at(now[0].at), at(now[1].at));
        // a family placed by other rules than its own frame did not land on the axis
        if [c0, c1].iter().any(|c| (*c - p0 - u * (*c - p0).dot(u)).len() > TOL)
            || self.tapped(seat.run, seat.system, c0, c1)?
        {
            return invalid("mep.err.no_room");
        }
        let mut head: Vec<V3> = pts[..=seat.leg].to_vec();
        head.push(c0);
        let mut tail = vec![c1];
        tail.extend_from_slice(&pts[seat.leg + 1..]);
        let head = part_of(&s, &pts, head, (s.caps.0, false));
        let tail = part_of(&s, &pts, tail, (false, s.caps.1));
        // a feeder stays with the device it belongs to
        let (first, second) = if self.feeds_at_end(seat.run, &pts)? {
            self.update_mep_run(seat.run, &tail)?;
            (self.add_mep_run(&head)?, seat.run)
        } else {
            self.update_mep_run(seat.run, &head)?;
            (seat.run, self.add_mep_run(&tail)?)
        };
        for p in &now {
            self.op("mep_port_link", |db| {
                Ok(((), comp, link_port(db, comp, &p.name, seat.system, None)?))
            })?;
        }
        self.mep_valid(seat.system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))?;
        followed();
        self.fit_end(first, &now[0])?;
        self.fit_end(second, &now[1])?;
        Ok(flow_unknown)
    }

    /// Run `id` is the feeder of a device at its last point.
    fn feeds_at_end(&self, id: i64, pts: &[V3]) -> Result<bool, Error> {
        let Some(l) = self.mep_port_links(None)?.into_iter().find(|l| l.stub == Some(id)) else {
            return Ok(false);
        };
        let Ok(p) = self.world_port(l.comp, &l.connector) else { return Ok(false) };
        let far = |q: V3| (q - at(p.at)).len();
        Ok(far(pts[pts.len() - 1]) < far(pts[0]))
    }

    /// Runs `f`, which deletes component `comp`. The ends of the two runs it stood between in one
    /// line meet; ends that cannot stay open and are reported. One undo step.
    pub(crate) fn mep_close_gap<T>(
        &mut self,
        kind: &str,
        comp: i64,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some(gap) = self.gap_of(comp).unwrap_or_default() else { return f(self) };
        let sys = [gap.system];
        let pre = self.follow_begin(&sys);
        let r = self.mep_group(kind, |m| {
            let out = f(m)?;
            followed();
            match m.close_gap(&gap) {
                Err(Error::Cancelled) => Err(Error::Cancelled),
                Err(_) => {
                    let issue = MepIssue::GapOpen { run: gap.ends[0].0, other: gap.ends[1].0 };
                    warn(gap.system, issue);
                    Ok(out)
                }
                Ok(()) => Ok(out),
            }
        });
        self.follow_end(&sys, pre, r.is_ok());
        r
    }

    fn gap_of(&self, comp: i64) -> Result<Option<Gap>, Error> {
        if !self.any_ports(&[comp])? {
            return Ok(None);
        }
        // a device with a feeder of its own takes it along
        if self.mep_port_links(None)?.iter().any(|l| l.comp == comp && l.stub.is_some()) {
            return Ok(None);
        }
        let pairs = inline_pairs(&self.component_ports(Some(comp))?);
        if pairs.is_empty() {
            return Ok(None);
        }
        let index = self.run_ends()?;
        for (a, b) in pairs {
            let line = (at(b.at) - at(a.at)).normalized();
            let mut ends = vec![];
            for (p, out) in [(&a, line * -1.0), (&b, line)] {
                let [id] = index.ids(at(p.at), p.domain)[..] else { break };
                let s = read_run(&self.db, id)?;
                let q = s.pts();
                let start = (q[0] - at(p.at)).len() < PORT_TOL;
                let (e, n) = if start { (q[0], q[1]) } else { (q[q.len() - 1], q[q.len() - 2]) };
                if is_held(id) || (n - e).normalized().dot(out) < 1.0 - 1e-6 {
                    break;
                }
                ends.push((id, start, s.system));
            }
            if let [x, y] = ends[..] {
                if x.0 != y.0 && x.2 == y.2 {
                    let mid = (at(a.at) + at(b.at)) * 0.5;
                    return Ok(Some(Gap { system: x.2, ends: [(x.0, x.1), (y.0, y.1)], mid }));
                }
            }
        }
        Ok(None)
    }

    fn close_gap(&mut self, gap: &Gap) -> Result<(), Error> {
        let mut runs: Vec<(i64, RunSpec, Option<RunSpec>)> = vec![];
        for (id, start) in gap.ends {
            let mut s = read_run(&self.db, id)?;
            let mut p = s.pts();
            let k = if start { 0 } else { p.len() - 1 };
            let main = self.reduced_from(id, &s, p[k])?;
            p[k] = gap.mid;
            // the end moves along its own leg, so a stored fall holds
            s.points = p.into_iter().map(p3).collect();
            runs.push((id, s, main));
        }
        // the pieces behind the unit's reducers go back to the size of the line
        let line = |r: &(i64, RunSpec, Option<RunSpec>)| r.2.clone().unwrap_or_else(|| r.1.clone());
        let (a, b) = (line(&runs[0]), line(&runs[1]));
        if a.section == b.section && a.dn == b.dn {
            for r in &mut runs {
                r.1.section = a.section;
                r.1.dn = a.dn;
                r.1.material = a.material;
                r.1.bend = a.bend;
            }
        }
        self.mep_group("mep_connect", |m| {
            let was_ok = m.net_builds(gap.system);
            for (id, s, _) in &runs {
                m.update_mep_run(*id, s)?;
            }
            m.mep_valid(gap.system, was_ok)
        })
    }
}

/// Nearest point in plan of the legs that have a length there: (leg, point on the axis, distance).
fn nearest_in_plan(pts: &[V3], q: V3) -> Option<(usize, V3, f64)> {
    let mut best: Option<(usize, V3, f64)> = None;
    for (k, w) in pts.windows(2).enumerate() {
        let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
        let l2 = dx * dx + dy * dy;
        if l2 < TOL * TOL {
            continue;
        }
        let t = (((q.x - w[0].x) * dx + (q.y - w[0].y) * dy) / l2).clamp(0.0, 1.0);
        let p = w[0] + (w[1] - w[0]) * t;
        let d = (p.x - q.x).hypot(p.y - q.y);
        if best.as_ref().is_none_or(|b| d < b.2) {
            best = Some((k, p, d));
        }
    }
    best
}
