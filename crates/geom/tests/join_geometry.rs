// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall joins checked by areas worked out by hand: nodes of three walls, partitions near the end
//! of a wall, and the same answer for a moved, turned, mirrored or reordered plan.

use ddc_geom::arc::arc_walls;
use ddc_geom::layered::{join, join_with, layer_footprints, JoinError, Layer, Strip};
use ddc_geom::wall_edit::{EndPrefs, JoinKind};
use ddc_geom::profile::signed_area;
use ddc_geom::{v2, Tol, V2};

/// Finish / core / finish (priorities 5 / 1 / 5), centred on the axis.
fn layered(a: V2, b: V2, t: [f64; 3], height: f64) -> Strip {
    Strip {
        a,
        b,
        layers: [5, 1, 5].iter().zip(t).map(|(&p, t)| Layer::with_priority(t, p)).collect(),
        offset0: -t.iter().sum::<f64>() / 2.0,
        base: 0.0,
        height,
    }
}

fn core(a: V2, b: V2, t: f64) -> Strip {
    Strip {
        a,
        b,
        layers: vec![Layer::new(t)],
        offset0: -t / 2.0,
        base: 0.0,
        height: 3.0,
    }
}

const T: [f64; 3] = [0.02, 0.2, 0.02];

/// (plan area, volume) of all layer pieces and node fillers; a filler counts for its owner.
fn measure(walls: &[Strip]) -> (f64, f64) {
    let tol = Tol::default();
    let j = join(walls, tol).unwrap();
    let (mut area, mut volume) = (0.0, 0.0);
    for (i, w) in walls.iter().enumerate() {
        let fp = layer_footprints(w, &j.pieces[i], i, tol).unwrap_or_else(|e| panic!("wall {i}: {e:?}"));
        for p in fp.iter().flatten() {
            assert!(p.area() > 0.0);
            area += p.area();
            volume += p.area() * w.height;
        }
    }
    for (f, &(w, _)) in j.fillers.iter().zip(&j.filler_owners) {
        area += signed_area(f).abs();
        volume += signed_area(f).abs() * walls[w].height;
    }
    (area, volume)
}

fn three_way() -> Vec<Strip> {
    vec![
        layered(v2(0., 0.), v2(5., 0.), T, 1.1),
        layered(v2(0., 0.), v2(-3., 3.), T, 3.0),
        layered(v2(0., 0.), v2(-3., -3.), T, 1.1),
    ]
}

#[test]
fn filler_belongs_to_a_core_layer() {
    let walls = three_way();
    let j = join(&walls, Tol::default()).unwrap();
    assert_eq!(j.filler_owners.len(), 1);
    let (w, l) = j.filler_owners[0];
    assert_eq!(walls[w].layers[l].priority, 1, "owner ({w}, {l})");
}

#[test]
fn three_way_volume_does_not_depend_on_drawing_order() {
    let walls = three_way();
    let want = measure(&walls);
    for order in [[0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let got = measure(&order.map(|k| walls[k].clone()));
        assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{order:?}: {got:?} vs {want:?}");
    }
}

#[test]
fn partition_flush_with_or_past_a_wall_end() {
    // Host 10 m of 0.24; the 0.2 partition runs 3.9 m from y = 0.10 through the near finish.
    for x in [0.1, 0.05, 9.9, 9.95] {
        let walls = [layered(v2(0., 0.), v2(10., 0.), T, 3.0), core(v2(x, 4.), v2(x, 0.), 0.2)];
        // the finish loses the part of the cut that lies on the host
        let cut = if x < 5.0 { x + 0.1 } else { 10.0 - x + 0.1 };
        let want = 10.0 * 0.24 - cut * 0.02 + 0.2 * 3.9;
        let got = measure(&walls).0;
        assert!((got - want).abs() < 1e-9, "x {x}: {got} vs {want}");
    }
}

#[test]
fn partition_flush_with_the_side_wall_of_a_corner() {
    // x = 4.78 puts the partition face on the inner face of the second wall (x = 4.88).
    for x in [4.6, 4.78] {
        let walls = [
            layered(v2(0., 0.), v2(5., 0.), T, 3.0),
            layered(v2(5., 0.), v2(5., 4.), T, 3.0),
            core(v2(x, 4.), v2(x, 0.), 0.2),
        ];
        let want = 0.24 * 9.0 - 0.2 * 0.02 + 0.2 * 3.9;
        let got = measure(&walls).0;
        assert!((got - want).abs() < 1e-9, "x {x}: {got} vs {want}");
    }
}

#[test]
fn areas_survive_moving_turning_and_mirroring() {
    let plans: [Vec<Strip>; 3] = [
        vec![layered(v2(0., 0.), v2(5., 0.), T, 3.0), layered(v2(5., 0.), v2(5., 4.), T, 3.0)],
        vec![layered(v2(0., 0.), v2(10., 0.), T, 3.0), layered(v2(5., 4.), v2(5., 0.), T, 3.0)],
        three_way(),
    ];
    // Far from the origin as in a georeferenced model, at an odd angle, and mirrored.
    let moves: [(f64, f64, f64, f64); 4] = [
        (500_000.0, 5_500_000.0, 0.0, 1.0),
        (-123.4, 56.7, 37.3, 1.0),
        (0.0, 0.0, 0.0, -1.0),
        (500_000.0, 5_500_000.0, 211.7, -1.0),
    ];
    for (k, plan) in plans.iter().enumerate() {
        let want = measure(plan);
        for (dx, dy, deg, flip) in moves {
            let (s, c) = f64::to_radians(deg).sin_cos();
            let at = |p: V2| v2(c * p.x - s * p.y * flip + dx, s * p.x + c * p.y * flip + dy);
            // the layer stacks are symmetric, so a mirrored wall keeps its offsets
            let moved: Vec<Strip> = plan.iter().map(|w| Strip { a: at(w.a), b: at(w.b), ..w.clone() }).collect();
            let got = measure(&moved);
            assert!(
                (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6,
                "plan {k}, move ({dx}, {dy}, {deg}, {flip}): {got:?} vs {want:?}"
            );
        }
    }
}

/// An equal miter keeps thickness × centre line length, for thin, thick, short and long walls.
#[test]
fn corner_area_is_thickness_times_axis_length_at_extreme_sizes() {
    for (t, l1, l2) in [
        ([0.001, 0.05, 0.001], 2000.0, 4.0),
        ([0.001, 0.001, 0.001], 0.02, 0.03),
        ([0.02, 1.5, 0.02], 8.0, 7.0),
        ([0.02, 0.2, 0.02], 0.3, 1000.0),
    ] {
        for deg in [90.0, 73.1, 121.9] {
            let (s, c) = f64::to_radians(deg).sin_cos();
            let node = v2(l1, 0.);
            let walls = [layered(v2(0., 0.), node, t, 3.0), layered(node, node + v2(c, s) * l2, t, 3.0)];
            let want = t.iter().sum::<f64>() * (l1 + l2);
            let got = measure(&walls).0;
            assert!((got - want).abs() < 1e-9 * want.max(1.0), "{t:?} {l1} {l2} {deg}: {got} vs {want}");
        }
    }
}

/// Area of the union of the stems above y = `face` and the host below it, by sampling the plan;
/// also the largest number of outlines holding one sample point.
fn sampled(walls: &[Strip], face: f64) -> (f64, usize) {
    let tol = Tol::default();
    let j = join(walls, tol).unwrap();
    let mut rings: Vec<Vec<V2>> = j.fillers.clone();
    for (i, w) in walls.iter().enumerate() {
        let fp = layer_footprints(w, &j.pieces[i], i, tol).unwrap();
        rings.extend(fp.into_iter().flatten().map(|p| p.outer));
    }
    let (step, mut covered, mut most) = (0.002, 0usize, 0usize);
    for a in 0..600 {
        for b in 0..400 {
            let p = v2(4.4 + step * (a as f64 + 0.37), face + step * (b as f64 + 0.61));
            let n = rings.iter().filter(|r| inside(r, p)).count();
            covered += usize::from(n > 0);
            most = most.max(n);
        }
    }
    (covered as f64 * step * step, most)
}

/// Even-odd rule.
fn inside(r: &[V2], p: V2) -> bool {
    (0..r.len()).fold(false, |odd, i| {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        let crosses = (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
        odd ^ crosses
    })
}

/// Inside the plan rectangle of a wall with a centred stack of total `t`.
fn in_wall(w: &Strip, t: f64, p: V2) -> bool {
    let (d, n) = (w.dir(), w.normal());
    let r = p - w.a;
    r.dot(d) > 0.0 && r.dot(d) < w.length() && r.dot(n).abs() < t / 2.0
}

#[test]
fn two_walls_to_one_point_on_a_through_wall_do_not_overlap() {
    let host = |t: [f64; 3]| layered(v2(0., 0.), v2(10., 0.), t, 3.0);
    for stems in [
        [v2(5., 4.), v2(8., 3.)],
        [v2(3., 2.), v2(7., 2.)],
        [v2(8., 3.), v2(5., 4.)],
    ] {
        for equal in [true, false] {
            let stem = |to: V2| match equal {
                true => core(v2(5., 0.), to, 0.3),
                false => layered(v2(5., 0.), to, [0.02, 0.26, 0.02], 3.0),
            };
            let through = if equal { core(v2(0., 0.), v2(10., 0.), 0.3) } else { host([0.02, 0.26, 0.02]) };
            let walls = [through, stem(stems[0]), stem(stems[1])];
            let (got, most) = sampled(&walls, 0.15);
            assert!(most <= 1, "{stems:?} equal {equal}: {most} outlines over one point");
            // the union of the two plan rectangles above the host face, sampled on the same grid
            let step = 0.002;
            let mut want = 0usize;
            for a in 0..600 {
                for b in 0..400 {
                    let p = v2(4.4 + step * (a as f64 + 0.37), 0.15 + step * (b as f64 + 0.61));
                    want += usize::from(in_wall(&walls[1], 0.3, p) || in_wall(&walls[2], 0.3, p));
                }
            }
            let want = want as f64 * step * step;
            assert!((got - want).abs() < 2e-4, "{stems:?} equal {equal}: {got} vs {want}");
        }
    }
}

/// A stub from the axis of a 0.3 wall to its face, its far end not joining: nothing is left of
/// it, which stays an error and is not a silent zero.
#[test]
fn a_swallowed_stub_is_still_an_error() {
    let tol = Tol::default();
    let walls = [core(v2(0., 0.), v2(10., 0.), 0.3), core(v2(5., 0.), v2(5., 0.15), 0.2)];
    let free = EndPrefs {
        kind: JoinKind::Butt,
        allowed: false,
    };
    let j = join_with(&walls, &[[None, None], [None, Some(free)]], tol).unwrap();
    let got = layer_footprints(&walls[1], &j.pieces[1], 1, tol);
    assert!(matches!(got, Err(JoinError::Degenerate { .. })), "{got:?}");
}

/// A skew partition flush with the slanted side wall of a corner: its cut in the host's finish
/// ends in the tip of the mitre.
#[test]
fn skew_partition_flush_with_a_slanted_side_wall() {
    let (s, c) = f64::to_radians(60.0).sin_cos();
    let node = v2(5., 0.);
    let x = 5.0 - 0.22 / s;
    let walls = [
        layered(v2(0., 0.), node, T, 3.0),
        layered(node, node + v2(c, s) * 4.0, T, 3.0),
        core(v2(x + 3.0 * c, 3.0 * s), v2(x, 0.), 0.2),
    ];
    // the mitred corner, less the finish under the partition, plus the partition from the core face
    let want = 0.24 * 9.0 - 0.2 * 0.02 / s + 0.2 * (3.0 - 0.1 / s);
    let got = measure(&walls).0;
    assert!((got - want).abs() < 1e-9, "{got} vs {want}");
}

/// Far end of the wall owning the only filler.
fn owner_end(walls: &[Strip]) -> (V2, f64) {
    let j = join(walls, Tol::default()).unwrap();
    assert_eq!(j.filler_owners.len(), 1);
    let w = &walls[j.filler_owners[0].0];
    (w.b, w.base + w.height)
}

#[test]
fn filler_owner_among_equals_does_not_depend_on_drawing_order() {
    let at = |x: f64, y: f64| core(v2(0., 0.), v2(x, y), 0.3);
    let equal = [at(5., 0.), at(-3., 4.), at(-3., -4.)];
    // a wall standing on a raised base reaches higher than a taller one on the floor
    let mut raised = equal.clone();
    raised[1].base = 2.0;
    raised[1].height = 1.5;
    for walls in [equal, raised] {
        let want = owner_end(&walls);
        for order in [[0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let got = owner_end(&order.map(|k| walls[k].clone()));
            assert!((got.0 - want.0).len() < 1e-12 && got.1 == want.1, "{order:?}: {got:?} vs {want:?}");
        }
    }
}

/// A half circle of radius 5 about the origin, 0.3 thick, passing through (0, -5).
fn bay() -> Strip {
    core(v2(-5., 0.), v2(5., 0.), 0.3)
}

fn arc_rings_of(walls: &[Strip]) -> (Vec<Vec<Vec<V2>>>, Vec<Vec<V2>>) {
    let mut bulges = vec![0.0; walls.len()];
    bulges[0] = 1.0;
    let got = arc_walls(walls, &bulges, Tol::default()).unwrap();
    let rings = got
        .rings
        .iter()
        .map(|w| w.iter().flatten().map(|r| r.tessellate(1e-5)).collect())
        .collect();
    (rings, got.fillers)
}

#[test]
fn two_walls_to_one_point_on_a_curved_wall_stop_at_its_face() {
    // outwards from the curve, then inwards
    for (far, inner) in [
        ([v2(-2., -8.), v2(2., -8.)], false),
        ([v2(-1., -3.5), v2(1., -3.5)], true),
    ] {
        let walls = [
            bay(),
            core(v2(0., -5.), far[0], 0.3),
            core(v2(0., -5.), far[1], 0.3),
        ];
        let (rings, fillers) = arc_rings_of(&walls);
        let pieces: Vec<&Vec<V2>> = rings[1..].iter().flatten().chain(&fillers).collect();
        let beyond = |p: V2| {
            if inner {
                p.len() < 4.85
            } else {
                p.len() > 5.15
            }
        };
        let step = 0.002;
        let (mut got, mut want, mut most) = (0usize, 0usize, 0usize);
        for a in 0..600 {
            for b in 0..500 {
                let x = -0.6 + step * (a as f64 + 0.37);
                let y = if inner {
                    -5.0 + step * (b as f64 + 0.61)
                } else {
                    -6.0 + step * (b as f64 + 0.61)
                };
                let p = v2(x, y);
                // the chords of the drawn face are within 1 mm of the circle: that band is left out
                let r = p.len();
                if (r - 4.85).abs() < 0.0015 || (r - 5.15).abs() < 0.0015 {
                    continue;
                }
                let n = pieces.iter().filter(|g| inside(g, p)).count();
                most = most.max(n);
                got += usize::from(n > 0);
                want += usize::from(
                    beyond(p) && (in_wall(&walls[1], 0.3, p) || in_wall(&walls[2], 0.3, p)),
                );
            }
        }
        let (got, want) = (got as f64 * step * step, want as f64 * step * step);
        assert!(most <= 1, "inner {inner}: {most} outlines over one point");
        assert!((got - want).abs() < 5e-4, "inner {inner}: {got} vs {want}");
    }
}

#[test]
fn a_wall_onto_a_curve_keeps_its_straight_joint_at_the_other_end() {
    let walls = [
        bay(),
        core(v2(0., -5.), v2(0., -9.), 0.3),
        core(v2(-4., -9.), v2(4., -9.), 0.3),
    ];
    let (rings, _) = arc_rings_of(&walls);
    let got: f64 = rings[1].iter().map(|r| signed_area(r).abs()).sum();
    // from the face of the crossing wall (y = -8.85) to the outer face of the curve (radius 5.15)
    let (x, r) = (0.15f64, 5.15f64);
    let under = x * (r * r - x * x).sqrt() + r * r * (x / r).asin();
    let want = 0.3 * 8.85 - under;
    assert!((got - want).abs() < 1e-4, "{got} vs {want}");
}
