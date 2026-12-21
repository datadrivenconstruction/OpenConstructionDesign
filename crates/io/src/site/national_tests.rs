// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! National grids against the publishers' own reference results.
//!
//! Great Britain: the Ordnance Survey OSTN15/OSGM15 test files, 40 points each way, read with
//! the grid from the published developers pack (downloaded and checked by its SHA-256; the test
//! files are not copied into the repository). OS gives results to 1 mm; its NTv2 user guide
//! states agreement of implementations "at the 0.001 m level".
//! Switzerland: the worked example of swisstopo "Formulas and constants ..." section 7.1
//! (https://www.swisstopo.admin.ch/dam/en/sd-web/c46Fz-MHIc3u/refsys-EN.pdf), five EUREF points
//! computed with the service's own programs; heights through the published CHGeo2004 grid
//! (bilinear), whose model accuracy swisstopo states as 1-3 cm.

use super::crs::{Crs, GRS80};
use super::geodesy::{from_ecef, to_ecef, Helmert, ObliqueStereo, SwissObl};
use super::national::*;
use super::vgrid::*;
use super::web::{Cache, Fetch, Net, Run};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

const CH_GEOID: &str = include_str!("samples/geodesy/chgeo2004_etrs_excerpt.agr");

fn sys(code: &str) -> &'static National {
    by_code(code).unwrap()
}

fn rows(t: &str) -> Vec<Vec<String>> {
    t.lines().skip(1).filter(|l| !l.trim().is_empty()).map(|l| l.split(',').map(|s| s.trim().to_string()).collect()).collect()
}

fn f(s: &str) -> Option<f64> {
    // num-lint: numbers of a published test file
    s.parse::<f64>().ok()
}

/// The OS developers pack, downloaded once per test run and checked; its test files by name.
struct OsPack {
    grids: Grids,
    files: Vec<(String, String)>,
}

impl OsPack {
    fn file(&self, name: &str) -> &str {
        &self.files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{name} is not in the pack")).1
    }
}

fn os_pack() -> &'static OsPack {
    static P: std::sync::OnceLock<OsPack> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let s = sys("EPSG:27700");
        let src = s.sources()[0];
        let zip = fetch_source(Net { fetch: &Http, cache: None, offline: false }, src, &Run { cancel: &AtomicBool::new(false), progress: &|_, _, _| {} }).unwrap();
        let grids = read_grids(s, &|src| unpack(src, &zip)).unwrap();
        let mut files = vec![];
        for name in [
            "OSTN15_OSGM15_TestInput_ETRStoOSGB.txt",
            "OSTN15_OSGM15_TestOutput_ETRStoOSGB.txt",
            "OSTN15_OSGM15_TestInput_OSGBtoETRS.txt",
            "OSTN15_OSGM15_TestOutput_OSGBtoETRS.txt",
        ] {
            let one = Source { member: Box::leak(name.to_string().into_boxed_str()), ..*src };
            let b = unpack(&one, &zip).unwrap();
            files.push((name.to_string(), String::from_utf8_lossy(&b).replace('\r', "")));
        }
        OsPack { grids, files }
    })
}

/// Metres between two longitudes/latitudes (small distances).
fn metres(a: (f64, f64), b: (f64, f64)) -> f64 {
    let k = 6_371_000.0_f64.to_radians();
    ((a.0 - b.0) * k * b.1.to_radians().cos()).hypot((a.1 - b.1) * k)
}

fn uk_forward_errors(p: &OsPack) -> (usize, f64, f64) {
    let (s, g) = (sys("EPSG:27700"), &p.grids);
    let want: Vec<Vec<String>> = rows(p.file("OSTN15_OSGM15_TestOutput_ETRStoOSGB.txt"));
    let (mut n, mut en, mut hh) = (0, 0.0_f64, 0.0_f64);
    for r in rows(p.file("OSTN15_OSGM15_TestInput_ETRStoOSGB.txt")) {
        let w = want.iter().find(|w| w[0] == r[0]).unwrap();
        let (lat, lon, h) = (f(&r[1]).unwrap(), f(&r[2]).unwrap(), f(&r[3]).unwrap());
        let (e, nn, hgt) = forward(s, Some(g), lon, lat, Some(h)).unwrap_or_else(|e| panic!("{}: {e}", r[0]));
        en = en.max((e - f(&w[1]).unwrap()).abs()).max((nn - f(&w[2]).unwrap()).abs());
        if let Some(wh) = f(&w[3]) {
            hh = hh.max((hgt.unwrap() - wh).abs());
        }
        n += 1;
    }
    (n, en, hh)
}

#[test]
fn great_britain_matches_the_ordnance_survey_test_points_to_a_millimetre() {
    let (n, en, hh) = uk_forward_errors(os_pack());
    assert_eq!(n, 40);
    // the published results are rounded to 1 mm, so half a millimetre is the rounding itself
    assert!(en <= 0.0005, "easting/northing off by {en} m");
    assert!(hh <= 0.0005 + 1e-9, "ODN height off by {hh} m");
}

#[test]
fn great_britain_back_to_etrs89_matches_the_ordnance_survey_test_points() {
    let p = os_pack();
    let (s, g) = (sys("EPSG:27700"), &p.grids);
    // the result line of each point (the lines before it are OS's iteration steps)
    let want: Vec<Vec<String>> = rows(p.file("OSTN15_OSGM15_TestOutput_OSGBtoETRS.txt")).into_iter().filter(|w| w.get(1).is_some_and(|k| k == "RESULT")).collect();
    let (mut n, mut pos, mut hh) = (0, 0.0_f64, 0.0_f64);
    for r in rows(p.file("OSTN15_OSGM15_TestInput_OSGBtoETRS.txt")) {
        let Some(w) = want.iter().find(|w| w[0] == r[0]) else { continue };
        let (Some(wlat), Some(wlon)) = (f(&w[2]), f(&w[3])) else { continue };
        let (lon, lat, h) = inverse(s, Some(g), f(&r[1]).unwrap(), f(&r[2]).unwrap(), f(&r[3])).unwrap_or_else(|e| panic!("{}: {e}", r[0]));
        pos = pos.max(metres((lon, lat), (wlon, wlat)));
        if let (Some(h), Some(wh)) = (h, f(&w[4])) {
            hh = hh.max((h - wh).abs());
        }
        n += 1;
    }
    assert_eq!(n, 40);
    // the published way back is given to 1e-11 degrees and 0.1 mm
    assert!(pos <= 0.0001, "position off by {pos} m");
    assert!(hh <= 0.0001, "ellipsoidal height off by {hh} m");
}

#[test]
fn great_britain_outside_the_model_and_without_the_grid_is_refused() {
    let s = sys("EPSG:27700");
    let g = Grids { shift: os_pack().grids.shift.clone(), ..Default::default() };
    // west of the grid, out in the Atlantic
    assert!(forward(s, Some(&g), -20.0, 50.0, None).unwrap_err().contains("outside"));
    let e = forward(s, None, -1.3, 50.6, None).unwrap_err();
    assert!(e.contains("OSTN15") && e.contains("not downloaded"), "{e}");
    let e = Crs::from_code("EPSG:27700").unwrap_err();
    assert!(e.contains("OSTN15") && e.contains("download"), "{e}");
    let c = Crs::with_grids("EPSG:27700", Arc::new(g)).unwrap();
    let (x, y) = c.from_lonlat(-1.29782277240, 50.57563665000).unwrap();
    // TP04 of the OS test file
    assert!((x - 449_816.371).abs() <= 0.001 && (y - 75_335.861).abs() <= 0.001, "{x} {y}");
    let (lon, lat) = c.to_lonlat(x, y).unwrap();
    assert!(metres((lon, lat), (-1.29782277240, 50.57563665000)) < 1e-4);
}

#[test]
fn a_height_goes_with_the_position_between_two_systems() {
    let g = Arc::new(read_grids(sys("EPSG:2056"), &|_| Ok(CH_GEOID.as_bytes().to_vec())).unwrap());
    let (utm, lv, geo) = (Crs::from_code("EPSG:25832").unwrap(), Crs::with_grids("EPSG:2056", g).unwrap(), Crs::from_code("EPSG:4258").unwrap());
    let (_, lon, lat, h, e, n, hgt) = CH_POINTS[0];
    let (x, y, z) = super::crs::convert3(&geo, &utm, dms(lon), dms(lat), Some(h)).unwrap();
    assert_eq!(z, Some(h));
    let (a, b, c) = super::crs::convert3(&utm, &lv, x, y, z).unwrap();
    assert!((a - e).abs() <= 0.001 && (b - n).abs() <= 0.001 && (c.unwrap() - hgt).abs() <= 0.002, "{a} {b} {c:?}");
    let (x2, y2, z2) = super::crs::convert3(&lv, &utm, a, b, c).unwrap();
    assert!((x2 - x).abs() < 1e-4 && (y2 - y).abs() < 1e-4 && (z2.unwrap() - h).abs() < 1e-4);
    assert!(lv.hub() == "ETRS89" && utm.hub() == "ETRS89" && Crs::from_code("EPSG:32632").unwrap().hub() != "ETRS89");
}

/// Near the central meridian the published series and the exact projection are the same.
#[test]
fn the_published_series_agrees_with_the_exact_projection_near_the_central_meridian() {
    let Plane::TmSeries(p) = sys("EPSG:27700").plane else { panic!() };
    for (lon, lat) in [(-2.0, 49.0), (-1.0, 52.5), (-3.0, 58.0)] {
        let (a, b) = (p.forward(lon, lat).unwrap(), super::crs::tm_forward(&p.0, lon, lat).unwrap());
        assert!((a.0 - b.0).hypot(a.1 - b.1) < 1e-4, "{lon} {lat}: {a:?} {b:?}");
        assert!(metres(p.inverse(a.0, a.1).unwrap(), (lon, lat)) < 1e-4);
    }
    assert!(p.forward(100.0, 50.0).is_err());
}

/// swisstopo section 7.1: ETRS89 longitude, latitude (d, m, s), ellipsoidal height; LV95 E, N;
/// LHN95 height.
const CH_POINTS: [(&str, [f64; 3], [f64; 3], f64, f64, f64, f64); 5] = [
    ("Zimmerwald", [7.0, 27.0, 54.983506], [46.0, 52.0, 37.540562], 947.149, 2_602_030.740, 1_191_775.030, 897.906),
    ("Chrischona", [7.0, 40.0, 6.983077], [47.0, 34.0, 1.385301], 504.935, 2_617_306.920, 1_268_507.870, 455.915),
    ("Pfaender", [9.0, 47.0, 3.697723], [47.0, 30.0, 55.172797], 1089.372, 2_776_668.590, 1_265_372.250, 1042.528),
    ("La Givrine", [6.0, 6.0, 7.326361], [46.0, 27.0, 14.690021], 1258.274, 2_497_312.650, 1_145_626.140, 1207.473),
    ("Monte Generoso", [9.0, 1.0, 16.389053], [45.0, 55.0, 45.438020], 1685.027, 2_722_759.060, 1_087_648.190, 1636.794),
];

fn dms(d: [f64; 3]) -> f64 {
    d[0] + d[1] / 60.0 + d[2] / 3600.0
}

fn ch_check(g: &Grids) {
    let s = sys("EPSG:2056");
    let (mut en, mut hh, mut back, mut back_h) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (name, lon, lat, h, e, n, hgt) in CH_POINTS {
        let (lon, lat) = (dms(lon), dms(lat));
        let (x, y, hz) = forward(s, Some(g), lon, lat, Some(h)).unwrap_or_else(|e| panic!("{name}: {e}"));
        en = en.max((x - e).abs()).max((y - n).abs());
        hh = hh.max((hz.unwrap() - hgt).abs());
        let (blon, blat, bh) = inverse(s, Some(g), e, n, Some(hgt)).unwrap();
        back = back.max(metres((blon, blat), (lon, lat)));
        back_h = back_h.max((bh.unwrap() - h).abs());
    }
    assert!(en <= 0.001, "LV95 off by {en} m");
    assert!(back <= 0.001, "ETRS89 position back off by {back} m");
    // bilinear on the published 1 km grid against the service's own geoid program
    assert!(hh <= 0.002, "LHN95 height off by {hh} m");
    assert!(back_h <= 0.002, "ellipsoidal height back off by {back_h} m");
}

#[test]
fn switzerland_matches_the_swisstopo_worked_example() {
    let g = read_grids(sys("EPSG:2056"), &|_| Ok(CH_GEOID.as_bytes().to_vec())).unwrap();
    assert_eq!(g.geoid.as_ref().unwrap().tiles.len(), 5);
    ch_check(&g);
}

#[test]
fn switzerland_positions_need_no_download_and_heights_do() {
    let c = Crs::from_code("EPSG:2056").unwrap();
    let (lon, lat) = (dms(CH_POINTS[0].1), dms(CH_POINTS[0].2));
    let (x, y) = c.from_lonlat(lon, lat).unwrap();
    // without a height the datum step takes the ellipsoid (h = 0): Zimmerwald is at 947 m,
    // which moves the position by about 2 cm
    assert!((x - CH_POINTS[0].4).abs() < 0.05 && (y - CH_POINTS[0].5).abs() < 0.05, "{x} {y}");
    let e = forward(sys("EPSG:2056"), None, lon, lat, Some(947.149)).unwrap_err();
    assert!(e.contains("CHGeo2004"), "{e}");
    let (blon, blat) = c.to_lonlat(x, y).unwrap();
    assert!(metres((blon, blat), (lon, lat)) < 1e-4);
}

#[test]
fn swiss_projection_reproduces_the_rigi_example_both_ways() {
    // swisstopo section 3.2 / 3.3: Rigi on the Bessel ellipsoid
    let p = match sys("EPSG:2056").plane {
        Plane::Swiss(p) => p,
        _ => panic!(),
    };
    let (lat, lon) = (47.0 + 3.0 / 60.0 + 28.956_592_33 / 3600.0, 8.0 + 29.0 / 60.0 + 11.111_271_54 / 3600.0);
    let (e, n) = SwissObl::forward(&p, lon, lat);
    assert!((e - 2_679_520.05).abs() < 0.005 && (n - 1_212_273.44).abs() < 0.005, "{e} {n}");
    let (blon, blat) = p.inverse(2_679_520.05, 1_212_273.44);
    assert!((blat - lat).abs() * 3600.0 < 3e-4 && (blon - lon).abs() * 3600.0 < 3e-4, "{blon} {blat}");
}

/// IOGP Publication 373-7-2 (Geomatics Guidance Note 7, part 2, September 2019), section
/// 3.3.1.1, page 72 (https://www.iogp.org/wp-content/uploads/2019/09/373-07-02.pdf): 53 N, 6 E
/// on Bessel 1841 gives E 196105.283, N 557057.739.
#[test]
fn oblique_stereographic_reproduces_the_published_example_both_ways() {
    let p = ObliqueStereo {
        ell: super::crs::Ellipsoid { a: 6_377_397.155, f: 1.0 / 299.15281 },
        lat0: dms([52.0, 9.0, 22.178]),
        lon0: dms([5.0, 23.0, 15.500]),
        k0: 0.999_907_9,
        fe: 155_000.0,
        fnn: 463_000.0,
    };
    let (e, n) = p.forward(6.0, 53.0).unwrap();
    assert!((e - 196_105.283).abs() < 0.001 && (n - 557_057.739).abs() < 0.001, "{e} {n}");
    assert!(metres(p.inverse(196_105.283, 557_057.739).unwrap(), (6.0, 53.0)) < 0.001);
    assert_eq!(p.inverse(155_000.0, 463_000.0).unwrap(), (p.lon0, p.lat0));
    // the same projection in the southern half is its mirror image, and both invert exactly
    let s = ObliqueStereo { lat0: -p.lat0, ..p };
    let equator = ObliqueStereo { lat0: 0.0, ..p };
    for (dx, dy) in [(0.5, 0.8), (-2.0, 1.5), (3.0, -4.0), (0.0, 2.0)] {
        let (a, b) = (p.forward(p.lon0 + dx, p.lat0 + dy).unwrap(), s.forward(p.lon0 + dx, -p.lat0 - dy).unwrap());
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - p.fnn + b.1 - p.fnn).abs() < 1e-6, "{a:?} {b:?}");
        for q in [&p, &s, &equator] {
            let (lon, lat) = (q.lon0 + dx, q.lat0 + dy);
            let (x, y) = q.forward(lon, lat).unwrap();
            assert!(metres(q.inverse(x, y).unwrap(), (lon, lat)) < 1e-6, "{lon} {lat}");
        }
    }
    assert!(p.forward(p.lon0 + 180.0, -p.lat0).is_err() && p.forward(6.0, f64::NAN).is_err());
}

#[test]
fn helmert_inverse_is_exact_and_the_conventions_differ_by_the_rotation_sign() {
    let cf = Helmert { t: [-565.7346, -50.4058, -465.2895], r_arcsec: [-0.395023, 0.330776, -1.876073], s_ppm: -4.07242, coordinate_frame: true };
    let pv = Helmert { r_arcsec: [0.395023, -0.330776, 1.876073], coordinate_frame: false, ..cf };
    let p = to_ecef(GRS80, 5.387638889, 52.156160556, 43.0);
    let q = cf.apply(p);
    let r = pv.apply(p);
    for k in 0..3 {
        assert!((q[k] - r[k]).abs() < 1e-9, "the same transformation in both conventions");
    }
    let back = cf.invert(q);
    for k in 0..3 {
        assert!((back[k] - p[k]).abs() < 1e-7, "{back:?} {p:?}");
    }
    // the geocentric round trip of a position keeps it to a micrometre
    let (lon, lat, h) = from_ecef(GRS80, p);
    assert!((lon - 5.387638889).abs() < 1e-11 && (lat - 52.156160556).abs() < 1e-11 && (h - 43.0).abs() < 1e-6);
}

#[test]
fn grid_files_are_read_and_damage_is_refused() {
    // GTX: 2 x 3 nodes, one without a value
    let mut b = vec![];
    for v in [50.0_f64, 359.0, 1.0, 0.5] {
        b.extend(v.to_be_bytes());
    }
    b.extend(2_i32.to_be_bytes());
    b.extend(3_i32.to_be_bytes());
    for v in [1.0_f32, 2.0, 3.0, 4.0, 5.0, -88.8888] {
        b.extend(v.to_be_bytes());
    }
    let g = parse_gtx(&b).unwrap();
    // longitudes over 180 move to -180..180; the value between four nodes is their mean
    let v = g.at(-0.75, 50.5).unwrap()[0];
    assert!((v - 3.0).abs() < 1e-6, "{v}");
    assert!(g.at(-0.25, 50.5).is_none(), "next to the node without a value");
    assert!(g.at(5.0, 50.5).is_none());
    assert!(parse_gtx(&b[..50]).is_err());
    // ASCII grid: corner origin, no-data, two tiles
    let t = "ncols 2\nnrows 2\nxllcorner 0\nyllcorner 0\ncellsize 2\nnodata_value -9\n1 2\n3 4\nNCOLS 2\nNROWS 2\nXLLCENTER 10\nYLLCENTER 10\nCELLSIZE 1\nNODATA_VALUE -9\n-9 1\n1 1\n";
    let g = parse_agr(t).unwrap();
    assert_eq!(g.tiles.len(), 2);
    // nodes at the cell centres (1, 1) .. (3, 3); the north row comes first in the file
    assert_eq!(g.at(1.0, 1.0).unwrap()[0], 3.0);
    assert_eq!(g.at(1.0, 3.0).unwrap()[0], 1.0);
    assert!(g.at(10.5, 10.5).is_none());
    assert!(parse_agr("ncols 2\nnrows 2\ncellsize 1\nxllcorner 0\nyllcorner 0\n1 2 3").is_err());
    // node list: a record that is not on its node is refused, a flag 0 node has no value
    let ok = "h\n1,0,0,1,2,3,1\n2,1000,0,1,2,3,1\n3,0,1000,1,2,3,0\n4,1000,1000,1,2,3,1\n";
    let g = parse_node_list(ok, 0.0, 0.0, 1000.0, 2, 2, 3).unwrap();
    assert!(g.at(500.0, 500.0).is_none());
    assert!(parse_node_list("h\n2,0,0,1,2,3,1\n", 0.0, 0.0, 1000.0, 2, 2, 3).unwrap_err().contains("node"));
}

struct Once(Vec<u8>, AtomicUsize);

impl Fetch for Once {
    fn get(&self, _: &str) -> Result<Vec<u8>, String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(self.0.clone())
    }
    fn post(&self, _: &str, _: &str) -> Result<Vec<u8>, String> {
        Err("no".into())
    }
}

#[test]
fn a_download_with_another_checksum_is_refused_and_not_kept() {
    let dir = std::env::temp_dir().join(format!("ddc-national-{}", std::process::id()));
    let cache = Cache { dir };
    let f = Once(b"not the published file".to_vec(), AtomicUsize::new(0));
    let s = sys("EPSG:2056");
    let cancel = AtomicBool::new(false);
    let seen = std::cell::RefCell::new(vec![]);
    let progress = |d: usize, t: usize, w: &str| seen.borrow_mut().push((d, t, w.to_string()));
    let run = Run { cancel: &cancel, progress: &progress };
    let e = load(Net { fetch: &f, cache: Some(&cache), offline: false }, s, &run).unwrap_err();
    assert!(e.contains("checksum"), "{e}");
    assert!(!is_cached(&cache, s));
    // the first step names the file, its size and its publisher
    assert!(seen.borrow()[0].2.contains("CHGeo2004") && seen.borrow()[0].2.contains("swisstopo"), "{:?}", seen.borrow());
    // offline and not cached: no request
    let e = load(Net { fetch: &f, cache: Some(&cache), offline: true }, s, &run).unwrap_err();
    assert!(e.contains("network is off"), "{e}");
    assert_eq!(f.1.load(Ordering::SeqCst), 1);
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(load(Net { fetch: &f, cache: Some(&cache), offline: false }, s, &run).unwrap_err(), "cancelled");
    assert_eq!(f.1.load(Ordering::SeqCst), 1);
}

pub(super) struct Http;

impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
        let agent = ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).timeout(std::time::Duration::from_secs(300)).build();
        let r = agent.get(url).call().map_err(|e| e.to_string())?;
        let mut b = vec![];
        std::io::Read::read_to_end(&mut r.into_reader(), &mut b).map_err(|e| e.to_string())?;
        Ok(b)
    }
    fn post(&self, _: &str, _: &str) -> Result<Vec<u8>, String> {
        Err("no".into())
    }
}

fn published(code: &str) -> Grids {
    let cancel = AtomicBool::new(false);
    let run = Run { cancel: &cancel, progress: &|_, _, _| {} };
    load(Net { fetch: &Http, cache: None, offline: false }, sys(code), &run).unwrap()
}

/// The full published Swiss file, downloaded and checked by its SHA-256: the excerpt above gives
/// the same numbers as the real grid.
#[test]
fn the_published_swiss_grid_downloads_checks_and_matches_the_reference_points() {
    ch_check(&published("EPSG:2056"));
}
