// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Datum steps between ellipsoids: geocentric Cartesian coordinates, the seven-parameter
//! similarity (Helmert) transformation in both rotation conventions with its exact inverse,
//! and the Swiss oblique cylindrical projection (rigorous formulas of the national survey).
//! Angles are degrees at the interface, radians inside; lengths metres.

use super::crs::Ellipsoid;
use std::f64::consts::FRAC_PI_4;

/// Geocentric X, Y, Z of a longitude, latitude (degrees) and ellipsoidal height.
pub fn to_ecef(ell: Ellipsoid, lon: f64, lat: f64, h: f64) -> [f64; 3] {
    let e2 = ell.f * (2.0 - ell.f);
    let (phi, lam) = (lat.to_radians(), lon.to_radians());
    let n = ell.a / (1.0 - e2 * phi.sin().powi(2)).sqrt();
    [(n + h) * phi.cos() * lam.cos(), (n + h) * phi.cos() * lam.sin(), (n * (1.0 - e2) + h) * phi.sin()]
}

/// Longitude, latitude (degrees) and ellipsoidal height of a geocentric position; iterated
/// until the latitude changes by less than 1e-14 rad (well under a micrometre).
pub fn from_ecef(ell: Ellipsoid, p: [f64; 3]) -> (f64, f64, f64) {
    let e2 = ell.f * (2.0 - ell.f);
    let [x, y, z] = p;
    let lam = y.atan2(x);
    let r = x.hypot(y);
    let mut phi = z.atan2(r * (1.0 - e2));
    let mut h = 0.0;
    for _ in 0..30 {
        let n = ell.a / (1.0 - e2 * phi.sin().powi(2)).sqrt();
        h = if phi.cos().abs() > 1e-9 { r / phi.cos() - n } else { z.abs() - n * (1.0 - e2) };
        let next = z.atan2(r * (1.0 - e2 * n / (n + h)));
        let done = (next - phi).abs() < 1e-14;
        phi = next;
        if done {
            break;
        }
    }
    (lam.to_degrees(), phi.to_degrees(), h)
}

/// A seven-parameter similarity transformation as the publishing service writes it:
/// translations in metres, rotations in arc-seconds, scale in parts per million.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Helmert {
    pub t: [f64; 3],
    pub r_arcsec: [f64; 3],
    pub s_ppm: f64,
    /// Coordinate frame rotation (EPSG 1032); `false` is the position vector convention
    /// (EPSG 1033). They differ by the sign of the rotations.
    pub coordinate_frame: bool,
}

impl Helmert {
    /// The full rotation-and-scale matrix (no small-angle shortcut).
    fn matrix(&self) -> [[f64; 3]; 3] {
        let sign = if self.coordinate_frame { 1.0 } else { -1.0 };
        let [rx, ry, rz] = self.r_arcsec.map(|r| sign * (r / 3600.0).to_radians());
        // R = Rz * Ry * Rx with the coordinate frame sense (rotating the axes)
        let (cx, sx, cy, sy, cz, sz) = (rx.cos(), rx.sin(), ry.cos(), ry.sin(), rz.cos(), rz.sin());
        let rxm = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
        let rym = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
        let rzm = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
        let m = mul(&rzm, &mul(&rym, &rxm));
        let k = 1.0 + self.s_ppm * 1e-6;
        m.map(|row| row.map(|v| v * k))
    }

    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let m = self.matrix();
        let mut out = self.t;
        for (i, o) in out.iter_mut().enumerate() {
            *o += m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2];
        }
        out
    }

    /// The position whose `apply` is `q`: the matrix inverted, not the parameters negated.
    pub fn invert(&self, q: [f64; 3]) -> [f64; 3] {
        let m = self.matrix();
        let d = [q[0] - self.t[0], q[1] - self.t[1], q[2] - self.t[2]];
        solve3(&m, d)
    }
}

fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn solve3(m: &[[f64; 3]; 3], d: [f64; 3]) -> [f64; 3] {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let dm = det(m);
    let mut out = [0.0; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let mut mc = *m;
        for (row, v) in mc.iter_mut().zip(d) {
            row[c] = v;
        }
        *o = det(&mc) / dm;
    }
    out
}

/// The Swiss oblique cylindrical (conformal) projection: ellipsoid to sphere (Gauss), rotation
/// to the pseudo-equator through the centre, Mercator on the sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwissObl {
    pub ell: Ellipsoid,
    /// Projection centre, degrees.
    pub lat0: f64,
    pub lon0: f64,
    pub fe: f64,
    pub fnn: f64,
}

struct SwissK {
    e: f64,
    r: f64,
    alpha: f64,
    b0: f64,
    k: f64,
}

impl SwissObl {
    fn consts(&self) -> SwissK {
        let e2 = self.ell.f * (2.0 - self.ell.f);
        let e = e2.sqrt();
        let phi0 = self.lat0.to_radians();
        let r = self.ell.a * (1.0 - e2).sqrt() / (1.0 - e2 * phi0.sin().powi(2));
        let alpha = (1.0 + e2 / (1.0 - e2) * phi0.cos().powi(4)).sqrt();
        let b0 = (phi0.sin() / alpha).asin();
        let k = (FRAC_PI_4 + b0 / 2.0).tan().ln() - alpha * (FRAC_PI_4 + phi0 / 2.0).tan().ln()
            + alpha * e / 2.0 * ((1.0 + e * phi0.sin()) / (1.0 - e * phi0.sin())).ln();
        SwissK { e, r, alpha, b0, k }
    }

    pub fn forward(&self, lon: f64, lat: f64) -> (f64, f64) {
        let c = self.consts();
        let (phi, lam) = (lat.to_radians(), lon.to_radians());
        let s = c.alpha * (FRAC_PI_4 + phi / 2.0).tan().ln() - c.alpha * c.e / 2.0 * ((1.0 + c.e * phi.sin()) / (1.0 - c.e * phi.sin())).ln() + c.k;
        let b = 2.0 * (s.exp().atan() - FRAC_PI_4);
        let l = c.alpha * (lam - self.lon0.to_radians());
        let lb = l.sin().atan2(c.b0.sin() * b.tan() + c.b0.cos() * l.cos());
        let bb = (c.b0.cos() * b.sin() - c.b0.sin() * b.cos() * l.cos()).asin();
        let y = c.r * lb;
        let x = c.r / 2.0 * ((1.0 + bb.sin()) / (1.0 - bb.sin())).ln();
        (self.fe + y, self.fnn + x)
    }

    pub fn inverse(&self, e_: f64, n_: f64) -> (f64, f64) {
        let c = self.consts();
        let (y, x) = (e_ - self.fe, n_ - self.fnn);
        let lb = y / c.r;
        let bb = 2.0 * ((x / c.r).exp().atan() - FRAC_PI_4);
        let b = (c.b0.cos() * bb.sin() + c.b0.sin() * bb.cos() * lb.cos()).asin();
        let l = lb.sin().atan2(c.b0.cos() * lb.cos() - c.b0.sin() * bb.tan());
        let lam = self.lon0.to_radians() + l / c.alpha;
        let mut phi = b;
        for _ in 0..30 {
            let s = ((FRAC_PI_4 + b / 2.0).tan().ln() - c.k) / c.alpha + c.e * ((FRAC_PI_4 + (c.e * phi.sin()).asin() / 2.0).tan()).ln();
            let next = 2.0 * s.exp().atan() - std::f64::consts::FRAC_PI_2;
            let done = (next - phi).abs() < 1e-14;
            phi = next;
            if done {
                break;
            }
        }
        (lam.to_degrees(), phi.to_degrees())
    }
}
