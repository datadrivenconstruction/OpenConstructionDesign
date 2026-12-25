// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The joints of a level in the 3D scene, in the bodies the exports take and in the quantities
//! are the same joints.

use super::Editor;
use ddc_geom::v2;
use ddc_model::{LayerSpec, WallSpec};

type P = (f64, f64);

/// A wall of the tests: ends, thickness (one of [`TYPES`]), base, height.
type W = (P, P, f64, f64, f64);

const TYPES: [f64; 3] = [0.1, 0.2, 0.38];

fn level_of(walls: &[W]) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let types = TYPES.map(|thickness| {
        let layer = LayerSpec { material: "Masonry".into(), thickness };
        ed.model.add_wall_type(&format!("T{thickness}"), &[layer]).unwrap()
    });
    let level = ed.level;
    let specs: Vec<WallSpec> = walls
        .iter()
        .map(|&(a, b, t, base_offset, height)| {
            let wall_type = types[TYPES.iter().position(|x| *x == t).unwrap()];
            WallSpec { a, b, level, base_offset, height, wall_type, offset0: None }
        })
        .collect();
    ed.model.add_walls(&specs).unwrap();
    ed.reload().unwrap();
    ed
}

/// Volume of every wall of the scene, checked against its exported body and its quantities.
fn volumes(ed: &Editor) -> Vec<f64> {
    let (scene, issues) = ed.scene_report();
    assert!(issues.is_empty(), "{issues:?}");
    let volume = |i: usize| -> f64 {
        scene
            .meshes
            .iter()
            .filter(|m| m.element == i as u32)
            .flat_map(|m| m.triangles.iter().map(|t| t.map(|k| m.positions[k as usize].map(f64::from))))
            .map(|[a, b, c]| {
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum()
    };
    ed.walls
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let drawn = volume(i);
            let body = ed.model.joined_body("wall", w.id).unwrap().volume();
            let counted: f64 = ed
                .model
                .sql()
                .query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w.id], |r| r.get(0))
                .unwrap();
            assert!((drawn - body).abs() < 1e-3, "wall {}: 3D {drawn}, exported {body}", w.id);
            assert!((drawn - counted).abs() < 1e-3, "wall {}: 3D {drawn}, quantity {counted}", w.id);
            drawn
        })
        .collect()
}

/// Whether the plan has a wall corner at `p`: the mitred corner of an L reaches the outer point.
fn plan_corner(ed: &Editor, p: P) -> bool {
    let p = v2(p.0, p.1);
    ed.plan.iter().flatten().flatten().any(|q| (*q - p).len() < 1e-6)
}

/// An L corner of two 200 walls far from everything else.
const FAR: [W; 2] = [((0.0, -120.0), (6.0, -120.0), 0.2, 0.0, 3.0), ((0.0, -120.0), (0.0, -115.0), 0.2, 0.0, 3.0)];

fn with_far(near: &[W]) -> Editor {
    level_of(&[&FAR[..], near].concat())
}

#[test]
fn walls_that_cannot_join_leave_the_corners_of_the_level() {
    let cases: [(&str, Vec<W>); 5] = [
        ("drawn twice", vec![((0., 0.), (5., 0.), 0.2, 0., 3.), ((0., 0.), (5., 0.), 0.2, 0., 3.)]),
        ("one line from one corner", vec![((0., 0.), (5., 0.), 0.2, 0., 3.), ((0., 0.), (2., 0.), 0.2, 0., 1.)]),
        (
            "jog shorter than the corner",
            vec![
                ((0., 0.), (5., 0.), 0.38, 0., 3.),
                ((5., 0.), (5., 0.15), 0.38, 0., 3.),
                ((5., 0.15), (10., 0.15), 0.38, 0., 3.),
            ],
        ),
        ("stub in a sharp corner", vec![((0., 0.), (5., 0.), 0.38, 0., 3.), ((0., 0.), (0.15, 0.26), 0.38, 0., 3.)]),
        ("parapet on a wall", vec![((0., 0.), (5., 0.), 0.38, 0., 3.), ((0., 0.), (5., 0.), 0.2, 3., 0.6)]),
    ];
    for (name, near) in cases {
        let ed = with_far(&near);
        // the volume of a mitred and of an unjoined corner is the same: the outer point tells them apart
        let v = volumes(&ed);
        assert!((v[0] - 6.0 * 0.2 * 3.0).abs() < 1e-3 && (v[1] - 5.0 * 0.2 * 3.0).abs() < 1e-3, "{name}: {v:?}");
        assert!(plan_corner(&ed, (-0.1, -120.1)), "{name}: plan");
        assert!(scene_corner(&ed, (-0.1, -120.1)), "{name}: 3D");
    }
}

/// Whether a wall of the scene has a vertex at the plan point `p`.
fn scene_corner(ed: &Editor, p: P) -> bool {
    let at = ed.plan_origin.to_scene([p.0, p.1, 0.0]);
    let walls = ed.walls.len() as u32;
    let near = |q: &[f32; 3]| (q[0] - at.x).abs() < 1e-3 && (q[1] - at.y).abs() < 1e-3;
    ed.scene().meshes.iter().filter(|m| m.element < walls).any(|m| m.positions.iter().any(near))
}

/// A parapet standing on the walls of its own level: both rings keep their four corners, and
/// taking the parapet up or away changes nothing below it.
#[test]
fn a_parapet_and_the_walls_under_it_keep_their_corners() {
    let c = [(0., 0.), (6., 0.), (6., 5.), (0., 5.)];
    let ring = |t: f64, base: f64, h: f64| (0..4).map(move |i| (c[i], c[(i + 1) % 4], t, base, h));
    let below: Vec<W> = ring(0.38, 0.0, 3.0).collect();
    let both: Vec<W> = below.iter().copied().chain(ring(0.2, 3.0, 0.6)).collect();
    let (alone, stacked) = (volumes(&level_of(&below)), volumes(&level_of(&both)));
    assert_eq!(alone[..], stacked[..4]);
    let ed = level_of(&both);
    for p in [(-0.19, -0.19), (6.19, 5.19), (-0.1, -0.1), (6.1, 5.1)] {
        assert!(plan_corner(&ed, p) && scene_corner(&ed, p), "{p:?}");
    }
    let sum: f64 = stacked[4..].iter().sum();
    assert!((sum - 22.0 * 0.2 * 0.6).abs() < 1e-3, "{sum}");
    assert!(ed.model.wall_warnings().unwrap().is_empty());
}

/// A corner both walls run past: by a slip of the hand (10 mm), by an axis drawn to the outer
/// face (100 mm), by different lengths. It is the corner the walls would make if drawn exactly.
#[test]
fn a_corner_both_walls_run_past_is_the_exact_corner() {
    for (p, q, t) in [(0.01, 0.01, 0.2), (0.05, 0.05, 0.2), (0.1, 0.1, 0.2), (0.02, 0.09, 0.2), (0.15, 0.04, 0.38)] {
        let ed = level_of(&[((5.0, 0.0), (-p, 0.0), t, 0.0, 3.0), ((0.0, -q), (0.0, 5.0), t, 0.0, 3.0)]);
        let sum: f64 = volumes(&ed).iter().sum();
        assert!((sum - 10.0 * t * 3.0).abs() < 1e-3, "past by {p} and {q}: {sum}");
        let o = -t / 2.0;
        assert!(plan_corner(&ed, (o, o)) && scene_corner(&ed, (o, o)), "past by {p} and {q}");
        assert!(plan_corner(&ed, (-o, -o)), "past by {p} and {q}");
    }
}

/// A partition past the axis of a wall that runs on stays a T, also near the end of that wall.
#[test]
fn a_partition_past_the_axis_of_a_running_wall_stays_a_t() {
    for end in [-4.0, -0.3] {
        let ed = level_of(&[((end, 0.0), (4.0, 0.0), 0.2, 0.0, 3.0), ((0.0, -0.05), (0.0, 4.0), 0.1, 0.0, 3.0)]);
        let v = volumes(&ed);
        assert!((v[0] - (4.0 - end) * 0.2 * 3.0).abs() < 1e-3, "{v:?}");
        assert!((v[1] - 3.9 * 0.1 * 3.0).abs() < 1e-3, "{v:?}");
    }
}
