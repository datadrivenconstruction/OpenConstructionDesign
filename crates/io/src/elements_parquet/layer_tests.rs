// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::{LayerSpec, Model, OpeningSpec, SlabSpec, WallSpec};

use super::*;

fn layer(m: &str, t: f64) -> LayerSpec {
    LayerSpec {
        material: m.into(),
        thickness: t,
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn wall_model(with_door: bool) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    let t = m
        .add_wall_type(
            "ext",
            &[
                layer("plaster", 0.02),
                layer("brick", 0.2),
                layer("insulation", 0.1),
            ],
        )
        .unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    if with_door {
        m.add_opening(
            w,
            &OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
    }
    m
}

#[test]
fn a_layered_wall_gives_one_row_per_layer_with_net_area_and_volume() {
    let mut m = wall_model(false);
    let l = collect_layers(&mut m).unwrap();
    let rows: Vec<&LayerRow> = l.iter().map(|x| &x.1).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    for (r, (mat, t)) in rows
        .iter()
        .zip([("plaster", 0.02), ("brick", 0.2), ("insulation", 0.1)])
    {
        assert_eq!(r.material, mat);
        assert!(near(r.thickness_m, t));
        assert!(near(r.area_net_m2, 15.0), "{r:?}");
        assert!(near(r.volume_m3, 15.0 * t), "{r:?}");
    }
    assert_eq!(
        rows.iter().map(|r| r.layer_index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(rows[1].function.as_deref(), Some("structure"));
    assert_eq!(rows[2].function.as_deref(), Some("thermal"));
    assert!(
        rows[1].mass_kg.is_some_and(|k| k > 0.0),
        "brick has a class density"
    );
}

#[test]
fn a_door_opening_reduces_the_net_area_of_every_layer() {
    let mut m = wall_model(true);
    let l = collect_layers(&mut m).unwrap();
    assert_eq!(l.len(), 3);
    for (_, r) in &l {
        assert!(near(r.area_net_m2, 15.0 - 0.9 * 2.1), "{r:?}");
        assert!(near(r.volume_m3, r.area_net_m2 * r.thickness_m), "{r:?}");
    }
}

#[test]
fn slab_layers_are_rows_and_travel_in_the_element_props() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    let st = m
        .add_slab_type("floor", &[layer("screed", 0.05), layer("concrete", 0.2)])
        .unwrap();
    m.add_slab(&SlabSpec {
        level: lv,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 5.0), (0.0, 5.0)],
        holes: vec![],
    })
    .unwrap();
    let l = collect_layers(&mut m).unwrap();
    assert_eq!(l.len(), 2);
    assert!(
        near(l[0].1.area_net_m2, 20.0) && near(l[0].1.volume_m3, 1.0),
        "{:?}",
        l[0]
    );
    assert!(near(l[1].1.volume_m3, 4.0), "{:?}", l[1]);
    assert_eq!(l[1].1.element_type, "Slab");
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    let slab = c.rows.iter().find(|r| r.element_type == "Slab").unwrap();
    let props: serde_json::Value = serde_json::from_str(slab.props.as_deref().unwrap()).unwrap();
    let ls: serde_json::Value = serde_json::from_str(props[LAYERS_PROP].as_str().unwrap()).unwrap();
    assert_eq!(ls.as_array().unwrap().len(), 2);
    assert_eq!(ls[1]["material"], "concrete");
    // the element row itself keeps its contract columns and its thickest-layer material
    assert_eq!(slab.material.as_deref(), Some("concrete"));
}
