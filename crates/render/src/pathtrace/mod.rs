// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Progressive path tracer for presentation stills. This module is the GPU-independent part:
//! the flattened scene with its BVH (exactly the buffers the compute shader reads), materials
//! that mirror the raster palette, the procedural sky and sun, and a CPU reference tracer that
//! runs the same algorithm with the same random numbers (tests compare the GPU against it).

#[cfg(feature = "gpu")]
pub mod gpu;

use crate::chunks::Inst;
use crate::scene::{is_translucent, Aabb, Scene, SceneMesh};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Triangles one still may hold (48 B each plus ~32 B of tree): ~320 MB at the cap.
pub const MAX_TRIS: usize = 4_000_000;
/// Deepest tree level; the shader's traversal stack holds this many entries.
pub const MAX_DEPTH: usize = 56;
/// Glass faces one path may cross or mirror off; they do not count as bounces.
const MAX_PANES: u32 = 16;
const LEAF: usize = 4;
const BINS: usize = 16;

/// One triangle as the shader reads it: corner and two edges (Moller-Trumbore), material index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct GpuTri {
    pub v0: [f32; 3],
    pub mat: u32,
    pub e1: [f32; 3],
    pub element: u32,
    pub e2: [f32; 3],
    pub _pad: u32,
}

/// Tree node: leaf (`n > 0`) holds triangles `a..a + n`; inner node: left child is the next
/// node, right child is `a`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct GpuNode {
    pub min: [f32; 3],
    pub a: u32,
    pub max: [f32; 3],
    pub n: u32,
}

pub const KIND_DIFFUSE: u32 = 0;
/// Thin glass: Fresnel reflection, the rest passes straight through with a tint.
pub const KIND_GLASS: u32 = 1;
/// Section fill: seen directly it shows its own colour, as in the view; elsewhere it is matte.
pub const KIND_CUT: u32 = 2;

/// Linear albedo, roughness, kind.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct GpuMat {
    pub albedo: [f32; 3],
    pub rough: f32,
    pub kind: u32,
    pub _pad: [u32; 3],
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The raster `base_tag` (mesh.wgsl): the bits of a tag that choose its colour.
pub fn base_tag(t: u32) -> u32 {
    if t & 0xF000_0000 == 0 {
        return t & 0xF000_7FFF;
    }
    if crate::scene::is_card(t) {
        return (t & 0xF0F8_F8F8) | 0x04_0404;
    }
    t & 0xF0FF_FFFF
}

/// The raster `palette` (mesh.wgsl), linear RGB; a test keeps both tables equal.
pub fn palette(t: u32) -> [f32; 3] {
    if t & 0xC000_0000 == 0x4000_0000 {
        let c = [(t >> 16) & 255, (t >> 8) & 255, t & 255];
        return c.map(|v| srgb_to_linear(v as f32 / 255.0));
    }
    match t {
        5 => [0.55, 0.40, 0.27],
        6 => [0.90, 0.91, 0.93],
        8 => [0.30, 0.52, 0.62],
        9 => [0.30, 0.33, 0.37],
        10 => [0.66, 0.68, 0.71],
        11 => [0.74, 0.73, 0.70],
        20 => [0.62, 0.52, 0.40],
        21 => [0.45, 0.62, 0.36],
        22 => [0.36, 0.37, 0.39],
        23 => [0.68, 0.65, 0.58],
        24 => [0.74, 0.66, 0.58],
        25 => [0.38, 0.58, 0.76],
        26 => [0.042, 0.198, 0.665],
        27 => [0.254, 0.274, 0.301],
        _ => match t % 4 {
            0 => [0.86, 0.85, 0.82],
            1 => [0.70, 0.66, 0.60],
            2 => [0.80, 0.82, 0.86],
            _ => [0.58, 0.62, 0.68],
        },
    }
}

/// The raster `surface` roughness (realistic.wgsl), without its brightness pattern.
pub fn roughness(t: u32) -> f32 {
    match t {
        5 => 0.45,
        8 | 25 => 0.08,
        9 => 0.3,
        11 => 0.5,
        20 | 23 | 21 => 0.95,
        22 => 0.9,
        24 => 0.8,
        _ => 0.7,
    }
}

pub fn material(tag: u32) -> GpuMat {
    if crate::style::is_cap(tag) {
        let albedo = [(tag >> 16) & 255, (tag >> 8) & 255, tag & 255].map(|v| srgb_to_linear(v as f32 / 255.0));
        return GpuMat { albedo, rough: 1.0, kind: KIND_CUT, _pad: [0; 3] };
    }
    let b = base_tag(tag);
    GpuMat {
        albedo: palette(b),
        rough: roughness(b),
        kind: if is_translucent(tag) { KIND_GLASS } else { KIND_DIFFUSE },
        _pad: [0; 3],
    }
}

/// Procedural sky and sun. Units: the sky's zenith radiance is `sky`; `sun` is the irradiance
/// on a face square to the sun.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct Sky {
    /// Unit vector towards the sun (model axes, z up).
    pub to_sun: [f32; 3],
    pub sun: f32,
    pub sun_rgb: [f32; 3],
    pub sky: f32,
    /// 1: the sky is a uniform `sky` in every direction (tests; studio light).
    pub uniform: u32,
    /// Sun cone half-angle, radians (soft shadow edge).
    pub sun_radius: f32,
    /// Strength of the bright haze around the sun.
    pub glow: f32,
    pub _pad: u32,
}

impl Sky {
    /// A clear afternoon; `to_sun` from `sun::SunAt::to_sun` or the view's light.
    pub fn clear(to_sun: Vec3) -> Sky {
        let s = to_sun.normalize_or(Vec3::new(0.3, -0.5, 0.8).normalize());
        // lower sun: warmer and weaker (air mass)
        let h = s.z.max(0.02);
        let warm = (1.0 - h).powi(3);
        Sky {
            to_sun: s.to_array(),
            sun: 3.0 * h.powf(0.3),
            sun_rgb: [1.0, 0.95 - 0.25 * warm, 0.88 - 0.5 * warm],
            sky: 0.35,
            uniform: 0,
            sun_radius: 0.0093,
            glow: 0.05,
            _pad: 0,
        }
    }

    pub fn uniform(l: f32) -> Sky {
        Sky { to_sun: [0.0, 0.0, 1.0], sun: 0.0, sun_rgb: [1.0; 3], sky: l, uniform: 1, sun_radius: 0.0, glow: 0.0, _pad: 0 }
    }

    /// Sky radiance seen along `d` (sun disk excluded: the sun is sampled directly). Must equal
    /// `sky_radiance` in pathtrace.wgsl.
    pub fn radiance(&self, d: Vec3) -> Vec3 {
        if self.uniform != 0 {
            return Vec3::splat(self.sky);
        }
        if d.z < 0.0 {
            // ground below the horizon: lit soil seen from far
            return Vec3::new(0.30, 0.28, 0.25) * (self.sky + self.sun * 0.1);
        }
        let t = (1.0 - d.z).powi(3);
        let zen = Vec3::new(0.25, 0.45, 0.85);
        let hor = Vec3::new(0.78, 0.86, 0.95);
        let c = zen.lerp(hor, t) * self.sky;
        let g = d.dot(Vec3::from(self.to_sun)).max(0.0).powi(32);
        c + Vec3::from(self.sun_rgb) * (self.sun * self.glow * g)
    }
}

/// Pinhole camera; `fov_y` in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PtCamera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y: f32,
    /// Half height of a parallel view, 0 in perspective: its rays start spread out, all one way.
    pub parallel: f32,
}

impl PtCamera {
    /// The camera of the view, perspective or parallel.
    pub fn from_orbit(c: &crate::OrbitCamera) -> PtCamera {
        let mut p = PtCamera { eye: c.eye(), target: c.target, up: c.up(), fov_y: c.fov_y, parallel: 0.0 };
        if c.ortho {
            p.parallel = c.distance * (c.fov_y * 0.5).tan();
            // the rays start in front of everything the view shows
            p.eye = c.target + (p.eye - c.target).normalize_or(Vec3::Z) * c.distance.max(c.scene_radius * 2.0);
        }
        p
    }
}

/// Frame uniform of the shader (also the CPU tracer's input).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct Frame {
    pub eye: [f32; 3],
    pub width: u32,
    pub right: [f32; 3],
    pub height: u32,
    pub up: [f32; 3],
    /// Samples already in the accumulator (this pass adds one more).
    pub sample: u32,
    pub fwd: [f32; 3],
    pub seed: u32,
    pub bounces: u32,
    pub row0: u32,
    pub rows: u32,
    /// Out-buffer row stride, pixels (256-byte aligned rows for texture copies).
    pub stride: u32,
    pub exposure: f32,
    pub nodes: u32,
    /// 1: the rays of a parallel view.
    pub parallel: u32,
    pub _pad: u32,
    pub sky: Sky,
}

impl Frame {
    pub fn new(cam: &PtCamera, width: u32, height: u32, seed: u32, sky: Sky) -> Frame {
        let fwd = (cam.target - cam.eye).normalize_or(Vec3::Y);
        let right = fwd.cross(cam.up).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        let h = if cam.parallel > 0.0 { cam.parallel } else { (cam.fov_y * 0.5).tan() };
        let w = h * width.max(1) as f32 / height.max(1) as f32;
        Frame {
            eye: cam.eye.to_array(),
            width,
            right: (right * w).to_array(),
            height,
            up: (up * h).to_array(),
            sample: 0,
            fwd: fwd.to_array(),
            seed,
            bounces: 4,
            row0: 0,
            rows: height,
            stride: width.div_ceil(64) * 64,
            exposure: 1.0,
            nodes: 0,
            parallel: u32::from(cam.parallel > 0.0),
            _pad: 0,
            sky,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    TooBig { tris: usize },
}

/// The scene flattened to world triangles with a BVH over them.
#[derive(Clone, Debug, Default)]
pub struct PtScene {
    pub tris: Vec<GpuTri>,
    pub nodes: Vec<GpuNode>,
    pub mats: Vec<GpuMat>,
    pub depth: usize,
}

fn tri_ok(p: &[Vec3; 3]) -> bool {
    p.iter().all(|v| v.is_finite()) && (p[1] - p[0]).cross(p[2] - p[0]).length_squared() > 0.0
}

impl PtScene {
    /// Every mesh and every placement, in world coordinates. Degenerate, non-finite and
    /// broken-index triangles are left out; more than `MAX_TRIS` is refused before any copy.
    pub fn build(s: &Scene) -> Result<PtScene, BuildError> {
        PtScene::build_cut(s, None)
    }

    /// `build` of what the view shows.
    pub fn build_cut(s: &Scene, cut: Option<Cut>) -> Result<PtScene, BuildError> {
        PtScene::build_limited(s, cut, MAX_TRIS)
    }

    /// `build_cut` that refuses more than `max` triangles, counted after the cut.
    pub fn build_limited(s: &Scene, cut: Option<Cut>, max: usize) -> Result<PtScene, BuildError> {
        // nothing to clip away: refused before any copy
        if cut.is_none() {
            let plain: usize = s.meshes.iter().map(|m| m.triangles.len()).sum();
            let placed: usize = s.instanced.iter().map(|g| g.proto.triangles.len() * g.inst.len()).sum();
            if plain + placed > max {
                return Err(BuildError::TooBig { tris: plain + placed });
            }
        }
        let mut b = Builder { cut, max, ..Builder::default() };
        for m in &s.meshes {
            b.add(m, Mat4::IDENTITY, m.element);
        }
        for g in &s.instanced {
            for Inst { m, element } in g.inst.iter() {
                b.add(&g.proto, *m, *element);
            }
        }
        if b.tris.len() > max {
            return Err(BuildError::TooBig { tris: b.tris.len() });
        }
        // after the limit and past the cut: the ground is no part of the model
        if let Some((z, [x, y], h)) = b.cut.take().and_then(|c| c.ground) {
            let positions = vec![[x - h, y - h, z], [x + h, y - h, z], [x + h, y + h, z], [x - h, y + h, z]];
            let ground = SceneMesh { element: 0, tag: TAG_SOIL, positions, triangles: vec![[0, 1, 2], [0, 2, 3]] };
            b.max = 0;
            b.add(&ground, Mat4::IDENTITY, 0);
        }
        Ok(b.finish())
    }

    pub fn from_meshes(meshes: &[SceneMesh]) -> PtScene {
        let mut b = Builder::default();
        meshes.iter().for_each(|m| b.add(m, Mat4::IDENTITY, m.element));
        b.finish()
    }

    /// Nearest hit `(t, triangle)` with `t < tmax`; same traversal as the shader.
    pub fn closest(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<(f32, usize)> {
        self.walk(o, d, tmax, false)
    }

    /// Anything opaque before `tmax` (glass lets shadow rays through).
    pub fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        self.walk(o, d, tmax, true).is_some()
    }

    fn walk(&self, o: Vec3, d: Vec3, tmax: f32, any_opaque: bool) -> Option<(f32, usize)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = Vec3::ONE / d;
        let mut best: Option<(f32, usize)> = None;
        let mut tm = tmax;
        let mut stack = [0u32; MAX_DEPTH + 2];
        let mut sp = 1usize;
        while sp > 0 {
            sp -= 1;
            let nd = self.nodes[stack[sp] as usize];
            if slab(o, inv, &nd) >= tm {
                continue;
            }
            if nd.n > 0 {
                for i in nd.a..nd.a + nd.n {
                    let tr = &self.tris[i as usize];
                    if any_opaque && self.mats[tr.mat as usize].kind == KIND_GLASS {
                        continue;
                    }
                    if let Some(t) = hit_tri(o, d, tr) {
                        if t < tm {
                            tm = t;
                            best = Some((t, i as usize));
                            if any_opaque {
                                return best;
                            }
                        }
                    }
                }
            } else {
                let (l, r) = (stack[sp] + 1, nd.a);
                // near child on top
                let near_l = slab(o, inv, &self.nodes[l as usize]) <= slab(o, inv, &self.nodes[r as usize]);
                let (first, second) = if near_l { (r, l) } else { (l, r) };
                stack[sp] = first;
                stack[sp + 1] = second;
                sp += 2;
            }
        }
        best
    }
}

/// Entry distance into the node box (`f32::INFINITY` when missed or behind).
fn slab(o: Vec3, inv: Vec3, n: &GpuNode) -> f32 {
    let t0 = (Vec3::from(n.min) - o) * inv;
    let t1 = (Vec3::from(n.max) - o) * inv;
    let lo = t0.min(t1).max_element().max(0.0);
    let hi = t0.max(t1).min_element();
    if lo <= hi { lo } else { f32::INFINITY }
}

const EPS_MIN: f32 = 1e-4;
/// 8 float steps of the coordinate.
const EPS_REL: f32 = 1e-6;

/// Ray offset and nearest accepted hit for a ray from `o` that ends at `p`: a point rounds to the
/// float step of its largest coordinate, so a fixed length would vanish far from the origin.
fn ray_eps(o: Vec3, p: Vec3) -> f32 {
    EPS_MIN.max(EPS_REL * o.abs().max(p.abs()).max_element())
}

fn hit_tri(o: Vec3, d: Vec3, tr: &GpuTri) -> Option<f32> {
    let e1 = Vec3::from(tr.e1);
    let e2 = Vec3::from(tr.e2);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - Vec3::from(tr.v0);
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > ray_eps(o, o)).then_some(t)
}

/// What the view leaves out: the section box and plane, hidden and ghosted categories, drawing
/// aids. The same tests as `clipped` and `vertex_hidden` of the raster shaders.
#[derive(Clone, Debug)]
pub struct Cut {
    /// A point is kept when `n . p <= d` for every plane.
    planes: Vec<(Vec3, f32)>,
    cats: [[f32; 4]; 4],
    fills_hidden: bool,
    /// The open ground of the view: height, centre and half side of its square.
    ground: Option<(f32, [f32; 2], f32)>,
}

/// Soil of the open ground: what the sky shows below the horizon, as sRGB in a colour tag.
const TAG_SOIL: u32 = 0x4000_0000 | 149 << 16 | 144 << 8 | 137;

impl Cut {
    pub fn of(u: &crate::FrameUniforms) -> Cut {
        let mut planes = Vec::new();
        if u.clip_min[3] > 0.5 {
            let [c, s, cx, cy] = if u.cut_turn[1] != 0.0 { u.cut_turn } else { [1.0, 0.0, 0.0, 0.0] };
            // the box in its own axes: q = centre + R^-1 (p - centre)
            for (k, axis, centre) in [(0, Vec3::new(c, s, 0.0), cx), (1, Vec3::new(-s, c, 0.0), cy), (2, Vec3::Z, 0.0)] {
                let at = axis.truncate().dot(glam::Vec2::new(cx, cy)) - centre;
                planes.push((axis, u.clip_max[k] + at + 1e-4));
                planes.push((-axis, -(u.clip_min[k] + at) + 1e-4));
            }
        }
        let n = Vec3::new(u.cut_plane[0], u.cut_plane[1], u.cut_plane[2]);
        if n != Vec3::ZERO {
            planes.push((n, u.cut_plane[3] + 1e-4));
        }
        Cut { planes, cats: u.cats, fills_hidden: u.style[2] > 0.5, ground: None }
    }

    /// With the ground the view draws under the model (`Renderer::prepare`): it takes the shadows.
    pub fn with_ground(mut self, scene: &Scene, u: &crate::FrameUniforms) -> Cut {
        if u.quality() != crate::Quality::Off {
            let grade = scene.grade();
            let site = !u.is_cut() && u.eye[2] > grade;
            let z = if site { grade } else { scene.bounds.map_or(0.0, |b| b.min.z.min(0.0)) } - 0.012;
            self.ground = Some((z, [u.eye[0], u.eye[1]], (u.eye[3] * 6.0).max(60.0)));
        }
        self
    }

    fn hides(&self, tag: u32) -> bool {
        let k = ((tag >> 24) & 15) as usize;
        let t = tag & 0xF000_7FFF;
        t == 26 || t == 27 || self.cats[k / 4][k % 4] <= 0.0 || (self.fills_hidden && tag & 0xF000_0000 == 0x1000_0000)
    }

    /// The part of a triangle on the kept side of every plane, as a convex polygon.
    fn clip(&self, p: [Vec3; 3]) -> Vec<Vec3> {
        let mut poly = p.to_vec();
        let far = p.iter().map(|v| v.abs().max_element()).fold(0.0, f32::max);
        for &(n, d) in &self.planes {
            let d = d + far * 4.8e-7;
            let mut out = Vec::with_capacity(poly.len() + 1);
            for (i, &a) in poly.iter().enumerate() {
                let b = poly[(i + 1) % poly.len()];
                let (da, db) = (n.dot(a) - d, n.dot(b) - d);
                if da <= 0.0 {
                    out.push(a);
                }
                if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
                    out.push(a + (b - a) * (da / (da - db)));
                }
            }
            poly = out;
            if poly.len() < 3 {
                break;
            }
        }
        poly
    }
}

#[derive(Default)]
struct Builder {
    /// Adding stops past this many; zero: no limit.
    max: usize,
    cut: Option<Cut>,
    tris: Vec<GpuTri>,
    mats: Vec<GpuMat>,
    tags: Vec<u32>,
}

impl Builder {
    fn add(&mut self, m: &SceneMesh, x: Mat4, element: u32) {
        if self.cut.as_ref().is_some_and(|c| c.hides(m.tag)) {
            return;
        }
        let mat = match self.tags.iter().position(|t| *t == m.tag) {
            Some(i) => i as u32,
            None => {
                self.tags.push(m.tag);
                self.mats.push(material(m.tag));
                (self.mats.len() - 1) as u32
            }
        };
        for t in &m.triangles {
            if self.max > 0 && self.tris.len() > self.max {
                return;
            }
            let Some(p) = t
                .iter()
                .map(|i| m.positions.get(*i as usize).map(|v| x.transform_point3(Vec3::from(*v))))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let p = [p[0], p[1], p[2]];
            let poly = match &self.cut {
                Some(c) => c.clip(p),
                None => p.to_vec(),
            };
            for i in 1..poly.len().saturating_sub(1) {
                let p = [poly[0], poly[i], poly[i + 1]];
                if !tri_ok(&p) {
                    continue;
                }
                self.tris.push(GpuTri {
                    v0: p[0].to_array(),
                    mat,
                    e1: (p[1] - p[0]).to_array(),
                    element,
                    e2: (p[2] - p[0]).to_array(),
                    _pad: 0,
                });
            }
        }
    }

    fn finish(self) -> PtScene {
        let n = self.tris.len();
        let boxes: Vec<Aabb> = self.tris.iter().map(tri_box).collect();
        let cents: Vec<Vec3> = boxes.iter().map(|b| (b.min + b.max) * 0.5).collect();
        let mut order: Vec<u32> = (0..n as u32).collect();
        let mut nodes = Vec::with_capacity(2 * n / LEAF + 1);
        let mut depth = 0;
        if n > 0 {
            build_node(&boxes, &cents, &mut order, 0, 0, &mut nodes, &mut depth);
        }
        let tris = order.iter().map(|i| self.tris[*i as usize]).collect();
        PtScene { tris, nodes, mats: self.mats, depth }
    }
}

fn tri_box(t: &GpuTri) -> Aabb {
    let v0 = Vec3::from(t.v0);
    let mut b = Aabb::EMPTY;
    for p in [v0, v0 + Vec3::from(t.e1), v0 + Vec3::from(t.e2)] {
        b.grow(p);
    }
    // flat triangles: pad so the slab test never rounds them away
    let e = Vec3::splat(1e-5 * (1.0 + b.min.abs().max(b.max.abs()).max_element()));
    Aabb { min: b.min - e, max: b.max + e }
}

fn area(b: &Aabb) -> f32 {
    let d = (b.max - b.min).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

/// Binned SAH split; a median split when SAH finds no gain or the tree gets deep.
fn build_node(
    boxes: &[Aabb],
    cents: &[Vec3],
    order: &mut [u32],
    first: u32,
    depth: usize,
    nodes: &mut Vec<GpuNode>,
    max_depth: &mut usize,
) {
    *max_depth = (*max_depth).max(depth);
    let me = nodes.len();
    let mut b = Aabb::EMPTY;
    let mut cb = Aabb::EMPTY;
    for i in order.iter() {
        let x = &boxes[*i as usize];
        b.grow(x.min);
        b.grow(x.max);
        cb.grow(cents[*i as usize]);
    }
    nodes.push(GpuNode { min: b.min.to_array(), a: first, max: b.max.to_array(), n: order.len() as u32 });
    let ext = cb.max - cb.min;
    let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
    if order.len() <= LEAF || depth >= MAX_DEPTH || ext[axis] <= 0.0 {
        return;
    }
    let lo = cb.min[axis];
    let scale = BINS as f32 / ext[axis];
    let bin = |i: u32| (((cents[i as usize][axis] - lo) * scale) as usize).min(BINS - 1);
    let mut cnt = [0usize; BINS];
    let mut bb = [Aabb::EMPTY; BINS];
    for i in order.iter() {
        let k = bin(*i);
        cnt[k] += 1;
        bb[k].grow(boxes[*i as usize].min);
        bb[k].grow(boxes[*i as usize].max);
    }
    // cost of splitting after bin k: right sweep then left sweep
    let mut right = [0.0f32; BINS];
    let (mut acc, mut c) = (Aabb::EMPTY, 0usize);
    for k in (1..BINS).rev() {
        acc.grow(bb[k].min);
        acc.grow(bb[k].max);
        c += cnt[k];
        right[k] = if c > 0 { area(&acc) * c as f32 } else { 0.0 };
    }
    let (mut acc, mut c) = (Aabb::EMPTY, 0usize);
    let mut best = (f32::INFINITY, 0usize);
    for k in 0..BINS - 1 {
        acc.grow(bb[k].min);
        acc.grow(bb[k].max);
        c += cnt[k];
        if c == 0 || c == order.len() {
            continue;
        }
        let cost = area(&acc) * c as f32 + right[k + 1];
        if cost < best.0 {
            best = (cost, k);
        }
    }
    let leaf_cost = area(&b) * order.len() as f32;
    let mid = if best.0.is_finite() && (best.0 < leaf_cost || order.len() > 4 * LEAF) {
        let mut m = 0;
        for j in 0..order.len() {
            if bin(order[j]) <= best.1 {
                order.swap(j, m);
                m += 1;
            }
        }
        m
    } else if order.len() > LEAF {
        let m = order.len() / 2;
        order.select_nth_unstable_by(m, |a, c| cents[*a as usize][axis].total_cmp(&cents[*c as usize][axis]));
        m
    } else {
        return;
    };
    let (l, r) = order.split_at_mut(mid);
    nodes[me].n = 0;
    build_node(boxes, cents, l, first, depth + 1, nodes, max_depth);
    nodes[me].a = nodes.len() as u32;
    build_node(boxes, cents, r, first + mid as u32, depth + 1, nodes, max_depth);
}

/// PCG hash; the shader's `pcg` is the same.
pub fn pcg(v: u32) -> u32 {
    let s = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

/// Random stream of one pixel and one sample.
pub struct Rng(u32);

impl Rng {
    pub fn new(pixel: u32, sample: u32, seed: u32) -> Rng {
        Rng(pcg(pixel ^ pcg(sample.wrapping_add(pcg(seed)))))
    }
    pub fn next_f32(&mut self) -> f32 {
        self.0 = pcg(self.0);
        (self.0 >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

fn onb(n: Vec3) -> (Vec3, Vec3) {
    let s = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    (Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x), Vec3::new(b, s + n.y * n.y * a, -n.y))
}

fn cosine_dir(n: Vec3, u1: f32, u2: f32) -> Vec3 {
    let r = u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (t, b) = onb(n);
    (t * (r * phi.cos()) + b * (r * phi.sin()) + n * (1.0 - u1).max(0.0).sqrt()).normalize()
}

fn sun_dir(sky: &Sky, u1: f32, u2: f32) -> Vec3 {
    let s = Vec3::from(sky.to_sun);
    let r = sky.sun_radius * u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (t, b) = onb(s);
    (s + t * (r * phi.cos()) + b * (r * phi.sin())).normalize()
}

/// The radiance the ACES fit of the resolve pass turns into `y`.
fn unaces(y: f32) -> f32 {
    let y = y.clamp(0.0, 0.999);
    let (a, b, c) = (2.43 * y - 2.51, 0.59 * y - 0.03, 0.14 * y);
    (-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a)
}

impl Frame {
    /// The primary ray through `(sx, sy)` of -1..1, up positive: origin and unit direction.
    pub fn ray(&self, sx: f32, sy: f32) -> (Vec3, Vec3) {
        let (eye, fwd) = (Vec3::from(self.eye), Vec3::from(self.fwd));
        let off = Vec3::from(self.right) * sx + Vec3::from(self.up) * sy;
        if self.parallel != 0 {
            (eye + off, fwd)
        } else {
            (eye, (fwd + off).normalize())
        }
    }
}

/// One sample of pixel `(x, y)`: linear radiance. Mirrors `trace` in pathtrace.wgsl.
pub fn sample(sc: &PtScene, f: &Frame, x: u32, y: u32) -> Vec3 {
    let mut rng = Rng::new(y * f.width + x, f.sample, f.seed);
    let sx = ((x as f32 + rng.next_f32()) / f.width as f32) * 2.0 - 1.0;
    let sy = 1.0 - ((y as f32 + rng.next_f32()) / f.height as f32) * 2.0;
    let (mut o, mut d) = f.ray(sx, sy);
    let mut thru = Vec3::ONE;
    let mut l = Vec3::ZERO;
    let sky = &f.sky;
    let (mut bounce, mut panes) = (0, 0);
    loop {
        let Some((t, i)) = sc.closest(o, d, f32::INFINITY) else {
            l += thru * sky.radiance(d);
            if bounce == 0 && sky.sun > 0.0 && d.dot(Vec3::from(sky.to_sun)) > sky.sun_radius.cos() {
                // the disk itself: irradiance over its solid angle
                let omega = std::f32::consts::TAU * (1.0 - sky.sun_radius.cos());
                l += Vec3::from(sky.sun_rgb) * (sky.sun / omega.max(1e-6));
            }
            break;
        };
        let tr = &sc.tris[i];
        let m = &sc.mats[tr.mat as usize];
        let mut n = Vec3::from(tr.e1).cross(Vec3::from(tr.e2)).normalize();
        if n.dot(d) > 0.0 {
            n = -n;
        }
        let p = o + d * t;
        let eps = ray_eps(o, p);
        let alb = Vec3::from(m.albedo);
        if m.kind == KIND_GLASS {
            panes += 1;
            if panes > MAX_PANES {
                break;
            }
            let c = (-d.dot(n)).clamp(0.0, 1.0);
            let fr = 0.04 + 0.96 * (1.0 - c).powi(5);
            if rng.next_f32() < fr {
                d -= n * (2.0 * d.dot(n));
                o = p + n * eps;
            } else {
                thru *= alb.lerp(Vec3::ONE, 0.6);
                o = p - n * eps;
            }
            continue;
        }
        if m.kind == KIND_CUT && bounce == 0 {
            l += thru * Vec3::from(m.albedo.map(unaces)) / f.exposure;
            break;
        }
        if bounce == f.bounces {
            break;
        }
        // sun: next event estimation, Lambert
        let u1 = rng.next_f32();
        let u2 = rng.next_f32();
        let po = p + n * eps;
        if sky.sun > 0.0 {
            let s = sun_dir(sky, u1, u2);
            let c = n.dot(s);
            if c > 0.0 && !sc.occluded(po, s, f32::INFINITY) {
                l += thru * alb * Vec3::from(sky.sun_rgb) * (sky.sun * c / std::f32::consts::PI);
            }
        }
        thru *= alb;
        d = cosine_dir(n, rng.next_f32(), rng.next_f32());
        o = po;
        // Russian roulette after two bounces keeps long paths cheap without bias
        if bounce >= 2 {
            let q = thru.max_element().clamp(0.05, 0.95);
            if rng.next_f32() > q {
                break;
            }
            thru /= q;
        }
        bounce += 1;
    }
    l
}

/// Mean brightness a still is exposed for when it would be darker.
const KEY: f32 = 0.12;
/// Most the exposure opens: beyond this the picture is mostly noise.
const MAX_GAIN: f32 = 24.0;

/// How much the exposure of `f` opens, as an eye does: a room lit through its windows or a night
/// view would be nearly black. Never below 1, so a daylight picture is exposed as asked. Measured
/// by a few hundred CPU paths; the log average lets a bright window not hide a dark room.
pub fn auto_gain(sc: &PtScene, f: &Frame) -> f32 {
    let mut g = *f;
    (g.width, g.height) = (32, 24);
    let mut sum = 0.0;
    for y in 0..g.height {
        for x in 0..g.width {
            let mut c = Vec3::ZERO;
            for k in 0..8 {
                g.sample = k;
                c += sample(sc, &g, x, y);
            }
            let lum = (c / 8.0).dot(Vec3::new(0.2126, 0.7152, 0.0722)) * f.exposure;
            sum += (lum.max(0.0) + 1e-3).ln();
        }
    }
    let mean = (sum / (g.width * g.height) as f32).exp();
    (KEY / mean).clamp(1.0, MAX_GAIN)
}

/// CPU reference: `spp` samples per pixel from sample 0, linear radiance, row-major.
pub fn render_cpu(sc: &PtScene, f: &Frame, spp: u32) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; (f.width * f.height) as usize];
    let mut fr = *f;
    for s in 0..spp {
        fr.sample = s;
        for y in 0..f.height {
            for x in 0..f.width {
                out[(y * f.width + x) as usize] += sample(sc, &fr, x, y);
            }
        }
    }
    out.iter_mut().for_each(|v| *v /= spp.max(1) as f32);
    out
}

/// Rows per pass so one pass stays near `target_ms` of GPU time: the UI keeps its frame rate,
/// and a big image still converges a full sample per few frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pacer {
    pub rows: u32,
    pub height: u32,
    pub target_ms: f32,
}

impl Pacer {
    pub fn new(height: u32) -> Pacer {
        Pacer { rows: (height / 8).max(1), height: height.max(1), target_ms: 12.0 }
    }
    /// After a pass of `self.rows` rows took `ms`.
    pub fn update(&mut self, ms: f32) {
        if !(ms.is_finite() && ms > 0.0) {
            return;
        }
        let k = (self.target_ms / ms).clamp(0.5, 2.0);
        self.rows = ((self.rows as f32 * k) as u32).clamp(1, self.height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], tag: u32) -> SceneMesh {
        SceneMesh { element: 1, tag, positions: vec![a, b, c, d], triangles: vec![[0, 1, 2], [0, 2, 3]] }
    }

    fn ground(h: f32, tag: u32) -> SceneMesh {
        quad([-h, -h, 0.0], [h, -h, 0.0], [h, h, 0.0], [-h, h, 0.0], tag)
    }

    fn down_cam() -> PtCamera {
        PtCamera { eye: Vec3::new(0.0, 0.0, 2.0), target: Vec3::ZERO, up: Vec3::Y, fov_y: 0.6, parallel: 0.0 }
    }

    fn mean(v: &[Vec3]) -> Vec3 {
        v.iter().copied().sum::<Vec3>() / v.len() as f32
    }

    /// Three double-glazed panes (six faces) are more than the bounce budget: still see-through.
    #[test]
    fn many_panes_are_still_clear() {
        let glass = crate::scene::TAG_GLASS;
        let mut meshes = vec![ground(2.0, 6)];
        for i in 0..6 {
            let z = 0.2 + 0.1 * i as f32;
            meshes.push(quad([-1.0, -1.0, z], [1.0, -1.0, z], [1.0, 1.0, z], [-1.0, 1.0, z], glass));
        }
        let clear = PtScene::from_meshes(&meshes[..1]);
        let glazed = PtScene::from_meshes(&meshes);
        let f = Frame::new(&down_cam(), 8, 8, 1, Sky::uniform(1.0));
        let (a, b) = (mean(&render_cpu(&clear, &f, 64)), mean(&render_cpu(&glazed, &f, 64)));
        assert!(b.x > 0.08 * a.x, "through six faces {b} against {a}");
    }

    /// Four walls with a door gap and a window on a lawn, a roof over them; `cut`: the section
    /// fills at that height, of that tag.
    pub(super) fn house(cut: Option<(f32, u32)>) -> Vec<SceneMesh> {
        let solid = |a: [f32; 3], b: [f32; 3], tag: u32| {
            let p = |x: usize, y: usize, z: usize| [[a[0], b[0]][x], [a[1], b[1]][y], [a[2], b[2]][z]];
            let faces = [
                [p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)],
                [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
                [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)],
                [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)],
                [p(1, 1, 0), p(0, 1, 0), p(0, 1, 1), p(1, 1, 1)],
                [p(0, 1, 0), p(0, 0, 0), p(0, 0, 1), p(0, 1, 1)],
            ];
            SceneMesh {
                element: 1,
                tag,
                positions: faces.concat(),
                triangles: (0..6u32).flat_map(|i| [[4 * i, 4 * i + 1, 4 * i + 2], [4 * i, 4 * i + 2, 4 * i + 3]]).collect(),
            }
        };
        let walls = [
            ([-3.0, -2.0, 0.0], [-0.6, -1.6, 2.6]),
            ([0.6, -2.0, 0.0], [3.0, -1.6, 2.6]),
            ([-3.0, 1.6, 0.0], [3.0, 2.0, 2.6]),
            ([-3.0, -1.6, 0.0], [-2.6, 1.6, 2.6]),
            ([2.6, -1.6, 0.0], [3.0, 1.6, 2.6]),
        ];
        let mut out = vec![ground(20.0, crate::scene::tag_rgb([150, 160, 130], false))];
        out.extend(walls.iter().map(|(a, b)| solid(*a, *b, 0)));
        out.push(solid([-0.6, -1.85, 0.0], [0.6, -1.8, 2.1], crate::scene::TAG_GLASS));
        out.push(solid([-3.2, -2.2, 2.6], [3.2, 2.2, 2.8], 9));
        if let Some((z, tag)) = cut {
            out.extend(walls.iter().map(|(a, b)| quad([a[0], a[1], z], [b[0], a[1], z], [b[0], b[1], z], [a[0], b[1], z], tag)));
        }
        out
    }

    /// The corners of the model box fall on the same pixel in the view and in the still, to under a
    /// pixel of a full screen; a lens 5 % off does not.
    #[test]
    fn the_still_projects_the_box_where_the_view_does() {
        let b = tiny_model().bounds.unwrap();
        let corner = |i: u32| {
            let pick = |bit: u32, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
            Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z))
        };
        for ortho in [false, true] {
            for (w, h) in [(1920u32, 1080u32), (1080, 1920)] {
                let cam = crate::OrbitCamera { target: Vec3::new(0.0, 0.0, 0.3), distance: 4.0, scene_radius: 4.0, ortho, ..Default::default() };
                let vp = cam.view_proj(w as f32 / h as f32);
                let px = |x: f32, y: f32| glam::Vec2::new((x * 0.5 + 0.5) * w as f32, (0.5 - y * 0.5) * h as f32);
                let worst = |pt: &PtCamera| {
                    let f = Frame::new(pt, w, h, 1, Sky::uniform(1.0));
                    let (r, u) = (Vec3::from(f.right), Vec3::from(f.up));
                    (0..8).map(corner).fold(0.0f32, |m, p| {
                        let v = vp.project_point3(p);
                        let q = p - Vec3::from(f.eye);
                        let z = if f.parallel != 0 { 1.0 } else { q.dot(Vec3::from(f.fwd)) };
                        let still = px(q.dot(r) / (z * r.length_squared()), q.dot(u) / (z * u.length_squared()));
                        m.max(still.distance(px(v.x, v.y)))
                    })
                };
                let right = PtCamera::from_orbit(&cam);
                let d = worst(&right);
                assert!(d < 1.0, "ortho {ortho} {w}x{h}: a corner is {d} px off");
                let off = PtCamera { fov_y: right.fov_y * 1.05, parallel: right.parallel * 1.05, ..right };
                let d = worst(&off);
                assert!(d > 1.0, "ortho {ortho} {w}x{h}: a lens 5 % off moves only {d} px");
            }
        }
    }

    #[test]
    fn the_still_stands_on_the_ground_of_the_view() {
        let scene = tiny_model();
        let cam = crate::OrbitCamera::default();
        let u = crate::FrameUniforms::new(&cam, 1.0, None);
        let cut = Cut::of(&u).with_ground(&scene, &u);
        let below = |s: &PtScene| s.closest(Vec3::new(20.0, 20.0, 5.0), -Vec3::Z, f32::INFINITY).map(|h| 5.0 - h.0);
        let z = below(&PtScene::build_cut(&scene, Some(cut.clone())).unwrap()).expect("ground");
        let grade = scene.grade().min(scene.bounds.map_or(0.0, |b| b.min.z));
        assert!(z < scene.grade() && z > grade - 0.1, "ground at {z}");
        assert_eq!(below(&PtScene::build_cut(&scene, Some(Cut::of(&u))).unwrap()), None);
        // the ground does not count against the limit of the model
        let n = PtScene::build_cut(&scene, Some(Cut::of(&u))).unwrap().tris.len();
        assert_eq!(PtScene::build_limited(&scene, Some(cut), n).unwrap().tris.len(), n + 2);
    }

    pub(super) fn tiny_model() -> Scene {
        Scene::new(tiny_meshes().split_off(1))
    }

    #[test]
    fn exposure_opens_indoors_and_at_night_but_not_by_day() {
        let sc = PtScene::build(&tiny_model()).unwrap();
        let day = Sky::clear(Vec3::new(-0.4, -0.5, 0.75).normalize());
        let mut night = day;
        (night.sun, night.glow) = (0.0, 0.0);
        night.sky = night.sky.map(|v| v * 0.15);
        let cam = |eye: Vec3, target: Vec3| PtCamera { eye, target, up: Vec3::Z, fov_y: 0.8, parallel: 0.0 };
        let out = cam(Vec3::new(-3.0, -3.0, 2.0), Vec3::new(0.0, 0.0, 0.4));
        // under a closed box only bounced light arrives
        let inside = cam(Vec3::new(0.0, 0.0, 0.5), Vec3::new(1.0, 0.3, 0.4));
        let gain = |c: &PtCamera, sky: Sky| auto_gain(&sc, &Frame::new(c, 320, 240, 1, sky));
        assert_eq!(gain(&out, day), 1.0, "a daylight picture is as before");
        assert!(gain(&inside, day) > 4.0, "{}", gain(&inside, day));
        assert!(gain(&out, night) > 1.5, "{}", gain(&out, night));
    }

    #[test]
    fn a_section_box_and_hidden_categories_leave_the_still() {
        let scene = tiny_model();
        let all = PtScene::build(&scene).unwrap();
        let cam = crate::OrbitCamera::default();
        let base = crate::FrameUniforms::new(&cam, 1.0, None);
        let half = crate::Aabb { min: Vec3::new(-30.0, -30.0, -1.0), max: Vec3::new(30.0, 30.0, 0.5) };
        for turn in [0.0, 0.7] {
            let u = base.with_clip(Some(half)).with_cut(turn, None);
            let cut = PtScene::build_cut(&scene, Some(Cut::of(&u))).unwrap();
            let top = |s: &PtScene| s.tris.iter().flat_map(|t| [t.v0[2], t.v0[2] + t.e1[2], t.v0[2] + t.e2[2]]).fold(f32::MIN, f32::max);
            assert!(top(&all) > 0.99 && (top(&cut) - 0.5).abs() < 1e-3, "turn {turn}: {} {}", top(&all), top(&cut));
        }
        let mut cov = [1.0; 16];
        cov[3] = 0.0;
        let meshes = [ground(1.0, 2), ground(1.0, 2 | 3 << 24), ground(1.0, 26)];
        let kept = PtScene::build_cut(&Scene::new(meshes.to_vec()), Some(Cut::of(&base.with_categories(&cov)))).unwrap();
        assert_eq!(kept.tris.len(), 2, "a hidden category and the axes are left out");
    }

    #[test]
    fn the_triangle_limit_counts_what_is_left_after_the_cut() {
        let meshes: Vec<SceneMesh> = (0..50).map(|i| {
            let x = i as f32 * 3.0;
            quad([x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x + 1.0, 1.0, 0.0], [x, 1.0, 0.0], 2)
        }).collect();
        let scene = Scene::new(meshes);
        assert!(matches!(PtScene::build_limited(&scene, None, 20), Err(BuildError::TooBig { .. })));
        let boxed = crate::Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(5.0, 2.0, 1.0) };
        let u = crate::FrameUniforms::new(&crate::OrbitCamera::default(), 1.0, None).with_clip(Some(boxed));
        let s = PtScene::build_limited(&scene, Some(Cut::of(&u)), 20).expect("two quads are left");
        assert!(s.tris.len() >= 4 && s.tris.len() <= 20);
    }

    #[test]
    fn a_section_fill_shows_its_own_colour() {
        let fill = crate::style::TAG_CAP | 0x00B4_5A3C;
        let sc = PtScene::from_meshes(&[ground(2.0, fill)]);
        for sky in [Sky::uniform(0.1), Sky::clear(Vec3::Z)] {
            let mut f = Frame::new(&down_cam(), 4, 4, 1, sky);
            f.exposure = 2.0;
            let got = mean(&render_cpu(&sc, &f, 2)) * f.exposure;
            let shown = got.to_array().map(|x| (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14));
            for (s, want) in shown.iter().zip(material(fill).albedo) {
                assert!((s - want).abs() < 2e-3, "{shown:?} against {:?}", material(fill).albedo);
            }
        }
    }

    /// Box on a plane.
    fn tiny_meshes() -> Vec<SceneMesh> {
        let mut ms = vec![ground(20.0, crate::scene::tag_rgb([180, 170, 150], false))];
        let (a, b) = (Vec3::new(-0.5, -0.5, 0.0), Vec3::new(0.5, 0.5, 1.0));
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        let faces = [
            quad(p(a.x, a.y, b.z), p(b.x, a.y, b.z), p(b.x, b.y, b.z), p(a.x, b.y, b.z), 2),
            quad(p(a.x, a.y, a.z), p(b.x, a.y, a.z), p(b.x, a.y, b.z), p(a.x, a.y, b.z), 2),
            quad(p(b.x, a.y, a.z), p(b.x, b.y, a.z), p(b.x, b.y, b.z), p(b.x, a.y, b.z), 2),
            quad(p(a.x, b.y, a.z), p(b.x, b.y, a.z), p(b.x, b.y, b.z), p(a.x, b.y, b.z), 2),
            quad(p(a.x, a.y, a.z), p(a.x, b.y, a.z), p(a.x, b.y, b.z), p(a.x, a.y, b.z), 2),
        ];
        ms.extend(faces);
        ms
    }

    /// `tiny_meshes` under sun and sky (the GPU test uses the same scene).
    pub(crate) fn tiny_scene() -> (PtScene, Frame) {
        let sc = PtScene::from_meshes(&tiny_meshes());
        let cam = PtCamera { eye: Vec3::new(3.0, -4.0, 2.5), target: Vec3::new(0.0, 0.0, 0.4), up: Vec3::Z, fov_y: 0.7, parallel: 0.0 };
        let f = Frame::new(&cam, 48, 32, 7, Sky::clear(Vec3::new(0.4, -0.3, 0.7)));
        (sc, f)
    }

    /// The tiny scene tilted (on an axis-aligned face the hit point is exact and no offset is
    /// needed) and moved by `at`. Corners and eye sit on a 1/1024 m raster, which floats hold
    /// exactly at 5 km too, so the moved scene is the same scene.
    pub(crate) fn tilted_scene(at: Vec3) -> (PtScene, Frame) {
        let q = glam::Quat::from_axis_angle(Vec3::new(1.0, 2.0, 0.5).normalize(), 0.6);
        let turn = |p: Vec3| (q * p * 1024.0).round() / 1024.0;
        let mut ms = tiny_meshes();
        for p in ms.iter_mut().flat_map(|m| m.positions.iter_mut()) {
            *p = (turn(Vec3::from(*p)) + at).to_array();
        }
        let (eye, target) = (turn(Vec3::new(3.0, -4.0, 2.5)), turn(Vec3::new(0.0, 0.0, 0.4)));
        let cam = PtCamera { eye, target, up: Vec3::Z, fov_y: 0.7, parallel: 0.0 };
        let mut f = Frame::new(&cam, 48, 32, 7, Sky::clear(Vec3::new(0.4, -0.3, 0.7)));
        f.eye = (eye + at).to_array();
        (PtScene::from_meshes(&ms), f)
    }

    /// Places 5 km out; the second one is also high, so every coordinate is coarse.
    pub(crate) const FAR: [Vec3; 2] = [Vec3::new(5000.0, 5000.0, 0.0), Vec3::new(5000.0, 5000.0, 5000.0)];

    /// Means of the luminance within 0.5 % and the mean pixel error under 1 % of the mean. Surfaces
    /// that shadow themselves darken these scenes by 2 % and 25 %.
    pub(crate) fn assert_same_picture(near: &[Vec3], far: &[Vec3], what: &str) {
        let lum = |c: &Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert_eq!(near.len(), far.len());
        let n = near.len() as f32;
        let (a, b) = (near.iter().map(lum).sum::<f32>() / n, far.iter().map(lum).sum::<f32>() / n);
        assert!(a > 0.05, "{what}: too dark to compare: {a}");
        assert!((a - b).abs() < 0.005 * a, "{what}: means near {a} far {b}");
        let err = near.iter().zip(far).map(|(x, y)| (lum(x) - lum(y)).abs()).sum::<f32>() / n;
        assert!(err < 0.01 * a, "{what}: pixel error {err} vs mean {a}");
    }

    #[test]
    fn a_scene_far_from_the_origin_is_the_same_picture() {
        let shot = |at| {
            let (sc, f) = tilted_scene(at);
            render_cpu(&sc, &f, 16)
        };
        let near = shot(Vec3::ZERO);
        for at in FAR {
            assert_same_picture(&near, &shot(at), &format!("cpu at {at}"));
        }
    }

    #[test]
    fn the_ray_offset_outgrows_the_float_step() {
        assert_eq!(ray_eps(Vec3::ZERO, Vec3::splat(20.0)), EPS_MIN, "near the origin nothing changes");
        for x in [150.0f32, 2_000.0, 5_000.0, 60_000.0, 1e6] {
            let e = ray_eps(Vec3::ZERO, Vec3::new(1.0, -x, 0.0));
            assert_eq!(e, ray_eps(Vec3::new(1.0, -x, 0.0), Vec3::ZERO), "start and end of the ray count alike");
            assert!(e >= 4.0 * (x.next_up() - x), "{x}: offset {e}");
        }
    }

    #[test]
    fn bvh_closest_equals_brute_force() {
        let mut r = Rng::new(1, 2, 3);
        let mut ms = Vec::new();
        for _ in 0..1500 {
            let c = Vec3::new(r.next_f32(), r.next_f32(), r.next_f32()) * 10.0;
            let v = |r: &mut Rng| (c + Vec3::new(r.next_f32(), r.next_f32(), r.next_f32()) - 0.5).to_array();
            ms.push(SceneMesh { element: 0, tag: 0, positions: vec![v(&mut r), v(&mut r), v(&mut r)], triangles: vec![[0, 1, 2]] });
        }
        // broken index and a degenerate triangle are left out
        ms.push(SceneMesh { element: 0, tag: 0, positions: vec![[0.0; 3]; 3], triangles: vec![[0, 1, 9], [0, 1, 2]] });
        let sc = PtScene::from_meshes(&ms);
        assert_eq!(sc.tris.len(), 1500);
        assert!(sc.depth <= MAX_DEPTH);
        for _ in 0..800 {
            let o = Vec3::new(r.next_f32(), r.next_f32(), r.next_f32()) * 14.0 - 2.0;
            let d = (Vec3::new(r.next_f32(), r.next_f32(), r.next_f32()) - 0.5).normalize();
            let brute = sc.tris.iter().filter_map(|t| hit_tri(o, d, t)).fold(f32::INFINITY, f32::min);
            let got = sc.closest(o, d, f32::INFINITY).map_or(f32::INFINITY, |h| h.0);
            assert_eq!(got, brute, "ray {o} {d}");
            assert_eq!(sc.occluded(o, d, f32::INFINITY), brute.is_finite());
        }
    }

    #[test]
    fn empty_scene_sees_only_sky_and_too_big_is_refused() {
        let sc = PtScene::from_meshes(&[]);
        let f = Frame::new(&down_cam(), 4, 4, 1, Sky::uniform(0.7));
        assert!(render_cpu(&sc, &f, 2).iter().all(|v| (*v - Vec3::splat(0.7)).abs().max_element() < 1e-6));
        let big = SceneMesh { element: 0, tag: 0, positions: vec![[0.0; 3]; 3], triangles: vec![[0, 1, 2]; 1000] };
        let mut s = Scene::new(Vec::new());
        let inst = vec![Inst { m: Mat4::IDENTITY, element: 0 }; MAX_TRIS / 1000 + 1];
        s.instanced.push(crate::chunks::Instanced::new(1, std::sync::Arc::new(big), inst));
        assert!(matches!(PtScene::build(&s), Err(BuildError::TooBig { .. })));
    }

    #[test]
    fn same_seed_same_image_other_seed_other_noise() {
        let (sc, f) = tiny_scene();
        let a = render_cpu(&sc, &f, 3);
        assert_eq!(a, render_cpu(&sc, &f, 3));
        let mut g = f;
        g.seed += 1;
        assert_ne!(a, render_cpu(&sc, &g, 3));
    }

    /// White furnace: a lit plane under a uniform sky L reflects exactly albedo * L.
    #[test]
    fn uniform_sky_plane_converges_to_albedo_times_sky() {
        let tag = crate::scene::tag_rgb([188, 188, 188], false);
        let a = palette(base_tag(tag))[0];
        let sc = PtScene::from_meshes(&[ground(1e4, tag)]);
        let f = Frame::new(&down_cam(), 8, 8, 11, Sky::uniform(1.5));
        let m = mean(&render_cpu(&sc, &f, 256));
        assert!((m.x - a * 1.5).abs() < 0.01 * a * 1.5, "{m} vs {}", a * 1.5);
    }

    /// Lambert under the sun alone: radiance = albedo * E * cos / pi.
    #[test]
    fn sun_only_plane_matches_lambert() {
        let tag = crate::scene::tag_rgb([200, 200, 200], false);
        let a = palette(base_tag(tag))[0];
        let sc = PtScene::from_meshes(&[ground(1e4, tag)]);
        let mut sky = Sky::clear(Vec3::new(0.0, 0.6, 0.8));
        sky.sky = 0.0;
        sky.sun_rgb = [1.0; 3];
        sky.glow = 0.0;
        let mut f = Frame::new(&down_cam(), 8, 8, 5, sky);
        f.bounces = 1;
        let m = mean(&render_cpu(&sc, &f, 16));
        let want = a * sky.sun * 0.8 / std::f32::consts::PI;
        assert!((m.x - want).abs() < 0.005 * want, "{m} vs {want}");
    }

    /// The raster tables (mesh.wgsl palette, realistic.wgsl surface roughness) and ours agree.
    #[test]
    fn materials_mirror_the_raster_shaders() {
        let num = |s: &str| s.trim().trim_end_matches(')').parse::<f32>().unwrap();
        let mesh = include_str!("../mesh.wgsl");
        let pal = &mesh[mesh.find("fn palette(").unwrap()..];
        let pal = &pal[..pal.find("\n}\n").unwrap()];
        let mut seen = 0;
        for line in pal.lines().map(str::trim).filter(|l| l.starts_with("case ")) {
            let k: u32 = line[5..line.find('u').unwrap()].parse().unwrap();
            let v = &line[line.find("vec3<f32>(").unwrap() + 10..line.find(");").unwrap()];
            let rgb: Vec<f32> = v.split(',').map(num).collect();
            // the `t % 4` defaults are cases 0..3 of the second switch
            let got = if k < 4 { palette(100 + k) } else { palette(k) };
            assert_eq!(got.to_vec(), rgb, "palette case {k}");
            seen += 1;
        }
        // 14 named cases and the `t % 4` cases 0..2 (3 is `default`)
        assert_eq!(seen, 17);
        assert_eq!(palette(103), [0.58, 0.62, 0.68]);
        let real = include_str!("../realistic.wgsl");
        let sf = &real[real.find("fn surface(").unwrap()..];
        let sf = &sf[..sf.find("\n}\n").unwrap()];
        for line in sf.lines().map(str::trim).filter(|l| l.starts_with("case ") || l.starts_with("default")) {
            let r = num(line.rsplit(',').next().unwrap().trim_end_matches("); }"));
            if line.starts_with("default") {
                assert_eq!(roughness(1000), r);
                continue;
            }
            for k in line[5..line.find(':').unwrap()].split(',') {
                let k: u32 = k.trim().trim_end_matches('u').parse().unwrap();
                assert_eq!(roughness(k), r, "roughness case {k}");
            }
        }
        assert_eq!(material(crate::scene::TAG_GLASS).kind, KIND_GLASS);
        assert_eq!(material(5).kind, KIND_DIFFUSE);
    }

    #[test]
    fn shader_validates() {
        let src = include_str!("../pathtrace.wgsl");
        let m = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&m)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }

    #[test]
    fn struct_sizes_match_the_shader() {
        assert_eq!(std::mem::size_of::<GpuTri>(), 48);
        assert_eq!(std::mem::size_of::<GpuNode>(), 32);
        assert_eq!(std::mem::size_of::<GpuMat>(), 32);
        assert_eq!(std::mem::size_of::<Sky>(), 48);
        assert_eq!(std::mem::size_of::<Frame>(), 96 + 48);
    }

    #[test]
    fn pacer_tracks_the_target_and_stays_in_range() {
        let mut p = Pacer::new(800);
        assert_eq!(p.rows, 100);
        p.update(48.0);
        assert_eq!(p.rows, 50);
        for _ in 0..20 {
            p.update(1.0);
        }
        assert_eq!(p.rows, 800);
        p.update(f32::NAN);
        p.update(0.0);
        assert_eq!(p.rows, 800);
        for _ in 0..40 {
            p.update(1e6);
        }
        assert_eq!(p.rows, 1);
    }
}
