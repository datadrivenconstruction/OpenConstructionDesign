// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::tests::room_6x4;
use crate::{Annot, DimGeom, GridSpec};

fn ids(m: &Model, sql: &str) -> Vec<i64> {
    let mut st = m.sql().prepare(sql).unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
}

fn near(a: P, b: P) {
    assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9, "{a:?} != {b:?}");
}

fn door_tag(m: &mut Model, lv: i64) -> (i64, i64) {
    let door = ids(m, "SELECT id FROM opening WHERE kind='door'")[0];
    (door, m.tag_element(lv, TagHost::Opening(door), false).unwrap())
}

fn tag(m: &Model, lv: i64, id: i64) -> Tag {
    m.tags(lv).unwrap().into_iter().find(|x| x.id == id).unwrap()
}

fn linear(lv: i64, a: P, b: P) -> DimSpec {
    DimSpec {
        level: lv,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point(a), DimRef::Point(b)],
        dir: (1.0, 0.0),
        side: -1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    }
}

fn lin(m: &Model, lv: i64, id: i64) -> (Annot, ddc_geom::dim::Linear) {
    let a = m.dims(lv).unwrap().into_iter().find(|d| d.id == id).unwrap();
    let DimGeom::Linear(l) = a.geom else { panic!("not linear") };
    (a, l)
}

#[test]
fn a_dragged_tag_gets_a_leader_and_a_rebuilt_set_keeps_it() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, t) = door_tag(&mut m, lv);
    let auto = tag(&m, lv, t);
    assert!(!auto.hand);
    assert_eq!(m.drag_tags(&[(t, (3.0, -2.0))]).unwrap(), 1);
    let g = tag(&m, lv, t);
    assert!(g.hand && g.spec.leader);
    near(g.head, (g.anchor.0 + 3.0, g.anchor.1 - 2.0));
    // the drawing set settles the tag again where the program would put it: the hand place stays
    let again = TagSpec { level: lv, host: TagHost::Opening(door), offset: auto.spec.offset, leader: auto.spec.leader };
    assert_eq!(m.place_tags(&[again]).unwrap(), 0);
    near(tag(&m, lv, t).head, g.head);
    // the file keeps it
    let m2 = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let r = tag(&m2, lv, t);
    assert!(r.hand);
    near(r.head, g.head);
    // dropped back on its element the leader goes; one undo per drag
    m.drag_tags(&[(t, (0.0, 0.0))]).unwrap();
    assert!(!tag(&m, lv, t).spec.leader);
    m.undo().unwrap();
    near(tag(&m, lv, t).head, g.head);
    m.undo().unwrap();
    let back = tag(&m, lv, t);
    assert!(!back.hand);
    near(back.head, auto.head);
    // an untouched tag is still placed by the set
    let moved = TagSpec { offset: (auto.spec.offset.0 + 0.7, auto.spec.offset.1), ..again };
    assert_eq!(m.place_tags(&[moved]).unwrap(), 1);
}

#[test]
fn the_elbow_of_a_leader_is_kept_and_straightened() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (_, t) = door_tag(&mut m, lv);
    assert_eq!(tag(&m, lv, t).elbow, None);
    m.set_tag_elbow(t, Some((1.0, -1.5))).unwrap();
    let e = tag(&m, lv, t);
    near(e.elbow.unwrap(), (e.anchor.0 + 1.0, e.anchor.1 - 1.5));
    assert!(e.hand && e.spec.leader);
    let m2 = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    near(tag(&m2, lv, t).elbow.unwrap(), e.elbow.unwrap());
    m.set_tag_elbow(t, None).unwrap();
    assert_eq!(tag(&m, lv, t).elbow, None);
    m.undo().unwrap();
    assert!(tag(&m, lv, t).elbow.is_some());
    assert!(m.set_tag_elbow(t, Some((f64::NAN, 0.0))).is_err());
    assert!(m.set_tag_elbow(9999, None).is_err());
}

#[test]
fn reset_puts_tags_back_to_the_automatic_place() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (_, t) = door_tag(&mut m, lv);
    let auto = tag(&m, lv, t);
    m.drag_tags(&[(t, (3.0, -2.0))]).unwrap();
    m.set_tag_elbow(t, Some((1.0, -1.0))).unwrap();
    assert_eq!(m.reset_tags(&[t, t]).unwrap(), 1);
    let r = tag(&m, lv, t);
    assert!(!r.hand);
    assert_eq!(r.elbow, None);
    near(r.head, auto.head);
    assert_eq!(r.spec.leader, auto.spec.leader);
    m.undo().unwrap();
    assert!(tag(&m, lv, t).hand);
    assert_eq!(m.reset_tags(&[12345]).unwrap(), 0);
}

#[test]
fn several_tags_move_in_one_step_and_line_up() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let made = m.tag_all(lv, &[TagCat::Door, TagCat::Window, TagCat::Room], false).unwrap();
    assert!(made.len() >= 2, "{made:?}");
    let (a, b) = (made[0], made[1]);
    let before = (tag(&m, lv, a).head, tag(&m, lv, b).head);
    assert_eq!(m.drag_tags(&[(a, (2.0, -1.0)), (b, (-2.0, 3.0))]).unwrap(), 2);
    m.undo().unwrap();
    near(tag(&m, lv, a).head, before.0);
    near(tag(&m, lv, b).head, before.1);
    m.drag_tags(&[(a, (2.0, -1.0)), (b, (-2.0, 3.0))]).unwrap();
    let edge = |m: &Model, id: i64| {
        let t = tag(m, lv, id);
        (t.head.0 - tag_size(t.cat, &t.text).0 / 2.0, t.head.1)
    };
    let kept_y = (tag(&m, lv, a).head.1, tag(&m, lv, b).head.1);
    assert!(m.align_tags(&[a, b], TagAlign::Left).unwrap() >= 1);
    assert!((edge(&m, a).0 - edge(&m, b).0).abs() < 1e-9);
    // only the aligned coordinate changes
    near((tag(&m, lv, a).head.1, tag(&m, lv, b).head.1), kept_y);
    assert_eq!(m.align_tags(&[a, b], TagAlign::CenterY).unwrap(), 2);
    assert!((tag(&m, lv, a).head.1 - tag(&m, lv, b).head.1).abs() < 1e-9);
    assert_eq!(m.align_tags(&[a], TagAlign::Top).unwrap(), 0);
    m.undo().unwrap();
    m.undo().unwrap();
    near((tag(&m, lv, a).head.1, tag(&m, lv, b).head.1), kept_y);
}

#[test]
fn auto_dimensioning_again_keeps_a_dimension_edited_by_hand() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    m.add_grid(&GridSpec::line("A", (2.0, -3.0), (2.0, 6.0))).unwrap();
    m.auto_dimension(lv).unwrap();
    let all = m.dims(lv).unwrap();
    let n = all.len();
    assert!(n >= 2 && all.iter().all(|d| d.spec.auto && !d.hand));
    let pick = all.iter().find(|d| matches!(d.geom, DimGeom::Linear(_))).unwrap().clone();
    let mut s = pick.spec.clone();
    s.offset += 0.4;
    m.update_dim(pick.id, &s).unwrap();
    assert!(lin(&m, lv, pick.id).0.hand);
    m.auto_dimension(lv).unwrap();
    let after = m.dims(lv).unwrap();
    assert_eq!(after.len(), n, "no duplicate of the edited dimension");
    let kept = after.iter().find(|d| d.id == pick.id).expect("the edited dimension is still there");
    assert!((kept.spec.offset - s.offset).abs() < 1e-12);
    // the others were made again
    assert!(after.iter().filter(|d| d.id != pick.id).all(|d| d.id > all.iter().map(|x| x.id).max().unwrap()));
}

#[test]
fn a_chain_made_for_walls_keeps_a_segment_moved_by_hand() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let south = ids(&m, "SELECT id FROM wall ORDER BY id")[0];
    m.auto_dimension_walls(lv, &[south]).unwrap();
    let all = m.dims(lv).unwrap();
    let pick = all[0].clone();
    let mut s = pick.spec.clone();
    s.offset += 0.3;
    m.update_dim(pick.id, &s).unwrap();
    m.auto_dimension_walls(lv, &[south]).unwrap();
    let after = m.dims(lv).unwrap();
    assert_eq!(after.len(), all.len());
    assert!((after.iter().find(|d| d.id == pick.id).unwrap().spec.offset - s.offset).abs() < 1e-12);
}

#[test]
fn the_value_text_of_a_dimension_moves_off_its_line_and_stays_bound() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = m.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let (a0, l0) = lin(&m, lv, id);
    assert_eq!(l0.text, v2(0.0, 0.0));
    m.set_dim_text(id, Some((1.5, -0.4))).unwrap();
    let (a1, l1) = lin(&m, lv, id);
    assert!(a1.hand);
    near((l1.text.x, l1.text.y), (1.5, -0.4));
    assert!((l1.value() - l0.value()).abs() < 1e-12 && a1.geom.value() == 6.0);
    // the line moves, the text shift stays; the value follows the geometry
    let mut s = a0.spec.clone();
    s.refs[1] = DimRef::Point((7.0, 0.0));
    m.update_dim(id, &s).unwrap();
    let (a2, l2) = lin(&m, lv, id);
    assert!((a2.geom.value() - 7.0).abs() < 1e-12);
    near((l2.text.x, l2.text.y), (1.5, 0.0 - 0.4));
    let m2 = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    near((lin(&m2, lv, id).1.text.x, lin(&m2, lv, id).1.text.y), (1.5, -0.4));
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(lin(&m, lv, id).1.text, v2(0.0, 0.0));
    m.set_dim_text(id, Some((1.5, -0.4))).unwrap();
    m.set_dim_text(id, None).unwrap();
    assert_eq!(lin(&m, lv, id).1.text, v2(0.0, 0.0));
    assert!(m.set_dim_text(id, Some((f64::INFINITY, 0.0))).is_err());
    assert!(m.set_dim_text(777, None).is_err());
}

#[test]
fn a_witness_point_is_added_and_removed_and_the_line_stays() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = m.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let (_, l0) = lin(&m, lv, id);
    let second = m.split_dim(id, DimRef::Point((2.0, 0.0))).unwrap();
    let (a, la) = lin(&m, lv, id);
    let (b, lb) = lin(&m, lv, second);
    assert!(a.hand && b.hand);
    assert!((a.geom.value() - 2.0).abs() < 1e-12 && (b.geom.value() - 4.0).abs() < 1e-12);
    near((la.base.x, la.base.y), (l0.base.x, l0.base.y));
    near((lb.base.x, lb.base.y), (l0.base.x, l0.base.y));
    assert!(m.split_dim(id, DimRef::Point((5.0, 0.0))).is_err(), "outside the piece");
    assert!(m.split_dim(id, DimRef::Point((0.0, 0.0))).is_err(), "at its end");
    m.merge_dims(id, second).unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 1);
    let (back, lm) = lin(&m, lv, id);
    assert!((back.geom.value() - 6.0).abs() < 1e-12);
    near((lm.base.x, lm.base.y), (l0.base.x, l0.base.y));
    m.undo().unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 2);
    m.undo().unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 1);
    assert!((lin(&m, lv, id).0.geom.value() - 6.0).abs() < 1e-12);
}

#[test]
fn dimensions_that_do_not_share_a_line_do_not_merge() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let a = m.add_dim(&linear(lv, (0.0, 0.0), (2.0, 0.0))).unwrap();
    let b = m.add_dim(&linear(lv, (3.0, 0.0), (6.0, 0.0))).unwrap();
    assert!(m.merge_dims(a, b).is_err(), "no shared point");
    let mut far = linear(lv, (2.0, 0.0), (6.0, 0.0));
    far.offset = 1.5;
    let c = m.add_dim(&far).unwrap();
    assert!(m.merge_dims(a, c).is_err(), "another line");
    assert!(m.merge_dims(a, a).is_err());
    assert_eq!(m.dims(lv).unwrap().len(), 3);
}

#[test]
fn flipping_a_dimension_puts_its_line_on_the_other_side() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = m.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let (_, l0) = lin(&m, lv, id);
    m.flip_dim(id).unwrap();
    let (a, l1) = lin(&m, lv, id);
    assert!(a.hand);
    assert!((l0.base.y + l1.base.y).abs() < 1e-9 && l0.base.y != 0.0, "{:?} {:?}", l0.base, l1.base);
    assert!((a.geom.value() - 6.0).abs() < 1e-12);
    m.undo().unwrap();
    near((lin(&m, lv, id).1.base.x, lin(&m, lv, id).1.base.y), (l0.base.x, l0.base.y));
}

#[test]
fn an_old_file_gets_the_columns_and_opens_unchanged() {
    let (m, lv) = room_6x4(&[("Brick", 0.2)]);
    // an older file has neither the columns nor the triggers that read them
    m.sql().execute_batch("DROP TRIGGER dim_hand_new; DROP TRIGGER dim_hand_set; ALTER TABLE dim DROP COLUMN annot_hand; ALTER TABLE dim DROP COLUMN annot_ex; ALTER TABLE dim DROP COLUMN annot_ey; ALTER TABLE dim DROP COLUMN annot_rot; ALTER TABLE dim DROP COLUMN annot_src;").unwrap();
    let mut m2 = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let id = m2.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    assert!(!lin(&m2, lv, id).0.hand);
    m2.set_dim_text(id, Some((0.5, 0.5))).unwrap();
    assert!(lin(&m2, lv, id).0.hand);
    assert_eq!(min_reader(&m2), crate::schema::HAND_READER, "the migration puts the claim back");
}

fn min_reader(m: &Model) -> i64 {
    ids(m, "SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'")[0]
}

/// The claim outlives an undo; after a reopen the hand edit can be made again. (Redo itself is
/// the editor's in-memory stack and replays the same call.)
#[test]
fn a_hand_edit_undone_keeps_its_claim_and_is_made_again_after_reopen() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = m.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    m.set_dim_text(id, Some((0.5, 0.5))).unwrap();
    m.undo().unwrap();
    assert!(!lin(&m, lv, id).0.hand);
    assert_eq!(min_reader(&m), crate::schema::HAND_READER);
    let mut back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    back.set_dim_text(id, Some((0.5, 0.5))).unwrap();
    assert!(lin(&back, lv, id).0.hand);
    assert_eq!(min_reader(&back), crate::schema::HAND_READER);
}

/// Setting what is already there writes no journal record, so an undo never does nothing.
#[test]
fn an_annotation_edit_without_a_change_writes_no_step() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (_, t) = door_tag(&mut m, lv);
    let d = m.add_dim(&linear(lv, (0.0, 0.0), (6.0, 0.0))).unwrap();
    m.set_tag_orient(&[t], TagOrient::Vertical).unwrap();
    m.set_tag_elbow(t, Some((1.0, -1.5))).unwrap();
    m.set_dim_text(d, Some((1.5, -0.4))).unwrap();
    let steps = |m: &Model| ids(m, "SELECT count(*) FROM op")[0];
    let n = steps(&m);
    assert_eq!(m.set_tag_orient(&[t], TagOrient::Vertical).unwrap(), 0);
    m.set_tag_elbow(t, Some((1.0, -1.5))).unwrap();
    m.set_dim_text(d, Some((1.5, -0.4))).unwrap();
    let off = tag(&m, lv, t).spec.offset;
    m.drag_tags(&[(t, off)]).unwrap();
    m.reset_tags(&[t]).unwrap();
    let after_reset = steps(&m);
    assert_eq!(m.reset_tags(&[t]).unwrap(), 0);
    assert_eq!(steps(&m), after_reset);
    assert!(after_reset <= n + 2, "{n} -> {after_reset}");
}

fn first_linear(m: &Model, lv: i64) -> Annot {
    m.dims(lv).unwrap().into_iter().find(|d| matches!(d.geom, DimGeom::Linear(_))).unwrap()
}

fn points_of(m: &Model, d: &Annot) -> Vec<DimRef> {
    d.spec.refs.iter().take(2).map(|r| DimRef::Point(m.dim_ref_point(r).unwrap().unwrap())).collect()
}

fn made_from(m: &Model, lv: i64, refs: &[DimRef]) -> usize {
    m.dims(lv).unwrap().iter().filter(|d| d.spec.refs == refs).count()
}

#[test]
fn a_dimension_whose_references_changed_is_never_made_again_beside_itself() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    m.add_grid(&GridSpec::line("A", (2.0, -3.0), (2.0, 6.0))).unwrap();
    m.auto_dimension(lv).unwrap();
    let n = m.dims(lv).unwrap().len();
    let pick = first_linear(&m, lv);
    let mut s = pick.spec.clone();
    s.refs = points_of(&m, &pick);
    m.update_dim(pick.id, &s).unwrap();
    for _ in 0..3 {
        m.auto_dimension(lv).unwrap();
        assert_eq!(m.dims(lv).unwrap().len(), n, "no second chain beside the edited one");
        assert_eq!(made_from(&m, lv, &pick.spec.refs), 0, "the old references are not made again");
    }
    assert!(m.dims(lv).unwrap().iter().any(|d| d.id == pick.id && d.hand));
}

#[test]
fn a_wall_chain_with_a_moved_witness_is_not_doubled_by_the_next_run() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let south = ids(&m, "SELECT id FROM wall ORDER BY id")[0];
    m.auto_dimension_walls(lv, &[south]).unwrap();
    let all = m.dims(lv).unwrap();
    let pick = all[0].clone();
    let mut s = pick.spec.clone();
    s.refs = points_of(&m, &pick);
    m.update_dim(pick.id, &s).unwrap();
    m.auto_dimension_walls(lv, &[south]).unwrap();
    m.auto_dimension_walls(lv, &[south]).unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), all.len());
    assert_eq!(made_from(&m, lv, &pick.spec.refs), 0);
}

#[test]
fn a_dimension_split_and_merged_again_is_one_edited_dimension() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let id = m.add_dim(&DimSpec { auto: true, ..linear(lv, (0.0, 0.0), (6.0, 0.0)) }).unwrap();
    let orig = m.dims(lv).unwrap()[0].spec.refs.clone();
    let part = m.split_dim(id, DimRef::Point((2.0, 0.0))).unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 2);
    // neither piece is the chain the program would make, and the chain is not made beside them
    assert_eq!(made_from(&m, lv, &orig), 0);
    m.merge_dims(id, part).unwrap();
    let merged = m.dims(lv).unwrap();
    assert_eq!(merged.len(), 1);
    assert!(merged[0].hand);
}

#[test]
fn the_orientation_of_a_tag_follows_its_element_and_survives_rebuilds_undo_and_reopen() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (_, t) = door_tag(&mut m, lv);
    assert_eq!(tag(&m, lv, t).orient, TagOrient::Horizontal);
    assert_eq!(tag(&m, lv, t).angle, 0.0);
    assert_eq!(m.set_tag_orient(&[t], TagOrient::Vertical).unwrap(), 1);
    assert!((tag(&m, lv, t).angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    // the same again is no edit
    assert_eq!(m.set_tag_orient(&[t], TagOrient::Vertical).unwrap(), 0);
    assert_eq!(m.set_tag_orient(&[t], TagOrient::Along).unwrap(), 1);
    let a = tag(&m, lv, t).angle;
    assert!(a.abs() <= std::f64::consts::FRAC_PI_2 + 1e-9, "the text stays readable: {a}");
    // a rebuilt set of tags and a reopened file keep it
    let mut spec = tag(&m, lv, t).spec;
    let placed = spec.offset;
    spec.offset = (spec.offset.0 + 0.5, spec.offset.1);
    m.place_tags(&[spec]).unwrap();
    assert_eq!(tag(&m, lv, t).orient, TagOrient::Along);
    let back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(tag(&back, lv, t).orient, TagOrient::Along);
    // the rebuild moved the tag: that was a step of its own, then the turn is one step
    m.undo().unwrap();
    assert_eq!(tag(&m, lv, t).spec.offset, placed, "the first step undone is the move");
    assert_eq!(tag(&m, lv, t).orient, TagOrient::Along);
    m.undo().unwrap();
    assert_eq!(tag(&m, lv, t).orient, TagOrient::Vertical);
}

#[test]
fn a_readable_angle_along_an_element_never_turns_the_text_upside_down() {
    for deg in [0.0f64, 30.0, 89.0, 90.0, 91.0, 135.0, 180.0, 225.0, 270.0, 315.0] {
        let a = TagOrient::Along.angle(ddc_geom::v2(deg.to_radians().cos(), deg.to_radians().sin()));
        assert!(a > -std::f64::consts::FRAC_PI_2 - 1e-9 && a <= std::f64::consts::FRAC_PI_2 + 1e-9, "{deg}: {a}");
    }
}

/// The points of a drawn chain lie at different depths: its pieces are one line all the same.
#[test]
fn pieces_of_one_line_with_points_at_different_depths_merge_and_keep_the_line() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let mut left = linear(lv, (0.0, -0.3), (2.0, 0.0));
    left.offset = 0.7;
    let mut right = linear(lv, (2.0, 0.0), (6.0, 0.4));
    right.offset = 1.0;
    let ids = m.add_dims(&[left, right]).unwrap();
    let (a, la) = lin(&m, lv, ids[0]);
    assert!(a.on_line_of(&lin(&m, lv, ids[1]).0));
    m.merge_dims(ids[1], ids[0]).unwrap();
    let (whole, l) = lin(&m, lv, ids[1]);
    assert!((whole.geom.value() - 6.0).abs() < 1e-12);
    assert!((l.base - la.base).dot(l.n).abs() < 1e-9, "the line stays: {:?} {:?}", l.base, la.base);
}

#[test]
fn several_dimensions_change_in_one_step() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (a, b) = (linear(lv, (0.0, 0.0), (2.0, 0.0)), linear(lv, (2.0, 0.0), (6.0, 0.0)));
    let ids = m.add_dims(&[a.clone(), b.clone()]).unwrap();
    let to = |s: DimSpec| DimSpec { offset: 1.5, ..s };
    m.update_dims(&[(ids[0], to(a)), (ids[1], to(b))]).unwrap();
    assert!(m.dims(lv).unwrap().iter().all(|d| d.spec.offset == 1.5 && d.hand));
    m.undo().unwrap();
    assert!(m.dims(lv).unwrap().iter().all(|d| d.spec.offset == 0.5));
}
