// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What window glass mirrors in the realistic style.

use super::*;
use crate::graphics::FrameFx;
use crate::style::SkyPreset;
use crate::test_env::gpu_skipped;
use glam::Vec3;

const PX: u32 = 128;
const PANE: [[f32; 3]; 4] = [[-1.5, -0.05, 0.8], [1.5, -0.05, 0.8], [1.5, -0.05, 2.6], [-1.5, -0.05, 2.6]];

/// A matt grey wall with a pane before it, seen from above: the pane mirrors the ground at its foot.
fn facade() -> (Scene, OrbitCamera) {
    let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
    let wall = quad(1, crate::scene::tag_rgb([150; 3], false), [[-4., 0., 0.], [4., 0., 0.], [4., 0., 4.], [-4., 0., 4.]]);
    let cam = OrbitCamera {
        target: Vec3::new(0.0, 0.0, 1.0),
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: 0.45,
        distance: 12.0,
        scene_radius: 5.0,
        ..Default::default()
    };
    (Scene::new(vec![wall, quad(2, crate::scene::TAG_GLASS, PANE)]), cam)
}

/// The finished picture; without the glow, which would carry light from the pane to its neighbours.
fn picture(sky: Option<SkyPreset>, mirrors: bool) -> Option<Vec<u8>> {
    let (s, cam) = facade();
    let mut v = Views::new(&s, 1, (PX, PX)).ok()?;
    if !v.r.hdr_available() {
        return None;
    }
    v.sky = sky;
    v.clear = wgpu::Color::WHITE;
    v.fx = Some(FrameFx { samples: 1, realistic: true, accum: 8, bloom: false, reflections: mirrors, live_ssr: false, ..FrameFx::from_quality(Quality::High) });
    for _ in 0..crate::perf::LADDER as usize + 12 {
        v.frame(std::slice::from_ref(&cam));
    }
    assert_eq!(v.r.accumulated(), 8, "the picture is finished");
    Some(v.frame(std::slice::from_ref(&cam)).remove(0))
}

/// Pixels well inside the pane, and pixels clear of it by two.
fn split() -> (Vec<usize>, Vec<usize>) {
    let vp = facade().1.view_proj(1.0);
    let at = PANE.map(|p| {
        let c = vp * Vec3::from(p).extend(1.0);
        ((c.x / c.w * 0.5 + 0.5) * PX as f32, (0.5 - c.y / c.w * 0.5) * PX as f32)
    });
    let ends = |f: fn(&(f32, f32)) -> f32| at.iter().map(f).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let ((x0, x1), (y0, y1)) = (ends(|p| p.0), ends(|p| p.1));
    let inside = |k: usize, by: f32| {
        let (x, y) = ((k as u32 % PX) as f32 + 0.5, (k as u32 / PX) as f32 + 0.5);
        x > x0 + by && x < x1 - by && y > y0 + by && y < y1 - by
    };
    let all = 0..(PX * PX) as usize;
    (all.clone().filter(|&k| inside(k, 4.0)).collect(), all.filter(|&k| !inside(k, -2.0)).collect())
}

/// How far green stands above the mean of red and blue over `of`.
fn green(img: &[u8], of: &[usize]) -> f32 {
    let sum: i32 = of.iter().map(|k| 2 * i32::from(img[k * 4 + 1]) - i32::from(img[k * 4]) - i32::from(img[k * 4 + 2])).sum();
    sum as f32 / (2 * of.len()) as f32
}

/// Without a painted meadow no pane mirrors one: its tint stays that of the pane without screen
/// mirrors. The mirrors, and so what they find, change no other pixel.
#[test]
fn a_pane_mirrors_no_meadow_the_picture_does_not_have() {
    let (Some(plain), Some(mirrored)) = (picture(None, false), picture(None, true)) else {
        return gpu_skipped("no picture or no HDR targets");
    };
    let (pane, rest) = split();
    assert!(pane.len() > 200 && rest.len() > 2000, "{} {}", pane.len(), rest.len());
    let same = |k: &usize| plain[k * 4..k * 4 + 4] == mirrored[k * 4..k * 4 + 4];
    assert!(pane.iter().filter(|k| !same(k)).count() > pane.len() / 4, "the mirrors show in the pane");
    let (a, b) = (green(&plain, &pane), green(&mirrored, &pane));
    assert!((b - a).abs() < 3.0, "tint of the pane: {a} without mirrors, {b} with them");
    assert_eq!(rest.iter().filter(|k| !same(k)).count(), 0, "pixels beside the pane");
}

/// With the meadow painted the pane still mirrors it.
#[test]
fn a_pane_mirrors_the_painted_meadow() {
    let Some(img) = picture(Some(SkyPreset::Noon), true) else {
        return gpu_skipped("no picture or no HDR targets");
    };
    let tint = green(&img, &split().0);
    assert!(tint > 3.0, "tint of the pane {tint}");
}
