// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Datum steps between ellipsoids: geocentric Cartesian coordinates, the seven-parameter
//! similarity (Helmert) transformation in both rotation conventions with its exact inverse,
//! the Swiss oblique cylindrical projection (rigorous formulas of the national survey), and
//! Transverse Mercator by the truncated series that some surveys publish as the definition, and
//! the oblique stereographic projection.
//! Angles are degrees at the interface, radians inside; lengths metres.

use super::crs::{Ellipsoid, Tm};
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

/// Transverse Mercator by the truncated power series of Ordnance Survey, "Transformations and
/// OSGM15 user guide", annexes B and C. Far from the central meridian the two directions differ
/// from the exact projection (and from each other) by millimetres; a system whose published
/// coordinates were computed this way is matched only by the same series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TmSeries(pub Tm);

/// Degrees from the central meridian beyond which the series is not used.
const SERIES_MAX_DLON: f64 = 30.0;

impl TmSeries {
    fn e2(&self) -> f64 {
        self.0.ell.f * (2.0 - self.0.ell.f)
    }

    /// Meridian arc from the origin latitude, scaled (formula B6).
    fn arc(&self, phi: f64) -> f64 {
        let Tm { ell, lat0, k0, .. } = self.0;
        let phi0 = lat0.to_radians();
        let (n, b) = (ell.f / (2.0 - ell.f), ell.a * (1.0 - ell.f));
        let (n2, n3, d, s) = (n * n, n * n * n, phi - phi0, phi + phi0);
        b * k0
            * ((1.0 + n + 1.25 * n2 + 1.25 * n3) * d - (3.0 * n + 3.0 * n2 + 21.0 / 8.0 * n3) * d.sin() * s.cos()
                + 15.0 / 8.0 * (n2 + n3) * (2.0 * d).sin() * (2.0 * s).cos()
                - 35.0 / 24.0 * n3 * (3.0 * d).sin() * (3.0 * s).cos())
    }

    /// Scaled radii of curvature (transverse, meridional) and eta squared (B3 to B5).
    fn radii(&self, phi: f64) -> (f64, f64, f64) {
        let (e2, a) = (self.e2(), self.0.ell.a * self.0.k0);
        let q = 1.0 - e2 * phi.sin().powi(2);
        let (v, r) = (a / q.sqrt(), a * (1.0 - e2) / q.powf(1.5));
        (v, r, v / r - 1.0)
    }

    pub fn forward(&self, lon: f64, lat: f64) -> Result<(f64, f64), String> {
        let dlon = (lon - self.0.lon0 + 180.0).rem_euclid(360.0) - 180.0;
        if !(dlon.abs() <= SERIES_MAX_DLON && lat.abs() < 90.0) {
            return Err("the position is outside the area of this projection".into());
        }
        let (phi, d) = (lat.to_radians(), dlon.to_radians());
        let (v, r, h2) = self.radii(phi);
        let (s, c, t2) = (phi.sin(), phi.cos(), phi.tan().powi(2));
        let n = self.arc(phi) + self.0.fnn
            + v / 2.0 * s * c * d.powi(2)
            + v / 24.0 * s * c.powi(3) * (5.0 - t2 + 9.0 * h2) * d.powi(4)
            + v / 720.0 * s * c.powi(5) * (61.0 - 58.0 * t2 + t2 * t2) * d.powi(6);
        let e = self.0.fe
            + v * c * d
            + v / 6.0 * c.powi(3) * (v / r - t2) * d.powi(3)
            + v / 120.0 * c.powi(5) * (5.0 - 18.0 * t2 + t2 * t2 + 14.0 * h2 - 58.0 * t2 * h2) * d.powi(5);
        Ok((e, n))
    }

    pub fn inverse(&self, e: f64, n: f64) -> Result<(f64, f64), String> {
        let (x, y, a) = (e - self.0.fe, n - self.0.fnn, self.0.ell.a * self.0.k0);
        let mut phi = y / a + self.0.lat0.to_radians();
        let mut settled = false;
        for _ in 0..50 {
            let rest = y - self.arc(phi);
            // 0.01 mm, as the publication has it
            if rest.abs() < 1e-5 {
                settled = true;
                break;
            }
            phi += rest / a;
        }
        if !settled || phi.abs() >= std::f64::consts::FRAC_PI_2 {
            return Err("the position is outside this coordinate system".into());
        }
        let (v, r, h2) = self.radii(phi);
        let (t, sec) = (phi.tan(), 1.0 / phi.cos());
        let (t2, t4) = (t * t, t.powi(4));
        let lat = phi - t / (2.0 * r * v) * x.powi(2)
            + t / (24.0 * r * v.powi(3)) * (5.0 + 3.0 * t2 + h2 - 9.0 * t2 * h2) * x.powi(4)
            - t / (720.0 * r * v.powi(5)) * (61.0 + 90.0 * t2 + 45.0 * t4) * x.powi(6);
        let dlon = sec / v * x - sec / (6.0 * v.powi(3)) * (v / r + 2.0 * t2) * x.powi(3)
            + sec / (120.0 * v.powi(5)) * (5.0 + 28.0 * t2 + 24.0 * t4) * x.powi(5)
            - sec / (5040.0 * v.powi(7)) * (61.0 + 662.0 * t2 + 1320.0 * t4 + 720.0 * t2 * t4) * x.powi(7);
        if dlon.is_nan() || dlon.to_degrees().abs() > SERIES_MAX_DLON {
            return Err("the position is outside this coordinate system".into());
        }
        Ok((self.0.lon0 + dlon.to_degrees(), lat.to_degrees()))
    }
}

/// Oblique and equatorial stereographic projection through one conformal sphere at the origin:
/// IOGP Publication 373-7-2 (Geomatics Guidance Note 7, part 2, September 2019), section
/// 3.3.1.1, EPSG method 9809. The way back from the plane to the sphere is the inverse
/// stereographic projection of the sphere, which has no special case in the south.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObliqueStereo {
    pub ell: Ellipsoid,
    /// Natural origin, degrees; not a pole.
    pub lat0: f64,
    pub lon0: f64,
    pub k0: f64,
    pub fe: f64,
    pub fnn: f64,
}

struct StereoK {
    e: f64,
    /// Radius of the conformal sphere, exponent and constant of the conformal latitude.
    r: f64,
    n: f64,
    c: f64,
    /// Conformal latitude of the origin.
    chi0: f64,
}

/// `[S1 (S2)^e]^n` of a latitude (radians).
fn stereo_w(phi: f64, e: f64, n: f64) -> f64 {
    let s = phi.sin();
    ((1.0 + s) / (1.0 - s) * ((1.0 - e * s) / (1.0 + e * s)).powf(e)).powf(n)
}

impl ObliqueStereo {
    fn consts(&self) -> StereoK {
        let e2 = self.ell.f * (2.0 - self.ell.f);
        let (e, phi0) = (e2.sqrt(), self.lat0.to_radians());
        let s = phi0.sin();
        let q = 1.0 - e2 * s * s;
        let r = self.ell.a * (1.0 - e2).sqrt() / q;
        let n = (1.0 + e2 * phi0.cos().powi(4) / (1.0 - e2)).sqrt();
        let w1 = stereo_w(phi0, e, n);
        let x = (w1 - 1.0) / (w1 + 1.0);
        let c = (n + s) * (1.0 - x) / ((n - s) * (1.0 + x));
        let w2 = c * w1;
        StereoK { e, r, n, c, chi0: ((w2 - 1.0) / (w2 + 1.0)).asin() }
    }

    pub fn forward(&self, lon: f64, lat: f64) -> Result<(f64, f64), String> {
        if !(lon.is_finite() && lat.abs() < 90.0) {
            return Err("the position is outside this coordinate system".into());
        }
        let k = self.consts();
        let w = k.c * stereo_w(lat.to_radians(), k.e, k.n);
        let chi = ((w - 1.0) / (w + 1.0)).asin();
        let dlon = (lon - self.lon0 + 180.0).rem_euclid(360.0) - 180.0;
        let d = k.n * dlon.to_radians();
        let b = 1.0 + chi.sin() * k.chi0.sin() + chi.cos() * k.chi0.cos() * d.cos();
        // the point opposite the origin has no image, its surroundings no useful one
        if b < 1e-3 {
            return Err("the position is too far from the origin of this system".into());
        }
        let m = 2.0 * k.r * self.k0 / b;
        let north = chi.sin() * k.chi0.cos() - chi.cos() * k.chi0.sin() * d.cos();
        Ok((self.fe + m * chi.cos() * d.sin(), self.fnn + m * north))
    }

    pub fn inverse(&self, e_: f64, n_: f64) -> Result<(f64, f64), String> {
        let k = self.consts();
        let (x, y) = (e_ - self.fe, n_ - self.fnn);
        let rho = x.hypot(y);
        if !rho.is_finite() {
            return Err("the position is not a number".into());
        }
        if rho == 0.0 {
            return Ok((self.lon0, self.lat0));
        }
        let c = 2.0 * (rho / (2.0 * k.r * self.k0)).atan();
        let sin_chi = c.cos() * k.chi0.sin() + y / rho * c.sin() * k.chi0.cos();
        let d = (x * c.sin()).atan2(rho * k.chi0.cos() * c.cos() - y * k.chi0.sin() * c.sin());
        if sin_chi.abs() >= 1.0 {
            return Err("the position is outside this coordinate system".into());
        }
        let e2 = k.e * k.e;
        let psi = 0.5 * ((1.0 + sin_chi) / (k.c * (1.0 - sin_chi))).ln() / k.n;
        let mut phi = 2.0 * psi.exp().atan() - std::f64::consts::FRAC_PI_2;
        for _ in 0..30 {
            let s = phi.sin();
            let at = (phi / 2.0 + FRAC_PI_4).tan().ln() + k.e / 2.0 * ((1.0 - k.e * s) / (1.0 + k.e * s)).ln();
            let step = (at - psi) * phi.cos() * (1.0 - e2 * s * s) / (1.0 - e2);
            phi -= step;
            if step.abs() < 1e-14 {
                break;
            }
        }
        if !phi.is_finite() || phi.abs() >= std::f64::consts::FRAC_PI_2 {
            return Err("the position is outside this coordinate system".into());
        }
        Ok((self.lon0 + (d / k.n).to_degrees(), phi.to_degrees()))
    }
}
