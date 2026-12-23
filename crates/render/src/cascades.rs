// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sun shadow cascades: split distances along the view and a texel-snapped orthographic
//! light box per split. Pure maths (no GPU), so it is tested everywhere.

use glam::{Mat4, Vec3, Vec4Swizzles};

/// Most cascades a frame uses (High). Medium uses 2, Low/WebGL-lite 1 (the current single map).
pub const MAX_CASCADES: usize = 3;

/// Far ends of `n` splits between `near` and `far`: practical split scheme, a blend of the
/// logarithmic and uniform schemes by `lambda` (0 uniform, 1 logarithmic).
pub fn split_far(near: f32, far: f32, n: usize, lambda: f32) -> Vec<f32> {
    let n = n.clamp(1, MAX_CASCADES);
    let near = near.max(1e-3);
    let far = far.max(near * 1.001);
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let log = near * (far / near).powf(t);
            let uni = near + (far - near) * t;
            lambda * log + (1.0 - lambda) * uni
        })
        .collect()
}

/// Light view-projection covering the bounding sphere of the view slice whose 8 corners are
/// `corners`. The sphere keeps the box size fixed while the camera turns, and the centre is
/// snapped to whole texels, so shadow edges do not shimmer while the view moves.
/// `depth_reach` extends the box towards the sun so casters outside the slice still cast.
/// Reverse depth (near plane maps to 1), as the existing `light_matrix`.
pub fn fit_slice(corners: &[Vec3; 8], l: Vec3, map_px: u32, depth_reach: f32) -> Mat4 {
    let l = l.try_normalize().unwrap_or(Vec3::NEG_Z);
    let c = corners.iter().copied().sum::<Vec3>() / 8.0;
    let r = corners.iter().map(|p| p.distance(c)).fold(0.0f32, f32::max).max(0.01);
    let up = if l.z.abs() > 0.99 { Vec3::Y } else { Vec3::Z };
    let view0 = Mat4::look_at_rh(Vec3::ZERO, l, up);
    // snap the centre in light space to the texel grid
    let texel = 2.0 * r / map_px.max(1) as f32;
    let lc = view0.transform_point3(c);
    let snapped = Vec3::new((lc.x / texel).round() * texel, (lc.y / texel).round() * texel, lc.z);
    let reach = depth_reach.max(r);
    // distances along the light: `zn` towards the sun by `reach`, `zf` past the slice; passing
    // them swapped gives reverse depth (nearest to the sun → 1)
    let (zn, zf) = (-snapped.z - reach, -snapped.z + r);
    Mat4::orthographic_rh(snapped.x - r, snapped.x + r, snapped.y - r, snapped.y + r, zf, zn) * view0
}

/// The 8 world corners of the view slice between eye distances `d0` and `d1`, from the camera's
/// inverse view-projection (reverse depth: NDC z 1 is near, 0 is far) and the eye.
pub fn slice_corners(inv_vp: &Mat4, eye: Vec3, d0: f32, d1: f32) -> [Vec3; 8] {
    let mut out = [Vec3::ZERO; 8];
    for (k, (x, y)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
        let a = inv_vp * glam::Vec4::new(x, y, 1.0, 1.0);
        let b = inv_vp * glam::Vec4::new(x, y, 0.5, 1.0);
        let (a, b) = (a.xyz() / a.w, b.xyz() / b.w);
        let dir = (b - a).try_normalize().unwrap_or(Vec3::X);
        // rays leave the eye (perspective) or run parallel (ortho): measure along the ray from `a`
        let along = (a - eye).dot(dir).max(0.0);
        out[k] = a + dir * (d0 - along).max(0.0);
        out[k + 4] = a + dir * (d1 - along).max(0.0);
    }
    out
}

/// Distance from `p` to the box, 0 inside it.
pub fn box_distance(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    p.distance(p.clamp(min, max))
}

/// The near cascades of a view: far eye distance of each of the first `n - 1` and the corners of
/// its slice, `None` where nothing of `content` (the model and its shadows) lies in it. In an
/// overall view the distances start at the model box, so no cascade is spent on the air before it.
pub fn near_slices(
    inv_vp: &Mat4,
    eye: Vec3,
    model: (Vec3, Vec3),
    content: (Vec3, Vec3),
    far: f32,
    n: usize,
) -> Vec<(f32, Option<[Vec3; 8]>)> {
    // Close to the model the splits start at the eye: its box reaches nearer than anything seen,
    // and a later start widens the first cascade. The ramp keeps a zoom from jumping.
    let dist = box_distance(eye, model.0, model.1);
    let t = ((dist / far.max(1e-3) - 0.1) / 0.4).clamp(0.0, 1.0);
    let near = (dist * t * t * (3.0 - 2.0 * t)).max(far * 1e-3).max(0.05);
    let mut d0 = near;
    split_far(near, far, n, 0.8)
        .into_iter()
        .take(n.clamp(1, MAX_CASCADES) - 1)
        .map(|d1| {
            let c = slice_corners(inv_vp, eye, d0, d1);
            d0 = d1;
            // the sphere `fit_slice` draws: the corners' own box misses the middle of a far slice
            let mid = c.iter().copied().sum::<Vec3>() / 8.0;
            let r = c.iter().map(|p| p.distance(mid)).fold(0.0f32, f32::max);
            (d1, (box_distance(mid, content.0, content.1) <= r).then_some(c))
        })
        .collect()
}

/// Cascade index for a fragment at eye distance `d`; the shader mirrors this (`cascade_of`).
pub fn cascade_of(d: f32, far: &[f32]) -> usize {
    far.iter().position(|&f| d <= f).unwrap_or(far.len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_grow_and_end_at_far() {
        let s = split_far(0.5, 400.0, 3, 0.75);
        assert_eq!(s.len(), 3);
        assert!(s[0] < s[1] && s[1] < s[2]);
        assert!((s[2] - 400.0).abs() < 1e-2);
        // the first cascade is much shorter than a uniform third: detail near the eye
        assert!(s[0] < 400.0 / 3.0 * 0.5, "{s:?}");
    }

    #[test]
    fn degenerate_inputs_stay_finite() {
        for (n, f) in [(0.0, 0.0), (1.0, 1.0), (5.0, 1.0), (1e-9, 1e9)] {
            for c in 0..5 {
                assert!(split_far(n, f, c, 0.5).iter().all(|v| v.is_finite()));
            }
        }
        let m = fit_slice(&[Vec3::ZERO; 8], Vec3::ZERO, 0, 0.0);
        assert!(m.to_cols_array().iter().all(|v| v.is_finite()));
        let m = fit_slice(&[Vec3::ONE; 8], Vec3::NEG_Z, 1024, 10.0);
        assert!(m.to_cols_array().iter().all(|v| v.is_finite()));
    }

    #[test]
    fn slice_is_inside_its_box_with_reverse_depth() {
        let corners = [
            Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0), Vec3::new(4.0, 4.0, 0.0),
            Vec3::new(0.0, 0.0, 3.0), Vec3::new(4.0, 0.0, 3.0), Vec3::new(0.0, 4.0, 3.0), Vec3::new(4.0, 4.0, 3.0),
        ];
        let l = Vec3::new(0.3, 0.2, -1.0).normalize();
        let m = fit_slice(&corners, l, 1024, 50.0);
        for p in corners {
            let c = m.project_point3(p);
            assert!(c.x.abs() <= 1.0 && c.y.abs() <= 1.0 && (0.0..=1.0).contains(&c.z), "{p} -> {c}");
        }
        // a caster towards the sun lies nearer to the light: larger depth (reverse depth)
        let hi = m.project_point3(Vec3::new(2.0, 2.0, 1.5) - l * 20.0);
        let lo = m.project_point3(Vec3::new(2.0, 2.0, 1.5));
        assert!(hi.z > lo.z && hi.z <= 1.0);
    }

    #[test]
    fn moving_less_than_a_texel_keeps_the_grid() {
        let base: [Vec3; 8] = core::array::from_fn(|i| Vec3::new((i & 1) as f32 * 8.0, ((i >> 1) & 1) as f32 * 8.0, (i >> 2) as f32 * 3.0));
        let l = Vec3::new(0.0, 0.4, -1.0).normalize();
        let a = fit_slice(&base, l, 1024, 30.0);
        let shifted = base.map(|p| p + Vec3::new(0.001, 0.0, 0.0));
        let b = fit_slice(&shifted, l, 1024, 30.0);
        // same texel grid: a fixed world point lands on the same map texel
        let p = Vec3::new(3.0, 3.0, 0.0);
        let (ta, tb) = (a.project_point3(p).truncate() * 512.0, b.project_point3(p).truncate() * 512.0);
        assert!((ta - tb).abs().max_element() < 1e-2, "{ta} {tb}");
    }

    #[test]
    fn an_overall_view_has_no_empty_cascade() {
        let (min, max) = (Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 8.0));
        let eye = Vec3::new(0.0, -600.0, 450.0);
        let proj = Mat4::perspective_infinite_reverse_rh(0.8, 1.5, 0.1);
        let vp = |at: Vec3| (proj * Mat4::look_at_rh(eye, at, Vec3::Z)).inverse();
        let dist = box_distance(eye, min, max);
        let far = eye.distance(Vec3::new(10.0, 10.0, 0.0));
        let s = near_slices(&vp(Vec3::ZERO), eye, (min, max), (min, max), far, 3);
        assert_eq!(s.len(), 2);
        assert!(s[0].0 > dist && s[1].0 > s[0].0 && s[1].0 < far, "{s:?}, box at {dist}");
        assert!(s.iter().all(|c| c.1.is_some()), "{s:?}");
        // looking away from the model: nothing to draw into either
        let away = near_slices(&vp(eye * 2.0), eye, (min, max), (min, max), far, 3);
        assert!(away.iter().all(|c| c.1.is_none()), "{away:?}");
        assert_eq!(box_distance(Vec3::ZERO, min, max), 0.0);
        assert!(near_slices(&vp(Vec3::ZERO), eye, (min, max), (min, max), far, 1).is_empty());
    }

    #[test]
    fn beside_the_model_the_first_cascade_starts_at_the_eye() {
        // 14 m above a floor 190 m long: the box is 10 m off, a twelfth of the far end
        let (min, max) = (Vec3::new(-40.0, -20.0, 0.0), Vec3::new(150.0, 20.0, 4.2));
        let eye = Vec3::new(9.0, 0.0, 14.4);
        let proj = Mat4::perspective_infinite_reverse_rh(0.8, 1.5, 0.1);
        let vp = (proj * Mat4::look_at_rh(eye, Vec3::new(35.0, 0.0, 0.0), Vec3::Z)).inverse();
        let s = near_slices(&vp, eye, (min, max), (min, max), 142.0, 2);
        assert!(s[0].0 > 15.0 && s[0].0 < 20.0, "{}", s[0].0);
        assert!(s[0].1.is_some());
    }

    #[test]
    fn cascade_lookup() {
        let f = [5.0, 30.0, 200.0];
        assert_eq!(cascade_of(1.0, &f), 0);
        assert_eq!(cascade_of(5.0, &f), 0);
        assert_eq!(cascade_of(6.0, &f), 1);
        assert_eq!(cascade_of(1e9, &f), 2);
        assert_eq!(cascade_of(1.0, &[]), 0);
    }
}
