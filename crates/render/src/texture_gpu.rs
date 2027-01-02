// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GPU side of the image textures: one mipmapped 2D array, a sampler and the parameter table, bound
//! as group 2 of the realistic pipeline only. Other styles never touch it.

use crate::anchor::{AnchorSet, PER_ROW, ROW_TEXELS};
use crate::round::Round;
use crate::texture::{data_mips, mip_chain, mip_levels, TextureSet, LAYER_PX, MAX_LAYERS, TABLE_ROWS};

pub(crate) struct TextureBank {
    pub bgl: wgpu::BindGroupLayout,
    pub bg: wgpu::BindGroup,
    /// Layers on the GPU; 0 means flat colours (nothing loaded, or the device said no).
    pub layers: u32,
    sampler: wgpu::Sampler,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Surface maps (linear data), one layer per textured material that has them.
    maps: wgpu::Texture,
    maps_view: wgpu::TextureView,
    /// Bytes of the maps with their mips; 0 without any.
    pub map_bytes: u64,
    params: wgpu::Buffer,
    /// Element anchors (`anchor.rs`); kept across reloads of the image array.
    anchors: AnchorGpu,
    anchor_set: AnchorSet,
    rounds: Vec<Round>,
    /// Entries and first row of the rounds in the anchor texture, first row of the walls of
    /// other storeys, entries of the openings, which stand below the rounds.
    round_at: [f32; 4],
}

/// The row of the parameter table that says where the rounds stand.
const ROUND_ROW: u64 = TABLE_ROWS as u64;

struct AnchorGpu {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
}

impl AnchorGpu {
    /// One zero row: no element has an anchor.
    fn none(device: &wgpu::Device) -> Self {
        Self::make(device, None, 1)
    }

    fn make(device: &wgpu::Device, data: Option<(&wgpu::Queue, &[f32])>, rows: u32) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ddc-tex-anchor"),
            size: wgpu::Extent3d {
                width: ROW_TEXELS,
                height: rows,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        if let Some((queue, texels)) = data {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ROW_TEXELS * 16),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: ROW_TEXELS,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self { _tex: tex, view }
    }
}

impl TextureBank {
    pub fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ddc-tex"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        })
    }

    /// Nothing loaded: a one-pixel array that the shader never reads (`layers == 0`).
    pub fn empty(device: &wgpu::Device) -> Self {
        Self::build(device, Self::layout(device), 1, 1, 1, 0, AnchorGpu::none(device))
    }

    fn build(
        device: &wgpu::Device,
        bgl: wgpu::BindGroupLayout,
        px: u32,
        mips: u32,
        layers: u32,
        mapped: u32,
        anchors: AnchorGpu,
    ) -> Self {
        // GL takes a one-layer texture for a plain 2D one, whatever the view says
        let layers = layers.max(2);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ddc-tex"),
            size: wgpu::Extent3d {
                width: px,
                height: px,
                depth_or_array_layers: layers,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // without maps a one-pixel array the shader never reads
        let (map_px, map_mips) = if mapped > 0 { (LAYER_PX, mip_levels(LAYER_PX)) } else { (1, 1) };
        let maps = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ddc-tex-maps"),
            size: wgpu::Extent3d { width: map_px, height: map_px, depth_or_array_layers: mapped.max(2) },
            mip_level_count: map_mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let maps_view = maps.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let map_bytes = if mapped > 0 {
            (0..map_mips).map(|l| u64::from((map_px >> l).max(1)).pow(2) * 4 * u64::from(mapped.max(2))).sum()
        } else {
            0
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ddc-tex"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ddc-tex-params"),
            size: ((TABLE_ROWS + 1) * 16) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = Self::bind(device, &bgl, &view, &sampler, &params, &anchors.view, &maps_view);
        Self {
            bgl,
            bg,
            layers: 0,
            sampler,
            texture,
            view,
            maps,
            maps_view,
            map_bytes,
            params,
            anchors,
            anchor_set: AnchorSet::default(),
            rounds: Vec::new(),
            round_at: [0.0; 4],
        }
    }

    fn bind(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        params: &wgpu::Buffer,
        anchors: &wgpu::TextureView,
        maps: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ddc-tex"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(anchors),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(maps),
                },
            ],
        })
    }

    /// Replaces the element anchors; the image array stays.
    pub fn set_anchors(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, set: &AnchorSet) {
        self.anchor_set = set.clone();
        self.upload_elements(device, queue);
    }

    /// Replaces the axes of the round bodies; the image array stays.
    /// True when they changed.
    pub fn set_rounds(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, rounds: &[Round]) -> bool {
        let new = self.rounds != rounds;
        if new {
            self.rounds = rounds.to_vec();
            self.upload_elements(device, queue);
        }
        new
    }

    /// Anchors, then the rounds in the rows below them: (element high, low, radius), (axis);
    /// then the openings (`AnchorSet::opening_texels`).
    fn upload_elements(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut texels = self.anchor_set.texels();
        let base = self.anchor_set.rows();
        let room = (device.limits().max_texture_dimension_2d.saturating_sub(base) * PER_ROW) as usize;
        let count = self.rounds.len().min(room);
        let below = base + (count as u32).div_ceil(PER_ROW);
        let mut openings = self.anchor_set.opening_texels();
        openings.truncate((device.limits().max_texture_dimension_2d.saturating_sub(below) * PER_ROW) as usize);
        let rows = below + (openings.len() as u32).div_ceil(PER_ROW);
        texels.resize((rows * ROW_TEXELS * 4) as usize, 0.0);
        let from = (base * ROW_TEXELS * 4) as usize;
        for (t, r) in texels[from..].chunks_exact_mut(8).zip(&self.rounds[..count]) {
            // whole halves: an f32 holds every element number this way
            t.copy_from_slice(&[(r.element >> 16) as f32, (r.element & 0xFFFF) as f32, r.radius, 0.0, r.axis[0], r.axis[1], 0.0, 0.0]);
        }
        let from = (below * ROW_TEXELS * 4) as usize;
        for (t, o) in texels[from..].chunks_exact_mut(8).zip(&openings) {
            t.copy_from_slice(o);
        }
        self.round_at = [count as f32, base as f32, self.anchor_set.own_rows() as f32, openings.len() as f32];
        self.anchors = AnchorGpu::make(device, Some((queue, &texels)), rows);
        self.bg = Self::bind(device, &self.bgl, &self.view, &self.sampler, &self.params, &self.anchors.view, &self.maps_view);
        queue.write_buffer(&self.params, ROUND_ROW * 16, bytemuck::cast_slice(&self.round_at));
    }

    /// Replaces the array. False when the device refused (memory, limits): the bank is then the
    /// empty one and the style shows flat colours.
    pub fn load(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet) -> bool {
        let max = device.limits().max_texture_dimension_2d;
        let cap = crate::texture::target_px().min(max);
        let want = crate::texture::picture_side(cap, set, set.layers.len().min(MAX_LAYERS)).min(max);
        if want > cap && self.load_at(device, queue, set, want) {
            return true;
        }
        if cap > LAYER_PX && self.load_at(device, queue, set, cap) {
            return true;
        }
        self.load_at(device, queue, set, LAYER_PX)
    }

    fn load_at(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet, px: u32) -> bool {
        let fit = (device.limits().max_texture_array_layers as usize).min(MAX_LAYERS);
        let n = set.layers.len().min(fit);
        if n == 0 {
            self.clear(device, queue);
            return set.layers.is_empty();
        }
        // layers without pixels: the images are not decoded yet (no realistic view is on screen)
        if set.layers.iter().take(n).any(|l| l.rgba.is_empty()) {
            self.clear(device, queue);
            return true;
        }
        let mips = mip_levels(px);
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let keep = std::mem::replace(&mut self.anchors, AnchorGpu::none(device));
        // surface maps, then tone pictures: the order `TextureSet::params` numbers them in
        let mapped: Vec<_> = set
            .layers
            .iter()
            .take(n)
            .filter_map(|l| l.maps.as_ref())
            .chain(set.layers.iter().take(n).filter_map(|l| l.tone.as_ref().map(|t| &t.rgba)))
            .collect();
        let mut bank = Self::build(device, self.bgl.clone(), px, mips, n as u32, mapped.len() as u32, keep);
        for (i, data) in mapped.iter().enumerate() {
            if data.len() != (LAYER_PX * LAYER_PX * 4) as usize {
                continue;
            }
            for (lvl, data) in data_mips(data, LAYER_PX).iter().enumerate() {
                let side = (LAYER_PX >> lvl).max(1);
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &bank.maps, mip_level: lvl as u32, origin: wgpu::Origin3d { x: 0, y: 0, z: i as u32 }, aspect: wgpu::TextureAspect::All },
                    data,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) },
                    wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                );
            }
        }
        for (i, l) in set.layers.iter().take(n).enumerate() {
            if l.rgba.len() != (LAYER_PX * LAYER_PX * 4) as usize {
                continue;
            }
            let img = crate::texture::layer_at(l, px);
            for (lvl, data) in mip_chain(&img, px).iter().enumerate() {
                let side = (px >> lvl).max(1);
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &bank.texture,
                        mip_level: lvl as u32,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: i as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(side * 4),
                        rows_per_image: Some(side),
                    },
                    wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        let mut table = set.params();
        for row in table.iter_mut().take(MAX_LAYERS).skip(n) {
            *row = [0.0; 4];
        }
        queue.write_buffer(&bank.params, 0, bytemuck::cast_slice(&table));
        let invalid = pollster::block_on(device.pop_error_scope());
        let oom = pollster::block_on(device.pop_error_scope());
        if invalid.is_some() || oom.is_some() {
            self.anchors = std::mem::replace(&mut bank.anchors, AnchorGpu::none(device));
            self.clear(device, queue);
            return false;
        }
        bank.layers = n as u32;
        self.adopt(bank, queue);
        true
    }

    /// Back to no pictures, the element data kept.
    fn clear(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let keep = std::mem::replace(&mut self.anchors, AnchorGpu::none(device));
        let empty = Self::build(device, self.bgl.clone(), 1, 1, 1, 0, keep);
        self.adopt(empty, queue);
    }

    /// Takes `next`'s images, keeping what is known of the elements.
    fn adopt(&mut self, mut next: Self, queue: &wgpu::Queue) {
        next.anchor_set = std::mem::take(&mut self.anchor_set);
        next.rounds = std::mem::take(&mut self.rounds);
        next.round_at = self.round_at;
        queue.write_buffer(&next.params, ROUND_ROW * 16, bytemuck::cast_slice(&next.round_at));
        *self = next;
    }
}
