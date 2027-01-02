// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offscreen render without a window: frame timing and pixel readback — for reports and tests.

use crate::camera::OrbitCamera;
use crate::renderer::{FrameUniforms, Quality, Renderer, Targets};
use crate::scene::{Scene, NO_SELECTION};
use web_time::Instant;

#[derive(Debug)]
pub struct Report {
    pub adapter: String,
    pub frames: u32,
    pub avg_ms: f64,
    pub fps: f64,
    /// RGBA of the pixel at `probe` after the last frame.
    pub probe_rgba: [u8; 4],
}

pub const CLEAR: [u8; 4] = [245, 246, 248, 255];

pub fn run(
    scene: &Scene,
    cam: &OrbitCamera,
    size: (u32, u32),
    frames: u32,
    selected: Option<u32>,
    probe: (u32, u32),
) -> Result<Report, String> {
    run_with(scene, cam, size, frames, selected, probe, Quality::High)
}

/// `run` with a given effects quality (frame timing per quality level).
pub fn run_with(
    scene: &Scene,
    cam: &OrbitCamera,
    size: (u32, u32),
    frames: u32,
    selected: Option<u32>,
    probe: (u32, u32),
    quality: Quality,
) -> Result<Report, String> {
    pollster::block_on(run_async(
        scene, cam, size, frames, selected, &[], probe, quality, None,
    ))
}

/// `run_with` at High quality with a given number of sun shadow cascades (frame timing).
pub fn run_cascades(scene: &Scene, cam: &OrbitCamera, size: (u32, u32), frames: u32, cascades: u32) -> Result<Report, String> {
    pollster::block_on(run_async(scene, cam, size, frames, None, &[], (0, 0), Quality::High, Some(cascades)))
}

/// One frame with a whole selection set (merged ranges, `selset`).
pub fn run_selection(
    scene: &Scene,
    cam: &OrbitCamera,
    size: (u32, u32),
    set: &[(u32, u32)],
    probe: (u32, u32),
) -> Result<Report, String> {
    let first = set.first().map(|r| r.0);
    pollster::block_on(run_async(
        scene,
        cam,
        size,
        1,
        first,
        set,
        probe,
        Quality::High,
        None,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn run_async(
    scene: &Scene,
    cam: &OrbitCamera,
    (w, h): (u32, u32),
    frames: u32,
    selected: Option<u32>,
    set: &[(u32, u32)],
    (px, py): (u32, u32),
    quality: Quality,
    cascades: Option<u32>,
) -> Result<Report, String> {
    #[cfg(test)]
    let creating = crate::test_env::one_device_at_a_time();
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
        // validation layers of some drivers crash without a window
        flags: wgpu::InstanceFlags::empty(),
        ..Default::default()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|e| format!("no adapter: {e}"))?;
    let _soft = crate::soft_device::hold(&adapter.get_info());
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await
        .map_err(|e| format!("no device: {e}"))?;
    #[cfg(test)]
    drop(creating);
    let color_format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let depth_format = wgpu::TextureFormat::Depth32Float;
    let tex = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = tex(
        color_format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = tex(depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let (cv, dv) = (
        color.create_view(&Default::default()),
        depth.create_view(&Default::default()),
    );
    let mut renderer = Renderer::new_on(
        &device,
        Targets {
            color: color_format,
            depth: Some(depth_format),
            samples: 1,
        },
        scene,
        &adapter.get_info(),
    );
    renderer.set_selection(std::sync::Arc::from(set.to_vec()));
    if let Some(n) = cascades {
        renderer.set_fx(Some(crate::graphics::FrameFx { cascades: n, ..crate::graphics::FrameFx::from_quality(quality) }));
    }
    // the report and pixel probe must not depend on the pace of background building
    renderer.chunks.build_all(&device);
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let aspect = w as f32 / h as f32;
    let clear = wgpu::Color {
        r: srgb_to_linear(CLEAR[0]),
        g: srgb_to_linear(CLEAR[1]),
        b: srgb_to_linear(CLEAR[2]),
        a: 1.0,
    };
    let mut cam = cam.clone();
    let frames = frames.max(1);
    let t0 = Instant::now();
    for f in 0..frames {
        // slight orbit so the frames are not identical
        if f > 0 {
            cam.orbit(0.5, 0.0);
        }
        let mut enc = device.create_command_encoder(&Default::default());
        let u = FrameUniforms::new(&cam, aspect, selected).with_quality(quality);
        renderer.prepare(&device, &queue, &mut enc, &u, (w, h));
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ddc-offscreen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cv,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            renderer.draw(&mut pass);
        }
        if f + 1 == frames {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &color,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: px.min(w - 1),
                        y: py.min(h - 1),
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(1),
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.submit([enc.finish()]);
        device
            .poll(wgpu::PollType::Wait)
            .map_err(|e| format!("poll: {e}"))?;
    }
    let total = t0.elapsed().as_secs_f64();
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait)
        .map_err(|e| format!("poll: {e}"))?;
    let px = {
        let d = slice.get_mapped_range();
        [d[0], d[1], d[2], d[3]]
    };
    readback.unmap();
    Ok(Report {
        adapter: format!(
            "{} ({:?})",
            adapter.get_info().name,
            adapter.get_info().backend
        ),
        frames,
        avg_ms: total * 1000.0 / frames as f64,
        fps: frames as f64 / total,
        probe_rgba: px,
    })
}

/// One finished frame: RGBA8 rows, sRGB-encoded, top row first.
#[derive(Clone, Debug)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// How a frame of `render_rgba` looks beyond the camera.
#[derive(Clone, Copy, Debug)]
pub struct Look<'a> {
    /// Element ranges `[start, end)` drawn in the selection colour.
    pub highlight: &'a [(u32, u32)],
    /// Selection colour; `None` keeps the app's.
    pub accent: Option<[u8; 4]>,
    /// Section box `[x0, y0, z0, x1, y1, z1]`: only what lies inside is drawn.
    pub clip: Option<[f32; 6]>,
    /// Turn of the section box about Z, radians.
    pub turn: f32,
    /// Section plane at any angle, beside the box.
    pub plane: Option<crate::HalfSpace>,
    pub quality: Quality,
    /// Lit with the realistic pipeline (flat colours, no image textures).
    pub realistic: bool,
    pub style: crate::style::VisualStyle,
    /// Sun of a place and a moment; `None` keeps the fixed studio light.
    pub sun: Option<crate::sun::SunAt>,
    /// Samples a realistic frame averages (sub-pixel shifts, the sun's disc, turned occlusion
    /// kernels); 1 draws it once.
    pub frames: u32,
    /// Glow around HDR highlights of a realistic frame.
    pub bloom: bool,
    /// Daylight of a realistic frame, with the sky painted behind the model; with `sun` the
    /// preset keeps that sun and gives only its air. `None` keeps the default look.
    pub sky: Option<crate::style::SkyPreset>,
    /// Screen-space reflections on the accumulated samples of a realistic frame.
    pub reflections: bool,
    /// Picture settings of a realistic frame; `None` the plain ones.
    pub grade: Option<crate::grade::Grade>,
    /// Category coverage (`FrameUniforms::with_categories`); `None` draws every category as it is.
    pub cats: Option<[f32; 16]>,
    /// Sun shadow cascades; `None` keeps the quality's own (`FrameFx::from_quality`).
    pub cascades: Option<u32>,
}

impl Default for Look<'_> {
    fn default() -> Self {
        Look {
            highlight: &[],
            accent: None,
            clip: None,
            turn: 0.0,
            plane: None,
            quality: Quality::High,
            realistic: false,
            style: crate::style::VisualStyle::default(),
            sun: None,
            frames: crate::accum::ACCUM_FRAMES,
            bloom: true,
            sky: None,
            reflections: true,
            grade: None,
            cats: None,
            cascades: None,
        }
    }
}

/// `render_rgba_on` on a device of its own: for callers that have none.
pub fn render_rgba(
    scene: &Scene,
    cam: &OrbitCamera,
    size: (u32, u32),
    look: &Look<'_>,
) -> Result<Image, String> {
    on_own_device(|device, queue, info| render_rgba_on(device, queue, info, scene, cam, size, look))
}

/// Runs `draw` on a device opened for it alone.
fn on_own_device<T>(draw: impl FnOnce(&wgpu::Device, &wgpu::Queue, &wgpu::AdapterInfo) -> Result<T, String>) -> Result<T, String> {
    on_device_of(wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY), draw)
}

/// `on_own_device` on one of `backends`.
fn on_device_of<T>(backends: wgpu::Backends, draw: impl FnOnce(&wgpu::Device, &wgpu::Queue, &wgpu::AdapterInfo) -> Result<T, String>) -> Result<T, String> {
    pollster::block_on(async {
        #[cfg(test)]
        let creating = crate::test_env::one_device_at_a_time();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::empty(),
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("no adapter: {e}"))?;
        let _soft = crate::soft_device::hold(&adapter.get_info());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .map_err(|e| format!("no device: {e}"))?;
        #[cfg(test)]
        drop(creating);
        draw(&device, &queue, &adapter.get_info())
    })
}

/// The scene from `cam` into RGBA pixels on the caller's device: the renderer of the window,
/// no window. Two passes, so effects that settle over a frame have settled; a realistic frame
/// then gathers `look.frames` samples.
pub fn render_rgba_on(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    info: &wgpu::AdapterInfo,
    scene: &Scene,
    cam: &OrbitCamera,
    (w, h): (u32, u32),
    look: &Look<'_>,
) -> Result<Image, String> {
    let rgba = render_bytes_on(device, queue, info, scene, cam, (w, h), look, wgpu::TextureFormat::Rgba8UnormSrgb)?;
    Ok(Image { w, h, rgba })
}

/// What `look` asks of a frame, with the light of the room the camera stands in.
fn uniforms_of(scene: &Scene, cam: &OrbitCamera, aspect: f32, look: &Look<'_>) -> FrameUniforms {
    let mut u = FrameUniforms::new(cam, aspect, None).with_quality(look.quality).with_style(look.style);
    if let Some(c) = &look.cats {
        u = u.with_categories(c);
    }
    if let Some(at) = look.sun {
        u = u.with_sun(at);
    }
    if let Some(p) = look.sky {
        u = match look.sun {
            Some(_) => u.with_atmosphere(p.atmosphere()),
            None => u.with_sky_preset(p),
        };
        u = u.with_painted_sky(true);
    }
    if let (true, Some(g)) = (look.realistic, look.grade.as_ref()) {
        u = u.with_grade(g);
    }
    if look.realistic && !cam.ortho {
        let eye = cam.eye();
        u = u.with_room(crate::room::around(scene, &crate::room::panes(scene), eye).as_ref());
    }
    match look.highlight {
        [] => {}
        [r] => u.sel = [r.0, r.1, NO_SELECTION, NO_SELECTION],
        set => u = u.with_selection_set(set, 1),
    }
    if let Some(c) = look.accent {
        let l = |v: u8| srgb_to_linear(v) as f32;
        u.accent = [l(c[0]), l(c[1]), l(c[2]), 1.0];
    }
    if let Some(b) = look.clip {
        u.clip_min = [b[0], b[1], b[2], 1.0];
        u.clip_max = [b[3], b[4], b[5], 1.0];
    }
    u.with_cut(look.turn, look.plane)
}

/// The pixels of `render_rgba_on` as a target of `color_format` holds them, rows without padding.
#[allow(clippy::too_many_arguments)]
fn render_bytes_on(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    info: &wgpu::AdapterInfo,
    scene: &Scene,
    cam: &OrbitCamera,
    (w, h): (u32, u32),
    look: &Look<'_>,
    color_format: wgpu::TextureFormat,
) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 {
        return Err("empty frame".into());
    }
    let texel = color_format.block_copy_size(None).ok_or("no pixel size")?;
    let depth_format = wgpu::TextureFormat::Depth32Float;
    let tex = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = tex(
        color_format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = tex(depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let (cv, dv) = (
        color.create_view(&Default::default()),
        depth.create_view(&Default::default()),
    );
    let mut renderer = Renderer::new_on(
        device,
        Targets {
            color: color_format,
            depth: Some(depth_format),
            samples: 1,
        },
        scene,
        info,
    );
    // a picture converges fully, on a software rasteriser too
    renderer.accum_cap = None;
    renderer.set_all_edges(true);
    renderer.set_selection(std::sync::Arc::from(look.highlight.to_vec()));
    if let (Some(n), false) = (look.cascades, look.realistic) {
        renderer.set_fx(Some(crate::graphics::FrameFx { cascades: n, ..crate::graphics::FrameFx::from_quality(look.quality) }));
    }
    if look.realistic {
        let fx = crate::graphics::FrameFx {
            cascades: look.cascades.unwrap_or(crate::graphics::FrameFx::from_quality(look.quality).cascades),
            samples: 1,
            realistic: true,
            accum: look.frames.max(1),
            bloom: look.bloom,
            reflections: look.reflections,
            ..crate::graphics::FrameFx::from_quality(look.quality)
        };
        renderer.set_fx(Some(fx));
    }
    renderer.chunks.build_all(device);
    let row = padded_row(w, texel);
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: row as u64 * h as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let u = uniforms_of(scene, cam, w as f32 / h as f32, look);
    let clear = wgpu::Color {
        r: srgb_to_linear(CLEAR[0]),
        g: srgb_to_linear(CLEAR[1]),
        b: srgb_to_linear(CLEAR[2]),
        a: 1.0,
    };
    // samples start once the view has settled (`perf::LADDER` still frames)
    let most = if look.realistic { 2 + crate::perf::LADDER + 8 + look.frames.max(1) } else { 2 };
    for pass_no in 0..most {
        let mut enc = device.create_command_encoder(&Default::default());
        renderer.prepare(device, queue, &mut enc, &u, (w, h));
        let last = pass_no + 1 == most || (pass_no >= 1 && !renderer.accumulating());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ddc-offscreen-rgba"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cv,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            renderer.draw(&mut pass);
        }
        if last {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &color,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.submit([enc.finish()]);
        device
            .poll(wgpu::PollType::Wait)
            .map_err(|e| format!("poll: {e}"))?;
        if last {
            break;
        }
    }
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait)
        .map_err(|e| format!("poll: {e}"))?;
    let rgba = {
        let d = slice.get_mapped_range();
        unpadded(&d, (w, h), texel)
    };
    readback.unmap();
    Ok(rgba)
}

/// Bytes of a picture row in a readback buffer: the copy wants them in whole steps of 256.
pub(crate) fn padded_row(w: u32, texel: u32) -> u32 {
    (w * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// The picture of a readback buffer laid out by `padded_row`, rows close together.
pub(crate) fn unpadded(d: &[u8], (w, h): (u32, u32), texel: u32) -> Vec<u8> {
    let (row, used) = (padded_row(w, texel) as usize, (w * texel) as usize);
    let mut out = Vec::with_capacity(used * h as usize);
    for y in 0..h as usize {
        out.extend_from_slice(&d[y * row..y * row + used]);
    }
    out
}

fn srgb_to_linear(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Aabb, SceneMesh};
    use crate::test_env::{gpu_or_skip, gpu_skipped};
    use glam::Vec3;

    const NO_PICTURE: &str = "no adapter, no device or a failed picture";
    mod box_copies_tests;
    mod edges_tests;
    mod glass_tests;
    mod rest_tests;
    mod shadow_tests;
    mod turn_missing_tests;
    mod xray_tests;

    /// Several 3D views on one renderer as the app drives them: every view prepared on its own
    /// slot with a submit of its own, then all composited (as egui paints after all prepares).
    struct Views {
        device: wgpu::Device,
        queue: wgpu::Queue,
        r: Renderer,
        size: (u32, u32),
        /// Size each view is prepared at; a view without an entry takes `size`.
        sizes: Vec<(u32, u32)>,
        targets: Vec<(wgpu::Texture, wgpu::TextureView, wgpu::TextureView)>,
        class: crate::perf::GpuClass,
        /// Budgets of every view's frames (`None`: from the quality).
        fx: Option<crate::graphics::FrameFx>,
        /// Daylight of realistic frames, painted behind the model.
        sky: Option<crate::style::SkyPreset>,
        /// Section box, its turn and the free plane of every view.
        cut: (Option<Aabb>, f32, Option<crate::HalfSpace>),
        /// Category coverage (`None`: all shown).
        cats: Option<[f32; 16]>,
        /// All views recorded into one submission, as the window does on a split's first frame.
        together: bool,
        /// Last change to each view's uniforms.
        tweak: fn(FrameUniforms) -> FrameUniforms,
        /// What the models are drawn over.
        clear: wgpu::Color,
        _soft: Option<crate::soft_device::Hold>,
    }

    impl Views {
        fn new(scene: &Scene, n: usize, size: (u32, u32)) -> Result<Views, String> {
            pollster::block_on(async {
                #[cfg(test)]
                let creating = crate::test_env::one_device_at_a_time();
                let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
                    flags: wgpu::InstanceFlags::empty(),
                    ..Default::default()
                });
                // WGPU_ADAPTER_NAME picks an adapter by name (a software one reproduces CI runners)
                let adapter = wgpu::util::initialize_adapter_from_env_or_default(&instance, None)
                    .await
                    .map_err(|e| format!("no adapter: {e}"))?;
                let class = crate::perf::GpuClass::of(adapter.get_info().device_type);
                let soft = crate::soft_device::hold(&adapter.get_info());
                let (device, queue) = adapter
                    .request_device(&wgpu::DeviceDescriptor::default())
                    .await
                    .map_err(|e| format!("no device: {e}"))?;
                #[cfg(test)]
                drop(creating);
                let tex = |format, usage| {
                    device.create_texture(&wgpu::TextureDescriptor {
                        label: None,
                        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                };
                let targets = (0..n)
                    .map(|_| {
                        let c = tex(
                            wgpu::TextureFormat::Rgba8UnormSrgb,
                            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                        );
                        let d = tex(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT);
                        let (cv, dv) = (c.create_view(&Default::default()), d.create_view(&Default::default()));
                        (c, cv, dv)
                    })
                    .collect();
                let mut r = Renderer::new_on(
                    &device,
                    Targets {
                        color: wgpu::TextureFormat::Rgba8UnormSrgb,
                        depth: Some(wgpu::TextureFormat::Depth32Float),
                        samples: 1,
                    },
                    scene,
                    &adapter.get_info(),
                );
                r.chunks.build_all(&device);
                Ok(Views { device, queue, r, size, sizes: vec![], targets, class, fx: None, sky: None, clear: wgpu::Color::BLACK, cut: (None, 0.0, None), cats: None, together: false, tweak: |u| u, _soft: soft })
            })
        }

        /// One app frame: the image of every view, RGBA rows.
        fn frame(&mut self, cams: &[OrbitCamera]) -> Vec<Vec<u8>> {
            let mut enc = self.device.create_command_encoder(&Default::default());
            for (i, cam) in cams.iter().enumerate() {
                let (w, h) = self.sizes.get(i).copied().unwrap_or(self.size);
                let aspect = w as f32 / h as f32;
                self.r.select_view(&self.device, i as u32);
                self.r.set_fx(self.fx);
                let mut u = FrameUniforms::new(cam, aspect, None).with_quality(Quality::High);
                if let Some(p) = self.sky {
                    u = u.with_sky_preset(p).with_painted_sky(true);
                }
                u = u.with_clip(self.cut.0).with_cut(self.cut.1, self.cut.2);
                if let Some(c) = &self.cats {
                    u = u.with_categories(c);
                }
                u = (self.tweak)(u);
                self.r.prepare(&self.device, &self.queue, &mut enc, &u, (w, h));
                if !self.together {
                    let done = std::mem::replace(&mut enc, self.device.create_command_encoder(&Default::default()));
                    self.queue.submit([done.finish()]);
                }
            }
            self.queue.submit([enc.finish()]);
            let (w, h) = self.size;
            let row = padded_row(w, 4);
            let bufs: Vec<wgpu::Buffer> = (0..cams.len())
                .map(|_| {
                    self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: None,
                        size: u64::from(row) * u64::from(h),
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    })
                })
                .collect();
            let mut enc = self.device.create_command_encoder(&Default::default());
            for (i, (c, cv, dv)) in self.targets.iter().enumerate().take(cams.len()) {
                {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: None,
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: cv,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(self.clear),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: dv,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    self.r.draw_view(&mut pass, i as u32);
                }
                enc.copy_texture_to_buffer(
                    c.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &bufs[i],
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(row),
                            rows_per_image: Some(h),
                        },
                    },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
            }
            self.queue.submit([enc.finish()]);
            bufs.iter()
                .map(|b| {
                    let s = b.slice(..);
                    s.map_async(wgpu::MapMode::Read, |_| {});
                    self.device.poll(wgpu::PollType::Wait).unwrap();
                    let v = unpadded(&s.get_mapped_range(), (w, h), 4);
                    b.unmap();
                    v
                })
                .collect()
        }
    }

    #[test]
    fn readback_rows_are_padded_and_come_back_close_together() {
        assert_eq!([padded_row(64, 4), padded_row(65, 4), padded_row(96, 4), padded_row(96, 16)], [256, 512, 512, 1536]);
        let row = padded_row(96, 4) as usize;
        let buf: Vec<u8> = (0..3 * row).map(|k| if k % row < 384 { (k / row) as u8 + 1 } else { 0 }).collect();
        let pic = unpadded(&buf, (96, 3), 4);
        assert_eq!(pic.len(), 96 * 3 * 4);
        assert!(pic.chunks(384).zip(1u8..).all(|(r, v)| r.iter().all(|&b| b == v)), "a row holds padding");
    }

    /// A wall, and 1000 placed boxes behind it with their upper rows showing over its top.
    fn boxes_behind_a_wall() -> Scene {
        boxes_behind(&[(-10., 10.)])
    }

    /// The boxes behind wall pieces standing at these spans of x.
    fn boxes_behind(wall: &[(f32, f32)]) -> Scene {
        let block = |element, tag, a: [f32; 3], b: [f32; 3]| SceneMesh {
            element,
            tag,
            positions: (0..8usize).map(|k| [[a, b][k & 1][0], [a, b][k >> 1 & 1][1], [a, b][k >> 2 & 1][2]]).collect(),
            triangles: vec![
                [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
                [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
            ],
        };
        let inst: Vec<crate::chunks::Inst> = (0..1000u32)
            .map(|i| crate::chunks::Inst {
                m: glam::Mat4::from_translation(Vec3::new(
                    -8.0 + (i % 10) as f32 * 1.6,
                    2.0 + (i / 10 % 10) as f32 * 1.7,
                    (i / 100) as f32 * 0.75,
                )),
                element: 100 + i,
            })
            .collect();
        let boxes = crate::chunks::Instanced::new(1, std::sync::Arc::new(block(0, 0, [0.; 3], [0.8, 0.8, 0.5])), inst);
        let wall = wall.iter().map(|&(a, b)| block(1, 0, [a, 0., 0.], [b, 0.3, 5.5])).collect();
        Scene::new(wall).with_instanced(vec![boxes])
    }

    /// An RGB picture as PNG with stored blocks, written for a person to look at: only when the
    /// check run collects reference files (`DDC_GOLDEN_UPDATE`), and compared with nothing.
    fn review_png(name: &str, (w, h): (u32, u32), rgba: &[u8]) {
        if std::env::var_os("DDC_GOLDEN_UPDATE").is_none() {
            return;
        }
        let mut raw = vec![];
        for row in rgba.chunks(w as usize * 4) {
            raw.push(0u8);
            row.chunks(4).for_each(|p| raw.extend_from_slice(&p[..3]));
        }
        let mut z = vec![0x78, 0x01];
        let blocks = raw.chunks(0xffff).count();
        for (i, b) in raw.chunks(0xffff).enumerate() {
            z.push(u8::from(i + 1 == blocks));
            z.extend_from_slice(&(b.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
            z.extend_from_slice(b);
        }
        let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &v| {
            let a = (a + u32::from(v)) % 65521;
            (a, (b + a) % 65521)
        });
        z.extend_from_slice(&(b << 16 | a).to_be_bytes());
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let head = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
        for (kind, data) in [(b"IHDR", head), (b"IDAT", z), (b"IEND", vec![])] {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let part = [&kind[..], &data].concat();
            let crc = !part.iter().fold(!0u32, |c, &v| (0..8).fold(c ^ u32::from(v), |c, _| c >> 1 ^ 0xedb8_8320 & 0u32.wrapping_sub(c & 1)));
            png.extend_from_slice(&part);
            png.extend_from_slice(&crc.to_be_bytes());
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
    }

    /// A red layer 0.3 mm proud of a 60 m wall, seen close: the wall never breaks through it.
    #[test]
    fn a_thin_layer_on_a_long_wall_stays_in_front() {
        let at = |x: f32, z: f32, proud: f32| [x, x * 0.0117 - proud, z];
        let mut wall = SceneMesh { element: 1, tag: crate::scene::tag_rgb([150, 150, 150], false), ..Default::default() };
        // vertices every 25 cm: rounding them to any coarser grid moves some past the layer
        for k in 0..=240 {
            let x = k as f32 * 0.25 - 30.0;
            wall.positions.extend([at(x, 0.0, 0.0), at(x, 3.0, 0.0)]);
        }
        for k in 0..240u32 {
            let a = k * 2;
            wall.triangles.extend([[a, a + 2, a + 3], [a, a + 3, a + 1]]);
        }
        let layer = quad_mesh(2, crate::scene::tag_rgb([200, 20, 20], false), [at(-5.0, 0.0, 0.0003), at(5.0, 0.0, 0.0003), at(5.0, 3.0, 0.0003), at(-5.0, 3.0, 0.0003)]);
        let s = Scene::new(vec![wall, layer]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 4.0, scene_radius: 31.0, ..Default::default() };
        let size = (640, 480);
        let mut v = match Views::new(&s, 1, size) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        let px = v.frame(std::slice::from_ref(&cam)).remove(0);
        review_png("thin_layer_60m", size, &px);
        let grey = (160..320)
            .flat_map(|y| (40..600).map(move |x| (y * 640 + x) * 4))
            .filter(|&i| i32::from(px[i]) < i32::from(px[i + 1]) + 40)
            .count();
        assert_eq!(grey, 0, "pixels of the wall show through the layer");
    }

    /// Many boxes seen through narrow gaps, 1x and 4x: culled and unculled agree at rest and in the
    /// first frame after the camera jumps.
    #[test]
    fn placement_culling_keeps_what_shows_through_gaps() {
        let spans: Vec<(f32, f32)> = (0..10).map(|k| (-10. + 2.0 * k as f32, -8.3 + 2.0 * k as f32)).collect();
        let s = boxes_behind(&spans);
        let cam = |yaw: f32| OrbitCamera {
            target: Vec3::new(0., 4., 2.5),
            yaw,
            pitch: 0.1,
            distance: 24.0,
            scene_radius: 20.0,
            ..Default::default()
        };
        let size = (200, 120);
        let make = |culled: bool, samples: u32| {
            let mut v = Views::new(&s, 1, size).ok()?;
            v.fx = Some(crate::graphics::FrameFx { samples, ..crate::graphics::FrameFx::from_quality(Quality::High) });
            (v.r.chunks.cfg.occlusion, v.r.chunks.cfg.occlusion_min_tris) = (true, 0);
            if culled {
                v.r.set_placement_cull(&v.device, Some(wgpu::DownlevelFlags::all()));
            }
            Some(v)
        };
        for samples in [1u32, 4] {
            let (Some(mut plain), Some(mut culled)) = (make(false, samples), make(true, samples)) else {
                return gpu_skipped(NO_PICTURE);
            };
            let mut shot = |yaw: f32, frames: u32, name: &str| {
                let at = [cam(yaw)];
                for _ in 1..frames {
                    plain.frame(&at);
                    culled.frame(&at);
                }
                let (a, b) = (plain.frame(&at).remove(0), culled.frame(&at).remove(0));
                let marked: Vec<u8> = a.chunks(4).zip(b.chunks(4)).flat_map(|(x, y)| if x == y { [x[0] / 4, x[1] / 4, x[2] / 4, 255] } else { [255, 0, 255, 255] }).collect();
                review_png(&format!("cull_{samples}x_{name}_off"), size, &a);
                review_png(&format!("cull_{samples}x_{name}_on"), size, &b);
                review_png(&format!("cull_{samples}x_{name}_diff"), size, &marked);
                assert_eq!(diff(&a, &b), 0, "{samples}x {name}");
            };
            let rest = crate::perf::LADDER + 3;
            shot(-std::f32::consts::FRAC_PI_2, rest, "rest");
            shot(-0.9, 1, "jump");
        }
    }

    /// The renderer with placement culling draws the pictures it draws without, in one view and in
    /// two of different size, also in the very frame a camera steps aside; the views keep their
    /// own depth pyramids, and frames that do not test against depth make none.
    #[test]
    fn placement_culling_leaves_the_pictures_as_they_are() {
        let s = boxes_behind_a_wall();
        let cam = |yaw: f32| OrbitCamera {
            target: Vec3::new(0., 4., 2.5),
            yaw,
            pitch: 0.1,
            distance: 24.0,
            scene_radius: 20.0,
            ..Default::default()
        };
        // in front of the wall, and past its end
        let (front, side) = (cam(-std::f32::consts::FRAC_PI_2), cam(-0.5));
        // one sample a pixel tests against depth; four cull by the frustum alone
        for (n, samples) in [(1usize, 1u32), (2, 1), (1, 4), (2, 4)] {
            let make = |culled: bool, occlusion: bool| {
                let mut v = Views::new(&s, n, (128, 96)).ok()?;
                v.sizes = vec![(128, 96), (80, 112)];
                v.fx = Some(crate::graphics::FrameFx { samples, ..crate::graphics::FrameFx::from_quality(Quality::High) });
                // without the snapshot of earlier frames: only the placement culling tests against depth
                (v.r.chunks.cfg.occlusion, v.r.chunks.cfg.occlusion_min_tris) = (occlusion, 0);
                if culled {
                    v.r.set_placement_cull(&v.device, Some(wgpu::DownlevelFlags::all()));
                }
                Some(v)
            };
            let (Some(mut plain), Some(mut culled)) = (make(false, true), make(true, true)) else {
                return gpu_skipped(NO_PICTURE);
            };
            if culled.r.chunks.cull_engine().is_none() {
                return gpu_skipped("no placement culling on this device");
            }
            let same = |plain: &mut Views, culled: &mut Views, cams: &[OrbitCamera], what: &str| {
                let (a, b) = (plain.frame(cams), culled.frame(cams));
                for (i, (a, b)) in a.iter().zip(&b).enumerate() {
                    assert_eq!(diff(a, b), 0, "{n} views at {samples}x, view {i}, {what}");
                }
            };
            let start = [front.clone(), side.clone()];
            for k in 0..crate::perf::LADDER + 3 {
                same(&mut plain, &mut culled, &start[..n], &format!("frame {k}"));
            }
            // turned a little: drawn again, with what the last frame saw as the early list
            let mut turned = start.clone();
            turned.iter_mut().for_each(|c| c.orbit(1.0, 0.0));
            same(&mut plain, &mut culled, &turned[..n], "turned");
            turned.iter_mut().for_each(|c| c.orbit(1.0, 0.0));
            same(&mut plain, &mut culled, &turned[..n], "turned on");
            let made = culled.r.chunks.cull_engine().map(|g| g.pyramids_made());
            assert_eq!(made, Some(if samples == 1 { n as u64 } else { 0 }), "a pyramid per view, made once");
            if n == 1 && samples == 1 {
                let count = |v: &Views| -> u32 {
                    let of = |i| v.r.chunks.placement_counts(&v.device, &v.queue, i);
                    (0..1100).filter_map(of).map(|(early, late)| early + late).sum()
                };
                let drawn = count(&culled);
                assert!(drawn > 0 && drawn < 700, "{drawn} of 1000 placements drawn, most stand behind the wall");
            }
            let swapped = [side.clone(), front.clone()];
            same(&mut plain, &mut culled, &swapped[..n], "stepped aside");
            same(&mut plain, &mut culled, &swapped[..n], "the frame after");

            // fresh renderers: both start from rest
            let (Some(mut plain), Some(mut flat)) = (make(false, false), make(true, false)) else {
                return gpu_skipped(NO_PICTURE);
            };
            for k in 0..3 {
                same(&mut plain, &mut flat, &start[..n], &format!("without depth test, frame {k}"));
            }
            let bytes = flat.r.chunks.cull_engine().map(|g| (g.pyramids_made(), g.pyramid_bytes()));
            assert_eq!(bytes, Some((0, 0)), "no pyramid without the depth test");
        }
    }

    /// Culled and unculled pictures agree over many cameras (perspective, orthographic, from
    /// inside the boxes), section boxes and planes, a selection and a hidden category, on the GPU
    /// and on the CPU path, also with both views recorded into one submission.
    /// One test per variant: all of them in one took an hour on the Windows software adapter. The
    /// unculled picture is the same for both paths, so one renderer of it serves the two culled.
    fn culling_hides_nothing(together: bool, samples: u32) {
        let s = boxes_behind_a_wall();
        let cam = |k: u32| OrbitCamera {
            target: Vec3::new(0., [4.0, 10.0, 0.5][k as usize % 3], 2.5),
            yaw: k as f32 * 0.53,
            pitch: [0.05, 0.5, 1.35, -0.2][k as usize % 4],
            distance: [3.0, 14.0, 26.0, 60.0, 9.0][k as usize % 5],
            scene_radius: 20.0,
            ortho: k % 7 >= 4,
            ..Default::default()
        };
        let part = Aabb { min: Vec3::new(-5.0, -1.0, -1.0), max: Vec3::new(5.0, 9.0, 3.0) };
        let plane = crate::HalfSpace { n: Vec3::new(0.6, -0.8, 0.0), d: -2.0 };
        let cuts = [(None, 0.0, None), (Some(part), 0.0, None), (Some(part), 0.7, None), (None, 0.0, Some(plane))];
        let make = |down: Option<wgpu::DownlevelFlags>| {
            let mut v = Views::new(&s, 2, (128, 96)).ok()?;
            (v.r.chunks.cfg.occlusion, v.r.chunks.cfg.occlusion_min_tris) = (true, 0);
            v.together = together;
            v.fx = Some(crate::graphics::FrameFx { samples, ..crate::graphics::FrameFx::from_quality(Quality::High) });
            if down.is_some() {
                v.r.set_placement_cull(&v.device, down);
            }
            // every renderer starts with all bodies up: the upload that culling asks for redraws shadow maps
            v.r.chunks.build_all(&v.device);
            Some(v)
        };
        let downs = [wgpu::DownlevelFlags::all(), wgpu::DownlevelFlags::empty()];
        let (Some(mut plain), Some(mut gpu), Some(mut cpu)) = (make(None), make(Some(downs[0])), make(Some(downs[1]))) else {
            return gpu_skipped(NO_PICTURE);
        };
        for k in 0..24u32 {
            let cut = cuts[(k / 3) as usize % cuts.len()];
            let selected: std::sync::Arc<[(u32, u32)]> =
                if k % 5 == 3 { std::sync::Arc::from([(100, 140), (700, 720)]) } else { std::sync::Arc::from([]) };
            let mut cats = [1.0f32; 16];
            cats[0] = f32::from(u8::from(k % 11 != 7));
            for v in [&mut plain, &mut gpu, &mut cpu] {
                v.cut = cut;
                v.cats = Some(cats);
                v.r.set_selection(selected.clone());
            }
            // two cameras near each other, then one far away: lists carried over and replaced
            let cams = [cam(k), cam(k + 17)];
            for pass in 0..2 {
                let mut at = cams.clone();
                at.iter_mut().for_each(|c| c.orbit(3.0 * pass as f32, 0.0));
                let a = plain.frame(&at);
                for (down, culled) in downs.iter().zip([&mut gpu, &mut cpu]) {
                    for (i, (a, b)) in a.iter().zip(&culled.frame(&at)).enumerate() {
                        assert_eq!(diff(a, b), 0, "{down:?} together {together} {samples}x, camera {k}.{pass}, view {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn placement_culling_hides_nothing_apart_1x() {
        culling_hides_nothing(false, 1);
    }

    #[test]
    fn placement_culling_hides_nothing_apart_4x() {
        culling_hides_nothing(false, 4);
    }

    #[test]
    fn placement_culling_hides_nothing_together_1x() {
        culling_hides_nothing(true, 1);
    }

    #[test]
    fn placement_culling_hides_nothing_together_4x() {
        culling_hides_nothing(true, 4);
    }

    /// Three quads, elements 1, 3, 5, along x.
    fn three_quads() -> Scene {
        let quad = |element: u32, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![[x - 1., -1., 0.], [x + 1., -1., 0.], [x + 1., 1., 0.], [x - 1., 1., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        Scene::new(vec![quad(1, -3.), quad(3, 0.), quad(5, 3.)])
    }

    /// Camera from above framing x in `lo`..`hi`, world x along the picture columns (yaw -90°:
    /// the default azimuth turned the strip by ~36°, so picture columns did not separate the quads).
    /// The strip fills the 2:1 test frames with a 5% margin; the bounding-sphere fit alone left
    /// each quad at ~170 pixels, too few to measure a dither share.
    fn cam_over(lo: f32, hi: f32) -> OrbitCamera {
        let mut cam = OrbitCamera { pitch: 1.5, yaw: -std::f32::consts::FRAC_PI_2, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(lo, -1., 0.), max: Vec3::new(hi, 1., 0.) }, 1.0);
        let (aspect, half_y) = (2.0, 1.0);
        cam.distance = ((hi - lo) * 0.5 / aspect).max(half_y) * 1.05 / (cam.fov_y * 0.5).tan();
        cam
    }

    fn diff(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// Two views with different cameras give different pictures, each the same as that camera
    /// alone on a renderer of its own: no view's targets, uniforms or buffer writes leak.
    #[test]
    fn two_views_keep_their_own_pictures() {
        let s = three_quads();
        let cams = [cam_over(-4., -2.), cam_over(-4., 4.)];
        let rest = crate::perf::LADDER as usize + 3;
        let mut both = match Views::new(&s, 2, (64, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        let mut pics = vec![];
        for _ in 0..rest {
            pics = both.frame(&cams);
        }
        assert!(diff(&pics[0], &pics[1]) > 40, "the two cameras show different pictures");
        for (i, cam) in cams.iter().enumerate() {
            let mut one = Views::new(&s, 1, (64, 64)).unwrap();
            let mut alone = vec![];
            for _ in 0..rest {
                alone = one.frame(std::slice::from_ref(cam));
            }
            assert!(diff(&pics[i], &alone[0]) <= 2, "view {i} is its own camera's picture");
        }
    }

    #[test]
    fn a_released_model_leaves_no_mesh_and_no_parked_view() {
        let s = three_quads();
        let held: Vec<_> = s.meshes.iter().map(std::sync::Arc::downgrade).collect();
        let cams = [cam_over(-4., -2.), cam_over(-4., 4.)];
        let rest = crate::perf::LADDER as usize + 3;
        let mut v = match Views::new(&s, 2, (64, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        drop(s);
        let before = (0..rest).map(|_| v.frame(&cams)).last().unwrap();
        assert_eq!(v.r.view_count(), 2);
        assert!(v.r.holds_model() && held.iter().any(|w| w.upgrade().is_some()));
        v.r.release_model(&v.device);
        assert!(!v.r.holds_model());
        assert_eq!(v.r.view_count(), 1);
        assert_eq!(held.iter().filter(|w| w.upgrade().is_some()).count(), 0, "meshes stay");
        // the next scene draws as before
        v.r.set_scene(&v.device, &three_quads());
        v.r.chunks.build_all(&v.device);
        let after = (0..rest).map(|_| v.frame(&cams)).last().unwrap();
        assert!(diff(&before[0], &after[0]) <= 2 && diff(&before[1], &after[1]) <= 2);
    }

    /// At rest no view is drawn again, and turning one camera redraws that view only.
    #[test]
    fn resting_views_are_not_drawn_again() {
        let _paint = crate::texture::PAINT.read().unwrap_or_else(|e| e.into_inner());
        let s = three_quads();
        let mut cams = [cam_over(-4., -2.), cam_over(-4., 4.)];
        let mut v = match Views::new(&s, 2, (64, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        for _ in 0..crate::perf::LADDER + 3 {
            v.frame(&cams);
        }
        let n = v.r.redraws();
        let still = v.frame(&cams);
        for _ in 0..5 {
            assert_eq!(v.frame(&cams), still, "the kept frames are shown");
        }
        assert_eq!(v.r.redraws(), n, "no view redrawn at rest");
        cams[1].orbit(4.0, 0.0);
        v.frame(&cams);
        assert_eq!(v.r.redraws(), n + 1, "only the turned view is drawn");
        for _ in 0..crate::perf::LADDER + 3 {
            let before = v.r.redraws();
            v.frame(&cams);
            assert!(v.r.redraws() <= before + 1, "the other view stays at rest");
        }
        let n = v.r.redraws();
        v.frame(&cams);
        assert_eq!(v.r.redraws(), n, "both at rest again");
    }

    #[test]
    fn offscreen_draws_selected_quad() {
        let s = Scene::new(vec![SceneMesh {
            element: 3,
            tag: 0,
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        }]);
        let mut cam = OrbitCamera {
            pitch: 1.5,
            ..Default::default()
        };
        cam.fit(
            &Aabb {
                min: Vec3::new(-1., -1., 0.),
                max: Vec3::new(1., 1., 0.),
            },
            1.0,
        );
        match run(&s, &cam, (64, 64), 1, Some(3), (32, 32)) {
            Ok(r) => {
                assert_ne!(r.probe_rgba, CLEAR, "{r:?}");
                assert!(
                    r.probe_rgba[2] > r.probe_rgba[0],
                    "highlight is the (blue) accent: {r:?}"
                );
            }
            Err(e) => gpu_skipped(&e),
        }
    }

    #[test]
    fn offscreen_highlights_every_range_of_the_set() {
        // three quads, elements 1, 3, 5; the set {1, 5} skips the middle one
        let quad = |element: u32, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![
                [x - 1., -1., 0.],
                [x + 1., -1., 0.],
                [x + 1., 1., 0.],
                [x - 1., 1., 0.],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![quad(1, -3.), quad(3, 0.), quad(5, 3.)]);
        let (w, h) = (192u32, 64u32);
        let aspect = w as f32 / h as f32;
        let mut cam = OrbitCamera {
            pitch: 1.5,
            ..Default::default()
        };
        cam.fit(
            &Aabb {
                min: Vec3::new(-4., -1., 0.),
                max: Vec3::new(4., 1., 0.),
            },
            aspect,
        );
        let vp = cam.view_proj(aspect);
        let pixel = |x: f32| {
            let c = vp * Vec3::new(x, 0., 0.).extend(1.0);
            let (nx, ny) = (c.x / c.w, c.y / c.w);
            (
                ((nx * 0.5 + 0.5) * w as f32) as u32,
                ((0.5 - ny * 0.5) * h as f32) as u32,
            )
        };
        let set = crate::selset::merge_ranges(vec![(5, 6), (1, 2)]);
        // lighting differs across the frame, so each quad is compared with its own unselected
        // pixel, not with another quad
        let (mut seen, mut plain) = (vec![], vec![]);
        for x in [-3., 0., 3.] {
            for (sel, out) in [(&set[..], &mut seen), (&[][..], &mut plain)] {
                match run_selection(&s, &cam, (w, h), sel, pixel(x)) {
                    Ok(r) => out.push(r.probe_rgba),
                    Err(e) => {
                        gpu_skipped(&e);
                        return;
                    }
                }
            }
        }
        // the accent is blue: selected faces lean more to blue than their unselected render
        let blue = |p: [u8; 4]| i32::from(p[2]) - i32::from(p[0]);
        let shift = |i: usize| blue(seen[i]) - blue(plain[i]);
        assert!(shift(0) > 15, "first range: {seen:?} vs {plain:?}");
        assert!(shift(2) > 15, "second range: {seen:?} vs {plain:?}");
        let moved = (0..3).map(|c| (i32::from(seen[1][c]) - i32::from(plain[1][c])).abs());
        assert!(moved.max() <= Some(2), "the quad outside the set stays plain: {seen:?} {plain:?}");
        assert!(seen.iter().chain(&plain).all(|p| *p != CLEAR), "{seen:?} {plain:?}");
    }

    // ---- show-as-built (reveal) ----

    use crate::reveal::{Ease, Effect, ElemAnim, Timeline, Track};

    fn track(a: u32, b: u32, t0: u32, t1: u32, effect: Effect) -> Track {
        Track { elements: (a, b), t0, t1, effect, ease: Ease::Linear }
    }

    /// The picture of one view after the resting ladder, with `tl` sampled at `frame` (none: no
    /// reveal at all). Every picture comes from a renderer of its own, so each goes the same way.
    fn pic_at(s: &Scene, tl: Option<(&Timeline, u32)>) -> Option<Vec<u8>> {
        let mut v = match Views::new(s, 1, (128, 64)) {
            Ok(v) => v,
            Err(e) => {
                gpu_skipped(&e);
                return None;
            }
        };
        if let Some((tl, f)) = tl {
            v.r.set_reveal(Some((&tl.sample(f)[..], &tl.sample_tint(f)[..])));
            assert!(v.r.reveal_active());
        }
        let cam = cam_over(-4., 4.);
        let mut out = vec![];
        for _ in 0..crate::perf::LADDER as usize + 3 {
            out = v.frame(std::slice::from_ref(&cam)).remove(0);
        }
        Some(out)
    }

    /// After the last frame the picture is byte for byte the static one, though the shader
    /// reads the animation texture for every element (appear, move and tint all ended).
    #[test]
    fn end_frame_equals_static_bytes() {
        let s = three_quads();
        let tl = Timeline::new(
            30,
            vec![
                track(0, 6, 0, 60, Effect::Appear { rise: 2.0 }),
                track(2, 4, 10, 80, Effect::Move { from: Vec3::new(1.0, 0.5, 0.0) }),
                track(0, 6, 20, 100, Effect::Tint { rgb: [200, 40, 40] }),
            ],
        );
        let (Some(plain), Some(end)) = (pic_at(&s, None), pic_at(&s, Some((&tl, tl.len)))) else {
            return;
        };
        assert_eq!(plain, end, "the end frame is the static frame");
        let beyond = pic_at(&s, Some((&tl, tl.len + 500))).unwrap();
        assert_eq!(plain, beyond);
        let start = pic_at(&s, Some((&tl, 0))).unwrap();
        assert!(diff(&plain, &start) > 40, "at frame 0 the quads are not there");
    }

    /// A marked set names elements by numbers far above the animation table: the marked quad is
    /// tinted and whole, the others are half open, and without the set the picture is as before.
    #[test]
    fn a_marked_set_makes_the_rest_pale() {
        use crate::reveal::{ElemTint, Marked};
        const FAR: u32 = 0x4800_0000;
        let quad = |element: u32, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![[x - 1., -1., 0.], [x + 1., -1., 0.], [x + 1., 1., 0.], [x - 1., 1., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![quad(FAR + 1, -3.), quad(FAR + 3, 0.), quad(FAR + 5, 3.)]);
        let (w, h) = (128usize, 64usize);
        let Some(mut v) = gpu_or_skip(Views::new(&s, 1, (w as u32, h as u32))) else { return };
        let cam = cam_over(-4., 4.);
        let rested = |v: &mut Views| {
            let mut out = vec![];
            for _ in 0..crate::perf::LADDER as usize + 3 {
                out = v.frame(std::slice::from_ref(&cam)).remove(0);
            }
            out
        };
        let plain = rested(&mut v);
        let set = Marked {
            on: ElemTint { rgb: [0.0, 0.0, 1.0], k: 0.75 },
            rest: ElemTint { rgb: [1.0; 3], k: 0.6 },
            rest_alpha: 0.5,
            ranges: vec![(FAR + 3, FAR + 4)],
        };
        v.r.set_marked_rev(6, &Marked { rest_alpha: 0.0, ranges: vec![], ..set.clone() });
        let hidden = rested(&mut v);
        v.r.set_marked_rev(7, &set);
        assert!(v.r.reveal_active());
        let shown = rested(&mut v);
        // the middle of each quad: share of pixels that show what is behind it, and blue
        let look = |p: &[u8], third: usize| {
            let on = lit(p, &hidden);
            let (mut open, mut blue, mut n) = (0, 0i32, 0);
            for y in h / 2 - 6..h / 2 + 6 {
                for x in w * (1 + 6 * third) / 16..w * (3 + 6 * third) / 16 {
                    let q = &p[(y * w + x) * 4..][..4];
                    open += i32::from(!on[y * w + x]);
                    blue += i32::from(q[2]) - i32::from(q[0]);
                    n += 1;
                }
            }
            (open as f32 / n as f32, blue / n)
        };
        assert!(look(&shown, 1).0 < 0.02 && look(&shown, 1).1 > look(&plain, 1).1 + 40, "marked: {:?}", look(&shown, 1));
        for side in [0, 2] {
            assert!((look(&shown, side).0 - 0.5).abs() < 0.2, "quad {side} is half open: {:?}", look(&shown, side));
        }
        v.r.set_reveal_rev(0, None);
        assert!(!v.r.reveal_active());
        assert!(diff(&plain, &rested(&mut v)) <= 1);
    }

    /// An element behind a wall is left out while the wall hides it. Marked, with the camera still,
    /// it is drawn at once: the wall in front of it has turned pale.
    #[test]
    fn a_marked_element_behind_a_wall_shows_with_a_still_camera() {
        use crate::reveal::{ElemTint, Marked};
        // upright quads facing the camera, the second in another chunk far behind the first
        let quad = |element: u32, y: f32, x: f32, z: [f32; 2]| SceneMesh {
            element,
            tag: 0,
            positions: vec![[-x, y, z[0]], [x, y, z[0]], [x, y, z[1]], [-x, y, z[1]]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![quad(1, 0.0, 12.0, [0.0, 9.0]), quad(2, 40.0, 3.0, [2.0, 6.0])]);
        let (w, h) = (160usize, 120usize);
        let Some(mut v) = gpu_or_skip(Views::new(&s, 1, (w as u32, h as u32))) else { return };
        v.r.set_occlusion(&v.device, true);
        v.r.chunks.cfg.occlusion_min_tris = 0;
        let cam = OrbitCamera {
            target: Vec3::new(0.0, 0.0, 4.0),
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: 0.05,
            distance: 24.0,
            scene_radius: 60.0,
            ..Default::default()
        };
        let rest = |v: &mut Views| {
            let mut out = vec![];
            for _ in 0..crate::perf::LADDER as usize + 3 {
                out = v.frame(std::slice::from_ref(&cam)).remove(0);
            }
            out
        };
        rest(&mut v);
        assert_eq!(v.r.chunks.frame_stats().occluded, 1, "the wall hides the element");
        let set = Marked {
            on: ElemTint { rgb: [0.0, 0.0, 1.0], k: 0.75 },
            rest: ElemTint { rgb: [1.0; 3], k: 0.6 },
            rest_alpha: 0.5,
            ranges: vec![(2, 3)],
        };
        v.r.set_marked_rev(7, &set);
        v.frame(std::slice::from_ref(&cam));
        assert_eq!(v.r.chunks.frame_stats().occluded, 0, "drawn in the first frame of the highlight");
        let blue = |p: &[u8]| p.chunks(4).filter(|q| i32::from(q[2]) > i32::from(q[0]) + 40).count();
        let shown = blue(&rest(&mut v));
        assert_eq!(v.r.chunks.frame_stats().occluded, 0, "and at rest");
        v.r.set_marked_rev(8, &Marked { ranges: vec![], ..set });
        let without = blue(&rest(&mut v));
        assert!(shown > without + 20, "{shown} blue pixels, {without} without the mark");
    }

    /// Pixels that differ clearly from `hidden` (the quads are bright against the black clear).
    fn lit(p: &[u8], hidden: &[u8]) -> Vec<bool> {
        p.chunks(4)
            .zip(hidden.chunks(4))
            .map(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 30))
            .collect()
    }

    /// Reference frames t0, t25, t50, t100 of one timeline, derived from the picture itself:
    /// the fade shows as the share of dither pixels (4x4 threshold: exactly alpha), the move as
    /// the centre of the lit pixels walking from the offset to the rest place.
    #[test]
    fn reference_frames_t0_t25_t50_t100() {
        let s = three_quads();
        // element 1 fades in over 100 frames, in place; element 3 slides in from the left
        let tl = Timeline::new(
            30,
            vec![
                track(1, 2, 0, 100, Effect::Appear { rise: 0.0 }),
                track(3, 4, 0, 100, Effect::Move { from: Vec3::new(-1.0, 0.0, 0.0) }),
            ],
        );
        let at = |f| pic_at(&s, Some((&tl, f)));
        let (Some(p0), Some(p25), Some(p50), Some(p100)) = (at(0), at(25), at(50), at(100)) else {
            return;
        };
        // picture column of world x on the view the frame draws (128 x 64)
        let (w, h) = (128usize, 64usize);
        let vp = cam_over(-4., 4.).view_proj(w as f32 / h as f32);
        let col = |x: f32| {
            let c = vp * Vec3::new(x, 0., 0.).extend(1.0);
            ((c.x / c.w * 0.5 + 0.5) * w as f32) as usize
        };
        // element 1 is hidden at t0, so its pixels are where t100 differs from t0 in its columns
        let rest = lit(&p100, &p0);
        let left: Vec<usize> = (0..w * h)
            .filter(|i| rest[*i] && (col(-4.) + 1..col(-2.) - 1).contains(&(i % w)))
            .collect();
        assert!(left.len() > 200, "element 1 covers pixels: {}", left.len());
        let share = |p: &[u8]| {
            let l = lit(p, &p0);
            left.iter().filter(|i| l[**i]).count() as f32 / left.len() as f32
        };
        assert_eq!(share(&p0), 0.0);
        assert!((share(&p25) - 0.25).abs() < 0.06, "t25 share {}", share(&p25));
        assert!((share(&p50) - 0.50).abs() < 0.06, "t50 share {}", share(&p50));
        assert!(share(&p100) > 0.99, "t100 share {}", share(&p100));
        // element 3: mean column of its pixels between elements 1 and 5, found against the
        // picture with element 3 hidden (a brightness cut also takes the light background)
        let gone = Timeline::new(30, vec![track(3, 4, 0, 100, Effect::Appear { rise: 0.0 })]);
        let Some(bg) = pic_at(&s, Some((&gone, 0))) else { return };
        let centre = |p: &[u8]| {
            let l = lit(p, &bg);
            let band: Vec<usize> = (0..w * h).filter(|i| (col(-2.) + 1..col(2.) - 1).contains(&(i % w)) && l[*i]).collect();
            assert!(band.len() > 100, "element 3 covers pixels: {}", band.len());
            band.iter().map(|i| (i % w) as f32).sum::<f32>() / band.len().max(1) as f32
        };
        let (c0, c50, c100) = (centre(&p0), centre(&p50), centre(&p100));
        assert!(c0 < c100 - 3.0, "starts left of its place: {c0} vs {c100}");
        assert!((c50 - (c0 + c100) / 2.0).abs() < 1.5, "halfway at t50: {c0} {c50} {c100}");
        // a frame is repeatable to a bit
        let again = at(50).unwrap();
        assert!(diff(&p50, &again) <= 1);
    }

    /// Without a timeline nothing is allocated or read: the counter is zero, the texture is the
    /// one-row stand-in, and a timeline set and taken off leaves the static picture.
    #[test]
    fn no_timeline_no_extra_binding() {
        let cam = crate::camera::OrbitCamera::default();
        let u = FrameUniforms::new(&cam, 1.0, None).with_selection_set(&[], 0);
        assert_eq!(u.sel_n[3], 0);
        let s = three_quads();
        let Some(mut v) = gpu_or_skip(Views::new(&s, 1, (128, 64))) else { return };
        assert!(!v.r.reveal_active());
        assert_eq!(v.r.reveal_rows(), 1);
        let plain = pic_at(&s, None).unwrap();
        v.r.set_reveal(Some((&[ElemAnim::REST; 8][..], &[][..])));
        v.r.set_reveal(None);
        assert!(!v.r.reveal_active());
        let cam = cam_over(-4., 4.);
        let mut after = vec![];
        for _ in 0..crate::perf::LADDER as usize + 3 {
            after = v.frame(std::slice::from_ref(&cam)).remove(0);
        }
        assert_eq!(plain, after);
    }

    /// Allowed cost of a timeline frame over a static one, as a factor, per adapter class.
    fn timeline_cost_budget(class: crate::perf::GpuClass) -> f64 {
        match class {
            // software rasterisation: the screen-door reveal measured 2.0x (332 vs 664 ms, min of 5), +25% margin
            crate::perf::GpuClass::Cpu => 2.5,
            crate::perf::GpuClass::Integrated | crate::perf::GpuClass::Discrete => 1.10,
        }
    }

    #[test]
    fn timeline_cost_budget_follows_the_adapter_class() {
        use crate::perf::GpuClass;
        assert_eq!(timeline_cost_budget(GpuClass::of(wgpu::DeviceType::DiscreteGpu)), 1.10);
        assert_eq!(timeline_cost_budget(GpuClass::of(wgpu::DeviceType::IntegratedGpu)), 1.10);
        assert_eq!(timeline_cost_budget(GpuClass::of(wgpu::DeviceType::VirtualGpu)), 1.10);
        assert_eq!(timeline_cost_budget(GpuClass::of(wgpu::DeviceType::Cpu)), 2.5);
    }

    /// A 10k-element scene with a running timeline costs at most a tenth more than the static
    /// one on a GPU; a software adapter has its own budget (`timeline_cost_budget`).
    #[test]
    fn frame_with_timeline_costs_at_most_a_tenth_more() {
        let s = crate::synth::generate(&crate::synth::SynthSpec {
            elements: 10_000,
            ..Default::default()
        });
        let Some(mut v) = gpu_or_skip(Views::new(&s, 1, (256, 128))) else { return };
        v.r.redraw_at_rest = true;
        let cam = {
            let mut c = OrbitCamera::default();
            c.fit(&s.bounds.unwrap(), 2.0);
            c
        };
        let tl = Timeline::new(
            30,
            (0..10u32)
                .map(|k| track(k * 1000, k * 1000 + 1000, k * 5, k * 5 + 40, Effect::Appear { rise: 3.0 }))
                .collect(),
        );
        let run = |v: &mut Views, n: u32, reveal: bool| {
            let t = Instant::now();
            for f in 0..n {
                if reveal {
                    let k = 20 + f % 40;
                    v.r.set_reveal(Some((&tl.sample(k)[..], &tl.sample_tint(k)[..])));
                }
                v.frame(std::slice::from_ref(&cam));
            }
            t.elapsed().as_secs_f64() * 1000.0 / n as f64
        };
        run(&mut v, 8, false);
        run(&mut v, 8, true);
        let (mut plain, mut anim) = (f64::MAX, f64::MAX);
        for _ in 0..5 {
            v.r.set_reveal(None);
            plain = plain.min(run(&mut v, 20, false));
            anim = anim.min(run(&mut v, 20, true));
        }
        let k = timeline_cost_budget(v.class);
        eprintln!("{:?} budget {k}: static {plain:.2} ms, with timeline {anim:.2} ms", v.class);
        assert!(anim <= plain * k + 0.5, "{:?}: static {plain:.2} ms, with timeline {anim:.2} ms", v.class);
    }

    /// Two glass panes crossing each other (no draw order is right for both halves), listed in
    /// either order: the picture is the same, to rounding of the 8-bit coverage target.
    #[test]
    fn crossing_glass_panes_look_the_same_in_either_draw_order() {
        let pane = |element, rgb, k: f32| SceneMesh {
            element,
            tag: crate::scene::tag_rgb(rgb, true),
            positions: vec![[-1., -1., -0.5 * k], [1., -1., 0.5 * k], [1., 1., 0.5 * k], [-1., 1., -0.5 * k]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let red = || pane(1, [220, 40, 40], 1.0);
        let blue = || pane(2, [40, 60, 220], -1.0);
        let mut cam = OrbitCamera { pitch: 1.5, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-1., -1., -0.5), max: Vec3::new(1., 1., 0.5) }, 1.0);
        let shoot = |list: Vec<SceneMesh>| -> Option<(Vec<u8>, u64)> {
            let mut v = Views::new(&Scene::new(list), 1, (96, 96)).ok()?;
            for _ in 0..crate::perf::LADDER as usize + 3 {
                v.frame(std::slice::from_ref(&cam));
            }
            let img = v.frame(std::slice::from_ref(&cam)).remove(0);
            Some((img, v.r.oit_frames))
        };
        let (Some((x, nx)), Some((y, ny))) = (shoot(vec![red(), blue()]), shoot(vec![blue(), red()])) else {
            return gpu_skipped("no adapter");
        };
        assert!(nx > 0 && ny > 0, "the glass went through the order-independent path: {nx}, {ny} frames");
        let at = |i: &[u8], px: usize, py: usize| i[(py * 96 + px) * 4..][..3].to_vec();
        assert_ne!(at(&x, 48, 48), at(&x, 2, 2), "the panes show");
        let worst = x.iter().zip(&y).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
        assert!(worst <= 2, "pictures differ by {worst} levels between the two draw orders");
    }

    /// Raising and lowering the samples with glass in view keeps the device: on DX12 the glass
    /// passes read the multisampled depth, which it must allow (red there as a lost device).
    #[test]
    fn glass_in_view_survives_a_change_of_quality() {
        let (s, cam) = stacked_panes([220, 40, 40], [40, 60, 220]);
        let Ok(mut v) = Views::new(&s, 1, (96, 96)) else {
            return gpu_skipped("no adapter");
        };
        for samples in [1, 4, 1, 4] {
            v.fx = Some(crate::graphics::FrameFx { samples, ..crate::graphics::FrameFx::from_quality(Quality::High) });
            let before = v.r.oit_frames;
            for _ in 0..crate::perf::LADDER as usize + 3 {
                v.frame(std::slice::from_ref(&cam));
            }
            assert!(v.r.oit_frames > before, "{samples} samples: the glass pass was drawn");
        }
    }

    /// Two panes across the view, `near` 3 m and `far` 8 m from the eye, seen from above.
    fn stacked_panes(near: [u8; 3], far: [u8; 3]) -> (Scene, OrbitCamera) {
        let pane = |element, rgb, z: f32| SceneMesh {
            element,
            tag: crate::scene::tag_rgb(rgb, true),
            positions: vec![[-2., -2., z], [2., -2., z], [2., 2., z], [-2., 2., z]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let cam = OrbitCamera { pitch: 1.5, distance: 5.0, scene_radius: 6.0, ..Default::default() };
        (Scene::new(vec![pane(1, near, 2.0), pane(2, far, -3.0)]), cam)
    }

    /// At room distances the nearer pane rules the colour: swapping the colours of the panes at
    /// 3 m and 8 m turns the picture from reddish to bluish.
    #[test]
    fn the_nearer_glass_pane_rules_the_colour_at_room_distances() {
        let (red, blue) = ([220, 40, 40], [40, 60, 220]);
        let shoot = |near, far| -> Option<i32> {
            let (s, cam) = stacked_panes(near, far);
            let mut v = Views::new(&s, 1, (96, 96)).ok()?;
            let mut img = vec![];
            for _ in 0..crate::perf::LADDER as usize + 3 {
                img = v.frame(std::slice::from_ref(&cam)).remove(0);
            }
            assert!(v.r.oit_frames > 0, "the glass went through the order-independent path");
            let k = (48 * 96 + 48) * 4;
            Some(i32::from(img[k]) - i32::from(img[k + 2]))
        };
        let (Some(r), Some(b)) = (shoot(red, blue), shoot(blue, red)) else {
            return gpu_skipped("no adapter");
        };
        assert!(r > b + 15, "red over blue: red minus blue {r}, blue over red: {b}");
    }

    /// Hundreds of panes right before the eye add up past what a half float holds unless the
    /// weight is capped low: the glass stays in the picture.
    #[test]
    fn hundreds_of_near_glass_panes_do_not_vanish() {
        let panes = (0..800u32).map(|k| {
            let z = 4.6 + k as f32 * 0.00025;
            SceneMesh {
                element: k + 1,
                tag: crate::scene::tag_rgb([220, 40, 40], true),
                positions: vec![[-2., -2., z], [2., -2., z], [2., 2., z], [-2., 2., z]],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            }
        });
        let cam = OrbitCamera { pitch: 1.5, distance: 5.0, scene_radius: 6.0, ..Default::default() };
        let Ok(mut v) = Views::new(&Scene::new(panes.collect()), 1, (96, 96)) else {
            return gpu_skipped("no adapter");
        };
        let mut img = vec![];
        for _ in 0..crate::perf::LADDER as usize + 3 {
            img = v.frame(std::slice::from_ref(&cam)).remove(0);
        }
        assert!(v.r.oit_frames > 0, "the glass went through the order-independent path");
        let k = (48 * 96 + 48) * 4;
        assert!(i32::from(img[k]) > i32::from(img[k + 2]) + 40, "red glass shows: {:?}", &img[k..k + 4]);
    }

    /// Glass frames under the Khronos validation layer, in processes of their own (the layer is
    /// picked by environment): no write may follow another without a barrier that covers it.
    #[test]
    fn glass_passes_leave_no_write_after_write_hazard() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "headless::tests::crossing_glass_panes_look_the_same_in_either_draw_order",
                "headless::tests::hundreds_of_near_glass_panes_do_not_vanish",
                "headless::tests::glass_targets_belong_to_their_view_and_only_where_used",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("WGPU_BACKEND", "vulkan")
            .env("VK_INSTANCE_LAYERS", "VK_LAYER_KHRONOS_validation")
            .env("VK_LAYER_ENABLES", "VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT")
            .env("VK_LOADER_DEBUG", "layer")
            .output()
            .unwrap();
        let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if !log.contains("libVkLayer_khronos_validation") && !log.contains("VkLayer_khronos_validation.dll") {
            return crate::test_env::validation_skipped("the layer is not installed");
        }
        assert!(out.status.success() && log.contains("3 passed"), "the glass tests did not run: {log}");
        let hazards = log.matches("SYNC-HAZARD-WRITE-AFTER-WRITE ]").count();
        let at = log.find("SYNC-HAZARD-WRITE-AFTER-WRITE ]").map_or("", |i| &log[i..log.len().min(i + 900)]);
        assert_eq!(hazards, 0, "{at}");
    }

    /// Views of different size keep their own glass targets (none is made again from frame to
    /// frame), and a view whose glass goes the realistic HDR way holds none.
    #[test]
    fn glass_targets_belong_to_their_view_and_only_where_used() {
        let (s, cam) = stacked_panes([220, 40, 40], [40, 60, 220]);
        let Ok(mut v) = Views::new(&s, 2, (96, 96)) else {
            return gpu_skipped("no adapter");
        };
        v.sizes = vec![(96, 96), (64, 48)];
        let turned = |k: u32| {
            let mut c = cam.clone();
            c.orbit(k as f32 * 2.0, 0.0);
            [c.clone(), c]
        };
        for k in 0..4 {
            v.frame(&turned(k));
        }
        let (frames, made) = (v.r.oit_frames, v.r.oit_targets_made());
        for k in 4..10 {
            v.frame(&turned(k));
        }
        assert!(v.r.oit_frames > frames, "glass is drawn this way while the cameras turn");
        assert_eq!(v.r.oit_targets_made(), made, "targets remade while two views of different size turn");

        let Ok(mut v) = Views::new(&s, 1, (96, 96)) else { return gpu_skipped("no picture") };
        if !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.fx = Some(crate::graphics::FrameFx {
            samples: 1,
            realistic: true,
            accum: 8,
            ..crate::graphics::FrameFx::from_quality(Quality::High)
        });
        for k in 0..3 {
            v.frame(&turned(k)[..1]);
        }
        assert_eq!((v.r.oit_frames, v.r.oit_targets_made()), (0, 0), "HDR glass needs no such targets");
        assert!(!v.r.oit_held());
    }

    /// One quad facing the camera, element 3.
    fn facing_quad() -> (Scene, OrbitCamera) {
        let s = Scene::new(vec![SceneMesh {
            element: 3,
            tag: 0,
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        }]);
        let mut cam = OrbitCamera {
            pitch: 1.5,
            ..Default::default()
        };
        cam.fit(
            &Aabb {
                min: Vec3::new(-1., -1., 0.),
                max: Vec3::new(1., 1., 0.),
            },
            1.0,
        );
        (s, cam)
    }

    #[test]
    fn rgba_frame_has_the_size_and_the_highlight_colour() {
        let (s, cam) = facing_quad();
        let plain = match render_rgba(&s, &cam, (96, 64), &Look::default()) {
            Ok(i) => i,
            Err(e) => return gpu_skipped(&e),
        };
        assert_eq!((plain.w, plain.h), (96, 64));
        assert_eq!(plain.rgba.len(), 96 * 64 * 4);
        let at = |i: &Image, x: usize, y: usize| {
            let k = (y * i.w as usize + x) * 4;
            [i.rgba[k], i.rgba[k + 1], i.rgba[k + 2]]
        };
        // the corner is background, the middle is the quad
        assert_ne!(at(&plain, 48, 32), at(&plain, 1, 1));
        let red = Look {
            highlight: &[(3, 4)],
            accent: Some([220, 30, 30, 255]),
            ..Look::default()
        };
        let hot = render_rgba(&s, &cam, (96, 64), &red).unwrap();
        let lean = |p: [u8; 3]| i32::from(p[0]) - i32::from(p[2]);
        let shift = lean(at(&hot, 48, 32)) - lean(at(&plain, 48, 32));
        assert!(shift > 15, "highlighted pixel leans to the accent: {shift}");
        assert_eq!(at(&hot, 1, 1), at(&plain, 1, 1), "the background is untouched");
        let outside = Look {
            clip: Some([5., 5., -1., 6., 6., 1.]),
            ..Look::default()
        };
        let cut = render_rgba(&s, &cam, (96, 64), &outside).unwrap();
        // probe between ground grid lines (1 m step): the frame centre is the origin, where the
        // grid's axis lines cross, and the grid is not part of the model the section box cuts
        let c = cam.view_proj(96.0 / 64.0) * Vec3::new(0.5, 0.5, 0.0).extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize, ((0.5 - c.y / c.w * 0.5) * 64.0) as usize);
        assert_ne!(at(&plain, x, y), at(&plain, 1, 1), "the probe lies on the quad");
        // the ground under the model is shaded by distance from the look-at point, so the
        // background at the probe may differ from the corner's by a unit
        let gone = |p: [u8; 3]| p.iter().zip(at(&cut, 1, 1)).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(gone(at(&cut, x, y)), "everything outside the section box is gone: {:?} vs {:?}", at(&cut, x, y), at(&cut, 1, 1));
        assert!(!gone(at(&plain, x, y)), "the probe tells the quad from the background");
    }

    #[test]
    fn a_plane_at_thirty_degrees_cuts_the_picture() {
        let (s, cam) = facing_quad();
        let plain = match render_rgba(&s, &cam, (96, 64), &Look::default()) {
            Ok(i) => i,
            Err(e) => return gpu_skipped(&e),
        };
        let out = Vec3::new(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
        let look = Look {
            plane: crate::HalfSpace::through(Vec3::ZERO, out),
            ..Look::default()
        };
        let cut = render_rgba(&s, &cam, (96, 64), &look).unwrap();
        let at = |i: &Image, p: Vec3| {
            let c = cam.view_proj(96.0 / 64.0) * p.extend(1.0);
            let x = ((c.x / c.w * 0.5 + 0.5) * 96.0) as usize;
            let y = ((0.5 - c.y / c.w * 0.5) * 64.0) as usize;
            let k = (y * i.w as usize + x) * 4;
            [i.rgba[k], i.rgba[k + 1], i.rgba[k + 2]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
        // half a metre to each side of the plane, off the ground grid
        let (kept, gone) = (out * -0.5, out * 0.5);
        assert!(near(at(&cut, kept), at(&plain, kept)), "the kept side stays");
        assert!(!near(at(&cut, gone), at(&plain, gone)), "the other side is cut");
    }

    #[test]
    fn realistic_wall_keeps_the_colour_of_the_shaded_style() {
        // a wall facing the camera: the realistic style decodes sRGB exactly and tone-maps with the
        // neutral curve at an exposure that matches the shaded style's lit wall
        let rgb = [0xC8u8, 0xC0, 0xB0];
        let wall = SceneMesh {
            element: 1,
            tag: crate::scene::tag_rgb(rgb, false),
            positions: vec![[-2., 0., 0.], [2., 0., 0.], [2., 0., 3.], [-2., 0., 3.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![wall]);
        let mut cam = OrbitCamera { yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.15, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-2., 0., 0.), max: Vec3::new(2., 0., 3.) }, 1.0);
        let shot = |realistic| {
            render_rgba(&s, &cam, (96, 96), &Look { realistic, ..Look::default() })
        };
        let (Ok(shaded), Ok(real)) = (shot(false), shot(true)) else {
            return gpu_skipped(NO_PICTURE);
        };
        let at = |i: &Image| {
            let k = (48 * 96 + 48) * 4;
            [i.rgba[k], i.rgba[k + 1], i.rgba[k + 2]]
        };
        let (a, b) = (at(&shaded), at(&real));
        for c in 0..3 {
            assert!(
                (f32::from(a[c]) - f32::from(b[c])).abs() / f32::from(a[c]) <= 0.03,
                "realistic {b:?} matches shaded {a:?}"
            );
        }
    }

    fn px(i: &Image, x: usize, y: usize) -> [u8; 3] {
        let k = (y * i.w as usize + x) * 4;
        [i.rgba[k], i.rgba[k + 1], i.rgba[k + 2]]
    }

    /// The flat styles draw a face of a painted layer in its colour, not the class colour.
    #[test]
    fn a_painted_layer_shows_in_every_flat_style() {
        use crate::style::VisualStyle;
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let _paint = crate::texture::PAINT.write().unwrap_or_else(|e| e.into_inner());
        let (mut s, cam) = facing_quad();
        let mut face = (*s.meshes[0]).clone();
        face.tag = with_layer(0, 0);
        s = Scene::new(vec![face]);
        for style in [VisualStyle::Shaded, VisualStyle::ShadedEdges, VisualStyle::Consistent, VisualStyle::XRay] {
            let mut seen = vec![];
            for paint in [None, Some([200, 20, 20])] {
                let layer = TexLayer::look("concrete", [128, 128, 128], 1.0, 0.8, 0.0).unwrap();
                publish(TextureSet { layers: vec![layer], faces: vec![None], paint: vec![paint] });
                let look = Look { style, quality: Quality::Off, ..Look::default() };
                let img = render_rgba(&s, &cam, (96, 64), &look);
                publish(TextureSet::default());
                let img = match img {
                    Ok(i) => i,
                    Err(e) => return gpu_skipped(&e),
                };
                // off the grid lines through the middle
                let [r, g, b] = px(&img, 55, 24);
                seen.push(i32::from(r) - i32::from(g.max(b)));
            }
            // x-ray is see-through: the background dilutes the paint
            let least = if matches!(style, VisualStyle::XRay) { 20 } else { 60 };
            assert!(seen[0] < 30 && seen[1] > least, "{style:?}: redness without and with paint {seen:?}");
        }
    }

    #[test]
    fn xray_face_is_even_not_dithered() {
        let (s, cam) = facing_quad();
        let look = Look { style: crate::style::VisualStyle::XRay, quality: Quality::Off, ..Look::default() };
        let img = match render_rgba(&s, &cam, (96, 64), &look) {
            Ok(i) => i,
            Err(e) => return gpu_skipped(&e),
        };
        // a 4x4 block between grid lines: a screen door would show face and background in turns
        let c = cam.view_proj(96.0 / 64.0) * Vec3::new(0.5, 0.5, 0.0).extend(1.0);
        let (x0, y0) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize - 2, ((0.5 - c.y / c.w * 0.5) * 64.0) as usize - 2);
        let first = px(&img, x0, y0);
        assert_ne!(first, px(&img, 1, 1), "the face tints what is behind it");
        for y in y0..y0 + 4 {
            for x in x0..x0 + 4 {
                let p = px(&img, x, y);
                let d = p.iter().zip(first).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
                assert!(d <= 2, "x-ray face is even: {p:?} at ({x},{y}) vs {first:?}");
            }
        }
    }

    /// A box `[x0, y0, z0, x1, y1, z1]` with its crease edges.
    fn slab_of(element: u32, tag: u32, b: [f32; 6]) -> SceneMesh {
        let p = |i: usize| [b[if i & 1 == 0 { 0 } else { 3 }], b[if i & 2 == 0 { 1 } else { 4 }], b[if i & 4 == 0 { 2 } else { 5 }]];
        let q = [[0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5], [0, 2, 3, 1], [4, 5, 7, 6]];
        SceneMesh {
            element,
            tag,
            positions: (0..8).map(p).collect(),
            triangles: q.iter().flat_map(|f| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]]).collect(),
        }
    }

    #[test]
    fn ghosts_stay_behind_what_is_in_focus() {
        use crate::scene::tag_rgb;
        let wall = || slab_of(1, 0, [-2.0, 0.0, 0.0, 2.0, 0.2, 3.0]);
        let pipe = || slab_of(2, tag_rgb([220, 40, 40], false), [0.5, 1.0, 1.0, 1.5, 1.3, 2.0]);
        let chair = || slab_of(3, tag_rgb([90, 60, 30], false), [-1.5, -1.0, 1.0, -0.5, -0.8, 2.0]);
        let mut cam = OrbitCamera { yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.1, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-2.5, -1.0, -0.5), max: Vec3::new(2.5, 1.3, 3.5) }, 1.5);
        let mut cats = [1.0; 16];
        (cats[1], cats[6], cats[9]) = (-0.08, 1.0, 0.0);
        let look = Look { quality: Quality::Off, cats: Some(cats), ..Look::default() };
        let shot = |m: Vec<SceneMesh>, c: Vec<u8>| render_rgba(&Scene::new(m).with_cats(c), &cam, (192, 128), &look);
        let (all, alone, bare) = match (
            shot(vec![wall(), pipe(), chair()], vec![1, 6, 9]),
            shot(vec![pipe()], vec![6]),
            shot(vec![wall()], vec![1]),
        ) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            _ => return gpu_skipped(NO_PICTURE),
        };
        let at = |i: &Image, p: Vec3| {
            let c = cam.view_proj(1.5) * p.extend(1.0);
            px(i, ((c.x / c.w * 0.5 + 0.5) * 192.0) as usize, ((0.5 - c.y / c.w * 0.5) * 128.0) as usize)
        };
        let apart = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap_or(0);
        let back = px(&all, 1, 1);
        // the service behind the wall has the colour it has without any wall
        let service = Vec3::new(1.0, 1.0, 1.5);
        assert!(apart(at(&all, service), at(&alone, service)) <= 2, "{:?} {:?}", at(&all, service), at(&alone, service));
        // the wall is there and pale; what is hidden leaves no trace on it
        let face = Vec3::new(-1.0, 0.0, 0.6);
        assert!((2..60).contains(&apart(at(&all, face), back)), "{:?} on {back:?}", at(&all, face));
        let seat = Vec3::new(-1.0, -1.0, 1.5);
        assert!(apart(at(&all, seat), at(&bare, seat)) <= 1, "hidden: {:?} {:?}", at(&all, seat), at(&bare, seat));
        // the far top edge of the wall runs through its front face as a line in other styles
        let (a, b) = (at(&bare, Vec3::new(0.0, 0.0, 1.0)), at(&bare, Vec3::new(0.0, 0.0, 2.8)));
        assert!(apart(a, b) <= 12, "no inner edges: {a:?} {b:?}");
        // the building's own outline is the only line: darker than both the ghost and the background
        let lum = |p: [u8; 3]| p.iter().map(|&v| i32::from(v)).sum::<i32>();
        let edge = (0..192).map(|x| lum(px(&bare, x, 70))).min().unwrap_or(0);
        assert!(edge + 30 < lum(back).min(lum(at(&bare, face))), "outline {edge}, ghost {:?}, background {back:?}", at(&bare, face));
    }

    #[test]
    fn a_more_opaque_material_hides_more_of_what_is_behind() {
        use crate::scene::{tag_rgb, tag_see};
        let mut cam = OrbitCamera { yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-2.0, 0.0, 0.0), max: Vec3::new(2.0, 1.2, 3.0) }, 1.5);
        let shot = |opacity: f32| {
            let look = Look { quality: Quality::Off, ..Look::default() };
            let pane = slab_of(1, tag_see([220, 30, 30], opacity), [-2.0, 0.0, 0.0, 2.0, 0.1, 3.0]);
            let wall = slab_of(2, tag_rgb([30, 30, 220], false), [-2.0, 1.0, 0.0, 2.0, 1.1, 3.0]);
            render_rgba(&Scene::new(vec![pane, wall]), &cam, (192, 128), &look)
        };
        let (Ok(low), Ok(mid), Ok(high)) = (shot(0.1), shot(0.5), shot(0.9)) else {
            return gpu_skipped(NO_PICTURE);
        };
        let blue = |i: &Image| {
            let p = px(i, 96, 64);
            i32::from(p[2]) - i32::from(p[0])
        };
        assert!(blue(&low) > blue(&mid) + 15 && blue(&mid) > blue(&high) + 15, "{} {} {}", blue(&low), blue(&mid), blue(&high));
    }

    #[test]
    fn panes_are_ghosts_room_volumes_are_not_and_the_selection_is_marked() {
        use crate::renderer::with_cat;
        use crate::scene::{tag_rgb, TAG_GLASS};
        let b = [-2.0, 0.0, 0.0, 2.0, 0.2, 3.0];
        let mut cam = OrbitCamera { yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.1, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-2.5, -1.0, -0.5), max: Vec3::new(2.5, 1.3, 3.5) }, 1.5);
        let mut cats = [1.0; 16];
        (cats[4], cats[7], cats[9]) = (-0.08, -0.08, 0.0);
        let shot = |tag: u32, cat: u8, highlight: &[(u32, u32)]| {
            let look = Look { quality: Quality::Off, cats: Some(cats), highlight, accent: Some([230, 120, 0, 255]), ..Look::default() };
            let scene = Scene::new(vec![slab_of(1, tag, b)]).with_cats(vec![cat]);
            render_rgba(&scene, &cam, (192, 128), &look)
        };
        let room = with_cat(tag_rgb([79, 163, 107], true), 9);
        let (pane, painted, volume, picked) = match (
            shot(TAG_GLASS, 4, &[]),
            shot(tag_rgb([200, 220, 240], true), 7, &[]),
            shot(room, 9, &[]),
            shot(TAG_GLASS, 4, &[(1, 2)]),
        ) {
            (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
            _ => return gpu_skipped(NO_PICTURE),
        };
        let c = cam.view_proj(1.5) * Vec3::new(-1.0, 0.0, 0.6).extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 192.0) as usize, ((0.5 - c.y / c.w * 0.5) * 128.0) as usize);
        let from_back = |i: &Image| {
            let (p, q) = (px(i, x, y), px(i, 1, 1));
            p.iter().zip(q).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0)
        };
        assert!((2..60).contains(&from_back(&pane)), "glass {}", from_back(&pane));
        assert!((2..60).contains(&from_back(&painted)), "painted glass {}", from_back(&painted));
        assert!(from_back(&volume) <= 1, "a room volume is not drawn: {}", from_back(&volume));
        let (p, q) = (px(&picked, x, y), px(&pane, x, y));
        assert!(p[0] > p[2].saturating_add(15) && q[2] > p[2].saturating_add(25), "selected ghost in the accent colour: {p:?}, {q:?} without");
    }

    #[test]
    fn sun_of_a_place_and_time_lights_the_frame() {
        let (s, cam) = facing_quad();
        let at = |hour| {
            let sun = crate::sun::SunAt { latitude: 0.0, day: 81, hour };
            render_rgba(&s, &cam, (96, 64), &Look { quality: Quality::Off, sun: Some(sun), ..Look::default() })
        };
        let (Ok(noon), Ok(low), Ok(night)) = (at(12.0), at(6.6), at(0.0)) else {
            return gpu_skipped(NO_PICTURE);
        };
        // between grid lines: the frame centre is where the axes cross
        let c = cam.view_proj(96.0 / 64.0) * Vec3::new(0.5, 0.5, 0.0).extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize, ((0.5 - c.y / c.w * 0.5) * 64.0) as usize);
        let lum = |i: &Image| px(i, x, y).iter().map(|&v| u32::from(v)).sum::<u32>();
        assert!(lum(&noon) > lum(&low) + 15, "overhead sun lights a roof more: {} vs {}", lum(&noon), lum(&low));
        assert!(lum(&low) > lum(&night), "below the horizon only the sky lights it: {} vs {}", lum(&low), lum(&night));
    }

    #[test]
    fn ground_grid_far_away_does_not_beat_into_moire() {
        // two specks far apart: the grid spans the whole plot, the view skims over it
        let speck = |element, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![[x, x, 0.], [x + 0.1, x, 0.], [x, x + 0.1, 0.]],
            triangles: vec![[0, 1, 2]],
        };
        let s = Scene::new(vec![speck(1, -150.0), speck(2, 150.0)]);
        let cam = OrbitCamera { target: Vec3::ZERO, yaw: 0.3, pitch: 0.12, distance: 12.0, scene_radius: 220.0, ..Default::default() };
        let (w, h) = (320u32, 200u32);
        let img = match render_rgba(&s, &cam, (w, h), &Look { quality: Quality::Off, ..Look::default() }) {
            Ok(i) => i,
            Err(e) => return gpu_skipped(&e),
        };
        // the band just under the horizon: neighbouring pixels must not flicker between line and gap
        let horizon = ((1.0 - cam.pitch.tan() / (cam.fov_y * 0.5).tan()) * h as f32 * 0.5) as usize + 2;
        let mut jump = 0u32;
        let mut n = 0u32;
        for y in horizon..(horizon + 25).min(h as usize - 1) {
            for x in 0..w as usize - 1 {
                let (a, b) = (px(&img, x, y), px(&img, x + 1, y));
                jump += a.iter().zip(b).map(|(p, q)| u32::from(p.abs_diff(q))).sum::<u32>();
                n += 1;
            }
        }
        let mean = jump as f32 / n as f32;
        assert!(mean < 1.5, "far grid is calm, mean step between neighbours {mean}");
    }

    /// Corners of a thin post and of a wide block beside it.
    const POST: (Vec3, Vec3) = (Vec3::new(-0.05, -0.05, 0.01), Vec3::new(0.05, 0.05, 2.5));
    const BLOCK: (Vec3, Vec3) = (Vec3::new(-3.0, 1.0, 0.01), Vec3::new(-1.0, 3.0, 2.5));

    /// Does the line from `o` along `d` pass through the box?
    fn passes(o: Vec3, d: Vec3, (lo, hi): (Vec3, Vec3)) -> bool {
        let (a, b) = ((lo - o) / d, (hi - o) / d);
        a.min(b).max_element() < a.max(b).min_element()
    }

    fn sun_dir(cam: &OrbitCamera) -> Vec3 {
        Vec3::from_slice(&FrameUniforms::new(cam, 1.0, None).light_dir[..3])
    }

    /// Eye ray of a pixel centre and its point on the ground z = 0, if it meets the ground.
    fn on_ground(cam: &OrbitCamera, (w, h): (u32, u32), k: usize) -> Option<(Vec3, Vec3)> {
        let (x, y) = ((k as u32 % w) as f32 + 0.5, (k as u32 / w) as f32 + 0.5);
        let r = cam.ray(x / w as f32 * 2.0 - 1.0, 1.0 - y / h as f32 * 2.0, w as f32 / h as f32);
        (r.dir.z < -1e-3).then(|| (r.dir, r.origin - r.dir * (r.origin.z / r.dir.z)))
    }

    /// Linear light of a pixel, all channels together.
    fn light_of(i: &Image, k: usize) -> f64 {
        i.rgba[k * 4..k * 4 + 3].iter().map(|&v| srgb_to_linear(v)).sum()
    }

    /// A thin post near the eye on a big site: the far end of the site stretches one sun map
    /// over hundreds of metres; the near cascade gives the post its shadow.
    fn post_on_site(boxes: &[(Vec3, Vec3)]) -> (Scene, OrbitCamera) {
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let mut m = vec![
            quad(1, crate::scene::TAG_SLAB, [[-8., -8., 0.], [8., -8., 0.], [8., 8., 0.], [-8., 8., 0.]]),
            // a far corner of the site, in view: the single map must reach it
            quad(2, crate::scene::TAG_SLAB, [[150., 150., 0.], [151., 150., 0.], [151., 151., 0.], [150., 151., 0.]]),
        ];
        for (n, (a, b)) in boxes.iter().enumerate() {
            let c = [[a.x, a.y], [b.x, a.y], [b.x, b.y], [a.x, b.y]];
            let element = 3 + n as u32;
            for k in 0..4 {
                let (p, q) = (c[k], c[(k + 1) % 4]);
                m.push(quad(element, 0, [[p[0], p[1], a.z], [q[0], q[1], a.z], [q[0], q[1], b.z], [p[0], p[1], b.z]]));
            }
            m.push(quad(element, 0, c.map(|p| [p[0], p[1], b.z])));
        }
        // from the south-west, looking over the post towards the far corner
        let cam = OrbitCamera { target: Vec3::new(1.0, 1.0, 0.0), yaw: 3.93, pitch: 0.45, distance: 7.0, scene_radius: 220.0, ..Default::default() };
        (Scene::new(m), cam)
    }

    /// Ground pixels the post takes more than half of the sun from, and how many pixel centres
    /// lie in its true shadow. Full shadow is what the block beside it casts in the same frame.
    fn post_shadow_px(cascades: u32) -> Option<(usize, usize)> {
        let size = (384u32, 256u32);
        let shot = |boxes: &[(Vec3, Vec3)]| {
            let (s, cam) = post_on_site(boxes);
            render_rgba(&s, &cam, size, &Look { quality: Quality::Medium, cascades: Some(cascades), ..Look::default() }).ok()
        };
        let (all, no_post, bare) = (shot(&[POST, BLOCK])?, shot(&[BLOCK])?, shot(&[])?);
        let cam = post_on_site(&[]).1;
        let sun = sun_dir(&cam);
        // three pixels around a body belong to it and its outline
        let pad = Vec3::splat(3.0 * 2.0 * cam.distance * (cam.fov_y * 0.5).tan() / size.1 as f32);
        let ground: Vec<(usize, Vec3)> = (0..(size.0 * size.1) as usize)
            .filter_map(|k| on_ground(&cam, size, k).map(|(d, g)| (k, d, g)))
            .filter(|(_, d, g)| g.abs().max_element() < 7.9 && [POST, BLOCK].iter().all(|b| !passes(cam.eye(), *d, (b.0 - pad, b.1 + pad))))
            .map(|(k, _, g)| (k, g))
            .collect();
        // the heart of the block's shadow, past the filter of the single map (2.5 texels of 0.26 m)
        let heart = |g: Vec3| [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].iter().all(|&(x, y)| passes(g + Vec3::new(x, y, 0.0) * 0.65, sun, BLOCK));
        let mut full: Vec<f64> = ground.iter().filter(|(_, g)| heart(*g)).map(|&(k, _)| light_of(&bare, k) - light_of(&no_post, k)).collect();
        assert!(full.len() >= 20, "the block's shadow is in the picture: {} px", full.len());
        full.sort_by(f64::total_cmp);
        let full = full[full.len() / 2];
        assert!(full > 0.1, "the block shades the ground: {full}");
        // two levels of an 8-bit channel: the rounding of the four pixel values compared
        let round = |k: usize| bare.rgba[k * 4..k * 4 + 3].iter().map(|&v| srgb_to_linear(v.saturating_add(2)) - srgb_to_linear(v)).sum::<f64>();
        let dark = ground.iter().filter(|&&(k, _)| light_of(&no_post, k) - light_of(&all, k) > full * 0.5 + round(k)).count();
        let expected = ground.iter().filter(|(_, g)| passes(*g, sun, POST)).count();
        Some((dark, expected))
    }

    #[test]
    fn a_thin_post_near_the_eye_casts_a_shadow_with_cascades() {
        let (Some((one, expected)), Some((two, _)), Some((three, _))) = (post_shadow_px(1), post_shadow_px(2), post_shadow_px(3)) else {
            return gpu_skipped("no adapter");
        };
        assert!(expected >= 100, "the true shadow is in the picture: {expected} px");
        // Across the light the post is 0.1 * (0.90 + 0.44) = 0.13 m wide, half a texel of the single
        // map: it fills one texel row at most, and of two taps 1.8 texels apart one can meet it.
        // So one map takes half of the sun at most; a tenth is left for stray pixels.
        assert!(one * 10 <= expected, "one map only smears the post: {one} px of {expected}");
        // A near texel is 0.04 m, the post covers three: the shadow is full in the middle and falls
        // to half at its true edge; the texel grid may take half a texel from both sides (a third).
        assert!(two * 2 >= expected && two >= one * 5, "cascades bring the post's shadow: {two} px of {expected}, {one} px with one map");
        assert!(three * 10 >= two * 9, "a third cascade keeps it: {three} vs {two}");
    }

    /// The top of a long wall draws a straight shadow edge over a flat floor, away from the eye and
    /// through every cascade; the edge must not jump where one cascade hands over to the next.
    #[test]
    fn cascades_meet_without_a_jump_on_a_flat_floor() {
        let size = (384u32, 256u32);
        let aspect = size.0 as f32 / size.1 as f32;
        let sun = sun_dir(&OrbitCamera::default());
        let away = Vec3::new(sun.x, sun.y, 0.0).normalize();
        // along the wall, square to the sun: a row of every sun map, so the edge has no steps
        let along = Vec3::new(away.y, -away.x, 0.0);
        let at = |s: f32, c: f32, z: f32| (along * s + away * c + Vec3::Z * z).to_array();
        let height = 4.2_f32;
        let edge = height * sun.truncate().length() / -sun.z;
        let mid = 35.0_f32;
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let floor = || quad(1, crate::scene::TAG_SLAB, [at(-40., -20., 0.), at(150., -20., 0.), at(150., 20., 0.), at(-40., 20., 0.)]);
        let wall = quad(2, 0, [at(-30., 0., 0.), at(130., 0., 0.), at(130., 0., height), at(-30., 0., height)]);
        let cam = OrbitCamera {
            target: Vec3::from_array(at(mid, edge, 0.0)),
            yaw: (-along.y).atan2(-along.x),
            pitch: 0.5,
            distance: 30.0,
            scene_radius: 220.0,
            ..Default::default()
        };
        let (bare, with) = (Scene::new(vec![floor()]), Scene::new(vec![floor(), wall]));
        let shot = |s: &Scene, n| render_rgba(s, &cam, size, &Look { quality: Quality::Medium, cascades: Some(n), ..Look::default() });
        let Ok(one) = shot(&with, 1) else {
            return gpu_skipped("no adapter");
        };
        // light at a floor point, between the four pixels around it
        let read = |i: &Image, s: f32, c: f32| {
            let p = cam.project(Vec3::from_array(at(s, c, 0.0)), aspect);
            let (x, y) = ((p.x + 1.0) * 0.5 * size.0 as f32 - 0.5, (1.0 - p.y) * 0.5 * size.1 as f32 - 0.5);
            assert!(x >= 0.0 && y >= 0.0 && x < size.0 as f32 - 1.0 && y < size.1 as f32 - 1.0, "station {s} is in the picture");
            let (fx, fy) = (f64::from(x.fract()), f64::from(y.fract()));
            let px = |dx: usize, dy: usize| light_of(i, (y as usize + dy) * size.0 as usize + x as usize + dx);
            (px(0, 0) * (1.0 - fx) + px(1, 0) * fx) * (1.0 - fy) + (px(0, 1) * (1.0 - fx) + px(1, 1) * fx) * fy
        };
        for n in [2, 3] {
            let (Ok(lit), Ok(pic)) = (shot(&bare, n), shot(&with, n)) else {
                panic!("the adapter drew one cascade and not {n}");
            };
            // open floor and the middle of the shadow: the bias of every cascade fits its texel, so
            // the picture is that of the single map on both sides of the seam
            let jump = (0..(size.0 * size.1) as usize)
                .filter(|&k| {
                    on_ground(&cam, size, k).is_some_and(|(_, g)| {
                        let (s, c) = (g.dot(along), g.dot(away));
                        s < 120.0 && ((c > edge + 1.2 && c < 15.0) || (c > 1.2 && c < edge - 1.2))
                    })
                })
                .map(|k| (0..3).map(|j| pic.rgba[k * 4 + j].abs_diff(one.rgba[k * 4 + j])).max().unwrap_or(0))
                .max()
                .unwrap_or(u8::MAX);
            assert!(jump <= 1, "{n} cascades leave flat light alone: {jump} levels");
            // share of the sun lost just inside the edge every half metre, against full shadow
            // at the same distance
            let lost = |s: f32, c: f32| read(&lit, s, c) - read(&pic, s, c);
            let v: Vec<f64> = (0..64)
                .map(|k| {
                    let s = mid - 12.0 + k as f32 * 0.5;
                    let near_edge = [0.08_f32, 0.10, 0.12, 0.14, 0.16].iter().map(|d| lost(s, edge - d)).sum::<f64>() / 5.0;
                    near_edge / lost(s, edge * 0.5).max(1e-6)
                })
                .collect();
            let mean = |r: &[f64]| r.iter().sum::<f64>() / r.len() as f64;
            let total = mean(&v[..8]) - mean(&v[56..]);
            assert!(total >= 0.25, "{n} cascades: the edge goes from sharp to soft in the picture: {total:.3}");
            // a hard seam changes all of it within a metre; a smooth fade over a tenth of the box
            // (28 m for the nearer of two) at most 1.5 / 2.8 = 0.54 of it: the limit is between
            let step = v.windows(3).map(|w| (w[2] - w[0]).abs()).fold(0.0, f64::max);
            assert!(step <= total * 0.75, "{n} cascades: the edge jumps at the seam: {step:.3} of {total:.3} within a metre");
        }
    }

    #[test]
    fn cascades_keep_the_frame_time_within_budget() {
        let (s, cam) = post_on_site(&[POST]);
        let size = (640, 360);
        let warm = run_cascades(&s, &cam, size, 4, 1);
        let Ok(info) = warm else {
            return gpu_skipped("no adapter");
        };
        let time = |n| (0..3).map(|_| run_cascades(&s, &cam, size, 24, n).map_or(f64::MAX, |r| r.avg_ms)).fold(f64::MAX, f64::min);
        let (one, two) = (time(1), time(2));
        // a software rasteriser pays every extra shadow triangle per pixel
        let soft = info.adapter.to_lowercase().contains("warp")
            || info.adapter.to_lowercase().contains("llvmpipe")
            || info.adapter.to_lowercase().contains("swiftshader");
        let budget = if soft { 2.0 } else { 1.35 };
        // below a millisecond the timer noise is larger than the work
        assert!(two <= one * budget + 1.0, "two cascades {two:.2} ms vs one {one:.2} ms ({})", info.adapter);
    }

    /// A box on a plate: silhouettes, a cast shadow and inner corners.
    fn box_on_plate() -> (Scene, OrbitCamera) {
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh {
            element,
            tag,
            positions: p.to_vec(),
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let (a, h) = (0.5_f32, 2.0_f32);
        let mut m = vec![
            quad(1, crate::scene::TAG_SLAB, [[-3., -3., 0.], [3., -3., 0.], [3., 3., 0.], [-3., 3., 0.]]),
            quad(2, 0, [[-a, -a, h], [a, -a, h], [a, a, h], [-a, a, h]]),
        ];
        let c = [[-a, -a], [a, -a], [a, a], [-a, a]];
        for k in 0..4 {
            let (p, q) = (c[k], c[(k + 1) % 4]);
            m.push(quad(2, 0, [[p[0], p[1], 0.], [q[0], q[1], 0.], [q[0], q[1], h], [p[0], p[1], h]]));
        }
        let mut cam = OrbitCamera { pitch: 0.5, yaw: 0.8, ..Default::default() };
        cam.fit(&Aabb { min: Vec3::new(-3., -3., 0.), max: Vec3::new(3., 3., h) }, 1.5);
        (Scene::new(m), cam)
    }

    /// The colours of a model do not fade when the point looked at comes close to the eye (a walk,
    /// a detail before the building): the haze lies behind the model, not on it.
    #[test]
    fn a_near_target_does_not_put_haze_on_the_model() {
        let (s, far) = box_on_plate();
        let mut near = far.clone();
        near.to_first_person(0.5);
        let shot = |cam: &OrbitCamera| {
            let mut v = Views::new(&s, 1, (160, 100)).ok()?;
            v.sky = Some(crate::style::SkyPreset::Noon);
            Some(v.frame(std::slice::from_ref(cam)).remove(0))
        };
        let (Some(a), Some(b)) = (shot(&far), shot(&near)) else { return gpu_skipped(NO_PICTURE) };
        // the plate beside the box and the box
        for p in [Vec3::new(2.0, 2.0, 0.0), Vec3::new(2.5, -2.0, 0.0), Vec3::new(0.0, 0.0, 2.0)] {
            let c = far.project(p, 1.6);
            let (x, y) = (((c.x * 0.5 + 0.5) * 160.0) as usize, ((0.5 - c.y * 0.5) * 100.0) as usize);
            let i = (y * 160 + x) * 4;
            assert!(diff(&a[i..i + 3], &b[i..i + 3]) <= 8, "{p}: {:?} to {:?}", &a[i..i + 3], &b[i..i + 3]);
        }
    }

    /// A wall folded by 24 degrees is shaded smooth across the fold. Seen at a grazing angle from
    /// its lit side, the smooth normal near the fold leans past the eye; the face still shows its
    /// lit side (the side is the triangle's, not the bent normal's), not a dark patch.
    #[test]
    fn a_grazing_smooth_face_keeps_its_lit_side() {
        let (c, s) = (24f32.to_radians().cos(), 24f32.to_radians().sin());
        let col = |x0: f32, y0: f32, x1: f32, y1: f32| -> Vec<[f32; 3]> { vec![[x0, y0, 0.], [x1, y1, 0.], [x1, y1, 3.], [x0, y0, 3.]] };
        let mut positions = vec![];
        let mut triangles = vec![];
        for q in [col(0., 0., 2., 0.), col(2., 0., 4., 0.), col(4., 0., 4. + 2. * c, 2. * s), col(4. + 2. * c, 2. * s, 4. + 4. * c, 4. * s)] {
            let b = positions.len() as u32;
            positions.extend(q);
            triangles.extend([[b, b + 1, b + 2], [b, b + 2, b + 3]]);
        }
        let wall = SceneMesh { element: 1, tag: 0, positions, triangles };
        assert!(crate::shade::corner_normals(&wall).is_some(), "the fold is shaded smooth");
        let floor = SceneMesh { element: 2, tag: crate::scene::TAG_SLAB, positions: vec![[-9., -9., -0.01], [12., -9., -0.01], [12., 9., -0.01], [-9., 9., -0.01]], triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let scene = Scene::new(vec![wall, floor]);
        let target = Vec3::new(3.0, 0.0, 1.5);
        let off = Vec3::new(-4.0, -0.6, 1.5) - target;
        let cam = OrbitCamera { target, yaw: off.y.atan2(off.x), pitch: 0.0, distance: off.length(), scene_radius: 12.0, ..Default::default() };
        let (w, h) = (400u32, 300u32);
        let Ok(img) = render_rgba(&scene, &cam, (w, h), &Look::default()) else {
            return gpu_skipped(NO_PICTURE);
        };
        // mean light of the 3 x 3 pixels where a point of the front face lands
        let at = |x: f32| {
            let p = cam.project(Vec3::new(x, -0.001, 1.5), w as f32 / h as f32);
            let (px, py) = (((p.x * 0.5 + 0.5) * w as f32) as i64, ((0.5 - p.y * 0.5) * h as f32) as i64);
            let mut sum = 0.0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let i = (((py + dy).clamp(0, h as i64 - 1) * w as i64 + (px + dx).clamp(0, w as i64 - 1)) * 4) as usize;
                    sum += (0..3).map(|k| f64::from(img.rgba[i + k])).sum::<f64>();
                }
            }
            sum / 9.0
        };
        let (open, fold) = (at(1.0), at(3.8));
        assert!(fold > open * 0.88, "near the fold {fold:.0}, open face {open:.0}");
    }

    /// Realistic budgets without the procedural surface detail: what a sample changes is then
    /// edges, the shadow's penumbra and the occlusion noise.
    fn realistic_fx(accum: u32, bloom: bool) -> crate::graphics::FrameFx {
        crate::graphics::FrameFx {
            samples: 1,
            realistic: true,
            materials: false,
            accum,
            bloom,
            ..crate::graphics::FrameFx::from_quality(Quality::High)
        }
    }

    /// A still realistic frame gathers its samples, then rests; any change starts over at the
    /// plain sample, which is the frame a fresh renderer draws: nothing changes while moving.
    #[test]
    fn a_still_realistic_frame_gathers_samples_then_rests() {
        // other tests publish textures, and a live still starts over on new ones by design: take their turn
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let _paint = crate::texture::PAINT.read().unwrap_or_else(|e| e.into_inner());
        let (s, cam) = box_on_plate();
        let mut v = match Views::new(&s, 1, (128, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        if !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.fx = Some(realistic_fx(8, true));
        v.r.accum_cap = None;
        let plain = v.frame(std::slice::from_ref(&cam)).remove(0);
        assert_eq!(v.r.accumulated(), 1);
        assert!(v.r.accumulating(), "more samples are due");
        let mut pic = plain.clone();
        for _ in 0..crate::perf::LADDER + 8 {
            pic = v.frame(std::slice::from_ref(&cam)).remove(0);
        }
        assert_eq!(v.r.accumulated(), 8);
        assert!(!v.r.accumulating(), "converged");
        let n = v.r.redraws();
        assert_eq!(v.frame(std::slice::from_ref(&cam)).remove(0), pic, "the converged frame stays on screen");
        assert_eq!(v.r.redraws(), n, "nothing is drawn once converged");
        let changed = plain.chunks(4).zip(pic.chunks(4)).filter(|(a, b)| diff(a, b) > 3).count();
        let mean = plain.iter().zip(&pic).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>() as f32 / plain.len() as f32;
        assert!(changed > 0, "samples smooth edges and penumbrae");
        assert!(mean < 4.0, "the same picture, only smoother: mean step {mean}");
        let mut cam2 = cam.clone();
        cam2.orbit(40.0, 0.0);
        let moved = v.frame(std::slice::from_ref(&cam2)).remove(0);
        assert_eq!(v.r.accumulated(), 1, "a turned camera starts over");
        let mut fresh = Views::new(&s, 1, (128, 64)).unwrap();
        fresh.fx = v.fx;
        let first = fresh.frame(std::slice::from_ref(&cam2)).remove(0);
        assert!(diff(&moved, &first) <= 2, "while moving the frame is the plain one");
    }

    /// The crowns' sway must not restart a still frame at every new one.
    #[test]
    fn swaying_crowns_do_not_keep_a_still_frame_at_one_sample() {
        let _paint = crate::texture::PAINT.read().unwrap_or_else(|e| e.into_inner());
        let (s, cam) = box_on_plate();
        let mut v = match Views::new(&s, 1, (128, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        if !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.fx = Some(crate::graphics::FrameFx { wind: crate::graphics::WIND_SWAY, ..realistic_fx(8, false) });
        v.r.accum_cap = None;
        v.frame(std::slice::from_ref(&cam));
        let first = v.r.drawn_wind;
        for _ in 0..crate::perf::LADDER + 8 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            v.frame(std::slice::from_ref(&cam));
            if v.r.accumulated() > 1 {
                assert_eq!(v.r.drawn_wind, first, "every sample shows the crowns where the first had them");
            }
        }
        assert_eq!(v.r.accumulated(), 8);
    }

    /// The sun's map is drawn once per still frame: the samples move the sun within its disc
    /// for the shading only, so 8 samples cost one shadow pass, not eight.
    #[test]
    fn samples_of_a_still_frame_share_one_shadow_map() {
        let _paint = crate::texture::PAINT.read().unwrap_or_else(|e| e.into_inner());
        let (s, cam) = box_on_plate();
        let mut v = match Views::new(&s, 1, (128, 64)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        if !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.fx = Some(realistic_fx(8, false));
        v.r.accum_cap = None;
        // settle the quality ladder first: its steps may resize the map
        for _ in 0..crate::perf::LADDER + 8 {
            v.frame(std::slice::from_ref(&cam));
        }
        assert!(v.r.shadow_draws() >= 1, "the plain sample draws the map");
        let mut cam2 = cam.clone();
        cam2.orbit(30.0, 0.0);
        // a turned camera starts over, perhaps more than once while its chunks settle
        let mut base = 0;
        for _ in 0..crate::perf::LADDER + 24 {
            v.frame(std::slice::from_ref(&cam2));
            match v.r.accumulated() {
                1 => base = v.r.shadow_draws(),
                8 => break,
                _ => {}
            }
        }
        assert_eq!(v.r.accumulated(), 8);
        assert_eq!(v.r.shadow_draws(), base, "no shadow pass for the later samples");
    }

    /// Accumulation off: a realistic frame draws once and rests at once, as before.
    #[test]
    fn one_sample_realistic_frames_rest_at_once() {
        let _paint = crate::texture::PAINT.read().unwrap_or_else(|e| e.into_inner());
        let (s, cam) = box_on_plate();
        let mut v = match Views::new(&s, 1, (64, 48)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(realistic_fx(1, false));
        for _ in 0..crate::perf::LADDER + 3 {
            v.frame(std::slice::from_ref(&cam));
            assert!(!v.r.accumulating());
        }
        let n = v.r.redraws();
        v.frame(std::slice::from_ref(&cam));
        assert_eq!(v.r.redraws(), n, "at rest");
    }

    /// A pane mirroring the noon sun: with bloom the glint glows into the pane around it; far
    /// from it the frame keeps its pixels.
    #[test]
    fn bloom_glows_around_a_sun_glint() {
        use crate::style::SkyPreset;
        let pane = SceneMesh {
            element: 1,
            tag: crate::scene::TAG_GLASS,
            positions: vec![[-2., -2., 0.], [2., -2., 0.], [2., 2., 0.], [-2., 2., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![pane]);
        // the eye where the pane mirrors the noon sun (south, 58 degrees up): north, 58 degrees up
        let (_, el) = SkyPreset::Noon.sun_angles();
        let cam = OrbitCamera {
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: el.to_radians(),
            distance: 9.0,
            scene_radius: 3.0,
            ..Default::default()
        };
        // two samples: both frames on the accumulation path, only the bloom differs. The light of the
        // frame before it is rounded to 8 bit: the glow is half a step of a channel there
        let shot = |bloom| {
            let look = Look { realistic: true, bloom, frames: 2, sky: Some(SkyPreset::Noon), ..Look::default() };
            on_own_device(|d, q, i| render_bytes_on(d, q, i, &s, &cam, (96, 96), &look, wgpu::TextureFormat::Rgba16Float))
        };
        let (Ok(on), Ok(off)) = (shot(true), shot(false)) else {
            return gpu_skipped(NO_PICTURE);
        };
        // normal halves only: a smaller light counts as none
        let half = |b: &[u8]| {
            let v = u16::from_le_bytes([b[0], b[1]]);
            let (e, m) = (i32::from(v >> 10 & 31), f32::from(v & 1023));
            if e == 0 { 0.0 } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) * if v >> 15 == 1 { -1.0 } else { 1.0 } }
        };
        let light = |i: &[u8], x: usize, y: usize| -> [f32; 3] { std::array::from_fn(|c| half(&i[(y * 96 + x) * 8 + c * 2..])) };
        // what the screen shows, in steps of 8 bit but not rounded
        let steps = |i: &[u8], x: usize, y: usize| {
            light(i, x, y).map(|l| {
                let l = l.clamp(0.0, 1.0);
                255.0 * if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
            })
        };
        let sum = |v: [f32; 3]| v.iter().sum::<f32>();
        assert!(sum(steps(&off, 48, 48)) > 600.0, "the sun's glint at the centre: {:?}", steps(&off, 48, 48));
        // mean brightening (sum of channels) in rings around the glint
        let ring = |r0: f32, r1: f32, of: &dyn Fn(&[u8], usize, usize) -> [f32; 3]| {
            let (mut g, mut n) = (0.0, 0);
            for y in 20..76_usize {
                for x in 20..76_usize {
                    let d = ((x as f32 - 48.0).powi(2) + (y as f32 - 48.0).powi(2)).sqrt();
                    if (r0..r1).contains(&d) {
                        g += sum(of(&on, x, y)) - sum(of(&off, x, y));
                        n += 1;
                    }
                }
            }
            g / n as f32
        };
        let rings = |of: &dyn Fn(&[u8], usize, usize) -> [f32; 3]| [ring(2.0, 4.0, of), ring(4.0, 8.0, of), ring(8.0, 12.0, of), ring(12.0, 20.0, of)];
        let (lit, shown) = (rings(&light), rings(&steps));
        let seen = format!(
            "light {lit:?}, steps {shown:?}, centre {:?} / {:?}, aside {:?} / {:?}",
            steps(&on, 48, 48), steps(&off, 48, 48), steps(&on, 48, 20), steps(&off, 48, 20)
        );
        eprintln!("bloom rings: {seen}");
        // the glint saturates a core of some 8 pixels, where the bloom only spreads light out;
        // just outside it the frame brightens, less further out (subtle: 4% of the light)
        assert!(sum(steps(&off, 48, 48)) > sum(steps(&off, 48, 20)) + 150.0, "a glint at the centre: {seen}");
        assert!(shown[2] > 0.1, "glow around the glint: {seen}");
        assert!(lit[2] > lit[3], "the glow fades outwards: {seen}");
        for (x, y) in [(1, 1), (94, 1), (1, 94), (94, 94)] {
            let (a, b) = (steps(&on, x, y), steps(&off, x, y));
            assert!((0..3).all(|c| (a[c] - b[c]).abs() <= 6.0), "far corner ({x},{y}) keeps its pixel");
        }
    }

    #[test]
    fn a_realistic_picture_indoors_takes_the_light_of_the_room() {
        let wall = |element, p: [[f32; 3]; 4]| SceneMesh { element, tag: 0, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let s = Scene::new(vec![
            wall(1, [[0., 0., 0.], [4., 0., 0.], [4., 4., 0.], [0., 4., 0.]]),
            wall(2, [[0., 0., 3.], [4., 0., 3.], [4., 4., 3.], [0., 4., 3.]]),
            wall(3, [[0., 0., 0.], [4., 0., 0.], [4., 0., 3.], [0., 0., 3.]]),
            wall(4, [[0., 4., 0.], [4., 4., 0.], [4., 4., 3.], [0., 4., 3.]]),
            wall(5, [[0., 0., 0.], [0., 4., 0.], [0., 4., 3.], [0., 0., 3.]]),
            wall(6, [[4., 0., 0.], [4., 4., 0.], [4., 4., 3.], [4., 0., 3.]]),
        ]);
        let cam = |distance| OrbitCamera { target: Vec3::new(2.0, 2.0, 1.5), yaw: 0.3, pitch: 0.0, distance, ..Default::default() };
        let gain = |distance, realistic| uniforms_of(&s, &cam(distance), 1.0, &Look { realistic, ..Look::default() }).room_gain();
        assert!(gain(1.0, true) > 1.5, "indoors: {}", gain(1.0, true));
        assert_eq!(gain(20.0, true), 1.0, "outdoors");
        assert_eq!(gain(1.0, false), 1.0, "the plain styles have no exposure");
    }

    /// Every picture setting moves the frame the way its name says; the default one is the frame
    /// without settings, pixel for pixel.
    #[test]
    fn picture_settings_change_the_frame_the_right_way() {
        use crate::grade::{Grade, ToneCurve};
        let (s, cam) = box_on_plate();
        let shot = |g: Option<Grade>| {
            let look = Look { realistic: true, frames: 1, bloom: false, sky: Some(crate::style::SkyPreset::Noon), grade: g, ..Look::default() };
            render_rgba(&s, &cam, (96, 64), &look).map(|i| i.rgba)
        };
        let Ok(plain) = shot(None) else {
            return gpu_skipped(NO_PICTURE);
        };
        assert_eq!(shot(Some(Grade::default())).unwrap(), plain, "the default changes nothing");
        // mean of a channel over the frame, and over its corners
        let mean = |p: &[u8], c: usize| p.chunks_exact(4).map(|q| f64::from(q[c])).sum::<f64>() / (p.len() / 4) as f64;
        let luma = |p: &[u8]| (0..3).map(|c| mean(p, c)).sum::<f64>();
        let corners = |p: &[u8]| {
            let at = |x: usize, y: usize| (0..3).map(|c| f64::from(p[(y * 96 + x) * 4 + c])).sum::<f64>();
            at(1, 1) + at(94, 1) + at(1, 62) + at(94, 62)
        };
        let spread = |p: &[u8]| {
            let m = luma(p) / 3.0;
            p.chunks_exact(4).map(|q| (f64::from(q[0]) - m).abs()).sum::<f64>() / (p.len() / 4) as f64
        };
        let chroma = |p: &[u8]| p.chunks_exact(4).map(|q| f64::from(q[0].max(q[1]).max(q[2]) - q[0].min(q[1]).min(q[2]))).sum::<f64>();
        let with = |g: Grade| shot(Some(g)).unwrap();
        let d = Grade::default();
        // light of the frame in linear terms: below the curve's shoulder a stop is twice the light
        let lin = |p: &[u8]| p.chunks_exact(4).map(|q| (0..3).map(|c| srgb_to_linear(q[c])).sum::<f64>()).sum::<f64>();
        let ev = |e: f32| lin(&with(Grade { ev: e, ..d }));
        let (m3, m2, m1, p1) = (ev(-3.0), ev(-2.0), ev(-1.0), ev(1.0));
        let z = lin(&plain);
        let says = format!("linear light at -3..+1 EV: {m3:.0} {m2:.0} {m1:.0} {z:.0} {p1:.0}");
        assert!((1.7..2.3).contains(&(m2 / m3)) && (1.7..2.3).contains(&(m1 / m2)), "a stop doubles the light: {says}");
        // two stops up the shoulder of the curve holds the brightest parts back
        assert!(p1 > m1 * 1.5, "brighter up to the shoulder: {says}");
        let warm = with(Grade { white_k: 9000.0, ..d });
        assert!(mean(&warm, 0) - mean(&warm, 2) > mean(&plain, 0) - mean(&plain, 2) + 3.0, "balanced for cool light the frame warms");
        assert!(spread(&with(Grade { contrast: 1.5, ..d })) > spread(&plain) + 2.0, "more contrast");
        assert!(chroma(&with(Grade { saturation: 0.0, ..d })) < chroma(&plain) * 0.2, "grey without saturation");
        assert!(corners(&with(Grade { vignette: 1.0, ..d })) < corners(&plain) - 40.0, "darker corners");
        assert_ne!(with(Grade { curve: ToneCurve::Aces, ..d }), plain, "another curve");
        assert!(luma(&with(Grade { sun: 0.2, ..d })) < luma(&plain) - 10.0, "weaker sun");
    }

    /// Water mirrors a red block standing behind it once the frame has gathered samples (screen
    /// space, from the mean so far); the plain sample mirrors only the sky there.
    #[test]
    fn still_water_mirrors_the_model_beside_it() {
        use crate::style::SkyPreset;
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let red = crate::scene::tag_rgb([200, 30, 30], false);
        let (x0, x1, y0, y1, h) = (-1.5_f32, 1.5_f32, 3.0_f32, 4.0_f32, 3.0_f32);
        let mut m = vec![quad(1, 25, [[-6., -6., 0.], [6., -6., 0.], [6., 3., 0.], [-6., 3., 0.]])];
        m.push(quad(2, red, [[x0, y0, 0.], [x1, y0, 0.], [x1, y0, h], [x0, y0, h]]));
        m.push(quad(2, red, [[x0, y0, h], [x1, y0, h], [x1, y1, h], [x0, y1, h]]));
        let s = Scene::new(m);
        let cam = OrbitCamera {
            target: Vec3::new(0.0, 1.0, 0.8),
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: 0.05,
            distance: 12.0,
            scene_radius: 6.0,
            ..Default::default()
        };
        let size = (96_u32, 96_u32);
        let shot = |reflections| {
            render_rgba(&s, &cam, size, &Look { realistic: true, frames: 12, bloom: false, reflections, sky: Some(SkyPreset::Noon), ..Look::default() })
        };
        let (Ok(plain), Ok(still)) = (shot(false), shot(true)) else {
            return gpu_skipped(NO_PICTURE);
        };
        // the block's mirror image: the middle of its face mirrored below the water, seen at a
        // grazing angle where water mirrors strongly; the sky it hides there is blue, the block red
        let c = cam.view_proj(1.0) * Vec3::new(0.0, y0, -0.5 * h).extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize, ((0.5 - c.y / c.w * 0.5) * 96.0) as usize);
        let lean = |p: [u8; 3]| i32::from(p[0]) - i32::from(p[2]);
        let (a, b) = (px(&plain, x, y), px(&still, x, y));
        let col = |i: &Image| (40..90).step_by(5).map(|y| px(i, 48, y)).collect::<Vec<_>>();
        assert!(lean(b) > lean(a) + 8, "the water at ({x},{y}) mirrors the red block: without {a:?}, with {b:?}; column x 48, y 40..90 without {:?} with {:?}", col(&plain), col(&still));
    }

    /// A flat wall with openings, cut into many triangles, is one even surface: its face looks like
    /// that of a wall painted all over, along every edge and diagonal of its triangles.
    #[test]
    fn a_wall_face_cut_into_triangles_stays_even() {
        use crate::anchor::{publish, AnchorSet, AWAY_BASE, ELEM_BASE, TURN};
        use crate::scene::tag_rgb;
        const E: u32 = ELEM_BASE + 700;
        let holes = [[1.0_f32, 2.0, 1.0, 2.0], [3.0, 4.0, 0.0, 2.1], [4.6, 5.4, 1.0, 2.0]];
        let (xs, zs) = ([0.0_f32, 1.0, 2.0, 3.0, 4.0, 4.6, 5.4, 6.0], [0.0_f32, 1.0, 2.0, 2.1, 3.0]);
        let mut m = SceneMesh { element: E, tag: tag_rgb([200, 198, 190], false), ..Default::default() };
        let mut quad = |p: [[f32; 3]; 4]| {
            let k = m.positions.len() as u32;
            m.positions.extend(p);
            m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        };
        for i in 0..xs.len() - 1 {
            for j in 0..zs.len() - 1 {
                let (a, b, c, d) = (xs[i], xs[i + 1], zs[j], zs[j + 1]);
                if !holes.iter().any(|h| a >= h[0] && b <= h[1] && c >= h[2] && d <= h[3]) {
                    quad([[a, 0., c], [b, 0., c], [b, 0., d], [a, 0., d]]);
                    quad([[b, 0.3, c], [a, 0.3, c], [a, 0.3, d], [b, 0.3, d]]);
                }
            }
        }
        for [a, b, c, d] in holes {
            quad([[a, 0., c], [a, 0., d], [a, 0.3, d], [a, 0.3, c]]);
            quad([[b, 0., d], [b, 0., c], [b, 0.3, c], [b, 0.3, d]]);
            quad([[a, 0., d], [b, 0., d], [b, 0.3, d], [a, 0.3, d]]);
            quad([[b, 0., c], [a, 0., c], [a, 0.3, c], [b, 0.3, c]]);
        }
        // the same wall painted all over in the finish of the side that is looked at
        let plain = Scene::new(vec![SceneMesh { tag: tag_rgb([200, 30, 30], false), ..m.clone() }]);
        let own = Scene::new(vec![m.clone()]);
        let away = Scene::new(vec![SceneMesh { element: AWAY_BASE + 700, ..m }]);
        let cam = OrbitCamera { target: Vec3::new(3., 0., 1.5), yaw: -0.9, pitch: 0.2, distance: 7.5, scene_radius: 4.0, ..Default::default() };
        let size = (512_u32, 320_u32);
        let vp = cam.view_proj(size.0 as f32 / size.1 as f32);
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // a wall of a storey that is not active is finished like one of the active storey
        for (looks, e, s) in [(true, E, &own), (false, E, &own), (true, AWAY_BASE + 700, &away)] {
            let items = vec![(e, [0.0_f32; 3], 0.0_f32)];
            let shot = |s: &Scene, finishes| {
                publish(AnchorSet { items: items.clone(), finishes, ..Default::default() });
                let mut v = Views::new(s, 1, size)?;
                v.fx = Some(crate::graphics::FrameFx { edges: false, textures: true, looks, ..realistic_fx(1, false) });
                Ok::<_, String>(v.frame(std::slice::from_ref(&cam)).remove(0))
            };
            let tags = [tag_rgb([200, 30, 30], false), tag_rgb([30, 30, 200], false)];
            let (done, bare, raw) = match (shot(s, vec![(e, 0.15, tags)]), shot(&plain, vec![]), shot(s, vec![])) {
                (Ok(a), Ok(b), Ok(c)) => (a, b, c),
                (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return gpu_skipped(&e),
            };
            let at = |x: f32, y: f32, z: f32| {
                let c = vp * Vec3::new(x, y, z).extend(1.0);
                let (px, py) = ((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32);
                let seen = px >= 0.0 && py >= 0.0 && px < size.0 as f32 && py < size.1 as f32;
                seen.then(|| (py as usize * size.0 as usize + px as usize) * 4)
            };
            let off = |a: &[u8], b: &[u8], k: usize| (0..3).map(|c| a[k + c].abs_diff(b[k + c])).max().unwrap();
            let (mut bad, mut seen) = (vec![], 0);
            for i in 2..118 {
                for j in 2..58 {
                    let (x, z) = (i as f32 * 0.05, j as f32 * 0.05);
                    if holes.iter().any(|h| x > h[0] - 0.09 && x < h[1] + 0.09 && z > h[2] - 0.09 && z < h[3] + 0.09) {
                        continue;
                    }
                    let Some(k) = at(x, 0.0, z) else { continue };
                    seen += 1;
                    let d = off(&done, &bare, k);
                    if d > 2 {
                        bad.push((x, z, d));
                    }
                }
            }
            assert!(seen > 2000, "the face fills the picture: {seen}");
            assert!(bad.is_empty(), "looks {looks}: {} of {seen} points of the face changed, first {:?}", bad.len(), &bad[..bad.len().min(8)]);
            // the jamb of every opening that faces the eye: nowhere the bare layer
            for h in holes {
                let pts: Vec<[f32; 2]> = (2..9).flat_map(|i| (2..9).map(move |j| [i as f32 * 0.03, h[2] + (h[3] - h[2]) * j as f32 * 0.1])).collect();
                let left: Vec<_> = pts.iter().filter(|p| at(h[0], p[0], p[1]).is_none_or(|k| off(&done, &raw, k) <= 25)).collect();
                assert!(left.is_empty(), "looks {looks}: opening {h:?}: {} of {} points of its jamb are not finished: {left:?}", left.len(), pts.len());
                // per pixel the far half takes the finish of the far side
                let near = pts.iter().filter(|p| p[0] > 0.17 && at(h[0], p[0], p[1]).is_none_or(|k| off(&done, &bare, k) <= 25)).count();
                assert!(!looks || near == 0, "opening {h:?}: {near} points of the far half wear the near finish");
            }
        }
        publish(AnchorSet::default());
    }

    /// The sides of a reveal part where the frame of its opening stands, not in the middle of the
    /// wall; a side that the layers of the wall return to shows the layer.
    #[test]
    fn a_reveal_is_parted_at_the_frame_of_its_opening() {
        use crate::anchor::{publish, AnchorSet, Parting, AWAY_BASE, ELEM_BASE, TURN};
        use crate::scene::tag_rgb;
        // the jamb at x = 1 of a hole 1 m wide and high in a wall 0.3 m thick, and the wall beside it
        let quads = [
            [[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 3.0], [0.0, 0.0, 3.0]],
            [[1.0, 0.0, 1.0], [1.0, 0.0, 2.0], [1.0, 0.3, 2.0], [1.0, 0.3, 1.0]],
        ];
        let cam = OrbitCamera { target: Vec3::new(1.0, 0.15, 1.5), yaw: -0.7, pitch: 0.1, distance: 2.0, scene_radius: 2.0, ..Default::default() };
        let size = (384_u32, 384_u32);
        let vp = cam.view_proj(1.0);
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for (looks, e) in [(true, ELEM_BASE + 3), (true, AWAY_BASE + 3)] {
            let s = Scene::new(vec![SceneMesh {
                element: e,
                tag: tag_rgb([200, 198, 190], false),
                positions: quads.concat(),
                triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            }]);
            let tags = [tag_rgb([200, 30, 30], false), tag_rgb([30, 30, 200], false)];
            let shot = |mid: Option<f32>, openings| {
                let finishes = mid.map(|m| (e, m, tags)).into_iter().collect();
                publish(AnchorSet { items: vec![(e, [0.0; 3], 0.0)], finishes, openings, ..Default::default() });
                let mut v = Views::new(&s, 1, size)?;
                v.fx = Some(crate::graphics::FrameFx { edges: false, textures: true, looks, ..realistic_fx(1, false) });
                Ok::<_, String>(v.frame(std::slice::from_ref(&cam)).remove(0))
            };
            let window = |z: f32, built| vec![Parting { element: e, at: [1.5, 0.15, z], half: [0.5, 0.5], line: 0.06, built }];
            // a wall parted at 0.06 as a whole is what the reveal must look like
            let shots = [
                shot(Some(0.06), vec![]),
                shot(Some(0.15), vec![]),
                shot(None, vec![]),
                shot(Some(0.15), window(1.5, [false; 2])),
                shot(Some(0.15), window(1.5, [true, false])),
                shot(Some(0.15), window(4.5, [true, true])),
            ];
            let [framed, middle, raw, got, built, above]: [Vec<u8>; 6] = match shots.into_iter().collect::<Result<Vec<_>, _>>() {
                Ok(v) => v.try_into().unwrap_or_else(|_| panic!("six pictures")),
                Err(e) => return gpu_skipped(&e),
            };
            let far = |a: &[u8], b: &[u8], y: f32| {
                let c = vp * Vec3::new(1.0, y, 1.5).extend(1.0);
                let (px, py) = ((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32);
                let k = (py as usize * size.0 as usize + px as usize) * 4;
                (0..3).map(|c| a[k + c].abs_diff(b[k + c])).max().unwrap()
            };
            // 0.03 before the frame, 0.10 behind it and before the middle, 0.25 behind both
            for (y, moved) in [(0.03, false), (0.10, true), (0.25, false)] {
                assert!(far(&got, &framed, y) <= 2, "{e:x}: at {y} m the frame does not part the sides");
                assert_eq!(far(&got, &middle, y) > 25, moved, "{e:x}: at {y} m against the middle");
                assert!(far(&above, &middle, y) <= 2, "{e:x}: an opening above has no say at {y} m");
            }
            assert!(far(&built, &raw, 0.03) <= 2 && far(&built, &got, 0.10) <= 2, "{e:x}: layers returned on one side");
        }
        publish(AnchorSet::default());
    }

    /// Bare steel keeps the lightness of its colour: next to the same colour as paint it is
    /// hardly darker.
    #[test]
    fn a_bare_metal_is_not_black_in_the_realistic_style() {
        use crate::texture::{publish, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let rgb = [0x8A, 0x90, 0x98];
        let mut seen = vec![];
        for metallic in [0.0, 1.0] {
            publish(TextureSet { layers: vec![TexLayer::look("metal", rgb, 0.5, 0.5, metallic).unwrap()], faces: vec![Some(rgb)], paint: vec![] });
            let m = SceneMesh {
                element: 5,
                tag: crate::scene::tag_rgb(rgb, false),
                positions: vec![[0., 0., 0.], [3., 0., 0.], [3., 0., 3.], [0., 0., 3.]],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            };
            let s = Scene::new(vec![m]);
            let cam = OrbitCamera { target: Vec3::new(1.5, 0., 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 2.0, scene_radius: 3.0, ..Default::default() };
            let mut v = match Views::new(&s, 1, (128, 128)) {
                Ok(v) => v,
                Err(e) => return gpu_skipped(&e),
            };
            v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
            let px = v.frame(std::slice::from_ref(&cam)).remove(0);
            let sum: u64 = (32..96).flat_map(|y| (32..96).map(move |x| (y * 128 + x) * 4)).map(|k| u64::from(px[k]) + u64::from(px[k + 1]) + u64::from(px[k + 2])).sum();
            seen.push(sum as f64 / (64.0 * 64.0 * 3.0));
        }
        publish(TextureSet::default());
        assert!(seen[1] > 0.82 * seen[0] && seen[1] < 1.4 * seen[0], "paint and bare metal: {seen:?}");
    }

    /// The grain of a wooden post runs up the post, whether the number of its colour is odd or even.
    #[test]
    fn wood_grain_runs_along_a_post() {
        use crate::texture::{publish, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        for rgb in [[0xB2, 0x7B, 0x45], [0xB2, 0x7B, 0x40]] {
            crate::grain::mark(rgb);
            publish(TextureSet { layers: vec![TexLayer::look("wood", rgb, 0.8, 0.6, 0.0).unwrap()], faces: vec![Some(rgb)], paint: vec![] });
            let m = SceneMesh {
                element: 5,
                tag: crate::scene::tag_rgb(rgb, false),
                positions: vec![[0., 0., 0.], [0.6, 0., 0.], [0.6, 0., 3.], [0., 0., 3.]],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            };
            let s = Scene::new(vec![m]);
            let cam = OrbitCamera { target: Vec3::new(0.3, 0., 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 1.0, scene_radius: 2.0, ..Default::default() };
            let mut v = match Views::new(&s, 1, (256, 256)) {
                Ok(v) => v,
                Err(e) => return gpu_skipped(&e),
            };
            v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
            let px = v.frame(std::slice::from_ref(&cam)).remove(0);
            let at = |x: usize, y: usize| (0..3).map(|c| i32::from(px[(y * 256 + x) * 4 + c])).sum::<i32>();
            let (mut across, mut along) = (0, 0);
            for y in 80..176 {
                for x in 96..160 {
                    across += (at(x + 4, y) - at(x, y)).abs();
                    along += (at(x, y + 4) - at(x, y)).abs();
                }
            }
            assert!(across > 6144, "{rgb:?}: the grain shows: {across}");
            assert!(across > 2 * along, "{rgb:?}: {across} across the post, {along} along it");
        }
        publish(TextureSet::default());
    }

    /// A picture goes round a column by arc and height: its stripes keep one width all round, where
    /// a projection from the sides would stretch them towards the diagonals and break them there.
    #[test]
    fn a_picture_wraps_round_a_column_without_stretching() {
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (radius, tile) = (1.5_f32, 0.8_f32);
        // one white and one black half per tile
        let pic = TexLayer::from_image(2, 1, &[255, 255, 255, 255, 0, 0, 0, 255], tile, 0.0, 0.9).unwrap();
        publish(TextureSet { layers: vec![pic], faces: vec![None], paint: vec![] });
        let n = 64u32;
        let mut m = SceneMesh { element: 5, tag: with_layer(crate::scene::TAG_PANEL, 0), ..Default::default() };
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            m.positions.extend([[radius * a.cos(), radius * a.sin(), 0.0], [radius * a.cos(), radius * a.sin(), 3.0]]);
            let (p, q) = (2 * k, 2 * ((k + 1) % n));
            m.triangles.extend([[p, q, q + 1], [p, q + 1, p + 1]]);
        }
        let s = Scene::new(vec![m]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 6.0, scene_radius: 3.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (512, 512)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
        let px = v.frame(std::slice::from_ref(&cam)).remove(0);
        publish(TextureSet::default());
        let vp = cam.view_proj(1.0);
        // brightness at angle `a` of the side that faces the eye
        let at = |a: f32| {
            let c = vp * Vec3::new(radius * a.cos(), radius * a.sin(), 1.5).extend(1.0);
            let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 512.0) as usize, ((0.5 - c.y / c.w * 0.5) * 512.0) as usize);
            (0..3).map(|k| i32::from(px[(y * 512 + x) * 4 + k])).sum::<i32>()
        };
        // a whole number of tiles goes round
        let tiles = (std::f32::consts::TAU * radius / tile).round();
        let angle = |u: f32| std::f32::consts::TAU * u / tiles;
        let front = -std::f32::consts::FRAC_PI_2;
        let (mut wrong, mut seen) = (vec![], 0);
        for k in -(tiles as i32)..tiles as i32 {
            let (white, black) = (angle(k as f32 + 0.25), angle(k as f32 + 0.75));
            if (white - front).abs() > 1.1 || (black - front).abs() > 1.1 {
                continue;
            }
            seen += 1;
            let (w, b) = (at(white), at(black));
            if w < b + 90 {
                wrong.push((white, w, b));
            }
        }
        assert!(seen >= 3, "stripes on the side in view: {seen}");
        assert!(wrong.is_empty(), "white and black where the arc puts them: {wrong:?}");
    }

    /// Rows of a picture that is not turned lie level round a column: at one height every angle
    /// shows the same stripe, and the stripes change with the height.
    #[test]
    fn rows_lie_level_round_a_column() {
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (radius, tile) = (1.5_f32, 0.8_f32);
        // the upper half of the tile white, the lower black
        let pic = TexLayer::from_image(1, 2, &[255, 255, 255, 255, 0, 0, 0, 255], tile, 0.0, 0.9).unwrap();
        publish(TextureSet { layers: vec![pic], faces: vec![None], paint: vec![] });
        let n = 64u32;
        let mut m = SceneMesh { element: 5, tag: with_layer(crate::scene::TAG_PANEL, 0), ..Default::default() };
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            m.positions.extend([[radius * a.cos(), radius * a.sin(), 0.0], [radius * a.cos(), radius * a.sin(), 3.0]]);
            let (p, q) = (2 * k, 2 * ((k + 1) % n));
            m.triangles.extend([[p, q, q + 1], [p, q + 1, p + 1]]);
        }
        let s = Scene::new(vec![m]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 6.0, scene_radius: 3.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (512, 512)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
        let px = v.frame(std::slice::from_ref(&cam)).remove(0);
        publish(TextureSet::default());
        let vp = cam.view_proj(1.0);
        let lum = |off: f32, z: f32| {
            let a = -std::f32::consts::FRAC_PI_2 + off;
            let c = vp * Vec3::new(radius * a.cos(), radius * a.sin(), z).extend(1.0);
            let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 512.0) as usize, ((0.5 - c.y / c.w * 0.5) * 512.0) as usize);
            (0..3).map(|k| i32::from(px[(y * 512 + x) * 4 + k])).sum::<i32>()
        };
        // middles of the stripes: tile rows 1 and 2, both halves
        let heights = [1.0, 1.4, 1.8, 2.2].map(|z: f32| (z / tile).floor() * tile);
        let mut middle = vec![];
        for z in heights.into_iter().flat_map(|z| [z + 0.25 * tile, z + 0.75 * tile]) {
            let row: Vec<i32> = (-10..=10).map(|k| lum(k as f32 * 0.08, z)).collect();
            let white = row.iter().filter(|&&l| l > 200).count();
            assert!(white == 0 || white == row.len(), "a row at {z} is not level: {row:?}");
            middle.push(white > 0);
        }
        assert!(middle.contains(&true) && middle.contains(&false), "rows change with height: {middle:?}");
    }

    /// A turned picture still closes round a column: at the back of the atan seam and beside it
    /// every point shows what the whole number of repeats says.
    #[test]
    fn a_turned_picture_closes_round_a_column() {
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (radius, tile, turn) = (1.5_f32, 0.8_f32, 30.0_f32.to_radians());
        let pic = TexLayer::from_image(2, 1, &[255, 255, 255, 255, 0, 0, 0, 255], tile, 30.0, 0.9).unwrap();
        publish(TextureSet { layers: vec![pic], faces: vec![None], paint: vec![] });
        let n = 64u32;
        let mut m = SceneMesh { element: 5, tag: with_layer(crate::scene::TAG_PANEL, 0), ..Default::default() };
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            m.positions.extend([[radius * a.cos(), radius * a.sin(), 0.0], [radius * a.cos(), radius * a.sin(), 3.0]]);
            let (p, q) = (2 * k, 2 * ((k + 1) % n));
            m.triangles.extend([[p, q, q + 1], [p, q + 1, p + 1]]);
        }
        let s = Scene::new(vec![m]);
        // the eye looks at the angle where atan2 jumps
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 1.5), yaw: std::f32::consts::PI, pitch: 0.0, distance: 6.0, scene_radius: 3.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (512, 512)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
        let px = v.frame(std::slice::from_ref(&cam)).remove(0);
        publish(TextureSet::default());
        let vp = cam.view_proj(1.0);
        let round = std::f32::consts::TAU * radius / tile;
        let (mx, _) = ((round * turn.cos()).round(), (round * turn.sin()).round());
        let (mut wrong, mut seen) = (vec![], [0, 0]);
        for zi in 0..5 {
            let z = 0.9 + 0.3 * zi as f32;
            for step in -100..=100 {
                let off = step as f32 * 0.01;
                let a = std::f32::consts::PI + off;
                let theta = if off > 0.0 { a - std::f32::consts::TAU } else { a };
                let u = (theta / std::f32::consts::TAU * mx - turn.sin() * z / tile).rem_euclid(1.0);
                // only well inside a stripe
                if (u - 0.25).abs() > 0.1 && (u - 0.75).abs() > 0.1 {
                    continue;
                }
                let c = vp * Vec3::new(radius * a.cos(), radius * a.sin(), z).extend(1.0);
                let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 512.0) as usize, ((0.5 - c.y / c.w * 0.5) * 512.0) as usize);
                let lum: i32 = (0..3).map(|k| i32::from(px[(y * 512 + x) * 4 + k])).sum();
                seen[usize::from(off > 0.0)] += 1;
                if (u < 0.5) != (lum > 200) {
                    wrong.push((off, z, u, lum));
                }
            }
        }
        assert!(seen[0] > 40 && seen[1] > 40, "both sides of the seam: {seen:?}");
        assert!(wrong.len() * 50 < seen[0] + seen[1], "{} of {:?} off: {:?}", wrong.len(), seen, &wrong[..wrong.len().min(8)]);
    }

    /// A flat face of a mesh that also has a rounded part is drawn exactly as on its own.
    #[test]
    fn a_partly_rounded_mesh_draws_its_flat_faces_as_before() {
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        publish(TextureSet { layers: vec![TexLayer::builtin("brick", None, 0.0).unwrap()], faces: vec![None], paint: vec![] });
        let tag = with_layer(crate::scene::TAG_PANEL, 0);
        // a slope of 45 degrees, where blending by normal and projecting along the fall differ
        let slope = SceneMesh {
            element: 1,
            tag,
            positions: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 3.0, 3.0], [0.0, 3.0, 3.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let mut tube = SceneMesh { element: 1, tag, ..Default::default() };
        let n = 24u32;
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            tube.positions.extend([[6.0 + a.cos(), a.sin(), 0.0], [6.0 + a.cos(), a.sin(), 2.0]]);
            let (p, q) = (2 * k, 2 * ((k + 1) % n));
            tube.triangles.extend([[p, q, q + 1], [p, q + 1, p + 1]]);
        }
        let mut both = slope.clone();
        let base = both.positions.len() as u32;
        both.positions.extend(&tube.positions);
        both.triangles.extend(tube.triangles.iter().map(|t| t.map(|i| i + base)));
        let cam = OrbitCamera { target: Vec3::new(3.5, 1.5, 1.2), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.6, distance: 9.0, scene_radius: 6.0, ..Default::default() };
        let mut shots = vec![];
        for meshes in [vec![both], vec![slope, tube]] {
            let mut v = match Views::new(&Scene::new(meshes), 1, (256, 256)) {
                Ok(v) => v,
                Err(e) => return gpu_skipped(&e),
            };
            v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
            shots.push(v.frame(std::slice::from_ref(&cam)).remove(0));
        }
        publish(TextureSet::default());
        let off = shots[0].chunks(4).zip(shots[1].chunks(4)).filter(|(a, b)| a != b).count();
        assert_eq!(off, 0, "pixels differ from the same faces held apart");
    }

    fn quad_mesh(element: u32, tag: u32, p: [[f32; 3]; 4]) -> SceneMesh {
        SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]], ..Default::default() }
    }

    /// Water lies flat as before until the view asks for ripples; with them the same still frame
    /// breaks into light and dark, and twice the same.
    #[test]
    fn water_ripples_are_still_and_only_on_request() {
        let s = Scene::new(vec![quad_mesh(5, 25, [[-40.0, -40.0, 0.0], [40.0, -40.0, 0.0], [40.0, 40.0, 0.0], [-40.0, 40.0, 0.0]])]);
        let cam = OrbitCamera { target: Vec3::ZERO, yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.2, distance: 14.0, scene_radius: 57.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, ..realistic_fx(1, false) });
        v.sky = Some(crate::style::SkyPreset::Noon);
        let rough = |px: &[u8]| -> i64 {
            (100..200).flat_map(|y| (60..190).map(move |x| (y * 256 + x) * 4)).map(|i| i64::from((i32::from(px[i + 1]) - i32::from(px[i + 13])).abs())).sum()
        };
        let flat = v.frame(std::slice::from_ref(&cam)).remove(0);
        v.tweak = |u| u.with_water(1.0);
        let waves = v.frame(std::slice::from_ref(&cam)).remove(0);
        let again = v.frame(std::slice::from_ref(&cam)).remove(0);
        assert_eq!(waves, again, "a still picture repeats");
        assert!(rough(&waves) > 2 * rough(&flat) + 6_000, "ripples show: {} against {}", rough(&waves), rough(&flat));
    }

    /// Waves seen nearly flat send some rays down: they must come back up to the sky, not show
    /// the meadow as green blots in the water. And the waves near the eye stay small.
    #[test]
    fn rippled_water_shows_sky_in_small_waves() {
        let s = Scene::new(vec![quad_mesh(5, 25, [[-60.0, -60.0, 0.0], [60.0, -60.0, 0.0], [60.0, 60.0, 0.0], [-60.0, 60.0, 0.0]])]);
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, ..realistic_fx(1, false) });
        v.sky = Some(crate::style::SkyPreset::Noon);
        v.tweak = |u| u.with_water(1.0);
        let cam = |pitch: f32| OrbitCamera { target: Vec3::ZERO, yaw: -std::f32::consts::FRAC_PI_2, pitch, distance: 14.0, scene_radius: 85.0, ..Default::default() };
        let low = v.frame(std::slice::from_ref(&cam(0.09))).remove(0);
        let green = (150..256usize)
            .flat_map(|y| (0..256usize).map(move |x| (y * 256 + x) * 4))
            .filter(|&i| i32::from(low[i + 1]) > i32::from(low[i + 2]) + 6)
            .count();
        assert!(green < 40, "{green} pixels of water show the ground");

        let near = v.frame(std::slice::from_ref(&cam(0.2))).remove(0);
        // how alike two pixels 8 apart along a row are: high for broad blots, near none for ripples
        let (mut same, mut all) = (0.0_f64, 0.0_f64);
        for y in 140..190usize {
            let row: Vec<f64> = (40..216).map(|x| f64::from(near[(y * 256 + x) * 4 + 1])).collect();
            let mean = row.iter().sum::<f64>() / row.len() as f64;
            same += row.windows(9).map(|w| (w[0] - mean) * (w[8] - mean)).sum::<f64>() / (row.len() - 8) as f64;
            all += row.iter().map(|l| (l - mean) * (l - mean)).sum::<f64>() / row.len() as f64;
        }
        assert!(all > 0.0 && same / all < 0.3, "broad soft blots: {}", same / all);
    }

    /// Looking towards a low sun, rippled water carries its glint.
    #[test]
    fn rippled_water_glints_towards_the_sun() {
        let s = Scene::new(vec![quad_mesh(5, 25, [[-60.0, -60.0, 0.0], [60.0, -60.0, 0.0], [60.0, 60.0, 0.0], [-60.0, 60.0, 0.0]])]);
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, ..realistic_fx(1, false) });
        v.sky = Some(crate::style::SkyPreset::Noon);
        // the eye looks along +y, pitched down 0.3; the sun stands ahead at the same height
        v.tweak = |u| u.with_water(1.0).with_sun_dir(Vec3::new(0.0, 0.3_f32.cos(), 0.3_f32.sin()));
        let cam = OrbitCamera { target: Vec3::ZERO, yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.3, distance: 14.0, scene_radius: 85.0, ..Default::default() };
        let px = v.frame(std::slice::from_ref(&cam)).remove(0);
        let mean = |x0: usize| {
            let sum: i64 = (108..148usize).flat_map(|y| (x0..x0 + 40).map(move |x| (y * 256 + x) * 4)).map(|i| i64::from(px[i])).sum();
            sum / 1600
        };
        assert!(mean(108) > mean(8) + 20, "glint ahead: {} against {} aside", mean(108), mean(8));
    }

    /// The mist lies on the ground and on the horizon behind the model, not only on the model.
    #[test]
    fn mist_reaches_the_ground_behind_the_model_and_lies_low() {
        let s = Scene::new(vec![quad_mesh(5, 0, [[-3.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 0.0, 6.0], [-3.0, 0.0, 6.0]])]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 3.0), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.05, distance: 24.0, scene_radius: 8.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        // two samples: only the HDR path paints the sky and the meadow behind the model
        v.fx = Some(crate::graphics::FrameFx { edges: false, ..realistic_fx(2, false) });
        v.sky = Some(crate::style::SkyPreset::Noon);
        let clear = v.frame(std::slice::from_ref(&cam)).remove(0);
        v.tweak = |u| u.with_air(1.0, 0.5, 1.5);
        let mist = v.frame(std::slice::from_ref(&cam)).remove(0);
        let change = |x: usize, y: usize| (0..3).map(|k| (i32::from(mist[(y * 256 + x) * 4 + k]) - i32::from(clear[(y * 256 + x) * 4 + k])).abs()).sum::<i32>();
        let vp = cam.view_proj(1.0);
        let wall = |z: f32| {
            let c = vp * Vec3::new(0.0, 0.0, z).extend(1.0);
            change(((c.x / c.w * 0.5 + 0.5) * 256.0) as usize, ((0.5 - c.y / c.w * 0.5) * 256.0) as usize)
        };
        // the open ground beside the wall, below the horizon
        assert!(change(12, 170) > 12, "ground behind the model: {}", change(12, 170));
        assert!(wall(0.3) > 2 * wall(5.5) && wall(0.3) > 18, "foot {} top {}", wall(0.3), wall(5.5));
    }

    /// Ground mist greys the foot of a tall wall and leaves its top nearly alone.
    #[test]
    fn mist_is_thick_at_the_ground_and_thins_with_height() {
        let s = Scene::new(vec![quad_mesh(5, 0, [[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 30.0], [-10.0, 0.0, 30.0]])]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 15.0), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 60.0, scene_radius: 20.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, ..realistic_fx(1, false) });
        v.sky = Some(crate::style::SkyPreset::Noon);
        let clear = v.frame(std::slice::from_ref(&cam)).remove(0);
        v.tweak = |u| u.with_air(1.0, 1.0, 4.0);
        let mist = v.frame(std::slice::from_ref(&cam)).remove(0);
        let vp = cam.view_proj(1.0);
        let change = |z: f32| {
            let c = vp * Vec3::new(0.0, 0.0, z).extend(1.0);
            let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 256.0) as usize, ((0.5 - c.y / c.w * 0.5) * 256.0) as usize);
            (0..3).map(|k| (i32::from(mist[(y * 256 + x) * 4 + k]) - i32::from(clear[(y * 256 + x) * 4 + k])).abs()).sum::<i32>()
        };
        assert!(change(2.0) > change(26.0) + 15, "foot {} top {}", change(2.0), change(26.0));
    }

    /// A relief map leans the light on a flat white wall one way and then the other; without the
    /// map the two places look alike.
    #[test]
    fn a_relief_map_leans_the_light() {
        use crate::texture::{publish, surface_maps, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let white = [255u8; 8];
        let mut pic = TexLayer::from_image(2, 1, &white, 4.0, 0.0, 0.9).unwrap();
        let s = Scene::new(vec![quad_mesh(5, with_layer(crate::scene::TAG_PANEL, 0), [[-4.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0], [-4.0, 0.0, 4.0]])]);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 2.0), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.0, distance: 9.0, scene_radius: 6.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (256, 256)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.fx = Some(crate::graphics::FrameFx { edges: false, materials: true, textures: true, looks: true, ..realistic_fx(1, false) });
        v.sky = Some(crate::style::SkyPreset::Morning);
        // a sun in front of the wall and well to one side
        v.tweak = |u| u.with_sun_dir(Vec3::new(0.6, -0.6, 0.5).normalize());
        let vp = cam.view_proj(1.0);
        let at = |px: &[u8], x: f32| {
            let c = vp * Vec3::new(x, 0.0, 2.0).extend(1.0);
            let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 256.0) as usize, ((0.5 - c.y / c.w * 0.5) * 256.0) as usize);
            (0..3).map(|k| i32::from(px[(y * 256 + x) * 4 + k])).sum::<i32>()
        };
        publish(TextureSet { layers: vec![pic.clone()], faces: vec![None], paint: vec![] });
        let flat = v.frame(std::slice::from_ref(&cam)).remove(0);
        assert_eq!(v.r.surface_map_bytes(), 0, "no map, no memory");
        // left half of the tile leans one way, right half the other
        pic.maps = surface_maps(Some((2, 1, &[220, 128, 220, 255, 36, 128, 220, 255])), None);
        publish(TextureSet { layers: vec![pic], faces: vec![None], paint: vec![] });
        let relief = v.frame(std::slice::from_ref(&cam)).remove(0);
        assert!(v.r.surface_map_bytes() > 0, "the map is counted");
        let cfg = v.r.chunks.cfg.gpu_budget;
        assert_eq!(v.r.chunks.budget(), cfg.saturating_sub(v.r.surface_map_bytes()), "the map comes out of the budget");
        publish(TextureSet::default());
        // the middles of the two halves of one tile (4 m, starting at x = 0)
        let (a, b) = (1.0, 3.0);
        assert!((at(&flat, a) - at(&flat, b)).abs() < 12, "flat: {} {}", at(&flat, a), at(&flat, b));
        assert!((at(&relief, a) - at(&relief, b)).abs() > 25, "relief: {} {}", at(&relief, a), at(&relief, b));
    }

    /// Frame time per option, on the lite and the high level. Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn frame_cost_per_option() {
        use crate::texture::{publish, surface_maps, with_layer, TexLayer, TextureSet};
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut meshes = vec![
            quad_mesh(1, 25, [[-40.0, -40.0, 0.0], [40.0, -40.0, 0.0], [40.0, 4.0, 0.0], [-40.0, 4.0, 0.0]]),
            quad_mesh(2, with_layer(crate::scene::TAG_PANEL, 0), [[-12.0, 4.0, 0.0], [12.0, 4.0, 0.0], [12.0, 4.0, 9.0], [-12.0, 4.0, 9.0]]),
        ];
        let n = 64u32;
        let mut m = SceneMesh { element: 3, tag: with_layer(crate::scene::TAG_PANEL, 0), ..Default::default() };
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            m.positions.extend([[1.5 * a.cos(), 1.5 * a.sin(), 0.0], [1.5 * a.cos(), 1.5 * a.sin(), 6.0]]);
            let (p, q) = (2 * k, 2 * ((k + 1) % n));
            m.triangles.extend([[p, q, q + 1], [p, q + 1, p + 1]]);
        }
        meshes.push(m);
        let s = Scene::new(meshes);
        let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 2.0), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.2, distance: 14.0, scene_radius: 40.0, ..Default::default() };
        let mut v = match Views::new(&s, 1, (1280, 720)) {
            Ok(v) => v,
            Err(e) => return gpu_skipped(&e),
        };
        v.sky = Some(crate::style::SkyPreset::Noon);
        let plain = TexLayer::builtin("brick", None, 0.0).unwrap();
        let mut mapped = plain.clone();
        let data = [160u8, 160, 200, 255];
        mapped.maps = surface_maps(Some((1, 1, &data)), Some((1, 1, &data)));
        let high = crate::graphics::FrameFx { materials: true, textures: true, looks: true, ..realistic_fx(1, false) };
        let lite = crate::graphics::FrameFx { samples: 1, realistic: true, materials: true, textures: true, looks: true, accum: 1, relief: false, ..crate::graphics::FrameFx::from_quality(Quality::Medium) };
        let options: [(&str, bool, fn(FrameUniforms) -> FrameUniforms); 5] = [
            ("base", false, |u| u),
            ("haze_distance=2", false, |u| u.with_air(2.0, 0.0, 8.0)),
            ("mist=0.5", false, |u| u.with_air(1.0, 0.5, 8.0)),
            ("waves=1", false, |u| u.with_water(1.0)),
            ("relief+rough maps", true, |u| u),
        ];
        for (level, fx) in [("lite", lite), ("high", high)] {
            v.fx = Some(fx);
            for (name, maps, tweak) in options {
                publish(TextureSet { layers: vec![if maps { mapped.clone() } else { plain.clone() }], faces: vec![None], paint: vec![] });
                v.tweak = tweak;
                let mut ms = vec![];
                for k in 0..25 {
                    // the eye moves a hair, so every frame is drawn anew
                    let c = OrbitCamera { yaw: cam.yaw + 0.0005 * k as f32, ..cam.clone() };
                    let t = web_time::Instant::now();
                    let _ = v.frame(std::slice::from_ref(&c));
                    ms.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                let mut ms = ms.split_off(5);
                ms.sort_by(f64::total_cmp);
                println!("frame_cost {level} {name}: median {:.2} ms (1280x720, {:?} adapter)", ms[ms.len() / 2], v.class);
            }
        }
        publish(TextureSet::default());
    }

    /// Walls of two layers with a window each and wooden posts, all textured: what the finished
    /// reveals and the grain cost. Returns the scene and the frames of the walls.
    fn walled_street() -> (Scene, Vec<(u32, [f32; 3], f32)>) {
        use crate::texture::{publish, with_layer, TexLayer, TextureSet};
        let (wood, inner) = ([0xB2, 0x7B, 0x45], [0xE6, 0xE0, 0xD5]);
        let look = |k: &str, c| TexLayer::look(k, c, 0.8, 0.6, 0.0).unwrap();
        publish(TextureSet {
            layers: vec![look("brick", [0xC0, 0xB0, 0xA0]), look("concrete", inner), look("wood", wood)],
            faces: vec![None, Some(inner), Some(wood)],
            paint: vec![],
        });
        let (mut meshes, mut frames) = (vec![], vec![]);
        for k in 0..240u32 {
            let (x, y, e) = ((k % 12) as f32 * 7.0, (k / 12) as f32 * 5.0, crate::anchor::ELEM_BASE + k);
            frames.push((e, [x, y, 0.0], 0.0));
            for (tag, y0, y1) in [(with_layer(1, 1), y - 0.2, y), (crate::scene::tag_rgb(inner, false), y, y + 0.2)] {
                let mut m = SceneMesh { element: e, tag, ..Default::default() };
                let mut quad = |p: [[f32; 3]; 4]| {
                    let k = m.positions.len() as u32;
                    m.positions.extend(p);
                    m.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
                };
                for [a, b, c, d] in [[0.0, 2.0, 0.0, 3.0], [4.0, 6.0, 0.0, 3.0], [2.0, 4.0, 0.0, 0.9], [2.0, 4.0, 2.4, 3.0]] {
                    let (a, b) = (x + a, x + b);
                    quad([[a, y0, c], [b, y0, c], [b, y0, d], [a, y0, d]]);
                    quad([[b, y1, c], [a, y1, c], [a, y1, d], [b, y1, d]]);
                    quad([[a, y0, d], [b, y0, d], [b, y1, d], [a, y1, d]]);
                    quad([[b, y0, c], [b, y1, c], [b, y1, d], [b, y0, d]]);
                    quad([[a, y1, c], [a, y0, c], [a, y0, d], [a, y1, d]]);
                }
                meshes.push(m);
            }
            let (a, b, c, d) = (x + 6.2, x + 6.6, y - 0.2, y + 0.2);
            let p = [[a, c], [b, c], [b, d], [a, d]];
            meshes.push(SceneMesh {
                element: 0x5800_0000 + k,
                tag: crate::scene::tag_rgb(wood, false),
                positions: p.iter().flat_map(|q| [[q[0], q[1], 0.0], [q[0], q[1], 3.0]]).collect(),
                triangles: (0..4u32).flat_map(|i| { let (i, j) = (i * 2, (i + 1) % 4 * 2); [[i, j, j + 1], [i, j + 1, i + 1]] }).collect(),
            });
        }
        (Scene::new(meshes), frames)
    }

    /// Milliseconds per frame at 1280 x 720, per level and setting, for before/after comparisons
    /// (perf.yml, `render_time`): the realistic style, and the shaded one with a big model.
    #[test]
    #[ignore = "a measurement, run by perf.yml"]
    fn frame_time_of_the_realistic_style() {
        use crate::graphics::{frame_fx, ladder, Budgets, Limits, Tier};
        use crate::renderer::Looks;
        use crate::VisualStyle;
        let all = [Tier::Speed, Tier::Lite, Tier::Balanced];
        for (style, elements, tiers) in [(VisualStyle::Realistic, 2_000, &all[..]), (VisualStyle::Realistic, 0, &all[..]), (VisualStyle::ShadedEdges, 30_000, &[Tier::Speed, Tier::Balanced][..])] {
            let mut cam = OrbitCamera::default();
            let s = if elements > 0 {
                let s = crate::synth::generate(&crate::synth::SynthSpec { elements, ..Default::default() });
                cam.fit(&s.bounds.unwrap(), 1280.0 / 720.0);
                s
            } else {
                crate::grain::mark([0xB2, 0x7B, 0x45]);
                let (s, items) = walled_street();
                let sides = [crate::texture::with_layer(1, 1), crate::scene::tag_rgb([0xE6, 0xE0, 0xD5], false)];
                let finishes = items.iter().map(|i| (i.0, 0.0, sides)).collect();
                crate::anchor::publish(crate::anchor::AnchorSet { items, finishes, ..Default::default() });
                cam = OrbitCamera { target: Vec3::new(30.0, 20.0, 1.2), yaw: -1.1, pitch: 0.12, distance: 34.0, scene_radius: 60.0, ..Default::default() };
                s
            };
            for &tier in tiers {
                // the extras of the higher levels one by one, then all the settings as they ship
                let mut runs = vec![("fast, still", true, false, None), ("fast, moving", true, true, None), ("high, still", false, false, None)];
                if style == VisualStyle::Realistic && tier == Tier::Balanced {
                    let one = |k: usize| (Looks::NAMES[k], false, false, Some(Looks(1 << k)));
                    runs.extend([("no extras", false, false, Some(Looks::NONE)), one(0), one(1), one(2), one(3), ("all extras", false, false, Some(Looks::ALL))]);
                }
                for (name, fast, moving, looks) in runs {
                    let mut v = Views::new(&s, 1, (1280, 720)).expect("graphics adapter");
                    v.r.looks = looks;
                    let b = Budgets::of(tier, v.class);
                    let mut fx = frame_fx(style, &b, &ladder(&b)[0], &Limits::default(), moving);
                    fx.reflections = !fast;
                    if !fast && style == VisualStyle::Realistic {
                        fx = fx.with_full_still(moving);
                    }
                    v.fx = Some(fx);
                    v.sky = (style == VisualStyle::Realistic).then_some(crate::style::SkyPreset::Noon);
                    v.r.accum_cap = None;
                    let mut step = |n: u32| {
                        let t = Instant::now();
                        for _ in 0..n {
                            // a still shaded frame rests: its price shows with a turning camera
                            if moving || style != VisualStyle::Realistic {
                                cam.orbit(3.0, 0.0);
                            }
                            v.frame(std::slice::from_ref(&cam));
                        }
                        t.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
                    };
                    step(crate::perf::LADDER + 10);
                    let best = (0..4).map(|_| step(8)).fold(f64::MAX, f64::min);
                    let what = if elements == 0 { "walls".into() } else { elements.to_string() };
                    eprintln!("RENDER-TIME {style:?} {what} {tier:?} {name}: {best:.1} ms");
                }
            }
        }
    }

    /// A round mesh of 480 000 triangles (over the old 40 000 flat-shading limit): build time
    /// of the views (corner normals run there), resident memory growth and frame time, for a
    /// before/after pair (perf.yml `render_time` on the branch and its control).
    #[test]
    #[ignore = "a measurement, run by perf.yml"]
    fn frame_time_of_the_realistic_style_big_round_mesh() {
        let rss = || {
            std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|t| t.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
                .unwrap_or(0.0)
                / 1024.0
        };
        let (n, h) = (1_200usize, 200usize);
        let mut positions = vec![];
        for j in 0..=h {
            for k in 0..n {
                let a = std::f32::consts::TAU * k as f32 / n as f32;
                let r = 20.0 + 6.0 * (j as f32 / h as f32 * 3.0).sin();
                positions.push([r * a.cos(), r * a.sin(), j as f32 * 0.2]);
            }
        }
        let mut triangles = vec![];
        for j in 0..h as u32 {
            for k in 0..n as u32 {
                let (a, b) = (j * n as u32 + k, j * n as u32 + (k + 1) % n as u32);
                triangles.push([a, b, a + n as u32]);
                triangles.push([b, b + n as u32, a + n as u32]);
            }
        }
        let mesh = SceneMesh { element: 1, tag: 3, positions, triangles };
        let tris = mesh.triangles.len();
        let s = Scene::new(vec![mesh]);
        let mut cam = OrbitCamera::default();
        cam.fit(&s.bounds.unwrap(), 1280.0 / 720.0);
        let before = rss();
        let t = Instant::now();
        let mut v = Views::new(&s, 1, (1280, 720)).expect("graphics adapter");
        let build = t.elapsed().as_secs_f64() * 1000.0;
        let grown = rss() - before;
        v.sky = Some(crate::style::SkyPreset::Noon);
        let mut step = |k: u32| {
            let t = Instant::now();
            for _ in 0..k {
                cam.orbit(3.0, 0.0);
                v.frame(std::slice::from_ref(&cam));
            }
            t.elapsed().as_secs_f64() * 1000.0 / f64::from(k)
        };
        step(10);
        let best = (0..4).map(|_| step(8)).fold(f64::MAX, f64::min);
        eprintln!("RENDER-TIME big round mesh {tris} triangles: build {build:.0} ms, memory +{grown:.0} MB, frame {best:.1} ms");
    }

    /// A block on the painted ground darkens it on the side away from the sun.
    #[test]
    fn a_block_casts_its_shadow_on_the_painted_ground() {
        use crate::style::SkyPreset;
        let (az, _) = SkyPreset::Noon.sun_angles();
        let (sa, ca) = az.to_radians().sin_cos();
        let mut b = SceneMesh {
            element: 1,
            tag: crate::scene::tag_rgb([192, 192, 192], false),
            positions: vec![[-1., -1., 3.], [1., -1., 3.], [1., 1., 3.], [-1., 1., 3.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        for (p, q) in [([-1., -1.], [1., -1.]), ([1., -1.], [1., 1.]), ([1., 1.], [-1., 1.]), ([-1., 1.], [-1., -1.])] {
            let k = b.positions.len() as u32;
            b.positions.extend([[p[0], p[1], 0.], [q[0], q[1], 0.], [q[0], q[1], 3.], [p[0], p[1], 3.]]);
            b.triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        }
        let s = Scene::new(vec![b]);
        // seen across the sun's direction: the lit and the shadowed side lie left and right
        let cam = OrbitCamera {
            target: Vec3::ZERO,
            yaw: (-sa).atan2(ca),
            pitch: 0.9,
            distance: 14.0,
            scene_radius: 4.0,
            ..Default::default()
        };
        let look = Look { realistic: true, frames: 4, bloom: false, sky: Some(SkyPreset::Noon), ..Look::default() };
        let Ok(img) = render_rgba(&s, &cam, (128, 128), &look) else {
            return gpu_skipped(NO_PICTURE);
        };
        let at = |d: f32| {
            let c = cam.view_proj(1.0) * Vec3::new(sa * d, ca * d, 0.0).extend(1.0);
            let p = px(&img, ((c.x / c.w * 0.5 + 0.5) * 128.0) as usize, ((0.5 - c.y / c.w * 0.5) * 128.0) as usize);
            p.iter().map(|v| i32::from(*v)).sum::<i32>() / 3
        };
        let (lit, dark) = (at(2.0), at(-2.0));
        assert!(dark + 25 < lit, "ground towards the sun {lit}, behind the block {dark}");
    }

    /// Building axes are drawing aids: a realistic picture is the same with and without one.
    #[test]
    fn the_realistic_style_leaves_out_the_building_axes() {
        use crate::style::SkyPreset;
        let quad = |element, tag, x: f32, z: f32| SceneMesh {
            element,
            tag,
            positions: vec![[-x, -3., z], [x, -3., z], [x, 3., z], [-x, 3., z]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let slab = quad(1, crate::scene::TAG_SLAB, 3.0, 0.5);
        let axis = quad(2, crate::scene::TAG_AXIS_LINE, 0.4, 0.6);
        let with = Scene::new(vec![slab.clone(), axis.clone()]);
        // the same bounds, so the light and the ground are the same
        let without = Scene::new(vec![slab, SceneMesh { positions: vec![[0., 0., 0.6]; 4], ..axis }]);
        let mut cam = OrbitCamera::default();
        cam.fit(&with.bounds.unwrap(), 1.0);
        // the app's realistic frames: crease edges belong to the line styles
        let real = |s: &Scene| {
            let mut v = Views::new(s, 1, (128, 128))?;
            v.fx = Some(crate::graphics::FrameFx { edges: false, ..realistic_fx(1, false) });
            v.sky = Some(SkyPreset::Noon);
            Ok::<_, String>(v.frame(std::slice::from_ref(&cam)).remove(0))
        };
        let a = match real(&with) {
            Ok(a) => a,
            Err(e) => return gpu_skipped(&e),
        };
        let b = real(&without).unwrap();
        let apart = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 3).count();
        assert_eq!(apart(&a, &b), 0, "the axis shows in the realistic style");
        let a = render_rgba(&with, &cam, (96, 96), &Look::default()).unwrap();
        let b = render_rgba(&without, &cam, (96, 96), &Look::default()).unwrap();
        assert!(apart(&a.rgba, &b.rgba) > 100, "the shaded style draws it");
    }

    /// The window of a software adapter starts lean; a cut switched on later must still cut, in
    /// every style and on both kinds of backend (GL keys a linked program without the constants).
    #[test]
    fn a_lean_start_still_cuts_on_every_backend() {
        use crate::style::VisualStyle as S;
        let scene = Scene::new(vec![
            block(1, [150, 160, 130], [-6.0, -6.0, -0.2], [6.0, 6.0, 0.0]),
            block(2, [180, 90, 60], [-2.0, -1.0, 0.0], [0.0, 1.0, 2.4]),
        ]);
        let cam = OrbitCamera { target: glam::Vec3::new(0.0, 0.0, 0.8), distance: 11.0, scene_radius: 8.0, ..Default::default() };
        for backends in [wgpu::Backends::PRIMARY, wgpu::Backends::GL] {
            // one device for all styles: the program cache that hid the cut belongs to the device
            let drawn = on_device_of(backends, |device, queue, info| {
                let mut slow = info.clone();
                slow.device_type = wgpu::DeviceType::Cpu;
                for style in [S::ShadedEdges, S::Shaded, S::Realistic, S::Consistent, S::HiddenLine, S::Wireframe, S::XRay] {
                    let shot = |clip| {
                        let look = Look { clip, style, ..Look::default() };
                        render_rgba_on(device, queue, &slow, &scene, &cam, (160, 120), &look)
                    };
                    let whole = shot(None)?;
                    // everything above 0.2 m goes, so the block is gone and the floor stays
                    let cut = shot(Some([-6.5, -6.5, -1.0, 6.5, 6.5, 0.2]))?;
                    let changed = whole.rgba.chunks(4).zip(cut.rgba.chunks(4)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 12)).count();
                    assert!(changed > 60, "{backends:?} {style:?}: the box cut {changed} pixels");
                }
                Ok(())
            });
            // written to the stream itself, so the log says it for a passing test too
            use std::io::Write;
            let gl = backends == wgpu::Backends::GL;
            match &drawn {
                Err(e) if gl && !cfg!(target_os = "linux") && e.starts_with("no adapter") => {
                    let _ = writeln!(std::io::stderr(), "a_lean_start_still_cuts_on_every_backend: GL NOT CHECKED here ({e})");
                }
                _ => {
                    if gpu_or_skip(drawn).is_some() {
                        let _ = writeln!(std::io::stderr(), "a_lean_start_still_cuts_on_every_backend: checked {backends:?}");
                    }
                }
            }
        }
    }

    /// The lean programs of a view draw what the full ones draw.
    #[test]
    fn lean_programs_draw_the_same_pixels() {
        let scene = Scene::new(vec![
            block(1, [150, 160, 130], [-6.0, -6.0, -0.2], [6.0, 6.0, 0.0]),
            block(2, [180, 90, 60], [-2.0, -1.0, 0.0], [0.0, 1.0, 2.4]),
            block(3, [90, 120, 170], [0.8, -0.6, 0.0], [2.0, 0.6, 1.2]),
        ]);
        let cam = OrbitCamera { target: glam::Vec3::new(0.0, 0.0, 0.8), distance: 11.0, scene_radius: 8.0, ..Default::default() };
        let mut ghost = [1.0; 16];
        ghost[0] = -0.3;
        let views = [
            ("plain", None, None),
            ("cut", Some([-6.0, -6.0, -1.0, 6.0, 6.0, 1.0]), None),
            ("ghost", None, Some(ghost)),
        ];
        for quality in [Quality::Off, Quality::Medium] {
            for (name, clip, cats) in views {
                let look = Look { clip, cats, quality, ..Look::default() };
                let Some(lean) = gpu_or_skip(render_rgba(&scene, &cam, (240, 160), &look)) else { return };
                crate::renderer::FULL_PROGRAMS.set(true);
                let full = render_rgba(&scene, &cam, (240, 160), &look);
                crate::renderer::FULL_PROGRAMS.set(false);
                assert!(lean.rgba == full.unwrap().rgba, "{name} {quality:?}");
            }
        }
    }

    fn block(element: u32, rgb: [u8; 3], a: [f32; 3], b: [f32; 3]) -> SceneMesh {
        let p = |i: usize| [if i & 1 == 0 { a[0] } else { b[0] }, if i & 2 == 0 { a[1] } else { b[1] }, if i & 4 == 0 { a[2] } else { b[2] }];
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        SceneMesh {
            element,
            tag: crate::scene::tag_rgb(rgb, false),
            positions: (0..8).map(p).collect(),
            triangles: quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect(),
        }
    }

    fn eye_at(yaw: f32, pitch: f32, distance: f32) -> OrbitCamera {
        // a narrow lens keeps the beam large in the picture however far the eye is
        let fov_y = 2.0 * (4.0 / distance).atan();
        OrbitCamera { target: Vec3::new(3.0, 0.15, 0.25), yaw, pitch, distance, scene_radius: 4.0, fov_y, ..Default::default() }
    }

    /// Bars with 20 to 50 mm of cover stay inside the concrete at every distance and angle: the
    /// picture is the same with and without them.
    #[test]
    fn a_covered_bar_never_shows_through() {
        let (w, h, z1) = (0.4_f32, 0.5_f32, 0.0_f32);
        let concrete = || block(1, [170, 170, 168], [0., 0., z1], [6., w, h]);
        let slab = || block(2, [170, 170, 168], [0., w, h - 0.2], [6., 5., h]);
        let mut with = vec![concrete(), slab()];
        for (k, c) in [0.02_f32, 0.035, 0.05].into_iter().enumerate() {
            let y = 0.08 * k as f32 + c;
            with.push(block(10 + k as u32, [200, 30, 30], [c, y, h - c - 0.016], [6. - c, y + 0.016, h - c]));
            with.push(block(20 + k as u32, [200, 30, 30], [c, c, 0.1 * k as f32 + c], [6. - c, c + 0.016, 0.1 * k as f32 + c + 0.016]));
        }
        // a net in the slab: many parallel bars
        for k in 0..24 {
            let y = w + 0.1 + 0.18 * k as f32;
            with.push(block(40 + k, [200, 30, 30], [0.03, y, h - 0.042], [5.97, y + 0.012, h - 0.03]));
        }
        let (a, b) = (Scene::new(with), Scene::new(vec![concrete(), slab()]));
        let size = (192, 128);
        let (mut a, mut b) = match (Views::new(&a, 1, size), Views::new(&b, 1, size)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => return gpu_skipped(&e),
        };
        let mut bad = vec![];
        use crate::graphics::{frame_fx, ladder, Budgets, Limits, Tier};
        // every level: Speed and Lite build the main set without the realistic extras
        for tier in [Tier::Speed, Tier::Lite, Tier::Balanced, Tier::Quality] {
        let budgets = Budgets::of(tier, a.class);
        for distance in [6.0_f32, 25.0, 100.0, 400.0] {
            for (yaw, pitch) in [(-1.2, 0.08), (-1.2, 0.5), (-2.6, 0.2)] {
                for wide in [false, true] {
                    let mut cam = eye_at(yaw, pitch, distance);
                    if wide {
                        cam.fov_y = OrbitCamera::default().fov_y;
                    }
                    let mut pair = |off: &str| {
                        let mut fx = frame_fx(crate::VisualStyle::ShadedEdges, &budgets, &ladder(&budgets)[0], &Limits::default(), false);
                        match off {
                            "edges" => fx.edges = false,
                            "shadows" => fx.shadows = false,
                            "occlusion" => fx.ao = crate::graphics::AoMode::Off,
                            _ => {}
                        }
                        (a.fx, b.fx) = (Some(fx), Some(fx));
                        (a.frame(std::slice::from_ref(&cam)).remove(0), b.frame(std::slice::from_ref(&cam)).remove(0))
                    };
                    let (x, y) = pair("");
                    let at: Vec<_> = (x.chunks(4).zip(y.chunks(4)).enumerate())
                        .filter(|(_, (p, q))| (0..3).any(|k| p[k].abs_diff(q[k]) > 6))
                        .map(|(i, (p, q))| (i % 192, i / 192, [p[0], p[1], p[2]], [q[0], q[1], q[2]]))
                        .collect();
                    if let Some(first) = at.first() {
                        let mid = at[at.len() / 2];
                        let left = ["edges", "shadows", "occlusion"].map(|off| {
                            let (x, y) = pair(off);
                            let n = x.chunks(4).zip(y.chunks(4)).filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 6)).count();
                            format!("without {off} {n}")
                        });
                        bad.push(format!("{tier:?}, {distance} m, yaw {yaw}, pitch {pitch}, wide {wide}: {} pixels, {first:?}, {mid:?}, {left:?}", at.len()));
                    }
                }
            }
        }
        }
        assert!(bad.is_empty(), "bar pixels (x, y, with, without):\n{}", bad.join("\n"));
    }

    /// X-ray keeps the edges of what lies inside.
    #[test]
    fn xray_shows_the_edges_inside_a_block() {
        let outer = || block(1, [170, 170, 168], [0., 0., 0.], [6., 3., 0.5]);
        // the same colour: only the edges tell the inner block apart far from its faces
        let inner = block(2, [170, 170, 168], [1., 1., 0.1], [5., 2., 0.4]);
        let cam = eye_at(-1.1, 0.5, 12.0);
        let look = Look { style: crate::style::VisualStyle::XRay, ..Look::default() };
        let shot = |s: Vec<SceneMesh>| render_rgba(&Scene::new(s), &cam, (192, 128), &look);
        let (Ok(a), Ok(b)) = (shot(vec![outer(), inner]), shot(vec![outer()])) else {
            return gpu_skipped(NO_PICTURE);
        };
        let vp = cam.view_proj(1.5);
        // the near top edge of the inner block against the faces beside it; other edges cross there, so
        // the lighter side counts
        let dark = |i: &Image| {
            let sum = |x: usize, y: usize| px(i, x, y).iter().map(|&v| i32::from(v)).sum::<i32>();
            let at = |k: i32| {
                let c = vp * Vec3::new(1.0 + 4.0 * k as f32 / 40.0, 1.0, 0.4).extend(1.0);
                (((c.x / c.w * 0.5 + 0.5) * 192.0) as usize, ((0.5 - c.y / c.w * 0.5) * 128.0) as usize)
            };
            let line = |x: usize, y: usize| (y - 1..=y + 1).map(|y| sum(x, y)).min().unwrap() + 12 < sum(x, y - 4).max(sum(x, y + 4));
            (4..36).filter(|&k| { let (x, y) = at(k); line(x, y) }).count()
        };
        assert!(dark(&a) >= 28 && dark(&b) <= 4, "of 32 points of an inner edge {} are dark, without the inner block {}", dark(&a), dark(&b));
    }

    /// The edges of a visible block are unbroken lines, seen flat and from far too.
    #[test]
    fn edges_of_a_visible_block_are_unbroken() {
        let s = Scene::new(vec![block(1, [200, 200, 198], [0., 0., 0.], [6., 3., 0.5])]);
        let size = (256_u32, 160_u32);
        let mut got = vec![];
        for distance in [8.0_f32, 60.0, 300.0] {
            for pitch in [0.1_f32, 0.35, 0.8] {
                let cam = eye_at(-1.1, pitch, distance);
                let vp = cam.view_proj(size.0 as f32 / size.1 as f32);
                let Ok(img) = render_rgba(&s, &cam, size, &Look::default()) else {
                    return gpu_skipped(NO_PICTURE);
                };
                let sum = |x: usize, y: usize| px(&img, x, y).iter().map(|&v| i32::from(v)).sum::<i32>();
                // the near top edge: faces on both sides of it
                let (mut seen, mut all, mut gap) = (0, 0, vec![]);
                for k in 5..95 {
                    let c = vp * Vec3::new(6.0 * k as f32 / 100.0, 0.0, 0.5).extend(1.0);
                    let (x, y) = ((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32);
                    if x < 3.0 || y < 6.0 || x > size.0 as f32 - 4.0 || y > size.1 as f32 - 7.0 {
                        continue;
                    }
                    let (x, y) = (x as usize, y as usize);
                    let line = (y - 1..=y + 1).map(|y| sum(x, y)).min().unwrap();
                    all += 1;
                    // against the front face below it, unless another edge lies there
                    let front = sum(x, y + 4).max(sum(x, y + 3));
                    seen += i32::from(line + 8 < front);
                    if line + 8 >= front {
                        gap.push((x, y, line, sum(x, y - 4), sum(x, y + 4)));
                    }
                }
                assert!(all > 40, "the edge is in the picture: {all}");
                gap.truncate(4);
                got.push((seen * 100 >= all * 95, format!("{distance} m, pitch {pitch}: {seen} of {all}, gaps {gap:?}")));
            }
        }
        let list = got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>().join("\n");
        assert!(got.iter().all(|g| g.0), "edge broken (x, y, line, above, below):\n{list}");
    }

    /// The hidden edges of a thin body never dot its slanted face: the picture is that of the same
    /// body with the faces turned away left out.
    #[test]
    fn the_hidden_edges_of_a_thin_body_stay_hidden() {
        let size = (256_u32, 160_u32);
        let mut bad = vec![];
        for h in [0.1_f32, 0.15, 0.2] {
            let whole = block(1, [200, 200, 198], [0., 0., 0.], [6., 3., h]);
            // of `block`: bottom, top, front, back, left, right; the eye sees top, front and left
            let keep = [2, 3, 4, 5, 8, 9];
            let seen = SceneMesh { triangles: keep.map(|k| whole.triangles[k]).to_vec(), ..whole.clone() };
            let (a, b) = (Scene::new(vec![whole]), Scene::new(vec![seen]));
            for distance in [8.0_f32, 60.0, 300.0] {
                for (yaw, pitch) in [(-1.8_f32, 0.1_f32), (-1.8, 0.2), (-2.2, 0.35), (-2.2, 0.6)] {
                    let cam = eye_at(yaw, pitch, distance);
                    let vp = cam.view_proj(size.0 as f32 / size.1 as f32);
                    let (Ok(x), Ok(y)) = (render_rgba(&a, &cam, size, &Look::default()), render_rgba(&b, &cam, size, &Look::default())) else {
                        return gpu_skipped(NO_PICTURE);
                    };
                    let mut n = 0;
                    for k in 5..95 {
                        let t = k as f32 / 100.0;
                        for p in [Vec3::new(6.0 * t, 3.0, 0.0), Vec3::new(6.0, 3.0 * t, 0.0)] {
                            let c = vp * p.extend(1.0);
                            let (u, v) = ((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32);
                            if u < 2.0 || v < 2.0 || u > size.0 as f32 - 3.0 || v > size.1 as f32 - 3.0 {
                                continue;
                            }
                            let (p, q) = (px(&x, u as usize, v as usize), px(&y, u as usize, v as usize));
                            n += u32::from((0..3).any(|i| p[i].abs_diff(q[i]) > 12));
                        }
                    }
                    if n > 0 {
                        bad.push(format!("{h} m thick, {distance} m, yaw {yaw}, pitch {pitch}: {n} points"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "hidden edges show:\n{}", bad.join("\n"));
    }

    /// An upright edge in the face of another body flush with its own is an unbroken line: its depth
    /// was taken from its own body a pixel aside, behind the slanted face seen, and it came out dashed.
    #[test]
    fn an_edge_flush_with_another_body_is_unbroken() {
        let (rgb, size) = ([200, 200, 198], (256_u32, 160_u32));
        // only the first body has an edge at x = 3; it stands out by less than the tolerance of the plane test
        let s = Scene::new(vec![block(1, rgb, [0., -5e-5, -1.5], [3., 1., 1.5]), block(2, rgb, [0., 0., -1.5], [6., 1., 1.5])]);
        let mut got = vec![];
        for distance in [8.0_f32, 60.0, 300.0] {
            for yaw in [-0.7_f32, -1.1, -1.4, -2.0, -2.5] {
                for pitch in [0.02_f32, 0.3] {
                    let cam = eye_at(yaw, pitch, distance);
                    let vp = cam.view_proj(size.0 as f32 / size.1 as f32);
                    let Ok(img) = render_rgba(&s, &cam, size, &Look::default()) else {
                        return gpu_skipped(NO_PICTURE);
                    };
                    let sum = |x: usize, y: usize| px(&img, x, y).iter().map(|&v| i32::from(v)).sum::<i32>();
                    let (mut seen, mut all, mut gap) = (0, 0, vec![]);
                    for k in 8..92 {
                        let c = vp * Vec3::new(3.0, 0.0, -1.5 + 3.0 * k as f32 / 100.0).extend(1.0);
                        let (x, y) = ((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32);
                        if x < 7.0 || y < 2.0 || x > size.0 as f32 - 8.0 || y > size.1 as f32 - 3.0 {
                            continue;
                        }
                        let (x, y) = (x as usize, y as usize);
                        let line = (x - 1..=x + 1).map(|x| sum(x, y)).min().unwrap();
                        let face = sum(x - 5, y).min(sum(x + 5, y));
                        all += 1;
                        if line + 8 < face {
                            seen += 1;
                        } else {
                            gap.push((x, y, line, face));
                        }
                    }
                    assert!(all > 40, "the edge is in the picture: {all}");
                    gap.truncate(3);
                    got.push((seen * 100 >= all * 95, format!("{distance} m, yaw {yaw}, pitch {pitch}: {seen} of {all}, gaps {gap:?}")));
                }
            }
        }
        let list = got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>().join("\n");
        assert!(got.iter().all(|g| g.0), "edge broken (x, y, line, face):\n{list}");
    }

    /// Presets light a wall facing the evening sun by the time of day: evening warmer than
    /// noon, overcast not warmer than noon.
    #[test]
    fn sky_presets_light_a_wall_by_the_time_of_day() {
        use crate::style::SkyPreset;
        let (az, _) = SkyPreset::Evening.sun_angles();
        let (sa, ca) = az.to_radians().sin_cos();
        let (n, side) = (Vec3::new(sa, ca, 0.0), Vec3::new(ca, -sa, 0.0));
        let p = |a: f32, z: f32| (side * a + Vec3::Z * z).to_array();
        let wall = SceneMesh {
            element: 1,
            tag: 0,
            positions: vec![p(-1.0, 0.0), p(1.0, 0.0), p(1.0, 2.0), p(-1.0, 2.0)],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let s = Scene::new(vec![wall]);
        let cam = OrbitCamera {
            target: Vec3::new(0.0, 0.0, 1.0),
            yaw: n.y.atan2(n.x),
            pitch: 0.1,
            distance: 5.0,
            scene_radius: 2.0,
            ..Default::default()
        };
        let shot = |p| {
            render_rgba(&s, &cam, (64, 64), &Look { realistic: true, frames: 1, bloom: false, quality: Quality::Off, sky: Some(p), ..Look::default() })
        };
        let (Ok(noon), Ok(evening), Ok(overcast)) = (shot(SkyPreset::Noon), shot(SkyPreset::Evening), shot(SkyPreset::Overcast)) else {
            return gpu_skipped(NO_PICTURE);
        };
        let (n, e, o) = (px(&noon, 32, 32), px(&evening, 32, 32), px(&overcast, 32, 32));
        let warm = |p: [u8; 3]| f32::from(p[0]) / f32::from(p[2]).max(1.0);
        assert!(warm(e) > warm(n) + 0.1, "evening {e:?} warmer than noon {n:?}");
        assert!(warm(o) < warm(n) + 0.05, "overcast {o:?} not warmer than noon {n:?}");
        assert!(o.iter().all(|&v| v > 40) && e.iter().any(|&v| v > 40), "lit: {o:?} {e:?}");
    }

    // ---- live effects: glow and mirrors of a moving realistic frame -------------------------------

    /// A glass pane the noon sun glints in (the eye where it mirrors the sun).
    fn pane_scene() -> (Scene, OrbitCamera) {
        let pane = SceneMesh {
            element: 1,
            tag: crate::scene::TAG_GLASS,
            positions: vec![[-2., -2., 0.], [2., -2., 0.], [2., 2., 0.], [-2., 2., 0.]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let (_, el) = crate::style::SkyPreset::Noon.sun_angles();
        let cam = OrbitCamera {
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: el.to_radians(),
            distance: 9.0,
            scene_radius: 3.0,
            ..Default::default()
        };
        (Scene::new(vec![pane]), cam)
    }

    /// Water, and a red block standing behind it; the second value is the block's mirror image.
    fn water_scene() -> (Scene, OrbitCamera, Vec3) {
        water_scene_with([200, 30, 30])
    }

    fn water_scene_with(block: [u8; 3]) -> (Scene, OrbitCamera, Vec3) {
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let tag = crate::scene::tag_rgb(block, false);
        let (x0, x1, y0, y1, h) = (-1.5_f32, 1.5_f32, 3.0_f32, 4.0_f32, 3.0_f32);
        let mut m = vec![quad(1, 25, [[-6., -6., 0.], [6., -6., 0.], [6., 3., 0.], [-6., 3., 0.]])];
        m.push(quad(2, tag, [[x0, y0, 0.], [x1, y0, 0.], [x1, y0, h], [x0, y0, h]]));
        m.push(quad(2, tag, [[x0, y0, h], [x1, y0, h], [x1, y1, h], [x0, y1, h]]));
        let cam = OrbitCamera {
            target: Vec3::new(0.0, 1.0, 0.8),
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: 0.05,
            distance: 12.0,
            scene_radius: 6.0,
            ..Default::default()
        };
        (Scene::new(m), cam, Vec3::new(0.0, y0, -0.5 * h))
    }

    /// The camera of frame `i` of a short swing: every frame differs from the one before, so
    /// each is a plain (moving) sample.
    fn swing(cam: &OrbitCamera, i: u32) -> OrbitCamera {
        let mut c = cam.clone();
        c.orbit(if i % 2 == 0 { 2.0 } else { -2.0 }, 0.0);
        c
    }

    /// Live budgets of the realistic style: `fx` has the glow, the mirrors or neither.
    fn live_fx(bloom: bool, live_ssr: bool) -> Option<crate::graphics::FrameFx> {
        Some(crate::graphics::FrameFx {
            samples: 1,
            realistic: true,
            accum: 64,
            bloom,
            live_ssr,
            reflections: true,
            ..crate::graphics::FrameFx::from_quality(Quality::High)
        })
    }

    /// `n` moving frames; the last one's pixels and camera.
    fn moving_frames(v: &mut Views, cam: &OrbitCamera, n: u32) -> (Vec<u8>, OrbitCamera) {
        let mut out = (Vec::new(), cam.clone());
        for i in 0..n {
            let c = swing(cam, i);
            out = (v.frame(std::slice::from_ref(&c)).remove(0), c);
        }
        out
    }

    /// Allowed cost of a live effect over the same moving frame without it, per adapter class: a
    /// factor and a step in ms at the test size (about 1.5 ms at 1080p on a GPU).
    fn live_fx_cost_budget(class: crate::perf::GpuClass) -> (f64, f64) {
        match class {
            crate::perf::GpuClass::Cpu => (3.0, 2.0),
            crate::perf::GpuClass::Integrated | crate::perf::GpuClass::Discrete => (1.5, 0.5),
        }
    }

    #[test]
    fn live_fx_cost_budget_follows_the_adapter_class() {
        use crate::perf::GpuClass;
        assert_eq!(live_fx_cost_budget(GpuClass::of(wgpu::DeviceType::DiscreteGpu)), (1.5, 0.5));
        assert_eq!(live_fx_cost_budget(GpuClass::of(wgpu::DeviceType::IntegratedGpu)), (1.5, 0.5));
        assert_eq!(live_fx_cost_budget(GpuClass::of(wgpu::DeviceType::Cpu)), (3.0, 2.0));
    }

    /// A moving frame with the glow, or with the mirrors, costs at most the budget over the same
    /// frame without; the same two effects on a still frame are not part of this budget.
    #[test]
    fn live_glow_and_mirrors_cost_at_most_their_budget() {
        let (s, cam, _) = water_scene();
        let Ok(mut v) = Views::new(&s, 1, (256, 128)) else { return gpu_skipped("no picture") };
        if !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.sky = Some(crate::style::SkyPreset::Noon);
        v.r.accum_cap = None;
        let run = |v: &mut Views, fx: Option<crate::graphics::FrameFx>, n: u32| {
            v.fx = fx;
            let t = Instant::now();
            moving_frames(v, &cam, n);
            t.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
        };
        let (base_fx, glow_fx, mirror_fx) = (live_fx(false, false), live_fx(true, false), live_fx(false, true));
        for fx in [base_fx, glow_fx, mirror_fx] {
            run(&mut v, fx, 8);
        }
        let (mut base, mut glow, mut mirror) = (f64::MAX, f64::MAX, f64::MAX);
        for _ in 0..5 {
            base = base.min(run(&mut v, base_fx, 20));
            glow = glow.min(run(&mut v, glow_fx, 20));
            mirror = mirror.min(run(&mut v, mirror_fx, 20));
        }
        let (k, step) = live_fx_cost_budget(v.class);
        eprintln!("{:?} budget x{k} + {step} ms: plain {base:.2} ms, glow {glow:.2} ms, mirrors {mirror:.2} ms", v.class);
        assert!(glow <= base * k + step, "{:?}: plain {base:.2} ms, glow {glow:.2} ms", v.class);
        assert!(mirror <= base * k + step, "{:?}: plain {base:.2} ms, mirrors {mirror:.2} ms", v.class);
    }

    /// While the camera swings, the water mirrors the red block from the frame before; without the
    /// live mirrors it shows only the sky there (the plain moving frame).
    #[test]
    fn a_moving_frame_mirrors_the_model_from_the_frame_before() {
        let (s, cam, mirror) = water_scene();
        let shot = |live_ssr: bool| {
            let mut v = Views::new(&s, 1, (96, 96)).ok()?;
            if !v.r.hdr_available() {
                return None;
            }
            v.sky = Some(crate::style::SkyPreset::Noon);
            v.fx = live_fx(false, live_ssr);
            Some(moving_frames(&mut v, &cam, 6))
        };
        let (Some((plain, _)), Some((live, last))) = (shot(false), shot(true)) else {
            return gpu_skipped("no adapter or no HDR targets");
        };
        let c = last.view_proj(1.0) * mirror.extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize, ((0.5 - c.y / c.w * 0.5) * 96.0) as usize);
        let at = |i: &[u8]| {
            let k = (y * 96 + x) * 4;
            i32::from(i[k]) - i32::from(i[k + 2])
        };
        assert!(at(&live) > at(&plain) + 8, "water at ({x},{y}) mirrors the block: without {}, with {}", at(&plain), at(&live));
        // a frame that is not a swing from the one before has nothing to mirror: no ghost of another view
        let mut v = Views::new(&s, 1, (96, 96)).unwrap();
        v.sky = Some(crate::style::SkyPreset::Noon);
        v.fx = live_fx(false, true);
        let first = v.frame(std::slice::from_ref(&cam)).remove(0);
        let mut fresh = Views::new(&s, 1, (96, 96)).unwrap();
        fresh.sky = v.sky;
        fresh.fx = live_fx(false, false);
        assert!(diff(&first, &fresh.frame(std::slice::from_ref(&cam)).remove(0)) <= 2, "the first frame has no frame before it");
    }

    /// What a moving frame mirrors of the block is the block's colour times the factor water
    /// reflects the sky with: Schlick at the angle of the eye, no further share of sky mixed in.
    /// The tone curve is the identity below its shoulder, so decoded pixels are radiance.
    #[test]
    fn a_live_mirror_reflects_the_block_as_strongly_as_the_sky() {
        let (_, cam, mirror) = water_scene();
        let shot = |grey: u8| {
            let (s, _, _) = water_scene_with([grey; 3]);
            let mut v = Views::new(&s, 1, (96, 96)).ok()?;
            if !v.r.hdr_available() {
                return None;
            }
            v.sky = Some(crate::style::SkyPreset::Noon);
            v.fx = live_fx(false, true);
            Some(moving_frames(&mut v, &cam, 6))
        };
        let (Some((light, last)), Some((dark, _))) = (shot(200), shot(20)) else {
            return gpu_skipped("no adapter or no HDR targets");
        };
        // the mean of a 3 x 3 patch of one channel, linear
        let at = |img: &[u8], p: Vec3, ch: usize| {
            let c = last.view_proj(1.0) * p.extend(1.0);
            let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 96.0) as usize, ((0.5 - c.y / c.w * 0.5) * 96.0) as usize);
            let mut sum = 0.0;
            for (dx, dy) in (0..9).map(|k| (k % 3, k / 3)) {
                sum += srgb_to_linear(img[((y + dy - 1) * 96 + x + dx - 1) * 4 + ch]);
            }
            sum / 9.0
        };
        let eye = last.eye();
        let nv = f64::from((eye.z - mirror.z) / (mirror - eye).length());
        let factor = (0.04 + 0.96 * (1.0 - nv).powi(5)) * (1.0 - 0.08) * 0.6;
        let block = Vec3::new(mirror.x, mirror.y, -mirror.z);
        for ch in 0..3 {
            let got = (at(&light, mirror, ch) - at(&dark, mirror, ch)) / (at(&light, block, ch) - at(&dark, block, ch));
            assert!((got / factor - 1.0).abs() < 0.1, "channel {ch}: the block is mirrored with {got}, the sky with {factor}");
        }
    }

    /// Chunks that keep arriving do not switch the mirrors of a moving frame off and on.
    #[test]
    fn a_loading_model_keeps_the_live_mirrors() {
        let (s, cam, _) = water_scene();
        let shot = |live_ssr: bool, loading: bool| {
            let mut v = Views::new(&s, 1, (96, 96)).ok()?;
            if !v.r.hdr_available() {
                return None;
            }
            v.sky = Some(crate::style::SkyPreset::Noon);
            v.fx = live_fx(false, live_ssr);
            let mut img = vec![];
            for i in 0..6 {
                if loading {
                    v.r.chunks.count_upload();
                }
                img = v.frame(std::slice::from_ref(&swing(&cam, i))).remove(0);
            }
            Some(img)
        };
        let (Some(plain), Some(still), Some(loading)) = (shot(false, false), shot(true, false), shot(true, true)) else {
            return gpu_skipped("no adapter or no HDR targets");
        };
        assert!(diff(&plain, &still) > 8, "the mirrors show");
        assert!(diff(&still, &loading) <= 2, "the mirrors went out while chunks arrived");
    }

    /// The glow reaches a moving frame: lighter than without, and never darker.
    #[test]
    fn a_moving_frame_glows_around_the_sun_glint() {
        let (s, cam) = pane_scene();
        let shot = |bloom: bool| {
            let mut v = Views::new(&s, 1, (96, 96)).ok()?;
            if !v.r.hdr_available() {
                return None;
            }
            v.sky = Some(crate::style::SkyPreset::Noon);
            v.fx = live_fx(bloom, false);
            Some(moving_frames(&mut v, &cam, 4).0)
        };
        let (Some(off), Some(on)) = (shot(false), shot(true)) else {
            return gpu_skipped("no adapter or no HDR targets");
        };
        let lighter = off.chunks(4).zip(on.chunks(4)).filter(|(a, b)| (0..3).any(|c| b[c] > a[c])).count();
        let darker = off.chunks(4).zip(on.chunks(4)).filter(|(a, b)| (0..3).any(|c| b[c] + 1 < a[c])).count();
        assert!(lighter > 0, "the glint spreads light");
        assert_eq!(darker, 0, "light only: nothing gets darker");
    }

    /// Mean step and share of pixels that changed by more than a visible step.
    fn golden_diff(a: &[u8], b: &[u8]) -> (f32, f32) {
        let mean = a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(*y))).sum::<u32>() as f32 / a.len().max(1) as f32;
        let bad = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| diff(p, q) > 12).count() as f32 / (a.len() / 4).max(1) as f32;
        (mean, bad)
    }

    #[test]
    fn golden_diff_tolerates_rounding_and_sees_a_change() {
        let a = vec![100u8; 64 * 4];
        let mut b = a.clone();
        b.iter_mut().for_each(|v| *v += 2);
        assert!(golden_diff(&a, &b).0 <= 2.0 && golden_diff(&a, &b).1 == 0.0);
        let mut c = a.clone();
        c[..16 * 4].iter_mut().for_each(|v| *v = 200);
        let (mean, bad) = golden_diff(&a, &c);
        assert!(mean > 2.0 && bad > 0.01, "{mean} {bad}");
    }

    /// Compares `img` with `tests/golden/<name>.rgba` (96 x 96, RGBA). The references come from the
    /// software rasteriser of the checks, other adapters skip. `DDC_GOLDEN_UPDATE=1` writes them:
    /// branch-check with `bless` sets it and hands the files over in the artifact `bless`, they
    /// are looked at and committed. A missing one is reported past the output capture and on the
    /// run page, and fails with `DDC_GOLDEN_REQUIRE=1`.
    fn golden(name: &str, img: &[u8], class: crate::perf::GpuClass) {
        if !matches!(class, crate::perf::GpuClass::Cpu) {
            return eprintln!("golden {name} skipped on {class:?}: the files are from the software rasteriser");
        }
        let path = format!("{}/tests/golden/{name}.rgba", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("DDC_GOLDEN_UPDATE").is_some() {
            std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
            return std::fs::write(&path, img).unwrap();
        }
        let want = match std::fs::read(&path) {
            Ok(w) => w,
            Err(e) => return golden_missing(name, &e.to_string()),
        };
        assert_eq!(want.len(), img.len(), "{name}: size");
        let (mean, bad) = golden_diff(&want, img);
        assert!(mean <= 2.0 && bad <= 0.01, "{name}: mean step {mean:.2}, {:.2}% of pixels over 12", bad * 100.0);
    }

    /// The picture was compared with nothing: say so where a green test still shows it.
    fn golden_missing(name: &str, why: &str) {
        use std::io::Write;
        let text = format!("GOLDEN MISSING: {name} was compared with nothing ({why}); run branch-check with bless and commit the file\n");
        // not eprintln!: the test harness swallows that of a passing test
        let _ = std::io::stderr().write_all(text.as_bytes());
        if let Some(page) = std::env::var_os("GITHUB_STEP_SUMMARY") {
            let _ = std::fs::OpenOptions::new().append(true).create(true).open(page).and_then(|mut f| f.write_all(text.as_bytes()));
        }
        assert!(std::env::var_os("DDC_GOLDEN_REQUIRE").is_none(), "{text}");
    }

    #[test]
    fn golden_live_glow_and_live_mirror() {
        for (name, scene, live) in [
            ("live_glow", pane_scene(), live_fx(true, false)),
            ("live_mirror", { let (s, c, _) = water_scene(); (s, c) }, live_fx(false, true)),
        ] {
            let (s, cam) = scene;
            let Ok(mut v) = Views::new(&s, 1, (96, 96)) else { return gpu_skipped("no picture") };
            if !v.r.hdr_available() {
                return gpu_skipped("the adapter refuses HDR targets");
            }
            v.sky = Some(crate::style::SkyPreset::Noon);
            v.fx = live;
            let img = moving_frames(&mut v, &cam, 6).0;
            golden(name, &img, v.class);
        }
    }
}
