// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A tag the user put somewhere stays there when the drawing set is built again.
use ddc_model::{TagCat, WallSpec};

use super::dset::{plan_drawing_set, tag_levels, DsetOptions};
use super::dset_fixture::building;
use super::dset_tests::{catalog, ctx_for, schedule};

#[test]
fn a_room_tag_moved_by_hand_stays_through_a_rebuilt_set_and_a_changed_model() {
    let (mut m, made) = building(2).unwrap();
    let levels = tag_levels(&m).unwrap();
    for &l in &levels {
        m.tag_all(l, &[TagCat::Room, TagCat::Door, TagCat::Window], true).unwrap();
    }
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |k: &str| Some(schedule(k, 3));
    let ctx = ctx_for(&text, &sched);
    let opt = DsetOptions::default();
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();

    let l0 = levels[0];
    let rooms: Vec<_> = m.tags(l0).unwrap().into_iter().filter(|t| t.cat == TagCat::Room).collect();
    assert!(!rooms.is_empty(), "the fixture has rooms");
    let (picked, other) = (rooms[0].clone(), rooms.get(1).cloned());
    // out of its room, to a place the set would never choose
    m.drag_tags(&[(picked.id, (picked.spec.offset.0 + 4.0, picked.spec.offset.1 + 3.0))]).unwrap();
    let head = |m: &ddc_model::Model, id: i64| m.tags(l0).unwrap().into_iter().find(|t| t.id == id).unwrap().head;
    let placed = head(&m, picked.id);

    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let after = head(&m, picked.id);
    assert!((after.0 - placed.0).abs() < 1e-9 && (after.1 - placed.1).abs() < 1e-9, "{placed:?} -> {after:?}");
    assert!(m.tags(l0).unwrap().iter().find(|t| t.id == picked.id).unwrap().hand);

    // a changed model: one more wall on the storey, the set is built again
    let lv = made.levels[0];
    m.add_walls(&[WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: made.wall_type,
        offset0: None,
    }])
    .unwrap();
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let again = head(&m, picked.id);
    assert!((again.0 - placed.0).abs() < 1e-9 && (again.1 - placed.1).abs() < 1e-9, "{placed:?} -> {again:?}");

    // reset hands it back to the set: the next build puts it in its room
    assert_eq!(m.reset_tags(&[picked.id]).unwrap(), 1);
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let t = m.tags(l0).unwrap().into_iter().find(|t| t.id == picked.id).unwrap();
    assert!(!t.hand);
    assert!(((t.head.0 - placed.0).abs() + (t.head.1 - placed.1).abs()) > 1.0, "back in its room");
    // the tags nobody touched were never marked
    if let Some(o) = other {
        assert!(!m.tags(l0).unwrap().iter().find(|t| t.id == o.id).unwrap().hand);
    }
}

/// Another tag that stood where the user now put one makes room when the set is built again.
#[test]
fn a_tag_makes_room_for_the_one_put_on_it_by_hand() {
    let (mut m, _) = building(2).unwrap();
    let levels = tag_levels(&m).unwrap();
    for &l in &levels {
        m.tag_all(l, &[TagCat::Room, TagCat::Door, TagCat::Window], true).unwrap();
    }
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |k: &str| Some(schedule(k, 3));
    let ctx = ctx_for(&text, &sched);
    let opt = DsetOptions::default();
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();

    let l0 = levels[0];
    let mut of: Vec<_> = m.tags(l0).unwrap().into_iter().filter(|t| matches!(t.cat, TagCat::Door | TagCat::Window)).collect();
    of.sort_by_key(|t| t.id);
    let (first, last) = (of[0].clone(), of[of.len() - 1].clone());
    assert!(first.id < last.id, "the fixture has openings");
    let to = (first.head.0 - last.anchor.0, first.head.1 - last.anchor.1);
    m.drag_tags(&[(last.id, to)]).unwrap();
    let head = |m: &ddc_model::Model, id: i64| m.tags(l0).unwrap().into_iter().find(|t| t.id == id).unwrap().head;
    let put = head(&m, last.id);
    assert!((put.0 - first.head.0).hypot(put.1 - first.head.1) < 1e-6, "the drag missed");

    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let (a, b) = (head(&m, first.id), head(&m, last.id));
    assert!((b.0 - put.0).hypot(b.1 - put.1) < 1e-9, "the hand placed tag moved: {put:?} -> {b:?}");
    assert!((a.0 - b.0).hypot(a.1 - b.1) > 0.1, "still under it: {a:?}");
}
