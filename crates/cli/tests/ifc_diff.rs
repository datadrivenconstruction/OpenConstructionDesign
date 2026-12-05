// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc ifc-diff`: exit 0 for equal files, 1 for differences (listed in the JSON report), 2 for
//! a file that cannot be read.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

fn sample() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../io/tests/data/ifc_samples/wall-with-opening-and-window.ifc")
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).arg("--quiet").output().unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("stdout is not json ({e}): {}", String::from_utf8_lossy(&o.stdout)))
}

#[test]
fn ifc_diff_exit_codes_and_report() {
    let dir = std::env::temp_dir().join(format!("ddc-cli-ifc-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = sample();
    let text = std::fs::read_to_string(&a).unwrap();
    let b = dir.join("renamed.ifc");
    std::fs::write(&b, text.replace("'Wall for Test Example'", "'Renamed wall'")).unwrap();
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());

    let same = ddc(&["ifc-diff", a, a, "--json"]);
    assert_eq!(same.status.code(), Some(0), "{}", String::from_utf8_lossy(&same.stderr));
    let j = json(&same);
    assert_eq!(j["lossless"], true);
    assert!(j["summary"]["objects_a"].as_u64().unwrap() >= 5, "{j}");

    let differ = ddc(&["ifc-diff", a, b, "--json"]);
    assert_eq!(differ.status.code(), Some(1));
    let j = json(&differ);
    assert_eq!(j["lossless"], false);
    let ch = &j["changed"][0];
    assert_eq!((ch["guid"].as_str(), ch["field"].as_str(), ch["key"].as_str()), (Some("3ZYW59sxj8lei475l7EhLU"), Some("attribute"), Some("Name")), "{j}");
    assert_eq!(ch["b"], "'Renamed wall'");

    let text = ddc(&["ifc-diff", a, b]);
    assert_eq!(text.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&text.stdout).contains("3ZYW59sxj8lei475l7EhLU"));

    let missing = dir.join("missing.ifc");
    let bad = ddc(&["ifc-diff", a, missing.to_str().unwrap(), "--json"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(json(&bad)["error"].as_str().is_some());
    assert_eq!(ddc(&["ifc-diff", a]).status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}
