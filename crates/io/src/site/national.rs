// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! National grids with their official datum and height models, through one pipeline:
//! ETRS89 longitude, latitude and ellipsoidal height -> optional datum step (Helmert between
//! ellipsoids) -> projection (Transverse Mercator, Swiss oblique
//! cylindrical or oblique stereographic) -> optional
//! shift grid in the projected plane (easting, northing and height shifts) -> height from a
//! geoid grid. The way back undoes the plane shift by iteration, then the projection by its own
//! inverse, then the datum step by iteration. A system is a table entry: its numbers name the publication they come
//! from; its grids are downloaded on request from the publisher, checked against the SHA-256
//! written here and kept in the cache.

use super::crs::{tm_forward, tm_inverse, Ellipsoid, Tm, GRS80};
use super::geodesy::{from_ecef, to_ecef, Helmert, ObliqueStereo, SwissObl, TmSeries};
use super::vgrid::{parse_agr, parse_geotiff, parse_gtx, parse_node_list, GridSet};
use super::web::{Cache, Net, Run};
use sha2::{Digest, Sha256};
use std::io::Read;

/// A file the publisher offers for download, and the member of it that is used.
#[derive(Debug, PartialEq)]
pub struct Source {
    pub name: &'static str,
    pub url: &'static str,
    /// Lower-case hex SHA-256 of the downloaded file.
    pub sha256: &'static str,
    /// The file inside the zip archive; empty when the download is the file itself.
    pub member: &'static str,
    pub bytes: u64,
    pub publisher: &'static str,
    pub license: &'static str,
    pub attribution: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plane {
    Tm(Tm),
    /// Transverse Mercator by the series the survey publishes as the definition.
    TmSeries(TmSeries),
    Swiss(SwissObl),
    Stereo(ObliqueStereo),
}

impl Plane {
    fn project(&self, lon: f64, lat: f64) -> Result<(f64, f64), String> {
        match self {
            Plane::Tm(p) => tm_forward(p, lon, lat),
            Plane::TmSeries(p) => p.forward(lon, lat),
            Plane::Swiss(p) => Ok(p.forward(lon, lat)),
            Plane::Stereo(p) => p.forward(lon, lat),
        }
    }
    fn unproject(&self, x: f64, y: f64) -> Result<(f64, f64), String> {
        match self {
            Plane::Tm(p) => tm_inverse(p, x, y),
            Plane::TmSeries(p) => p.inverse(x, y),
            Plane::Swiss(p) => Ok(p.inverse(x, y)),
            Plane::Stereo(p) => p.inverse(x, y),
        }
    }
}

/// A shift grid in the projected plane of ETRS89: nodes `step` metres apart from (0, 0) at
/// `x0, y0`, values (easting shift, northing shift, geoid height), a flag column after them.
#[derive(Debug, PartialEq)]
pub struct PlaneShift {
    pub src: &'static Source,
    pub x0: f64,
    pub y0: f64,
    pub step: f64,
    pub cols: usize,
    pub rows: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GeoidFormat {
    /// ESRI ASCII grid in ETRS89 longitude and latitude.
    Agr,
    /// Binary GTX in ETRS89 longitude and latitude.
    Gtx,
    /// GeoTIFF in ETRS89 longitude and latitude, the first band.
    GeoTiff,
}

/// Geoid heights above the ETRS89 ellipsoid: orthometric height = ellipsoidal height - value.
#[derive(Debug, PartialEq)]
pub struct Geoid {
    pub src: &'static Source,
    pub format: GeoidFormat,
}

#[derive(Debug, PartialEq)]
pub struct National {
    /// `EPSG:<code>` of the horizontal system.
    pub code: &'static str,
    pub name: &'static str,
    /// The height system the heights are given in.
    pub heights: &'static str,
    /// The code of that height system.
    pub vertical: &'static str,
    /// ISO 3166 country code, for searching.
    pub country: &'static str,
    /// Ellipsoid of the national datum and the step to it from ETRS89 geocentric coordinates.
    pub datum: Option<(Ellipsoid, Helmert)>,
    pub plane: Plane,
    pub shift: Option<PlaneShift>,
    pub geoid: Option<Geoid>,
    /// Agreement with the publisher's own reference results, metres (horizontal, height).
    pub fit_m: (f64, f64),
    /// Accuracy the publisher states for the model itself, metres (horizontal, height); `None`
    /// where the national datum is defined by the transformation.
    pub model_m: (Option<f64>, Option<f64>),
    /// Where the numbers of this entry are published.
    pub params_url: &'static str,
}

impl National {
    pub fn sources(&self) -> Vec<&'static Source> {
        let mut v = vec![];
        if let Some(s) = &self.shift {
            v.push(s.src);
        }
        if let Some(g) = &self.geoid {
            if !v.contains(&g.src) {
                v.push(g.src);
            }
        }
        v
    }

    /// Whether positions (not only heights) need a downloaded grid.
    pub fn needs_grid_for_positions(&self) -> bool {
        self.shift.is_some()
    }
}

// Ordnance Survey, "A guide to coordinate systems in Great Britain", annexe A (National Grid
// F0, true origin, E0, N0):
// https://www.ordnancesurvey.co.uk/documents/resources/guide-coordinate-systems-great-britain.pdf
// The OSTN15 model works in ETRS89 eastings and northings of the same projection on GRS80
// ("Transformations and OSGM15 user guide", developers pack).
static OSTN15: Source = Source {
    name: "OSTN15/OSGM15",
    url: "https://www.ordnancesurvey.co.uk/documents/resources/OSTN15-OSGM15-DevelopersPack.zip",
    sha256: "67069a6d6efe74f637249366f400f3192c03853c78d5a9c3eac2c78ede88364d",
    member: "OSTN15_OSGM15_DataFile.txt",
    bytes: 15_499_083,
    publisher: "Ordnance Survey",
    license: "BSD (Open Source Initiative)",
    attribution: "© Copyright and database rights Ordnance Survey Limited 2016, © Crown copyright and database rights Land & Property Services 2016 and/or © Ordnance Survey Ireland, 2016. All rights reserved.",
};

// swisstopo geoid model CHGeo2004, ETRS89 / LHN95 variant: https://www.swisstopo.admin.ch/en/geoid-en
static CHGEO2004: Source = Source {
    name: "CHGeo2004",
    url: "https://cms.geo.admin.ch/ogd/geodesy/Geoid_OGD.zip",
    sha256: "2b1b376da8d80ae0a78688eb45ccbf811f2c8a6ed9debd8393a8f60476d3bcc8",
    member: "chgeo2004_ETRS.agr",
    bytes: 1_217_440,
    publisher: "swisstopo",
    license: "CC0 1.0 (swisstopo open data); source: Federal Office of Topography swisstopo",
    attribution: "© swisstopo",
};

// swisstopo, "Formulas and constants for the calculation of the Swiss conformal cylindrical
// projection and for the transformation between coordinate systems", 2016, sections 3.1, 1.4.
const BESSEL_CH: Ellipsoid = Ellipsoid { a: 6_377_397.155, f: 1.0 / 299.152_812_85 };

pub static SYSTEMS: [National; 2] = [
    National {
        code: "EPSG:27700",
        name: "OSGB36 / British National Grid",
        heights: "ODN height",
        vertical: "EPSG:5701",
        country: "GB",
        datum: None,
        plane: Plane::TmSeries(TmSeries(Tm { ell: GRS80, lat0: 49.0, lon0: -2.0, k0: 0.999_601_271_7, fe: 400_000.0, fnn: -100_000.0 })),
        shift: Some(PlaneShift { src: &OSTN15, x0: 0.0, y0: 0.0, step: 1000.0, cols: 701, rows: 1251 }),
        geoid: None,
        fit_m: (0.001, 0.001),
        // OSTN15: 0.1 m RMS at the triangulation stations; OSGM15: standard error 0.01 m
        model_m: (Some(0.1), Some(0.01)),
        params_url: "https://www.ordnancesurvey.co.uk/documents/resources/guide-coordinate-systems-great-britain.pdf",
    },
    National {
        code: "EPSG:2056",
        name: "CH1903+ / LV95",
        heights: "LHN95 height",
        vertical: "EPSG:5729",
        country: "CH",
        datum: Some((
            BESSEL_CH,
            Helmert { t: [-674.374, -15.056, -405.346], r_arcsec: [0.0; 3], s_ppm: 0.0, coordinate_frame: true },
        )),
        plane: Plane::Swiss(SwissObl {
            ell: BESSEL_CH,
            // 46° 57' 08.66", 7° 26' 22.50" (the "old values" the publication prescribes)
            lat0: 46.0 + 57.0 / 60.0 + 8.66 / 3600.0,
            lon0: 7.0 + 26.0 / 60.0 + 22.50 / 3600.0,
            fe: 2_600_000.0,
            fnn: 1_200_000.0,
        }),
        shift: None,
        geoid: Some(Geoid { src: &CHGEO2004, format: GeoidFormat::Agr }),
        fit_m: (0.001, 0.002),
        // the geoid model: "1 to 3 centimetres"
        model_m: (None, Some(0.03)),
        params_url: "https://www.swisstopo.admin.ch/dam/en/sd-web/c46Fz-MHIc3u/refsys-EN.pdf",
    },
];

pub fn by_code(code: &str) -> Option<&'static National> {
    let n = super::crs::epsg_number(code)?;
    SYSTEMS.iter().find(|s| s.code == format!("EPSG:{n}"))
}

type Store = std::sync::RwLock<std::collections::BTreeMap<&'static str, std::sync::Arc<Grids>>>;
static STORE: Store = Store::new(std::collections::BTreeMap::new());

/// Keeps the read grids of a system for this run of the program (`Crs::resolve` uses them).
pub fn install(sys: &National, g: std::sync::Arc<Grids>) {
    STORE.write().unwrap_or_else(|e| e.into_inner()).insert(sys.code, g);
}

pub fn installed(sys: &National) -> Option<std::sync::Arc<Grids>> {
    STORE.read().unwrap_or_else(|e| e.into_inner()).get(sys.code).cloned()
}

/// The grids of one system, read.
#[derive(Debug, Default)]
pub struct Grids {
    pub shift: Option<GridSet>,
    pub geoid: Option<GridSet>,
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The used member of a downloaded file.
pub fn unpack(src: &Source, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if src.member.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("{}: {e}", src.name))?;
    let mut f = z.by_name(src.member).map_err(|_| format!("{}: the archive holds no {}", src.name, src.member))?;
    if f.size() > 200_000_000 {
        return Err(format!("{}: the grid file is too large", src.name));
    }
    let mut out = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut out).map_err(|e| format!("{}: {e}", src.name))?;
    Ok(out)
}

/// The download of `src`: from the cache when its checksum holds, else fetched, checked and
/// kept. A file with another checksum is refused and never kept.
pub fn fetch_source(net: Net, src: &Source, run: &Run) -> Result<Vec<u8>, String> {
    let key = format!("grid:{}:{}", src.name, src.sha256);
    if let Some(b) = net.cache.and_then(|c: &Cache| c.read(&key)).filter(|b| hex(b) == src.sha256) {
        return Ok(b);
    }
    if net.offline {
        return Err(format!("{} is not downloaded yet and the network is off", src.name));
    }
    let b = net.fetch.get_large(src.url, src.bytes, run)?;
    let got = hex(&b);
    if got != src.sha256 {
        return Err(format!("{}: checksum {got} differs from the published file {}", src.name, src.sha256));
    }
    if let Some(c) = net.cache {
        c.write(&key, &b)?;
    }
    Ok(b)
}

/// Whether every grid of `sys` is already in the cache (nothing to download).
pub fn is_cached(cache: &Cache, sys: &National) -> bool {
    sys.sources().iter().all(|s| cache.read(&format!("grid:{}:{}", s.name, s.sha256)).is_some_and(|b| hex(&b) == s.sha256))
}

/// Reads the used member of each source into the grids of `sys`.
pub fn read_grids(sys: &National, member: &dyn Fn(&'static Source) -> Result<Vec<u8>, String>) -> Result<Grids, String> {
    let mut g = Grids::default();
    if let Some(p) = &sys.shift {
        let b = member(p.src)?;
        let t = String::from_utf8_lossy(&b);
        g.shift = Some(parse_node_list(&t, p.x0, p.y0, p.step, p.cols, p.rows, 3)?);
    }
    if let Some(q) = &sys.geoid {
        let b = member(q.src)?;
        g.geoid = Some(match q.format {
            GeoidFormat::Agr => parse_agr(&String::from_utf8_lossy(&b))?,
            GeoidFormat::Gtx => parse_gtx(&b)?,
            GeoidFormat::GeoTiff => parse_geotiff(&b)?,
        });
    }
    Ok(g)
}

/// Downloads (or takes from the cache), checks and reads every grid of `sys`, saying what it
/// does and stopping when cancelled.
pub fn load(net: Net, sys: &National, run: &Run) -> Result<Grids, String> {
    let srcs = sys.sources();
    // kilobytes, over all files
    let total = (srcs.iter().map(|s| s.bytes).sum::<u64>() / 1000) as usize;
    let mut before = 0;
    let mut files = vec![];
    for s in &srcs {
        if run.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        (run.progress)(before, total, &format!("{} ({:.1} MB, {})", s.name, s.bytes as f64 / 1e6, s.publisher));
        let step = |d: usize, _: usize, w: &str| (run.progress)(before + d, total, w);
        let b = fetch_source(net, s, &Run { cancel: run.cancel, progress: &step })?;
        files.push((s.name, unpack(s, &b)?));
        before += (s.bytes / 1000) as usize;
    }
    if run.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let g = read_grids(sys, &|s| files.iter().find(|f| f.0 == s.name).map(|f| f.1.clone()).ok_or_else(|| format!("{} is missing", s.name)))?;
    (run.progress)(total, total, sys.name);
    Ok(g)
}

fn need<'a>(g: Option<&'a GridSet>, src: &Source) -> Result<&'a GridSet, String> {
    g.ok_or_else(|| format!("the {} grid is not downloaded yet ({:.1} MB from {})", src.name, src.bytes as f64 / 1e6, src.publisher))
}

/// Datum step and projection of an ETRS89 position, before any plane shift.
fn to_plane(sys: &National, lon: f64, lat: f64, h: Option<f64>) -> Result<(f64, f64), String> {
    let (mut lo, mut la) = (lon, lat);
    if let Some((ell, hm)) = &sys.datum {
        (lo, la, _) = from_ecef(*ell, hm.apply(to_ecef(GRS80, lon, lat, h.unwrap_or(0.0))));
    }
    sys.plane.project(lo, la)
}

/// Easting, northing (and height in the national height system when `h` is given) of an
/// ETRS89 longitude, latitude (degrees) and ellipsoidal height. Without a height the datum
/// step takes the position on the ellipsoid (h = 0).
pub fn forward(sys: &National, g: Option<&Grids>, lon: f64, lat: f64, h: Option<f64>) -> Result<(f64, f64, Option<f64>), String> {
    if !(lon.is_finite() && lat.is_finite() && lat.abs() <= 90.0) {
        return Err(format!("position {lon}, {lat} is not a longitude and latitude"));
    }
    let (mut x, mut y) = to_plane(sys, lon, lat, h)?;
    let mut hh = None;
    if let Some(ps) = &sys.shift {
        let s = need(g.and_then(|g| g.shift.as_ref()), ps.src)?
            .at(x, y)
            .ok_or_else(|| format!("the position is outside the {} model", ps.src.name))?;
        x += s[0];
        y += s[1];
        hh = h.map(|h| h - s[2]);
    }
    if let (Some(q), Some(h)) = (&sys.geoid, h) {
        let n = need(g.and_then(|g| g.geoid.as_ref()), q.src)?
            .at(lon, lat)
            .ok_or_else(|| format!("the position is outside the {} height model", q.src.name))?;
        hh = Some(h - n[0]);
    }
    Ok((x, y, hh))
}

/// ETRS89 longitude, latitude (degrees) and ellipsoidal height of a national position.
pub fn inverse(sys: &National, g: Option<&Grids>, e: f64, n: f64, height: Option<f64>) -> Result<(f64, f64, Option<f64>), String> {
    if !(e.is_finite() && n.is_finite()) {
        return Err("the position is not a number".into());
    }
    let unsettled = || "the position does not settle in this coordinate system".to_string();
    // the plane shift is looked up at the position before the shift: iterate to 0.01 mm
    let (mut x, mut y, mut h) = (e, n, height);
    if let Some(ps) = &sys.shift {
        let grid = need(g.and_then(|g| g.shift.as_ref()), ps.src)?;
        let mut settled = false;
        for _ in 0..20 {
            let s = grid.at(x, y).ok_or_else(|| format!("the position is outside the {} model", ps.src.name))?;
            let (nx, ny) = (e - s[0], n - s[1]);
            settled = (nx - x).abs().max((ny - y).abs()) < 1e-5;
            (x, y, h) = (nx, ny, height.map(|t| t + s[2]));
            if settled {
                break;
            }
        }
        if !settled {
            return Err(unsettled());
        }
    }
    let (ulon, ulat) = sys.plane.unproject(x, y)?;
    if sys.datum.is_none() && sys.geoid.is_none() {
        return Ok((ulon, ulat, h));
    }
    let (mut lon, mut lat) = (ulon, ulat);
    for _ in 0..20 {
        if let (Some(q), Some(t)) = (&sys.geoid, height) {
            let s = need(g.and_then(|g| g.geoid.as_ref()), q.src)?
                .at(lon, lat)
                .ok_or_else(|| format!("the position is outside the {} height model", q.src.name))?;
            h = Some(t + s[0]);
        }
        let (px, py) = to_plane(sys, lon, lat, h)?;
        if (x - px).abs().max((y - py).abs()) < 1e-5 {
            return Ok((lon, lat, h));
        }
        let (plon, plat) = sys.plane.unproject(px, py)?;
        lon += ulon - plon;
        lat += ulat - plat;
    }
    Err(unsettled())
}
