// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::pm::Pm;
use super::analysis::*;

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// A noisy-free room 6 x 4 x 3 m sampled every 5 cm: floor, ceiling, four walls.
fn room() -> Vec<[f64; 3]> {
    let mut v = vec![];
    let n = |l: f64| (l / 0.05).round() as usize;
    for i in 0..=n(6.0) {
        for j in 0..=n(4.0) {
            let (x, y) = (i as f64 * 0.05, j as f64 * 0.05);
            v.push([x, y, 0.0]);
            v.push([x, y, 3.0]);
        }
    }
    for i in 0..=n(6.0) {
        for k in 1..n(3.0) {
            let (x, z) = (i as f64 * 0.05, k as f64 * 0.05);
            v.push([x, 0.0, z]);
            v.push([x, 4.0, z]);
        }
    }
    for j in 1..n(4.0) {
        for k in 1..n(3.0) {
            let (y, z) = (j as f64 * 0.05, k as f64 * 0.05);
            v.push([0.0, y, z]);
            v.push([6.0, y, z]);
        }
    }
    v
}

#[test]
fn plane_fit_finds_a_tilted_plane_and_its_side() {
    // z = 0.1 x + 2, a 1 m patch
    let pts: Vec<[f64; 3]> = (0..100)
        .map(|k| {
            let (x, y) = ((k % 10) as f64 * 0.1, (k / 10) as f64 * 0.1);
            [x, y, 0.1 * x + 2.0]
        })
        .collect();
    let p = fit_plane(&pts).expect("plane");
    let l = (1.0f64 + 0.01).sqrt();
    assert!(
        near(p.n[0], -0.1 / l, 1e-9) && near(p.n[2], 1.0 / l, 1e-9),
        "{:?}",
        p.n
    );
    assert!(p.rms < 1e-9 && p.count == 100);
    assert!(near(p.dist([0.5, 0.5, 3.0]), (3.0 - 2.05) / l, 1e-9));
    let q = p.project([0.5, 0.5, 3.0]);
    assert!(near(p.dist(q), 0.0, 1e-9));
    assert!(p.is_horizontal(10.0) && !p.is_vertical(10.0));
    // a wall: x = 2
    let w: Vec<[f64; 3]> = (0..50)
        .map(|k| [2.0, (k % 10) as f64 * 0.1, (k / 10) as f64 * 0.3])
        .collect();
    let w = fit_plane(&w).unwrap();
    assert!(w.is_vertical(1.0) && near(w.n[0], 1.0, 1e-9), "{:?}", w.n);
}

#[test]
fn plane_fit_refuses_points_on_a_line_or_too_few() {
    assert!(fit_plane(&[[0.0; 3], [1.0, 0.0, 0.0]]).is_none());
    let line: Vec<[f64; 3]> = (0..10).map(|k| [k as f64, 2.0 * k as f64, 0.0]).collect();
    assert!(fit_plane(&line).is_none());
    assert!(fit_plane(&[[1.0; 3]; 5]).is_none());
}

#[test]
fn line_fit_and_foot() {
    let pts: Vec<[f64; 2]> = (0..20)
        .map(|k| [k as f64 * 0.1, 1.0 + k as f64 * 0.1])
        .collect();
    let l = fit_line(&pts).unwrap();
    assert!(l.rms < 1e-9);
    let f = l.foot([1.0, 1.0]);
    assert!(near(f[0], 0.5, 1e-9) && near(f[1], 1.5, 1e-9), "{f:?}");
    assert!(fit_line(&[[1.0, 1.0]]).is_none());
    assert!(fit_line(&[[1.0, 1.0], [1.0, 1.0]]).is_none());
}

#[test]
fn slice_keeps_the_band_and_thins_it() {
    let r = room();
    let s = Slice::new(r.iter().copied(), 1.0, 1.4, 0.05, usize::MAX);
    assert!(!s.pts.is_empty());
    // only wall points are in the band, and one per 5 cm cell is kept
    assert!(s.pts.iter().all(|p| near(p[0], 0.0, 1e-9)
        || near(p[0], 6.0, 1e-9)
        || near(p[1], 0.0, 1e-9)
        || near(p[1], 4.0, 1e-9)));
    assert!(s.found > s.pts.len());
    // the cut stops at max
    assert_eq!(
        Slice::new(r.iter().copied(), 1.0, 1.4, 0.05, 10).pts.len(),
        10
    );
    // nothing in a band above the room; NaN heights are skipped
    assert!(Slice::new(r.iter().copied(), 5.0, 6.0, 0.05, usize::MAX)
        .pts
        .is_empty());
    assert!(
        Slice::new([[0.0, 0.0, f64::NAN]].into_iter(), -1.0, 1.0, 0.05, 9)
            .pts
            .is_empty()
    );
}

#[test]
fn slice_snaps_to_a_wall_face_then_to_a_point() {
    let s = Slice::new(room().into_iter(), 1.0, 1.4, 0.02, usize::MAX);
    // 7 cm inside the wall y = 0, between samples: the face foot, not a sample point
    match s.snap([2.013, 0.07], 0.15, 0.01) {
        Some(SliceSnap::Face { at, dir }) => {
            assert!(near(at[1], 0.0, 1e-6) && near(at[0], 2.013, 1e-6), "{at:?}");
            assert!(near(dir[1].abs(), 0.0, 1e-6));
        }
        o => panic!("{o:?}"),
    }
    // at a corner the points do not lie on one line: the nearest point
    match s.snap([0.01, 0.01], 0.15, 0.01) {
        Some(SliceSnap::Point(p)) => assert!(p[0].hypot_p(p[1]) < 0.06, "{p:?}"),
        o => panic!("{o:?}"),
    }
    // far from any wall: nothing
    assert!(s.snap([3.0, 2.0], 0.15, 0.01).is_none());
    assert!(Slice::default().snap([0.0, 0.0], 1.0, 0.01).is_none());
}

#[test]
fn floor_heights_finds_floor_and_ceiling() {
    let f = floor_heights(room().iter().map(|p| p[2]), 0.05, 0.05);
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(near(f[0], 0.0, 1e-9) && near(f[1], 3.0, 1e-9));
    assert!(floor_heights(std::iter::empty(), 0.05, 0.05).is_empty());
}

#[test]
fn triangle_distance_by_region() {
    let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    assert!(near(tri_dist([0.2, 0.2, 0.5], &t), 0.5, 1e-12));
    assert!(near(tri_dist([-1.0, -1.0, 0.0], &t), 2f64.sqrt(), 1e-12));
    assert!(near(tri_dist([0.5, -0.3, 0.4], &t), 0.5, 1e-12));
    assert!(near(tri_dist([1.0, 1.0, 0.0], &t), 0.5f64.sqrt(), 1e-12));
    // a degenerate triangle is its segment
    let d = [[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    assert!(near(tri_dist([1.0, 1.0, 0.0], &d), 1.0, 1e-12));
}

#[test]
fn mesh_distance_has_a_reach_and_big_triangles_count() {
    // a wall face x = 0, 10 x 3 m: two triangles
    let a = [0.0, 0.0, 0.0];
    let (b, c, d) = ([0.0, 10.0, 0.0], [0.0, 10.0, 3.0], [0.0, 0.0, 3.0]);
    let m = Mesh::new(vec![[a, b, c], [a, c, d]], 0.2);
    assert!(near(m.distance([0.03, 5.0, 1.5]).unwrap(), 0.03, 1e-12));
    assert!(m.distance([0.5, 5.0, 1.5]).is_none(), "beyond the reach");
    // a 1 km triangle goes to the always-tested list and still answers
    let big = Mesh::new(
        vec![[[0.0; 3], [1000.0, 0.0, 0.0], [0.0, 1000.0, 0.0]]],
        0.1,
    );
    assert!(near(
        big.distance([500.0, 100.0, 0.05]).unwrap(),
        0.05,
        1e-12
    ));
    assert!(Mesh::new(vec![], 0.1).is_empty());
}

#[test]
fn deviation_stats_and_heat() {
    let d = [0.001f32, 0.004, 0.02, 0.05, f32::NAN];
    let s = stats(&d, 0.005);
    assert_eq!((s.n, s.within), (4, 2));
    assert!(near(s.max, 0.05, 1e-6) && near(s.mean, 0.01875, 1e-6));
    assert_eq!(stats(&[f32::NAN], 0.01).n, 0);
    assert_eq!(heat(0.001, 0.005, 0.05), [46, 158, 91]);
    assert_eq!(heat(f32::NAN, 0.005, 0.05), [150, 150, 150]);
    assert_eq!(heat(1.0, 0.005, 0.05), [214, 69, 69]);
    let mid = heat(0.03, 0.005, 0.05);
    assert!(mid[0] > mid[2] && mid != heat(0.05, 0.005, 0.05));
}

#[test]
fn signed_distance_tells_front_from_behind() {
    // face x = 0 wound so that its normal is +x
    let a = [0.0, 0.0, 0.0];
    let (b, c) = ([0.0, 4.0, 0.0], [0.0, 4.0, 3.0]);
    let m = Mesh::new(vec![[a, b, c]], 0.2);
    assert!(near(m.signed([0.03, 3.0, 1.0]).unwrap(), 0.03, 1e-12));
    assert!(near(m.signed([-0.04, 3.0, 1.0]).unwrap(), -0.04, 1e-12));
    assert!(near(m.distance([-0.04, 3.0, 1.0]).unwrap(), 0.04, 1e-12));
    // the other winding flips the side
    let r = Mesh::new(vec![[a, c, b]], 0.2);
    assert!(r.signed([0.03, 3.0, 1.0]).unwrap() < 0.0);
    let s = stats(&[0.001, -0.002, 0.03, -0.04, -0.05, f32::NAN], 0.005);
    assert_eq!((s.n, s.within, s.front, s.behind), (5, 2, 1, 2));
    assert!(near(s.max, 0.05, 1e-6) && s.mean_signed < 0.0 && s.mean > 0.0);
    assert_eq!(heat_signed(0.001, 0.005, 0.05), heat(0.001, 0.005, 0.05));
    assert_eq!(heat_signed(0.03, 0.005, 0.05), heat(0.03, 0.005, 0.05));
    let blue = heat_signed(-0.03, 0.005, 0.05);
    assert!(blue[2] > blue[0] && blue != heat_signed(-0.05, 0.005, 0.05), "{blue:?}");
}
