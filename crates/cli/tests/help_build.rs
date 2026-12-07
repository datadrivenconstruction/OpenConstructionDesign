// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `--help` lists only the commands this build can run.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    let t = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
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
    for args in [["gen", "--brief", "b.json", "--out", "o.ddc"].as_slice(), ["publish", "f.ddc", "--out", "r.ddcrev"].as_slice()] {
        let (t, code) = ddc(args);
        assert_eq!(code, 2);
        assert!(t.contains("--features link") && t.contains("cargo build"), "{t}");
    }
}

#[test]
fn each_command_has_its_own_help() {
    let (all, code) = ddc(&["--help"]);
    assert_eq!(code, 0);
    let mut seen = std::collections::HashSet::new();
    for cmd in ["open", "info", "batch", "new", "run"] {
        let (h, code) = ddc(&[cmd, "--help"]);
        assert_eq!(code, 0, "{cmd}: {h}");
        assert!(h.starts_with(&format!("  ddc {cmd} ")), "{cmd} help starts with its usage: {h}");
        assert!(h.len() < all.len() / 2, "{cmd} prints its own part, not the whole help");
        assert!(h.contains("Exit codes"), "{cmd}: the shared exit codes stay");
        assert!(seen.insert(h), "{cmd} help is the same as another command's");
    }
    let (run, _) = ddc(&["run", "--help"]);
    assert!(run.contains("ddc run --new"), "both forms of run: {run}");
    let (info, _) = ddc(&["info", "--help"]);
    assert!(!info.contains("ddc open"), "{info}");
    // an unknown word still gets the full help
    assert_eq!(ddc(&["--help"]).0, ddc(&["frobnicate", "--help"]).0);
}
