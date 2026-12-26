// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which maps of the sun shadow atlas a frame draws again. A map whose light camera and casters
//! are those it was drawn with stays; the others are cleared and drawn each on its own.

use crate::cascades::MAX_CASCADES;
use crate::renderer::FrameUniforms;
use crate::reveal::{ElemAnim, Pose};
use crate::scene::Aabb;
use glam::{Mat4, Vec3};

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
    wind: [f32; 2],
    realistic: bool,
}

impl Casters {
    /// The window's wind clock always runs; it moves nothing where no leaves are.
    fn of(u: &FrameUniforms, leafy: bool) -> Self {
        Self {
            wind: if leafy && u.wind[0] > 0.0 { [u.wind[0], u.wind[1]] } else { [0.0; 2] },
            realistic: u.tone[3] > 0.5,
        }
    }
}

/// Where the timeline has the elements now, and their boxes in the static scene. Without the
/// boxes a step draws every map.
#[derive(Clone, Copy)]
pub(crate) struct Bodies<'a> {
    pub pose: &'a Pose,
    pub boxes: Option<&'a [Aabb]>,
}

impl Bodies<'_> {
    /// Boxes of the casters that differ from `old`, where they were and where they are.
    fn moved(&self, old: &Pose) -> Option<Vec<Aabb>> {
        let boxes = self.boxes?;
        let at = |p: &Pose, e: usize| p.as_ref().and_then(|p| p.get(e)).copied().unwrap_or(ElemAnim::REST);
        let mut out = vec![];
        for (e, b) in boxes.iter().enumerate().filter(|(_, b)| !b.is_empty()) {
            let (was, is) = (at(old, e), at(self.pose, e));
            if was != is {
                // an element faded out casts nothing
                out.extend([was, is].iter().filter(|a| a.alpha > 0.0).map(|a| {
                    let by = Vec3::from(a.offset);
                    Aabb { min: b.min + by, max: b.max + by }
                }));
            }
        }
        Some(out)
    }
}

/// Some box reaches into the light camera's square; how deep it lies does not matter.
fn reaches(cam: &[[f32; 4]; 4], boxes: &[Aabb]) -> bool {
    // packed vertices lie a hair beside the box
    const SLACK: f32 = 0.02;
    let m = Mat4::from_cols_array_2d(cam);
    boxes.iter().any(|b| {
        let (c, h) = ((b.min + b.max) * 0.5, (b.max - b.min) * 0.5 + SLACK);
        let mid = m.transform_point3(c);
        let half = m.x_axis.abs() * h.x + m.y_axis.abs() * h.y + m.z_axis.abs() * h.z;
        // written so that a NaN counts as inside
        !(mid.x.abs() > 1.0 + half.x || mid.y.abs() > 1.0 + half.y)
    })
}

/// The atlas as it was last drawn.
#[derive(Clone, Default)]
pub(crate) struct Drawn {
    casters: Casters,
    /// The timeline step of the last frame.
    last: Pose,
    /// The step the maps show. A map left alone by a later step holds none of the elements that
    /// moved in it.
    shown: Pose,
    /// The eye each map was drawn for: the gaps of a leafy crown turn with it (`leaf_cut`).
    eye: [Vec3; MAX_CASCADES],
    /// Some map is older than the frame's camera or timeline asks for.
    pub held: bool,
}

/// One and the same step: every step has its own array, while its short tag repeats.
fn same_step(a: &Pose, b: &Pose) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
        _ => a.is_none() && b.is_none(),
    }
}

impl Drawn {
    /// A timeline step or a change of style under a still camera. Not the wind: a resting view
    /// keeps the shadow of its crowns.
    pub fn stale(&self, u: &FrameUniforms, pose: &Pose) -> bool {
        let now = Casters::of(u, false);
        !same_step(&self.last, pose) || now.realistic != self.casters.realistic
    }
}

/// How this frame treats the maps: `redraw` per map; `u.csm` holds the cameras to read them with.
pub(crate) type Redraw = [bool; MAX_CASCADES];

/// `old`: the key the atlas was drawn with. `hold`: while only the camera moves the near maps stay
/// as they are, and what they miss is read from the last map, which covers everything visible.
/// `lazy`: under a still camera timeline steps that follow one another leave every map as it is;
/// the first frame without a new step draws them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    drawn: &mut Drawn,
    bodies: Bodies,
    old: Option<&ShadowKey>,
    now: &ShadowKey,
    u: &mut FrameUniforms,
    eye: Vec3,
    leafy: bool,
    hold: bool,
    lazy: bool,
) -> Redraw {
    let casters = Casters::of(u, leafy);
    let n = now.csm_far[3] as usize;
    let playing = !same_step(&drawn.last, bodies.pose);
    drawn.last = bodies.pose.clone();
    drawn.held = false;
    let old = old.filter(|k| k.same_scene(now));
    // the sway of the leaves waits with the rest: at rest it draws no map either
    if lazy && playing && drawn.casters.realistic == casters.realistic && old.is_some_and(|k| k.light_vp == now.light_vp && k.csm == now.csm) {
        drawn.held = true;
        return [false; MAX_CASCADES];
    }
    let old = old.filter(|_| n > 1 && drawn.casters == casters);
    let mut redraw = [true; MAX_CASCADES];
    if let Some(k) = old {
        redraw = [false; MAX_CASCADES];
        let stepped = if same_step(&drawn.shown, bodies.pose) { Some(vec![]) } else { bodies.moved(&drawn.shown) };
        for i in 0..n {
            let turned = leafy && drawn.eye[i] != eye;
            let moved = k.csm[i] != u.csm[i];
            let behind = stepped.as_ref().is_none_or(|b| reaches(&k.csm[i], b));
            redraw[i] = behind || if hold { moved && i + 1 == n } else { moved || turned };
            if !redraw[i] {
                drawn.held |= moved || turned;
                u.csm[i] = k.csm[i];
            }
        }
    }
    drawn.casters = casters;
    drawn.shown = bodies.pose.clone();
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

    const STILL: Bodies = Bodies { pose: &None, boxes: None };

    /// A frame after one with the cameras `(1, 5)` and the eye at the origin.
    fn next(now: &ShadowKey, eye: Vec3, leafy: bool, hold: bool) -> (Redraw, bool, f32) {
        let mut drawn = Drawn::default();
        let mut u = FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None);
        let first = key(1.0, 5.0);
        u.csm = first.csm;
        assert_eq!(plan(&mut drawn, STILL, None, &first, &mut u, Vec3::ZERO, leafy, hold, false), [true; MAX_CASCADES]);
        u.csm = now.csm;
        let r = plan(&mut drawn, STILL, Some(&first), now, &mut u, eye, leafy, hold, false);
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
            plan(&mut drawn, STILL, None, &k, &mut u, Vec3::ZERO, leafy, hold, false);
            u.wind[1] = 2.0;
            assert!(!drawn.stale(&u, &None));
            assert_eq!(plan(&mut drawn, STILL, Some(&k), &k, &mut u, Vec3::ZERO, leafy, hold, false), want, "leaves {leafy}");
            u.tone[3] = 1.0 - u.tone[3];
            assert!(drawn.stale(&u, &None), "another style");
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

    /// Two maps side by side over x 0..2 and 10..12, each two metres wide; the third over both.
    #[test]
    fn a_timeline_step_draws_only_the_maps_it_reaches() {
        let cam = |x: f32, half: f32| (Mat4::from_scale(Vec3::new(1.0 / half, 1.0 / half, 0.01)) * Mat4::from_translation(Vec3::new(-x, 0.0, 0.0))).to_cols_array_2d();
        let k = ShadowKey { csm: [cam(1.0, 1.0), cam(11.0, 1.0), cam(6.0, 20.0)], csm_far: [1.0, 5.0, 9.0, 3.0], ..key(1.0, 5.0) };
        let cube = |x: f32| Aabb { min: Vec3::new(x - 0.2, -0.2, 0.0), max: Vec3::new(x + 0.2, 0.2, 3.0) };
        let boxes = [Aabb::EMPTY, cube(1.0), cube(11.0), cube(6.0)];
        let pose = |e: usize, a: ElemAnim| -> Pose {
            let mut v = [ElemAnim::REST; 4];
            v[e] = a;
            Some(v[..].into())
        };
        let off = |x: f32, alpha| ElemAnim { offset: [x, 0.0, 0.0], alpha };
        let step = |from: &Pose, to: &Pose, boxes: Option<&[Aabb]>, wind: bool| {
            let mut drawn = Drawn::default();
            let mut u = FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None);
            u.csm = k.csm;
            plan(&mut drawn, Bodies { pose: from, boxes }, None, &k, &mut u, Vec3::ZERO, wind, false, false);
            u.wind[0] = if wind { 0.06 } else { 0.0 };
            assert!(drawn.stale(&u, to));
            let r = plan(&mut drawn, Bodies { pose: to, boxes }, Some(&k), &k, &mut u, Vec3::ZERO, wind, false, false);
            assert!(!drawn.stale(&u, to), "one step, one frame");
            r
        };
        let b = Some(&boxes[..]);
        for (what, from, to, want) in [
            ("gone from the first", None, pose(1, off(0.0, 0.0)), [true, false, true]),
            ("half there in the second", None, pose(2, off(0.0, 0.5)), [false, true, true]),
            ("beside both", None, pose(3, off(0.5, 1.0)), [false, false, true]),
            ("into the first", None, pose(3, off(-5.0, 1.0)), [true, false, true]),
            ("out of the first", pose(3, off(-5.0, 1.0)), None, [true, false, true]),
            ("moved while not there", pose(1, off(0.0, 0.0)), pose(1, off(9.0, 0.0)), [false; 3]),
            ("a tint alone", pose(1, off(0.0, 0.5)), pose(1, off(0.0, 0.5)), [false; 3]),
            ("no mesh of its own", None, pose(0, off(1.0, 1.0)), [false; 3]),
        ] {
            assert_eq!(step(&from, &to, b, false), want, "{what}");
        }
        let gone = pose(1, off(0.0, 0.0));
        // steps in a row wait for the first frame without one; a turned camera does not wait
        let mut drawn = Drawn::default();
        let mut u = FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None);
        u.csm = k.csm;
        let mut frame = |pose: &Pose, now: &ShadowKey| {
            u.csm = now.csm;
            let r = plan(&mut drawn, Bodies { pose, boxes: b }, Some(&k), now, &mut u, Vec3::ZERO, false, false, true);
            (r, drawn.held)
        };
        let far = pose(2, off(0.0, 0.5));
        assert_eq!(frame(&None, &ShadowKey { generation: 9, ..k }), ([true; 3], false), "another scene");
        assert_eq!(frame(&gone, &k), ([false; 3], true));
        assert_eq!(frame(&far, &k), ([false; 3], true));
        assert_eq!(frame(&far, &k), ([false, true, true], false), "the last step against what is drawn");
        assert_eq!(frame(&far, &k), ([false; 3], false));
        let turned = ShadowKey { csm: [cam(1.5, 1.0), k.csm[1], k.csm[2]], ..k };
        assert_eq!(frame(&None, &turned), ([true; 3], false));
        // the tag of a step comes round again
        let mut play = crate::reveal::AnimState::default();
        let mut to = |x: f32| {
            let mut a = [ElemAnim::REST; 4];
            a[1].offset[0] = x;
            play.set(Some((&a, &[crate::reveal::ElemTint::NONE; 4])));
            (play.tag(), play.shown().clone())
        };
        let (first, start) = to(0.0);
        assert_eq!(frame(&start, &ShadowKey { generation: 9, ..k }), ([true; 3], false));
        let mut end = (first + 1, None);
        for i in 1..=256 {
            end = to(i as f32 / 1024.0);
            assert_eq!(frame(&end.1, &k), ([false; 3], true));
        }
        assert_eq!(end.0, first, "a full round");
        assert_eq!(frame(&end.1, &k), ([true, false, true], false), "after the round");
        assert_eq!(step(&None, &gone, None, false), [true; 3], "no boxes");
        assert_eq!(step(&None, &gone, b, true), [true; 3], "leaves sway in every map");
    }
}
