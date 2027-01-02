// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc replay`: journal entries of one project applied onto another; exit 0 all, 1 stopped early.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::Model;
use ddc_ops::op::LevelOp;
use ddc_ops::{Actor, Envelope, Group, Len, Op};
use serde_json::Value;

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).arg("--quiet").output().unwrap()
}

fn level_env(name: &str, elev: f64) -> Envelope {
    let mut e = Envelope::new(Actor::Ai { session: "s-cli".into(), model: "any".into() }, &format!("Add level {name}"));
    e.groups.push(Group {
        id: 1,
        title: "Levels".into(),
        ops: vec![Op::Level(LevelOp::Create { slot: 1, name: name.into(), elevation: Len::m(elev) })],
        depends_on: vec![],
        why: String::new(),
    });
    e
}

fn save(m: &Model, p: &Path) {
    m.save_project_to(p, &mut |_, _| Ok(())).unwrap();
}

fn levels(p: &Path) -> Vec<String> {
    let dir = p.with_extension("open");
    let _ = std::fs::remove_file(&dir);
    let m = ddc_model::open_project_copy(p, &dir, false, &mut |_, _| Ok(())).unwrap();
    let m = m.model;
    let mut st = m.sql().prepare("SELECT name FROM level ORDER BY name").unwrap();
    let v: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    v
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-replay-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn replay_applies_entries_and_reports_a_gap() {
    let d = dir("a");
    let (from, into) = (d.join("from.ddc"), d.join("into.ddc"));
    let b = Model::open(":memory:").unwrap();
    save(&b, &into);
    let mut a = Model::open(":memory:").unwrap();
    let base = a.op_top().unwrap();
    a.apply_envelope(&level_env("R1", 0.0)).unwrap();
    a.apply_envelope(&level_env("R2", 3.0)).unwrap();
    save(&a, &from);
    let (f, i) = (from.to_str().unwrap(), into.to_str().unwrap());
    let base_s = base.to_string();

    let o = ddc(&["replay", f, i, "--after", &base_s, "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["applied"].as_array().map(Vec::len), Some(2), "{j}");
    assert!(j["stop"].is_null(), "{j}");
    let got = levels(&into);
    assert!(got.contains(&"R1".to_string()) && got.contains(&"R2".to_string()), "{got:?}");

    // the replayed steps are known as steps of a command, not of the editor
    let steps = ddc_model::tool_steps::ToolSteps::of(&Model::open(i).unwrap()).unwrap();
    assert!(!steps.is_empty() && !steps.own_top(), "{steps:?}");

    // a plain edit has no forward ops: replay stops there with exit 1
    a.add_level("R3", 6.0).unwrap();
    save(&a, &from);
    let fresh = d.join("fresh.ddc");
    save(&Model::open(":memory:").unwrap(), &fresh);
    let o = ddc(&["replay", f, fresh.to_str().unwrap(), "--after", &base_s, "--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["stop"]["kind"], "no_source", "{j}");
    assert_eq!(j["applied"].as_array().map(Vec::len), Some(2), "{j}");

    assert_eq!(ddc(&["replay", f]).status.code(), Some(2));
    assert_eq!(ddc(&["replay", f, i, "--after", "x"]).status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&d);
}

/// The setting of the project written into holds for its replay, unless the person says otherwise.
#[test]
fn replay_honours_the_setting_of_the_project() {
    let d = dir("kinds");
    let (from, into) = (d.join("from.ddc"), d.join("into.ddc"));
    let b = Model::open(":memory:").unwrap();
    b.set_ai_policy(ddc_model::access::KEY, "levels_grids").unwrap();
    save(&b, &into);
    let mut a = Model::open(":memory:").unwrap();
    let base = a.op_top().unwrap().to_string();
    a.apply_envelope(&level_env("R1", 0.0)).unwrap();
    save(&a, &from);
    let (f, i) = (from.to_str().unwrap(), into.to_str().unwrap());
    let o = ddc(&["replay", f, i, "--after", &base, "--json"]);
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(1), "{j}");
    assert!(j["stop"]["reason"].as_str().unwrap().contains("What the AI assistant and agents may change"), "{j}");
    assert!(!levels(&into).contains(&"R1".to_string()));
    let o = ddc(&["replay", f, i, "--after", &base, "--ignore-ai-access", "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(levels(&into).contains(&"R1".to_string()));
}
