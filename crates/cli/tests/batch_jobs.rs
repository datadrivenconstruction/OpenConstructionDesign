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
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(["batch", s(&jf), "--json", "--quiet"]).output().unwrap();
    assert_eq!(o.status.code(), Some(1), "partial: {}", String::from_utf8_lossy(&o.stdout));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(good.exists(), "the valid job ran");
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 3);
    let err = |i: usize| jobs[i]["steps"][0]["error"].as_str().unwrap_or_default().to_string();
    assert!(err(0).contains("bogus"), "{}", err(0));
    assert!(err(1).contains("file"), "{}", err(1));
    assert_eq!(jobs[2]["status"], "ok");
    assert_eq!(v["summary"]["failed"], 2);
}

fn project(d: &Path) -> PathBuf {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let p = d.join("in.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    p
}

fn batch(jf: &Path, json: bool) -> std::process::Output {
    let mut a = vec!["batch", s(jf), "--quiet"];
    if json {
        a.push("--json");
    }
    Command::new(env!("CARGO_BIN_EXE_ddc")).args(a).output().unwrap()
}

#[test]
fn the_log_names_the_ifc_schema_and_a_job_without_id_by_its_place() {
    let d = tmp("names");
    let p = project(&d);
    let jobs = serde_json::json!({"jobs": [
        {"file": s(&p), "export": [
            {"format": "ifc2x3", "out": s(&d.join("a.ifc"))},
            {"format": "ifc4x3", "out": s(&d.join("b.ifc"))},
            {"format": "ifc", "out": s(&d.join("c.ifc"))},
        ]},
        {"id": "named", "file": s(&p)},
    ]});
    let jf = d.join("jobs.json");
    std::fs::write(&jf, jobs.to_string()).unwrap();
    let o = batch(&jf, true);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let steps: Vec<&str> = v["jobs"][0]["steps"].as_array().unwrap().iter().map(|x| x["step"].as_str().unwrap()).collect();
    assert_eq!(steps, ["open", "export:ifc2x3", "export:ifc4x3", "export:ifc"]);
    assert_eq!(v["jobs"][0]["id"], "job-1", "a job without id is named by its place");
    assert_eq!(v["jobs"][1]["id"], "named");
    for f in ["a.ifc", "b.ifc", "c.ifc"] {
        std::fs::remove_file(d.join(f)).unwrap();
    }
    let text = String::from_utf8_lossy(&batch(&jf, false).stdout).into_owned();
    assert!(text.contains("[job-1]") && text.contains("[named]"), "the text log says which job: {text}");
}

#[test]
fn workbook_formats_refuse_an_output_that_is_not_xlsx() {
    let d = tmp("xlsx-ext");
    let p = project(&d);
    for (fmt, name) in [("cobie", "handover.csv"), ("estimate", "cost.ods"), ("xlsx", "model.json"), ("cobie", "plain")] {
        let out = d.join(name);
        let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
            .args(["open", s(&p), "--export", fmt, s(&out), "--json", "--quiet"])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        let step = v["steps"].as_array().unwrap().iter().find(|x| x["step"] == format!("export:{fmt}")).unwrap();
        assert_eq!(step["ok"], false, "{fmt} into {name}: {step}");
        assert!(step["error"].as_str().unwrap_or_default().contains(".xlsx"), "{fmt} into {name}: {step}");
        assert!(!out.exists(), "{fmt}: nothing written under {name}");
    }
    let ok = d.join("handover.XLSX");
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(["open", s(&p), "--export", "cobie", s(&ok), "--quiet"]).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(ok.is_file());
}
