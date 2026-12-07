// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc info` reports units, the extent and what every level holds.

use std::path::PathBuf;
use std::process::Command;

use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::Value;

fn project() -> PathBuf {
    // one folder per call: tests of one process run in parallel
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("ddc-cli-info-{}-{n}", std::process::id()));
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
    let p = project();
    let v: Value = serde_json::from_str(&run(&p, true)).unwrap();
    assert_eq!(v["units"]["length"], "m");
    let size = v["bbox"]["size"].as_array().expect("bbox of the walls");
    assert!(size[0].as_f64().unwrap() >= 5.0 && size[2].as_f64().unwrap() >= 3.0, "{size:?}");
    let lv = v["levels"].as_array().unwrap();
    assert_eq!(lv[0]["name"], "L0");
    assert_eq!(lv[0]["categories"]["wall"]["count"], 2);
    assert!(lv[0]["categories"]["wall"]["volume"].is_f64());
    assert!(lv[1]["categories"].as_object().unwrap().is_empty());
    let t = run(&p, false);
    assert!(t.contains("bbox:"), "no bbox: {t}");
    assert!(t.contains("units:"), "no units: {t}");
    assert!(t.contains("wall: 2"), "no wall count: {t}");
}

#[test]
fn a_room_without_a_closed_boundary_is_named_not_silent() {
    let p = project();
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
