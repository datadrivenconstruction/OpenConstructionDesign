// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Smooth shapes: formula outlines, lofts through several sections, rounded cap edges, thin shells.

use crate::math::{v2, V2};
use crate::poly;
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Ellipse,
    Superellipse,
    Egg,
    Rrect,
    /// Regular polygon.
    Ngon,
}

impl Curve {
    pub fn parse(w: &str) -> Option<Self> {
        Some(match w {
            "ellipse" => Curve::Ellipse,
            "superellipse" => Curve::Superellipse,
            "egg" => Curve::Egg,
            "rrect" => Curve::Rrect,
            "ngon" => Curve::Ngon,
            _ => return None,
        })
    }

    pub fn usage(self) -> &'static str {
        match self {
            Curve::Ellipse => "ellipse(cx, cy, rx, ry)",
            Curve::Superellipse => "superellipse(cx, cy, rx, ry, n), n from 1.2 to 20, 2 is an ellipse",
            Curve::Egg => "egg(cx, cy, width, length, k), k from -0.4 to 0.4, above 0 narrows towards +y",
            Curve::Rrect => "rrect(x0, y0, x1, y1, r)",
            Curve::Ngon => "ngon(cx, cy, across, n): n sides, `across` from flat to flat, a flat at the bottom",
        }
    }

    pub fn arity(self) -> usize {
        match self {
            Curve::Ellipse | Curve::Ngon => 4,
            _ => 5,
        }
    }

    /// The last value of these is a plain number, not a length.
    pub fn last_is_number(self) -> bool {
        matches!(self, Curve::Superellipse | Curve::Egg | Curve::Ngon)
    }

    /// Counter-clockwise outline; `n` is the number of segments per turn.
    pub fn points(self, v: &[f64], n: usize) -> Result<Vec<V2>, String> {
        let bad = |why: String| format!("wrong size in {}: {why}", self.usage());
        let snap = |x: f64| if x.abs() < 1e-12 { 0.0 } else { x };
        let turn = move |k: usize| {
            let t = TAU * k as f64 / n as f64;
            (snap(t.cos()), snap(t.sin()))
        };
        if self == Curve::Rrect {
            let (x0, x1) = (v[0].min(v[2]), v[0].max(v[2]));
            let (y0, y1) = (v[1].min(v[3]), v[1].max(v[3]));
            let half = (x1 - x0).min(y1 - y0) / 2.0;
            if half <= 1e-9 {
                return Err(bad("the two corners give no area".into()));
            }
            if v[4] <= 1e-9 || v[4] > half + 1e-9 {
                return Err(bad(format!("r must be above 0 and at most {} m, half the shorter side, got {}", short(half), short(v[4]))));
            }
            // just under half a side, so neighbouring corners never share a point
            let r = v[4].min(half * 0.9999);
            let m = (n / 4).max(1);
            let mut out = vec![];
            for (q, (cx, cy)) in
                [(x1 - r, y1 - r), (x0 + r, y1 - r), (x0 + r, y0 + r), (x1 - r, y0 + r)].into_iter().enumerate()
            {
                for k in 0..=m {
                    let t = FRAC_PI_2 * (q as f64 + k as f64 / m as f64);
                    out.push(v2(cx + r * snap(t.cos()), cy + r * snap(t.sin())));
                }
            }
            return Ok(out);
        }
        if v[2] <= 1e-9 || v[3] <= 1e-9 {
            return Err(bad(format!("both sizes must be above 0, got {} and {}", short(v[2]), short(v[3]))));
        }
        if self == Curve::Ngon {
            if !(3.0..=200.0).contains(&v[3]) || (v[3] - v[3].round()).abs() > 1e-6 {
                return Err(format!("a regular polygon has 3 to 200 sides, a whole number: {}", self.usage()));
            }
            let half = std::f64::consts::PI / v[3].round();
            let r = v[2] / 2.0 / half.cos();
            return Ok((0..v[3].round() as usize)
                .map(|k| {
                    let t = half * (2 * k + 1) as f64 - FRAC_PI_2;
                    v2(v[0] + r * t.cos(), v[1] + r * t.sin())
                })
                .collect());
        }
        match self {
            Curve::Superellipse => {
                if !(1.2..=20.0).contains(&v[4]) {
                    return Err(bad(format!("the exponent n must be from 1.2 to 20, got {}", short(v[4]))));
                }
                let p = |x: f64| x.signum() * x.abs().powf(2.0 / v[4]);
                Ok((0..n)
                    .map(|k| {
                        let (c, s) = turn(k);
                        v2(v[0] + v[2] * p(c), v[1] + v[3] * p(s))
                    })
                    .collect())
            }
            Curve::Egg => {
                let e = v[4];
                if !(-0.4..=0.4).contains(&e) {
                    return Err(bad(format!("k must be from -0.4 to 0.4, got {}", short(e))));
                }
                // cos t (1 - e sin t) peaks here; dividing by it keeps the stated width exact
                let s = if e == 0.0 { 0.0 } else { (1.0 - (1.0 + 8.0 * e * e).sqrt()) / (4.0 * e) };
                let peak = (1.0 - s * s).sqrt() * (1.0 - e * s);
                Ok((0..n)
                    .map(|k| {
                        let (c, s) = turn(k);
                        v2(v[0] + v[2] / 2.0 * c * (1.0 - e * s) / peak, v[1] + v[3] / 2.0 * s)
                    })
                    .collect())
            }
            _ => Ok((0..n)
                .map(|k| {
                    let (c, s) = turn(k);
                    v2(v[0] + v[2] * c, v[1] + v[3] * s)
                })
                .collect()),
        }
    }
}

thread_local!(static SPENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Work spent on trial builds since the last call, in triangles.
pub(super) fn take_spent() -> usize {
    SPENT.with(|s| s.replace(0))
}

const BIG: &str = "round or shell is larger than the outline allows; make it smaller";

/// A size in a message, without float tails.
pub(super) fn short(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

fn end_words(chamfer: bool, round: [f64; 2], shell: Option<f64>) -> String {
    let mm = |x: f64| short(x * 1000.0);
    let mut said = vec![];
    if round.iter().any(|r| *r > 0.0) {
        let edge = if chamfer { "chamfer" } else { "round" };
        said.push(format!("{edge}({} mm, {} mm)", mm(round[0]), mm(round[1])));
    }
    if let Some(t) = shell {
        said.push(format!("shell {} mm", mm(t)));
    }
    said.join(" with ")
}

/// A moved outline neither crosses nor touches itself; points closed to one count once.
pub(super) fn clear(r: &[V2]) -> bool {
    const EPS: f64 = 1e-9;
    let mut q: Vec<V2> = vec![];
    for &p in r {
        if q.last().is_none_or(|l| (p - *l).len() > EPS) {
            q.push(p);
        }
    }
    while q.len() > 1 && (q[0] - q[q.len() - 1]).len() <= EPS {
        q.pop();
    }
    let n = q.len();
    let near = |p: V2, a: V2, b: V2| {
        let (d, w) = (b - a, p - a);
        let t = (w.dot(d) / d.dot(d)).clamp(0.0, 1.0);
        (w - d * t).len() <= EPS
    };
    n >= 3
        && (0..n).all(|i| {
            let (a, b) = (q[i], q[(i + 1) % n]);
            (i + 2..n).filter(|&j| !(i == 0 && j == n - 1)).all(|j| {
                let (c, d) = (q[j], q[(j + 1) % n]);
                !(crate::predicates::segments_meet(a, b, c, d) || near(c, a, b) || near(d, a, b) || near(a, c, d) || near(b, c, d))
            })
        })
}

/// Outline moved inwards by `d`, same vertex count. Edges that vanish on the way (the arc of a
/// corner no larger than `d`) close to one point; `None` when nothing is left.
pub fn inset(p: &[V2], d: f64) -> Option<Vec<V2>> {
    if d <= 0.0 {
        return Some(p.to_vec());
    }
    let n = p.len();
    let normal = |k: usize| {
        let e = p[(k + 1) % n] - p[k];
        v2(-e.y, e.x) * (1.0 / e.len().max(1e-15))
    };
    let out: Vec<V2> = (0..n)
        .map(|k| {
            let (a, b) = (normal((k + n - 1) % n), normal(k));
            p[k] + (a + b) * (d / (1.0 + a.dot(b)).max(1e-6))
        })
        .collect();
    let kept = (0..n).all(|k| {
        let j = (k + 1) % n;
        (out[j] - out[k]).dot(p[j] - p[k]) > 0.0
    });
    if kept {
        return (poly::area(&out) > 1e-12).then_some(out);
    }
    let mut live: Vec<usize> = (0..n).filter(|&k| (p[(k + 1) % n] - p[k]).len() > 1e-12).collect();
    loop {
        let m = live.len();
        if m < 3 {
            return None;
        }
        // where the moved lines of two neighbouring edges meet
        let meet = |a: usize, b: usize| -> Option<V2> {
            let (u, v) = (p[(a + 1) % n] - p[a], p[(b + 1) % n] - p[b]);
            let (s, t) = (p[a] + normal(a) * d, p[b] + normal(b) * d);
            let x = u.cross(v);
            if x.abs() < 1e-9 * u.len() * v.len() {
                return (u.dot(v) > 0.0 && (t - s).cross(u).abs() < 1e-9 * u.len()).then_some(t);
            }
            Some(s + u * ((t - s).cross(v) / x))
        };
        let at = (0..m).map(|i| meet(live[(i + m - 1) % m], live[i])).collect::<Option<Vec<V2>>>()?;
        // the edge that turned over most goes first
        let left = |i: usize| {
            let e = p[(live[i] + 1) % n] - p[live[i]];
            (at[(i + 1) % m] - at[i]).dot(e) / e.dot(e)
        };
        let worst = (0..m).min_by(|a, b| left(*a).total_cmp(&left(*b)))?;
        if left(worst) < 1e-9 {
            live.remove(worst);
            continue;
        }
        // vertex k lies between the last live edge before it and the next one from it
        let out: Vec<V2> = (0..n).map(|k| at[live.iter().position(|&e| e >= k).unwrap_or(0)]).collect();
        return (poly::area(&at) > 1e-12).then_some(out);
    }
}

/// Outline with edge k (point k to k + 1) moved inwards by `d[k]`, outwards when negative; same
/// vertex count, each point where its two moved edges meet. `None` when an edge would vanish or
/// turn over.
pub fn offset(p: &[V2], d: &[f64]) -> Option<Vec<V2>> {
    let n = p.len();
    let normal = |k: usize| {
        let e = p[(k + 1) % n] - p[k];
        v2(-e.y, e.x) * (1.0 / e.len().max(1e-15))
    };
    let out: Vec<V2> = (0..n)
        .map(|k| {
            let j = (k + n - 1) % n;
            let (a, b, da, db) = (normal(j), normal(k), d[j], d[k]);
            let det = a.cross(b);
            if det.abs() < 1e-9 {
                // the edges run on in one line: the point moves square to it
                return p[k] + a * ((da + db) / 2.0);
            }
            p[k] + v2((da * b.y - db * a.y) / det, (a.x * db - b.x * da) / det)
        })
        .collect();
    let kept = (0..n).all(|k| {
        let j = (k + 1) % n;
        (out[j] - out[k]).dot(p[j] - p[k]) > 0.0
    });
    (kept && poly::area(&out) > 1e-12 && clear(&out)).then_some(out)
}

/// One station of a loft: height, outline and, for a hollow outline, its inner outline.
pub type Ring = (f64, Vec<V2>, Vec<V2>);

/// A loft with evaluated sizes; sections have equal vertex counts, `z` grows.
pub struct Loft {
    pub sections: Vec<Vec<V2>>,
    /// Inner outlines (counter-clockwise), one per section, or none.
    pub holes: Vec<Vec<V2>>,
    pub z: Vec<f64>,
    /// Edge radius at the first and the last section.
    pub round: [f64; 2],
    /// The edge is a straight bevel of that size, not a quarter circle.
    pub chamfer: bool,
    /// Bevel run across the end per unit of depth down the side: 1 is 45 degrees.
    pub run: f64,
    /// Share (0 to 1) of the end size each outline edge takes at the first and the last
    /// section; empty: every edge whole.
    pub weights: [Vec<f64>; 2],
    /// The same for the edges of the inner outline.
    pub hole_weights: [Vec<f64>; 2],
    /// Wall and floor thickness, open at the last section.
    pub shell: Option<f64>,
    /// Floor of the shell; 0 for a tube open at both ends.
    pub floor: f64,
    /// Refuse an outline that crosses itself once moved in; plain `round` and `shell` draw it.
    pub strict: bool,
}

/// Monotone cubic through the values `y` at the places `z`: no overshoot, a straight line between
/// two of them.
pub(super) fn through(z: &[f64], y: impl Fn(usize) -> f64, at: f64) -> f64 {
    let last = z.len() - 2;
    let k = (0..=last).find(|&k| at <= z[k + 1]).unwrap_or(last);
    let h = z[k + 1] - z[k];
    let t = ((at - z[k]) / h).clamp(0.0, 1.0);
    let sec = |j: usize| (y(j + 1) - y(j)) / (z[j + 1] - z[j]);
    let slope = |j: usize| {
        if j == 0 {
            return sec(0);
        }
        if j > last {
            return sec(last);
        }
        let (a, b) = (sec(j - 1), sec(j));
        if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
    };
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y(k)
        + (t3 - 2.0 * t2 + t) * h * slope(k)
        + (3.0 * t2 - 2.0 * t3) * y(k + 1)
        + (t3 - t2) * h * slope(k + 1)
}

impl Loft {
    /// Monotone cubic through `secs` (one per height): no overshoot, a straight line between two.
    fn interp(&self, secs: &[Vec<V2>], z: f64) -> Vec<V2> {
        let axis = |i: usize, f: fn(&V2) -> f64| through(&self.z, |j| f(&secs[j][i]), z);
        (0..secs[0].len()).map(|i| v2(axis(i, |p| p.x), axis(i, |p| p.y))).collect()
    }

    fn at(&self, z: f64, wall: f64) -> Result<(Vec<V2>, Vec<V2>), String> {
        let (lo, hi) = (self.z[0], self.z[self.z.len() - 1]);
        let (chamfer, run) = (self.chamfer, self.run);
        let arc = |r: f64, d: f64| match (d <= 0.0, chamfer) {
            (true, _) => 0.0,
            (_, true) => d * run,
            _ => r - (r * r - d * d).max(0.0).sqrt(),
        };
        let (d0, d1) = (arc(self.round[0], lo + self.round[0] - z), arc(self.round[1], z - hi + self.round[1]));
        let big = || BIG.to_string();
        let outline = self.interp(&self.sections, z);
        let per_edge = |w: &[Vec<f64>; 2], n: usize, sign: f64, wall: f64| -> Vec<f64> {
            let at = |v: &Vec<f64>, k: usize| v.get(k).copied().unwrap_or(1.0);
            (0..n).map(|k| sign * (d0 * at(&w[0], k) + d1 * at(&w[1], k)) + wall).collect()
        };
        let outer = if self.weights.iter().all(|w| w.is_empty()) {
            inset(&outline, d0 + d1 + wall)
        } else {
            offset(&outline, &per_edge(&self.weights, outline.len(), 1.0, wall))
        }
        .ok_or_else(big)?;
        if self.strict && !clear(&outer) {
            return Err(big());
        }
        if self.holes.is_empty() {
            return Ok((outer, vec![]));
        }
        // a rounded end edge of the inner outline takes material from the hole side: it grows
        let hole = self.interp(&self.holes, z);
        let hole = offset(&hole, &per_edge(&self.hole_weights, hole.len(), -1.0, 0.0)).ok_or_else(big)?;
        // every corner inside is not enough: a notch of the outline can cross an edge between them
        let edge = |r: &[V2], i: usize| (r[i], r[(i + 1) % r.len()]);
        let crosses = (0..hole.len()).any(|i| {
            let (a, b) = edge(&hole, i);
            (0..outer.len()).any(|j| {
                let (c, d) = edge(&outer, j);
                crate::predicates::segments_meet(a, b, c, d)
            })
        });
        if crosses || !hole.iter().all(|q| poly::contains(std::slice::from_ref(&outer), *q)) {
            return Err(big());
        }
        Ok((outer, hole))
    }

    /// `rings` with the end sizes cut down to the largest share that fits (found by halving);
    /// returns the share, 1 when everything fit.
    pub fn rings_fitted(&mut self, segments: usize) -> Result<(Vec<Ring>, f64), String> {
        let base = self.round;
        let h = self.z[self.z.len() - 1] - self.z[0];
        let sum = base[0] + base[1];
        let top = if sum > h * 0.999 { h * 0.999 / sum } else { 1.0 };
        self.round = base.map(|r| r * top);
        if let Ok(r) = self.rings_once(segments) {
            return Ok((r, top));
        }
        let (mut lo, mut hi) = (0.0, top);
        for _ in 0..30 {
            let mid = (lo + hi) / 2.0;
            self.round = base.map(|r| r * mid);
            if self.rings_once(segments).is_ok() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        self.round = base.map(|r| r * lo);
        Ok((self.rings(segments)?, lo))
    }

    /// Rings in order, outside first; for a shell the inside follows from the rim down to the floor.
    pub fn rings(&self, segments: usize) -> Result<Vec<Ring>, String> {
        self.rings_once(segments).map_err(|e| {
            let fits = if e == BIG { self.largest(segments) } else { None };
            fits.map_or(e, |(round, shell)| format!("{BIG}: {} builds", end_words(self.chamfer, round, shell)))
        })
    }

    /// The largest share of round and shell together that builds, in 0.1 mm steps downwards,
    /// found by halving; `None` when no such size builds.
    fn largest(&self, segments: usize) -> Option<([f64; 2], Option<f64>)> {
        let down = |x: f64| (x * 1e4).floor() / 1e4;
        let at = |share: f64| {
            let shell = self.shell.map(|t| down(t * share));
            Loft {
                sections: self.sections.clone(),
                holes: self.holes.clone(),
                z: self.z.clone(),
                round: self.round.map(|r| down(r * share)),
                chamfer: self.chamfer,
                run: self.run,
                weights: self.weights.clone(),
                hole_weights: self.hole_weights.clone(),
                shell,
                floor: if self.shell == Some(self.floor) { shell.unwrap_or(0.0) } else { self.floor },
                strict: self.strict,
            }
        };
        let builds = |l: &Loft| l.shell.map_or(true, |t| t > 0.0) && l.rings_once(segments).is_ok();
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..12 {
            if crate::cancel::requested() {
                return None;
            }
            let mid = (lo + hi) / 2.0;
            // counted for the caller's work limit, about the triangles of one body
            let ends = 2 * segments.max(4) * self.sections.first().map_or(0, Vec::len);
            SPENT.with(|s| s.set(s.get().saturating_add(ends)));
            if builds(&at(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let best = at(lo);
        let some = best.round.iter().any(|r| *r > 0.0) || best.shell.is_some_and(|t| t > 0.0);
        (some && builds(&best)).then(|| (best.round, best.shell))
    }

    fn rings_once(&self, segments: usize) -> Result<Vec<Ring>, String> {
        let (lo, hi) = (self.z[0], self.z[self.z.len() - 1]);
        let [r0, r1] = self.round;
        if r0 < 0.0 || r1 < 0.0 || r0 + r1 > hi - lo + 1e-9 {
            return Err("round radii must be 0 or more and fit the height".into());
        }
        if let Some(t) = self.shell {
            if !self.holes.is_empty() {
                return Err("a ring or frame outline has its opening already: no shell".into());
            }
            if t <= 1e-9 || (self.floor == t && t >= hi - lo) {
                return Err(format!("shell thickness must be above 0 and below the height, got {t} m in a height of {} m", hi - lo));
            }
            if self.floor < 0.0 || self.floor >= hi - lo {
                return Err("the floor of a shell is 0 (open at both ends) or more and below the height".into());
            }
            if r1 > 0.0 {
                return Err("a shell is open at the top: use round(bottom, 0)".into());
            }
        }
        let steps = (segments / 4).max(2);
        let mut zs = vec![lo, hi, lo + r0, hi - r1];
        // a bevel is one straight run: no rings between its ends
        let arc_rings = if self.chamfer { 1 } else { steps };
        for j in 1..arc_rings {
            let s = (FRAC_PI_2 * j as f64 / steps as f64).sin();
            zs.push(lo + r0 * (1.0 - s));
            zs.push(hi - r1 * (1.0 - s));
        }
        let spans = if self.z.len() > 2 { steps } else { 1 };
        for w in self.z.windows(2) {
            zs.extend((0..spans).map(|j| w[0] + (w[1] - w[0]) * j as f64 / spans as f64));
        }
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
        let mut out = zs
            .iter()
            .map(|&z| {
                let (o, h) = self.at(z, 0.0)?;
                Ok((z, o, h))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if let Some(t) = self.shell {
            let floor = lo + self.floor;
            let mut inner: Vec<f64> = zs.into_iter().filter(|z| *z > floor + 1e-7).collect();
            inner.insert(0, floor);
            for z in inner.into_iter().rev() {
                out.push((z, self.at(z, t)?.0, vec![]));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two 10 mm squares joined by a neck 2 mm wide, metres.
    fn dumbbell() -> Vec<V2> {
        [(0., 0.), (10., 0.), (10., 4.), (20., 4.), (20., 0.), (30., 0.), (30., 10.), (20., 10.), (20., 6.), (10., 6.), (10., 10.), (0., 10.)]
            .map(|(x, y)| v2(x * 1e-3, y * 1e-3))
            .to_vec()
    }

    #[test]
    fn the_round_a_refusal_names_builds() {
        let square = |x0: f64, y0: f64, x1: f64, y1: f64| vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)];
        let circle = |r: f64| (0..64).map(|k| TAU * k as f64 / 64.0).map(|t| v2(r * t.cos(), r * t.sin())).collect::<Vec<_>>();
        let shapes: [(Vec<V2>, Option<Vec<V2>>, f64); 4] = [
            (circle(0.1), Some(circle(0.09)), 0.008),
            (square(0.0, 0.0, 0.1, 0.1), Some(square(0.005, 0.005, 0.095, 0.095)), 0.008),
            (vec![v2(0.0, 0.0), v2(0.1, 0.0), v2(0.1, 0.02), v2(0.02, 0.02), v2(0.02, 0.1), v2(0.0, 0.1)], None, 0.015),
            (vec![v2(0.0, 0.0), v2(0.1, 0.0), v2(0.05, 0.087)], None, 0.04),
        ];
        for (outline, hole, round) in shapes {
            let mut l = Loft {
                holes: hole.map(|h| vec![h.clone(), h]).unwrap_or_default(),
                sections: vec![outline.clone(), outline],
                z: vec![0.0, 0.1],
                round: [round, 0.0],
                chamfer: false,
                run: 1.0,
                weights: [vec![], vec![]],
                hole_weights: [vec![], vec![]],
                shell: None,
                floor: 0.0,
                strict: true,
            };
            let said = l.rings(64).unwrap_err();
            let (named, shell) = l.largest(64).expect("some size builds");
            assert!(said.ends_with(&format!("{} builds", end_words(false, named, shell))), "{said}");
            assert!(take_spent() > 0, "the trials are counted");
            l.round = named;
            assert!(l.rings(64).is_ok(), "{said}");
        }
    }

    #[test]
    fn a_neck_that_would_cross_itself_is_refused() {
        let p = dumbbell();
        assert!(inset(&p, 0.0005).is_some() && offset(&p, &vec![0.0005; p.len()]).is_some());
        // plain round and shell draw such an outline, so inset still returns it
        assert!(!clear(&inset(&p, 0.0015).unwrap()));
        assert_eq!(offset(&p, &vec![0.0015; p.len()]), None);
    }
}

