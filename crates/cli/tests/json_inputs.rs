// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! JSON inputs of the CLI: BOM and UTF-16 files are read, batch paths and help are consistent.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-json-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ddc_in(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc"))
        .current_dir(cwd)
        .args(args)
        .arg("--quiet")
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn project(d: &Path) -> PathBuf {
    let p = d.join("p.ddc");
    let o = ddc_in(d, &["new", s(&p)]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    p
}

fn utf8_bom(t: &str) -> Vec<u8> {
    let mut b = vec![0xEF, 0xBB, 0xBF];
    b.extend_from_slice(t.as_bytes());
    b
}

fn utf16(t: &str, le: bool) -> Vec<u8> {
    let mut b = if le {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for u in t.encode_utf16() {
        b.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    b
}

fn batch_ok(d: &Path, bytes: Vec<u8>) {
    let _ = project(d);
    let jf = d.join("jobs.json");
    std::fs::write(&jf, bytes).unwrap();
    let o = ddc_in(d, &["batch", s(&jf), "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{v}");
    assert_eq!(v["summary"]["ok"], 1, "{v}");
}

const JOBS: &str = r#"{"jobs":[{"id":"a","file":"p.ddc","info":true}]}"#;

#[test]
fn batch_reads_a_utf8_bom_jobs_file() {
    batch_ok(&tmp("bom8"), utf8_bom(JOBS));
}

#[test]
fn batch_reads_utf16_jobs_files() {
    batch_ok(&tmp("u16le"), utf16(JOBS, true));
    batch_ok(&tmp("u16be"), utf16(JOBS, false));
}

#[test]
fn connection_file_with_bom_is_read() {
    let d = tmp("conn");
    let p = ddc_ai::profile::blank("c1".into(), "Conn".into());
    let f = d.join("conn.json");
    std::fs::write(&f, utf8_bom(&serde_json::to_string(&p).unwrap())).unwrap();
    let got = ddc_cli::ai::load_profile(s(&f)).unwrap();
    assert_eq!(got.id, "c1");
}

#[test]
fn a_file_that_is_not_text_is_refused_with_a_reason() {
    let d = tmp("bin");
    let jf = d.join("jobs.json");
    std::fs::write(&jf, [0xEF, 0xBB, 0xBF, 0xC3]).unwrap();
    let o = ddc_in(&d, &["batch", s(&jf), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stdout).contains("UTF-8"));
}

#[test]
fn help_says_where_batch_paths_start() {
    let d = tmp("help");
    let o = ddc_in(&d, &["--help"]);
    let t = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(t.contains("folder of jobs.json, not from the"), "{t}");
}

#[test]
fn batch_paths_start_at_the_jobs_folder_from_any_cwd() {
    let d = tmp("cwd");
    let other = tmp("cwd_other");
    let _ = project(&d);
    let jf = d.join("jobs.json");
    std::fs::write(
        &jf,
        r#"{"jobs":[{"file":"p.ddc","export":[{"format":"csv","out":"o.csv"}]}]}"#,
    )
    .unwrap();
    let o = ddc_in(&other, &["batch", s(&jf), "--json"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(d.join("o.csv").exists());
    assert!(!other.join("o.csv").exists());
}

fn limit_error(d: &Path, lua: &str) -> serde_json::Value {
    let sc = d.join("s.lua");
    std::fs::write(&sc, lua).unwrap();
    let out = d.join("new.ddc");
    let o = ddc_in(d, &["run", "--new", s(&sc), "--out", s(&out), "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["script_error"]["kind"], "limit", "{v}");
    v["script_error"].clone()
}

#[test]
fn script_limit_errors_name_the_limit_its_value_and_where_to_change_it() {
    let e = limit_error(&tmp("lim_ops"), "while true do end\n");
    let (m, h) = (e["message"].as_str().unwrap(), e["hint"].as_str().unwrap());
    assert!(m.contains("limit of"), "{m}");
    assert!(m.chars().any(|c| c.is_ascii_digit()), "{m}");
    assert!(h.contains("no setting or flag"), "{h}");

    let e = limit_error(
        &tmp("lim_el"),
        "for i = 1, 30000 do\n  part('p', extrude(profile.rect(0.1, 0.1), vec3(i, 0, 0), vec3(i, 1, 0)))\nend\n",
    );
    let (m, h) = (e["message"].as_str().unwrap(), e["hint"].as_str().unwrap());
    assert!(m.contains("elements limit of 20000"), "{m}");
    assert!(h.contains("--allow-many") && h.contains("200000"), "{h}");
}
