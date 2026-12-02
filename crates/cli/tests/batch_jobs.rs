// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A malformed job fails alone; the other jobs of the batch still run.

use std::path::{Path, PathBuf};
use std::process::Command;

use ddc_model::Model;
use serde_json::Value;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-bj-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn one_bad_job_does_not_cancel_the_batch() {
    let d = tmp("mixed");
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let p = d.join("in.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    let good = d.join("good.csv");
    let jobs = serde_json::json!({"jobs": [
        {"id": "bad-format", "file": s(&p), "export": [{"format": "bogus", "out": s(&d.join("x.bogus"))}]},
        {"id": "no-file", "export": []},
        {"id": "good", "file": s(&p), "export": [{"format": "csv", "out": s(&good)}]},
    ]});
    let jf = d.join("jobs.json");
    std::fs::write(&jf, jobs.to_string()).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(["batch", s(&jf), "--json", "--quiet"])
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(1),
        "partial: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(good.exists(), "the valid job ran");
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 3);
    let err = |i: usize| {
        jobs[i]["steps"][0]["error"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert!(err(0).contains("bogus"), "{}", err(0));
    assert!(err(1).contains("file"), "{}", err(1));
    assert_eq!(jobs[2]["status"], "ok");
    assert_eq!(v["summary"]["failed"], 2);
}
