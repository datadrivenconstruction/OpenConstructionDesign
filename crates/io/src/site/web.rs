// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open map data around a place: tile arithmetic, a disk cache that serves repeats offline (map
//! tiles only online and as long as their service allows),
//! elevation from Terrarium PNG tiles and buildings, roads, water and green from an Overpass
//! answer. Nothing here opens a connection: the caller gives a [`Fetch`], so the same code runs
//! on the desktop, in the browser and against fixtures in tests.

use super::{parse_geojson, Parsed};
use crate::topo::TopoSource;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// One open data source and what it asks of whoever shows its data.
pub struct Source {
    pub id: &'static str,
    pub url: &'static str,
    /// Text shown in the corner of the view and on sheets.
    pub attribution: &'static str,
    pub license: &'static str,
    pub max_zoom: u32,
}

pub const OSM_TILES: Source = Source {
    id: "osm_tiles",
    url: "https://tile.openstreetmap.org/{z}/{x}/{y}.png",
    attribution: "\u{a9} OpenStreetMap contributors",
    license: "ODbL 1.0",
    max_zoom: 19,
};
/// Elevation as RGB tiles: metres = R * 256 + G + B / 256 - 32768.
pub const TERRARIUM: Source = Source {
    id: "terrarium",
    url: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png",
    attribution: "Elevation: ArcticDEM, Geoscience Australia, data.gv.at, Open Government Canada, Copernicus EU-DEM, NOAA ETOPO1, INEGI, LINZ, Kartverket, UK Environment Agency, USGS (3DEP, GMTED2010, SRTM); full text: github.com/tilezen/joerd/blob/master/docs/attribution.md",
    license: "per provider, see DATA_LICENSES.md",
    max_zoom: 15,
};
pub const OVERPASS: Source = Source {
    id: "overpass",
    url: "https://overpass-api.de/api/interpreter",
    attribution: "\u{a9} OpenStreetMap contributors",
    license: "ODbL 1.0",
    max_zoom: 0,
};

/// The attributions of the sources used, each once, in order.
pub fn attribution(used: &[&Source]) -> String {
    let mut parts: Vec<&str> = vec![];
    for s in used {
        if !parts.contains(&s.attribution) {
            parts.push(s.attribution);
        }
    }
    parts.join(" | ")
}

/// The licence of OpenStreetMap data and where to read it, shown with its attribution.
pub const OSM_LICENSE: &str = "ODbL, openstreetmap.org/copyright";

/// Like [`attribution`], with the licence of a database licence named after the text, as
/// exported files carry it.
fn credit_of(used: &[&Source]) -> String {
    let mut parts: Vec<String> = vec![];
    for s in used {
        let t = if s.license.starts_with("ODbL") { format!("{}, ODbL", s.attribution) } else { s.attribution.to_string() };
        if !parts.contains(&t) {
            parts.push(t);
        }
    }
    parts.join(" | ")
}

/// File name given to map downloads: layers with it carry the OpenStreetMap attribution.
pub const MAP_SOURCE: &str = "openstreetmap-overpass";
pub use ddc_model::MAP_TERRAIN;

/// What a project shows from open map data must say so: the attribution of every source in it,
/// empty when it has none. Views show it.
pub fn project_attribution(m: &ddc_model::Model) -> String {
    credit_parts(m).iter().map(|p| p.join(", ")).collect::<Vec<_>>().join(" | ")
}

/// [`project_attribution`] line by line, as sheets print it: a licence on a line of its own.
pub fn attribution_lines(m: &ddc_model::Model) -> Vec<String> {
    credit_parts(m).concat()
}

fn credit_parts(m: &ddc_model::Model) -> Vec<Vec<String>> {
    let mut parts: Vec<Vec<String>> = vec![];
    for s in sources_in(m) {
        let mut p = vec![s.attribution.to_string()];
        if s.license.starts_with("ODbL") {
            p.push(OSM_LICENSE.into());
        }
        if !parts.contains(&p) {
            parts.push(p);
        }
    }
    let grids = grid_credit(m);
    if !grids.is_empty() {
        parts.push(vec![grids]);
    }
    parts
}

/// Credit of the shift grids that positions of the project went through, with their licence: the
/// system of the project once something is placed by coordinates, and the systems of its layers.
fn grid_credit(m: &ddc_model::Model) -> String {
    let layers = m.site_layers().unwrap_or_default();
    let mut codes: Vec<String> = layers.iter().map(|l| l.src_crs.clone()).collect();
    if !layers.is_empty() || m.toposolids().is_ok_and(|l| !l.is_empty()) {
        codes.extend(m.site().ok().map(|s| s.crs_code));
    }
    let mut used: Vec<&'static super::national::Source> = vec![];
    for s in codes.iter().filter_map(|c| super::national::by_code(c)).filter(|s| s.needs_grid_for_positions()) {
        for g in s.sources() {
            if !used.contains(&g) {
                used.push(g);
            }
        }
    }
    // the credits of the catalogue name the licence already
    let one = |g: &&super::national::Source| if g.member.is_empty() { g.attribution.trim().to_string() } else { format!("{} ({})", g.attribution.trim(), g.license) };
    used.iter().map(one).collect::<Vec<_>>().join(" | ")
}

/// The credit line that exported files (IFC, DXF) carry for the map data of the project:
/// the attribution with the licence name, empty when there is no map data.
pub fn export_credit(m: &ddc_model::Model) -> String {
    [credit_of(&sources_in(m)), grid_credit(m)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ")
}

fn sources_in(m: &ddc_model::Model) -> Vec<&'static Source> {
    let mut used: Vec<&'static Source> = vec![];
    if m.site_layers().is_ok_and(|l| l.iter().any(|x| x.visible && x.source.starts_with(MAP_SOURCE))) {
        used.push(&OSM_TILES);
    }
    if m.has_map_terrain().unwrap_or(false) {
        used.push(&TERRARIUM);
    }
    used
}

/// Client name for the services: no person, no machine.
pub const USER_AGENT: &str = "OpenConstructionDesign/1.0 (+https://openconstructiondesign.com)";

/// Longest wait a service may ask for with `Retry-After` before the request is given up.
pub const MAX_RETRY_WAIT_S: f64 = 30.0;
/// Seconds between two requests to one host.
pub const HOST_GAP_S: f64 = 1.0;

/// Books the requests of each host at least [`HOST_GAP_S`] apart and holds a host back for as
/// long as it asked (`Retry-After`, status 429 or 503). Time is passed in, so it is testable.
#[derive(Default)]
pub struct Pacer {
    next: std::collections::HashMap<String, f64>,
}

impl Pacer {
    /// Seconds to wait before a request to `host` at time `now`; the slot is booked.
    pub fn reserve(&mut self, host: &str, now: f64) -> f64 {
        let at = self.next.get(host).copied().unwrap_or(0.0).max(now);
        self.next.insert(host.to_string(), at + HOST_GAP_S);
        at - now
    }

    /// The host asked to be left alone for `secs` from `now`.
    pub fn hold(&mut self, host: &str, now: f64, secs: f64) {
        let until = now + secs.clamp(0.0, 3600.0);
        let e = self.next.entry(host.to_string()).or_insert(0.0);
        *e = e.max(until);
    }
}

/// Host part of a URL.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).split('@').next_back().unwrap_or(rest)
}

/// Seconds of a `Retry-After` header: a number of seconds, or a date (then `fallback`).
pub fn retry_after_secs(header: Option<&str>, fallback: f64) -> f64 {
    // num-lint: a Retry-After header of a service
    header.and_then(|h| h.trim().parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.0).unwrap_or(fallback)
}

static PACER: std::sync::Mutex<Option<Pacer>> = std::sync::Mutex::new(None);

fn clock_s() -> f64 {
    static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(web_time::Instant::now).elapsed().as_secs_f64()
}

/// Seconds the caller must wait before it asks `url`'s host again (booked).
pub fn pace(url: &str) -> f64 {
    let mut g = PACER.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(Pacer::default).reserve(host_of(url), clock_s())
}

/// The host of `url` answered 429 or 503: keep off it for the time it named.
pub fn held_back(url: &str, retry_after: Option<&str>) -> f64 {
    let secs = retry_after_secs(retry_after, 5.0);
    let mut g = PACER.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(Pacer::default).hold(host_of(url), clock_s(), secs);
    secs
}

pub fn url_of(s: &Source, z: u32, x: u32, y: u32) -> String {
    s.url.replace("{z}", &z.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string())
}

/// Fractional tile position of a place at zoom `z`.
pub fn tile_pos(lon: f64, lat: f64, z: u32) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let lat = lat.clamp(-85.0511, 85.0511).to_radians();
    ((lon + 180.0) / 360.0 * n, (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n)
}

/// Longitude and latitude of a fractional tile position.
pub fn tile_lonlat(x: f64, y: f64, z: u32) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
    (x / n * 360.0 - 180.0, lat)
}

const M_PER_DEG: f64 = 111_320.0;

/// Tiles that cover the square of half side `radius_m` around a place.
pub fn tiles_for(lon: f64, lat: f64, radius_m: f64, z: u32) -> Vec<(u32, u32)> {
    let dlat = radius_m / M_PER_DEG;
    let dlon = radius_m / (M_PER_DEG * lat.to_radians().cos().max(0.01));
    let (x0, y1) = tile_pos(lon - dlon, lat - dlat, z);
    let (x1, y0) = tile_pos(lon + dlon, lat + dlat, z);
    let max = (1u32 << z) - 1;
    let lo = |v: f64| (v.floor().max(0.0) as u32).min(max);
    let mut out = vec![];
    for y in lo(y0)..=lo(y1) {
        for x in lo(x0)..=lo(x1) {
            out.push((x, y));
        }
    }
    out
}

/// The finest zoom up to the source's own that needs at most `max_tiles` tiles.
pub fn zoom_for(lon: f64, lat: f64, radius_m: f64, max_zoom: u32, max_tiles: usize) -> u32 {
    (0..=max_zoom.min(24)).rev().find(|z| tiles_for(lon, lat, radius_m, *z).len() <= max_tiles.max(1)).unwrap_or(0)
}

/// Where the bytes come from: the network, or a fixture.
pub trait Fetch {
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
    fn post(&self, url: &str, body: &str) -> Result<Vec<u8>, String>;
    /// As `get` for a large file: reports the kilobytes received and stops when cancelled.
    fn get_large(&self, url: &str, _expected: u64, _run: &Run) -> Result<Vec<u8>, String> {
        self.get(url)
    }
    /// A map tile with its caching headers. `kept` names the copy at hand: a service that still
    /// has the same picture answers [`TileReply::Same`].
    fn get_tile(&self, url: &str, _kept: &Validators) -> Result<TileReply, String> {
        self.get(url).map(|d| TileReply::New(d, CacheHeaders::default()))
    }
}

/// What names one state of a tile: `ETag` and `Last-Modified`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

pub enum TileReply {
    New(Vec<u8>, CacheHeaders),
    /// HTTP 304: the kept copy is still the current one.
    Same(CacheHeaders),
}

/// Caching headers of an answer, as the service sent them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CacheHeaders {
    pub cache_control: Option<String>,
    pub expires: Option<String>,
    pub date: Option<String>,
    pub age: Option<String>,
    pub validators: Validators,
}

/// How long a tile is kept when the service says nothing: the 7 days the tile policy asks for.
pub const TILE_TTL_S: i64 = 7 * 86_400;
const YEAR_S: i64 = 365 * 86_400;

impl CacheHeaders {
    /// Unix time until which the answer serves without a new question; `None`: it must not be kept.
    pub fn fresh_until(&self, now: i64) -> Option<i64> {
        let cc = self.cache_control.as_deref().unwrap_or("").to_ascii_lowercase();
        let rule = |name: &str| {
            cc.split(',').map(|d| d.split_once('=').unwrap_or((d, ""))).find(|(k, _)| k.trim() == name).map(|(_, v)| v.trim().trim_matches('"').to_string())
        };
        let secs = |s: &str| s.trim().parse::<i64>().unwrap_or(0).clamp(0, YEAR_S);
        if rule("no-store").is_some() {
            return None;
        }
        if rule("no-cache").is_some() {
            return Some(now);
        }
        let life = if let Some(a) = rule("max-age") {
            secs(&a)
        } else if let Some(e) = &self.expires {
            let sent = self.date.as_deref().and_then(http_date).unwrap_or(now);
            http_date(e).map_or(0, |e| (e - sent).clamp(0, YEAR_S))
        } else {
            TILE_TTL_S
        };
        // the time a proxy already held the answer counts
        Some(now + (life - self.age.as_deref().map_or(0, secs)).max(0))
    }
}

/// Unix seconds of an HTTP date such as `Tue, 22 Dec 2026 10:16:27 GMT`.
fn http_date(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    let [_, d, mon, y, t, "GMT"] = p[..] else { return None };
    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|n| *n == mon)? as i64 + 1;
    let hms: Vec<i64> = t.split(':').map(|v| v.parse::<i64>().ok()).collect::<Option<_>>()?;
    let [h, min, sec] = hms[..] else { return None };
    let (y, d) = (y.parse::<i64>().ok()?, d.parse::<i64>().ok()?);
    if !(1970..=9999).contains(&y) || !(1..=31).contains(&d) || [h, min, sec].iter().any(|v| !(0..=60).contains(v)) {
        return None;
    }
    Some(crate::bcf::days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60 + sec)
}

/// Answers kept on disk by the hash of the request; a repeat is served without the network.
pub struct Cache {
    pub dir: PathBuf,
}

impl Cache {
    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{}.bin", key_hash(key)))
    }

    pub fn read(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(key)).ok().filter(|b| !b.is_empty())
    }

    pub fn write(&self, key: &str, data: &[u8]) -> Result<(), String> {
        self.put(self.path(key), data)
    }

    fn put(&self, p: PathBuf, data: &[u8]) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("part");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    /// The note beside a kept tile: when it was asked for, until when it serves, its validators.
    fn note(&self, key: &str) -> Option<(i64, i64, Validators)> {
        let v: Value = serde_json::from_slice(&std::fs::read(self.path(key).with_extension("json")).ok()?).ok()?;
        let s = |k: &str| v[k].as_str().map(String::from);
        Some((v["at"].as_i64()?, v["until"].as_i64()?, Validators { etag: s("etag"), last_modified: s("modified") }))
    }

    fn write_note(&self, key: &str, at: i64, until: i64, v: &Validators) -> Result<(), String> {
        let n = json!({"at": at, "until": until, "etag": v.etag, "modified": v.last_modified});
        self.put(self.path(key).with_extension("json"), n.to_string().as_bytes())
    }

    fn forget(&self, key: &str) {
        let p = self.path(key);
        let _ = std::fs::remove_file(p.with_extension("json"));
        let _ = std::fs::remove_file(p);
    }
}

/// What a load reports while it runs and how it is stopped.
pub struct Run<'a> {
    pub cancel: &'a AtomicBool,
    /// (done, total, what)
    pub progress: &'a dyn Fn(usize, usize, &str),
}

fn cancelled(r: &Run) -> Result<(), String> {
    if r.cancel.load(Ordering::Relaxed) {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}

/// Where requests go: the network (or a fixture), the cache, and whether the network is off.
#[derive(Clone, Copy)]
pub struct Net<'a> {
    pub fetch: &'a dyn Fetch,
    pub cache: Option<&'a Cache>,
    pub offline: bool,
}

/// A place and how far around it to look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub lon: f64,
    pub lat: f64,
    pub radius_m: f64,
}

/// Bytes of a request: the cache first, else the network (then cached). With `offline` the
/// network is not used.
pub fn fetch_cached(net: Net, key: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let (f, c, offline) = (net.fetch, net.cache, net.offline);
    let k = match body {
        Some(b) => format!("{key}\n{b}"),
        None => key.to_string(),
    };
    if let Some(d) = c.and_then(|c| c.read(&k)) {
        return Ok(d);
    }
    if offline {
        return Err(format!("{key}: not in the cache and the network is off"));
    }
    let d = match body {
        Some(b) => f.post(key, b)?,
        None => f.get(key)?,
    };
    if let Some(c) = c {
        c.write(&k, &d)?;
    }
    Ok(d)
}

/// The answer of [`fetch_tile`] with the network off.
pub const TILES_NEED_NET: &str = "map tiles are not used offline";

/// Seconds since 1970 now.
pub fn unix_now() -> i64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A map tile under the tile usage policy: never with the network off, from the disk only as
/// long as the caching headers of the service allow, after that by a conditional request.
pub fn fetch_tile(net: Net, url: &str, now: i64) -> Result<Vec<u8>, String> {
    if net.offline {
        return Err(TILES_NEED_NET.into());
    }
    let kept = net.cache.and_then(|c| Some((c.read(url)?, c.note(url)?)));
    if let Some((d, (at, until, _))) = &kept {
        // a kept tile from the future means the clock was set back: ask again
        if *at <= now && now < *until {
            return Ok(d.clone());
        }
    }
    let had = kept.as_ref().map(|(_, n)| n.2.clone()).unwrap_or_default();
    let (d, h) = match net.fetch.get_tile(url, &had)? {
        TileReply::New(d, h) => {
            if let Some(c) = net.cache {
                match h.fresh_until(now) {
                    Some(_) => c.write(url, &d)?,
                    None => c.forget(url),
                }
            }
            (d, h)
        }
        TileReply::Same(mut h) => {
            let (d, _) = kept.ok_or_else(|| format!("{url}: \"not modified\" without a kept copy"))?;
            h.validators.etag = h.validators.etag.or(had.etag);
            h.validators.last_modified = h.validators.last_modified.or(had.last_modified);
            (d, h)
        }
    };
    if let (Some(c), Some(until)) = (net.cache, h.fresh_until(now)) {
        c.write_note(url, now, until, &h.validators)?;
    }
    Ok(d)
}

/// Elevation in metres of every pixel of a Terrarium tile (256 x 256 by rows).
pub fn decode_terrarium(png: &[u8]) -> Result<Vec<f32>, String> {
    let dec = png::Decoder::new(std::io::Cursor::new(png));
    let mut r = dec.read_info().map_err(|e| format!("elevation tile: {e}"))?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| format!("elevation tile: {e}"))?;
    let ch = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
        (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
        _ => return Err("elevation tile: 8-bit RGB expected".into()),
    };
    if info.width != 256 || info.height != 256 {
        return Err(format!("elevation tile: {}x{}, 256x256 expected", info.width, info.height));
    }
    Ok(buf.chunks_exact(ch).map(|p| f32::from(p[0]) * 256.0 + f32::from(p[1]) + f32::from(p[2]) / 256.0 - 32768.0).collect())
}

/// The tiles a terrain load needs: the caller fetches them (any way it can) and hands the bytes
/// to [`build_terrain`].
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainPlan {
    pub zoom: u32,
    pub tiles: Vec<(u32, u32)>,
    /// URL template of the tile source.
    pub template: String,
}

impl TerrainPlan {
    pub fn url(&self, i: usize) -> String {
        let (x, y) = self.tiles[i];
        self.template.replace("{z}", &self.zoom.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string())
    }
}

pub fn terrain_plan(at: Place) -> Result<TerrainPlan, String> {
    let Place { lon, lat, radius_m } = at;
    if !(radius_m > 0.0 && radius_m <= 20_000.0) {
        return Err("the radius needs 1 m to 20 km".into());
    }
    let zoom = zoom_for(lon, lat, radius_m, TERRARIUM.max_zoom, 16);
    Ok(TerrainPlan { zoom, tiles: tiles_for(lon, lat, radius_m, zoom), template: TERRARIUM.url.into() })
}

/// Hex SHA-256 of a request key: the file name of the disk cache, the key of a browser cache.
pub fn key_hash(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Ground points within the radius of a place, in the UTM zone of the place, from the bytes of
/// the planned tiles (`tile_bytes(i)` gives tile `i`). At most about `max_points` points.
pub fn build_terrain(
    at: Place,
    max_points: usize,
    plan: &TerrainPlan,
    tile_bytes: &mut dyn FnMut(usize) -> Result<Vec<u8>, String>,
    run: &Run,
) -> Result<TopoSource, String> {
    let Place { lon, lat, radius_m } = at;
    let (code, _) = ddc_model::suggest_utm(lat, lon).ok_or("no UTM zone for this place")?;
    let utm = super::crs::Crs::from_code(&code)?;
    let (cx, cy) = utm.from_lonlat(lon, lat)?;
    let (z, total) = (plan.zoom, plan.tiles.len());
    // pixel pitch at this zoom, m; thin so that the count stays within the limit
    let pitch = 40_075_016.7 * lat.to_radians().cos() / (256.0 * f64::from(1u32 << z));
    let wanted = (std::f64::consts::PI * radius_m * radius_m / (pitch * pitch)).max(1.0);
    let stride = (wanted / max_points.max(1) as f64).sqrt().ceil().max(1.0) as usize;
    let mut src = TopoSource::default();
    for (i, (tx, ty)) in plan.tiles.iter().enumerate() {
        cancelled(run)?;
        (run.progress)(i, total, "elevation");
        let h = decode_terrarium(&tile_bytes(i)?)?;
        for py in (0..256).step_by(stride) {
            for px in (0..256).step_by(stride) {
                let (plon, plat) = tile_lonlat(f64::from(*tx) + (px as f64 + 0.5) / 256.0, f64::from(*ty) + (py as f64 + 0.5) / 256.0, z);
                let (x, y) = utm.from_lonlat(plon, plat)?;
                if (x - cx).hypot(y - cy) <= radius_m {
                    src.points.push((x, y, f64::from(h[py * 256 + px])));
                } else {
                    src.filtered += 1;
                }
            }
        }
    }
    (run.progress)(total, total, "elevation");
    if src.points.len() < 3 {
        return Err("the radius holds fewer than 3 elevation points".into());
    }
    Ok(src)
}

/// [`terrain_plan`], the tiles through `net`, then [`build_terrain`].
pub fn load_terrain(net: Net, at: Place, max_points: usize, run: &Run) -> Result<TopoSource, String> {
    let plan = terrain_plan(at)?;
    build_terrain(at, max_points, &plan, &mut |i| fetch_cached(net, &plan.url(i), None), run)
}

/// The map tiles whose colours are laid on the ground: at most 16 of them.
pub fn imagery_plan(at: Place) -> Result<TerrainPlan, String> {
    let Place { lon, lat, radius_m } = at;
    if !(radius_m > 0.0 && radius_m <= 5_000.0) {
        return Err("the radius needs 1 m to 5 km".into());
    }
    let zoom = zoom_for(lon, lat, radius_m, OSM_TILES.max_zoom, 16);
    Ok(TerrainPlan { zoom, tiles: tiles_for(lon, lat, radius_m, zoom), template: OSM_TILES.url.into() })
}

/// A 256 x 256 Terrarium tile of `h(x, y)` metres per pixel (for demonstrations and tests).
pub fn encode_terrarium(h: &dyn Fn(usize, usize) -> f64) -> Vec<u8> {
    encode_png(&|x, y| {
        let v = ((h(x, y) + 32768.0).clamp(0.0, 16_777_215.0 / 256.0) * 256.0).floor() as u32;
        [(v >> 16) as u8, (v >> 8) as u8, v as u8]
    })
}

/// A 256 x 256 RGB tile of `c(x, y)` (for demonstrations and tests).
pub fn encode_png(c: &dyn Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    let mut px = Vec::with_capacity(256 * 256 * 3);
    for y in 0..256 {
        for x in 0..256 {
            px.extend(c(x, y));
        }
    }
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, 256, 256);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    if let Ok(mut w) = e.write_header() {
        let _ = w.write_image_data(&px);
    }
    out
}

/// A picture of 8-bit RGB.
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Rgb {
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y.min(self.h - 1) * self.w + x.min(self.w - 1)) * 3;
        [self.px[i], self.px[i + 1], self.px[i + 2]]
    }
}

/// A PNG of any colour type as RGB (palettes expanded, alpha dropped).
pub fn decode_rgb(png: &[u8]) -> Result<Rgb, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| format!("map tile: {e}"))?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| format!("map tile: {e}"))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Indexed => return Err("map tile: palette not expanded".into()),
    };
    if w == 0 || h == 0 || buf.len() < w * h * ch {
        return Err("map tile: empty picture".into());
    }
    let mut px = Vec::with_capacity(w * h * 3);
    for p in buf[..w * h * ch].chunks_exact(ch) {
        match ch {
            1 | 2 => px.extend([p[0]; 3]),
            _ => px.extend(&p[..3]),
        }
    }
    Ok(Rgb { w, h, px })
}

/// Longest run of equal cells in one rectangle: the draped corners follow the ground closely.
const MAX_RUN: usize = 2;

/// Cells per side of the ground picture.
const DRAPE_CELLS: usize = 48;

/// The ground picture around a place as GeoJSON in the UTM zone of the place: rectangles of one
/// colour (runs of equal colour merged along x), the colour in `ddc_ground`. Colours are taken
/// from the planned map tiles at the centre of each cell and reduced to 3 bits a channel.
pub fn build_drape(at: Place, plan: &TerrainPlan, tile_bytes: &mut dyn FnMut(usize) -> Result<Vec<u8>, String>, run: &Run) -> Result<String, String> {
    let Place { lon, lat, radius_m } = at;
    let (code, _) = ddc_model::suggest_utm(lat, lon).ok_or("no UTM zone for this place")?;
    let utm = super::crs::Crs::from_code(&code)?;
    let (cx, cy) = utm.from_lonlat(lon, lat)?;
    let total = plan.tiles.len();
    let mut tiles: Vec<Option<Rgb>> = (0..total).map(|_| None).collect();
    for (i, slot) in tiles.iter_mut().enumerate() {
        cancelled(run)?;
        (run.progress)(i, total, "map picture");
        *slot = Some(decode_rgb(&tile_bytes(i)?)?);
    }
    (run.progress)(total, total, "map picture");
    let side = 2.0 * radius_m;
    let cell = side / DRAPE_CELLS as f64;
    let color_at = |x: f64, y: f64| -> Option<[u8; 3]> {
        let (plon, plat) = utm.to_lonlat(x, y).ok()?;
        let (tx, ty) = tile_pos(plon, plat, plan.zoom);
        let k = plan.tiles.iter().position(|t| t.0 == tx.floor() as u32 && t.1 == ty.floor() as u32)?;
        let img = tiles[k].as_ref()?;
        let c = img.at((tx.fract() * img.w as f64) as usize, (ty.fract() * img.h as f64) as usize);
        Some(c.map(|v| (v >> 5) * 32 + 16))
    };
    let mut features = vec![];
    for row in 0..DRAPE_CELLS {
        let y0 = cy - radius_m + row as f64 * cell;
        let mut run_start: Option<(usize, [u8; 3])> = None;
        let mut flush = |from: usize, to: usize, c: [u8; 3]| {
            let (x0, x1) = (cx - radius_m + from as f64 * cell, cx - radius_m + to as f64 * cell);
            let hex = format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            features.push(serde_json::json!({
                "type": "Feature",
                "properties": {"ddc_ground": hex},
                "geometry": {"type": "Polygon", "coordinates": [[[x0, y0], [x1, y0], [x1, y0 + cell], [x0, y0 + cell], [x0, y0]]]}
            }));
        };
        for col in 0..DRAPE_CELLS {
            let (mx, my) = (cx - radius_m + (col as f64 + 0.5) * cell, y0 + cell / 2.0);
            let c = if (mx - cx).hypot(my - cy) <= radius_m { color_at(mx, my) } else { None };
            match (run_start, c) {
                (Some((s, a)), Some(b)) if a == b && col - s < MAX_RUN => {}
                (Some((s, a)), next) => {
                    flush(s, col, a);
                    run_start = next.map(|b| (col, b));
                }
                (None, Some(b)) => run_start = Some((col, b)),
                (None, None) => {}
            }
        }
        if let Some((s, a)) = run_start {
            flush(s, DRAPE_CELLS, a);
        }
    }
    if features.is_empty() {
        return Err("no map picture inside the radius".into());
    }
    let crs = json!({"type": "name", "properties": {"name": code}});
    Ok(json!({"type": "FeatureCollection", "crs": crs, "features": features}).to_string())
}

/// [`imagery_plan`] with the tiles of `template` through [`fetch_tile`], then [`build_drape`].
pub fn load_drape(net: Net, at: Place, template: &str, run: &Run) -> Result<String, String> {
    let plan = TerrainPlan { template: template.into(), ..imagery_plan(at)? };
    build_drape(at, &plan, &mut |i| fetch_tile(net, &plan.url(i), unix_now()), run)
}

/// Text for a URL query or a form body: everything but letters, digits and `-_.~` as `%XX`.
pub fn percent_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(char::from(b));
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// The Overpass question for buildings, roads, water and green around a place.
pub fn overpass_query(lon: f64, lat: f64, radius_m: f64) -> String {
    let a = format!("(around:{},{:.6},{:.6})", radius_m.round() as i64, lat, lon);
    format!(
        "[out:json][timeout:25];(way[\"building\"]{a};relation[\"building\"]{a};way[\"highway\"]{a};way[\"waterway\"]{a};\
         way[\"natural\"~\"^(water|wood|scrub|grassland)$\"]{a};relation[\"natural\"=\"water\"]{a};\
         way[\"landuse\"~\"^(grass|forest|meadow|recreation_ground)$\"]{a};way[\"leisure\"~\"^(park|garden|pitch)$\"]{a};);out geom;"
    )
}

type Pt = [f64; 2];

fn geom_of(v: &Value) -> Vec<Pt> {
    v["geometry"].as_array().map_or_else(Vec::new, |g| g.iter().filter_map(|p| Some([p["lon"].as_f64()?, p["lat"].as_f64()?])).collect())
}

fn closed(r: &[Pt]) -> bool {
    r.len() >= 4 && r.first() == r.last()
}

/// Joins open ways end to end into closed rings (multipolygon members).
fn join(mut ways: Vec<Vec<Pt>>) -> Vec<Vec<Pt>> {
    let mut rings = vec![];
    while let Some(mut cur) = ways.pop() {
        while !closed(&cur) {
            let end = *cur.last().unwrap_or(&[0.0, 0.0]);
            let Some(k) = ways.iter().position(|w| w.first() == Some(&end) || w.last() == Some(&end)) else { break };
            let mut w = ways.swap_remove(k);
            if w.first() != Some(&end) {
                w.reverse();
            }
            cur.extend(w.into_iter().skip(1));
        }
        if closed(&cur) {
            rings.push(cur);
        }
    }
    rings
}

/// Features of an Overpass `out geom` answer as GeoJSON text (properties are the OSM tags).
pub fn overpass_to_geojson(answer: &[u8]) -> Result<String, String> {
    let v: Value = serde_json::from_slice(answer).map_err(|e| format!("map answer: {e}"))?;
    let els = v["elements"].as_array().ok_or("map answer: no elements")?;
    let mut feats = vec![];
    for e in els {
        let id = format!("{}/{}", e["type"].as_str().unwrap_or("x"), e["id"].as_i64().unwrap_or(0));
        let props = if e["tags"].is_object() { e["tags"].clone() } else { json!({}) };
        let area = props.get("building").is_some()
            || props.get("landuse").is_some()
            || props.get("leisure").is_some()
            || props.get("natural").is_some_and(|n| n != "tree");
        let geometry = match e["type"].as_str() {
            Some("way") => {
                let g = geom_of(e);
                if g.len() < 2 {
                    continue;
                }
                if area && closed(&g) {
                    json!({"type":"Polygon","coordinates":[g]})
                } else {
                    json!({"type":"LineString","coordinates":g})
                }
            }
            Some("relation") => {
                let (mut outer, mut inner) = (vec![], vec![]);
                for m in e["members"].as_array().into_iter().flatten() {
                    let g = geom_of(m);
                    if g.len() < 2 {
                        continue;
                    }
                    if m["role"] == "inner" {
                        inner.push(g)
                    } else {
                        outer.push(g)
                    }
                }
                let (outer, inner) = (join(outer), join(inner));
                if outer.is_empty() {
                    continue;
                }
                // each outer ring takes the inner rings whose first point lies in it
                let polys: Vec<Value> = outer
                    .iter()
                    .map(|o| {
                        let o3: Vec<[f64; 3]> = o.iter().map(|p| [p[0], p[1], 0.0]).collect();
                        let mut rings = vec![o.clone()];
                        rings.extend(inner.iter().filter(|i| super::point_in_ring(i[0][0], i[0][1], &o3)).cloned());
                        json!(rings)
                    })
                    .collect();
                json!({"type":"MultiPolygon","coordinates":polys})
            }
            _ => continue,
        };
        feats.push(json!({"type":"Feature","id":id,"properties":props,"geometry":geometry}));
    }
    Ok(json!({"type":"FeatureCollection","features":feats}).to_string())
}

/// Buildings, roads, water and green around a place, in longitude and latitude.
pub fn load_features(net: Net, at: Place, run: &Run) -> Result<Parsed, String> {
    parse_geojson(features_geojson(net, at, run)?.as_bytes(), None, 3.0)
}

/// The same as GeoJSON text, for the import into a project.
pub fn features_geojson(net: Net, at: Place, run: &Run) -> Result<String, String> {
    let Place { lon, lat, radius_m } = at;
    if !(radius_m > 0.0 && radius_m <= 5_000.0) {
        return Err("the radius needs 1 m to 5 km".into());
    }
    cancelled(run)?;
    (run.progress)(0, 1, "map features");
    let q = overpass_query(lon, lat, radius_m);
    let bytes = fetch_cached(net, OVERPASS.url, Some(&q))?;
    cancelled(run)?;
    let gj = overpass_to_geojson(&bytes)?;
    (run.progress)(1, 1, "map features");
    Ok(gj)
}
