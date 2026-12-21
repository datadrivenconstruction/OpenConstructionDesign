// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Coordinate systems without a projection library: geographic longitude/latitude, Web Mercator,
//! Transverse Mercator (UTM zones, national grids on one zone), Lambert conformal conic, and the
//! national grids of [`super::national`] with their official datum and height models.
//! Transverse Mercator uses the Krueger series to the fourth order of the third flattening
//! (error below a micrometre inside a zone). Datums that differ from WGS 84 by more than a few
//! metres are offered only through [`super::national`]; a national grid whose positions need a
//! downloaded model is refused until it is given (`Crs::with_grids`), other such codes are
//! refused with the reason.
//! Geographic positions are (longitude, latitude) in degrees, as GeoJSON has them. Heights
//! pass unchanged.

use super::national::{self, Grids, National};
use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipsoid {
    pub a: f64,
    pub f: f64,
}

pub const WGS84: Ellipsoid = Ellipsoid { a: 6_378_137.0, f: 1.0 / 298.257_223_563 };
pub const GRS80: Ellipsoid = Ellipsoid { a: 6_378_137.0, f: 1.0 / 298.257_222_101 };

impl Ellipsoid {
    pub fn e(self) -> f64 {
        (self.f * (2.0 - self.f)).sqrt()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tm {
    pub ell: Ellipsoid,
    /// Latitude of the natural origin (northing `fnn` there).
    pub lat0: f64,
    pub lon0: f64,
    pub k0: f64,
    pub fe: f64,
    pub fnn: f64,
}

/// Lambert conformal conic: two standard parallels, or one (`lat1 == lat2`) with a scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lcc {
    pub ell: Ellipsoid,
    pub lat1: f64,
    pub lat2: f64,
    /// Latitude and longitude of the false origin (easting `fe`, northing `fnn` there).
    pub lat0: f64,
    pub lon0: f64,
    /// Scale on the standard parallels, 1 with two of them.
    pub k0: f64,
    pub fe: f64,
    pub fnn: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Geographic,
    WebMercator,
    Tm(Tm),
    Lcc(Lcc),
    National(&'static National),
}

/// A supported coordinate system.
#[derive(Clone, Debug)]
pub struct Crs {
    /// `EPSG:<code>`.
    pub code: String,
    pub name: String,
    kind: Kind,
    grids: Option<Arc<Grids>>,
}

impl PartialEq for Crs {
    fn eq(&self, o: &Crs) -> bool {
        self.code == o.code && self.name == o.name && self.kind == o.kind
    }
}

fn tm(ell: Ellipsoid, lon0: f64, k0: f64, fe: f64, fnn: f64) -> Kind {
    Kind::Tm(Tm { ell, lat0: 0.0, lon0, k0, fe, fnn })
}

fn utm(ell: Ellipsoid, zone: i64, south: bool) -> Kind {
    tm(ell, (zone as f64) * 6.0 - 183.0, 0.9996, 500_000.0, if south { 10_000_000.0 } else { 0.0 })
}

/// The system of an EPSG code, `None` for a code this build has no formula for.
fn by_epsg(code: i64) -> Option<(String, Kind)> {
    let utm_name = |datum: &str, zone: i64, south: bool| {
        format!("{datum} / UTM zone {zone}{}", if south { 'S' } else { 'N' })
    };
    let r = match code {
        4326 | 4979 => ("WGS 84".to_string(), Kind::Geographic),
        4258 => ("ETRS89".to_string(), Kind::Geographic),
        4269 => ("NAD83".to_string(), Kind::Geographic),
        3857 | 900_913 => ("WGS 84 / Pseudo-Mercator".to_string(), Kind::WebMercator),
        32_601..=32_660 => {
            let z = code - 32_600;
            (utm_name("WGS 84", z, false), utm(WGS84, z, false))
        }
        32_701..=32_760 => {
            let z = code - 32_700;
            (utm_name("WGS 84", z, true), utm(WGS84, z, true))
        }
        25_828..=25_838 => {
            let z = code - 25_800;
            (utm_name("ETRS89", z, false), utm(GRS80, z, false))
        }
        26_901..=26_923 => {
            let z = code - 26_900;
            (utm_name("NAD83", z, false), utm(GRS80, z, false))
        }
        28_349..=28_356 => {
            let z = code - 28_300;
            (utm_name("GDA94 / MGA", z, true), utm(GRS80, z, true))
        }
        7_849..=7_859 => {
            let z = code - 7_800;
            (utm_name("GDA2020 / MGA", z, true), utm(GRS80, z, true))
        }
        3067 => ("ETRS89 / TM35FIN".to_string(), tm(GRS80, 27.0, 0.9996, 500_000.0, 0.0)),
        3006 => ("SWEREF99 TM".to_string(), tm(GRS80, 15.0, 0.9996, 500_000.0, 0.0)),
        2180 => ("ETRS89 / Poland CS92".to_string(), tm(GRS80, 19.0, 0.9993, 500_000.0, -5_300_000.0)),
        3346 => ("LKS94 / Lithuania TM".to_string(), tm(GRS80, 24.0, 0.9998, 500_000.0, 0.0)),
        3059 => ("LKS92 / Latvia TM".to_string(), tm(GRS80, 24.0, 0.9996, 500_000.0, -6_000_000.0)),
        3794 => ("Slovenia 1996 / Slovene National Grid".to_string(), tm(GRS80, 15.0, 0.9999, 500_000.0, -5_000_000.0)),
        2193 => ("NZGD2000 / New Zealand Transverse Mercator 2000".to_string(), tm(GRS80, 173.0, 0.9996, 1_600_000.0, 10_000_000.0)),
        2154 => (
            "RGF93 v1 / Lambert-93".to_string(),
            Kind::Lcc(Lcc {
                ell: GRS80,
                lat1: 49.0,
                lat2: 44.0,
                lat0: 46.5,
                lon0: 3.0,
                k0: 1.0,
                fe: 700_000.0,
                fnn: 6_600_000.0,
            }),
        ),
        _ => return None,
    };
    Some(r)
}

/// Codes the checker knows by name: the reason a well-known code is not offered.
fn refused(code: i64) -> Option<&'static str> {
    match code {
        7_415 => Some("give RD New (EPSG:28992), whose datum shift grid can be downloaded; NAP heights come with it"),
        4647 | 5650 => Some("this zone writes its number into the easting; give ETRS89 UTM (EPSG:25832 or 25833) for the project"),
        _ => None,
    }
}

/// The numeric EPSG code in any of the usual spellings: `EPSG:25832`, `epsg:25832`, `25832`,
/// `urn:ogc:def:crs:EPSG::25832`, `http://www.opengis.net/def/crs/EPSG/0/25832`,
/// `EPSG:25832+5783` (the horizontal part counts), `OGC:CRS84`.
pub fn epsg_number(text: &str) -> Option<i64> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("OGC:CRS84") || t.to_ascii_lowercase().ends_with("/ogc/1.3/crs84") {
        return Some(4326);
    }
    let horizontal = t.split('+').next().unwrap_or(t);
    let last = horizontal
        .rsplit(|c| c == ':' || c == '/')
        .next()
        .unwrap_or(horizontal)
        .trim();
    if last.is_empty() || !last.chars().all(|c| c.is_ascii_digit()) || last.len() > 7 {
        return None;
    }
    // other authorities (`ESRI:102100`) are not EPSG codes
    let lower = horizontal.to_ascii_lowercase();
    let head_ok = lower == last
        || lower.contains("epsg");
    if !head_ok {
        return None;
    }
    last.parse().ok()
}

impl Crs {
    /// The system named by `text` (see [`epsg_number`]); the error says why it is not available.
    pub fn from_code(text: &str) -> Result<Crs, String> {
        let Some(n) = epsg_number(text) else {
            return Err(format!("`{}` is not an EPSG code (write EPSG:25832)", text.trim()));
        };
        if let Some(why) = refused(n) {
            return Err(format!("EPSG:{n}: {why}"));
        }
        if let Some(sys) = national::by_code(text) {
            if sys.needs_grid_for_positions() {
                let names: Vec<&str> = sys.sources().iter().map(|s| s.name).collect();
                return Err(format!(
                    "{}: {} needs the official datum shift grid {}; download it once (Site, coordinate system) or give ETRS89 for the project",
                    sys.code,
                    sys.name,
                    names.join(", ")
                ));
            }
            return Ok(Crs { code: sys.code.into(), name: sys.name.into(), kind: Kind::National(sys), grids: None });
        }
        match by_epsg(n) {
            Some((name, kind)) => Ok(Crs { code: format!("EPSG:{n}"), name, kind, grids: None }),
            None => Err(format!(
                "EPSG:{n} is not available without a projection library; use a UTM zone of the site (suggested from the position), or give the project the same system"
            )),
        }
    }

    /// As [`Crs::from_code`], with the grids already read in this run of the program.
    pub fn resolve(text: &str) -> Result<Crs, String> {
        match national::by_code(text).and_then(national::installed) {
            Some(g) => Crs::with_grids(text, g),
            None => Crs::from_code(text),
        }
    }

    /// The geodetic datum positions are exchanged in: two systems of one hub convert to the
    /// accuracy of their models, two hubs are taken as equal, which holds to metres only.
    pub fn hub(&self) -> &'static str {
        if let Some(s) = self.national() {
            return s.hub;
        }
        match epsg_number(&self.code).unwrap_or(0) {
            4258 | 25_828..=25_838 | 3067 | 3006 | 2180 | 3346 | 3059 | 3794 | 2154 => "ETRS89",
            4269 | 26_901..=26_923 => "NAD83",
            28_349..=28_356 => "GDA94",
            7_849..=7_859 => "GDA2020",
            2193 => "NZGD2000",
            _ => "WGS 84",
        }
    }

    /// A national system with its read grids (see [`national::load`]).
    pub fn with_grids(text: &str, grids: Arc<Grids>) -> Result<Crs, String> {
        let sys = national::by_code(text).ok_or_else(|| format!("`{}` is not a national grid with a model", text.trim()))?;
        Ok(Crs { code: sys.code.into(), name: sys.name.into(), kind: Kind::National(sys), grids: Some(grids) })
    }

    /// The national system behind this one, if any.
    pub fn national(&self) -> Option<&'static National> {
        match self.kind {
            Kind::National(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_geographic(&self) -> bool {
        matches!(self.kind, Kind::Geographic)
    }

    /// Longitude and latitude (degrees) of a position in this system.
    pub fn to_lonlat(&self, x: f64, y: f64) -> Result<(f64, f64), String> {
        match self.kind {
            Kind::Geographic => Ok((x, y)),
            Kind::WebMercator => {
                let r = WGS84.a;
                Ok(((x / r).to_degrees(), (2.0 * (y / r).exp().atan() - PI / 2.0).to_degrees()))
            }
            Kind::Tm(p) => tm_inverse(&p, x, y),
            Kind::Lcc(p) => lcc_inverse(&p, x, y),
            Kind::National(s) => national::inverse(s, self.grids.as_deref(), x, y, None).map(|(lo, la, _)| (lo, la)),
        }
    }

    /// Position in this system of a longitude and latitude (degrees).
    pub fn from_lonlat(&self, lon: f64, lat: f64) -> Result<(f64, f64), String> {
        if !(lon.is_finite() && lat.is_finite()) || lat.abs() > 90.0 || lon.abs() > 540.0 {
            return Err(format!("position {lon}, {lat} is not a longitude and latitude"));
        }
        match self.kind {
            Kind::Geographic => Ok((lon, lat)),
            Kind::WebMercator => {
                if lat.abs() > 85.06 {
                    return Err("Web Mercator stops at 85.06 degrees of latitude".into());
                }
                let r = WGS84.a;
                Ok((r * lon.to_radians(), r * (PI / 4.0 + lat.to_radians() / 2.0).tan().ln()))
            }
            Kind::Tm(p) => tm_forward(&p, lon, lat),
            Kind::Lcc(p) => Ok(lcc_forward(&p, lon, lat)),
            Kind::National(s) => national::forward(s, self.grids.as_deref(), lon, lat, None).map(|(x, y, _)| (x, y)),
        }
    }
}

/// A position of `from` in `to`, through longitude and latitude. Same code: unchanged.
pub fn convert(from: &Crs, to: &Crs, x: f64, y: f64) -> Result<(f64, f64), String> {
    if from.code == to.code {
        return Ok((x, y));
    }
    let (lon, lat) = from.to_lonlat(x, y)?;
    to.from_lonlat(lon, lat)
}

/// As [`convert`] with a height: the national height for a national system, the ellipsoidal
/// height for every other one.
pub fn convert3(from: &Crs, to: &Crs, x: f64, y: f64, h: Option<f64>) -> Result<(f64, f64, Option<f64>), String> {
    if from.code == to.code {
        return Ok((x, y, h));
    }
    let (lon, lat, h) = match from.kind {
        Kind::National(s) => national::inverse(s, from.grids.as_deref(), x, y, h)?,
        _ => from.to_lonlat(x, y).map(|(lo, la)| (lo, la, h))?,
    };
    match to.kind {
        Kind::National(s) => national::forward(s, to.grids.as_deref(), lon, lat, h),
        _ => to.from_lonlat(lon, lat).map(|(x, y)| (x, y, h)),
    }
}

/// Every code this build can convert, with its name: the coded list of zones is summarised.
pub fn supported() -> Vec<(String, String)> {
    let mut out = vec![];
    let mut codes: Vec<i64> = vec![4326, 4258, 4269, 3857, 3067, 3006, 2180, 3346, 3059, 3794, 2193, 2154];
    codes.extend(32_601..=32_660);
    codes.extend(32_701..=32_760);
    codes.extend(25_828..=25_838);
    codes.extend(26_901..=26_923);
    codes.extend(28_349..=28_356);
    codes.extend(7_849..=7_859);
    for c in codes {
        if let Some((n, _)) = by_epsg(c) {
            out.push((format!("EPSG:{c}"), n));
        }
    }
    // national grids whose positions need a downloaded model are listed by `national::systems`
    out.extend(national::systems().iter().filter(|s| !s.needs_grid_for_positions()).map(|s| (s.code.to_string(), s.name.to_string())));
    out
}

fn tm_series(n: f64) -> ([f64; 4], [f64; 4], [f64; 4], f64) {
    let (n2, n3, n4) = (n * n, n * n * n, n * n * n * n);
    let a = (1.0 + n2 / 4.0 + n4 / 64.0) / (1.0 + n);
    let alpha = [
        n / 2.0 - 2.0 * n2 / 3.0 + 5.0 * n3 / 16.0 + 41.0 * n4 / 180.0,
        13.0 * n2 / 48.0 - 3.0 * n3 / 5.0 + 557.0 * n4 / 1440.0,
        61.0 * n3 / 240.0 - 103.0 * n4 / 140.0,
        49_561.0 * n4 / 161_280.0,
    ];
    let beta = [
        n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0 - n4 / 360.0,
        n2 / 48.0 + n3 / 15.0 - 437.0 * n4 / 1440.0,
        17.0 * n3 / 480.0 - 37.0 * n4 / 840.0,
        4397.0 * n4 / 161_280.0,
    ];
    let delta = [
        2.0 * n - 2.0 * n2 / 3.0 - 2.0 * n3 + 116.0 * n4 / 45.0,
        7.0 * n2 / 3.0 - 8.0 * n3 / 5.0 - 227.0 * n4 / 45.0,
        56.0 * n3 / 15.0 - 136.0 * n4 / 35.0,
        4279.0 * n4 / 630.0,
    ];
    (alpha, beta, delta, a)
}

/// The series value of the origin latitude on the central meridian (0 at the equator).
fn xi_origin(p: &Tm, alpha: &[f64; 4]) -> f64 {
    if p.lat0 == 0.0 {
        return 0.0;
    }
    let s = p.lat0.to_radians().sin();
    let e = p.ell.e();
    let xi0 = (s.atanh() - e * (e * s).atanh()).sinh().atan();
    let mut xi = xi0;
    for (j, a) in alpha.iter().enumerate() {
        xi += a * (2.0 * (j as f64 + 1.0) * xi0).sin();
    }
    xi
}

pub fn tm_forward(p: &Tm, lon: f64, lat: f64) -> Result<(f64, f64), String> {
    let n = p.ell.f / (2.0 - p.ell.f);
    let (alpha, _, _, a_coef) = tm_series(n);
    let big_a = p.ell.a * a_coef;
    let e = p.ell.e();
    let mut dlon = lon - p.lon0;
    while dlon > 180.0 {
        dlon -= 360.0;
    }
    while dlon < -180.0 {
        dlon += 360.0;
    }
    if dlon.abs() > 80.0 {
        return Err("the position is too far from the central meridian of this system".into());
    }
    let (phi, dl) = (lat.to_radians(), dlon.to_radians());
    let s = phi.sin();
    let t = ((s).atanh() - e * (e * s).atanh()).sinh();
    let xi0 = t.atan2(dl.cos());
    let eta0 = (dl.sin() / (1.0 + t * t).sqrt()).atanh();
    let mut xi = xi0;
    let mut eta = eta0;
    for (j, a) in alpha.iter().enumerate() {
        let k = 2.0 * (j as f64 + 1.0);
        xi += a * (k * xi0).sin() * (k * eta0).cosh();
        eta += a * (k * xi0).cos() * (k * eta0).sinh();
    }
    Ok((p.fe + p.k0 * big_a * eta, p.fnn + p.k0 * big_a * (xi - xi_origin(p, &alpha))))
}

pub fn tm_inverse(p: &Tm, x: f64, y: f64) -> Result<(f64, f64), String> {
    let n = p.ell.f / (2.0 - p.ell.f);
    let (_, beta, delta, a_coef) = tm_series(n);
    let big_a = p.ell.a * a_coef;
    let (alpha, _, _, _) = tm_series(n);
    let xi = (y - p.fnn) / (p.k0 * big_a) + xi_origin(p, &alpha);
    let eta = (x - p.fe) / (p.k0 * big_a);
    let mut xi1 = xi;
    let mut eta1 = eta;
    for (j, b) in beta.iter().enumerate() {
        let k = 2.0 * (j as f64 + 1.0);
        xi1 -= b * (k * xi).sin() * (k * eta).cosh();
        eta1 -= b * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xi1.sin() / eta1.cosh()).asin();
    let mut phi = chi;
    for (j, d) in delta.iter().enumerate() {
        phi += d * (2.0 * (j as f64 + 1.0) * chi).sin();
    }
    let lon = p.lon0 + eta1.sinh().atan2(xi1.cos()).to_degrees();
    let lat = phi.to_degrees();
    if lat.is_finite() && lon.is_finite() {
        Ok((lon, lat))
    } else {
        Err("the position is outside this coordinate system".into())
    }
}

fn lcc_m(e: f64, phi: f64) -> f64 {
    phi.cos() / (1.0 - e * e * phi.sin().powi(2)).sqrt()
}

fn lcc_t(e: f64, phi: f64) -> f64 {
    let s = e * phi.sin();
    (PI / 4.0 - phi / 2.0).tan() / ((1.0 - s) / (1.0 + s)).powf(e / 2.0)
}

fn lcc_consts(p: &Lcc) -> (f64, f64, f64) {
    let e = p.ell.e();
    let (p1, p2, p0) = (p.lat1.to_radians(), p.lat2.to_radians(), p.lat0.to_radians());
    let (m1, m2) = (lcc_m(e, p1), lcc_m(e, p2));
    let (t1, t2, t0) = (lcc_t(e, p1), lcc_t(e, p2), lcc_t(e, p0));
    let n = if (p1 - p2).abs() < 1e-12 { p1.sin() } else { (m1.ln() - m2.ln()) / (t1.ln() - t2.ln()) };
    let f = p.k0 * m1 / (n * t1.powf(n));
    let rho0 = p.ell.a * f * t0.powf(n);
    (n, f, rho0)
}

pub fn lcc_forward(p: &Lcc, lon: f64, lat: f64) -> (f64, f64) {
    let e = p.ell.e();
    let (n, f, rho0) = lcc_consts(p);
    let rho = p.ell.a * f * lcc_t(e, lat.to_radians()).powf(n);
    let theta = n * (lon - p.lon0).to_radians();
    (p.fe + rho * theta.sin(), p.fnn + rho0 - rho * theta.cos())
}

pub fn lcc_inverse(p: &Lcc, x: f64, y: f64) -> Result<(f64, f64), String> {
    let e = p.ell.e();
    let (n, f, rho0) = lcc_consts(p);
    let (dx, dy) = (x - p.fe, rho0 - (y - p.fnn));
    let rho = n.signum() * (dx * dx + dy * dy).sqrt();
    let t = (rho / (p.ell.a * f)).powf(1.0 / n);
    let theta = (n.signum() * dx).atan2(n.signum() * dy);
    let mut phi = PI / 2.0 - 2.0 * t.atan();
    for _ in 0..12 {
        let s = e * phi.sin();
        phi = PI / 2.0 - 2.0 * (t * ((1.0 - s) / (1.0 + s)).powf(e / 2.0)).atan();
    }
    let lon = (theta / n).to_degrees() + p.lon0;
    let lat = phi.to_degrees();
    if lat.is_finite() && lon.is_finite() {
        Ok((lon, lat))
    } else {
        Err("the position is outside this coordinate system".into())
    }
}
