// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::collections::BTreeMap;

use ddc_model::{ElKey, Model, ViewKind, SCALES};

use super::assembly::{
    assembly_key, family_keys, make_assembly_sheet, parse_assembly_key, plan_assembly, AssemblyOptions, PARTS,
};
use super::dset_fixture::building;
use super::dset_tests::{catalog, ctx_for};
use super::set::compose_sheet;
use super::table::Table;

fn words() -> impl Fn(&str) -> String {
    let mut cat: BTreeMap<String, String> = catalog("en");
    let own: serde_json::Value = serde_json::from_str(include_str!("../../../ui/data/i18n/en/assembly_sheet.json")).unwrap();
    for (k, v) in own.as_object().unwrap() {
        cat.insert(k.clone(), v.as_str().unwrap().to_string());
    }
    move |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string())
}

fn ids(m: &Model, table: &str) -> Vec<ElKey> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    let v: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    v.into_iter().map(|i| (table.to_string(), i)).collect()
}

fn none(_: &str) -> Option<Table> {
    None
}

#[test]
fn keys_are_sorted_without_repeats_and_read_back() {
    let k: Vec<ElKey> = vec![("wall".into(), 12), ("comp".into(), 3), ("wall".into(), 12)];
    assert_eq!(assembly_key(&k), "comp.3,wall.12");
    assert_eq!(parse_assembly_key("wall.12, comp.3").unwrap(), vec![("comp".to_string(), 3), ("wall".to_string(), 12)]);
    for bad in ["", "wall", "wall.x", "Wall.1", ".4", "wall.1;drop"] {
        assert!(parse_assembly_key(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_wall_gets_four_views_dimensions_a_parts_list_and_fits_its_paper() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let before = m.sheets().unwrap().len();
    let (id, p) = make_assembly_sheet(&mut m, &[wall], &AssemblyOptions::default(), &ctx).unwrap();
    assert_eq!(m.sheets().unwrap().len(), before + 1);
    assert!(SCALES.contains(&p.scale), "1:{}", p.scale);
    assert_eq!(m.sheet(id).unwrap().paper, p.paper);
    assert_eq!(m.sheet(id).unwrap().fields.get(ddc_model::ASSEMBLY_FIELD), Some(&p.key));
    assert!(!m.sheet(id).unwrap().fields.contains_key(ddc_model::DSET_FIELD), "a drawing set run must not take it");
    assert_eq!(m.viewports(id).unwrap().len(), 4);
    let kinds: Vec<ViewKind> = m.view_defs().unwrap().into_iter().map(|v| v.1.kind).collect();
    assert_eq!(kinds.iter().filter(|k| **k == ViewKind::Elevation).count(), 2);
    assert_eq!(kinds.iter().filter(|k| **k == ViewKind::Section).count(), 1);
    let places = m.schedule_places(id).unwrap();
    assert_eq!(places.len(), 1);
    assert!(places[0].1.schedule.starts_with(PARTS));
    // a width and a height on each of the three views
    for (vid, _) in m.view_defs().unwrap() {
        assert_eq!(m.annos(ddc_model::AnnoView::Section(vid)).unwrap().len(), 2);
    }
    let c = compose_sheet(&m, id, &ctx).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

#[test]
fn the_parts_list_names_materials_and_gives_a_mass() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let table = super::assembly::parts_table(&m, &assembly_key(&[wall]), &ctx).unwrap();
    assert_eq!(table.rows.len(), 1, "{:?}", table.rows);
    let r = &table.rows[0];
    assert_eq!(r[0], "Brick 380");
    assert_eq!(r[1], "Brick");
    assert_eq!(r[2], "1");
    assert!(r[3].parse::<f64>().unwrap() > 0.0, "volume {r:?}");
    assert!(r[4].parse::<f64>().unwrap() > 0.0, "mass {r:?}");
    // two walls of one type are one row with a count of two and twice the mass
    let mut st = m
        .sql()
        .prepare("SELECT id FROM wall WHERE wtype=(SELECT wtype FROM wall ORDER BY id LIMIT 1) ORDER BY id LIMIT 2")
        .unwrap();
    let two: Vec<ElKey> = st.query_map([], |r| r.get::<_, i64>(0)).unwrap().map(|r| ("wall".to_string(), r.unwrap())).collect();
    assert_eq!(two.len(), 2);
    let both = super::assembly::parts_table(&m, &assembly_key(&two), &ctx).unwrap();
    assert_eq!(both.rows[0][2], "2", "{:?}", both.rows);
}

#[test]
fn made_again_it_is_updated_in_place_and_one_undo_takes_it_away() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let o = AssemblyOptions::default();
    let (a, _) = make_assembly_sheet(&mut m, &[wall.clone()], &o, &ctx).unwrap();
    let (sheets, views) = (m.sheets().unwrap().len(), m.view_defs().unwrap().len());
    let (b, _) = make_assembly_sheet(&mut m, &[wall], &o, &ctx).unwrap();
    assert_eq!(a, b);
    assert_eq!((m.sheets().unwrap().len(), m.view_defs().unwrap().len()), (sheets, views));
    for (vid, _) in m.view_defs().unwrap().into_iter().rev().take(3) {
        assert_eq!(m.annos(ddc_model::AnnoView::Section(vid)).unwrap().len(), 2, "no dimension twice");
    }
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), sheets, "the second run was one step");
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), sheets - 1, "the first run was one step");
    assert!(m.view_defs().unwrap().is_empty() || m.view_defs().unwrap().len() < views);
}

#[test]
fn a_bigger_group_takes_a_coarser_scale_or_a_larger_paper() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let walls = ids(&m, "wall");
    let o = AssemblyOptions::default();
    let one = plan_assembly(&m, &walls[..1], &o, &ctx).unwrap();
    let all = plan_assembly(&m, &walls, &o, &ctx).unwrap();
    assert!(all.scale > one.scale || all.paper != one.paper, "1:{} {} vs 1:{} {}", one.scale, one.paper, all.scale, all.paper);
    let fixed = AssemblyOptions { scale: Some(50.0), paper: Some("A1".into()), ..AssemblyOptions::default() };
    let p = plan_assembly(&m, &walls[..1], &fixed, &ctx).unwrap();
    assert_eq!((p.scale, p.paper.as_str()), (50.0, "A1"));
    let tiny = AssemblyOptions { scale: Some(1.0), paper: Some("A3".into()), ..AssemblyOptions::default() };
    assert!(plan_assembly(&m, &walls, &tiny, &ctx).is_err(), "18 m at 1:1 cannot fit an A3");
}

#[test]
fn what_has_no_geometry_or_no_instance_is_refused() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let o = AssemblyOptions::default();
    assert!(plan_assembly(&m, &[("wall".into(), 99_999)], &o, &ctx).is_err());
    assert!(plan_assembly(&m, &[], &o, &ctx).is_err());
    assert!(family_keys(&m, "No such family").is_err());
}

#[test]
fn any_kind_of_element_the_model_can_measure_gets_a_sheet() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    for table in ["slab", "col", "beam", "stair", "opening"] {
        let Some(k) = ids(&m, table).into_iter().next() else { continue };
        let r = make_assembly_sheet(&mut m, &[k], &AssemblyOptions::default(), &ctx);
        assert!(r.is_ok(), "{table}: {:?}", r.err());
    }
}
