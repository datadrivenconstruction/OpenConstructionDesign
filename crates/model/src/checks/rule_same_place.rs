// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls that stand in the same place, on one storey or across storeys, and walls that stand in
//! a door opening. Parallel straight walls and arc walls of one circle are compared; a leaning or
//! tapered wall only with one of the same shape. Curtain walls, and doors in any of these, are not
//! judged.

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol, V2};

use super::util::{key, Sink, Within};
use super::{Fix, Measure, Severity};
use crate::phases::PhaseIndex;
use crate::{Error, Model};

/// Bodies closer sideways than this only touch, m.
const SIDE: f64 = 0.01;
/// Shorter common lengths are ends meeting, m.
const ALONG: f64 = 0.05;
const HIGH: f64 = 0.01;
/// Sine of the angle up to which two walls are parallel (0.5 degrees).
const PARALLEL: f64 = 0.0087;
const CELL: f64 = 4.0;
/// A wall covering more cells than this is compared with every wall instead.
const WIDE: usize = 4096;

struct Wall {
    id: i64,
    level: i64,
    a: V2,
    b: V2,
    arc: Option<ArcAxis>,
    len: f64,
    /// Faces across the axis, toward the left normal of a→b.
    side: (f64, f64),
    z: (f64, f64),
    bulge: f64,
    /// (lean, top_scale); such a wall is only compared with one of the same shape.
    lean: (f64, f64),
}

/// A wall seen along another one: the common stretch and how deep the bodies overlap sideways.
struct Beside {
    t: (f64, f64),
    side: (f64, f64),
    depth: f64,
    /// `t = at + sign * s` for the own axis parameter `s` of the other wall.
    at: f64,
    sign: f64,
}

struct Door {
    id: i64,
    host: i64,
    along: f64,
    width: f64,
    z: (f64, f64),
}

/// An opening as a rectangle of (along, height).
type Hole = (f64, f64, f64, f64);

impl Wall {
    fn upright(&self) -> bool {
        self.lean == (0.0, 1.0)
    }

    /// Same axis, height and lean, drawn either way round.
    fn same_shape(&self, g: &Wall) -> bool {
        let near = |p: V2, q: V2| (p - q).len() <= 1e-3;
        let same = |p: f64, q: f64| (p - q).abs() <= 1e-6;
        let turn = if near(self.a, g.a) && near(self.b, g.b) {
            1.0
        } else if near(self.a, g.b) && near(self.b, g.a) {
            -1.0
        } else {
            return false;
        };
        same(self.bulge, turn * g.bulge)
            && same(self.lean.0, turn * g.lean.0)
            && same(self.lean.1, g.lean.1)
            && (self.z.0 - g.z.0).abs() <= 1e-3
            && (self.z.1 - g.z.1).abs() <= 1e-3
    }

    fn normal(&self) -> (V2, V2) {
        let u = (self.b - self.a) * (1.0 / self.len);
        (u, v2(-u.y, u.x))
    }

    /// Bounds in space: (low, high).
    fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let pad = self.side.0.abs().max(self.side.1.abs());
        let mut lo = [f64::MAX, f64::MAX, self.z.0];
        let mut hi = [f64::MIN, f64::MIN, self.z.1];
        let mut add = |p: V2, r: f64| {
            for (i, c) in [p.x, p.y].into_iter().enumerate() {
                lo[i] = lo[i].min(c - r);
                hi[i] = hi[i].max(c + r);
            }
        };
        match &self.arc {
            None => {
                add(self.a, pad);
                add(self.b, pad);
            }
            Some(x) => {
                let step = x.sweep / 16.0;
                let sag = x.radius * (1.0 - (step / 2.0).cos());
                for i in 0..=16 {
                    let q = x.start + step * f64::from(i);
                    add(x.center + v2(q.cos(), q.sin()) * x.radius, pad + sag);
                }
            }
        }
        (lo, hi)
    }

    /// `g` in the frame of `self`, when the two run beside each other.
    fn beside(&self, g: &Wall) -> Option<Beside> {
        let (side, at, sign) = match (&self.arc, &g.arc) {
            (None, None) => {
                let (u, n) = self.normal();
                let (ug, _) = g.normal();
                if u.cross(ug).abs() > PARALLEL {
                    return None;
                }
                let sign = u.dot(ug).signum();
                let at = (g.a - self.a).dot(u);
                // the offset in the middle of the common stretch
                let (s0, s1) = (at.min(at + sign * g.len), at.max(at + sign * g.len));
                let mid = (s0.max(0.0) + s1.min(self.len)) / 2.0;
                let k = if (s1 - s0).abs() > 1e-9 {
                    ((mid - at) / (sign * g.len)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let off = (g.a + (g.b - g.a) * k - self.a).dot(n);
                let side = if sign > 0.0 {
                    (off + g.side.0, off + g.side.1)
                } else {
                    (off - g.side.1, off - g.side.0)
                };
                (side, at, sign)
            }
            (Some(x), Some(y)) => {
                if (x.center - y.center).len() > SIDE || (x.radius - y.radius).abs() > 1.0 {
                    return None;
                }
                // radial offset of a face: a counterclockwise wall has its left side inward
                let radial = |arc: &ArcAxis, side: (f64, f64)| {
                    if arc.sweep > 0.0 {
                        (arc.radius - side.1, arc.radius - side.0)
                    } else {
                        (arc.radius + side.0, arc.radius + side.1)
                    }
                };
                let r = radial(y, g.side);
                let side = if x.sweep > 0.0 {
                    (x.radius - r.1, x.radius - r.0)
                } else {
                    (r.0 - x.radius, r.1 - x.radius)
                };
                let dir = x.sweep.signum();
                let turn = 2.0 * PI * x.radius;
                let mut at = (dir * (y.start - x.start) * x.radius).rem_euclid(turn);
                let sign = dir * y.sweep.signum();
                // the turn of the circle on which the two have the longest stretch in common
                let common = |at: f64| {
                    let (s0, s1) = (at.min(at + sign * g.len), at.max(at + sign * g.len));
                    s1.min(self.len) - s0.max(0.0)
                };
                if common(at - turn) > common(at) {
                    at -= turn;
                }
                (side, at, sign)
            }
            _ => return None,
        };
        let (s0, s1) = (at.min(at + sign * g.len), at.max(at + sign * g.len));
        Some(Beside {
            t: (s0.max(0.0), s1.min(self.len)),
            side,
            depth: self.side.1.min(side.1) - self.side.0.max(side.0),
            at,
            sign,
        })
    }
}

/// Is any of the common rectangle solid in both walls: what the openings leave of it.
fn solid_left(t: (f64, f64), z: (f64, f64), holes: &[Hole]) -> bool {
    let cuts = |lo: f64, hi: f64, at: &mut dyn Iterator<Item = f64>| {
        let mut v: Vec<f64> = at.filter(|x| *x > lo && *x < hi).collect();
        v.extend([lo, hi]);
        v.sort_by(f64::total_cmp);
        v
    };
    let ts = cuts(t.0, t.1, &mut holes.iter().flat_map(|h| [h.0, h.1]));
    let zs = cuts(z.0, z.1, &mut holes.iter().flat_map(|h| [h.2, h.3]));
    let mut length = 0.0;
    for a in ts.windows(2) {
        let open = |b: &[f64]| {
            let (x, y) = ((a[0] + a[1]) / 2.0, (b[0] + b[1]) / 2.0);
            b[1] - b[0] > HIGH
                && !holes
                    .iter()
                    .any(|h| h.0 <= x && x <= h.1 && h.2 <= y && y <= h.3)
        };
        if zs.windows(2).any(open) {
            length += a[1] - a[0];
        }
    }
    length > ALONG
}

/// Does the plan rectangle of the straight wall `g` enter the box `t` × `side` of `f`'s frame.
fn crosses(f: &Wall, g: &Wall, t: (f64, f64), side: (f64, f64)) -> bool {
    let (u, n) = f.normal();
    let (_, ng) = g.normal();
    let mut ring: Vec<(f64, f64)> = [
        g.a + ng * g.side.0,
        g.b + ng * g.side.0,
        g.b + ng * g.side.1,
        g.a + ng * g.side.1,
    ]
    .iter()
    .map(|p| ((*p - f.a).dot(u), (*p - f.a).dot(n)))
    .collect();
    // clip by the four sides of the box
    for (axis, limit, keep) in [
        (0, t.0, 1.0),
        (0, t.1, -1.0),
        (1, side.0, 1.0),
        (1, side.1, -1.0),
    ] {
        let d = |p: (f64, f64)| (if axis == 0 { p.0 } else { p.1 } - limit) * keep;
        let mut out = Vec::with_capacity(ring.len() + 1);
        for i in 0..ring.len() {
            let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
            let (dp, dq) = (d(p), d(q));
            if dp >= 0.0 {
                out.push(p);
            }
            if dp * dq < 0.0 {
                let k = dp / (dp - dq);
                out.push((p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k));
            }
        }
        ring = out;
        if ring.is_empty() {
            return false;
        }
    }
    true
}

fn cells(lo: [f64; 3], hi: [f64; 3]) -> Option<([i64; 3], [i64; 3])> {
    let a = lo.map(|v| (v / CELL).floor() as i64);
    let b = hi.map(|v| (v / CELL).floor() as i64);
    let n = (0..3).fold(1usize, |n, i| {
        n.saturating_mul(b[i].saturating_sub(a[i]).saturating_add(1) as usize)
    });
    (n <= WIDE).then_some((a, b))
}

fn each_cell(a: [i64; 3], b: [i64; 3], mut f: impl FnMut((i64, i64, i64))) {
    for x in a[0]..=b[0] {
        for y in a[1]..=b[1] {
            for z in a[2]..=b[2] {
                f((x, y, z));
            }
        }
    }
}

/// What decides whether two elements are ever there at the same time.
struct Lives {
    phases: PhaseIndex,
    /// (kind, id) → (option set, option).
    options: HashMap<(bool, i64), (i64, i64)>,
}

impl Lives {
    fn load(m: &Model) -> Result<Self, Error> {
        let mut st = m.db.prepare(
            "SELECT o.kind='opening', o.ref, d.set_id, o.option_id FROM option_member o \
             JOIN design_option d ON d.id=o.option_id WHERE o.kind IN ('wall','opening')",
        )?;
        let options: HashMap<(bool, i64), (i64, i64)> = st
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))?
            .collect::<Result<_, _>>()?;
        Ok(Self {
            phases: PhaseIndex::load(&m.db)?,
            options,
        })
    }

    /// Phases in which the element stands: from, up to.
    fn span(&self, door: bool, id: i64) -> (usize, usize) {
        let p = self.phases.get(if door { "opening" } else { "wall" }, id);
        let from = self.phases.pos(p.created).unwrap_or(0);
        let to = p.demolished.and_then(|d| self.phases.pos(d));
        (from, to.map_or(usize::MAX, |d| d.max(from + 1)))
    }

    fn together(&self, a: (bool, i64), b: (bool, i64)) -> bool {
        let (x, y) = (self.span(a.0, a.1), self.span(b.0, b.1));
        let other_option = match (self.options.get(&a), self.options.get(&b)) {
            (Some(p), Some(q)) => p.0 == q.0 && p.1 != q.1,
            _ => false,
        };
        x.0 < y.1 && y.0 < x.1 && !other_option
    }
}

fn load_walls(m: &Model) -> Result<Vec<Wall>, Error> {
    let mut thick: HashMap<i64, f64> = HashMap::new();
    let mut st =
        m.db.prepare("SELECT wtype, SUM(thickness) FROM wall_type_layer GROUP BY wtype")?;
    for row in st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (t, s) = row?;
        thick.insert(t, s);
    }
    let mut st = m.db.prepare(
        "SELECT w.id, w.level, w.wtype, w.ax, w.ay, w.bx, w.by, w.bulge, w.offset0, \
         l.elevation + w.base_offset, w.height, w.top_profile, w.lean, w.top_scale FROM wall w \
         JOIN level l ON l.id=w.level ORDER BY w.id",
    )?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let a = v2(r.get(3)?, r.get(4)?);
        let b = v2(r.get(5)?, r.get(6)?);
        let bulge: f64 = r.get(7)?;
        let total = thick.get(&r.get(2)?).copied().unwrap_or(0.0);
        let o: f64 = r.get::<_, Option<f64>>(8)?.unwrap_or(-total / 2.0);
        let base: f64 = r.get(9)?;
        let mut height: f64 = r.get(10)?;
        // under a sloped top only what every point of the wall reaches is certain
        let profile: Option<String> = r.get(11)?;
        if let Some(p) = profile.as_deref().and_then(crate::walls::parse_top_profile) {
            height = p.iter().fold(f64::MAX, |h, q| h.min(q.1));
        }
        let arc = (bulge != 0.0)
            .then(|| ArcAxis::new(a, b, bulge, Tol::default()).ok())
            .flatten();
        let len = arc.map_or((b - a).len(), |x| x.radius * x.sweep.abs());
        if len < ALONG || total <= 0.0 {
            continue;
        }
        out.push(Wall {
            id: r.get(0)?,
            level: r.get(1)?,
            a,
            b,
            arc,
            len,
            side: (o, o + total),
            z: (base, base + height),
            bulge,
            lean: (r.get(12)?, r.get(13)?),
        });
    }
    Ok(out)
}

/// Walls sorted into cubes of space.
struct Grid {
    cells: HashMap<(i64, i64, i64), Vec<u32>>,
    wide: Vec<u32>,
    bounds: Vec<([f64; 3], [f64; 3])>,
}

impl Grid {
    fn new(walls: &[Wall]) -> Self {
        let mut g = Grid {
            cells: HashMap::new(),
            wide: Vec::new(),
            bounds: walls.iter().map(Wall::bounds).collect(),
        };
        for (i, (lo, hi)) in g.bounds.iter().enumerate() {
            match cells(*lo, *hi) {
                Some((a, b)) => each_cell(a, b, |c| g.cells.entry(c).or_default().push(i as u32)),
                None => g.wide.push(i as u32),
            }
        }
        g
    }

    fn meet(&self, i: usize, j: usize) -> bool {
        let (a, b) = (&self.bounds[i], &self.bounds[j]);
        (0..3).all(|k| a.0[k] <= b.1[k] && b.0[k] <= a.1[k])
    }

    /// Every pair whose bounds meet, once.
    fn pairs(&self, mut f: impl FnMut(usize, usize)) {
        for (cell, list) in &self.cells {
            for (n, &i) in list.iter().enumerate() {
                for &j in &list[n + 1..] {
                    let (i, j) = (i as usize, j as usize);
                    if !self.meet(i, j) {
                        continue;
                    }
                    // only in the cube that holds the low corner of what they share
                    let low: [i64; 3] = std::array::from_fn(|k| {
                        (self.bounds[i].0[k].max(self.bounds[j].0[k]) / CELL).floor() as i64
                    });
                    if *cell == (low[0], low[1], low[2]) {
                        f(i, j);
                    }
                }
            }
        }
        for (n, &i) in self.wide.iter().enumerate() {
            let i = i as usize;
            for j in 0..self.bounds.len() {
                let seen = self.wide[..n].contains(&(j as u32));
                if i != j && !seen && self.meet(i, j) {
                    f(i.min(j), i.max(j));
                }
            }
        }
    }
}

pub(super) fn walls(m: &Model, w: &Within, s: &mut Sink<'_>) -> Result<(), Error> {
    let walls = load_walls(m)?;
    if walls.is_empty() {
        return Ok(());
    }
    let grid = Grid::new(&walls);
    let lives = Lives::load(m)?;
    let mut st = m.db.prepare(
        "SELECT winner, loser FROM geom_join WHERE winner_kind='wall' AND loser_kind='wall'",
    )?;
    let cut: HashSet<(i64, i64)> = st
        .query_map([], |r| {
            let (a, b): (i64, i64) = (r.get(0)?, r.get(1)?);
            Ok((a.min(b), a.max(b)))
        })?
        .collect::<Result<_, _>>()?;
    let mut st = m.db.prepare(
        "SELECT id, wall, along, width, sill, height, kind='door' FROM opening ORDER BY id",
    )?;
    let index: HashMap<i64, usize> = walls.iter().enumerate().map(|(i, x)| (x.id, i)).collect();
    let mut holes: HashMap<i64, Vec<Hole>> = HashMap::new();
    let mut doors: Vec<Door> = Vec::new();
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let host: i64 = r.get(1)?;
        let Some(&i) = index.get(&host) else { continue };
        let (along, width): (f64, f64) = (r.get(2)?, r.get(3)?);
        let z0 = walls[i].z.0 + r.get::<_, f64>(4)?;
        let z = (z0, z0 + r.get::<_, f64>(5)?);
        holes
            .entry(host)
            .or_default()
            .push((along, along + width, z.0, z.1));
        if r.get(6)? {
            doors.push(Door {
                id: r.get(0)?,
                host,
                along,
                width,
                z,
            });
        }
    }
    let wanted = |x: &Wall| w.has("wall", x.id) && w.level.is_none_or(|l| l == x.level);

    let mut found: Vec<(i64, i64, f64, Fix)> = Vec::new();
    grid.pairs(|i, j| {
        let (f, g) = (&walls[i], &walls[j]);
        let z = (f.z.0.max(g.z.0), f.z.1.min(g.z.1));
        if z.1 - z.0 <= HIGH || !(wanted(f) || wanted(g)) {
            return;
        }
        if !(f.upright() && g.upright() || f.same_shape(g)) {
            return;
        }
        let Some(b) = f.beside(g) else { return };
        let common = b.t.1 - b.t.0;
        if b.depth <= SIDE
            || common <= ALONG
            || cut.contains(&(f.id.min(g.id), f.id.max(g.id)))
            || !lives.together((false, f.id), (false, g.id))
        {
            return;
        }
        let mut open: Vec<Hole> = holes.get(&f.id).cloned().unwrap_or_default();
        for h in holes.get(&g.id).into_iter().flatten() {
            let (p, q) = (b.at + b.sign * h.0, b.at + b.sign * h.1);
            open.push((p.min(q), p.max(q), h.2, h.3));
        }
        if !solid_left(b.t, z, &open) {
            return;
        }
        // only a wall of the same storey lying wholly within the other can be removed
        let inside = |inner: &Wall, outer: &Wall| {
            let Some(b) = outer.beside(inner) else {
                return false;
            };
            inner.level == outer.level
                && inner.arc.is_none()
                && !holes.contains_key(&inner.id)
                && b.t.1 - b.t.0 >= inner.len - 1e-3
                // both ends: walls only nearly parallel drift apart along their length
                && outer.arc.is_none()
                && [inner.a, inner.b].into_iter().all(|p| {
                    let off = (p - outer.a).dot(outer.normal().1);
                    let side = if b.sign > 0.0 {
                        (off + inner.side.0, off + inner.side.1)
                    } else {
                        (off - inner.side.1, off - inner.side.0)
                    };
                    side.0 >= outer.side.0 - 1e-3 && side.1 <= outer.side.1 + 1e-3
                })
                && inner.z.0 >= outer.z.0 - 1e-6
                && inner.z.1 <= outer.z.1 + 1e-6
        };
        let (first, second, fix) = if inside(g, f) {
            (f.id, g.id, Fix::Delete(vec![key("wall", g.id)]))
        } else if inside(f, g) {
            (g.id, f.id, Fix::Delete(vec![key("wall", f.id)]))
        } else {
            (f.id, g.id, Fix::None)
        };
        found.push((first, second, common, fix));
    });
    found.sort_by_key(|x| (x.0.min(x.1), x.0.max(x.1)));
    for (a, b, common, fix) in found {
        s.add(
            Severity::Warning,
            vec![key("wall", a), key("wall", b)],
            None,
            "ai.check.wall_overlap",
            vec![],
            fix,
            Measure::new(common, ALONG, "m"),
        );
    }

    for d in &doors {
        let i = index[&d.host];
        let host = &walls[i];
        if !host.upright() {
            continue;
        }
        let t = (d.along + SIDE, d.along + d.width - SIDE);
        let mut near: Vec<usize> = grid.wide.iter().map(|&j| j as usize).collect();
        if let Some((a, b)) = cells(grid.bounds[i].0, grid.bounds[i].1) {
            each_cell(a, b, |c| {
                near.extend(
                    grid.cells
                        .get(&c)
                        .into_iter()
                        .flatten()
                        .map(|&j| j as usize),
                )
            });
        } else {
            near.extend(0..walls.len());
        }
        near.sort_unstable();
        near.dedup();
        for j in near {
            let g = &walls[j];
            let height = d.z.1.min(g.z.1) - d.z.0.max(g.z.0);
            if j == i
                || !g.upright()
                || height <= HIGH
                || !grid.meet(i, j)
                || !(wanted(host) || wanted(g))
            {
                continue;
            }
            let inside = match host.beside(g) {
                Some(b) => b.depth > SIDE && b.t.0 < t.1 && t.0 < b.t.1,
                // a face ending on the host still stands in the doorway
                None => {
                    host.arc.is_none()
                        && g.arc.is_none()
                        && crosses(host, g, t, (host.side.0 - SIDE, host.side.1 + SIDE))
                }
            };
            if inside
                && lives.together((false, host.id), (false, g.id))
                && lives.together((true, d.id), (false, g.id))
            {
                s.add(
                    Severity::Warning,
                    vec![key("wall", g.id), key("opening", d.id)],
                    None,
                    "ai.check.wall_in_door",
                    vec![],
                    Fix::None,
                    Measure::new(height, HIGH, "m"),
                );
            }
        }
    }
    Ok(())
}
