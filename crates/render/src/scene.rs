// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Scene: element meshes (element, layer) → flat GPU vertices and bounds for picking.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::sync::Arc;

pub const NO_SELECTION: u32 = u32::MAX;
/// Line tags (in the vertex `tag` field): face edges and the ground grid.
pub const TAG_EDGE: u32 = 0x8000_0000;
pub const TAG_GRID_MINOR: u32 = 0x8000_0001;
pub const TAG_GRID_MAJOR: u32 = 0x8000_0002;
pub const TAG_AXIS_X: u32 = 0x8000_0003;
pub const TAG_AXIS_Y: u32 = 0x8000_0004;
/// Face tags (shader palette): door, window, glass (transparent), transom, solid panel, slab.
pub const TAG_DOOR: u32 = 5;
pub const TAG_WINDOW: u32 = 6;
pub const TAG_GLASS: u32 = 8;
pub const TAG_MULLION: u32 = 9;
pub const TAG_PANEL: u32 = 10;
pub const TAG_SLAB: u32 = 11;
/// Building axes and reference planes: drawing aids, left out of the realistic style.
pub const TAG_AXIS_LINE: u32 = 26;
pub const TAG_REF_PLANE: u32 = 27;

pub fn is_datum(tag: u32) -> bool {
    matches!(crate::style::base_tag(tag), TAG_AXIS_LINE | TAG_REF_PLANE)
}
/// A plain face tag with this bit is shaded with its interpolated corner normals (round bodies).
pub const TAG_SMOOTH: u32 = 0x8000;

pub fn is_smooth(tag: u32) -> bool {
    tag & 0xF000_0000 == 0 && tag & TAG_SMOOTH != 0
}
/// Face colour directly in the tag: `TAG_RGB | 0xRRGGBB` (network systems); with `TAG_TRANSLUCENT` —
/// a semi-transparent shell (insulation, cladding), drawn in the glass pass.
pub const TAG_RGB: u32 = 0x4000_0000;
pub const TAG_TRANSLUCENT: u32 = 0x2000_0000;

pub fn tag_rgb(rgb: [u8; 3], translucent: bool) -> u32 {
    let c = (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32;
    TAG_RGB | c | if translucent { TAG_TRANSLUCENT } else { 0 }
}

/// With `TAG_RGB | TAG_TRANSLUCENT`: a material's own transparency. The step 0..7 is in the low
/// bit of each colour channel; the shader reads it (`glass_pane`).
pub const TAG_SEE_STEP: u32 = 0x1000_0000;

/// A see-through face of colour `rgb` with the opacity (0 clear, 1 solid) in eight steps.
pub fn tag_see(rgb: [u8; 3], opacity: f32) -> u32 {
    let s = ((opacity - 0.1) / 0.12).round().clamp(0.0, 7.0) as u8;
    let c = [(rgb[0] & 0xFE) | (s >> 2 & 1), (rgb[1] & 0xFE) | (s >> 1 & 1), (rgb[2] & 0xFE) | (s & 1)];
    tag_rgb(c, true) | TAG_SEE_STEP
}

/// The opacity of a [`tag_see`] face; `None` for any other tag.
pub fn see_opacity(tag: u32) -> Option<f32> {
    let s = (tag >> 14 & 4) | (tag >> 7 & 2) | (tag & 1);
    (tag & 0xF000_0000 == TAG_RGB | TAG_TRANSLUCENT | TAG_SEE_STEP).then(|| 0.1 + 0.12 * s as f32)
}

/// Foliage: a colour tag (`TAG_RGB`) with this bit is leaves, lit as a soft translucent mass in
/// the realistic style. The bit alone is the section fill (`style::TAG_CAP`), so it never comes
/// without `TAG_RGB` here.
pub const TAG_FOLIAGE: u32 = 0x1000_0000;

pub fn tag_foliage(rgb: [u8; 3]) -> u32 {
    tag_rgb(rgb, false) | TAG_FOLIAGE
}

pub fn is_foliage(tag: u32) -> bool {
    tag & 0xF000_0000 == TAG_RGB | TAG_FOLIAGE
}

/// A leaf card (`chunks::leaf_cards`) keeps its own data in the low three bits of every colour
/// channel of its foliage tag, the colour losing them: blue - card, the picture's corner u and v
/// (per vertex); green - tone jitter 0..7; red - needle picture, then depth tone 0..3 (outside 3).
pub const CARD: u32 = 1;
pub const CARD_U: u32 = 2;
pub const CARD_V: u32 = 4;
pub const CARD_JITTER_SHIFT: u32 = 8;
pub const CARD_NEEDLE: u32 = 0x1_0000;
pub const CARD_AO_SHIFT: u32 = 17;
pub const CARD_BITS: u32 = 0x07_0707;

pub fn is_card(tag: u32) -> bool {
    is_foliage(tag) && tag & CARD != 0
}

/// The face is drawn with blending (glass, semi-transparent shells).
pub fn is_translucent(tag: u32) -> bool {
    tag & !crate::renderer::CAT_MASK == TAG_GLASS || tag & 0xE000_0000 == TAG_RGB | TAG_TRANSLUCENT
}

#[derive(Clone, Debug, Default)]
pub struct SceneMesh {
    pub element: u32,
    /// Layer/category — palette colour index.
    pub tag: u32,
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb {
    /// The empty box, so the first `grow`/`union` sets it.
    fn default() -> Self {
        Aabb::EMPTY
    }
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };
    pub fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    pub fn union(&mut self, o: &Aabb) {
        self.min = self.min.min(o.min);
        self.max = self.max.max(o.max);
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub element: u32,
    pub tag: u32,
}

/// Mesh bounds (empty for a mesh without vertices).
pub fn mesh_box(m: &SceneMesh) -> Aabb {
    let mut b = Aabb::EMPTY;
    m.positions.iter().for_each(|p| b.grow(Vec3::from(*p)));
    b
}

/// Meshes are shared (`Arc`): the caller's cache hands out unchanged ones without copying, and
/// chunks and the index recognise them by pointer.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// Build number: empty `meshes` always share one address, so the scene cannot be told apart by it.
    serial: u64,
    pub meshes: Vec<Arc<SceneMesh>>,
    pub(crate) boxes: Vec<Aabb>,
    /// Tree over `boxes` for `pick`: small scenes build it immediately, large ones on first pick.
    pub(crate) pick_tree: std::sync::OnceLock<crate::perf::BoxTree>,
    /// Boxes by element number, for a playing timeline.
    elem_boxes: std::sync::OnceLock<Arc<[Aabb]>>,
    pub bounds: Option<Aabb>,
    /// Repeated bodies: one mesh, many placements (`chunks::Instanced`).
    pub instanced: Vec<crate::chunks::Instanced>,
    /// Category number (0…15, bits 24–27 of the vertex tag) of mesh `i`, then of instance groups
    /// `meshes.len() + g`; no entry — 0. Category coverage is a frame uniform.
    pub cats: Vec<u8>,
    /// Contours and hatch of section fills, drawn above the faces.
    pub cut_lines: Arc<Vec<crate::cutlines::CutLine>>,
    /// Zoom-to-fit box: the bounds without site context (`exclude_from_focus`).
    pub focus: Option<Aabb>,
}

/// Up to this many meshes the pick tree is built together with the scene: a fraction of a millisecond.
const PICK_TREE_EAGER: usize = 20_000;

fn next_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// Passes over a scene made for element boxes on this thread (the work of a frame, for tests).
    pub static BOUNDS_PASSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Scene {
    /// Number of this build; `Scene::default()` — 0.
    pub fn serial(&self) -> u64 {
        self.serial
    }
    pub fn new(meshes: Vec<SceneMesh>) -> Self {
        Self::shared(meshes.into_iter().map(Arc::new).collect())
    }
    pub fn shared(meshes: Vec<Arc<SceneMesh>>) -> Self {
        let boxes: Vec<Aabb> = meshes.iter().map(|m| mesh_box(m)).collect();
        Self::from_parts(meshes, boxes)
    }
    /// Meshes with already computed bounds (`boxes[i]` — `mesh_box(&meshes[i])`).
    pub fn from_parts(meshes: Vec<Arc<SceneMesh>>, boxes: Vec<Aabb>) -> Self {
        assert_eq!(meshes.len(), boxes.len());
        let mut all = Aabb::EMPTY;
        boxes
            .iter()
            .filter(|b| !b.is_empty())
            .for_each(|b| all.union(b));
        let bounds = (!all.is_empty()).then_some(all);
        let pick_tree = std::sync::OnceLock::new();
        if boxes.len() <= PICK_TREE_EAGER {
            let _ = pick_tree.set(crate::perf::BoxTree::build(&boxes));
        }
        Self {
            serial: next_serial(),
            meshes,
            boxes,
            pick_tree,
            elem_boxes: Default::default(),
            bounds,
            instanced: vec![],
            cats: vec![],
            cut_lines: Default::default(),
            focus: bounds,
        }
    }
    /// Category number of a mesh (`i < meshes.len()`) or of an instance group.
    pub fn cat(&self, i: usize) -> u8 {
        self.cats.get(i).copied().unwrap_or(0) & 15
    }
    pub fn with_cut_lines(mut self, lines: Vec<crate::cutlines::CutLine>) -> Self {
        self.serial = next_serial();
        self.cut_lines = Arc::new(lines);
        self
    }
    pub fn with_cats(mut self, cats: Vec<u8>) -> Self {
        self.serial = next_serial();
        self.cats = cats;
        self
    }
    /// Scene with repeated bodies; the bounds include all their placements.
    pub fn with_instanced(mut self, v: Vec<crate::chunks::Instanced>) -> Self {
        self.serial = next_serial();
        let mut placed = Aabb::EMPTY;
        for g in &v {
            placed.union(&g.placed_bounds().all);
        }
        let mut all = self.bounds.unwrap_or(Aabb::EMPTY);
        all.union(&placed);
        self.bounds = (!all.is_empty()).then_some(all);
        let mut f = self.focus.unwrap_or(Aabb::EMPTY);
        f.union(&placed);
        self.focus = (!f.is_empty()).then_some(f);
        self.instanced = v;
        self.elem_boxes = Default::default();
        self
    }
    /// Zoom-to-fit leaves out meshes of `element` (terrain and other site context); falls back to
    /// the full bounds when nothing else is left.
    /// Bodies at least 1 m tall (walls, columns, furniture) set the box when there are any: flat
    /// slabs of roads and landscaping around a building would otherwise shrink it to a dot.
    pub fn exclude_from_focus(&mut self, element: u32) {
        let (mut tall, mut all) = (Aabb::EMPTY, Aabb::EMPTY);
        for (_, bx) in self
            .meshes
            .iter()
            .zip(&self.boxes)
            .filter(|(m, bx)| m.element != element && !bx.is_empty())
        {
            all.union(bx);
            if bx.max.z - bx.min.z >= 1.0 {
                tall.union(bx);
            }
        }
        // repeated bodies (one mesh, many placements) count by each placement
        for g in &self.instanced {
            let pb = g.placed_bounds();
            all.union(&pb.all);
            tall.union(&pb.tall);
        }
        self.focus = [tall, all]
            .into_iter()
            .find(|b| !b.is_empty())
            .or(self.bounds);
    }
    /// Box of what the view shows: no drawing aids (axes, reference planes), no category that
    /// `shown` leaves out, no site context (`context`). With site context around, bodies at least
    /// 1 m tall set the box, as in `exclude_from_focus`.
    pub fn visible_box(&self, context: u32, shown: impl Fn(u8) -> bool) -> Option<Aabb> {
        let (mut tall, mut all, mut site) = (Aabb::EMPTY, Aabb::EMPTY, false);
        for (i, (m, bx)) in self.meshes.iter().zip(&self.boxes).enumerate() {
            if m.element == context {
                site = true;
                continue;
            }
            if bx.is_empty() || is_datum(m.tag) || !shown(self.cat(i)) {
                continue;
            }
            all.union(bx);
            if bx.max.z - bx.min.z >= 1.0 {
                tall.union(bx);
            }
        }
        for (k, g) in self.instanced.iter().enumerate() {
            if is_datum(g.proto.tag) || !shown(self.cat(self.meshes.len() + k)) {
                continue;
            }
            let pb = g.placed_bounds();
            all.union(&pb.all);
            tall.union(&pb.tall);
        }
        let first = if site && !tall.is_empty() { tall } else { all };
        (!first.is_empty()).then_some(first)
    }
    /// Bounds of every element in the ranges, in one walk over the scene.
    pub fn bounds_of_set(&self, set: &[(u32, u32)]) -> Option<Aabb> {
        BOUNDS_PASSES.with(|n| n.set(n.get() + 1));
        let mut r: Vec<(u32, u32)> = set.iter().copied().filter(|x| x.0 < x.1).collect();
        r.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(r.len());
        for x in r {
            match merged.last_mut() {
                Some(l) if x.0 <= l.1 => l.1 = l.1.max(x.1),
                _ => merged.push(x),
            }
        }
        if merged.is_empty() {
            return None;
        }
        let has = |e: u32| {
            let i = merged.partition_point(|x| x.0 <= e);
            i > 0 && e < merged[i - 1].1
        };
        let mut all = Aabb::EMPTY;
        self.meshes
            .iter()
            .zip(&self.boxes)
            .filter(|(m, bx)| !bx.is_empty() && has(m.element))
            .for_each(|(_, bx)| all.union(bx));
        for g in &self.instanced {
            for i in g.inst.iter().filter(|i| has(i.element)) {
                all.union(&g.world_bounds(i));
            }
        }
        (!all.is_empty()).then_some(all)
    }
    /// Bounds of every mesh (in `meshes` order).
    pub fn boxes(&self) -> &[Aabb] {
        &self.boxes
    }
    /// Bounds of every element by its number (empty: no mesh of its own), built on first use.
    pub fn element_boxes(&self) -> Arc<[Aabb]> {
        let build = || {
            let mut out: Vec<Aabb> = vec![];
            let mut add = |e: u32, b: &Aabb| {
                let e = e as usize;
                if e < crate::reveal::MAX_ELEMS && !b.is_empty() {
                    if e >= out.len() {
                        out.resize(e + 1, Aabb::EMPTY);
                    }
                    out[e].union(b);
                }
            };
            self.meshes.iter().zip(&self.boxes).for_each(|(m, b)| add(m.element, b));
            for g in &self.instanced {
                g.inst.iter().for_each(|i| add(i.element, &g.world_bounds(i)));
            }
            out.into()
        };
        self.elem_boxes.get_or_init(build).clone()
    }
    /// Bounds of elements in the range [start, end).
    pub fn bounds_of(&self, (a, b): (u32, u32)) -> Option<Aabb> {
        BOUNDS_PASSES.with(|n| n.set(n.get() + 1));
        let mut all = Aabb::EMPTY;
        self.meshes
            .iter()
            .zip(&self.boxes)
            .filter(|(m, bx)| m.element >= a && m.element < b && !bx.is_empty())
            .for_each(|(_, bx)| all.union(bx));
        for g in &self.instanced {
            for i in g.inst.iter().filter(|i| i.element >= a && i.element < b) {
                all.union(&g.world_bounds(i));
            }
        }
        (!all.is_empty()).then_some(all)
    }
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(|m| m.triangles.len()).sum()
    }
    /// Vertices of opaque faces: they come first in `vertices`, glass after.
    pub fn opaque_vertex_count(&self) -> usize {
        let glass: usize = self
            .meshes
            .iter()
            .filter(|m| is_translucent(m.tag))
            .map(|m| m.triangles.len())
            .sum();
        (self.triangle_count() - glass) * 3
    }

    /// Unshared vertices with a flat normal: wall faces stay crisp (foliage: smooth, see
    /// `chunks::foliage_normals`).
    /// Opaque meshes first, then glass (drawn in a second pass with blending).
    pub fn vertices(&self) -> Vec<Vertex> {
        let mut out = Vec::with_capacity(self.triangle_count() * 3);
        let opaque = self.meshes.iter().filter(|m| !is_translucent(m.tag));
        for m in opaque.chain(self.meshes.iter().filter(|m| is_translucent(m.tag))) {
            if is_foliage(m.tag) {
                crate::chunks::tri_vertices(m, &mut out);
                continue;
            }
            for t in &m.triangles {
                let p = t.map(|i| Vec3::from(m.positions[i as usize]));
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                for q in p {
                    out.push(Vertex {
                        pos: q.into(),
                        normal: n.into(),
                        element: m.element,
                        tag: m.tag,
                    });
                }
            }
        }
        out
    }

    /// Silhouette edges for the engineering look: mesh boundary and creases > 25° (diagonals
    /// of flat faces are not drawn). Vertices are compared by coordinates, not by indices.
    pub fn edge_vertices(&self) -> Vec<Vertex> {
        use std::collections::HashMap;
        let key = |p: Vec3| {
            let q = (p * 1.0e4).round();
            (q.x as i64, q.y as i64, q.z as i64)
        };
        let mut out = Vec::new();
        for m in &self.meshes {
            type K = (i64, i64, i64);
            let mut edges: HashMap<(K, K), (Vec3, Vec3, Vec<Vec3>)> = HashMap::new();
            for t in &m.triangles {
                let p = t.map(|i| Vec3::from(m.positions[i as usize]));
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                if n == Vec3::ZERO {
                    continue;
                }
                for k in 0..3 {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    let (ka, kb) = (key(a), key(b));
                    let id = if ka < kb { (ka, kb) } else { (kb, ka) };
                    edges.entry(id).or_insert((a, b, Vec::new())).2.push(n);
                }
            }
            // sorted: map order is random per process, the line order must not be
            let mut edges: Vec<_> = edges.into_iter().collect();
            edges.sort_unstable_by_key(|(id, _)| *id);
            for (_, (a, b, ns)) in edges {
                let crease = crate::chunks::is_crease(&ns);
                if crease {
                    for q in [a, b] {
                        out.push(Vertex {
                            pos: q.into(),
                            normal: [0.0, 0.0, 1.0],
                            element: m.element,
                            tag: TAG_EDGE,
                        });
                    }
                }
            }
        }
        out
    }

    /// Height of the open ground around the model: the project's zero for a building that stands
    /// on it (footings and cellars lie below), the lowest point of one with its own terrain, off
    /// the zero or mostly below it.
    pub fn grade(&self) -> f32 {
        let Some(b) = self.bounds else { return 0.0 };
        let terrain_low = self
            .meshes
            .iter()
            .filter(|m| (20..=25).contains(&crate::style::base_tag(m.tag)))
            .flat_map(|m| m.positions.iter().map(|p| p[2]))
            .reduce(f32::min);
        match terrain_low {
            // the site's own surface, not the footings and cellars under it
            Some(z) => z,
            None if b.min.z < 0.0 && b.max.z > -b.min.z => 0.0,
            None => b.min.z,
        }
    }

    /// Ground grid under the model: 1 m step, every fifth line heavier in colour, X/Y axes.
    pub fn grid_vertices(&self) -> Vec<Vertex> {
        let (min, max) = match self.bounds {
            Some(b) => (b.min, b.max),
            None => (Vec3::splat(-10.0), Vec3::splat(10.0)),
        };
        let pad = ((max - min).truncate().length() * 0.5).max(5.0);
        let (x0, x1) = ((min.x - pad).floor() as i32, (max.x + pad).ceil() as i32);
        let (y0, y1) = ((min.y - pad).floor() as i32, (max.y + pad).ceil() as i32);
        let z = min.z.min(0.0) - 0.01;
        let mut out = Vec::new();
        let mut line = |a: Vec3, b: Vec3, tag: u32| {
            for q in [a, b] {
                out.push(Vertex {
                    pos: q.into(),
                    normal: [0.0, 0.0, 1.0],
                    element: NO_SELECTION - 1,
                    tag,
                });
            }
        };
        for x in x0..=x1 {
            let tag = match x {
                0 => TAG_AXIS_Y,
                _ if x % 5 == 0 => TAG_GRID_MAJOR,
                _ => TAG_GRID_MINOR,
            };
            line(
                Vec3::new(x as f32, y0 as f32, z),
                Vec3::new(x as f32, y1 as f32, z),
                tag,
            );
        }
        for y in y0..=y1 {
            let tag = match y {
                0 => TAG_AXIS_X,
                _ if y % 5 == 0 => TAG_GRID_MAJOR,
                _ => TAG_GRID_MINOR,
            };
            line(
                Vec3::new(x0 as f32, y as f32, z),
                Vec3::new(x1 as f32, y as f32, z),
                tag,
            );
        }
        out
    }
}

#[cfg(test)]
mod edge_tests {
    use super::*;

    #[test]
    fn open_ground_is_the_projects_zero_unless_the_model_says_otherwise() {
        let body = |tag, z0: f32, z1: f32| SceneMesh {
            element: 1,
            tag,
            positions: vec![[0., 0., z0], [4., 0., z0], [4., 4., z1]],
            triangles: vec![[0, 1, 2]],
        };
        let at = |m: Vec<SceneMesh>| Scene::new(m).grade();
        assert_eq!(at(vec![body(0, -0.8, 6.0)]), 0.0, "footings lie in the ground");
        assert_eq!(at(vec![body(0, 300.0, 306.0)]), 300.0, "a site far above zero");
        assert_eq!(at(vec![body(0, -9.0, -2.0)]), -9.0, "all below zero");
        assert_eq!(at(vec![body(0, 0.0, 6.0), body(20, -2.0, 1.0)]), -2.0, "its own terrain");
        assert_eq!(at(vec![body(0, -2.5, 18.0), body(21, 0.0, 0.05)]), 0.0, "the lawn, not the footings under it");
        assert_eq!(Scene::default().grade(), 0.0);
    }

    #[test]
    fn box_edges_skip_face_diagonals() {
        let p: Vec<[f32; 3]> = (0..8)
            .map(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32])
            .collect();
        let q = |a, b, c, d| [[a, b, c], [a, c, d]];
        let tris: Vec<[u32; 3]> = [
            q(0, 2, 3, 1),
            q(4, 5, 7, 6),
            q(0, 1, 5, 4),
            q(2, 6, 7, 3),
            q(0, 4, 6, 2),
            q(1, 3, 7, 5),
        ]
        .concat();
        let s = Scene::new(vec![SceneMesh {
            element: 1,
            tag: 0,
            positions: p,
            triangles: tris,
        }]);
        assert_eq!(s.edge_vertices().len(), 24);
        assert!(s.grid_vertices().len() > 40);
    }
}

#[cfg(test)]
mod foliage_tests {
    use super::*;

    /// A foliage tag keeps its colour, is opaque, takes no texture layer and is not a section fill.
    #[test]
    fn foliage_tag_is_an_opaque_colour_tag_of_its_own() {
        let t = tag_foliage([0x54, 0x80, 0x3A]);
        assert!(is_foliage(t));
        assert_eq!(t & 0x00FF_FFFF, 0x0054_803A);
        assert!(!is_translucent(t));
        assert!(!crate::style::is_cap(t));
        assert!(!crate::texture::takes_layer(t));
        assert!(!is_foliage(tag_rgb([0x54, 0x80, 0x3A], false)));
        assert!(!is_foliage(crate::style::cap_tag([0x54, 0x80, 0x3A])));
        // the category bits the renderer adds do not change what it is
        assert!(is_foliage(crate::renderer::with_cat(t, 5)));
        assert!(is_translucent(crate::renderer::with_cat(TAG_GLASS, 11)));
    }

    /// The realistic style lights foliage on its own path: wrapped, translucent, no sun highlight.
    #[test]
    fn realistic_foliage_has_no_specular_highlight() {
        let src = include_str!("realistic.wgsl");
        let f = &src[src.find("fn foliage(").unwrap()..src.find("@fragment").unwrap()];
        assert!(f.contains("wrap") && f.contains("against"), "wrapped diffuse and backlight");
        assert!(!f.contains("dot(n, h)"), "no sun highlight");
        assert!(src.contains("0x50000000u") && src.contains("i.seed"));
        assert!(include_str!("mesh.wgsl").contains("o.seed = mix32("));
    }

    /// The renderer glues these sources into one module; a failure there falls back to plain shading
    /// silently, so the glued source must parse and validate.
    #[test]
    fn glued_shader_modules_validate() {
        let common = include_str!("common.wgsl");
        for (name, src) in [
            ("mesh", format!("{common}
{}", include_str!("mesh.wgsl"))),
            (
                "realistic",
                format!(
                    "{common}
{}
{}",
                    include_str!("mesh.wgsl"),
                    include_str!("realistic.wgsl")
                ),
            ),
            ("cutline", format!("{common}\n{}", include_str!("cutline.wgsl"))),
        ] {
            let m = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&m)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    /// The composite and occlusion passes read the same uniform block as the scene shaders.
    #[test]
    fn post_shader_validates_with_common() {
        for (name, body) in [("post", include_str!("post.wgsl")), ("points", include_str!("points.wgsl"))] {
            let src = format!("{}
{}", include_str!("common.wgsl"), body);
            let m = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&src)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&m)
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    /// The accumulation path's entry points are there, the realistic faces leave the tone curve
    /// to the frame output on it, and the noise of occlusion and soft shadows turns per sample.
    /// A sample that is not a number (or infinite) never enters the running mean of a still
    /// frame: it would stay there for good and the bloom would spread it into a black patch.
    #[test]
    fn a_sample_that_is_not_a_number_stays_out_of_the_mean() {
        let post = include_str!("post.wgsl");
        let r = &post[post.find("fn fs_resolve(").unwrap()..];
        let r = &r[..r.find("fn finite4(").unwrap()];
        let (guard, blend) = (r.find("if (!finite4(c))").expect("the sample is checked"), r.find("mix(prev, c,").unwrap());
        assert!(guard < blend && r.contains("if (!finite4(prev))"), "checked before it is blended");
        assert!(post.contains("bitcast<vec4<u32>>(v) & vec4<u32>(0x7f800000u)"), "by the exponent bits, which no compiler folds away");
    }

    #[test]
    fn accumulation_path_shaders_are_in_place() {
        let src = format!("{}\n{}", include_str!("common.wgsl"), include_str!("post.wgsl"));
        let m = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        for e in ["fs_composite", "fs_resolve", "fs_bloom_down0", "fs_bloom_down", "fs_bloom_up", "fs_present"] {
            assert!(m.entry_points.iter().any(|p| p.name == e), "{e}");
        }
        let real = include_str!("realistic.wgsl");
        assert!(real.contains("fn fs_glass_real(") && real.matches("hdr_out()").count() >= 2);
        assert!(include_str!("common.wgsl").contains("u.post.z * 0.618034"));
        assert!(include_str!("post.wgsl").contains("sample_turn(") && include_str!("mesh.wgsl").contains("sample_turn("));
    }

    /// The browser build draws with WebGL2: every entry point must also translate to GLSL ES 3.00.
    #[test]
    fn scene_shaders_translate_to_webgl() {
        use naga::back::glsl;
        let common = include_str!("common.wgsl");
        let mesh = include_str!("mesh.wgsl");
        for (name, src) in [
            ("mesh", format!("{common}
{mesh}")),
            ("realistic", format!("{common}
{mesh}
{}", include_str!("realistic.wgsl"))),
            ("post", format!("{common}
{}", include_str!("post.wgsl"))),
            ("points", format!("{common}
{}", include_str!("points.wgsl"))),
            ("cutline", format!("{common}\n{}", include_str!("cutline.wgsl"))),
            ("oit", format!("{common}
{mesh}
{}", include_str!("oit.wgsl"))),
            ("oit-resolve", include_str!("oit_resolve.wgsl").to_string()),
            ("line-gate", include_str!("line_gate.wgsl").to_string()),
        ] {
            let m = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&src)));
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&m)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let options = glsl::Options {
                version: glsl::Version::Embedded { version: 300, is_webgl: true },
                ..Default::default()
            };
            // the writer takes no overrides: once with the defaults, once as the lean programs
            let lean: naga::back::PipelineConstants =
                ["HAS_CUT", "SUN_MAPS"].into_iter().map(|k| (k.to_string(), 0.0)).collect();
            for constants in [Default::default(), lean] {
            let (m, info) = naga::back::pipeline_constants::process_overrides(&m, &info, &constants)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            for ep in &m.entry_points {
                let pipeline = glsl::PipelineOptions {
                    shader_stage: ep.stage,
                    entry_point: ep.name.clone(),
                    multiview: None,
                };
                let mut out = String::new();
                glsl::Writer::new(&mut out, &m, &info, &options, &pipeline, Default::default())
                    .and_then(|mut w| w.write().map(drop))
                    .unwrap_or_else(|e| panic!("{name} {}: {e}", ep.name));
            }
            }
        }
    }

    /// Vertices are shared between faces: what `vs_real` says of a whole face goes out flat, a
    /// blended value would draw bands along the edges of the triangles.
    #[test]
    fn realistic_face_data_is_flat() {
        assert!(include_str!("mesh.wgsl").contains("@location(7) @interpolate(flat) face: vec3<f32>"));
        let real = include_str!("realistic.wgsl");
        let vs = &real[real.find("fn vs_real").unwrap()..real.find("fn surface_uv").unwrap()];
        assert!(vs.contains("o.face") && !vs.contains("o.uv"));
    }

    /// Lit shaded faces are tone mapped with the neutral curve and lit by the sky uniform, not
    /// by constants of their own; the realistic style shares the sky and the filmic curve.
    #[test]
    fn lit_styles_share_sky_and_tone_curves() {
        let mesh = include_str!("mesh.wgsl");
        let fs = &mesh[mesh.find("fn fs(i: VOut)").unwrap()..mesh.find("fn fs_glass").unwrap()];
        assert!(fs.contains("tone_neutral(") && fs.contains("sky_ambient(n)"));
        assert!(!fs.contains("vec3<f32>(0.93, 0.96, 1.0)"), "no private sky colour");
        let real = include_str!("realistic.wgsl");
        let fr = &real[real.find("fn fs_real").unwrap()..];
        assert!(fr.contains("tone_out(c * u.tone.x") && fr.contains("sky_dir(r)") && fr.contains("sky_ambient(n)"));
        let common = include_str!("common.wgsl");
        // without picture settings of the view the realistic style takes the neutral curve alone
        assert!(common.contains("if (u.grade[1].w < 0.5) { return tone_neutral(c0); }"));
        for f in ["fn tone_neutral(", "fn tone_filmic(", "fn sky_ambient(", "fn sky_dir(", "fn haze("] {
            assert!(common.contains(f), "{f}");
        }
    }

    /// The outline width follows the frame height; fold edges come only with occlusion shading,
    /// and the composite reads both from the uniform block.
    #[test]
    fn outline_width_follows_frame_height() {
        use crate::renderer::edge_look;
        assert_eq!(edge_look(720, false), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(edge_look(1080, true)[0], 1.0);
        assert_eq!(edge_look(2160, true), [2.0, 1.0, 0.0, 0.0]);
        assert_eq!(edge_look(8000, true)[0], 3.0);
        let post = include_str!("post.wgsl");
        assert!(post.contains("u.look.x") && post.contains("u.look.y"));
        assert!(include_str!("mesh.wgsl").contains("smoothstep(0.03, 0.25, px_m)"), "line ink thins with distance");
    }

    /// Lit faces read the occlusion through the depth-aware smoothing and lift it with the
    /// multi-bounce fit; the cheap level keeps plain bilinear taps.
    #[test]
    fn occlusion_is_depth_aware_and_bounced() {
        let mesh = include_str!("mesh.wgsl");
        assert!(mesh.contains("fn ambient_occ_at(") && mesh.contains("fn ao_bounce("));
        assert!(mesh.contains("if (u.params.z < 1.5) { return ambient_occ(px); }"));
        let fs = &mesh[mesh.find("fn fs(i: VOut)").unwrap()..mesh.find("fn fs_glass").unwrap()];
        assert!(fs.contains("ambient_occ_at(i.clip.xy, i.world)") && fs.contains("ao_bounce("));
        let real = include_str!("realistic.wgsl");
        let fr = &real[real.find("fn fs_real").unwrap()..];
        assert!(fr.contains("ambient_occ_at(i.clip.xy, i.world)") && fr.contains("hemi * 0.62 * aoc"));
    }

    /// The fitted shadow rectangle covers what the camera needs, keeps its size and grid while the
    /// camera moves a little, and never leaves the model's own extent by more than one step.
    #[test]
    fn shadow_fit_covers_the_view_and_holds_steady() {
        use crate::renderer::fit_light_xy;
        use glam::Vec2;
        let all = (Vec2::new(-200.0, -150.0), Vec2::new(300.0, 250.0));
        let need = (Vec2::new(10.0, 20.0), Vec2::new(70.0, 62.0));
        let (lo, hi) = fit_light_xy(need.0, need.1, all.0, all.1);
        assert!(lo.x <= need.0.x && lo.y <= need.0.y && hi.x >= need.1.x && hi.y >= need.1.y);
        assert!((hi.x - lo.x - (hi.y - lo.y)).abs() < 1e-3, "square texels");
        assert!(hi.x - lo.x < 500.0, "much tighter than the whole model");
        // a small camera move keeps the size and the grid
        let (lo2, hi2) = fit_light_xy(need.0 + Vec2::splat(0.3), need.1 + Vec2::splat(0.3), all.0, all.1);
        assert_eq!((hi2 - lo2), (hi - lo));
        assert_eq!(lo2, lo);
        // an empty overlap falls back to the model's extent
        let (flo, fhi) = fit_light_xy(Vec2::new(900.0, 900.0), Vec2::new(950.0, 950.0), all.0, all.1);
        assert!(flo.x <= all.0.x && fhi.x >= all.1.x);
    }

    /// Shadow filtering and bias work in texels of the fitted map and the high levels use the
    /// rotated-disc taps.
    #[test]
    fn shadow_shader_uses_texel_bias_and_disc_taps() {
        let mesh = include_str!("mesh.wgsl");
        assert!(mesh.contains("fn shadow_texel_m(") && mesh.contains("fn sun_soft("));
        assert!(mesh.contains("tm * 0.7") && !mesh.contains("0.0015") && !mesh.contains("n * 0.03"));
        assert!(mesh.contains("u.look.z > 0.5"), "penumbra switch");
    }

    #[test]
    fn sky_follows_the_background_and_haze_is_perspective_only() {
        use crate::renderer::{FrameUniforms, SKY_DEFAULT};
        let cam = crate::camera::OrbitCamera::default();
        let d = FrameUniforms::new(&cam, 1.5, None);
        assert_eq!(d.sky, SKY_DEFAULT);
        let dark = d.with_sky([10, 12, 20], [30, 30, 40]);
        assert!(dark.sky[0][0] < SKY_DEFAULT[0][0] && dark.sky[2][2] < SKY_DEFAULT[2][2]);
        assert!(dark.sky[1][3] > 0.0, "haze density kept");
        assert!(dark.sky[0][2] > dark.sky[0][0], "the sky stays cool above");
    }

    #[test]
    fn glass_and_unsampled_frames_use_the_shared_curves() {
        let mesh = include_str!("mesh.wgsl");
        let g = &mesh[mesh.find("fn fs_glass").unwrap()..];
        assert!(g.contains("0.04 + 0.96 * pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0)"), "Schlick reflectance");
        assert!(g.contains("sky_dir(r)"), "reflections show the painted sky");
        let post = include_str!("post.wgsl");
        assert!(post.contains("fn smooth_edges") && post.contains("u.look.w > 0.5"));
        // outline decisions stay on the unfiltered coverage
        assert!(post.contains("if (c0.a < 0.99 || d <= 0.0"));
        let r = include_str!("renderer.rs");
        assert!(r.contains("key.samples == 1 && !self.cpu"));
    }

    #[test]
    fn realistic_highlight_is_a_microfacet_lobe_by_roughness() {
        let r = include_str!("realistic.wgsl");
        let f = &r[r.find("fn ggx_sun").unwrap()..r.find("fn fs_real").unwrap()];
        assert!(f.contains("a2 / (3.14159265 * dd * dd)"), "GGX distribution");
        assert!(f.contains("pow(1.0 - vh, 5.0)"), "Schlick Fresnel");
        assert!(f.contains("smoothstep(0.0, 0.08, nl)"), "no blow-up at grazing sun");
        let main = &r[r.find("fn fs_real").unwrap()..];
        assert!(main.contains("ggx_sun(n, v, l, h, rough, mix(vec3<f32>(0.04), base, metal))"), "dielectric F0 0.04, metal takes its colour");
        assert!(main.contains("* 0.3 * (1.0 - metal)"), "wide sheen for dielectrics");
    }
}
