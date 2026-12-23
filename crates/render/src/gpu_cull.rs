// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Culling of single placements inside visible placement groups.
//!
//! The chunk selection (`Chunks::cull`) stays on the CPU and is per chunk; this module removes the
//! placements of a selected group that are outside the frustum or hidden behind the depth of the
//! frame. Three paths, by what the device can do ([`path_for`]):
//! - `MultiIndirect`: compute culling writes indirect records, one multi-draw per group and list;
//! - `Indirect`: the same records, one indirect draw per segment (WebGPU without multi-draw);
//! - `Cpu`: no compute (WebGL2): frustum test on the CPU, compacted rows uploaded, direct draws.
//!
//! Occlusion is two-pass, so a placement is never lost for a frame: the early list (visible last
//! frame and inside the frustum) is drawn into the depth prepass, a depth pyramid is built from
//! that depth, and the late list (inside the frustum, not behind the pyramid, not drawn early) is
//! drawn on top. The pyramid holds only what this frame really draws, so it can only hide what is
//! hidden in the final image too. Bounds are exact boxes of the row-space mesh box.
//!
//! Every buffer a frame writes belongs to one 3D view: views recorded into one submission must not
//! overwrite each other's camera, lists or draw records.

use crate::scene::Aabb;
use glam::{Mat4, Vec3, Vec4};

/// Clip planes (`dot(n, p) + d >= 0` inside) of a wgpu view-projection (depth 0..w).
/// A degenerate plane (infinite far of a reversed projection) is left out as all-zero.
pub fn planes(vp: &Mat4) -> [Vec4; 6] {
    let r = |k: usize| vp.row(k);
    let raw = [
        r(3) + r(0),
        r(3) - r(0),
        r(3) + r(1),
        r(3) - r(1),
        r(2),
        r(3) - r(2),
    ];
    raw.map(|p| {
        let l = p.truncate().length();
        if l > 1e-12 && l.is_finite() {
            p / l
        } else {
            Vec4::ZERO
        }
    })
}

/// Centre and half extent of the world box of `local` placed by `m` (exact for an affine `m`).
pub fn world_box(local: &Aabb, m: &Mat4) -> (Vec3, Vec3) {
    let qc = (local.min + local.max) * 0.5;
    let qe = (local.max - local.min) * 0.5;
    let (a, b, c) = (m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate());
    let centre = a * qc.x + b * qc.y + c * qc.z + m.w_axis.truncate();
    let ext = a.abs() * qe.x + b.abs() * qe.y + c.abs() * qe.z;
    (centre, ext)
}

/// Rounding of the plane test, a few steps of f32 relative to the terms that cancel.
const PLANE_SLACK: f32 = 8.0e-7;
/// A box this close behind the farthest occluder (relative, and absolute near depth 0) is kept:
/// faces lying in one plane must not hide each other by rounding.
const DEPTH_SLACK: (f32, f32) = (1.0e-4, 1.0e-7);

/// The box is entirely on the outer side of one plane (same test as the shader).
pub fn box_outside(planes: &[Vec4; 6], c: Vec3, e: Vec3) -> bool {
    planes.iter().any(|p| {
        let n = p.truncate();
        let slack = PLANE_SLACK * (n.abs().dot(c.abs()) + p.w.abs());
        n.dot(c) + p.w + n.abs().dot(e) < -slack
    })
}

/// Pixels a box can cover (inclusive, one pixel of margin) and its nearest depth (reversed: the largest).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub zmax: f32,
}

/// Screen rectangle of a box; None when it crosses the eye plane or misses the screen
/// (then it cannot be tested against depth and counts as visible).
pub fn screen_rect(vp: &Mat4, c: Vec3, e: Vec3, (w, h): (u32, u32)) -> Option<Rect> {
    let (mut lo, mut hi, mut zmax) = (glam::Vec2::splat(1e30), glam::Vec2::splat(-1e30), 0.0f32);
    for k in 0..8u32 {
        let s = Vec3::new((k & 1) as f32, ((k >> 1) & 1) as f32, ((k >> 2) & 1) as f32) * 2.0 - 1.0;
        let p = *vp * (c + e * s).extend(1.0);
        if p.w <= 1e-5 {
            return None;
        }
        let n = p.truncate() / p.w;
        lo = lo.min(n.truncate());
        hi = hi.max(n.truncate());
        zmax = zmax.max(n.z);
    }
    let (wf, hf) = (w as f32, h as f32);
    let x0 = ((lo.x * 0.5 + 0.5) * wf - 1.0).clamp(0.0, wf);
    let x1 = ((hi.x * 0.5 + 0.5) * wf + 1.0).clamp(0.0, wf);
    let y0 = ((0.5 - hi.y * 0.5) * hf - 1.0).clamp(0.0, hf);
    let y1 = ((0.5 - lo.y * 0.5) * hf + 1.0).clamp(0.0, hf);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x0: x0.floor() as u32,
        y0: y0.floor() as u32,
        x1: (x1.ceil() as u32).min(w) - 1,
        y1: (y1.ceil() as u32).min(h) - 1,
        zmax,
    })
}

/// Depth pyramid with the farthest (smallest, reversed depth) value per texel; the CPU twin of
/// `gpu_cull_hiz.wgsl`.
#[derive(Clone, Debug)]
pub struct HizPyramid {
    pub levels: Vec<(u32, u32, Vec<f32>)>,
}

/// Mip chain sizes of the pyramid: rounded up down to 1×1.
pub fn level_sizes((w, h): (u32, u32)) -> Vec<(u32, u32)> {
    let mut out = vec![(w.max(1), h.max(1))];
    while let Some(&(a, b)) = out.last().filter(|s| s.0 > 1 || s.1 > 1) {
        out.push((a.div_ceil(2), b.div_ceil(2)));
    }
    out
}

/// Mip sizes of the texture holding the pyramid. A texture halves rounding down, so it is taken
/// at the next powers of two; the part past the picture repeats its edge, which changes no minimum.
pub fn texture_sizes((w, h): (u32, u32)) -> Vec<(u32, u32)> {
    let (tw, th) = (w.max(1).next_power_of_two(), h.max(1).next_power_of_two());
    (0..level_sizes((w, h)).len()).map(|l| ((tw >> l).max(1), (th >> l).max(1))).collect()
}

impl HizPyramid {
    pub fn from_depth(w: u32, h: u32, depth: &[f32]) -> Self {
        let sizes = level_sizes((w, h));
        let mut levels = vec![(sizes[0].0, sizes[0].1, depth.to_vec())];
        for &(lw, lh) in &sizes[1..] {
            let (pw, ph, prev) = levels.last().expect("level 0");
            let (pw, ph) = (*pw, *ph);
            let mut v = vec![1.0f32; (lw * lh) as usize];
            for y in 0..lh {
                for x in 0..lw {
                    let mut d = 1.0f32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (cx, cy) = ((x * 2 + dx).min(pw - 1), (y * 2 + dy).min(ph - 1));
                        d = d.min(prev[(cy * pw + cx) as usize]);
                    }
                    v[(y * lw + x) as usize] = d;
                }
            }
            levels.push((lw, lh, v));
        }
        Self { levels }
    }

    /// The whole rectangle lies behind the farthest depth found over it (same walk as the shader).
    pub fn occluded(&self, r: &Rect) -> bool {
        let n = self.levels.len() as u32;
        let mut l = 0u32;
        while l + 1 < n && ((r.x1 >> l) - (r.x0 >> l) > 1 || (r.y1 >> l) - (r.y0 >> l) > 1) {
            l += 1;
        }
        let (lw, lh, v) = &self.levels[l as usize];
        let mut deep = 1.0f32;
        for y in (r.y0 >> l)..=(r.y1 >> l) {
            for x in (r.x0 >> l)..=(r.x1 >> l) {
                deep = deep.min(v[(y.min(lh - 1) * lw + x.min(lw - 1)) as usize]);
            }
        }
        r.zmax * (1.0 + DEPTH_SLACK.0) + DEPTH_SLACK.1 < deep
    }
}

/// WebGL2 path: indices of the placements whose box meets the frustum.
pub fn cpu_cull(planes: &[Vec4; 6], local: &Aabb, rows: &[Mat4], out: &mut Vec<u32>) {
    out.clear();
    out.extend(
        rows.iter()
            .enumerate()
            .filter(|(_, m)| {
                let (c, e) = world_box(local, m);
                !box_outside(planes, c, e)
            })
            .map(|(i, _)| i as u32),
    );
}

/// CPU model of the two GPU passes, one group (the reference the GPU test compares with).
#[derive(Clone, Debug, Default)]
pub struct TwoPass {
    /// Visible after the last frame's late pass; a new group starts all visible.
    pub vis: Vec<bool>,
}

impl TwoPass {
    /// One frame: (early list, late list). `depth_of(early)` returns the depth after the early
    /// list was drawn (reversed, `size`), `occlusion` off keeps the late pass frustum-only.
    pub fn frame(
        &mut self,
        local: &Aabb,
        rows: &[Mat4],
        vp: &Mat4,
        size: (u32, u32),
        occlusion: bool,
        depth_of: impl FnOnce(&[usize]) -> Vec<f32>,
    ) -> (Vec<usize>, Vec<usize>) {
        if self.vis.len() != rows.len() {
            self.vis = vec![true; rows.len()];
        }
        let pl = planes(vp);
        let boxes: Vec<(Vec3, Vec3)> = rows.iter().map(|m| world_box(local, m)).collect();
        let early: Vec<usize> = (0..rows.len())
            .filter(|&i| self.vis[i] && !box_outside(&pl, boxes[i].0, boxes[i].1))
            .collect();
        let pyr = occlusion.then(|| HizPyramid::from_depth(size.0, size.1, &depth_of(&early)));
        let mut late = vec![];
        for (i, &(c, e)) in boxes.iter().enumerate() {
            let hidden = pyr
                .as_ref()
                .zip(screen_rect(vp, c, e, size))
                .is_some_and(|(p, r)| p.occluded(&r));
            let seen = !box_outside(&pl, c, e) && !hidden;
            if seen && !self.vis[i] {
                late.push(i);
            }
            self.vis[i] = seen;
        }
        (early, late)
    }
}

#[cfg(feature = "gpu")]
pub use gpu::*;

#[cfg(feature = "gpu")]
mod gpu {
    use super::*;
    use crate::renderer::scoped;
    use std::collections::HashMap;

    const WG: u32 = 64;
    const ARG_WORDS: u64 = 5;
    const ARG_BYTES: u64 = ARG_WORDS * 4;
    const ROW: u64 = 64;
    /// Groups not drawn for this many frames give their buffers back.
    const KEEP_FRAMES: u64 = 240;

    /// How placements are culled on this device.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum CullPath {
        MultiIndirect,
        Indirect,
        Cpu,
    }

    /// Compute plus indirect execution → GPU culling; multi-draw only when the device has it.
    pub fn path_for(features: wgpu::Features, down: wgpu::DownlevelFlags) -> CullPath {
        if !down.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS | wgpu::DownlevelFlags::INDIRECT_EXECUTION) {
            CullPath::Cpu
        } else if features.contains(wgpu::Features::MULTI_DRAW_INDIRECT) {
            CullPath::MultiIndirect
        } else {
            CullPath::Indirect
        }
    }

    /// The limits the device was opened with hold the passes (six storage buffers and a storage
    /// texture per stage). The adapter's flags do not tell: a GL device is opened with the WebGL2
    /// limits, without any storage, although its adapter has compute shaders.
    pub fn fits(l: &wgpu::Limits) -> bool {
        l.max_storage_buffers_per_shader_stage >= 6
            && l.max_storage_textures_per_shader_stage >= 1
            && l.max_bind_groups >= 2
            && l.max_compute_workgroups_per_dimension > 0
            && l.max_compute_invocations_per_workgroup >= WG
            && l.max_compute_workgroup_size_x >= WG
            && l.max_compute_workgroup_size_y >= 8
    }

    /// Features placement culling uses when present; never more than `available` (the adapter's),
    /// so requesting them cannot fail device creation.
    pub fn optional_features(available: wgpu::Features) -> wgpu::Features {
        available & wgpu::Features::MULTI_DRAW_INDIRECT
    }

    /// Which list of a group to draw.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum List {
        Early,
        Late,
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct FrameU {
        vp: [f32; 16],
        planes: [[f32; 4]; 6],
        size: [f32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct GroupU {
        n: [u32; 4],
        qmin: [f32; 4],
        qmax: [f32; 4],
    }

    /// A group the frame wants culled: its rows on the GPU (STORAGE usage) and its draw segments.
    pub struct GroupIn<'a> {
        pub key: u64,
        /// Changes whenever `rows` is a new buffer.
        pub stamp: u64,
        pub rows: &'a wgpu::Buffer,
        pub n: u32,
        /// Mesh box in the rows' own space.
        pub local: Aabb,
        /// Indexed segments of the drawn level: (index count, first index, base vertex).
        pub segs: &'a [(u32, u32, u32)],
    }

    struct Group {
        stamp: u64,
        n: u32,
        segs: Vec<(u32, u32, u32)>,
        local: [Vec3; 2],
        out_e: wgpu::Buffer,
        out_l: wgpu::Buffer,
        cnt: wgpu::Buffer,
        args: wgpu::Buffer,
        uni: wgpu::Buffer,
        bg: wgpu::BindGroup,
        used: u64,
    }

    struct Pyramid {
        size: (u32, u32),
        all: wgpu::TextureView,
        mips: Vec<wgpu::TextureView>,
        down: Vec<wgpu::BindGroup>,
    }

    /// What one 3D view culls with: its camera and, in frames that test against depth, its pyramid.
    struct ViewCull {
        frame_u: wgpu::Buffer,
        /// Frames without occlusion: a one-texel stand-in for the pyramid.
        plain_bg: wgpu::BindGroup,
        hiz: Option<(Pyramid, wgpu::BindGroup)>,
        used: u64,
    }

    pub struct GpuCull {
        path: CullPath,
        frame_bgl: wgpu::BindGroupLayout,
        group_bgl: wgpu::BindGroupLayout,
        copy_bgl: wgpu::BindGroupLayout,
        /// Level 0 from a multisampled depth; `None` where the adapter refuses to read one.
        copy_ms: Option<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>,
        down_bgl: wgpu::BindGroupLayout,
        reset: wgpu::ComputePipeline,
        early: wgpu::ComputePipeline,
        args_early: wgpu::ComputePipeline,
        late: wgpu::ComputePipeline,
        args_late: wgpu::ComputePipeline,
        hiz_copy: wgpu::ComputePipeline,
        hiz_down: wgpu::ComputePipeline,
        /// The one-texel stand-in for the pyramid.
        dummy: wgpu::TextureView,
        views: HashMap<u32, ViewCull>,
        view: u32,
        /// Pixels of the smallest pyramid the device had no memory for: one as large is not tried again.
        refused: Option<u64>,
        /// Pyramids made so far (tests).
        made: u64,
        /// By (view, group key).
        groups: HashMap<(u32, u64), Group>,
        order: Vec<u64>,
        frame: u64,
        occlusion: bool,
    }

    fn storage(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }
    }

    fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }
    }

    fn texture(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }
    }

    fn store_tex(binding: u32) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::R32Float,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        }
    }

    const UNFILTERED: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };

    fn frame_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, u: &wgpu::Buffer, hiz: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ddc-cull-frame"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(hiz) },
            ],
        })
    }

    impl GpuCull {
        /// None on a device without compute or indirect draws, opened with too small limits, or
        /// refusing the pipelines (the CPU path needs no state here).
        pub fn new(device: &wgpu::Device, down: wgpu::DownlevelFlags) -> Option<Self> {
            let path = path_for(device.features(), down);
            if path == CullPath::Cpu || !fits(&device.limits()) {
                return None;
            }
            let ((gc, valid), built) = scoped(device, wgpu::ErrorFilter::Internal, || {
                scoped(device, wgpu::ErrorFilter::Validation, || Self::build(device, path))
            });
            let mut gc = (valid && built).then_some(gc)?;
            let ((ms, valid), built) = scoped(device, wgpu::ErrorFilter::Internal, || {
                scoped(device, wgpu::ErrorFilter::Validation, || Self::build_ms(device))
            });
            gc.copy_ms = (valid && built).then_some(ms);
            Some(gc)
        }

        /// The GL backend is left out: its multisampled depth reads are not to be relied on.
        fn build_ms(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::ComputePipeline) {
            let visibility = wgpu::ShaderStages::COMPUTE;
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ddc-hiz-copy-ms"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::R32Float,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: true,
                        },
                        count: None,
                    },
                ],
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ddc-hiz-copy-ms"),
                bind_group_layouts: &[&bgl],
                push_constant_ranges: &[],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("ddc-cull-hiz-ms"),
                source: wgpu::ShaderSource::Wgsl(include_str!("gpu_cull_hiz.wgsl").into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("hiz_copy_ms"),
                layout: Some(&layout),
                module: &module,
                entry_point: Some("hiz_copy_ms"),
                compilation_options: Default::default(),
                cache: None,
            });
            (bgl, pipeline)
        }

        /// The pyramid can be built from a multisampled depth.
        pub fn reads_msaa(&self) -> bool {
            self.copy_ms.is_some()
        }

        fn build(device: &wgpu::Device, path: CullPath) -> Self {
            let bgl = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
            };
            let frame_bgl = bgl("ddc-cull-frame", &[uniform(0), texture(1, UNFILTERED)]);
            let group_bgl = bgl(
                "ddc-cull-group",
                &[
                    uniform(0),
                    storage(1, true),
                    storage(2, false),
                    storage(3, false),
                    storage(4, false),
                    storage(5, false),
                    storage(6, false),
                ],
            );
            let copy_bgl = bgl("ddc-hiz-copy", &[texture(0, wgpu::TextureSampleType::Depth), store_tex(2)]);
            let down_bgl = bgl("ddc-hiz-down", &[texture(1, UNFILTERED), store_tex(2)]);
            let module = |label, src: &'static str| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                })
            };
            let cull = module("ddc-cull", include_str!("gpu_cull.wgsl"));
            let hiz = module("ddc-cull-hiz", include_str!("gpu_cull_hiz.wgsl"));
            let pipe = |m: &wgpu::ShaderModule, entry: &str, layouts: &[&wgpu::BindGroupLayout]| {
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: layouts,
                    push_constant_ranges: &[],
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&pl),
                    module: m,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            };
            let both = [&frame_bgl, &group_bgl];
            let dummy = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("ddc-cull-nohiz"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            Self {
                path,
                reset: pipe(&cull, "reset", &both),
                early: pipe(&cull, "early", &both),
                args_early: pipe(&cull, "args_early", &both),
                late: pipe(&cull, "late", &both),
                args_late: pipe(&cull, "args_late", &both),
                hiz_copy: pipe(&hiz, "hiz_copy", &[&copy_bgl]),
                hiz_down: pipe(&hiz, "hiz_down", &[&down_bgl]),
                dummy,
                views: HashMap::new(),
                view: 0,
                refused: None,
                made: 0,
                groups: HashMap::new(),
                order: vec![],
                frame: 0,
                occlusion: false,
                frame_bgl,
                group_bgl,
                copy_bgl,
                copy_ms: None,
                down_bgl,
            }
        }

        pub fn path(&self) -> CullPath {
            self.path
        }

        /// Tests: draw with single indirect calls on a multi-draw device.
        #[cfg(test)]
        pub(crate) fn force_path(&mut self, p: CullPath) -> bool {
            let ok = p == self.path || (self.path == CullPath::MultiIndirect && p == CullPath::Indirect);
            if ok {
                self.path = p;
            }
            ok
        }

        /// The 3D view the next frames belong to.
        pub fn set_view(&mut self, view: u32) {
            self.view = view;
        }

        /// Drops everything of a 3D view that is gone; returns the keys no view holds any more.
        pub fn forget_view(&mut self, view: u32) -> Vec<u64> {
            self.views.remove(&view);
            let gone = self.groups.keys().filter(|k| k.0 == view).map(|k| k.1).collect();
            self.groups.retain(|k, _| k.0 != view);
            self.unheld(gone)
        }

        fn unheld(&self, mut keys: Vec<u64>) -> Vec<u64> {
            keys.sort_unstable();
            keys.dedup();
            keys.retain(|k| !self.groups.keys().any(|g| g.1 == *k));
            keys
        }

        /// Pyramids made so far, all views together.
        pub fn pyramids_made(&self) -> u64 {
            self.made
        }

        fn view_cull(&self, device: &wgpu::Device) -> ViewCull {
            let frame_u = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ddc-cull-frame"),
                size: std::mem::size_of::<FrameU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let plain_bg = frame_group(device, &self.frame_bgl, &frame_u, &self.dummy);
            ViewCull { frame_u, plain_bg, hiz: None, used: 0 }
        }

        /// The current view has a pyramid of this size, made now if need be; false: no memory for it.
        fn ensure_pyramid(&mut self, device: &wgpu::Device, size: (u32, u32)) -> bool {
            let Some(v) = self.views.get(&self.view) else {
                return false;
            };
            if v.hiz.as_ref().is_some_and(|h| h.0.size == size) {
                return true;
            }
            let cost = u64::from(size.0) * u64::from(size.1);
            let hiz = if self.refused.is_some_and(|r| cost >= r) {
                None
            } else {
                self.made += 1;
                let frame_u = &self.views[&self.view].frame_u;
                let (hiz, ok) = scoped(device, wgpu::ErrorFilter::OutOfMemory, || {
                    let pyr = self.pyramid(device, size);
                    let bg = frame_group(device, &self.frame_bgl, frame_u, &pyr.all);
                    (pyr, bg)
                });
                if !ok {
                    self.refused = Some(cost);
                }
                ok.then_some(hiz)
            };
            let made = hiz.is_some();
            if let Some(v) = self.views.get_mut(&self.view) {
                v.hiz = hiz;
            }
            made
        }

        /// The current view's pyramid, in a frame that tests against depth.
        fn hiz(&self) -> Option<&(Pyramid, wgpu::BindGroup)> {
            self.views.get(&self.view).filter(|_| self.occlusion).and_then(|v| v.hiz.as_ref())
        }

        fn frame_bg(&self) -> Option<&wgpu::BindGroup> {
            let plain = &self.views.get(&self.view)?.plain_bg;
            Some(self.hiz().map_or(plain, |h| &h.1))
        }

        /// Starts a frame: camera, depth size (`size` of the prepass target) and whether the
        /// late pass may use depth (the depth must hold every sample of the picture).
        pub fn begin_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, vp: Mat4, size: (u32, u32), occlusion: bool) {
            self.frame += 1;
            self.order.clear();
            if !self.views.contains_key(&self.view) {
                let v = self.view_cull(device);
                self.views.insert(self.view, v);
            }
            let occlusion = occlusion && self.ensure_pyramid(device, size);
            self.occlusion = occlusion;
            let levels = self.hiz().map_or(1, |h| h.0.mips.len());
            let u = FrameU {
                vp: vp.to_cols_array(),
                planes: planes(&vp).map(|p| p.to_array()),
                size: [size.0 as f32, size.1 as f32, levels as f32, f32::from(u8::from(occlusion))],
            };
            if let Some(v) = self.views.get_mut(&self.view) {
                v.used = self.frame;
                queue.write_buffer(&v.frame_u, 0, bytemuck::bytes_of(&u));
            }
        }

        fn pyramid(&self, device: &wgpu::Device, size: (u32, u32)) -> Pyramid {
            let sizes = texture_sizes(size);
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ddc-cull-pyramid"),
                size: wgpu::Extent3d { width: sizes[0].0, height: sizes[0].1, depth_or_array_layers: 1 },
                mip_level_count: sizes.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let mips: Vec<wgpu::TextureView> = (0..sizes.len() as u32)
                .map(|l| {
                    tex.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: l,
                        mip_level_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect();
            let down = (1..mips.len())
                .map(|l| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("ddc-hiz-down"),
                        layout: &self.down_bgl,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&mips[l - 1]) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&mips[l]) },
                        ],
                    })
                })
                .collect();
            Pyramid { size, all: tex.create_view(&Default::default()), mips, down }
        }

        /// Takes a group into this frame; false: draw it the plain way (too many placements
        /// for one dispatch row, or no segments).
        pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: GroupIn<'_>) -> bool {
            let lim = device.limits();
            let max = u64::from(lim.max_compute_workgroups_per_dimension) * u64::from(WG);
            let bytes = u64::from(g.n) * ROW;
            if g.n == 0 || u64::from(g.n) > max || bytes > u64::from(lim.max_storage_buffer_binding_size) || g.segs.is_empty() {
                return false;
            }
            let key = (self.view, g.key);
            let fresh = self
                .groups
                .get(&key)
                .is_none_or(|x| x.stamp != g.stamp || x.n != g.n || x.segs.len() != g.segs.len());
            if fresh {
                // no memory for the lists: the group is drawn whole, as without culling
                let (grp, ok) = scoped(device, wgpu::ErrorFilter::OutOfMemory, || self.group(device, queue, &g));
                if !ok {
                    self.groups.remove(&key);
                    return false;
                }
                self.groups.insert(key, grp);
            }
            let Some(grp) = self.groups.get_mut(&key) else {
                return false;
            };
            let local = [g.local.min, g.local.max];
            if fresh || grp.segs != g.segs || grp.local != local {
                grp.segs = g.segs.to_vec();
                grp.local = local;
                // early records, then late records
                let words: Vec<u32> = (0..2)
                    .flat_map(|_| g.segs.iter().flat_map(|&(count, first, base)| [count, 0, first, base, 0]))
                    .collect();
                queue.write_buffer(&grp.args, 0, bytemuck::cast_slice(&words));
                let u = GroupU {
                    n: [g.n, g.segs.len() as u32, 0, 0],
                    qmin: g.local.min.extend(0.0).to_array(),
                    qmax: g.local.max.extend(0.0).to_array(),
                };
                queue.write_buffer(&grp.uni, 0, bytemuck::bytes_of(&u));
            }
            if grp.used != self.frame {
                grp.used = self.frame;
                self.order.push(g.key);
            }
            true
        }

        fn group(&self, device: &wgpu::Device, queue: &wgpu::Queue, g: &GroupIn<'_>) -> Group {
            let buf = |label, size: u64, usage| {
                device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(16), usage, mapped_at_creation: false })
            };
            let rows = u64::from(g.n) * ROW;
            let sv = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX;
            let out_e = buf("ddc-cull-early", rows, sv);
            let out_l = buf("ddc-cull-late", rows, sv);
            let vis = buf("ddc-cull-vis", u64::from(g.n) * 4, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
            // a new group draws everything early once: nothing is known about it yet
            queue.write_buffer(&vis, 0, bytemuck::cast_slice(&vec![1u32; g.n as usize]));
            let cnt = buf("ddc-cull-count", 8, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
            let args = buf(
                "ddc-cull-args",
                2 * g.segs.len() as u64 * ARG_BYTES,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            );
            let uni = buf("ddc-cull-group", std::mem::size_of::<GroupU>() as u64, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
            // a fn, not a closure: each entry borrows its own buffer
            fn e(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
                wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }
            }
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ddc-cull-group"),
                layout: &self.group_bgl,
                entries: &[e(0, &uni), e(1, g.rows), e(2, &out_e), e(3, &out_l), e(4, &vis), e(5, &cnt), e(6, &args)],
            });
            Group { stamp: g.stamp, n: g.n, segs: vec![], local: [Vec3::ZERO; 2], out_e, out_l, cnt, args, uni, bg, used: 0 }
        }

        /// Early pass of all prepared groups (before the depth prepass).
        pub fn run_early(&self, enc: &mut wgpu::CommandEncoder) {
            let Some(fbg) = self.frame_bg() else { return };
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ddc-cull-early"), timestamp_writes: None });
            pass.set_bind_group(0, fbg, &[]);
            for g in self.order.iter().filter_map(|k| self.groups.get(&(self.view, *k))) {
                pass.set_bind_group(1, &g.bg, &[]);
                pass.set_pipeline(&self.reset);
                pass.dispatch_workgroups(1, 1, 1);
                pass.set_pipeline(&self.early);
                pass.dispatch_workgroups(g.n.div_ceil(WG), 1, 1);
                pass.set_pipeline(&self.args_early);
                pass.dispatch_workgroups(1, 1, 1);
            }
        }

        /// Depth pyramid from the depth of the early list (`samples` a pixel), then the late pass
        /// of all prepared groups.
        pub fn run_late(&self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, samples: u32) {
            let Some(fbg) = self.frame_bg() else { return };
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ddc-cull-late"), timestamp_writes: None });
            if let Some(p) = self.hiz().map(|h| &h.0) {
                // a multisampled depth reaches here only when `reads_msaa` allowed the occlusion
                let (layout, pipeline, at) = match &self.copy_ms {
                    Some((l, p)) if samples > 1 => (l, p, 3),
                    _ => (&self.copy_bgl, &self.hiz_copy, 0),
                };
                let copy = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ddc-hiz-copy"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: at, resource: wgpu::BindingResource::TextureView(depth) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&p.mips[0]) },
                    ],
                });
                let sizes = texture_sizes(p.size);
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &copy, &[]);
                pass.dispatch_workgroups(sizes[0].0.div_ceil(8), sizes[0].1.div_ceil(8), 1);
                pass.set_pipeline(&self.hiz_down);
                for (bg, s) in p.down.iter().zip(&sizes[1..]) {
                    pass.set_bind_group(0, bg, &[]);
                    pass.dispatch_workgroups(s.0.div_ceil(8), s.1.div_ceil(8), 1);
                }
            }
            pass.set_bind_group(0, fbg, &[]);
            for g in self.order.iter().filter_map(|k| self.groups.get(&(self.view, *k))) {
                pass.set_bind_group(1, &g.bg, &[]);
                pass.set_pipeline(&self.late);
                pass.dispatch_workgroups(g.n.div_ceil(WG), 1, 1);
                pass.set_pipeline(&self.args_late);
                pass.dispatch_workgroups(1, 1, 1);
            }
        }

        /// Draws one list of a prepared group; the caller sets the pipeline. `verts` is the whole
        /// vertex buffer (segments carry their base vertex), `index` the whole index buffer.
        pub fn draw(
            &self,
            pass: &mut wgpu::RenderPass<'_>,
            key: u64,
            list: List,
            verts: &wgpu::Buffer,
            index: &wgpu::Buffer,
            format: wgpu::IndexFormat,
        ) -> Option<u32> {
            let g = self.groups.get(&(self.view, key)).filter(|g| g.used == self.frame)?;
            let segs = g.segs.len() as u64;
            let (rows, at) = match list {
                List::Early => (&g.out_e, 0),
                List::Late => (&g.out_l, segs * ARG_BYTES),
            };
            pass.set_vertex_buffer(0, verts.slice(..));
            pass.set_vertex_buffer(1, rows.slice(..));
            pass.set_index_buffer(index.slice(..), format);
            if self.path == CullPath::MultiIndirect {
                pass.multi_draw_indexed_indirect(&g.args, at, segs as u32);
                return Some(1);
            }
            for k in 0..segs {
                pass.draw_indexed_indirect(&g.args, at + k * ARG_BYTES);
            }
            Some(segs as u32)
        }

        /// Gives back the buffers of groups and the pyramids not used for a while; returns the keys
        /// no view holds any more.
        pub fn end_frame(&mut self) -> Vec<u64> {
            let now = self.frame;
            self.views.retain(|_, v| now - v.used < KEEP_FRAMES);
            let old: Vec<(u32, u64)> = self.groups.iter().filter(|(_, g)| now - g.used >= KEEP_FRAMES).map(|(k, _)| *k).collect();
            for k in &old {
                self.groups.remove(k);
            }
            self.unheld(old.into_iter().map(|k| k.1).collect())
        }

        /// Drops a group of every view (memory budget eviction); it is made anew when drawn again.
        pub fn forget(&mut self, key: u64) {
            self.groups.retain(|k, _| k.1 != key);
        }

        /// GPU bytes of a group in all views: two row lists, visibility, counters, records, uniform.
        pub fn group_bytes(&self, key: u64) -> Option<u64> {
            let of = |g: &Group| g.out_e.size() + g.out_l.size() + u64::from(g.n) * 4 + 8 + g.args.size() + g.uni.size();
            let all: Vec<u64> = self.groups.iter().filter(|(k, _)| k.1 == key).map(|(_, g)| of(g)).collect();
            (!all.is_empty()).then(|| all.iter().sum())
        }

        /// GPU bytes of the depth pyramids (every view, all levels, 4 bytes a texel).
        pub fn pyramid_bytes(&self) -> u64 {
            self.views.values().filter_map(|v| v.hiz.as_ref()).flat_map(|h| texture_sizes(h.0.size)).map(|s| u64::from(s.0) * u64::from(s.1) * 4).sum()
        }

        pub fn groups_live(&self) -> usize {
            self.groups.len()
        }

        /// Test and probe readback: (early, late) placement counts of a group of the current view.
        pub fn read_counts(&self, device: &wgpu::Device, queue: &wgpu::Queue, key: u64) -> Option<(u32, u32)> {
            let g = self.groups.get(&(self.view, key))?;
            let rb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ddc-cull-readback"),
                size: 8,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&g.cnt, 0, &rb, 0, 8);
            queue.submit([enc.finish()]);
            let s = rb.slice(..);
            s.map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::Wait).ok()?;
            let v: Vec<u32> = bytemuck::cast_slice(&s.get_mapped_range()[..]).to_vec();
            Some((v[0], v[1]))
        }
    }
}

#[cfg(test)]
#[path = "gpu_cull_tests.rs"]
mod tests;
