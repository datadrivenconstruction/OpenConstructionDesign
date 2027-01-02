// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{
    Edit, EdgeLink, LayerSpec, LinkFace, PasteOpts, PlaceLevel, RailingSpec, RampSpec, SketchHost, SlabSpec, StairShape,
    StairSpec, Target, WallSpec,
};
use ddc_geom::sketch::{Sketch, SketchCurve};
use std::f64::consts::{FRAC_PI_2, TAU};

const FLOOR: [P2; 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
const HOLE: [P2; 4] = [(2.0, 1.0), (2.0, 3.0), (4.0, 3.0), (4.0, 1.0)];

struct Fx {
    m: Model,
    l0: i64,
    l1: i64,
    st: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let st = m.add_slab_type("f", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    Fx { m, l0, l1, st }
}

impl Fx {
    fn slab(&mut self, holes: &[&[P2]]) -> i64 {
        let s = SlabSpec {
            level: self.l0,
            slab_type: self.st,
            offset: 0.0,
            outer: FLOOR.to_vec(),
            holes: holes.iter().map(|h| h.to_vec()).collect(),
        };
        self.m.add_slab(&s).unwrap()
    }

    fn ramp(&mut self) -> i64 {
        let mut s = RampSpec::new(self.l0, None, vec![(0.0, 0.0), (8.0, 0.0)]);
        s.top_offset = 0.5;
        self.m.fit_ramp(&mut s).unwrap();
        self.m.add_ramp(&s).unwrap()
    }

    fn rail(&mut self, kind: &str, id: i64, line: usize, ends: Option<[P2; 2]>) -> i64 {
        let host = self.m.railing_edge(kind, id, line, ends).unwrap();
        self.m.add_railing(&RailingSpec::new(self.l0, host)).unwrap()
    }

    fn outline(&mut self, slab: i64, outer: &[P2]) {
        self.m.set_slab_boundary(slab, outer, &[]).unwrap();
    }

    fn ops(&self) -> i64 {
        self.m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get(0)).unwrap()
    }
}

/// The railing in world coordinates, rounded to a micrometre.
fn world(m: &Model, r: i64) -> Vec<[i64; 3]> {
    round(&m.railing_geom(r).unwrap().path)
}

fn round(p: &[V3]) -> Vec<[i64; 3]> {
    p.iter().map(|q| [q.x, q.y, q.z].map(|v| (v * 1e6).round() as i64)).collect()
}

fn um(p: &[(f64, f64, f64)]) -> Vec<[i64; 3]> {
    round(&p.iter().map(|q| v3(q.0, q.1, q.2)).collect::<Vec<_>>())
}

fn set(mut v: Vec<[i64; 3]>) -> Vec<[i64; 3]> {
    v.sort_unstable();
    v.dedup();
    v
}

fn ramp_edge(m: &Model, ramp: i64, side: usize) -> Vec<[i64; 3]> {
    round(&m.ramp_layout(ramp).unwrap().edge_paths()[side])
}

#[test]
fn a_railing_on_a_ramp_follows_every_edit_of_the_ramp() {
    let mut f = fx();
    let ramp = f.ramp();
    let [l, r] = f.m.add_side_railings("ramp", ramp, &RailingSpec::new(f.l0, RailingHost::Path(vec![]))).unwrap();
    let stands = |m: &Model, what: &str| {
        for (id, side) in [(l, 0), (r, 1)] {
            let host = m.railing(id).unwrap().host;
            let RailingHost::Edge(h) = host else { panic!("{what}: {host:?}") };
            assert_eq!(world(m, id), ramp_edge(m, ramp, h.line), "{what}: side {side}");
            // the stored length, as the schedules read it
            let sql = "SELECT length FROM railing_qty WHERE railing=?1";
            let q: f64 = m.sql().query_row(sql, [id], |r| r.get(0)).unwrap();
            let g = m.railing_quantities(id).unwrap().length;
            assert!((q - g).abs() < 1e-9, "{what}: length {q}, not {g}");
        }
        m.assert_integrity();
    };
    stands(&f.m, "made");
    let first = (world(&f.m, l), world(&f.m, r));
    let ops = f.ops();

    f.m.move_elements(&[Target::Ramp(ramp)], (3.0, 2.0)).unwrap();
    stands(&f.m, "moved");
    assert_ne!(world(&f.m, l), first.0);
    f.m.rotate_elements(&[Target::Ramp(ramp)], (0.0, 0.0), FRAC_PI_2, false).unwrap();
    stands(&f.m, "turned");
    let before = world(&f.m, l);
    f.m.mirror_elements(&[Target::Ramp(ramp)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    stands(&f.m, "mirrored");
    // the same edge of the mirrored ramp, not the other one
    let want: Vec<_> = before.iter().map(|p| [-p[0], p[1], p[2]]).collect();
    assert_eq!(world(&f.m, l), want);
    let mut s = f.m.ramp(ramp).unwrap();
    s.width = 2.0;
    s.path.push((8.0, 11.0));
    s.slope = 0.05;
    s.top_offset = 0.7;
    f.m.fit_ramp(&mut s).unwrap();
    f.m.update_ramp(ramp, &s).unwrap();
    stands(&f.m, "wider, longer and round a corner");
    f.m.update_level(f.l0, "L0", 0.25).unwrap();
    stands(&f.m, "its level raised");

    assert_eq!(f.ops(), ops + 5, "the railings go in the journal entry of the edit");
    for _ in 0..5 {
        f.m.undo().unwrap();
    }
    stands(&f.m, "undone");
    assert_eq!((world(&f.m, l), world(&f.m, r)), first);
}

#[test]
fn a_railing_round_a_floor_follows_the_outline_the_offset_and_the_level() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let r = f.rail("slab", slab, 0, None);
    let ring = um(&[(0.05, 0.05, 0.0), (5.95, 0.05, 0.0), (5.95, 3.95, 0.0), (0.05, 3.95, 0.0)]);
    assert_eq!(set(world(&f.m, r)), set(ring.clone()));
    assert_eq!(world(&f.m, r).len(), 5, "closed");

    f.outline(slab, &[(0.0, 0.0), (9.0, 0.0), (9.0, 4.0), (0.0, 4.0)]);
    assert_eq!(world(&f.m, r).iter().map(|p| p[0]).max(), Some(8_950_000));
    let top = Edit::Slab { id: slab, level: f.l1, slab_type: f.st, offset: 0.1 };
    f.m.apply_edits(&[top]).unwrap();
    assert!(world(&f.m, r).iter().all(|p| p[2] == 3_100_000), "{:?}", world(&f.m, r));
    assert_eq!(f.m.railing(r).unwrap().level, f.l1, "on the floor's level");
    f.m.assert_integrity();
    f.m.undo().unwrap();
    assert_eq!(f.m.railing(r).unwrap().level, f.l0);
    f.m.undo().unwrap();
    assert_eq!(set(world(&f.m, r)), set(ring));
}

#[test]
fn a_railing_on_a_part_of_a_floor_edge_keeps_to_that_edge() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let r = f.rail("slab", slab, 0, Some([(1.0, 0.0), (5.0, 0.0)]));
    let at = |m: &Model| world(m, r);
    assert_eq!(at(&f.m), um(&[(1.0, 0.05, 0.0), (5.0, 0.05, 0.0)]));

    // the edge dragged down takes it along
    f.outline(slab, &[(0.0, -1.0), (6.0, -1.0), (6.0, 4.0), (0.0, 4.0)]);
    assert_eq!(at(&f.m), um(&[(1.0, -0.95, 0.0), (5.0, -0.95, 0.0)]));
    f.m.undo().unwrap();
    // a corner added elsewhere, and the outline listed from another corner the other way round
    f.outline(slab, &[(0.0, 0.0), (6.0, 0.0), (7.0, 2.0), (6.0, 4.0), (0.0, 4.0)]);
    assert_eq!(at(&f.m), um(&[(1.0, 0.05, 0.0), (5.0, 0.05, 0.0)]));
    f.outline(slab, &[(6.0, 4.0), (7.0, 2.0), (6.0, 0.0), (0.0, 0.0), (0.0, 4.0)]);
    assert_eq!(at(&f.m), um(&[(1.0, 0.05, 0.0), (5.0, 0.05, 0.0)]));
    f.outline(slab, &FLOOR);
    assert_eq!(at(&f.m), um(&[(1.0, 0.05, 0.0), (5.0, 0.05, 0.0)]));
    // one corner dragged turns the edge with the railing
    f.outline(slab, &[(0.0, 0.0), (6.0, -1.0), (6.0, 4.0), (0.0, 4.0)]);
    assert!(at(&f.m).len() == 2 && at(&f.m)[1][1] < -700_000, "{:?}", at(&f.m));
    f.m.undo().unwrap();
    // a corner pulled out of the edge under it bends it
    f.outline(slab, &[(0.0, 0.0), (3.0, -1.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]);
    assert!(at(&f.m).len() == 3 && at(&f.m)[1][1] < -900_000, "{:?}", at(&f.m));
    f.m.assert_integrity();
}

#[test]
fn a_moved_turned_and_mirrored_floor_takes_its_railing_along() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let r = f.rail("slab", slab, 0, Some([(1.0, 0.0), (6.0, 3.0)]));
    let start = world(&f.m, r);
    assert_eq!(start, um(&[(1.0, 0.05, 0.0), (5.95, 0.05, 0.0), (5.95, 3.0, 0.0)]));
    let ts = [Target::Slab(slab)];
    f.m.move_elements(&ts, (10.0, 0.0)).unwrap();
    assert_eq!(world(&f.m, r), um(&[(11.0, 0.05, 0.0), (15.95, 0.05, 0.0), (15.95, 3.0, 0.0)]));
    f.m.undo().unwrap();
    f.m.rotate_elements(&ts, (0.0, 0.0), FRAC_PI_2, false).unwrap();
    assert_eq!(world(&f.m, r), um(&[(-0.05, 1.0, 0.0), (-0.05, 5.95, 0.0), (-3.0, 5.95, 0.0)]));
    f.m.undo().unwrap();
    // the slab and the railing both selected: the same result, not twice the way
    f.m.mirror_elements(&[ts[0], Target::Railing(r)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    let want = um(&[(-1.0, 0.05, 0.0), (-5.95, 0.05, 0.0), (-5.95, 3.0, 0.0)]);
    assert_eq!(set(world(&f.m, r)), set(want));
    f.m.assert_integrity();
    f.m.undo().unwrap();
    assert_eq!(world(&f.m, r), start);
    assert!(f.m.move_elements(&[Target::Railing(r)], (1.0, 0.0)).is_err(), "alone it stays on the edge");
}

#[test]
fn a_hole_edge_is_followed_and_a_filled_hole_leaves_the_railing_standing() {
    let mut f = fx();
    let far: [P2; 4] = [(0.5, 0.5), (1.0, 0.5), (1.0, 1.0), (0.5, 1.0)];
    let slab = f.slab(&[&far, &HOLE]);
    let r = f.rail("slab", slab, 2, None);
    let ring = um(&[(1.95, 0.95, 0.0), (4.05, 0.95, 0.0), (4.05, 3.05, 0.0), (1.95, 3.05, 0.0)]);
    assert_eq!(set(world(&f.m, r)), set(ring.clone()), "0.05 m back from the well");
    // the hole before it goes: the same well under another number
    f.m.set_slab_boundary(slab, &FLOOR, &[HOLE.to_vec()]).unwrap();
    assert_eq!(set(world(&f.m, r)), set(ring.clone()));
    let wide: Vec<P2> = HOLE.iter().map(|p| if p.0 > 3.0 { (p.0 + 1.0, p.1) } else { *p }).collect();
    f.m.set_slab_boundary(slab, &FLOOR, &[wide]).unwrap();
    assert_eq!(world(&f.m, r).iter().map(|p| p[0]).max(), Some(5_050_000));
    let stood = world(&f.m, r);
    f.m.set_slab_boundary(slab, &FLOOR, &[]).unwrap();
    assert!(matches!(f.m.railing(r).unwrap().host, RailingHost::Path(_)));
    assert_eq!(world(&f.m, r), stood);
    assert_eq!(take_loose_railings(), [r]);
    f.m.undo().unwrap();
    assert_eq!(f.m.railing_follows(r).unwrap(), Some(("slab", slab)));
    f.m.assert_integrity();
}

#[test]
fn an_edge_that_is_gone_sets_its_railing_free_and_says_so() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let part = f.rail("slab", slab, 0, Some([(1.0, 0.0), (5.0, 0.0)]));
    let whole = f.rail("slab", slab, 0, None);
    let stood = world(&f.m, part);
    take_loose_railings();
    // nothing of the lower edge is left: both ends come to the same corner
    f.outline(slab, &[(8.0, 0.0), (12.0, -4.0), (12.0, 4.0)]);
    assert_eq!(take_loose_railings(), [part]);
    assert!(take_loose_railings().is_empty(), "told once");
    assert!(matches!(f.m.railing(part).unwrap().host, RailingHost::Path(_)));
    assert_eq!(world(&f.m, part), stood);
    assert_eq!(f.m.railings_on("slab", slab).unwrap(), [whole]);
    f.m.move_elements(&[Target::Railing(part)], (1.0, 0.0)).unwrap();
    assert_eq!(world(&f.m, part), um(&[(2.0, 0.05, 0.0), (6.0, 0.05, 0.0)]));
    f.m.assert_integrity();
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!(f.m.railings_on("slab", slab).unwrap(), [part, whole]);
    assert_eq!(world(&f.m, part), stood);
    f.outline(slab, &[(0.0, -1.0), (6.0, -1.0), (6.0, 4.0), (0.0, 4.0)]);
    assert_eq!(world(&f.m, part), um(&[(1.0, -0.95, 0.0), (5.0, -0.95, 0.0)]), "it follows again");
    f.m.assert_integrity();
}

#[test]
fn a_deleted_host_takes_its_railings_and_one_undo_brings_all_back() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let ramp = f.ramp();
    let a = f.rail("slab", slab, 0, None);
    let b = f.rail("ramp", ramp, 1, None);
    let was = (world(&f.m, a), world(&f.m, b));
    f.m.delete_slab(slab).unwrap();
    assert!(f.m.railing(a).is_err() && f.m.railing(b).is_ok());
    f.m.delete_ramp(ramp).unwrap();
    assert!(f.m.railing(b).is_err());
    let left: i64 = f.m.sql().query_row("SELECT count(*) FROM railing_host", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
    f.m.assert_integrity();
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!((world(&f.m, a), world(&f.m, b)), was);
    assert_eq!(f.m.railings_on("slab", slab).unwrap(), [a]);
    assert_eq!(f.m.railings_on("ramp", ramp).unwrap(), [b]);
    // a railing deleted on its own leaves nothing that a later one could inherit
    f.m.delete_railing(a).unwrap();
    assert!(f.m.railings_on("slab", slab).unwrap().is_empty());
    f.m.assert_integrity();
}

#[test]
fn a_floor_linked_to_its_walls_moves_its_railing_inside_the_wall_move() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let wt = f.m.add_wall_type("w", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let corner = |k: usize| FLOOR[k % 4];
    let walls: Vec<i64> = (0..4)
        .map(|k| {
            let s = WallSpec {
                a: corner(k),
                b: corner(k + 1),
                level: f.l0,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            };
            f.m.add_wall(&s).unwrap()
        })
        .collect();
    let p = |k: usize| v2(corner(k).0, corner(k).1);
    let sk = Sketch { curves: (0..4).map(|k| SketchCurve::Line { a: p(k), b: p(k + 1) }).collect() };
    let links: Vec<EdgeLink> = walls
        .iter()
        .enumerate()
        .map(|(edge, &wall)| EdgeLink { edge, wall, face: LinkFace::Axis, offset: 0.0 })
        .collect();
    f.m.finish_linked_sketch(SketchHost::Slab(slab), &sk, &links).unwrap();
    let r = f.rail("slab", slab, 0, None);
    let (was, ops) = (world(&f.m, r), f.ops());
    f.m.move_elements(&[Target::Wall(walls[1])], (1.0, 0.0)).unwrap();
    assert_eq!(f.ops(), ops + 1);
    assert_eq!(world(&f.m, r).iter().map(|p| p[0]).max(), Some(6_950_000));
    f.m.undo().unwrap();
    assert_eq!(world(&f.m, r), was);
}

#[test]
fn a_copy_of_the_host_and_its_railing_is_a_pair_of_its_own() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let r = f.rail("slab", slab, 0, Some([(1.0, 0.0), (5.0, 0.0)]));
    let out = f.m.copy_elements(&[Target::Slab(slab), Target::Railing(r)], &[(0.0, 10.0)]).unwrap();
    let (Target::Slab(s2), Target::Railing(r2)) = (out[0], out[1]) else { panic!("{out:?}") };
    assert_eq!(f.m.railing_follows(r2).unwrap(), Some(("slab", s2)));
    f.m.move_elements(&[Target::Slab(s2)], (0.0, 1.0)).unwrap();
    assert_eq!(world(&f.m, r2), um(&[(1.0, 11.05, 0.0), (5.0, 11.05, 0.0)]));
    assert_eq!(world(&f.m, r), um(&[(1.0, 0.05, 0.0), (5.0, 0.05, 0.0)]));

    let clip = f.m.clip_copy(&[("slab", slab), ("railing", r)]).unwrap();
    let rep = f.m.clip_paste(&clip, &PasteOpts { dx: 20.0, dy: 0.0, level: PlaceLevel::Same }).unwrap();
    let id = |t: &str| rep.created.iter().find(|c| c.0 == t).unwrap().1;
    let (s3, r3) = (id("slab"), id("railing"));
    assert_eq!(f.m.railing_follows(r3).unwrap(), Some(("slab", s3)));
    f.m.move_elements(&[Target::Slab(s3)], (0.0, 1.0)).unwrap();
    assert_eq!(world(&f.m, r3), um(&[(21.0, 1.05, 0.0), (25.0, 1.05, 0.0)]));
    f.m.assert_integrity();
}

#[test]
fn a_copied_stair_ramp_or_floor_brings_its_railings() {
    let mut f = fx();
    let stair = f.m.add_stair(&StairSpec::straight(f.l0, f.l1, (0.0, 20.0), 0.0)).unwrap();
    let tpl = RailingSpec::new(f.l0, RailingHost::Stair { stair, side: 0 });
    let [left, right] = f.m.add_stair_railings(stair, &tpl).unwrap();
    let up = |m: &Model, r: i64, by: i64| world(m, r).into_iter().map(|p| [p[0], p[1] + by, p[2]]).collect::<Vec<_>>();
    // picked alone and with one of its railings: two railings on the copy each time
    for ts in [vec![Target::Stair(stair)], vec![Target::Stair(stair), Target::Railing(right)]] {
        let ops = f.ops();
        let made = f.m.copy_elements(&ts, &[(0.0, 5.0)]).unwrap();
        assert_eq!((made.len(), f.ops()), (ts.len(), ops + 1));
        let Target::Stair(c) = made[0] else { panic!("{made:?}") };
        let mut on: Vec<_> = f.m.railings_on("stair", c).unwrap().into_iter().map(|r| world(&f.m, r)).collect();
        let mut want = vec![up(&f.m, left, 5_000_000), up(&f.m, right, 5_000_000)];
        on.sort();
        want.sort();
        assert_eq!(on, want);
        f.m.undo().unwrap();
        assert_eq!(f.m.railings(f.l0).unwrap().len(), 2);
    }
    // three in a row: two copies with two railings each beside the first two
    f.m.array_linear(&[Target::Stair(stair)], 3, crate::Spacing::Step((0.0, 5.0))).unwrap();
    assert_eq!(f.m.railings(f.l0).unwrap().len(), 6);
    f.m.undo().unwrap();
    // the mirror image of a stair with a left railing has it on the right
    f.m.delete_railing(right).unwrap();
    let made = f.m.mirror_elements(&[Target::Stair(stair)], (0.0, 30.0), (1.0, 30.0), true).unwrap();
    let Target::Stair(c) = made[0] else { panic!("{made:?}") };
    let on = f.m.railings_on("stair", c).unwrap();
    assert_eq!(on.len(), 1);
    assert_eq!(f.m.railing(on[0]).unwrap().host, RailingHost::Stair { stair: c, side: 1 });
    // up to where no level is: the railing of the copy rises with it
    let made = f.m.copy_elements_z(&[Target::Stair(stair)], &[(0.0, 5.0, 1.5)]).unwrap();
    let Target::Stair(c) = made[0] else { panic!("{made:?}") };
    let on = f.m.railings_on("stair", c).unwrap();
    let want: Vec<_> = up(&f.m, left, 5_000_000).into_iter().map(|p| [p[0], p[1], p[2] + 1_500_000]).collect();
    assert_eq!(world(&f.m, on[0]), want);

    let (ramp, slab) = (f.ramp(), f.slab(&[]));
    let (a, b) = (f.rail("ramp", ramp, 1, None), f.rail("slab", slab, 0, None));
    let made = f.m.copy_elements(&[Target::Ramp(ramp), Target::Slab(slab)], &[(0.0, -10.0)]).unwrap();
    let [Target::Ramp(r2), Target::Slab(s2)] = made[..] else { panic!("{made:?}") };
    for (table, id, of) in [("ramp", r2, a), ("slab", s2, b)] {
        let on = f.m.railings_on(table, id).unwrap();
        assert_eq!(on.len(), 1, "{table}");
        assert_eq!(world(&f.m, on[0]), up(&f.m, of, -10_000_000), "{table}");
    }
    f.m.assert_integrity();
}

#[test]
fn a_path_railing_of_an_older_file_is_left_alone() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let path = vec![(0.05, 0.05, 0.0), (5.95, 0.05, 0.0)];
    let r = f.m.add_railing(&RailingSpec::new(f.l0, RailingHost::Path(path.clone()))).unwrap();
    // such a file has no table of hosts; opening it makes an empty one
    f.m.db.execute_batch("DROP TABLE railing_host").unwrap();
    ensure(&f.m.db).unwrap();
    f.outline(slab, &[(0.0, -1.0), (6.0, -1.0), (6.0, 4.0), (0.0, 4.0)]);
    f.m.move_elements(&[Target::Slab(slab)], (1.0, 1.0)).unwrap();
    assert_eq!(f.m.railing(r).unwrap().host, RailingHost::Path(path));
    f.m.delete_slab(slab).unwrap();
    assert!(f.m.railing(r).is_ok());
    f.m.set_railing_path(r, &[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]).unwrap();
}

#[test]
fn the_path_of_a_hosted_railing_is_the_hosts_until_it_is_set_free() {
    let mut f = fx();
    let slab = f.slab(&[]);
    let r = f.rail("slab", slab, 0, None);
    let e = f.m.set_railing_path(r, &[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]).unwrap_err().to_string();
    assert!(e.contains(&format!("follows slab {slab}")), "{e}");
    let was = world(&f.m, r);
    f.m.set_railing_host(r, RailingHost::Path(vec![])).unwrap();
    assert_eq!(world(&f.m, r), was, "it stays where it stood");
    f.m.move_elements(&[Target::Slab(slab)], (1.0, 0.0)).unwrap();
    assert_eq!(world(&f.m, r), was);
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    f.m.move_elements(&[Target::Slab(slab)], (1.0, 0.0)).unwrap();
    assert_ne!(world(&f.m, r), was, "hosted again after undo");
    assert!(f.m.railing_edge("wall", 1, 0, None).is_err());
    assert!(f.m.railing_edge("slab", slab, 1, None).is_err(), "no such hole");
}

#[test]
fn the_side_of_a_spiral_stair_taken_unasked_is_the_outer_one() {
    let mut f = fx();
    let mut s = StairSpec::straight(f.l0, f.l1, (0.0, 0.0), 0.0);
    let straight = f.m.add_stair(&s).unwrap();
    s.origin = (10.0, 0.0);
    s.shape = StairShape::Spiral { radius: 1.5, core: 0.1, turn: TAU };
    let spiral = f.m.add_stair(&s).unwrap();
    assert_eq!(f.m.railing_side("stair", straight).unwrap(), 0);
    let side = f.m.railing_side("stair", spiral).unwrap();
    let r = f.rail("stair", spiral, side, None);
    let p = f.m.railing_geom(r).unwrap().path;
    assert!(p.iter().all(|q| ((q.x - 10.0).hypot(q.y) - 1.5).abs() < 1e-6), "{p:?}");
    // the winding and the radius change under it
    s.shape = StairShape::Spiral { radius: 2.0, core: 0.1, turn: 0.7 * TAU };
    f.m.update_stair(spiral, &s).unwrap();
    let p = f.m.railing_geom(r).unwrap().path;
    assert!(p.iter().all(|q| ((q.x - 10.0).hypot(q.y) - 2.0).abs() < 1e-6));
}

#[test]
fn a_click_picks_the_ramp_under_it_or_the_nearest_floor_edge() {
    let mut f = fx();
    let slab = f.slab(&[&HOLE]);
    let mut s = RampSpec::new(f.l0, None, vec![(0.0, 20.0), (8.0, 20.0)]);
    s.top_offset = 0.5;
    f.m.fit_ramp(&mut s).unwrap();
    let ramp = f.m.add_ramp(&s).unwrap();
    let at = |x, y| f.m.railing_host_at(f.l0, (x, y), 0.3).unwrap();
    let on = |h: Option<EdgeHost>| h.map(|h| (h.kind, h.id, h.line, h.span.is_some()));
    assert_eq!(on(at(2.0, 20.1)), Some(("ramp", ramp, 0, false)));
    assert_eq!(on(at(3.0, 0.1)), Some(("slab", slab, 0, true)));
    assert_eq!(on(at(2.1, 2.0)), Some(("slab", slab, 1, true)));
    assert_eq!(on(at(1.0, 2.0)), None);
    assert_eq!(f.m.railing_host_at(f.l1, (3.0, 0.1), 0.3).unwrap(), None);
}

/// 1000 hosted railings: an edit elsewhere builds no host and one host edit builds that host
/// alone; the quantities taken for the changed railings equal those of a full pass.
#[test]
fn an_edit_costs_the_railings_it_moves_and_no_others() {
    let mut f = fx();
    let slabs: Vec<i64> = (0..20).map(|_| f.slab(&[])).collect();
    for &s in &slabs {
        let host = f.m.railing_edge("slab", s, 0, None).unwrap();
        let spec = RailingSpec { post_spacing: 3.0, baluster_spacing: 3.0, ..RailingSpec::new(f.l0, host) };
        for _ in 0..50 {
            f.m.add_railing(&spec).unwrap();
        }
    }
    let wt = f.m.add_wall_type("w", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let wall = WallSpec {
        a: (0.0, 50.0),
        b: (5.0, 50.0),
        level: f.l0,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    let built = || BUILT.with(|c| c.replace(0));
    built();
    let w = f.m.add_wall(&wall).unwrap();
    f.m.move_elements(&[Target::Wall(w)], (1.0, 0.0)).unwrap();
    f.m.undo().unwrap();
    assert_eq!(built(), 0, "a wall edit builds no host");
    f.outline(slabs[3], &[(0.0, 0.0), (9.0, 0.0), (9.0, 4.0), (0.0, 4.0)]);
    assert!(built() <= 2, "one floor, not one build per railing");
    let qty = |m: &Model| -> Vec<(i64, f64, i64)> {
        let mut st = m.sql().prepare("SELECT railing, length, posts FROM railing_qty ORDER BY railing").unwrap();
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        v.map(Result::unwrap).collect()
    };
    let step = qty(&f.m);
    assert_eq!(step.len(), 1000);
    assert_eq!(step.iter().filter(|q| q.1 > 20.0).count(), 50, "the railings of one floor grew");
    crate::stairs::regenerate(&f.m.db).unwrap();
    assert_eq!(step, qty(&f.m));
}
