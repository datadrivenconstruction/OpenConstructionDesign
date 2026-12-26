// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls drawn 9 m high and trimmed to a gable: the estimate, the elements table and the IFC
//! quantities all give the side area of the built walls.

use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};

use super::*;

/// A house 10 x 8 m, eaves at 3 m, ridge at 5.8 m, one window 1.2 x 1.4 in a long wall.
/// Two long walls of 30 m2 and two gable walls of 35.2 m2.
fn gable_house() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("EG", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Masonry".into(), thickness: 0.2 }]).unwrap();
    let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let walls: Vec<i64> = (0..4)
        .map(|i| {
            let s = WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 9.0, wall_type, offset0: None };
            m.add_wall(&s).unwrap()
        })
        .collect();
    let win = OpeningSpec { along: 4.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    m.add_opening(walls[0], &win).unwrap();
    for (i, w) in walls.into_iter().enumerate() {
        let top = match i % 2 {
            0 => vec![(0.0, 3.0), (10.0, 3.0)],
            _ => vec![(0.0, 3.0), (4.0, 5.8), (8.0, 3.0)],
        };
        m.set_wall_top_profile(w, Some(&top)).unwrap();
    }
    m
}

const GROSS: f64 = 2.0 * 30.0 + 2.0 * 35.2;
const NET: f64 = GROSS - 1.2 * 1.4;

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn the_estimate_takes_the_side_area_under_the_roof() {
    let m = gable_house();
    let sum: f64 = collect_layers_ro(&m).unwrap().iter().map(|l| l.1.area_net_m2).sum();
    assert!(near(sum, NET), "{sum}, want {NET}");
}

#[cfg(feature = "link")]
#[test]
fn the_elements_table_takes_the_side_area_under_the_roof() {
    let mut m = gable_house();
    let rows = crate::elements_parquet::collect(&mut m, &Default::default()).unwrap().rows;
    let walls: Vec<_> = rows.iter().filter(|r| r.ifc_class == "IfcWall").collect();
    let sum = |f: fn(&crate::elements_parquet::ElementRow) -> Option<f64>| walls.iter().filter_map(|r| f(r)).sum::<f64>();
    assert!(near(sum(|r| r.area_m2), NET), "net {}", sum(|r| r.area_m2));
    assert!(near(sum(|r| r.area_gross_m2), GROSS), "gross {}", sum(|r| r.area_gross_m2));
    let v = sum(|r| r.volume_gross_m3);
    assert!(near(v, GROSS * 0.2), "gross volume {v}");
}

#[test]
fn the_ifc_quantities_give_the_side_area_under_the_roof() {
    let text = crate::ifc::export_ifc(&gable_house()).unwrap();
    let sum = |name: &str| -> f64 {
        let key = format!("IFCQUANTITYAREA('{name}',");
        let value = |l: &str| l.split_once(&key)?.1.split(',').nth(2)?.trim().parse::<f64>().ok();
        text.lines().filter_map(value).sum()
    };
    assert!(near(sum("NetSideArea"), NET), "net {}", sum("NetSideArea"));
    assert!(near(sum("GrossSideArea"), GROSS), "gross {}", sum("GrossSideArea"));
}
