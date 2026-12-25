// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The gross volume of a wall is its net volume with the openings filled, whatever its top.

use ddc_io::ifc::{export_ifc_with, IfcOptions};
use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};

/// Net and gross volume of the only wall of `m`.
fn volumes(m: &Model) -> (f64, f64) {
    let (t, _) = export_ifc_with(m, &IfcOptions::default()).unwrap();
    let value = |name: &str| -> f64 {
        let key = format!("IFCQUANTITYVOLUME('{name}',");
        let rest = &t[t.find(&key).unwrap_or_else(|| panic!("no {name}")) + key.len()..];
        let row = &rest[..rest.find(')').unwrap()];
        row.split(',').nth(2).unwrap().parse().unwrap()
    };
    (value("NetVolume"), value("GrossVolume"))
}

/// A wall 6 m long drawn 3 m high, 0.3 m thick, with a window of 1.2 x 1.5 m.
fn wall() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Insulation", 0.1)]).unwrap();
    let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&spec).unwrap();
    let o = OpeningSpec { along: 2.4, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() };
    m.add_opening(w, &o).unwrap();
    (m, w)
}

fn check(m: &Model, what: &str, face: f64) {
    let (net, gross) = volumes(m);
    assert!((gross - face * 0.3).abs() < 1e-6, "{what}: gross {gross}, not {}", face * 0.3);
    assert!((gross - net - 1.8 * 0.3).abs() < 1e-6, "{what}: gross {gross}, net {net}");
}

#[test]
fn a_gable_wall_has_the_gross_volume_of_its_gable() {
    let (mut m, w) = wall();
    check(&m, "flat top", 18.0);
    m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (3.0, 5.0), (6.0, 3.0)])).unwrap();
    check(&m, "gable above the drawn height", 24.0);
    m.set_wall_top_profile(w, Some(&[(0.0, 2.5), (6.0, 2.5)])).unwrap();
    check(&m, "trimmed below the drawn height", 15.0);
}
