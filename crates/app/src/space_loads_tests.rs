// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Loads of drawn rooms by the generator's code: envelope from the walls and windows, the room's
//! own values over the norms, zone totals as sums.

use super::*;
use crate::editor::Editor;
use ddc_gen::project::mech::loads::space_load;
use ddc_model::{LayerSpec, OpeningSpec, RoomSpec, WallSpec, ZoneSpec};

/// An 8 x 6 m box of 0.2 m walls with one 1 x 1.25 m window in the south wall; with `split`, a
/// partition at x = 4 makes two rooms. Returns the editor and the rooms, west first.
fn boxed(split: bool) -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let m = &mut ed.model;
    let wt = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let wall = |m: &mut Model, a, b| {
        m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
    };
    let south = wall(m, (0.0, 0.0), (8.0, 0.0));
    wall(m, (8.0, 0.0), (8.0, 6.0));
    wall(m, (8.0, 6.0), (0.0, 6.0));
    wall(m, (0.0, 6.0), (0.0, 0.0));
    if split {
        wall(m, (4.0, 0.0), (4.0, 6.0));
    }
    let win = OpeningSpec { along: 1.0, width: 1.0, sill: 0.9, height: 1.25, kind: "window".into() };
    m.add_opening(south, &win).unwrap();
    let mut rooms = vec![];
    let points: &[(f64, f64)] = if split { &[(2.0, 3.0), (6.0, 3.0)] } else { &[(4.0, 3.0)] };
    for (i, p) in points.iter().enumerate() {
        let r = RoomSpec { level: lv, name: format!("Office {i}"), number: format!("{i}"), point: *p, height: 2.7 };
        rooms.push(m.add_room(&r).unwrap());
    }
    (ed, rooms)
}

#[test]
fn a_drawn_room_gets_its_loads_from_its_outer_walls_and_window() {
    let (ed, rooms) = boxed(false);
    let r = compute(&ed.model, None).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    let l = r.of(rooms[0]).expect("the room has loads");
    assert_eq!(l.facades.len(), 4, "{:?}", l.facades);
    let glass: f64 = l.facades.iter().map(|f| f.glass).sum();
    assert!((glass - 1.25).abs() < 1e-9, "the window: {glass}");
    assert!((l.area - 7.8 * 5.8).abs() < 1e-6, "{}", l.area);
    assert_eq!((l.roof, l.ground), (l.area, l.area), "nothing above, nothing below");
    assert!(l.heating() > 0.0 && l.sensible() > 0.0 && l.oa > 0.0, "{l:?}");
    assert!(l.supply >= l.oa && !l.supply_given);
    // the generator's own function gives the same numbers for the same inputs
    let s = SpaceIn {
        area: l.area,
        clear: 2.7,
        facades: l.facades.clone(),
        roof: l.roof,
        ground: l.ground,
        people: l.people,
        light: l.light,
        equip: l.equip,
        t_heat: l.t_heat,
        t_cool: l.t_cool,
        fresh: l.kind.habitable(),
    };
    let o = rules::scoped(&RuleSet::new(), || space_load(&s));
    assert_eq!((o.heat, o.cool, o.latent, o.oa), (l.heat, l.cool, l.latent, l.oa));
}

#[test]
fn the_room_s_own_values_win_over_the_norms_and_auto_gives_them_back() {
    let (mut ed, rooms) = boxed(false);
    let id = rooms[0];
    let m = &mut ed.model;
    let before = compute(m, None).unwrap().of(id).unwrap().clone();
    assert_eq!(get_text(m, id, &PEOPLE).unwrap(), AUTO);
    set_text(m, id, &PEOPLE, "20").unwrap();
    set_text(m, id, &HEATING_SET, "22 C").unwrap();
    set_text(m, id, &AIRFLOW, "900").unwrap();
    assert_eq!(get_text(m, id, &PEOPLE).unwrap(), "20");
    let after = compute(m, None).unwrap().of(id).unwrap().clone();
    assert_eq!(after.people, 20.0);
    assert!(after.cool[4] > before.cool[4], "people heat grows: {} {}", after.cool[4], before.cool[4]);
    assert_eq!(after.t_heat, 22.0);
    assert!(after.heating() > before.heating() || before.t_heat >= 22.0);
    assert_eq!((after.supply, after.supply_given), (900.0, true));
    set_text(m, id, &PEOPLE, "auto").unwrap();
    set_text(m, id, &HEATING_SET, "").unwrap();
    set_text(m, id, &AIRFLOW, "Auto").unwrap();
    assert_eq!(compute(m, None).unwrap().of(id).unwrap(), &before);
    let e = set_text(m, id, &PEOPLE, "many").unwrap_err().to_string();
    assert!(e.contains("people") && e.contains("auto"), "{e}");
    let e = set_text(m, id, &COOLING_SET, "90").unwrap_err().to_string();
    assert!(e.contains("10") && e.contains("40"), "{e}");
}

#[test]
fn the_room_values_are_element_fields_and_the_loads_read_only_rows() {
    let (mut ed, rooms) = boxed(false);
    let id = rooms[0];
    let m = &mut ed.model;
    crate::elem::api::set(m, "room", id, "lighting_w_m2", "12", &ddc_model::TypeScope::Auto).unwrap();
    assert_eq!(stored(m, id, &LIGHTING).unwrap(), Some(12.0));
    let rows = crate::elem::api::describe(m, "room", id).unwrap();
    let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no {n}"));
    assert!(row("lighting_w_m2").editable);
    assert_eq!(row("lighting_w_m2").value.as_deref(), Some("12"));
    let heat = row("heating_load_w");
    assert!(!heat.editable && heat.value.as_deref().is_some_and(|v| v.parse::<f64>().unwrap() > 0.0));
    let e = crate::elem::api::set(m, "room", id, "heating_load_w", "5", &ddc_model::TypeScope::Auto);
    assert!(e.is_err());
    assert!(crate::elem::fields::derived("room", "heating_load_w").is_some());
}

#[test]
fn a_zone_totals_its_rooms_and_a_partition_is_not_a_facade() {
    let (mut ed, rooms) = boxed(true);
    let zone = ed.model.add_zone(&ZoneSpec { name: "Z".into(), rooms: rooms.clone() }).unwrap();
    let m = &ed.model;
    let r = compute(m, None).unwrap();
    assert_eq!(r.rooms.len(), 2);
    for l in &r.rooms {
        assert_eq!(l.facades.len(), 3, "the partition is inside: {:?}", l.facades);
    }
    let t = zone_totals(m, zone).unwrap();
    assert_eq!(t.rooms, 2);
    let sum: f64 = r.rooms.iter().map(|l| l.heating()).sum();
    assert!((t.heating - sum).abs() < 1e-9);
    let rows = crate::elem::api::describe(m, "zone", zone).unwrap();
    let total = rows.iter().find(|p| p.name == "total_heating_w").expect("zone total row");
    assert!(!total.editable && total.value.is_some());
}
