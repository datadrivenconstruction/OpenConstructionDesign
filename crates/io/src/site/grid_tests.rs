// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! NTv2 reading, interpolation, inverse and the checked, cached download.

use super::grid::*;
use super::web::{Cache, Fetch, Net};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicUsize, Ordering};

fn rec_i(key: &str, v: i32, le: bool) -> Vec<u8> {
    let mut r = key.as_bytes().to_vec();
    r.resize(8, b' ');
    r.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
    r.extend([0; 4]);
    r
}
fn rec_f(key: &str, v: f64, le: bool) -> Vec<u8> {
    let mut r = key.as_bytes().to_vec();
    r.resize(8, b' ');
    r.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
    r
}
fn rec_s(key: &str, v: &str) -> Vec<u8> {
    let mut r = key.as_bytes().to_vec();
    r.resize(8, b' ');
    let mut t = v.as_bytes().to_vec();
    t.resize(8, b' ');
    r.extend(t);
    r
}

/// One sub-grid over 50 N..51 N (arc-seconds 180000..183600) and 7 E..8 E (west -28800..-25200)
/// with a step of 1800": 3 x 3 nodes whose shifts are linear: dlat = 2 + 0.001 * (lat - s) ",
/// dlon = -1 + 0.002 * (west - e) ".
fn gsb(le: bool) -> Vec<u8> {
    let (s_lat, n_lat, e_long, w_long, inc) = (180_000.0, 183_600.0, -28_800.0, -25_200.0, 1_800.0);
    let mut b = vec![];
    b.extend(rec_i("NUM_OREC", 11, le));
    b.extend(rec_i("NUM_SREC", 11, le));
    b.extend(rec_i("NUM_FILE", 1, le));
    b.extend(rec_s("GS_TYPE", "SECONDS"));
    b.extend(rec_s("VERSION", "TEST"));
    b.extend(rec_s("SYSTEM_F", "A"));
    b.extend(rec_s("SYSTEM_T", "B"));
    for k in ["MAJOR_F", "MINOR_F", "MAJOR_T", "MINOR_T"] {
        b.extend(rec_f(k, 6_378_137.0, le));
    }
    b.extend(rec_s("SUB_NAME", "TESTGRID"));
    b.extend(rec_s("PARENT", "NONE"));
    b.extend(rec_s("CREATED", "20260101"));
    b.extend(rec_s("UPDATED", "20260101"));
    for (k, v) in [("S_LAT", s_lat), ("N_LAT", n_lat), ("E_LONG", e_long), ("W_LONG", w_long), ("LAT_INC", inc), ("LONG_INC", inc)] {
        b.extend(rec_f(k, v, le));
    }
    b.extend(rec_i("GS_COUNT", 9, le));
    for row in 0..3 {
        for col in 0..3 {
            let (lat, west) = (s_lat + f64::from(row) * inc, e_long + f64::from(col) * inc);
            let dlat = (2.0 + 0.001 * (lat - s_lat)) as f32;
            let dlon = (-1.0 + 0.002 * (west - e_long)) as f32;
            for v in [dlat, dlon, 0.01, 0.01] {
                b.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
            }
        }
    }
    b
}

fn expect(lon: f64, lat: f64) -> (f64, f64) {
    let (lat_s, west) = (lat * 3600.0, -lon * 3600.0);
    let dlat = 2.0 + 0.001 * (lat_s - 180_000.0);
    let dlon = -1.0 + 0.002 * (west + 28_800.0);
    (lon - dlon / 3600.0, lat + dlat / 3600.0)
}

#[test]
fn shifts_are_bilinear_in_either_byte_order_and_outside_is_none() {
    for le in [true, false] {
        let g = parse(&gsb(le)).unwrap();
        for (lon, lat) in [(7.0, 50.0), (7.5, 50.5), (7.123, 50.987), (8.0, 51.0), (7.9, 50.01)] {
            let (x, y) = g.forward(lon, lat).unwrap();
            let (ex, ey) = expect(lon, lat);
            assert!((x - ex).abs() < 1e-9 && (y - ey).abs() < 1e-9, "{le} {lon} {lat}: {x} {y} vs {ex} {ey}");
        }
        assert!(g.forward(6.9, 50.5).is_none() && g.forward(7.5, 51.1).is_none());
        // the shift is a few arc-seconds: a few tens of metres in latitude
        let (_, y) = g.forward(7.5, 50.5).unwrap();
        assert!(((y - 50.5) * 111_320.0).abs() > 40.0);
    }
}

#[test]
fn the_inverse_returns_to_the_source_position() {
    let g = parse(&gsb(true)).unwrap();
    for (lon, lat) in [(7.2, 50.3), (7.77, 50.91), (7.0, 50.0)] {
        let (x, y) = g.forward(lon, lat).unwrap();
        let (bx, by) = g.inverse(x, y).unwrap();
        assert!((bx - lon).abs() < 1e-10 && (by - lat).abs() < 1e-10);
    }
}

#[test]
fn damaged_files_are_refused() {
    assert!(parse(b"hello").is_err());
    let b = gsb(true);
    assert!(parse(&b[..b.len() - 20]).is_err(), "cut short");
    let mut bad = gsb(true);
    // node count of the sub-grid says 10 while the extent holds 9
    let at = 176 + 10 * 16 + 8;
    bad[at] = 10;
    assert!(parse(&bad).unwrap_err().contains("node count"));
}

struct Net1(Vec<u8>, AtomicUsize);

impl Fetch for Net1 {
    fn get(&self, _: &str) -> Result<Vec<u8>, String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(self.0.clone())
    }
    fn post(&self, _: &str, _: &str) -> Result<Vec<u8>, String> {
        Err("no".into())
    }
}

fn spec(sha: &'static str) -> GridSpec {
    GridSpec { name: "test_grid", url: "https://example.invalid/test.gsb", sha256: sha, license: "CC0", attribution: "test" }
}

#[test]
fn a_grid_is_downloaded_once_checked_and_then_served_offline() {
    let data = gsb(true);
    let sha: &'static str = Box::leak(Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect::<String>().into_boxed_str());
    let dir = std::env::temp_dir().join(format!("ddc-grid-{}", std::process::id()));
    let cache = Cache { dir };
    let f = Net1(data, AtomicUsize::new(0));
    let g = fetch_grid(Net { fetch: &f, cache: Some(&cache), offline: false }, &spec(sha)).unwrap();
    assert!(g.forward(7.5, 50.5).is_some());
    fetch_grid(Net { fetch: &f, cache: Some(&cache), offline: true }, &spec(sha)).unwrap();
    assert_eq!(f.1.load(Ordering::SeqCst), 1);
    // another checksum: refused, nothing kept
    let wrong = "0".repeat(64);
    let wrong: &'static str = Box::leak(wrong.into_boxed_str());
    let dir2 = std::env::temp_dir().join(format!("ddc-grid-bad-{}", std::process::id()));
    let c2 = Cache { dir: dir2 };
    let e = fetch_grid(Net { fetch: &f, cache: Some(&c2), offline: false }, &spec(wrong)).err().unwrap();
    assert!(e.contains("checksum"), "{e}");
    assert!(c2.read("grid:test_grid").is_none());
    assert!(fetch_grid(Net { fetch: &f, cache: None, offline: true }, &spec(sha)).err().unwrap().contains("network is off"));
}
