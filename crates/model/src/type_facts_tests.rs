// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::MaterialSpec;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-12, "{a} != {b}");
}

fn spec(m: &str, t: f64) -> LayerSpec {
    LayerSpec { material: m.into(), thickness: t }
}

fn with_lambda(m: &mut Model, name: &str, k: f64) {
    let s = MaterialSpec {
        name: name.into(),
        color: None,
        hatch: "none".into(),
        density: None,
        conductivity: Some(k),
        specific_heat: None,
        note: String::new(),
    };
    m.set_material(name, &s).unwrap();
}

/// 0.24/0.8 = 0.3, 0.1/0.04 = 2.5, 0.02/0.5 = 0.04: together 2.84; with 0.1 and 0.06 it is 3.
#[test]
fn transmittance_is_one_over_the_sum_of_resistances() {
    let l = [(0.24, Some(0.8)), (0.1, Some(0.04)), (0.02, Some(0.5))];
    let t = transmittance(&l, Some(0.1), Some(0.06));
    near(t.resistance, 2.84);
    near(t.u.unwrap(), 1.0 / 3.0);
    near(transmittance(&l, None, None).u.unwrap(), 1.0 / 2.84);
}

#[test]
fn a_layer_without_a_conductivity_is_named_and_gives_no_number() {
    let l = [(0.24, None), (0.1, Some(0.04)), (0.02, Some(0.0))];
    let t = transmittance(&l, Some(0.1), Some(0.06));
    assert_eq!((t.missing, t.u), (vec![0, 2], None));
    near(t.resistance, 2.5);
    assert_eq!(transmittance(&[], None, None).u, None);
}

#[test]
fn ratings_need_entered_conductivities_and_both_surface_resistances() {
    let mut m = Model::open(":memory:").unwrap();
    // not a built-in material: the typical value of its class must not be taken
    let id = m.add_slab_type("Roof", &[spec("reinforced concrete", 0.2), spec("wool x", 0.1)]).unwrap();
    assert!(m.type_ratings(Layered::Slab).unwrap().is_empty());
    let mut f = TypeFacts { fire: " A 1 ".into(), rsi: Some(0.1), ..Default::default() };
    m.set_type_facts(Layered::Slab, id, &f).unwrap();
    with_lambda(&mut m, "wool x", 0.04);
    let get = |m: &Model| m.type_ratings(Layered::Slab).unwrap()[&id].clone();
    assert_eq!(get(&m), TypeRatings { fire: "A 1".into(), ..Default::default() });
    f.rse = Some(0.3);
    m.set_type_facts(Layered::Slab, id, &f).unwrap();
    assert_eq!(get(&m).u, None, "concrete has no conductivity of its own");
    with_lambda(&mut m, "reinforced concrete", 2.0);
    // 0.1 + 0.2/2 + 0.1/0.04 + 0.3 = 3
    near(get(&m).u.unwrap(), 1.0 / 3.0);
    assert!(m.type_ratings(Layered::Wall).unwrap().is_empty());
}

/// 0.1 + 0.35/1.75 + 0.1/0.05 + 0.2 = 2.5: concrete has the class value 1.75, the wool does not
/// have its 0.04.
#[test]
fn a_typical_conductivity_in_the_result_is_named() {
    let mut m = Model::open(":memory:").unwrap();
    let l = [spec("reinforced concrete", 0.2), spec("mineral wool insulation", 0.1), spec("reinforced concrete", 0.15)];
    let id = m.add_slab_type("Roof", &l).unwrap();
    let f = TypeFacts { rsi: Some(0.1), rse: Some(0.2), ..Default::default() };
    m.set_type_facts(Layered::Slab, id, &f).unwrap();
    with_lambda(&mut m, "reinforced concrete", 1.75);
    assert!(m.type_ratings(Layered::Slab).unwrap().is_empty(), "no result, nothing to note");
    with_lambda(&mut m, "mineral wool insulation", 0.05);
    let get = |m: &Model| m.type_ratings(Layered::Slab).unwrap()[&id].clone();
    near(get(&m).u.unwrap(), 0.4);
    assert_eq!(get(&m).typical, ["reinforced concrete"], "once, though two layers have it");
    with_lambda(&mut m, "mineral wool insulation", 0.04);
    assert_eq!(get(&m).typical, ["reinforced concrete", "mineral wool insulation"]);
    with_lambda(&mut m, "reinforced concrete", 1.8);
    with_lambda(&mut m, "mineral wool insulation", 0.05);
    assert!(get(&m).typical.is_empty());
    assert!(!is_typical_conductivity("zz unknown", 1.0), "no class, no typical value");
}

#[test]
fn a_function_stated_for_one_layer_leaves_the_other_a_guess() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.add_slab_type("Floor", &[spec("tile", 0.01), spec("concrete", 0.2)]).unwrap();
    let mut l = m.slab_type_layers_full(id).unwrap();
    (l[0].function, l[0].guessed) = (LayerFn::Finish2, false);
    m.edit_slab_type(id, "Floor", &l).unwrap();
    let is = |m: &Model| -> Vec<(LayerFn, bool)> {
        m.slab_type_layers_full(id).unwrap().iter().map(|l| (l.function, l.guessed)).collect()
    };
    assert_eq!(is(&m), [(LayerFn::Finish2, false), (LayerFn::Structure, true)]);
    let head = m.change_head();
    m.edit_slab_type(id, "Floor", &l).unwrap();
    assert_eq!(m.change_head(), head, "nothing changed, nothing written");
}

#[test]
fn facts_are_stored_once_and_undone() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.add_slab_type("Floor", &[spec("concrete", 0.2)]).unwrap();
    let head = m.change_head();
    m.set_type_facts(Layered::Slab, id, &TypeFacts::default()).unwrap();
    assert_eq!(m.change_head(), head, "nothing entered, nothing written");
    let f = TypeFacts { fire: "F".into(), sound: "S".into(), rsi: Some(0.0), rse: Some(0.5) };
    m.set_type_facts(Layered::Slab, id, &f).unwrap();
    assert_eq!(m.type_facts(Layered::Slab, id).unwrap(), f);
    m.undo().unwrap();
    assert_eq!(m.type_facts(Layered::Slab, id).unwrap(), TypeFacts::default());
    let bad = TypeFacts { rsi: Some(-1.0), ..Default::default() };
    assert!(m.set_type_facts(Layered::Slab, id, &bad).is_err());
}

#[test]
fn functions_of_floor_layers_hold_while_the_materials_do() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.add_slab_type("Floor", &[spec("tile", 0.01), spec("concrete", 0.2)]).unwrap();
    let mut l = m.slab_type_layers_full(id).unwrap();
    assert!(l.iter().all(|l| l.guessed));
    assert_eq!(l[1].function, LayerFn::Structure);
    l[0].function = LayerFn::Finish2;
    l.iter_mut().for_each(|l| l.guessed = false);
    m.edit_slab_type(id, "Floor", &l).unwrap();
    let now = m.slab_type_layers_full(id).unwrap();
    assert!(now.iter().all(|l| !l.guessed));
    assert_eq!(now[0].function, LayerFn::Finish2);
    // a thickness changed elsewhere keeps them, another material does not
    m.set_slab_type(id, "Floor", &[spec("tile", 0.02), spec("concrete", 0.2)]).unwrap();
    assert_eq!(m.slab_type_layers_full(id).unwrap()[0].function, LayerFn::Finish2);
    m.set_slab_type(id, "Floor", &[spec("wood", 0.02), spec("concrete", 0.2)]).unwrap();
    assert!(m.slab_type_layers_full(id).unwrap().iter().all(|l| l.guessed));
}

#[test]
fn the_ratings_of_a_type_go_with_it_into_another_project() {
    let mut from = Model::open(":memory:").unwrap();
    let level = from.add_level("EG", 0.0).unwrap();
    let wall_type = from.add_wall_type("Fire wall", &[spec("brick", 0.24)]).unwrap();
    let f = TypeFacts { fire: "F".into(), sound: "S".into(), rsi: Some(0.13), rse: Some(0.04) };
    from.set_type_facts(Layered::Wall, wall_type, &f).unwrap();
    let (a, b) = ((0.0, 0.0), (4.0, 0.0));
    let s = crate::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = from.add_wall(&s).unwrap();
    let clip = from.clip_copy(&[("wall", w)]).unwrap();
    let clip = crate::Clip::from_text(&clip.to_text()).unwrap();

    let paste = |to: &mut Model| {
        let l = to.add_level("EG", 0.0).unwrap();
        let o = crate::PasteOpts { dx: 0.0, dy: 0.0, level: crate::PlaceLevel::Base(l) };
        to.clip_paste(&clip, &o).unwrap();
        let sql = "SELECT id FROM wall_type WHERE name='Fire wall'";
        let id: i64 = to.sql().query_row(sql, [], |r| r.get(0)).unwrap();
        to.type_facts(Layered::Wall, id).unwrap()
    };
    let mut to = Model::open(":memory:").unwrap();
    assert_eq!(paste(&mut to), f);
    to.undo().unwrap();
    let left = "SELECT count(*) FROM prop WHERE kind='wall_type'";
    assert_eq!(to.sql().query_row(left, [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    // a type of that name already there keeps what it says
    let mut own = Model::open(":memory:").unwrap();
    own.add_wall_type("Fire wall", &[spec("brick", 0.24)]).unwrap();
    assert_eq!(paste(&mut own), TypeFacts::default());
}

#[test]
fn chosen_functions_of_a_floor_outlive_a_new_name_of_the_material() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.add_slab_type("Floor", &[spec("Stuff A", 0.05), spec("Stuff B", 0.2)]).unwrap();
    let guess = m.slab_type_layers_full(id).unwrap()[0].function;
    let other = [LayerFn::Insulation, LayerFn::Structure].into_iter().find(|f| *f != guess).unwrap();
    let layers = [TypeLayer::new("Stuff A", 0.05, other), TypeLayer::new("Stuff B", 0.2, LayerFn::Structure)];
    m.edit_slab_type(id, "Floor", &layers).unwrap();
    let first = |m: &Model| {
        let l = m.slab_type_layers_full(id).unwrap().remove(0);
        (l.material, l.function, l.guessed)
    };
    with_lambda(&mut m, "Stuff A", 0.1);
    let named = MaterialSpec { name: "Stuff C".into(), ..m.material("Stuff A").unwrap().spec };
    m.set_material("Stuff A", &named).unwrap();
    assert_eq!(first(&m), ("Stuff C".to_string(), other, false));
    m.undo().unwrap();
    assert_eq!(first(&m), ("Stuff A".to_string(), other, false));
    m.replace_material("Stuff A", "Stuff B").unwrap();
    assert_eq!(first(&m), ("Stuff B".to_string(), other, false));
}

#[test]
fn a_layered_type_counts_its_levels_and_openings() {
    let mut m = Model::open(":memory:").unwrap();
    let (up, down) = (m.add_level("Up", 3.0).unwrap(), m.add_level("Down", 0.0).unwrap());
    let ty = m.add_wall_type("W", &[spec("brick", 0.2)]).unwrap();
    let mut ids = vec![];
    for (level, y) in [(up, 0.0), (down, 0.0), (up, 5.0)] {
        let s = crate::WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
        ids.push(m.add_wall(&s).unwrap());
    }
    let door = crate::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    m.add_opening(ids[0], &door).unwrap();
    let u = m.layered_type_use(crate::TypeRef::new(crate::TypeKind::Wall, ty)).unwrap();
    assert_eq!(u, LayeredUse { levels: vec![("Down".into(), 1), ("Up".into(), 2)], openings: 1 });
    let slab = m.add_slab_type("S", &[spec("concrete", 0.2)]).unwrap();
    assert_eq!(m.layered_type_use(crate::TypeRef::new(crate::TypeKind::Slab, slab)).unwrap(), LayeredUse::default());
}
