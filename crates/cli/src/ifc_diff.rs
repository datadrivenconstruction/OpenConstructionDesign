// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc ifc-diff <a.ifc> <b.ifc>`: normalized comparison of two IFC files by GlobalId.
//! Exit 0 equal, 1 differences, 2 a file could not be read.

use std::path::Path;

use ddc_io::ifc::diff;

use crate::{EXIT_FAILED, EXIT_OK, EXIT_PARTIAL};

pub fn run(a: &Path, b: &Path, json: bool) -> (String, i32) {
    let read = |p: &Path| {
        std::fs::read(p)
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let d = read(a).and_then(|ta| read(b).and_then(|tb| diff::compare(&ta, &tb)));
    match d {
        Ok(d) => {
            let code = if d.lossless() { EXIT_OK } else { EXIT_PARTIAL };
            let text = if json {
                serde_json::to_string_pretty(&d.to_json()).unwrap_or_default()
            } else {
                d.to_string()
            };
            (text, code)
        }
        Err(e) if json => (serde_json::json!({ "error": e }).to_string(), EXIT_FAILED),
        Err(e) => {
            eprintln!("error: ifc-diff: {e}");
            (String::new(), EXIT_FAILED)
        }
    }
}
