// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One member of a group is not changed alone, whichever command tries.

use ddc_model::{
    BeamLayout, BeamSystemSpec, BraceSpec, CeilingSpec, Edit, Just, LayerSpec, Model, OpeningSpec, RailingHost, RailingSpec,
    RampSpec, RoofKind, RoofSpec, SepSpec, SlabSpec, StairSpec, Target, TrussChord, TrussSpec, TrussWeb, TypeKind, TypeRef,
    WallSpec, GROUP_MEMBER_MSG,
};

fn bay() -> (Model, [i64; 2], i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec {
        material: "Concrete".into(),
        thickness: 0.2,
    };
    let wall_type = m.add_wall_type("W", &[layer]).unwrap();
    let walls = [0.0, 4.0].map(|y| {
        m.add_wall(&WallSpec {
            a: (0.0, y),
            b: (6.0, y),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap()
    });
    let window = m
        .add_opening(
            walls[0],
            &OpeningSpec {
                along: 2.0,
                width: 1.2,
                sill: 0.9,
                height: 1.4,
                kind: "window".into(),
            },
        )
        .unwrap();
    let items = [("wall", walls[0]), ("wall", walls[1]), ("opening", window)];
    let (_, inst) = m.group_create("Bay", &items).unwrap();
    m.guard_groups(true);
    (m, walls, window, inst)
}

fn refused<T>(r: Result<T, ddc_model::Error>) -> bool {
    r.is_err_and(|e| e.to_string().contains(GROUP_MEMBER_MSG))
}

#[test]
fn one_member_is_neither_moved_nor_deleted() {
    let (mut m, walls, window, _) = bay();
    assert!(refused(m.move_elements(&[Target::Wall(walls[0])], (0.0, 1.0))));
    assert!(refused(m.delete_items("wall_delete_items", &[("opening", window)])));
    assert_eq!(m.group_of("opening", window).unwrap(), m.group_of("wall", walls[0]).unwrap());
}

#[test]
fn the_whole_group_moves_and_group_editing_frees_its_members() {
    let (mut m, walls, window, inst) = bay();
    let both = [Target::Wall(walls[0]), Target::Wall(walls[1])];
    m.move_elements(&both, (0.0, 1.0)).unwrap();
    m.edit_group(Some(inst));
    m.delete_items("wall_delete_items", &[("opening", window)]).unwrap();
}

/// A stair with its two railings, a ramp and a wall; the railings come into the group with the stair.
fn stairwell() -> (Model, i64, i64, [i64; 2], [Target; 3], i64) {
    let (mut m, walls, _, _) = bay();
    let l1: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [walls[0]], |r| r.get(0)).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (0.0, 10.0), 0.0)).unwrap();
    let rails = m.add_stair_railings(stair, &RailingSpec::new(l1, RailingHost::Path(vec![]))).unwrap();
    let mut s = RampSpec::new(l1, None, vec![(0.0, 14.0), (6.0, 14.0)]);
    s.top_offset = 0.5;
    let ramp = m.add_ramp(&s).unwrap();
    m.guard_groups(false);
    let wall = m.copy_elements(&[Target::Wall(walls[1])], &[(0.0, 14.0)]).unwrap();
    let Target::Wall(w) = wall[0] else { panic!("{wall:?}") };
    let (_, inst) = m.group_create("Stairwell", &[("stair", stair), ("ramp", ramp), ("wall", w)]).unwrap();
    m.guard_groups(true);
    (m, stair, ramp, rails, [Target::Stair(stair), Target::Ramp(ramp), Target::Wall(w)], inst)
}

/// The rows of railings on a stair hold no place of their own, so they stay as they are.
#[test]
fn a_group_with_a_stair_and_its_railings_moves_and_turns_over_as_a_whole() {
    let (mut m, stair, _, rails, all, inst) = stairwell();
    assert_eq!(rails.map(|r| m.group_of("railing", r).unwrap()), [Some(inst); 2]);
    let anchor = |m: &Model| -> f64 {
        m.sql().query_row("SELECT y FROM group_inst WHERE id=?1", [inst], |r| r.get(0)).unwrap()
    };
    let was = anchor(&m);
    m.move_elements(&all, (0.0, 1.0)).unwrap();
    assert!((m.stair(stair).unwrap().origin.1 - 11.0).abs() < 1e-9);
    assert!((anchor(&m) - was - 1.0).abs() < 1e-9, "the instance goes along");
    m.mirror_elements(&all, (0.0, 20.0), (1.0, 20.0), false).unwrap();
    assert!((m.stair(stair).unwrap().origin.1 - 29.0).abs() < 1e-9);
    assert!(refused(m.move_elements(&[Target::Stair(stair)], (0.0, 1.0))), "alone it stays");
}

#[test]
fn a_group_with_a_stair_and_its_railings_is_ungrouped() {
    let (mut m, stair, _, _, _, inst) = stairwell();
    m.group_ungroup(inst).unwrap();
    assert_eq!(m.group_of("stair", stair).unwrap(), None);
    m.undo().unwrap();
    assert_eq!(m.group_of("stair", stair).unwrap(), Some(inst));
    m.step(|m| m.group_ungroup_many(&[inst])).unwrap();
    assert_eq!(m.group_of("stair", stair).unwrap(), None);
    assert!(m.stair(stair).is_ok());
}

#[test]
fn a_stair_a_ramp_or_a_railing_of_a_group_is_not_resized_alone() {
    let (mut m, stair, ramp, rails, _, inst) = stairwell();
    let (s, r, h) = (m.stair(stair).unwrap(), m.ramp(ramp).unwrap(), m.railing(rails[0]).unwrap());
    let wide = StairSpec { width: 1.4, ..s.clone() };
    assert!(refused(m.update_stair(stair, &wide)));
    assert!(refused(m.update_stair(stair, &StairSpec { max_riser: 0.16, ..s.clone() })));
    assert!(refused(m.update_ramp(ramp, &RampSpec { width: 1.6, ..r })));
    assert!(refused(m.update_railing(rails[0], &RailingSpec { height: 1.1, ..h })));
    assert_eq!(m.stair(stair).unwrap(), s);
    m.edit_group(Some(inst));
    m.update_stair(stair, &wide).unwrap();
}

/// With no one else in the group the railings tell a stair that is resized from one that is moved.
#[test]
fn a_stair_a_ramp_or_a_floor_with_railings_alone_in_a_group_is_moved_but_not_resized() {
    let mut m = Model::open(":memory:").unwrap();
    let (l1, l2) = (m.add_level("L1", 0.0).unwrap(), m.add_level("L2", 3.0).unwrap());
    let tpl = RailingSpec::new(l1, RailingHost::Path(vec![]));
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (0.0, 0.0), 0.0)).unwrap();
    let mut s = RampSpec::new(l1, None, vec![(0.0, 10.0), (6.0, 10.0), (6.0, 14.0)]);
    s.top_offset = 0.5;
    let ramp = m.add_ramp(&s).unwrap();
    let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let ty = m.add_slab_type("S", &[layer]).unwrap();
    let ring = [(0.0, 20.0), (5.0, 20.0), (5.0, 24.0), (0.0, 24.0)];
    let slab = m.add_slab(&SlabSpec { level: l1, slab_type: ty, offset: 0.0, outer: ring.to_vec(), holes: vec![] }).unwrap();
    let on_stair = m.add_stair_railings(stair, &tpl).unwrap();
    let on_ramp = m.add_side_railings("ramp", ramp, &tpl).unwrap();
    let edge = m.railing_edge("slab", slab, 0, None).unwrap();
    let on_slab = m.add_railing(&RailingSpec { host: edge, ..tpl }).unwrap();
    let mut insts = vec![];
    for (kind, id, rails) in [("stair", stair, on_stair.to_vec()), ("ramp", ramp, on_ramp.to_vec()), ("slab", slab, vec![on_slab])] {
        let items: Vec<(&str, i64)> = std::iter::once((kind, id)).chain(rails.iter().map(|r| ("railing", *r))).collect();
        let (_, inst) = m.group_create(kind, &items).unwrap();
        assert_eq!(m.group_members(inst).unwrap().len(), items.len(), "{kind}");
        insts.push(inst);
    }
    m.guard_groups(true);

    let (st, ra) = (m.stair(stair).unwrap(), m.ramp(ramp).unwrap());
    let wide = StairSpec { width: 1.4, ..st.clone() };
    assert!(refused(m.update_stair(stair, &wide)));
    assert!(refused(m.atomic("sizes", |m| m.update_stair(stair, &wide))), "nor as a part of a larger step");
    assert!(refused(m.update_stair(stair, &StairSpec { angle: 0.5, ..st.clone() })), "no turn the instance does not know of");
    let bent = RampSpec { path: vec![(0.0, 10.0), (6.0, 10.0), (6.0, 15.0)], ..ra.clone() };
    assert!(refused(m.atomic("sizes", |m| m.update_ramp(ramp, &bent))));
    assert!(refused(m.atomic("sizes", |m| m.update_ramp(ramp, &RampSpec { width: 1.6, ..ra.clone() }))));
    assert!(refused(m.set_slab_boundary(slab, &[(0.0, 20.0), (7.0, 20.0), (7.0, 24.0), (0.0, 24.0)], &[])));
    assert_eq!((m.stair(stair).unwrap(), m.ramp(ramp).unwrap()), (st, ra));

    for t in [Target::Stair(stair), Target::Ramp(ramp), Target::Slab(slab)] {
        m.move_elements(&[t], (1.0, 2.0)).unwrap();
        m.mirror_elements(&[t], (0.0, 0.0), (1.0, 1.0), false).unwrap();
    }
    // moved to (1, 2), then over the line y = x
    let o = m.stair(stair).unwrap().origin;
    assert!((o.0 - 2.0).abs() < 1e-9 && (o.1 - 1.0).abs() < 1e-9, "{o:?}");
    m.edit_group(Some(insts[0]));
    let wide = StairSpec { width: 1.4, ..m.stair(stair).unwrap() };
    m.update_stair(stair, &wide).unwrap();
}

/// The program writes every edit as a step around the operation.
#[test]
fn a_stair_or_ramp_with_its_railings_keeps_its_height_and_turn_in_a_step() {
    let mut m = Model::open(":memory:").unwrap();
    let [l0, l1, l2, l3] = [("L0", -3.0), ("L1", 0.0), ("L2", 3.0), ("L3", 6.0)].map(|(n, z)| m.add_level(n, z).unwrap());
    let tpl = RailingSpec::new(l1, RailingHost::Path(vec![]));
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (0.0, 0.0), 0.0)).unwrap();
    let mut s = RampSpec::new(l1, None, vec![(0.0, 10.0), (6.0, 10.0)]);
    s.top_offset = 0.5;
    let ramp = m.add_ramp(&s).unwrap();
    let on_stair = m.add_stair_railings(stair, &tpl).unwrap();
    let on_ramp = m.add_side_railings("ramp", ramp, &tpl).unwrap();
    for (kind, id, rails) in [("stair", stair, on_stair.to_vec()), ("ramp", ramp, on_ramp.to_vec())] {
        let items: Vec<(&str, i64)> = std::iter::once((kind, id)).chain(rails.iter().map(|r| ("railing", *r))).collect();
        m.group_create(kind, &items).unwrap();
    }
    m.guard_groups(true);
    let (st, ra) = (m.stair(stair).unwrap(), m.ramp(ramp).unwrap());
    for alone in [
        StairSpec { top_offset: 0.3, ..st.clone() },
        StairSpec { base_offset: 0.3, ..st.clone() },
        StairSpec { top_level: l3, ..st.clone() },
        StairSpec { level: l0, ..st.clone() },
        StairSpec { angle: 0.5, ..st.clone() },
    ] {
        assert!(refused(m.step(|m| m.update_stair(stair, &alone))), "{alone:?}");
    }
    // the same length, turned about its start by a quarter
    let turned = vec![(0.0, 10.0), (0.0, 16.0)];
    for alone in [RampSpec { top_offset: 0.4, ..ra.clone() }, RampSpec { path: turned, ..ra.clone() }] {
        assert!(refused(m.step(|m| m.update_ramp(ramp, &alone))), "{alone:?}");
    }
    assert_eq!((m.stair(stair).unwrap(), m.ramp(ramp).unwrap()), (st.clone(), ra));

    for t in [Target::Stair(stair), Target::Ramp(ramp)] {
        m.step(|m| m.lift_elements(&[t], 0.2)).unwrap();
        m.step(|m| m.move_elements(&[t], (1.0, 2.0))).unwrap();
        m.step(|m| m.rotate_elements(&[t], (0.0, 0.0), 0.7, false)).unwrap();
        m.step(|m| m.mirror_elements(&[t], (0.0, 0.0), (1.0, 1.0), false)).unwrap();
    }
    let now = m.stair(stair).unwrap();
    assert!((now.base_offset - st.base_offset - 0.2).abs() < 1e-9);
    // one storey up
    m.step(|m| m.update_stair(stair, &StairSpec { level: l2, top_level: l3, ..now.clone() })).unwrap();
}

/// Of two walls the one at y = 0 goes 1 m down, on Finish in the other instance too.
#[test]
fn a_group_edit_a_level_and_a_type_change_every_instance_in_a_step() {
    let (mut m, walls, _, inst) = bay();
    let (other, d) = second(&mut m, inst);
    m.edit_group(Some(inst));
    m.step(|m| m.move_elements(&[Target::Wall(walls[0])], (0.0, -1.0))).unwrap();
    m.step(|m| m.group_finish_edit(inst, &[], &[]).map(|_| ())).unwrap();
    m.edit_group(None);
    let ys = |m: &Model| -> f64 {
        let ys: Vec<f64> = of_kind(m, other, "wall")
            .into_iter()
            .map(|w| m.sql().query_row("SELECT ay FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap())
            .collect();
        (ys[0] - ys[1]).abs()
    };
    assert!((ys(&m) - 5.0).abs() < 1e-6, "{} at {d:?}", ys(&m));
    assert!(refused(m.step(|m| m.move_elements(&[Target::Wall(walls[0])], (0.0, 1.0)))), "the next step is looked at again");

    let layer = LayerSpec { material: "Brick".into(), thickness: 0.3 };
    let (old, new): (i64, i64) = (
        m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [walls[0]], |r| r.get(0)).unwrap(),
        m.add_wall_type("W2", &[layer]).unwrap(),
    );
    let top = m.add_level("L2", 3.0).unwrap();
    m.guard_groups(false);
    m.set_instances_type("wall", &[walls[1]], TypeRef::new(TypeKind::Wall, new)).unwrap();
    m.attach_wall_to_level(walls[0], top, 0.0).unwrap();
    m.guard_groups(true);
    m.step(|m| m.replace_type(TypeKind::Wall, old, new).map(|_| ())).unwrap();
    m.step(|m| m.update_levels(&[(top, "L2".into(), 3.5)]).map(|_| ())).unwrap();
}

#[test]
fn a_level_moves_although_only_one_wall_of_the_group_follows_it() {
    let (mut m, walls, _, _) = bay();
    let top = m.add_level("L2", 3.0).unwrap();
    m.guard_groups(false);
    m.attach_wall_to_level(walls[0], top, 0.0).unwrap();
    m.guard_groups(true);
    m.update_levels(&[(top, "L2".into(), 3.5)]).unwrap();
}

/// The top of the stair stays at 3 m: 0.5 m under the level that takes over.
#[test]
fn a_level_is_deleted_into_another_although_only_the_stair_of_a_group_ends_there() {
    let (mut m, stair, _, _, _, _) = stairwell();
    let was = m.stair(stair).unwrap();
    let to = m.add_level("L2b", 3.5).unwrap();
    m.step(|m| m.delete_level_into(was.top_level, to)).unwrap();
    let now = m.stair(stair).unwrap();
    assert_eq!(now.top_level, to);
    assert!((now.top_offset - was.top_offset + 0.5).abs() < 1e-9, "{}", now.top_offset);
    m.undo().unwrap();
    assert_eq!(m.stair(stair).unwrap(), was);
}

/// Another instance of the group of `inst`, and how far it stands from it.
fn second(m: &mut Model, inst: i64) -> (i64, (f64, f64)) {
    let group = m.groups().unwrap()[0].id;
    let first = m.group_instances(group).unwrap().remove(0);
    assert_eq!(first.id, inst);
    let other = m.group_place(group, first.level, first.x + 10.0, first.y + 20.0).unwrap();
    (other, (10.0, 20.0))
}

fn of_kind(m: &Model, inst: i64, kind: &str) -> Vec<i64> {
    m.group_members(inst).unwrap().into_iter().filter(|x| x.0 == kind).map(|x| x.1).collect()
}

/// (x of the start, x of the end) of the walls along `y`, from left to right.
fn spans(m: &Model, inst: i64, y: f64) -> Vec<(f64, f64)> {
    let read = |w: i64| -> (f64, f64, f64) {
        let sql = "SELECT ax,bx,ay FROM wall WHERE id=?1";
        m.sql().query_row(sql, [w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    let mut v: Vec<(f64, f64)> =
        of_kind(m, inst, "wall").into_iter().map(read).filter(|w| (w.2 - y).abs() < 1e-6).map(|w| (w.0, w.1)).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

fn same(got: &[(f64, f64)], want: &[(f64, f64)]) {
    let near = |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(a, b)), "{got:?}, not {want:?}");
}

#[test]
fn a_wall_split_in_a_group_edit_is_split_in_every_instance() {
    let (mut m, walls, window, inst) = bay();
    let (other, d) = second(&mut m, inst);
    let twin = of_kind(&m, other, "opening")[0];
    m.edit_group(Some(inst));
    // the window from 2.0 to 3.2 m goes with the right part, 0.5 m from its start
    m.split_wall_at(walls[0], (1.5, 0.0)).unwrap();
    assert_eq!(of_kind(&m, inst, "wall").len(), 3);
    m.undo().unwrap();
    assert_eq!(of_kind(&m, inst, "wall").len(), 2, "one undo step");
    let part = m.split_wall_at(walls[0], (1.5, 0.0)).unwrap();
    assert_eq!(of_kind(&m, inst, "wall").len(), 3);
    m.group_finish_edit(inst, &[], &[]).unwrap();
    m.edit_group(None);
    same(&spans(&m, inst, 0.0), &[(0.0, 1.5), (1.5, 6.0)]);
    same(&spans(&m, other, d.1), &[(d.0, d.0 + 1.5), (d.0 + 1.5, d.0 + 6.0)]);
    let at = |o: i64| -> (i64, f64) {
        m.sql().query_row("SELECT wall,along FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    };
    let start = |w: i64| -> f64 { m.sql().query_row("SELECT ax FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap() };
    assert_eq!(at(window).0, part);
    let (host, along) = at(twin);
    assert!((along - 0.5).abs() < 1e-6 && (start(host) - d.0 - 1.5).abs() < 1e-6, "{along} on a wall from {}", start(host));
    assert_eq!(of_kind(&m, other, "opening"), [twin]);
    // the next edit finds nothing more to change
    m.group_finish_edit(inst, &[], &[]).unwrap();
    assert_eq!(of_kind(&m, other, "wall").len(), 3);
}

/// A file closed in the middle of a group edit: finishing from either instance makes them alike.
#[test]
fn a_file_saved_in_the_middle_of_a_group_edit_opens_whole() {
    let dir = std::env::temp_dir().join(format!("ddc_group_mid_edit_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut m, walls, window, inst) = bay();
    let (other, d) = second(&mut m, inst);
    m.edit_group(Some(inst));
    m.split_wall_at(walls[0], (1.5, 0.0)).unwrap();
    let path = dir.join("mid.ddc");
    m.save_project_to(&path, &mut |_, _| Ok(())).unwrap();
    let open = |name: &str| {
        let copy = dir.join(name);
        std::fs::copy(&path, &copy).unwrap();
        Model::open(copy.to_str().unwrap()).unwrap()
    };
    let mut a = open("same.ddc");
    assert_eq!(a.check_integrity().unwrap(), []);
    assert_eq!((of_kind(&a, inst, "wall").len(), of_kind(&a, other, "wall").len()), (3, 2));
    a.group_finish_edit(inst, &[], &[]).unwrap();
    same(&spans(&a, inst, 0.0), &[(0.0, 1.5), (1.5, 6.0)]);
    same(&spans(&a, other, d.1), &[(d.0, d.0 + 1.5), (d.0 + 1.5, d.0 + 6.0)]);
    let mut b = open("other.ddc");
    b.group_finish_edit(other, &[], &[]).unwrap();
    same(&spans(&b, inst, 0.0), &[(0.0, 6.0)]);
    same(&spans(&b, other, d.1), &[(d.0, d.0 + 6.0)]);
    let at: (i64, f64) =
        b.sql().query_row("SELECT wall,along FROM opening WHERE id=?1", [window], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(at.0 == walls[0] && (at.1 - 2.0).abs() < 1e-6, "{at:?}");
    assert_eq!(b.check_integrity().unwrap(), []);
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wall_divided_in_a_group_edit_is_divided_in_every_instance() {
    let (mut m, walls, _, inst) = bay();
    let (other, d) = second(&mut m, inst);
    m.edit_group(Some(inst));
    m.divide_wall(walls[1], 3).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    same(&spans(&m, inst, 4.0), &[(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)]);
    same(&spans(&m, other, d.1 + 4.0), &[(d.0, d.0 + 2.0), (d.0 + 2.0, d.0 + 4.0), (d.0 + 4.0, d.0 + 6.0)]);
}

/// A group of one 6 x 4 m slab at the origin: model, slab, its instance, group, level.
fn floor() -> (Model, i64, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let slab_type = m.add_slab_type("S", &[layer]).unwrap();
    let slab =
        m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: plate(0.0), holes: vec![] }).unwrap();
    let (group, inst) = m.group_create("Floor", &[("slab", slab)]).unwrap();
    (m, slab, inst, group, level)
}

/// 4 m deep, from `x0` to x = 6.
fn plate(x0: f64) -> Vec<(f64, f64)> {
    vec![(x0, 0.0), (6.0, 0.0), (6.0, 4.0), (x0, 4.0)]
}

/// [min x, min y, max x, max y] of the outlines of `kind` in an instance, sorted.
fn boxes(m: &Model, inst: i64, kind: &str) -> Vec<[f64; 4]> {
    let sql = format!("SELECT min(x),min(y),max(x),max(y) FROM {kind}_vertex WHERE {kind}=?1");
    let read = |id: i64| -> [f64; 4] {
        m.sql().query_row(&sql, [id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap()
    };
    let mut v: Vec<[f64; 4]> = of_kind(m, inst, kind).into_iter().map(read).collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    v
}

fn stands(got: &[[f64; 4]], want: &[[f64; 4]]) {
    let near = |a: &[f64; 4], b: &[f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(a, b)), "{got:?}, not {want:?}");
}

/// The only member is cut 2 m from its left edge: each half keeps the slab in one direction.
#[test]
fn a_slab_cut_in_a_group_edit_stays_in_place_in_every_instance() {
    for (a, b) in [((2.0, -1.0), (2.0, 5.0)), ((2.0, 5.0), (2.0, -1.0))] {
        for moved in [0.0, 5.0] {
            let (mut m, slab, inst, group, level) = floor();
            // the centre of the slab is (3, 2)
            let plain = m.group_place(group, level, 13.0, 22.0).unwrap();
            let quarter = std::f64::consts::FRAC_PI_2;
            let turned = m.group_place_turned(group, level, 33.0, 22.0, quarter, false).unwrap();
            let flipped = m.group_place_turned(group, level, 53.0, 22.0, 0.0, true).unwrap();
            if moved > 0.0 {
                m.move_elements(&[Target::Slab(slab)], (moved, 0.0)).unwrap();
            }
            m.edit_group(Some(inst));
            m.split_slab(slab, (a.0 + moved, a.1), (b.0 + moved, b.1)).unwrap();
            m.group_finish_edit(inst, &[], &[]).unwrap();
            stands(&boxes(&m, inst, "slab"), &[[moved, 0.0, moved + 2.0, 4.0], [moved + 2.0, 0.0, moved + 6.0, 4.0]]);
            stands(&boxes(&m, plain, "slab"), &[[10.0, 20.0, 12.0, 24.0], [12.0, 20.0, 16.0, 24.0]]);
            // a quarter turn about (33, 22) puts the left edge at the bottom
            stands(&boxes(&m, turned, "slab"), &[[31.0, 19.0, 35.0, 21.0], [31.0, 21.0, 35.0, 25.0]]);
            // flipped about x = 53 the 2 m part is on the right
            stands(&boxes(&m, flipped, "slab"), &[[50.0, 20.0, 54.0, 24.0], [54.0, 20.0, 56.0, 24.0]]);
            // nothing more to change
            m.group_finish_edit(inst, &[], &[]).unwrap();
            stands(&boxes(&m, plain, "slab"), &[[10.0, 20.0, 12.0, 24.0], [12.0, 20.0, 16.0, 24.0]]);
        }
    }
}

/// Cut twice, the cut-off part included.
#[test]
fn a_part_cut_again_in_a_group_edit_stays_in_place() {
    let (mut m, slab, inst, group, level) = floor();
    let other = m.group_place(group, level, 13.0, 22.0).unwrap();
    m.edit_group(Some(inst));
    let left = m.split_slab(slab, (2.0, -1.0), (2.0, 5.0)).unwrap();
    m.split_slab(left, (-1.0, 1.0), (3.0, 1.0)).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    stands(
        &boxes(&m, other, "slab"),
        &[[10.0, 20.0, 12.0, 21.0], [10.0, 21.0, 12.0, 24.0], [12.0, 20.0, 16.0, 24.0]],
    );
}

/// The left edge of the only member, with its first corner, goes from x = 0 to -1 or 1.
#[test]
fn an_outline_redrawn_in_a_group_edit_keeps_the_other_instances_in_place() {
    for x in [-1.0, 1.0] {
        let (mut m, slab, inst, group, level) = floor();
        let other = m.group_place(group, level, 13.0, 22.0).unwrap();
        m.edit_group(Some(inst));
        m.set_slab_boundary(slab, &plate(x), &[]).unwrap();
        m.group_finish_edit(inst, &[], &[]).unwrap();
        stands(&boxes(&m, inst, "slab"), &[[x, 0.0, 6.0, 4.0]]);
        stands(&boxes(&m, other, "slab"), &[[10.0 + x, 20.0, 16.0, 24.0]]);

        let (mut m, _, _, _, level) = floor();
        let layer = LayerSpec { material: "Gypsum".into(), thickness: 0.05 };
        let slab_type = m.add_slab_type("C", &[layer]).unwrap();
        let spec = |x: f64| CeilingSpec { level, slab_type, height: 2.6, outer: plate(x), holes: vec![] };
        let ceiling = m.add_ceiling(&spec(0.0)).unwrap();
        let (group, inst) = m.group_create("Ceiling", &[("ceiling", ceiling)]).unwrap();
        let other = m.group_place(group, level, 13.0, 22.0).unwrap();
        m.edit_group(Some(inst));
        m.update_ceiling(ceiling, &spec(x)).unwrap();
        m.group_finish_edit(inst, &[], &[]).unwrap();
        stands(&boxes(&m, other, "ceiling"), &[[10.0 + x, 20.0, 16.0, 24.0]]);
    }
}

#[test]
fn a_slab_split_in_a_group_edit_is_split_in_every_instance() {
    let (mut m, slab, inst, _, _) = floor();
    let (other, _) = second(&mut m, inst);
    m.edit_group(Some(inst));
    m.split_slab(slab, (2.0, -1.0), (2.0, 5.0)).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    for i in [inst, other] {
        let mut areas: Vec<f64> = of_kind(&m, i, "slab").iter().map(|s| m.slab_quantities(*s).unwrap()[0].area).collect();
        areas.sort_by(f64::total_cmp);
        // 2 x 4 m and 4 x 4 m
        same(&[(areas[0], areas[areas.len() - 1])], &[(8.0, 16.0)]);
        assert_eq!(areas.len(), 2);
    }
}

#[test]
fn a_line_split_or_divided_in_a_group_edit_is_cut_in_every_instance() {
    for parts in [2, 3] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let line = m.add_room_sep(&SepSpec { level, a: (0.0, 0.0), b: (6.0, 0.0) }).unwrap();
        let (_, inst) = m.group_create("Line", &[("room_sep", line)]).unwrap();
        let (other, _) = second(&mut m, inst);
        m.edit_group(Some(inst));
        if parts == 2 {
            m.split_line("room_sep", line, (3.0, 0.0)).unwrap();
        } else {
            m.divide_line("room_sep", line, parts).unwrap();
        }
        m.group_finish_edit(inst, &[], &[]).unwrap();
        for i in [inst, other] {
            let ids = of_kind(&m, i, "room_sep");
            assert_eq!(ids.len(), parts);
            for id in ids {
                let length = sep_length(&m, id);
                assert!((length - 6.0 / parts as f64).abs() < 1e-6, "{length}");
            }
        }
    }
}

fn sep_length(m: &Model, sep: i64) -> f64 {
    m.sql().query_row("SELECT bx-ax FROM room_sep WHERE id=?1", [sep], |r| r.get(0)).unwrap()
}

/// Where the row of an instance says it stands.
fn anchor(m: &Model, inst: i64) -> (f64, f64) {
    m.sql().query_row("SELECT x,y FROM group_inst WHERE id=?1", [inst], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// A further instance as defined, one turned a quarter and one flipped: see
/// `a_slab_cut_in_a_group_edit_stays_in_place_in_every_instance`.
fn three_more(m: &mut Model, group: i64, level: i64) -> [i64; 3] {
    let quarter = std::f64::consts::FRAC_PI_2;
    [
        m.group_place(group, level, 13.0, 22.0).unwrap(),
        m.group_place_turned(group, level, 33.0, 22.0, quarter, false).unwrap(),
        m.group_place_turned(group, level, 53.0, 22.0, 0.0, true).unwrap(),
    ]
}

/// What the three show once only the 2 m part at the left edge of the definition is left, or only
/// the 4 m part at the right one.
fn left_with(m: &Model, three: [i64; 3], narrow: bool) {
    let want = match narrow {
        true => [[10.0, 20.0, 12.0, 24.0], [31.0, 19.0, 35.0, 21.0], [54.0, 20.0, 56.0, 24.0]],
        false => [[12.0, 20.0, 16.0, 24.0], [31.0, 21.0, 35.0, 25.0], [50.0, 20.0, 54.0, 24.0]],
    };
    for (i, w) in three.into_iter().zip(want) {
        stands(&boxes(m, i, "slab"), &[w]);
    }
}

/// Cuts the only member of the open instance from `a` to `b` and deletes the part whose box is `gone`.
fn cut_and_delete(m: &mut Model, inst: i64, a: (f64, f64), b: (f64, f64), gone: [f64; 4]) {
    let slab = of_kind(m, inst, "slab")[0];
    m.edit_group(Some(inst));
    m.split_slab(slab, a, b).unwrap();
    let parts = of_kind(m, inst, "slab");
    assert_eq!(parts.len(), 2);
    let part = parts.into_iter().find(|p| {
        let sql = "SELECT min(x),min(y),max(x),max(y) FROM slab_vertex WHERE slab=?1";
        let at: [f64; 4] = m.sql().query_row(sql, [p], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
        at.iter().zip(&gone).all(|(x, y)| (x - y).abs() < 1e-6)
    });
    m.delete_items("wall_delete_items", &[("slab", part.expect("a part at the box"))]).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    m.edit_group(None);
}

/// The 6 x 4 m slab goes 5 m to the right, is cut 2 m from its left edge and loses either part.
#[test]
fn a_moved_instance_that_loses_a_half_leaves_the_others_in_place() {
    for (a, b) in [((7.0, -1.0), (7.0, 5.0)), ((7.0, 5.0), (7.0, -1.0))] {
        for narrow in [true, false] {
            let (mut m, slab, inst, group, level) = floor();
            let three = three_more(&mut m, group, level);
            let before = m.content_hash().unwrap();
            m.move_elements(&[Target::Slab(slab)], (5.0, 0.0)).unwrap();
            assert_eq!(anchor(&m, inst), (8.0, 2.0));
            let (left, right) = ([5.0, 0.0, 7.0, 4.0], [7.0, 0.0, 11.0, 4.0]);
            cut_and_delete(&mut m, inst, a, b, if narrow { right } else { left });
            stands(&boxes(&m, inst, "slab"), &[if narrow { left } else { right }]);
            left_with(&m, three, narrow);
            // the centre of what is left
            assert_eq!(anchor(&m, inst), (if narrow { 6.0 } else { 9.0 }, 2.0));
            // finish, delete, cut, move
            for _ in 0..4 {
                m.undo().unwrap();
            }
            assert_eq!(m.content_hash().unwrap(), before);
            assert_eq!(anchor(&m, inst), (3.0, 2.0));
        }
    }
}

/// Turned a quarter about the origin the slab lies in x -4..0, y 0..6; mirrored at x = 0 in x -6..0.
/// Then it goes 5 m to the right.
#[test]
fn a_turned_or_mirrored_instance_that_loses_a_half_leaves_the_others_in_place() {
    for narrow in [true, false] {
        let (mut m, slab, inst, group, level) = floor();
        let three = three_more(&mut m, group, level);
        m.rotate_elements(&[Target::Slab(slab)], (0.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
        m.move_elements(&[Target::Slab(slab)], (5.0, 0.0)).unwrap();
        let at = anchor(&m, inst);
        assert!((at.0 - 3.0).abs() < 1e-6 && (at.1 - 3.0).abs() < 1e-6, "{at:?}");
        let (low, high) = ([1.0, 0.0, 5.0, 2.0], [1.0, 2.0, 5.0, 6.0]);
        cut_and_delete(&mut m, inst, (0.0, 2.0), (6.0, 2.0), if narrow { high } else { low });
        stands(&boxes(&m, inst, "slab"), &[if narrow { low } else { high }]);
        left_with(&m, three, narrow);

        let (mut m, slab, inst, group, level) = floor();
        let three = three_more(&mut m, group, level);
        m.mirror_elements(&[Target::Slab(slab)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
        m.move_elements(&[Target::Slab(slab)], (5.0, 0.0)).unwrap();
        let at = anchor(&m, inst);
        assert!((at.0 - 2.0).abs() < 1e-6 && (at.1 - 2.0).abs() < 1e-6, "{at:?}");
        let (left, right) = ([-1.0, 0.0, 3.0, 4.0], [3.0, 0.0, 5.0, 4.0]);
        cut_and_delete(&mut m, inst, (3.0, -1.0), (3.0, 5.0), if narrow { left } else { right });
        stands(&boxes(&m, inst, "slab"), &[if narrow { right } else { left }]);
        left_with(&m, three, narrow);
    }
}

/// Files hold anchors that stayed behind when the instance was moved, here by 5 m.
#[test]
fn a_stale_anchor_of_a_file_does_not_shift_the_other_instances() {
    let stale = || {
        let (mut m, slab, inst, group, level) = floor();
        let three = three_more(&mut m, group, level);
        m.move_elements(&[Target::Slab(slab)], (5.0, 0.0)).unwrap();
        m.sql().execute("UPDATE group_inst SET x=3,y=2 WHERE id=?1", [inst]).unwrap();
        (m, slab, inst, three)
    };
    let whole = [[10.0, 20.0, 16.0, 24.0], [31.0, 19.0, 35.0, 25.0], [50.0, 20.0, 56.0, 24.0]];
    let (mut m, _, inst, three) = stale();
    m.edit_group(Some(inst));
    m.group_finish_edit(inst, &[], &[]).unwrap();
    for (i, w) in three.into_iter().zip(whole) {
        stands(&boxes(&m, i, "slab"), &[w]);
    }
    for narrow in [true, false] {
        let (mut m, _, inst, three) = stale();
        let (left, right) = ([5.0, 0.0, 7.0, 4.0], [7.0, 0.0, 11.0, 4.0]);
        cut_and_delete(&mut m, inst, (7.0, -1.0), (7.0, 5.0), if narrow { right } else { left });
        left_with(&m, three, narrow);
    }
    // the left edge goes from x = 5 to 7, with no cut before it
    let (mut m, slab, inst, three) = stale();
    m.edit_group(Some(inst));
    m.set_slab_boundary(slab, &[(7.0, 0.0), (11.0, 0.0), (11.0, 4.0), (7.0, 4.0)], &[]).unwrap();
    m.group_finish_edit(inst, &[], &[]).unwrap();
    left_with(&m, three, false);
}

/// Cut outside a group edit, the other part is no member; the instance still stands where it did.
#[test]
fn a_member_cut_outside_a_group_edit_leaves_the_others_in_place() {
    let (mut m, slab, inst, group, level) = floor();
    let three = three_more(&mut m, group, level);
    m.move_elements(&[Target::Slab(slab)], (5.0, 0.0)).unwrap();
    m.sql().execute("UPDATE group_inst SET x=3,y=2 WHERE id=?1", [inst]).unwrap();
    m.split_slab(slab, (7.0, -1.0), (7.0, 5.0)).unwrap();
    assert_eq!(anchor(&m, inst), (8.0, 2.0));
    let narrow = (boxes(&m, inst, "slab")[0][0] - 5.0).abs() < 1e-6;
    m.group_finish_edit(inst, &[], &[]).unwrap();
    left_with(&m, three, narrow);
}

/// The row edits behind the property fields: a corner list 1 m further on, another level.
#[test]
fn an_instance_changed_through_its_fields_takes_its_anchor_along() {
    let (mut m, slab, inst, _, level) = floor();
    let top = m.add_level("L2", 3.0).unwrap();
    let ring: Vec<(f64, f64)> = plate(0.0).into_iter().map(|p| (p.0 + 1.0, p.1 + 2.0)).collect();
    m.set_slab_boundary(slab, &ring, &[]).unwrap();
    assert_eq!(anchor(&m, inst), (4.0, 4.0));
    let slab_type: i64 = m.sql().query_row("SELECT stype FROM slab WHERE id=?1", [slab], |r| r.get(0)).unwrap();
    m.apply_edits(&[Edit::Slab { id: slab, level: top, slab_type, offset: 0.0 }]).unwrap();
    let on = |m: &Model| -> i64 {
        m.sql().query_row("SELECT level FROM group_inst WHERE id=?1", [inst], |r| r.get(0)).unwrap()
    };
    assert_eq!(on(&m), top);
    m.undo().unwrap();
    assert_eq!(on(&m), level);
    m.undo().unwrap();
    assert_eq!(anchor(&m, inst), (3.0, 2.0));
}

#[test]
fn roofs_braces_trusses_and_beam_systems_keep_the_type_of_their_group() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let [bar, other] = ["R 100x100", "R 200x200"].map(|n| m.add_catalog_member_type(n).unwrap());
    let layer = [LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let [deck, deck2] = ["A", "B"].map(|n| m.add_slab_type(n, &layer).unwrap());
    let mut brace = |y: f64| {
        let s = BraceSpec { level, member_type: bar, a: (0.0, y, 0.0), b: (4.0, y, 3.0), start: None, end: None, rotation: 0.0 };
        m.add_brace(&s).unwrap()
    };
    let (one, pair) = (brace(0.0), [brace(1.0), brace(2.0)]);
    let truss = TrussSpec {
        level,
        web: TrussWeb::parse("pratt"),
        chord: TrussChord::parse("flat"),
        a: (0.0, 10.0, 3.0),
        b: (8.0, 10.0, 3.0),
        height: 1.2,
        heel: 0.2,
        panels: 4,
        chord_type: bar,
        web_type: bar,
    };
    let truss = m.add_truss(&truss).unwrap();
    let ring = |y: f64| vec![(0.0, y), (6.0, y), (6.0, y + 4.0), (0.0, y + 4.0)];
    let joists = BeamSystemSpec {
        level,
        member_type: bar,
        ring: ring(20.0),
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: 0.0,
        spacing: 1.0,
        layout: BeamLayout::FixedStart,
        end_gap: 0.0,
        zjust: Just::Pos,
    };
    let joists = m.add_beam_system(&joists).unwrap();
    let kind = RoofKind::Footprint { ring: ring(30.0), slopes: vec![Some(30.0); 4], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type: deck, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    let items = [("brace", one), ("truss", truss), ("beam_system", joists), ("roof", roof)];
    let (_, inst) = m.group_create("Frame", &items).unwrap();
    m.group_create("Braces", &[("brace", pair[0]), ("brace", pair[1])]).unwrap();
    m.guard_groups(true);
    let (member, slab) = (TypeRef::new(TypeKind::Member, bar), TypeRef::new(TypeKind::Slab, deck));
    for (el, from, to) in [(items[0], member, other), (items[1], member, other), (items[2], member, other), (items[3], slab, deck2)] {
        assert!(refused(m.swap_type(from, &[el], to)), "{el:?}");
    }
    assert!(refused(m.set_elements_type("brace", &pair[..1], other)), "one of two");
    m.set_elements_type("brace", &pair, other).unwrap();
    m.edit_group(Some(inst));
    m.swap_type(member, &items[..3], other).unwrap();
    m.swap_type(slab, &items[3..], deck2).unwrap();
}

#[test]
fn ducts_pipes_trays_and_conduits_keep_the_system_of_their_group() {
    use ddc_model::{MepDomain as Domain, MepSection as Section, MepShape as Shape, RunSpec, SystemKind};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    for (i, domain) in [Domain::Duct, Domain::Pipe, Domain::CableTray, Domain::Conduit].into_iter().enumerate() {
        let kind = SystemKind::ALL.into_iter().find(|k| k.domains().contains(&domain)).unwrap();
        let [one, other] = ["A", "B"].map(|n| m.add_mep_system(&format!("{n}{i}"), kind).unwrap());
        let shape = match domain {
            Domain::CableTray => Shape::Rect { w: 0.2, h: 0.1 },
            _ => Shape::Round { d: 0.1 },
        };
        let runs = [0.0, 1.0].map(|y| {
            let y = y + 5.0 * i as f64;
            m.add_mep_run(&RunSpec::new(one, level, Section::new(domain, shape), vec![(0.0, y, 2.5), (4.0, y, 2.5)])).unwrap()
        });
        m.group_create(&format!("Runs {i}"), &runs.map(|r| ("mep_run", r))).unwrap();
        m.guard_groups(true);
        let moved = move |m: &mut Model, id: i64| {
            let spec = RunSpec { system: other, ..m.mep_run(id).unwrap() };
            m.update_mep_run(id, &spec)
        };
        assert!(refused(moved(&mut m, runs[0])), "{domain:?}");
        m.step(|m| runs.iter().try_for_each(|r| moved(m, *r))).unwrap();
        assert_eq!(runs.map(|r| m.mep_run(r).unwrap().system), [other; 2]);
        m.guard_groups(false);
    }
}
