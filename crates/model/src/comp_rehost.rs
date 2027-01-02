// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change host": a placed family, door or window goes to another wall, floor, ceiling or roof
//! and stays the same element. Its plan point is kept when the new host is there, else it goes to
//! the nearest place of that host. The way it faces is kept; on a wall it takes the side it
//! stands on, in a slope the nearest quarter turn from the eaves. Between floors and roofs, and
//! from ceiling to ceiling, the distance off the face is kept; from anywhere else it sits on it.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use ddc_geom::arc::{axis_length, ArcAxis};
use ddc_geom::math::Tol;
use ddc_geom::predicates::point_in_ring;
use ddc_geom::{v2, V2};
use rusqlite::{params, Connection, OptionalExtension};

use crate::components::{checked, host_level, spec_of, stands_plumb, takes, type_of};
use crate::modify::Target;
use crate::ops::Inv;
use crate::roof_host::Roofs;
use crate::{CompHost, CompSpec, Error, FieldErr, Model, OpeningSpec, Swing};

/// An element sent to a host it is not over stands this far inside the edge, m.
const INSIDE: f64 = 0.01;

/// Axis, base and faces of a wall.
struct Line {
    a: V2,
    t: V2,
    arc: Option<ArcAxis>,
    len: f64,
    /// World elevation of the foot.
    base: f64,
    height: f64,
    /// Offsets of the right and the left face from the axis.
    faces: (f64, f64),
}

impl Line {
    fn read(db: &Connection, wall: i64) -> Result<Line, Error> {
        host_level(db, "wall", wall)?;
        let (a, b, bulge, base, height, off, t) = db.query_row(
            "SELECT w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset, w.height, w.offset0, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0) \
             FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1",
            [wall],
            |r| {
                let p = |k: usize| Ok::<_, rusqlite::Error>(v2(r.get(k)?, r.get(k + 1)?));
                let n = |k: usize| r.get::<_, f64>(k);
                Ok((p(0)?, p(2)?, n(4)?, n(5)?, n(6)?, r.get::<_, Option<f64>>(7)?, n(8)?))
            },
        )?;
        let off = off.unwrap_or(-t / 2.0);
        let arc = if bulge == 0.0 { None } else { ArcAxis::new(a, b, bulge, Tol::default()).ok() };
        let d = b - a;
        Ok(Line { a, t: d * (1.0 / d.len().max(1e-12)), arc, len: axis_length(a, b, bulge), base, height, faces: (off, off + t) })
    }

    /// Distance along the axis of its point nearest to `p`.
    fn along(&self, p: V2) -> f64 {
        let x = self.arc.as_ref().map_or_else(|| (p - self.a).dot(self.t), |a| a.param_of(p));
        x.clamp(0.0, self.len)
    }

    /// Point of the axis and its direction there.
    fn at(&self, x: f64) -> (V2, V2) {
        match &self.arc {
            Some(a) => (a.point_at(x), a.tangent_at(x)),
            None => (self.a + self.t * x, self.t),
        }
    }
}

/// `p` when it is `over` the host, else a place just inside the nearest point of `rings`.
fn nearest(rings: &[Vec<V2>], p: V2, mut over: impl FnMut(V2) -> bool) -> Option<V2> {
    if over(p) {
        return Some(p);
    }
    let mut best: Option<(f64, V2)> = None;
    for r in rings {
        for i in 0..r.len() {
            let (a, d) = (r[i], r[(i + 1) % r.len()] - r[i]);
            let q = a + d * ((p - a).dot(d) / d.dot(d).max(1e-30)).clamp(0.0, 1.0);
            let l = (q - p).len();
            if best.is_none_or(|b| l < b.0) {
                best = Some((l, q));
            }
        }
    }
    let q = best?.1;
    let turn = |k: i32| f64::from(k) * TAU / 16.0;
    (0..16).map(|k| q + v2(turn(k).cos(), turn(k).sin()) * INSIDE).find(|q| over(*q))
}

/// [`nearest`] for an outline followed by its holes.
fn on_plate(rings: Vec<Vec<(f64, f64)>>, p: V2) -> Result<V2, Error> {
    let rings: Vec<Vec<V2>> = rings.into_iter().map(|r| r.into_iter().map(|q| v2(q.0, q.1)).collect()).collect();
    let over = |q: V2| {
        rings.first().is_some_and(|o| point_in_ring(q, o) >= 0) && rings[1..].iter().all(|h| point_in_ring(q, h) <= 0)
    };
    nearest(&rings, p, over).ok_or_else(|| FieldErr::HostPlace.into())
}

fn same(a: CompHost, b: CompHost) -> bool {
    match (a, b) {
        (CompHost::Roof { id: a, .. }, CompHost::Roof { id: b, .. }) => a == b,
        _ => a == b,
    }
}

/// The opening a door or window component fills.
fn filled(db: &Connection, comp: i64) -> Result<Option<i64>, Error> {
    Ok(db.query_row("SELECT opening FROM opening_comp WHERE comp=?1", [comp], |r| r.get(0)).optional()?)
}

/// A door or window goes with its opening: into walls only.
fn only_wall(db: &Connection, comp: i64) -> Error {
    match spec_of(db, comp).and_then(|s| type_of(db, s.ctype)) {
        Ok((_, f, _)) => FieldErr::HostKind { family: f.name, takes: "wall" }.into(),
        Err(e) => e,
    }
}

fn host_key(h: CompHost) -> Option<(&'static str, i64)> {
    match h {
        CompHost::None => None,
        CompHost::Wall(w) => Some(("wall", w)),
        CompHost::Floor(s) => Some(("slab", s)),
        CompHost::Ceiling(c) => Some(("ceiling", c)),
        CompHost::Roof { id, .. } => Some(("roof", id)),
    }
}

/// An element that leaves a host of its own group instance for one outside it would no longer
/// match the definition of the group.
fn stays_in_group(m: &Model, el: (&str, i64), from: CompHost, to: CompHost) -> Result<(), Error> {
    let of = |h: CompHost| host_key(h).map_or(Ok(None), |(k, id)| m.group_of(k, id));
    match m.group_of(el.0, el.1)? {
        Some(g) if of(from)? == Some(g) && of(to)? != Some(g) => {
            Err(FieldErr::HostGroup.into())
        }
        _ => Ok(()),
    }
}

/// Component `id` as it would stand on `host`, over `to` or where it is.
fn moved(m: &Model, id: i64, host: CompHost, to: Option<(f64, f64)>) -> Result<CompSpec, Error> {
    let db = &m.db;
    let old = spec_of(db, id)?;
    let (_, f, _) = type_of(db, old.ctype)?;
    if !takes(f.hosting, host) {
        return Err(FieldErr::HostKind { family: f.name, takes: f.hosting.name() }.into());
    }
    if to.is_none() && same(old.host, host) {
        return Err(FieldErr::HostSame.into());
    }
    stays_in_group(m, ("comp", id), old.host, host)?;
    let p = m.placement_now(id)?;
    let q = to.unwrap_or(match old.host {
        CompHost::Roof { .. } => (old.at.0, old.at.1),
        _ => (p.origin.0, p.origin.1),
    });
    let q = v2(q.0, q.1);
    let off = match (old.host, host) {
        (CompHost::Floor(_) | CompHost::Roof { .. }, CompHost::Floor(_) | CompHost::Roof { .. })
        | (CompHost::Ceiling(_), CompHost::Ceiling(_)) => old.at.2,
        _ => 0.0,
    };
    let (at, rotation, tilt, host) = match host {
        CompHost::Wall(w) => {
            let l = Line::read(db, w)?;
            let x = l.along(q);
            let (o, t) = l.at(x);
            if let CompHost::Wall(from) = old.host {
                let was = Line::read(db, from)?;
                let turned = (p.rotation - t.y.atan2(t.x) - old.rotation).cos() < -1e-9;
                let near = |f: f64| (old.at.1 - f).abs() < 1e-6;
                let y = match (near(was.faces.1), near(was.faces.0)) {
                    (true, false) => if turned { l.faces.0 } else { l.faces.1 },
                    (false, true) => if turned { l.faces.1 } else { l.faces.0 },
                    _ => if turned { -old.at.1 } else { old.at.1 },
                };
                let rot = if turned { (old.rotation + PI).rem_euclid(TAU) } else { old.rotation };
                ((x, y, old.at.2), rot, old.tilt, host)
            } else {
                let left = t.cross(q - o) >= 0.0;
                let z = p.origin.2 - l.base;
                let z = if (0.0..=l.height).contains(&z) { z } else { 0.0 };
                ((x, if left { l.faces.1 } else { l.faces.0 }, z), if left { 0.0 } else { PI }, old.tilt, host)
            }
        }
        CompHost::Floor(s) => {
            host_level(db, "slab", s)?;
            let q = on_plate(crate::slabs::rings(db, s)?, q)?;
            ((q.x, q.y, off), p.rotation, old.tilt, host)
        }
        CompHost::Ceiling(c) => {
            host_level(db, "ceiling", c)?;
            let q = on_plate(crate::shafts::ceiling_rings(db, c)?, q)?;
            ((q.x, q.y, off), p.rotation, old.tilt, host)
        }
        CompHost::Roof { id: roof, plumb } => {
            host_level(db, "roof", roof)?;
            let mut roofs = Roofs::default();
            let rings = roofs.outlines(db, roof);
            let q = nearest(&rings, q, |q| roofs.seat(db, roof, q.x, q.y).is_some_and(|s| s.over))
                .ok_or(FieldErr::HostPlace)?;
            let seat = roofs.seat(db, roof, q.x, q.y).ok_or(FieldErr::HostPlace)?;
            let was = match old.host {
                CompHost::Roof { id, plumb } => Some((id, plumb)),
                _ => None,
            };
            let plumb = plumb.or(was.and_then(|w| w.1));
            let flat = |s: &crate::RoofSeat| s.normal.2 > 1.0 - 1e-9;
            let rot = if flat(&seat) || stands_plumb(db, old.ctype, plumb)? {
                p.rotation
            } else {
                let from = was.and_then(|w| roofs.seat(db, w.0, old.at.0, old.at.1)).filter(|s| !flat(s));
                let turn = match from {
                    Some(s) => p.rotation - s.along(),
                    None => ((p.rotation - seat.along()) / FRAC_PI_2).round() * FRAC_PI_2,
                };
                (seat.along() + turn).rem_euclid(TAU)
            };
            ((q.x, q.y, off), rot, old.tilt, CompHost::Roof { id: roof, plumb })
        }
        CompHost::None => {
            let z: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [old.level], |r| r.get(0))?;
            ((q.x, q.y, p.origin.2 - z), p.rotation, p.tilt, host)
        }
    };
    Ok(CompSpec { at, rotation, tilt, host, ..old })
}

/// Opening `id` as it would stand in `wall`, about `to` or where it is; a wall that runs the
/// other way takes it turned, so that the leaf opens to where it did.
fn moved_opening(m: &Model, id: i64, wall: i64, to: Option<(f64, f64)>) -> Result<(OpeningSpec, Swing), Error> {
    let (from, o) = m
        .db
        .query_row("SELECT wall, along, width, sill, height, kind FROM opening WHERE id=?1", [id], |r| {
            let o = OpeningSpec { along: r.get(1)?, width: r.get(2)?, sill: r.get(3)?, height: r.get(4)?, kind: r.get(5)? };
            Ok((r.get::<_, i64>(0)?, o))
        })
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such opening {id}")))?;
    if to.is_none() && from == wall {
        return Err(FieldErr::HostSame.into());
    }
    stays_in_group(m, ("opening", id), CompHost::Wall(from), CompHost::Wall(wall))?;
    let (was, l) = (Line::read(&m.db, from)?, Line::read(&m.db, wall)?);
    let (c, t) = was.at(o.along + o.width / 2.0);
    let x = l.along(to.map_or(c, |q| v2(q.0, q.1)));
    let turned = t.dot(l.at(x).1) < -1e-9;
    let edge = m.opening_margin(wall, o.width)?;
    let along = (x - o.width / 2.0).max(edge).min(l.len - edge - o.width);
    let o = m.snap_opening(wall, &OpeningSpec { along, ..o })?;
    m.opening_fits(wall, &o)?;
    m.opening_under_top(wall, Some(id), &o)?;
    let s = m.opening_swing(id)?;
    Ok((o, Swing { side: s.side != turned, hinge: s.hinge != turned }))
}

impl Model {
    /// Puts component `id` on `host`: the same element, its type, values and marks stay. `to`: the
    /// plan point to take there, else its own. The old host closes and the new one is cut. One
    /// undo step; what is connected to it follows.
    pub fn rehost_component(&mut self, id: i64, host: CompHost, to: Option<(f64, f64)>) -> Result<(), Error> {
        if let Some(o) = filled(&self.db, id)? {
            return match host {
                CompHost::Wall(w) => self.rehost_opening(o, w, to),
                _ => Err(only_wall(&self.db, id)),
            };
        }
        let s = moved(self, id, host, to)?;
        self.mep_update_device(id, &s)
    }

    /// Puts opening `id` with its door or window into `wall`. One undo step.
    pub fn rehost_opening(&mut self, id: i64, wall: i64, to: Option<(f64, f64)>) -> Result<(), Error> {
        let (o, swing) = moved_opening(self, id, wall, to)?;
        let turned = swing.hinge != self.opening_swing(id)?.hinge;
        self.op("wall_opening_update", |db| {
            let inv = Inv::default().restore(db, "opening", "id", id)?;
            let left = crate::roof_auto::opening_leaves(db, id)?;
            db.execute(
                "UPDATE opening SET wall=?2, along=?3, width=?4, sill=?5, height=?6 WHERE id=?1",
                params![id, wall, o.along, o.width, o.sill, o.height],
            )?;
            if turned {
                crate::opening_reveal::mirror_laps(db, "id=?1", id)?;
            }
            crate::modify::openings_clear(db, &[Target::Opening(id)], &[])?;
            let inv = crate::opening_comp::sync_fill(db, id, &o)?.then(inv);
            let inv = crate::opening_comp::write_swing(db, id, swing)?.1.then(inv);
            let inv = crate::roof_auto::sync_openings(db, inv, None, left)?;
            Ok(((), id, inv))
        })
    }

    /// Why component `id` cannot go to `host`; `None`: it can.
    pub fn rehost_refusal(&self, id: i64, host: CompHost) -> Option<Error> {
        match (filled(&self.db, id), host) {
            (Err(e), _) => Some(e),
            (Ok(Some(o)), CompHost::Wall(w)) => self.rehost_opening_refusal(o, w),
            (Ok(Some(_)), _) => Some(only_wall(&self.db, id)),
            _ => moved(self, id, host, None).and_then(|s| checked(&self.db, &s)).err(),
        }
    }

    /// The same for opening `id` and `wall`.
    pub fn rehost_opening_refusal(&self, id: i64, wall: i64) -> Option<Error> {
        moved_opening(self, id, wall, None).err()
    }
}

#[cfg(test)]
#[path = "comp_rehost_tests.rs"]
mod tests;
