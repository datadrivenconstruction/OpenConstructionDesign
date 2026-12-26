// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The gate of the edge lines on a software adapter. `fs_line` writes its depth, so no line is
//! rejected before its shader runs; there a hidden line costs as much as a shown one. This pass
//! stores how far back a line can still show, and a hidden line leaves after one read.

use super::{build_pipeline, scoped, Feat, P, DEPTH};

#[cfg(test)]
thread_local! {
    /// Every line is drawn in full, to compare pictures.
    pub(crate) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn is_off() -> bool {
    #[cfg(test)]
    return OFF.get();
    #[cfg(not(test))]
    false
}

#[derive(Default)]
pub(super) struct LineGate {
    built: Option<(wgpu::BindGroupLayout, wgpu::RenderPipeline)>,
    failed: bool,
}

impl LineGate {
    /// The sources of the pass; `None` where the device refuses it: every line is drawn in full.
    pub(super) fn bind(&mut self, device: &wgpu::Device, depth: &wgpu::TextureView, seen: &wgpu::TextureView) -> Option<wgpu::BindGroup> {
        if self.built.is_none() && !self.failed {
            let (b, ok) = scoped(device, wgpu::ErrorFilter::Validation, || build(device));
            self.failed = !ok;
            self.built = ok.then_some(b);
        }
        let (layout, _) = self.built.as_ref()?;
        let view = |binding, v| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) };
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ddc-line-gate"),
            layout,
            entries: &[view(0, depth), view(1, seen)],
        }))
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, sources: &wgpu::BindGroup) {
        if let Some((_, pipeline)) = &self.built {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, sources, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn build(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ddc-line-gate"),
        source: wgpu::ShaderSource::Wgsl(include_str!("line_gate.wgsl").into()),
    });
    let tex = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    };
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ddc-line-gate"),
        entries: &[tex(0, wgpu::TextureSampleType::Float { filterable: false }), tex(1, wgpu::TextureSampleType::Uint)],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pipeline = build_pipeline(device, P {
        feat: Feat::FULL,
        layout: &layout,
        module: &module,
        entry: ("vs_gate", Some("fs_gate")),
        mesh: false,
        topology: wgpu::PrimitiveTopology::TriangleList,
        color: None,
        depth: Some((DEPTH, true, wgpu::CompareFunction::Always)),
        bias: Default::default(),
        samples: 1,
    });
    (bgl, pipeline)
}
