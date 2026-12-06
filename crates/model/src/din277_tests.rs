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
