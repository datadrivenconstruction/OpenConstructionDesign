// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A stair and the floor over it. `cut_stair_well` opens the slabs where a head on the stair would
//! meet them: one shaft per stretch (flight, landing or winder) whose treads have less than the
//! clear height below the slab underside. The shafts are ordinary elements (edit, move, delete as
//! any shaft) and they take the slab area and volume off in the quantities. `stair_norm` and
//! `fit_stair_to_norm` bring a stair to the numbers of the project's country. `follow` keeps the
//! wells with their stairs and ramps after every operation.

use ddc_geom::ramp::{Ramp, RampFlight};
use ddc_geom::stair::{Shape, Stair, COMFORT, COMFORT_TARGET};
use ddc_geom::{poly, v2, V2};

use crate::{Error, Model};

pub(crate) mod follow;
use follow::Host;

/// Clear height kept over the treads when the country names none, m.
pub(crate) const CLEAR: f64 = 2.0;
/// Side clearance the tools leave between a stair or a ramp and the edge of its well, m.
pub const WELL_MARGIN: f64 = 0.05;

/// Limits of the project's country for a stair (the strictest when several apply).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StairNorm {
    pub riser_max: Option<f64>,
    pub riser_min: Option<f64>,
    pub tread_min: Option<f64>,
    pub step_sum_min: Option<f64>,
    pub step_sum_max: Option<f64>,
    pub width_min: Option<f64>,
    pub headroom_min: Option<f64>,
    pub flight_rise_max: Option<f64>,
}

fn ccw(mut r: Vec<V2>) -> Vec<V2> {
    if poly::area(&r) < 0.0 {
        r.reverse();
    }
    r
}

/// A convex counter-clockwise ring moved out by `m` on every side.
fn grow(r: Vec<V2>, m: f64) -> Vec<V2> {
    let n = r.len();
    if m <= 0.0 || n < 3 {
        return r;
    }
    let out = |a: V2, b: V2| {
        let d = b - a;
        let l = d.len().max(1e-12);
        v2(d.y / l, -d.x / l)
    };
    (0..n)
        .map(|i| {
            let (p, c, q) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (n0, n1) = (out(p, c), out(c, q));
            let k = (1.0 + n0.dot(n1)).max(1e-6);
            c + (n0 + n1) * (m / k)
        })
        .collect()
}

/// Convex hull, counter-clockwise (monotone chain).
fn hull(mut p: Vec<V2>) -> Vec<V2> {
    let by = |a: &f64, b: &f64| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    p.sort_by(|a, b| by(&a.x, &b.x).then(by(&a.y, &b.y)));
    p.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if p.len() < 3 {
        return p;
    }
    let side = |o: V2, a: V2, b: V2| (a - o).cross(b - o);
    let half = |pts: &mut dyn Iterator<Item = V2>| {
        let mut h: Vec<V2> = vec![];
        for q in pts {
            while h.len() >= 2 && side(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
        h
    };
    let mut lo = half(&mut p.iter().copied());
    lo.extend(half(&mut p.iter().rev().copied()));
    lo
}

/// Plan stretches of the stair that reach a slab (underside `under`, top `top`) closer than
/// `clear` over the tread: from the first such tread of a flight to its end, a landing or a winder
/// whole. `margin` widens them on the sides and at the first tread.
fn stretches(st: &Stair, under: f64, top: f64, clear: f64, margin: f64) -> Vec<Vec<V2>> {
    let hit = |z: f64| z < top - 1e-6 && under - z < clear - 1e-9;
    let mut out = vec![];
    for f in &st.flights {
        let n = f.treads();
        let Some(i0) = (0..n).find(|&i| hit(f.z0 + (i + 1) as f64 * st.riser)) else {
            continue;
        };
        let (a, b) = (st.tread * i0 as f64 - margin, st.tread * n as f64);
        let r = f.right();
        let p = |u: f64, w: f64| f.start + f.dir * u + r * w;
        out.push(ccw(vec![p(a, -margin), p(a, f.width + margin), p(b, f.width + margin), p(b, -margin)]));
    }
    for l in &st.landings {
        if hit(l.top) {
            out.push(grow(ccw(l.ring.clone()), margin));
        }
    }
    // a spiral is one round opening, not a shaft per tread
    let round: Vec<V2> = st.winders.iter().filter(|l| hit(l.top)).flat_map(|l| l.ring.iter().copied()).collect();
    let round = hull(round);
    if round.len() >= 3 {
        out.push(grow(round, margin));
    }
    out
}

/// [`stretches`] of a ramp: a flight from the point where the head would meet the slab to where
/// the ramp has come out above it.
fn ramp_stretches(r: &Ramp, under: f64, top: f64, clear: f64, margin: f64) -> Vec<Vec<V2>> {
    let mut out = vec![];
    for f in &r.flights {
        let rise = f.z1 - f.z0;
        if rise <= 1e-9 || f.len <= 1e-9 || f.z0 >= top - 1e-6 || f.z1 <= under - clear + 1e-9 {
            continue;
        }
        let at = |z: f64| (z - f.z0) / rise * f.len;
        let a = at(under - clear).max(0.0) - margin;
        let b = at(top + r.def.thickness).min(f.len);
        let part = RampFlight { start: f.start + f.dir * a, dir: f.dir, len: b - a, z0: f.z0, z1: f.z1 };
        out.push(ccw(part.ring(r.def.width + 2.0 * margin)));
    }
    for l in &r.landings {
        if l.top < top - 1e-6 && under - l.top < clear - 1e-9 {
            out.push(grow(ccw(l.ring.clone()), margin));
        }
    }
    out
}

impl Model {
    /// Opens the slabs and ceilings over stair `stair` where the head would meet them (clear
    /// height from the country's `stair.headroom_min`, else 2 m); `margin` widens the opening on
    /// the sides, a stringer is added to it. Returns the new shafts, one undo step; nothing is cut
    /// where nothing is over the stair or it is open already. From here on the well follows the
    /// stair and what is built over it, until a hand changes or deletes it.
    pub fn cut_stair_well(&mut self, stair: i64, margin: f64) -> Result<Vec<i64>, Error> {
        self.cut_well(Host::stair(stair), margin, None)
    }

    /// [`Model::cut_stair_well`] that leaves the slabs `but` alone: whoever made them opens them.
    /// The well follows the stair in the slabs it was cut in, no others.
    pub fn cut_stair_well_but(&mut self, stair: i64, margin: f64, but: &[i64]) -> Result<Vec<i64>, Error> {
        self.cut_well(Host::stair(stair), margin, Some(but))
    }

    /// [`Model::cut_stair_well`] for a ramp.
    pub fn cut_ramp_well(&mut self, ramp: i64, margin: f64) -> Result<Vec<i64>, Error> {
        self.cut_well(Host::ramp(ramp), margin, None)
    }

    /// Stair limits of the project's country. `typology` ("house", "office", ...) picks the values
    /// made for it besides those for all; empty takes every value, the strictest of them.
    pub fn stair_norm(&self, typology: &str) -> Result<StairNorm, Error> {
        let mut n = StairNorm::default();
        for r in self.country_rules()? {
            let v = &r.value;
            if !typology.is_empty() && !v.typology.is_empty() && !v.typology.iter().any(|t| t == typology) {
                continue;
            }
            // an upper limit is stricter the smaller it is, a lower one the larger
            let (slot, upper) = match r.field.key {
                "stair.riser_max" => (&mut n.riser_max, true),
                "stair.riser_min" => (&mut n.riser_min, false),
                "stair.tread_min" => (&mut n.tread_min, false),
                "stair.step_sum_min" => (&mut n.step_sum_min, false),
                "stair.step_sum_max" => (&mut n.step_sum_max, true),
                "stair.width_min" => (&mut n.width_min, false),
                "stair.headroom_min" => (&mut n.headroom_min, false),
                "stair.flight_rise_max" => (&mut n.flight_rise_max, true),
                _ => continue,
            };
            let x = r.number;
            *slot = Some(match *slot {
                None => x,
                Some(o) if upper => o.min(x),
                Some(o) => o.max(x),
            });
        }
        Ok(n)
    }

    /// Brings stair `id` to the riser, tread, step sum and width of the project's country for
    /// `typology`: a smaller maximum riser (more risers over the same height), a tread within
    /// the step sum, a wider flight. A tread the person typed stays when it fits. false: the stair
    /// meets the numbers already and nothing changed; an error when no tread fits both the
    /// country and the comfort range.
    pub fn fit_stair_to_norm(&mut self, id: i64, typology: &str) -> Result<bool, Error> {
        let n = self.stair_norm(typology)?;
        let l = self.stair_layout(id)?;
        let h = l.z.1 - l.z.0;
        let before = self.stair(id)?;
        let mut s = before.clone();
        if let Some(rm) = n.riser_max {
            s.max_riser = s.max_riser.min(rm);
        }
        if let Some(w) = n.width_min {
            s.width = s.width.max(w);
        }
        if !matches!(s.shape, Shape::Spiral { .. }) {
            let r = h / (h / s.max_riser - 1e-9).ceil().max(1.0);
            let mut lo = n.tread_min.unwrap_or(0.0).max(COMFORT.0 - 2.0 * r);
            let mut hi = COMFORT.1 - 2.0 * r;
            if let Some(a) = n.step_sum_min {
                lo = lo.max(a - 2.0 * r);
            }
            if let Some(b) = n.step_sum_max {
                hi = hi.min(b - 2.0 * r);
            }
            let usual = COMFORT_TARGET - 2.0 * r;
            let want = s.tread.unwrap_or(usual);
            let t = if lo <= hi { want.clamp(lo, hi) } else { lo };
            if s.tread.is_some() || (t - usual).abs() > 1e-9 {
                s.tread = Some(t);
            }
        }
        if s == before {
            return Ok(false);
        }
        self.update_stair(id, &s)?;
        Ok(true)
    }
}

impl Model {
    /// Stairs that have a well, with their rise.
    pub(crate) fn welled_rises(&self) -> Result<Vec<(i64, f64)>, Error> {
        let mut q = self.db.prepare(
            "SELECT t.id, b.elevation + t.top_offset - a.elevation - t.base_offset FROM stair t \
             JOIN level a ON a.id=t.level JOIN level b ON b.id=t.top_level WHERE t.id IN \
             (SELECT CAST(p.value AS INTEGER) FROM prop p JOIN shaft s ON s.id=p.ref \
              WHERE p.kind='stair_well' AND p.key='stair') ORDER BY t.id",
        )?;
        let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }
}
