// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::modify_tools::dims::{label_of, prims, shown, DimSel, Prim};
use crate::modify_tools::tests::walls;
use ddc_model::{DimGeom, DimKind, DimRef, DimSpec, OpeningSpec, TagHost};

fn room(ed: &mut Editor) -> (i64, i64) {
    walls(
        ed,
        &[
            ((0.0, 0.0), (6.0, 0.0)),
            ((6.0, 0.0), (6.0, 4.0)),
            ((6.0, 4.0), (0.0, 4.0)),
            ((0.0, 4.0), (0.0, 0.0)),
        ],
    );
    let s = ed.walls[0].id;
    let door = |ed: &mut Editor, along: f64| {
        ed.model
            .add_opening(s, &OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })
            .unwrap()
    };
    let (a, b) = (door(ed, 1.0), door(ed, 4.0));
    ed.reload().unwrap();
    (a, b)
}

fn tag(ed: &mut Editor, door: i64) -> i64 {
    let lv = ed.level;
    ed.run_op(OpFn(Arc::new(move |m| m.tag_element(lv, TagHost::Opening(door), false).map(|_| ())))).unwrap();
    ed.reload().unwrap();
    ed.model.tags(lv).unwrap().into_iter().find(|t| t.spec.host == TagHost::Opening(door)).unwrap().id
}

fn now(ed: &Editor, id: i64) -> Tag {
    ed.model.tags(ed.level).unwrap().into_iter().find(|t| t.id == id).unwrap()
}

fn at(t: &Tag) -> V2 {
    v2(t.head.0, t.head.1)
}

#[test]
fn a_press_on_a_tag_in_select_mode_drags_its_head_with_a_leader_in_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (d, _) = room(&mut ed);
    let t = tag(&mut ed, d);
    let (r, steps) = (0.1, ed.undo_len());
    let auto = now(&ed, t);
    let mut sel = TagSel::default();
    assert!(!sel.press(&mut ed, at(&auto) + v2(5.0, 5.0), r, false), "empty ground is not a tag");
    assert!(sel.drag.is_none());
    // a press and release on the spot is no edit
    assert!(sel.press(&mut ed, at(&auto), r, false));
    assert_eq!(sel.ids, vec![t]);
    assert_eq!(sel.release(&mut ed), Ok(false));
    assert_eq!(ed.undo_len(), steps);
    // Esc takes the drag back
    assert!(sel.press(&mut ed, at(&auto), r, false));
    sel.moved(at(&auto) + v2(2.0, 2.0));
    assert!(sel.escape());
    assert_eq!(sel.release(&mut ed), Ok(false));
    assert_eq!(ed.undo_len(), steps);
    // the drag: a leader appears, the file knows it was placed by hand
    sel = TagSel::default();
    assert!(sel.press(&mut ed, at(&auto), r, false));
    sel.moved(at(&auto) + v2(1.0, -1.5));
    sel.moved(at(&auto) + v2(3.0, -3.0));
    assert_eq!(sel.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    let g = now(&ed, t);
    assert!(g.hand && g.spec.leader);
    assert!((at(&g) - (at(&auto) + v2(3.0, -3.0))).len() < 1e-9);
    ed.undo();
    ed.reload().unwrap();
    let back = now(&ed, t);
    assert!(!back.hand);
    assert!((at(&back) - at(&auto)).len() < 1e-9);
}

#[test]
fn the_selected_tags_move_together_line_up_and_go_in_one_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (d1, d2) = room(&mut ed);
    let (a, b) = (tag(&mut ed, d1), tag(&mut ed, d2));
    let (r, steps) = (0.1, ed.undo_len());
    let (ta, tb) = (now(&ed, a), now(&ed, b));
    let mut sel = TagSel::default();
    assert!(sel.click(&mut ed, at(&ta), r, false));
    assert!(sel.click(&mut ed, at(&tb), r, true), "Shift adds");
    assert_eq!(sel.ids, vec![a, b]);
    assert!(sel.press(&mut ed, at(&ta), r, false));
    assert_eq!(sel.ids, vec![a, b], "a press on a selected tag keeps the selection");
    sel.moved(at(&ta) + v2(0.0, -2.0));
    assert_eq!(sel.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    for (id, t0) in [(a, &ta), (b, &tb)] {
        assert!((at(&now(&ed, id)) - (at(t0) + v2(0.0, -2.0))).len() < 1e-9);
    }
    // line them up on one horizontal line, then take everything back
    ed.run_op(OpFn(Arc::new(move |m| m.drag_tags(&[(a, (0.0, -3.5))]).map(|_| ())))).unwrap();
    assert_eq!(sel.align(&mut ed, TagAlign::CenterY), Ok(true));
    assert!((now(&ed, a).head.1 - now(&ed, b).head.1).abs() < 1e-9);
    assert_eq!(sel.reset(&mut ed), Ok(true));
    assert!(!now(&ed, a).hand && !now(&ed, b).hand);
}

#[test]
fn the_elbow_grip_bends_the_leader_and_unbend_straightens_it() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (d, _) = room(&mut ed);
    let t = tag(&mut ed, d);
    let r = 0.1;
    let auto = now(&ed, t);
    assert!(elbow_grip(&auto).is_none(), "a tag on its host has no leader to bend");
    let mut sel = TagSel::default();
    assert!(sel.press(&mut ed, at(&auto), r, false));
    sel.moved(at(&auto) + v2(2.0, -2.5));
    assert_eq!(sel.release(&mut ed), Ok(true));
    let far = now(&ed, t);
    let grip = elbow_grip(&far).expect("the leader has a grip");
    assert!((grip - (v2(far.anchor.0, far.anchor.1) + at(&far)) * 0.5).len() < 1e-9, "before it is bent: the middle");
    let steps = ed.undo_len();
    assert!(sel.press(&mut ed, grip, r, false));
    assert!(matches!(sel.drag, Some(TagDrag::Elbow(..))), "the grip wins over the tag");
    sel.moved(grip + v2(0.6, 0.9));
    assert_eq!(sel.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    let bent = now(&ed, t);
    let e = bent.elbow.expect("bent");
    assert!((v2(e.0, e.1) - (grip + v2(0.6, 0.9))).len() < 1e-9);
    assert!((at(&bent) - at(&far)).len() < 1e-9, "the head stays");
    assert_eq!(sel.unbend(&mut ed), Ok(true));
    assert!(now(&ed, t).elbow.is_none());
    assert_eq!(sel.unbend(&mut ed), Ok(false));
}

#[test]
fn delete_takes_the_selected_tags_in_one_step_and_a_missing_tag_is_no_edit() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (d1, d2) = room(&mut ed);
    let (a, b) = (tag(&mut ed, d1), tag(&mut ed, d2));
    let steps = ed.undo_len();
    let mut sel = TagSel { ids: vec![a, b], ..Default::default() };
    assert_eq!(sel.delete(&mut ed), Ok(true));
    assert!(ed.model.tags(ed.level).unwrap().is_empty());
    assert_eq!(ed.undo_len(), steps + 1);
    ed.undo();
    ed.reload().unwrap();
    assert_eq!(ed.model.tags(ed.level).unwrap().len(), 2);
    assert_eq!(TagSel::default().delete(&mut ed), Ok(false));
}

fn linear(ed: &mut Editor) -> i64 {
    let s = DimSpec {
        level: ed.level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, 0.0)), DimRef::Point((6.0, 0.0))],
        dir: (1.0, 0.0),
        side: -1.0,
        offset: 0.8,
        tier: -1,
        auto: false,
    };
    ed.run_op(OpFn(Arc::new(move |m| m.add_dim(&s).map(|_| ())))).unwrap();
    ed.model.dims(ed.level).unwrap()[0].id
}

fn label(ed: &Editor, id: i64) -> V2 {
    let a = ed.model.dims(ed.level).unwrap().into_iter().find(|d| d.id == id).unwrap();
    prims(&a.geom, &|v| format!("{v:.3}"))
        .into_iter()
        .find_map(|p| if let Prim::Label(c, _) = p { Some(c) } else { None })
        .unwrap()
}

#[test]
fn the_value_text_of_a_dimension_drags_along_and_off_its_line() {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = linear(&mut ed);
    let (r, steps) = (0.1, ed.undo_len());
    let c0 = label(&ed, id);
    let mut s = DimSel::default();
    assert!(s.press(&mut ed, c0, r, false));
    assert!(s.text, "a press on the value moves the text, not the line");
    s.moved(c0 + v2(1.2, -0.7));
    assert_eq!(s.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    let a = ed.model.dims(ed.level).unwrap().remove(0);
    let DimGeom::Linear(l) = a.geom else { panic!() };
    // along the line 1.2 m; across it (the line side is -y) 0.7 m
    assert!((l.text.x - 1.2).abs() < 1e-9 && (l.text.y - 0.7).abs() < 1e-9, "{:?}", l.text);
    assert!((a.spec.offset - 0.8).abs() < 1e-12, "the line stays");
    assert!((a.geom.value() - 6.0).abs() < 1e-9, "the value stays bound to the points");
    // the label is where the drag left it; grabbing it again moves it from there
    assert!((label(&ed, id) - (c0 + v2(1.2, -0.7))).len() < 1e-9);
    let at = label(&ed, id);
    assert!(s.press(&mut ed, at, r, false));
    s.moved(c0);
    assert_eq!(s.release(&mut ed), Ok(true));
    let DimGeom::Linear(l) = ed.model.dims(ed.level).unwrap().remove(0).geom else { panic!() };
    assert!(l.text.len() < 1e-9);
    assert_eq!(s.reset_text(&mut ed), Ok(false), "already on the line");
    // a press on the line still moves the line
    let on = v2(3.0, -0.8);
    assert!(s.press(&mut ed, on, r, false));
    assert!(!s.text);
}

#[test]
fn a_witness_point_is_added_where_clicked_and_removed_again() {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = linear(&mut ed);
    let mut s = DimSel { id: Some(id), ..Default::default() };
    let steps = ed.undo_len();
    assert_eq!(s.add_point(&mut ed, v2(2.0, -0.8), 0.1), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    let all = ed.model.dims(ed.level).unwrap();
    let mut v: Vec<f64> = all.iter().map(|d| (d.geom.value() * 1e6).round() / 1e6).collect();
    v.sort_by(f64::total_cmp);
    assert_eq!(v, vec![2.0, 4.0]);
    assert_ne!(s.id, Some(id), "the new piece is the selected one");
    assert_eq!(s.remove_point(&mut ed, v2(2.0, 0.0)), Ok(true));
    assert_eq!(ed.model.dims(ed.level).unwrap().len(), 1);
    assert!((ed.model.dims(ed.level).unwrap()[0].geom.value() - 6.0).abs() < 1e-9);
    // the end of a lone dimension has no neighbour
    assert!(s.remove_point(&mut ed, v2(0.0, 0.0)).is_err());
    assert_eq!(s.flip(&mut ed), Ok(true));
    let DimGeom::Linear(l) = ed.model.dims(ed.level).unwrap().remove(0).geom else { panic!() };
    assert!(l.base.y > 0.0, "the line went to the other side: {:?}", l.base);
    ed.undo();
    ed.reload().unwrap();
    let DimGeom::Linear(l) = ed.model.dims(ed.level).unwrap().remove(0).geom else { panic!() };
    assert!(l.base.y < 0.0);
}

/// Two chains share a witness point; the other chain has the lower id. The point joins the piece
/// of its own line and the other chain stays whole.
#[test]
fn a_witness_point_leaves_its_own_line_and_not_another_chain_with_the_same_point() {
    let mut ed = Editor::new_in_memory().unwrap();
    let add = |ed: &mut Editor, x0: f64, x1: f64, offset: f64| {
        let s = DimSpec {
            level: ed.level,
            kind: DimKind::Linear,
            refs: vec![DimRef::Point((x0, 0.0)), DimRef::Point((x1, 0.0))],
            dir: (1.0, 0.0),
            side: -1.0,
            offset,
            tier: -1,
            auto: false,
        };
        ed.run_op(OpFn(Arc::new(move |m| m.add_dim(&s).map(|_| ())))).unwrap();
        ed.model.dims(ed.level).unwrap().iter().map(|d| d.id).max().unwrap()
    };
    let far = add(&mut ed, 2.0, 9.0, 2.0);
    let left = add(&mut ed, 0.0, 2.0, 0.8);
    let right = add(&mut ed, 2.0, 6.0, 0.8);
    assert!(far < left && left < right);
    let mut s = DimSel { id: Some(right), ..Default::default() };
    assert_eq!(s.remove_point(&mut ed, v2(2.0, 0.0)), Ok(true));
    let all = ed.model.dims(ed.level).unwrap();
    let value = |id: i64| all.iter().find(|d| d.id == id).map(|d| d.geom.value());
    assert!((value(right).unwrap() - 6.0).abs() < 1e-9);
    assert!((value(far).unwrap() - 7.0).abs() < 1e-9, "the other chain is untouched");
    assert_eq!(value(left), None);
}

/// A drag of the value text leaves the line in the picture where it is, a drag of a measured
/// point too; only a drag of the line moves the line.
#[test]
fn the_picture_of_a_text_drag_keeps_the_dimension_line() {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = linear(&mut ed);
    let mut s = DimSel::default();
    let c0 = label(&ed, id);
    assert!(s.press(&mut ed, c0, 0.1, false));
    let by = v2(1.2, -0.7);
    s.moved(c0 + by);
    let a = s.current(&ed).unwrap();
    let line = |g: &DimGeom| match g {
        DimGeom::Linear(l) => l.line(0.0),
        _ => panic!(),
    };
    let g = shown(&a, &s);
    assert_eq!(line(&g), line(&a.geom));
    assert!((label_of(&g).unwrap() - (c0 + by)).len() < 1e-9, "the text is under the pointer");
    assert!(s.escape());
    // the line itself
    assert!(s.press(&mut ed, v2(1.0, -0.8), 0.1, false));
    assert!(!s.text);
    s.moved(v2(1.0, -1.3));
    let (p, q) = (line(&shown(&a, &s)).0, line(&a.geom).0);
    assert!((p - (q + v2(0.0, -0.5))).len() < 1e-9, "{p:?} from {q:?}");
}

/// The annotations of a level are read from the file once per change, not in every frame for
/// every selected tag.
#[test]
fn selected_annotations_of_another_level_are_read_once_per_change() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (d1, d2) = room(&mut ed);
    let (a, b) = (tag(&mut ed, d1), tag(&mut ed, d2));
    let id = linear(&mut ed);
    let lv = ed.level;
    ed.run_op(OpFn(Arc::new(|m| m.add_level("Upper", 3.0).map(|_| ())))).unwrap();
    let up = ed.levels().into_iter().find(|l| l.0 != lv).unwrap().0;
    ed.set_level(up);
    assert_ne!(ed.level, lv);
    ed.selection.clear();
    let mut s = TagSel { ids: vec![a, b], level: Some(lv), ..Default::default() };
    let d = DimSel { id: Some(id), level: Some(lv), ..Default::default() };
    let reads = |ed: &Editor| ed.ann_memo.lock().unwrap().reads;
    let before = reads(&ed);
    for _ in 0..5 {
        s.sync(&ed);
        assert!(s.tag(&ed, a).is_some() && s.tag(&ed, b).is_some() && d.current(&ed).is_some());
        assert!(s.hit(&ed, v2(-50.0, -50.0), 0.1).is_none());
    }
    assert_eq!(s.ids, vec![a, b], "tags of the level of the view stay selected");
    assert_eq!(reads(&ed) - before, 2, "the tags once, the dimensions once");
    // a change is seen at once
    let mut gone = TagSel { ids: vec![b], ..s.clone() };
    assert_eq!(gone.delete(&mut ed), Ok(true));
    assert!(s.tag(&ed, b).is_none());
    s.sync(&ed);
    assert_eq!(s.ids, vec![a]);
}

#[test]
fn a_dragged_room_label_lands_where_its_frame_was_and_stays_in_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    room(&mut ed);
    // placed by a click near a corner; the label is drawn at the middle of the room
    let spec = ddc_model::RoomSpec { level: ed.level, name: "Hall".into(), number: "1".into(), point: (0.5, 0.5), height: 2.7 };
    let id = ed.model.add_room(&spec).unwrap();
    ed.reload().unwrap();
    let (centre, d, steps) = (v2(3.0, 2.0), v2(1.0, 0.0), ed.undo_len());
    let tags = |ed: &Editor| ed.model.tags(ed.level).unwrap();
    let mut s = TagSel { drag: Some(TagDrag::Label(id, v2(2.8, 2.1), v2(2.8, 2.1), centre)), ..Default::default() };
    s.moved(v2(2.8, 2.1) + d);
    assert_eq!(s.release(&mut ed), Ok(true));
    let t = tags(&ed).remove(0);
    assert!((at(&t) - (centre + d)).len() < 1e-9, "{:?}", t.head);
    assert!(t.hand, "a rebuilt drawing set must not move it");
    assert_eq!(ed.undo_len(), steps + 1);
    ed.undo();
    assert!(tags(&ed).is_empty(), "one undo gives the automatic label back");
    ed.redo();
    let t = tags(&ed).remove(0);
    assert!((at(&t) - (centre + d)).len() < 1e-9, "{:?}", t.head);
    // the second drag of the same label moves the tag from where it is
    let from = at(&t);
    assert!(s.press(&mut ed, from, 0.1, false));
    s.moved(from + v2(-0.5, 0.75));
    assert_eq!(s.release(&mut ed), Ok(true));
    assert!((at(&tags(&ed)[0]) - (from + v2(-0.5, 0.75))).len() < 1e-9);
}

/// A chain over points at different depths: 0 to 2, 2 to 5 and 5 to 9, its line at y = -2.
fn drawn_chain(ed: &mut Editor) -> Vec<i64> {
    let pts = [(0.0, 0.0), (2.0, -0.4), (5.0, 0.3), (9.0, 0.0)];
    let specs: Vec<DimSpec> = pts
        .windows(2)
        .map(|w| DimSpec {
            level: ed.level,
            kind: DimKind::Linear,
            refs: w.iter().map(|p| DimRef::Point(*p)).collect(),
            dir: (1.0, 0.0),
            side: -1.0,
            offset: 2.0 + w[0].1.min(w[1].1),
            tier: -1,
            auto: false,
        })
        .collect();
    ed.run_op(OpFn(Arc::new(move |m| m.add_dims(&specs).map(|_| ())))).unwrap();
    ed.model.dims(ed.level).unwrap().iter().map(|d| d.id).collect()
}

/// (id, height of the line, value) of every dimension.
fn lines(ed: &Editor) -> Vec<(i64, f64, f64)> {
    let of = |d: ddc_model::Annot| match d.geom {
        DimGeom::Linear(l) => (d.id, (l.line(0.0).0.y * 1e6).round() / 1e6, (l.value() * 1e6).round() / 1e6),
        _ => panic!(),
    };
    ed.model.dims(ed.level).unwrap().into_iter().map(of).collect()
}

#[test]
fn a_drag_of_the_line_moves_the_whole_chain_in_one_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = drawn_chain(&mut ed);
    assert!(lines(&ed).iter().all(|x| x.1 == -2.0), "{:?}", lines(&ed));
    let steps = ed.undo_len();
    let mut s = DimSel::default();
    assert!(s.press(&mut ed, v2(2.4, -2.0), 0.05, false));
    s.moved(v2(2.4, -3.0));
    let a = s.current(&ed).unwrap();
    assert_eq!(s.dragged_along(&ed, &a).len(), 2, "the picture moves the others too");
    assert_eq!(s.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    assert_eq!(lines(&ed), vec![(ids[0], -3.0, 2.0), (ids[1], -3.0, 3.0), (ids[2], -3.0, 4.0)]);
    ed.undo();
    assert!(lines(&ed).iter().all(|x| x.1 == -2.0));
    assert_eq!(s.flip(&mut ed), Ok(true));
    let up = lines(&ed);
    assert!(up.iter().all(|x| x.1 == up[0].1 && x.1 > 0.3), "one line past the farthest point: {up:?}");
}

#[test]
fn a_measured_point_moves_for_both_pieces_that_share_it() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = drawn_chain(&mut ed);
    let steps = ed.undo_len();
    let mut s = DimSel { id: Some(ids[1]), ..Default::default() };
    assert!(s.press(&mut ed, v2(2.0, -0.4), 0.05, false));
    assert_eq!(s.end, Some(0));
    s.moved(v2(3.0, 0.8));
    assert_eq!(s.release(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    assert_eq!(lines(&ed), vec![(ids[0], -2.0, 3.0), (ids[1], -2.0, 2.0), (ids[2], -2.0, 4.0)]);
}

#[test]
fn a_point_leaves_a_drawn_chain_in_its_middle_and_at_its_end() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = drawn_chain(&mut ed);
    let mut s = DimSel { id: Some(ids[1]), ..Default::default() };
    assert_eq!(s.remove_point(&mut ed, v2(2.0, -2.0)), Ok(true));
    assert_eq!(lines(&ed), vec![(ids[1], -2.0, 5.0), (ids[2], -2.0, 4.0)]);
    s.pick(ids[2]);
    assert_eq!(s.remove_point(&mut ed, v2(8.9, -2.0)), Ok(true), "the last piece goes with its end");
    assert_eq!(lines(&ed), vec![(ids[1], -2.0, 5.0)]);
    assert_eq!(s.id, Some(ids[1]));
}

#[test]
fn a_point_added_on_the_line_takes_the_edge_across_and_follows_it() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (door, _) = room(&mut ed);
    let id = linear(&mut ed);
    let mut s = DimSel { id: Some(id), ..Default::default() };
    // the door runs from 1.0 to 1.9; the line lies 0.8 off the wall
    assert_eq!(s.add_point(&mut ed, v2(1.03, -0.8), 0.1), Ok(true));
    assert_eq!(lines(&ed), vec![(id, -0.8, 1.0), (s.id.unwrap(), -0.8, 5.0)]);
    ed.run_op(OpFn(Arc::new(move |m| {
        m.update_opening(door, &OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })
    })))
    .unwrap();
    ed.reload().unwrap();
    assert_eq!(lines(&ed), vec![(id, -0.8, 2.0), (s.id.unwrap(), -0.8, 4.0)]);
}

#[test]
fn a_chain_switches_equal_steps_of_its_walls_on_and_off() {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (0.0, 4.0)), ((2.0, 0.0), (2.0, 4.0)), ((6.0, 0.0), (6.0, 4.0))]);
    let w: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    let level = ed.level;
    let piece = move |a, b| DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::AxisEnd { wall: a, end: 0 }, DimRef::AxisEnd { wall: b, end: 0 }],
        dir: (1.0, 0.0),
        side: -1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    };
    let specs = [piece(w[0], w[1]), piece(w[1], w[2])];
    ed.run_op(OpFn(Arc::new(move |m| m.add_dims(&specs).map(|_| ())))).unwrap();
    let ids: Vec<i64> = ed.model.dims(level).unwrap().iter().map(|d| d.id).collect();
    let mut s = DimSel { id: Some(ids[0]), ..Default::default() };
    assert_eq!(s.stepped_walls(&ed), Some(w.clone()));
    let steps = ed.undo_len();
    assert_eq!(s.equal_steps(&mut ed), Ok(true));
    assert_eq!(ed.undo_len(), steps + 1);
    assert_eq!(lines(&ed), vec![(ids[0], -1.0, 3.0), (ids[1], -1.0, 3.0)]);
    assert!(DimSel::steps_rule(&ed, &w).is_some());
    assert_eq!(s.equal_steps(&mut ed), Ok(true));
    assert_eq!(DimSel::steps_rule(&ed, &w), None);
}

/// Walls at 0, 2 and 6 with the first distance locked: the user reads which lock is in the way.
#[test]
fn equal_steps_against_a_lock_are_refused_with_the_reason() {
    use ddc_model::{ConstraintKind, ConstraintSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (0.0, 4.0)), ((2.0, 0.0), (2.0, 4.0)), ((6.0, 0.0), (6.0, 4.0))]);
    let w: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    let lock = ConstraintSpec { kind: ConstraintKind::LockDist, walls: w[..2].to_vec(), value: None };
    ed.run_op(OpFn(Arc::new(move |m| m.add_constraint(&lock).map(|_| ())))).unwrap();
    let refs = w.iter().map(|&wall| DimRef::AxisEnd { wall, end: 0 }).collect::<Vec<_>>();
    let level = ed.level;
    let specs = [0, 1].map(|i| DimSpec {
        level,
        kind: DimKind::Linear,
        refs: refs[i..i + 2].to_vec(),
        dir: (1.0, 0.0),
        side: -1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    });
    ed.run_op(OpFn(Arc::new(move |m| m.add_dims(&specs).map(|_| ())))).unwrap();
    let id = ed.model.dims(level).unwrap()[0].id;
    let mut s = DimSel { id: Some(id), ..Default::default() };
    let before = (lines(&ed), ed.undo_len());
    let why = s.equal_steps(&mut ed).unwrap_err();
    assert!(why.contains(&crate::constraints_ui::title(ConstraintKind::LockDist)), "{why}");
    assert_eq!((lines(&ed), ed.undo_len()), before);
    assert_eq!(DimSel::steps_rule(&ed, &w), None);
}
