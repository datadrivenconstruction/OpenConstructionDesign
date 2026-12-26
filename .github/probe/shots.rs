// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of edges in the places they are easily lost, 4 samples and 1 sample a pixel.
use ddc_render::glam::{Mat4, Vec3};
use ddc_render::headless::{render_rgba, Look};
use ddc_render::scene::{Aabb, SceneMesh};
use ddc_render::{synth, Inst, Instanced, OrbitCamera, Scene, VisualStyle};
use std::{io::Write, sync::Arc};

fn block(element: u32, a: Vec3, b: Vec3) -> SceneMesh {
    SceneMesh {
        element,
        tag: 0,
        positions: (0..8usize).map(|k| [[a, b][k & 1].x, [a, b][k >> 1 & 1].y, [a, b][k >> 2 & 1].z]).collect(),
        triangles: vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
            [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ],
    }
}

fn group(key: u64, size: Vec3, at: Vec<Vec3>, element: &mut u32) -> Instanced {
    let inst = at.into_iter().map(|p| {
        *element += 1;
        Inst { m: Mat4::from_translation(p), element: *element }
    });
    Instanced::new(key, Arc::new(block(0, -size * 0.5, size * 0.5)), inst.collect())
}

/// Railings: thin posts, rails and bolts.
fn thin() -> Scene {
    let mut e = 0;
    let (mut posts, mut rails, mut bolts) = (vec![], vec![], vec![]);
    for row in 0..5 {
        for k in 0..160 {
            let (x, y) = (row as f32 * 6.0 - 12.0, k as f32 * 1.25 - 100.0);
            posts.push(Vec3::new(x, y, 6.55));
            rails.push(Vec3::new(x, y + 0.625, 7.12));
            bolts.push(Vec3::new(x + 0.08, y, 6.03));
        }
    }
    Scene::new(vec![]).with_instanced(vec![
        group(1, Vec3::new(0.06, 0.06, 1.1), posts, &mut e),
        group(2, Vec3::new(0.05, 1.25, 0.04), rails, &mut e),
        group(3, Vec3::new(0.05, 0.05, 0.04), bolts, &mut e),
    ])
}

/// A wall and a slab with bodies flush with their faces, 20 mm under them, and behind them.
fn covered() -> Scene {
    let mut e = 100;
    let (mut a, mut bars) = (vec![], vec![]);
    for i in 0..192 {
        a.push(Vec3::new((i % 16) as f32 * 1.2 - 9.1, [0.1, 0.12, 3.0][i / 64], (i / 16 % 4) as f32 * 1.3 + 0.6));
    }
    for i in 0..60 {
        bars.push(Vec3::new(i as f32 * 0.33 - 9.8, -4.0, [-0.006, -0.026, -0.15][i % 3]));
    }
    Scene::new(vec![
        block(1, Vec3::new(-10., 0., 0.), Vec3::new(10., 0.3, 5.5)),
        block(2, Vec3::new(-10., -8., -0.3), Vec3::new(10., 0., 0.)),
        block(3, Vec3::new(-3., -5., 0.), Vec3::new(-2., -4., 2.5)),
    ])
    .with_instanced(vec![group(1, Vec3::new(0.7, 0.2, 0.8), a, &mut e), group(2, Vec3::new(0.012, 7.0, 0.012), bars, &mut e)])
}

/// The covered scene behind and between panes: one before the wall, one lying over the bars.
fn glazed() -> Scene {
    let mut s = covered();
    let mut panes = vec![
        block(11, Vec3::new(-9., -1.5, 0.1), Vec3::new(3., -1.45, 4.)),
        block(12, Vec3::new(-6., -7., 0.4), Vec3::new(8., -2., 0.44)),
        block(13, Vec3::new(4., 0.1, 1.), Vec3::new(8., 0.2, 3.)),
    ];
    for p in &mut panes {
        p.tag = ddc_render::scene::tag_rgb([120, 170, 200], true);
    }
    s.meshes.extend(panes.into_iter().map(Arc::new));
    let inst = std::mem::take(&mut s.instanced);
    Scene::shared(s.meshes).with_instanced(inst)
}

/// A row of slats and a pair of slabs, all 8 mm apart, bars crossing behind both 1.5 m deeper:
/// from the cameras of `gap_*` a gap is narrower than a pixel and only bars and sky lie behind it.
fn gaps() -> Scene {
    let mut e = 500;
    let (mut slats, mut bars, mut fins) = (vec![], vec![], vec![]);
    for i in 0..150 {
        slats.push(Vec3::new(i as f32 * 0.15 - 11.2, 0.0, 14.0));
    }
    for i in 0..80 {
        bars.push(Vec3::new(0.0, 1.5, i as f32 * 0.25 + 4.0));
        fins.push(Vec3::new(i as f32 * 0.28 - 11.2, 1.9, 14.0));
    }
    let pair = |e, x: f32| block(e, Vec3::new(x, -4.0, 4.5), Vec3::new(x + 5.0, -3.8, 9.5));
    Scene::new(vec![pair(301, -5.008), pair(302, 0.0)]).with_instanced(vec![
        group(1, Vec3::new(0.142, 0.08, 8.0), slats, &mut e),
        group(2, Vec3::new(24.0, 0.1, 0.1), bars, &mut e),
        group(3, Vec3::new(0.06, 0.2, 20.0), fins, &mut e),
    ])
}

fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let cam = |target: Vec3, yaw: f32, pitch: f32, distance: f32| OrbitCamera { target, yaw, pitch, distance, scene_radius: 120.0, ..Default::default() };
    let (thin, covered, glazed, gaps) = (thin(), covered(), glazed(), gaps());
    let high = Vec3::new(0., 0., 13.);
    let many = synth::generate(&synth::SynthSpec { elements: 3000, tris_per_element: 100, ..Default::default() });
    let b: Aabb = many.bounds.unwrap();
    let mut far = OrbitCamera::default();
    far.fit(&b, 16.0 / 9.0);
    let mut near = far.clone();
    near.distance *= 0.12;
    let up = Vec3::new(0., 0., 8.);
    let face = -std::f32::consts::FRAC_PI_2;
    let mid = Vec3::new(0., -2., 1.5);
    let views = [
        ("thin_near", &thin, cam(up, face + 0.25, 0.06, 14.0)),
        ("thin_mid", &thin, cam(up, face + 0.25, 0.06, 90.0)),
        ("thin_far", &thin, cam(up, face + 0.25, 0.06, 420.0)),
        ("covered_front", &covered, cam(mid, face, 0.25, 18.0)),
        ("covered_grazing", &covered, cam(mid, face + 1.35, 0.05, 16.0)),
        ("covered_top", &covered, cam(mid, face + 0.4, 1.2, 16.0)),
        ("covered_far", &covered, cam(mid, face + 0.4, 0.3, 160.0)),
        ("many_far", &many, far.clone()),
        ("many_near", &many, near.clone()),
        ("box_covered", &covered, cam(mid, face + 0.4, 0.5, 18.0)),
        ("box_covered_grazing", &covered, cam(mid, face + 1.35, 0.05, 16.0)),
        ("box_many", &many, far),
        ("glass_front", &glazed, cam(mid, face, 0.25, 18.0)),
        ("glass_top", &glazed, cam(mid, face + 0.4, 1.2, 16.0)),
        ("gap_slats_far", &gaps, cam(high, face + 0.07, 0.03, 60.0)),
        ("gap_slats_slant", &gaps, cam(high, face + 0.2, 0.12, 95.0)),
        ("gap_pair", &gaps, cam(Vec3::new(0., -3.9, 7.), face + 0.012, 0.05, 14.0)),
        ("gap_pair_far", &gaps, cam(Vec3::new(0., -3.9, 7.), face + 0.004, 0.02, 40.0)),
        ("box_glass", &glazed, cam(mid, face + 0.4, 0.5, 18.0)),
    ];
    for (name, scene, cam) in views {
        if std::env::var("SHOT").is_ok_and(|n| n != name) {
            continue;
        }
        // the box cuts walls, slabs and the bodies in and under them
        let whole = scene.bounds.unwrap();
        let (c, h) = ((whole.min + whole.max) * 0.5, (whole.max - whole.min) * 0.27);
        let clip = name.starts_with("box_").then(|| [c.x - h.x, c.y - h.y, c.z - h.z, c.x + h.x, c.y + h.y, c.z + h.z]);
        for one in [false, true] {
            let look = Look { realistic: one, style: if one { VisualStyle::Realistic } else { VisualStyle::default() }, frames: 1, clip, ..Default::default() };
            let p = render_rgba(scene, &cam, (1280, 720), &look).unwrap();
            let mut f = std::fs::File::create(format!("{dir}/{name}_{}.ppm", if one { "s1" } else { "s4" })).unwrap();
            write!(f, "P6 {} {} 255\n", p.w, p.h).unwrap();
            let rgb: Vec<u8> = p.rgba.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
            f.write_all(&rgb).unwrap();
        }
    }
}
