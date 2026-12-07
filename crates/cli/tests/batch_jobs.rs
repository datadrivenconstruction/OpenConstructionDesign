// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A malformed job fails alone; the other jobs of the batch still run. The log names each job
//! and each step by the format asked for.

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

#[test]
fn the_log_names_the_job_the_ifc_schema_and_refuses_a_workbook_under_another_extension() {
    let d = tmp("log-names");
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let p = d.join("in.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    let out = |n: &str| s(&d.join(n)).to_string();
    let jobs = serde_json::json!({"jobs": [
        {"id": 7, "file": s(&p), "export": [
            {"format": "ifc2x3", "out": out("a.ifc")},
            {"format": "ifc4", "out": out("b.ifc")},
            {"format": "ifc", "out": out("c.ifc")},
        ]},
        {"file": s(&p), "export": [
            {"format": "cobie", "out": out("cobie.csv")},
            {"format": "estimate", "out": out("estimate")},
            {"format": "xlsx", "out": out("ok.XLSX")},
        ]},
    ]});
    let jf = d.join("jobs.json");
    std::fs::write(&jf, jobs.to_string()).unwrap();
    let run = |json: bool| {
        let mut a = vec!["batch", s(&jf), "--quiet"];
        if json {
            a.push("--json");
        }
        Command::new(env!("CARGO_BIN_EXE_ddc")).args(&a).output().unwrap()
    };
    let o = run(true);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stdout)));
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!((jobs[0]["id"].as_str(), jobs[1]["id"].as_str()), (Some("7"), Some("2")), "{v}");
    let names = |i: usize| -> Vec<String> {
        jobs[i]["steps"].as_array().unwrap().iter().map(|x| x["step"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(0), ["open", "export:ifc2x3", "export:ifc4", "export:ifc"], "{v}");
    let step = |i: usize, n: &str| jobs[i]["steps"].as_array().unwrap().iter().find(|x| x["step"] == n).unwrap().clone();
    for n in ["export:cobie", "export:estimate"] {
        let st = step(1, n);
        assert_eq!(st["ok"], false, "{st}");
        assert!(st["error"].as_str().unwrap().contains(".xlsx"), "{st}");
    }
    assert_eq!(step(1, "export:xlsx")["ok"], true, "the extension is matched without case");
    assert!(!d.join("cobie.csv").exists() && !d.join("estimate").exists(), "nothing written under a wrong name");
    let t = String::from_utf8_lossy(&run(false).stdout).into_owned();
    assert!(t.contains("[7]") && t.contains("[2]"), "the text log names each job: {t}");
}
