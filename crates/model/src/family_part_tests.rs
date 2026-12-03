// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use crate::CompSpec;

const SHELF: &str = "ddcf 2
family Shelf
category furniture
host floor
param W length type 600mm
type \"A\" W=600mm
extrude Body rect(0, 0, W, 300mm) z(0, 400mm) show(3d, elev)
extrude Top rect(0, 0, W, 300mm) z(400mm, 420mm) show(3d, elev)
";

fn fx() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family(SHELF).unwrap();
    let ct = m.comp_types(fam).unwrap()[0].0;
    let a = m.add_component(&CompSpec::at(lv, ct, 0.0, 0.0)).unwrap();
    let b = m.add_component(&CompSpec::at(lv, ct, 3.0, 0.0)).unwrap();
    (m, fam, a, b)
}

fn top() -> PartDim {
    PartDim { solid: "Top".into(), clause: "z".into(), arg: 1 }
}

fn width() -> PartDim {
    PartDim { solid: "Body".into(), clause: "rect".into(), arg: 2 }
}

fn size(m: &Model, inst: i64, d: &PartDim) -> f64 {
    m.family_part_dim(inst, d).unwrap().value
}

#[test]
fn many_instances_ask_then_all_is_one_undo_step() {
    let (mut m, fam, a, b) = fx();
    let e = m.family_part_set(a, &top(), 0.45, &PartScope::Ask, Driven::Ask).unwrap_err();
    assert!(matches!(e, Error::SharedType { users: 2, .. }), "{e}");
    let (def0, t0) = (m.family_def(fam).unwrap(), m.op_top().unwrap());
    m.family_part_set(a, &top(), 0.45, &PartScope::All, Driven::Ask).unwrap();
    assert_eq!(m.op_top().unwrap(), t0 + 1);
    assert!((size(&m, a, &top()) - 0.45).abs() < 1e-9);
    assert!((size(&m, b, &top()) - 0.45).abs() < 1e-9, "every instance follows");
    m.undo().unwrap();
    assert_eq!(m.family_def(fam).unwrap(), def0);
}

#[test]
fn only_this_one_moves_to_a_new_type_in_one_undo_step() {
    let (mut m, fam, a, b) = fx();
    let (ct0, t0) = (m.component(a).unwrap().ctype, m.op_top().unwrap());
    m.family_part_set(a, &top(), 0.45, &PartScope::ThisAsNewType("Shelf tall".into()), Driven::Ask)
        .unwrap();
    assert_eq!(m.op_top().unwrap(), t0 + 1);
    assert!((size(&m, a, &top()) - 0.45).abs() < 1e-9);
    assert!((size(&m, b, &top()) - 0.42).abs() < 1e-9, "the other instance stays");
    let nf = m.family_id("Shelf tall").unwrap().expect("the new type");
    assert_ne!(nf, fam);
    assert_ne!(m.component(a).unwrap().ctype, ct0);
    m.undo().unwrap();
    assert_eq!(m.family_id("Shelf tall").unwrap(), None);
    assert_eq!(m.component(a).unwrap().ctype, ct0);
}

#[test]
fn a_formula_size_asks_and_keeps_the_formula_when_the_parameter_changes() {
    let (mut m, fam, a, b) = fx();
    let e = m.family_part_set(a, &width(), 0.8, &PartScope::All, Driven::Ask).unwrap_err();
    assert!(matches!(&e, Error::DrivenPart { params, .. } if params == &["W".to_string()]), "{e}");
    let def0 = m.family_def(fam).unwrap();
    let t0 = m.op_top().unwrap();
    m.family_part_set(a, &width(), 0.8, &PartScope::All, Driven::ChangeParam).unwrap();
    assert_eq!(m.op_top().unwrap(), t0 + 1);
    assert_eq!(m.family_def(fam).unwrap(), def0, "the formula stays");
    assert!((size(&m, b, &width()) - 0.8).abs() < 1e-9);
    m.undo().unwrap();
    assert!((size(&m, a, &width()) - 0.6).abs() < 1e-9);
}

#[test]
fn a_formula_size_for_this_one_only_gets_a_new_type_with_the_parameter() {
    let (mut m, _, a, b) = fx();
    let ct0 = m.component(a).unwrap().ctype;
    m.family_part_set(a, &width(), 0.8, &PartScope::ThisAsNewType("A wide".into()), Driven::ChangeParam)
        .unwrap();
    assert_ne!(m.component(a).unwrap().ctype, ct0);
    assert!((size(&m, a, &width()) - 0.8).abs() < 1e-9);
    assert!((size(&m, b, &width()) - 0.6).abs() < 1e-9);
    m.undo().unwrap();
    assert_eq!(m.component(a).unwrap().ctype, ct0);
}

#[test]
fn a_formula_size_replaced_with_a_number() {
    let (mut m, fam, a, b) = fx();
    m.family_part_set(a, &width(), 0.8, &PartScope::All, Driven::FixNumber).unwrap();
    let def = m.family_def(fam).unwrap();
    assert!(def.contains("rect(0, 0, 800mm, 300mm)"), "{def}");
    assert!((size(&m, b, &width()) - 0.8).abs() < 1e-9);
    assert!(m.family_part_dim(a, &width()).unwrap().params.is_empty());
    m.undo().unwrap();
    assert!(m.family_def(fam).unwrap().contains("rect(0, 0, W, 300mm)"));
}

#[test]
fn a_type_parameter_asks_with_the_types_and_can_change_the_current_type_only() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family(&SHELF.replace("W=600mm\n", "W=600mm\ntype \"B\" W=700mm\n")).unwrap();
    let ct = |m: &Model, n: &str| m.comp_types(fam).unwrap().into_iter().find(|t| t.1 == n).unwrap().0;
    let (ta, tb) = (ct(&m, "A"), ct(&m, "B"));
    let a = m.add_component(&CompSpec::at(lv, ta, 0.0, 0.0)).unwrap();
    // one instance, yet the second type would change too
    let e = m.family_part_set(a, &width(), 0.8, &PartScope::Ask, Driven::ChangeParam).unwrap_err();
    let Error::SharedParam { param, types, users } = &e else { panic!("{e}") };
    assert_eq!((param.as_str(), types.len(), *users), ("W", 2, 1));
    assert!(types.contains(&"A".to_string()) && types.contains(&"B".to_string()), "{types:?}");
    let c = m.add_component(&CompSpec::at(lv, tb, 6.0, 0.0)).unwrap();
    let t0 = m.op_top().unwrap();
    m.family_part_set(a, &width(), 0.8, &PartScope::ThisType, Driven::ChangeParam).unwrap();
    assert_eq!(m.op_top().unwrap(), t0 + 1);
    assert!((size(&m, a, &width()) - 0.8).abs() < 1e-9);
    assert!((size(&m, c, &width()) - 0.7).abs() < 1e-9, "the other type stays");
    m.undo().unwrap();
    assert!((size(&m, a, &width()) - 0.6).abs() < 1e-9);
    m.family_part_set(a, &width(), 0.8, &PartScope::All, Driven::ChangeParam).unwrap();
    assert!((size(&m, c, &width()) - 0.8).abs() < 1e-9, "every type of the family");
    m.undo().unwrap();
    assert!((size(&m, c, &width()) - 0.7).abs() < 1e-9);
    // a number in the family text belongs to every type
    for (d, driven) in [(top(), Driven::Ask), (width(), Driven::FixNumber)] {
        let e = m.family_part_set(a, &d, 0.5, &PartScope::ThisType, driven).unwrap_err();
        assert!(matches!(e, Error::Invalid(_)), "{e}");
    }
}
