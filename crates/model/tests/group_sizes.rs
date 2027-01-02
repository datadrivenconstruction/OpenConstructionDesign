// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An instance of a group changed as a whole in size or type: the others change with it, or it
//! becomes a group of its own.

use ddc_geom::wall_edit::{rect_profile, Sweep};
use ddc_model::{
    ColumnSpec, LayerSpec, MemberShape, Model, OpeningSpec, RebarHook, RebarLayout, RebarPos, RebarSetSpec, RebarShape, Target,
    WallSpec, GROUP_INSTANCE_MSG, GROUP_MEMBER_MSG,
};

type P = (f64, f64);

const WINDOW: (f64, f64, f64, f64) = (2.0, 1.2, 0.9, 1.4);

struct Plan {
    m: Model,
    level: i64,
    other: i64,
    group: i64,
    /// As drawn, set elsewhere, turned a quarter, mirrored.
    insts: [i64; 4],
}

fn of_kind(m: &Model, inst: i64, kind: &str) -> Vec<i64> {
    m.group_members(inst).unwrap().into_iter().filter(|x| x.0 == kind).map(|x| x.1).collect()
}

fn one<T: rusqlite::types::FromSql>(m: &Model, sql: &str, id: i64) -> T {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn axis(m: &Model, wall: i64) -> (P, P) {
    let sql = "SELECT ax,ay,bx,by FROM wall WHERE id=?1";
    m.sql().query_row(sql, [wall], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))).unwrap()
}

fn length(m: &Model, wall: i64) -> f64 {
    let (a, b) = axis(m, wall);
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn wtype(m: &Model, wall: i64) -> i64 {
    one(m, "SELECT wtype FROM wall WHERE id=?1", wall)
}

fn window(m: &mut Model, wall: i64, along: f64) -> i64 {
    let (_, width, sill, height) = WINDOW;
    m.add_opening(wall, &OpeningSpec { along, width, sill, height, kind: "window".into() }).unwrap()
}

fn four(m: &mut Model, group: i64, first: i64, level: i64, y: f64) -> [i64; 4] {
    let quarter = std::f64::consts::FRAC_PI_2;
    [
        first,
        m.group_place(group, level, 20.0, y).unwrap(),
        m.group_place_turned(group, level, 40.0, y, quarter, false).unwrap(),
        m.group_place_turned(group, level, 60.0, y, 0.0, true).unwrap(),
    ]
}

fn base() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    let wall_type = m.add_wall_type("W", &[layer("Concrete", 0.2)]).unwrap();
    let other = m.add_wall_type("W2", &[layer("Brick", 0.3)]).unwrap();
    (m, level, wall_type, other)
}

fn wall(m: &mut Model, level: i64, wall_type: i64, y: f64) -> i64 {
    m.add_wall(&WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
}

/// A group of one wall with a window in it.
fn walls() -> Plan {
    let (mut m, level, wall_type, other) = base();
    let w = wall(&mut m, level, wall_type, 0.0);
    let o = window(&mut m, w, WINDOW.0);
    let (group, first) = m.group_create("Line", &[("wall", w), ("opening", o)]).unwrap();
    let insts = four(&mut m, group, first, level, 0.0);
    m.guard_groups(true);
    Plan { m, level, other, group, insts }
}

fn post(m: &mut Model, level: i64, member_type: i64, at: P) -> i64 {
    m.add_column(&ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 2.8,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap()
}

fn bars(m: &mut Model, host: i64, count: usize) -> RebarSetSpec {
    let rtype = match m.rebar_types().unwrap().first() {
        Some(t) => t.id,
        None => m.add_rebar_type("B12", 0.012, "B500", 0.048).unwrap(),
    };
    let hooks = (RebarHook::None, RebarHook::None);
    let layout = RebarLayout::Long { pos: RebarPos::Perimeter, count, shape: RebarShape::Straight, hooks, leg: 0.0 };
    RebarSetSpec { host_kind: "column".into(), host, rtype, layout, mark: None }
}

fn hosts(m: &Model) -> Vec<(i64, usize)> {
    let mut v: Vec<(i64, usize)> = m
        .rebar_sets_of("column", None)
        .unwrap()
        .into_iter()
        .map(|(_, s)| match s.layout {
            RebarLayout::Long { count, .. } => (s.host, count),
            other => panic!("{other:?}"),
        })
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn an_instance_of_another_type_or_length_takes_the_others_along_in_one_step() {
    for k in 0..4 {
        let Plan { mut m, other, insts, .. } = walls();
        let hash = m.content_hash().unwrap();
        let w = of_kind(&m, insts[k], "wall")[0];
        let (a, b) = axis(&m, w);
        m.step(|m| m.set_wall_type(w, other)).unwrap();
        let told = m.take_evened();
        assert_eq!(told.len(), 1, "instance {k}");
        assert_eq!((told[0].inst, told[0].group.as_str(), told[0].own), (insts[k], "Line", false));
        m.step(|m| m.set_wall_axis(w, a, (a.0 + (b.0 - a.0) * 1.5, a.1 + (b.1 - a.1) * 1.5))).unwrap();
        for i in insts {
            let (ws, os) = (of_kind(&m, i, "wall"), of_kind(&m, i, "opening"));
            assert_eq!((ws.len(), os.len()), (1, 1), "instance {i} after {k}");
            assert_eq!(wtype(&m, ws[0]), other, "instance {i} after {k}");
            assert!((length(&m, ws[0]) - 9.0).abs() < 1e-6, "instance {i} after {k}: {}", length(&m, ws[0]));
        }
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash, "instance {k}: two undo steps");
    }
}

#[test]
fn a_call_outside_a_step_that_makes_an_instance_differ_is_refused() {
    let Plan { mut m, other, insts, .. } = walls();
    let hash = m.content_hash().unwrap();
    for i in insts {
        let w = of_kind(&m, i, "wall")[0];
        let (a, b) = axis(&m, w);
        for e in [m.set_wall_type(w, other).unwrap_err(), m.set_wall_axis(w, a, (b.0 + b.0 - a.0, b.1 + b.1 - a.1)).unwrap_err()] {
            assert!(e.to_string().contains(GROUP_INSTANCE_MSG), "{e}");
        }
        assert_eq!(m.content_hash().unwrap(), hash);
    }
}

#[test]
fn an_instance_becomes_a_group_of_its_own_and_the_others_stay() {
    for k in 0..4 {
        let Plan { mut m, other, insts, group, .. } = walls();
        let hash = m.content_hash().unwrap();
        let was = wtype(&m, of_kind(&m, insts[0], "wall")[0]);
        let w = of_kind(&m, insts[k], "wall")[0];
        m.with_own_groups(|m| m.set_wall_type(w, other)).unwrap();
        let told = m.take_evened();
        assert_eq!((told[0].inst, told[0].group.as_str(), told[0].own), (insts[k], "Line 2", true));
        for i in insts {
            let want = if i == insts[k] { other } else { was };
            assert_eq!(wtype(&m, of_kind(&m, i, "wall")[0]), want, "instance {i} after {k}");
        }
        assert_eq!(m.group_instances(group).unwrap().len(), 3);
        // the next change of it is nobody else's
        let hash_own = m.content_hash().unwrap();
        m.step(|m| m.set_wall_type(w, was)).unwrap();
        assert!(m.take_evened().is_empty());
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash_own);
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash, "instance {k}: one undo step");
        // and the others are changed without it
        m.with_own_groups(|m| m.set_wall_type(w, other)).unwrap();
        let next = insts[(k + 1) % 4];
        let w2 = of_kind(&m, next, "wall")[0];
        let (a, b) = axis(&m, w2);
        m.step(|m| m.set_wall_axis(w2, a, ((a.0 + b.0) / 2.0 + (b.0 - a.0) * 0.25, (a.1 + b.1) / 2.0 + (b.1 - a.1) * 0.25))).unwrap();
        for i in insts {
            let want = if i == insts[k] { 6.0 } else { 4.5 };
            let got = length(&m, of_kind(&m, i, "wall")[0]);
            assert!((got - want).abs() < 1e-6, "instance {i} after {k}: {got}");
        }
    }
}

#[test]
fn an_instance_moved_turned_or_mirrored_leaves_the_others_where_they_are() {
    type Run = fn(&mut Model, i64) -> Result<(), ddc_model::Error>;
    let all: [(&str, Run); 4] = [
        ("moved", |m, w| m.move_elements(&[Target::Wall(w)], (0.5, 0.25))),
        ("turned", |m, w| m.rotate_elements(&[Target::Wall(w)], (1.0, 1.0), 0.4, false).map(|_| ())),
        ("mirrored", |m, w| m.mirror_elements(&[Target::Wall(w)], (0.0, 0.0), (1.0, 2.0), false).map(|_| ())),
        ("moved along the axis", |m, w| {
            let (a, b) = axis(m, w);
            m.set_wall_axis(w, (a.0 + 3.0, a.1), (b.0 + 3.0, b.1))
        }),
    ];
    for (name, f) in all {
        for k in 0..4 {
            for stepped in [false, true] {
                let Plan { mut m, insts, .. } = walls();
                let w = of_kind(&m, insts[k], "wall")[0];
                let rest = |m: &Model| -> Vec<(P, P)> {
                    insts.iter().filter(|i| **i != insts[k]).map(|i| axis(m, of_kind(m, *i, "wall")[0])).collect()
                };
                let was = rest(&m);
                let got = if stepped { m.step(|m| f(m, w)).map(|_| ()) } else { f(&mut m, w) };
                got.unwrap_or_else(|e| panic!("{name}, {k}, stepped {stepped}: {e}"));
                assert!(m.take_evened().is_empty(), "{name}, {k}");
                assert_eq!(rest(&m), was, "{name}, {k}");
            }
        }
    }
}

#[test]
fn a_window_of_one_instance_is_not_widened_alone() {
    let Plan { mut m, insts, .. } = walls();
    let o = of_kind(&m, insts[0], "opening")[0];
    let (along, _, sill, height) = WINDOW;
    let wide = OpeningSpec { along, width: 2.0, sill, height, kind: "window".into() };
    for stepped in [false, true] {
        let got = if stepped { m.step(|m| m.update_opening(o, &wide)).map(|_| ()) } else { m.update_opening(o, &wide) };
        let why = got.unwrap_err().to_string();
        assert!(why.contains(GROUP_MEMBER_MSG), "{why}");
    }
}

#[test]
fn the_only_instance_changes_freely_and_a_new_one_looks_like_it() {
    let (mut m, level, wall_type, other) = base();
    let w = wall(&mut m, level, wall_type, 0.0);
    let (group, _) = m.group_create("Line", &[("wall", w)]).unwrap();
    m.guard_groups(true);
    m.set_wall_type(w, other).unwrap();
    m.step(|m| m.set_wall_axis(w, (0.0, 0.0), (8.0, 0.0))).unwrap();
    assert!(m.take_evened().is_empty());
    let hash = m.content_hash().unwrap();
    let next = m.group_place(group, level, 20.0, 5.0).unwrap();
    let w2 = of_kind(&m, next, "wall")[0];
    assert_eq!(wtype(&m, w2), other);
    assert!((length(&m, w2) - 8.0).abs() < 1e-6);
    assert_eq!(axis(&m, w), ((0.0, 0.0), (8.0, 0.0)));
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), hash, "placing is one undo step");
}

#[test]
fn a_window_put_on_a_member_stays_beside_the_group_until_it_is_added() {
    let Plan { mut m, other, insts, .. } = walls();
    let w = of_kind(&m, insts[1], "wall")[0];
    let top = m.hosted_top().unwrap();
    let o = window(&mut m, w, 4.0);
    assert_eq!(m.put_on_members(&top).unwrap(), [(insts[1], "opening".to_string(), o)]);
    assert_eq!(m.loose_hosted(insts[1]).unwrap(), [("opening".to_string(), o)]);
    // a change carried to all does not take it along
    m.step(|m| m.set_wall_type(w, other)).unwrap();
    let count = |m: &Model, i: i64| -> i64 {
        one(m, "SELECT count(*) FROM opening WHERE wall=?1", of_kind(m, i, "wall")[0])
    };
    assert_eq!(insts.map(|i| count(&m, i)), [1, 2, 1, 1]);
    assert_eq!(m.loose_hosted(insts[1]).unwrap(), [("opening".to_string(), o)]);
    m.step(|m| m.group_finish_edit(insts[1], &[("opening", o)], &[]).map(|_| ())).unwrap();
    assert_eq!(insts.map(|i| count(&m, i)), [2, 2, 2, 2]);
    assert!(m.loose_hosted(insts[1]).unwrap().is_empty());
    assert!(m.put_on_members(&top).unwrap().is_empty());
}

#[test]
fn the_only_wall_of_an_instance_is_split_in_all() {
    for k in 0..4 {
        let Plan { mut m, insts, .. } = walls();
        let w = of_kind(&m, insts[k], "wall")[0];
        let (a, b) = axis(&m, w);
        let at = (a.0 + (b.0 - a.0) * 0.75, a.1 + (b.1 - a.1) * 0.75);
        m.step(|m| m.split_wall_at(w, at)).unwrap();
        for i in insts {
            let mut got: Vec<f64> = of_kind(&m, i, "wall").into_iter().map(|w| length(&m, w)).collect();
            got.sort_by(f64::total_cmp);
            assert!(got.len() == 2 && (got[0] - 1.5).abs() < 1e-6 && (got[1] - 4.5).abs() < 1e-6, "instance {i} after {k}: {got:?}");
        }
    }
}

/// A group of one column; bars are added, changed and deleted on one instance.
#[test]
fn bars_of_one_instance_reach_the_others() {
    for k in 0..4 {
        let (mut m, level, ..) = base();
        let size = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
        let c = post(&mut m, level, size, (0.0, 0.0));
        let (group, first) = m.group_create("Post", &[("col", c)]).unwrap();
        let insts = four(&mut m, group, first, level, 0.0);
        m.guard_groups(true);
        let col = of_kind(&m, insts[k], "col")[0];
        let cols = {
            let mut v = insts.map(|i| of_kind(&m, i, "col")[0]);
            v.sort_unstable();
            v
        };
        let hash = m.content_hash().unwrap();
        let spec = bars(&mut m, col, 3);
        let e = m.add_rebar_sets(std::slice::from_ref(&spec)).unwrap_err().to_string();
        assert!(e.contains(GROUP_INSTANCE_MSG), "{e}");
        let (ids, _) = m.step(|m| m.add_rebar_sets(std::slice::from_ref(&spec))).unwrap();
        assert_eq!(hosts(&m), cols.map(|c| (c, 3)), "added to {k}");
        let more = bars(&mut m, col, 4);
        m.step(|m| m.update_rebar_set(ids[0], &more)).unwrap();
        assert_eq!(hosts(&m), cols.map(|c| (c, 4)), "changed in {k}");
        assert_eq!(m.take_evened().len(), 2);
        // with its bars it is moved as one
        m.step(|m| m.move_elements(&[Target::Column(col)], (0.5, 0.0))).unwrap();
        m.move_elements(&[Target::Column(col)], (0.5, 0.0)).unwrap();
        assert!(m.take_evened().is_empty());
        m.step(|m| m.delete_rebar(&ids)).unwrap();
        assert!(hosts(&m).is_empty(), "deleted in {k}");
        for _ in 0..5 {
            m.undo().unwrap();
        }
        // the type of the bars is an entry of its own
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
    }
}

#[test]
fn a_member_with_bars_or_a_moulding_moves_with_its_group_and_gets_no_bars_alone() {
    let (mut m, level, wall_type, _) = base();
    let size = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
    let (w, c) = (wall(&mut m, level, wall_type, 0.0), post(&mut m, level, size, (3.0, 2.0)));
    let spec = bars(&mut m, c, 3);
    let ids = m.add_rebar_sets(std::slice::from_ref(&spec)).unwrap();
    let profile = rect_profile(0.05, 0.1, 0.0, false);
    m.add_wall_sweep(w, &Sweep { profile, s0: 0.0, s1: 2.0, reveal: false, left: true }).unwrap();
    let (group, first) = m.group_create("Bay", &[("wall", w), ("col", c)]).unwrap();
    m.group_place(group, level, 20.0, 1.0).unwrap();
    m.guard_groups(true);
    let all = [Target::Wall(w), Target::Column(c)];
    m.move_elements(&all, (0.5, 0.5)).unwrap();
    m.step(|m| m.move_elements(&all, (0.5, 0.5))).unwrap();
    assert!(m.take_evened().is_empty());
    assert!(!of_kind(&m, first, "rebar_set").is_empty());
    let hash = m.content_hash().unwrap();
    let more = RebarSetSpec { mark: Some("X".into()), ..spec.clone() };
    type Run<'a> = (&'a str, Box<dyn Fn(&mut Model) -> Result<(), ddc_model::Error> + 'a>);
    let lone: [Run; 4] = [
        ("added", Box::new(|m| m.add_rebar_sets(std::slice::from_ref(&more)).map(|_| ()))),
        ("changed", Box::new(|m| {
            let layout = bars(m, c, 5).layout;
            m.update_rebar_set(ids[0], &RebarSetSpec { layout, ..spec.clone() })
        })),
        ("deleted", Box::new(|m| m.delete_rebar(&ids))),
        ("cover", Box::new(|m| {
            let face = m.rebar_covers("column", c)?[0].0.to_string();
            m.set_rebar_covers(&[("column".to_string(), c)], &[(face, 0.06)])
        })),
    ];
    for (name, f) in &lone {
        for stepped in [false, true] {
            let got = if stepped { m.step(|m| f(m)).map(|_| ()) } else { f(&mut m) };
            let why = got.err().unwrap_or_else(|| panic!("{name}, stepped {stepped}: passed")).to_string();
            assert!(why.contains(GROUP_MEMBER_MSG), "{name}, stepped {stepped}: {why}");
            assert_eq!(m.content_hash().unwrap(), hash, "{name}, stepped {stepped}");
        }
    }
}

/// While one instance is edited nothing is carried over it: another one is not resized.
#[test]
fn beside_an_open_group_edit_another_instance_keeps_its_size() {
    let Plan { mut m, other, insts, level, .. } = walls();
    m.edit_group(Some(insts[0]));
    let w = of_kind(&m, insts[1], "wall")[0];
    let why = m.step(|m| m.set_wall_type(w, other)).unwrap_err().to_string();
    assert!(why.contains(GROUP_INSTANCE_MSG), "{why}");
    m.step(|m| m.move_elements(&[Target::Wall(w)], (0.0, 1.0))).unwrap();
    assert_eq!(one::<i64>(&m, "SELECT level FROM wall WHERE id=?1", w), level);
    let own = of_kind(&m, insts[0], "wall")[0];
    m.step(|m| m.set_wall_type(own, other)).unwrap();
    m.step(|m| m.group_finish_edit(insts[0], &[], &[]).map(|_| ())).unwrap();
    m.edit_group(None);
    assert_eq!(insts.map(|i| wtype(&m, of_kind(&m, i, "wall")[0])), [other; 4]);
}

/// A group edit carried to all and taken back inside one step: nothing is left to carry.
#[test]
fn a_group_edit_taken_back_inside_a_step_leaves_every_instance_as_it_was() {
    let Plan { mut m, level, insts, .. } = walls();
    let w = of_kind(&m, insts[0], "wall")[0];
    let height = |m: &Model, i: i64| one::<f64>(m, "SELECT height FROM wall WHERE id=?1", of_kind(m, i, "wall")[0]);
    m.edit_group(Some(insts[0]));
    let (a, b) = axis(&m, w);
    let spec = WallSpec { a, b, level, base_offset: 0.0, height: 4.0, wall_type: wtype(&m, w), offset0: None };
    m.apply_edits(&[ddc_model::Edit::Wall { id: w, spec, bulge: 0.0 }]).unwrap();
    m.edit_group(None);
    m.take_evened();
    let hash = m.content_hash().unwrap();
    m.step(|m| {
        m.group_finish_edit(insts[0], &[], &[])?;
        assert_eq!(height(&*m, insts[1]), 4.0);
        m.undo()
    })
    .unwrap();
    assert_eq!(insts.map(|i| height(&m, i)), [4.0, 3.0, 3.0, 3.0]);
    assert_eq!((m.content_hash().unwrap(), m.take_evened().len()), (hash, 0));
}
