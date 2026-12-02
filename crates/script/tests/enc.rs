// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Script text from files in the encodings Windows tools write (UTF-8 BOM, UTF-16).

use ddc_ops::{Cat, Ref};
use ddc_script::{decode_source, GeoScript, RunOpts, Sandbox};
use serde_json::json;

const OK: &str = "part('a', extrude(profile.rect(0.1, 0.1), vec3(0,0,0), vec3(0,0,1)))\n";

fn hash(src: &str) -> String {
    Sandbox
        .run(
            src,
            &RunOpts::new(Ref::name(Cat::Level, "Level 1"), json!({})),
        )
        .unwrap()
        .hash
}

#[test]
fn script_files_in_utf8_bom_and_utf16_run_like_plain_text() {
    let le: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(OK.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(OK.bytes()).collect();
    let want = hash(OK);
    for bytes in [&le, &bom, &OK.as_bytes().to_vec()] {
        assert_eq!(hash(&decode_source(bytes).unwrap()), want);
    }
    // a BOM that stays in a string (a paste, the assistant) does not break the first line
    assert_eq!(hash(&format!("\u{feff}{OK}")), want);
}
