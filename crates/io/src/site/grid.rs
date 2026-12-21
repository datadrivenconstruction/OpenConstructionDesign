// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Datum shift grids (NTv2, or GeoTIFF with latitude and longitude offsets) and their on-demand download: the grid is fetched once from the
//! publisher, its SHA-256 checked against the one written down here, and kept in the cache.
//! Shifts are bilinear between the four nodes around a position, the finest sub-grid that holds
//! it wins.

use super::web::{Cache, Net};
use sha2::{Digest, Sha256};

/// A grid the build knows how to fetch.
pub struct GridSpec {
    pub name: &'static str,
    pub url: &'static str,
    /// Lower-case hex SHA-256 of the file.
    pub sha256: &'static str,
    pub license: &'static str,
    pub attribution: &'static str,
}

#[derive(Debug)]
struct Sub {
    s_lat: f64,
    n_lat: f64,
    e_long: f64,
    w_long: f64,
    lat_inc: f64,
    long_inc: f64,
    rows: usize,
    cols: usize,
    /// (latitude shift, longitude shift) per node, arc-seconds, row by row from the south,
    /// each row from the east.
    nodes: Vec<[f32; 2]>,
}

#[derive(Debug)]
pub struct Ntv2 {
    subs: Vec<Sub>,
}

struct Rd<'a> {
    b: &'a [u8],
    le: bool,
}

impl Rd<'_> {
    fn raw<const N: usize>(&self, at: usize) -> Result<[u8; N], String> {
        self.b.get(at..at + N).and_then(|s| s.try_into().ok()).ok_or_else(|| "the grid file is cut short".to_string())
    }
    fn i32(&self, at: usize) -> Result<i32, String> {
        let r = self.raw::<4>(at)?;
        Ok(if self.le { i32::from_le_bytes(r) } else { i32::from_be_bytes(r) })
    }
    fn f32(&self, at: usize) -> Result<f32, String> {
        let r = self.raw::<4>(at)?;
        Ok(if self.le { f32::from_le_bytes(r) } else { f32::from_be_bytes(r) })
    }
    fn f64(&self, at: usize) -> Result<f64, String> {
        let r = self.raw::<8>(at)?;
        Ok(if self.le { f64::from_le_bytes(r) } else { f64::from_be_bytes(r) })
    }
}

/// Largest node count taken from a file.
const MAX_NODES: usize = 60_000_000;

pub fn parse(bytes: &[u8]) -> Result<Ntv2, String> {
    if bytes.len() < 176 || &bytes[..8] != b"NUM_OREC" {
        return Err("not an NTv2 grid file".into());
    }
    let le = i32::from_le_bytes(bytes[8..12].try_into().unwrap_or([0; 4])) == 11;
    let r = Rd { b: bytes, le };
    if r.i32(8)? != 11 {
        return Err("not an NTv2 grid file".into());
    }
    let n_sub = r.i32(8 + 16 + 16)?;
    if !(1..=4096).contains(&n_sub) {
        return Err("the grid file names no sub-grids".into());
    }
    let (mut at, mut subs, mut total) = (176usize, vec![], 0usize);
    for _ in 0..n_sub {
        let v = |k: usize| r.f64(at + k * 16 + 8);
        let (s_lat, n_lat, e_long, w_long, lat_inc, long_inc) = (v(4)?, v(5)?, v(6)?, v(7)?, v(8)?, v(9)?);
        let count = r.i32(at + 10 * 16 + 8)?;
        if !(lat_inc > 0.0 && long_inc > 0.0 && n_lat > s_lat && w_long > e_long) {
            return Err("a sub-grid has an empty extent".into());
        }
        let rows = ((n_lat - s_lat) / lat_inc).round() as usize + 1;
        let cols = ((w_long - e_long) / long_inc).round() as usize + 1;
        if count < 0 || rows * cols != count as usize {
            return Err("a sub-grid's node count does not match its extent".into());
        }
        total += rows * cols;
        if total > MAX_NODES {
            return Err("the grid file is too large".into());
        }
        at += 11 * 16;
        let mut nodes = Vec::with_capacity(rows * cols);
        for i in 0..rows * cols {
            let o = at + i * 16;
            nodes.push([r.f32(o)?, r.f32(o + 4)?]);
        }
        at += rows * cols * 16;
        subs.push(Sub { s_lat, n_lat, e_long, w_long, lat_inc, long_inc, rows, cols, nodes });
    }
    Ok(Ntv2 { subs })
}

/// Arc-seconds in the unit a band names; arc-seconds when it names none.
fn arc_seconds(unit: Option<&str>) -> Result<f64, String> {
    match unit.unwrap_or("arc-second") {
        "arc-second" => Ok(1.0),
        "degree" => Ok(3600.0),
        "radian" => Ok(1_f64.to_degrees() * 3600.0),
        u => Err(format!("shifts in `{u}` are not supported")),
    }
}

/// A GeoTIFF shift grid on longitude and latitude: the bands named `latitude_offset` and
/// `longitude_offset` (else the first and the second), added to a position to get to the
/// target datum. Longitude offsets count east unless the file says `west`.
pub fn parse_geotiff(bytes: &[u8]) -> Result<Ntv2, String> {
    let mut subs = vec![];
    for r in crate::topo::geotiff::read_rasters(bytes)? {
        if !r.geographic || r.dx <= 0.0 {
            return Err("the shift grid is not laid out in longitude and latitude".into());
        }
        let band = |name: &str, other: usize| {
            let named = r.items.iter().any(|i| i.0 == "DESCRIPTION");
            let at = r.items.iter().find(|i| i.0 == "DESCRIPTION" && i.2 == name).and_then(|i| i.1);
            at.or((!named).then_some(other)).filter(|b| *b < r.bands.len()).ok_or_else(|| format!("the grid has no {name}"))
        };
        let (la, lo) = (band("latitude_offset", 0)?, band("longitude_offset", 1)?);
        let ka = arc_seconds(r.item("UNITTYPE", la))?;
        // the nodes keep the NTv2 sense: longitude shifts positive to the west
        let west = r.item("positive_value", lo) == Some("west");
        let ko = arc_seconds(r.item("UNITTYPE", lo))? * if west { 1.0 } else { -1.0 };
        if r.w < 2 || r.h < 2 {
            return Err("a sub-grid has an empty extent".into());
        }
        let x0 = if r.x0 >= 180.0 { r.x0 - 360.0 } else { r.x0 };
        let y1 = r.y0 + (r.h - 1) as f64 * r.dy;
        let mut nodes = Vec::with_capacity(r.w * r.h);
        for row in 0..r.h {
            let y = if r.dy > 0.0 { row } else { r.h - 1 - row };
            for x in (0..r.w).rev() {
                let i = y * r.w + x;
                nodes.push([(r.bands[la][i] * ka) as f32, (r.bands[lo][i] * ko) as f32]);
            }
        }
        subs.push(Sub {
            s_lat: r.y0.min(y1) * 3600.0,
            n_lat: r.y0.max(y1) * 3600.0,
            e_long: -(x0 + (r.w - 1) as f64 * r.dx) * 3600.0,
            w_long: -x0 * 3600.0,
            lat_inc: r.dy.abs() * 3600.0,
            long_inc: r.dx * 3600.0,
            rows: r.h,
            cols: r.w,
            nodes,
        });
    }
    Ok(Ntv2 { subs })
}

impl Sub {
    fn holds(&self, lat: f64, lon_w: f64) -> bool {
        (self.s_lat..=self.n_lat).contains(&lat) && (self.e_long..=self.w_long).contains(&lon_w)
    }

    fn shift(&self, lat: f64, lon_w: f64) -> [f64; 2] {
        let fy = (lat - self.s_lat) / self.lat_inc;
        let fx = (lon_w - self.e_long) / self.long_inc;
        let (y0, x0) = ((fy.floor() as usize).min(self.rows - 2), (fx.floor() as usize).min(self.cols - 2));
        let (ty, tx) = (fy - y0 as f64, fx - x0 as f64);
        let at = |y: usize, x: usize| self.nodes[y * self.cols + x];
        let mut out = [0.0; 2];
        for (k, o) in out.iter_mut().enumerate() {
            let v = |y: usize, x: usize| f64::from(at(y, x)[k]);
            let a = v(y0, x0) * (1.0 - tx) + v(y0, x0 + 1) * tx;
            let b = v(y0 + 1, x0) * (1.0 - tx) + v(y0 + 1, x0 + 1) * tx;
            *o = a * (1.0 - ty) + b * ty;
        }
        out
    }
}

impl Ntv2 {
    fn find(&self, lat: f64, lon_w: f64) -> Option<[f64; 2]> {
        self.subs
            .iter()
            .filter(|s| s.rows >= 2 && s.cols >= 2 && s.holds(lat, lon_w))
            .min_by(|a, b| a.lat_inc.total_cmp(&b.lat_inc))
            .map(|s| s.shift(lat, lon_w))
            // next to a node without a value
            .filter(|s| s.iter().all(|v| v.is_finite()))
    }

    /// Longitude and latitude (degrees) in the target datum of a position in the source datum;
    /// `None` outside the grid.
    pub fn forward(&self, lon: f64, lat: f64) -> Option<(f64, f64)> {
        let s = self.find(lat * 3600.0, -lon * 3600.0)?;
        Some((lon - s[1] / 3600.0, lat + s[0] / 3600.0))
    }

    /// The source position of a position in the target datum.
    pub fn inverse(&self, lon: f64, lat: f64) -> Option<(f64, f64)> {
        let (mut x, mut y) = (lon, lat);
        for _ in 0..12 {
            let (fx, fy) = self.forward(x, y)?;
            let (nx, ny) = (x + (lon - fx), y + (lat - fy));
            let done = (nx - x).abs().max((ny - y).abs()) < 1e-12;
            (x, y) = (nx, ny);
            if done {
                break;
            }
        }
        Some((x, y))
    }
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The grid of `spec`: from the cache when its checksum holds, else downloaded, checked and
/// kept. A file with another checksum is refused and never kept.
pub fn fetch_grid(net: Net, spec: &GridSpec) -> Result<Ntv2, String> {
    let key = format!("grid:{}", spec.name);
    let cached = net.cache.and_then(|c: &Cache| c.read(&key)).filter(|b| hex(b) == spec.sha256);
    let bytes = match cached {
        Some(b) => b,
        None if net.offline => return Err(format!("grid {} is not in the cache and the network is off", spec.name)),
        None => {
            let b = net.fetch.get(spec.url)?;
            let got = hex(&b);
            if got != spec.sha256 {
                return Err(format!("grid {}: checksum {got} differs from the expected {}", spec.name, spec.sha256));
            }
            if let Some(c) = net.cache {
                c.write(&key, &b)?;
            }
            b
        }
    };
    parse(&bytes)
}
