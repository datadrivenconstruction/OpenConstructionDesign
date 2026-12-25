// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point clouds in the 3D view: the points a frame draws (already chosen within the point budget
//! by the caller's octree) as screen-aligned squares, depth-tested with the model and cut by the
//! section box.
use std::sync::Arc;

/// One drawn point: world position, size in pixels, sRGB color.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PointVertex {
    pub pos: [f32; 3],
    pub size_px: f32,
    pub rgba: [u8; 4],
}

/// The points of a frame; a new `rev` means new contents.
#[derive(Clone, Debug, Default)]
pub struct PointFrame {
    pub rev: u64,
    pub points: Arc<[PointVertex]>,
}

#[cfg(feature = "gpu")]
pub(crate) struct PointPass {
    module: Option<wgpu::ShaderModule>,
    pipes: Vec<((u32, wgpu::TextureFormat), wgpu::RenderPipeline)>,
    buf: Option<wgpu::Buffer>,
    cap: u64,
    count: u32,
    rev: u64,
}

#[cfg(feature = "gpu")]
impl PointPass {
    pub(crate) fn new() -> Self {
        Self {
            module: None,
            pipes: Vec::new(),
            buf: None,
            cap: 0,
            count: 0,
            rev: u64::MAX,
        }
    }

    pub(crate) fn rev(&self) -> u64 {
        if self.count == 0 {
            0
        } else {
            self.rev
        }
    }

    /// Uploads `f` when it changed; `None` clears the points.
    pub(crate) fn sync(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        f: Option<&PointFrame>,
    ) {
        let Some(f) = f.filter(|f| !f.points.is_empty()) else {
            self.count = 0;
            self.rev = u64::MAX;
            return;
        };
        if f.rev == self.rev {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&f.points);
        let need = bytes.len() as u64;
        if self.buf.is_none() || self.cap < need {
            // grow by half again, so a slowly rising budget does not reallocate every frame
            let cap = (need + need / 2)
                .min(device.limits().max_buffer_size)
                .max(need.min(device.limits().max_buffer_size));
            self.buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ddc-points"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.cap = cap;
        }
        let fit = (self.cap.min(need) / std::mem::size_of::<PointVertex>() as u64) as usize;
        if let Some(b) = &self.buf {
            queue.write_buffer(b, 0, bytemuck::cast_slice(&f.points[..fit]));
        }
        self.count = fit as u32;
        self.rev = f.rev;
    }

    /// The pipeline for `samples` and the frame format `color`, built on first use with the main
    /// pass layout.
    pub(crate) fn ensure(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        samples: u32,
        color: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
        jobs: &mut crate::prelink::Jobs,
    ) -> bool {
        if self.count == 0 || self.pipes.iter().any(|(k, _)| *k == (samples, color)) {
            return false;
        }
        let module = self.module.get_or_insert_with(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("ddc-points"),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "{}\n{}",
                        include_str!("common.wgsl"),
                        include_str!("points.wgsl")
                    )
                    .into(),
                ),
            })
        });
        let (dev, over, module) = (device.clone(), layout.clone(), module.clone());
        let built = jobs.staged(&format!("points {samples} {color:?}"), move || {
            const ATTR: [wgpu::VertexAttribute; 2] =
                wgpu::vertex_attr_array![0 => Float32x4, 1 => Unorm8x4];
            dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ddc-points"),
                layout: Some(&over),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_points"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<PointVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &ATTR,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_points"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                // reversed depth, as the model
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Greater,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
                cache: None,
            })
        });
        let Some(p) = built else { return false };
        self.pipes.push(((samples, color), p));
        true
    }

    /// Draws into the main pass (bind groups already set).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, samples: u32, color: wgpu::TextureFormat) {
        let (Some(b), Some((_, p))) = (&self.buf, self.pipes.iter().find(|(k, _)| *k == (samples, color)))
        else {
            return;
        };
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(p);
        pass.set_vertex_buffer(0, b.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_is_20_bytes_as_the_shader_reads_it() {
        assert_eq!(std::mem::size_of::<PointVertex>(), 20);
        let v = PointVertex {
            pos: [1.0, 2.0, 3.0],
            size_px: 2.0,
            rgba: [1, 2, 3, 255],
        };
        let b: &[u8] = bytemuck::bytes_of(&v);
        assert_eq!(&b[16..], &[1, 2, 3, 255]);
        assert_eq!(f32::from_le_bytes(b[12..16].try_into().unwrap()), 2.0);
    }

    #[test]
    fn shader_declares_the_entry_points() {
        let s = include_str!("points.wgsl");
        assert!(s.contains("fn vs_points") && s.contains("fn fs_points"));
    }
}
