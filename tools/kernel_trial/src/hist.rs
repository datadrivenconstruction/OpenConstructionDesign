// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Part histories and the independent truth about them: membership of a point and the length of a
//! line inside the part come from the formulas of the tools, never from a kernel or a mesh.

use crate::vec::*;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Cut,
    Keep,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// From the origin along the axes.
    Block(P),
    Cyl { r: f64, h: f64 },
    /// Radius `a` at the origin, `b` at `h`.
    Cone { a: f64, b: f64, h: f64 },
    Ball(f64),
    /// Half circles about the origin and (l, 0), straight between them.
    Slot { l: f64, r: f64, h: f64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub f: Fr,
    pub k: Kind,
}

pub fn block(o: P, s: P) -> Tool {
    Tool { f: Fr::at(o), k: Kind::Block(s) }
}
pub fn cyl(f: Fr, r: f64, h: f64) -> Tool {
    Tool { f, k: Kind::Cyl { r, h } }
}
pub fn cone(f: Fr, a: f64, b: f64, h: f64) -> Tool {
    Tool { f, k: Kind::Cone { a, b, h } }
}

/// Roots of a t² + 2 b t + c.
fn quad(a: f64, b: f64, c: f64, out: &mut Vec<f64>) {
    if a.abs() < 1e-14 {
        if b.abs() > 1e-14 {
            out.push(-c / (2.0 * b));
        }
        return;
    }
    let d = b * b - a * c;
    if d >= 0.0 {
        let s = d.sqrt();
        out.push((-b - s) / a);
        out.push((-b + s) / a);
    }
}

impl Tool {
    pub fn volume(&self) -> f64 {
        match self.k {
            Kind::Block(s) => s[0] * s[1] * s[2],
            Kind::Cyl { r, h } => PI * r * r * h,
            Kind::Cone { a, b, h } => PI * h * (a * a + a * b + b * b) / 3.0,
            Kind::Ball(r) => 4.0 / 3.0 * PI * r * r * r,
            Kind::Slot { l, r, h } => (PI * r * r + 2.0 * r * l) * h,
        }
    }

    pub fn holds(&self, p: P) -> bool {
        let q = self.f.local(p);
        let flat = q[0].hypot(q[1]);
        match self.k {
            Kind::Block(s) => (0..3).all(|i| q[i] >= 0.0 && q[i] <= s[i]),
            Kind::Cyl { r, h } => flat <= r && q[2] >= 0.0 && q[2] <= h,
            Kind::Cone { a, b, h } => q[2] >= 0.0 && q[2] <= h && flat <= a + (b - a) * q[2] / h,
            Kind::Ball(r) => len(q) <= r,
            Kind::Slot { l, r, h } => {
                let x = q[0] - q[0].clamp(0.0, l);
                q[2] >= 0.0 && q[2] <= h && x.hypot(q[1]) <= r
            }
        }
    }

    /// Distance to the nearest of the tool's (unbounded) surfaces: a lower bound for the
    /// distance to its skin.
    pub fn margin(&self, p: P) -> f64 {
        let q = self.f.local(p);
        let flat = q[0].hypot(q[1]);
        let caps = |h: f64| q[2].abs().min((q[2] - h).abs());
        match self.k {
            Kind::Block(s) => (0..3).map(|i| q[i].abs().min((q[i] - s[i]).abs())).fold(f64::MAX, f64::min),
            Kind::Cyl { r, h } => (flat - r).abs().min(caps(h)),
            Kind::Cone { a, b, h } => {
                let k = (b - a) / h;
                ((flat - a - k * q[2]).abs() / (1.0 + k * k).sqrt()).min(caps(h))
            }
            Kind::Ball(r) => (len(q) - r).abs(),
            Kind::Slot { l, r, h } => {
                let x = q[0] - q[0].clamp(0.0, l);
                (x.hypot(q[1]) - r).abs().min(caps(h))
            }
        }
    }

    /// Where the line p + t d may enter or leave the tool.
    fn meets(&self, p: P, d: P, out: &mut Vec<f64>) {
        let (o, e) = (self.f.local(p), self.f.dir_in(d));
        let slab = |i: usize, h: f64, out: &mut Vec<f64>| {
            if e[i].abs() > 1e-14 {
                out.push(-o[i] / e[i]);
                out.push((h - o[i]) / e[i]);
            }
        };
        let round = |cx: f64, r: f64, out: &mut Vec<f64>| {
            let x = o[0] - cx;
            quad(e[0] * e[0] + e[1] * e[1], x * e[0] + o[1] * e[1], x * x + o[1] * o[1] - r * r, out);
        };
        match self.k {
            Kind::Block(s) => (0..3).for_each(|i| slab(i, s[i], out)),
            Kind::Cyl { r, h } => {
                slab(2, h, out);
                round(0.0, r, out);
            }
            Kind::Cone { a, b, h } => {
                slab(2, h, out);
                let k = (b - a) / h;
                let (c, g) = (a + k * o[2], k * e[2]);
                quad(
                    e[0] * e[0] + e[1] * e[1] - g * g,
                    o[0] * e[0] + o[1] * e[1] - c * g,
                    o[0] * o[0] + o[1] * o[1] - c * c,
                    out,
                );
            }
            Kind::Ball(r) => quad(dot(e, e), dot(o, e), dot(o, o) - r * r, out),
            Kind::Slot { l, r, h } => {
                slab(2, h, out);
                round(0.0, r, out);
                round(l, r, out);
                if e[1].abs() > 1e-14 {
                    out.push((r - o[1]) / e[1]);
                    out.push((-r - o[1]) / e[1]);
                }
            }
        }
    }

    /// Corners of a box around the tool, in world coordinates.
    pub fn corners(&self) -> Vec<P> {
        let (lo, hi) = match self.k {
            Kind::Block(s) => ([0.0; 3], s),
            Kind::Cyl { r, h } => ([-r, -r, 0.0], [r, r, h]),
            Kind::Cone { a, b, h } => {
                let r = a.max(b);
                ([-r, -r, 0.0], [r, r, h])
            }
            Kind::Ball(r) => ([-r; 3], [r; 3]),
            Kind::Slot { l, r, h } => ([-r, -r, 0.0], [l + r, r, h]),
        };
        (0..8)
            .map(|i| {
                let c = |k: usize| if i >> k & 1 == 0 { lo[k] } else { hi[k] };
                self.f.world([c(0), c(1), c(2)])
            })
            .collect()
    }

    /// A point on the tool's skin (block: any face; round forms: the wall), for samples near it.
    pub fn skin(&self, r: &mut Rng) -> P {
        let (u, v, w) = (r.unit(), r.unit(), r.unit());
        // a direction from a square, no trigonometry
        let (x, y) = (2.0 * u - 1.0, 2.0 * v - 1.0);
        let n = x.hypot(y).max(1e-9);
        let (c, s) = (x / n, y / n);
        let l = match self.k {
            Kind::Block(d) => {
                let mut p = [u * d[0], v * d[1], w * d[2]];
                let i = r.below(3) as usize;
                p[i] = if r.chance(50) { 0.0 } else { d[i] };
                p
            }
            Kind::Cyl { r, h } => [r * c, r * s, w * h],
            Kind::Cone { a, b, h } => {
                let q = a + (b - a) * w;
                [q * c, q * s, w * h]
            }
            Kind::Ball(r) => {
                let z = 2.0 * w - 1.0;
                let q = (1.0 - z * z).sqrt();
                [r * q * c, r * q * s, r * z]
            }
            Kind::Slot { l, r, h } => [if c > 0.0 { l } else { 0.0 } + r * c, r * s, w * h],
        };
        self.f.world(l)
    }
}

/// A part: a first tool, then tools added, cut or kept.
#[derive(Clone, Debug)]
pub struct Hist {
    pub base: Tool,
    pub steps: Vec<(Op, Tool)>,
}

impl Hist {
    pub fn of(base: Tool) -> Hist {
        Hist { base, steps: vec![] }
    }
    pub fn add(mut self, t: Tool) -> Hist {
        self.steps.push((Op::Add, t));
        self
    }
    pub fn cut(mut self, t: Tool) -> Hist {
        self.steps.push((Op::Cut, t));
        self
    }
    pub fn keep(mut self, t: Tool) -> Hist {
        self.steps.push((Op::Keep, t));
        self
    }
    pub fn moved(&self, m: &Fr) -> Hist {
        let go = |t: &Tool| Tool { f: t.f.moved(m), k: t.k };
        Hist { base: go(&self.base), steps: self.steps.iter().map(|(o, t)| (*o, go(t))).collect() }
    }
    pub fn tools(&self) -> impl Iterator<Item = &Tool> {
        std::iter::once(&self.base).chain(self.steps.iter().map(|s| &s.1))
    }

    pub fn holds(&self, p: P) -> bool {
        let mut on = self.base.holds(p);
        for (op, t) in &self.steps {
            on = match op {
                Op::Add => on || t.holds(p),
                Op::Cut => on && !t.holds(p),
                Op::Keep => on && t.holds(p),
            };
        }
        on
    }

    pub fn margin(&self, p: P) -> f64 {
        self.tools().map(|t| t.margin(p)).fold(f64::MAX, f64::min)
    }

    /// Corners of the boxes of everything that adds material.
    pub fn corners(&self) -> Vec<P> {
        let mut c = self.base.corners();
        for (op, t) in &self.steps {
            if *op == Op::Add {
                c.extend(t.corners());
            }
        }
        c
    }

    pub fn size(&self) -> f64 {
        let c = self.corners();
        let ext = |i: usize| {
            let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[i]), a.1.max(p[i])));
            hi - lo
        };
        len([ext(0), ext(1), ext(2)])
    }

    /// Volume from n x n parallel lines: exact along each line, midpoint rule across them. The
    /// lines are askew to every axis, so the length inside is continuous across them.
    fn volume_n(&self, n: usize) -> f64 {
        let f = Fr::new(self.base.f.o, [0.411, 0.377, 0.829], [0.913, -0.271, 0.117]);
        let c: Vec<P> = self.corners().iter().map(|p| f.local(*p)).collect();
        let span = |i: usize| c.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[i]), a.1.max(p[i])));
        let ((ulo, uhi), (vlo, vhi)) = (span(0), span(1));
        let (du, dv) = ((uhi - ulo) / n as f64, (vhi - vlo) / n as f64);
        let (mut ts, mut sum) = (Vec::with_capacity(64), 0.0);
        for i in 0..n {
            for j in 0..n {
                let p = f.world([ulo + (i as f64 + 0.5) * du, vlo + (j as f64 + 0.5) * dv, 0.0]);
                ts.clear();
                for t in self.tools() {
                    t.meets(p, f.z, &mut ts);
                }
                ts.sort_by(f64::total_cmp);
                for w in ts.windows(2) {
                    if w[1] - w[0] > 1e-12 && self.holds(add(p, mul(f.z, 0.5 * (w[0] + w[1])))) {
                        sum += w[1] - w[0];
                    }
                }
            }
        }
        sum * du * dv
    }

    /// Volume and how far off it may be.
    pub fn volume(&self) -> (f64, f64) {
        let (a, b) = (self.volume_n(170), self.volume_n(291));
        let s = self.size();
        (b, 6.0 * (a - b).abs() + 2e-6 * s * s * s)
    }

    /// The same on many more lines, for a body the first pass calls wrong.
    pub fn volume_fine(&self) -> (f64, f64) {
        let (a, b) = (self.volume_n(530), self.volume_n(907));
        let s = self.size();
        (b, 6.0 * (a - b).abs() + 1e-6 * s * s * s)
    }
}
