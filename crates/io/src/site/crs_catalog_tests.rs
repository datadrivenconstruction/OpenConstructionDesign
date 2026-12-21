// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The catalogue of national systems. `data/crs_catalog_refs.json` holds one position per system
//! computed by PROJ 9.8 from the same parameters and grids: a check against another program, not
//! against control points of a survey office. The German DHDN systems are also checked against
//! the official test data of BeTA2007 (AdV, https://crs.bkg.bund.de/crs/descrtrans/BeTA/),
//! downloaded and checked by its SHA-256, not copied.

use super::crs::{convert3, Crs};
use super::national::*;
use super::national_tests::Http;
use super::web::{Fetch, Net, Run};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(serde::Deserialize)]
struct Ref {
    code: String,
    /// Longitude, latitude, easting, northing without a shift grid.
    plain: [f64; 4],
    /// Longitude, latitude, ellipsoidal height, easting, northing, height with the grids.
    grid: (f64, f64, f64, f64, f64, Option<f64>),
}

fn refs() -> Vec<Ref> {
    serde_json::from_str(include_str!("data/crs_catalog_refs.json")).unwrap()
}

#[test]
fn every_projection_of_the_catalogue_agrees_with_another_program_both_ways() {
    let (refs, mut worst) = (refs(), (0.0, String::new()));
    assert!(refs.len() > 600 && refs.len() == systems().len() - 2, "{} of {}", refs.len(), systems().len());
    for r in refs {
        let s = by_code(&r.code).unwrap_or_else(|| panic!("{} is not found", r.code));
        assert_eq!(s.code, r.code);
        let (x, y) = s.plane.project(r.plain[0], r.plain[1]).unwrap();
        let (lon, lat) = s.plane.unproject(r.plain[2], r.plain[3]).unwrap();
        // degrees to metres, roughly; the references are rounded to 0.1 mm
        let d = [x - r.plain[2], y - r.plain[3], (lon - r.plain[0]) * 111_000.0, (lat - r.plain[1]) * 111_000.0];
        let d = d.iter().fold(0.0_f64, |a, v| a.max(v.abs()));
        assert!(d.is_finite(), "{}", r.code);
        if d > worst.0 {
            worst = (d, r.code);
        }
    }
    assert!(worst.0 < 0.001, "{worst:?}");
}

#[test]
fn every_grid_of_the_catalogue_has_its_terms_and_is_not_from_a_country_left_out() {
    let mut codes = std::collections::BTreeSet::new();
    for s in systems() {
        assert!(codes.insert(s.code), "{} is there twice", s.code);
        assert!(!s.name.is_empty() && !s.area.is_empty() && !s.hub.is_empty(), "{}", s.code);
        assert_eq!(s.vertical.is_empty(), s.heights.is_empty(), "{}", s.code);
        assert!(!s.sources().is_empty(), "{} needs no entry", s.code);
        for g in s.sources() {
            assert!(g.url.starts_with("https://") && g.sha256.len() == 64 && g.bytes > 0, "{}", g.name);
            let l = g.license;
            assert!(!g.attribution.is_empty() && !g.publisher.is_empty() && !l.is_empty(), "{}", g.name);
            assert!(!["-SA", "-NC", "-ND", "ShareAlike", "NonCommercial"].iter().any(|w| l.contains(w)), "{}: {l}", g.name);
        }
    }
    assert!(left_out().iter().any(|l| l.country == "BR" && l.why.contains("BY-SA")));
    assert!(left_out().iter().all(|l| systems().iter().all(|s| s.country != l.country)));
}

#[test]
fn heights_pick_the_entry_and_the_bare_code_stays_what_it_was() {
    assert_eq!(by_code("EPSG:25832+7837").unwrap().country, "DE");
    assert_eq!(by_code("EPSG:25832+5709").unwrap().country, "NL");
    assert!(by_code("EPSG:25832").is_none() && by_code("EPSG:25832+9999").is_none());
    assert!(Crs::from_code("EPSG:25832").unwrap().national().is_none());
    // no control points, no accuracy claimed
    assert_eq!(by_code("EPSG:28992").unwrap().fit_m, None);
    let e = Crs::from_code("EPSG:28992").unwrap_err();
    assert!(e.contains("RD New") && e.contains("nl_nsgi_rdtrans2018"), "{e}");
}

fn loaded(code: &str) -> Crs {
    let (cancel, s) = (AtomicBool::new(false), by_code(code).unwrap());
    let run = Run { cancel: &cancel, progress: &|_, _, _| {} };
    Crs::with_grids(code, Arc::new(load(Net { fetch: &Http, cache: None, offline: false }, s, &run).unwrap())).unwrap()
}

/// The published files of seven countries: all predictors, bands and layouts the catalogue has.
#[test]
fn published_grids_download_and_agree_with_another_program_both_ways() {
    let refs = refs();
    let hub = Crs::from_code("EPSG:4258").unwrap();
    for code in ["EPSG:28992", "EPSG:31467", "EPSG:21781", "EPSG:31370", "EPSG:27572", "EPSG:3006+5613", "EPSG:22617"] {
        let r = refs.iter().find(|r| r.code == code).unwrap();
        let (lon, lat, h, x, y, z) = r.grid;
        let c = loaded(code);
        let s = c.national().unwrap();
        let p = convert3(&hub, &c, lon, lat, s.geoid.as_ref().map(|_| h)).unwrap();
        assert!((p.0 - x).abs() < 0.001 && (p.1 - y).abs() < 0.001, "{code}: {p:?}, not {x} {y}");
        if let Some(z) = z {
            assert!((p.2.unwrap() - z).abs() < 0.001, "{code}: {p:?}, not {z}");
        }
        let b = convert3(&c, &hub, x, y, z).unwrap();
        assert!((b.0 - lon).abs() < 2e-8 && (b.1 - lat).abs() < 1e-8, "{code}: back {b:?}");
        assert!(z.is_none() || (b.2.unwrap() - h).abs() < 0.001, "{code}: back {b:?}");
    }
}

#[test]
fn germany_matches_the_official_test_data_to_a_millimetre() {
    let csv = Http.get("https://crs.bkg.bund.de/crs/descrtrans/BeTA/BETA2007testdaten.csv").unwrap();
    let sha: String = Sha256::digest(&csv).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(sha, "77d900e5da6e21bc6df04c119bd57c6d34fc15ace8cda705be66e4828b5fc6f7");
    let zones: Vec<Crs> = (31466..=31469).map(|n| loaded(&format!("EPSG:{n}"))).collect();
    let (mut n, mut worst) = (0, 0.0_f64);
    for l in String::from_utf8_lossy(&csv).lines() {
        let v: Vec<&str> = l.trim().split(',').collect();
        let (Some(zone), Some(utm)) = (
            v.get(2).and_then(|s| s.strip_prefix("DE_DHDN_3GK")).and_then(|z| z.parse::<usize>().ok()),
            v.get(5).and_then(|s| s.strip_prefix("ETRS89_UTM")),
        ) else {
            continue;
        };
        // num-lint: numbers of a published test file
        let q: Vec<f64> = [3, 4, 6, 7].iter().map(|i| v[*i].parse::<f64>().unwrap()).collect();
        let (gk, utm) = (&zones[zone - 2], Crs::from_code(&format!("EPSG:258{utm}")).unwrap());
        let a = convert3(gk, &utm, q[0], q[1], None).unwrap();
        let b = convert3(&utm, gk, q[2], q[3], None).unwrap();
        worst = [a.0 - q[2], a.1 - q[3], b.0 - q[0], b.1 - q[1]].iter().fold(worst, |w, d| w.max(d.abs()));
        n += 1;
    }
    assert!(n >= 62, "only {n} points compared");
    assert!(worst <= 0.001, "off by {worst} m");
}

#[test]
fn a_project_placed_through_a_grid_carries_its_credit() {
    use super::web::{export_credit, project_attribution};
    use ddc_model::{Model, SiteLayerNew, SiteProps};
    let layer = |crs: &str| SiteLayerNew { name: "a".into(), source: "a.geojson".into(), src_crs: crs.into(), n_items: 1, data: "{\"items\":[]}".into() };
    let mut m = Model::open(":memory:").unwrap();
    m.set_site(&SiteProps { crs_code: "EPSG:28992".into(), ..Default::default() }).unwrap();
    assert_eq!(export_credit(&m), "", "nothing was placed by coordinates");
    m.add_site_layer(&layer("EPSG:4258")).unwrap();
    for t in [export_credit(&m), project_attribution(&m)] {
        assert!(t.contains("NSGI") && t.contains("Creative Commons Attribution 4.0"), "{t}");
    }
    // the system of a file counts too; systems without a shift grid need no credit
    let mut m = Model::open(":memory:").unwrap();
    m.set_site(&SiteProps { crs_code: "EPSG:25832".into(), ..Default::default() }).unwrap();
    m.add_site_layer(&layer("EPSG:25832")).unwrap();
    assert_eq!(export_credit(&m), "");
    m.add_site_layer(&layer("EPSG:31467")).unwrap();
    assert!(export_credit(&m).contains("AdV"));
}
