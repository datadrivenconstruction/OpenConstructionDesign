// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `--help` lists only the commands this build can run.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(args)
        .output()
        .unwrap();
    let t = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (t, o.status.code().unwrap())
}

#[test]
fn help_lists_erp_commands_only_when_built_in() {
    let (h, _) = ddc(&["--help"]);
    let has = cfg!(feature = "link");
    assert_eq!(h.contains("ddc gen "), has, "{h}");
    assert_eq!(h.contains("ddc publish "), has, "{h}");
    assert!(h.contains("ddc info"));
}

#[cfg(not(feature = "link"))]
#[test]
fn missing_erp_link_says_what_to_build() {
    for args in [
        ["gen", "--brief", "b.json", "--out", "o.ddc"].as_slice(),
        ["publish", "f.ddc", "--out", "r.ddcrev"].as_slice(),
    ] {
        let (t, code) = ddc(args);
        assert_eq!(code, 2);
        assert!(
            t.contains("--features link") && t.contains("cargo build"),
            "{t}"
        );
    }
}
