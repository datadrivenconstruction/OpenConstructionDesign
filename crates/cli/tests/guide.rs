// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc guide`, the same text as the AGENTS.md of the download: what it names must exist.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.code().unwrap_or(-1))
}

#[test]
fn the_guide_names_only_commands_that_exist() {
    let (guide, c) = ddc(&["guide"]);
    assert_eq!(c, 0, "{guide}");
    let (help, _) = ddc(&["--help"]);
    let mut seen = 0;
    for part in guide.split("ddc ").skip(1) {
        let word: String = part.chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
        if word.is_empty() {
            continue;
        }
        seen += 1;
        assert!(word == "guide" || help.contains(&format!("  ddc {word} ")), "the guide names `ddc {word}`");
    }
    assert!(seen >= 8, "{seen}");
    for step in ["ddc mcp stdio", "ddc render", "ddc check", "ddc deliver"] {
        assert!(guide.contains(step), "{step}");
    }
}

#[cfg(feature = "ai")]
#[test]
fn the_guide_names_only_tools_that_exist() {
    let (guide, _) = ddc(&["guide"]);
    let (tools, _) = ddc(&["tool", "list"]);
    for name in ["get_context", "list_types", "describe_category", "create_elements", "create_drawing_set", "drop_item"] {
        assert!(guide.contains(name), "{name}");
        assert!(tools.lines().any(|l| l.split_whitespace().next() == Some(name)), "{name} is not a tool");
    }
}
