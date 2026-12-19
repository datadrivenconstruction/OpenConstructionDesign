// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door or window drawn by a family has one body in the IFC file, the family's.

use ddc_geom::component::gen::{window, WindowKind};
use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, OpeningSpec, Swing, WallSpec};

/// Sixth argument of the window named after opening `id`: its shape.
fn shape(t: &str, id: i64) -> String {
    let name = format!("'Window {id}'");
    let l = t.lines().find(|l| l.contains("=IFCWINDOW(") && l.contains(&name)).expect("window");
    l.split_once(&name).unwrap().1.split(',').nth(4).unwrap().to_string()
}

#[test]
fn the_family_is_the_only_body_of_its_window() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    let plain = m.add_opening(w, &OpeningSpec { along: 5.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() }).unwrap();
    let f = m.load_family(&window(WindowKind::Fixed)).unwrap();
    let t = m.comp_types(f).unwrap()[0].0;
    let (drawn, _) = m.add_opening_component(w, t, 2.0, Swing::default()).unwrap();
    let ifc = export_ifc(&m).unwrap();
    assert!(shape(&ifc, plain).starts_with('#'), "a plain window keeps its box");
    assert_eq!(shape(&ifc, drawn), "$");
}
