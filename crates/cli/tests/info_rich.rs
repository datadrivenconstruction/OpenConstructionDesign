// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc info` reports units, the extent and what every level holds.

use std::path::PathBuf;
use std::process::Command;

use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::Value;

// one folder per test: the tests run in parallel and each rebuilds its folder
fn project(test: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-info-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    m.add_level("L1", 3.0).unwrap();
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
    for (a, b) in [((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))] {
        let w = WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&w).unwrap();
    }
    let p = d.join("p.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    p
}

fn run(p: &PathBuf, json: bool) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"));
    c.args(["info", p.to_str().unwrap(), "--quiet"]);
    if json {
        c.arg("--json");
    }
    String::from_utf8(c.output().unwrap().stdout).unwrap()
}

#[test]
fn info_has_units_extent_and_per_level_categories() {
    let p = project("units");
    let v: Value = serde_json::from_str(&run(&p, true)).unwrap();
    assert_eq!(v["units"]["length"], "m");
    let size = v["bbox"]["size"].as_array().expect("bbox of the walls");
    assert!(size[0].as_f64().unwrap() >= 5.0 && size[2].as_f64().unwrap() >= 3.0, "{size:?}");
    let lv = v["levels"].as_array().unwrap();
    assert_eq!(lv[0]["name"], "L0");
    assert_eq!(lv[0]["categories"]["wall"]["count"], 2);
    let len = lv[0]["categories"]["wall"]["length"].as_f64().unwrap();
    assert!((len - 9.0).abs() < 1e-9, "wall length {len}");
    assert!(lv[0]["categories"]["wall"]["volume"].is_f64());
    assert!(lv[1]["categories"].as_object().unwrap().is_empty());
    let t = run(&p, false);
    assert!(t.contains("bbox:"), "no bbox: {t}");
    assert!(t.contains("units:"), "no units: {t}");
    assert!(t.contains("wall: 2"), "no wall count: {t}");
}

#[test]
fn info_verify_checks_the_saved_checksum_and_leaves_the_file_as_it_is() {
    let p = project("verify");
    let verify = |p: &PathBuf| {
        let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(["info", p.to_str().unwrap(), "--verify", "--json", "--quiet"]).output().unwrap();
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        (v["verify"]["status"].as_str().unwrap_or_default().to_string(), o.status.code())
    };
    let before = std::fs::read(&p).unwrap();
    assert_eq!(verify(&p), ("ok".to_string(), Some(0)), "a save writes the checksum");
    assert!(std::fs::read(&p).unwrap() == before, "--verify changed the file");
    // an edit behind the program's back: the content no longer matches the checksum
    let m = Model::open(p.to_str().unwrap()).unwrap();
    m.sql().execute("UPDATE wall SET height = height + 1", []).unwrap();
    drop(m);
    assert_eq!(verify(&p), ("mismatch".to_string(), Some(2)));
}

#[test]
fn a_room_without_a_closed_boundary_is_named_not_silent() {
    let p = project("rooms_open");
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    let lv: i64 = m.sql().query_row("SELECT id FROM level WHERE name='L0'", [], |r| r.get(0)).unwrap();
    let spec = ddc_model::RoomSpec { level: lv, name: "R".into(), number: "1".into(), point: (2.5, 2.0), height: 3.0 };
    let room = m.add_room(&spec).unwrap();
    drop(m);
    let v: Value = serde_json::from_str(&run(&p, true)).unwrap();
    assert_eq!(v["rooms_open"], serde_json::json!([room]), "the same room_open as the editor's checks");
    let t = run(&p, false);
    assert!(t.contains(&format!("rooms not enclosed (room_open): 1 ({room})")), "{t}");
}

#[test]
fn info_verify_fails_on_a_network_that_cannot_be_built() {
    let p = project("verify_network");
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    let lv: i64 = m.sql().query_row("SELECT id FROM level WHERE name='L0'", [], |r| r.get(0)).unwrap();
    let s = m.add_mep_system("CW", ddc_model::SystemKind::SupplyAir).unwrap();
    let duct = ddc_geom::mep::Section::new(ddc_geom::mep::Domain::Duct, ddc_geom::mep::Shape::Rect { w: 0.4, h: 0.25 });
    let mut ids = vec![];
    for pts in [vec![(0.0, 0.0, 4.5), (0.0, 0.0, 2.7)], vec![(0.0, 0.0, 2.7), (4.0, 0.0, 2.7)]] {
        ids.push(m.add_mep_run(&ddc_model::RunSpec::new(s, lv, duct, pts)).unwrap());
    }
    // as an earlier release could leave it: a hump that starts almost back up the riser
    let mut spec = m.mep_run(ids[1]).unwrap();
    spec.points = vec![(0.0, 0.0, 2.7), (0.02, 0.0, 3.375), (0.72, 0.0, 3.375), (1.395, 0.0, 2.7), (4.0, 0.0, 2.7)];
    m.update_mep_run(ids[1], &spec).unwrap();
    assert!(m.mep_network(None).is_err());
    let p = p.with_file_name("broken.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    drop(m);
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(["info", p.to_str().unwrap(), "--verify", "--json", "--quiet"]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["network_faults"][0].as_str().unwrap_or_default().contains("CW"), "{v}");
    assert_eq!(v["verify"]["status"], "unbuildable", "{v}");
    assert_eq!(o.status.code(), Some(2), "{v}");
}
