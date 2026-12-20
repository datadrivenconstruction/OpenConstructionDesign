// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sun position (NOAA approximation, about a degree) and shadows of the site context: the
//! bodies of the context buildings are the occluders, a ray from a point towards the sun either
//! meets one of them or not. Directions in map axes are (east, north, up); `to_project` turns
//! one into the project axes with the site's true north.

use super::{mesh::body, Kind, Layer, MeshData};

/// Where the sun stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// Degrees clockwise from north.
    pub azimuth_deg: f64,
    /// Degrees above the horizon; negative at night.
    pub elevation_deg: f64,
}

impl Sun {
    /// Unit vector towards the sun in (east, north, up).
    pub fn dir(&self) -> [f64; 3] {
        let (az, el) = (self.azimuth_deg.to_radians(), self.elevation_deg.to_radians());
        [el.cos() * az.sin(), el.cos() * az.cos(), el.sin()]
    }
}

/// Day of the year, 1 to 366; `None` for a date that does not exist.
pub fn day_of_year(year: i32, month: u32, day: u32) -> Option<u32> {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let len = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&month) || day < 1 || day > len[month as usize - 1] {
        return None;
    }
    Some(len[..month as usize - 1].iter().sum::<u32>() + day)
}

fn gamma(doy: u32, hour_utc: f64) -> f64 {
    2.0 * std::f64::consts::PI / 365.0 * (doy as f64 - 1.0 + (hour_utc - 12.0) / 24.0)
}

fn declination(g: f64) -> f64 {
    0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin()
        - 0.002697 * (3.0 * g).cos()
        + 0.00148 * (3.0 * g).sin()
}

fn equation_of_time_min(g: f64) -> f64 {
    229.18
        * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin())
}

fn sun_of(lat_deg: f64, decl: f64, hour_angle: f64) -> Sun {
    let lat = lat_deg.to_radians();
    let cz = (lat.sin() * decl.sin() + lat.cos() * decl.cos() * hour_angle.cos()).clamp(-1.0, 1.0);
    let az = hour_angle
        .sin()
        .atan2(hour_angle.cos() * lat.sin() - decl.tan() * lat.cos())
        + std::f64::consts::PI;
    Sun {
        azimuth_deg: az.to_degrees().rem_euclid(360.0),
        elevation_deg: 90.0 - cz.acos().to_degrees(),
    }
}

/// The sun at a place and a moment: latitude and longitude in degrees (east positive), day of
/// the year, hours after midnight UTC.
pub fn sun_position(lat_deg: f64, lon_deg: f64, doy: u32, hour_utc: f64) -> Sun {
    let g = gamma(doy, hour_utc);
    let tst_min = hour_utc * 60.0 + equation_of_time_min(g) + 4.0 * lon_deg;
    let ha = (tst_min / 4.0 - 180.0).to_radians();
    sun_of(lat_deg, declination(g), ha)
}

/// A map direction (east, north, up) in project axes: the project is turned by `north_deg`
/// counter-clockwise from true north (`SiteProps::north_deg`), so a vector of the map is
/// turned clockwise by it.
pub fn to_project(d: [f64; 3], north_deg: f64) -> [f64; 3] {
    let a = north_deg.to_radians();
    [a.cos() * d[0] - a.sin() * d[1], a.sin() * d[0] + a.cos() * d[1], d[2]]
}

struct Body {
    m: MeshData,
    lo: [f64; 3],
    hi: [f64; 3],
}

/// The bodies that cast shadows.
#[derive(Default)]
pub struct Occluders {
    bodies: Vec<Body>,
}

impl Occluders {
    /// Every building of the layers that has a body (own mesh or footprint and height).
    pub fn from_layers<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> Self {
        let mut bodies = vec![];
        for l in layers {
            for it in l.items.iter().filter(|i| i.kind == Kind::Building && (i.mesh.is_some() || i.height > 0.0)) {
                let Some(m) = body(it) else {
                    continue;
                };
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for p in &m.p {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                bodies.push(Body { m, lo, hi });
            }
        }
        Occluders { bodies }
    }

    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// True when the ray from `p` along the unit vector `d` meets a body.
    pub fn shadowed(&self, p: [f64; 3], d: [f64; 3]) -> bool {
        self.bodies.iter().any(|b| ray_box(p, d, b.lo, b.hi) && ray_mesh(p, d, &b.m))
    }

    /// Hours of direct sun at `p` on a day: the sun is stepped through the day in true solar
    /// time every `step_min` minutes and counted while above the horizon and not shadowed.
    pub fn sunlit_hours(
        &self,
        p: [f64; 3],
        lat_deg: f64,
        doy: u32,
        north_deg: f64,
        step_min: f64,
    ) -> f64 {
        let step = step_min.clamp(1.0, 60.0);
        let decl = declination(gamma(doy, 12.0));
        let mut lit = 0.0;
        let mut t = step / 2.0;
        while t < 1440.0 {
            let ha = (t / 4.0 - 180.0).to_radians();
            let s = sun_of(lat_deg, decl, ha);
            if s.elevation_deg > 0.0 && !self.shadowed(p, to_project(s.dir(), north_deg)) {
                lit += step;
            }
            t += step;
        }
        lit / 60.0
    }
}

fn ray_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let (mut t0, mut t1) = (1e-9_f64, f64::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-12 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return false;
            }
        } else {
            let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Moeller-Trumbore, both sides of a triangle count.
fn ray_mesh(o: [f64; 3], d: [f64; 3], m: &MeshData) -> bool {
    for t in &m.t {
        let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let h = cross(d, e2);
        let det = dot(e1, h);
        if det.abs() < 1e-12 {
            continue;
        }
        let f = 1.0 / det;
        let s = sub(o, a);
        let u = f * dot(s, h);
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = cross(s, e1);
        let v = f * dot(d, q);
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        if f * dot(e2, q) > 1e-6 {
            return true;
        }
    }
    false
}
