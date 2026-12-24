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
