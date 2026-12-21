// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Site context: coordinate systems, GeoJSON, CityJSON, bodies, the import into a project and
//! shadows. Samples in `samples/` are written for this repository (CC0 1.0).

use super::crs::{convert, epsg_number, supported, Crs};
use super::import::{prepare, Options};
use super::sun::{day_of_year, sun_position, to_project, Occluders};
use super::*;
use ddc_model::{Model, SiteProps, TopoSpec};

const GEOJSON: &str = include_str!("samples/blocks.geojson");
const CITY: &str = include_str!("samples/lod2.city.json");

/// Signed volume of a closed mesh, positive when the faces look outward.
fn volume(m: &MeshData) -> f64 {
    m.t.iter()
        .map(|t| {
            let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        })
        .sum()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

// --- coordinate systems -------------------------------------------------------------------

#[test]
fn codes_are_read_in_every_usual_spelling() {
    for t in [
        "EPSG:25832",
        "epsg:25832",
        " 25832 ",
        "urn:ogc:def:crs:EPSG::25832",
        "urn:ogc:def:crs:EPSG:6.6:25832",
        "http://www.opengis.net/def/crs/EPSG/0/25832",
        "https://www.opengis.net/def/crs/EPSG/0/25832",
        "EPSG:25832+5783",
    ] {
        assert_eq!(epsg_number(t), Some(25832), "{t}");
    }
    assert_eq!(epsg_number("OGC:CRS84"), Some(4326));
    assert_eq!(epsg_number("ESRI:102100"), None);
    assert_eq!(epsg_number("WGS84"), None);
    assert_eq!(epsg_number(""), None);
    let c = Crs::from_code("EPSG:25832").unwrap();
    assert_eq!((c.code.as_str(), c.name.as_str()), ("EPSG:25832", "ETRS89 / UTM zone 32N"));
    assert_eq!(Crs::from_code("EPSG:32756").unwrap().name, "WGS 84 / UTM zone 56S");
}

#[test]
fn utm_northing_on_the_central_meridian_is_the_meridian_arc_times_the_scale() {
    // WGS 84 meridian arc by Simpson's rule, independent of the series in `crs`
    let (a, f) = (6_378_137.0f64, 1.0 / 298.257_223_563);
    let e2 = f * (2.0 - f);
    let m = |phi: f64| a * (1.0 - e2) / (1.0 - e2 * phi.sin().powi(2)).powf(1.5);
    let n = 20_000;
    let h = 45.0f64.to_radians() / n as f64;
    let mut s = m(0.0) + m(45.0f64.to_radians());
    for i in 1..n {
        s += m(i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    let arc = s * h / 3.0;
    let utm31 = Crs::from_code("EPSG:32631").unwrap();
    let (e, nn) = utm31.from_lonlat(3.0, 45.0).unwrap();
    assert!(near(e, 500_000.0, 1e-6), "{e}");
    assert!(near(nn, 0.9996 * arc, 0.001), "{nn} {}", 0.9996 * arc);
    // about 4 982 950 m: the arc is 4 984 944 m
    assert!(near(arc, 4_984_944.378, 0.01), "{arc}");
    // the southern zone has the false northing
    let s56 = Crs::from_code("EPSG:32756").unwrap();
    let (e, n0) = s56.from_lonlat(153.0, 0.0).unwrap();
    assert!(near(e, 500_000.0, 1e-6) && near(n0, 10_000_000.0, 1e-6));
}

#[test]
fn every_system_comes_back_to_the_same_position() {
    let cases = [
        ("EPSG:25832", 11.576, 48.137),
        ("EPSG:25833", 13.4, 52.5),
        ("EPSG:32633", 16.37, 48.2),
        ("EPSG:32617", -79.4, 43.7),
        ("EPSG:26917", -79.4, 43.7),
        ("EPSG:32756", 151.2, -33.9),
        ("EPSG:7855", 151.2, -33.9),
        ("EPSG:3067", 24.9, 60.2),
        ("EPSG:3006", 18.07, 59.33),
        ("EPSG:2180", 21.0, 52.2),
        ("EPSG:2193", 174.8, -41.3),
        ("EPSG:2154", 2.35, 48.85),
        ("EPSG:2154", 5.7, 43.3),
        ("EPSG:3857", 11.576, 48.137),
    ];
    for (code, lon, lat) in cases {
        let c = Crs::from_code(code).unwrap();
        let (x, y) = c.from_lonlat(lon, lat).unwrap();
        let (l2, a2) = c.to_lonlat(x, y).unwrap();
        assert!(near(l2, lon, 1e-8) && near(a2, lat, 1e-8), "{code}: {lon} {lat} -> {x} {y} -> {l2} {a2}");
    }
    for (code, _) in supported() {
        assert!(Crs::from_code(&code).is_ok(), "{code}");
    }
}

#[test]
fn web_mercator_and_lambert_have_their_known_points() {
    let w = Crs::from_code("EPSG:3857").unwrap();
    let (x, _) = w.from_lonlat(180.0, 0.0).unwrap();
    assert!(near(x, 20_037_508.342_789, 1e-5), "{x}");
    let (_, y) = w.from_lonlat(0.0, 45.0).unwrap();
    assert!(near(y, 5_621_521.486, 0.001), "{y}");
    assert!(w.from_lonlat(0.0, 89.0).is_err());
    let l = Crs::from_code("EPSG:2154").unwrap();
    let (x, y) = l.from_lonlat(3.0, 46.5).unwrap();
    assert!(near(x, 700_000.0, 1e-6) && near(y, 6_600_000.0, 1e-6), "{x} {y}");
}

#[test]
fn conversion_between_utm_zones_and_datums_of_one_family() {
    let (a, b) = (Crs::from_code("EPSG:25832").unwrap(), Crs::from_code("EPSG:25833").unwrap());
    let (x, y) = (691_000.0, 5_335_000.0);
    let (x2, y2) = convert(&a, &b, x, y).unwrap();
    let (x3, y3) = convert(&b, &a, x2, y2).unwrap();
    assert!(near(x3, x, 1e-4) && near(y3, y, 1e-4));
    // zone 33 lies east: the easting is smaller
    assert!(x2 < x);
    // ETRS89 and WGS 84 UTM agree to well below a metre in this model
    let w = Crs::from_code("EPSG:32632").unwrap();
    let (xw, yw) = convert(&a, &w, x, y).unwrap();
    assert!(near(xw, x, 0.01) && near(yw, y, 0.01), "{xw} {yw}");
    assert_eq!(convert(&a, &a, 1.0, 2.0).unwrap(), (1.0, 2.0));
}

#[test]
fn systems_that_need_a_datum_grid_are_refused_with_the_reason() {
    for (code, word) in [("EPSG:28992", "datum"), ("EPSG:7415", "datum"), ("EPSG:27700", "OSTN15"), ("EPSG:31468", "datum shift")] {
        let e = Crs::from_code(code).unwrap_err();
        assert!(e.contains(word), "{code}: {e}");
    }
    assert!(Crs::from_code("EPSG:99999").unwrap_err().contains("not available"));
    assert!(Crs::from_code("Berlin").unwrap_err().contains("EPSG"));
    // a position far from the central meridian is refused, not distorted
    let c = Crs::from_code("EPSG:32632").unwrap();
    assert!(c.from_lonlat(100.0, 10.0).is_err());
    assert!(c.from_lonlat(f64::NAN, 10.0).is_err());
}

// --- GeoJSON ------------------------------------------------------------------------------

#[test]
fn geojson_features_are_told_apart_and_measured() {
    let p = parse_geojson(GEOJSON.as_bytes(), None, 3.0).unwrap();
    assert_eq!(p.skipped, 1, "the feature without geometry");
    assert_eq!(p.items.len(), 7);
    let by = |id: &str| p.items.iter().find(|i| i.id == id).unwrap();
    let a = by("way/1");
    assert_eq!((a.kind, a.height, a.lod, a.name.as_str()), (Kind::Building, 12.5, 1.0, "Haus A"));
    assert_eq!(a.rings[0].len(), 4, "the closing point is dropped");
    assert!(a.rings[0][0][2].is_nan(), "no height until the import gives one");
    assert_eq!(by("way/2").height, 12.0, "4 storeys of 3 m");
    let hof = by("way/3");
    assert_eq!((hof.rings.len(), hof.height), (2, 15.0), "the courtyard is a hole");
    let none = by("way/4");
    assert_eq!((none.kind, none.height, none.lod), (Kind::Building, 0.0, 0.0));
    assert_eq!(by("parcel/1").kind, Kind::Parcel);
    let road = by("way/5");
    assert_eq!((road.kind, road.closed, road.rings[0].len()), (Kind::Road, false, 2));
    assert_eq!(by("node/1").kind, Kind::Green);
    assert!(p.crs.is_none(), "GeoJSON without a crs member is longitude and latitude");
    let forced = parse_geojson(GEOJSON.as_bytes(), Some(Kind::Parcel), 3.0).unwrap();
    assert!(forced.items.iter().all(|i| i.kind == Kind::Parcel));
    let four = parse_geojson(GEOJSON.as_bytes(), None, 4.0).unwrap();
    assert_eq!(four.items.iter().find(|i| i.id == "way/2").unwrap().height, 16.0);
}

#[test]
fn geojson_forms_and_damage() {
    // a bare geometry, a legacy crs member, multi geometries, numbers as text
    let g = br#"{"type":"MultiPolygon","coordinates":[[[[0,0],[4,0],[4,3],[0,3],[0,0]]],[[[10,0],[12,0],[12,2],[10,0]]]]}"#;
    let p = parse_geojson(g, None, 3.0).unwrap();
    assert_eq!(p.items.len(), 2);
    assert_eq!(p.items[1].id, "f0#1");
    let f = br#"{"type":"FeatureCollection","crs":{"type":"name","properties":{"name":"urn:ogc:def:crs:EPSG::25832"}},
        "features":[{"type":"Feature","properties":{"Building":"yes","HEIGHT":"7,5"},"geometry":{"type":"Polygon","coordinates":[[[0,0,5],[4,0,5],[4,3,5.5],[0,3,5]]]}}]}"#;
    let p = parse_geojson(f, None, 3.0).unwrap();
    assert_eq!(p.crs.as_deref(), Some("urn:ogc:def:crs:EPSG::25832"));
    assert_eq!((p.items[0].kind, p.items[0].height), (Kind::Building, 7.5));
    assert_eq!(p.items[0].rings[0][2][2], 5.5, "a given height is kept");
    for bad in [&b"{"[..], b"[]", br#"{"type":"FeatureCollection","features":[]}"#, br#"{"type":"Feature","geometry":{"type":"Polygon","coordinates":[[[0,0],[1,1]]]}}"#] {
        assert!(parse_geojson(bad, None, 3.0).is_err(), "{}", String::from_utf8_lossy(bad));
    }
    assert_eq!(detect(GEOJSON.as_bytes()), Some(Format::GeoJson));
    assert_eq!(detect(CITY.as_bytes()), Some(Format::CityJson));
    assert_eq!(detect(b"{\"type\":\"x\"}"), None);
    assert_eq!(detect(b"nonsense"), None);
}

// --- CityJSON -----------------------------------------------------------------------------

#[test]
fn cityjson_lod2_building_with_a_part_is_one_closed_body() {
    let p = parse_cityjson(CITY.as_bytes(), None).unwrap();
    assert_eq!(p.crs.as_deref(), Some("https://www.opengis.net/def/crs/EPSG/0/25832"));
    assert_eq!(p.items.len(), 2, "the group names members, the part joins its building");
    assert_eq!(p.skipped, 0);
    let h = p.items.iter().find(|i| i.id == "house-1").unwrap();
    let m = h.mesh.as_ref().unwrap();
    assert_eq!((h.kind, h.lod), (Kind::Building, 2.0));
    assert!(near(volume(m), 600.0 + 8.0, 1e-6), "gable house 480 + 120 and a 2x2x2 part: {}", volume(m));
    assert!(near(h.height, 9.0, 1e-9) && near(h.base_z(), 520.0, 1e-9) && near(h.top_z(), 529.0, 1e-9));
    assert_eq!(m.p.len(), 18, "shared corners are one vertex");
    assert!(near(h.footprint_area(), 80.0 + 4.0, 1e-9), "{}", h.footprint_area());
    assert_eq!(h.props.get("function").map(String::as_str), Some("residential"));
    let r = p.items.iter().find(|i| i.id == "road-1").unwrap();
    assert_eq!((r.kind, r.height), (Kind::Road, 0.0));
    assert!(near(r.footprint_area(), 35.0 * 4.0, 1e-9));
}

#[test]
fn cityjson_takes_the_level_of_detail_asked_for() {
    let lod1 = parse_cityjson(CITY.as_bytes(), Some(1.0)).unwrap();
    let h = lod1.items.iter().find(|i| i.id == "house-1").unwrap();
    // the LOD1 block 10 x 8 x 9, and the part that has no LOD1 gives its nearest level
    assert!(near(volume(h.mesh.as_ref().unwrap()), 720.0 + 8.0, 1e-6));
    let lod2 = parse_cityjson(CITY.as_bytes(), Some(2.2)).unwrap();
    let h = lod2.items.iter().find(|i| i.id == "house-1").unwrap();
    assert!(near(volume(h.mesh.as_ref().unwrap()), 608.0, 1e-6));
}

fn reverse_rings(v: &mut serde_json::Value) {
    if let Some(a) = v.as_array_mut() {
        if a.first().is_some_and(serde_json::Value::is_number) {
            a.reverse();
        } else {
            a.iter_mut().for_each(reverse_rings);
        }
    }
}

#[test]
fn cityjson_shells_wound_inward_are_turned_out() {
    let mut v: serde_json::Value = serde_json::from_str(CITY).unwrap();
    for o in v["CityObjects"].as_object_mut().unwrap().values_mut() {
        if let Some(gs) = o["geometry"].as_array_mut() {
            for g in gs {
                reverse_rings(&mut g["boundaries"]);
            }
        }
    }
    let p = parse_cityjson(v.to_string().as_bytes(), None).unwrap();
    let h = p.items.iter().find(|i| i.id == "house-1").unwrap();
    assert!(near(volume(h.mesh.as_ref().unwrap()), 608.0, 1e-6));
    assert!(near(h.footprint_area(), 84.0, 1e-9), "the ground is still found: {}", h.footprint_area());
}

#[test]
fn cityjson_that_cannot_be_used_says_so() {
    assert!(parse_cityjson(br#"{"type":"CityJSON","version":"0.5","CityObjects":{},"vertices":[]}"#, None).unwrap_err().contains("version"));
    assert!(parse_cityjson(br#"{"type":"FeatureCollection"}"#, None).is_err());
    assert!(parse_cityjson(br#"{"type":"CityJSON","version":"2.0","CityObjects":{},"vertices":[]}"#, None).is_err());
    // an index beyond the vertex list is counted and the object is lost
    let doc = br#"{"type":"CityJSON","version":"1.1","CityObjects":{"a":{"type":"Building","geometry":[{"type":"MultiSurface","lod":2,"boundaries":[[[0,1,9]]]}]}},
        "vertices":[[0,0,0],[1,0,0],[0,1,0]]}"#;
    assert!(parse_cityjson(doc, None).is_err());
    // version 1.0 numbers for the level of detail, no transform
    let ok = br#"{"type":"CityJSON","version":"1.0","CityObjects":{"a":{"type":"Building","geometry":[{"type":"MultiSurface","lod":2,"boundaries":[[[0,1,2]]]}]}},
        "vertices":[[0,0,0],[4,0,0],[0,3,0]]}"#;
    let p = parse_cityjson(ok, None).unwrap();
    assert_eq!((p.items[0].lod, p.items.len()), (2.0, 1));
}

// --- bodies -------------------------------------------------------------------------------

fn square(x0: f64, y0: f64, s: f64) -> Vec<[f64; 3]> {
    vec![[x0, y0, 0.0], [x0 + s, y0, 0.0], [x0 + s, y0 + s, 0.0], [x0, y0 + s, 0.0]]
}

#[test]
fn a_footprint_with_a_courtyard_is_extruded_into_a_closed_solid() {
    let m = extrude(&square(0.0, 0.0, 10.0), &[square(4.0, 4.0, 2.0)], 3.0, 5.0).unwrap();
    assert!(near(volume(&m), (100.0 - 4.0) * 5.0, 1e-9), "{}", volume(&m));
    assert!(m.p.iter().all(|p| p[2] == 3.0 || p[2] == 8.0));
    // either winding of the input gives the same outward solid
    let mut rev = square(0.0, 0.0, 10.0);
    rev.reverse();
    let m2 = extrude(&rev, &[], 0.0, 2.0).unwrap();
    assert!(near(volume(&m2), 200.0, 1e-9));
    assert!(extrude(&square(0.0, 0.0, 10.0), &[], 0.0, 0.0).is_none());
    assert!(extrude(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], &[], 0.0, 1.0).is_none());
    // a concave L
    let l = vec![[0.0, 0.0, 0.0], [6.0, 0.0, 0.0], [6.0, 2.0, 0.0], [2.0, 2.0, 0.0], [2.0, 6.0, 0.0], [0.0, 6.0, 0.0]];
    assert!(near(volume(&extrude(&l, &[], 0.0, 3.0).unwrap()), 20.0 * 3.0, 1e-9));
}

#[test]
fn a_planar_face_in_any_direction_is_triangulated_facing_its_normal() {
    // a wall at x = 0 whose normal is +x, with a window hole
    let outer = vec![[0.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0, 6.0, 3.0], [0.0, 0.0, 3.0]];
    let hole = vec![[0.0, 2.0, 1.0], [0.0, 3.0, 1.0], [0.0, 3.0, 2.0], [0.0, 2.0, 2.0]];
    let t = triangulate_face(&[outer.clone(), hole.clone()]).unwrap();
    let flat: Vec<[f64; 3]> = outer.iter().chain(hole.iter()).copied().collect();
    let mut area = 0.0;
    for tr in &t {
        let (a, b, c) = (flat[tr[0]], flat[tr[1]], flat[tr[2]]);
        let n = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            0.0,
            0.0,
        ];
        assert!(n[0] > 0.0, "every triangle looks along +x");
        area += n[0] / 2.0;
    }
    assert!(near(area, 18.0 - 1.0, 1e-9), "{area}");
    assert!(triangulate_face(&[vec![[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]]]).is_none());
    assert!(triangulate_face(&[vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]]).is_none());
}

#[test]
fn bodies_of_items() {
    let p = parse_geojson(GEOJSON.as_bytes(), None, 3.0).unwrap();
    let mut it = p.items.into_iter().find(|i| i.id == "way/1").unwrap();
    for r in &mut it.rings {
        for q in r.iter_mut() {
            q[2] = 0.0;
        }
    }
    // degrees as metres: only the shape is of interest here
    let b = body(&it).unwrap();
    assert!(volume(&b) > 0.0);
    it.height = 0.0;
    let flat = body(&it).unwrap();
    assert!(flat.p.iter().all(|p| p[2] == 0.0) && volume(&flat).abs() < 1e-12);
    it.closed = false;
    assert!(body(&it).is_none());
}

#[test]
fn distances_and_areas_of_items() {
    let it = Item {
        kind: Kind::Building,
        height: 10.0,
        closed: true,
        rings: vec![square(0.0, 0.0, 10.0), square(4.0, 4.0, 2.0)],
        ..Default::default()
    };
    assert!(near(it.footprint_area(), 96.0, 1e-9));
    assert!(near(it.length(), 40.0, 1e-9));
    assert_eq!(it.distance_xy(5.0, 1.0).unwrap().0, 0.0, "inside the footprint");
    let (d, q) = it.distance_xy(13.0, 5.0).unwrap();
    assert!(near(d, 3.0, 1e-12) && q == [10.0, 5.0]);
    let (d, _) = it.distance_xy(5.0, 5.0).unwrap();
    assert!(near(d, 1.0, 1e-12), "in the courtyard: to its wall");
    let line = Item { kind: Kind::Road, rings: vec![vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]], ..Default::default() };
    assert!(near(line.distance_xy(5.0, 3.0).unwrap().0, 3.0, 1e-12));
    assert!(near(line.distance_xy(-4.0, 3.0).unwrap().0, 5.0, 1e-12));
    assert!(near(line.length(), 10.0, 1e-12) && line.footprint_area() == 0.0);
}

// --- import into a project ----------------------------------------------------------------

fn opts() -> Options {
    Options::default()
}

#[test]
fn geojson_into_a_fresh_project_chooses_the_zone_and_the_base_point() {
    let mut m = Model::open(":memory:").unwrap();
    let p = prepare(GEOJSON.as_bytes(), "data/blocks.geojson", &opts(), &m).unwrap();
    assert_eq!((p.name.as_str(), p.source.as_str(), p.format), ("blocks", "blocks.geojson", "geojson"));
    assert_eq!((p.src_crs.as_str(), p.project_crs.as_str()), ("EPSG:4326", "EPSG:32632"));
    assert_eq!((p.counts.building, p.counts.parcel, p.counts.road, p.counts.green), (4, 1, 1, 1));
    assert_eq!((p.no_height, p.skipped), (1, 1));
    let (e, n) = p.origin.unwrap();
    assert!(e % 100.0 == 0.0 && n % 100.0 == 0.0 && e > 600_000.0 && n > 5_000_000.0, "{e} {n}");
    let layer = Layer::from_json(&p.layer).unwrap();
    for q in layer.items.iter().flat_map(|i| i.rings.iter().flatten()) {
        assert!(q[0].abs() < 300.0 && q[1].abs() < 300.0 && !q[2].is_nan(), "{q:?}");
    }
    let a = layer.items.iter().find(|i| i.id == "way/1").unwrap();
    assert!((160.0..170.0).contains(&a.footprint_area()), "14.8 m by 11.1 m: {}", a.footprint_area());
    assert_eq!(a.height, 12.5);
    p.apply(&mut m).unwrap();
    let s = m.site().unwrap();
    assert_eq!((s.crs_code.as_str(), s.crs_name.as_str()), ("EPSG:32632", "WGS 84 / UTM zone 32N"));
    assert_eq!(s.base.0, e);
    assert!(near(s.latitude, 48.1375, 0.001) && near(s.longitude, 11.577, 0.001));
    assert_eq!(m.site_layers().unwrap().len(), 1);
    // one undo step takes the georeference and the layer back
    m.undo().unwrap();
    assert!(m.site_layers().unwrap().is_empty());
    let s = m.site().unwrap();
    assert_eq!((s.base.0, s.crs_code.as_str(), s.latitude), (0.0, "", 0.0));
}

fn site(north: f64) -> SiteProps {
    SiteProps {
        base: (691_000.0, 5_335_000.0, 520.0),
        crs_code: "EPSG:25832".into(),
        crs_name: "ETRS89 / UTM zone 32N".into(),
        north_deg: north,
        ..Default::default()
    }
}

fn extent(l: &Layer) -> ([f64; 2], [f64; 2]) {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in l.items.iter().flat_map(|i| i.rings.iter().flatten()) {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

#[test]
fn cityjson_in_the_system_of_the_project_lands_where_the_base_point_says() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_site(&site(0.0)).unwrap();
    let p = prepare(CITY.as_bytes(), "lod2.city.json", &opts(), &m).unwrap();
    assert_eq!((p.name.as_str(), p.src_crs.as_str(), p.project_crs.as_str()), ("lod2", "EPSG:25832", "EPSG:25832"));
    assert!(p.geo.is_none(), "the project already has its base point and system");
    assert_eq!((p.counts.building, p.counts.road), (1, 1));
    let l = Layer::from_json(&p.layer).unwrap();
    assert_eq!(extent(&l), ([-5.0, -6.0], [30.0, 8.0]));
    let h = l.items.iter().find(|i| i.id == "house-1").unwrap();
    assert!(near(h.base_z(), 0.0, 1e-9) && near(h.top_z(), 9.0, 1e-9), "heights are relative to the base point: {} {}", h.base_z(), h.top_z());
    // true north 90 degrees: the project x axis points to map north
    let mut m2 = Model::open(":memory:").unwrap();
    m2.set_site(&site(90.0)).unwrap();
    let l2 = Layer::from_json(&prepare(CITY.as_bytes(), "lod2.city.json", &opts(), &m2).unwrap().layer).unwrap();
    assert_eq!(extent(&l2), ([-8.0, -5.0], [6.0, 30.0]));
}

#[test]
fn flat_features_follow_the_terrain() {
    let mut m = Model::open(":memory:").unwrap();
    let pts = vec![(-1000.0, -1000.0, 7.0), (1000.0, -1000.0, 7.0), (1000.0, 1000.0, 7.0), (-1000.0, 1000.0, 7.0)];
    m.add_toposolid(&TopoSpec { name: "T".into(), thickness: 1.0, material: "earth".into(), points: pts, ..Default::default() }).unwrap();
    let p = prepare(GEOJSON.as_bytes(), "blocks.geojson", &opts(), &m).unwrap();
    let l = Layer::from_json(&p.layer).unwrap();
    assert!(l.items.iter().flat_map(|i| i.rings.iter().flatten()).all(|q| q[2] == 7.0));
    assert!(p.notes.iter().any(|n| n.contains("terrain")));
}

#[test]
fn features_past_the_edge_of_the_terrain_take_the_height_of_its_nearest_vertex() {
    let mut m = Model::open(":memory:").unwrap();
    // a terrain of a few metres with a slope: most of the features lie outside it
    let pts = vec![(-1.0, -1.0, 7.0), (1.0, -1.0, 7.0), (1.0, 1.0, 9.0), (-1.0, 1.0, 9.0)];
    m.add_toposolid(&TopoSpec { name: "T".into(), thickness: 1.0, material: "earth".into(), points: pts, ..Default::default() }).unwrap();
    let p = prepare(GEOJSON.as_bytes(), "blocks.geojson", &opts(), &m).unwrap();
    let l = Layer::from_json(&p.layer).unwrap();
    let zs: Vec<f64> = l.items.iter().flat_map(|i| i.rings.iter().flatten()).map(|q| q[2]).collect();
    assert!(zs.iter().all(|z| (7.0..=9.0).contains(z)), "no point falls to the datum: {zs:?}");
}

#[test]
fn import_choices_and_refusals() {
    let m = Model::open(":memory:").unwrap();
    let p = prepare(GEOJSON.as_bytes(), "b.geojson", &Options { default_height: Some(9.0), name: Some(" Neighbours ".into()), ..opts() }, &m).unwrap();
    assert_eq!((p.no_height, p.name.as_str()), (0, "Neighbours"));
    let l = Layer::from_json(&p.layer).unwrap();
    assert_eq!(l.items.iter().find(|i| i.id == "way/4").unwrap().height, 9.0);
    let p = prepare(GEOJSON.as_bytes(), "b.geojson", &Options { kind: Some(Kind::Parcel), ..opts() }, &m).unwrap();
    assert_eq!(p.counts.parcel, 7);
    // coordinates already in the project system: no conversion, the far survey is still moved
    let p = prepare(CITY.as_bytes(), "c.city.json", &Options { crs: Some("project".into()), ..opts() }, &m).unwrap();
    assert!(p.project_crs.is_empty() && p.origin.is_some());
    assert!(p.notes.iter().any(|n| n.contains("no coordinate system")));
    let e = prepare(CITY.as_bytes(), "c.city.json", &Options { crs: Some("EPSG:28992".into()), ..opts() }, &m).unwrap_err();
    assert!(e.contains("datum"), "{e}");
    assert!(prepare(b"{}", "x.json", &opts(), &m).is_err());
    assert!(prepare(b"garbage", "x.json", &opts(), &m).is_err());
    // a project system the build cannot convert into is named
    let mut m2 = Model::open(":memory:").unwrap();
    m2.set_site(&SiteProps { crs_code: "EPSG:27700".into(), ..Default::default() }).unwrap();
    assert!(prepare(GEOJSON.as_bytes(), "b.geojson", &opts(), &m2).unwrap_err().contains("project's coordinate system"));
}

// --- sun and shadows ----------------------------------------------------------------------

#[test]
fn the_sun_stands_where_the_calendar_says() {
    assert_eq!(day_of_year(2026, 1, 1), Some(1));
    assert_eq!(day_of_year(2026, 12, 31), Some(365));
    assert_eq!(day_of_year(2028, 12, 31), Some(366));
    assert_eq!(day_of_year(2026, 2, 29), None);
    assert_eq!(day_of_year(2026, 13, 1), None);
    // equinox noon at the equator on the prime meridian: the sun is overhead
    let s = sun_position(0.0, 0.0, 79, 12.0);
    assert!(s.elevation_deg > 85.0, "{s:?}");
    // Munich at the summer solstice, solar noon (about 11:15 UTC): high in the south
    let s = sun_position(48.14, 11.58, 172, 11.25);
    assert!(near(s.elevation_deg, 65.3, 1.0) && near(s.azimuth_deg, 180.0, 5.0), "{s:?}");
    // morning: in the east, and the vector agrees
    let m = sun_position(48.14, 11.58, 172, 5.0);
    assert!(m.azimuth_deg > 45.0 && m.azimuth_deg < 100.0 && m.dir()[0] > 0.5, "{m:?}");
    // the project turned by 90 degrees sees the south as its +x
    let d = to_project([0.0, -1.0, 0.0], 90.0);
    assert!(near(d[0], 1.0, 1e-12) && near(d[1], 0.0, 1e-12));
}

fn tall_block() -> Layer {
    Layer {
        items: vec![
            Item {
                kind: Kind::Building,
                height: 20.0,
                lod: 1.0,
                closed: true,
                rings: vec![vec![[-50.0, 0.0, 0.0], [50.0, 0.0, 0.0], [50.0, 10.0, 0.0], [-50.0, 10.0, 0.0]]],
                ..Default::default()
            },
            // a building with no height has no body and casts nothing
            Item { kind: Kind::Building, closed: true, rings: vec![square(100.0, 100.0, 5.0)], ..Default::default() },
            Item { kind: Kind::Parcel, closed: true, rings: vec![square(0.0, 0.0, 5.0)], ..Default::default() },
        ],
    }
}

#[test]
fn a_block_shades_the_ground_north_of_it_in_winter() {
    let l = tall_block();
    let occ = Occluders::from_layers([&l]);
    assert_eq!(occ.len(), 1);
    let none = Occluders::default();
    // winter solstice at 48 degrees: about 8 h of sun
    let free = none.sunlit_hours([0.0, 20.0, 0.0], 48.0, 355, 0.0, 5.0);
    assert!(near(free, 8.2, 0.3), "{free}");
    let north = occ.sunlit_hours([0.0, 20.0, 0.0], 48.0, 355, 0.0, 5.0);
    let south = occ.sunlit_hours([0.0, -20.0, 0.0], 48.0, 355, 0.0, 5.0);
    assert!(north < 2.0, "behind a 20 m block: {north}");
    assert!(near(south, free, 0.2), "in front of it: {south} {free}");
    // summer: a day of 15.8 h
    let summer = none.sunlit_hours([0.0, 20.0, 0.0], 48.0, 172, 0.0, 5.0);
    assert!(near(summer, 15.8, 0.3), "{summer}");
    // a ray straight up is free, one into the block is not
    assert!(!occ.shadowed([0.0, 20.0, 0.0], [0.0, 0.0, 1.0]));
    assert!(occ.shadowed([0.0, 20.0, 0.0], [0.0, -1.0, 0.5]));
}
