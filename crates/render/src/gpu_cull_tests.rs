// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

const W: u32 = 128;
const H: u32 = 96;
const WALL_ID: u32 = 5000;
const PEEK: usize = 1000;

fn bx(min: Vec3, max: Vec3) -> Aabb {
    Aabb { min, max }
}

fn unit() -> Aabb {
    bx(Vec3::ZERO, Vec3::ONE)
}

/// Placement of the unit cube onto `b`, the id in the w of the first column (as the row layout).
fn row_of(b: &Aabb, id: u32) -> Mat4 {
    let mut m = Mat4::from_translation(b.min) * Mat4::from_scale(b.max - b.min);
    m.x_axis.w = id as f32;
    m
}

/// A wall across the view, 1000 boxes behind it and one box (index 1000) half out past its edge.
fn wall_scene() -> (Aabb, Vec<Aabb>) {
    let wall = bx(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.3, 6.0));
    let mut boxes = vec![];
    for i in 0..10 {
        for j in 0..10 {
            for k in 0..10 {
                let at = Vec3::new(-8.0 + i as f32 * 1.6, 2.0 + j as f32 * 3.6, 0.2 + k as f32 * 0.45);
                boxes.push(bx(at, at + Vec3::new(0.8, 0.8, 0.3)));
            }
        }
    }
    boxes.push(bx(Vec3::new(9.5, 1.0, 0.0), Vec3::new(11.0, 2.0, 1.0)));
    (wall, boxes)
}

fn camera(eye: Vec3) -> Mat4 {
    let proj = Mat4::perspective_infinite_reverse_rh(50f32.to_radians(), W as f32 / H as f32, 0.1);
    proj * Mat4::look_at_rh(eye, Vec3::new(eye.x, 10.0, 1.5), Vec3::Z)
}

const FRONT: Vec3 = Vec3::new(0.0, -20.0, 1.5);
const SIDE: Vec3 = Vec3::new(14.0, -6.0, 1.5);

/// Reference rasteriser: boxes as 12 triangles, reversed depth (greater wins), pixel centres.
/// Returns (depth, id + 1 per pixel, 0 where empty).
fn raster(vp: &Mat4, boxes: &[(Aabb, u32)]) -> (Vec<f32>, Vec<u32>) {
    let mut depth = vec![0.0f32; (W * H) as usize];
    let mut ids = vec![0u32; (W * H) as usize];
    const FACES: [[usize; 4]; 6] = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
    for (b, id) in boxes {
        let corners: Vec<Option<Vec3>> = (0..8)
            .map(|k| {
                let p = Vec3::new(
                    if k & 1 == 0 { b.min.x } else { b.max.x },
                    if k & 2 == 0 { b.min.y } else { b.max.y },
                    if k & 4 == 0 { b.min.z } else { b.max.z },
                );
                let c = *vp * p.extend(1.0);
                (c.w > 1e-5).then(|| {
                    let n = c.truncate() / c.w;
                    Vec3::new((n.x * 0.5 + 0.5) * W as f32, (0.5 - n.y * 0.5) * H as f32, n.z)
                })
            })
            .collect();
        for f in FACES {
            for t in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
                let (Some(a), Some(b2), Some(c)) = (corners[t[0]], corners[t[1]], corners[t[2]]) else {
                    continue;
                };
                let area = (b2.x - a.x) * (c.y - a.y) - (b2.y - a.y) * (c.x - a.x);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = a.x.min(b2.x).min(c.x).floor().max(0.0) as u32;
                let x1 = (a.x.max(b2.x).max(c.x).ceil() as u32).min(W);
                let y0 = a.y.min(b2.y).min(c.y).floor().max(0.0) as u32;
                let y1 = (a.y.max(b2.y).max(c.y).ceil() as u32).min(H);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let w0 = ((b2.x - px) * (c.y - py) - (b2.y - py) * (c.x - px)) / area;
                        let w1 = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let z = w0 * a.z + w1 * b2.z + w2 * c.z;
                        let k = (y * W + x) as usize;
                        if z > depth[k] {
                            depth[k] = z;
                            ids[k] = id + 1;
                        }
                    }
                }
            }
        }
    }
    (depth, ids)
}

#[test]
fn culling_shaders_validate() {
    for (name, src) in [("gpu_cull", include_str!("gpu_cull.wgsl")), ("gpu_cull_hiz", include_str!("gpu_cull_hiz.wgsl"))] {
        let m = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
        // no optional capability: the passes must run on plain WebGPU
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&m)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}

#[test]
fn planes_keep_what_is_inside_and_drop_what_is_behind_or_aside() {
    let vp = camera(FRONT);
    let pl = planes(&vp);
    let inside = bx(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
    let behind = bx(Vec3::new(-1.0, -40.0, 0.0), Vec3::new(1.0, -30.0, 1.0));
    let aside = bx(Vec3::new(200.0, 0.0, 0.0), Vec3::new(201.0, 1.0, 1.0));
    // a box crossing the edge of the view stays
    let edge = bx(Vec3::new(-100.0, 10.0, 0.0), Vec3::new(0.0, 11.0, 1.0));
    let out = |b: &Aabb| {
        let (c, e) = world_box(&unit(), &row_of(b, 0));
        box_outside(&pl, c, e)
    };
    assert!(!out(&inside));
    assert!(out(&behind));
    assert!(out(&aside));
    assert!(!out(&edge));
}

#[test]
fn world_box_of_a_turned_placement_holds_every_corner() {
    let m = Mat4::from_rotation_z(0.7) * Mat4::from_scale(Vec3::new(3.0, 0.5, 2.0)) * Mat4::from_translation(Vec3::new(1.0, -2.0, 0.5));
    let local = bx(Vec3::new(-1.0, 0.0, 2.0), Vec3::new(4.0, 1.0, 3.0));
    let (c, e) = world_box(&local, &m);
    for k in 0..8 {
        let p = Vec3::new(
            if k & 1 == 0 { local.min.x } else { local.max.x },
            if k & 2 == 0 { local.min.y } else { local.max.y },
            if k & 4 == 0 { local.min.z } else { local.max.z },
        );
        let w = m.transform_point3(p);
        assert!(((w - c).abs() - e).max_element() < 1e-4, "corner {w} outside {c} ± {e}");
    }
}

#[test]
fn pyramid_never_reports_more_than_the_depth_under_the_rectangle() {
    // odd sizes: parents of the last row and column cover a single child
    for (w, h) in [(37u32, 23u32), (64, 64), (1, 9), (130, 1)] {
        let depth: Vec<f32> = (0..w * h).map(|i| (i.wrapping_mul(2_654_435_761) % 1000) as f32 / 1000.0).collect();
        let p = HizPyramid::from_depth(w, h, &depth);
        assert_eq!(p.levels.last().map(|l| (l.0, l.1)), Some((1, 1)));
        for (x0, y0, x1, y1) in [(0, 0, w - 1, h - 1), (w / 3, h / 4, w / 2, h / 2), (w - 1, h - 1, w - 1, h - 1), (1.min(w - 1), 0, (w - 1).min(6), (h - 1).min(5))] {
            let truth = (y0..=y1)
                .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
                .map(|(x, y)| depth[(y * w + x) as usize])
                .fold(1.0f32, f32::min);
            // just in front of the nearest pixel's farthest value: never hidden
            let r = Rect { x0, y0, x1, y1, zmax: truth + 1e-6 };
            assert!(!p.occluded(&r), "{w}x{h} {x0},{y0}-{x1},{y1}");
        }
    }
}

/// The pyramid texture's own mip chain (halved, rounded down) has room for every level.
#[test]
fn pyramid_texture_holds_every_rounded_up_level() {
    for size in [(1u32, 1u32), (128, 96), (80, 112), (200, 120), (1366, 768), (3840, 2160), (1, 9), (130, 1)] {
        let (need, tex) = (level_sizes(size), texture_sizes(size));
        assert_eq!(need.len(), tex.len(), "{size:?}");
        let max_mips = 32 - tex[0].0.max(tex[0].1).leading_zeros();
        assert!(need.len() as u32 <= max_mips, "{size:?}: {} levels, {max_mips} allowed", need.len());
        for (l, (n, t)) in need.iter().zip(&tex).enumerate() {
            assert_eq!(*t, ((tex[0].0 >> l).max(1), (tex[0].1 >> l).max(1)), "{size:?} level {l}");
            assert!(t.0 >= n.0 && t.1 >= n.1, "{size:?} level {l}: {t:?} under {n:?}");
        }
    }
}

#[test]
fn webgl_path_keeps_only_boxes_in_the_frustum() {
    let vp = camera(FRONT);
    let (_, boxes) = wall_scene();
    let mut rows: Vec<Mat4> = boxes.iter().enumerate().map(|(i, b)| row_of(b, i as u32)).collect();
    rows.push(row_of(&bx(Vec3::new(-1.0, -60.0, 0.0), Vec3::new(1.0, -59.0, 1.0)), 9999));
    let mut keep = vec![];
    cpu_cull(&planes(&vp), &unit(), &rows, &mut keep);
    assert!(!keep.contains(&(rows.len() as u32 - 1)), "the box behind the camera stays");
    assert!(keep.contains(&(PEEK as u32)));
    // the same answer as the per-box screen test
    for (i, b) in boxes.iter().enumerate() {
        let (c, e) = world_box(&unit(), &row_of(b, 0));
        assert_eq!(keep.contains(&(i as u32)), !box_outside(&planes(&vp), c, e));
    }
}

/// The two-pass model on the CPU reference rasteriser: (drawn boxes, ids image, reference ids image).
fn cpu_frame(tp: &mut TwoPass, wall: &Aabb, boxes: &[Aabb], vp: &Mat4) -> (Vec<usize>, Vec<u32>, Vec<u32>) {
    let mut all: Vec<Aabb> = vec![*wall];
    all.extend_from_slice(boxes);
    let rows: Vec<Mat4> = all.iter().map(|b| row_of(b, 0)).collect();
    let tagged = |list: &[usize]| -> Vec<(Aabb, u32)> {
        list.iter().map(|&i| (all[i], if i == 0 { WALL_ID } else { i as u32 - 1 })).collect()
    };
    let (early, late) = tp.frame(&unit(), &rows, vp, (W, H), true, |e| raster(vp, &tagged(e)).0);
    let drawn: Vec<usize> = early.iter().chain(&late).copied().collect();
    let (_, img) = raster(vp, &tagged(&drawn));
    let (_, truth) = raster(vp, &tagged(&(0..all.len()).collect::<Vec<_>>()));
    (drawn, img, truth)
}

#[test]
fn wall_hides_most_boxes_the_peeking_one_stays_and_the_image_is_the_same() {
    let (wall, boxes) = wall_scene();
    let mut tp = TwoPass::default();
    let front = camera(FRONT);
    let (first, img, truth) = cpu_frame(&mut tp, &wall, &boxes, &front);
    assert_eq!(img, truth);
    assert!(first.len() > 1000, "a new group draws all once: {}", first.len());
    let (drawn, img, truth) = cpu_frame(&mut tp, &wall, &boxes, &front);
    assert_eq!(img, truth, "culled image differs");
    let hidden_boxes = drawn.iter().filter(|&&i| i >= 1 && i <= 1000).count();
    assert!(hidden_boxes <= 200, "drawn {hidden_boxes} of 1000 boxes behind the wall");
    assert!(drawn.contains(&(PEEK + 1)), "the peeking box is lost");
    assert!(truth.contains(&(PEEK as u32 + 1)), "the peeking box is not on screen at all");
    // the camera steps aside: what was hidden shows in the same frame (late pass)
    let side = camera(SIDE);
    let (_, img, truth) = cpu_frame(&mut tp, &wall, &boxes, &side);
    assert_eq!(img, truth, "one-frame latency: a revealed box missing");
    let shown = truth.iter().filter(|&&v| v >= 1 && v <= 1000).count();
    assert!(shown > 0, "the side view shows boxes");
}

/// What the two passes draw holds every placement the plain frame shows, over a run of cameras
/// (perspective, orthographic, inside the boxes) that keeps the visibility of the frame before.
#[test]
fn many_cameras_and_orthographic_views_lose_no_placement() {
    let (wall, mut all) = wall_scene();
    all.insert(0, wall);
    let rows: Vec<Mat4> = all.iter().map(|b| row_of(b, 0)).collect();
    let tagged = |list: &[usize]| -> Vec<(Aabb, u32)> { list.iter().map(|&i| (all[i], i as u32)).collect() };
    let every: Vec<usize> = (0..all.len()).collect();
    let (mut tp, mut left_out) = (TwoPass::default(), 0usize);
    for k in 0..60u32 {
        let at = Vec3::new(0.0, [0.0, 12.0, 25.0][k as usize % 3], 2.0);
        let (yaw, pitch) = (k as f32 * 0.41, [0.0, 0.4, 1.3, -0.3][k as usize % 4]);
        let far = [3.0, 18.0, 40.0][(k / 3) as usize % 3];
        let eye = at + far * Vec3::new(yaw.cos() * f32::cos(pitch), yaw.sin() * f32::cos(pitch), f32::sin(pitch));
        let aspect = W as f32 / H as f32;
        let proj = if k % 5 >= 3 {
            let h = far * 0.5;
            Mat4::orthographic_rh(-h * aspect, h * aspect, -h, h, 400.0, -100.0)
        } else {
            Mat4::perspective_infinite_reverse_rh(50f32.to_radians(), aspect, 0.1)
        };
        let vp = proj * Mat4::look_at_rh(eye, at, Vec3::Z);
        for frame in 0..2 {
            let (early, late) = tp.frame(&unit(), &rows, &vp, (W, H), true, |e| raster(&vp, &tagged(e)).0);
            let mut drawn: Vec<usize> = early.iter().chain(&late).copied().collect();
            drawn.sort_unstable();
            let truth = raster(&vp, &tagged(&every)).1;
            assert_eq!(raster(&vp, &tagged(&drawn)).1, truth, "camera {k}, frame {frame}");
            left_out += all.len() - drawn.len();
        }
    }
    assert!(left_out > 5000, "the run culls something: {left_out}");
}

/// Faces in one plane and boxes on a frustum side within f32 rounding are kept.
#[test]
fn rounding_never_culls() {
    let depth = vec![0.5f32 * (1.0 + 2.0e-6); (W * H) as usize];
    let pyr = HizPyramid::from_depth(W, H, &depth);
    let r = Rect { x0: 4, y0: 4, x1: 20, y1: 12, zmax: 0.5 };
    assert!(!pyr.occluded(&r), "a face in the occluder's plane");
    assert!(pyr.occluded(&Rect { zmax: 0.49, ..r }));
    // a side plane x >= 1e6 m: a box 0.2 m short of it is inside f32 noise, one 10 m short is not
    let mut sides = [Vec4::ZERO; 6];
    sides[0] = Vec4::new(1.0, 0.0, 0.0, -1.0e6);
    let e = Vec3::splat(0.1);
    assert!(!box_outside(&sides, Vec3::new(1.0e6 - 0.3, 0.0, 0.0), e));
    assert!(box_outside(&sides, Vec3::new(1.0e6 - 10.0, 0.0, 0.0), e));
}

#[cfg(feature = "gpu")]
mod gpu_tests {
    use super::*;

    #[test]
    fn path_follows_the_device() {
        use wgpu::{DownlevelFlags as D, Features as F};
        let both = D::COMPUTE_SHADERS | D::INDIRECT_EXECUTION;
        assert_eq!(path_for(F::MULTI_DRAW_INDIRECT, both), CullPath::MultiIndirect);
        assert_eq!(path_for(F::empty(), both), CullPath::Indirect);
        // WebGL2: no compute
        assert_eq!(path_for(F::empty(), D::INDIRECT_EXECUTION), CullPath::Cpu);
        assert_eq!(path_for(F::MULTI_DRAW_INDIRECT, D::COMPUTE_SHADERS), CullPath::Cpu);
    }

    /// GL is opened with the WebGL2 limits although its adapter has compute: no storage buffers there.
    #[test]
    fn a_device_opened_with_small_limits_takes_the_cpu_path() {
        assert!(fits(&wgpu::Limits::default()));
        assert!(!fits(&wgpu::Limits::downlevel_webgl2_defaults()));
        assert!(!fits(&wgpu::Limits { max_storage_buffers_per_shader_stage: 5, ..Default::default() }));
        assert!(!fits(&wgpu::Limits { max_storage_textures_per_shader_stage: 0, ..Default::default() }));
        let small = pollster::block_on(async {
            let _creating = crate::test_env::one_device_at_a_time();
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
                flags: wgpu::InstanceFlags::empty(),
                ..Default::default()
            });
            let adapter = instance.request_adapter(&Default::default()).await.ok()?;
            let soft = crate::soft_device::hold(&adapter.get_info());
            let required_limits = wgpu::Limits::downlevel_webgl2_defaults();
            let d = adapter.request_device(&wgpu::DeviceDescriptor { required_limits, ..Default::default() }).await.ok()?;
            Some((soft, d))
        });
        // the hold goes after the device
        let Some((_soft, (device, _queue))) = small else {
            return eprintln!("gpu cull skipped: no adapter");
        };
        assert!(GpuCull::new(&device, wgpu::DownlevelFlags::all()).is_none(), "the flags alone chose the GPU path");
    }

    #[test]
    fn requested_features_are_only_what_the_adapter_grants() {
        use wgpu::{DownlevelFlags as D, Features as F};
        let both = D::COMPUTE_SHADERS | D::INDIRECT_EXECUTION;
        // an adapter without multi-draw: nothing extra is required, the single indirect path follows
        assert_eq!(optional_features(F::empty()), F::empty());
        assert_eq!(path_for(optional_features(F::DEPTH_CLIP_CONTROL), both), CullPath::Indirect);
        // with it: requested, granted, multi-draw path
        let granted = optional_features(F::MULTI_DRAW_INDIRECT | F::DEPTH_CLIP_CONTROL);
        assert_eq!(granted, F::MULTI_DRAW_INDIRECT);
        assert_eq!(path_for(granted, both), CullPath::MultiIndirect);
    }

    #[test]
    fn a_device_from_the_optional_features_opens_and_picks_its_path() {
        let Some(d) = dev() else {
            return eprintln!("gpu cull skipped: no adapter");
        };
        let want = path_for(d.device.features(), d.down);
        match GpuCull::new(&d.device, d.down) {
            Some(gc) => assert_eq!(gc.path(), want),
            None => assert_eq!(want, CullPath::Cpu),
        }
    }

    struct Dev {
        device: wgpu::Device,
        queue: wgpu::Queue,
        down: wgpu::DownlevelFlags,
        // last: dropped after the device
        _soft: Option<crate::soft_device::Hold>,
    }

    fn dev() -> Option<Dev> {
        pollster::block_on(async {
            let _creating = crate::test_env::one_device_at_a_time();
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
                flags: wgpu::InstanceFlags::empty(),
                ..Default::default()
            });
            let adapter = instance.request_adapter(&Default::default()).await.ok()?;
            let soft = crate::soft_device::hold(&adapter.get_info());
            let down = adapter.get_downlevel_capabilities().flags;
            let required_features = optional_features(adapter.features());
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor { required_features, ..Default::default() })
                .await
                .ok()?;
            Some(Dev { device, queue, down, _soft: soft })
        })
    }

    const SHADER: &str = "
struct U { vp: mat4x4<f32> };
@group(0) @binding(0) var<uniform> u: U;
struct V {
    @location(0) p: vec3<f32>,
    @location(1) m0: vec4<f32>,
    @location(2) m1: vec4<f32>,
    @location(3) m2: vec4<f32>,
    @location(4) m3: vec4<f32>,
};
struct O { @builtin(position) c: vec4<f32>, @location(0) @interpolate(flat) id: u32 };
@vertex fn vs(v: V) -> O {
    let m = mat4x4<f32>(vec4<f32>(v.m0.xyz, 0.0), vec4<f32>(v.m1.xyz, 0.0), vec4<f32>(v.m2.xyz, 0.0), v.m3);
    var o: O;
    o.c = u.vp * m * vec4<f32>(v.p, 1.0);
    o.id = u32(v.m0.w + 0.5) + 1u;
    return o;
}
@fragment fn fs(i: O) -> @location(0) vec4<f32> {
    return vec4<f32>(f32(i.id & 255u) / 255.0, f32((i.id >> 8u) & 255u) / 255.0, 0.5, 1.0);
}
";

    /// A wall group and a boxes group drawn through the culling or plainly, read back as RGBA.
    struct Bench {
        pipe: wgpu::RenderPipeline,
        ubuf: wgpu::Buffer,
        bg: wgpu::BindGroup,
        cube_v: wgpu::Buffer,
        cube_i: wgpu::Buffer,
        groups: Vec<(u64, wgpu::Buffer, u32)>,
        color: wgpu::Texture,
        depth: wgpu::TextureView,
        rb: wgpu::Buffer,
        // last: every resource above goes before the device
        d: Dev,
    }

    fn buffer(d: &wgpu::Device, q: &wgpu::Queue, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let b = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (data.len() as u64).max(16),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        q.write_buffer(&b, 0, data);
        b
    }

    impl Bench {
        fn new(d: Dev) -> Self {
            let (wall, boxes) = wall_scene();
            let device = &d.device;
            let rows = |list: Vec<Mat4>| {
                let flat: Vec<[f32; 16]> = list.iter().map(Mat4::to_cols_array).collect();
                buffer(device, &d.queue, bytemuck::cast_slice(&flat), wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE)
            };
            let box_rows: Vec<Mat4> = boxes.iter().enumerate().map(|(i, b)| row_of(b, i as u32)).collect();
            let groups = vec![(1, rows(vec![row_of(&wall, WALL_ID)]), 1), (2, rows(box_rows), boxes.len() as u32)];
            let verts: Vec<[f32; 3]> = (0..8).map(|k| [(k & 1) as f32, ((k >> 1) & 1) as f32, ((k >> 2) & 1) as f32]).collect();
            let idx: Vec<u16> = vec![
                0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5,
            ];
            let cube_v = buffer(device, &d.queue, bytemuck::cast_slice(&verts), wgpu::BufferUsages::VERTEX);
            let cube_i = buffer(device, &d.queue, bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX);
            let ubuf = buffer(device, &d.queue, &[0u8; 64], wgpu::BufferUsages::UNIFORM);
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                }],
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &bgl,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() }],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&bgl], push_constant_ranges: &[] });
            let inst = wgpu::vertex_attr_array![1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4];
            let pos = wgpu::vertex_attr_array![0 => Float32x3];
            let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: &pos },
                        wgpu::VertexBufferLayout { array_stride: 64, step_mode: wgpu::VertexStepMode::Instance, attributes: &inst },
                    ],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Greater,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
            let tex = |format, usage| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let color = tex(wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let depth = tex(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
                .create_view(&Default::default());
            let rb = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(W * H * 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            Self { d, pipe, ubuf, bg, cube_v, cube_i, groups, color, depth, rb }
        }

        fn pass<'a>(&'a self, enc: &'a mut wgpu::CommandEncoder, view: &'a wgpu::TextureView, clear: bool) -> wgpu::RenderPass<'a> {
            let (c, z) = if clear {
                (wgpu::LoadOp::Clear(wgpu::Color::BLACK), wgpu::LoadOp::Clear(0.0))
            } else {
                (wgpu::LoadOp::Load, wgpu::LoadOp::Load)
            };
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: c, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: z, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            p.set_pipeline(&self.pipe);
            p.set_bind_group(0, &self.bg, &[]);
            p
        }

        fn read(&self, mut enc: wgpu::CommandEncoder) -> Vec<u8> {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &self.color, mip_level: 0, origin: Default::default(), aspect: Default::default() },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.rb,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: Some(H) },
                },
                wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            );
            self.d.queue.submit([enc.finish()]);
            let s = self.rb.slice(..);
            s.map_async(wgpu::MapMode::Read, |_| {});
            self.d.device.poll(wgpu::PollType::Wait).expect("poll");
            let out = s.get_mapped_range().to_vec();
            self.rb.unmap();
            out
        }

        /// Every placement, no culling.
        fn plain(&self, vp: &Mat4) -> Vec<u8> {
            self.d.queue.write_buffer(&self.ubuf, 0, bytemuck::bytes_of(&vp.to_cols_array()));
            let view = self.color.create_view(&Default::default());
            let mut enc = self.d.device.create_command_encoder(&Default::default());
            {
                let mut p = self.pass(&mut enc, &view, true);
                p.set_vertex_buffer(0, self.cube_v.slice(..));
                p.set_index_buffer(self.cube_i.slice(..), wgpu::IndexFormat::Uint16);
                for (_, rows, n) in &self.groups {
                    p.set_vertex_buffer(1, rows.slice(..));
                    p.draw_indexed(0..36, 0, 0..*n);
                }
            }
            self.read(enc)
        }

        /// Early list, depth pyramid, late list: the frame order of the renderer.
        fn culled(&self, gc: &mut GpuCull, vp: &Mat4) -> Vec<u8> {
            let (device, queue) = (&self.d.device, &self.d.queue);
            queue.write_buffer(&self.ubuf, 0, bytemuck::bytes_of(&vp.to_cols_array()));
            gc.end_frame();
            gc.begin_frame(device, queue, *vp, (W, H), true);
            for (key, rows, n) in &self.groups {
                let g = GroupIn { key: *key, stamp: 1, rows, n: *n, local: unit(), segs: &[(36, 0, 0)] };
                assert!(gc.prepare(device, queue, g));
            }
            let view = self.color.create_view(&Default::default());
            let mut enc = device.create_command_encoder(&Default::default());
            gc.run_early(&mut enc);
            for (list, clear) in [(List::Early, true), (List::Late, false)] {
                if list == List::Late {
                    gc.run_late(device, &mut enc, &self.depth);
                }
                let mut p = self.pass(&mut enc, &view, clear);
                for (key, ..) in &self.groups {
                    assert!(gc.draw(&mut p, *key, list, &self.cube_i, wgpu::IndexFormat::Uint16, |p, _| p.set_vertex_buffer(0, self.cube_v.slice(..))).is_some());
                }
            }
            self.read(enc)
        }
    }

    fn has_id(img: &[u8], id: u32) -> bool {
        let v = id + 1;
        img.chunks_exact(4).any(|p| u32::from(p[0]) | u32::from(p[1]) << 8 == v)
    }

    fn check(path: Option<CullPath>) {
        let Some(d) = dev() else {
            return eprintln!("gpu cull skipped: no adapter");
        };
        let b = Bench::new(d);
        let Some(mut gc) = GpuCull::new(&b.d.device, b.d.down) else {
            return eprintln!("gpu cull skipped: no compute on this adapter");
        };
        if let Some(p) = path {
            if !gc.force_path(p) {
                return eprintln!("gpu cull skipped: {p:?} not on this device");
            }
        }
        let front = camera(FRONT);
        let truth = b.plain(&front);
        assert!(has_id(&truth, PEEK as u32), "the peeking box is on screen");
        // first frame: nothing known, all drawn early
        assert_eq!(b.culled(&mut gc, &front), truth);
        let (e, l) = gc.read_counts(&b.d.device, &b.d.queue, 2).expect("counts");
        assert_eq!(e + l, 1001);
        // second frame: the wall's depth hides the boxes behind it
        let img = b.culled(&mut gc, &front);
        assert_eq!(img, truth, "image with culling differs from the plain one");
        let (e, l) = gc.read_counts(&b.d.device, &b.d.queue, 2).expect("counts");
        assert!(e + l <= 200, "drawn {} + {} of 1001 boxes", e, l);
        assert!(has_id(&img, PEEK as u32), "the peeking box is lost");
        // the camera steps aside: hidden boxes show in the very frame they appear
        let side = camera(SIDE);
        let truth = b.plain(&side);
        assert_eq!(b.culled(&mut gc, &side), truth, "a revealed box is missing for a frame");
        assert_eq!(b.culled(&mut gc, &side), truth);
        assert_eq!(b.culled(&mut gc, &front), b.plain(&front), "back to the front view");
    }

    #[test]
    fn gpu_wall_hides_boxes_and_the_image_matches_multi_draw() {
        check(Some(CullPath::MultiIndirect));
    }

    #[test]
    fn gpu_wall_hides_boxes_and_the_image_matches_single_indirect() {
        check(Some(CullPath::Indirect));
    }

    /// CPU time of a frame of 100k placements in 100 groups: the GPU path encodes per group,
    /// the CPU (WebGL2) path tests every placement.
    #[test]
    fn cpu_time_per_frame_on_100k_placements() {
        let Some(d) = dev() else {
            return eprintln!("gpu cull skipped: no adapter");
        };
        let Some(mut gc) = GpuCull::new(&d.device, d.down) else {
            return eprintln!("gpu cull skipped: no compute on this adapter");
        };
        let (groups, per) = (100usize, 1000usize);
        let rows: Vec<Mat4> = (0..groups * per)
            .map(|i| row_of(&bx(Vec3::new((i % 317) as f32, (i / 317) as f32, 0.0), Vec3::new((i % 317) as f32 + 0.5, (i / 317) as f32 + 0.5, 1.0)), i as u32))
            .collect();
        let bufs: Vec<wgpu::Buffer> = rows
            .chunks(per)
            .map(|c| {
                let flat: Vec<[f32; 16]> = c.iter().map(Mat4::to_cols_array).collect();
                buffer(&d.device, &d.queue, bytemuck::cast_slice(&flat), wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE)
            })
            .collect();
        let vp = camera(Vec3::new(150.0, -50.0, 30.0));
        let depth = d
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let mut gpu_frame = |n_groups: usize| {
            let t = web_time::Instant::now();
            gc.end_frame();
            gc.begin_frame(&d.device, &d.queue, vp, (W, H), true);
            for (k, b) in bufs.iter().take(n_groups).enumerate() {
                let g = GroupIn { key: k as u64, stamp: 1, rows: b, n: per as u32, local: unit(), segs: &[(36, 0, 0)] };
                gc.prepare(&d.device, &d.queue, g);
            }
            let mut enc = d.device.create_command_encoder(&Default::default());
            gc.run_early(&mut enc);
            gc.run_late(&d.device, &mut enc, &depth);
            let cb = enc.finish();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            d.queue.submit([cb]);
            ms
        };
        // warm: group buffers are made once
        gpu_frame(groups);
        let gpu_ms = (0..5).map(|_| gpu_frame(groups)).fold(f64::MAX, f64::min);
        let pl = planes(&vp);
        let mut keep = vec![];
        let cpu_ms = (0..5)
            .map(|_| {
                let t = web_time::Instant::now();
                for c in rows.chunks(per) {
                    cpu_cull(&pl, &unit(), c, &mut keep);
                    std::hint::black_box(&keep);
                }
                t.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::MAX, f64::min);
        d.device.poll(wgpu::PollType::Wait).expect("poll");
        eprintln!("100k placements: cpu path {cpu_ms:.3} ms, gpu path (cpu side) {gpu_ms:.3} ms, ratio {:.1}", cpu_ms / gpu_ms.max(1e-6));
        assert!(cpu_ms / gpu_ms.max(1e-6) >= 3.0, "cpu {cpu_ms:.3} ms vs gpu encode {gpu_ms:.3} ms");
    }
}
