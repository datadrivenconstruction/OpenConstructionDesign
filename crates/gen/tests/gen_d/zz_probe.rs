// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnostics.

use ddc_gen::project::{build_project, parse_spec};
use serde_json::json;

#[test]
fn zz_tower() {
    let v = json!({"typology": "office", "floors": 40, "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}, "lifts": 8, "features": ["curtain wall", "sprinklers"]});
    let e = build_project(&parse_spec(&v).unwrap()).err().map(|e| e.to_string());
    panic!("PROBE tower {e:?}");
}
