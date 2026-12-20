// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door or window drawn by a family is one product in the IFC file, with the family's body.

use ddc_geom::component::gen::{window, WindowKind};
use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, OpeningSpec, Swing, WallSpec};

/// Attributes of the windows in the file, in order.
fn windows(t: &str) -> Vec<Vec<String>> {
    t.lines()
        .filter(|l| l.contains("=IFCWINDOW("))
        .map(|l| l.split_once("=IFCWINDOW(").unwrap().1.split(',').map(str::to_string).collect())
        .collect()
}

#[test]
fn the_family_is_the_only_body_of_its_window() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    m.add_opening(w, &OpeningSpec { along: 5.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() }).unwrap();
    let f = m.load_family(&window(WindowKind::Fixed)).unwrap();
    let t = m.comp_types(f).unwrap()[0].0;
    m.add_opening_component(w, t, 2.0, Swing::default()).unwrap();
    let ifc = export_ifc(&m).unwrap();
    let all = windows(&ifc);
    assert_eq!(all.len(), 2, "one product for each window");
    for w in &all {
        assert!(w[6].starts_with('#'), "every window has its body: {w:?}");
    }
    assert_eq!(ifc.matches("=IFCRELFILLSELEMENT(").count(), 2);
    assert_eq!(ifc.matches("=IFCMAPPEDITEM(").count(), 1, "the family is drawn once, the plain window as a box");
    assert_eq!(ifc.matches("=IFCBUILDINGELEMENTPROXY(").count(), 0);
}
