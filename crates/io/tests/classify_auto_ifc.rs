// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The codes new elements get by themselves (DIN 276 cost group, Uniclass) reach the IFC file as
//! IfcClassificationReference, one IfcClassification per system.

use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, WallSpec};

fn wall_project(auto: bool) -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    if auto {
        m.set_auto_classify(true).unwrap();
    }
    let lv = m.add_level("EG", 0.0).unwrap();
    let wt = m
        .add_wall_type("Concrete wall", &[LayerSpec { material: "concrete".into(), thickness: 0.3 }])
        .unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let id = m.add_walls(&[w]).unwrap()[0];
    (m, id)
}

fn refs(ifc: &str) -> Vec<&str> {
    ifc.lines().filter(|l| l.contains("=IFCCLASSIFICATIONREFERENCE(")).collect()
}

#[test]
fn the_codes_of_a_wall_are_one_reference_each_from_the_one_table() {
    for auto in [true, false] {
        let (m, _) = wall_project(auto);
        let ifc = export_ifc(&m).unwrap();
        let r = refs(&ifc);
        assert_eq!(r.iter().filter(|l| l.contains("'330'")).count(), 1, "{auto}: {r:?}");
        assert_eq!(r.iter().filter(|l| l.contains("'Ss_25'")).count(), 1, "{auto}: {r:?}");
        assert!(ifc.lines().any(|l| l.contains("=IFCCLASSIFICATION(") && l.contains("'DIN 276'")));
    }
}

#[test]
fn a_code_set_on_the_wall_replaces_the_built_in_one_in_the_ifc() {
    let (mut m, w) = wall_project(true);
    ddc_model::classify_write(&mut m, "DIN276", Some("340"), &[("wall", w, "wall")]).unwrap();
    let ifc = export_ifc(&m).unwrap();
    let r = refs(&ifc);
    assert!(r.iter().any(|l| l.contains("'340'")) && !r.iter().any(|l| l.contains("'330'")), "{r:?}");
}
