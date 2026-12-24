// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bodies, meshes, refusals, cancel and the thread count.

use super::body::BodyFault;
use super::delaunay::{hash, Delaunay};
use super::mesher::{mesh, Density};
use super::quad::Mesh;
use super::shapes::*;
use super::study::range;
use super::v3::*;
use super::*;

fn steel(body: &Body) -> Task<'_> {
    Task {
        body,
        hold: vec![],
        loads: vec![],
        e: Some(200e3),
        nu: Some(0.3),
        density: None,
        yield_stress: Some(235.0),
        h: None,
        meshes: 2,
        limits: Limits { threads: 2, memory: 1 << 30 },
    }
}

fn made(b: &Body, h: f64) -> Mesh {
    let c = mesh(b, Density::new(h), 100_000, &mut Ctl::default()).expect("a mesh");
    Mesh::curved(b, &c)
}

#[test]
fn delaunay_cells_fill_the_hull_and_hold_no_point_inside() {
    let mut x: Vec<P3> = vec![];
    // a grid is the worst case: every sphere through a brick has eight points on it
    for i in 0..5u32 {
        for j in 0..5 {
            for k in 0..5 {
                x.push([f64::from(i), f64::from(j), f64::from(k)]);
            }
        }
    }
    for i in 0..60 {
        x.push([1, 2, 3].map(|k| f64::from(hash(97 * i + k) % 4000) / 1000.0));
    }
    let t = Delaunay::build(&x, |_| Ok::<(), ()>(())).expect("runs").expect("cells");
    let vol: f64 = t.iter().map(|t| vol6(x[t[0]], x[t[1]], x[t[2]], x[t[3]]) / 6.0).sum();
    assert!((vol - 64.0).abs() < 1e-3, "{vol}");
    for t in &t {
        let p = t.map(|v| x[v]);
        if vol6(p[0], p[1], p[2], p[3]) < 1e-3 {
            continue;
        }
        let (a, u, v, w) = (p[0], sub(p[1], p[0]), sub(p[2], p[0]), sub(p[3], p[0]));
        let k = 0.5 / dot(u, cross(v, w));
        let c = add(
            mul(cross(v, w), k * dot(u, u)),
            add(mul(cross(w, u), k * dot(v, v)), mul(cross(u, v), k * dot(w, w))),
        );
        let near = x.iter().map(|&q| dist(q, add(a, c))).fold(f64::INFINITY, f64::min);
        assert!(near > len(c) - 1e-3, "a point {near} from the centre, radius {}", len(c));
    }
}

#[test]
fn faces_edges_and_corners_of_a_drilled_plate() {
    let b = prism(&rect(-50.0, -25.0, 50.0, 25.0), Some(&circle(5.0, 48)), 5.0);
    assert_eq!((b.faces, b.curves.len(), b.corners.len()), (7, 14, 8));
    assert_eq!(b.curves.iter().filter(|c| c.closed).count(), 2);
    assert!(b.curves.iter().all(|c| !c.hollow));
    // points on the hole lie on the circle, not on its chords
    let f = b.face_at([5.0, 0.0, 2.5]).0;
    for i in 0..40 {
        let a = 0.157 * f64::from(i);
        let (p, n) = b.project([5.0 * a.cos(), 5.0 * a.sin(), 2.0], f).expect("a point");
        assert!((p[0].hypot(p[1]) - 5.0).abs() < 1e-4, "{p:?}");
        assert!((n[0] * a.cos() + n[1] * a.sin() + 1.0).abs() < 1e-4, "{n:?}");
    }
    let l = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 8.0], [8.0, 8.0], [8.0, 40.0], [0.0, 40.0]];
    assert_eq!(prism(&l, None, 15.0).curves.iter().filter(|c| c.hollow).count(), 1);
}

#[test]
fn meshes_keep_the_volume_the_faces_and_good_shapes() {
    let l = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 8.0], [8.0, 8.0], [8.0, 40.0], [0.0, 40.0]];
    let pi = std::f64::consts::PI;
    for (name, b, h, volume) in [
        ("box", prism(&rect(0.0, 0.0, 60.0, 12.0), None, 6.0), 3.0, 4320.0),
        ("angle", prism(&l, None, 15.0), 5.0, 576.0 * 15.0),
        ("rod", prism(&circle(5.0, 48), None, 40.0), 3.0, pi * 25.0 * 40.0),
        ("tube", prism(&circle(20.0, 64), Some(&circle(10.0, 48)), 10.0), 5.0, pi * 3000.0),
        (
            "thin plate",
            prism(&rect(0.0, 0.0, 100.0, 60.0), Some(&vec_at(&circle(8.0, 32), 30.0, 30.0)), 2.0),
            10.0,
            (6000.0 - pi * 64.0) * 2.0,
        ),
    ] {
        let m = made(&b, h);
        assert_eq!(m.pieces(), 1, "{name}");
        assert!((m.volume() / volume - 1.0).abs() < 1e-3, "{name}: {} of {volume}", m.volume());
        assert!(m.min_quality > 0.1, "{name}: quality {}", m.min_quality);
        for f in 0..b.faces {
            let (a, want) = (load::centre(&m, f).0, b.face_area(f));
            assert!((a / want - 1.0).abs() < 0.01, "{name}: face {f} has {a}, wanted {want}");
        }
    }
}

fn vec_at(o: &Outline, x: f64, y: f64) -> Outline {
    o.iter().map(|p| [p[0] + x, p[1] + y]).collect()
}

#[test]
fn broken_bodies_are_refused_with_the_reason() {
    let (x, t) = prism_tris(&rect(0.0, 0.0, 4.0, 3.0), None, 2.0);
    let open = Body::new(&x, &t[1..]).err();
    assert!(matches!(open, Some(BodyFault::Open { edges: 3, .. })), "{open:?}");
    let mut odd = t.clone();
    odd[2].swap(0, 1);
    assert!(matches!(Body::new(&x, &odd).err(), Some(BodyFault::Twisted { .. })));
    assert_eq!(Body::new(&x, &[]).err(), Some(BodyFault::Empty));
    let mut bad = x.clone();
    bad[0][1] = f64::NAN;
    assert_eq!(Body::new(&bad, &t).err(), Some(BodyFault::NotFinite));
    // inside out is only a matter of order and is put right
    let back: Vec<[usize; 3]> = t.iter().map(|t| [t[0], t[2], t[1]]).collect();
    let b = Body::new(&x, &back).expect("a body");
    assert!((b.volume - 24.0).abs() < 1e-9);
    assert!(
        dot(
            b.n[b.nearest_on([2.0, 1.5, 2.0], b.face_at([2.0, 1.5, 2.0]).0).expect("a side").0],
            [0.0, 0.0, 1.0]
        ) > 0.99
    );
}

#[test]
fn a_triangle_without_height_is_taken_up_by_its_neighbour() {
    let (mut x, mut t) = prism_tris(&rect(0.0, 0.0, 4.0, 3.0), None, 2.0);
    // a point on an edge that only one of its two triangles knows, closed by a flat triangle
    let c = t[0];
    x.push(lerp(x[c[0]], x[c[1]], 0.5));
    let m = x.len() - 1;
    t[0] = [c[0], m, c[2]];
    t.push([m, c[1], c[2]]);
    t.push([c[0], c[1], m]);
    let b = Body::new(&x, &t).expect("a body");
    assert_eq!(b.faces, 6);
    assert!(b.area.iter().all(|&a| a > 0.1), "{:?}", b.area);
    assert!((b.volume - 24.0).abs() < 1e-9);
}

#[test]
fn what_is_missing_is_asked_for_and_never_filled_in() {
    let b = prism(&rect(0.0, 0.0, 60.0, 12.0), None, 6.0);
    let (a, e) = (b.face_at([0.0, 6.0, 3.0]).0, b.face_at([60.0, 6.0, 3.0]).0);
    let mut t = steel(&b);
    let err = |t: &Task| study(t, &mut Ctl::default()).err();
    assert_eq!(err(&t), Some(SolidError::Missing(vec!["held face"])));
    t.hold = vec![Hold::fixed(a)];
    assert_eq!(err(&t), Some(SolidError::Missing(vec!["load"])));
    t.loads = vec![Load::Weight { g: [0.0, 0.0, -9.81] }];
    (t.e, t.yield_stress) = (None, None);
    let want = vec!["stiffness E", "yield stress", "density"];
    assert_eq!(err(&t), Some(SolidError::Missing(want)));
    t = steel(&b);
    t.hold = vec![Hold::fixed(a)];
    t.loads = vec![Load::Force { face: a, total: [1.0, 0.0, 0.0] }];
    assert_eq!(err(&t), Some(SolidError::Value("loaded face")));
    t.loads = vec![Load::Force { face: e, total: [1.0, 0.0, 0.0] }];
    t.nu = Some(0.5);
    assert_eq!(err(&t), Some(SolidError::Value("Poisson's ratio")));
    t.nu = Some(0.3);
    // held along x only: the part can still slide and turn about x
    t.hold = vec![Hold { face: a, axes: [true, false, false] }];
    assert_eq!(err(&t), Some(SolidError::NotHeld));
    t.hold = vec![Hold::fixed(a)];
    t.limits.memory = 40 << 20;
    t.h = Some(0.5);
    assert!(matches!(err(&t), Some(SolidError::TooFine { .. } | SolidError::Memory { .. })));
}

#[test]
fn two_bodies_in_one_part_are_named() {
    let (mut x, mut t) = prism_tris(&rect(0.0, 0.0, 4.0, 3.0), None, 2.0);
    let n = x.len();
    t.extend(t.clone().iter().map(|t| t.map(|v| v + n)));
    x.extend(x.clone().iter().map(|&p| add(p, [10.0, 0.0, 0.0])));
    let b = Body::new(&x, &t).expect("a body");
    let mut k = steel(&b);
    k.hold = vec![Hold::fixed(b.face_at([0.0, 1.5, 1.0]).0)];
    k.loads = vec![Load::Pressure { face: b.face_at([14.0, 1.5, 1.0]).0, value: 1.0 }];
    assert_eq!(study(&k, &mut Ctl::default()).err(), Some(SolidError::Pieces(2)));
}

#[test]
fn two_blocks_that_touch_in_one_point_are_two_pieces() {
    let (mut x, mut t) = prism_tris(&rect(0.0, 0.0, 10.0, 10.0), None, 10.0);
    let n = x.len();
    t.extend(t.clone().iter().map(|t| t.map(|v| v + n)));
    x.extend(x.clone().iter().map(|&p| add(p, [10.0; 3])));
    assert_eq!(Body::new(&x, &t).expect("a body").pieces(), 2);
}

#[test]
fn two_blocks_with_one_common_side_are_named_as_not_merged() {
    let (mut x, mut t) = prism_tris(&rect(0.0, 0.0, 10.0, 10.0), None, 10.0);
    let n = x.len();
    t.extend(t.clone().iter().map(|t| t.map(|v| v + n)));
    x.extend(x.clone().iter().map(|&p| add(p, [10.0, 0.0, 0.0])));
    let e = Body::new(&x, &t).err();
    assert!(matches!(e, Some(BodyFault::Unmerged { at }) if at[0] == 10.0), "{e:?}");
}

#[test]
fn a_hollow_inside_is_no_second_piece() {
    let (mut x, mut t) = prism_tris(&rect(0.0, 0.0, 30.0, 20.0), None, 20.0);
    let (y, s) = prism_tris(&rect(10.0, 6.0, 20.0, 14.0), None, 8.0);
    let n = x.len();
    x.extend(y.iter().map(|&p| add(p, [0.0, 0.0, 6.0])));
    t.extend(s.iter().map(|&[a, b, c]| [a + n, c + n, b + n]));
    let b = Body::new(&x, &t).expect("a body");
    assert!((b.volume - (12000.0 - 640.0)).abs() < 1e-6, "{}", b.volume);
    assert_eq!(b.pieces(), 1);
}

#[test]
fn every_phase_reports_and_can_be_stopped() {
    let b = prism(&rect(0.0, 0.0, 30.0, 12.0), None, 6.0);
    let mut t = steel(&b);
    t.hold = vec![Hold::fixed(b.face_at([0.0, 6.0, 3.0]).0)];
    t.loads = vec![Load::Pressure { face: b.face_at([30.0, 6.0, 3.0]).0, value: 1.0 }];
    let mut seen = vec![];
    let mut note = |p: Phase, share: f64| {
        assert!((0.0..=1.0).contains(&share));
        if !seen.contains(&p) {
            seen.push(p);
        }
        true
    };
    assert!(study(&t, &mut Ctl::new(&mut note)).is_ok());
    for p in
        [Phase::Points, Phase::Inside, Phase::Cells, Phase::Matrix, Phase::Solve, Phase::Stress]
    {
        assert!(seen.contains(&p), "{p:?} never reported");
        let mut stop = |q: Phase, _: f64| q != p;
        let r = study(&t, &mut Ctl::new(&mut stop)).err();
        assert_eq!(r, Some(SolidError::Cancelled), "{p:?}");
    }
}

#[test]
fn the_number_of_threads_changes_no_digit() {
    let b = prism(&rect(-50.0, -25.0, 50.0, 25.0), Some(&circle(5.0, 48)), 5.0);
    let run = |threads: usize| {
        let mut t = steel(&b);
        t.hold = vec![Hold::fixed(b.face_at([-50.0, 0.0, 2.5]).0)];
        t.loads = vec![Load::Pressure { face: b.face_at([50.0, 0.0, 2.5]).0, value: -100.0 }];
        t.h = Some(5.0);
        t.limits.threads = threads;
        let r = study(&t, &mut Ctl::default()).expect("an answer");
        assert!(
            r.mesh.x.len() > 8000,
            "{} nodes: too few for more than one thread",
            r.mesh.x.len()
        );
        let bits = |v: &[P3]| v.iter().flatten().map(|x| x.to_bits()).collect::<Vec<u64>>();
        (bits(&r.u), r.vm.iter().map(|x| x.to_bits()).collect::<Vec<u64>>(), r.levels)
    };
    let one = run(1);
    for n in [2, 3, 7] {
        assert!(run(n) == one, "{n} threads give another answer");
    }
}

#[test]
fn the_range_covers_a_series_that_converges_and_marks_one_that_does_not() {
    // error falls with h^2: 1 + 0.2 h^2
    let v: Vec<f64> = (0..3).map(|i| 1.0 + 0.2 * study::REFINE.powi(2 * i)).collect();
    let r = range(&v, 0.0);
    assert!(r.settled && r.lo <= 1.0 && r.hi >= r.value, "{r:?}");
    let up = range(&[1.0, 1.2, 1.5], 0.0);
    assert!(!up.settled && up.hi > 1.8, "{up:?}");
    assert!(range(&[2.0, 2.0, 2.0], 0.01).settled);
}
