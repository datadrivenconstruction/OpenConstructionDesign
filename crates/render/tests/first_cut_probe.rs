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
    let quad = |element, p: [[f32; 3]; 4]| SceneMesh { element, tag: 0, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
    let (a, h) = (0.5_f32, 2.0_f32);
    let mut m = vec![
        quad(1, [[-3., -3., 0.], [3., -3., 0.], [3., 3., 0.], [-3., 3., 0.]]),
        quad(2, [[-a, -a, h], [a, -a, h], [a, a, h], [-a, a, h]]),
    ];
    let c = [[-a, -a], [a, -a], [a, a], [-a, a]];
    for k in 0..4 {
        let (p, q) = (c[k], c[(k + 1) % 4]);
        m.push(quad(2, [[p[0], p[1], 0.], [q[0], q[1], 0.], [q[0], q[1], h], [p[0], p[1], h]]));
    }
    let mut cam = OrbitCamera { pitch: 0.5, yaw: 0.8, ..Default::default() };
    cam.fit(&Aabb { min: Vec3::new(-3., -3., 0.), max: Vec3::new(3., 3., h) }, 16. / 9.);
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
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let (color, depth) = (tex(wgpu::TextureFormat::Rgba8UnormSrgb), tex(wgpu::TextureFormat::Depth32Float));
    let (scene, cam) = scene();
    let t = Instant::now();
    let targets = Targets { color: wgpu::TextureFormat::Rgba8UnormSrgb, depth: Some(wgpu::TextureFormat::Depth32Float), samples: 1 };
    let mut r = Renderer::new(&device, targets, &scene);
    say("Renderer::new", format!("{} ms", t.elapsed().as_millis()));
    r.set_adapter(&info);
    r.chunks.build_all(&device);

    let mut fx = ddc_render::graphics::FrameFx::from_quality(Quality::High);
    (fx.shadows, fx.shadow_px, fx.cascades, fx.realistic) = (false, 0, 1, false);
    let frame = |r: &mut Renderer, fx: ddc_render::graphics::FrameFx, cut: Option<f32>| {
        let t = Instant::now();
        r.set_fx(Some(fx));
        let clip = cut.map(|z| Aabb { min: Vec3::new(-10., -10., -1.), max: Vec3::new(10., 10., z) });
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
        t.elapsed().as_millis()
    };
    let longest = |r: &mut Renderer, fx, cut| (0..5).map(|_| frame(r, fx, cut)).max().unwrap_or(0);

    frame(&mut r, fx, None);
    say("first picture (from instance)", format!("{} ms", start.elapsed().as_millis()));
    say("quiet", format!("longest {} ms", longest(&mut r, fx, None)));
    if realistic {
        fx.realistic = true;
        say("first realistic frame", format!("{} ms", frame(&mut r, fx, None)));
        say("realistic quiet", format!("longest {} ms", longest(&mut r, fx, None)));
    }
    say("first cut", format!("longest {} ms", longest(&mut r, fx, Some(1.5))));
    (fx.shadows, fx.shadow_px) = (true, 1024);
    say("shadows on, 1 map", format!("longest {} ms", longest(&mut r, fx, Some(1.5))));
    (fx.shadow_px, fx.cascades) = (2048, 4);
    say("shadows, cascades", format!("longest {} ms", longest(&mut r, fx, Some(1.5))));
    say("second cut", format!("longest {} ms", longest(&mut r, fx, Some(1.0))));
    say("cut removed", format!("longest {} ms", longest(&mut r, fx, None)));
}
