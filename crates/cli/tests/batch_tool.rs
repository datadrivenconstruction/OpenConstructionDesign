// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool --batch`: a list of tool calls in one process on one project, each answer reported.
#![cfg(feature = "ai")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-batch-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fixture(dir: &Path) -> PathBuf {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let layers = [LayerSpec { material: "masonry".into(), thickness: 0.2 }];
    let wt = m.add_wall_type("W200", &layers).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    m.add_wall(&w).unwrap();
    let p = dir.join("fixture.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    p
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).arg("--quiet").arg("--json").output().unwrap()
}

fn walls(p: &Path) -> i64 {
    let m = Model::open(p.to_str().unwrap()).unwrap();
    m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

fn wall_call(b: f64) -> Value {
    json!({"tool": "create_elements", "args": {"title": "Wall", "cat": "wall", "items": [{"a": [0, 3], "b": [b, 3]}]}})
}

fn write(dir: &Path, calls: &Value) -> PathBuf {
    let f = dir.join("calls.json");
    std::fs::write(&f, calls.to_string()).unwrap();
    f
}

#[test]
fn a_list_of_calls_runs_in_one_process_and_applies_as_one_step() {
    let d = tmp("ok");
    let proj = fixture(&d);
    let calls = json!([wall_call(4.0), wall_call(6.0), {"tool": "query_elements", "args": {"filter": "wall"}}]);
    let f = write(&d, &calls);
    let out = d.join("out.ddc");
    let o = ddc(&["tool", "--batch", f.to_str().unwrap(), "--project", proj.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["calls"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(v["calls"][0]["queued"], 1, "{v}");
    assert_eq!(v["calls"][2]["tool"], "query_elements", "{v}");
    assert_eq!(v["saved"], true, "{v}");
    assert_eq!(walls(&out), 3);
    assert_eq!(walls(&proj), 1, "the project is never written");
}

#[test]
fn a_failed_call_applies_nothing_and_every_answer_is_still_reported() {
    let d = tmp("fail");
    let proj = fixture(&d);
    let bad = json!({"tool": "create_elements", "args": {"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [0, 0]}]}});
    let f = write(&d, &json!([wall_call(4.0), bad, wall_call(6.0)]));
    let out = d.join("out.ddc");
    let o = ddc(&["tool", "--batch", f.to_str().unwrap(), "--project", proj.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stdout));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let errs: Vec<bool> = v["calls"].as_array().unwrap().iter().map(|c| c["error"].as_bool().unwrap()).collect();
    assert_eq!(errs, [false, true, false], "{v}");
    assert_eq!(v["saved"], false, "{v}");
    assert!(!out.exists(), "a failed batch saves no file");
}

#[test]
fn a_call_that_does_not_fit_its_schema_runs_nothing() {
    let d = tmp("schema");
    let proj = fixture(&d);
    let f = write(&d, &json!([wall_call(4.0), {"tool": "no_such_tool", "args": {}}]));
    let o = ddc(&["tool", "--batch", f.to_str().unwrap(), "--project", proj.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["rejected"][0]["call"], 2, "{v}");
}
