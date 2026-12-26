// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool` as an architect uses it between levels: walls drawn up to the next level follow
//! that level when it moves, a level may be named by its id as a number, a scale as a number,
//! doors and windows take their sizes from the type library.
#![cfg(feature = "ai")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{LayerSpec, Model};
use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-level-walls-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Three levels 3 m apart and one wall type; ids of the levels.
fn fixture(dir: &Path) -> (PathBuf, [i64; 3]) {
    let mut m = Model::open(":memory:").unwrap();
    let l = [
        m.add_level("Level 1", 0.0).unwrap(),
        m.add_level("Level 2", 3.0).unwrap(),
        m.add_level("Level 3", 6.0).unwrap(),
    ];
    let layers = [LayerSpec { material: "masonry".into(), thickness: 0.2 }];
    m.add_wall_type("W200", &layers).unwrap();
    let p = dir.join("fixture.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    (p, l)
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).arg("--quiet").output().unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn write(tool: &str, args: &Value, from: &Path, to: &Path) {
    let o = ddc(&["tool", tool, &args.to_string(), "--project", s(from), "--out", s(to)]);
    assert_eq!(o.status.code(), Some(0), "{tool} {args}: {}", text(&o));
}

fn heights(p: &Path) -> Vec<f64> {
    let m = Model::open(s(p)).unwrap();
    let mut st = m.sql().prepare("SELECT height FROM wall ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(|h| h.unwrap()).collect()
}

#[test]
fn walls_up_to_the_next_level_follow_it_and_a_level_id_may_be_a_number() {
    let d = tmp("follow");
    let (proj, [l1, l2, _]) = fixture(&d);
    let a = d.join("a.ddc");
    let items = json!([
        {"level": l1, "a": [0, 0], "b": [6, 0]},
        {"level": l1, "a": [0, 4], "b": [6, 4], "height": 1.1},
        {"level": l2, "a": [0, 0], "b": [6, 0]},
    ]);
    write("create_elements", &json!({"title": "Walls", "cat": "wall", "items": items}), &proj, &a);
    assert_eq!(heights(&a), vec![3.0, 1.1, 3.0], "without a height a wall reaches the level above");

    let b = d.join("b.ddc");
    write("edit_level", &json!({"title": "Raise", "level": l2, "elevation": 3.3}), &a, &b);
    let h = heights(&b);
    assert!((h[0] - 3.3).abs() < 1e-9 && (h[2] - 2.7).abs() < 1e-9, "tops stay on their levels: {h:?}");
    assert_eq!(h[1], 1.1, "a parapet keeps its own height");

    let o = ddc(&["tool", "get_element", r#"{"ref":"wall:1"}"#, "--project", s(&b), "--json"]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", text(&o)));
    assert_eq!(v["result"]["top"]["level"]["id"], json!(l2), "{v}");
    assert_eq!(v["result"]["top"]["offset"], json!(0), "{v}");
}

#[test]
fn a_scale_as_a_number_passes_and_a_level_unknown_by_id_is_named() {
    let d = tmp("scale");
    let (proj, _) = fixture(&d);
    let a = d.join("a.ddc");
    let wall = json!([{"a": [0, 0], "b": [6, 0]}, {"a": [6, 0], "b": [6, 4]}]);
    write("create_elements", &json!({"title": "Walls", "cat": "wall", "items": wall}), &proj, &a);
    let set = json!({"title": "Set", "scale": 100, "sections": false, "elevations": false});
    let o = ddc(&["tool", "create_drawing_set", &set.to_string(), "--project", s(&a)]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let o = ddc(&["tool", "edit_level", r#"{"title":"T","level":99,"elevation":1}"#, "--project", s(&a)]);
    assert_ne!(o.status.code(), Some(0));
    assert!(text(&o).contains("no level 99"), "{}", text(&o));

    let o = ddc(&["tool", "describe_category", r#"{"cat":"door"}"#, "--project", s(&a), "--json"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"entrance\""), "{}", text(&o));
    let b = d.join("b.ddc");
    let win = json!([{"wall": "wall:1", "along": 1.0, "type": "Double casement"}, {"wall": "wall:1", "along": 3.5, "type": "bathroom", "sill": 1.6}]);
    write("create_elements", &json!({"title": "Windows", "cat": "window", "items": win}), &a, &b);
    let m = Model::open(s(&b)).unwrap();
    let mut st = m.sql().prepare("SELECT width, height, sill FROM opening ORDER BY id").unwrap();
    let got: Vec<(f64, f64, f64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|r| r.unwrap()).collect();
    assert_eq!(got, vec![(1.2, 1.4, 0.9), (0.6, 0.6, 1.6)], "library sizes, the item's own sill wins");
}
