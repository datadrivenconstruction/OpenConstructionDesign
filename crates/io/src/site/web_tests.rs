// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Map loading with a fake network: tiles, elevation, cache, cancel, Overpass features.

use super::web::*;
use super::Kind;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn png_rgb(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, 256, 256);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[[r, g, b]; 256 * 256].concat()).unwrap();
    drop(w);
    out
}

struct Fake {
    tile: Vec<u8>,
    answer: Vec<u8>,
    calls: AtomicUsize,
}

impl Fetch for Fake {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if url.contains("/terrarium/") { Ok(self.tile.clone()) } else { Err(format!("no {url}")) }
    }
    fn post(&self, _: &str, body: &str) -> Result<Vec<u8>, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(body.contains("around:"));
        Ok(self.answer.clone())
    }
}

fn near(a: f64, b: f64, t: f64) -> bool {
    (a - b).abs() <= t
}

#[test]
fn tile_arithmetic_is_the_slippy_map_scheme() {
    let (x, y) = tile_pos(0.0, 0.0, 1);
    assert!(near(x, 1.0, 1e-12) && near(y, 1.0, 1e-12));
    let (x, y) = tile_pos(-180.0, 85.0511, 3);
    assert!(near(x, 0.0, 1e-9) && near(y, 0.0, 1e-3));
    for (lon, lat, z) in [(11.576, 48.137, 15), (-74.0, 40.7, 12), (151.2, -33.9, 17)] {
        let (x, y) = tile_pos(lon, lat, z);
        let (l2, a2) = tile_lonlat(x, y, z);
        assert!(near(l2, lon, 1e-9) && near(a2, lat, 1e-9));
    }
    assert_eq!(url_of(&OSM_TILES, 3, 4, 5), "https://tile.openstreetmap.org/3/4/5.png");
    // a 1 km square at zoom 16 (tiles of about 410 m at this latitude) is 3 to 4 tiles each way
    let n = tiles_for(11.576, 48.137, 500.0, 16).len();
    assert!((9..=16).contains(&n), "{n}");
    assert!(tiles_for(11.576, 48.137, 500.0, 18).len() > n);
    // the zoom is the finest that stays within the budget
    let z = zoom_for(11.576, 48.137, 2000.0, 15, 16);
    assert!(tiles_for(11.576, 48.137, 2000.0, z).len() <= 16 && (z == 15 || tiles_for(11.576, 48.137, 2000.0, z + 1).len() > 16));
    // the date line and the poles do not run out of the grid
    assert!(tiles_for(179.999, 0.0, 5000.0, 10).iter().all(|t| t.0 < 1024));
    assert!(!tiles_for(0.0, 85.0, 5000.0, 4).is_empty());
}

#[test]
fn text_is_encoded_for_a_query() {
    assert_eq!(percent_encode("Marienplatz 1, M\u{fc}nchen"), "Marienplatz%201%2C%20M%C3%BCnchen");
    assert_eq!(percent_encode("a-b_c.d~e"), "a-b_c.d~e");
    assert_eq!(percent_encode(""), "");
}

#[test]
fn the_plan_names_the_tiles_and_a_build_uses_their_bytes() {
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 300.0 };
    let plan = terrain_plan(at).unwrap();
    assert_eq!(plan.tiles, tiles_for(11.576, 48.137, 300.0, plan.zoom));
    assert!(plan.url(0).starts_with("https://s3.amazonaws.com/elevation-tiles-prod/terrarium/"));
    assert!(terrain_plan(Place { radius_m: 0.0, ..at }).is_err());
    let tile = png_rgb(128, 7, 0);
    let (cancel, progress) = run_ok();
    let s = build_terrain(at, 4_000, &plan, &mut |_| Ok(tile.clone()), &Run { cancel: &cancel, progress: &progress }).unwrap();
    assert!(s.points.iter().all(|p| near(p.2, 7.0, 1e-4)));
    let e = build_terrain(at, 4_000, &plan, &mut |_| Err("lost".into()), &Run { cancel: &cancel, progress: &progress });
    assert_eq!(e.unwrap_err(), "lost");
    assert_eq!(key_hash("a").len(), 64);
}

#[test]
fn attribution_is_named_once() {
    assert_eq!(attribution(&[&OSM_TILES, &OVERPASS]), "\u{a9} OpenStreetMap contributors");
    assert!(attribution(&[&OSM_TILES, &TERRARIUM]).contains(" | "));
}

#[test]
fn terrarium_pixels_decode_to_metres() {
    // 128 * 256 + 123 + 128 / 256 - 32768 = 123.5
    let h = decode_terrarium(&png_rgb(128, 123, 128)).unwrap();
    assert_eq!(h.len(), 65_536);
    assert!(h.iter().all(|v| (*v - 123.5).abs() < 1e-4));
    let below = decode_terrarium(&png_rgb(127, 255, 0)).unwrap();
    assert!((below[0] + 1.0).abs() < 1e-4, "{}", below[0]);
    assert!(decode_terrarium(b"not a png").is_err());
}

fn run_ok() -> (AtomicBool, impl Fn(usize, usize, &str)) {
    (AtomicBool::new(false), |_, _, _| {})
}

#[test]
fn elevation_comes_from_tiles_once_and_then_from_the_cache() {
    let dir = std::env::temp_dir().join(format!("ddc-web-cache-{}", std::process::id()));
    let cache = Cache { dir };
    let f = Fake { tile: png_rgb(128, 100, 0), answer: vec![], calls: AtomicUsize::new(0) };
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 300.0 };
    let (cancel, progress) = run_ok();
    let run = Run { cancel: &cancel, progress: &progress };
    let net = Net { fetch: &f, cache: Some(&cache), offline: false };
    let s = load_terrain(net, at, 5_000, &run).unwrap();
    assert!(s.points.len() >= 3 && s.points.len() <= 5_000 * 4, "{}", s.points.len());
    assert!(s.points.iter().all(|p| near(p.2, 100.0, 1e-4)));
    // in the UTM zone of the place, within the radius of its centre
    let utm = super::crs::Crs::from_code("EPSG:32632").unwrap();
    let (cx, cy) = utm.from_lonlat(11.576, 48.137).unwrap();
    assert!(s.points.iter().all(|p| (p.0 - cx).hypot(p.1 - cy) <= 300.0 + 1e-6));
    let first = f.calls.load(Ordering::SeqCst);
    assert!(first >= 1);
    // again with the network off: the cache serves it
    let off = Net { fetch: &f, cache: Some(&cache), offline: true };
    let s2 = load_terrain(off, at, 5_000, &run).unwrap();
    assert_eq!(s2.points.len(), s.points.len());
    assert_eq!(f.calls.load(Ordering::SeqCst), first);
    // without a cache and offline there is nothing to show
    let none = Net { fetch: &f, cache: None, offline: true };
    assert!(load_terrain(none, at, 5_000, &run).unwrap_err().contains("network is off"));
}

#[test]
fn a_load_can_be_cancelled_and_reports_progress() {
    let f = Fake { tile: png_rgb(128, 0, 0), answer: vec![], calls: AtomicUsize::new(0) };
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 3000.0 };
    let net = Net { fetch: &f, cache: None, offline: false };
    let seen = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let progress = |d: usize, t: usize, _: &str| {
        assert!(d <= t);
        seen.fetch_add(1, Ordering::SeqCst);
    };
    load_terrain(net, at, 2_000, &Run { cancel: &cancel, progress: &progress }).unwrap();
    assert!(seen.load(Ordering::SeqCst) >= 2);
    let calls = f.calls.load(Ordering::SeqCst);
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(load_terrain(net, at, 2_000, &Run { cancel: &cancel, progress: &progress }).unwrap_err(), "cancelled");
    assert_eq!(f.calls.load(Ordering::SeqCst), calls, "nothing is fetched after the stop");
    for bad in [0.0, -5.0, 50_000.0, f64::NAN] {
        let a = Place { radius_m: bad, ..at };
        assert!(load_terrain(net, a, 100, &Run { cancel: &cancel, progress: &progress }).is_err());
    }
}

const OVERPASS_ANSWER: &str = r#"{"version":0.6,"elements":[
 {"type":"way","id":1,"tags":{"building":"yes","height":"12","name":"A"},"geometry":[
   {"lat":48.1370,"lon":11.5760},{"lat":48.1370,"lon":11.5762},{"lat":48.1371,"lon":11.5762},{"lat":48.1371,"lon":11.5760},{"lat":48.1370,"lon":11.5760}]},
 {"type":"way","id":2,"tags":{"highway":"residential","name":"Road"},"geometry":[{"lat":48.1368,"lon":11.5758},{"lat":48.1368,"lon":11.5770}]},
 {"type":"way","id":3,"tags":{"natural":"water"},"geometry":[
   {"lat":48.1375,"lon":11.5760},{"lat":48.1375,"lon":11.5764},{"lat":48.1377,"lon":11.5764},{"lat":48.1375,"lon":11.5760}]},
 {"type":"relation","id":4,"tags":{"type":"multipolygon","building":"yes","building:levels":"3"},"members":[
   {"type":"way","ref":10,"role":"outer","geometry":[{"lat":48.1380,"lon":11.5760},{"lat":48.1380,"lon":11.5770},{"lat":48.1385,"lon":11.5770}]},
   {"type":"way","ref":11,"role":"outer","geometry":[{"lat":48.1380,"lon":11.5760},{"lat":48.1385,"lon":11.5760},{"lat":48.1385,"lon":11.5770}]},
   {"type":"way","ref":12,"role":"inner","geometry":[{"lat":48.1382,"lon":11.5763},{"lat":48.1382,"lon":11.5765},{"lat":48.1383,"lon":11.5765},{"lat":48.1382,"lon":11.5763}]}]},
 {"type":"node","id":9,"lat":48.1,"lon":11.5}
]}"#;

#[test]
fn overpass_answer_becomes_buildings_roads_and_water() {
    let gj = overpass_to_geojson(OVERPASS_ANSWER.as_bytes()).unwrap();
    let p = super::parse_geojson(gj.as_bytes(), None, 3.0).unwrap();
    assert_eq!(p.items.len(), 4, "the bare node is left out");
    let by = |id: &str| p.items.iter().find(|i| i.id == id).unwrap();
    assert_eq!((by("way/1").kind, by("way/1").height), (Kind::Building, 12.0));
    assert_eq!(by("way/2").kind, Kind::Road);
    assert_eq!(by("way/3").kind, Kind::Water);
    // two outer pieces join into one ring; the inner ring is a hole; 3 levels of 3 m
    let r = p.items.iter().find(|i| i.id.starts_with("relation/4")).unwrap();
    assert_eq!((r.kind, r.height, r.rings.len()), (Kind::Building, 9.0, 2));
    assert!(r.rings[0].len() >= 4);
    assert!(overpass_to_geojson(b"{").is_err() && overpass_to_geojson(b"{}").is_err());
}

#[test]
fn features_load_through_the_cache_and_into_the_project_frame() {
    let f = Fake { tile: vec![], answer: OVERPASS_ANSWER.as_bytes().to_vec(), calls: AtomicUsize::new(0) };
    let dir = std::env::temp_dir().join(format!("ddc-web-feat-{}", std::process::id()));
    let cache = Cache { dir };
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 400.0 };
    let (cancel, progress) = run_ok();
    let run = Run { cancel: &cancel, progress: &progress };
    let p = load_features(Net { fetch: &f, cache: Some(&cache), offline: false }, at, &run).unwrap();
    assert_eq!(p.items.len(), 4);
    let q = load_features(Net { fetch: &f, cache: Some(&cache), offline: true }, at, &run).unwrap();
    assert_eq!(q.items.len(), 4);
    assert_eq!(f.calls.load(Ordering::SeqCst), 1);
    assert!(overpass_query(11.576, 48.137, 400.0).contains("around:400,48.137000,11.576000"));
    assert!(load_features(Net { fetch: &f, cache: None, offline: false }, Place { radius_m: 9_000.0, ..at }, &run).is_err());
}

/// A real tile (zoom 15, x 17609, y 10741: Berlin, about 13.458 E 52.556 N) recorded from the
/// public Terrain Tiles dataset; licence in DATA_LICENSES.md.
#[test]
fn a_recorded_real_elevation_tile_decodes_to_the_ground_of_berlin() {
    let bytes = include_bytes!("samples/terrarium_15_17609_10741.png");
    let h = decode_terrarium(bytes).unwrap();
    let (lo, hi) = h.iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
    let mean = h.iter().map(|v| f64::from(*v)).sum::<f64>() / h.len() as f64;
    // the Berlin plain: 44 to 60 m above the sea, mean about 50.7 m
    assert!((44.0..44.5).contains(&lo) && (59.5..60.5).contains(&hi), "{lo} {hi}");
    assert!((mean - 50.714).abs() < 0.01, "{mean}");
    // the tile position of its own centre
    let (lon, lat) = tile_lonlat(17609.5, 10741.5, 15);
    let (x, y) = tile_pos(lon, lat, 15);
    assert!((x - 17609.5).abs() < 1e-9 && (y - 10741.5).abs() < 1e-9);
    assert!((lon - 13.46375).abs() < 0.0005 && (lat - 52.55298).abs() < 0.0005, "{lon} {lat}");
    // served from a fake network through the same path as a live load
    let f = Fake { tile: bytes.to_vec(), answer: vec![], calls: AtomicUsize::new(0) };
    let (cancel, progress) = run_ok();
    let at = Place { lon, lat, radius_m: 200.0 };
    let s = load_terrain(Net { fetch: &f, cache: None, offline: false }, at, 3_000, &Run { cancel: &cancel, progress: &progress }).unwrap();
    assert!(s.points.iter().all(|p| (43.0..61.0).contains(&p.2)));
}

#[test]
fn map_colours_are_laid_on_the_ground_as_runs_of_one_colour() {
    let at = Place { lon: 11.576, lat: 48.137, radius_m: 200.0 };
    let plan = imagery_plan(at).unwrap();
    assert!(plan.tiles.len() <= 16 && plan.url(0).starts_with("https://tile.openstreetmap.org/"));
    // one colour everywhere: one rectangle per row of cells
    let tile = png_rgb(200, 100, 50);
    let (cancel, progress) = run_ok();
    let run = Run { cancel: &cancel, progress: &progress };
    let gj = build_drape(at, &plan, &mut |_| Ok(tile.clone()), &run).unwrap();
    let p = super::parse_geojson(gj.as_bytes(), Some(Kind::Other), 3.0).unwrap();
    assert_eq!(p.crs.as_deref(), Some("EPSG:32632"));
    assert_eq!(p.items.len(), 48);
    assert!(p.items.iter().all(|i| i.props.get("ddc_ground").map(String::as_str) == Some("d07030")));
    // the cells lie inside the radius square around the place
    let utm = super::crs::Crs::from_code("EPSG:32632").unwrap();
    let (cx, cy) = utm.from_lonlat(11.576, 48.137).unwrap();
    for q in p.items.iter().flat_map(|i| i.rings[0].iter()) {
        assert!((q[0] - cx).abs() <= 200.0 + 1e-6 && (q[1] - cy).abs() <= 200.0 + 1e-6);
    }
    // and an area close to the disc: pi r^2 within the cell size
    let area: f64 = p.items.iter().map(|i| i.footprint_area()).sum();
    assert!((area - std::f64::consts::PI * 200.0 * 200.0).abs() < 0.08 * 125_664.0, "{area}");
    // a failed tile and a stop are reported
    assert_eq!(build_drape(at, &plan, &mut |_| Err("lost".into()), &run).unwrap_err(), "lost");
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(build_drape(at, &plan, &mut |_| Ok(tile.clone()), &run).unwrap_err(), "cancelled");
    assert!(imagery_plan(Place { radius_m: 9_000.0, ..at }).is_err());
}

#[test]
fn pictures_of_any_colour_type_read_as_rgb() {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, 2, 1);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[1, 2, 3, 255, 4, 5, 6, 0]).unwrap();
    drop(w);
    let img = decode_rgb(&out).unwrap();
    assert_eq!((img.w, img.h, img.at(0, 0), img.at(1, 0)), (2, 1, [1, 2, 3], [4, 5, 6]));
    let mut g = vec![];
    let mut e = png::Encoder::new(&mut g, 1, 1);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[77]).unwrap();
    drop(w);
    assert_eq!(decode_rgb(&g).unwrap().at(0, 0), [77, 77, 77]);
    assert!(decode_rgb(b"nope").is_err());
}
