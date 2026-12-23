// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The slice formula of `fs_ssao` (post.wgsl) on the CPU: `gtao_slice` line for line, with
//! horizons known in closed form. The GPU tests in `headless.rs` run the shader itself.

use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, PI};

const TURNS: usize = 720;

fn gtao_slice(gam: f32, pl2: f32, c0: f32, c1: f32) -> f32 {
    let (sg, cg) = gam.sin_cos();
    let h1 = gam + (c1.clamp(-1.0, 1.0).acos() - gam).min(FRAC_PI_2);
    let h0 = gam + (-c0.clamp(-1.0, 1.0).acos() - gam).max(-FRAC_PI_2);
    let seen = 0.25 * ((cg + 2.0 * h0 * sg - (2.0 * h0 - gam).cos()) + (cg + 2.0 * h1 * sg - (2.0 * h1 - gam).cos()));
    1.0 - pl2 * (cg + gam * sg - seen)
}

/// The slices of a floor point (normal +z) seen from `v`: (slice direction, gam, pl2) per turn.
fn slices(v: Vec3) -> Vec<(Vec3, f32, f32)> {
    let (a, n) = (v.any_orthonormal_vector(), Vec3::Z);
    let b = v.cross(a);
    (0..TURNS)
        .map(|k| {
            let (s, c) = ((k as f32 + 0.5) * PI / TURNS as f32).sin_cos();
            let dirw = a * c + b * s;
            let axis = dirw.cross(v).normalize();
            let proj = n - axis * n.dot(axis);
            let pl2 = proj.length();
            let side = if proj.dot(dirw) >= 0.0 { 1.0 } else { -1.0 };
            (dirw, side * (proj.dot(v) / pl2).clamp(-1.0, 1.0).acos(), pl2)
        })
        .collect()
}

/// View vector `tilt` degrees off the floor's normal, leaning towards +x.
fn view(tilt: f32) -> Vec3 {
    let (s, c) = tilt.to_radians().sin_cos();
    Vec3::new(s, 0.0, c)
}

/// Every slice of an open floor is open, at every tilt, with the horizon starts of the shader.
#[test]
fn a_flat_floor_is_open_in_every_slice() {
    for tilt in [0.0_f32, 40.0, 58.0, 75.0] {
        for (_, gam, pl2) in slices(view(tilt)) {
            let ao = gtao_slice(gam, pl2, gam.sin(), -gam.sin());
            assert!((ao - 1.0).abs() < 2e-3, "tilt {tilt}, slice {gam}: {ao}");
        }
    }
    // the CPU copy stands for the shader only while the shader starts its horizons there too
    let wgsl = include_str!("post.wgsl");
    for part in ["steps, -sg, cg, pl2)", "steps, sg, cg, pl2)", "return 1.0 - pl2 * (cg + gam * sg - seen);"] {
        assert!(wgsl.contains(part), "post.wgsl: {part}");
    }
}

/// The open arc taken off in `gtao_slice` has the mean 1 over the turns, so the difference is exact.
#[test]
fn the_open_arc_is_one_in_the_mean() {
    for tilt in [0.0_f32, 40.0, 58.0, 75.0] {
        let all = slices(view(tilt));
        let mean = all.iter().map(|(_, g, p)| p * (g.cos() + g * g.sin())).sum::<f32>() / all.len() as f32;
        assert!((mean - 1.0).abs() < 5e-3, "tilt {tilt}: {mean}");
    }
}

/// A floor point at the foot of an endless wall (the half-space x < 0) sees half its sky.
#[test]
fn the_foot_of_a_wall_is_half_open() {
    for tilt in [10.0_f32, 40.0, 58.0, 75.0] {
        let v = view(tilt);
        let all = slices(v);
        // the first direction of the slice, from the view vector on, that enters the wall
        let horizon = |d: Vec3, low: f32| {
            let q = v.x.atan2(-d.x);
            if d.x < 0.0 { q.cos().max(low) } else { low }
        };
        let sum: f32 = all.iter().map(|&(d, g, p)| gtao_slice(g, p, horizon(-d, g.sin()), horizon(d, -g.sin()))).sum();
        let mean = sum / all.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "tilt {tilt}: {mean}");
    }
}
