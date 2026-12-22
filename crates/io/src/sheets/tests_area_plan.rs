// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::{Din277, LayerSpec, Model, PlanViewSpec, RoomSpec, WallSpec};

fn box_with_room(name: &str) -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let specs: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec { a: c[k], b: c[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) })
        .collect();
    m.add_walls(&specs).unwrap();
    m.add_room(&RoomSpec { level: lv, name: name.into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 }).unwrap();
    (m, lv)
}

fn colour_fills(m: &Model, lv: i64) -> Vec<[u8; 3]> {
    let view = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    let d = compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "iso".into(),
        pens: None,
        fields: BTreeMap::new(),
        viewports: vec![Viewport { view: &view, scale: 50.0, rect: None, title: "Area plan".into() }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap();
    d.marks
        .iter()
        .filter_map(|(vp, mk)| match mk {
            Mark::Fill { rgb: Some(c), .. } if vp.is_some() => Some(*c),
            _ => None,
        })
        .collect()
}

#[test]
fn a_sheet_prints_an_area_plan_in_the_category_colours() {
    let (mut m, lv) = box_with_room("Corridor");
    assert!(colour_fills(&m, lv).is_empty(), "a plain plan prints no colour fill");
    m.set_area_plan(lv, true).unwrap();
    assert_eq!(colour_fills(&m, lv), [Din277::Vf.rgb()]);
}

#[test]
fn the_din277_schedule_totals_nrf_kgf_and_bgf_by_storey() {
    let (m, _) = box_with_room("Corridor");
    let text = |k: &str| if k == "dset.area.decimal" { ".".to_string() } else { k.to_string() };
    let t = super::dset_area::din277(&m, &text, super::LengthUnits::Metric).unwrap();
    assert_eq!(t.header.len(), 3, "{:?}", t.header);
    assert_eq!(t.header[1], "L1");
    let row = |k: &str| t.rows.iter().find(|r| r[0] == k).unwrap_or_else(|| panic!("{k}: {:?}", t.rows)).clone();
    // 6 x 4 outside, 0.2 walls: 5.6 x 3.6 inside, all of it a corridor
    assert_eq!(row("area_plan.cat.vf")[1..], ["20.16", "20.16"]);
    assert_eq!(row("area_plan.sum.nuf")[1..], ["0.00", "0.00"]);
    assert_eq!(row("area_plan.sum.nrf")[1..], ["20.16", "20.16"]);
    assert_eq!(row("area_plan.sum.kgf")[1..], ["3.84", "3.84"]);
    assert_eq!(row("area_plan.sum.bgf")[1..], ["24.00", "24.00"]);
    assert!(t.rows.iter().any(|r| r[0] == "area_plan.guessed"), "a guessed category is said so");
}
