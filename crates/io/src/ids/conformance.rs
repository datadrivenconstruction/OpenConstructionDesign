// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The official buildingSMART IDS test cases against this reader. The cases are downloaded by
//! the `ids-conformance` workflow (buildingSMART International, CC BY-ND 4.0, never stored in
//! this repository, never modified) and found through `IDS_TESTCASES`. Every `.ids` has an
//! `.ifc`; the prefix says the verdict: `pass-` all specifications pass, `fail-` one fails,
//! `invalid-` the IDS is refused or fails whatever the IFC holds. One line per case goes to the
//! file named by `IDS_LEDGER`, and the share of matching verdicts must not fall below the floor
//! in `ids_conformance_floor.txt`.

use std::fmt::Write as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use super::{check_ifc, parse};

#[derive(Debug)]
struct Case {
    theme: String,
    name: String,
    expect: &'static str,
    got: String,
    ok: bool,
}

fn verdict(ids: &Path, ifc: &Path) -> String {
    let (Ok(xml), Ok(bytes)) = (std::fs::read_to_string(ids), std::fs::read(ifc)) else {
        return "unreadable".into();
    };
    let parsed = match parse(&xml) {
        Ok(p) => p,
        Err(e) => return format!("refused: {}", e.chars().take(120).collect::<String>()),
    };
    match check_ifc(&parsed, &bytes) {
        Ok(rep) if rep.specs.iter().all(|s| s.ok()) => "pass".into(),
        Ok(rep) => {
            let bad: Vec<String> = rep.specs.iter().filter(|s| !s.ok()).map(|s| s.name.chars().take(50).collect()).collect();
            format!("fail: {}", bad.join("; "))
        }
        Err(e) => format!("error: {}", e.chars().take(120).collect::<String>()),
    }
}

fn run_dir(dir: &Path) -> Vec<Case> {
    let mut out = vec![];
    let mut themes: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    themes.sort();
    for t in themes.into_iter().filter(|p| p.is_dir()) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&t)
            .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ids")).collect())
            .unwrap_or_default();
        files.sort();
        for ids in files {
            let name = ids.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let expect = if name.starts_with("pass-") {
                "pass"
            } else if name.starts_with("fail-") {
                "fail"
            } else {
                "invalid"
            };
            let ifc = ids.with_extension("ifc");
            let got = catch_unwind(AssertUnwindSafe(|| verdict(&ids, &ifc))).unwrap_or_else(|_| "panic".into());
            let ok = match expect {
                "pass" => got == "pass",
                "fail" => got.starts_with("fail"),
                _ => got != "pass" && got != "unreadable",
            };
            out.push(Case { theme: t.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), name, expect, got, ok });
        }
    }
    out
}

fn floor() -> f64 {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/ids_conformance_floor.txt");
    // num-lint: a dot-decimal ratio in a repository file
    std::fs::read_to_string(p).ok().and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.0)
}

const REPO: &str = "https://github.com/buildingSMART/IDS.git";
const SUB: &str = "Documentation/ImplementersDocumentation/TestCases";

/// The test case folder: named by `IDS_TESTCASES`, or on a CI runner fetched from the
/// buildingSMART repository (shallow, only that folder). `None` anywhere else.
fn cases_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("IDS_TESTCASES") {
        return Some(PathBuf::from(d));
    }
    std::env::var("CI").ok()?;
    let root = std::env::temp_dir().join(format!("ids-cases-{}", std::process::id()));
    let git = |args: &[&str], cwd: Option<&Path>| {
        let mut c = std::process::Command::new("git");
        c.args(args);
        if let Some(d) = cwd {
            c.current_dir(d);
        }
        c.output().is_ok_and(|o| o.status.success())
    };
    let root_s = root.to_string_lossy().into_owned();
    if !git(&["clone", "-q", "--depth", "1", "--filter=blob:none", "--sparse", REPO, &root_s], None)
        || !git(&["sparse-checkout", "set", SUB], Some(&root))
    {
        eprintln!("IDSCASES unavailable: the test cases could not be fetched");
        return None;
    }
    if let Ok(l) = std::fs::read_to_string(root.join("LICENSE")) {
        eprintln!("IDSCASES source {REPO}: {}", l.lines().filter(|x| !x.trim().is_empty()).take(3).collect::<Vec<_>>().join(" "));
    }
    Some(root.join(SUB))
}

#[test]
fn buildingsmart_test_cases() {
    // Elsewhere than on CI the cases are not at hand; `IDS_TESTCASES` points a developer to them.
    let Some(dir) = cases_dir() else { return };
    let dir = dir.to_string_lossy().into_owned();
    let cases = run_dir(Path::new(&dir));
    assert!(!cases.is_empty(), "no test cases under {dir}");
    let mut themes: Vec<(String, usize, usize)> = vec![];
    for c in &cases {
        match themes.iter_mut().find(|t| t.0 == c.theme) {
            Some(t) => {
                t.1 += 1;
                t.2 += usize::from(c.ok);
            }
            None => themes.push((c.theme.clone(), 1, usize::from(c.ok))),
        }
    }
    let total = cases.len();
    let good = cases.iter().filter(|c| c.ok).count();
    let mut report = String::new();
    for (t, n, g) in &themes {
        let _ = writeln!(report, "IDSCASES theme {t}: {g}/{n}");
    }
    for c in cases.iter().filter(|c| !c.ok) {
        let _ = writeln!(report, "IDSCASES MISMATCH {}/{} expected {} got {}", c.theme, c.name, c.expect, c.got);
    }
    let rate = good as f64 / total as f64;
    let _ = writeln!(report, "IDSCASES total {good}/{total} rate {rate:.4}");
    eprintln!("{report}");
    if let Ok(path) = std::env::var("IDS_LEDGER") {
        let mut lines = String::new();
        for c in &cases {
            let _ = writeln!(
                lines,
                "{}",
                serde_json::json!({"theme": c.theme, "case": c.name, "expect": c.expect, "got": c.got, "ok": c.ok})
            );
        }
        let _ = std::fs::write(path, lines);
    }
    assert!(rate + 1e-9 >= floor(), "conformance {rate:.4} fell below the floor {:.4}", floor());
}
