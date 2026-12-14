// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::component::gen::{door, DoorKind};

use crate::components::{type_of, CompHost, CompSpec};
use crate::walls::{LayerSpec, Swing, WallSpec};
use crate::Model;

fn model() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    (m, lv, w)
}

fn family_of(m: &Model, c: i64) -> i64 {
    type_of(m.sql(), m.component(c).unwrap().ctype).unwrap().0
}

fn opening(m: &Model, o: i64) -> (f64, f64) {
    m.sql().query_row("SELECT along, width FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

#[test]
fn a_door_takes_another_family_about_its_centre_and_undo_brings_it_back() {
    let (mut m, _, w) = model();
    let single = m.load_family(&door(DoorKind::Single)).unwrap();
    let double = m.load_family(&door(DoorKind::Double)).unwrap();
    let sliding = m.load_family(&door(DoorKind::Sliding)).unwrap();
    let t = m.comp_type_id(single, "900 x 2100").unwrap().unwrap();
    let (o, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
    let ch = m.swap_family_choices(c).unwrap();
    assert!(ch.contains(&("Door Double".to_string(), true)) && ch.contains(&("Door Sliding".to_string(), true)), "{ch:?}");
    assert!(!ch.iter().any(|x| x.0 == "Door Single" || x.0 == "Table"), "own family and other categories are left out: {ch:?}");
    // no "900 x 2100" in the double family: the nearest size
    assert_eq!(m.swap_family(&[c], double).unwrap(), 1);
    assert_eq!(family_of(&m, c), double);
    assert_eq!(m.opening_component(o).unwrap(), Some(c), "same fill, same opening");
    let (along, width) = opening(&m, o);
    assert!((width - 1.4).abs() < 1e-9 && (along + width / 2.0 - 3.0).abs() < 1e-9, "{along} {width}");
    assert_eq!(m.component(c).unwrap().host, CompHost::Wall(w));
    assert_eq!(m.swap_family(&[c], sliding).unwrap(), 1);
    assert!((opening(&m, o).1 - 1.6).abs() < 1e-9);
    // already of the family: nothing to do, nothing written
    assert_eq!(m.swap_family(&[c], sliding).unwrap(), 0);
    m.undo().unwrap();
    assert_eq!(family_of(&m, c), double);
    m.undo().unwrap();
    assert_eq!(family_of(&m, c), single);
    assert!((opening(&m, o).1 - 0.9).abs() < 1e-9);
}

#[test]
fn a_door_refuses_a_family_with_no_door_type_and_stays() {
    let (mut m, _, w) = model();
    let single = m.load_family(&door(DoorKind::Single)).unwrap();
    let table = m.load_library_family("Table").unwrap();
    let t = m.comp_type_id(single, "900 x 2100").unwrap().unwrap();
    let (_, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
    assert!(m.swap_family(&[c], table).is_err());
    assert_eq!(family_of(&m, c), single);
}

#[test]
fn free_furniture_swaps_family_in_place_several_in_one_undo() {
    let (mut m, lv, _) = model();
    let table = m.load_library_family("Table").unwrap();
    let chair = m.load_library_family("Chair").unwrap();
    let tt = m.comp_types(table).unwrap()[0].0;
    let mut spec = CompSpec::at(lv, tt, 2.0, 5.0);
    spec.rotation = 0.7;
    spec.mirror = true;
    let a = m.add_component(&spec).unwrap();
    let b = m.add_component(&CompSpec::at(lv, tt, 6.0, 5.0)).unwrap();
    let ch = m.swap_family_choices(a).unwrap();
    assert!(ch.contains(&("Chair".to_string(), true)), "{ch:?}");
    assert!(ch.iter().all(|x| x.0 != "Table"), "{ch:?}");
    assert_eq!(m.swap_family(&[a, b], chair).unwrap(), 2);
    let s = m.component(a).unwrap();
    assert_eq!((family_of(&m, a), family_of(&m, b)), (chair, chair));
    assert_eq!((s.at.0, s.at.1, s.rotation, s.mirror), (2.0, 5.0, 0.7, true));
    m.undo().unwrap();
    assert_eq!((family_of(&m, a), family_of(&m, b)), (table, table), "one undo step");
    assert!(m.swap_family(&[], chair).is_err());
}
