// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::elem::matrix::ctx;

fn layer(material: &str, mm: f64, function: Option<&str>) -> LayerIn {
    LayerIn { material: material.into(), thickness_mm: mm, function: function.map(str::to_string), wrap: None }
}

fn type_of(m: &Model, table: &str, id: i64) -> TypeRef {
    m.elem_type_ref(table, id).unwrap().expect("the fixture element has a type")
}

fn err_of(m: &mut Model, t: Target, ed: TypeEdit) -> String {
    edit(m, t, &ed).expect_err("refused")
}

#[test]
fn wall_layers_change_the_type_of_every_instance_in_one_undo_step() {
    let mut c = ctx("wall");
    let m = &mut c.ed.model;
    let t = type_of(m, "wall", c.id);
    let before = m.wall_type_layers_full(t.id).unwrap();
    let mut ls = vec![layer("concrete", 200.0, Some("structure")), layer("insulation", 100.0, Some("insulation"))];
    ls[1].wrap = Some(true);
    let ed = TypeEdit { layers: Some(ls), wrap_inserts: Some("both".into()), ..Default::default() };
    let d = edit(m, Target::Type(t), &ed).unwrap();
    assert_eq!(d.target, Target::Type(t));
    assert!(d.instances >= 1, "{d:?}");
    assert!((d.total_mm.unwrap() - 300.0).abs() < 1e-6);
    let now = m.wall_type_layers_full(t.id).unwrap();
    assert_eq!(now.len(), 2);
    assert_eq!(now[1].function, LayerFn::Insulation);
    let s = m.wall_structure(t.id, 3.0).unwrap();
    assert_eq!(s.at_inserts, Wrap::Both);
    assert_eq!(s.wraps.get(1), Some(&true));
    m.undo().unwrap();
    assert_eq!(m.wall_type_layers_full(t.id).unwrap(), before, "one undo restores layers and wrap");
}

#[test]
fn a_copy_is_made_renamed_and_edited_in_one_undo_step_and_instances_keep_the_original() {
    let mut c = ctx("slab");
    let m = &mut c.ed.model;
    let t = type_of(m, "slab", c.id);
    let ed = TypeEdit {
        duplicate_as: Some("Floor copy".into()),
        name: Some("سقف خرساني ٢٠٠".into()),
        layers: Some(vec![layer("concrete", 200.0, None), layer("screed", 50.0, None)]),
        params: vec![("Fire rating".into(), "REI 90".into())],
        ..Default::default()
    };
    let d = edit(m, Target::Type(t), &ed).unwrap();
    let Target::Type(copy) = d.target else { panic!("{d:?}") };
    assert!(d.created && copy != t && d.instances == 0, "{d:?}");
    // RTL text is kept as typed
    assert_eq!(m.type_info(copy).unwrap().unwrap().name, "سقف خرساني ٢٠٠");
    assert_eq!(layers(m, copy).unwrap().len(), 2);
    assert!(m.props("slab_type", copy.id).unwrap().iter().any(|p| p.0 == "Fire rating"));
    assert_eq!(type_of(m, "slab", c.id), t, "the instance keeps its type");
    m.undo().unwrap();
    assert!(m.type_info(copy).unwrap().is_none(), "one undo removes the copy with its edits");
}

#[test]
fn stair_railing_and_curtain_types_take_parameters_and_names() {
    for table in ["stair", "railing", "curtain_wall"] {
        let mut c = ctx(table);
        let m = &mut c.ed.model;
        let ty = m.elem_type_add(table, "Base").unwrap();
        m.set_elem_type(table, c.id, Some(ty)).unwrap();
        let t = type_of(m, table, c.id);
        let ed = TypeEdit {
            name: Some("日本語の型".into()),
            params: vec![("Riser max".into(), "0.18".into())],
            ..Default::default()
        };
        let d = edit(m, Target::Type(t), &ed).unwrap();
        assert_eq!(d.instances, 1, "{table}");
        assert_eq!(m.type_info(t).unwrap().unwrap().name, "日本語の型");
        assert!(m.props("elem_type", t.id).unwrap().iter().any(|p| p.0 == "Riser max"), "{table}");
        m.undo().unwrap();
        assert_eq!(m.type_info(t).unwrap().unwrap().name, "Base", "{table}: one undo");
        assert!(m.props("elem_type", t.id).unwrap().is_empty(), "{table}: one undo");
        let e = err_of(m, Target::Type(t), TypeEdit { layers: Some(vec![layer("steel", 10.0, None)]), ..Default::default() });
        assert!(e.contains("wall_type and slab_type"), "{e}");
    }
}

#[test]
fn every_refusal_names_what_is_allowed() {
    let mut c = ctx("wall");
    let m = &mut c.ed.model;
    let t = Target::Type(type_of(m, "wall", c.id));
    let with = |ls: Vec<LayerIn>| TypeEdit { layers: Some(ls), ..Default::default() };
    let e = err_of(m, t, with(vec![]));
    assert!(e.contains("give 1 to 32 layers"), "{e}");
    let e = err_of(m, t, with(vec![layer("concrete", 0.0, None)]));
    assert!(e.contains("thickness_mm is 0") && e.contains("mm"), "{e}");
    let e = err_of(m, t, with(vec![layer("concrete", 200.0, Some("bearing"))]));
    assert!(e.contains("allowed: structure, substrate, insulation, air, membrane, finish1, finish2"), "{e}");
    let e = err_of(m, t, with(vec![layer(" ", 200.0, None)]));
    assert!(e.contains("layers[1].material is empty"), "{e}");
    let e = err_of(m, t, TypeEdit { wrap_ends: Some("all".into()), ..Default::default() });
    assert!(e.contains("allowed: none, ext, int, both"), "{e}");
    let long = "W".repeat(MAX_NAME + 1);
    let e = err_of(m, t, TypeEdit { name: Some(long), ..Default::default() });
    assert!(e.contains("129 characters; at most 128"), "{e}");
    let e = err_of(m, t, TypeEdit { name: Some("a\nb".into()), ..Default::default() });
    assert!(e.contains("control character"), "{e}");
    let e = err_of(m, t, TypeEdit::default());
    assert!(e.starts_with("nothing to change"), "{e}");
    let e = err_of(m, Target::Mep(999_999), TypeEdit::default());
    assert!(e.contains("no mep_system:999999"), "{e}");
    let e = parse_target("door_type:1").unwrap_err();
    assert!(e.contains("wall_type, slab_type, member_type, stair_type, railing_type, curtain_type, mep_system"), "{e}");
    // a slab layer stores no function
    let mut s = ctx("slab");
    let st = Target::Type(type_of(&s.ed.model, "slab", s.id));
    let e = err_of(&mut s.ed.model, st, with(vec![layer("concrete", 200.0, Some("structure"))]));
    assert!(e.contains("wall layers only"), "{e}");
}

#[test]
fn a_pinned_instance_stops_a_shape_change_until_allowed_or_copied() {
    let mut c = ctx("wall");
    let m = &mut c.ed.model;
    let t = type_of(m, "wall", c.id);
    m.pin(&[("wall", c.id)]).unwrap();
    let head = m.change_head();
    let ls = || Some(vec![layer("brick", 250.0, None)]);
    let e = err_of(m, Target::Type(t), TypeEdit { layers: ls(), ..Default::default() });
    assert!(e.contains("pinned") && e.contains(&format!("wall:{}", c.id)) && e.contains("allow_pinned"), "{e}");
    assert_eq!(m.change_head(), head, "a refusal writes nothing");
    // a name or a parameter is no shape change
    edit(m, Target::Type(t), &TypeEdit { name: Some("Renamed".into()), ..Default::default() }).unwrap();
    let copy = TypeEdit { duplicate_as: Some("Pinned copy".into()), layers: ls(), ..Default::default() };
    assert!(edit(m, Target::Type(t), &copy).unwrap().created);
    let all = TypeEdit { layers: ls(), allow_pinned: true, ..Default::default() };
    assert!(edit(m, Target::Type(t), &all).unwrap().instances >= 1);
}

#[test]
fn targets_read_back_as_written() {
    for s in ["wall_type:3", "slab_type:2", "member_type:5", "stair_type:4", "railing_type:1", "curtain_type:7", "mep_system:2"] {
        assert_eq!(target_text(parse_target(s).unwrap()), s);
    }
}
