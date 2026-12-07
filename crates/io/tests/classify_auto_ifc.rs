// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The codes new elements get by themselves (DIN 276 cost group, Uniclass) reach the IFC file as
//! IfcClassificationReference, one IfcClassification per system.

use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, WallSpec};

#[test]
fn the_automatic_codes_of_a_wall_are_classification_references_in_the_ifc() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_auto_classify(true).unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    let wt = m
        .add_wall_type("Exterior concrete", &[LayerSpec { material: "concrete".into(), thickness: 0.3 }])
        .unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    m.add_walls(&[w]).unwrap();
    let ifc = export_ifc(&m).unwrap();
    let refs: Vec<&str> = ifc.lines().filter(|l| l.contains("=IFCCLASSIFICATIONREFERENCE(")).collect();
    assert!(refs.iter().any(|l| l.contains("'330'")), "{refs:?}");
    assert!(refs.iter().any(|l| l.contains("'Pr_20_31_16'")), "{refs:?}");
    let systems: Vec<&str> = ifc.lines().filter(|l| l.contains("=IFCCLASSIFICATION(")).collect();
    assert!(systems.iter().any(|l| l.contains("'DIN276'")) && systems.iter().any(|l| l.contains("'Uniclass'")), "{systems:?}");
    // a project that did not switch it on writes none
    let mut off = Model::open(":memory:").unwrap();
    let lv = off.add_level("EG", 0.0).unwrap();
    let wt = off.add_wall_type("Exterior concrete", &[LayerSpec { material: "concrete".into(), thickness: 0.3 }]).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    off.add_walls(&[w]).unwrap();
    assert!(!export_ifc(&off).unwrap().contains("=IFCCLASSIFICATIONREFERENCE("));
}
