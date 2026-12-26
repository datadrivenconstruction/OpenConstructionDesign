// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The probe path end to end: `ddc new`, walls by `ddc tool create_elements`, then
//! `ddc open --export stl`. 1 000 walls export within the budget; one `BENCH {...}` line.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Seconds for `ddc open --export stl` of 1 000 walls on a CI runner (debug build).
const BUDGET_S: f64 = 10.0;

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Runs `ddc args`; None when it is still running after `wait`.
fn ddc(args: &[&str], wait: Duration) -> Option<(bool, f64)> {
    let t = Instant::now();
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(args)
        .arg("--quiet")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    loop {
        if let Some(st) = c.try_wait().unwrap() {
            return Some((st.success(), t.elapsed().as_secs_f64()));
        }
        if t.elapsed() > wait {
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `n` parallel 10 m walls 0.3 m apart of the default type, made the way the probe made them.
fn project(dir: &Path, n: usize) -> PathBuf {
    let empty = dir.join(format!("e{n}.ddc"));
    assert_eq!(ddc(&["new", s(&empty), "--levels", "1", "--force"], Duration::from_secs(120)).map(|r| r.0), Some(true));
    // at most 200 items a call (the schema), which also keeps the command line short
    let mut from = empty;
    for (k, start) in (0..n).step_by(200).enumerate() {
        let items: Vec<_> =
            (start..(start + 200).min(n)).map(|i| serde_json::json!({"a": [i as f64 * 0.3, 0.0], "b": [i as f64 * 0.3, 10.0]})).collect();
        let args = serde_json::json!({"title": "walls", "cat": "wall", "items": items}).to_string();
        let to = dir.join(format!("w{n}_{k}.ddc"));
        let made = ddc(&["tool", "create_elements", &args, "--project", s(&from), "--out", s(&to), "--force"], Duration::from_secs(900));
        assert_eq!(made.map(|r| r.0), Some(true), "walls {start}.. of {n} are made");
        from = to;
    }
    from
}

#[test]
fn a_thousand_tool_made_walls_export_to_stl_within_the_budget() {
    let d = std::env::temp_dir().join(format!("ddc-cli-speed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut secs = vec![];
    for n in [100, 1000] {
        let p = project(&d, n);
        let out = d.join(format!("w{n}.stl"));
        let r = ddc(&["open", s(&p), "--export", "stl", s(&out), "--force"], Duration::from_secs(120));
        secs.push((n, r.map(|r| r.1)));
        assert!(r.is_none_or(|r| r.0), "{n} walls: the export fails");
    }
    let _ = std::fs::remove_dir_all(&d);
    let bench = serde_json::json!({"bench": "cli_stl_export_walls", "walls_100_s": secs[0].1, "walls_1000_s": secs[1].1, "budget_s": BUDGET_S});
    println!("BENCH {bench}");
    assert!(secs[1].1.is_some_and(|t| t < BUDGET_S), "over the {BUDGET_S} s budget (null: killed after 120 s): {bench}");
}
