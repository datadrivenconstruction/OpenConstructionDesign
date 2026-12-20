// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary: stored size of the welded sample meshes.
use ddc_io::compimport::{read_path, Axes};

#[test]
fn sizes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step");
    let mut out = String::new();
    for f in ["box_mm.stp", "cylinder_mm.stp", "cylinder_band_mm.stp", "assembly_mm.stp"] {
        let s = read_path(&dir.join(f), Axes { unit: 1.0, y_up: false }).unwrap();
        for q in &s.parts {
            out += &format!("{f}: {} verts {} tris, v2 {} bytes, v1 {} bytes\n", q.body.pos.len(), q.body.tris.len(), q.body.encode().len(), q.body.encode_v1().len());
        }
    }
    panic!("SIZES\n{out}");
}
