// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which maps of the sun shadow atlas a frame draws again. A map whose light camera and casters
//! are those it was drawn with stays; the others are cleared and drawn each on its own.

use crate::cascades::MAX_CASCADES;
use crate::renderer::FrameUniforms;
use glam::Vec3;

/// What the shadow map depends on: if unchanged, the frame does not redraw it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ShadowKey {
    pub light_vp: [[f32; 4]; 4],
    pub csm: [[[f32; 4]; 4]; MAX_CASCADES],
    pub csm_far: [f32; 4],
    pub sun: [f32; 3],
    pub clip: [[f32; 4]; 4],
    pub cats: [[f32; 4]; 4],
    pub style: [f32; 4],
    pub generation: u64,
    pub epoch: u64,
}

impl ShadowKey {
    /// The same bodies under the same sun: only the light cameras may differ.
    fn same_scene(&self, o: &Self) -> bool {
        let cameras = (o.light_vp, o.csm, o.csm_far);
        let mut a = *self;
        (a.light_vp, a.csm, a.csm_far) = cameras;
        a == *o && self.csm_far[3] == o.csm_far[3]
    }
}

/// What else moves or hides casters in the shadow pass.
#[derive(Clone, Copy, Default, PartialEq)]
struct Casters {
    timeline: u32,
    wind: [f32; 2],
    realistic: bool,
}

impl Casters {
    /// The window's wind clock always runs; it moves nothing where no leaves are.
    fn of(u: &FrameUniforms, leafy: bool) -> Self {
        Self {
            timeline: u.sel_n[3],
            wind: if leafy && u.wind[0] > 0.0 { [u.wind[0], u.wind[1]] } else { [0.0; 2] },
            realistic: u.tone[3] > 0.5,
        }
    }
}

/// The atlas as it was last drawn.
#[derive(Clone, Copy, Default)]
pub(crate) struct Drawn {
    casters: Casters,
    /// The eye each map was drawn for: the gaps of a leafy crown turn with it (`leaf_cut`).
    eye: [Vec3; MAX_CASCADES],
    /// Some map is older than the frame's camera asks for.
    pub held: bool,
}

impl Drawn {
    /// A timeline step or a change of style under a still camera. Not the wind: a resting view
    /// keeps the shadow of its crowns.
    pub fn stale(&self, u: &FrameUniforms) -> bool {
        let now = Casters::of(u, false);
        (now.timeline, now.realistic) != (self.casters.timeline, self.casters.realistic)
    }
}

/// How this frame treats the maps: `redraw` per map; `u.csm` holds the cameras to read them with.
pub(crate) type Redraw = [bool; MAX_CASCADES];

/// `old`: the key the atlas was drawn with. `hold`: while only the camera moves the near maps stay
/// as they are, and what they miss is read from the last map, which covers everything visible.
pub(crate) fn plan(
    drawn: &mut Drawn,
    old: Option<&ShadowKey>,
    now: &ShadowKey,
    u: &mut FrameUniforms,
    eye: Vec3,
    leafy: bool,
    hold: bool,
) -> Redraw {
    let casters = Casters::of(u, leafy);
    let n = now.csm_far[3] as usize;
    let old = old.filter(|k| n > 1 && k.same_scene(now) && drawn.casters == casters);
    let mut redraw = [true; MAX_CASCADES];
    drawn.held = false;
    if let Some(k) = old {
        redraw = [false; MAX_CASCADES];
        for i in 0..n {
            let turned = leafy && drawn.eye[i] != eye;
            let moved = k.csm[i] != u.csm[i];
            redraw[i] = if hold { moved && i + 1 == n } else { moved || turned };
            redraw[i] = (redraw[i] || crate::perf::broken(1)) && !(crate::perf::broken(2) && i == 0);
            if !redraw[i] {
                drawn.held |= (moved || turned) && !crate::perf::broken(2);
                u.csm[i] = k.csm[i];
            }
        }
    }
    drawn.casters = casters;
    for (e, _) in drawn.eye.iter_mut().zip(redraw).filter(|(_, r)| *r) {
        *e = eye;
    }
    redraw
}

/// Clears one map of the atlas: a pass can only clear all of them. `None`: the device refuses it.
pub(crate) fn clear_pipeline(device: &wgpu::Device) -> Option<wgpu::RenderPipeline> {
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ddc-shadow-clear"),
        source: wgpu::ShaderSource::Wgsl(CLEAR.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ddc-shadow-clear"),
        bind_group_layouts: &[],
        push_constant_ranges: &[],
    });
    let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ddc-shadow-clear"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_clear"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: None,
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Always,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    });
    pollster::block_on(device.pop_error_scope()).is_none().then_some(p)
}

/// The far plane of the reversed depth over the whole viewport.
const CLEAR: &str = "@vertex
fn vs_clear(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
";

/// The shadow pass; `keep`: the maps not drawn in it stay.
pub(crate) fn pass<'a>(enc: &'a mut wgpu::CommandEncoder, atlas: &'a wgpu::TextureView, keep: bool) -> wgpu::RenderPass<'a> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ddc-shadow"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: atlas,
            depth_ops: Some(wgpu::Operations {
                load: if keep { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(0.0) },
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(near: f32, far: f32) -> ShadowKey {
        let cam = |v: f32| [[v; 4]; 4];
        ShadowKey {
            light_vp: cam(far),
            csm: [cam(near), cam(far), cam(0.0)],
            csm_far: [near, far, 0.0, 2.0],
            sun: [0.6, 0.3, -0.7],
            clip: cam(0.0),
            cats: cam(1.0),
            style: [0.0; 4],
            generation: 1,
            epoch: 1,
        }
    }

    /// A frame after one with the cameras `(1, 5)` and the eye at the origin.
    fn next(now: &ShadowKey, eye: Vec3, leafy: bool, hold: bool) -> (Redraw, bool, f32) {
        let mut drawn = Drawn::default();
        let mut u = FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None);
        let first = key(1.0, 5.0);
        u.csm = first.csm;
        assert_eq!(plan(&mut drawn, None, &first, &mut u, Vec3::ZERO, leafy, hold), [true; MAX_CASCADES]);
        u.csm = now.csm;
        let r = plan(&mut drawn, Some(&first), now, &mut u, eye, leafy, hold);
        (r, drawn.held, u.csm[0][0][0])
    }

    #[test]
    fn only_the_maps_whose_camera_moved_are_drawn() {
        assert_eq!(next(&key(2.0, 5.0), Vec3::X, false, false), ([true, false, false], false, 2.0));
        assert_eq!(next(&key(2.0, 6.0), Vec3::X, false, false), ([true, true, false], false, 2.0));
        // held: read with the camera it was drawn with, and owed
        assert_eq!(next(&key(2.0, 5.0), Vec3::X, false, true), ([false; 3], true, 1.0));
        assert_eq!(next(&key(2.0, 6.0), Vec3::X, false, true), ([false, true, false], true, 1.0));
    }

    /// The gaps of a crown turn with the eye, and so does its shadow in every map.
    #[test]
    fn leaves_tie_every_map_to_the_eye() {
        assert_eq!(next(&key(1.0, 5.0), Vec3::X, true, false), ([true, true, false], false, 1.0));
        assert_eq!(next(&key(1.0, 5.0), Vec3::ZERO, true, false), ([false; 3], false, 1.0));
        assert_eq!(next(&key(1.0, 5.0), Vec3::X, true, true), ([false; 3], true, 1.0));
    }

    /// The wind clock counts where leaves are, and never makes a resting view draw its maps.
    #[test]
    fn the_wind_moves_only_leaves() {
        for (leafy, hold, want) in [(false, false, [false; 3]), (true, false, [true; 3]), (true, true, [true; 3])] {
            let k = key(1.0, 5.0);
            let mut drawn = Drawn::default();
            let mut u = FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None);
            u.csm = k.csm;
            u.wind = [0.06, 1.0, 0.0, 0.0];
            plan(&mut drawn, None, &k, &mut u, Vec3::ZERO, leafy, hold);
            u.wind[1] = 2.0;
            assert!(!drawn.stale(&u));
            assert_eq!(plan(&mut drawn, Some(&k), &k, &mut u, Vec3::ZERO, leafy, hold), want, "leaves {leafy}");
            u.tone[3] = 1.0 - u.tone[3];
            assert!(drawn.stale(&u), "another style");
        }
    }

    #[test]
    fn a_changed_scene_draws_every_map_even_while_held() {
        let base = key(2.0, 5.0);
        for now in [
            ShadowKey { generation: 2, ..base },
            ShadowKey { epoch: 2, ..base },
            ShadowKey { sun: [0.5, 0.3, -0.8], ..base },
            ShadowKey { clip: [[1.0; 4]; 4], ..base },
            ShadowKey { cats: [[0.5; 4]; 4], ..base },
            ShadowKey { style: [2.0; 4], ..base },
        ] {
            assert_eq!(next(&now, Vec3::X, false, true), ([true; MAX_CASCADES], false, 2.0));
        }
    }
}
