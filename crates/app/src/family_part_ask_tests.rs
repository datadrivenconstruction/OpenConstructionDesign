// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use ddc_model::CompSpec;

const SHELF: &str = "ddcf 2
family Shelf
category furniture
host floor
param W length type 600mm
type \"A\" W=600mm
extrude Body rect(0, 0, W, 300mm) z(0, 400mm) show(3d, elev)
extrude Top rect(0, 0, W, 300mm) z(400mm, 420mm) show(3d, elev)
";

fn fx() -> (Editor, i64, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (fam, a, b) = shelves(&mut ed);
    (ed, fam, a, b)
}

/// The family and two instances of it.
pub(crate) fn shelves(ed: &mut Editor) -> (i64, i64, i64) {
    let lv = ed.level;
    let m = &mut ed.model;
    let fam = m.load_family(SHELF).unwrap();
    let ct = m.comp_types(fam).unwrap()[0].0;
    let a = m.add_component(&CompSpec::at(lv, ct, 0.0, 0.0)).unwrap();
    let b = m.add_component(&CompSpec::at(lv, ct, 3.0, 0.0)).unwrap();
    (fam, a, b)
}

pub(crate) fn change(inst: i64, solid: &str, clause: &str, arg: usize, value: f64) -> Change {
    let dim = PartDim { solid: solid.into(), clause: clause.into(), arg };
    Change { inst, dim, value, scope: PartScope::Ask, driven: Driven::Ask }
}

fn size(ed: &Editor, c: &Change, inst: i64) -> f64 {
    ed.model.family_part_dim(inst, &c.dim).unwrap().value
}

#[test]
fn by_hand_the_scope_question_then_all_or_this_one() {
    let (mut ed, fam, a, b) = fx();
    let c = change(a, "Top", "z", 1, 0.45);
    let depth = ed.undo_depth();
    assert_eq!(attempt(&mut ed, &c).unwrap(), Some(Ask::Scope { users: 2 }));
    assert_eq!(ed.undo_depth(), depth, "a question writes nothing");
    let all = Change { scope: PartScope::All, ..c.clone() };
    assert_eq!(attempt(&mut ed, &all).unwrap(), None);
    assert_eq!(ed.undo_depth(), depth + 1);
    assert!((size(&ed, &c, b) - 0.45).abs() < 1e-9);
    ed.undo();
    assert!((size(&ed, &c, b) - 0.42).abs() < 1e-9);
    let name = new_type_name(&ed.model, a);
    assert_eq!(name, "Shelf 2");
    let one = Change { scope: PartScope::ThisAsNewType(name.clone()), ..c.clone() };
    assert_eq!(attempt(&mut ed, &one).unwrap(), None);
    assert!((size(&ed, &c, a) - 0.45).abs() < 1e-9);
    assert!((size(&ed, &c, b) - 0.42).abs() < 1e-9, "the others stay");
    assert!(ed.model.family_id(&name).unwrap().is_some());
    ed.undo();
    assert!(ed.model.family_id(&name).unwrap().is_none());
    assert_eq!(ed.model.family_def(fam).unwrap().contains("420mm"), true);
}

#[test]
fn by_hand_the_formula_question_then_parameter_or_number() {
    let (mut ed, fam, a, b) = fx();
    let c = Change { scope: PartScope::All, ..change(a, "Body", "rect", 2, 0.8) };
    let q = attempt(&mut ed, &c).unwrap();
    assert!(matches!(&q, Some(Ask::Driven { params, .. }) if params == "W"), "{q:?}");
    let keep = Change { driven: Driven::ChangeParam, ..c.clone() };
    assert_eq!(attempt(&mut ed, &keep).unwrap(), None);
    assert!(ed.model.family_def(fam).unwrap().contains("rect(0, 0, W, 300mm)"), "the formula stays");
    assert!((size(&ed, &c, b) - 0.8).abs() < 1e-9);
    ed.undo();
    assert!((size(&ed, &c, b) - 0.6).abs() < 1e-9);
    let fix = Change { driven: Driven::FixNumber, ..c.clone() };
    assert_eq!(attempt(&mut ed, &fix).unwrap(), None);
    assert!(ed.model.family_def(fam).unwrap().contains("rect(0, 0, 800mm, 300mm)"));
    ed.undo();
    assert!(ed.model.family_def(fam).unwrap().contains("rect(0, 0, W, 300mm)"));
}

#[test]
fn finishing_in_place_asks_and_only_this_one_gets_a_new_type() {
    const PLAIN: &str = "ddcf 2
family Plain
category furniture
host floor
type \"P\"
extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm) show(3d, elev)
";
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let fam = ed.model.load_family(PLAIN).unwrap();
    let plain = ed.model.comp_types(fam).unwrap()[0].0;
    let c = ed.model.add_component(&CompSpec::at(lv, plain, 0.0, 0.0)).unwrap();
    let cat = ddc_geom::component::Category::Furniture;
    let (_, a) = ed.model.family_capture("Set", cat, &[("comp", c)]).unwrap();
    let ct = ed.model.component(a).unwrap().ctype;
    let b = ed.model.add_component(&CompSpec::at(lv, ct, 3.0, 0.0)).unwrap();
    let ses = ed.model.family_edit_begin(a).unwrap();
    let e = crate::family_inplace::finish_op(&mut ed, &ses, &[], &PartScope::Ask).unwrap_err();
    assert!(matches!(e, Error::SharedType { users: 2, .. }), "{e}");
    let depth = ed.undo_depth();
    let one = PartScope::ThisAsNewType("Set 2".into());
    crate::family_inplace::finish_op(&mut ed, &ses, &[], &one).unwrap();
    assert_eq!(ed.undo_depth(), depth + 1);
    assert_ne!(ed.model.component(a).unwrap().ctype, ct);
    assert_eq!(ed.model.component(b).unwrap().ctype, ct);
    ed.undo();
    assert_eq!(ed.model.component(a).unwrap().ctype, ct);
    assert!(ed.model.family_id("Set 2").unwrap().is_none());
    crate::family_inplace::finish_op(&mut ed, &ses, &[], &PartScope::All).unwrap();
    assert_eq!(ed.model.component(b).unwrap().ctype, ct, "all stay on the family, which changed");
}

#[test]
fn by_hand_a_type_parameter_names_the_types_and_offers_the_current_one() {
    let (mut ed, _, a, b) = fx();
    let ta = ed.model.elem_type_ref("comp", a).unwrap().unwrap();
    let tb = ed.model.duplicate_type_ref(ta, "B").unwrap();
    ed.model.set_instances_type("comp", &[b], tb).unwrap();
    let c = Change { driven: Driven::ChangeParam, ..change(a, "Body", "rect", 2, 0.8) };
    let q = attempt(&mut ed, &c).unwrap();
    assert_eq!(q, Some(Ask::Param { param: "W".into(), types: "A, B".into() }));
    let text = crate::tr("fam_part.ask_param", &[("param", "W"), ("types", "A, B")]);
    assert!(text.contains("A, B"), "{text}");
    let depth = ed.undo_depth();
    let one = Change { scope: PartScope::ThisType, ..c.clone() };
    assert_eq!(attempt(&mut ed, &one).unwrap(), None);
    assert_eq!(ed.undo_depth(), depth + 1);
    assert!((size(&ed, &c, a) - 0.8).abs() < 1e-9 && (size(&ed, &c, b) - 0.6).abs() < 1e-9);
    ed.undo();
    assert!((size(&ed, &c, a) - 0.6).abs() < 1e-9);
}

#[test]
fn family_part_sizes_are_typed_in_project_units() {
    let get = |typed: &str, u, mark| typed_size("", typed, u, mark).unwrap().unwrap();
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    near(get("450", Units::Metric, DecimalMark::Point), 0.45);
    near(get("0.45 m", Units::Metric, DecimalMark::Point), 0.45);
    near(get("450,5", Units::Metric, DecimalMark::Comma), 0.4505);
    near(get("-200", Units::Metric, DecimalMark::Point), -0.2);
    near(get("1'-6\"", Units::Imperial, DecimalMark::Point), 0.4572);
    near(get("18\"", Units::Imperial, DecimalMark::Point), 0.4572);
    for u in [Units::Metric, Units::Imperial] {
        for mark in [DecimalMark::Point, DecimalMark::Comma] {
            let shown = edit_length_mark(0.4572, u, mark);
            assert_eq!(typed_size(&shown, &shown, u, mark), Ok(None), "an untouched size is no change");
            near(get(&shown, u, mark), 0.4572);
        }
    }
}

#[test]
fn a_mistyped_family_part_size_says_why() {
    for typed in ["6oo", "", "12 xyz", "--5"] {
        for u in [Units::Metric, Units::Imperial] {
            let why = typed_size("600", typed, u, DecimalMark::Point).unwrap_err();
            assert!(!why.trim().is_empty(), "{typed}");
        }
    }
}

#[test]
fn a_taken_or_empty_family_part_name_says_why() {
    let (mut ed, _, a, _) = fx();
    let off = |ed: &Editor, by_type: bool, n: &str| name_off(&ed.model, a, by_type, n);
    assert_eq!(off(&ed, false, " "), Some(t("fam_part.name_empty")));
    assert_eq!(off(&ed, false, "Shelf"), Some(t("fam_part.name_taken")));
    assert_eq!(off(&ed, false, "Shelf 2"), None);
    assert_eq!(off(&ed, true, "A"), Some(t("fam_part.name_taken")));
    assert_eq!(off(&ed, true, "Shelf"), None, "a type may be named like its family");
    let c = Change { scope: PartScope::ThisAsNewType("Shelf".into()), ..change(a, "Top", "z", 1, 0.45) };
    assert!(attempt(&mut ed, &c).is_err(), "the model refuses the taken name too");
}
