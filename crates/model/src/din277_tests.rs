// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::tests::room_6x4;
use crate::{PlanViewSpec, ViewPrim};
use ddc_ops::{Actor, Envelope, Group};

fn env(op: Op) -> Envelope {
    let mut e = Envelope::new(Actor::Agent { name: "test".into() }, "DIN 277");
    e.groups = vec![Group { id: 1, title: "g1".into(), ops: vec![op], depends_on: vec![], why: String::new() }];
    e
}

fn office(m: &Model) -> i64 {
    m.sql().query_row("SELECT min(id) FROM room", [], |r| r.get(0)).unwrap()
}

fn fills(m: &Model, level: i64) -> Vec<(i64, [u8; 3])> {
    m.plan_view(&PlanViewSpec { level, cut_height: 1.2, grids: vec![] })
        .unwrap()
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::AreaFill { room, rgb, rings } if !rings.is_empty() => Some((*room, *rgb)),
            _ => None,
        })
        .collect()
}

#[test]
fn keys_read_as_written_by_hand_or_by_a_model() {
    assert_eq!(Din277::parse("nuf 1"), Some(Din277::Nuf1));
    assert_eq!(Din277::parse("NUF-7"), Some(Din277::Nuf7));
    assert_eq!(Din277::parse(" tf "), Some(Din277::Tf));
    assert_eq!(Din277::parse("NF 3"), Some(Din277::Nuf3));
    assert_eq!(Din277::parse("vf"), Some(Din277::Vf));
    assert_eq!(Din277::parse("NUF9"), None);
    assert_eq!(Din277::parse("BGF"), None);
    assert_eq!(Din277::ALL.iter().map(|c| c.rgb()).collect::<std::collections::HashSet<_>>().len(), 9);
}

#[test]
fn one_box_totals_nrf_kgf_and_bgf() {
    // 6 x 4 outer, 0.2 walls: the office inside is 5.6 x 3.6 and guessed as office work
    let (m, lv) = room_6x4(&[("Brick", 0.2)]);
    let r = m.area_plan_report().unwrap();
    assert_eq!(r.levels.len(), 1);
    let l = &r.levels[0];
    assert_eq!(l.level, lv);
    let net = 5.6 * 3.6;
    assert!((l.by_cat[Din277::Nuf2.index()] - net).abs() < 1e-6, "{:?}", l.by_cat);
    assert_eq!((l.rooms, l.guessed, l.uncounted), (1, 1, 0));
    assert!((l.nuf() - net).abs() < 1e-6 && l.tf() == 0.0 && l.vf() == 0.0);
    assert!((l.nrf() - net).abs() < 1e-6);
    assert!((l.bgf.unwrap() - 24.0).abs() < 1e-6, "{:?}", l.bgf);
    assert!((l.kgf().unwrap() - (24.0 - net)).abs() < 1e-6);
    assert!((l.bgf.unwrap() - l.nrf() - l.kgf().unwrap()).abs() < 1e-9, "BGF = NRF + KGF");
    assert_eq!(r.total.nrf(), l.nrf());
    assert_eq!(r.total.bgf, l.bgf);
}

#[test]
fn a_room_of_an_option_not_chosen_is_in_no_area_report() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let room = office(&m);
    let (set, _) = m.add_option_set("Plan", "A").unwrap();
    let b = m.add_option(set, "B").unwrap();
    m.add_to_option(b, &[("room".to_string(), room)]).unwrap();
    let r = m.area_plan_report().unwrap();
    assert!(r.rooms.is_empty() && r.total.nrf() == 0.0, "{:?}", r.rooms);
    m.set_primary_option(b).unwrap();
    assert_eq!(m.area_plan_report().unwrap().rooms.len(), 1);
}

#[test]
fn a_category_is_one_set_op_and_one_undo_step() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let id = office(&m);
    assert!(m.param_by_name(PARAM).unwrap().is_none());
    let n0 = m.journal_len().unwrap();
    let mut op = set_op(&[id], Some(Din277::Tf));
    // written loosely, stored in its one spelling
    if let Op::Set { fields, .. } = &mut op {
        fields[0].value.v = serde_json::Value::String("t f".into());
    }
    m.apply_envelope(&env(op)).unwrap();
    assert_eq!(m.journal_len().unwrap(), n0 + 1, "the parameter and the value are one step");
    assert_eq!(m.area_category(id).unwrap(), Some(Din277::Tf));
    let d = m.param_by_name(PARAM).unwrap().unwrap();
    assert_eq!(m.param_value_of(&d, "room", id).unwrap(), Some(PVal::Text("TF".into())));
    let l = &m.area_plan_report().unwrap().levels[0];
    assert!(l.tf() > 20.0 && l.nuf() == 0.0 && l.guessed == 0);
    m.undo().unwrap();
    assert_eq!(m.journal_len().unwrap(), n0);
    assert!(m.param_by_name(PARAM).unwrap().is_none());
    assert_eq!(m.area_category(id).unwrap(), None);
}

#[test]
fn an_unknown_category_is_refused_with_the_valid_keys() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let id = office(&m);
    let n0 = m.journal_len().unwrap();
    let mut op = set_op(&[id], Some(Din277::Nuf1));
    if let Op::Set { fields, .. } = &mut op {
        fields[0].value.v = serde_json::Value::String("NUF9".into());
    }
    let e = m.apply_envelope(&env(op)).unwrap_err();
    let msg = format!("{e:?}");
    assert!(msg.contains("NUF9") && msg.contains("NUF1") && msg.contains("VF"), "{msg}");
    assert_eq!(m.journal_len().unwrap(), n0);
    assert!(m.param_by_name(PARAM).unwrap().is_none());
}

#[test]
fn an_area_plan_fills_its_rooms_by_category() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = office(&m);
    assert!(fills(&m, lv).is_empty(), "a plain plan has no area fills");
    m.set_area_plan(lv, true).unwrap();
    assert!(m.is_area_plan(lv).unwrap());
    assert_eq!(fills(&m, lv), [(id, Din277::Nuf2.rgb())]);
    m.apply_envelope(&env(set_op(&[id], Some(Din277::Vf)))).unwrap();
    assert_eq!(fills(&m, lv), [(id, Din277::Vf.rgb())]);
    m.undo().unwrap();
    m.undo().unwrap();
    assert!(!m.is_area_plan(lv).unwrap());
    assert!(fills(&m, lv).is_empty());
}

fn areas(m: &Model) -> Vec<(i64, String, f64, Option<Din277>)> {
    m.area_rooms(None).unwrap().into_iter().map(|r| (r.room, r.name.clone(), r.area, m.area_category(r.room).unwrap())).collect()
}

#[test]
fn an_area_boundary_splits_the_area_in_one_step_and_moving_it_recomputes() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = office(&m);
    let net = 5.6 * 3.6;
    m.apply_envelope(&env(set_op(&[id], Some(Din277::Nuf3)))).unwrap();
    // off an area plan a separator only divides
    m.add_room_sep(&crate::SepSpec { level: lv, a: (2.0, 0.0), b: (2.0, 4.0) }).unwrap();
    assert_eq!(areas(&m).len(), 1, "a room separator outside an area plan adds no area");
    m.undo().unwrap();
    assert!(m.room_seps(lv).unwrap().is_empty());
    m.set_area_plan(lv, true).unwrap();
    let n0 = m.journal_len().unwrap();
    let s = m.add_room_sep(&crate::SepSpec { level: lv, a: (2.0, 0.0), b: (2.0, 4.0) }).unwrap();
    assert_eq!(m.journal_len().unwrap(), n0 + 1, "the line and the new area are one step");
    let a = areas(&m);
    assert_eq!(a.len(), 2, "{a:?}");
    let cut = a.iter().find(|r| r.0 != id).unwrap().clone();
    assert_eq!((cut.1.as_str(), cut.3), ("Office", Some(Din277::Nuf3)), "the cut-off part keeps name and category");
    assert!((a.iter().map(|r| r.2).sum::<f64>() - net).abs() < 1e-6, "the parts make up the whole: {a:?}");
    let num: Vec<String> = m.sql().prepare("SELECT number FROM room ORDER BY id").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    assert_ne!(num[0], num[1], "the new area has its own number");
    let l = &m.area_plan_report().unwrap().levels[0];
    assert_eq!(l.rooms, 2);
    assert!((l.by_cat[Din277::Nuf3.index()] - net).abs() < 1e-6, "NUF 3 totals both parts");
    // moving the line moves the split
    let small = cut.2;
    m.update_room_sep(s, &crate::SepSpec { level: lv, a: (1.5, 0.0), b: (1.5, 4.0) }).unwrap();
    let moved = areas(&m);
    let now = moved.iter().find(|r| r.0 == cut.0).unwrap().2;
    assert!((small - now - 0.5 * 3.6).abs() < 1e-6, "{small} -> {now}");
    assert!((moved.iter().map(|r| r.2).sum::<f64>() - net).abs() < 1e-6);
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(areas(&m).len(), 1, "one undo takes the line and its area");
    assert!(m.room_seps(lv).unwrap().is_empty());
    assert_eq!(m.area_category(id).unwrap(), Some(Din277::Nuf3));
}

/// Two storeys, three walled boxes each; the room of each box carries the name given.
fn house_2_storeys(names: [[&str; 3]; 2]) -> Model {
    use crate::{LayerSpec, RoomSpec, WallSpec};
    let mut m = Model::open(":memory:").unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let boxes = [(0.0, 6.0, 4.0), (10.0, 13.0, 3.0), (20.0, 24.0, 4.0)];
    for (k, row) in names.iter().enumerate() {
        let lv = m.add_level(&format!("L{}", k + 1), 3.0 * k as f64).unwrap();
        for (i, &(x0, x1, y1)) in boxes.iter().enumerate() {
            let c = [(x0, 0.0), (x1, 0.0), (x1, y1), (x0, y1)];
            let specs: Vec<WallSpec> = (0..4)
                .map(|j| WallSpec { a: c[j], b: c[(j + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) })
                .collect();
            m.add_walls(&specs).unwrap();
            let number = format!("{}{}", k + 1, i + 1);
            m.add_room(&RoomSpec { level: lv, name: row[i].into(), number, point: ((x0 + x1) / 2.0, y1 / 2.0), height: 3.0 }).unwrap();
        }
    }
    m
}

fn room_named(m: &Model, name: &str) -> i64 {
    m.area_rooms(None).unwrap().into_iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no room {name}")).room
}

#[test]
fn nuf_tf_vf_add_up_to_the_room_areas_and_an_uncategorised_room_is_reported() {
    let mut m = house_2_storeys([["Living", "Boiler", "Hall"], ["Bedroom", "Study", "Balcony"]]);
    for (name, c) in [("Living", Din277::Nuf1), ("Boiler", Din277::Tf), ("Hall", Din277::Vf), ("Bedroom", Din277::Nuf1)] {
        let id = room_named(&m, name);
        m.apply_envelope(&env(set_op(&[id], Some(c)))).unwrap();
    }
    // "Study" has no stored category: counted by its name and said so; "Balcony" is outside the walls
    let r = m.area_plan_report().unwrap();
    let rooms = &r.rooms;
    assert_eq!(rooms.len(), 6);
    let of = |n: &str| rooms.iter().find(|x| x.name == n).unwrap();
    assert!(of("Study").cat.is_some() && of("Study").guessed, "{:?}", of("Study"));
    assert_eq!(of("Balcony").cat, None, "a space outside the walls has no DIN 277 category");
    assert!(of("Living").cat == Some(Din277::Nuf1) && !of("Living").guessed);
    assert!(rooms.iter().all(|x| x.area > 1.0), "every room has an area: {rooms:?}");
    // 5.6 x 3.6, 2.6 x 2.6, 3.6 x 3.6 and so on: the net area of a level is the sum of its categorised rooms
    for l in r.levels.iter().chain(std::iter::once(&r.total)) {
        let mine: f64 = rooms.iter().filter(|x| (l.level == 0 || x.level == l.level) && x.cat.is_some()).map(|x| x.area).sum();
        assert!((l.nuf() + l.tf() + l.vf() - mine).abs() < 1e-9, "{}: {} vs {mine}", l.name, l.nrf());
        assert!((l.nrf() - mine).abs() < 1e-9);
    }
    assert_eq!(r.levels.len(), 2);
    let (g, u) = (&r.levels[0], &r.levels[1]);
    assert_eq!((g.rooms, g.guessed, g.uncounted), (3, 0, 0));
    assert_eq!((u.rooms, u.guessed, u.uncounted), (3, 1, 1), "the guessed and the uncounted room are reported");
    assert_eq!((r.total.rooms, r.total.guessed, r.total.uncounted), (6, 1, 1));
    // nothing double-counted: the building is the two storeys
    assert!((r.total.nrf() - g.nrf() - u.nrf()).abs() < 1e-9);
    // the uncounted room's area is in no category
    let all: f64 = rooms.iter().map(|x| x.area).sum();
    assert!((all - r.total.nrf() - of("Balcony").area).abs() < 1e-9, "{all} vs {}", r.total.nrf());
    assert!((g.tf() - of("Boiler").area).abs() < 1e-9 && (g.vf() - of("Hall").area).abs() < 1e-9);
}

/// A storey of separators only has no BGF: its rooms must not eat the KGF of the others.
#[test]
fn a_storey_without_outline_leaves_the_building_kgf_alone() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let up = m.add_level("Roof", 9.0).unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    for k in 0..4 {
        m.add_room_sep(&crate::rooms::SepSpec { level: up, a: c[k], b: c[(k + 1) % 4] }).unwrap();
    }
    m.add_room(&crate::RoomSpec { level: up, name: "Office".into(), number: "2".into(), point: (3.0, 2.0), height: 3.0 })
        .unwrap();
    let r = m.area_plan_report().unwrap();
    assert!((r.total.nrf() - (5.6 * 3.6 + 24.0)).abs() < 1e-6, "{}", r.total.nrf());
    assert!((r.total.kgf().unwrap() - (24.0 - 5.6 * 3.6)).abs() < 1e-6, "{:?}", r.total.kgf());
}
