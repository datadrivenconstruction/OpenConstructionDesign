// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: the plan of a T joint and of a crossing of two walls of one type.

use ddc_model::{LayerSpec, Model, PlanViewSpec, ViewPrim, WallSpec};

#[test]
fn prints_the_plan_of_a_t_joint_and_a_crossing() {
    let types: [(&str, &[(&str, f64)]); 2] =
        [("one layer", &[("Brick", 0.2)]), ("three layers", &[("Plaster", 0.03), ("Brick", 0.2), ("Plaster", 0.03)])];
    let mut out = String::new();
    for (tn, layers) in types {
        for (jn, low) in [("T", 0.0), ("cross", -1.0)] {
            let mut m = Model::open(":memory:").unwrap();
            let level = m.add_level("L0", 0.0).unwrap();
            let ls: Vec<LayerSpec> = layers.iter().map(|&(n, t)| LayerSpec { material: n.into(), thickness: t }).collect();
            let wall_type = m.add_wall_type("W", &ls).unwrap();
            for (a, b) in [((-1.0, 0.0), (1.0, 0.0)), ((0.0, low), (0.0, 1.0))] {
                m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
            }
            let v = m.plan_view(&PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
            for p in &v.prims {
                match p {
                    ViewPrim::Cut { wall, layer, material, ring } => {
                        out += &format!("LOOK|{tn}|{jn}|{wall}|{layer}|{material}|{ring:.4?}\n");
                    }
                    ViewPrim::RoomTag { .. } => {}
                    other => out += &format!("LOOKOTHER|{tn}|{jn}|{other:.4?}\n"),
                }
            }
        }
    }
    panic!("printed on purpose\n{out}");
}
