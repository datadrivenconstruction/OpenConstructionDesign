// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One brief builds the same project on every OS: the free forms of the bench (arcs, twists,
//! skews: the most trigonometry) are pinned by a hash of everything built, in one file that the
//! Windows and the Linux jobs both check. Re-pin with `DDC_GOLDEN_UPDATE=1` (branch-check `bless`).

#[path = "../../bench/suite.rs"]
#[allow(dead_code)]
mod suite;

use ddc_gen::project::{build_project, parse_spec};
use std::collections::BTreeMap;
use std::path::PathBuf;

const FORMS: [&str; 8] = [
    "form_round_tower",
    "form_ellipse_twist",
    "form_bow_facade",
    "form_ziggurat",
    "form_terrace",
    "form_y_wings",
    "form_ring_court",
    "form_skew_office",
];

fn pin_file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("os_same.json")
}

/// FNV-1a over the debug text, as the golden projects.
fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[test]
fn the_free_forms_build_the_same_bits_on_every_os() {
    let briefs = suite::load_briefs();
    let mut now = BTreeMap::new();
    for name in FORMS {
        let b = briefs.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name} not in the bench"));
        let s = parse_spec(&b.spec).unwrap_or_else(|e| panic!("{name}: {e}"));
        let p = build_project(&s).unwrap_or_else(|e| panic!("{name}: {e}"));
        now.insert(name.to_string(), fnv(&format!("{p:?}")));
    }
    if std::env::var_os("DDC_GOLDEN_UPDATE").is_some() {
        std::fs::write(pin_file(), serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(pin_file()).unwrap_or_else(|e| panic!("{}: {e}", pin_file().display()));
    let pinned: BTreeMap<String, String> = serde_json::from_str(&text).unwrap();
    let differ: Vec<&String> = now.keys().filter(|k| pinned.get(*k) != now.get(*k)).collect();
    assert!(differ.is_empty(), "built other bits than the pin on {}: {differ:?}", std::env::consts::OS);
}
