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
    Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).arg("--quiet").arg("--json").output().unwrap()
}

fn walls(p: &Path) -> i64 {
    let m = Model::open(p.to_str().unwrap()).unwrap();
    m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

/// A change made in the editor: the elements in the file are a person's from here on.
fn by_hand(p: &Path) {
    let mut m = ddc_model::Model::open(p.to_str().unwrap()).unwrap();
    let n = m.level_list().unwrap().len();
    m.add_level(&format!("By hand {n}"), 40.0 + n as f64).unwrap();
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

#[test]
fn a_mass_deletion_is_not_saved_and_a_small_one_is_counted() {
    let d = tmp("mass");
    let proj = fixture(&d);
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let items: Vec<Value> = (1..60).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
    let made = json!({"title": "Walls", "cat": "wall", "items": items}).to_string();
    let full = d.join("full.ddc");
    let o = ddc(&["tool", "create_elements", &made, "--project", &s(&proj), "--out", &s(&full)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    by_hand(&full);
    let run = |target: Value, batch: bool| {
        let args = json!({"title": "Delete walls", "target": target});
        let calls = s(&write(&d, &json!([{"tool": "delete_elements", "args": args}])));
        let (args, out) = (args.to_string(), d.join("out.ddc"));
        let _ = std::fs::remove_file(&out);
        let what = if batch { ["--batch", calls.as_str()] } else { ["delete_elements", args.as_str()] };
        let o = ddc(&["tool", what[0], what[1], "--project", &s(&full), "--out", &s(&out)]);
        (o.status.code(), serde_json::from_slice::<Value>(&o.stdout).unwrap(), out)
    };
    for batch in [false, true] {
        let (code, v, out) = run(json!({"filter": "category=wall"}), batch);
        assert_eq!((code, &v["saved"]), (Some(2), &json!(false)), "{v}");
        assert!(v.to_string().contains("deletes 60 of 60") && !out.exists(), "{v}");
        let (code, v, out) = run(json!({"refs": ["wall:1", "wall:2"]}), batch);
        assert_eq!((code, &v["saved"], &v["deleted"]), (Some(0), &json!(true), &json!(2)), "{v}");
        assert_eq!((walls(&out), walls(&full)), (58, 60));
    }
}

#[test]
fn only_a_change_in_the_editor_starts_the_count_of_deletions_anew() {
    let d = tmp("routes");
    let proj = fixture(&d);
    let f = |n: &str| d.join(format!("{n}.ddc")).to_string_lossy().into_owned();
    let ok = |args: &[&str]| {
        let o = ddc(args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    };
    let items: Vec<Value> = (1..100).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
    let made = json!({"title": "Walls", "cat": "wall", "items": items}).to_string();
    ok(&["tool", "create_elements", &made, "--project", proj.to_str().unwrap(), "--out", &f("a")]);
    by_hand(Path::new(&f("a")));
    let delete = |from: &str, to: &str, ids: std::ops::Range<i64>| {
        let refs: Vec<String> = ids.map(|i| format!("wall:{i}")).collect();
        let args = json!({"title": "Delete walls", "target": {"refs": refs}}).to_string();
        let o = ddc(&["tool", "delete_elements", &args, "--project", &f(from), "--out", &f(to)]);
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let (code, text) = delete("a", "b", 1..41);
    assert_eq!(code, Some(0), "{text}");

    let lua = d.join("part.lua");
    std::fs::write(&lua, "part('p', extrude(profile.rect(0.2, 0.2), vec3(0, 200, 0), vec3(2, 200, 0)))\n").unwrap();
    ok(&["run", &f("b"), lua.to_str().unwrap(), "--out", &f("run")]);
    let picture = d.join("p.png");
    std::fs::write(&picture, b"png").unwrap();
    let texture = format!("file:{}", picture.display());
    ok(&["material", &f("b"), "masonry", "--texture", &texture, "--size", "2", "--out", &f("material")]);
    for from in ["b", "run", "material"] {
        let (code, text) = delete(from, "out", 41..81);
        assert!(code == Some(2) && text.contains("deletes 80 of 100") && !Path::new(&f("out")).exists(), "{from}: {text}");
    }
    by_hand(Path::new(&f("run")));
    let (code, text) = delete("run", "out", 41..81);
    assert_eq!(code, Some(0), "{text}");
    let _ = std::fs::remove_dir_all(&d);
}
