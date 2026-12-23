// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An exported family holds its holes, and one that cannot be cut is refused.

use ddc_geom::component::{Family, Lod};
use ddc_io::family_export::{file_bytes, glb, step};
use ddc_io::meshx::Units;
use ddc_io::step::write::Schema;

const PLATE: &str = "family Plate\ncategory generic\nextrude Box rect(0, 0, 100mm, 60mm) z(0, 20mm)\n";
const BOX: f64 = 0.1 * 0.06 * 0.02;

/// Volume of the STEP and of the GLB written for `def`, m3.
fn volumes(def: &str) -> [f64; 2] {
    let f = Family::parse(def).unwrap_or_else(|e| panic!("{e}\n{def}"));
    let text = step(&f, None, Schema::Ap242, Units::Millimetre).unwrap();
    let (doc, _) = ddc_io::step::read_exact(text.as_bytes()).unwrap();
    let in_step = ddc_io::exact::volume(&doc.parts[0].body).unwrap();
    let (set, _) = ddc_io::gltf::read_bytes(&glb(&f, None).unwrap(), "plate.glb", None, None).unwrap();
    let p = &set.parts[0];
    let in_glb = p.triangles.iter().map(|t| {
        let [a, b, c] = t.map(|i| p.positions[i as usize]);
        let n = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]];
        (a[0] * n[0] + a[1] * n[1] + a[2] * n[2]) / 6.0
    });
    [in_step, in_glb.sum::<f64>().abs()]
}

/// The plate less a 20 mm bore `deep` metres deep, the round within 3 % of the hole.
fn drilled(range: &str, deep: f64) {
    let hole = std::f64::consts::PI * 0.01 * 0.01 * deep;
    for v in volumes(&format!("{PLATE}extrude Hole circle(30mm, 30mm, 10mm) z({range}) void\n")) {
        assert!((v - (BOX - hole)).abs() < 0.03 * hole, "{range}: {v} vs {}", BOX - hole);
    }
}

#[test]
fn a_through_hole_leaves_with_the_file() {
    drilled("0, 20mm", 0.02);
}

#[test]
fn a_blind_hole_leaves_with_the_file() {
    drilled("8mm, 20mm", 0.012);
}

#[test]
fn a_family_without_holes_is_written_as_before() {
    let f = Family::parse(PLATE).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let (whole, shown) = (f.build(&r, Lod::Fine).unwrap(), f.build_shown(&r, Lod::Fine).unwrap());
    assert_eq!(whole.mesh.positions, shown.mesh.positions);
    assert_eq!(whole.mesh.triangles, shown.mesh.triangles);
    for v in volumes(PLATE) {
        assert!((v - BOX).abs() < 1e-6 * BOX, "{v}");
    }
}

#[test]
fn a_body_that_cannot_be_cut_is_reported_and_not_written() {
    // more bores than one build may cut
    let def = "family Sieve\ncategory generic\nextrude Box rect(0, 0, 8010mm, 40mm) z(0, 10mm)\n\
        extrude Hole circle(10mm, 20mm, 3mm) z(0, 10mm) void array(800, 10mm, 0, 0)\n";
    for ext in ["step", "stp", "glb"] {
        let e = file_bytes(def, ext, None).map(|b| b.len()).unwrap_err();
        assert!(e.contains("Box") && e.contains("could not be cut"), "{ext}: {e}");
    }
}

#[test]
fn a_nested_family_that_cannot_be_cut_is_not_written_either() {
    let def = "family Rack\nnest S1 Sieve at(0, 0, 0)\nbegin\nfamily Sieve\n\
        extrude Box rect(0, 0, 8010mm, 40mm) z(0, 10mm)\n\
        extrude Hole circle(10mm, 20mm, 3mm) z(0, 10mm) void array(800, 10mm, 0, 0)\nend\n";
    for ext in ["step", "glb"] {
        let e = file_bytes(def, ext, None).map(|b| b.len()).unwrap_err();
        assert!(e.contains("could not be cut"), "{ext}: {e}");
    }
}
