// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec, SkylightSpec};

use super::*;

#[test]
fn a_skylight_reaches_the_erp_as_a_window_with_its_area_and_storey() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let st = m.add_slab_type("roof", &[LayerSpec { material: "deck".into(), thickness: 0.2 }]).unwrap();
    let roof = m
        .add_roof(&RoofSpec {
            level: l,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)], slopes: vec![Some(30.0); 4], mansard: None },
        })
        .unwrap();
    m.add_skylight(&SkylightSpec { roof, center: (5.0, 1.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    let rows: Vec<_> = c.rows.iter().filter(|r| r.element_type == "Skylight").collect();
    assert_eq!(rows.len(), 1, "{:?}", c.rows.iter().map(|r| &r.element_type).collect::<Vec<_>>());
    let r = rows[0];
    assert_eq!(r.ifc_class, "IfcWindow");
    assert_eq!(r.storey.as_deref(), Some("L1"));
    assert!((r.area_m2.unwrap() - 1.2).abs() < 1e-9, "{:?}", r.area_m2);
    assert_eq!(missing_reason(r, "volume_m3", None), Some("not_applicable"));
}
