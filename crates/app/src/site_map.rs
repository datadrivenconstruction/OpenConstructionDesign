// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Show on map": by address or coordinates, the ground, buildings, roads, water and green
//! around the project from open map data. The download runs in a thread with progress and a
//! stop button, answers are kept on disk and a repeat works offline, without the ground picture:
//! map tiles are not for offline use. Only started by the person, never on its own.

#![cfg_attr(target_arch = "wasm32", allow(unused, dead_code))]

use crate::editor::Editor;
use crate::map_services::{MapServices, SEARCH_URL};
use ddc_io::site::crs;
use ddc_io::site::web::{self, Cache, Fetch, Net, Place, Run};
use ddc_io::topo::TopoSource;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// Largest answer taken from a server, bytes.
const MAX_BODY: u64 = 64 * 1024 * 1024;
pub const DEFAULT_RADIUS: f64 = 300.0;

/// A point of the site, a day, and what the neighbours make of them.
#[derive(Default)]
pub struct Probe {
    pub at: [f64; 2],
    pub height: f64,
    pub month: f64,
    pub day: f64,
    pub answer: Option<Answer>,
}

/// Nearest neighbour, and the sun of the day when the project has a place.
pub struct Answer {
    pub nearest: Option<(String, f64)>,
    /// (hours of direct sun, hours of daylight, buildings that could shade).
    pub sun: Option<(f64, f64, usize)>,
    /// A missing input for the sun: message key.
    pub problem: Option<&'static str>,
}

/// Measures from the point to the closest neighbour and counts the sun of the day there.
pub fn probe(ed: &mut Editor) {
    let p = &ed.map.probe;
    let (x, y, h, m, d) = (p.at[0], p.at[1], p.height, p.month.round().max(1.0) as u32, p.day.round().max(1.0) as u32);
    // the height is above the ground, the neighbours stand on the ground at its true height
    let z = crate::site_ctx::ground_z(ed, x, y) + h;
    let nearest = crate::site_ctx::nearest(ed, x, y).map(|(n, _, dist, _)| (n, dist));
    let s = ed.model.site().ok();
    let (sun, problem) = match (s, ddc_io::site::sun::day_of_year(2026, m, d)) {
        (Some(s), Some(doy)) if s.latitude != 0.0 || s.longitude != 0.0 => {
            let occ = crate::site_ctx::occluders(ed);
            let free = ddc_io::site::sun::Occluders::default().sunlit_hours([x, y, z], s.latitude, doy, s.north_deg, 5.0);
            let lit = occ.sunlit_hours([x, y, z], s.latitude, doy, s.north_deg, 5.0);
            (Some((lit, free, occ.len())), None)
        }
        (_, None) => (None, Some("site_probe.bad_day")),
        _ => (None, Some("site_probe.need_latlon")),
    };
    ed.map.probe.answer = Some(Answer { nearest, sun, problem });
}

/// The fields of the window and the running download.
#[derive(Default)]
pub struct State {
    pub query: String,
    pub radius: f64,
    pub offline: bool,
    pub message: String,
    /// The services to ask, copied from the preferences before a start.
    pub services: MapServices,
    /// The measure and sun inputs of the window and their answer.
    pub probe: Probe,
    job: Option<Job>,
    last_search: Option<web_time::Instant>,
}

impl State {
    /// Stops the running search or download and forgets it; true when there was one.
    pub(crate) fn drop_job(&mut self) -> bool {
        self.job.take().inspect(|j| j.cancel.store(true, Ordering::SeqCst)).is_some()
    }
}

struct Job {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    done: usize,
    total: usize,
    what: String,
}

enum Msg {
    Progress(usize, usize, String),
    Done(Box<Loaded>),
    Failed(String),
}

struct Loaded {
    label: String,
    at: Place,
    terrain: Option<TopoSource>,
    geojson: Option<String>,
    /// The ground picture (GeoJSON of coloured cells).
    ground: Option<String>,
    /// Why there is no ground picture, for the person.
    note: String,
}

/// Why the ground picture is missing, for the person: offline by rule, by the settings, or the
/// error `e`.
fn no_picture(offline: bool, services: &MapServices, e: &str) -> String {
    if let Err(key) = services.tiles() {
        crate::tr(key, &[])
    } else if offline {
        crate::tr("site_map.no_ground_offline", &[])
    } else {
        crate::tr("site_map.no_ground", &[("e", e)])
    }
}

impl State {
    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    /// (done, total, what) of the running download.
    pub fn progress(&self) -> Option<(usize, usize, &str)> {
        self.job.as_ref().map(|j| (j.done, j.total, j.what.as_str()))
    }

    /// The address service is asked at most once a second, and only on a press of the button.
    pub fn search_allowed(&mut self) -> bool {
        let now = web_time::Instant::now();
        if self.last_search.is_some_and(|t| now.duration_since(t).as_secs_f64() < 1.1) {
            return false;
        }
        self.last_search = Some(now);
        true
    }

    pub fn stop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// "lat, lon" typed as numbers, or None when it is an address.
pub fn parse_coordinates(q: &str) -> Option<(f64, f64)> {
    let t = q.trim();
    // `;` or `, ` separate the two numbers (a comma may be a decimal mark); a lone comma or a blank do too
    let (a, b) = t
        .split_once(';')
        .or_else(|| t.split_once(", "))
        .or_else(|| if t.matches(',').count() == 1 { t.split_once(',') } else { None })
        .or_else(|| t.split_once(char::is_whitespace))?;
    // num-lint: a typed place is read here with both decimal marks and refused when it is no coordinate
    let num = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
    let (lat, lon) = (num(a)?, num(b)?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// Coordinates of the project's base point on the globe, when it has them.
fn project_place(ed: &Editor) -> Option<(f64, f64)> {
    let s = ed.model.site().ok()?;
    (s.latitude != 0.0 || s.longitude != 0.0).then_some((s.latitude, s.longitude))
}

#[cfg(not(target_arch = "wasm32"))]
mod net {
    use super::*;

    pub struct Http {
        agent: ureq::Agent,
    }

    impl Http {
        pub fn new() -> Result<Http, String> {
            let tls = native_tls::TlsConnector::new().map_err(|e| format!("tls: {e}"))?;
            let agent = ureq::AgentBuilder::new()
                .tls_connector(Arc::new(tls))
                .timeout(std::time::Duration::from_secs(60))
                .timeout_connect(std::time::Duration::from_secs(15))
                .https_only(true)
                .user_agent(web::USER_AGENT)
                .build();
            Ok(Http { agent })
        }

        fn read(r: ureq::Response) -> Result<Vec<u8>, String> {
            let mut v = vec![];
            r.into_reader().take(MAX_BODY + 1).read_to_end(&mut v).map_err(|e| e.to_string())?;
            if v.len() as u64 > MAX_BODY {
                return Err("answer too large".into());
            }
            Ok(v)
        }

        /// One request ([`Self::answer`]) and the bytes of its answer.
        fn send(&self, url: &str, call: &dyn Fn() -> Result<ureq::Response, ureq::Error>) -> Result<Vec<u8>, String> {
            Self::read(self.answer(url, call)?)
        }

        /// At most once a second to its host; a 429 or 503 is waited out as the service asks
        /// (`Retry-After`, up to `MAX_RETRY_WAIT_S`) and tried once more, then given up.
        fn answer(&self, url: &str, call: &dyn Fn() -> Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, String> {
            for attempt in 0..2 {
                let wait = web::pace(url);
                if wait > 0.0 {
                    std::thread::sleep(std::time::Duration::from_secs_f64(wait.min(web::MAX_RETRY_WAIT_S)));
                }
                match call() {
                    Ok(r) => return Ok(r),
                    Err(ureq::Error::Status(code @ (429 | 503), r)) => {
                        let secs = web::held_back(url, r.header("Retry-After"));
                        if attempt == 1 || secs > web::MAX_RETRY_WAIT_S {
                            return Err(format!("{}: busy (HTTP {code}), try again in {secs:.0} s", web::host_of(url)));
                        }
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err("request failed".into())
        }

        pub fn search(&self, base: &str, q: &str) -> Result<Vec<u8>, String> {
            self.get(&MapServices::search_request(base, q))
        }
    }

    impl Fetch for Http {
        fn get_large(&self, url: &str, expected: u64, run: &Run) -> Result<Vec<u8>, String> {
            let call = self.agent.get(url).timeout(std::time::Duration::from_secs(1800)).call();
            let mut body = call.map_err(|e| e.to_string())?.into_reader().take(MAX_BODY + 1);
            let (mut v, mut buf) = (vec![], vec![0_u8; 64 * 1024]);
            loop {
                if run.cancel.load(Ordering::Relaxed) {
                    return Err("cancelled".into());
                }
                let n = body.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                v.extend_from_slice(&buf[..n]);
                (run.progress)(v.len() / 1000, (expected / 1000) as usize, "");
            }
            if v.len() as u64 > MAX_BODY {
                return Err("answer too large".into());
            }
            Ok(v)
        }
        fn get(&self, url: &str) -> Result<Vec<u8>, String> {
            self.send(url, &|| self.agent.get(url).call())
        }
        fn get_tile(&self, url: &str, kept: &web::Validators) -> Result<web::TileReply, String> {
            let r = self.answer(url, &|| {
                let mut q = self.agent.get(url);
                for (k, v) in [("If-None-Match", &kept.etag), ("If-Modified-Since", &kept.last_modified)] {
                    if let Some(v) = v {
                        q = q.set(k, v);
                    }
                }
                q.call()
            })?;
            let h = |k: &str| r.header(k).map(String::from);
            let heads = web::CacheHeaders {
                cache_control: h("Cache-Control"),
                expires: h("Expires"),
                date: h("Date"),
                age: h("Age"),
                validators: web::Validators { etag: h("ETag"), last_modified: h("Last-Modified") },
            };
            Ok(if r.status() == 304 { web::TileReply::Same(heads) } else { web::TileReply::New(Self::read(r)?, heads) })
        }
        fn post(&self, url: &str, body: &str) -> Result<Vec<u8>, String> {
            self.send(url, &|| self.agent.post(url).send_form(&[("data", body)]))
        }
    }
}

/// Position of an address: the first hit of the search service, kept in the cache.
fn geocode(h: &dyn Fn(&str) -> Result<Vec<u8>, String>, cache: &Cache, q: &str, offline: bool) -> Result<(f64, f64, String), String> {
    let key = format!("nominatim:{}", q.trim().to_lowercase());
    let bytes = match cache.read(&key) {
        Some(b) => b,
        None if offline => return Err("the address is not in the cache and the network is off".into()),
        None => {
            let b = h(q)?;
            cache.write(&key, &b)?;
            b
        }
    };
    parse_geocode(&bytes, q)
}

/// The first hit of an address search answer: latitude, longitude, name.
fn parse_geocode(bytes: &[u8], q: &str) -> Result<(f64, f64, String), String> {
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("address search: {e}"))?;
    let hit = v.get(0).ok_or("no place found for this address")?;
    // num-lint: numbers of the search service's JSON answer, not typed text
    let num = |k: &str| hit[k].as_str().and_then(|s| s.parse::<f64>().ok()).ok_or("address search: no position");
    Ok((num("lat")?, num("lon")?, hit["display_name"].as_str().unwrap_or(q).to_string()))
}

/// The network client for a grid download.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn http() -> Result<impl Fetch, String> {
    net::Http::new()
}

/// Stands where no request may be made.
pub(crate) struct NoNet;

impl Fetch for NoNet {
    fn get(&self, _: &str) -> Result<Vec<u8>, String> {
        Err("the network is off".into())
    }
    fn post(&self, _: &str, _: &str) -> Result<Vec<u8>, String> {
        Err("the network is off".into())
    }
}

/// The answers of another search service are kept apart.
fn search_cache(cache: &Cache, base: &str) -> Cache {
    if base == SEARCH_URL {
        return Cache { dir: cache.dir.clone() };
    }
    let name: String = base.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(100).collect();
    Cache { dir: cache.dir.join(name) }
}

fn cache_dir() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("map_cache"))
}

/// The search service to ask. Turned off, it is still good for answers already on the disk.
fn search_base(services: &MapServices, offline: bool) -> Result<&str, &'static str> {
    match services.search() {
        Err("site_map.search_off") if offline => Ok(SEARCH_URL),
        r => r,
    }
}

/// Starts the download for the typed address or coordinates (else the project's position).
#[cfg(not(target_arch = "wasm32"))]
pub fn start(ed: &mut Editor) -> Result<(), String> {
    if ed.map.job.is_some() {
        return Ok(());
    }
    let q = ed.map.query.trim().to_string();
    let typed = parse_coordinates(&q);
    if q.is_empty() && project_place(ed).is_none() {
        return Err("need_place".into());
    }
    let project = project_place(ed);
    let services = ed.map.services.clone();
    if typed.is_none() && !q.is_empty() {
        search_base(&services, ed.map.offline)?;
        if !ed.map.search_allowed() {
            return Err("wait".into());
        }
    }
    let radius = if ed.map.radius >= 1.0 { ed.map.radius.min(5_000.0) } else { DEFAULT_RADIUS };
    let offline = ed.map.offline;
    let cache = Cache { dir: cache_dir().ok_or("no folder for the cache")? };
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let tx2 = tx.clone();
    let spawned = crate::jobs::spawn_guarded(
        "site-map",
        move || {
            let r = work(&q, typed, project, radius, offline, &services, &cache, &flag, &tx);
            let _ = tx.send(match r {
                Ok(l) => Msg::Done(Box::new(l)),
                Err(e) => Msg::Failed(e),
            });
        },
        move |m| {
            let _ = tx2.send(Msg::Failed(m));
        },
    );
    if let Err(e) = spawned {
        return Err(e.to_string());
    }
    ed.map.message.clear();
    ed.map.job = Some(Job { rx, cancel, done: 0, total: 1, what: String::new() });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub fn start(ed: &mut Editor) -> Result<(), String> {
    if ed.map.job.is_some() {
        return Ok(());
    }
    let q = ed.map.query.trim().to_string();
    let typed = parse_coordinates(&q);
    let project = project_place(ed);
    if q.is_empty() && project.is_none() {
        return Err("need_place".into());
    }
    let services = ed.map.services.clone();
    if typed.is_none() && !q.is_empty() {
        search_base(&services, ed.map.offline)?;
        if !ed.map.search_allowed() {
            return Err("wait".into());
        }
    }
    let radius = if ed.map.radius >= 1.0 { ed.map.radius.min(5_000.0) } else { DEFAULT_RADIUS };
    let offline = ed.map.offline;
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let r = work_web(&q, typed, project, radius, offline, &services, &flag, &tx).await;
        let _ = tx.send(match r {
            Ok(l) => Msg::Done(Box::new(l)),
            Err(e) => Msg::Failed(e),
        });
    });
    ed.map.message.clear();
    ed.map.job = Some(Job { rx, cancel, done: 0, total: 1, what: String::new() });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
async fn work_web(
    q: &str,
    typed: Option<(f64, f64)>,
    project: Option<(f64, f64)>,
    radius: f64,
    offline: bool,
    services: &MapServices,
    cancel: &AtomicBool,
    tx: &std::sync::mpsc::Sender<Msg>,
) -> Result<Loaded, String> {
    use crate::site_map_web::get;
    let stop = || if cancel.load(Ordering::Relaxed) { Err("cancelled".to_string()) } else { Ok(()) };
    let (lat, lon, label) = match (typed, q.is_empty()) {
        (Some((a, o)), _) => (a, o, format!("{a:.5}, {o:.5}")),
        (None, false) => {
            let url = MapServices::search_request(search_base(services, offline)?, q);
            parse_geocode(&get(&url, None, offline).await?, q)?
        }
        (None, true) => {
            let (a, o) = project.ok_or("need_place")?;
            (a, o, format!("{a:.5}, {o:.5}"))
        }
    };
    let at = Place { lon, lat, radius_m: radius };
    let plan = web::terrain_plan(at)?;
    let mut tiles = vec![];
    for i in 0..plan.tiles.len() {
        stop()?;
        let _ = tx.send(Msg::Progress(i, plan.tiles.len(), "elevation".into()));
        tiles.push(get(&plan.url(i), None, offline).await?);
    }
    let progress = |d: usize, t: usize, w: &str| {
        let _ = tx.send(Msg::Progress(d, t, w.to_string()));
    };
    let run = Run { cancel, progress: &progress };
    let terrain = web::build_terrain(at, 40_000, &plan, &mut |i| Ok(tiles[i].clone()), &run)?;
    stop()?;
    let _ = tx.send(Msg::Progress(0, 1, "map features".into()));
    let q = web::overpass_query(lon, lat, radius.min(5_000.0));
    let answer = get(web::OVERPASS.url, Some(&q), offline).await?;
    let geojson = web::overpass_to_geojson(&answer)?;
    let near = Place { radius_m: radius.min(5_000.0), ..at };
    let (ground, note) = match ground_web(near, offline, services, &run).await {
        Ok(g) => (Some(g), String::new()),
        Err(e) => (None, no_picture(offline, services, &e)),
    };
    stop()?;
    Ok(Loaded { label, at, terrain: Some(terrain), geojson: Some(geojson), ground, note })
}

/// The ground picture in the browser: the tiles, then the coloured cells.
#[cfg(target_arch = "wasm32")]
async fn ground_web(at: Place, offline: bool, services: &MapServices, run: &Run<'_>) -> Result<String, String> {
    let p = web::TerrainPlan { template: services.tiles()?.into(), ..web::imagery_plan(at)? };
    let mut imgs = vec![];
    for i in 0..p.tiles.len() {
        if run.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        imgs.push(crate::site_map_web::get_tile(&p.url(i), offline).await?);
    }
    web::build_drape(at, &p, &mut |i| Ok(imgs[i].clone()), run)
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn work(
    q: &str,
    typed: Option<(f64, f64)>,
    project: Option<(f64, f64)>,
    radius: f64,
    offline: bool,
    services: &MapServices,
    cache: &Cache,
    cancel: &AtomicBool,
    tx: &std::sync::mpsc::Sender<Msg>,
) -> Result<Loaded, String> {
    let http = net::Http::new()?;
    let (lat, lon, label) = match (typed, q.is_empty()) {
        (Some((a, o)), _) => (a, o, format!("{a:.5}, {o:.5}")),
        (None, false) => {
            let base = search_base(services, offline)?;
            geocode(&|s| http.search(base, s), &search_cache(cache, base), q, offline)?
        }
        (None, true) => {
            let (a, o) = project.ok_or("need_place")?;
            (a, o, format!("{a:.5}, {o:.5}"))
        }
    };
    let progress = |d: usize, t: usize, w: &str| {
        let _ = tx.send(Msg::Progress(d, t, w.to_string()));
    };
    let run = Run { cancel, progress: &progress };
    let net = Net { fetch: &http, cache: Some(cache), offline };
    let at = Place { lon, lat, radius_m: radius };
    let terrain = web::load_terrain(net, at, 40_000, &run)?;
    let near = Place { radius_m: radius.min(5_000.0), ..at };
    let geojson = web::features_geojson(net, near, &run)?;
    let drape = services.tiles().map_err(String::from).and_then(|t| web::load_drape(net, near, t, &run));
    let (ground, note) = match drape {
        Ok(g) => (Some(g), String::new()),
        Err(e) if cancel.load(Ordering::Relaxed) => return Err(e),
        Err(e) => (None, no_picture(offline, services, &e)),
    };
    Ok(Loaded { label, at, terrain: Some(terrain), geojson: Some(geojson), ground, note })
}

/// Takes what the download reports; when it is done, writes terrain and features into the
/// project. Returns true while a download runs (the window keeps repainting).
pub fn poll(ed: &mut Editor) -> bool {
    let mut finished = None;
    if let Some(j) = &mut ed.map.job {
        while let Ok(m) = j.rx.try_recv() {
            match m {
                Msg::Progress(d, t, w) => (j.done, j.total, j.what) = (d, t, w),
                m @ (Msg::Done(_) | Msg::Failed(_)) => finished = Some(m),
            }
        }
    }
    let Some(m) = finished else { return ed.map.job.is_some() };
    ed.map.job = None;
    ed.map.message = match m {
        Msg::Failed(e) => e,
        Msg::Done(l) => apply(ed, *l),
        Msg::Progress(..) => String::new(),
    };
    false
}

/// A made-up place for the screenshots and the checks of the window, with no network: a hill
/// with a road and a pond as the ground picture, the invented streets of the demo answer.
pub fn demo_load(ed: &mut Editor) -> Result<String, String> {
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 160.0 };
    let (cancel, progress) = (AtomicBool::new(false), |_: usize, _: usize, _: &str| {});
    let run = Run { cancel: &cancel, progress: &progress };
    // global pixel of tile `i`: the picture is one surface across tiles
    let (tp, ip) = (web::terrain_plan(at)?, web::imagery_plan(at)?);
    let (cx, cy) = web::tile_pos(at.lon, at.lat, tp.zoom);
    let mp = ip_m_per_px(at.lat, tp.zoom);
    let hill = |plan: &web::TerrainPlan, i: usize, x: usize, y: usize| {
        let (tx, ty) = plan.tiles[i];
        let (dx, dy) = ((f64::from(tx) + x as f64 / 256.0 - cx) * 256.0 * mp, (f64::from(ty) + y as f64 / 256.0 - cy) * 256.0 * mp);
        520.0 + 0.04 * dx + 0.02 * dy + 14.0 * (-(dx * dx + dy * dy) / (2.0 * 70.0 * 70.0)).exp()
    };
    let terrain = web::build_terrain(at, 4_000, &tp, &mut |i| Ok(web::encode_terrarium(&|x, y| hill(&tp, i, x, y))), &run)?;
    let (ix, iy) = web::tile_pos(at.lon, at.lat, ip.zoom);
    let picture = |i: usize, x: usize, y: usize| -> [u8; 3] {
        let (tx, ty) = ip.tiles[i];
        let (u, v) = ((f64::from(tx) + x as f64 / 256.0 - ix) * 256.0, (f64::from(ty) + y as f64 / 256.0 - iy) * 256.0);
        let m = ip_m_per_px(at.lat, ip.zoom);
        let (e, n) = (u * m, -v * m);
        if n.abs() < 4.0 {
            [190, 190, 190]
        } else if (e + 126.0).powi(2) + (n - 55.0).powi(2) < 16.0f64.powi(2) {
            [140, 180, 230]
        } else {
            [170, 210, 150]
        }
    };
    let ground = web::build_drape(at, &ip, &mut |i| Ok(web::encode_png(&|x, y| picture(i, x, y))), &run)?;
    let answer = include_str!("../../io/src/site/samples/overpass_demo.json");
    let geojson = web::overpass_to_geojson(answer.as_bytes())?;
    let note = apply(ed, Loaded { label: "demo".into(), at, terrain: Some(terrain), geojson: Some(geojson), ground: Some(ground), note: String::new() });
    ed.map.probe.at = crate::site_ctx::middle(ed).unwrap_or([0.0, 0.0]);
    ed.map.probe.height = 1.5;
    // the shortest day shows the shadows of the neighbours
    (ed.map.probe.month, ed.map.probe.day) = (12.0, 21.0);
    probe(ed);
    Ok(note)
}

/// Metres a pixel of a 256-pixel tile covers at a latitude and zoom.
fn ip_m_per_px(lat: f64, zoom: u32) -> f64 {
    156_543.033_9 * lat.to_radians().cos() / f64::from(1u32 << zoom)
}

/// The downloaded ground comes in the UTM zone of the place; the project may use another system.
fn ground_in_project(m: &ddc_model::Model, at: Place, src: &mut TopoSource) -> Result<(), String> {
    ground_with(m, at, src, crate::crs_ui::ensure)
}

fn ground_with(m: &ddc_model::Model, at: Place, src: &mut TopoSource, read_grids: impl Fn(&str)) -> Result<(), String> {
    let code = m.site().map_err(|e| e.to_string())?.crs_code;
    if code.trim().is_empty() {
        return Ok(());
    }
    let (utm, _) = ddc_model::suggest_utm(at.lat, at.lon).ok_or("no UTM zone for this place")?;
    // a national system needs its downloaded datum grid read before it resolves
    read_grids(&code);
    let (from, to) = (crs::Crs::from_code(&utm)?, crs::Crs::resolve(&code)?);
    for p in &mut src.points {
        (p.0, p.1) = crs::convert(&from, &to, p.0, p.1)?;
    }
    Ok(())
}

fn apply(ed: &mut Editor, l: Loaded) -> String {
    if let Some(mut src) = l.terrain {
        if let Err(e) = ground_in_project(&ed.model, l.at, &mut src) {
            return e;
        }
        crate::topo::import_source(ed, &format!("{} {}", crate::site_ctx::MAP_TERRAIN, l.label), src);
    }
    if let Some(gj) = l.ground {
        let o = ddc_io::site::import::Options { kind: Some(ddc_io::site::Kind::Other), name: Some(format!("{} ground", l.label)), ..Default::default() };
        let file = format!("{}-ground.geojson", crate::site_ctx::MAP_SOURCE);
        let _ = crate::site_ctx::import_bytes(ed, gj.as_bytes(), &file, &o);
    }
    if let Some(gj) = l.geojson {
        let o = ddc_io::site::import::Options { default_height: Some(6.0), name: Some(l.label.clone()), ..Default::default() };
        let file = format!("{}.geojson", crate::site_ctx::MAP_SOURCE);
        let m = crate::site_ctx::import_bytes(ed, gj.as_bytes(), &file, &o).unwrap_or_else(|e| e);
        return if l.note.is_empty() { m } else { format!("{m}\n{}", l.note) };
    }
    l.note
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_of_a_replaced_project_is_dropped() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        ed.map.job = Some(Job { rx, cancel: cancel.clone(), done: 0, total: 1, what: String::new() });
        let other = Editor::new_in_memory().unwrap().model.to_bytes().unwrap();
        ed.replace_model(ddc_model::Model::from_bytes(&other).unwrap()).unwrap();
        assert!(cancel.load(Ordering::SeqCst), "the download is told to stop");
        assert!(tx.send(Msg::Failed("late".into())).is_err(), "nobody takes the old result");
        assert!(!poll(&mut ed));
        assert_eq!(ed.status, Some(crate::tr("job.stale", &[])));
    }

    #[test]
    fn the_downloaded_ground_follows_the_coordinate_system_of_the_project() {
        let at = Place { lon: 11.576, lat: 48.137, radius_m: 160.0 };
        let mut ed = Editor::new_in_memory().unwrap();
        let there = (691_600.0, 5_334_800.0, 500.0);
        let mut src = TopoSource { points: vec![there], ..Default::default() };
        ground_in_project(&ed.model, at, &mut src).unwrap();
        assert_eq!(src.points[0], there, "no system of its own: as downloaded");
        let code = Some("EPSG:32633".to_string());
        ed.model.edit_georef(&ddc_model::GeoEdit { crs_code: code, ..Default::default() }).unwrap();
        ground_in_project(&ed.model, at, &mut src).unwrap();
        let (from, to) = (crs::Crs::from_code("EPSG:32632").unwrap(), crs::Crs::from_code("EPSG:32633").unwrap());
        let (x, y) = crs::convert(&from, &to, there.0, there.1).unwrap();
        assert!((src.points[0].0 - x).abs() < 1e-6 && (src.points[0].1 - y).abs() < 1e-6 && x < 300_000.0);
    }

    #[test]
    fn the_datum_grids_are_read_before_the_system_is_resolved() {
        use ddc_io::site::national;
        // a system no other test uses; a stand-in reader, the published grid files cannot be made here
        let sys = (national::systems().iter().rev())
            .find(|s| s.needs_grid_for_positions() && !s.code.contains('+') && national::installed(s).is_none())
            .unwrap();
        let at = Place { lon: 11.576, lat: 48.137, radius_m: 160.0 };
        let mut ed = Editor::new_in_memory().unwrap();
        let code = Some(sys.code.to_string());
        ed.model.edit_georef(&ddc_model::GeoEdit { crs_code: code, ..Default::default() }).unwrap();
        let mut src = TopoSource::default();
        assert!(ground_with(&ed.model, at, &mut src, |_| {}).is_err());
        ground_with(&ed.model, at, &mut src, |_| national::install(sys, Arc::default())).unwrap();
    }

    #[test]
    fn coordinates_are_told_from_addresses() {
        assert_eq!(parse_coordinates("48.137, 11.576"), Some((48.137, 11.576)));
        assert_eq!(parse_coordinates("48.137 11.576"), Some((48.137, 11.576)));
        assert_eq!(parse_coordinates("-33,9; 151,2"), Some((-33.9, 151.2)));
        assert_eq!(parse_coordinates("95, 10"), None);
        assert_eq!(parse_coordinates("10, 200"), None);
        assert_eq!(parse_coordinates("Marienplatz 1, Munich"), None);
        assert_eq!(parse_coordinates(""), None);
    }

    #[test]
    fn an_address_is_found_once_and_then_read_from_the_cache() {
        let dir = std::env::temp_dir().join(format!("ddc-geocode-{}", std::process::id()));
        let cache = Cache { dir };
        let calls = std::cell::Cell::new(0);
        let answer = br#"[{"lat":"48.1374","lon":"11.5755","display_name":"Marienplatz"}]"#.to_vec();
        let fetch = |_: &str| {
            calls.set(calls.get() + 1);
            Ok(answer.clone())
        };
        let (lat, lon, name) = geocode(&fetch, &cache, "Marienplatz", false).unwrap();
        assert_eq!((lat, lon, name.as_str()), (48.1374, 11.5755, "Marienplatz"));
        geocode(&fetch, &cache, " marienplatz ", true).unwrap();
        assert_eq!(calls.get(), 1);
        assert!(geocode(&fetch, &cache, "elsewhere", true).unwrap_err().contains("network is off"));
        let empty = |_: &str| Ok(b"[]".to_vec());
        assert!(geocode(&empty, &cache, "nowhere", false).unwrap_err().contains("no place"));
    }

    /// "Use saved data only" with everything saved, the map tiles too: ground and neighbours come
    /// from the disk, the tile picture does not, and the message says so.
    #[test]
    fn saved_data_only_leaves_the_tile_picture_out_and_says_so() {
        crate::editor::ops_run::set_thread_exec(Some(Arc::new(crate::ops_exec::ModelExec)));
        let dir = std::env::temp_dir().join(format!("ddc-map-offline-{}", std::process::id()));
        let cache = Cache { dir: dir.clone() };
        let at = Place { lon: 11.576, lat: 48.137, radius_m: 160.0 };
        let (tp, ip) = (web::terrain_plan(at).unwrap(), web::imagery_plan(at).unwrap());
        for i in 0..tp.tiles.len() {
            cache.write(&tp.url(i), &web::encode_terrarium(&|x, _| 500.0 + x as f64 * 0.01)).unwrap();
        }
        for i in 0..ip.tiles.len() {
            cache.write(&ip.url(i), &web::encode_png(&|_, _| [170, 210, 150])).unwrap();
        }
        let q = web::overpass_query(at.lon, at.lat, at.radius_m);
        cache.write(&format!("{}\n{q}", web::OVERPASS.url), include_bytes!("../../io/src/site/samples/overpass_demo.json")).unwrap();
        let (tx, _rx) = channel();
        let l = work("", Some((at.lat, at.lon)), None, at.radius_m, true, &MapServices::default(), &cache, &AtomicBool::new(false), &tx).unwrap();
        assert!(l.terrain.is_some() && l.geojson.is_some(), "saved ground and neighbours still load");
        assert!(l.ground.is_none(), "map tiles are not used offline");
        let note = crate::tr("site_map.no_ground_offline", &[]);
        assert!(note != "site_map.no_ground_offline" && l.note == note);
        let mut ed = Editor::new_in_memory().unwrap();
        assert!(apply(&mut ed, l).ends_with(&note));
        assert!(ed.model.site_layers().unwrap().iter().all(|s| !s.source.contains("ground")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_services_are_those_of_the_settings_or_none() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.map.query = "Marienplatz 1, Munich".into();
        ed.map.services.search_on = false;
        assert_eq!(start(&mut ed).unwrap_err(), "site_map.search_off");
        ed.map.services = MapServices { search_url: "http://plain.example".into(), ..MapServices::default() };
        assert_eq!(start(&mut ed).unwrap_err(), "site_map.bad_search");
        assert!(!ed.map.running());
        // answers of another service are not mixed with those of the built-in one
        let c = Cache { dir: "cache".into() };
        assert_eq!(search_cache(&c, SEARCH_URL).dir, c.dir);
        assert_ne!(search_cache(&c, "https://geo.example/search").dir, c.dir);
        // the picture turned off says so, online too
        let off = MapServices { tiles_on: false, ..MapServices::default() };
        assert_eq!(no_picture(false, &off, "x"), crate::tr("site_map.tiles_off", &[]));
        assert!(no_picture(false, &MapServices::default(), "no route").contains("no route"));
    }
}
