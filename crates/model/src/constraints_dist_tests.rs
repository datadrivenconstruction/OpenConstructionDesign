// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{LayerSpec, OpeningSpec, WallSpec};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

/// A 10 m wall along x and a 0.9 door at its start.
fn wall_with_door() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "Brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (10.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    let d = m.add_opening(w, &door(0.2)).unwrap();
    (m, w, d)
}

fn door(along: f64) -> OpeningSpec {
    OpeningSpec {
        along,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    }
}

fn alongs(m: &Model, wall: i64, kind: &str) -> Vec<f64> {
    let mut st = m
        .sql()
        .prepare("SELECT along FROM opening WHERE wall=?1 AND kind=?2 ORDER BY along")
        .unwrap();
    st.query_map(params![wall, kind], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn layout_equal_step_fit_and_conflicts() {
    let s = layout(10.0, 1.0, 4, DistMode::Equal { margin: 0.6 }, &[]);
    let a: Vec<f64> = s.iter().map(|s| s.along).collect();
    for (x, y) in a.iter().zip([0.6, 3.2, 5.8, 8.4]) {
        near(*x, y);
    }
    assert!(s.iter().all(|s| s.conflict.is_none()));
    // the last edge sits exactly at the offset from the end
    near(a[3] + 1.0, 10.0 - 0.6);
    near(
        layout(10.0, 1.0, 1, DistMode::Equal { margin: 0.6 }, &[])[0].along,
        4.5,
    );
    let st = DistMode::Step {
        margin: 0.5,
        step: 2.0,
    };
    assert!(layout(10.0, 1.0, 5, st, &[])
        .iter()
        .all(|s| s.conflict.is_none()));
    assert_eq!(
        layout(10.0, 1.0, 6, st, &[])[5].conflict,
        Some(SlotConflict::OffWall)
    );
    assert_eq!(
        layout(10.0, 1.0, 12, DistMode::Equal { margin: 0.6 }, &[])[1].conflict,
        Some(SlotConflict::Overlap)
    );
    let s = layout(
        10.0,
        1.0,
        4,
        DistMode::Equal { margin: 0.6 },
        &[(9, 3.0, 4.0)],
    );
    assert_eq!(s[1].conflict, Some(SlotConflict::Opening(9)));
    assert_eq!(s[2].conflict, None);
    assert_eq!(fit_count(10.0, 1.0, 0.6, 2.0), 4);
    assert_eq!(fit_count(1.0, 1.0, 0.6, 2.0), 0);
}

#[test]
fn distribute_is_one_undo_and_stretch_relays_out() {
    let (mut m, w, d) = wall_with_door();
    let r = m
        .distribute(Target::Opening(d), 4, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    assert!(r.rule.is_some() && r.skipped.is_empty());
    assert_eq!(r.members[0], Member::Opening(d));
    let step = (10.0 - 1.2 - 0.9) / 3.0;
    let a = alongs(&m, w, "door");
    assert_eq!(a.len(), 4);
    for (k, x) in a.iter().enumerate() {
        near(*x, 0.6 + step * k as f64);
    }
    m.assert_integrity();
    m.undo().unwrap();
    assert_eq!(alongs(&m, w, "door"), vec![0.2]);
    assert!(m.distribution_of(Target::Opening(d)).unwrap().is_none());

    m.distribute(Target::Opening(d), 4, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    m.set_wall_axis(w, (0.0, 0.0), (14.0, 0.0)).unwrap();
    let step = (14.0 - 1.2 - 0.9) / 3.0;
    for (k, x) in alongs(&m, w, "door").iter().enumerate() {
        near(*x, 0.6 + step * k as f64);
    }
    // one edit is one step: undoing the extension restores both the wall and the layout
    m.undo().unwrap();
    let step = (10.0 - 1.2 - 0.9) / 3.0;
    for (k, x) in alongs(&m, w, "door").iter().enumerate() {
        near(*x, 0.6 + step * k as f64);
    }
    m.assert_integrity();
}

#[test]
fn conflicting_slots_are_skipped_and_count_edit_relays() {
    let (mut m, w, d) = wall_with_door();
    let win = m
        .add_opening(
            w,
            &OpeningSpec {
                along: 3.0,
                width: 1.0,
                sill: 0.9,
                height: 1.2,
                kind: "window".into(),
            },
        )
        .unwrap();
    let (_, _, pre) = m
        .distribution_preview(Target::Opening(d), 4, DistMode::Equal { margin: 0.6 })
        .unwrap();
    assert_eq!(pre[1].conflict, Some(SlotConflict::Opening(win)));
    let r = m
        .distribute(Target::Opening(d), 4, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    assert_eq!(r.skipped, vec![(1, SlotConflict::Opening(win))]);
    assert_eq!(r.members[1], Member::Empty);
    assert_eq!(alongs(&m, w, "door").len(), 3);
    let rule = r.rule.unwrap();
    // 5 slots: pitch (10-1.2-0.9)/4 = 1.975 → slots 0.6, 2.575 (edge 3.475 on the window)…
    m.set_distribution(rule, 3, DistMode::Equal { margin: 1.0 })
        .unwrap();
    let a = alongs(&m, w, "door");
    assert_eq!(a.len(), 3, "{a:?}");
    near(a[0], 1.0);
    near(a[2], 10.0 - 1.0 - 0.9);
    m.undo().unwrap();
    assert_eq!(alongs(&m, w, "door").len(), 3);
    // break the link: the rule is removed, extending no longer moves the doors
    m.release_distribution(rule).unwrap();
    let before = alongs(&m, w, "door");
    m.set_wall_axis(w, (0.0, 0.0), (12.0, 0.0)).unwrap();
    assert_eq!(alongs(&m, w, "door"), before);
    m.assert_integrity();
}

#[test]
fn step_mode_conflict_rejects_edit_and_flip_keeps_order() {
    let (mut m, w, d) = wall_with_door();
    let st = DistMode::Step {
        margin: 0.5,
        step: 2.0,
    };
    let r = m.distribute(Target::Opening(d), 4, st, true).unwrap();
    let a = alongs(&m, w, "door");
    for (k, x) in a.iter().enumerate() {
        near(*x, 0.5 + 2.0 * k as f64);
    }
    // shortening to 6 m pushes the fourth door past the wall end: the whole edit is rejected
    let e = m.set_wall_axis(w, (0.0, 0.0), (6.0, 0.0)).unwrap_err();
    assert!(matches!(e, Error::Conflict(_)), "{e}");
    assert_eq!(alongs(&m, w, "door"), a);
    // flip: doors stay in place in world space, the rule follows
    m.flip_wall(w).unwrap();
    let f = alongs(&m, w, "door");
    for (x, y) in f.iter().zip(a.iter().rev()) {
        near(*x, 10.0 - y - 0.9);
    }
    let rule = m.distribution_of(Target::Opening(d)).unwrap().unwrap();
    assert_eq!(Some(rule.id), r.rule);
    m.assert_integrity();
}

#[test]
fn deleting_member_frees_slot_wall_delete_drops_rule() {
    let (mut m, w, d) = wall_with_door();
    let r = m
        .distribute(Target::Opening(d), 3, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    let Member::Opening(mid) = r.members[1] else {
        panic!()
    };
    m.delete_opening(mid).unwrap();
    let rule = m.distribution_of(Target::Opening(d)).unwrap().unwrap();
    assert_eq!(rule.members[1], Member::Empty);
    // a new door reusing an id does not join the distribution
    let again = m.add_opening(w, &door(4.0)).unwrap();
    assert!(m.distribution_of(Target::Opening(again)).unwrap().is_none());
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(
        m.distribution_of(Target::Opening(d))
            .unwrap()
            .unwrap()
            .members[1],
        Member::Opening(mid)
    );
    m.delete_wall(w).unwrap();
    assert!(load_dist(m.sql()).unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(load_dist(m.sql()).unwrap().len(), 1);
    m.assert_integrity();
}

#[test]
fn bad_input_and_double_distribution_rejected() {
    let (mut m, w, d) = wall_with_door();
    assert!(m
        .distribute(Target::Opening(d), 0, DistMode::Equal { margin: 0.6 }, true)
        .is_err());
    assert!(m
        .distribute(
            Target::Opening(d),
            3,
            DistMode::Step {
                margin: 0.0,
                step: 0.0
            },
            true
        )
        .is_err());
    assert!(m
        .distribute(Target::Wall(w), 3, DistMode::Equal { margin: 0.6 }, true)
        .is_err());
    m.distribute(Target::Opening(d), 3, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    assert!(m
        .distribute(Target::Opening(d), 3, DistMode::Equal { margin: 0.6 }, true)
        .is_err());
    // an unlinked distribution has no rule
    let (mut m, w, d) = wall_with_door();
    let r = m
        .distribute(
            Target::Opening(d),
            2,
            DistMode::Equal { margin: 1.0 },
            false,
        )
        .unwrap();
    assert!(r.rule.is_none());
    m.set_wall_axis(w, (0.0, 0.0), (12.0, 0.0)).unwrap();
    let a = alongs(&m, w, "door");
    near(a[1], 10.0 - 1.0 - 0.9);
}

#[test]
fn split_drops_moved_members_and_keeps_rule() {
    let (mut m, w, d) = wall_with_door();
    let r = m
        .distribute(Target::Opening(d), 5, DistMode::Equal { margin: 0.6 }, true)
        .unwrap();
    let rule = r.rule.unwrap();
    // doors 0.6, 2.575 | 4.55, 6.525, 8.5: splitting at 4 m takes the three right ones
    let right = m.split_wall(w, 4.0).unwrap();
    assert_eq!(alongs(&m, right, "door").len(), 3);
    let a = alongs(&m, w, "door");
    assert_eq!(a.len(), 2, "{a:?}");
    near(a[0], 0.6);
    near(a[1], 4.0 - 0.6 - 0.9);
    let r = m.distribution(rule).unwrap().unwrap();
    assert_eq!((r.wall, r.members.len()), (w, 2));
    m.undo().unwrap();
    assert_eq!(alongs(&m, w, "door").len(), 5);
    m.assert_integrity();
}

#[test]
fn shrinking_keeps_live_template_from_tail() {
    let (mut m, w, d) = wall_with_door();
    m.add_opening(
        w,
        &OpeningSpec {
            along: 1.6,
            width: 0.6,
            sill: 0.9,
            height: 1.2,
            kind: "window".into(),
        },
    )
    .unwrap();
    let eq = DistMode::Equal { margin: 1.5 };
    let r = m.distribute(Target::Opening(d), 3, eq, true).unwrap();
    assert_eq!(r.members[0], Member::Empty);
    m.set_distribution(r.rule.unwrap(), 1, eq).unwrap();
    let a = alongs(&m, w, "door");
    assert_eq!(a.len(), 1, "{a:?}");
    near(a[0], (10.0 - 0.9) / 2.0);
    m.assert_integrity();
}

/// The top rises from 2.0 at x = 0 to 3.0 at x = 5 and stays there: a head at 2.5 fits from
/// x = 2.5 on, so not at 0.6 (top 2.12), but at 2.6 (top 2.52).
#[test]
fn distributed_windows_stay_under_a_sloped_top() {
    let (mut m, w, d) = wall_with_door();
    m.delete_opening(d).unwrap();
    m.set_wall_top_profile(w, Some(&[(0.0, 2.0), (5.0, 3.0), (10.0, 3.0)])).unwrap();
    let win = OpeningSpec { along: 6.0, width: 0.9, sill: 1.0, height: 1.5, kind: "window".into() };
    let o = Target::Opening(m.add_opening(w, &win).unwrap());
    let off = |e: Error| assert!(matches!(e, Error::OpeningOutsideHost { kind: "wall", host } if host == w), "{e}");
    off(m.distribute(o, 4, DistMode::Equal { margin: 0.6 }, true).unwrap_err());
    assert_eq!(alongs(&m, w, "window"), vec![6.0]);
    let r = m.distribute(o, 4, DistMode::Equal { margin: 2.6 }, true).unwrap();
    // pitch (10 - 5.2 - 0.9) / 3 = 1.3
    let stand = |m: &Model| {
        let a = alongs(m, w, "window");
        assert_eq!(a.len(), 4);
        for (x, y) in a.iter().zip([2.6, 3.9, 5.2, 6.5]) {
            near(*x, y);
        }
    };
    stand(&m);
    off(m.set_distribution(r.rule.unwrap(), 4, DistMode::Equal { margin: 0.6 }).unwrap_err());
    stand(&m);
}

/// The top falls from 3.0 at x = 5 to 2.0 at x = 10, heads at 2.5. The second window ends at 9.4
/// under 2.12, so 0.38 above the top. With the wall 1 m longer it ends at 10.4 under 2.0: the wall
/// is changed and the window is named. The distribution itself may not take it there.
#[test]
fn a_wall_edit_passes_over_windows_that_stood_too_high() {
    let (mut m, w, d) = wall_with_door();
    m.delete_opening(d).unwrap();
    let win = OpeningSpec { along: 6.0, width: 0.9, sill: 1.0, height: 1.5, kind: "window".into() };
    let o = Target::Opening(m.add_opening(w, &win).unwrap());
    let r = m.distribute(o, 2, DistMode::Equal { margin: 0.6 }, true).unwrap();
    let top = crate::top_profile_text(&[(0.0, 3.0), (5.0, 3.0), (10.0, 2.0)]);
    m.db.execute("UPDATE wall SET top_profile=?2 WHERE id=?1", params![w, top]).unwrap();
    let second: i64 = m.db.query_row("SELECT id FROM opening ORDER BY along DESC", [], |r| r.get(0)).unwrap();
    let over = |m: &Model| crate::modify::head_above(&m.db, second).unwrap().1;
    near(over(&m), 0.38);
    let longer = |m: &Model, x: f64| {
        let sql = "SELECT level, wtype FROM wall WHERE id=?1";
        let (level, wall_type) = m.db.query_row(sql, [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let spec = WallSpec { a: (0.0, 0.0), b: (x, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        crate::Edit::Wall { id: w, spec, bulge: 0.0 }
    };
    let e = longer(&m, 11.0);
    crate::take_left_open();
    m.apply_edits(&[e]).unwrap();
    let a = alongs(&m, w, "window");
    near(a[0], 0.6);
    near(a[1], 9.5);
    near(over(&m), 0.5);
    assert_eq!(crate::take_left_open(), vec![(second, crate::Stayed::AboveTop)]);
    m.undo().unwrap();
    near(alongs(&m, w, "window")[1], 8.5);
    let refused = m.set_distribution(r.rule.unwrap(), 2, DistMode::Equal { margin: 0.1 }).unwrap_err();
    assert!(matches!(refused, Error::OpeningOutsideHost { kind: "wall", host } if host == w), "{refused}");
    near(alongs(&m, w, "window")[1], 8.5);
}

/// The top falls from 3.0 at x = 8 to 2.0 at x = 10. The second window ends at 8.5 under 2.75 and
/// fits; with the wall 1 m longer it would end at 9.5 under 2.25, above the top by its rule alone.
#[test]
fn a_distribution_takes_no_window_above_the_top() {
    let (mut m, w, d) = wall_with_door();
    m.delete_opening(d).unwrap();
    m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (8.0, 3.0), (10.0, 2.0)])).unwrap();
    let win = OpeningSpec { along: 3.0, width: 0.9, sill: 1.0, height: 1.5, kind: "window".into() };
    let o = Target::Opening(m.add_opening(w, &win).unwrap());
    m.distribute(o, 2, DistMode::Equal { margin: 1.5 }, true).unwrap();
    near(alongs(&m, w, "window")[1], 7.6);
    let sql = "SELECT level, wtype FROM wall WHERE id=?1";
    let (level, wall_type) = m.db.query_row(sql, [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let spec = WallSpec { a: (0.0, 0.0), b: (11.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let e = m.apply_edits(&[crate::Edit::Wall { id: w, spec, bulge: 0.0 }]).unwrap_err();
    assert!(matches!(e, Error::OpeningOutsideHost { kind: "wall", host } if host == w), "{e}");
    near(alongs(&m, w, "window")[1], 7.6);
}

/// Four doors 2.1 high under a window that starts at 2.2: pitch (10 - 1.2 - 0.9) / 3 = 2.6333,
/// so the second one, 3.2333..4.1333, passes under 3.0..4.0. A window from 2.0 is in its way.
#[test]
fn doors_are_distributed_under_a_high_window() {
    for (sill, free) in [(2.2, true), (2.0, false)] {
        let (mut m, w, d) = wall_with_door();
        let high = OpeningSpec { along: 3.0, width: 1.0, sill, height: 0.5, kind: "window".into() };
        let h = m.add_opening(w, &high).unwrap();
        let r = m.distribute(Target::Opening(d), 4, DistMode::Equal { margin: 0.6 }, true).unwrap();
        if free {
            assert_eq!(r.skipped, vec![]);
            let a = alongs(&m, w, "door");
            assert_eq!(a.len(), 4);
            near(a[1], 0.6 + 7.9 / 3.0);
        } else {
            assert_eq!(r.skipped, vec![(1, SlotConflict::Opening(h))]);
        }
    }
}

/// The 10 m wall with one window, 0.9 wide, that has its component: (model, wall, opening, component).
fn wall_with_filled_window() -> (Model, i64, i64, i64) {
    let (mut m, w, d) = wall_with_door();
    m.delete_opening(d).unwrap();
    let win = OpeningSpec { along: 2.0, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() };
    let (o, c) = m.add_opening_typed(w, &win, crate::Swing::default(), None).unwrap();
    m.set_prop("comp", c, "finish", Some((rusqlite::types::Value::Text("Oak".into()), ""))).unwrap();
    (m, w, o, c)
}

/// The windows stand at `at`, each with its own component in the middle and the value of the first.
fn filled_at(m: &Model, wall: i64, at: &[f64]) {
    let sql = "SELECT o.along, c.x, c.host_wall FROM opening o JOIN opening_comp l ON l.opening=o.id \
               JOIN comp c ON c.id=l.comp WHERE o.kind='window' ORDER BY o.along";
    let mut st = m.sql().prepare(sql).unwrap();
    let got: Vec<(f64, f64, i64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|r| r.unwrap()).collect();
    assert_eq!(got.len(), at.len(), "{got:?}");
    for (g, x) in got.iter().zip(at) {
        near(g.0, *x);
        near(g.1, x + 0.45);
        assert_eq!(g.2, wall);
    }
    for count in [
        "SELECT count(*) FROM comp",
        "SELECT count(*) FROM opening WHERE kind='window'",
        "SELECT count(*) FROM opening_comp",
        "SELECT count(DISTINCT comp) FROM opening_comp",
        "SELECT count(*) FROM comp c JOIN prop p ON p.ref=c.id AND p.kind='comp' WHERE p.key='finish' AND p.value='Oak'",
    ] {
        let n: i64 = m.sql().query_row(count, [], |r| r.get(0)).unwrap();
        assert_eq!(n, at.len() as i64, "{count}");
    }
    m.assert_integrity();
}

/// Four windows with a margin of 0.5: pitch (10 - 1 - 0.9) / 3 = 2.7. On 14 m it is 12.1 / 3, with
/// two windows on 10 m 8.1, with five 2.025.
#[test]
fn filled_windows_are_distributed_with_their_components() {
    let (mut m, w, o, _) = wall_with_filled_window();
    let eq = DistMode::Equal { margin: 0.5 };
    let one = m.content_hash().unwrap();
    m.distribute(Target::Opening(o), 4, eq, true).unwrap();
    filled_at(&m, w, &[0.5, 3.2, 5.9, 8.6]);
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), one);

    let rule = m.distribute(Target::Opening(o), 4, eq, true).unwrap().rule.unwrap();
    let four = m.content_hash().unwrap();
    let step = 12.1 / 3.0;
    m.set_wall_axis(w, (0.0, 0.0), (14.0, 0.0)).unwrap();
    filled_at(&m, w, &[0.5, 0.5 + step, 0.5 + 2.0 * step, 12.6]);
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), four);
    for (n, at) in [(2, &[0.5, 8.6][..]), (5, &[0.5, 2.525, 4.55, 6.575, 8.6][..])] {
        m.set_distribution(rule, n, eq).unwrap();
        filled_at(&m, w, at);
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), four);
    }
}

/// With a margin of 0.6 the second of four slots, 3.2333..4.1333, is on a door at 3.0. With two the
/// second slot, 8.5, is free: it gets a new window while the third and fourth go.
#[test]
fn a_freed_slot_gets_a_window_of_its_own_and_not_the_id_of_a_removed_one() {
    let (mut m, w, o, _) = wall_with_filled_window();
    let d = m.add_opening(w, &door(3.0)).unwrap();
    let eq = DistMode::Equal { margin: 0.6 };
    let r = m.distribute(Target::Opening(o), 4, eq, true).unwrap();
    assert_eq!(r.skipped, vec![(1, SlotConflict::Opening(d))]);
    let Member::Opening(last) = r.members[3] else { panic!("{:?}", r.members) };
    m.set_prop("opening", last, "note", Some((rusqlite::types::Value::Text("last".into()), ""))).unwrap();
    let three = m.content_hash().unwrap();
    m.set_distribution(r.rule.unwrap(), 2, eq).unwrap();
    filled_at(&m, w, &[0.6, 8.5]);
    let now = m.distribution(r.rule.unwrap()).unwrap().unwrap().members;
    assert!(now[0] == Member::Opening(o) && !r.members.contains(&now[1]), "{now:?}");
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), three);
}

#[test]
fn a_window_component_is_distributed_as_its_opening() {
    let (mut m, w, o, c) = wall_with_filled_window();
    let r = m.distribute(Target::Component(c), 4, DistMode::Equal { margin: 0.5 }, true).unwrap();
    assert_eq!(r.members[0], Member::Opening(o));
    filled_at(&m, w, &[0.5, 3.2, 5.9, 8.6]);
    assert_eq!(m.distribution_of(Target::Component(c)).unwrap().map(|x| x.id), r.rule);
}

/// Four windows as an older version made them: the rule stands, only the member `whole` has its
/// body. The second is 1.3 high instead of 1.2.
fn windows_without_bodies(whole: usize) -> (Model, i64, i64) {
    let (mut m, w, o, _) = wall_with_filled_window();
    let r = m.distribute(Target::Opening(o), 4, DistMode::Equal { margin: 0.5 }, true).unwrap();
    for (i, x) in r.members.iter().enumerate() {
        let Member::Opening(o) = *x else { panic!("{:?}", r.members) };
        if i == whole {
            continue;
        }
        let c = m.opening_component(o).unwrap().unwrap();
        for sql in [
            "DELETE FROM opening_comp WHERE comp=?1",
            "DELETE FROM prop WHERE kind='comp' AND ref=?1",
            "DELETE FROM comp_qty WHERE comp=?1",
            "DELETE FROM elem_phase WHERE kind='comp' AND ref=?1",
            "DELETE FROM comp WHERE id=?1",
        ] {
            m.sql().execute(sql, [c]).unwrap();
        }
        if i == 1 {
            m.sql().execute("UPDATE opening SET height=1.3 WHERE id=?1", [o]).unwrap();
        }
    }
    (m, w, r.rule.unwrap())
}

/// Margin 0.6: pitch (10 - 1.2 - 0.9) / 3 = 7.9 / 3 for four, 7.9 for two, 1.975 for five. The head
/// of the second window is at 0.9 + 1.3 = 2.2, of the others at 2.1.
#[test]
fn windows_of_an_older_distribution_get_their_bodies_at_its_next_change() {
    let eq = DistMode::Equal { margin: 0.6 };
    let step = 7.9 / 3.0;
    for (whole, n, at) in [
        (0, 4, &[0.6, 0.6 + step, 0.6 + 2.0 * step, 8.5][..]),
        (3, 4, &[0.6, 0.6 + step, 0.6 + 2.0 * step, 8.5][..]),
        (3, 2, &[0.6, 8.5][..]),
        (0, 5, &[0.6, 2.575, 4.55, 6.525, 8.5][..]),
    ] {
        let (mut m, w, rule) = windows_without_bodies(whole);
        let old = m.content_hash().unwrap();
        m.set_distribution(rule, n, eq).unwrap();
        filled_at(&m, w, at);
        let ms = m.distribution(rule).unwrap().unwrap().members;
        for (i, x) in ms.iter().take(2).enumerate() {
            let Member::Opening(o) = *x else { panic!("{ms:?}") };
            let c = m.opening_component(o).unwrap().unwrap();
            let head = m.component_quantities(c).unwrap().bbox[1].2;
            assert!((head - [2.1, 2.2][i]).abs() < 1e-6, "{whole} {n}: {head}");
        }
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), old, "{whole} {n}");
    }
}

/// An older rule holds the component of the first window, filled, and three copies of it without
/// openings. On 14 m the pitch is 12.1 / 3.
#[test]
fn an_older_rule_of_window_components_is_found_from_either_and_made_whole() {
    let (mut m, w, o, c) = wall_with_filled_window();
    let r = m.distribute(Target::Opening(o), 4, DistMode::Equal { margin: 0.5 }, true).unwrap();
    let rule = r.rule.unwrap();
    let mut comps = vec![];
    for x in &r.members {
        let Member::Opening(x) = *x else { panic!("{:?}", r.members) };
        comps.push(m.opening_component(x).unwrap().unwrap());
        if x != o {
            m.sql().execute("DELETE FROM opening_comp WHERE opening=?1", [x]).unwrap();
            m.sql().execute("DELETE FROM opening WHERE id=?1", [x]).unwrap();
        }
    }
    assert_eq!(comps[0], c);
    let text = format!("{w} -{} -{} -{} -{}", comps[0], comps[1], comps[2], comps[3]);
    m.sql().execute("UPDATE constraint_rule SET walls=?2 WHERE id=?1", params![rule, text]).unwrap();
    let old = m.content_hash().unwrap();

    for t in [Target::Component(c), Target::Opening(o), Target::Component(comps[2])] {
        assert_eq!(m.distribution_of(t).unwrap().map(|x| x.id), Some(rule), "{t:?}");
    }
    let again = m.distribute(Target::Component(c), 3, DistMode::Equal { margin: 0.5 }, true).unwrap_err();
    assert!(again.to_string().contains("already distributed"), "{again}");

    // the window and its body stay together when the wall grows
    m.set_wall_axis(w, (0.0, 0.0), (14.0, 0.0)).unwrap();
    near(alongs(&m, w, "window")[0], 0.5);
    for (i, c) in comps.iter().enumerate() {
        let x: f64 = m.sql().query_row("SELECT x FROM comp WHERE id=?1", [c], |r| r.get(0)).unwrap();
        near(x, 0.5 + 0.45 + 12.1 / 3.0 * i as f64);
    }
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), old);

    m.set_distribution(rule, 4, DistMode::Equal { margin: 0.6 }).unwrap();
    filled_at(&m, w, &[0.6, 0.6 + 7.9 / 3.0, 0.6 + 15.8 / 3.0, 8.5]);
    let ms = m.distribution(rule).unwrap().unwrap().members;
    assert!(ms[0] == Member::Opening(o) && ms.iter().all(|x| matches!(x, Member::Opening(_))), "{ms:?}");
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), old);
}

/// From 0.5 to 0.6 the third window has to move, from four to two it has to go: both name it, also
/// when only the window in its opening is pinned. One that stays where it is does not matter:
/// three with a margin of 0.5 stand (10 - 1 - 0.9) / 2 = 4.05 apart.
#[test]
fn a_refusal_names_the_pinned_window_of_a_distribution() {
    let eq = |margin| DistMode::Equal { margin };
    for body in [false, true] {
        let (mut m, w, o, _) = wall_with_filled_window();
        let r = m.distribute(Target::Opening(o), 4, eq(0.5), true).unwrap();
        let rule = r.rule.unwrap();
        let Member::Opening(third) = r.members[2] else { panic!("{:?}", r.members) };
        let pin = if body { ("comp", m.opening_component(third).unwrap().unwrap()) } else { ("opening", third) };
        assert_eq!(m.pin(&[pin]).unwrap(), 1);
        let four = m.content_hash().unwrap();
        let named = format!("element is pinned: opening {third}");
        for (n, margin) in [(4, 0.6), (2, 0.5)] {
            let e = m.set_distribution(rule, n, eq(margin)).unwrap_err().to_string();
            assert!(e.ends_with(&named), "{e}");
        }
        let e = m.set_wall_axis(w, (0.0, 0.0), (14.0, 0.0)).unwrap_err().to_string();
        assert!(e.ends_with(&named), "{e}");
        assert_eq!(m.content_hash().unwrap(), four);

        m.unpin(&[pin]).unwrap();
        assert_eq!(m.pin(&[("opening", o)]).unwrap(), 1);
        m.set_distribution(rule, 3, eq(0.5)).unwrap();
        filled_at(&m, w, &[0.5, 4.55, 8.6]);
    }
}

/// The wall with its window is a group; a pitch of 2.0 from the window at 2.0 leaves it in place.
#[test]
fn windows_distributed_beside_a_group_member_are_named_as_loose() {
    let (mut m, w, o, _) = wall_with_filled_window();
    let (_, inst) = m.group_create("Bay", &[("wall", w)]).unwrap();
    m.guard_groups(true);
    let (one, members) = (m.content_hash().unwrap(), m.group_members(inst).unwrap());
    assert!(members.contains(&("opening".to_string(), o)));
    let step = DistMode::Step { margin: 2.0, step: 2.0 };
    let rule = m.distribute(Target::Opening(o), 3, step, true).unwrap().rule.unwrap();
    filled_at(&m, w, &[2.0, 4.0, 6.0]);
    assert_eq!(m.group_members(inst).unwrap(), members);
    assert_eq!(m.take_loose_copies(), ["Bay"]);
    assert!(m.take_loose_copies().is_empty());

    m.set_distribution(rule, 4, step).unwrap();
    filled_at(&m, w, &[2.0, 4.0, 6.0, 8.0]);
    assert_eq!(m.take_loose_copies(), ["Bay"]);
    // nothing new, and a refusal: nothing to name
    m.set_distribution(rule, 3, step).unwrap();
    m.set_distribution(rule, 3, DistMode::Step { margin: 1.0, step: 2.0 }).unwrap_err();
    assert!(m.take_loose_copies().is_empty());
    for _ in 0..3 {
        m.undo().unwrap();
    }
    assert_eq!(m.content_hash().unwrap(), one);
}

/// While the group is edited the new windows are members, and finishing the edit gives them to the
/// other instance, 20 m further up.
#[test]
fn windows_distributed_in_a_group_edit_reach_every_instance() {
    let (mut m, w, o, _) = wall_with_filled_window();
    let (group, inst) = m.group_create("Bay", &[("wall", w)]).unwrap();
    let at = m.group_instances(group).unwrap().remove(0);
    let other = m.group_place(group, at.level, at.x, at.y + 20.0).unwrap();
    m.guard_groups(true);
    m.edit_group(Some(inst));
    let of = |m: &Model, i: i64, kind: &str| -> Vec<i64> {
        m.group_members(i).unwrap().into_iter().filter(|x| x.0 == kind).map(|x| x.1).collect()
    };
    let before = m.group_members(inst).unwrap();
    m.distribute(Target::Opening(o), 3, DistMode::Step { margin: 2.0, step: 2.0 }, true).unwrap();
    assert_eq!(of(&m, inst, "opening").len(), 3);
    assert!(m.take_loose_copies().is_empty());
    m.undo().unwrap();
    assert_eq!(m.group_members(inst).unwrap(), before, "one undo step");

    m.distribute(Target::Opening(o), 3, DistMode::Step { margin: 2.0, step: 2.0 }, true).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    m.edit_group(None);
    for i in [inst, other] {
        let wall = of(&m, i, "wall")[0];
        let a = alongs(&m, wall, "window");
        assert_eq!((a.len(), of(&m, i, "opening").len()), (3, 3), "{a:?}");
        for (a, x) in a.iter().zip([2.0, 4.0, 6.0]) {
            assert!((a - x).abs() < 1e-6, "{a} != {x}");
        }
        for o in of(&m, i, "opening") {
            assert!(m.opening_component(o).unwrap().is_some());
        }
    }
    m.assert_integrity();
}
