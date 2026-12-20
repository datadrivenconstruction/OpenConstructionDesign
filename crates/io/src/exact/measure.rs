// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Volume of a closed body from its faces (divergence theorem): planar faces through their
//! boundary, B-spline faces over their whole parameter domain, cylinders, cones, spheres and
//! tori over their trimmed domain. For an analytic face the flux of `p` is the parameter-domain
//! integral of `p . (S_u x S_v)`; Green's theorem turns it into loop integrals of its closed-form
//! antiderivative `G` in the angle `u`, plus the seam: a loop that winds `w` times about the axis
//! adds `-w` times the full-turn integral from a reference latitude (a pole inside the face, if
//! any) to the loop's start.

use ddc_geom::math::V3;
use ddc_geom::nurbs;

use super::{Ax3, Body, Curve, Face, Surface};

/// Gauss-Legendre nodes and weights on [-1, 1].
const GL: [(f64, f64); 6] = [
    (-0.932_469_514_203_152, 0.171_324_492_379_170),
    (-0.661_209_386_466_265, 0.360_761_573_048_139),
    (-0.238_619_186_083_197, 0.467_913_934_572_691),
    (0.238_619_186_083_197, 0.467_913_934_572_691),
    (0.661_209_386_466_265, 0.360_761_573_048_139),
    (0.932_469_514_203_152, 0.171_324_492_379_170),
];

fn spans(knots: &[f64]) -> Vec<(f64, f64)> {
    knots.windows(2).filter(|w| w[1] > w[0]).map(|w| (w[0], w[1])).collect()
}

/// Integral of p x dp along the curve over its whole domain.
fn curve_moment(c: &nurbs::Curve) -> V3 {
    let mut s = V3::default();
    for (a, b) in spans(c.knots()) {
        let h = (b - a) / 2.0;
        for &(x, w) in &GL {
            let d = c.derivs(a + h * (x + 1.0), 1);
            s = s + d[0].cross(d[1]) * (w * h);
        }
    }
    s
}

/// Integral of p x dp along an edge from its first to its second vertex.
fn edge_moment(b: &Body, e: usize) -> Option<V3> {
    let ed = &b.edges[e];
    let (p0, p1) = (b.verts[ed.v[0] as usize], b.verts[ed.v[1] as usize]);
    match &ed.curve {
        Curve::Line => Some(p0.cross(p1)),
        Curve::Circle { ax, r } => {
            let ang = |p: V3| {
                let d = p - ax.o;
                d.dot(ax.y()).atan2(d.dot(ax.x))
            };
            let tau = std::f64::consts::TAU;
            let (a0, a1) = (ang(p0), ang(p1));
            let ccw = (a1 - a0).rem_euclid(tau);
            let sweep = if ed.v[0] == ed.v[1] {
                if ed.sense {
                    tau
                } else {
                    -tau
                }
            } else if ed.sense {
                ccw
            } else {
                ccw - tau
            };
            Some(ax.o.cross(p1 - p0) + ax.z * (r * r * sweep))
        }
        Curve::Nurbs(c) => {
            let m = curve_moment(c);
            Some(if ed.sense { m } else { -m })
        }
        Curve::Ellipse { ax, a, b: bb } => {
            // in the parametric angle t: p x dp = o x dp + a b z dt
            let ang = |p: V3| {
                let d = p - ax.o;
                (d.dot(ax.y()) / bb).atan2(d.dot(ax.x) / a)
            };
            let tau = std::f64::consts::TAU;
            let ccw = (ang(p1) - ang(p0)).rem_euclid(tau);
            let sweep = if ed.v[0] == ed.v[1] {
                if ed.sense {
                    tau
                } else {
                    -tau
                }
            } else if ed.sense {
                ccw
            } else {
                ccw - tau
            };
            Some(ax.o.cross(p1 - p0) + ax.z * (a * bb * sweep))
        }
    }
}

/// Signed volume enclosed by the faces (positive for outward normals); None when a face is
/// neither planar nor a whole B-spline patch.
pub fn volume(b: &Body) -> Option<f64> {
    let mut v = 0.0;
    for f in &b.faces {
        let sign = if f.sense { 1.0 } else { -1.0 };
        match &f.surface {
            Surface::Plane(ax) => {
                let n = ax.z * sign;
                let mut m = V3::default();
                for l in &f.loops {
                    for &(e, fwd) in l {
                        let x = edge_moment(b, e as usize)?;
                        m = m + if fwd { x } else { -x };
                    }
                }
                v += ax.o.dot(n) * m.dot(n) / 2.0;
            }
            Surface::Nurbs(s) => {
                let mut acc = 0.0;
                for (u0, u1) in spans(s.knots_u()) {
                    for (w0, w1) in spans(s.knots_v()) {
                        let (hu, hv) = ((u1 - u0) / 2.0, (w1 - w0) / 2.0);
                        for &(x, wx) in &GL {
                            for &(y, wy) in &GL {
                                let d = s.derivs(u0 + hu * (x + 1.0), w0 + hv * (y + 1.0), 1);
                                acc += d[0][0].dot(d[1][0].cross(d[0][1])) * wx * wy * hu * hv;
                            }
                        }
                    }
                }
                v += sign * acc;
            }
            _ => v += analytic_flux(b, f)?,
        }
    }
    Some(v / 3.0)
}

/// Pieces per edge and per seam interval: Gauss-Legendre on each keeps the error far below 1e-9
/// for the smooth integrands here.
const PIECES: usize = 32;

/// Antiderivative in `u` (from 0) of `p . (S_u x S_v)` and the inverse map for one analytic face.
struct Analytic {
    ax: Ax3,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Cylinder(f64),
    Cone(f64, f64),
    Sphere(f64),
    Torus(f64, f64),
}

impl Analytic {
    fn of(s: &Surface) -> Option<Analytic> {
        let (ax, kind) = match *s {
            Surface::Cylinder { ax, r } => (ax, Kind::Cylinder(r)),
            Surface::Cone { ax, r, semi } => (ax, Kind::Cone(r, semi.tan())),
            Surface::Sphere { ax, r } => (ax, Kind::Sphere(r)),
            Surface::Torus { ax, major, minor } => (ax, Kind::Torus(major, minor)),
            _ => return None,
        };
        Some(Analytic { ax, kind })
    }

    /// G(u, v) = integral over [0, u] of p . (S_u x S_v) du.
    fn g(&self, u: f64, v: f64) -> f64 {
        let (ox, oy, oz) = (self.ax.o.dot(self.ax.x), self.ax.o.dot(self.ax.y()), self.ax.o.dot(self.ax.z));
        // integral over [0, u] of o.e(t) dt, e(t) = cos t x + sin t y
        let oe = ox * u.sin() - oy * (u.cos() - 1.0);
        match self.kind {
            Kind::Cylinder(r) => r * (oe + u * r),
            Kind::Cone(r, t) => {
                let rho = r + v * t;
                rho * (oe + u * (rho - t * v - t * oz))
            }
            Kind::Sphere(r) => {
                let (s, c) = v.sin_cos();
                r * r * c * (c * oe + u * (s * oz + r))
            }
            Kind::Torus(big, rho) => {
                let (s, c) = v.sin_cos();
                (big + rho * c) * rho * (c * oe + u * (s * oz + big * c + rho))
            }
        }
    }

    /// Full-turn integral G(2 pi, v).
    fn full(&self, v: f64) -> f64 {
        self.g(std::f64::consts::TAU, v)
    }

    /// (u in (-pi, pi], v, dv/dt) of a point with derivative.
    fn uv(&self, p: V3, d: V3) -> (f64, f64, f64) {
        let (l, dl) = (self.ax.local(p), self.ax.local(d + self.ax.o));
        let u = l.y.atan2(l.x);
        let h = l.x.hypot(l.y);
        let dh = if h > 0.0 { (l.x * dl.x + l.y * dl.y) / h } else { 0.0 };
        let (v, dv) = match self.kind {
            Kind::Cylinder(_) | Kind::Cone(..) => (l.z, dl.z),
            Kind::Sphere(_) => {
                let q = h * h + l.z * l.z;
                (l.z.atan2(h), if q > 0.0 { (h * dl.z - l.z * dh) / q } else { 0.0 })
            }
            Kind::Torus(big, _) => {
                let a = h - big;
                let q = a * a + l.z * l.z;
                (l.z.atan2(a), if q > 0.0 { (a * dl.z - l.z * dh) / q } else { 0.0 })
            }
        };
        (u, v, dv)
    }

    /// Latitude of the pole a face with net winding `w` (counted along its normal) contains.
    fn pole(&self, w: i64) -> Option<f64> {
        match (self.kind, w) {
            (_, 0) => Some(0.0),
            (Kind::Sphere(_), 1) => Some(std::f64::consts::FRAC_PI_2),
            (Kind::Sphere(_), -1) => Some(-std::f64::consts::FRAC_PI_2),
            (Kind::Cone(r, t), 1 | -1) if t != 0.0 => Some(-r / t),
            _ => None,
        }
    }

    /// Pole on the face boundary at `p`: +1 at the top of the latitude range, -1 at the bottom.
    fn pole_at(&self, p: V3) -> i64 {
        let l = self.ax.local(p);
        let h = l.x.hypot(l.y);
        match self.kind {
            Kind::Sphere(r) if h <= 1e-9 * r => {
                if l.z > 0.0 {
                    1
                } else {
                    -1
                }
            }
            Kind::Cone(r, t) if t != 0.0 && (r + l.z * t).abs() <= 1e-9 * r.abs().max(1e-300) => -1,
            _ => 0,
        }
    }

    /// Integral of `full` over [a, b].
    fn full_between(&self, a: f64, b: f64) -> f64 {
        let h = (b - a) / PIECES as f64;
        let mut s = 0.0;
        for k in 0..PIECES {
            let (x0, hh) = (a + h * k as f64, h / 2.0);
            for &(x, w) in &GL {
                s += self.full(x0 + hh * (x + 1.0)) * w * hh;
            }
        }
        s
    }
}

/// Point and derivative of an edge used in direction `fwd`, at `s` in [0, 1].
fn edge_at(b: &Body, e: usize, fwd: bool, s: f64) -> Option<(V3, V3)> {
    let ed = &b.edges[e];
    let (p0, p1) = (b.verts[ed.v[0] as usize], b.verts[ed.v[1] as usize]);
    let (t, k) = if fwd { (s, 1.0) } else { (1.0 - s, -1.0) };
    let tau = std::f64::consts::TAU;
    let conic = |ax: &Ax3, a: f64, bb: f64| -> (V3, V3) {
        let ang = |p: V3| {
            let d = p - ax.o;
            (d.dot(ax.y()) / bb).atan2(d.dot(ax.x) / a)
        };
        let (a0, a1) = (ang(p0), ang(p1));
        let ccw = (a1 - a0).rem_euclid(tau);
        let sweep = if ed.v[0] == ed.v[1] {
            if ed.sense { tau } else { -tau }
        } else if ed.sense {
            ccw
        } else {
            ccw - tau
        };
        let th = a0 + sweep * t;
        let (sn, cs) = th.sin_cos();
        (
            ax.o + ax.x * (a * cs) + ax.y() * (bb * sn),
            (ax.x * (-a * sn) + ax.y() * (bb * cs)) * (sweep * k),
        )
    };
    Some(match &ed.curve {
        Curve::Line => (p0 + (p1 - p0) * t, (p1 - p0) * k),
        Curve::Circle { ax, r } => conic(ax, *r, *r),
        Curve::Ellipse { ax, a, b: bb } => conic(ax, *a, *bb),
        Curve::Nurbs(c) => {
            let (d0, d1) = c.domain();
            let (q, dq) = if ed.sense { (d0 + (d1 - d0) * t, d1 - d0) } else { (d1 - (d1 - d0) * t, d0 - d1) };
            let d = c.derivs(q, 1);
            (d[0], d[1] * (dq * k))
        }
    })
}

/// Outward flux of `p` through an analytic face (three times its volume share).
fn analytic_flux(b: &Body, f: &Face) -> Option<f64> {
    let a = Analytic::of(&f.surface)?;
    let tau = std::f64::consts::TAU;
    let sign = if f.sense { 1 } else { -1 };
    if f.loops.is_empty() {
        // whole closed surface (sphere, torus): the full turn over the whole latitude range
        let (lo, hi) = match a.kind {
            Kind::Sphere(_) => (-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2),
            Kind::Torus(..) => (0.0, tau),
            _ => return None,
        };
        return Some(sign as f64 * a.full_between(lo, hi));
    }
    let mut total = 0.0;
    let mut starts: Vec<(i64, f64)> = vec![];
    for l in &f.loops {
        let (mut sum, mut prev, mut start, mut turn) = (0.0, None::<f64>, None::<(f64, f64)>, 0.0);
        let wrap = |x: f64| (x + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
        // an edge of constant u used both ways is the seam u = 0 / 2 pi: the pair adds the full
        // turn along it, taken upward (the u = 2 pi side of a counter-clockwise loop)
        let seam = |e: u32| -> bool {
            if !(l.contains(&(e, true)) && l.contains(&(e, false))) {
                return false;
            }
            let u_at = |s: f64| edge_at(b, e as usize, true, s).map(|(p, d)| a.uv(p, d).0);
            match (u_at(0.25), u_at(0.75)) {
                (Some(x), Some(y)) => wrap(x - y).abs() < 1e-7,
                _ => false,
            }
        };
        let mut has_seam = false;
        // the boundary passes a pole: the step across it runs along the pole line, which a
        // counter-clockwise loop takes toward smaller u at the top and larger u at the bottom
        let (mut at_pole, mut first_pole) = (0, 0);
        for &(e, fwd) in l {
            if b.edges[e as usize].degenerate() {
                continue;
            }
            if let Some((p, _)) = edge_at(b, e as usize, fwd, 0.0) {
                at_pole = a.pole_at(p) * sign;
                if prev.is_none() {
                    first_pole = at_pole;
                }
            }
            if seam(e) {
                has_seam = true;
                if fwd {
                    let (mut along, mut rise) = (0.0, 0.0);
                    for k in 0..PIECES {
                        let hh = 0.5 / PIECES as f64;
                        let s0 = k as f64 / PIECES as f64;
                        for &(x, w) in &GL {
                            let (p, d) = edge_at(b, e as usize, true, s0 + hh * (x + 1.0))?;
                            let (_, v, dv) = a.uv(p, d);
                            along += a.full(v) * dv * w * hh;
                            rise += dv * w * hh;
                        }
                    }
                    total += sign as f64 * rise.signum() * along;
                }
                continue;
            }
            for k in 0..PIECES {
                let hh = 0.5 / PIECES as f64;
                let s0 = k as f64 / PIECES as f64;
                for &(x, w) in &GL {
                    let s = s0 + hh * (x + 1.0);
                    let (p, d) = edge_at(b, e as usize, fwd, s)?;
                    let (u, v, dv) = a.uv(p, d);
                    let uu = match prev {
                        None => {
                            start = Some((u, v));
                            u
                        }
                        Some(q) => {
                            let mut step = wrap(u - q);
                            if at_pole > 0 && step > 0.0 {
                                step -= tau;
                            } else if at_pole < 0 && step < 0.0 {
                                step += tau;
                            }
                            at_pole = 0;
                            turn += step;
                            q + step
                        }
                    };
                    prev = Some(uu);
                    sum += a.g(uu, v) * dv * w * hh;
                }
            }
        }
        total += sum;
        if has_seam {
            // the seam pair already closes the cut: no winding correction
            continue;
        }
        if let (Some((u0, v0)), Some(q)) = (start, prev) {
            // the step from the last sample back to the first closes the loop
            let mut close = wrap(u0 - q);
            if first_pole > 0 && close > 0.0 {
                close -= tau;
            } else if first_pole < 0 && close < 0.0 {
                close += tau;
            }
            let w = ((turn + close) / tau).round() as i64;
            starts.push((w, v0));
        }
    }
    let net: i64 = starts.iter().map(|s| s.0).sum::<i64>() * sign;
    let vr = a.pole(net)?;
    for (w, v0) in starts {
        total -= w as f64 * a.full_between(vr, v0);
    }
    Some(total)
}
