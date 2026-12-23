// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Measurement, the same file on the branch and on its base: bytes on the device, build time and
//! frame time of generated models. Written past the test capture, so it reaches the run log.
use super::*;
use std::io::Write;

/// Half the triangles in boxes (walls, slabs), half in curved panels of 200.
fn model(tris: usize) -> Scene {
    let mut meshes = vec![];
    let side = ((tris as f32 / 2.0 / 12.0).sqrt().ceil()) as u32;
    let mut e = 0u32;
    for _ in 0..tris / 2 / 12 {
        let o = Vec3::new((e % side) as f32 * 3.0, (e / side) as f32 * 3.0, 0.0);
        meshes.push(box_mesh(&Aabb { min: o, max: o + Vec3::new(2.0, 0.3, 2.7) }, e, 10));
        e += 1;
    }
    let wide = ((tris as f32 / 2.0 / 200.0).sqrt().ceil()) as u32;
    for k in 0..(tris / 2 / 200) as u32 {
        let at = Vec3::new((k % wide) as f32 * 6.0, -6.0 - (k / wide) as f32 * 6.0, 0.0);
        let mut positions = vec![];
        let mut triangles = vec![];
        for j in 0..=10u32 {
            for i in 0..=10u32 {
                let (x, y) = (i as f32 * 0.5, j as f32 * 0.5);
                positions.push((at + Vec3::new(x, y, x.sin() * y.cos())).into());
            }
        }
        for j in 0..10u32 {
            for i in 0..10u32 {
                let a = j * 11 + i;
                triangles.push([a, a + 1, a + 12]);
                triangles.push([a, a + 12, a + 11]);
            }
        }
        meshes.push(SceneMesh { element: e, tag: 10, positions, triangles });
        e += 1;
    }
    Scene::new(meshes)
}

fn free_gb() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok()))
        .map_or(0, |kb| kb >> 20)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
fn vertex_cost_of_generated_models() {
    let say = |s: String| {
        let _ = writeln!(std::io::stderr(), "VERTEXCOST {s}");
    };
    for (millions, need_gb) in [(1usize, 0u64), (10, 6), (50, 12)] {
        if free_gb() < need_gb {
            say(format!("{millions} M: skipped, {} GB free of the {need_gb} GB it needs", free_gb()));
            continue;
        }
        let rig = match pollster::block_on(crate::synth::rig(wgpu::Backends::PRIMARY, (1280, 720), crate::renderer::Quality::High, Default::default())) {
            Ok(r) => r,
            Err(e) => return say(e),
        };
        let scene = model(millions * 1_000_000);
        let start = web_time::Instant::now();
        let mut r = crate::renderer::Renderer::new(&rig.device, rig.targets(), &scene);
        r.chunks.residency.set_budget(1 << 40);
        r.chunks.build_all(&rig.device);
        let build = start.elapsed().as_secs_f64() * 1e3;
        let mut cam = crate::camera::OrbitCamera::default();
        if let Some(b) = &scene.bounds {
            cam.fit(b, 16.0 / 9.0);
        }
        // the first frames upload and settle
        for _ in 0..3 {
            rig.frame(&mut r, &cam);
        }
        let (mut total, mut cpu) = (vec![], vec![]);
        for _ in 0..5 {
            let t = rig.frame(&mut r, &cam);
            total.push(t.0);
            cpu.push(t.1);
        }
        let (bytes, f) = (r.chunks.residency.used(), r.chunks.frame_stats());
        say(format!(
            "{millions} M ({}): {:.1} MB, {:.1} B/tri, build {build:.0} ms, cpu {:.1} ms, frame {:.1} ms, {} chunks, {} draws, {} tri drawn, median of 5",
            rig.info.name,
            bytes as f64 / 1e6,
            bytes as f64 / (millions * 1_000_000) as f64,
            median(cpu),
            median(total),
            f.chunks,
            f.draws,
            f.triangles,
        ));
    }
}
