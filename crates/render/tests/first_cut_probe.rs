// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not a test: how long the frames take that may compile programs. Built unchanged
//! against v2.1.0 and 2.1.1, so only the public calls both have.

use ddc_render::glam::Vec3;
use ddc_render::{wgpu, Aabb, FrameUniforms, OrbitCamera, Quality, Renderer, Scene, SceneMesh, Targets};
use std::time::Instant;

const SIZE: (u32, u32) = (1280, 720);

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn say(step: &str, value: String) {
    use std::io::Write;
    let line = format!("probe: {} {} {} {} | {step}: {value}", env("PROBE_LABEL"), env("WGPU_BACKEND"), env("PROBE_STYLE"), env("PROBE_ROUND"));
    println!("{line}");
    let _ = std::io::stdout().flush();
}

fn scene() -> (Scene, OrbitCamera) {
    // 10 000 boxes of differing heights on a 100 x 100 grid
    let (n, step, w) = (100_u32, 1.0_f32, 0.35_f32);
    let half = n as f32 * step / 2.0;
    let mut m = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (i as f32 * step - half, j as f32 * step - half);
            let h = 1.0 + ((i * 7 + j * 13) % 11) as f32 * 0.3;
            let p = |k: u32| [x + if k & 1 > 0 { w } else { -w }, y + if k & 2 > 0 { w } else { -w }, if k & 4 > 0 { h } else { 0.0 }];
            let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
            let positions = quads.iter().flatten().map(|&k| p(k)).collect();
            let triangles = (0..6).flat_map(|q| [[q * 4, q * 4 + 1, q * 4 + 2], [q * 4, q * 4 + 2, q * 4 + 3]]).collect();
            m.push(SceneMesh { element: i * n + j + 1, tag: 0, positions, triangles });
        }
    }
    let mut cam = OrbitCamera { pitch: 0.6, yaw: 0.8, ..Default::default() };
    cam.fit(&Aabb { min: Vec3::new(-half, -half, 0.), max: Vec3::new(half, half, 4.) }, 16. / 9.);
    (Scene::new(m), cam)
}

#[test]
fn first_cut_probe() {
    if env("PROBE_STYLE").is_empty() {
        return println!("probe: PROBE_STYLE not set, nothing run");
    }
    let realistic = env("PROBE_STYLE") == "real";
    let start = Instant::now();
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }));
    let Ok(adapter) = adapter else { return say("adapter", "none".into()) };
    let info = adapter.get_info();
    if format!("{:?}", info.backend).to_lowercase() != env("WGPU_BACKEND").replace("vulkan", "vulkan") {
        return say("adapter", format!("other back end {:?}", info.backend));
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
    say("adapter", format!("{} ({:?})", info.name, info.device_type));
    let tex = |format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
    };
    let color_texture = tex(wgpu::TextureFormat::Rgba8UnormSrgb);
    let color = color_texture.create_view(&Default::default());
    let depth = tex(wgpu::TextureFormat::Depth32Float).create_view(&Default::default());
    let (scene, cam) = scene();
    let t = Instant::now();
    let targets = Targets { color: wgpu::TextureFormat::Rgba8UnormSrgb, depth: Some(wgpu::TextureFormat::Depth32Float), samples: 1 };
    let mut r = Renderer::new_on(&device, targets, &scene, &info);
    say("Renderer::new", format!("{} ms", t.elapsed().as_millis()));
    r.chunks.build_all(&device);

    let mut fx = ddc_render::graphics::FrameFx::from_quality(Quality::High);
    (fx.shadows, fx.shadow_px, fx.cascades, fx.realistic) = (false, 0, 1, false);
    let turn = std::cell::Cell::new(0_u32);
    let near = std::cell::Cell::new(1.0_f32);
    let mut frame = |r: &mut Renderer, fx: ddc_render::graphics::FrameFx, cut: Option<f32>| {
        // the camera turns, so that no frame reuses the resting picture
        turn.set(turn.get() + 1);
        let mut cam = cam.clone();
        cam.yaw += (turn.get() % 40) as f32 * 0.005;
        cam.distance *= near.get();
        let t = Instant::now();
        r.set_fx(Some(fx));
        let clip = cut.map(|z| Aabb { min: Vec3::new(-100., -100., -1.), max: Vec3::new(100., 100., z) });
        let u = FrameUniforms::new(&cam, SIZE.0 as f32 / SIZE.1 as f32, None).with_quality(Quality::High).with_clip(clip);
        let mut enc = device.create_command_encoder(&Default::default());
        r.prepare(&device, &queue, &mut enc, &u, SIZE);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            r.draw_view(&mut pass, 0);
        }
        queue.submit([enc.finish()]);
        device.poll(wgpu::PollType::Wait).expect("poll");
        t.elapsed().as_secs_f64() * 1000.0
    };
    frame(&mut r, fx, None);
    say("first picture (from instance)", format!("{} ms", start.elapsed().as_millis()));
    if realistic {
        fx.realistic = true;
        say("first realistic frame", format!("{:.1} ms", frame(&mut r, fx, None)));
    }
    // the first frame after a switch is reported alone, then 20 frames after two to settle
    let mut many = |name: &str, r: &mut Renderer, fx, cut| {
        say(&format!("{name}, first frame"), format!("{:.1} ms", frame(r, fx, cut)));
        for _ in 0..2 {
            frame(r, fx, cut);
        }
        let all: Vec<String> = (0..20).map(|_| format!("{:.1}", frame(r, fx, cut))).collect();
        say(name, format!("frames {}", all.join(",")));
    };
    many("quiet", &mut r, fx, None);
    many("cut", &mut r, fx, Some(1.5));
    (fx.shadows, fx.shadow_px) = (true, 1024);
    many("shadows on", &mut r, fx, None);
    if env("PROBE_ROUND") == "r1" {
        // the picture a user sees: the best shadows asked for, seen from near the ground
        (fx.shadow_px, fx.cascades) = (2048, 4);
        near.set(0.12);
        for _ in 0..3 {
            turn.set(39);
            frame(&mut r, fx, None);
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE.0 * 4 * SIZE.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            color_texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE.0 * 4), rows_per_image: None },
            },
            wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |m| m.expect("map"));
        device.poll(wgpu::PollType::Wait).expect("poll");
        let name = format!("out/picture-{}-{}-{}.rgba", env("PROBE_STYLE"), env("WGPU_BACKEND"), env("PROBE_LABEL"));
        // the test runs in the crate's folder or the root, whichever started it
        std::fs::write(&name, &buffer.slice(..).get_mapped_range()[..]).expect("picture");
    }
}
