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

/// Boxes of different sizes, each a mesh of its own.
fn small_boxes(n: u32) -> Scene {
    Scene::new(
        (0..n)
            .map(|e| {
                let o = Vec3::new((e % 200) as f32 * 2.0, (e / 200) as f32 * 2.0, 0.0);
                let d = Vec3::new(0.3 + (e % 197) as f32 * 0.005, 0.3 + (e / 197) as f32 * 0.005, 0.5);
                box_mesh(&Aabb { min: o, max: o + d }, e, 10)
            })
            .collect(),
    )
}

/// `protos` different grids of `cells` by `cells` quads, each placed `times` times side by side.
fn repeated(protos: u32, times: u32, cells: u32) -> Scene {
    let mut meshes = vec![];
    for p in 0..protos {
        let step = (0.8 + (p % 997) as f32 * 0.001) / cells as f32;
        for k in 0..times {
            let at = Vec3::new((p % 50) as f32 * 9.0 + (k % 4) as f32 * 1.5, (p / 50) as f32 * 9.0 + (k / 4) as f32 * 1.5, 0.0);
            let (mut positions, mut triangles) = (vec![], vec![]);
            for j in 0..=cells {
                for i in 0..=cells {
                    let (x, y) = (i as f32 * step, j as f32 * step);
                    positions.push((at + Vec3::new(x, y, (x * 9.0).sin() * (y * 9.0).cos() * 0.1)).into());
                }
            }
            for j in 0..cells {
                for i in 0..cells {
                    let a = j * (cells + 1) + i;
                    triangles.push([a, a + 1, a + cells + 2]);
                    triangles.push([a, a + cells + 2, a + cells + 1]);
                }
            }
            meshes.push(SceneMesh { element: meshes.len() as u32, tag: 10, positions, triangles });
        }
    }
    Scene::new(meshes)
}

fn say(s: String) {
    let _ = writeln!(std::io::stderr(), "VERTEXCOST {s}");
}

fn measure(name: &str, scene: Scene) {
    let rig = match pollster::block_on(crate::synth::rig(wgpu::Backends::PRIMARY, (1280, 720), crate::renderer::Quality::High, Default::default())) {
        Ok(r) => r,
        Err(e) => return say(e),
    };
    let start = web_time::Instant::now();
    let mut r = crate::renderer::Renderer::new(&rig.device, rig.targets(), &scene);
    r.set_placement_cull(&rig.device, Some(wgpu::DownlevelFlags::all()));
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
        "{name} ({}, multi-draw {}): {bytes} bytes, build {build:.0} ms, cpu {:.2} ms, frame {:.1} ms, {} chunks, {} draws, {} tri drawn, median of 5",
        rig.info.name,
        rig.device.features().contains(wgpu::Features::MULTI_DRAW_INDIRECT),
        median(cpu),
        median(total),
        f.chunks,
        f.draws,
        f.triangles,
    ));
}

#[test]
fn vertex_cost_of_generated_models() {
    measure("40000 different boxes", small_boxes(40_000));
    measure("2000 groups of 16 boxes", repeated(2000, 16, 2));
    measure("10 groups of several segments", repeated(10, 9, 200));
    for (millions, need_gb) in [(1usize, 0u64), (10, 6), (50, 12)] {
        if free_gb() < need_gb {
            say(format!("{millions} M: skipped, {} GB free of the {need_gb} GB it needs", free_gb()));
            continue;
        }
        measure(&format!("{millions} M"), model(millions * 1_000_000));
    }
}
