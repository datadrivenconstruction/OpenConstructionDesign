// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The result of a linked boolean stands for its parts: it alone is drawn, measured, listed and
//! checked, while the parts stay in the project and come back when the link or the result goes.

use ddc_geom::csg::BoolOp;
use ddc_model::{BoolRequest, ClashParams, ClashSide, ColumnSpec, Form, MassSpec, MemberShape, Model, PasteOpts, PlaceLevel, Target};

type P3 = (f64, f64, f64);

fn cube(m: &mut Model, level: i64, lo: P3, hi: P3) -> i64 {
    let form = Form::Cuboid { lo, hi };
    m.add_mass(&MassSpec { level, name: "box".into(), void: false, inplace: false, form }).unwrap()
}

fn join(m: &mut Model, op: BoolOp, a: i64, b: i64) -> i64 {
    m.apply_boolean(&BoolRequest { op, a, b, name: None }).unwrap()
}

/// A 4 x 4 x 3 block and a 1 x 1 post through it.
fn setup() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L0", 0.0).unwrap();
    let a = cube(&mut m, l, (0., 0., 0.), (4., 4., 3.));
    let b = cube(&mut m, l, (1., 1., -1.), (2., 2., 4.));
    (m, l, a, b)
}

/// The forms that count, the same in every reading of the model.
fn shown(m: &Model, level: i64) -> Vec<i64> {
    let ids: Vec<i64> = m.mass_measures().unwrap().iter().map(|x| x.mass).collect();
    let mut plan: Vec<i64> = m.struct_plan(level, 1.2).unwrap().iter().filter(|p| p.kind == "mass").map(|p| p.id).collect();
    plan.sort_unstable();
    plan.dedup();
    assert_eq!(plan, ids, "plan");
    let mut cut: Vec<i64> =
        m.struct_section((-90., 1.5), (90., 1.5), 90.0).unwrap().iter().filter(|p| p.kind == "mass").map(|p| p.id).collect();
    cut.sort_unstable();
    cut.dedup();
    assert_eq!(cut, ids, "section");
    let n = ddc_model::category_counts(m).into_iter().find(|c| c.0 == "mass").unwrap().1;
    assert_eq!(n as usize, ids.len(), "count");
    ids
}

fn total(m: &Model) -> f64 {
    m.mass_measures().unwrap().iter().map(|x| x.volume).sum()
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6, "{what}: {got} instead of {want}");
}

#[test]
fn only_the_result_counts_and_the_parts_come_back() {
    let (mut m, l, a, b) = setup();
    assert_eq!(shown(&m, l), [a, b]);
    let r = join(&mut m, BoolOp::Subtract, a, b);
    assert_eq!(shown(&m, l), [r]);
    near(total(&m), 45.0, "volume");
    // a part is still in the project and drives the result
    m.move_mass(b, (0.0, 0.5, 0.0)).unwrap();
    m.move_mass(b, (2.5, 0.0, 0.0)).unwrap();
    near(total(&m), 46.5, "volume after an edit of the hidden post");
    m.undo().unwrap();
    m.undo().unwrap();

    m.undo().unwrap();
    assert_eq!(shown(&m, l), [a, b], "undo of the cut");
    let r = join(&mut m, BoolOp::Subtract, a, b);
    m.delete_mass(r).unwrap();
    assert_eq!(shown(&m, l), [a, b], "the result is deleted");
    m.undo().unwrap();
    assert_eq!(shown(&m, l), [r]);
    m.release_boolean(r).unwrap();
    assert_eq!(shown(&m, l), [a, b, r], "the link is released");
    m.undo().unwrap();
}

/// While the result exists its other part stays hidden, whatever happens to the first one.
#[test]
fn a_deleted_part_brings_nothing_back() {
    for gone_first in [false, true] {
        let (mut m, l, a, b) = setup();
        let r = join(&mut m, BoolOp::Subtract, a, b);
        let (gone, left) = if gone_first { (a, b) } else { (b, a) };
        m.delete_mass(gone).unwrap();
        assert_eq!(shown(&m, l), [r], "a part is deleted");
        near(total(&m), 45.0, "a part is deleted");
        // a new form may get the number of the deleted one: it is no part
        let far = cube(&mut m, l, (0., 1.2, 9.), (1., 1.8, 10.));
        assert!(m.mass_measures().unwrap().iter().any(|x| x.mass == far));
        m.undo().unwrap();

        // the part that is left still drives the result, and the result moves as a whole
        m.move_mass(left, (0.5, 0.0, 0.0)).unwrap();
        near(total(&m), 45.0, "the part that is left moves");
        m.undo().unwrap();
        let low = |m: &Model| m.mass_body(r).unwrap().bbox().unwrap().0;
        let was = m.mass(r).unwrap();
        m.move_mass(r, (7.0, 0.0, 0.0)).unwrap();
        near(low(&m).x, 7.0, "moved");
        near(total(&m), 45.0, "moved");
        m.undo().unwrap();
        assert_eq!(m.mass(r).unwrap(), was);
        m.move_elements(&[Target::Mass(r)], (7.0, 0.0)).unwrap();
        near(low(&m).x, 7.0, "moved with the tool");
        m.undo().unwrap();
        assert_eq!(m.mass(r).unwrap(), was);

        // a copy with the part that is left is linked like the original
        m.copy_elements(&[Target::Mass(left), Target::Mass(r)], &[(10.0, 0.0)]).unwrap();
        assert_eq!(shown(&m, l).len(), 2, "copy");
        near(total(&m), 90.0, "copy");
        m.undo().unwrap();
        let clip = m.clip_copy(&[("mass", left), ("mass", r)]).unwrap();
        m.clip_paste(&clip, &PasteOpts { dx: 10.0, dy: 0.0, level: PlaceLevel::Same }).unwrap();
        assert_eq!(shown(&m, l).len(), 2, "paste");
        m.undo().unwrap();

        m.delete_mass(left).unwrap();
        assert_eq!(shown(&m, l), [r], "both parts are deleted");
        assert!(m.boolean_link(r).unwrap().is_none(), "a plain form now");
        m.undo().unwrap();
        m.delete_mass(r).unwrap();
        assert_eq!(shown(&m, l), [left], "the result is deleted");
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(shown(&m, l), [r]);
        assert_eq!(m.boolean_link(r).unwrap().map(|x| (x.a, x.b)), Some((a, b)));
    }
}

#[test]
fn a_moved_result_takes_its_parts_along() {
    let (mut m, l, a, b) = setup();
    let r = join(&mut m, BoolOp::Intersect, a, b);
    let c = cube(&mut m, l, (1., 1., 1.), (2., 2., 2.));
    let r2 = join(&mut m, BoolOp::Intersect, r, c);
    near(total(&m), 1.0, "chain");
    // far enough that a half-moved chain would be empty
    m.move_mass(r2, (50.0, 0.0, 0.0)).unwrap();
    near(total(&m), 1.0, "moved chain");
    near(m.mass_body(r2).unwrap().bbox().unwrap().0.x, 51.0, "moved chain");
    near(m.mass_body(a).unwrap().bbox().unwrap().0.x, 50.0, "the first part");
    m.undo().unwrap();

    // copies in height, linked
    let all = [a, b, c, r, r2].map(Target::Mass);
    m.copy_elements_z(&all, &[(20.0, 0.0, 30.0)]).unwrap();
    assert_eq!(m.mass_measures().unwrap().len(), 2, "copy in height");
    near(total(&m), 2.0, "copy in height");
    m.undo().unwrap();

    // the step inside the chain is deleted: its own parts go with it, nothing comes back
    m.delete_mass(r).unwrap();
    let ids: Vec<i64> = m.mass_measures().unwrap().iter().map(|x| x.mass).collect();
    assert_eq!(ids, [r2], "the middle of the chain is deleted");
    m.undo().unwrap();
    assert_eq!(m.masses().unwrap(), [a, b, r, c, r2]);
    near(total(&m), 1.0, "undo");
}

#[test]
fn a_part_shared_with_a_body_left_behind_holds_the_move() {
    let (mut m, l, a, b) = setup();
    let r = join(&mut m, BoolOp::Subtract, a, b);
    let d = cube(&mut m, l, (0., 0., 3.), (4., 4., 3.5));
    let s = join(&mut m, BoolOp::Subtract, d, b);
    let e = m.move_mass(r, (1.0, 0.0, 0.0)).unwrap_err();
    assert!(e.to_string().contains(&format!("also shapes mass {s}")), "{e}");
    let e = m.move_elements(&[Target::Mass(r)], (1.0, 0.0)).unwrap_err();
    assert!(e.to_string().contains("select both"), "{e}");
    m.move_elements(&[Target::Mass(r), Target::Mass(s)], (1.0, 0.0)).unwrap();
    near(total(&m), 45.0 + 7.5, "both moved");
    near(m.mass_body(b).unwrap().bbox().unwrap().0.x, 2.0, "the shared part moved once");
}

#[test]
fn chains_and_shared_parts() {
    let (mut m, l, a, b) = setup();
    let r = join(&mut m, BoolOp::Subtract, a, b);
    let c = cube(&mut m, l, (3., 1., -1.), (3.5, 2., 4.));
    let r2 = join(&mut m, BoolOp::Subtract, r, c);
    assert_eq!(shown(&m, l), [r2], "chain");
    near(total(&m), 43.5, "chain");
    m.delete_mass(r2).unwrap();
    assert_eq!(shown(&m, l), [r, c], "the end of the chain is deleted");
    m.undo().unwrap();

    // the post cuts a second block too: hidden until the last result with it is gone
    let d = cube(&mut m, l, (0., 0., 3.), (4., 4., 3.5));
    let s = join(&mut m, BoolOp::Subtract, d, b);
    let ids: Vec<i64> = m.mass_measures().unwrap().iter().map(|x| x.mass).collect();
    assert_eq!(ids, [r2, s], "shared post");
    near(total(&m), 43.5 + 7.5, "shared post");
    m.release_boolean(s).unwrap();
    assert!(!m.mass_measures().unwrap().iter().any(|x| x.mass == b), "the post still cuts the first block");
}

#[test]
fn copies_keep_the_link_or_are_plain_forms() {
    let (mut m, l, a, b) = setup();
    let r = join(&mut m, BoolOp::Subtract, a, b);
    // the result alone: a plain form that needs no parts
    let c = m.copy_elements(&[Target::Mass(r)], &[(10.0, 0.0), (20.0, 0.0)]).unwrap();
    assert_eq!(shown(&m, l).len(), 3);
    near(total(&m), 3.0 * 45.0, "copies of the result");
    assert!(c.iter().all(|t| matches!(t, Target::Mass(i) if m.boolean_link(*i).unwrap().is_none())));
    m.undo().unwrap();
    assert_eq!(shown(&m, l), [r]);

    // result and parts together: the copy is linked like the original
    let all = [Target::Mass(a), Target::Mass(b), Target::Mass(r)];
    m.copy_elements(&all, &[(10.0, 0.0)]).unwrap();
    assert_eq!(shown(&m, l).len(), 2, "one more result");
    near(total(&m), 90.0, "copy of the whole");
    m.undo().unwrap();
    assert_eq!(shown(&m, l), [r]);
    let links = |m: &Model| m.sql().query_row("SELECT count(*) FROM mass_bool", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(links(&m), 1, "undo takes the copied link");

    let items = [("mass", a), ("mass", b), ("mass", r)];
    let clip = m.clip_copy(&items).unwrap();
    m.clip_paste(&clip, &PasteOpts { dx: 10.0, dy: 0.0, level: PlaceLevel::Same }).unwrap();
    assert_eq!((shown(&m, l).len(), links(&m)), (2, 2), "paste");
    m.undo().unwrap();
    assert_eq!((shown(&m, l), links(&m)), (vec![r], 1), "undo of the paste");
    let clip = m.clip_copy(&[("mass", r)]).unwrap();
    m.clip_paste(&clip, &PasteOpts { dx: 10.0, dy: 0.0, level: PlaceLevel::Same }).unwrap();
    assert_eq!((shown(&m, l).len(), links(&m)), (2, 1), "paste of the result alone");
    m.undo().unwrap();

    let up = m.add_level("L1", 6.0).unwrap();
    let clip = m.clip_copy(&items).unwrap();
    m.clip_paste_levels(&clip, &[up]).unwrap();
    assert_eq!((m.mass_measures().unwrap().len(), links(&m)), (2, 2), "copy to a storey");
    m.undo().unwrap();

    let (g, _) = m.group_create("Drilled", &items).unwrap();
    m.group_place(g, l, 10.0, 0.0).unwrap();
    assert_eq!((shown(&m, l).len(), links(&m)), (2, 2), "second instance of a group");
    near(total(&m), 90.0, "group");
}

#[test]
fn a_clash_check_meets_the_result_once() {
    let (mut m, l, a, b) = setup();
    let r = join(&mut m, BoolOp::Subtract, a, b);
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "concrete").unwrap();
    m.add_column(&ColumnSpec {
        level: l,
        top_level: None,
        member_type,
        structural: true,
        at: (0.5, 0.5),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    let p = ClashParams { a: ClashSide::cats(&["mass"]), b: ClashSide::cats(&["column"]), ..Default::default() };
    let hits = m.clash_find(&p).unwrap();
    let forms: Vec<i64> = hits.iter().flat_map(|h| [&h.a, &h.b]).filter(|k| k.0 == "mass").map(|k| k.1).collect();
    assert_eq!(forms, [r], "{hits:?}");
}

/// An older project draws and counts right as it opens, and opening writes nothing.
#[test]
fn a_saved_project_opens_right_and_unchanged() {
    let dir = std::env::temp_dir().join(format!("ddc-bool-parts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("m.ddc");
    let path = path.to_str().unwrap();
    let state = |m: &Model| -> (i64, i64) {
        let n = |q: &str| m.sql().query_row(q, [], |r| r.get(0)).unwrap();
        (n("SELECT count(*) FROM op"), n("SELECT count(*) FROM mass"))
    };
    let (l, r, was) = {
        let mut m = Model::open(path).unwrap();
        let l = m.add_level("L0", 0.0).unwrap();
        let a = cube(&mut m, l, (0., 0., 0.), (4., 4., 3.));
        let b = cube(&mut m, l, (1., 1., -1.), (2., 2., 4.));
        let r = join(&mut m, BoolOp::Subtract, a, b);
        (l, r, state(&m))
    };
    let m = Model::open(path).unwrap();
    let wrote = m.sql().total_changes();
    assert_eq!(shown(&m, l), [r]);
    near(total(&m), 45.0, "volume");
    assert_eq!(state(&m), was, "an undo entry or a lost part");
    assert_eq!(m.sql().total_changes(), wrote, "reading writes nothing");
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}
