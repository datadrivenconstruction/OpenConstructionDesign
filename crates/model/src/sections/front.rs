// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a section shows in front of a wall: the opening tool puts nothing into a wall that
//! another element covers at the pointer.

use ddc_geom::mesh::Mesh;
use ddc_geom::section::axon::prism_body;
use ddc_geom::{v3, V2, V3};

use super::Stock;
use crate::{Error, Model};

/// Bodies of a [`Stock`] that can stand before a wall, with their boxes.
pub(super) struct Front {
    /// Those the stock has no mesh of.
    own: Vec<(&'static str, i64, Mesh)>,
    boxes: Vec<(V3, V3)>,
}

fn of_wall(table: &str) -> bool {
    matches!(table, "wall" | "opening")
}

impl Front {
    fn new(s: &Stock) -> Front {
        let cut: std::collections::HashSet<(&str, i64)> = s.bodies.parts.iter().map(|p| (p.0, p.1)).collect();
        let mut own = vec![];
        for (k, pr) in s.sc.prisms.iter().enumerate() {
            let (el, _, table) = &s.sc.meta[k];
            if of_wall(table) || cut.contains(&(*table, *el)) {
                continue;
            }
            if let Some(b) = prism_body(pr, s.sc.arcs.get(k).map_or(&[][..], |a| &a[..])) {
                own.push((*table, *el, b.to_mesh()));
            }
        }
        for (table, el, parts) in s.bodies.parts.iter().filter(|p| !of_wall(p.0)) {
            own.extend(parts.iter().map(|(_, b)| (*table, *el, b.to_mesh())));
        }
        let mut f = Front { own, boxes: vec![] };
        f.boxes = f.all(s).map(|x| bounds(x.2)).collect();
        f
    }

    fn all<'a>(&'a self, s: &'a Stock) -> impl Iterator<Item = (&'static str, i64, &'a Mesh)> {
        let own = self.own.iter().map(|(t, i, m)| (*t, *i, m));
        own.chain(s.bodies.structural.iter().map(|(t, i, m)| (*t, *i, m)))
            .chain(s.stairs.iter().map(|(t, i, _, m)| (*t, *i, m)))
            .chain(s.stored.iter().map(|(i, m)| ("mesh", *i, m)))
            .chain(s.solids.iter().map(|(i, _, m)| ("solid", *i, &**m)))
    }
}

fn bounds(m: &Mesh) -> (V3, V3) {
    let inf = f64::INFINITY;
    m.positions.iter().fold((v3(inf, inf, inf), v3(-inf, -inf, -inf)), |(l, h), p| {
        (v3(l.x.min(p.x), l.y.min(p.y), l.z.min(p.z)), v3(h.x.max(p.x), h.y.max(p.y), h.z.max(p.z)))
    })
}

/// A level line of sight from `o` along the unit vector `d` to the wall `to` metres away.
struct Sight {
    o: V3,
    d: V2,
    to: f64,
}

impl Sight {
    /// (across, height, along) of a point.
    fn local(&self, p: V3) -> [f64; 3] {
        let r = p - self.o;
        [r.y * self.d.x - r.x * self.d.y, r.z, r.x * self.d.x + r.y * self.d.y]
    }

    /// The box can be met before the wall.
    fn near(&self, (lo, hi): &(V3, V3)) -> bool {
        let at = |t: f64| (self.o.x + self.d.x * t, self.o.y + self.d.y * t);
        let (a, b) = (at(0.0), at(self.to));
        self.o.z >= lo.z && self.o.z <= hi.z && a.0.min(b.0) <= hi.x && a.0.max(b.0) >= lo.x && a.1.min(b.1) <= hi.y && a.1.max(b.1) >= lo.y
    }

    /// The body is met before the wall, or the line begins inside it: the plane cuts it there.
    fn meets(&self, m: &Mesh) -> bool {
        let pts: Vec<[f64; 3]> = m.positions.iter().map(|p| self.local(*p)).collect();
        let mut first: Option<(f64, bool)> = None;
        for t in &m.triangles {
            let [a, b, c] = t.map(|k| pts[k as usize]);
            let edge = |p: [f64; 3], q: [f64; 3]| p[0] * q[1] - p[1] * q[0];
            let (u, v, w) = (edge(b, c), edge(c, a), edge(a, b));
            let sum = u + v + w;
            if sum.abs() < 1e-12 || [u, v, w].iter().any(|x| x * sum < 0.0) {
                continue;
            }
            let at = (u * a[2] + v * b[2] + w * c[2]) / sum;
            if at > 0.0 && first.is_none_or(|f| at < f.0) {
                // a face turned along the line is met from inside
                first = Some((at, sum > 0.0));
            }
        }
        first.is_some_and(|(at, leaves)| at < self.to || leaves)
    }
}

impl Model {
    /// Whether anything but walls and what fills their openings stands on the level line from `at`
    /// (on the plane of a section) along the unit vector `d` before the wall `to` metres away. Of
    /// the elements `shows` lets through, components at detail `lod`.
    pub fn stands_before_wall(&self, at: V3, d: V2, to: f64, lod: crate::Lod, shows: &dyn Fn(&str, i64) -> bool) -> Result<bool, Error> {
        /// What lies on the wall itself: a skirting, a board, m.
        const ON_WALL: f64 = 0.05;
        if to <= ON_WALL {
            return Ok(false);
        }
        let stock = self.view_stock()?;
        let front = stock.front.get_or_init(|| Front::new(&stock));
        // off the grid of whole millimetres, where the line would run along edges
        let o = at + v3(-d.y, d.x, 0.0) * 1.3e-5 + v3(0.0, 0.0, 1.7e-5);
        let s = Sight { o, d, to: to - ON_WALL };
        let bodies = front.all(&stock).zip(&front.boxes);
        if bodies.filter(|((t, i, _), b)| s.near(b) && shows(*t, *i)).any(|((_, _, m), _)| s.meets(m)) {
            return Ok(true);
        }
        let fills = self.opening_fills()?;
        let comps = &self.view_comps(&stock, lod).bodies;
        let off = |id: i64| fills.contains_key(&id) || !shows("comp", id);
        let met = comps.near(&|c, r| {
            let l = s.local(c);
            l[0].abs() <= r && l[1].abs() <= r && l[2] + r >= 0.0 && l[2] - r <= s.to
        }, &off).any(|m| s.near(&bounds(&m)) && s.meets(&m));
        Ok(met)
    }
}
