// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool history_recent | undo_step | redo_step`: an external agent takes back its own steps
//! on a file, and never the person's own edits without saying so.
#![cfg(feature = "ai")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-undo-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A project of the person's: one level and two walls, each its own journal step.
fn fixture(dir: &Path) -> PathBuf {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let layers = [LayerSpec { material: "masonry".into(), thickness: 0.2 }];
    let wt = m.add_wall_type("W200", &layers).unwrap();
    for (a, b) in [((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))] {
        let w = WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&w).unwrap();
    }
    let p = dir.join("fixture.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    p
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

/// The tool's own JSON answer, exit code 0 required.
fn answer(args: &[&str]) -> Value {
    let o = ddc(args);
    assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    v["result"].clone()
}

fn walls(p: &Path) -> i64 {
    let m = Model::open(s(p)).unwrap();
    m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

fn history(p: &Path) -> Value {
    answer(&["tool", "history_recent", r#"{"limit":3}"#, "--project", s(p), "--json"])
}

#[test]
fn an_agent_takes_back_its_own_step_and_the_persons_only_when_told() {
    let d = tmp("flow");
    let proj = fixture(&d);
    assert_eq!(walls(&proj), 2);

    // before any change of the assistant every step is the person's
    let h = history(&proj);
    assert_eq!(h["steps"][0]["by"], "person", "{h}");
    assert_eq!(h["next_undo"]["needs_person_step"], true, "{h}");

    // the assistant draws a wall; the step is listed as its own
    let a = d.join("a.ddc");
    let args = r#"{"title":"Wall","cat":"wall","items":[{"a":[0,0],"b":[5,3]}]}"#;
    let o = ddc(&["tool", "create_elements", args, "--project", s(&proj), "--out", s(&a)]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(walls(&a), 3);
    let h = history(&a);
    assert_eq!(h["steps"][0]["by"], "assistant", "{h}");
    assert_eq!(h["steps"][0]["newest"], true, "{h}");
    assert_eq!(h["steps"][1]["by"], "person", "{h}");
    let mine = h["steps"][0]["step"].as_i64().unwrap();
    let theirs = h["steps"][1]["step"].as_i64().unwrap();
    assert!(theirs < mine);

    // an older step cannot be taken out of the middle
    let o = ddc(&["tool", "undo_step", &json!({"step": theirs}).to_string(), "--project", s(&a), "--out", s(&d.join("x.ddc"))]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("not the newest"), "{}", text(&o));

    // without --out nothing is written and the answer says so
    let no_out = answer(&["tool", "undo_step", &json!({"step": mine}).to_string(), "--project", s(&a), "--json"]);
    assert_eq!(no_out["undo"], "not done", "{no_out}");
    assert_eq!(walls(&a), 3);

    // with --out its own step goes
    let b = d.join("b.ddc");
    let done = answer(&["tool", "undo_step", &json!({"step": mine}).to_string(), "--project", s(&a), "--out", s(&b), "--json"]);
    assert_eq!(done["undo"], "done", "{done}");
    assert_eq!(done["by"], "assistant", "{done}");
    assert_eq!(walls(&b), 2);
    assert_eq!(walls(&a), 3, "the input stays");
    let h = history(&b);
    assert_eq!(h["steps"][0]["step"].as_i64().unwrap(), theirs, "{h}");
    assert_eq!(h["steps"][0]["by"], "person", "{h}");

    // the person's own edit is refused, and named, unless the caller says it knows
    let c = d.join("c.ddc");
    let o = ddc(&["tool", "undo_step", &json!({"step": theirs}).to_string(), "--project", s(&b), "--out", s(&c)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("person's own edit"), "{}", text(&o));
    assert!(!c.exists(), "a refused undo saves nothing");
    let said = answer(&[
        "tool", "undo_step", &json!({"step": theirs, "person_step": true}).to_string(),
        "--project", s(&b), "--out", s(&c), "--json",
    ]);
    assert_eq!(said["by"], "person", "{said}");
    assert!(said["note"].as_str().unwrap().contains("person's own edit"), "{said}");
    assert_eq!(walls(&c), 1);
}

#[test]
fn a_file_run_has_no_redo_and_says_why() {
    let d = tmp("redo");
    let proj = fixture(&d);
    let o = ddc(&["tool", "redo_step", "{}", "--project", s(&proj), "--out", s(&d.join("r.ddc"))]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("no redo"), "{}", text(&o));
}

#[test]
fn the_listing_offers_the_history_tools() {
    let o = ddc(&["tool", "list", "--json"]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let find = |n: &str| v["tools"].as_array().unwrap().iter().find(|t| t["name"] == n).cloned();
    assert_eq!(find("history_recent").unwrap()["access"], "read");
    assert_eq!(find("undo_step").unwrap()["access"], "write");
    assert_eq!(find("redo_step").unwrap()["access"], "write");
}
