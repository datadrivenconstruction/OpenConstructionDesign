// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use crate::geom_props::tests::fixture;
use crate::elem::{Cap, FAMILIES};
use ddc_model::TYPE_ROW;

fn val(m: &Model, t: &str, id: i64, name: &str) -> Option<String> {
    describe(m, t, id).unwrap().into_iter().find(|r| r.name == name).and_then(|r| r.value)
}

#[test]
fn wall_lists_type_first_then_its_own_values() {
    let fx = fixture();
    let w = fx.ids["wall"];
    let list = describe(&fx.ed.model, "wall", w).unwrap();
    assert_eq!(list[0].name, TYPE_ROW);
    let h = list.iter().find(|r| r.name == "height").expect("height row");
    assert_eq!((h.kind, h.unit.as_str(), h.origin), ("length", "m", ParamOrigin::Native));
    // the column the height row writes is not listed twice
    assert_eq!(list.iter().filter(|r| r.name == "height").count(), 1);
}

#[test]
fn native_value_goes_through_the_panel_edit_and_undoes() {
    let mut fx = fixture();
    let w = fx.ids["wall"];
    let m = &mut fx.ed.model;
    let before = val(m, "wall", w, "height");
    set(m, "wall", w, "height", "3.7", &TypeScope::Auto).unwrap();
    assert_eq!(val(m, "wall", w, "height").as_deref(), Some("3.7"));
    m.undo().unwrap();
    assert_eq!(val(m, "wall", w, "height"), before);
    assert!(set(m, "wall", w, "height", "-5", &TypeScope::Auto).is_err(), "out of range");
    assert!(set(m, "wall", w, "height", "tall", &TypeScope::Auto).is_err());
}

#[test]
fn every_family_lists_its_parameters() {
    let fx = fixture();
    for f in FAMILIES {
        let Some(id) = fx.ids.get(f.table) else { continue };
        let Cap::Yes(get) = f.params else { panic!("{}: no list", f.table) };
        let list = get(&fx.ed.model, f.table, *id).unwrap_or_else(|e| panic!("{}: {e}", f.table));
        assert!(!list.is_empty(), "{}", f.table);
    }
}

#[test]
fn untyped_kind_refuses_a_type_change() {
    let mut c = super::super::matrix::ctx("grid");
    let g = c.id;
    let e = set_type(&mut c.ed.model, "grid", g, 1).unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
    let e = edit_parts(&mut c.ed.model, "grid", g).unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
}

#[test]
fn phase_rows_are_listed_and_set_through_the_phase_call_in_one_undo_step() {
    let mut fx = fixture();
    let w = fx.ids["wall"];
    let m = &mut fx.ed.model;
    let ph = m.phases().unwrap();
    let before = m.element_phase("wall", w).unwrap();
    assert!(val(m, "wall", w, PHASE_STATUS).is_some());
    set(m, "wall", w, PHASE_CREATED, "existing", &TypeScope::Auto).unwrap();
    assert_eq!(m.element_phase("wall", w).unwrap().created, ph[0].id);
    assert_eq!(val(m, "wall", w, PHASE_CREATED), Some(ph[0].name.clone()));
    assert_eq!(val(m, "wall", w, PHASE_DEMOLISHED).as_deref(), Some("none"));
    m.undo().unwrap();
    assert_eq!(m.element_phase("wall", w).unwrap(), before);
    let e = set(m, "wall", w, PHASE_DEMOLISHED, "Stage 9", &TypeScope::Auto).unwrap_err().to_string();
    assert!(e.contains("no phase 'Stage 9'") && e.contains(&ph[0].name), "{e}");
    assert_eq!(listed_name(m, "wall", w, "Phase Created").as_deref(), Some(PHASE_CREATED));
    assert!(describe(m, "grid", 1).map_or(true, |l| l.iter().all(|r| !r.name.starts_with("phase."))));
}
