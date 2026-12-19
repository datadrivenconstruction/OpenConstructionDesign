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
}

impl Curve {
    pub fn parse(w: &str) -> Option<Self> {
        Some(match w {
            "ellipse" => Curve::Ellipse,
            "superellipse" => Curve::Superellipse,
            "egg" => Curve::Egg,
            "rrect" => Curve::Rrect,
            _ => return None,
        })
    }

    pub fn usage(self) -> &'static str {
        match self {
            Curve::Ellipse => "ellipse(cx, cy, rx, ry)",
            Curve::Superellipse => "superellipse(cx, cy, rx, ry, n), n from 1.2 to 20, 2 is an ellipse",
            Curve::Egg => "egg(cx, cy, width, length, k), k from -0.4 to 0.4, above 0 narrows towards +y",
            Curve::Rrect => "rrect(x0, y0, x1, y1, r)",
        }
    }

    pub fn arity(self) -> usize {
        match self {
            Curve::Ellipse => 4,
            _ => 5,
        }
    }

    /// The last value of these is a plain number, not a length.
    pub fn last_is_number(self) -> bool {
        matches!(self, Curve::Superellipse | Curve::Egg)
    }

    /// Counter-clockwise outline; `n` is the number of segments per turn.
    pub fn points(self, v: &[f64], n: usize) -> Result<Vec<V2>, String> {
        let bad = || format!("wrong size in {}", self.usage());
        let snap = |x: f64| if x.abs() < 1e-12 { 0.0 } else { x };
        let turn = move |k: usize| {
            let t = TAU * k as f64 / n as f64;
            (snap(t.cos()), snap(t.sin()))
        };
        if self == Curve::Rrect {
            let (x0, x1) = (v[0].min(v[2]), v[0].max(v[2]));
            let (y0, y1) = (v[1].min(v[3]), v[1].max(v[3]));
            let half = (x1 - x0).min(y1 - y0) / 2.0;
            if half <= 1e-9 || v[4] <= 1e-9 || v[4] > half + 1e-9 {
                return Err(bad());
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
            return Err(bad());
        }
        match self {
            Curve::Superellipse => {
                if !(1.2..=20.0).contains(&v[4]) {
                    return Err(bad());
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
                    return Err(bad());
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

/// Outline moved inwards by `d`, same vertex count; `None` when an edge would vanish or turn over.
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
    (kept && poly::area(&out) > 1e-12).then_some(out)
}

/// A loft with evaluated sizes; sections have equal vertex counts, `z` grows.
pub struct Loft {
    pub sections: Vec<Vec<V2>>,
    pub z: Vec<f64>,
    /// Edge radius at the first and the last section.
    pub round: [f64; 2],
    /// The edge is a straight bevel of that size, not a quarter circle.
    pub chamfer: bool,
    /// Bevel run across the end per unit of depth down the side: 1 is 45 degrees.
    pub run: f64,
    /// Wall and floor thickness, open at the last section.
    pub shell: Option<f64>,
}

impl Loft {
    /// Monotone cubic through the sections: no overshoot, a straight line between two sections.
    fn section(&self, z: f64) -> Vec<V2> {
        let last = self.z.len() - 2;
        let k = (0..=last).find(|&k| z <= self.z[k + 1]).unwrap_or(last);
        let h = self.z[k + 1] - self.z[k];
        let t = ((z - self.z[k]) / h).clamp(0.0, 1.0);
        let axis = |i: usize, f: fn(&V2) -> f64| {
            let y = |j: usize| f(&self.sections[j][i]);
            let sec = |j: usize| (y(j + 1) - y(j)) / (self.z[j + 1] - self.z[j]);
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
        };
        (0..self.sections[0].len()).map(|i| v2(axis(i, |p| p.x), axis(i, |p| p.y))).collect()
    }

    fn at(&self, z: f64, wall: f64) -> Result<Vec<V2>, String> {
        let (lo, hi) = (self.z[0], self.z[self.z.len() - 1]);
        let (chamfer, run) = (self.chamfer, self.run);
        let arc = |r: f64, d: f64| match (d <= 0.0, chamfer) {
            (true, _) => 0.0,
            (_, true) => d * run,
            _ => r - (r * r - d * d).max(0.0).sqrt(),
        };
        let d = arc(self.round[0], lo + self.round[0] - z) + arc(self.round[1], z - hi + self.round[1]);
        inset(&self.section(z), d + wall)
            .ok_or_else(|| "round or shell is larger than the outline allows; make it smaller".to_string())
    }

    /// `rings` with the end sizes cut down to the largest share that fits (found by halving);
    /// returns the share, 1 when everything fit.
    pub fn rings_fitted(&mut self, segments: usize) -> Result<(Vec<(f64, Vec<V2>)>, f64), String> {
        let base = self.round;
        let h = self.z[self.z.len() - 1] - self.z[0];
        let sum = base[0] + base[1];
        let top = if sum > h * 0.999 { h * 0.999 / sum } else { 1.0 };
        self.round = base.map(|r| r * top);
        if let Ok(r) = self.rings(segments) {
            return Ok((r, top));
        }
        let (mut lo, mut hi) = (0.0, top);
        for _ in 0..30 {
            let mid = (lo + hi) / 2.0;
            self.round = base.map(|r| r * mid);
            if self.rings(segments).is_ok() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        self.round = base.map(|r| r * lo);
        Ok((self.rings(segments)?, lo))
    }

    /// Rings in order, outside first; for a shell the inside follows from the rim down to the floor.
    pub fn rings(&self, segments: usize) -> Result<Vec<(f64, Vec<V2>)>, String> {
        let (lo, hi) = (self.z[0], self.z[self.z.len() - 1]);
        let [r0, r1] = self.round;
        if r0 < 0.0 || r1 < 0.0 || r0 + r1 > hi - lo + 1e-9 {
            return Err("round radii must be 0 or more and fit the height".into());
        }
        if let Some(t) = self.shell {
            if t <= 1e-9 || t >= hi - lo {
                return Err("shell thickness must be above 0 and below the height".into());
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
        let mut out = zs.iter().map(|&z| Ok((z, self.at(z, 0.0)?))).collect::<Result<Vec<_>, String>>()?;
        if let Some(t) = self.shell {
            let floor = lo + t;
            let mut inner: Vec<f64> = zs.into_iter().filter(|z| *z > floor + 1e-7).collect();
            inner.insert(0, floor);
            for z in inner.into_iter().rev() {
                out.push((z, self.at(z, t)?));
            }
        }
        Ok(out)
    }
}
