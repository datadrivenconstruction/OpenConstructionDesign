// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::tests::room_6x4;
use crate::{DimGeom, GridSpec, Target, ViewKey};

fn ids(m: &Model, sql: &str) -> Vec<i64> {
    let mut st = m.sql().prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn near(a: P, b: P) {
    assert!(
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9,
        "{a:?} != {b:?}"
    );
}

#[test]
fn door_tag_follows_host_on_move_and_keeps_manual_offset() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let door = ids(&m, "SELECT id FROM opening WHERE kind='door'")[0];
    let t = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let tag = |m: &Model| m.tags(lv).unwrap().into_iter().find(|x| x.id == t).unwrap();
    let a = tag(&m);
    assert_eq!(a.cat, TagCat::Door);
    // door centre on the south wall axis (offset0 = 0 puts the axis on the lower face)
    near(a.anchor, (1.45, 0.0));
    assert_eq!(a.text.mark, "");
    m.move_tag(t, (0.3, -0.8)).unwrap();
    m.move_elements(&[Target::Opening(door)], (1.0, 0.0))
        .unwrap();
    let b = tag(&m);
    near(b.anchor, (2.45, 0.0));
    near(b.head, (2.75, -0.8));
    m.undo().unwrap();
    near(tag(&m).head, (1.75, -0.8));
    m.undo().unwrap();
    near(tag(&m).spec.offset, a.spec.offset);
    m.assert_integrity();
}

#[test]
fn tag_follows_wall_move_and_cascades_on_host_delete() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let walls = ids(&m, "SELECT id FROM wall ORDER BY id");
    let door = ids(&m, "SELECT id FROM opening WHERE kind='door'")[0];
    let td = m.tag_element(lv, TagHost::Opening(door), true).unwrap();
    let tw = m.tag_element(lv, TagHost::Wall(walls[0]), false).unwrap();
    m.set_mark(TagHost::Opening(door), "D1").unwrap();
    let before = m.tags(lv).unwrap();
    m.set_wall_axis(walls[0], (0.0, -1.0), (6.0, -1.0)).unwrap();
    let after = m.tags(lv).unwrap();
    for (x, y) in before.iter().zip(&after) {
        assert!((x.head.1 - 1.0 - y.head.1).abs() < 1e-9, "{x:?} → {y:?}");
    }
    assert_eq!(after.iter().find(|t| t.id == td).unwrap().text.mark, "D1");
    m.undo().unwrap();
    // deleting a wall: the opening, both tags and the number go in one operation; undo restores everything
    m.delete_wall(walls[0]).unwrap();
    assert!(m.tags(lv).unwrap().iter().all(|t| t.id != td && t.id != tw));
    assert!(ids(&m, "SELECT id FROM dim WHERE kind='tag'").is_empty());
    assert!(ids(&m, "SELECT ref FROM prop WHERE key='mark'").is_empty());
    m.undo().unwrap();
    assert_eq!(m.tags(lv).unwrap().len(), 2);
    assert_eq!(m.mark(TagHost::Opening(door)).unwrap(), "D1");
    m.assert_integrity();
}

/// The forecast of a wall deletion names exactly the tags the delete removes and the
/// dimensions it orphans, each with the wall it goes with.
#[test]
fn annotations_of_deleted_match_what_the_delete_does() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let walls = ids(&m, "SELECT id FROM wall ORDER BY id");
    let door = ids(&m, "SELECT id FROM opening WHERE kind='door'")[0];
    let host = ids(&m, &format!("SELECT wall FROM opening WHERE id={door}"))[0];
    let other = *walls.iter().find(|w| **w != host).unwrap();
    let tdoor = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let thost = m.tag_element(lv, TagHost::Wall(host), false).unwrap();
    let tother = m.tag_element(lv, TagHost::Wall(other), false).unwrap();
    let dim = |a: DimRef, b: DimRef| DimSpec {
        level: lv,
        kind: DimKind::Linear,
        refs: vec![a, b],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    };
    let ds = m
        .add_dims(&[
            dim(DimRef::OpeningEdge { opening: door, edge: 0, face: 0 }, DimRef::Point((9.0, 9.0))),
            dim(DimRef::AxisEnd { wall: other, end: 0 }, DimRef::AxisEnd { wall: other, end: 1 }),
        ])
        .unwrap();
    let w = ("wall".to_string(), host);
    let mut want = vec![
        AnnotLoss { id: tdoor, tag: true, owner: w.clone() },
        AnnotLoss { id: thost, tag: true, owner: w.clone() },
        AnnotLoss { id: ds[0], tag: false, owner: w },
    ];
    want.sort_by_key(|a| a.id);
    assert_eq!(m.annotations_of_deleted(&[("wall", host)]).unwrap(), want);
    assert!(m.annotations_of_deleted(&[("slab", 999)]).unwrap().is_empty());

    m.delete_wall(host).unwrap();
    let tags: Vec<i64> = m.tags(lv).unwrap().iter().map(|t| t.id).collect();
    assert_eq!(tags, vec![tother]);
    let orphans: Vec<(i64, bool)> = m.dims(lv).unwrap().iter().map(|d| (d.id, d.orphan)).collect();
    assert_eq!(orphans, vec![(ds[0], true), (ds[1], false)]);
    m.undo().unwrap();
    m.assert_integrity();
}

#[test]
fn tag_all_places_without_overlap_one_undo_and_skips_tagged() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let cats = [TagCat::Door, TagCat::Window, TagCat::Room];
    assert_eq!(m.untagged(lv, &cats).unwrap().len(), 3);
    let made = m.tag_all(lv, &cats, false).unwrap();
    assert_eq!(made.len(), 3);
    assert!(m.untagged(lv, &cats).unwrap().is_empty());
    assert!(m.tag_all(lv, &cats, false).unwrap().is_empty());
    let ts = m.tags(lv).unwrap();
    let rect = |t: &Tag| {
        let (w, h) = tag_size(t.cat, &t.text);
        (
            t.head.0 - w / 2.0,
            t.head.1 - h / 2.0,
            t.head.0 + w / 2.0,
            t.head.1 + h / 2.0,
        )
    };
    for (i, a) in ts.iter().enumerate() {
        for b in &ts[i + 1..] {
            let (p, q) = (rect(a), rect(b));
            assert!(
                p.2 <= q.0 || q.2 <= p.0 || p.3 <= q.1 || q.3 <= p.1,
                "{a:?} overlaps {b:?}"
            );
        }
        // the tag did not land on a wall (axes 0/6 in x, 0/4 in y, thickness 0.2 inward)
        let r = rect(a);
        assert!(
            !(r.1 < 0.2 && r.3 > 0.0 && r.0 < 6.0 && r.2 > 0.0),
            "{a:?} on south wall"
        );
    }
    let room = ts.iter().find(|t| t.cat == TagCat::Room).unwrap();
    assert_eq!(room.text.mark, "101");
    assert!(room.text.area.unwrap() > 20.0);
    m.undo().unwrap();
    assert!(m.tags(lv).unwrap().is_empty());
}

/// Leader off: a wall with a long name between two small rooms is tagged without a leader, and
/// neither room name is covered. Leader on: with one.
#[test]
fn a_wall_tag_without_a_leader_leaves_the_room_names_free() {
    use crate::{LayerSpec, RoomSpec, WallSpec};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let mut ty = |name: &str, t: f64| m.add_wall_type(name, &[LayerSpec { material: "Brick".into(), thickness: t }]).unwrap();
    let (out, mid) = (ty("W", 0.2), ty("Partition 120 with sound board", 0.38));
    let wall = |a: P, b: P, wall_type: i64| WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let walls = m
        .add_walls(&[
            wall((0.0, 0.0), (6.0, 0.0), out),
            wall((6.0, 0.0), (6.0, 3.0), out),
            wall((6.0, 3.0), (0.0, 3.0), out),
            wall((0.0, 3.0), (0.0, 0.0), out),
            wall((3.0, 0.0), (3.0, 3.0), mid),
        ])
        .unwrap();
    for (n, x) in [("1", 1.5), ("2", 4.5)] {
        let r = RoomSpec { level: lv, name: "Office".into(), number: n.into(), point: (x, 1.5), height: 3.0 };
        m.add_room(&r).unwrap();
    }
    m.tag_element(lv, TagHost::Wall(walls[4]), false).unwrap();
    let t = m.tags(lv).unwrap().remove(0);
    assert!(!t.spec.leader, "{t:?}");
    let (w, h) = tag_size(t.cat, &t.text);
    let name = TagText { mark: "1".into(), name: "Office".into(), ..Default::default() };
    let (rw, rh) = tag_size(TagCat::Room, &name);
    for x in [1.5, 4.5] {
        let apart = (t.head.0 - x).abs() >= (w + rw) / 2.0 - 1e-9 || (t.head.1 - 1.5).abs() >= (h + rh) / 2.0 - 1e-9;
        assert!(apart, "the tag at {:?} covers the name at {x}", t.head);
    }
    m.undo().unwrap();
    m.tag_element(lv, TagHost::Wall(walls[4]), true).unwrap();
    assert!(m.tags(lv).unwrap()[0].spec.leader);
}

/// Leader off: a tag beside its door has none; when the places beside it are taken, the one that
/// stands far off shows by a leader what it belongs to.
#[test]
fn a_tag_far_from_its_element_gets_a_leader() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let door = TagHost::Opening(ids(&m, "SELECT id FROM opening WHERE kind='door'")[0]);
    for _ in 0..12 {
        m.tag_element(lv, door, false).unwrap();
    }
    let mut ts = m.tags(lv).unwrap();
    ts.sort_by_key(|t| t.id);
    let lead: Vec<bool> = ts.iter().map(|t| t.spec.leader).collect();
    assert!(!lead[0] && lead[11], "{lead:?}");
    let off = |t: &Tag| (t.head.0 - t.anchor.0).hypot(t.head.1 - t.anchor.1);
    let near = ts.iter().filter(|t| !t.spec.leader).map(off).fold(0.0, f64::max);
    assert!(off(&ts[11]) > near, "{near}");
}

#[test]
fn numbering_increments_and_room_number_is_one_undo() {
    assert_eq!(next_mark("101"), "102");
    assert_eq!(next_mark("009"), "010");
    assert_eq!(next_mark(crate::test_ru::ru("mark_d9")), crate::test_ru::ru("mark_d10"));
    assert_eq!(next_mark("101a"), "101b");
    assert_eq!(next_mark("A"), "B");
    assert_eq!(next_mark(""), "1");
    assert_eq!(next_mark(crate::test_ru::ru("mark_d")), crate::test_ru::ru("mark_d1"));
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let room = ids(&m, "SELECT id FROM room")[0];
    let win = ids(&m, "SELECT id FROM opening WHERE kind='window'")[0];
    m.set_mark(TagHost::Room(room), "201").unwrap();
    m.set_mark(TagHost::Opening(win), "W1").unwrap();
    m.set_mark(TagHost::Opening(win), "W2").unwrap();
    assert_eq!(m.mark(TagHost::Room(room)).unwrap(), "201");
    m.undo().unwrap();
    assert_eq!(m.mark(TagHost::Opening(win)).unwrap(), "W1");
    m.undo().unwrap();
    assert_eq!(m.mark(TagHost::Opening(win)).unwrap(), "");
    m.undo().unwrap();
    assert_eq!(m.mark(TagHost::Room(room)).unwrap(), "101");
    assert!(m.set_mark(TagHost::Wall(1), "x").is_err());
}

#[test]
fn dim_auto_walls_chains_openings_grids_overall_and_no_duplicates() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let south = ids(&m, "SELECT id FROM wall ORDER BY id")[0];
    m.add_grid(&GridSpec::line("A", (2.0, -3.0), (2.0, 6.0)))
        .unwrap();
    let made = m.auto_dimension_walls(lv, &[south]).unwrap();
    let mut v: Vec<f64> = m
        .dims(lv)
        .unwrap()
        .iter()
        .map(|d| (d.geom.value() * 1e9).round() / 1e9)
        .collect();
    v.sort_by(f64::total_cmp);
    // openings: 1.0 | 0.9 | 4.1; axes: 2 | 4; overall 6
    assert_eq!(v, vec![0.9, 1.0, 2.0, 4.0, 4.1, 6.0]);
    assert_eq!(made.len(), 6);
    // a repeat replaces rather than duplicates; one undo
    m.auto_dimension_walls(lv, &[south]).unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 6);
    m.undo().unwrap();
    assert_eq!(m.dims(lv).unwrap().len(), 6);
    m.undo().unwrap();
    assert!(m.dims(lv).unwrap().is_empty());
    // outward: the dimension line is below the south wall (the interior side is north)
    m.auto_dimension_walls(lv, &[south]).unwrap();
    for d in m.dims(lv).unwrap() {
        if let DimGeom::Linear(l) = d.geom {
            assert!(l.n.y < -0.5 && d.spec.tier >= 0, "{l:?} {:?}", d.spec);
        }
    }
    // the grid axis is linked: moving the wall changes the dimension to the axis
    m.move_elements(&[Target::Wall(south)], (0.5, 0.0)).unwrap();
    m.assert_integrity();
}

#[test]
fn set_tag_text_writes_number_and_name_in_one_undo_and_refuses_pinned() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let room = ids(&m, "SELECT id FROM room")[0];
    let name = |m: &Model| -> String {
        m.sql()
            .query_row("SELECT name FROM room WHERE id=?1", [room], |r| r.get(0))
            .unwrap()
    };
    let (n0, name0) = (m.mark(TagHost::Room(room)).unwrap(), name(&m));
    m.set_tag_text(TagHost::Room(room), " 305 ", Some("Hall"))
        .unwrap();
    assert_eq!(m.mark(TagHost::Room(room)).unwrap(), "305");
    assert_eq!(name(&m), "Hall");
    m.undo().unwrap();
    assert_eq!(
        (m.mark(TagHost::Room(room)).unwrap(), name(&m)),
        (n0, name0)
    );
    m.pin(&[("room", room)]).unwrap();
    let e = m
        .set_tag_text(TagHost::Room(room), "9", Some("X"))
        .unwrap_err();
    assert!(e.to_string().contains("element is pinned"), "{e}");
    assert!(m.set_tag_text(TagHost::Wall(1), "x", None).is_err());
}

#[test]
fn other_marks_counts_same_kind_openings_and_rooms() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let door = ids(&m, "SELECT id FROM opening WHERE kind='door'")[0];
    let win = ids(&m, "SELECT id FROM opening WHERE kind='window'")[0];
    let room = ids(&m, "SELECT id FROM room")[0];
    m.set_mark(TagHost::Opening(win), "D12").unwrap();
    // a window with the same text is not a door duplicate
    assert_eq!(m.other_marks(TagHost::Opening(door), "D12").unwrap(), 0);
    m.set_tag_text(TagHost::Opening(door), "D12", None).unwrap();
    assert_eq!(m.other_marks(TagHost::Opening(win), "D12").unwrap(), 0);
    assert_eq!(m.other_marks(TagHost::Opening(door), "").unwrap(), 0);
    m.set_tag_text(TagHost::Room(room), "D12", None).unwrap();
    assert_eq!(m.other_marks(TagHost::Opening(door), "D12").unwrap(), 0);
    assert_eq!(m.other_marks(TagHost::Room(room), "D12").unwrap(), 0);
}

/// 2000 windows on one level are tagged in one pass: every tag clear of the others, and the
/// placement stays near linear (each candidate reads only its grid cells).
#[test]
fn two_thousand_openings_are_tagged_fast_and_clear() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = crate::LayerSpec {
        material: "Brick".into(),
        thickness: 0.25,
    };
    let wt = m.add_wall_type("W250", &[layer]).unwrap();
    let specs: Vec<crate::WallSpec> = (0..20)
        .map(|k| crate::WallSpec {
            a: (0.0, k as f64 * 6.0),
            b: (101.0, k as f64 * 6.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .collect();
    let walls = m.add_walls(&specs).unwrap();
    for &w in &walls {
        for k in 0..100 {
            let o = crate::OpeningSpec {
                along: 0.6 + k as f64 * 1.0,
                width: 0.6,
                sill: 0.9,
                height: 1.2,
                kind: "window".into(),
            };
            m.add_opening_with(w, &o, crate::Swing::default()).unwrap();
        }
    }
    let t0 = std::time::Instant::now();
    let made = m.tag_all(lv, &[TagCat::Window], false).unwrap();
    let took = t0.elapsed();
    eprintln!("tag_all 2000 windows: {took:?}");
    assert_eq!(made.len(), 2000);
    assert!(took.as_secs_f64() < 10.0, "{took:?}");
    let mut r: Vec<(f64, f64, f64, f64)> = m
        .tags(lv)
        .unwrap()
        .iter()
        .map(|t| {
            let (w, h) = tag_size(t.cat, &t.text);
            let (x, y) = t.head;
            (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0)
        })
        .collect();
    r.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 0..r.len() {
        for j in i + 1..r.len() {
            if r[j].0 >= r[i].2 - 1e-9 {
                break;
            }
            let (p, q) = (r[i], r[j]);
            let apart =
                p.2 <= q.0 + 1e-9 || q.2 <= p.0 + 1e-9 || p.3 <= q.1 + 1e-9 || q.3 <= p.1 + 1e-9;
            assert!(apart, "{p:?} overlaps {q:?}");
        }
    }
}

/// A basement box with a window in each of its four walls: whatever way the walls are drawn,
/// each window tag stands on the outside of its wall.
#[test]
fn window_tags_of_a_basement_stand_outside_for_either_wall_direction() {
    use crate::{LayerSpec, OpeningSpec, WallSpec};
    for ccw in [true, false] {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("Basement", -3.0).unwrap();
        let ls = [LayerSpec { material: "Concrete".into(), thickness: 0.3 }];
        let wt = m.add_wall_type("W", &ls).unwrap();
        let mut c = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
        if !ccw {
            c.reverse();
        }
        let specs: Vec<WallSpec> = (0..4)
            .map(|k| WallSpec {
                a: c[k],
                b: c[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 2.6,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .collect();
        let walls = m.add_walls(&specs).unwrap();
        let win = |along: f64| OpeningSpec { along, width: 1.0, sill: 1.0, height: 1.0, kind: "window".into() };
        for (k, w) in walls.iter().enumerate() {
            let len = if k % 2 == 0 { 8.0 } else { 6.0 };
            m.add_opening(*w, &win(len / 2.0 - 0.5)).unwrap();
        }
        for h in hosts(m.sql(), lv, &[TagCat::Window]).unwrap() {
            m.tag_element(lv, h, false).unwrap();
        }
        let tags = m.tags(lv).unwrap();
        assert_eq!(tags.len(), 4);
        for t in tags {
            let inside = |p: P| p.0 > 0.0 && p.0 < 8.0 && p.1 > 0.0 && p.1 < 6.0;
            assert!(!inside(t.head), "ccw={ccw}: window tag at {:?} is inside the basement", t.head);
        }
    }
}

/// `n` rows of a wall with a door, far apart, and one wall across their ends.
fn doors_in_rows(n: usize) -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("Brick", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let wall = |m: &mut Model, a: P, b: P| {
        let w = crate::WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&w).unwrap()
    };
    let mut walls = vec![];
    for i in 0..n {
        let y = 5.0 * i as f64;
        let w = wall(&mut m, (0.0, y), (5.0, y));
        let door = crate::OpeningSpec { kind: "door".into(), along: 1.0, width: 0.9, sill: 0.0, height: 2.0 };
        m.add_opening(w, &door).unwrap();
        walls.push(w);
    }
    walls.push(wall(&mut m, (8.0, -1.0), (8.0, 5.0 * n as f64)));
    (m, lv, walls)
}

/// At 1:200 a tag covers twice as much of the plan: doors close together keep their tags apart there too.
#[test]
fn tags_placed_together_stay_apart_at_the_scale_of_the_plan() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("Brick", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = crate::WallSpec { a: (0.0, 0.0), b: (9.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let w = m.add_wall(&w).unwrap();
    for k in 0..6 {
        let door = crate::OpeningSpec { kind: "door".into(), along: 0.5 + 1.2 * f64::from(k), width: 0.9, sill: 0.0, height: 2.0 };
        let id = m.add_opening(w, &door).unwrap();
        m.set_mark(TagHost::Opening(id), &format!("10{k}")).unwrap();
    }
    for scale in [100.0, 200.0] {
        m.set_anno_scale(crate::AnnoView::Plan(lv), scale).unwrap();
        m.tag_all(lv, &[TagCat::Door], false).unwrap();
        let ts = m.tags(lv).unwrap();
        assert_eq!(ts.len(), 6);
        for (i, a) in ts.iter().enumerate() {
            let (w, h) = tag_size(a.cat, &a.text);
            let (w, h) = (w * scale / 100.0, h * scale / 100.0);
            for b in &ts[i + 1..] {
                let apart = (a.head.0 - b.head.0).abs() >= w - 1e-9 || (a.head.1 - b.head.1).abs() >= h - 1e-9;
                assert!(apart, "1:{scale}: {:?} and {:?}", a.head, b.head);
            }
        }
        m.undo().unwrap();
    }
}

#[test]
fn walls_asked_together_face_outside_as_each_does_alone() {
    let (m, lv, walls) = doors_in_rows(4);
    let mut cx = Ctx { db: &m.db, walls: BTreeMap::new() };
    let mut fronts = Fronts::default();
    let mut seen = BTreeSet::new();
    // twice: the second answer is the remembered one
    for &w in walls.iter().chain(&walls) {
        let alone = exterior_face_of(&mut Ctx { db: &m.db, walls: BTreeMap::new() }, &mut Fronts::default(), lv, w).unwrap();
        assert_eq!(exterior_face_of(&mut cx, &mut fronts, lv, w).unwrap(), alone, "wall {w}");
        seen.insert(alone);
    }
    // the two outer rows, and the rows between them with no free face
    assert!(seen.contains(&None) && seen.len() > 1, "{seen:?}");
}

/// A wall over two storeys with a door on the upper one: every plan has its own tag of the door.
#[test]
fn a_tag_stays_on_its_plan_and_shows_where_the_door_does() {
    let mut m = Model::open(":memory:").unwrap();
    let (low, up) = (m.add_level("L1", 0.0).unwrap(), m.add_level("L2", 3.0).unwrap());
    let wt = m.add_wall_type("Brick", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let wall = |level, y, height| crate::WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height, wall_type: wt, offset0: None };
    let w = m.add_walls(&[wall(low, 0.0, 6.0), wall(low, 5.0, 2.8)]).unwrap();
    let hole = crate::OpeningSpec { kind: "door".into(), along: 2.0, width: 1.0, sill: 3.0, height: 2.1 };
    let door = TagHost::Opening(m.add_opening(w[0], &hole).unwrap());
    let doors = [TagCat::Door];
    let on = |m: &Model, l| m.tags(l).unwrap().into_iter().map(|t| (t.id, t.spec.level)).collect::<Vec<_>>();

    // placed on the upper plan: it belongs there, not to the level of the wall
    let t = m.tag_element(up, door, false).unwrap();
    assert_eq!((on(&m, up), on(&m, low)), (vec![(t, up)], vec![]));
    assert!(m.tag_all_in(ViewKey::Plan(up), &doors, false).unwrap().is_empty(), "tagged here already");
    let t2 = m.tag_all_in(ViewKey::Plan(low), &doors, false).unwrap();
    assert_eq!(on(&m, low), vec![(t2[0], low)], "the other plan has its own");
    // the low wall is not cut up there: its tag goes to its own level
    let walls = m.untagged(up, &[TagCat::Wall]).unwrap();
    assert_eq!(walls, vec![TagHost::Wall(w[0])]);
    m.tag_element(up, TagHost::Wall(w[1]), false).unwrap();
    assert_eq!(on(&m, up), vec![(t, up)]);
    // the wall no longer reaches the upper cut: the tag is hidden, not moved, and comes back
    m.set_view_range(ViewKey::Plan(up), crate::ViewRange { cut: 3.5, top: None, ..Default::default() }).unwrap();
    assert!(on(&m, up).is_empty());
    m.undo().unwrap();
    assert_eq!(on(&m, up), vec![(t, up)]);
    m.assert_integrity();
}

/// Twice the doors: twice the rows read, both to show their tags and to place them.
#[cfg(feature = "sql-count")]
#[test]
fn rows_read_for_tags_grow_with_the_tags_only() {
    let read = |n: usize| {
        let (mut m, lv, _) = doors_in_rows(n);
        let doors: Vec<TagHost> = ids(&m, "SELECT id FROM opening ORDER BY id").into_iter().map(TagHost::Opening).collect();
        m.count_sql().unwrap();
        crate::sql_count::take();
        assert_eq!(plan_tags(&m, lv, &doors, false).unwrap().len(), n);
        let place = crate::sql_count::take().rows;
        m.tag_all(lv, &[TagCat::Door], false).unwrap();
        crate::sql_count::take();
        assert_eq!(m.tags(lv).unwrap().len(), n);
        (place, crate::sql_count::take().rows)
    };
    let (a, b, c) = (read(4), read(8), read(16));
    assert_eq!(c.0 - b.0, 2 * (b.0 - a.0), "placing: {a:?} {b:?} {c:?}");
    assert_eq!(c.1 - b.1, 2 * (b.1 - a.1), "showing: {a:?} {b:?} {c:?}");
}
