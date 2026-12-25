// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Correct parts that `ddc check` once reported as errors, run through the CLI from end to end.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    (text.into_owned(), o.status.code().unwrap_or(-1))
}

#[test]
fn correct_parts_are_not_reported_and_a_floating_floor_is() {
    let dir = std::env::temp_dir().join(format!("ddc-cli-cases-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/showcase_cases.lua");
    let mut wrong = Vec::new();
    for case in 1..=10 {
        let file = dir.join(format!("r{case}.ddc"));
        let file = file.to_str().unwrap();
        let param = format!("case={case}");
        let (out, code) = ddc(&["run", "--new", script, "--out", file, "--param", &param, "--quiet"]);
        assert_eq!(code, 0, "case {case}: {out}");
        let (out, _) = ddc(&["check", file, "--json", "--quiet"]);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("case {case}: {e}: {out}"));
        let found = v["findings"].as_array().unwrap();
        let floating = |f: &serde_json::Value| f["message"] == "ai.realism.floating";
        for f in found {
            let hangs = matches!(case, 7 | 9 | 10) && floating(f);
            let banned = ["ai.realism.bent_straight", "ai.realism.axis_miss", "ai.realism.tiny"]
                .iter()
                .any(|k| f["message"] == *k);
            if banned || (f["severity"] == "error" && !hangs) {
                wrong.push(format!("case {case}: {f}"));
            }
        }
        if case == 10 && !found.iter().any(floating) {
            wrong.push("case 10: the floating floor is not reported".to_string());
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(&dir);
}
