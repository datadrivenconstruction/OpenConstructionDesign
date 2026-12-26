// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Replays the recorded responses of bench/t2b on this build of `ddc` (needs python3 on PATH).
//! The authored reference must score high and the truncated copy low; the numbers are in the
//! failure text, and the file bench/t2b/DUMP makes the test print every result for the page.

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The real IFC validator: the replay must not fall back to the structural check.
fn install_validator() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let ok = |a: &[&str]| Command::new("python3").args(a).output().is_ok_and(|o| o.status.success());
        let _ = ok(&["-m", "pip", "install", "--quiet", "--user", "ifcopenshell"])
            || ok(&["-m", "pip", "install", "--quiet", "--user", "--break-system-packages", "ifcopenshell"]);
    });
}

fn replay(model: &str) -> (String, serde_json::Value) {
    let out = std::env::temp_dir().join(format!("t2b-{}-{model}", std::process::id()));
    let o = Command::new("python3")
        .env("T2B_RAW", "1")
        .current_dir(root())
        .args(["bench/t2b/run_bench.py", "--ddc", env!("CARGO_BIN_EXE_ddc"), "--model", model, "--results"])
        .arg(&out)
        .output()
        .expect("python3");
    let log = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    let j = std::fs::read_dir(&out)
        .ok()
        .and_then(|d| d.flatten().next())
        .and_then(|f| std::fs::read_to_string(f.path()).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null);
    (log, j)
}

#[test]
fn the_recorded_responses_score_as_expected() {
    install_validator();
    let (rlog, r) = replay("reference");
    let (tlog, t) = replay("truncated");
    let (rs, ts) = (r["summary"]["score_mean"].as_f64().unwrap_or(-1.0), t["summary"]["score_mean"].as_f64().unwrap_or(-1.0));
    let dump = root().join("bench/t2b/DUMP").exists();
    let real = r["summary"]["ifc_validators"] == serde_json::json!(["ifcopenshell"]);
    let edits = t["summary"]["by_group"]["edit"]["score_mean"].as_f64().unwrap_or(1.0);
    let good = rs >= 0.95 && ts <= 0.5 && ts >= 0.0 && real && edits <= 0.1;
    assert!(good && !dump, "reference {rs} truncated {ts} real validator {real} truncated edits {edits}\n{rlog}\n{tlog}\nRESULTS-JSON {r}\nRESULTS-JSON {t}");
}
