// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lines of a section cut (contours and hatch) of constant screen width. They travel with the
//! scene, so every picture of it has them: the window, the browser and exported images.

use bytemuck::{Pod, Zeroable};

/// One segment. `width` is relative to the cut outline (1.0); `step` is zero for a contour and
/// the offset to the neighbouring line, in metres, for a hatch line.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct CutLine {
    pub a: [f32; 3],
    pub width: f32,
    pub b: [f32; 3],
    pub step: [f32; 3],
    pub element: u32,
    /// The fill's tag with its category: hidden with it.
    pub tag: u32,
}

#[cfg(feature = "gpu")]
pub(crate) use pass::CutPass;

#[cfg(feature = "gpu")]
mod pass {
    use super::CutLine;
    use std::sync::Arc;

    #[derive(Default)]
    pub(crate) struct CutPass {
        lines: Arc<Vec<CutLine>>,
        buf: Option<wgpu::Buffer>,
        count: u32,
        module: Option<wgpu::ShaderModule>,
        pipes: Vec<((u32, wgpu::TextureFormat), wgpu::RenderPipeline)>,
    }

    impl CutPass {
        /// Uploads the lines of a new scene.
        pub(crate) fn set(&mut self, device: &wgpu::Device, lines: &Arc<Vec<CutLine>>) {
            if Arc::ptr_eq(&self.lines, lines) {
                return;
            }
            self.lines = lines.clone();
            let size = std::mem::size_of::<CutLine>();
            let most = (device.limits().max_buffer_size / size as u64).min(u32::MAX as u64);
            let fit = lines.len().min(most as usize);
            self.count = fit as u32;
            self.buf = (fit > 0)
                .then(|| {
                    crate::chunks::try_buffer(
                        device,
                        "ddc-cut-lines",
                        bytemuck::cast_slice(&lines[..fit]),
                        wgpu::BufferUsages::VERTEX,
                    )
                    .ok()
                })
                .flatten();
        }

        /// The pipeline for `samples` and the frame format `color`, built on first use.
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
                    label: Some("ddc-cut-lines"),
                    source: wgpu::ShaderSource::Wgsl(
                        format!(
                            "{}\n{}",
                            include_str!("common.wgsl"),
                            include_str!("cutline.wgsl")
                        )
                        .into(),
                    ),
                })
            });
            let (dev, over, module) = (device.clone(), layout.clone(), module.clone());
            let built = jobs.staged(&format!("cut {samples} {color:?}"), move || {
                const ATTR: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32x3, 4 => Uint32, 5 => Uint32
                ];
                dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("ddc-cut-lines"),
                    layout: Some(&over),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_cut"),
                        compilation_options: Default::default(),
                        buffers: &[wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<CutLine>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &ATTR,
                        }],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_cut"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    // reversed depth, as the model; the lines hide nothing
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth,
                        depth_write_enabled: false,
                        depth_compare: wgpu::CompareFunction::GreaterEqual,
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
            let Some(pipe) = built else { return false };
            self.pipes.push(((samples, color), pipe));
            true
        }

        /// Draws into the main pass (bind groups already set).
        pub(crate) fn draw(
            &self,
            pass: &mut wgpu::RenderPass<'_>,
            samples: u32,
            color: wgpu::TextureFormat,
        ) {
            let pipe = self.pipes.iter().find(|(k, _)| *k == (samples, color));
            let (Some(b), Some((_, p))) = (&self.buf, pipe) else {
                return;
            };
            pass.set_pipeline(p);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..6, 0..self.count);
        }
    }
}
