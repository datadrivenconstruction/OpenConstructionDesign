// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Weighted-blended order-independent transparency for glass (McGuire and Bavoil 2013), a child
//! module of the renderer. Glass is drawn twice after the main pass, against the main pass's depth
//! (read only): once added into a half-float target (colour and weight), once multiplied into an
//! 8-bit one (what passes every pane); a fullscreen step blends the mean colour over the frame.
//! One target per pass because WebGL2 has no per-target blend states. Where the device refuses
//! the targets or pipelines (GL without float targets) `ensure` says no and the ordered glass of
//! the main pass stays.
use super::{build_pipeline, guarded, scoped, sound, target, Feat, P, DEPTH};

const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REVEAL: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

struct Built {
    mesh: wgpu::ShaderModule,
    resolve: wgpu::ShaderModule,
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
}

struct Pipes {
    samples: u32,
    format: wgpu::TextureFormat,
    accum: wgpu::RenderPipeline,
    reveal: wgpu::RenderPipeline,
    resolve: wgpu::RenderPipeline,
}

struct Targets {
    size: (u32, u32),
    samples: u32,
    /// Multisampled targets resolve into the single-sample ones the last step reads.
    accum_ms: Option<wgpu::TextureView>,
    accum: wgpu::TextureView,
    reveal_ms: Option<wgpu::TextureView>,
    reveal: wgpu::TextureView,
    bg: wgpu::BindGroup,
}

#[derive(Default)]
pub(super) struct Oit {
    built: Option<Built>,
    failed: bool,
    pipes: Vec<Pipes>,
    /// Samples (pixels times sample count) of the smallest frame the device had no memory for:
    /// one as large is not tried again.
    refused: Option<u64>,
    /// Target sets made so far, all views together (tests).
    pub(super) made: u64,
}

/// What a 3D view keeps for its glass: views of different size must not remake each other's targets.
#[derive(Default)]
pub(super) struct OitView {
    targets: Option<Targets>,
    /// The last frame drew its glass through these targets.
    pub(super) on: bool,
}

impl OitView {
    /// Targets are held (tests).
    #[cfg(test)]
    pub(super) fn allocated(&self) -> bool {
        self.targets.is_some()
    }
}

fn blend(src: wgpu::BlendFactor, dst: wgpu::BlendFactor) -> Option<wgpu::BlendState> {
    let c = wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add };
    Some(wgpu::BlendState { color: c, alpha: c })
}

impl Oit {
    /// Pipelines and targets for this frame are in place. False: draw the glass in order.
    /// Builds on first use, so call it only for a frame that will draw this way; a rejection is
    /// final, a failed allocation holds for frames as large, a pending link (browser) is asked
    /// again next frame.
    pub(super) fn ensure(
        &mut self,
        view: &mut OitView,
        device: &wgpu::Device,
        main_layout: &wgpu::PipelineLayout,
        samples: u32,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        jobs: &mut crate::prelink::Jobs,
    ) -> bool {
        if self.failed {
            return false;
        }
        if self.built.is_none() {
            let (b, ok) = scoped(device, wgpu::ErrorFilter::Validation, || {
                let module = |label, body: &str| {
                    device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some(label),
                        source: wgpu::ShaderSource::Wgsl(body.to_string().into()),
                    })
                };
                let mesh = module(
                    "ddc-oit",
                    &format!("{}\n{}\n{}", include_str!("common.wgsl"), include_str!("mesh.wgsl"), include_str!("oit.wgsl")),
                );
                let resolve = module("ddc-oit-resolve", include_str!("oit_resolve.wgsl"));
                let tex = |binding| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                };
                let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("ddc-oit"),
                    entries: &[tex(0), tex(1)],
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[&bgl],
                    push_constant_ranges: &[],
                });
                Built { mesh, resolve, bgl, layout }
            });
            if !ok {
                self.failed = true;
                return false;
            }
            self.built = Some(b);
        }
        let Some(built) = self.built.as_ref() else {
            return false;
        };
        if !self.pipes.iter().any(|p| (p.samples, p.format) == (samples, format)) {
            let key = format!("oit {samples} {format:?}");
            let (dev, main, mesh) = (device.clone(), main_layout.clone(), built.mesh.clone());
            let (over, merge) = (built.layout.clone(), built.resolve.clone());
            let job = jobs.on();
            let made = jobs.staged(&key, move || {
                guarded(&dev, job, || {
                    // a device without these render targets (WebGL2 without float colour) refuses here
                    for f in [ACCUM, REVEAL] {
                        drop(target(&dev, "ddc-oit-probe", (4, 4), f, samples, wgpu::TextureUsages::RENDER_ATTACHMENT));
                    }
                    let pane = |entry, color, blend| P {
                        feat: Feat::FULL,
                        layout: &main,
                        module: &mesh,
                        entry: ("vs", Some(entry)),
                        mesh: true,
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        color: Some((color, blend)),
                        // against the opaque depth, never into it; reversed: nearer is greater
                        depth: Some((DEPTH, false, wgpu::CompareFunction::Greater)),
                        bias: Default::default(),
                        samples,
                    };
                    let accum = pane("fs_oit_accum", ACCUM, blend(wgpu::BlendFactor::One, wgpu::BlendFactor::One));
                    let reveal = pane("fs_oit_reveal", REVEAL, blend(wgpu::BlendFactor::Zero, wgpu::BlendFactor::OneMinusSrc));
                    let resolve = P {
                        feat: Feat::FULL,
                        layout: &over,
                        module: &merge,
                        entry: ("vs_oit", Some("fs_oit_resolve")),
                        mesh: false,
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        color: Some((format, Some(wgpu::BlendState::ALPHA_BLENDING))),
                        depth: None,
                        bias: Default::default(),
                        samples: 1,
                    };
                    (build_pipeline(&dev, accum), build_pipeline(&dev, reveal), build_pipeline(&dev, resolve))
                })
            });
            let Some(((accum, reveal, resolve), ok)) = made else {
                return false;
            };
            if !ok || (job && !sound(device, &[&accum, &reveal, &resolve])) {
                self.failed = true;
                return false;
            }
            self.pipes.push(Pipes { samples, format, accum, reveal, resolve });
        }
        if view.targets.as_ref().is_some_and(|t| t.size == size && t.samples == samples) {
            return true;
        }
        view.targets = None;
        let cost = u64::from(size.0) * u64::from(size.1) * u64::from(samples);
        if self.refused.is_some_and(|r| cost >= r) {
            return false;
        }
        self.made += 1;
        let (t, ok) = scoped(device, wgpu::ErrorFilter::OutOfMemory, || {
            let rt = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let sampled = rt | wgpu::TextureUsages::TEXTURE_BINDING;
            let ms = |label, f| (samples > 1).then(|| target(device, label, size, f, samples, rt));
            let accum = target(device, "ddc-oit-accum", size, ACCUM, 1, sampled);
            let reveal = target(device, "ddc-oit-reveal", size, REVEAL, 1, sampled);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ddc-oit"),
                layout: &built.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&accum) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&reveal) },
                ],
            });
            Targets {
                size,
                samples,
                accum_ms: ms("ddc-oit-accum-ms", ACCUM),
                accum,
                reveal_ms: ms("ddc-oit-reveal-ms", REVEAL),
                reveal,
                bg,
            }
        });
        if ok {
            view.targets = Some(t);
        } else {
            self.refused = Some(cost);
        }
        ok
    }

    /// The glass of the frame, after the main pass: `depth` is its depth (stored), `color` the
    /// resolved frame. `draw_glass` issues the draws of the glass chunks (twice).
    pub(super) fn draw(
        &self,
        view: &OitView,
        enc: &mut wgpu::CommandEncoder,
        (depth, color): (&wgpu::TextureView, &wgpu::TextureView),
        (samples, format): (u32, wgpu::TextureFormat),
        groups: [&wgpu::BindGroup; 2],
        draw_glass: impl Fn(&mut wgpu::RenderPass<'_>),
    ) {
        let (Some(t), Some(p)) = (
            view.targets.as_ref(),
            self.pipes.iter().find(|p| (p.samples, p.format) == (samples, format)),
        ) else {
            return;
        };
        for (label, pipe, ms, one, clear) in [
            ("ddc-oit-accum", &p.accum, &t.accum_ms, &t.accum, wgpu::Color::TRANSPARENT),
            ("ddc-oit-reveal", &p.reveal, &t.reveal_ms, &t.reveal, wgpu::Color::WHITE),
        ] {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ms.as_ref().unwrap_or(one),
                    resolve_target: ms.as_ref().map(|_| one),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: if ms.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    // not read-only: wgpu stores a read-only depth all the same, a write the layout
                    // change before the pass does not cover (the pipelines never write it)
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, groups[0], &[]);
            pass.set_bind_group(1, groups[1], &[]);
            draw_glass(&mut pass);
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ddc-oit-resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&p.resolve);
        pass.set_bind_group(0, &t.bg, &[]);
        pass.draw(0..3, 0..1);
    }
}
