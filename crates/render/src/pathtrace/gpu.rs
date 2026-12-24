// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GPU driver of the path tracer: one compute pass per frame over a band of rows (sized by
//! `Pacer` so the UI keeps its frame rate), accumulation, resolve to RGBA8, cancel.

use super::{Frame, Pacer, PtScene};
use wgpu::util::DeviceExt;

/// Why the path tracer cannot run on this adapter (shown instead of the button's action).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// WebGL2 and some old drivers: no compute shaders.
    NoCompute,
    /// Fewer than 6 storage buffers per compute stage.
    FewStorageBuffers,
}

impl Unsupported {
    /// English fallback text; the UI shows its own translated string by this key.
    pub fn key(self) -> &'static str {
        match self {
            Unsupported::NoCompute => "pathtrace.unsupported_compute",
            Unsupported::FewStorageBuffers => "pathtrace.unsupported_limits",
        }
    }
    pub fn english(self) -> &'static str {
        match self {
            Unsupported::NoCompute => "Beautiful shot needs WebGPU or a desktop graphics driver with compute shaders. This browser runs the viewer on WebGL.",
            Unsupported::FewStorageBuffers => "Beautiful shot needs a graphics adapter with at least 6 storage buffers per shader.",
        }
    }
}

pub fn support(adapter: &wgpu::Adapter) -> Result<(), Unsupported> {
    if !adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
        return Err(Unsupported::NoCompute);
    }
    support_limits(&adapter.limits())
}

/// The same check from a device's limits (WebGL2 devices have no compute at all).
pub fn support_limits(limits: &wgpu::Limits) -> Result<(), Unsupported> {
    if limits.max_compute_workgroups_per_dimension == 0 {
        return Err(Unsupported::NoCompute);
    }
    if limits.max_storage_buffers_per_shader_stage < 6 {
        return Err(Unsupported::FewStorageBuffers);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    Cancelled,
}

pub struct Tracer {
    trace: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    uni: wgpu::Buffer,
    accum: wgpu::Buffer,
    out: wgpu::Buffer,
    frame: Frame,
    pub pacer: Pacer,
    target_spp: u32,
    state: State,
}

fn storage(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    // an empty binding is invalid: keep one zeroed element
    let pad = [0u8; 48];
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: if bytes.is_empty() { &pad } else { bytes },
        usage: wgpu::BufferUsages::STORAGE,
    })
}

impl Tracer {
    /// Uploads the scene; fails (with a message) when a buffer exceeds the device's limits.
    pub fn new(device: &wgpu::Device, sc: &PtScene, mut frame: Frame, target_spp: u32) -> Result<Tracer, String> {
        let lim = device.limits();
        let px = u64::from(frame.width) * u64::from(frame.height);
        let need = [
            ("triangles", (sc.tris.len() * 48) as u64),
            ("tree", (sc.nodes.len() * 32) as u64),
            ("accumulator", px * 16),
        ];
        for (what, b) in need {
            if b > u64::from(lim.max_storage_buffer_binding_size) || b > lim.max_buffer_size {
                return Err(format!("{what}: {b} bytes is over this adapter's limit"));
            }
        }
        if frame.width == 0 || frame.height == 0 {
            return Err("empty image".into());
        }
        frame.nodes = sc.nodes.len() as u32;
        frame.sample = 0;
        frame.row0 = 0;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pathtrace"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../pathtrace.wgsl").into()),
        });
        let uni = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("pathtrace frame"),
            contents: bytemuck::bytes_of(&frame),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let tris = storage(device, "pathtrace tris", bytemuck::cast_slice(&sc.tris));
        let nodes = storage(device, "pathtrace nodes", bytemuck::cast_slice(&sc.nodes));
        let mats = storage(device, "pathtrace mats", bytemuck::cast_slice(&sc.mats));
        let accum = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace accum"),
            size: px * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace out"),
            size: u64::from(frame.stride) * u64::from(frame.height) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        // explicit layout: one bind group serves both entry points, and each uses only part of it
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pathtrace"),
            entries: &(0..6)
                .map(|i| wgpu::BindGroupLayoutEntry {
                    binding: i,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: match i {
                            0 => wgpu::BufferBindingType::Uniform,
                            1..=3 => wgpu::BufferBindingType::Storage { read_only: true },
                            _ => wgpu::BufferBindingType::Storage { read_only: false },
                        },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                })
                .collect::<Vec<_>>(),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pathtrace"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipe = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (trace, resolve) = (pipe("trace"), pipe("resolve"));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pathtrace"),
            layout: &layout,
            entries: &[&uni, &tris, &nodes, &mats, &accum, &out]
                .iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
                .collect::<Vec<_>>(),
        });
        Ok(Tracer {
            trace,
            resolve,
            group,
            uni,
            accum,
            out,
            pacer: Pacer::new(frame.height),
            frame,
            target_spp: target_spp.max(1),
            state: State::Running,
        })
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Complete samples per pixel so far, and the goal.
    pub fn progress(&self) -> (u32, u32) {
        (self.frame.sample, self.target_spp)
    }

    /// Stops at once: no further pass is encoded; the last resolved picture stays valid.
    pub fn cancel(&mut self) {
        if self.state == State::Running {
            self.state = State::Cancelled;
        }
    }

    /// Encodes one band of rows (one sample each) and the resolve. Submit the encoder before the
    /// next call: the band is written into the frame uniform by `queue.write_buffer`.
    /// Returns false when nothing was encoded (done or cancelled).
    pub fn step(&mut self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder) -> bool {
        if self.state != State::Running {
            return false;
        }
        let f = &mut self.frame;
        f.rows = self.pacer.rows.min(f.height - f.row0);
        queue.write_buffer(&self.uni, 0, bytemuck::bytes_of(&*f));
        {
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("pathtrace"), timestamp_writes: None });
            p.set_bind_group(0, &self.group, &[]);
            p.set_pipeline(&self.trace);
            p.dispatch_workgroups(f.width.div_ceil(8), f.rows.div_ceil(8), 1);
            p.set_pipeline(&self.resolve);
            p.dispatch_workgroups(f.width.div_ceil(8), f.height.div_ceil(8), 1);
        }
        f.row0 += f.rows;
        if f.row0 >= f.height {
            f.row0 = 0;
            f.sample += 1;
            if f.sample >= self.target_spp {
                self.state = State::Done;
            }
        }
        true
    }

    /// Tone-mapped RGBA8 rows, `stride` pixels apart (256-byte aligned for texture copies).
    pub fn out_buffer(&self) -> (&wgpu::Buffer, u32) {
        (&self.out, self.frame.stride)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read(device: &wgpu::Device, queue: &wgpu::Queue, src: &wgpu::Buffer) -> Vec<u8> {
        let size = src.size();
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pathtrace read"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(src, 0, &dst, 0, size);
        queue.submit([enc.finish()]);
        let slice = dst.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::Wait);
        let v = slice.get_mapped_range().to_vec();
        dst.unmap();
        v
    }

    /// Linear mean radiance per pixel (tests, export of HDR later). Native only: blocks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_linear(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<[f32; 3]> {
        let raw = Self::read(device, queue, &self.accum);
        bytemuck::cast_slice::<u8, [f32; 4]>(&raw).iter().map(|a| { let w = a[3].max(1.0); [a[0] / w, a[1] / w, a[2] / w] }).collect()
    }

    /// Tight RGBA8 image, `width * height * 4` bytes. Native only: blocks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_rgba(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
        let raw = Self::read(device, queue, &self.out);
        let (w, s) = (self.frame.width as usize * 4, self.frame.stride as usize * 4);
        raw.chunks(s).take(self.frame.height as usize).flat_map(|r| r[..w].to_vec()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pathtrace::tests::{assert_same_picture, tilted_scene, tiny_scene, FAR};
    use crate::pathtrace::render_cpu;
    use glam::Vec3;

    /// The hold is taken before the device is opened and stands first, so it is dropped last.
    fn device() -> (Option<crate::soft_device::Hold>, wgpu::Device, wgpu::Queue, wgpu::Adapter) {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
            flags: wgpu::InstanceFlags::empty(),
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
        let soft = crate::soft_device::hold(&adapter.get_info());
        let (d, q) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
        (soft, d, q, adapter)
    }

    fn run(spp: u32) -> (Vec<[f32; 3]>, Vec<u8>, f64) {
        let (sc, f) = tiny_scene();
        run_scene(&sc, f, spp)
    }

    fn run_scene(sc: &PtScene, f: Frame, spp: u32) -> (Vec<[f32; 3]>, Vec<u8>, f64) {
        let (_soft, device, queue, adapter) = device();
        assert_eq!(support(&adapter), Ok(()));
        let mut t = Tracer::new(&device, sc, f, spp).unwrap();
        let t0 = web_time::Instant::now();
        let mut passes = 0;
        loop {
            let mut enc = device.create_command_encoder(&Default::default());
            if !t.step(&queue, &mut enc) {
                break;
            }
            queue.submit([enc.finish()]);
            passes += 1;
            assert!(passes < 100_000);
        }
        let _ = device.poll(wgpu::PollType::Wait);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        assert_eq!(t.progress(), (spp, spp));
        (t.read_linear(&device, &queue), t.read_rgba(&device, &queue), ms)
    }

    /// Converged GPU image vs the CPU reference (same algorithm, same seed): the image means agree
    /// within 2 % and the per-pixel mean error stays under 6 % of the image mean.
    #[test]
    fn gpu_converges_to_the_cpu_reference() {
        let (sc, f) = tiny_scene();
        let cpu = render_cpu(&sc, &f, 64);
        let (gpu, rgba, ms) = run(64);
        println!("pathtrace 48x32x64spp: {ms:.1} ms");
        assert_eq!(rgba.len(), 48 * 32 * 4);
        let lum = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let mc: f32 = cpu.iter().map(|v| lum(&v.to_array())).sum::<f32>() / cpu.len() as f32;
        let mg: f32 = gpu.iter().map(lum).sum::<f32>() / gpu.len() as f32;
        assert!(mc > 0.05, "reference too dark: {mc}");
        assert!((mg - mc).abs() < 0.02 * mc, "means gpu {mg} cpu {mc}");
        let err: f32 = cpu.iter().zip(&gpu).map(|(c, g)| (lum(&c.to_array()) - lum(g)).abs()).sum::<f32>() / cpu.len() as f32;
        assert!(err < 0.06 * mc, "pixel error {err} vs mean {mc}");
    }

    #[test]
    fn gpu_scene_far_from_the_origin_is_the_same_picture() {
        let shot = |at| {
            let (sc, f) = tilted_scene(at);
            run_scene(&sc, f, 16).0.into_iter().map(Vec3::from).collect::<Vec<_>>()
        };
        let near = shot(Vec3::ZERO);
        for at in FAR {
            assert_same_picture(&near, &shot(at), &format!("gpu at {at}"));
        }
    }

    #[test]
    fn gpu_same_seed_is_bit_identical() {
        let (a, ra, _) = run(4);
        let (b, rb, _) = run(4);
        assert_eq!(a, b);
        assert_eq!(ra, rb);
    }

    /// The still frames the model where the normal view draws it, in perspective and parallel.
    /// The control: the same measure turns red for a still with another lens or aimed beside.
    #[test]
    fn framing_matches_the_normal_view() {
        use crate::headless::{render_rgba, Look};
        use crate::pathtrace::PtCamera;
        // the box in category 1, which a view can hide (category 0 is always drawn)
        let mut scene = crate::pathtrace::tests::tiny_model();
        let marked: Vec<_> = scene.meshes.iter().map(|m| crate::scene::SceneMesh { tag: m.tag | 1 << 24, ..(**m).clone() }).collect();
        scene = crate::Scene::new(marked);
        let sc = PtScene::build(&scene).unwrap();
        for ortho in [false, true] {
            let cam = crate::OrbitCamera { target: Vec3::new(0.0, 0.0, 0.3), distance: 4.0, scene_radius: 4.0, ortho, ..Default::default() };
            let (w, h) = (96u32, 64u32);
            // no ground and no shadow on it: only the model differs from the empty picture
            let look = Look { quality: crate::Quality::Off, ..Look::default() };
            let full = render_rgba(&scene, &cam, (w, h), &look).unwrap();
            // the same view with the box hidden: the grid and the axes are in both
            let mut hidden = [1.0; 16];
            hidden[1] = 0.0;
            let none = render_rgba(&scene, &cam, (w, h), &Look { cats: Some(hidden), ..look }).unwrap();
            // model pixels of both pictures, and of either
            let agree = |pt: &PtCamera| {
                let f = Frame::new(pt, w, h, 1, crate::pathtrace::Sky::uniform(1.0));
                let (mut both, mut either) = (0, 0);
                for y in 0..h {
                    for x in 0..w {
                        let sx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
                        let sy = 1.0 - (y as f32 + 0.5) / h as f32 * 2.0;
                        let (o, d) = f.ray(sx, sy);
                        let traced = sc.closest(o, d, f32::INFINITY).is_some();
                        let i = (y * w + x) as usize * 4;
                        let drawn = full.rgba[i..i + 3] != none.rgba[i..i + 3];
                        both += usize::from(traced && drawn);
                        either += usize::from(traced || drawn);
                    }
                }
                (both, either)
            };
            let right = PtCamera::from_orbit(&cam);
            let (both, either) = agree(&right);
            assert!(either > 100, "ortho {ortho}: only {either} model pixels");
            assert!(both * 100 > either * 80, "ortho {ortho}: {both} of {either} model pixels agree");
            let side = (right.target - right.eye).cross(right.up).normalize() * 0.5;
            let wrong = [
                ("lens", PtCamera { fov_y: right.fov_y * 1.3, parallel: right.parallel * 1.3, ..right }),
                ("aim", PtCamera { eye: right.eye + side, target: right.target + side, ..right }),
            ];
            for (name, pt) in wrong {
                let (both, either) = agree(&pt);
                let _ = std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("CONTROL {name}, ortho {ortho}: {both} of {either}\n"));
                assert!(both * 100 <= either * 80, "ortho {ortho}: a wrong {name} still passes, {both} of {either}");
            }
        }
    }

    /// Normal view against the still, with and without a section box; the four pictures go to
    /// the temp folder `ddc_still_pairs` and, hex, to the output.
    #[test]
    fn section_fills_show_as_in_the_normal_view() {
        use crate::headless::{render_rgba, Look};
        use crate::pathtrace::{Cut, PtCamera};
        let (w, h) = (240u32, 160u32);
        let cam = crate::OrbitCamera { target: Vec3::new(0.0, 0.0, 1.2), distance: 13.0, pitch: 0.75, scene_radius: 6.0, ..Default::default() };
        let boxed = [-6.0, -6.0, -1.0, 6.0, 6.0, 1.4];
        let fill = [180u8, 90, 60];
        let dir = std::env::temp_dir().join("ddc_still_pairs");
        std::fs::create_dir_all(&dir).unwrap();
        let mut inside = crate::OrbitCamera { target: Vec3::new(0.0, 0.0, 1.3), distance: 1.3, pitch: 0.05, scene_radius: 6.0, ..Default::default() };
        let quarter = std::f32::consts::FRAC_PI_2;
        inside.yaw = (0..4).map(|k| k as f32 * quarter).max_by(|a, b| {
            let y = |yaw| crate::OrbitCamera { yaw, ..inside.clone() }.eye().y;
            y(*a).total_cmp(&y(*b))
        }).unwrap();
        let outside = cam.clone();
        for (view, cut, night) in [("whole", false, false), ("cut", true, false), ("inside", false, false), ("night", false, true), ("low", false, false), ("far", false, false)] {
            let cam = match view {
                "inside" => inside.clone(),
                "low" => crate::OrbitCamera { pitch: 0.1, ..outside.clone() },
                "far" => crate::OrbitCamera { pitch: 0.2, distance: 60.0, ..outside.clone() },
                _ => outside.clone(),
            };
            let sun = night.then_some(crate::sun::SunAt { latitude: 48.0, day: 172, hour: 0.5 });
            let mut meshes = crate::pathtrace::tests::house(cut.then_some((boxed[5], crate::style::cap_tag(fill))));
            meshes.remove(0); // the house's own ground: the ground of the view is under test
            let scene = crate::Scene::new(meshes);
            let clip = cut.then_some(boxed);
            let look = Look { clip, sun, ..Look::default() };
            let normal = render_rgba(&scene, &cam, (w, h), &look).unwrap().rgba;
            let u = crate::FrameUniforms::new(&cam, w as f32 / h as f32, None)
                .with_clip(clip.map(|b| crate::Aabb { min: Vec3::new(b[0], b[1], b[2]), max: Vec3::new(b[3], b[4], b[5]) }));
            let u = match sun { Some(at) => u.with_sun(at), None => u };
            let sc = PtScene::build_cut(&scene, Some(Cut::of(&u).with_ground(&scene, &u))).unwrap();
            let l = Vec3::new(u.light_dir[0], u.light_dir[1], u.light_dir[2]);
            let mut sky = crate::pathtrace::Sky::clear(if night { Vec3::Z } else { -l });
            if night {
                (sky.sun, sky.glow, sky.sky) = (0.0, 0.0, sky.sky * 0.15);
            }
            let mut f = Frame::new(&PtCamera::from_orbit(&cam), w, h, 1, sky);
            f.exposure *= crate::pathtrace::auto_gain(&sc, &f);
            { use std::io::Write; let _ = writeln!(std::io::stdout(), "\nGAIN {view} {}", f.exposure); }
            let fine = run_scene(&sc, f, 96).1;
            for (name, p) in [("normal", &normal), ("fine", &fine)] {
                let name = format!("{name}_{view}");
                std::fs::write(dir.join(format!("{name}_{w}x{h}.rgba")), p).unwrap();
                let hex: String = p.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).map(|b| format!("{b:02x}")).collect();
                // written past the test capture, so that a full run shows it too
                use std::io::Write;
                let _ = writeln!(std::io::stdout(), "\nPICTURE {name} {w}x{h} {hex}");
            }
            if cut {
                let near = |p: &[u8]| p.chunks(4).filter(|c| (0..3).all(|i| c[i].abs_diff(fill[i]) < 24)).count();
                let (a, b) = (near(&normal), near(&fine));
                assert!(a > 200, "the normal view shows {a} fill pixels");
                assert!(b * 10 > a * 7, "the still shows {b} fill pixels, the view {a}");
            }
        }
    }

    #[test]
    fn cancel_stops_encoding_at_once() {
        let (_soft, device, queue, _adapter) = device();
        let (sc, f) = tiny_scene();
        let mut t = Tracer::new(&device, &sc, f, 1000).unwrap();
        let mut enc = device.create_command_encoder(&Default::default());
        assert!(t.step(&queue, &mut enc));
        queue.submit([enc.finish()]);
        t.cancel();
        let mut enc = device.create_command_encoder(&Default::default());
        assert!(!t.step(&queue, &mut enc));
        assert_eq!(t.state(), State::Cancelled);
        assert_eq!(t.progress().0, 0);
    }
}
