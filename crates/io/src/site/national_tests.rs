// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! National grids against the publishers' own reference results.
//!
//! Great Britain: the Ordnance Survey OSTN15/OSGM15 test files, 40 points each way, read with
//! the grid from the published developers pack (downloaded and checked by its SHA-256; the test
//! files are not copied into the repository). OS gives results to 1 mm; its NTv2 user guide
//! states agreement of implementations "at the 0.001 m level".
//! Switzerland: the worked example of swisstopo "Formulas and constants ..." section 7.1, five
//! EUREF points computed with the service's own programs. The publication is downloaded and
//! checked by its SHA-256 when the test runs and the points are read from it; its numbers are
//! not in the repository, and without the file the test fails. Heights go through the published
//! CHGeo2004 grid (bilinear), whose model accuracy swisstopo states as 1-3 cm. The offline tests
//! use a position of our own, computed with PROJ 9.8.

use super::crs::{Crs, GRS80};
use super::geodesy::{from_ecef, to_ecef, Helmert, ObliqueStereo, SwissObl};
use super::national::*;
use super::vgrid::*;
use super::web::{Cache, Fetch, Net, Run};
use sha2::{Digest, Sha256};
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
    let [lon, lat, h, e, n, hgt] = CH_OWN;
    let (x, y, z) = super::crs::convert3(&geo, &utm, lon, lat, Some(h)).unwrap();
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

const CH_EXAMPLE_URL: &str = "https://www.swisstopo.admin.ch/dam/en/sd-web/c46Fz-MHIc3u/refsys-EN.pdf";
const CH_EXAMPLE_SHA: &str = "2f82a277e27e0dc88d3d9899ea6b40d7feb5b0a0893f20bf7298bd93da8e1152";

/// A position of our own, computed with PROJ 9.8 from the same parameters and the published
/// grid: ETRS89 longitude, latitude, height; LV95 easting, northing; LHN95 height.
const CH_OWN: [f64; 6] = [7.46, 46.875, 900.0, 2_601_628.8208, 1_191_542.0574, 850.7426];
/// The same position taken on the ellipsoid (no height given).
const CH_OWN_FLAT: [f64; 2] = [2_601_628.8310, 1_191_542.0781];

/// The text a page draws, one line per text position: enough for the tables of the publication.
fn drawn_text(d: &[u8]) -> String {
    let (mut out, mut i, mut array, mut num) = (vec![], 0, false, String::new());
    while i < d.len() {
        match d[i] {
            b'(' => {
                let mut depth = 1;
                while depth > 0 && i + 1 < d.len() {
                    i += 1;
                    match d[i] {
                        b'\\' if i + 1 < d.len() => {
                            i += 1;
                            out.push(d[i]);
                        }
                        b')' if depth == 1 => depth = 0,
                        c => {
                            depth += i32::from(c == b'(') - i32::from(c == b')');
                            out.push(c);
                        }
                    }
                }
                num.clear();
            }
            b'[' => {
                array = true;
                num.clear();
            }
            b']' => array = false,
            c if array => {
                let digit = |c: u8| c.is_ascii_digit() || c == b'-' || c == b'.';
                if digit(c) {
                    num.push(c as char);
                }
                if d.get(i + 1).is_some_and(|n| !digit(*n)) && !num.is_empty() {
                    // a wide gap between two pieces of a line
                    // num-lint: a number of the page description
                    if num.parse::<f64>().is_ok_and(|v| v < -200.0) {
                        out.push(b' ');
                    }
                    num.clear();
                }
            }
            b'T' if matches!(d.get(i + 1), Some(b'd' | b'D' | b'm' | b'*')) => out.push(b'\n'),
            _ => {}
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

type ChPoint = (String, [f64; 3], [f64; 3], f64, f64, f64, f64);

/// The five points of section 7.1: name, longitude, latitude, ellipsoidal height, easting,
/// northing, LHN95 height.
fn ch_points() -> Vec<ChPoint> {
    let b = Http.get(CH_EXAMPLE_URL).unwrap_or_else(|e| panic!("the swisstopo publication is not reachable, nothing was compared: {e}"));
    let sha: String = Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect();
    assert_eq!(sha, CH_EXAMPLE_SHA, "the swisstopo publication has changed, nothing was compared");
    let mut pages = String::new();
    for (i, _) in b.windows(8).enumerate().filter(|(_, w)| w == b"stream\r\n" || w.starts_with(b"stream\n")) {
        let from = i + if b[i + 6] == b'\r' { 8 } else { 7 };
        if let Ok(d) = miniz_oxide::inflate::decompress_to_vec_zlib(&b[from..]) {
            pages.push_str(&drawn_text(&d));
            pages.push('\n');
        }
    }
    let table = |title: &str, columns: usize| -> Vec<(String, Vec<f64>)> {
        let at = pages.find(title).unwrap_or_else(|| panic!("no table `{title}` in the publication"));
        let rows = pages[at..].lines().skip(1).take(5).map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let names = w.len().saturating_sub(columns);
            (w[..names].join(" "), w[names..].iter().filter_map(|x| f(x)).collect::<Vec<f64>>())
        });
        let rows: Vec<_> = rows.collect();
        assert!(rows.len() == 5 && rows.iter().all(|r| !r.0.is_empty() && r.1.len() == columns), "{title}: {rows:?}");
        rows
    };
    let lv = table("Swiss projection coordinates LV95 with orthometric heights LHN95", 3);
    let geo = table("ellipsoidal coordinates and ellipsoidal heights in ETRS89", 7);
    lv.into_iter()
        .zip(geo)
        .map(|((a, p), (b, q))| {
            assert_eq!(a, b);
            (a, [q[0], q[1], q[2]], [q[3], q[4], q[5]], q[6], p[0], p[1], p[2])
        })
        .collect()
}

fn dms(d: [f64; 3]) -> f64 {
    d[0] + d[1] / 60.0 + d[2] / 3600.0
}

fn ch_check(g: &Grids, points: &[ChPoint]) {
    let s = sys("EPSG:2056");
    let (mut en, mut hh, mut back, mut back_h) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (name, lon, lat, h, e, n, hgt) in points {
        let (h, e, n, hgt) = (*h, *e, *n, *hgt);
        let (lon, lat) = (dms(*lon), dms(*lat));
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
    ch_check(&g, &ch_points());
}

#[test]
fn a_swiss_position_of_our_own_agrees_with_another_program_both_ways() {
    let g = read_grids(sys("EPSG:2056"), &|_| Ok(CH_GEOID.as_bytes().to_vec())).unwrap();
    let [lon, lat, h, e, n, hgt] = CH_OWN;
    let (x, y, z) = forward(sys("EPSG:2056"), Some(&g), lon, lat, Some(h)).unwrap();
    assert!((x - e).abs() < 0.0005 && (y - n).abs() < 0.0005 && (z.unwrap() - hgt).abs() < 0.001, "{x} {y} {z:?}");
    let (blon, blat, bh) = inverse(sys("EPSG:2056"), Some(&g), e, n, Some(hgt)).unwrap();
    assert!(metres((blon, blat), (lon, lat)) < 0.0005 && (bh.unwrap() - h).abs() < 0.001);
}

#[test]
fn switzerland_positions_need_no_download_and_heights_do() {
    let c = Crs::from_code("EPSG:2056").unwrap();
    let [lon, lat, h, ..] = CH_OWN;
    let (x, y) = c.from_lonlat(lon, lat).unwrap();
    // without a height the datum step takes the ellipsoid (h = 0), 2 cm from the position at 900 m
    assert!((x - CH_OWN_FLAT[0]).abs() < 0.0005 && (y - CH_OWN_FLAT[1]).abs() < 0.0005, "{x} {y}");
    assert!((x - CH_OWN[3]).hypot(y - CH_OWN[4]) < 0.05, "{x} {y}");
    let e = forward(sys("EPSG:2056"), None, lon, lat, Some(h)).unwrap_err();
    assert!(e.contains("CHGeo2004"), "{e}");
    let (blon, blat) = c.to_lonlat(x, y).unwrap();
    assert!(metres((blon, blat), (lon, lat)) < 1e-4);
}

/// The projection alone; the position is our own, computed with PROJ 9.8 (`+proj=somerc`).
#[test]
fn swiss_projection_agrees_with_another_program_both_ways() {
    let Plane::Swiss(p) = sys("EPSG:2056").plane else { panic!() };
    let (e, n) = p.forward(8.5, 47.05);
    assert!((e - 2_680_563.6627).abs() < 0.0005 && (n - 1_211_393.2722).abs() < 0.0005, "{e} {n}");
    assert!(metres(p.inverse(2_680_563.6627, 1_211_393.2722), (8.5, 47.05)) < 0.0005);
}

/// Oblique stereographic (EPSG method 9809) with the parameters of RD New (EPSG:28992): the
/// position was chosen and computed for this repository with PROJ 9.8 (`+proj=sterea`), a check
/// against another program.
#[test]
fn oblique_stereographic_agrees_with_another_program_both_ways() {
    let p = ObliqueStereo {
        ell: super::crs::Ellipsoid { a: 6_377_397.155, f: 1.0 / 299.152_812_8 },
        lat0: dms([52.0, 9.0, 22.178]),
        lon0: dms([5.0, 23.0, 15.500]),
        k0: 0.999_907_9,
        fe: 155_000.0,
        fnn: 463_000.0,
    };
    let (e, n) = p.forward(4.25, 51.5).unwrap();
    assert!((e - 76_018.3232).abs() < 0.0002 && (n - 390_623.6517).abs() < 0.0002, "{e} {n}");
    assert!(metres(p.inverse(76_018.3232, 390_623.6517).unwrap(), (4.25, 51.5)) < 0.0002);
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
    ch_check(&published("EPSG:2056"), &ch_points());
}
