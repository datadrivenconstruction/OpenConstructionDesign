// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc check`: counts by severity, the exit code from --fail-on, and its own help.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into_owned(), o.status.code().unwrap_or(-1))
}

fn fresh() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("p.ddc");
    let (_, c) = ddc(&["new", p.to_str().unwrap(), "--quiet"]);
    assert_eq!(c, 0);
    p
}

#[test]
fn an_empty_project_passes_and_reports_counts() {
    let p = fresh();
    let (out, code) = ddc(&["check", p.to_str().unwrap(), "--json", "--quiet"]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["schema"], "ddc-cli-check/1");
    assert_eq!(v["counts"]["error"], 0);
    assert!(v["findings"].is_array());
}

#[test]
fn a_missing_file_is_exit_2_and_a_bad_level_is_refused() {
    let (_, code) = ddc(&["check", "no-such-file.ddc", "--quiet"]);
    assert_eq!(code, 2);
    let (_, code) = ddc(&["check", "x.ddc", "--fail-on", "loud"]);
    assert_eq!(code, 2);
}

#[test]
fn check_has_its_own_help() {
    let (out, code) = ddc(&["check", "--help"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("ddc check <file>") && out.contains("--fail-on"), "{out}");
    let (all, _) = ddc(&["--help"]);
    assert!(all.contains("ddc check <file>"));
}
