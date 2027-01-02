// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Frame pipeline: sun shadow map, depth pre-pass, ambient occlusion
//! (half or full resolution), the main MSAA pass into an internal frame (meshes, edges,
//! ground with shadow, glass back to front) and output of the frame into the window pass.
//! `prepare` records commands into internal targets, `draw` only composites the finished frame.

use crate::camera::OrbitCamera;
#[cfg(feature = "gpu")]
use crate::graphics::{AoMode, FrameFx, Health, Limits};
use crate::scene::{Aabb, NO_SELECTION};
#[cfg(feature = "gpu")]
use crate::scene::Scene;
#[cfg(feature = "gpu")]
use crate::vpack::GpuVertex;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

#[cfg(feature = "gpu")]
#[path = "oit.rs"]
mod oit;

#[cfg(feature = "gpu")]
#[path = "line_gate.rs"]
pub(crate) mod line_gate;

#[cfg(feature = "gpu")]
/// Target formats of the pass the renderer draws into.
#[derive(Clone, Copy, Debug)]
pub struct Targets {
    pub color: wgpu::TextureFormat,
    pub depth: Option<wgpu::TextureFormat>,
    pub samples: u32,
}

/// 3D effects quality: off, medium (half-resolution occlusion, 1024 shadows),
/// high (full resolution, 2048 shadows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Off,
    Medium,
    High,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct FrameUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    /// Sun camera (set by the renderer from the scene bounds).
    pub light_vp: [[f32; 4]; 4],
    pub light_dir: [f32; 4],
    pub eye: [f32; 4],
    /// [start, end) of selected elements and [start, end) of elements under the cursor.
    pub sel: [u32; 4],
    /// Selection colour (linear RGB), shared with the plan.
    pub accent: [f32; 4],
    /// Hover colour (linear RGB), shared with the plan.
    pub hover: [f32; 4],
    /// x: dark theme, y: effects, z: occlusion quality 0/1/2, w: sun shadows.
    pub params: [f32; 4],
    /// Section box: w > 0.5 — enabled.
    pub clip_min: [f32; 4],
    pub clip_max: [f32; 4],
    /// xy: frame size (pixels), z: occlusion frame divisor, w: ground level.
    /// Before `Renderer::prepare`, z and w carry the ground asked for (`with_ground_at`).
    pub view: [f32; 4],
    /// x: visual style (`VisualStyle::code`), y: face coverage fraction in x-ray,
    /// z > 0.5: section fills are not drawn, w: ortho virtual-eye offset backward.
    pub style: [f32; 4],
    /// Category coverage 0…15 (tag bits 24–27): 1 — as is, 0 — hidden, in between —
    /// screen-door transparency, below 0: a ghost of that opacity. Category 0: no rules.
    pub cats: [[f32; 4]; 4],
    /// Daylight indoors (`room::Room`): panes, bounced share, exposure, on; then two rows per pane.
    pub room: [[f32; 4]; crate::room::ROWS],
    /// Colour + 1 of each painted texture layer (`TextureSet::paint_rows`). Set by `Renderer::prepare`.
    pub paint: crate::texture::PaintRows,
    /// Sunlight of the realistic style, linear RGB; w: exposure factor of the sky in use
    /// (`with_atmosphere`), applied by `Renderer::prepare`.
    pub sun: [f32; 4],
    /// x: flags (1 the realistic faces write linear HDR for the accumulation buffer, 2 the frame
    /// output paints the sky behind the model), y: bloom share, z: accumulation sample,
    /// w: angular radius of the sun in radians. x, y and z are set by `Renderer::prepare`.
    pub post: [f32; 4],
    /// Sun cascades (`cascades.rs`), near to far; used when `csm_far.w` > 1.5.
    pub csm: [[[f32; 4]; 4]; crate::cascades::MAX_CASCADES],
    /// xyz: far eye distance of each cascade, w: cascade count (0 or 1: the single `light_vp`).
    pub csm_far: [f32; 4],
    /// View-projection of the frame before (no jitter), for the reflections of a moving frame
    /// (`POST_LIVE`). Set by `Renderer::prepare`.
    pub prev_vp: [[f32; 4]; 4],
    /// x: noise seed of a moving frame's reflections, w: size of the model, m. Set by `Renderer::prepare`.
    pub live: [f32; 4],
    /// x: crease edges of unselected chunks, y: silhouette in the composite, w: surface detail
    /// of the realistic style. Set by `Renderer::prepare` from `FrameFx`.
    pub fx: [f32; 4],
    /// Whole selection (`selset`): x ranges in the selection texture (0: `sel.xy` alone
    /// decides), y texels per row, z set generation, w reserved. Set by `Renderer::prepare`.
    pub sel_n: [u32; 4],
    /// x: sway of foliage, m at 10 m (0 keeps it still), y: time, s, w: how low a clear sun stands
    /// (`low_sun`). Set by `Renderer::prepare`.
    pub wind: [f32; 4],
    /// Linear colours of the sky: zenith, horizon (w: haze density, 0 — none), ground. Ambient
    /// light, reflections and haze use them; `with_sky` sets them from the painted background.
    pub sky: [[f32; 4]; 3],
    /// x: edge width in pixels at the base scale, y: weight of normal edges, z: shadow penumbra,
    /// w: edge smoothing on. Set by `Renderer::prepare` from `FrameFx`.
    pub look: [f32; 4],
    /// x: exposure before the tone curve of the realistic style, y > 0.5: the sun is below the
    /// horizon (`with_sun`), z: 1 / bloom levels, w: realistic style (set by `Renderer::prepare`).
    pub tone: [f32; 4],
    /// Picture settings of the realistic style (`grade::Grade`, set by `with_grade`); zero: none.
    pub grade: [[f32; 4]; 5],
    /// Plane at any angle: xyz normal towards the cut side (zero: none), w distance.
    pub cut_plane: [f32; 4],
    /// Turn of the section box about Z: cos, sin, centre x, y.
    pub cut_turn: [f32; 4],
}

/// Exposure of the realistic style before its tone curve: its sun and sky add up brighter than
/// the shaded style's, so this puts a lit wall where the shaded style draws it (matched on the
/// converged frame, where the surface grain averages out).
pub const REALISTIC_EXPOSURE: f32 = 0.74;

/// Flags in `FrameUniforms::post[0]`: realistic faces write linear HDR (the tone curve comes at
/// the frame output), and the output paints the sky behind the model.
pub const POST_HDR: u32 = 1;
pub const POST_SKY: u32 = 2;
/// Flag in `FrameUniforms::post[0]`: realistic faces and glass mirror the model on screen
/// (screen-space reflections from the mean of the earlier samples).
pub const POST_SSR: u32 = 4;
/// Flag in `FrameUniforms::post[0]`: a moving frame has no earlier samples, so its reflections read the
/// frame before it, moved onto this one with `FrameUniforms::prev_vp`.
pub const POST_LIVE: u32 = 8;
/// Flag in `FrameUniforms::post[0]`: no painted ground, what lies below the grade is seen.
pub const POST_NO_GROUND: u32 = 16;
/// `FrameUniforms::view[2]` before `prepare`: what ground was asked for.
const GROUND_OFF: f32 = -1.0;
const GROUND_AT: f32 = -2.0;
/// Bloom levels of a moving frame; a still frame builds the whole chain.
const LIVE_BLOOM_LEVELS: usize = 4;

/// `FrameUniforms::look` of a frame: outline width in pixels grows with the frame height (a 4K
/// frame keeps the line weight of a 1080p one); fold edges only when the level pays for them.
pub fn edge_look(height: u32, folds: bool) -> [f32; 4] {
    [(height as f32 / 1080.0).clamp(1.0, 3.0).round(), f32::from(u8::from(folds)), 0.0, 0.0]
}

/// Light-space sideways extent (x, y of the light view) of the part of the camera frustum that
/// reaches the model: the near-plane corners and the same rays cut at the farthest model corner.
#[cfg(feature = "gpu")]
fn frustum_light_xy(view: &Mat4, inv_vp: &Mat4, eye: Vec3, b: &Aabb) -> Option<(Vec2, Vec2)> {
    let far = (0..8)
        .map(|i| {
            let p = Vec3::new(
                if i & 1 == 0 { b.min.x } else { b.max.x },
                if i & 2 == 0 { b.min.y } else { b.max.y },
                if i & 4 == 0 { b.min.z } else { b.max.z },
            );
            p.distance(eye)
        })
        .fold(0.0_f32, f32::max);
    let un = |x: f32, y: f32, z: f32| {
        let h = *inv_vp * glam::Vec4::new(x, y, z, 1.0);
        h.truncate() / h.w
    };
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = Vec2::splat(f32::NEG_INFINITY);
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let near = un(x, y, 1.0);
        let dir = (un(x, y, 0.5) - near).normalize_or_zero();
        if !near.is_finite() || dir == Vec3::ZERO {
            return None;
        }
        // rays leave the eye (perspective) or run parallel (ortho): walk to the far corner
        let reach = (far + near.distance(eye)).max(1.0);
        for p in [near, near + dir * reach] {
            let v = view.transform_point3(p);
            lo = lo.min(v.truncate());
            hi = hi.max(v.truncate());
        }
    }
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// The shadow map's sideways rectangle: what the camera needs (`need_*`) inside what the model
/// spans (`all_*`), as a square of a stepped size on a grid of its own steps. The size and the
/// origin change only in jumps, so the map keeps its texels while the camera moves and is not
/// redrawn every frame.
pub fn fit_light_xy(need_lo: Vec2, need_hi: Vec2, all_lo: Vec2, all_hi: Vec2) -> (Vec2, Vec2) {
    let mut lo = need_lo.max(all_lo);
    let mut hi = need_hi.min(all_hi);
    if !(hi.x > lo.x && hi.y > lo.y) {
        lo = all_lo;
        hi = all_hi;
    }
    let s = (hi - lo).max_element().max(1e-3);
    let sq = 1.25_f32.powf((s * 1.15).max(1.0).log(1.25).ceil());
    let step = sq / 16.0;
    let o = (lo / step).floor() * step;
    (o, o + Vec2::splat(sq))
}

/// Default sky: cool zenith, pale horizon, warm ground bounce (linear).
pub const SKY_DEFAULT: [[f32; 4]; 3] = [
    [0.72, 0.82, 1.0, 0.0],
    [0.92, 0.95, 1.0, 1.0],
    [0.50, 0.47, 0.44, 0.0],
];

/// Category number in the vertex tag (bits 24–27; 0 — no category).
pub const CAT_SHIFT: u32 = 24;
pub const CAT_MASK: u32 = 0x0F00_0000;

/// Vertex tag with category number `cat` (0…15).
pub fn with_cat(tag: u32, cat: u8) -> u32 {
    (tag & !CAT_MASK) | (u32::from(cat & 15) << CAT_SHIFT)
}

#[cfg(test)]
thread_local! {
    /// Stands for the wind clock: two pictures of one moment.
    pub(crate) static WIND_AT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// Seconds since the first call, wrapped to keep the sine's argument small.
fn wind_time() -> f32 {
    #[cfg(test)]
    if let Some(t) = WIND_AT.get() {
        return t;
    }
    static T0: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    (T0.get_or_init(web_time::Instant::now).elapsed().as_secs_f32()) % 600.0
}

impl FrameUniforms {
    /// Hash of all fields: two frames asked for with one stamp are the same picture.
    pub fn stamp(&self) -> u64 {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        h.write(bytemuck::bytes_of(self));
        h.finish()
    }

    pub fn new(cam: &OrbitCamera, aspect: f32, selected: Option<u32>) -> Self {
        let l = Vec3::new(0.62, 0.3, -0.85).normalize();
        let vp = cam.view_proj(aspect);
        Self {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            light_vp: Mat4::IDENTITY.to_cols_array_2d(),
            light_dir: [l.x, l.y, l.z, 0.58],
            // xyz: the frame's origin point (in ortho — the virtual eye), w: camera distance
            eye: cam.render_eye().extend(cam.distance.max(1.0)).into(),
            sel: match selected {
                Some(e) => [e, e.saturating_add(1), NO_SELECTION, NO_SELECTION],
                None => [NO_SELECTION; 4],
            },
            accent: [0.05, 0.25, 0.85, 1.0],
            hover: [0.004, 0.27, 0.38, 1.0],
            params: [0.0, 1.0, 2.0, 1.0],
            clip_min: [0.0; 4],
            clip_max: [0.0; 4],
            cut_plane: [0.0; 4],
            cut_turn: [0.0; 4],
            view: [1.0, 1.0, 1.0, 0.0],
            style: [0.0, 0.45, 0.0, cam.eye_offset()],
            cats: [[1.0; 4]; 4],
            room: [[0.0; 4]; crate::room::ROWS],
            paint: [[0; 4]; crate::texture::MAX_LAYERS / 4],
            sun: [crate::sky::SUN_DEFAULT[0], crate::sky::SUN_DEFAULT[1], crate::sky::SUN_DEFAULT[2], 1.0],
            post: [0.0, 0.0, 0.0, crate::accum::SUN_RADIUS],
            csm: [Mat4::IDENTITY.to_cols_array_2d(); crate::cascades::MAX_CASCADES],
            csm_far: [0.0; 4],
            prev_vp: [[0.0; 4]; 4],
            live: [0.0; 4],
            fx: [1.0, 1.0, 0.0, 1.0],
            sel_n: [0, crate::selset::ROW, 0, 0],
            wind: [0.0; 4],
            sky: SKY_DEFAULT,
            look: [1.0, 1.0, 0.0, 0.0],
            tone: [1.0, 0.0, 0.0, 0.0],
            grade: [[0.0; 4]; 5],
        }
    }
    /// Shifts the projection by a sub-pixel amount (pixels, y up) for frame accumulation.
    pub fn with_jitter(mut self, dx: f32, dy: f32, size: (u32, u32)) -> Self {
        if dx == 0.0 && dy == 0.0 {
            return self;
        }
        let t = Mat4::from_translation(Vec3::new(2.0 * dx / size.0.max(1) as f32, 2.0 * dy / size.1.max(1) as f32, 0.0));
        let vp = t * Mat4::from_cols_array_2d(&self.view_proj);
        self.view_proj = vp.to_cols_array_2d();
        self.inv_view_proj = vp.inverse().to_cols_array_2d();
        self
    }
    /// Sky colours from the background gradient (sRGB top and bottom): the defaults, pulled 15%
    /// towards the painted tones, so the lit surfaces and the backdrop agree while light stays
    /// cool above and warm below.
    pub fn with_sky(mut self, top: [u8; 3], bottom: [u8; 3]) -> Self {
        let t = srgb_linear(top);
        let b = srgb_linear(bottom);
        let mixc = |d: [f32; 4], c: [f32; 4]| {
            [d[0] + (c[0] - d[0]) * 0.15, d[1] + (c[1] - d[1]) * 0.15, d[2] + (c[2] - d[2]) * 0.15, d[3]]
        };
        self.sky[0] = mixc(SKY_DEFAULT[0], t);
        self.sky[1] = mixc(SKY_DEFAULT[1], [(t[0] + b[0]) * 0.5, (t[1] + b[1]) * 0.5, (t[2] + b[2]) * 0.5, 1.0]);
        self.sky[2] = mixc(SKY_DEFAULT[2], b);
        self
    }
    /// Whole selection as a merged set: two or more ranges replace `sel.xy` by their bounds
    /// (a cheap reject) and the shader searches the set; fewer leave `with_ranges` as is.
    pub fn with_selection_set(mut self, set: &[(u32, u32)], generation: u32) -> Self {
        let n = set.len().min(crate::selset::MAX_RANGES);
        self.sel_n = [0, crate::selset::ROW, generation, 0];
        if n >= 2 {
            if let Some((a, b)) = crate::selset::bounds(&set[..n]) {
                self.sel[0] = a;
                self.sel[1] = b;
                self.sel_n[0] = n as u32;
            }
        }
        self
    }
    /// Category coverage by number (0 is always 1): visibility and transparency from view rules
    /// without rebuilding the scene. Below 0 the category is a ghost of that opacity.
    pub fn with_categories(mut self, cov: &[f32; 16]) -> Self {
        for (k, c) in cov.iter().enumerate() {
            self.cats[k / 4][k % 4] = if k == 0 { 1.0 } else { c.clamp(-1.0, 1.0) };
        }
        self
    }
    /// Some category is drawn as a ghost.
    pub fn has_ghosts(&self) -> bool {
        self.cats.iter().flatten().any(|&c| c < 0.0)
    }
    /// Coverage of category `k` (as in the shader).
    pub fn category_coverage(&self, k: u8) -> f32 {
        let k = usize::from(k & 15);
        self.cats[k / 4][k % 4]
    }
    /// Do not draw section fills (the box is being dragged, the fills are stale).
    pub fn with_caps_hidden(mut self, hidden: bool) -> Self {
        self.style[2] = f32::from(u8::from(hidden));
        self
    }
    /// Sun of a place and a moment instead of the fixed studio light; below the horizon the
    /// frame is lit by the sky alone.
    pub fn with_sun(mut self, at: crate::sun::SunAt) -> Self {
        match at.to_sun() {
            Some(v) => self.light_dir = [-v.x, -v.y, -v.z, self.light_dir[3]],
            None => self.tone[1] = 1.0,
        }
        self
    }
    /// Daylight from the sun in use (`with_sun` or the studio light) through `atm`: the colour of
    /// the sunlight, the sky and the ground light, haze, the camera's exposure and the size of
    /// the sun (penumbra of the accumulated shadows).
    pub fn with_atmosphere(mut self, atm: crate::sky::Atmosphere) -> Self {
        let to_sun = if self.tone[1] > 0.5 {
            // below the horizon: the sky of a deep dusk
            Vec3::new(0.0, 0.0, -1.0)
        } else {
            -Vec3::from_slice(&self.light_dir[..3])
        };
        let s = crate::sky::sky_light(to_sun, &atm);
        self.sun = [s.sun[0], s.sun[1], s.sun[2], s.exposure];
        self.sky = [
            [s.zenith[0], s.zenith[1], s.zenith[2], 0.0],
            [s.horizon[0], s.horizon[1], s.horizon[2], s.haze],
            [s.ground[0], s.ground[1], s.ground[2], 0.0],
        ];
        self.post[3] = atm.sun_radius.max(0.0);
        self
    }
    /// The sun and the sky of a preset (time of day or overcast).
    pub fn with_sky_preset(mut self, p: crate::style::SkyPreset) -> Self {
        let s = p.to_sun();
        self.light_dir = [-s.x, -s.y, -s.z, self.light_dir[3]];
        self.tone[1] = 0.0;
        self.with_atmosphere(p.atmosphere())
    }
    /// No painted ground in this frame.
    pub fn without_ground(mut self) -> Self {
        self.view[2] = GROUND_OFF;
        self
    }

    /// The painted ground at `z` metres instead of the level the model stands on.
    pub fn with_ground_at(mut self, z: f32) -> Self {
        self.view[2] = GROUND_AT;
        self.view[3] = z;
        self
    }

    /// The frame output paints the sky (and the sun's disc) behind the model instead of leaving
    /// it transparent for the window's own background; only frames of the accumulation path.
    pub fn with_painted_sky(mut self, on: bool) -> Self {
        let f = self.post[0] as u32 & !POST_SKY;
        self.post[0] = (f | if on { POST_SKY } else { 0 }) as f32;
        self
    }
    /// 1 under a clear painted sky with the sun near the horizon, 0 from mid-morning on and under
    /// cloud: how far light and shadow part into warm and cool.
    fn low_sun(&self) -> f32 {
        if self.post[0] as u32 & POST_SKY == 0 || self.tone[1] > 0.5 {
            return 0.0;
        }
        let ramp = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let [x, y, z, _] = self.light_dir;
        let up = -z / (x * x + y * y + z * z).sqrt().max(1e-6);
        (1.0 - ramp(0.12, 0.55, up)) * (1.0 - ramp(0.02, 0.08, self.post[3]))
    }
    /// Visual style of faces (shaded, colours, hidden lines, wireframe, x-ray).
    pub fn with_style(mut self, s: crate::style::VisualStyle) -> Self {
        self.style[0] = s.code();
        self
    }
    /// Theme and effects: dark palette for mesh/edges; effects — high quality or off.
    pub fn with_look(self, dark: bool, effects: bool) -> Self {
        self.with_theme(dark)
            .with_quality(if effects { Quality::High } else { Quality::Off })
    }
    pub fn with_theme(mut self, dark: bool) -> Self {
        self.params[0] = f32::from(u8::from(dark));
        self
    }
    pub fn with_quality(mut self, q: Quality) -> Self {
        let on = f32::from(u8::from(q != Quality::Off));
        self.params[1] = on;
        // medium: sun shadows without ambient occlusion (the main cost on weak GPUs)
        self.params[2] = if q == Quality::High { 2.0 } else { 0.0 };
        self.params[3] = on;
        self
    }
    pub fn quality(&self) -> Quality {
        match (self.params[1] > 0.5, self.params[2] > 0.5) {
            (false, _) => Quality::Off,
            (true, false) => Quality::Medium,
            (true, true) => Quality::High,
        }
    }
    /// Section box: everything outside it is not drawn (and casts no shadow).
    pub fn with_clip(mut self, b: Option<Aabb>) -> Self {
        match b {
            Some(b) => {
                self.clip_min = b.min.extend(1.0).into();
                self.clip_max = b.max.extend(1.0).into();
            }
            None => self.clip_min[3] = 0.0,
        }
        self
    }
    /// The box turned about Z (call after `with_clip`) and the plane at any angle.
    pub fn with_cut(mut self, turn: f32, plane: Option<crate::HalfSpace>) -> Self {
        self.cut_plane = plane.map_or([0.0; 4], |h| h.n.extend(h.d).into());
        let (s, c) = turn.sin_cos();
        let mid = |k: usize| (self.clip_min[k] + self.clip_max[k]) * 0.5;
        self.cut_turn = if turn == 0.0 || self.clip_min[3] < 0.5 {
            [0.0; 4]
        } else {
            [c, s, mid(0), mid(1)]
        };
        self
    }
    /// A section box or plane hides part of the model.
    pub fn is_cut(&self) -> bool {
        self.clip_min[3] > 0.5 || self.cut_plane != [0.0; 4]
    }
    /// What the cut is, for the snapshots that depend on it.
    #[cfg(feature = "gpu")]
    fn cut_key(&self) -> [[f32; 4]; 4] {
        [self.clip_min, self.clip_max, self.cut_plane, self.cut_turn]
    }
    /// Selection and hover highlight by element ranges (curtain wall — mullions and panels).
    pub fn with_ranges(mut self, sel: Option<(u32, u32)>, hover: Option<(u32, u32)>) -> Self {
        let (a, b) = sel.unwrap_or((NO_SELECTION, NO_SELECTION));
        let (c, d) = hover.unwrap_or((NO_SELECTION, NO_SELECTION));
        self.sel = [a, b, c, d];
        self
    }
    /// Selection accent from the theme's sRGB colour.
    pub fn with_accent(mut self, rgb: [u8; 3]) -> Self {
        self.accent = srgb_linear(rgb);
        self
    }
    /// Hover colour from the theme's sRGB colour.
    pub fn with_hover(mut self, rgb: [u8; 3]) -> Self {
        self.hover = srgb_linear(rgb);
        self
    }
}

#[cfg(feature = "gpu")]
/// Group 0 of every pipeline: the frame uniforms and the selection texture.
fn frame_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    sel: &wgpu::TextureView,
    anim: &wgpu::TextureView,
    leaves: &crate::leaves::LeafGpu,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ddc-frame"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(sel),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(anim),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&leaves.view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&leaves.sampler),
            },
        ],
    })
}

fn srgb_linear(rgb: [u8; 3]) -> [f32; 4] {
    let l = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [l(rgb[0]), l(rgb[1]), l(rgb[2]), 1.0]
}

#[cfg(feature = "gpu")]
// compressed vertex (`vpack`): x, y, z inside the cluster and the normal number; the rest is in the run table
const VATTR: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Uint16x4];
#[cfg(feature = "gpu")]
const IATTR: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4];
#[cfg(feature = "gpu")]
const FRAME: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
#[cfg(feature = "gpu")]
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
#[cfg(feature = "gpu")]
const AO: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
#[cfg(feature = "gpu")]
/// The element and the plane of its face seen at every pixel (`fs_seen`).
const SEEN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
#[cfg(feature = "gpu")]
/// Linear light above white: the realistic frame, its accumulation buffer and the bloom chain.
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
#[cfg(feature = "gpu")]
/// The running mean of the samples: 32-bit floats, so 64 small steps add no rounding drift
/// (16-bit blending rounds toward zero on some devices and darkens the mean).
const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
#[cfg(feature = "gpu")]
/// Most bloom levels below the accumulation buffer (half size each, the first at half size).
const BLOOM_LEVELS: usize = 6;

#[cfg(feature = "gpu")]
/// What a frame's targets were allocated for: equal means no reallocation.
#[derive(Clone, Copy, PartialEq)]
struct FrameKey {
    size: (u32, u32),
    samples: u32,
    ao_div: u32,
    ao_on: bool,
    /// Scaled frames are filtered up to the window; full-size ones stay exact.
    filtered: bool,
    shadow_px: u32,
    /// The accumulation path: an HDR frame, the accumulation buffer at `out` size and bloom.
    hdr: bool,
    out: (u32, u32),
}

#[cfg(feature = "gpu")]
impl FrameKey {
    fn format(&self) -> wgpu::TextureFormat {
        if self.hdr {
            HDR
        } else {
            FRAME
        }
    }
}

#[cfg(feature = "gpu")]
/// Targets of the accumulation path: the running mean of the samples at window size and the
/// bloom chain below it, with the bind groups of their passes.
struct HdrFrame {
    /// The mean in two buffers: every frame writes the one the last frame (`Frame::last_k`) did not and reads that one.
    accum: [wgpu::TextureView; 2],
    bloom: Vec<wgpu::TextureView>,
    /// Per written buffer: the composite with the other buffer as the mean so far.
    resolve_bg: [wgpu::BindGroup; 2],
    /// Per written buffer: its first bloom level.
    down0_bg: [wgpu::BindGroup; 2],
    /// Source of level k + 1: level k.
    down_bg: Vec<wgpu::BindGroup>,
    /// Source of level k: level k + 1 (the last level has none).
    up_bg: Vec<wgpu::BindGroup>,
    /// Per buffer holding the latest mean.
    present_bg: [wgpu::BindGroup; 2],
}

#[cfg(feature = "gpu")]
/// Pipelines of the accumulation path; `None` on devices that cannot render to `HDR`.
struct HdrPipes {
    /// The composite (outline, edge smoothing) of the sample mixed into the mean so far.
    resolve: wgpu::RenderPipeline,
    down0: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    /// Bloom, tone curve and sky to the window.
    present: wgpu::RenderPipeline,
}

#[cfg(feature = "gpu")]
/// Sizes of the bloom levels for an accumulation buffer of `out`: halves down to 4 pixels.
fn bloom_sizes(out: (u32, u32)) -> Vec<(u32, u32)> {
    let mut v = vec![];
    let mut s = (out.0.div_ceil(2), out.1.div_ceil(2));
    while v.len() < BLOOM_LEVELS && s.0 >= 4 && s.1 >= 4 {
        v.push(s);
        s = (s.0.div_ceil(2), s.1.div_ceil(2));
    }
    if v.is_empty() {
        v.push((s.0.max(1), s.1.max(1)));
    }
    v
}

#[cfg(feature = "gpu")]
/// Internal frame targets. Replacing a `Frame` releases the old textures with its views.
struct Frame {
    key: FrameKey,
    depth1: wgpu::TextureView,
    /// Element seen at every pixel of the pre-pass: whose edges may show there.
    seen: wgpu::TextureView,
    ao: wgpu::TextureView,
    /// Multisampled colour; `None` at 1x, where the main pass draws into `color` directly.
    msaa: Option<wgpu::TextureView>,
    msaa_depth: wgpu::TextureView,
    color: wgpu::TextureView,
    /// `color` is new and has never been cleared (see `init_resolve_target`).
    fresh: bool,
    /// Per written buffer k: reads the mean in accumulation buffer 1 - k.
    main_bg: [wgpu::BindGroup; 2],
    /// How far back an edge can still show, and what the pass that fills it reads (software only).
    gate: wgpu::TextureView,
    gate_bg: Option<wgpu::BindGroup>,
    ssao_bg: wgpu::BindGroup,
    comp_bg: wgpu::BindGroup,
    /// The accumulation path's targets (`key.hdr`).
    hdr: Option<HdrFrame>,
    /// The accumulation buffer the last frame wrote (0 or 1): the next one writes the other and
    /// reads this one, a sample of a still frame and a moving frame alike.
    last_k: u32,
    /// The last frame is in `last_k` and can be read as the frame before: its camera, and what
    /// else makes its light differ (content generations, look, exposure).
    prev_ok: bool,
    prev_vp: [[f32; 4]; 4],
    prev_gen: (u64, u32),
    prev_look: [[f32; 4]; 9],
}

#[cfg(feature = "gpu")]
struct Layouts {
    main: wgpu::BindGroupLayout,
    ssao: wgpu::BindGroupLayout,
    comp: wgpu::BindGroupLayout,
    /// One filtered source (bloom steps).
    bloom: wgpu::BindGroupLayout,
    /// The composite's sources and the mean so far (unfiltered).
    resolve: wgpu::BindGroupLayout,
    /// The mean (unfiltered) and a sampler: the first bloom step.
    bloom0: wgpu::BindGroupLayout,
    /// The mean (unfiltered), a sampler and the bloom.
    present: wgpu::BindGroupLayout,
    lin: wgpu::Sampler,
    near: wgpu::Sampler,
    cmp: wgpu::Sampler,
}

#[cfg(feature = "gpu")]
/// Main-pass pipelines of one sample count, built when first needed. The realistic one has its
/// own module and may fail alone.
struct MainSet {
    samples: u32,
    format: wgpu::TextureFormat,
    mesh: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    /// See-through faces and their edges; a lean start builds them for the first x-ray frame.
    xray: Option<[wgpu::RenderPipeline; 2]>,
    xray_failed: bool,
    /// Faces of ghost categories; built when a view first asks for them.
    ghost: Option<wgpu::RenderPipeline>,
    /// The device refused `ghost`: not asked again.
    ghost_failed: bool,
    real: Option<wgpu::RenderPipeline>,
    /// Extras compiled into `real` and `real_glass`.
    looks: Looks,
    /// Realistic glass with its glint in linear light; HDR sets only.
    real_glass: Option<wgpu::RenderPipeline>,
}

/// Model passes and draw calls of the last frame drawn (not of the ones skipped at rest).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub passes: u32,
    pub shadow: u32,
    pub prepass: u32,
    pub ghosts: u32,
    pub faces: u32,
    pub lines: u32,
    pub glass: u32,
    /// Full-screen draws of the edge line gate (software adapters).
    pub gate: u32,
}

#[cfg(feature = "gpu")]
/// Per-pixel extras of the realistic style as bits, compiled into its shader or left out of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Looks(pub u8);

#[cfg(feature = "gpu")]
impl Looks {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const ALL: Self = Self(15);
    /// The switches in realistic.wgsl, bit by bit.
    pub(crate) const NAMES: [&'static str; 4] = ["LOOK_FINISH", "LOOK_GRAIN", "LOOK_GLOW", "LOOK_BARS"];

    fn of(fx: &FrameFx) -> Self {
        if fx.looks { Self::ALL } else { Self::NONE }
    }

    fn apply(self, src: &str) -> String {
        let mut out = src.to_owned();
        for (_, name) in Self::NAMES.iter().enumerate().filter(|(k, _)| self.0 >> k & 1 == 0) {
            out = out.replace(&format!("const {name}: bool = true;"), &format!("const {name}: bool = false;"));
        }
        out
    }
}

#[cfg(feature = "gpu")]
/// What the model programs are compiled for. A richer set draws the same pixels as a leaner one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Feat {
    cut: bool,
    /// `SUN_MAPS` of common.wgsl.
    sun: u8,
}

#[cfg(all(test, feature = "gpu"))]
thread_local! {
    /// The full programs whatever the view needs, to compare pictures.
    pub(crate) static FULL_PROGRAMS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(feature = "gpu")]
impl Feat {
    const FULL: Self = Self { cut: true, sun: 2 };

    fn of(u: &FrameUniforms, fx: &FrameFx, drawn_cascades: f32) -> Self {
        #[cfg(test)]
        if FULL_PROGRAMS.get() {
            return Self::FULL;
        }
        let sun = if !(fx.shadows && fx.shadow_px > 0) {
            0
        } else if fx.cascades > 1 || drawn_cascades > 1.5 {
            2
        } else {
            1
        };
        Self { cut: u.is_cut(), sun }
    }

    fn covers(self, need: Self) -> bool {
        (self.cut || !need.cut) && self.sun >= need.sun
    }

    fn constants(self) -> [(&'static str, f64); 2] {
        let b = |v: bool| f64::from(u8::from(v));
        [("HAS_CUT", b(self.cut)), ("SUN_MAPS", f64::from(self.sun))]
    }
}

/// The programs of one `Feat` while another is in use.
#[cfg(feature = "gpu")]
struct Geo {
    shadow: wgpu::RenderPipeline,
    prepass: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    sets: Vec<MainSet>,
}

#[cfg(feature = "gpu")]
#[derive(Clone, Copy)]
struct P<'a> {
    feat: Feat,
    layout: &'a wgpu::PipelineLayout,
    module: &'a wgpu::ShaderModule,
    entry: (&'a str, Option<&'a str>),
    mesh: bool,
    topology: wgpu::PrimitiveTopology,
    color: Option<(wgpu::TextureFormat, Option<wgpu::BlendState>)>,
    depth: Option<(wgpu::TextureFormat, bool, wgpu::CompareFunction)>,
    bias: wgpu::DepthBiasState,
    samples: u32,
}

#[cfg(feature = "gpu")]
fn build_pipeline(device: &wgpu::Device, p: P) -> wgpu::RenderPipeline {
    let mesh_buffers = [
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &VATTR,
        },
        wgpu::VertexBufferLayout {
            array_stride: 64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &IATTR,
        },
    ];
    let targets = [p.color.map(|(format, blend)| wgpu::ColorTargetState {
        format,
        blend,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let constants = p.feat.constants();
    // the full set is the defaults: none are passed, so a module without overrides takes `FULL`
    let constants: &[_] = if p.feat == Feat::FULL { &[] } else { &constants };
    let options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(p.entry.0),
        layout: Some(p.layout),
        vertex: wgpu::VertexState {
            module: p.module,
            entry_point: Some(p.entry.0),
            compilation_options: options.clone(),
            buffers: if p.mesh { &mesh_buffers } else { &[] },
        },
        fragment: p.entry.1.map(|e| wgpu::FragmentState {
            module: p.module,
            entry_point: Some(e),
            compilation_options: options.clone(),
            targets: if p.color.is_some() { &targets } else { &[] },
        }),
        primitive: wgpu::PrimitiveState {
            topology: p.topology,
            ..Default::default()
        },
        depth_stencil: p
            .depth
            .map(|(format, write, compare)| wgpu::DepthStencilState {
                format,
                depth_write_enabled: write,
                depth_compare: compare,
                stencil: Default::default(),
                bias: p.bias,
            }),
        multisample: wgpu::MultisampleState {
            count: p.samples,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview: None,
        cache: None,
    })
}

#[cfg(feature = "gpu")]
/// All of `ps` at once, one thread each: the DX12 shader compiler takes ~0.2 s per pipeline on
/// one core. Error scopes belong to the device, not the thread, so one scope covers the batch;
/// `None` if anything in it was rejected (the caller then builds one by one to see what).
fn build_parallel(device: &wgpu::Device, ps: &[P]) -> Option<Vec<wgpu::RenderPipeline>> {
    // no threads in the browser, and GL has one context per device: the caller builds one by one
    if cfg!(target_arch = "wasm32") || is_gl(device) {
        return None;
    }
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let out: Vec<wgpu::RenderPipeline> = std::thread::scope(|s| {
        let hs: Vec<_> = ps
            .iter()
            .map(|&p| s.spawn(move || build_pipeline(device, p)))
            .collect();
        hs.into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    pollster::block_on(device.pop_error_scope())
        .is_none()
        .then_some(out)
}

#[cfg(feature = "gpu")]
fn is_gl(device: &wgpu::Device) -> bool {
    #[cfg(any(windows, target_os = "linux"))]
    // SAFETY: only asks which backend the device is; the raw device is not used
    return unsafe { device.as_hal::<wgpu::hal::api::Gles, _, _>(|d| d.is_some()) };
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = device;
        false
    }
}

#[cfg(feature = "gpu")]
fn is_dx12(device: &wgpu::Device) -> bool {
    #[cfg(windows)]
    // SAFETY: only asks which backend the device is; the raw device is not used
    return unsafe { device.as_hal::<wgpu::hal::api::Dx12, _, _>(|d| d.is_some()) };
    #[cfg(not(windows))]
    {
        let _ = device;
        false
    }
}

#[cfg(feature = "gpu")]
/// Runs `f` inside an error scope; false means the device rejected what it made.
pub(crate) fn scoped<T>(device: &wgpu::Device, filter: wgpu::ErrorFilter, f: impl FnOnce() -> T) -> (T, bool) {
    device.push_error_scope(filter);
    let v = f();
    let ok = pollster::block_on(device.pop_error_scope()).is_none();
    (v, ok)
}

#[cfg(feature = "gpu")]
/// The realistic faces and, for the HDR frame, their glass.
fn real_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    samples: u32,
    format: wgpu::TextureFormat,
    feat: Feat,
) -> (wgpu::RenderPipeline, Option<wgpu::RenderPipeline>) {
    let faces = P {
        feat,
        layout,
        module,
        entry: ("vs_real", Some("fs_real")),
        mesh: true,
        topology: wgpu::PrimitiveTopology::TriangleList,
        color: Some((format, None)),
        depth: Some((DEPTH, true, wgpu::CompareFunction::Greater)),
        bias: Default::default(),
        samples,
    };
    // blended, no depth write, as the shared glass pipeline
    let glass = (format == HDR).then(|| P {
        entry: ("vs", Some("fs_glass_real")),
        color: Some((format, Some(wgpu::BlendState::ALPHA_BLENDING))),
        depth: Some((DEPTH, false, wgpu::CompareFunction::Greater)),
        bias: Default::default(),
        ..faces
    });
    (build_pipeline(device, faces), glass.map(|g| build_pipeline(device, g)))
}

#[cfg(feature = "gpu")]
/// Sun shadow, pre-pass and the pre-pass of the ground.
fn depth_programs<'a>(layout: &'a wgpu::PipelineLayout, shader: &'a wgpu::ShaderModule, feat: Feat) -> [P<'a>; 3] {
    let tri = wgpu::PrimitiveTopology::TriangleList;
    // reversed depth: nearer is greater
    let less = wgpu::CompareFunction::Greater;
    let shadow = P {
        feat,
        layout,
        module: shader,
        entry: ("vs_light", Some("fs_clip")),
        mesh: true,
        topology: tri,
        color: None,
        depth: Some((DEPTH, true, less)),
        // true depths: the lookup allows for the slope of the face being lit (`sun_light_at`)
        bias: Default::default(),
        samples: 1,
    };
    let prepass = P {
        entry: ("vs", Some("fs_seen")),
        color: Some((SEEN, None)),
        ..shadow
    };
    let ground = P {
        entry: ("vs_ground", Some("fs_seen_ground")),
        mesh: false,
        ..prepass
    };
    [shadow, prepass, ground]
}

#[cfg(feature = "gpu")]
/// Pipeline layouts of the accumulation path.
struct HdrLayouts<'a> {
    resolve: &'a wgpu::PipelineLayout,
    bloom0: &'a wgpu::PipelineLayout,
    bloom: &'a wgpu::PipelineLayout,
    present: &'a wgpu::PipelineLayout,
}

#[cfg(feature = "gpu")]
/// The accumulation path's pipelines, or `None` where the device refuses `HDR` targets: GL (float
/// targets and their blending are extensions there) and any device that rejects a probe target.
/// Without them frames go to the window as before, one sample, no bloom.
fn hdr_pipelines(device: &wgpu::Device, post: &wgpu::ShaderModule, l: HdrLayouts<'_>, t: Targets) -> Option<HdrPipes> {
    if is_gl(device) {
        return None;
    }
    let ((), probe_ok) = scoped(device, wgpu::ErrorFilter::Validation, || {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        drop(target(device, "ddc-hdr-probe", (4, 4), HDR, 1, usage));
        drop(target(device, "ddc-hdr-probe-ms", (4, 4), HDR, 4, wgpu::TextureUsages::RENDER_ATTACHMENT));
        drop(target(device, "ddc-accum-probe", (4, 4), ACCUM, 1, usage));
    });
    if !probe_ok {
        return None;
    }
    use wgpu::{BlendComponent, BlendFactor, BlendOperation, BlendState};
    let add = BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    };
    let full = |layout, entry, color| P {
        feat: Feat::FULL,
        layout,
        module: post,
        entry: ("vs_full", Some(entry)),
        mesh: false,
        topology: wgpu::PrimitiveTopology::TriangleList,
        color: Some(color),
        depth: None,
        bias: Default::default(),
        samples: 1,
    };
    let ps = [
        full(l.resolve, "fs_resolve", (ACCUM, None)),
        full(l.bloom0, "fs_bloom_down0", (HDR, None)),
        full(l.bloom, "fs_bloom_down", (HDR, None)),
        full(l.bloom, "fs_bloom_up", (HDR, Some(BlendState { color: add, alpha: add }))),
        P {
            depth: t.depth.map(|f| (f, false, wgpu::CompareFunction::Always)),
            samples: t.samples.max(1),
            ..full(l.present, "fs_present", (t.color, Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING)))
        },
    ];
    let built = build_parallel(device, &ps).or_else(|| {
        let (v, ok) = scoped(device, wgpu::ErrorFilter::Validation, || {
            ps.iter().map(|&p| build_pipeline(device, p)).collect::<Vec<_>>()
        });
        ok.then_some(v)
    })?;
    let [resolve, down0, down, up, present]: [wgpu::RenderPipeline; 5] = built.try_into().ok()?;
    Some(HdrPipes { resolve, down0, down, up, present })
}

#[cfg(feature = "gpu")]
/// Sample counts of the main sets built with the renderer (`FrameFx::samples` is 1 or 4).
const WARM_SAMPLES: [u32; 2] = [1, 4];

#[cfg(feature = "gpu")]
impl MainSet {
    fn build(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        samples: u32,
        format: wgpu::TextureFormat,
        feat: Feat,
        with_xray: bool,
    ) -> Self {
        let faces = Self::descs(layout, module, samples, format, feat);
        let mut ps = faces.to_vec();
        if with_xray {
            ps.extend(Self::xray_descs(faces[0]));
        }
        let built = build_parallel(device, &ps)
            .unwrap_or_else(|| ps.iter().map(|&p| build_pipeline(device, p)).collect());
        Self::of(samples, format, with_xray, &mut built.into_iter())
    }

    /// The set of programs built from `descs` and, `with_xray`, `xray_descs`, in that order.
    fn of(
        samples: u32,
        format: wgpu::TextureFormat,
        with_xray: bool,
        built: &mut impl Iterator<Item = wgpu::RenderPipeline>,
    ) -> Self {
        let mut next = || built.next().unwrap_or_else(|| unreachable!("one per descriptor"));
        let (mesh, glass, lines, ground) = (next(), next(), next(), next());
        let xray = with_xray.then(|| [next(), next()]);
        Self {
            samples,
            format,
            mesh,
            glass,
            lines,
            ground,
            xray,
            xray_failed: false,
            ghost: None,
            ghost_failed: false,
            real: None,
            looks: Looks::NONE,
            real_glass: None,
        }
    }

    /// mesh, glass, lines, ground
    fn descs<'a>(
        layout: &'a wgpu::PipelineLayout,
        module: &'a wgpu::ShaderModule,
        samples: u32,
        format: wgpu::TextureFormat,
        feat: Feat,
    ) -> [P<'a>; 4] {
        let tri = wgpu::PrimitiveTopology::TriangleList;
        // reversed depth: nearer is greater
        let less = wgpu::CompareFunction::Greater;
        let less_eq = wgpu::CompareFunction::GreaterEqual;
        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let none = wgpu::DepthBiasState::default();
        let mp = |entry, mesh, topology, color, depth: (bool, wgpu::CompareFunction), bias| P {
            feat,
            layout,
            module,
            entry,
            mesh,
            topology,
            color: Some((format, color)),
            depth: Some((DEPTH, depth.0, depth.1)),
            bias,
            samples,
        };
        [
            // faces keep their true depth: pushed back by their slope they would give way to what lies
            // centimetres inside them. `fs_line` brings the edges forward instead
            mp(("vs", Some("fs")), true, tri, None, (true, less), none),
            mp(
                ("vs", Some("fs_glass")),
                true,
                tri,
                blend,
                (false, less),
                none,
            ),
            mp(
                ("vs", Some("fs_line")),
                true,
                wgpu::PrimitiveTopology::LineList,
                blend,
                (true, less_eq),
                none,
            ),
            mp(
                ("vs_ground", Some("fs_ground")),
                false,
                tri,
                blend,
                (false, less_eq),
                // at the true depth of the faces: the opaque meadow stays under a slab that lies on it
                none,
            ),
        ]
    }

    /// X-ray faces and x-ray edges of the set that `mesh` belongs to.
    fn xray_descs(mesh: P<'_>) -> [P<'_>; 2] {
        let color = mesh.color.map(|(format, _)| (format, Some(wgpu::BlendState::ALPHA_BLENDING)));
        let faces = P {
            entry: ("vs", Some("fs_xray")),
            color,
            depth: Some((DEPTH, false, wgpu::CompareFunction::GreaterEqual)),
            ..mesh
        };
        let edges = P {
            topology: wgpu::PrimitiveTopology::LineList,
            color,
            depth: Some((DEPTH, false, wgpu::CompareFunction::Always)),
            ..mesh
        };
        [faces, edges]
    }
}

#[cfg(feature = "gpu")]
/// One WGSL source and, on GL, a module of its own for every lean `Feat`: wgpu's GL backend keys a
/// linked program by module and entry point, not by the override constants, so through a shared
/// module a later set gets the first set's program back (a section box that clips nothing).
struct Module {
    full: wgpu::ShaderModule,
    label: &'static str,
    /// Kept only where lean sets need their own module.
    source: Option<String>,
    lean: std::sync::Mutex<std::collections::HashMap<Feat, wgpu::ShaderModule>>,
}

#[cfg(feature = "gpu")]
impl Module {
    fn new(device: &wgpu::Device, label: &'static str, source: String) -> Self {
        let per_feat = cfg!(target_arch = "wasm32") || is_gl(device);
        let kept = per_feat.then(|| source.clone());
        let full = Self::make(device, label, source);
        Self { full, label, source: kept, lean: Default::default() }
    }

    fn make(device: &wgpu::Device, label: &str, source: String) -> wgpu::ShaderModule {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        })
    }

    /// The module to build the programs of `feat` from.
    fn of(&self, device: &wgpu::Device, feat: Feat) -> wgpu::ShaderModule {
        match &self.source {
            Some(source) if feat != Feat::FULL => self
                .lean
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(feat)
                .or_insert_with(|| Self::make(device, self.label, source.clone()))
                .clone(),
            _ => self.full.clone(),
        }
    }
}

#[cfg(feature = "gpu")]
pub struct Renderer {
    sets: Vec<MainSet>,
    failed_samples: Vec<(u32, wgpu::TextureFormat)>,
    /// The last `ensure_set` found its programs still being linked (browser only).
    linking: bool,
    shader: Module,
    main_layout: wgpu::PipelineLayout,
    /// Of the depth programs, for every `Feat`: one layout, so a rebuilt set cannot drift from the first.
    depth_layout: wgpu::PipelineLayout,
    /// The main layout plus the texture group; only the realistic pipeline uses it.
    real_layout: wgpu::PipelineLayout,
    tex: crate::texture_gpu::TextureBank,
    tex_seen: u64,
    /// Revision and rows of the painted layers: the flat styles need them without any picture.
    paint_seen: u64,
    paint: crate::texture::PaintRows,
    anchor_seen: u64,
    /// Meshes of the last scene whose round bodies are not yet looked for.
    round_src: Option<(Vec<std::sync::Arc<crate::scene::SceneMesh>>, Vec<crate::chunks::Instanced>)>,
    round_cache: crate::round::RoundCache,
    /// Point clouds: the points of the next frame and their GPU copy.
    points_next: Option<crate::points::PointFrame>,
    points: crate::points::PointPass,
    /// Contours and hatch of the section fills of the scene.
    cut: crate::cutlines::CutPass,
    points_drawn: u64,
    /// Order-independent glass (weighted-blended); the ordered glass pass is its fallback.
    oit: oit::Oit,
    /// This view's targets for it.
    oit_view: oit::OitView,
    /// Hidden edges leave early on a software adapter.
    line_gate: line_gate::LineGate,
    /// Frames whose glass went through `oit` (tests).
    pub(crate) oit_frames: u64,
    real_module: Option<(Looks, Module)>,
    /// Extras to compile in whatever the level, for measurements.
    pub(crate) looks: Option<Looks>,
    limits: Limits,
    /// Software rasteriser: no extra per-pixel passes.
    cpu: bool,
    /// Started on lean programs: sets for other views are linked as they are asked for.
    lean: bool,
    health: Health,
    /// Budgets of the next frames; `None` derives them from `FrameUniforms::quality`.
    fx: Option<FrameFx>,
    /// Lives apart from `Frame`: a scale step must not redraw the shadow map.
    shadow_map: Option<(u32, wgpu::TextureView)>,
    /// What `shadow_pipeline`, the pre-pass and `sets` are compiled for.
    feat: Feat,
    spare: std::collections::HashMap<Feat, Geo>,
    refused: std::collections::HashSet<Feat>,
    /// Program sets linked after the start.
    #[cfg(test)]
    geo_builds: std::cell::Cell<u32>,
    shadow_pipeline: wgpu::RenderPipeline,
    prepass_pipeline: wgpu::RenderPipeline,
    prepass_ground: wgpu::RenderPipeline,
    ssao_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    /// The accumulation path; `None` where `HDR` targets are refused (then frames go out as before).
    hdr_pipes: Option<HdrPipes>,
    layouts: Layouts,
    frame: Option<Frame>,
    /// Samples of the still frame in the accumulation buffer, and the count it converges to.
    accum: crate::accum::Accum,
    accum_max: u32,
    /// Fewest samples a converging frame stops at on this adapter (software rasteriser).
    pub(crate) accum_cap: Option<u32>,
    /// A fixed shift of the whole picture, output pixels (`set_nudge`).
    nudge: (f32, f32),
    /// Sun shadows are drawn (by the quality of the last frame).
    pub shadow: bool,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Group 0 layout: re-creating the selection texture rebuilds `bind_group` with it.
    frame_bgl: wgpu::BindGroupLayout,
    no_groups: NoGroups,
    /// The whole selection (`selset`), uploaded on change.
    sel: crate::selset::SelGpu,
    /// Show-as-built animation state (`reveal`); idle while no timeline is set.
    anim: crate::reveal::AnimGpu,
    /// Leaf card pictures (`leaves`), uploaded with the first frame.
    leaves: crate::leaves::LeafGpu,
    reveal_rev: u64,
    /// Meshes in chunks by cell: partial upload, culling, level of detail (`chunks`).
    pub chunks: crate::chunks::Chunks,
    bounds: Option<Aabb>,
    /// Height of the open ground (`Scene::grade`).
    grade: f32,
    /// Occlusion culling (enabled by the app), previous frame's camera, shadow-map key.
    hiz: Option<crate::hiz::HizCapture>,
    last_cam: Option<(Mat4, Vec3)>,
    shadow_key: Option<crate::shadow_maps::ShadowKey>,
    /// `shadow_key` of the plain sun (sample 0): what the map stands for, whichever sample of the
    /// sun's disc it holds.
    shadow_base: Option<crate::shadow_maps::ShadowKey>,
    /// What the last frame drew: uniforms (camera, style, section box), size, chunk generation
    /// and uploads, selection generation.
    rest_key: Option<RestKey>,
    /// Foliage time of the still frame being gathered.
    still_wind: f32,
    /// Foliage time of the last frame drawn.
    #[cfg(test)]
    pub(crate) drawn_wind: f32,
    /// Frames actually drawn (the resting ones skipped are not counted).
    redraws: u64,
    /// Sun shadow maps drawn.
    shadow_draws: u64,
    /// Maps of the atlas drawn so far.
    shadow_maps: u64,
    shadow_drawn: crate::shadow_maps::Drawn,
    /// Clears one map of the atlas; built when first needed, `Some(None)` where refused.
    shadow_clear: Option<Option<wgpu::RenderPipeline>>,
    /// The scene has leaves.
    leafy: bool,
    scene_serial: u64,
    elem_boxes: Option<(u64, std::sync::Arc<[crate::scene::Aabb]>)>,
    work: Work,
    /// Benchmark: an idle frame is redrawn, otherwise the idle phase would measure empty frames.
    pub redraw_at_rest: bool,
    /// The 3D view the fields above belong to; the other views wait in `parked`.
    view: u32,
    parked: std::collections::HashMap<u32, ViewState>,
    /// Bumped when the selection texture is re-created; `bg_epoch` is that of `bind_group`.
    sel_epoch: u64,
    bg_epoch: u64,
    /// Cascades in the current view's shadow atlas.
    shadow_n: u32,
    /// Shadow-pass groups per view and cascade, with the selection epoch they were made for.
    csm_groups: std::collections::HashMap<u32, (u64, Vec<(wgpu::Buffer, wgpu::BindGroup)>)>,
}

#[cfg(feature = "gpu")]
/// Per-view state of a 3D view that is not the one `prepare` works on now.
struct ViewState {
    frame: Option<Frame>,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    bg_epoch: u64,
    hiz: Option<crate::hiz::HizCapture>,
    last_cam: Option<(Mat4, Vec3)>,
    rest_key: Option<RestKey>,
    still_wind: f32,
    motion: crate::perf::Motion,
    fx: Option<FrameFx>,
    /// The frame's bind groups hold this view's own shadow map.
    shadow_map: Option<(u32, wgpu::TextureView)>,
    shadow_n: u32,
    shadow_key: Option<crate::shadow_maps::ShadowKey>,
    shadow_base: Option<crate::shadow_maps::ShadowKey>,
    shadow_drawn: crate::shadow_maps::Drawn,
    accum: crate::accum::Accum,
    accum_max: u32,
    oit_view: oit::OitView,
}

#[cfg(feature = "gpu")]
// uniforms, size, chunk generation, upload epoch, selection-set generation
type RestKey = (Vec<u8>, (u32, u32), u64, u64, u32, u32);

#[cfg(feature = "gpu")]
fn uniform_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ddc-frame"),
        size: std::mem::size_of::<FrameUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(feature = "gpu")]
fn leafy(scene: &Scene) -> bool {
    let leaf = |m: &crate::scene::SceneMesh| crate::scene::is_foliage(m.tag);
    scene.meshes.iter().any(|m| leaf(m)) || scene.instanced.iter().any(|g| leaf(&g.proto))
}

#[cfg(feature = "gpu")]
/// The depth snapshot is not always usable: section, x-ray, wireframe and semi-transparent categories
/// show what the depth considers occluded; underground the ground itself occludes.
fn occlusion_allowed(u: &FrameUniforms, ground: f32) -> bool {
    !u.is_cut()
        && u.style[0] <= 2.5
        && u.eye[2] > ground
        && u.cats.iter().flatten().all(|&c| c == 0.0 || c >= 1.0)
}

#[cfg(feature = "gpu")]
/// Placements are tested against depth only where the pre-pass holds every sample of the picture:
/// it has one sample a pixel, so a multisampled frame, moving or still, could lose what covers
/// only some samples of a pixel. Such frames are culled by the frustum alone.
fn placement_occlusion(depth_usable: bool, samples: u32) -> bool {
    depth_usable && samples == 1
}

#[cfg(feature = "gpu")]
impl Renderer {
    pub fn new(device: &wgpu::Device, t: Targets, scene: &Scene) -> Self {
        Self::with_start(device, t, scene, Feat::FULL, &WARM_SAMPLES)
    }

    /// `new` for a known adapter: a software rasteriser and the browser start on lean programs.
    pub fn new_on(device: &wgpu::Device, t: Targets, scene: &Scene, info: &wgpu::AdapterInfo) -> Self {
        let cpu = crate::perf::GpuClass::of(info.device_type) == crate::perf::GpuClass::Cpu;
        // the standard view: nothing cut; a single shadow map on GL and in the browser
        let sun = if cfg!(target_arch = "wasm32") || is_gl(device) { 1 } else { 2 };
        let start = if cpu || cfg!(target_arch = "wasm32") { Feat { cut: false, sun } } else { Feat::FULL };
        // without a card the app draws one sample: a 4-sample set waits for a view that asks for it
        let warm: &[u32] = if cpu { &[1] } else { &WARM_SAMPLES };
        let mut r = Self::with_start(device, t, scene, start, warm);
        r.set_adapter(info);
        r
    }

    fn with_start(device: &wgpu::Device, t: Targets, scene: &Scene, start: Feat, warm: &[u32]) -> Self {
        // a failed module or pipeline must not reach the device's fatal error handler
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let common = include_str!("common.wgsl");
        let module = |label, body: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(format!("{common}\n{body}").into()),
            })
        };
        let shader = Module::new(device, "ddc-mesh", format!("{common}\n{}", include_str!("mesh.wgsl")));
        let post = module("ddc-post", include_str!("post.wgsl"));
        let frag = wgpu::ShaderStages::FRAGMENT;
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty,
            count: None,
        };
        let tex = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let depth_tex = tex(wgpu::TextureSampleType::Depth);
        // depth texels are loaded, which GL allows only from a float binding
        let depth_load = tex(wgpu::TextureSampleType::Float { filterable: false });
        let color_tex = tex(wgpu::TextureSampleType::Float { filterable: true });
        let filt = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let bgl = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let frame_bgl = bgl(
            "ddc-frame",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                entry(1, tex(wgpu::TextureSampleType::Uint)),
                // show-as-built animation: read by the vertex stage (offset) and fragments
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: tex(wgpu::TextureSampleType::Float { filterable: false }),
                    count: None,
                },
                // leaf card pictures: cut-out in the depth passes too
                entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(4, filt),
            ],
        );
        let main_bgl = bgl(
            "ddc-main",
            &[
                entry(0, depth_load),
                entry(1, color_tex),
                entry(2, filt),
                entry(3, depth_tex),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                ),
                entry(5, depth_load),
                // the mean of the earlier samples: screen-space reflections of the realistic style
                entry(6, depth_load),
                entry(7, tex(wgpu::TextureSampleType::Uint)),
                entry(8, depth_load),
            ],
        );
        let ssao_bgl = bgl("ddc-ssao", &[entry(0, depth_load)]);
        let comp_bgl = bgl(
            "ddc-comp",
            &[entry(0, depth_load), entry(1, color_tex), entry(2, filt), entry(4, tex(wgpu::TextureSampleType::Uint))],
        );
        let bloom_bgl = bgl("ddc-bloom", &[entry(1, color_tex), entry(2, filt)]);
        let resolve_bgl = bgl(
            "ddc-resolve",
            &[
                entry(0, depth_load),
                entry(1, color_tex),
                entry(2, filt),
                entry(3, depth_load),
                entry(4, tex(wgpu::TextureSampleType::Uint)),
            ],
        );
        let bloom0_bgl = bgl("ddc-bloom0", &[entry(1, depth_load), entry(2, filt)]);
        let present_bgl = bgl("ddc-present", &[entry(1, depth_load), entry(2, filt), entry(3, color_tex)]);
        let sampler = |filter, compare| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: filter,
                min_filter: filter,
                compare,
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                ..Default::default()
            })
        };
        let layouts = Layouts {
            lin: sampler(wgpu::FilterMode::Linear, None),
            near: sampler(wgpu::FilterMode::Nearest, None),
            cmp: sampler(
                wgpu::FilterMode::Linear,
                Some(wgpu::CompareFunction::GreaterEqual),
            ),
            main: main_bgl,
            ssao: ssao_bgl,
            comp: comp_bgl,
            bloom: bloom_bgl,
            resolve: resolve_bgl,
            bloom0: bloom0_bgl,
            present: present_bgl,
        };
        let uniforms = uniform_buffer(device);
        let sel = crate::selset::SelGpu::new(device);
        let anim = crate::reveal::AnimGpu::new(device);
        let leaves = crate::leaves::LeafGpu::new(device);
        let bind_group = frame_group(device, &frame_bgl, &uniforms, &sel.view, &anim.view, &leaves);
        let pl = |groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let tex = crate::texture_gpu::TextureBank::empty(device);
        // every mesh program reads the vertex table of its run at group 3, so the groups below it
        // are part of every layout
        let no_groups = NoGroups::new(device);
        let depth_only = pl(&[&frame_bgl, &no_groups.empty_bgl, &no_groups.empty_bgl, &no_groups.table_bgl]);
        let main_layout = pl(&[&frame_bgl, &layouts.main, &tex.bgl, &no_groups.table_bgl]);
        let real_layout = pl(&[&frame_bgl, &layouts.main, &tex.bgl, &no_groups.table_bgl]);
        let ssao_layout = pl(&[&frame_bgl, &layouts.ssao]);
        let comp_layout = pl(&[&frame_bgl, &layouts.comp]);
        let bloom_layout = pl(&[&frame_bgl, &layouts.bloom]);
        let resolve_layout = pl(&[&frame_bgl, &layouts.resolve]);
        let bloom0_layout = pl(&[&frame_bgl, &layouts.bloom0]);
        let present_layout = pl(&[&frame_bgl, &layouts.present]);
        let tri = wgpu::PrimitiveTopology::TriangleList;
        let start_module = shader.of(device, start);
        let [shadow_p, prepass_p, ground_p] = depth_programs(&depth_only, &start_module, start);
        let ssao_p = P {
            feat: Feat::FULL,
            layout: &ssao_layout,
            module: &post,
            entry: ("vs_full", Some("fs_ssao")),
            mesh: false,
            topology: tri,
            color: Some((AO, None)),
            depth: None,
            bias: Default::default(),
            samples: 1,
        };
        let comp_p = P {
            feat: Feat::FULL,
            layout: &comp_layout,
            module: &post,
            entry: ("vs_full", Some("fs_composite")),
            mesh: false,
            topology: tri,
            color: Some((
                t.color,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )),
            depth: t.depth.map(|f| (f, false, wgpu::CompareFunction::Always)),
            bias: Default::default(),
            samples: t.samples.max(1),
        };
        // the first frame needs the main sets of `warm`:
        // compiled here with the rest, side by side, instead of one by one on that frame
        let mut batch = vec![shadow_p, prepass_p, ground_p, ssao_p, comp_p];
        // a card has x-ray ready as well: linking it on a click would hold the window
        let with_xray = start == Feat::FULL;
        for &s in warm {
            let faces = MainSet::descs(&main_layout, &start_module, s, FRAME, start);
            batch.extend(faces);
            if with_xray {
                batch.extend(MainSet::xray_descs(faces[0]));
            }
        }
        let mut warm_sets = vec![];
        let (shadow_pipeline, prepass_pipeline, prepass_ground, ssao_pipeline, composite_pipeline);
        let (shadow_ok, ssao_ok);
        if let Some(v) = build_parallel(device, &batch) {
            let mut it = v.into_iter();
            let mut next = || it.next().unwrap_or_else(|| unreachable!("one per descriptor"));
            (shadow_pipeline, prepass_pipeline, prepass_ground) = (next(), next(), next());
            (ssao_pipeline, composite_pipeline) = (next(), next());
            for &samples in warm {
                warm_sets.push(MainSet::of(samples, FRAME, with_xray, &mut it));
            }
            (shadow_ok, ssao_ok) = (true, true);
        } else {
            // something was rejected: one by one, so a failed effect turns off only itself
            let one = |p| scoped(device, wgpu::ErrorFilter::Validation, || build_pipeline(device, p));
            let (sp, sok) = one(shadow_p);
            let (ap, aok) = one(ssao_p);
            (shadow_pipeline, ssao_pipeline, shadow_ok, ssao_ok) = (sp, ap, sok, aok);
            prepass_pipeline = build_pipeline(device, prepass_p);
            prepass_ground = build_pipeline(device, ground_p);
            composite_pipeline = build_pipeline(device, comp_p);
        }
        let base_ok = pollster::block_on(device.pop_error_scope()).is_none();
        let hdr_pipes = if base_ok {
            let l = HdrLayouts { resolve: &resolve_layout, bloom0: &bloom0_layout, bloom: &bloom_layout, present: &present_layout };
            hdr_pipelines(device, &post, l, t)
        } else {
            None
        };
        let mut limits = Limits::default();
        // WebGL2: an atlas of two 1024 cascades stays within its texture and memory limits
        if cfg!(target_arch = "wasm32") || is_gl(device) {
            limits.max_cascades = 2;
            limits.max_shadow = limits.max_shadow.min(1024);
        }
        if !shadow_ok {
            limits.max_shadow = 0;
        }
        if !ssao_ok {
            limits.ao = false;
        }
        let health = Health {
            usable: base_ok,
            effects_failed: !shadow_ok || !ssao_ok,
            ..Health::default()
        };
        let mut chunks = crate::chunks::Chunks::default();
        chunks.sync(device, scene);
        Self {
            sets: warm_sets,
            failed_samples: vec![],
            linking: false,
            shader,
            main_layout,
            depth_layout: depth_only,
            real_layout,
            tex,
            tex_seen: 0,
            paint_seen: 0,
            paint: [[0; 4]; crate::texture::MAX_LAYERS / 4],
            anchor_seen: 0,
            round_src: Some((scene.meshes.clone(), scene.instanced.clone())),
            round_cache: Default::default(),
            points_next: None,
            points: crate::points::PointPass::new(),
            cut: {
                let mut cut = crate::cutlines::CutPass::default();
                cut.set(device, &scene.cut_lines);
                cut
            },
            points_drawn: 0,
            oit: Default::default(),
            oit_view: Default::default(),
            line_gate: Default::default(),
            oit_frames: 0,
            real_module: None,
            looks: None,
            limits,
            cpu: false,
            health,
            fx: None,
            shadow_map: None,
            feat: start,
            lean: start != Feat::FULL,
            spare: Default::default(),
            refused: Default::default(),
            #[cfg(test)]
            geo_builds: Default::default(),
            shadow_pipeline,
            prepass_pipeline,
            prepass_ground,
            ssao_pipeline,
            composite_pipeline,
            hdr_pipes,
            layouts,
            frame: None,
            accum: Default::default(),
            accum_max: 1,
            accum_cap: None,
            nudge: (0.0, 0.0),
            shadow: true,
            uniforms,
            bind_group,
            frame_bgl,
            no_groups,
            sel,
            chunks,
            bounds: scene.bounds,
            grade: scene.grade(),
            hiz: None,
            last_cam: None,
            shadow_key: None,
            shadow_base: None,
            rest_key: None,
            still_wind: 0.0,
            #[cfg(test)]
            drawn_wind: 0.0,
            redraws: 0,
            shadow_draws: 0,
            shadow_maps: 0,
            shadow_drawn: Default::default(),
            shadow_clear: None,
            leafy: leafy(scene),
            scene_serial: scene.serial(),
            elem_boxes: None,
            work: Work::default(),
            redraw_at_rest: false,
            view: 0,
            parked: Default::default(),
            anim,
            leaves,
            reveal_rev: 0,
            sel_epoch: 0,
            bg_epoch: 0,
            shadow_n: 1,
            csm_groups: Default::default(),
        }
    }

    /// Makes `slot` the view the next `prepare` draws: each 3D view keeps its own targets,
    /// uniforms, occlusion snapshot and rest frame, so several views share one frame.
    pub fn select_view(&mut self, device: &wgpu::Device, slot: u32) {
        if slot == self.view {
            return;
        }
        let next = match self.parked.remove(&slot) {
            Some(s) => s,
            None => {
                let uniforms = uniform_buffer(device);
                let bind_group = frame_group(
                    device,
                    &self.frame_bgl,
                    &uniforms,
                    &self.sel.view,
                    &self.anim.view,
                    &self.leaves,
                );
                ViewState {
                    frame: None,
                    uniforms,
                    bind_group,
                    bg_epoch: self.sel_epoch,
                    hiz: self.hiz.is_some().then(|| crate::hiz::HizCapture::new(device)),
                    last_cam: None,
                    rest_key: None,
                    still_wind: 0.0,
                    motion: Default::default(),
                    fx: self.fx,
                    shadow_map: None,
                    shadow_n: 1,
                    shadow_key: None,
                    shadow_base: None,
                    shadow_drawn: Default::default(),
                    accum: Default::default(),
                    accum_max: 1,
                    oit_view: Default::default(),
                }
            }
        };
        let mut motion = next.motion;
        self.chunks.swap_motion(&mut motion);
        let old = ViewState {
            frame: self.frame.take(),
            uniforms: std::mem::replace(&mut self.uniforms, next.uniforms),
            bind_group: std::mem::replace(&mut self.bind_group, next.bind_group),
            bg_epoch: self.bg_epoch,
            hiz: std::mem::replace(&mut self.hiz, next.hiz),
            last_cam: self.last_cam.take(),
            rest_key: self.rest_key.take(),
            still_wind: self.still_wind,
            motion,
            fx: std::mem::replace(&mut self.fx, next.fx),
            shadow_map: std::mem::replace(&mut self.shadow_map, next.shadow_map),
            shadow_n: std::mem::replace(&mut self.shadow_n, next.shadow_n),
            shadow_key: std::mem::replace(&mut self.shadow_key, next.shadow_key),
            shadow_base: std::mem::replace(&mut self.shadow_base, next.shadow_base),
            shadow_drawn: std::mem::replace(&mut self.shadow_drawn, next.shadow_drawn),
            accum: std::mem::replace(&mut self.accum, next.accum),
            accum_max: std::mem::replace(&mut self.accum_max, next.accum_max),
            oit_view: std::mem::replace(&mut self.oit_view, next.oit_view),
        };
        self.parked.insert(self.view, old);
        self.frame = next.frame;
        self.last_cam = next.last_cam;
        self.rest_key = next.rest_key;
        self.still_wind = next.still_wind;
        self.bg_epoch = next.bg_epoch;
        self.view = slot;
        // the selection texture was re-created while this view was parked
        if self.bg_epoch != self.sel_epoch {
            self.bind_group = self.frame_group_now(device);
            self.bg_epoch = self.sel_epoch;
        }
    }

    /// Group 0 of the current view from the current uniforms, selection and animation textures.
    fn frame_group_now(&self, device: &wgpu::Device) -> wgpu::BindGroup {
        frame_group(device, &self.frame_bgl, &self.uniforms, &self.sel.view, &self.anim.view, &self.leaves)
    }

    /// One frame of the show-as-built animation (`Timeline::sample`, `sample_tint`); `None`
    /// ends it, and the shaders go back to reading nothing. A changed frame redraws a resting
    /// view because the frame uniforms carry its count and counter.
    pub fn set_reveal(&mut self, frame: Option<(&[crate::reveal::ElemAnim], &[crate::reveal::ElemTint])>) {
        self.anim.state.set(frame);
    }

    /// `set_reveal` for a caller that offers the same frame on every repaint and every view:
    /// a frame with the revision already shown is skipped (0 with `None` ends the animation).
    pub fn set_reveal_rev(
        &mut self,
        rev: u64,
        frame: Option<(&[crate::reveal::ElemAnim], &[crate::reveal::ElemTint])>,
    ) {
        if self.reveal_rev == rev {
            return;
        }
        self.reveal_rev = rev;
        self.anim.state.set(frame);
    }

    /// Elements that stand out while the rest is pale, instead of a reveal frame; the revision is
    /// one count with that of `set_reveal_rev`.
    pub fn set_marked_rev(&mut self, rev: u64, m: &crate::reveal::Marked) {
        if self.reveal_rev == rev {
            return;
        }
        self.reveal_rev = rev;
        self.anim.state.mark(m);
    }

    /// Boxes of the elements (`Scene::element_boxes`) of the scene with this serial: a timeline step
    /// then draws only the shadow maps it reaches. Those of another scene are not used.
    pub fn set_element_boxes(&mut self, serial: u64, boxes: std::sync::Arc<[crate::scene::Aabb]>) {
        self.elem_boxes = Some((serial, boxes));
    }

    /// Rows of the animation texture; 1 is the idle stand-in.
    pub fn reveal_rows(&self) -> u32 {
        self.anim.rows()
    }

    /// The animation is on: its texture is read by the shaders.
    pub fn reveal_active(&self) -> bool {
        self.anim.state.on()
    }

    /// Every view draws its next frame again (new scene, look or textures).
    fn unrest(&mut self) {
        self.rest_key = None;
        for v in self.parked.values_mut() {
            v.rest_key = None;
        }
    }

    /// Drops the targets of a 3D view that is gone.
    pub fn forget_view(&mut self, slot: u32) {
        self.parked.remove(&slot);
        self.chunks.forget_cull_view(slot);
    }

    /// A scene with a model is in: `release_model` has something to let go.
    pub fn holds_model(&self) -> bool {
        self.scene_serial != 0
    }

    /// The model is gone and no other scene is there yet: its geometry, what was fitted to it and
    /// the targets of the views beside the current one go. All of it comes back with a scene.
    pub fn release_model(&mut self, device: &wgpu::Device) {
        self.set_scene(device, &Scene::default());
        (self.round_src, self.round_cache) = (None, Default::default());
        let gone: Vec<u32> = self.parked.keys().copied().collect();
        gone.into_iter().for_each(|slot| self.forget_view(slot));
        self.csm_groups.retain(|k, _| *k == self.view);
        // the renderer may have been the last to hold a mesh
        crate::pick::drop_dead_trees();
        crate::chunk_build::forget_creases();
    }

    /// The view `prepare` drew last.
    pub fn current_view(&self) -> u32 {
        self.view
    }

    /// Frames drawn so far, all views together; a resting view adds none.
    pub fn redraws(&self) -> u64 {
        self.redraws
    }

    /// A map older than the camera or the timeline asks for is on screen: the next frame at rest draws it.
    #[cfg(test)]
    pub(crate) fn owes_shadows(&self) -> bool {
        self.shadow_drawn.held
    }

    /// Single maps of the shadow atlas drawn so far.
    #[cfg(test)]
    pub(crate) fn shadow_maps(&self) -> u64 {
        self.shadow_maps
    }

    /// Sun shadow maps drawn so far: one per still frame, not one per accumulated sample.
    pub fn shadow_draws(&self) -> u64 {
        self.shadow_draws
    }

    pub fn work(&self) -> Work {
        self.work
    }

    /// Pipelines of the main pass built so far, all target formats together.
    pub fn main_pipelines(&self) -> usize {
        let extra = |s: &MainSet| [&s.ghost, &s.real, &s.real_glass].into_iter().flatten().count();
        self.sets.iter().map(|s| 4 + s.xray.as_ref().map_or(0, |x| x.len()) + extra(s)).sum()
    }

    /// Puts another shader in place for the pipelines still to be built; returns the old one.
    #[cfg(test)]
    pub(crate) fn swap_shader(&mut self, m: wgpu::ShaderModule) -> wgpu::ShaderModule {
        std::mem::replace(&mut self.shader.full, m)
    }

    /// Glass target sets made so far, and whether the current view holds one.
    #[cfg(test)]
    pub(crate) fn oit_targets_made(&self) -> u64 {
        self.oit.made
    }

    #[cfg(test)]
    pub(crate) fn oit_held(&self) -> bool {
        self.oit_view.allocated()
    }

    /// 3D views with targets of their own (the current one and the parked ones).
    pub fn view_count(&self) -> usize {
        1 + self.parked.len()
    }

    /// Composites view `slot` prepared this frame.
    pub fn draw_view(&self, pass: &mut wgpu::RenderPass<'_>, slot: u32) {
        if slot == self.view {
            return self.draw(pass);
        }
        if !self.health.usable {
            return;
        }
        let Some(v) = self.parked.get(&slot) else {
            return;
        };
        let Some(f) = v.frame.as_ref() else {
            return;
        };
        self.output(pass, f, &v.bind_group, v.accum);
    }

    /// Occlusion culling from the depth snapshot of earlier frames (needs non-blocking buffer
    /// readback: not for GL).
    /// Shifts every following frame by a part of a pixel; a picture averaged from a grid of
    /// shifts has the edges of a larger one and needs no larger targets.
    pub fn set_nudge(&mut self, dx: f32, dy: f32) {
        self.nudge = (dx, dy);
    }

    pub fn set_occlusion(&mut self, device: &wgpu::Device, on: bool) {
        self.chunks.cfg.occlusion = on;
        if on && self.hiz.is_none() {
            self.hiz = Some(crate::hiz::HizCapture::new(device));
        }
    }

    /// Whole selection as merged element ranges (`selset::merge_ranges`); uploaded by the next
    /// `prepare` only when it differs from the current set.
    pub fn set_selection(&mut self, ranges: std::sync::Arc<[(u32, u32)]>) {
        self.sel.set(ranges);
    }

    /// Elements of the selection or hover the last frame could not draw: not uploaded yet, over
    /// the memory budget, or a box far away. The application outlines them instead.
    pub fn unlit(&self) -> std::sync::Arc<[(u32, u32)]> {
        self.chunks.unlit.clone()
    }

    /// Budgets of the next frames; applies at once, without touching geometry.
    /// Point cloud points of the next frames (`None`: none); see `points::PointFrame`.
    pub fn set_points(&mut self, f: Option<crate::points::PointFrame>) {
        self.points_next = f;
    }

    pub fn set_fx(&mut self, fx: Option<FrameFx>) {
        if self.fx != fx {
            self.fx = fx;
            // the resting shortcut compares uniforms only: a new look must be drawn (the look
            // is the current view's own, the other views keep theirs)
            self.rest_key = None;
        }
    }

    /// Largest sample count the adapter supports for the frame's formats.
    pub fn set_max_samples(&mut self, n: u32) {
        self.limits.max_samples = self.limits.max_samples.min(n.max(1));
    }

    pub fn health(&self) -> Health {
        self.health
    }

    /// Sample count of the current frame targets; `None` before the first frame.
    pub fn frame_samples(&self) -> Option<u32> {
        self.frame.as_ref().map(|f| f.key.samples)
    }

    /// New scene: only chunks with changed content are uploaded to the GPU.
    pub fn set_scene(&mut self, device: &wgpu::Device, scene: &Scene) {
        self.chunks.sync(device, scene);
        self.round_cache.keep_for(&scene.meshes, &scene.instanced);
        self.round_src = Some((scene.meshes.clone(), scene.instanced.clone()));
        self.cut.set(device, &scene.cut_lines);
        self.bounds = scene.bounds;
        self.leafy = leafy(scene);
        self.scene_serial = scene.serial();
        self.elem_boxes = self.elem_boxes.take().filter(|(s, _)| *s == scene.serial());
        self.grade = scene.grade();
        self.unrest();
    }

    /// Depth snapshot of a previous frame usable for a camera `vp` (city layer refinement).
    pub fn occlusion_snapshot(&self, vp: &Mat4) -> Option<&crate::perf::HiZ> {
        self.hiz.as_ref().and_then(|h| h.usable(vp))
    }

    /// GPU bytes of the materials' relief and roughness maps; 0 when no material has one.
    pub fn surface_map_bytes(&self) -> u64 {
        self.tex.map_bytes
    }

    /// Every edge line on any adapter, as pictures that are kept are drawn (export, video, report).
    pub fn set_all_edges(&mut self, all: bool) {
        self.chunks.inst_edge_px = if self.cpu && !all { crate::chunks::SOFT_INST_EDGE_PX } else { 0.0 };
    }

    /// As if the adapter were a software one, or not.
    #[cfg(test)]
    pub(crate) fn set_cpu(&mut self, on: bool) {
        self.cpu = on;
        self.set_all_edges(false);
    }

    /// Frame and memory limits for the actual adapter.
    pub fn set_adapter(&mut self, info: &wgpu::AdapterInfo) {
        let class = crate::perf::GpuClass::of(info.device_type);
        self.cpu = class == crate::perf::GpuClass::Cpu;
        self.set_all_edges(false);
        self.accum_cap = self.cpu.then_some(crate::accum::ACCUM_FRAMES_CPU);
        self.chunks.set_gpu_class(class);
        // GL takes flat values from the last vertex of a triangle, the others — from the first
        self.chunks
            .set_provoke_last(info.backend == wgpu::Backend::Gl);
    }

    /// Placement culling by what the adapter can do (`Adapter::get_downlevel_capabilities`):
    /// compute frustum + depth-pyramid culling with indirect draws, or CPU frustum culling
    /// without compute or on a device opened with too small limits (WebGL2, GL). `DDC_PLACE_CULL=0` or None keeps every placement drawn.
    pub fn set_placement_cull(&mut self, device: &wgpu::Device, down: Option<wgpu::DownlevelFlags>) {
        let off = std::env::var("DDC_PLACE_CULL").is_ok_and(|v| v == "0");
        self.chunks.enable_placement_cull(device, down.filter(|_| !off));
    }

    /// Placement culling is set up (on the GPU or the CPU path).
    pub fn placement_culling(&self) -> bool {
        self.chunks.placement_culling()
    }

    /// Scene instances: each matrix draws the whole mesh once more (the basis for instancing).
    /// Err with a reason when nothing was uploaded (previous instances stay). Matrices past
    /// the device buffer limit are dropped with a logged reason.
    pub fn set_instances(&mut self, device: &wgpu::Device, m: &[Mat4]) -> Result<(), String> {
        let limit = device.limits().max_buffer_size;
        let plan = crate::buflimit::plan_rows(m.len() as u64, 64, limit);
        if plan.rows == 0 {
            return Err(format!(
                "instances refused: {} matrices, buffer limit {limit} bytes",
                m.len()
            ));
        }
        let cols: Vec<[f32; 16]> = m[..plan.rows as usize]
            .iter()
            .map(|m| m.to_cols_array())
            .collect();
        // each chunk holds its own copy (matrix × its compression decode): a size probe
        let probe = crate::chunks::try_buffer(
            device,
            "ddc-instances",
            bytemuck::cast_slice(&cols),
            wgpu::BufferUsages::VERTEX,
        )
        .map_err(|e| format!("instances refused: {e:?}"))?;
        probe.destroy();
        if plan.dropped > 0 {
            eprintln!(
                "instances: {} of {} matrices dropped, buffer limit reached",
                plan.dropped,
                m.len()
            );
        }
        self.chunks.set_globals(cols);
        self.shadow_key = None;
        self.shadow_base = None;
        for v in self.parked.values_mut() {
            v.shadow_key = None;
            v.shadow_base = None;
        }
        self.unrest();
        Ok(())
    }

    pub fn vertex_count(&self) -> u32 {
        self.chunks.vertex_count()
    }

    /// Cascade cameras of the frame (`cascades.rs`) when the atlas holds more than one; the
    /// single map (`light_matrix`) stays the fallback and the far cascade's reach.
    fn set_cascades(&self, u: &mut FrameUniforms, l: Vec3, inv_vp: &Mat4, ground: f32) {
        u.csm_far = [0.0, 0.0, 0.0, 1.0];
        let n = if self.shadow_map.as_ref().is_some_and(|m| m.0 > 1) { self.shadow_n as usize } else { 1 };
        let (Some(b), true) = (self.bounds, n > 1) else {
            return;
        };
        let eye = Vec3::from_slice(&u.eye[..3]);
        let diag = (b.max - b.min).length().max(1.0);
        // the far end: the farthest model corner from the eye, never past the scene
        let mut far = 1.0f32;
        let (mut lo, mut hi) = (b.min, b.max);
        for i in 0..8 {
            let p = Vec3::new(
                if i & 1 == 0 { b.min.x } else { b.max.x },
                if i & 2 == 0 { b.min.y } else { b.max.y },
                if i & 4 == 0 { b.min.z } else { b.max.z },
            );
            far = far.max(p.distance(eye));
            // where the corner's shadow falls on the ground
            if l.z < -1e-3 {
                let g = p + l * ((p.z - ground) / -l.z).max(0.0);
                (lo, hi) = (lo.min(g), hi.max(g));
            }
        }
        // near slices get their own boxes; the last cascade is the single map over everything
        // visible (`light_matrix`), so no visible receiver ever falls outside every box
        let px = self.shadow_map.as_ref().map_or(1, |m| m.0);
        let slices = crate::cascades::near_slices(inv_vp, eye, (b.min, b.max), (lo, hi), far, n);
        // metres across a light box, the wider side
        let width = |m: Mat4| 2.0 / m.row(0).truncate().length().min(m.row(1).truncate().length()).max(1e-9);
        let single = width(Mat4::from_cols_array_2d(&u.light_vp));
        for (i, (d1, corners)) in slices.into_iter().enumerate() {
            // an empty slice, or one no finer than the single map (a small model seen from afar),
            // keeps its place with a zero matrix: the shader finds no point in it, the shadow
            // pass leaves it out
            let fitted = corners.map(|c| crate::cascades::fit_slice(&c, l, px, diag * 2.0));
            u.csm[i] = fitted.filter(|m| width(*m) < single).unwrap_or(Mat4::ZERO).to_cols_array_2d();
            u.csm_far[i] = d1;
        }
        u.csm[n - 1] = u.light_vp;
        u.csm_far[n - 1] = far;
        u.csm_far[3] = n as f32;
    }

    /// One frame group per cascade, each over its own uniforms (the shadow pass reads `light_vp`).
    /// Per view: views prepared into one submission must not share the buffers they write.
    fn ensure_cascade_groups(&mut self, device: &wgpu::Device, n: usize) {
        let epoch = self.sel_epoch;
        if self.csm_groups.get(&self.view).is_some_and(|(e, g)| *e == epoch && g.len() >= n) {
            return;
        }
        let groups = (0..n)
            .map(|_| {
                let buf = uniform_buffer(device);
                let group = frame_group(device, &self.frame_bgl, &buf, &self.sel.view, &self.anim.view, &self.leaves);
                (buf, group)
            })
            .collect();
        self.csm_groups.insert(self.view, (epoch, groups));
    }

    /// Sun camera: orthographic projection over the scene bounds and their projection onto the ground along the light.
    fn light_matrix(&self, l: Vec3, ground: f32, inv_vp: &Mat4, eye: Vec3) -> Mat4 {
        let Some(b) = self.bounds else {
            return Mat4::IDENTITY;
        };
        let c = (b.min + b.max) * 0.5;
        let r = (b.max - b.min).length().max(1.0);
        let view = Mat4::look_at_rh(c - l * r * 2.0, c, Vec3::Z);
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for i in 0..8 {
            let p = Vec3::new(
                if i & 1 == 0 { b.min.x } else { b.max.x },
                if i & 2 == 0 { b.min.y } else { b.max.y },
                if i & 4 == 0 { b.min.z } else { b.max.z },
            );
            let g = p + l * ((p.z - ground) / -l.z).max(0.0);
            for q in [p, g] {
                let v = view.transform_point3(q);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let pad = 0.5;
        // the map covers what the camera can see of the model: a caster outside the view still
        // shadows a visible receiver along the same light ray, so only the sideways extent shrinks
        let (mut xlo, mut xhi) = (Vec2::new(lo.x - pad, lo.y - pad), Vec2::new(hi.x + pad, hi.y + pad));
        if let Some((flo, fhi)) = frustum_light_xy(&view, inv_vp, eye, &b) {
            (xlo, xhi) = fit_light_xy(flo, fhi, xlo, xhi);
        }
        // reversed depth, as for the camera: near plane → 1
        Mat4::orthographic_rh(xlo.x, xhi.x, xlo.y, xhi.y, -lo.z + pad, -hi.z - pad) * view
    }

    /// The pipelines for a sample count and frame format, built once; `None` if the device
    /// rejected them.
    fn ensure_set(&mut self, device: &wgpu::Device, samples: u32, format: wgpu::TextureFormat) -> Option<usize> {
        if let Some(i) = self.sets.iter().position(|s| s.samples == samples && s.format == format) {
            return Some(i);
        }
        if self.failed_samples.contains(&(samples, format)) {
            return None;
        }
        let feat = self.feat;
        let built = crate::prelink::staged(&format!("set {samples} {format:?} {feat:?}"), || {
            scoped(device, wgpu::ErrorFilter::Validation, || {
                MainSet::build(device, &self.main_layout, &self.shader.of(device, feat), samples, format, feat, !self.lean)
            })
        });
        let Some((set, ok)) = built else {
            self.linking = true;
            return None;
        };
        if !ok {
            self.failed_samples.push((samples, format));
            return None;
        }
        self.sets.push(set);
        Some(self.sets.len() - 1)
    }

    /// Puts the programs for `need` in use. `false`: none that can draw this view are linked yet.
    fn ensure_feat(&mut self, device: &wgpu::Device, need: Feat) -> bool {
        // started on the full set (a card outside the browser): linking another one in the frame
        // of the first cut holds the window for seconds
        if !self.lean {
            return true;
        }
        // a set the device refused is replaced by the full one
        let need = if self.refused.contains(&need) { Feat::FULL } else { need };
        if self.feat == need {
            return true;
        }
        let covers = self.feat.covers(need);
        if !self.spare.contains_key(&need) {
            // a leaner set is only a gain: never built in the middle of a drag
            // nor, in the browser on a card, for the shadow level alone: a second link at the start
            let sun_only = self.feat.cut == need.cut && !self.cpu;
            if self.refused.contains(&need) || (covers && (sun_only || self.chunks.moving())) {
                return covers;
            }
            let built = crate::prelink::staged(&format!("programs {need:?}"), || {
                scoped(device, wgpu::ErrorFilter::Validation, || self.build_geo(device, need))
            });
            let Some((geo, ok)) = built else {
                self.unrest();
                return covers;
            };
            if !ok {
                self.refused.insert(need);
                if !covers {
                    // the next frame asks for the full set; refused too: nothing can draw this view
                    self.health.usable &= need != Feat::FULL;
                    self.unrest();
                }
                return covers;
            }
            self.spare.insert(need, geo);
        }
        let Some(mut geo) = self.spare.remove(&need) else {
            return covers;
        };
        std::mem::swap(&mut self.shadow_pipeline, &mut geo.shadow);
        std::mem::swap(&mut self.prepass_pipeline, &mut geo.prepass);
        std::mem::swap(&mut self.prepass_ground, &mut geo.ground);
        std::mem::swap(&mut self.sets, &mut geo.sets);
        self.spare.insert(std::mem::replace(&mut self.feat, need), geo);
        true
    }

    /// Every program in use now, compiled for `feat`.
    fn build_geo(&self, device: &wgpu::Device, feat: Feat) -> Geo {
        #[cfg(test)]
        self.geo_builds.set(self.geo_builds.get() + 1);
        let shader = self.shader.of(device, feat);
        let ps = depth_programs(&self.depth_layout, &shader, feat);
        let built = build_parallel(device, &ps).unwrap_or_else(|| ps.iter().map(|&p| build_pipeline(device, p)).collect());
        let [shadow, prepass, ground]: [wgpu::RenderPipeline; 3] =
            built.try_into().unwrap_or_else(|_| unreachable!("three descriptors"));
        let sets = self
            .sets
            .iter()
            .map(|old| {
                let mut set = MainSet::build(device, &self.main_layout, &shader, old.samples, old.format, feat, old.xray.is_some());
                // a set still on other looks is left without: `ensure_real` builds it when it is drawn
                if let (Some(_), Some((_, module))) = (&old.real, self.real_module.as_ref().filter(|m| m.0 == old.looks)) {
                    let (faces, glass) = real_pipelines(device, &self.real_layout, &module.of(device, feat), old.samples, old.format, feat);
                    (set.real, set.real_glass, set.looks) = (Some(faces), glass, old.looks);
                }
                set
            })
            .collect();
        Geo { shadow, prepass, ground, sets }
    }

    /// The x-ray programs of a set, built for the first frame that shows them. `false`: that frame is
    /// not drawn, the picture before it stays, while they are being linked or if the device refused them.
    fn ensure_xray(&mut self, device: &wgpu::Device, set: usize) -> bool {
        if self.sets[set].xray.is_some() || self.sets[set].xray_failed {
            return self.sets[set].xray.is_some();
        }
        let (samples, format, feat) = (self.sets[set].samples, self.sets[set].format, self.feat);
        let built = crate::prelink::staged(&format!("xray {samples} {format:?} {feat:?}"), || {
            scoped(device, wgpu::ErrorFilter::Validation, || {
                let shader = self.shader.of(device, feat);
                let ps = MainSet::xray_descs(MainSet::descs(&self.main_layout, &shader, samples, format, feat)[0]);
                build_parallel(device, &ps).unwrap_or_else(|| ps.iter().map(|&p| build_pipeline(device, p)).collect())
            })
        });
        match built {
            None => self.unrest(),
            Some((_, false)) => self.sets[set].xray_failed = true,
            Some((v, true)) => self.sets[set].xray = v.try_into().ok(),
        }
        self.sets[set].xray.is_some()
    }

    /// The ghost pipeline of a set; without it ghost categories are simply not drawn.
    fn ensure_ghost(&mut self, device: &wgpu::Device, set: usize) -> bool {
        if self.sets[set].ghost.is_none() && !self.sets[set].ghost_failed {
            let (samples, format) = (self.sets[set].samples, self.sets[set].format);
            let built = crate::prelink::staged(&format!("ghost {samples} {format:?} {:?}", self.feat), || {
                scoped(device, wgpu::ErrorFilter::Validation, || {
                    let faces = P {
                        feat: self.feat,
                        layout: &self.main_layout,
                        module: &self.shader.of(device, self.feat),
                        entry: ("vs_ghost", Some("fs_ghost")),
                        mesh: true,
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        color: Some((format, Some(wgpu::BlendState::ALPHA_BLENDING))),
                        depth: Some((DEPTH, false, wgpu::CompareFunction::Always)),
                        bias: Default::default(),
                        samples,
                    };
                    build_pipeline(device, faces)
                })
            });
            let Some((p, ok)) = built else {
                self.unrest();
                return false;
            };
            if ok {
                self.sets[set].ghost = Some(p);
            } else {
                self.sets[set].ghost_failed = true;
            }
        }
        self.sets[set].ghost.is_some()
    }

    /// The realistic pipeline of a set; on failure the style falls back to shaded for good.
    fn ensure_real(&mut self, device: &wgpu::Device, set: usize, looks: Looks) -> bool {
        let looks = self.looks.unwrap_or(looks);
        if self.sets[set].real.is_some() && self.sets[set].looks == looks {
            return true;
        }
        if !self.limits.realistic {
            return false;
        }
        if self.real_module.as_ref().is_none_or(|m| m.0 != looks) {
            let src = looks.apply(&format!(
                "{}\n{}\n{}",
                include_str!("common.wgsl"),
                include_str!("mesh.wgsl"),
                include_str!("realistic.wgsl")
            ));
            let (m, ok) = scoped(device, wgpu::ErrorFilter::Validation, || Module::new(device, "ddc-realistic", src));
            if !ok {
                self.limits.realistic = false;
                self.health.realistic_failed = true;
                return false;
            }
            self.real_module = Some((looks, m));
        }
        let (samples, format) = (self.sets[set].samples, self.sets[set].format);
        let Some((_, module)) = &self.real_module else {
            return false;
        };
        let feat = self.feat;
        let built = crate::prelink::staged(&format!("real {samples} {format:?} {feat:?}"), || {
            scoped(device, wgpu::ErrorFilter::Validation, || {
                real_pipelines(device, &self.real_layout, &module.of(device, feat), samples, format, feat)
            })
        });
        // shaded until the programs are linked
        let Some(((p, glass), ok)) = built else {
            self.unrest();
            return false;
        };
        if !ok {
            self.limits.realistic = false;
            self.health.realistic_failed = true;
            return false;
        }
        self.sets[set].real = Some(p);
        self.sets[set].looks = looks;
        self.sets[set].real_glass = glass;
        true
    }

    /// `shadow_px` is the map in use; the 1x1 placeholder of "no shadows" counts as none.
    fn out_of_memory(&mut self, shadow_px: u32) {
        let used = if shadow_px > 1 { shadow_px } else { 0 };
        self.limits.on_out_of_memory(used);
        self.health.out_of_memory = true;
    }

    /// The shadow map; a failed allocation keeps the old one and narrows the limits.
    fn ensure_shadow(&mut self, device: &wgpu::Device, px: u32, cascades: u32) {
        let px = px.max(1);
        // the atlas holds the cascades side by side: never wider than the device allows
        let wide = device.limits().max_texture_dimension_2d;
        let n = if px > 1 { cascades.clamp(1, (wide / px).max(1)) } else { 1 };
        if self.shadow_map.as_ref().is_some_and(|m| m.0 == px) && self.shadow_n == n {
            return;
        }
        let (view, ok) = scoped(device, wgpu::ErrorFilter::OutOfMemory, || {
            target(
                device,
                "ddc-shadow",
                (px * n, px),
                DEPTH,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
        });
        if ok {
            self.shadow_map = Some((px, view));
            self.shadow_n = n;
            self.shadow_key = None;
            self.shadow_base = None;
        } else if n > 1 {
            // an atlas that does not fit gives up its cascades first, the single map stays
            self.limits.max_cascades = 1;
        } else {
            self.out_of_memory(px);
        }
    }

    /// Frame targets for `key`. On failure the old frame, and so the old image, stays.
    fn ensure_frame(&mut self, device: &wgpu::Device, key: FrameKey) {
        if self.frame.as_ref().is_some_and(|f| f.key == key) {
            return;
        }
        let Some((_, shadow)) = self.shadow_map.as_ref() else {
            return;
        };
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let sampled = rt | wgpu::TextureUsages::TEXTURE_BINDING;
        let size = key.size;
        let ao_size = if key.ao_on {
            (size.0.div_ceil(key.ao_div), size.1.div_ceil(key.ao_div))
        } else {
            (1, 1)
        };
        let l = &self.layouts;
        let gates = self.cpu.then_some(&mut self.line_gate);
        let (frame, ok) = scoped(device, wgpu::ErrorFilter::OutOfMemory, || {
            let depth1 = target(device, "ddc-depth1", size, DEPTH, 1, sampled);
            let seen = target(device, "ddc-seen", size, SEEN, 1, sampled);
            let ao = target(device, "ddc-ao", ao_size, AO, 1, sampled);
            let gate_bg = gates.and_then(|g| g.bind(device, &depth1, &seen));
            let gate = target(device, "ddc-line-gate", if gate_bg.is_some() { size } else { (1, 1) }, DEPTH, 1, sampled);
            let fmt = key.format();
            let msaa =
                (key.samples > 1).then(|| target(device, "ddc-msaa", size, fmt, key.samples, rt));
            // The glass passes attach it read-only, which wgpu 25 also counts as a shader read: DX12
            // needs TEXTURE_BINDING for that state (else the device is lost). WebGL2 cannot have it.
            let depth_use = if is_dx12(device) { sampled } else { rt };
            let msaa_depth = target(device, "ddc-msaa-depth", size, DEPTH, key.samples, depth_use);
            let color = target(device, "ddc-color", size, fmt, 1, sampled);
            let bg = |layout, entries: &[wgpu::BindGroupEntry]| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries,
                })
            };
            // fns, not closures: each entry borrows its own view (the HDR targets are local)
            fn view(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
                wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(v),
                }
            }
            fn smp(binding: u32, s: &wgpu::Sampler) -> wgpu::BindGroupEntry<'_> {
                wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::Sampler(s),
                }
            }
            let ssao_bg = bg(&l.ssao, &[view(0, &depth1)]);
            let up = if key.filtered { &l.lin } else { &l.near };
            let comp_bg = bg(&l.comp, &[view(0, &depth1), view(1, &color), smp(2, up), view(4, &seen)]);
            let hdr = key.hdr.then(|| {
                let accum = [0, 1].map(|_| target(device, "ddc-accum", key.out, ACCUM, 1, sampled));
                let bloom: Vec<wgpu::TextureView> = bloom_sizes(key.out)
                    .into_iter()
                    .map(|s| target(device, "ddc-bloom", s, HDR, 1, sampled))
                    .collect();
                let resolve_bg = [0, 1].map(|k| {
                    bg(&l.resolve, &[view(0, &depth1), view(1, &color), smp(2, up), view(3, &accum[1 - k]), view(4, &seen)])
                });
                let down0_bg = [0, 1].map(|k| bg(&l.bloom0, &[view(1, &accum[k]), smp(2, &l.lin)]));
                let src = |v: &wgpu::TextureView| bg(&l.bloom, &[view(1, v), smp(2, &l.lin)]);
                let down_bg = (1..bloom.len()).map(|k| src(&bloom[k - 1])).collect();
                let up_bg = (1..bloom.len()).map(|k| src(&bloom[k])).collect();
                let present_bg =
                    [0, 1].map(|k| bg(&l.present, &[view(1, &accum[k]), smp(2, &l.lin), view(3, &bloom[0])]));
                HdrFrame { accum, bloom, resolve_bg, down0_bg, down_bg, up_bg, present_bg }
            });
            // without the accumulation path the occlusion target stands in: never read there
            let main_bg = [0, 1].map(|k| {
                let prev = hdr.as_ref().map_or(&ao, |h| &h.accum[1 - k]);
                bg(
                    &l.main,
                    &[
                        view(0, &depth1),
                        view(1, &ao),
                        smp(2, &l.lin),
                        view(3, shadow),
                        smp(4, &l.cmp),
                        view(5, shadow),
                        view(6, prev),
                        view(7, &seen),
                        view(8, &gate),
                    ],
                )
            });
            Frame {
                key,
                depth1,
                seen,
                ao,
                msaa,
                msaa_depth,
                color,
                fresh: true,
                main_bg,
                gate,
                gate_bg,
                ssao_bg,
                comp_bg,
                hdr,
                last_k: 0,
                prev_ok: false,
                prev_vp: [[0.0; 4]; 4],
                prev_gen: (0, 0),
                prev_look: [[0.0; 4]; 9],
            }
        });
        if !ok {
            self.out_of_memory(key.shadow_px);
            return;
        }
        self.last_cam = None;
        self.rest_key = None;
        self.frame = Some(frame);
    }

    /// Glass re-sorting when the eye has moved.
    fn sort_glass(&mut self, queue: &wgpu::Queue, eye: Vec3) {
        self.chunks.sort_glass(queue, eye);
    }

    /// Records the frame into internal targets: `size` — viewport area size in pixels.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        u: &FrameUniforms,
        size: (u32, u32),
    ) {
        let started = web_time::Instant::now();
        if !self.health.usable {
            return;
        }
        self.leaves.upload(queue);
        let q = u.quality();
        let full = (size.0.max(1), size.1.max(1));
        let asked = self.fx.unwrap_or_else(|| FrameFx::from_quality(q));
        // the accumulation path: realistic frames that gather samples or glow, where the device
        // renders to HDR targets; all other frames go out as before
        // an exposure or picture settings of the view's own take the sky along: only the
        // accumulation path paints it
        let own_exposure = u.grade[2][3] > 0.5 && ((u.grade_exposure() - 1.0).abs() > 1e-4 || u.grade[1][3] > 0.5);
        let hdr = asked.realistic && self.limits.realistic && (asked.accum > 1 || asked.bloom || own_exposure) && self.hdr_pipes.is_some();
        let fmt = if hdr { HDR } else { FRAME };
        let xray = u.style[0] > 3.5;
        let mut fx;
        // each failed allocation narrows the limits, so this ends; after a failure with an older
        // frame in place, that frame goes on and its size and sample count rule
        let mut tries = 0;
        let key = loop {
            fx = self.limits.apply(asked);
            let drawn = self.shadow_key.map_or(0.0, |k| k.csm_far[3]);
            if !self.ensure_feat(device, Feat::of(u, &fx, drawn)) {
                return;
            }
            self.linking = false;
            if self.ensure_set(device, fx.samples, fmt).is_none() {
                if self.linking {
                    self.unrest();
                    return;
                }
                if hdr {
                    // HDR main pipelines refused: from the next frame on the plain path
                    self.hdr_pipes = None;
                    self.unrest();
                    return;
                }
                self.limits.max_samples = 1;
                fx.samples = 1;
                if self.ensure_set(device, 1, fmt).is_none() {
                    if self.linking {
                        self.unrest();
                        return;
                    }
                    self.health.usable = false;
                    return;
                }
            }
            // before the targets change: the picture shown stays until these are linked
            let set = self.sets.iter().position(|s| s.samples == fx.samples && s.format == fmt);
            if xray && !set.is_some_and(|i| self.ensure_xray(device, i)) {
                self.health.usable = !set.is_some_and(|i| self.sets[i].xray_failed);
                return;
            }
            self.ensure_shadow(device, fx.shadow_px, fx.cascades);
            let want = FrameKey {
                size: fx.scaled(full),
                samples: fx.samples,
                ao_div: fx.ao_alloc.divisor(),
                ao_on: fx.ao_alloc != AoMode::Off,
                filtered: fx.scale < 1.0,
                shadow_px: self.shadow_map.as_ref().map_or(1, |m| m.0),
                hdr,
                out: if hdr { full } else { (0, 0) },
            };
            self.ensure_frame(device, want);
            if let Some(f) = self.frame.as_ref() {
                break f.key;
            }
            tries += 1;
            if tries >= 16 {
                return;
            }
        };
        if let Some(f) = self.frame.as_mut().filter(|f| f.fresh) {
            f.fresh = false;
            init_resolve_target(enc, &f.color);
        }
        let size = key.size;
        let Some(set) = self.sets.iter().position(|s| s.samples == key.samples && s.format == key.format()) else {
            return;
        };
        // an older frame that stays after a failed allocation has its own sample count
        if xray && !self.ensure_xray(device, set) {
            return;
        }
        let real = fx.realistic && self.ensure_real(device, set, Looks::of(&fx));
        // textures are uploaded only once the realistic style is on screen
        let tex_on = real && fx.textures;
        if tex_on {
            // once seen, images stay decoded: several views must not flip it back and forth
            crate::texture::set_wanted(true);
            if let Some((rev, set)) = crate::texture::current(self.tex_seen) {
                self.tex_seen = rev;
                let ok = self.tex.load(device, queue, &set);
                self.chunks.set_reserved(self.tex.map_bytes);
                self.health.textures_failed = !ok;
                self.unrest();
            }
            if let Some((rev, set)) = crate::anchor::current(self.anchor_seen) {
                self.anchor_seen = rev;
                self.tex.set_anchors(device, queue, &set);
                self.unrest();
            }
        }
        let tex_on = tex_on && self.tex.layers > 0;
        // looked for only once pictures are shown: other styles pay nothing
        if let Some((meshes, instanced)) = self.round_src.take_if(|_| tex_on) {
            let rounds = self.round_cache.find(&meshes, &instanced);
            if self.tex.set_rounds(device, queue, &rounds) {
                self.unrest();
            }
        }
        let ghosts = u.has_ghosts() && self.ensure_ghost(device, set);
        // ready before motion needs it: compiling during a drag would hitch
        if key.samples > 1 && !self.chunks.moving() {
            if let Some(low) = self.ensure_set(device, 1, key.format()) {
                if real {
                    self.ensure_real(device, low, Looks::of(&fx));
                }
                if ghosts {
                    self.ensure_ghost(device, low);
                }
                if xray {
                    self.ensure_xray(device, low);
                }
            }
        }
        // the open ground lies at the site level in every style, so a building stands on its shadow;
        // a section box or an eye below it keeps the plane under the whole model
        let site = !u.is_cut() && u.eye[2] > self.grade;
        let auto = if site { self.grade } else { self.bounds.map_or(0.0, |b| b.min.z.min(0.0)) };
        let (wanted, height) = (u.view[2], u.view[3]);
        let painted = wanted != GROUND_OFF;
        let ground = if wanted == GROUND_AT { height } else { auto } - 0.012;
        let sel_new = self.sel.sync(device, queue);
        let anim_new = self.anim.sync(device, queue);
        if sel_new || anim_new {
            self.bind_group = self.frame_group_now(device);
            self.sel_epoch += 1;
            self.bg_epoch = self.sel_epoch;
        }
        let mut u = (*u).with_selection_set(self.sel.ranges(), self.sel.generation()).with_jitter(self.nudge.0, self.nudge.1, full);
        u.sel_n[3] = self.anim.state.tag();
        if let Some((rev, set)) = crate::texture::current(self.paint_seen) {
            self.paint_seen = rev;
            // part of every view's rest key: only other colours draw a resting view again
            self.paint = set.paint_rows();
        }
        u.paint = self.paint;
        let l = Vec3::from_slice(&u.light_dir[..3]);
        let inv_vp = Mat4::from_cols_array_2d(&u.inv_view_proj);
        u.light_vp = self
            .light_matrix(l, ground, &inv_vp, Vec3::from_slice(&u.eye[..3]))
            .to_cols_array_2d();
        self.set_cascades(&mut u, l, &inv_vp, ground);
        u.view = [size.0 as f32, size.1 as f32, key.ao_div as f32, ground];
        let effects = u.params[1] > 0.5;
        u.params[2] = if effects { fx.ao.code() } else { 0.0 };
        u.params[3] = f32::from(u8::from(effects && fx.shadow_px > 0 && fx.shadows));
        u.live[3] = self.bounds.map_or(0.0, |b| (b.max - b.min).length());
        // haze is a perspective cue: none in an orthographic view
        if u.style[3] > 0.0 {
            u.sky[1][3] = 0.0;
            u.sky[0][3] = 0.0;
            u.live[2] = 0.0;
        }
        u.look = edge_look(size.1, fx.ao != crate::graphics::AoMode::Off);
        // soft penumbra only where the shadow map is large enough to pay for it
        u.look[2] = f32::from(u8::from(fx.shadow_px >= 2048));
        // without multisampling the composite smooths the stair steps (a scaled frame is filtered already)
        u.look[3] = f32::from(u8::from(key.samples == 1 && !self.cpu));
        u.tone[0] = if fx.realistic { REALISTIC_EXPOSURE * u.sun[3].max(0.0) * u.room_gain() * u.grade_exposure() } else { 1.0 };
        u.tone[3] = f32::from(u8::from(fx.realistic));
        // the accumulation path: linear HDR from the realistic faces, bloom, a painted sky
        let levels = self.frame.as_ref().and_then(|f| f.hdr.as_ref()).map_or(1, |h| h.bloom.len());
        let mut flags = if key.hdr { u.post[0] as u32 & POST_SKY } else { 0 };
        if key.hdr && real {
            flags |= POST_HDR;
            if fx.reflections {
                flags |= POST_SSR;
            }
        }
        if !painted {
            flags |= POST_NO_GROUND;
        }
        u.post[0] = flags as f32;
        u.post[1] = if key.hdr && fx.bloom { crate::accum::BLOOM_STRENGTH * u.grade_bloom() } else { 0.0 };
        u.post[2] = 0.0;
        u.tone[2] = 1.0 / levels as f32;
        // a clock without leaves would only keep a resting view from resting
        u.wind = if fx.wind > 0.0 && self.leafy { [fx.wind, wind_time(), 0.0, 0.0] } else { [0.0; 4] };
        u.wind[2] = f32::from(u8::from(!fx.relief));
        u.wind[3] = u.low_sun();
        u.fx = [
            f32::from(u8::from(fx.edges)),
            // 1: depth cue, 2: also the element and plane cues of the pre-pass
            if fx.contour { 1.0 + f32::from(u8::from(fx.id_edges)) } else { 0.0 },
            f32::from(u8::from(tex_on)),
            f32::from(u8::from(fx.materials)),
        ];
        if self.bounds.is_none() || self.chunks.total_triangles() > self.chunks.cfg.shadow_tris {
            u.params[3] = 0.0;
        }
        self.shadow = u.params[3] > 0.5;
        let vp = Mat4::from_cols_array_2d(&u.view_proj);
        let eye = Vec3::from_slice(&u.eye[..3]);
        let occlusion = self.chunks.cfg.occlusion
            && self.chunks.total_triangles() >= self.chunks.cfg.occlusion_min_tris
            && occlusion_allowed(&u, ground);
        if occlusion {
            if let (Some(h), Some(f), Some((pvp, peye))) =
                (self.hiz.as_mut(), self.frame.as_ref(), self.last_cam)
            {
                let key = crate::hiz::Key {
                    clip: u.cut_key(),
                    cats: u.cats,
                    style: u.style[0],
                    scene: self.chunks.occluder_rev(),
                    reveal: u.sel_n[3],
                };
                h.step(device, queue, &f.depth1, size, pvp, peye, key);
            }
        } else if let Some(h) = self.hiz.as_mut() {
            h.clear();
        }
        // an idle frame stays on screen for a long time: a snapshot from another camera is not acceptable in it
        let resting = self.chunks.resting_next();
        let hiz_now = self
            .hiz
            .as_ref()
            .filter(|_| occlusion)
            .and_then(|h| h.usable(&vp))
            .filter(|z| !resting || z.same_view(&vp));
        self.chunks
            .set_hot(u.sel, self.sel.ranges(), self.sel.generation());
        self.chunks
            .set_cat_rules(u.cats.iter().flatten().any(|&c| c < 1.0));
        if self.fx.is_some() {
            self.chunks.cfg.tol_px = fx.tol_px;
            self.chunks.cfg.moving_scale = fx.moving_scale;
        }
        self.chunks.cfg.draw_distance = self
            .bounds
            .map_or(0.0, |b| (b.max - b.min).length() * fx.draw_distance);
        // the window size, not the scaled one: a scale step must not change the level of detail
        self.chunks.cull(vp, full, eye, hiz_now);
        self.chunks.pump(device, queue);
        self.chunks.flush_tables(queue, self.view);
        // while a large model is moving — no corner occlusion and no shadow recomputation
        let lean = self.chunks.is_big() && self.chunks.moving();
        let ssao = u.params[2] > 0.5 && !lean;
        if lean {
            u.params[2] = 0.0;
        }
        self.sort_glass(queue, eye);
        let shadow_base = crate::shadow_maps::ShadowKey {
            light_vp: u.light_vp,
            csm: u.csm,
            csm_far: u.csm_far,
            sun: [u.light_dir[0], u.light_dir[1], u.light_dir[2]],
            clip: u.cut_key(),
            cats: u.cats,
            style: u.style,
            generation: self.chunks.generation(),
            epoch: self.chunks.upload_epoch(),
        };
        let live = fx.shadows_live && (!self.chunks.is_big() || self.chunks.settled());
        // the map stands for another plain sun or content: a change, not a sample
        if !self.shadow && self.shadow_drawn.held {
            // no sun to draw them for: nothing is owed, and older maps are not read again
            self.shadow_drawn.held = false;
            self.shadow_key = None;
        }
        // maps held while the camera moved or the timeline played are drawn once it stops
        let owed = (self.shadow_drawn.held && !self.chunks.moving()) || self.shadow_drawn.stale(&u, self.anim.state.shown());
        let base_due = self.shadow
            && (owed || self.shadow_base != Some(shadow_base))
            && (live || self.shadow_key.is_none());
        // the running foliage time is no change of the picture: it would restart the still at every frame
        let mut timeless = u;
        timeless.wind[1] = 0.0;
        let rest = (
            bytemuck::bytes_of(&timeless).to_vec(),
            size,
            self.chunks.generation(),
            self.chunks.upload_epoch(),
            self.sel.generation(),
            self.chunks.inst_edge_px.to_bits(),
        );
        self.points.sync(device, queue, self.points_next.as_ref());
        self.points.ensure(device, &self.main_layout, key.samples, key.format(), DEPTH);
        self.cut.ensure(device, &self.main_layout, key.samples, key.format(), DEPTH);
        // order-independent glass, except where the realistic HDR glass (its glint above white) applies:
        // decided before anything is allocated for it
        let hdr_glass = real && u.style[0] <= 3.5 && self.sets[set].real_glass.is_some();
        let oit = fx.oit
            && self.chunks.has_glass()
            && !hdr_glass
            && self.oit.ensure(&mut self.oit_view, device, &self.main_layout, key.samples, key.format(), key.size);
        if hdr_glass || !fx.oit {
            self.oit_view = Default::default();
        }
        // a resting frame is drawn again when its glass changes over (the browser has linked the pipelines)
        let oit_new = self.oit_view.on != oit;
        self.oit_view.on = oit;
        let points_new = self.points.rev() != self.points_drawn;
        self.points_drawn = self.points.rev();
        let same = self.rest_key.as_ref() == Some(&rest) && !points_new && !oit_new;
        self.rest_key = Some(rest);
        // every sample of a still shows the crowns where its first one had them
        if same {
            u.wind[1] = self.still_wind;
        } else {
            self.still_wind = u.wind[1];
        }
        // a full idle frame is already on screen: the same passes over the whole model would give the same pixels
        // every view keeps its own frame, so a resting pane is never drawn again; on the
        // accumulation path the still frame gathers samples up to `accum_max` first
        let stable = same
            && !base_due
            && !self.redraw_at_rest
            && self.chunks.rest_drawn()
            && self.chunks.frame_stats().pending == 0;
        self.accum_max = if key.hdr { fx.accum.min(self.accum_cap.unwrap_or(u32::MAX)).max(1) } else { 1 };
        let Some(sample) = self.accum.step(stable, self.accum_max) else {
            let mut stats = self.chunks.frame_stats();
            stats.cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
            crate::perf::publish(stats);
            return;
        };
        // what lights the frame, before the samples move the sun and the lens
        let look_now = [u.style, u.clip_min, u.clip_max, u.cut_plane, u.cut_turn, u.light_dir, u.sun, u.tone, u.grade[0]];
        if sample > 0 {
            let (jx, jy) = crate::accum::pixel_jitter(sample);
            u = u.with_jitter(jx, jy, size).lens_sample(sample);
            u.post[2] = sample as f32;
            // the sun moves within its disc for the shading only: the map of the plain sun serves
            // every sample, its penumbra comes from the turned taps (`sun_soft`)
            let lj = -crate::accum::sun_jitter(-l, u.post[3], sample);
            u.light_dir = [lj.x, lj.y, lj.z, u.light_dir[3]];
        }
        // the buffers alternate from frame to frame (a moving frame has no sample parity): this frame
        // writes the one the last frame did not
        // chunks still arriving do not count: the mirrors would go out with every upload of a loading model
        let gens = (self.chunks.generation(), self.sel.generation());
        let (wk, live_ssr) = match self.frame.as_ref() {
            Some(f) => (
                1 - f.last_k as usize,
                sample == 0
                    && key.hdr
                    && real
                    && fx.reflections
                    && fx.live_ssr
                    && f.prev_ok
                    && f.prev_gen == gens
                    && f.prev_look == look_now,
            ),
            None => (0, false),
        };
        let mut bloom_levels = levels;
        if sample == 0 {
            if live_ssr {
                if let Some(f) = self.frame.as_ref() {
                    u.prev_vp = f.prev_vp;
                }
                u.post[0] = (u.post[0] as u32 | POST_LIVE) as f32;
                u.live[0] = 1.0 + (self.redraws % 61) as f32;
            }
            // a moving frame glows from the first levels only: the wide ones cost most and show least
            bloom_levels = levels.min(LIVE_BLOOM_LEVELS);
            u.tone[2] = 1.0 / bloom_levels as f32;
        }
        let shadow_now = crate::shadow_maps::ShadowKey { light_vp: u.light_vp, ..shadow_base };
        let shadow_due = self.shadow
            && (owed || self.shadow_key != Some(shadow_now))
            && (live || self.shadow_key.is_none());
        let mut redraw = [false; crate::cascades::MAX_CASCADES];
        if shadow_due {
            // pictures that are kept (`set_all_edges`) never read an older map
            let lazy = self.cpu && self.chunks.inst_edge_px > 0.0;
            let hold = lazy && self.chunks.moving();
            let old = self.shadow_key.as_ref();
            let boxes = self.elem_boxes.as_ref().filter(|(s, _)| *s == self.scene_serial).map(|(_, b)| &b[..]);
            let bodies = crate::shadow_maps::Bodies { pose: self.anim.state.shown(), boxes };
            redraw = crate::shadow_maps::plan(&mut self.shadow_drawn, bodies, old, &shadow_now, &mut u, eye, self.leafy, hold, lazy);
            self.shadow_key = Some(crate::shadow_maps::ShadowKey { csm: u.csm, ..shadow_now });
            self.shadow_base = Some(crate::shadow_maps::ShadowKey { csm: u.csm, ..shadow_base });
        } else if let Some(k) = self.shadow_key.filter(|k| k.csm_far[3] > 1.5) {
            // a map not redrawn this frame is read with the cameras it was drawn with
            (u.csm, u.csm_far) = (k.csm, k.csm_far);
        }
        #[cfg(test)]
        {
            self.drawn_wind = u.wind[1];
        }
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        if shadow_due && u.csm_far[3] > 1.5 {
            let n = u.csm_far[3] as usize;
            self.ensure_cascade_groups(device, n);
            if redraw[..n].contains(&false) {
                let clear = self.shadow_clear.get_or_insert_with(|| crate::shadow_maps::clear_pipeline(device));
                if clear.is_none() {
                    redraw = [true; crate::cascades::MAX_CASCADES];
                }
            }
        }
        let shadow_due = shadow_due && redraw.contains(&true);
        self.last_cam = Some((Mat4::from_cols_array_2d(&u.view_proj), eye));
        self.redraws += 1;
        self.shadow_draws += u64::from(shadow_due && self.shadow_map.is_some());
        crate::perf::publish_shadow(crate::perf::ShadowProbe {
            effects: u.params[1] > 0.5,
            fx_px: fx.shadow_px,
            fx_shadows: fx.shadows,
            max_px: self.limits.max_shadow,
            map_px: self.shadow_map.as_ref().map_or(0, |m| m.0),
            on: self.shadow,
            tris: self.chunks.total_triangles(),
            drawn: self.shadow_draws,
            maps: self.shadow_maps,
            light: [u.light_dir[0], u.light_dir[1], u.light_dir[2]],
            ground: u.view[3],
        });
        let Some(f) = self.frame.as_ref() else {
            return;
        };
        let pipes = &self.sets[set];
        // the pre-pass and the main pass
        let mut work = Work { passes: 2, ..Work::default() };
        // placements: vertices moved by show-as-built offsets or wind leave every box, so all are drawn then
        let still = self.anim.state.shown().is_none() && u.wind[0] <= 0.0;
        let exact_vp = Mat4::from_cols_array_2d(&u.view_proj);
        self.chunks.set_cull_view(self.view);
        let hide = placement_occlusion(occlusion, key.samples);
        self.chunks.cull_placements(device, queue, exact_vp, size, hide, still);
        let two_pass = self.chunks.placement_cull_gpu();
        self.chunks.run_cull_early(enc);
        if let (true, Some((px, shadow_view))) = (shadow_due, self.shadow_map.as_ref()) {
            work.passes += 1;
            let n = u.csm_far[3] as u32;
            if n > 1 {
                // one viewport of the atlas per cascade, each with its own light camera
                let groups = &self.csm_groups[&self.view].1;
                let due: Vec<_> = (0..n).zip(groups).filter(|(i, _)| redraw[*i as usize]).collect();
                for &(i, (buf, _)) in &due {
                    let mut ui = u;
                    ui.light_vp = u.csm[i as usize];
                    queue.write_buffer(buf, 0, bytemuck::bytes_of(&ui));
                }
                let keep = redraw[..n as usize].contains(&false);
                let mut pass = crate::shadow_maps::pass(enc, shadow_view, keep);
                for &(i, (_, group)) in &due {
                    if u.csm[i as usize] == [[0.0; 4]; 4] {
                        continue;
                    }
                    pass.set_viewport((i * px) as f32, 0.0, *px as f32, *px as f32, 0.0, 1.0);
                    if let (true, Some(Some(clear))) = (keep, self.shadow_clear.as_ref()) {
                        pass.set_pipeline(clear);
                        pass.draw(0..3, 0..1);
                    }
                    pass.set_pipeline(&self.shadow_pipeline);
                    pass.set_bind_group(0, group, &[]);
                    self.no_groups.bind_depth(&mut pass);
                    work.shadow += self.chunks.draw_opaque(&mut pass, true);
                    self.shadow_maps += 1;
                }
            } else {
                let mut pass = depth_pass(enc, shadow_view, None);
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                self.no_groups.bind_depth(&mut pass);
                work.shadow += self.chunks.draw_opaque(&mut pass, true);
            }
        }
        {
            let mut pass = depth_pass(enc, &f.depth1, Some(&f.seen));
            pass.set_pipeline(&self.prepass_pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            self.no_groups.bind_depth(&mut pass);
            work.prepass = self.chunks.draw_prepass(&mut pass);
            // ground in depth: occlusion at wall bases and a silhouette outline on it; with placement
            // culling it comes after the pyramid: the ground is not always drawn opaque, so it hides nothing
            if !two_pass && painted {
                pass.set_pipeline(&self.prepass_ground);
                pass.draw(0..6, 0..1);
            }
        }
        if two_pass {
            // what was hidden last frame and shows now: tested against this frame's depth, drawn on top
            work.passes += 1;
            self.chunks.run_cull_late(device, enc, &f.depth1);
            let mut pass = depth_pass_load(enc, &f.depth1, &f.seen);
            pass.set_pipeline(&self.prepass_pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            self.no_groups.bind_depth(&mut pass);
            work.prepass += self.chunks.draw_prepass_late(&mut pass);
            if painted {
                pass.set_pipeline(&self.prepass_ground);
                pass.draw(0..6, 0..1);
            }
        }
        if let Some(sources) = &f.gate_bg {
            work.passes += 1;
            // a big model has no edges while it moves: the pass would cost more than the few grid lines
            let on = fx.edges && self.chunks.has_edges() && !line_gate::is_off() && self.line_gate.ready(device);
            // cleared to 0, which lets every line through, where no edges are drawn
            let mut pass = depth_pass(enc, &f.gate, None);
            if on {
                work.gate = self.line_gate.draw(&mut pass, sources);
            }
        }
        if ssao {
            work.passes += 1;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ddc-ssao"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &f.ao,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.ssao_pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_bind_group(1, &f.ssao_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ddc-main"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: f.msaa.as_ref().unwrap_or(&f.color),
                resolve_target: f.msaa.as_ref().map(|_| &f.color),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: if f.msaa.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &f.msaa_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    // the glass passes test against it
                    store: if oit { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, &f.main_bg[wk], &[]);
        pass.set_bind_group(2, &self.tex.bg, &[]);
        pass.set_bind_group(3, &self.no_groups.table.group, &[0]);
        let xray = pipes.xray.as_ref().filter(|_| xray);
        let faces = xray.map_or(pipes.real.as_ref().filter(|_| real).unwrap_or(&pipes.mesh), |x| &x[0]);
        if let Some(ghost) = pipes.ghost.as_ref().filter(|_| ghosts) {
            pass.set_pipeline(ghost);
            work.ghosts = self.chunks.draw_opaque(&mut pass, false)
                + self.chunks.draw_impostors(&mut pass)
                + self.chunks.draw_glass(&mut pass);
        }
        pass.set_pipeline(faces);
        work.faces = self.chunks.draw_opaque(&mut pass, false) + self.chunks.draw_impostors(&mut pass);
        pass.set_pipeline(xray.map_or(&pipes.lines, |x| &x[1]));
        // the drawing aids stay out of a picture
        work.lines = self.chunks.draw_lines(&mut pass, fx.edges, !fx.realistic && !ghosts);
        self.points.draw(&mut pass, key.samples, key.format());
        if q != Quality::Off && painted {
            pass.set_pipeline(&pipes.ground);
            pass.draw(0..6, 0..1);
        }
        if self.chunks.has_glass() && !oit {
            // the realistic HDR glass keeps its sun glint above white (group 2 holds the material pictures)
            let glass = pipes.real_glass.as_ref().filter(|_| real && xray.is_none()).unwrap_or(&pipes.glass);
            pass.set_pipeline(glass);
            work.glass = self.chunks.draw_glass(&mut pass);
        }
        self.cut.draw(&mut pass, key.samples, key.format());
        drop(pass);
        if oit {
            self.oit_frames += 1;
            let groups = [&self.bind_group, &f.main_bg[wk]];
            let glass = std::cell::Cell::new(0);
            self.oit.draw(&self.oit_view, enc, (&f.msaa_depth, &f.color), (key.samples, key.format()), groups, |p| {
                p.set_bind_group(2, &self.tex.bg, &[]);
                p.set_bind_group(3, &self.no_groups.table.group, &[0]);
                glass.set(glass.get() + self.chunks.draw_glass(p));
            });
            work.passes += 2;
            work.glass = glass.get();
        }
        if let (Some(h), Some(p)) = (f.hdr.as_ref(), self.hdr_pipes.as_ref()) {
            self.accumulate(enc, h, p, wk, u.post[1] > 0.0, bloom_levels);
        }
        if let Some(f) = self.frame.as_mut() {
            f.last_k = wk as u32;
            f.prev_vp = vp.to_cols_array_2d();
            f.prev_gen = gens;
            f.prev_look = look_now;
            f.prev_ok = f.hdr.is_some();
        }
        if self.accum.converging(self.accum_max) {
            // the window draws again although nothing moved, until the frame has converged
            crate::perf::wake();
        }
        self.work = work;
        let mut stats = self.chunks.frame_stats();
        // the frame after the last move draws the held maps
        stats.polling |= self.shadow_drawn.held;
        stats.cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
        crate::perf::publish(stats);
    }

    /// The accumulation path after the main pass: the composite of this sample mixed into the
    /// mean so far (weight 1 / (sample + 1), in the shader; sample 0 replaces it), then the bloom
    /// chain of the mean.
    fn accumulate(&self, enc: &mut wgpu::CommandEncoder, h: &HdrFrame, p: &HdrPipes, k: usize, bloom: bool, levels: usize) {
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        {
            let mut pass = color_pass(enc, "ddc-accum", &h.accum[k], clear);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_pipeline(&p.resolve);
            pass.set_bind_group(1, &h.resolve_bg[k], &[]);
            pass.draw(0..3, 0..1);
        }
        if !bloom {
            return;
        }
        for (level, view) in h.bloom.iter().take(levels.max(1)).enumerate() {
            let mut pass = color_pass(enc, "ddc-bloom-down", view, clear);
            pass.set_bind_group(0, &self.bind_group, &[]);
            if level == 0 {
                pass.set_pipeline(&p.down0);
                pass.set_bind_group(1, &h.down0_bg[k], &[]);
            } else {
                pass.set_pipeline(&p.down);
                pass.set_bind_group(1, &h.down_bg[level - 1], &[]);
            }
            pass.draw(0..3, 0..1);
        }
        for k in (0..h.up_bg.len().min(levels.saturating_sub(1))).rev() {
            let mut pass = color_pass(enc, "ddc-bloom-up", &h.bloom[k], wgpu::LoadOp::Load);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_pipeline(&p.up);
            pass.set_bind_group(1, &h.up_bg[k], &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// The still frame is gathering samples: more frames are due although nothing moved.
    pub fn accumulating(&self) -> bool {
        self.accum.converging(self.accum_max)
    }

    /// The device renders the accumulation path (HDR targets, bloom); without it realistic
    /// frames go out as one sample.
    pub fn hdr_available(&self) -> bool {
        self.hdr_pipes.is_some()
    }

    /// As `accumulating`, for any pane of a split view, not only the one prepared last.
    pub fn accumulating_any(&self) -> bool {
        self.accumulating() || self.parked.values().any(|v| v.accum.converging(v.accum_max))
    }

    /// Samples averaged into the current view's frame (1 off the accumulation path).
    pub fn accumulated(&self) -> u32 {
        self.accum.samples()
    }

    /// The frame output of `f`: the accumulation path's (bloom, tone curve, sky) or the composite.
    fn output(&self, pass: &mut wgpu::RenderPass<'_>, f: &Frame, group0: &wgpu::BindGroup, _acc: crate::accum::Accum) {
        match (f.hdr.as_ref(), self.hdr_pipes.as_ref()) {
            (Some(h), Some(p)) => {
                // the buffer the last sample wrote
                let k = f.last_k;
                pass.set_pipeline(&p.present);
                pass.set_bind_group(0, group0, &[]);
                pass.set_bind_group(1, &h.present_bg[k as usize], &[]);
            }
            _ => {
                pass.set_pipeline(&self.composite_pipeline);
                pass.set_bind_group(0, group0, &[]);
                pass.set_bind_group(1, &f.comp_bg, &[]);
            }
        }
        pass.draw(0..3, 0..1);
    }

    /// Composites the finished frame onto the viewport area (premultiplied alpha over the background).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.health.usable {
            return;
        }
        let Some(f) = self.frame.as_ref() else {
            return;
        };
        self.output(pass, f, &self.bind_group, self.accum);
    }
}

#[cfg(feature = "gpu")]
fn target(
    device: &wgpu::Device,
    label: &'static str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

#[cfg(feature = "gpu")]
/// Clears a new single-sample target that an MSAA pass will resolve into. On DX12 a placed
/// render target holds undefined data until a clear; resolving into it first is undefined
/// behaviour, and some drivers corrupt the process heap on it.
pub fn init_resolve_target(enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ddc-init-resolve"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
}

#[cfg(feature = "gpu")]
/// A fullscreen pass into one single-sample colour target.
fn color_pass<'a>(
    enc: &'a mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(feature = "gpu")]
/// Stand-ins for the groups a mesh program does not use, and for the vertex table of the draws
/// without vertices (the ground).
struct NoGroups {
    empty_bgl: wgpu::BindGroupLayout,
    empty_bg: wgpu::BindGroup,
    table_bgl: wgpu::BindGroupLayout,
    table: crate::vpack::Page,
}

#[cfg(feature = "gpu")]
impl NoGroups {
    fn new(device: &wgpu::Device) -> Self {
        let empty_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
        let empty_bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &empty_bgl, entries: &[] });
        let table_bgl = crate::vpack::table_layout(device);
        // a new texture reads as zeros
        let starts = crate::vpack::table_starts(device);
        let table = crate::vpack::Page::new(device, &table_bgl, &starts, (1, 1), 1);
        Self { empty_bgl, empty_bg, table_bgl, table }
    }

    fn bind_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(1, &self.empty_bg, &[]);
        pass.set_bind_group(2, &self.empty_bg, &[]);
        pass.set_bind_group(3, &self.table.group, &[0]);
    }
}

#[cfg(feature = "gpu")]
/// Depth pass that keeps what the previous depth pass wrote.
fn depth_pass_load<'a>(
    enc: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    seen: &'a wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    let keep = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ddc-depth-late"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: seen, resolve_target: None, ops: keep })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(feature = "gpu")]
fn depth_pass<'a>(
    enc: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    seen: Option<&'a wgpu::TextureView>,
) -> wgpu::RenderPass<'a> {
    let colors = seen.map(|view| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                // no element has this number, and no plane
                load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(u32::MAX), g: f64::from(4.0_f32.to_bits()), b: 0.0, a: 0.0 }),
                store: wgpu::StoreOp::Store,
            },
        })
    });
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ddc-depth"),
        color_attachments: colors.as_slice(),
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(all(test, feature = "gpu"))]
mod placement_tests {
    #[test]
    fn a_multisampled_frame_is_not_tested_against_depth() {
        use super::placement_occlusion as of;
        assert!(of(true, 1) && !of(false, 1));
        assert!(!of(true, 4) && !of(true, 2));
    }
}

#[cfg(all(test, feature = "gpu", not(target_arch = "wasm32")))]
mod feat_tests {
    use super::{Feat, Renderer, Scene};

    /// Every set of model programs links; a rejected one is reported in the device's own words.
    #[test]
    fn the_model_programs_of_every_feature_set_link() {
        let rig = crate::synth::rig(crate::synth::env_backends(), (16, 16), crate::renderer::Quality::Off, Default::default());
        let rig = match pollster::block_on(rig) {
            Ok(r) => r,
            Err(e) => return crate::reveal_export::gpu_skipped(&e),
        };
        let device = &rig.device;
        let r = Renderer::new(device, rig.targets(), &Scene::new(Vec::new()));
        let mut bad = Vec::new();
        for cut in [true, false] {
            for sun in [2, 1, 0] {
                let feat = Feat { cut, sun };
                device.push_error_scope(wgpu::ErrorFilter::Validation);
                drop(r.build_geo(device, feat));
                if let Some(e) = pollster::block_on(device.pop_error_scope()) {
                    bad.push(format!("{feat:?}: {e}"));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// The frame of the first cut, or of switching shadows on, links nothing on a graphics card.
    #[test]
    fn a_card_links_no_model_programs_after_the_start() {
        let rig = crate::synth::rig(crate::synth::env_backends(), (16, 16), crate::renderer::Quality::Off, Default::default());
        let rig = match pollster::block_on(rig) {
            Ok(r) => r,
            Err(e) => return crate::reveal_export::gpu_skipped(&e),
        };
        let builds = |kind| {
            let info = wgpu::AdapterInfo { device_type: kind, ..rig.info.clone() };
            let mut r = Renderer::new_on(&rig.device, rig.targets(), &Scene::new(Vec::new()), &info);
            // shadows on without and with a cut, then the first cut without shadows
            for (cut, sun) in [(false, 1), (false, 2), (true, 2), (true, 1), (true, 0), (false, 0)] {
                assert!(r.ensure_feat(&rig.device, Feat { cut, sun }));
            }
            r.geo_builds.get()
        };
        assert_eq!(builds(wgpu::DeviceType::DiscreteGpu), 0);
        assert_eq!(builds(wgpu::DeviceType::IntegratedGpu), 0);
        // the counter does see the lean path of a software rasteriser
        assert!(builds(wgpu::DeviceType::Cpu) > 0);
    }
}
