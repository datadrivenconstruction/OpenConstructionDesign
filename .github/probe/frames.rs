// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_render::{graphics::FrameFx, synth, Quality, VisualStyle};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |k: usize| a[k].parse::<u32>().unwrap();
    // name elements samples edges width height frames
    let spec = synth::SynthSpec { elements: n(2) as usize, tris_per_element: 100, ..Default::default() };
    let mut scene = synth::generate(&spec);
    // `wide`: two far marks, the model fills a small part of the picture; `loose`: posts on open
    // ground, sky or ground beside almost every edge
    let kind = std::env::var("KIND").unwrap_or_default();
    let block = |element: u32, c: [f32; 3], h: [f32; 3]| ddc_render::scene::SceneMesh {
        element,
        tag: 0,
        positions: (0..8usize).map(|k| [0, 1, 2].map(|i| c[i] + if k >> i & 1 == 1 { h[i] } else { -h[i] })).collect(),
        triangles: vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
            [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ],
    };
    if kind == "wide" {
        let b = scene.bounds.unwrap();
        let (c, h) = ((b.min + b.max) * 0.5, (b.max - b.min) * 0.5);
        for (k, s) in [(1u32, -2.2f32), (2, 2.2)] {
            let at = [c.x + h.x * s, c.y + h.y * s, b.min.z + 0.5];
            scene.meshes.push(std::sync::Arc::new(block(9_000_000 + k, at, [0.5; 3])));
        }
        let inst = std::mem::take(&mut scene.instanced);
        scene = ddc_render::Scene::shared(scene.meshes).with_instanced(inst);
    }
    if kind == "loose" {
        let n = (spec.elements as f32).sqrt() as u32;
        let inst = (0..n * n).map(|k| ddc_render::Inst {
            m: ddc_render::glam::Mat4::from_translation(ddc_render::glam::Vec3::new((k % n) as f32 * 3.0, (k / n) as f32 * 3.0, 3.0)),
            element: k + 1,
        });
        let post = std::sync::Arc::new(block(0, [0.0; 3], [0.3, 0.3, 3.0]));
        scene = ddc_render::Scene::new(vec![]).with_instanced(vec![ddc_render::Instanced::new(1, post, inst.collect())]);
    }
    let fx = FrameFx { samples: n(3), edges: n(4) != 0, ..FrameFx::from_quality(Quality::High) };
    let r = synth::bench_fx(&scene, (n(5), n(6)), n(7), VisualStyle::default(), fx).unwrap();
    println!(
        "FRAMES {kind:5} {} n={} samples={} edges={} {}x{} moving={:.1} still={:.1} cpu={:.1} draws={} tris={} | {}",
        a[1], a[2], a[3], a[4], a[5], a[6], r.moving.p50_ms, r.still.p50_ms, r.moving.cpu_p50_ms, r.moving.last.draws, r.moving.last.triangles, r.adapter
    );
}
