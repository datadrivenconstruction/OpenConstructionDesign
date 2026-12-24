// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{LayerSpec, SlabSpec, Target, WallSpec};

struct Fx {
    m: Model,
    walls: Vec<i64>,
    slab: i64,
    lv: i64,
    wt: i64,
}

const C: [(f64, f64); 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];

fn square() -> Sketch {
    Sketch {
        curves: (0..4)
            .map(|k| SketchCurve::Line {
                a: v2(C[k].0, C[k].1),
                b: v2(C[(k + 1) % 4].0, C[(k + 1) % 4].1),
            })
            .collect(),
    }
}

/// Room 6 x 4 of four walls (axes), a floor whose four edges are picked from the wall axes.
fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = |t| LayerSpec {
        material: "c".into(),
        thickness: t,
    };
    let wt = m.add_wall_type("w", &[layer(0.2)]).unwrap();
    let st = m.add_slab_type("f", &[layer(0.2)]).unwrap();
    let walls: Vec<i64> = (0..4)
        .map(|k| wall(&mut m, lv, wt, C[k], C[(k + 1) % 4]))
        .collect();
    let slab = m
        .add_slab(&SlabSpec {
            level: lv,
            slab_type: st,
            offset: 0.0,
            outer: C.to_vec(),
            holes: vec![],
        })
        .unwrap();
    let links: Vec<EdgeLink> = walls
        .iter()
        .enumerate()
        .map(|(k, &w)| EdgeLink {
            edge: k,
            wall: w,
            face: LinkFace::Axis,
            offset: 0.0,
        })
        .collect();
    let released = m
        .finish_linked_sketch(SketchHost::Slab(slab), &square(), &links)
        .unwrap();
    assert_eq!(released, 0);
    Fx {
        m,
        walls,
        slab,
        lv,
        wt,
    }
}

fn wall(m: &mut Model, lv: i64, wt: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    m.add_wall(&WallSpec {
        a,
        b,
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    })
    .unwrap()
}

impl Fx {
    fn host(&self) -> SketchHost {
        SketchHost::Slab(self.slab)
    }
    fn has_corner(&self, x: f64, y: f64) -> bool {
        let rings = self.m.slab_rings(self.slab).unwrap();
        rings[0]
            .iter()
            .any(|p| (p.0 - x).abs() < 1e-9 && (p.1 - y).abs() < 1e-9)
    }
    fn states(&self) -> Vec<(usize, LinkState)> {
        self.m
            .boundary_links(self.host())
            .unwrap()
            .iter()
            .map(|e| (e.link.edge, e.state))
            .collect()
    }
    fn edge(&self, i: usize) -> (V2, V2) {
        match self.m.sketch_of(self.host()).unwrap().unwrap().curves[i] {
            SketchCurve::Line { a, b } => (a, b),
            _ => panic!("edge {i} is not straight"),
        }
    }
}

fn near(p: V2, x: f64, y: f64) -> bool {
    (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9
}

#[test]
fn a_floor_drawn_along_walls_follows_them() {
    let mut f = fx();
    let st = f.m.add_slab_type("g", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    // to the outer faces of the 0.2 m walls, no edge picked
    let ring = vec![(-0.1, -0.1), (6.1, -0.1), (6.1, 4.1), (-0.1, 4.1)];
    let drawn = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    assert_eq!(f.m.link_edges_on_walls(SketchHost::Slab(drawn)).unwrap(), 4);
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    let outer = f.m.slab_rings(drawn).unwrap().remove(0);
    assert_eq!(outer.iter().filter(|p| (p.0 - 7.1).abs() < 1e-9).count(), 2, "{outer:?}");
    // no sketch is kept, so what moves the floor cannot be undone by an old copy of its outline
    assert!(f.m.sketch_of(SketchHost::Slab(drawn)).unwrap().is_none());
    let mut all: Vec<Target> = f.walls.iter().map(|&w| Target::Wall(w)).collect();
    all.push(Target::Slab(drawn));
    f.m.move_elements(&all, (20.0, 0.0)).unwrap();
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    let outer = f.m.slab_rings(drawn).unwrap().remove(0);
    assert_eq!(outer.iter().filter(|p| (p.0 - 28.1).abs() < 1e-9).count(), 2, "{outer:?}");
    assert_eq!(outer.iter().filter(|p| (p.0 - 19.9).abs() < 1e-9).count(), 2, "{outer:?}");
    // a free outline is nobody's
    let free = vec![(20.0, 50.0), (22.0, 50.0), (22.0, 52.0)];
    let free = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer: free, holes: vec![] }).unwrap();
    assert_eq!(f.m.link_edges_on_walls(SketchHost::Slab(free)).unwrap(), 0);
}

#[test]
fn linked_edge_follows_wall_move() {
    let mut f = fx();
    let ops = |m: &Model| -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM op", [], |r| r.get(0))
            .unwrap()
    };
    let before = ops(&f.m);
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0))
        .unwrap();
    // one user action, one journal entry: the floor followed inside the wall move
    assert_eq!(ops(&f.m), before + 1);
    assert!(f.has_corner(7.0, 0.0) && f.has_corner(7.0, 4.0));
    assert!(!f.has_corner(6.0, 0.0));
    let (a, b) = f.edge(1);
    assert!(near(a, 7.0, 0.0) && near(b, 7.0, 4.0), "{a:?} {b:?}");
    // the links (wall, face, offset) survive the rebuild
    let links = f.m.boundary_links(f.host()).unwrap();
    assert_eq!(links.len(), 4);
    assert!(links.iter().all(|e| e.state == LinkState::Linked));
    assert_eq!(links[1].link.wall, f.walls[1]);
    f.m.undo().unwrap();
    assert!(f.has_corner(6.0, 0.0) && f.has_corner(6.0, 4.0));
    assert!(!f.has_corner(7.0, 0.0));
}

#[test]
fn face_link_with_offset_follows_thickness_side() {
    let mut f = fx();
    // edge 0 (bottom, wall 0 runs +x): outer face is the right one, 0.1 from the axis
    f.m.relink_boundary_edge(
        f.host(),
        EdgeLink {
            edge: 0,
            wall: f.walls[0],
            face: LinkFace::Right,
            offset: -0.05,
        },
    )
    .unwrap();
    assert!(f.has_corner(0.0, -0.15) && f.has_corner(6.0, -0.15));
    f.m.move_elements(&[Target::Wall(f.walls[0])], (0.0, -1.0))
        .unwrap();
    assert!(f.has_corner(0.0, -1.15) && f.has_corner(6.0, -1.15));
    let l = f.m.boundary_links(f.host()).unwrap()[0];
    assert_eq!((l.link.face, l.state), (LinkFace::Right, LinkState::Linked));
    assert!((l.link.offset + 0.05).abs() < 1e-12);
}

#[test]
fn deleted_source_marks_edge_yellow() {
    let mut f = fx();
    f.m.delete_wall(f.walls[1]).unwrap();
    let st = f.states();
    assert_eq!(st[1], (1, LinkState::SourceLost));
    assert!(st
        .iter()
        .filter(|s| s.0 != 1)
        .all(|s| s.1 == LinkState::Linked));
    // the edge keeps its last place and is a plan warning on its level only
    assert!(f.has_corner(6.0, 0.0) && f.has_corner(6.0, 4.0));
    let w = f.m.boundary_warnings(f.lv).unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!((w[0].edge, w[0].state), (1, LinkState::SourceLost));
    assert!(near(w[0].a, 6.0, 0.0) && near(w[0].b, 6.0, 4.0));
    assert!(f.m.boundary_warnings(f.lv + 1).unwrap().is_empty());
    f.m.undo().unwrap();
    assert!(f.states().iter().all(|s| s.1 == LinkState::Linked));

    // lost again, then re-picked from a new wall: the edge moves onto it and follows it
    f.m.delete_wall(f.walls[1]).unwrap();
    let w = wall(&mut f.m, f.lv, f.wt, (8.0, -1.0), (8.0, 5.0));
    f.m.relink_boundary_edge(
        f.host(),
        EdgeLink {
            edge: 1,
            wall: w,
            face: LinkFace::Axis,
            offset: 0.0,
        },
    )
    .unwrap();
    assert!(f.has_corner(8.0, 0.0) && f.has_corner(8.0, 4.0));
    assert_eq!(f.states()[1], (1, LinkState::Linked));
    f.m.undo().unwrap();
    assert_eq!(f.states()[1], (1, LinkState::SourceLost));
    assert!(f.has_corner(6.0, 0.0));

    // accepted: an ordinary free edge, nothing left to accept
    assert_eq!(f.m.accept_lost_edges(f.host()).unwrap(), 1);
    assert_eq!(f.states().len(), 3);
    assert!(f.m.accept_lost_edges(f.host()).is_err());
}

#[test]
fn trim_releases_only_that_edge() {
    let mut f = fx();
    f.m.trim_boundary_edge(f.host(), 0, 1, (6.0, 0.5)).unwrap();
    let st = f.states();
    assert_eq!(st.len(), 3);
    assert!(st.iter().all(|s| s.0 != 0 && s.1 == LinkState::Linked));
    assert!(f.has_corner(6.0, 0.5));
    // the free edge keeps its line, the linked neighbour still follows its wall
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0))
        .unwrap();
    let (a, b) = f.edge(0);
    assert!(near(a, 0.0, 0.0) && near(b, 7.0, 0.5 * 7.0 / 6.0), "{b:?}");
    assert!(f.has_corner(7.0, 4.0));
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!(f.states().len(), 4);
    assert!(f.has_corner(6.0, 0.0));
}

#[test]
fn edge_moved_off_its_wall_in_sketch_is_released_alone() {
    let mut f = fx();
    let mut sk = square();
    sk.curves[3] = SketchCurve::Line {
        a: v2(-0.5, 4.0),
        b: v2(-0.5, 0.0),
    };
    sk.curves[2] = SketchCurve::Line {
        a: v2(6.0, 4.0),
        b: v2(-0.5, 4.0),
    };
    sk.curves[0] = SketchCurve::Line {
        a: v2(-0.5, 0.0),
        b: v2(6.0, 0.0),
    };
    let released = f.m.finish_linked_sketch(f.host(), &sk, &[]).unwrap();
    assert_eq!(released, 1);
    let st = f.states();
    assert_eq!(
        st.iter().map(|s| s.0).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    // plain «Done» (no new picks) keeps the existing links too
    f.m.finish_sketch(f.host(), &sk).unwrap();
    assert_eq!(f.states().len(), 3);
    // «Unlink» while sketching: only the named edge goes, in the same «Done»
    let n = f.m.finish_sketch_links(f.host(), &sk, &[], &[2]).unwrap();
    assert_eq!(n, 1);
    assert_eq!(f.states().iter().map(|s| s.0).collect::<Vec<_>>(), vec![0, 1]);
    f.m.undo().unwrap();
    assert_eq!(f.states().len(), 3);
}

#[test]
fn unlink_detaches_and_wall_move_leaves_edge() {
    let mut f = fx();
    assert_eq!(f.m.unlink_boundary_edges(f.host(), &[1]).unwrap(), 1);
    assert!(f.m.unlink_boundary_edges(f.host(), &[1]).is_err());
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0))
        .unwrap();
    assert!(f.has_corner(6.0, 0.0) && !f.has_corner(7.0, 0.0));
    assert_eq!(f.m.unlink_boundary_edges(f.host(), &[]).unwrap(), 3);
    assert!(f.states().is_empty());
}

#[test]
fn deleted_host_drops_links_and_undo_returns_them() {
    let mut f = fx();
    f.m.delete_slab(f.slab).unwrap();
    let n: i64 = f
        .m
        .sql()
        .query_row("SELECT count(*) FROM boundary_link", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    f.m.undo().unwrap();
    assert_eq!(f.states().len(), 4);
}

#[test]
fn rebuild_is_pure_and_refuses_flips() {
    let sk = square();
    let mut lines = vec![None; 4];
    lines[1] = Some((v2(9.0, 0.0), v2(0.0, 1.0)));
    let out = rebuild(&sk, &lines).unwrap();
    assert_eq!(
        out.curves[0],
        SketchCurve::Line {
            a: v2(0.0, 0.0),
            b: v2(9.0, 0.0)
        }
    );
    // the linked edge crosses its free neighbour's far end: refused, nothing half-moved
    lines[1] = Some((v2(-1.0, 0.0), v2(0.0, 1.0)));
    assert!(rebuild(&sk, &lines).is_none());
    // no links: unchanged
    assert_eq!(rebuild(&sk, &[None; 4]).unwrap().curves, sk.curves);
}

/// The sketch's corners are the floor's corners, in any order.
fn in_step(m: &Model, slab: i64) -> bool {
    let sk = m.sketch_of(SketchHost::Slab(slab)).unwrap().unwrap();
    let outer = m.slab_rings(slab).unwrap().remove(0);
    sk.curves.len() == outer.len() && sk.curves.iter().all(|c| outer.iter().any(|p| near(c.start(), p.0, p.1)))
}

fn drawn_floor(f: &mut Fx) -> i64 {
    let st = f.m.add_slab_type("g", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-0.1, -0.1), (6.1, -0.1), (6.1, 4.1), (-0.1, 4.1)];
    let id = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    assert_eq!(f.m.link_edges_on_walls(SketchHost::Slab(id)).unwrap(), 4);
    id
}

#[test]
fn a_roof_is_not_bound_so_its_form_stays() {
    let mut f = fx();
    let st = f.m.add_slab_type("g", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-0.1, -0.1), (6.1, -0.1), (6.1, 4.1), (-0.1, 4.1)];
    let pitched = crate::RoofKind::Footprint { ring, slopes: vec![Some(20.0), None, Some(20.0), None], mansard: None };
    let extruded = crate::RoofKind::Extrusion { a: (0.0, 0.0), b: (6.0, 0.0), profile: vec![(0.0, 0.0), (3.0, 1.0), (6.0, 0.0)], depth: 4.0 };
    for kind in [pitched, extruded] {
        let spec = crate::RoofSpec { level: f.lv, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind };
        let roof = f.m.add_roof(&spec).unwrap();
        assert_eq!(f.m.link_edges_on_walls(SketchHost::Roof(roof)).unwrap(), 0);
        assert!(f.m.boundary_links(SketchHost::Roof(roof)).unwrap().is_empty());
        assert!(f.m.sketch_of(SketchHost::Roof(roof)).unwrap().is_none());
    }
}

#[test]
fn a_floor_moved_off_its_walls_is_released_and_said() {
    let mut f = fx();
    let id = drawn_floor(&mut f);
    f.m.move_elements(&[Target::Slab(id)], (0.0, 10.0)).unwrap();
    let st = f.m.boundary_links(SketchHost::Slab(id)).unwrap();
    assert!(st.iter().all(|e| e.state != LinkState::Linked), "{st:?}");
    assert_eq!(f.m.boundary_warnings(f.lv).unwrap().len(), 4);
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    let outer = f.m.slab_rings(id).unwrap().remove(0);
    assert!(outer.iter().all(|p| p.1 > 9.0 && p.0 < 6.2), "{outer:?}");
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert!(f.m.boundary_links(SketchHost::Slab(id)).unwrap().iter().all(|e| e.state == LinkState::Linked));
}

#[test]
fn a_dragged_corner_and_a_hole_keep_the_other_edges_bound() {
    let mut f = fx();
    let id = drawn_floor(&mut f);
    // a corner dragged off both its walls, and a hole
    let outer = vec![(-0.1, -0.1), (6.1, -0.1), (5.0, 5.0), (-0.1, 4.1)];
    let hole = vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)];
    f.m.set_slab_boundary(id, &outer, &[hole]).unwrap();
    let released = f.m.boundary_links(SketchHost::Slab(id)).unwrap().iter().filter(|e| e.state != LinkState::Linked).count();
    assert_eq!(released, 2);
    f.m.move_elements(&[Target::Wall(f.walls[3])], (-1.0, 0.0)).unwrap();
    let rings = f.m.slab_rings(id).unwrap();
    assert_eq!(rings.len(), 2, "{rings:?}");
    assert!(rings[0].iter().any(|p| (p.0 - 5.0).abs() < 1e-9 && (p.1 - 5.0).abs() < 1e-9), "{rings:?}");
    assert_eq!(rings[0].iter().filter(|p| (p.0 + 1.1).abs() < 1e-9).count(), 2, "{rings:?}");
}

#[test]
fn the_sketch_goes_with_the_floor() {
    let mut f = fx();
    let st = f.m.add_slab_type("g", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(20.0, 0.0), (23.0, 0.0), (23.0, 2.0), (20.0, 2.0)];
    let id = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer: ring.clone(), holes: vec![] }).unwrap();
    let c: Vec<V2> = ring.iter().map(|p| v2(p.0, p.1)).collect();
    let sk = Sketch { curves: (0..4).map(|k| SketchCurve::Line { a: c[k], b: c[(k + 1) % 4] }).collect() };
    f.m.finish_sketch(SketchHost::Slab(id), &sk).unwrap();
    let t = [Target::Slab(id)];
    f.m.move_elements(&t, (1.0, 2.0)).unwrap();
    assert!(in_step(&f.m, id), "move");
    f.m.rotate_elements(&t, (0.0, 0.0), 0.7, false).unwrap();
    assert!(in_step(&f.m, id), "rotate");
    f.m.mirror_elements(&t, (0.0, 0.0), (1.0, 1.0), false).unwrap();
    assert!(in_step(&f.m, id), "mirror");
    let copy = f.m.copy_elements(&t, &[(10.0, 0.0)]).unwrap();
    let Target::Slab(n) = copy[0] else { panic!("{copy:?}") };
    assert!(in_step(&f.m, id) && in_step(&f.m, n), "copy");
    f.m.undo().unwrap();
    assert!(f.m.sketch_of(SketchHost::Slab(n)).unwrap().is_none() && in_step(&f.m, id), "undo of the copy");
    for _ in 0..3 {
        f.m.undo().unwrap();
        assert!(in_step(&f.m, id), "undo");
    }
    assert_eq!(f.m.sketch_of(SketchHost::Slab(id)).unwrap().unwrap().curves, sk.curves);
}

#[test]
fn walls_and_a_picked_floor_moved_together_stay_bound() {
    let mut f = fx();
    let mut all: Vec<Target> = f.walls.iter().map(|&w| Target::Wall(w)).collect();
    all.push(Target::Slab(f.slab));
    f.m.move_elements(&all, (6.0, 0.0)).unwrap();
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    assert!(f.states().iter().all(|s| s.1 == LinkState::Linked));
    assert!(f.has_corner(13.0, 0.0) && f.has_corner(6.0, 4.0));
    assert!(in_step(&f.m, f.slab));
}

#[test]
fn a_floor_moved_with_a_wall_it_does_not_follow_stays_where_it_was_put() {
    // a floor picked from walls, one drawn along them, one with an arc in its sketch
    for form in 0..3 {
        let mut f = fx();
        if form == 1 {
            f.slab = drawn_floor(&mut f);
        } else if form == 2 {
            let mut sk = square();
            sk.curves[2] = SketchCurve::Arc { c: v2(3.0, 4.0), r: 3.0, a0: 0.0, sweep: std::f64::consts::PI };
            f.m.finish_sketch(f.host(), &sk).unwrap();
        }
        let far = wall(&mut f.m, f.lv, f.wt, (20.0, 0.0), (25.0, 0.0));
        let was = f.m.slab_rings(f.slab).unwrap();
        let put: Vec<(f64, f64)> = was[0].iter().map(|p| (p.0 + 1.5, p.1 + 10.0)).collect();
        let at = |f: &Fx, want: &[(f64, f64)]| {
            let now = f.m.slab_rings(f.slab).unwrap().remove(0);
            let same = now.len() == want.len() && now.iter().zip(want).all(|(p, q)| near(v2(p.0, p.1), q.0, q.1));
            assert!(same, "form {form}: {now:?}, want {want:?}");
        };
        f.m.move_elements(&[Target::Slab(f.slab), Target::Wall(far)], (1.5, 10.0)).unwrap();
        at(&f, &put);
        assert!(f.states().iter().all(|s| s.1 != LinkState::Linked), "form {form}: {:?}", f.states());
        // its old wall moves later: the floor stays
        f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
        at(&f, &put);
        f.m.undo().unwrap();
        f.m.undo().unwrap();
        at(&f, &was[0]);
        assert!(f.states().iter().all(|s| s.1 == LinkState::Linked), "form {form}: {:?}", f.states());
    }
}

#[test]
fn a_floor_moved_with_some_of_its_walls_keeps_those_and_others_still_follow() {
    let mut f = fx();
    let other = drawn_floor(&mut f);
    f.m.move_elements(&[Target::Slab(f.slab), Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    // moved along two walls and with a third: only the edge on the fourth is off its wall
    assert!(f.has_corner(1.0, 0.0) && f.has_corner(7.0, 4.0));
    let st = f.states();
    assert_eq!(st.iter().filter(|s| s.1 == LinkState::Linked).map(|s| s.0).collect::<Vec<_>>(), vec![0, 1, 2], "{st:?}");
    // the floor that was not selected follows the wall
    let ring = f.m.slab_rings(other).unwrap().remove(0);
    assert_eq!(ring.iter().filter(|p| (p.0 - 7.1).abs() < 1e-9).count(), 2, "{ring:?}");
    assert_eq!(ring.iter().filter(|p| (p.0 + 0.1).abs() < 1e-9).count(), 2, "{ring:?}");
}

#[test]
fn a_floor_moved_past_a_wall_that_only_gave_an_end_is_released_from_it() {
    let mut f = fx();
    // the walls at both sides turn over: their edges are on their lines, but past their ends
    f.m.move_elements(&[Target::Slab(f.slab), Target::Wall(f.walls[0])], (0.0, 5.0)).unwrap();
    use LinkState::*;
    assert_eq!(f.states(), vec![(0, Linked), (1, Released), (2, Released), (3, Released)]);
    assert!(f.has_corner(0.0, 5.0) && f.has_corner(6.0, 9.0));
}

#[test]
fn done_without_a_change_keeps_a_link_whose_wall_slid_past_the_edge() {
    let mut f = fx();
    f.m.move_elements(&[Target::Wall(f.walls[1])], (0.0, 20.0)).unwrap();
    let was = f.states();
    assert_eq!(was[1], (1, LinkState::Linked));
    let sk = outline(&f);
    f.m.finish_sketch(f.host(), &sk).unwrap();
    assert_eq!(f.states(), was);
}

#[test]
fn a_floor_mirrored_onto_itself_keeps_every_edge_with_a_wall_that_stands_there() {
    let of = |f: &Fx| {
        let links = f.m.boundary_links(f.host()).unwrap();
        f.walls.iter().map(|w| links.iter().find(|e| e.link.wall == *w).map(|e| (e.link.edge, e.state))).collect::<Vec<_>>()
    };
    let on = |k| Some((k, LinkState::Linked));
    // alone: the vertices are those of before, the edges changed places
    let mut f = fx();
    f.m.mirror_elements(&[Target::Slab(f.slab)], (3.0, 2.0), (4.0, 2.0), false).unwrap();
    assert_eq!(of(&f), vec![on(2), on(1), on(0), on(3)]);
    // with one wall: the edge that went with it is not taken by the wall that stood there
    let mut f = fx();
    f.m.mirror_elements(&[Target::Slab(f.slab), Target::Wall(f.walls[3])], (3.0, 2.0), (3.0, 3.0), false).unwrap();
    assert_eq!(of(&f)[3], on(3));
    // the edge of wall 1 left it, and the one that lies there now is held by wall 3
    assert_eq!(of(&f)[1], Some((1, LinkState::Released)));
}

#[test]
fn a_stepped_floor_moved_by_one_step_gives_no_link_to_the_next_step() {
    let mut f = fx();
    let c = [(20.0, 0.0), (26.0, 0.0), (26.0, 2.0), (24.0, 2.0), (24.0, 4.0), (22.0, 4.0), (22.0, 6.0), (20.0, 6.0)];
    let sk = Sketch {
        curves: (0..8).map(|k| SketchCurve::Line { a: v2(c[k].0, c[k].1), b: v2(c[(k + 1) % 8].0, c[(k + 1) % 8].1) }).collect(),
    };
    let w = wall(&mut f.m, f.lv, f.wt, c[3], c[4]);
    f.m.finish_linked_sketch(f.host(), &sk, &[EdgeLink { edge: 3, wall: w, face: LinkFace::Axis, offset: 0.0 }]).unwrap();
    f.m.set_wall_bulge(w, 0.2).unwrap();
    let of_w = |f: &Fx| {
        let links = f.m.boundary_links(f.host()).unwrap();
        links.iter().filter(|e| e.link.wall == w).map(|e| (e.link.edge, e.state)).collect::<Vec<_>>()
    };
    assert_eq!(of_w(&f), vec![(3, LinkState::Blocked)]);
    f.m.move_elements(&[Target::Slab(f.slab)], (2.0, -2.0)).unwrap();
    assert_eq!(of_w(&f), vec![(3, LinkState::Released)]);
}

#[test]
fn nothing_is_read_before_an_operation_without_outlines() {
    let mut f = fx();
    f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
    let read = |op: &str| before_op(&f.m.db, op).map(|b| (b.outlines.len(), b.walls.len(), b.skipped)).unwrap();
    assert_eq!(read("anno_add"), (0, 0, true));
    assert_eq!(read("slab_boundary"), (1, 4, false));
}

/// The room with a corner added on its first edge, before the edge along the second wall.
const FIVE: [(f64, f64); 5] = [(0.0, 0.0), (3.0, -1.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];

fn add_corner(f: &mut Fx, in_sketch: bool) {
    if in_sketch {
        let c: Vec<V2> = FIVE.iter().map(|p| v2(p.0, p.1)).collect();
        let sk = Sketch { curves: (0..5).map(|k| SketchCurve::Line { a: c[k], b: c[(k + 1) % 5] }).collect() };
        f.m.finish_sketch(f.host(), &sk).unwrap();
    } else {
        f.m.set_slab_boundary(f.slab, &FIVE, &[]).unwrap();
    }
}

#[test]
fn a_wall_made_straight_again_finds_its_own_edge() {
    for in_sketch in [false, true] {
        let mut f = fx();
        f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
        assert_eq!(f.states()[1], (1, LinkState::Blocked));
        add_corner(&mut f, in_sketch);
        f.m.set_wall_bulge(f.walls[1], 0.0).unwrap();
        assert!(FIVE.iter().all(|p| f.has_corner(p.0, p.1)), "in sketch {in_sketch}: {:?}", f.m.slab_rings(f.slab));
        assert!(f.states().contains(&(2, LinkState::Linked)), "in sketch {in_sketch}: {:?}", f.states());
        f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
        assert!(f.has_corner(7.0, 4.0) && f.has_corner(3.0, -1.0), "in sketch {in_sketch}: {:?}", f.m.slab_rings(f.slab));
    }
}

#[test]
fn the_warning_of_a_deleted_wall_stays_on_its_edge() {
    for in_sketch in [false, true] {
        let mut f = fx();
        f.m.delete_wall(f.walls[1]).unwrap();
        add_corner(&mut f, in_sketch);
        let w = f.m.boundary_warnings(f.lv).unwrap();
        let lost: Vec<_> = w.iter().filter(|w| w.state == LinkState::SourceLost).collect();
        assert_eq!(lost.len(), 1, "in sketch {in_sketch}: {w:?}");
        assert!(near(lost[0].a, 6.0, 0.0) && near(lost[0].b, 6.0, 4.0), "in sketch {in_sketch}: {w:?}");
        f.m.undo().unwrap();
        assert_eq!(f.states()[1], (1, LinkState::SourceLost));
    }
}

#[test]
fn an_edge_of_an_arc_wall_moved_away_does_not_come_back_with_a_straight_wall() {
    for by in [(1.5, 10.0), (0.0, 10.0)] {
        let mut f = fx();
        f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
        assert_eq!(f.states()[1], (1, LinkState::Blocked));
        f.m.move_elements(&[Target::Slab(f.slab)], by).unwrap();
        let put = f.m.slab_rings(f.slab).unwrap();
        f.m.set_wall_bulge(f.walls[1], 0.0).unwrap();
        assert_eq!(f.m.slab_rings(f.slab).unwrap(), put, "{by:?}");
        f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
        assert_eq!(f.m.slab_rings(f.slab).unwrap(), put, "{by:?}");
        for _ in 0..3 {
            f.m.undo().unwrap();
        }
        assert!(f.has_corner(6.0, 0.0) && f.has_corner(6.0, 4.0), "{by:?}");
        assert_eq!(f.states()[1], (1, LinkState::Blocked), "{by:?}");
    }
}

#[test]
fn a_blocked_floor_moved_away_does_not_jump_back() {
    // 4 m is the depth of the room: one edge lands where another one was
    for up in [10.0, 4.0] {
        let mut f = fx();
        // past the opposite wall: the outline would turn over, so the floor stays
        f.m.set_wall_axis(f.walls[1], (-1.0, 0.0), (-1.0, 4.0)).unwrap();
        assert!(f.states().iter().all(|s| s.1 == LinkState::Blocked), "{:?}", f.states());
        f.m.move_elements(&[Target::Slab(f.slab)], (0.0, up)).unwrap();
        let put = f.m.slab_rings(f.slab).unwrap();
        f.m.set_wall_axis(f.walls[1], C[1], C[2]).unwrap();
        assert_eq!(f.m.slab_rings(f.slab).unwrap(), put, "{up}");
    }
}

#[test]
fn an_arc_wall_and_its_floor_moved_together_stay_bound() {
    let mut f = fx();
    f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
    let mut all: Vec<Target> = f.walls.iter().map(|&w| Target::Wall(w)).collect();
    all.push(Target::Slab(f.slab));
    f.m.move_elements(&all, (1.5, 10.0)).unwrap();
    assert_eq!(f.states()[1], (1, LinkState::Blocked));
    f.m.set_wall_bulge(f.walls[1], 0.0).unwrap();
    f.m.move_elements(&[Target::Wall(f.walls[1])], (1.0, 0.0)).unwrap();
    assert!(f.has_corner(8.5, 10.0) && f.has_corner(8.5, 14.0), "{:?}", f.m.slab_rings(f.slab));
}

#[test]
fn a_sketch_drawn_away_along_a_wall_counts_its_released_edges() {
    let mut f = fx();
    // 10 m up along the walls on the sides: still on their lines, no longer beside them
    let up: Vec<V2> = C.iter().map(|p| v2(p.0, p.1 + 10.0)).collect();
    let sk = Sketch { curves: (0..4).map(|k| SketchCurve::Line { a: up[k], b: up[(k + 1) % 4] }).collect() };
    assert_eq!(f.m.finish_linked_sketch(f.host(), &sk, &[]).unwrap(), 4);
    assert!(f.states().iter().all(|s| s.1 != LinkState::Linked), "{:?}", f.states());
}

#[test]
fn an_unreadable_sketch_does_not_refuse_other_work() {
    let mut f = fx();
    f.m.delete_wall(f.walls[1]).unwrap();
    f.m.db.execute("UPDATE sketch SET data='?' WHERE host_kind='slab' AND host=?1", [f.slab]).unwrap();
    f.m.add_level("L2", 3.0).unwrap();
}

#[test]
fn an_arc_wall_and_its_floor_mirrored_together_stay_bound() {
    let mut f = fx();
    f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
    // the edge along the arc wall is no longer centred on it
    f.m.set_wall_axis(f.walls[2], (6.0, 3.0), (0.0, 3.0)).unwrap();
    assert!(f.has_corner(6.0, 3.0));
    let mut all: Vec<Target> = f.walls.iter().map(|&w| Target::Wall(w)).collect();
    all.push(Target::Slab(f.slab));
    f.m.mirror_elements(&all, (10.0, 0.0), (10.0, 1.0), false).unwrap();
    let st = f.m.boundary_links(f.host()).unwrap();
    let e = st.iter().find(|e| e.link.wall == f.walls[1]).unwrap();
    assert_eq!(e.state, LinkState::Blocked, "{st:?}");
}

#[test]
fn a_released_edge_stays_free_after_done_without_a_change() {
    let mut f = fx();
    f.m.set_wall_bulge(f.walls[1], 0.2).unwrap();
    f.m.move_elements(&[Target::Slab(f.slab)], (1.5, 10.0)).unwrap();
    let put = f.m.slab_rings(f.slab).unwrap();
    let sk = f.m.sketch_of(f.host()).unwrap().unwrap();
    f.m.finish_sketch(f.host(), &sk).unwrap();
    f.m.set_wall_bulge(f.walls[1], 0.0).unwrap();
    assert_eq!(f.m.slab_rings(f.slab).unwrap(), put);
}

#[test]
fn done_without_a_change_keeps_an_edge_that_cannot_follow() {
    let mut f = fx();
    f.m.set_wall_axis(f.walls[1], (-1.0, 0.0), (-1.0, 4.0)).unwrap();
    let sk = f.m.sketch_of(f.host()).unwrap().unwrap();
    f.m.finish_sketch(f.host(), &sk).unwrap();
    assert!(f.states().contains(&(1, LinkState::Blocked)), "{:?}", f.states());
    f.m.set_wall_axis(f.walls[1], (7.0, 0.0), (7.0, 4.0)).unwrap();
    assert!(f.has_corner(7.0, 0.0) && f.has_corner(7.0, 4.0));
}

#[test]
fn a_wall_turned_parallel_to_its_neighbour_does_not_tear_the_floor() {
    let mut f = fx();
    let was = f.m.slab_rings(f.slab).unwrap();
    f.m.set_wall_axis(f.walls[1], (0.0, 1.0), (6.0, 1.0)).unwrap();
    assert_eq!(f.m.slab_rings(f.slab).unwrap(), was);
    assert!(f.states().iter().all(|s| s.1 == LinkState::Blocked), "{:?}", f.states());
}

#[test]
fn only_a_move_by_hand_releases_and_nothing_links_a_released_edge() {
    use LinkState::*;
    for s in [Linked, SourceLost, Blocked, Released] {
        for e in [Event::OnWall, Event::NoLine, Event::Refused, Event::WallGone, Event::MovedOff] {
            assert_eq!(next(s, e) == Released, s == Released || e == Event::MovedOff, "{s:?} {e:?}");
        }
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn of<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

/// What an operation takes along.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Who {
    Floor,
    Wall(usize),
    All,
    /// The floor and one wall.
    With(usize),
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Move(Who, (f64, f64)),
    Turn(Who, (f64, f64), f64),
    Mirror(Who, (f64, f64), (f64, f64)),
    Bulge(usize, f64),
    /// The wall is put across the room, past the opposite one.
    Across(usize),
    Done,
}

impl Step {
    fn any(r: &mut Rng) -> Step {
        let w = r.below(4);
        let who = r.of(&[Who::Floor, Who::Wall(w), Who::Wall(w), Who::All, Who::With(w)]);
        // also by the width and the depth of the room: one edge lands where another one was
        let by = r.of(&[(1.0, 0.0), (0.0, -1.0), (1.5, 10.0), (0.0, 10.0), (-6.0, 0.0), (0.0, 4.0), (-0.5, 0.75)]);
        let at = r.of(&[(0.0, 0.0), (3.0, 2.0), (10.0, 0.0), (6.0, 4.0)]);
        match r.below(12) {
            0..=3 => Step::Move(who, by),
            4 => Step::Turn(who, at, r.of(&[std::f64::consts::PI, std::f64::consts::FRAC_PI_2, 0.3])),
            5 | 6 => Step::Mirror(who, at, r.of(&[(0.0, 1.0), (1.0, 0.0), (1.0, 1.0)])),
            7 | 8 => Step::Bulge(w, r.of(&[0.2, 0.2, 0.0])),
            9 => Step::Across(w),
            _ => Step::Done,
        }
    }

    fn who(self) -> Who {
        match self {
            Step::Move(w, _) | Step::Turn(w, ..) | Step::Mirror(w, ..) => w,
            Step::Bulge(w, _) | Step::Across(w) => Who::Wall(w),
            // nothing moves
            Step::Done => Who::All,
        }
    }

    /// Where the step puts a point of what it takes along.
    fn put(self, p: V2) -> V2 {
        match self {
            Step::Move(_, d) => p + v2(d.0, d.1),
            Step::Turn(_, c, a) => {
                let (c, (s, k)) = (v2(c.0, c.1), a.sin_cos());
                let q = p - c;
                c + v2(q.x * k - q.y * s, q.x * s + q.y * k)
            }
            Step::Mirror(_, a, d) => {
                let (a, d) = (v2(a.0, a.1), v2(d.0, d.1));
                let on = a + d * ((p - a).dot(d) / d.dot(d));
                on + (on - p)
            }
            _ => p,
        }
    }

    fn run(self, f: &mut Fx) -> Result<(), Error> {
        let of = |f: &Fx, w: Who| -> Vec<Target> {
            let floor = Target::Slab(f.slab);
            match w {
                Who::Floor => vec![floor],
                Who::Wall(k) => vec![Target::Wall(f.walls[k])],
                Who::With(k) => vec![floor, Target::Wall(f.walls[k])],
                Who::All => f.walls.iter().map(|&w| Target::Wall(w)).chain([floor]).collect(),
            }
        };
        match self {
            Step::Move(w, d) => {
                let t = of(f, w);
                f.m.move_elements(&t, d).map(|_| ())
            }
            Step::Turn(w, c, a) => {
                let t = of(f, w);
                f.m.rotate_elements(&t, c, a, false).map(|_| ())
            }
            Step::Mirror(w, a, d) => {
                let t = of(f, w);
                f.m.mirror_elements(&t, a, (a.0 + d.0, a.1 + d.1), false).map(|_| ())
            }
            Step::Bulge(k, b) => f.m.set_wall_bulge(f.walls[k], b),
            Step::Across(k) => {
                let (a, b) = wall_ends(&f.m.db, f.walls[k])?.unwrap();
                let (o, _) = wall_ends(&f.m.db, f.walls[(k + 2) % 4])?.unwrap();
                let d = (o - a) * 1.25;
                f.m.set_wall_axis(f.walls[k], (a.x + d.x, a.y + d.y), (b.x + d.x, b.y + d.y))
            }
            Step::Done => {
                let sk = outline(f);
                f.m.finish_sketch(f.host(), &sk)
            }
        }
    }
}

fn outline(f: &Fx) -> Sketch {
    outline_of(&f.m.db, "slab", f.slab).unwrap()
}

/// Everything the steps write, to the last digit.
fn whole(f: &Fx) -> String {
    let mut out = String::new();
    for sql in [
        "SELECT id, ax, ay, bx, by, bulge, axis_kind FROM wall ORDER BY id",
        "SELECT slab, ring, idx, x, y FROM slab_vertex ORDER BY slab, ring, idx",
        "SELECT host_kind, host, data FROM sketch ORDER BY host_kind, host",
        "SELECT * FROM boundary_link ORDER BY host_kind, host, edge",
    ] {
        let mut st = f.m.db.prepare(sql).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                out += &format!("{:?} ", r.get::<_, Value>(i).unwrap());
            }
            out.push('\n');
        }
    }
    out
}

fn steps_kept(f: &Fx) -> i64 {
    f.m.db.query_row("SELECT count(*) FROM op", [], |r| r.get(0)).unwrap()
}

/// Links by wall; a link that is not there any more is as free as a released one.
fn bound(f: &Fx) -> HashMap<i64, LinkedEdge> {
    let host = SketchHost::Slab(f.slab);
    let links = f.m.boundary_links(host).unwrap();
    links.into_iter().filter(|e| e.state != LinkState::Released).map(|e| (e.link.wall, e)).collect()
}

fn straight(sk: &Sketch, k: usize) -> (V2, V2) {
    match sk.curves[k] {
        SketchCurve::Line { a, b } => (a, b),
        _ => panic!("edge {k} is not straight"),
    }
}

fn line_of((a, b): (V2, V2)) -> (V2, V2) {
    (a, (b - a) * (1.0 / (b - a).len()))
}

fn near_line(p: V2, (o, u): (V2, V2)) -> bool {
    (p - o).cross(u).abs() < 1e-5
}

/// The rules of the state table after one step.
fn check(f: &Fx, step: Step, had: (&Sketch, &[LinkedEdge], &HashMap<i64, LinkedEdge>), said: &str) {
    let (old, links, was) = had;
    let sk = outline(f);
    let rings = f.m.slab_rings(f.slab).unwrap();
    assert_eq!(rings[0].len(), sk.curves.len(), "{said}");
    assert!(sk.curves.iter().all(|c| rings[0].iter().any(|p| (c.start() - v2(p.0, p.1)).len() < 1e-6)), "the sketch left its floor: {said}");
    let now = bound(f);
    for w in now.keys() {
        assert!(was.contains_key(w), "wall {w}: a released edge came back: {said}");
    }
    for w in was.keys().filter(|w| !now.contains_key(w)) {
        let k = f.walls.iter().position(|x| x == w).unwrap();
        let by_hand = match step.who() {
            Who::Floor => true,
            Who::With(m) => m != k,
            _ => false,
        };
        assert!(by_hand, "wall {k}: released, but not by hand: {said}");
    }
    for e in now.values().filter(|e| e.state == LinkState::Linked) {
        let Src::Line(p, u) = wall_line(&f.m.db, e.link.wall, e.link.face, e.link.offset).unwrap() else {
            panic!("linked to a wall without a line: {said}");
        };
        let (a, b) = straight(&sk, e.link.edge);
        assert!(near_line(a, (p, u)) && near_line(b, (p, u)), "edge {} is linked but off its wall: {said}", e.link.edge);
    }
    // a floor that went without a wall is linked to it only where the wall stands
    if links.iter().all(|e| e.state == LinkState::Linked) && matches!(step.who(), Who::Floor | Who::With(_)) {
        for (w, e) in now.iter().filter(|(_, e)| e.state == LinkState::Linked) {
            if matches!(step.who(), Who::With(m) if f.walls[m] == *w) {
                continue;
            }
            let Src::Line(p, u) = wall_line(&f.m.db, *w, e.link.face, e.link.offset).unwrap() else { continue };
            let (a, b) = wall_ends(&f.m.db, *w).unwrap().unwrap();
            assert!(beside(sk.curves.get(e.link.edge), (p, u), (b - a).len()), "linked to wall {w} past its end: {said}");
        }
    }
    let floor_moves = !matches!(step.who(), Who::Wall(_));
    let after = f.m.boundary_links(f.host()).unwrap();
    for e in links.iter().filter(|e| e.state == LinkState::Released) {
        let Some(n) = after.iter().find(|n| n.link.wall == e.link.wall) else { continue };
        let (a, b) = straight(old, e.link.edge);
        let (p, q) = straight(&sk, n.link.edge);
        let lies = |l: (V2, V2)| near_line(p, line_of(l)) && near_line(q, line_of(l));
        let went = floor_moves && lies((step.put(a), step.put(b)));
        // a floor turned onto itself keeps the number at the place
        let same = step.who() != Who::All && lies((a, b));
        assert!(went || same, "the released edge {} was moved: {said}", e.link.edge);
    }
}

/// One chain of steps. After every step the rules of the table hold, a refused step changes
/// nothing, undo gives exactly the state before and the step repeated the state after. Returns
/// how often it mirrored a blocked edge with everything and pressed Done over a released one.
fn chain(seed: u64) -> (usize, usize) {
    let mut hit = (0, 0);
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut f = fx();
    if seed % 3 == 0 {
        // without a sketch, to the outer faces
        f.slab = drawn_floor(&mut f);
    } else if seed % 5 == 1 {
        // five corners, one edge off its wall
        add_corner(&mut f, seed % 2 == 0);
    }
    let mut said = format!("seed {seed}");
    for _ in 0..12 {
        let step = Step::any(&mut r);
        said += &format!("; {step:?}");
        let (before, kept) = (whole(&f), steps_kept(&f));
        let old = outline(&f);
        let links = f.m.boundary_links(f.host()).unwrap();
        let was = bound(&f);
        if let Err(e) = step.run(&mut f) {
            said += &format!(" refused: {e:?}");
            assert_eq!(whole(&f), before, "a refused step left something: {said}");
            continue;
        }
        check(&f, step, (&old, &links, &was), &said);
        hit.0 += usize::from(matches!(step, Step::Mirror(Who::All, ..)) && was.values().any(|e| e.state == LinkState::Blocked));
        hit.1 += usize::from(matches!(step, Step::Done) && links.iter().any(|e| e.state == LinkState::Released));
        let after = whole(&f);
        while steps_kept(&f) > kept {
            f.m.undo().unwrap();
        }
        assert_eq!(whole(&f), before, "undo: {said}");
        // sometimes the chain goes on from the undone state
        if r.below(6) == 0 {
            said += " undone";
            continue;
        }
        step.run(&mut f).unwrap();
        assert_eq!(whole(&f), after, "done again: {said}");
    }
    hit
}

#[test]
fn any_order_of_moves_keeps_the_rules_of_the_links() {
    let mut hit = (0, 0);
    let mut failed = vec![];
    // every chain is run, so that one fault does not hide another
    for seed in 1..=120u64 {
        match std::panic::catch_unwind(|| chain(seed)) {
            Ok(h) => hit = (hit.0 + h.0, hit.1 + h.1),
            Err(_) => failed.push(seed),
        }
    }
    assert!(failed.is_empty(), "chains that broke a rule: {failed:?}");
    // the chains must reach the cases they are for
    assert!(hit.0 >= 10 && hit.1 >= 10, "{hit:?}");
}
