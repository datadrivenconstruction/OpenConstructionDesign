// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D picking for all categories: scene bodies per element (walls, openings, curtain walls, slabs from
//! the editor; other categories are `scene3d` parts), rooms and missing parts come from the
//! `scene3d` providers; plus grip-provider bodies (`grips::Provider::bodies`).
//! Ray to all body hits (nearest per body, rooms last), window/crossing box,
//! feature edges (boundary or a crease > 15°) for highlighting and snaps.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ddc_render::chunks::{Inst, Instanced};
use ddc_render::glam::Vec3;
use ddc_render::pick::{ray_aabb, ray_triangle};
use ddc_render::{Aabb, Ray, Scene, SceneMesh};
use egui::{Pos2, Rect};

use super::math::{ray_segment, Cam};
use crate::scene_origin::SceneOrigin;
use crate::editor::bodies::BodyKind;
use crate::editor::{Editor, Sel};
use crate::scene_ids::{AI_PREVIEW, EXT_MASS, EXT_SOLID, EXT_TOPO};

/// Codes of the 3D categories the editor itself edits (body, mass, terrain).
pub fn native_ext(c: u16) -> bool {
    matches!(c, EXT_SOLID | EXT_MASS | EXT_TOPO)
}

/// Category of something pickable in 3D.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cat {
    Wall,
    Opening,
    Curtain,
    Panel,
    Slab,
    Roof,
    Ceiling,
    Column,
    Beam,
    Stair,
    Railing,
    Comp,
    Room,
    Mep,
    /// Imported mesh (table `mesh`).
    Mesh,
    /// A category from another module's provider (the number is the provider's own).
    Ext(u16),
}

impl Cat {
    /// Label key `e3d.cat.<key>`.
    pub fn key(self) -> &'static str {
        match self {
            Cat::Wall => "wall",
            Cat::Opening => "opening",
            Cat::Curtain | Cat::Panel => "curtain",
            Cat::Slab => "slab",
            Cat::Roof => "roof",
            Cat::Ceiling => "ceiling",
            Cat::Column => "column",
            Cat::Beam => "beam",
            Cat::Stair => "stair",
            Cat::Railing => "railing",
            Cat::Comp => "comp",
            Cat::Room => "room",
            Cat::Mep => "mep",
            Cat::Mesh => "mesh",
            Cat::Ext(_) => "other",
        }
    }
}

fn ext_code(kind: &str) -> Option<u16> {
    crate::editor::structx::code_of(kind)
}

fn body_cat(k: BodyKind) -> Cat {
    match k {
        BodyKind::Mesh => Cat::Mesh,
        BodyKind::Column => Cat::Column,
        BodyKind::Beam => Cat::Beam,
        BodyKind::Ceiling => Cat::Ceiling,
    }
}

/// A model element in 3D: category, id, part number (curtain-wall panel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Target {
    pub cat: Cat,
    pub id: i64,
    pub sub: u32,
}

impl Target {
    pub fn new(cat: Cat, id: i64) -> Target {
        Target { cat, id, sub: 0 }
    }

    pub fn from_sel(s: Sel) -> Option<Target> {
        Some(match s {
            Sel::Wall(id) => Target::new(Cat::Wall, id),
            Sel::Opening(id) => Target::new(Cat::Opening, id),
            Sel::Curtain(id) => Target::new(Cat::Curtain, id),
            Sel::Panel(id, k) => Target {
                cat: Cat::Panel,
                id,
                sub: k,
            },
            Sel::Slab(id) => Target::new(Cat::Slab, id),
            Sel::Room(id) => Target::new(Cat::Room, id),
            Sel::Mep(id) => Target::new(Cat::Mep, id),
            Sel::Comp(id) => Target::new(Cat::Comp, id),
            Sel::Ext(c, id) if c == crate::editor::structx::ROOF_CODE => Target::new(Cat::Roof, id),
            Sel::Ext(c, id) => match crate::editor::structx::kind_of(c) {
                Some("stair") => Target::new(Cat::Stair, id),
                Some("railing") => Target::new(Cat::Railing, id),
                _ => Target::new(Cat::Ext(c), id),
            },
            Sel::Body(k, id) => Target::new(body_cat(k), id),
            // masses are edited by `mass_tools` (own scene numbers), not by 3D providers
            Sel::Mass(id) => Target::new(Cat::Ext(crate::scene_ids::EXT_MASS), id),
            Sel::Anno(_) => return None,
        })
    }

    /// The editor selection (shared with the plan), if the category has one.
    pub fn sel(self) -> Option<Sel> {
        Some(match self.cat {
            Cat::Wall => Sel::Wall(self.id),
            Cat::Opening => Sel::Opening(self.id),
            Cat::Curtain => Sel::Curtain(self.id),
            Cat::Panel => Sel::Panel(self.id, self.sub),
            Cat::Slab => Sel::Slab(self.id),
            Cat::Room => Sel::Room(self.id),
            Cat::Mep => Sel::Mep(self.id),
            Cat::Comp => Sel::Comp(self.id),
            Cat::Roof => Sel::Ext(crate::editor::structx::ROOF_CODE, self.id),
            Cat::Stair => return crate::editor::structx::sel("stair", self.id),
            Cat::Railing => return crate::editor::structx::sel("railing", self.id),
            Cat::Ext(c) if c == crate::scene_ids::EXT_MASS => Sel::Mass(self.id),
            Cat::Ext(c) if native_ext(c) => Sel::Ext(c, self.id),
            Cat::Ext(c)
                if crate::editor::structx::kind_of(c).is_some() || crate::elem::is_hosted_ext(c) =>
            {
                Sel::Ext(c, self.id)
            }
            // editor bodies: the pick is shared with the plan, properties and deletion
            Cat::Mesh => Sel::Body(BodyKind::Mesh, self.id),
            Cat::Column => Sel::Body(BodyKind::Column, self.id),
            Cat::Beam => Sel::Body(BodyKind::Beam, self.id),
            Cat::Ceiling => Sel::Body(BodyKind::Ceiling, self.id),
            _ => return None,
        })
    }

    /// The plan grips kind (`crate::grips`), if any.
    pub fn grip_kind(self) -> Option<crate::grips::Kind> {
        use crate::grips::Kind;
        Some(match self.cat {
            Cat::Wall => Kind::Wall,
            Cat::Slab => Kind::Slab,
            Cat::Ceiling => Kind::Ceiling,
            Cat::Roof => Kind::Roof,
            Cat::Column => Kind::Column,
            Cat::Beam => Kind::Beam,
            Cat::Stair => Kind::Stair,
            Cat::Railing => Kind::Railing,
            Cat::Comp => Kind::Comp,
            Cat::Mep => Kind::Mep,
            Cat::Opening => Kind::Opening,
            Cat::Mesh => Kind::Mesh,
            Cat::Curtain => Kind::Curtain,
            Cat::Ext(c) if c == EXT_SOLID => Kind::Solid,
            Cat::Ext(c) if c == EXT_MASS => Kind::Mass,
            Cat::Ext(c) if c == EXT_TOPO => Kind::Topo,
            Cat::Ext(_) => match crate::elem::of_cat(self.cat)?.grips {
                crate::elem::Cap::Yes(k) => k,
                crate::elem::Cap::No(_) => return None,
            },
            Cat::Room => Kind::Room,
            _ => return None,
        })
    }

    pub fn from_grip_kind(k: crate::grips::Kind, id: i64) -> Option<Target> {
        use crate::grips::Kind;
        let cat = match k {
            Kind::Wall => Cat::Wall,
            Kind::Slab => Cat::Slab,
            Kind::Ceiling => Cat::Ceiling,
            Kind::Roof => Cat::Roof,
            Kind::Column => Cat::Column,
            Kind::Beam => Cat::Beam,
            Kind::Stair => Cat::Stair,
            Kind::Railing => Cat::Railing,
            Kind::Comp => Cat::Comp,
            Kind::Mep => Cat::Mep,
            Kind::Opening => Cat::Opening,
            Kind::Mesh => Cat::Mesh,
            Kind::Curtain => Cat::Curtain,
            Kind::Footing => Cat::Ext(ext_code("footing")?),
            Kind::StripFooting => Cat::Ext(ext_code("strip_footing")?),
            Kind::Raft => Cat::Ext(ext_code("raft")?),
            Kind::Brace => Cat::Ext(ext_code("brace")?),
            Kind::Truss => Cat::Ext(ext_code("truss")?),
            Kind::BeamSystem => Cat::Ext(ext_code("beam_system")?),
            Kind::Ramp => Cat::Ext(ext_code("ramp")?),
            Kind::Solid => Cat::Ext(EXT_SOLID),
            Kind::Mass => Cat::Ext(EXT_MASS),
            Kind::Topo => Cat::Ext(EXT_TOPO),
            Kind::Shaft => Cat::Ext(ext_code("shaft")?),
            Kind::Zone => Cat::Ext(ext_code("zone")?),
            Kind::Grid => Cat::Ext(ext_code("grid")?),
            Kind::RefPlane => Cat::Ext(ext_code("ref_plane")?),
            Kind::Room => Cat::Room,
            Kind::RoomSep => Cat::Ext(ext_code("room_sep")?),
            _ => return None,
        };
        Some(Target::new(cat, id))
    }

    /// Target of model edit operations (`ddc_model::modify`), if the category supports them.
    pub fn modify(self) -> Option<ddc_model::Target> {
        use ddc_model::Target as T;
        Some(match self.cat {
            Cat::Wall => T::Wall(self.id),
            Cat::Opening => T::Opening(self.id),
            Cat::Curtain => T::Curtain(self.id),
            Cat::Slab => T::Slab(self.id),
            Cat::Room => T::Room(self.id),
            Cat::Comp => T::Component(self.id),
            Cat::Ext(c) if c == EXT_SOLID => T::Solid(self.id),
            Cat::Ext(c) if c == EXT_MASS => T::Mass(self.id),
            Cat::Ext(c) if c == EXT_TOPO => T::Topo(self.id),
            Cat::Ext(c) => return ext_plan_target(c, self.id),
            _ => return None,
        })
    }
}

/// Plan operations target of a footing, strip, raft, brace, truss, beam system or ramp.
pub(crate) fn ext_plan_target(code: u16, id: i64) -> Option<ddc_model::Target> {
    use ddc_model::Target as T;
    Some(match crate::editor::structx::kind_of(code)? {
        "footing" => T::Footing(id),
        "strip_footing" => T::StripFooting(id),
        "raft" => T::Raft(id),
        "brace" => T::Brace(id),
        "truss" => T::Truss(id),
        "beam_system" => T::BeamSystem(id),
        "ramp" => T::Ramp(id),
        "shaft" => T::Shaft(id),
        "zone" => T::Zone(id),
        "stair" => T::Stair(id),
        "railing" => T::Railing(id),
        "grid" => T::Grid(id),
        "ref_plane" => T::RefPlane(id),
        _ => return None,
    })
}

/// Where the body's triangles come from.
#[derive(Clone, Debug)]
pub enum Src {
    /// Scene meshes (indices into `Scene::meshes`).
    Scene(Vec<usize>),
    /// Placement `k` of instance group `g` (`Scene::instanced`).
    Inst {
        g: usize,
        k: usize,
    },
    Own {
        pos: Vec<Vec3>,
        tris: Vec<[u32; 3]>,
    },
}

/// Feature edges and their endpoints (for highlighting and snaps).
#[derive(Clone, Debug, Default)]
pub struct Feature {
    pub edges: Vec<[Vec3; 2]>,
    pub verts: Vec<Vec3>,
}

#[derive(Clone, Debug)]
pub struct Body {
    /// None means it occludes but is not pickable (other levels, node fillers).
    pub target: Option<Target>,
    pub src: Src,
    pub aabb: Aabb,
    /// 0 is an element, 1 is a room (comes after elements under the cursor).
    pub rank: u8,
    feat: Option<Feature>,
}

impl Body {
    pub fn own(target: Target, pos: Vec<Vec3>, tris: Vec<[u32; 3]>, rank: u8) -> Body {
        let mut aabb = Aabb::EMPTY;
        pos.iter().for_each(|p| aabb.grow(*p));
        Body {
            target: Some(target),
            src: Src::Own { pos, tris },
            aabb,
            rank,
            feat: None,
        }
    }

    /// The meshes of the body that are section fills.
    fn fills(&self, scene: &Scene) -> Vec<usize> {
        match &self.src {
            Src::Scene(ms) => ms
                .iter()
                .copied()
                .filter(|&m| scene.meshes.get(m).is_some_and(|m| ddc_render::style::is_cap(m.tag)))
                .collect(),
            _ => vec![],
        }
    }

    /// The body itself, without its section fills.
    pub fn for_solid_tris(&self, scene: &Scene, f: impl FnMut([Vec3; 3])) {
        self.tris(scene, false, f);
    }

    /// Triangles of the section fill `hit` lies on, empty when it lies on the body. A layered
    /// element has a fill per layer: all of them in that plane make the one cut face.
    pub fn fill_at(&self, scene: &Scene, hit: &Hit3) -> Vec<[Vec3; 3]> {
        let size = hit.point.abs().max_element();
        let tol = 2e-3f32.max(size * 8.0 * f32::EPSILON);
        let fills: Vec<Vec<[Vec3; 3]>> = self
            .fills(scene)
            .into_iter()
            .filter_map(|mi| scene.meshes.get(mi))
            .map(|m| {
                m.triangles
                    .iter()
                    .filter_map(|t| {
                        let g = |i: u32| m.positions.get(i as usize).map(|p| Vec3::from(*p));
                        Some([g(t[0])?, g(t[1])?, g(t[2])?])
                    })
                    .collect()
            })
            .collect();
        let normal = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).normalize_or_zero();
        let in_plane = |t: [Vec3; 3]| {
            let n = normal(t);
            n.dot(hit.normal).abs() > 0.99 && n.dot(hit.point - t[0]).abs() <= tol
        };
        let under = |t: [Vec3; 3]| {
            let (n, [a, b, c]) = (normal(t), t);
            in_plane(t)
                && [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| {
                    n.dot((v - u).normalize_or_zero().cross(hit.point - u)) >= -tol
                })
        };
        if !fills.iter().flatten().any(|&t| under(t)) {
            return vec![];
        }
        fills.into_iter().flatten().filter(|&t| in_plane(t)).collect()
    }

    /// Every triangle of the body (broken indices are skipped).
    pub fn for_tris(&self, scene: &Scene, f: impl FnMut([Vec3; 3])) {
        self.tris(scene, true, f);
    }

    fn tris(&self, scene: &Scene, with_fills: bool, mut f: impl FnMut([Vec3; 3])) {
        match &self.src {
            Src::Scene(ms) => {
                for &mi in ms {
                    let Some(m) = scene.meshes.get(mi) else {
                        continue;
                    };
                    if !with_fills && ddc_render::style::is_cap(m.tag) {
                        continue;
                    }
                    for t in &m.triangles {
                        let g = |i: u32| m.positions.get(i as usize).map(|p| Vec3::from(*p));
                        if let (Some(a), Some(b), Some(c)) = (g(t[0]), g(t[1]), g(t[2])) {
                            f([a, b, c]);
                        }
                    }
                }
            }
            Src::Inst { g, k } => {
                let Some(grp) = scene.instanced.get(*g) else {
                    return;
                };
                let Some(i) = grp.inst.get(*k) else {
                    return;
                };
                let m = &grp.proto;
                for t in &m.triangles {
                    let g = |j: u32| {
                        m.positions
                            .get(j as usize)
                            .map(|p| i.m.transform_point3(Vec3::from(*p)))
                    };
                    if let (Some(a), Some(b), Some(c)) = (g(t[0]), g(t[1]), g(t[2])) {
                        f([a, b, c]);
                    }
                }
            }
            Src::Own { pos, tris } => {
                for t in tris {
                    let g = |i: u32| pos.get(i as usize).copied();
                    if let (Some(a), Some(b), Some(c)) = (g(t[0]), g(t[1]), g(t[2])) {
                        f([a, b, c]);
                    }
                }
            }
        }
    }

    pub fn center(&self) -> Vec3 {
        (self.aabb.min + self.aabb.max) * 0.5
    }
}

/// A ray hit on a body: the nearest triangle of the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit3 {
    pub body: usize,
    pub target: Target,
    pub t: f32,
    pub point: Vec3,
    /// Face normal facing the ray.
    pub normal: Vec3,
}

/// Freshness key of the body set: model revision, level, scene build number (`gen`), and the address and
/// size of the mesh list (without walking triangles: a scene can have millions).
pub type Key = (u64, i64, u64, usize, usize);

pub fn key(ed: &Editor, scene: &Scene, gen: u64) -> Key {
    (
        ed.revision,
        ed.level,
        gen,
        scene.meshes.as_ptr() as usize,
        scene.meshes.len() + scene.instanced.iter().map(|g| g.inst.len()).sum::<usize>(),
    )
}

/// Triangle count in a body above which the feature edges are the edges of its bounding box.
pub const FEATURE_TRIS: usize = 200_000;

/// Ray and box without an index, without a section.
pub const ALL: Query<'static> = Query {
    index: None,
    clip: ddc_render::Clip {
        bx: None,
        turn: 0.0,
        plane: None,
    },
    full: false,
};

/// Query limits: the scene index (if built for it) and the view's section box.
#[derive(Clone, Copy, Debug, Default)]
pub struct Query<'a> {
    pub index: Option<&'a crate::spatial::Index>,
    pub clip: ddc_render::Clip,
    /// Scan all bodies even on a large scene without an index: for one-off clicks and boxes, not per frame.
    pub full: bool,
}

impl Query<'_> {
    pub fn keeps(&self, p: Vec3) -> bool {
        self.clip.keeps(p)
    }
}

/// No body at this placement (its box is empty).
const NO_BODY: usize = usize::MAX;

/// A placement group between scenes: addresses of its placement list and prototype (the scheme
/// of `spatial::Index`).
fn group_id(g: &Instanced) -> (usize, usize) {
    (Arc::as_ptr(&g.inst) as usize, Arc::as_ptr(&g.proto) as usize)
}

/// The triangles of one body near the cursor.
pub struct Cover {
    pub body: usize,
    pub aabb: Aabb,
    pub tris: Vec<[Vec3; 3]>,
}

/// Bodies with more triangles than this are binned on the screen for the cover test.
const BINNED_TRIS: usize = 4_000;
/// Side of a screen bin, px; a triangle over more than `BIN_SPAN` bins is tested every time.
const BIN_PX: f32 = 24.0;
const BIN_SPAN: i64 = 64;

/// A large body's triangles by the screen bins they reach, for one camera.
#[derive(Clone, Debug)]
struct Binned {
    key: [u32; 20],
    tris: Vec<[Vec3; 3]>,
    bins: HashMap<(i32, i32), Vec<u32>>,
    /// Wide ones and those with a corner behind the camera.
    wide: Vec<u32>,
}

fn view_key(cam: &Cam) -> [u32; 20] {
    let m = cam.vp.to_cols_array();
    let r = [cam.rect.min.x, cam.rect.min.y, cam.rect.max.x, cam.rect.max.y];
    std::array::from_fn(|k| if k < 16 { m[k].to_bits() } else { r[k - 16].to_bits() })
}

/// Screen box of points; None when one is behind the camera.
fn screen_box(cam: &Cam, pts: &[Vec3]) -> Option<Rect> {
    let mut b = Rect::NOTHING;
    for &p in pts {
        b.extend_with(cam.to_screen(p)?);
    }
    Some(b)
}

fn near_screen(cam: &Cam, pts: &[Vec3], at: Rect) -> bool {
    // a corner behind the camera has no screen position: keep
    screen_box(cam, pts).is_none_or(|b| b.intersects(at))
}

fn bin(v: f32) -> i32 {
    (v / BIN_PX).floor() as i32
}

impl Binned {
    fn new(body: &Body, scene: &Scene, cam: &Cam, key: [u32; 20]) -> Binned {
        let mut out = Binned {
            key,
            tris: vec![],
            bins: HashMap::new(),
            wide: vec![],
        };
        body.for_tris(scene, |t| {
            let n = out.tris.len() as u32;
            out.tris.push(t);
            let cells = screen_box(cam, &t).map(|b| (bin(b.min.x), bin(b.max.x), bin(b.min.y), bin(b.max.y)));
            match cells {
                Some((x0, x1, y0, y1))
                    if (i64::from(x1) - i64::from(x0) + 1) * (i64::from(y1) - i64::from(y0) + 1) <= BIN_SPAN =>
                {
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            out.bins.entry((x, y)).or_default().push(n);
                        }
                    }
                }
                _ => out.wide.push(n),
            }
        });
        out
    }

    fn near(&self, cam: &Cam, at: Rect, out: &mut Vec<[Vec3; 3]>) {
        let mut ids = self.wide.clone();
        for x in bin(at.min.x)..=bin(at.max.x) {
            for y in bin(at.min.y)..=bin(at.max.y) {
                ids.extend(self.bins.get(&(x, y)).into_iter().flatten());
            }
        }
        ids.sort_unstable();
        ids.dedup();
        out.extend(
            ids.into_iter()
                .map(|i| self.tris[i as usize])
                .filter(|t| near_screen(cam, t, at)),
        );
    }
}

#[derive(Clone, Debug, Default)]
pub struct Bodies {
    pub key: Option<Key>,
    pub list: Vec<Body>,
    by_target: HashMap<Target, usize>,
    /// Scene mesh to body; placement (group, number) to body; bodies outside the scene.
    mesh_body: HashMap<usize, usize>,
    /// Placement body by group and number; `NO_BODY` where the placement box is empty.
    inst_body: Vec<Vec<usize>>,
    own: Vec<usize>,
    /// Grid axis segments `(body, a, b)` for the pixel-tolerance pick (arcs are sampled).
    grid_segs: Vec<(usize, Vec3, Vec3)>,
    /// Scene sources of the last build, held so their addresses stay unique: `update` tells
    /// unchanged meshes and placement groups by address.
    keep_meshes: Vec<Arc<SceneMesh>>,
    keep_groups: Vec<(Arc<Vec<Inst>>, Arc<SceneMesh>, Aabb)>,
    /// Scene bodies (meshes, placements) of the last build taken from the previous set.
    pub reused: usize,
    /// Scene bodies of the last build built anew.
    pub rebuilt: usize,
    /// Bodies the view hides or shows see-through (`set_unseen`): no ray, box or snap meets them.
    unseen: Vec<bool>,
    /// Screen bins of large bodies; dropped with the set when the scene changes.
    bins: HashMap<usize, Binned>,
    /// Triangles walked by `cover` so far (tests bound it).
    pub cover_walked: usize,
}

/// Pixel tolerance of a grid line pick.
pub const GRID_PX: f32 = 6.0;

/// True for the body of a grid line: it can be picked but is never a face-snap target.
pub fn is_grid(t: Target) -> bool {
    crate::editor::structx::code_of("grid").is_some_and(|c| t.cat == Cat::Ext(c))
}

impl Bodies {
    /// Axis polylines `(id, points)` of the grids that already have a body; their segments
    /// (straight or sampled arc) are picked within a pixel tolerance, at the body height.
    pub fn add_grid_lines(&mut self, lines: &[(i64, Vec<(f64, f64)>)]) {
        let Some(code) = crate::editor::structx::code_of("grid") else {
            return;
        };
        for (id, pts) in lines {
            let Some(&bi) = self.by_target.get(&Target::new(Cat::Ext(code), *id)) else {
                continue;
            };
            let z = self.list[bi].center().z;
            for w in pts.windows(2) {
                let p = |q: (f64, f64)| Vec3::new(q.0 as f32, q.1 as f32, z);
                let (a, b) = (p(w[0]), p(w[1]));
                if (b - a).length_squared() > 1e-12 {
                    self.grid_segs.push((bi, a, b));
                }
            }
        }
    }

    /// Registers the axes of all model grids for the pixel pick; call after every (re)build, the
    /// set is not part of the cached scene bodies.
    pub fn add_model_grids(&mut self, ed: &Editor) {
        let lines: Vec<(i64, Vec<(f64, f64)>)> = ed
            .model
            .grids()
            .unwrap_or_default()
            .into_iter()
            .map(|g| (g.id, crate::elem::datum::grid_line(g.spec.a, g.spec.b, g.spec.bulge)))
            .collect();
        self.grid_segs.clear();
        // shifted while still f64, like the grid bodies they sit on
        let o = ed.scene_origin();
        let lines: Vec<_> = lines.into_iter().map(|(id, l)| (id, l.into_iter().map(|q| (q.0 - o.x, q.1 - o.y)).collect())).collect();
        self.add_grid_lines(&lines);
    }

    /// Ray hits plus grid lines within `tol` pixels of `pos`; sorted as `hits_in`.
    pub fn hits_px(&self, scene: &Scene, cam: &Cam, pos: Pos2, q: &Query, tol: f32) -> Vec<Hit3> {
        let ray = cam.ray(pos);
        let mut out = self.hits_in(scene, &ray, q);
        let n = out.len();
        // a grid axis behind a surface (an element, another level's wall) is hidden: it must not take the click
        let front = if self.grid_segs.is_empty() { f32::INFINITY } else { self.first_surface(scene, &ray, q) };
        for &(bi, a, b) in &self.grid_segs {
            let Some(target) = self.list[bi].target.filter(|_| !self.is_unseen(bi)) else {
                continue;
            };
            let p = ray_segment(&ray, a, b);
            let t = (p - ray.origin).dot(ray.dir);
            if t <= 0.0 || t > front + 0.05 || cam.px_dist(p, pos) > tol || !q.keeps(p) {
                continue;
            }
            // one hit per grid: the closest segment to the cursor
            if let Some(h) = out.iter_mut().find(|h| h.target == target) {
                if h.t > t + 1e-4 && cam.px_dist(h.point, pos) > cam.px_dist(p, pos) {
                    h.t = t;
                    h.point = p;
                }
                continue;
            }
            out.push(Hit3 {
                body: bi,
                target,
                t,
                point: p,
                normal: Vec3::Z,
            });
        }
        if out.len() > n {
            out.sort_by(|a, b| {
                let (ra, rb) = (self.list[a.body].rank, self.list[b.body].rank);
                ra.cmp(&rb).then(a.t.total_cmp(&b.t))
            });
        }
        out
    }

    /// Shown bodies that come closer to the ray than `base + k * depth` and begin before `max_t`,
    /// from near to far, and the boxes looked at. A big scene waits for its index, as for the
    /// exact hit.
    pub(super) fn beside(&self, scene: &Scene, r: &Ray, q: &Query, base: f32, k: f32, max_t: f32, cap: usize) -> (Vec<usize>, usize) {
        let mut looked = 0;
        let ids = self.cands(scene, q, |ix| {
            let (v, n) = ix.beside(r, base, k, max_t, cap);
            looked = n;
            v
        });
        looked += ids.len();
        let near = |i: usize| crate::spatial::beside_box(r, &self.list[i].aabb, base, k).filter(|t| *t <= max_t);
        let mut v: Vec<(f32, usize)> = ids.into_iter().filter_map(|i| Some((near(i)?, i))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        (v.into_iter().map(|x| x.1).collect(), looked)
    }

    /// Another element than `own` hides what lies `t` along the ray.
    pub(super) fn covered(&self, scene: &Scene, r: &Ray, q: &Query, own: usize, t: f32) -> bool {
        self.cands(scene, q, |ix| ix.along(r)).into_iter().any(|i| {
            let b = &self.list[i];
            i != own
                && b.rank == 0
                && !b.target.is_some_and(is_grid)
                && ray_aabb(r, &b.aabb).is_some_and(|x| x < t)
                && b.nearest(scene, r, &|x| q.keeps(r.at(x))).is_some_and(|x| x.0 < t)
        })
    }

    /// Distance along `r` to the nearest triangle of any body except grids, pickable or not.
    fn first_surface(&self, scene: &Scene, r: &Ray, q: &Query) -> f32 {
        let mut best = f32::INFINITY;
        for i in self.cands(scene, q, |ix| ix.along(r)) {
            let b = &self.list[i];
            if b.target.is_some_and(is_grid) || ray_aabb(r, &b.aabb).is_none_or(|t| t > best) {
                continue;
            }
            if let Some((t, _)) = b.nearest(scene, r, &|t| q.keeps(r.at(t))) {
                best = best.min(t);
            }
        }
        best
    }

    pub fn from_list(list: Vec<Body>) -> Bodies {
        let mut out = Bodies::default();
        out.list.reserve(list.len());
        for b in list {
            out.push(b);
        }
        out
    }

    fn push(&mut self, b: Body) {
        let i = self.list.len();
        if let Some(t) = b.target {
            self.by_target.entry(t).or_insert(i);
        }
        match &b.src {
            Src::Scene(ms) => {
                for &m in ms {
                    self.mesh_body.insert(m, i);
                }
            }
            &Src::Inst { g, k } => {
                if self.inst_body.len() <= g {
                    self.inst_body.resize_with(g + 1, Vec::new);
                }
                let row = &mut self.inst_body[g];
                if row.len() <= k {
                    row.resize(k + 1, NO_BODY);
                }
                row[k] = i;
            }
            Src::Own { .. } => self.own.push(i),
        }
        self.list.push(b);
    }

    fn body_of(&self, ix: &crate::spatial::Index, k: u32) -> Option<usize> {
        match ix.item(k).0 {
            crate::spatial::Item::Mesh(m) => self.mesh_body.get(&(m as usize)).copied(),
            crate::spatial::Item::Inst(g, k) => self
                .inst_body
                .get(g as usize)
                .and_then(|r| r.get(k as usize))
                .copied()
                .filter(|&b| b != NO_BODY),
        }
    }

    /// Target of the nearest ray hit.
    pub fn first_hit(&self, scene: &Scene, ray: Option<&Ray>, q: &Query) -> Option<Target> {
        self.hits_in(scene, ray?, q).first().map(|h| h.target)
    }

    /// Candidate bodies: via the scene index (`ks` are its positions) if built for it, otherwise all.
    fn cands(
        &self,
        scene: &Scene,
        q: &Query,
        ks: impl FnOnce(&crate::spatial::Index) -> Vec<u32>,
    ) -> Vec<usize> {
        let Some(ix) = q.index.filter(|ix| ix.matches(scene)) else {
            // the large-scene index is still being built in the background: scanning all bodies would stall the frame
            if crate::spatial::is_big(scene) && !q.full {
                return self.own.clone();
            }
            return (0..self.list.len()).filter(|&i| !self.is_unseen(i)).collect();
        };
        let mut v: Vec<usize> = self.own.clone();
        v.extend(ks(ix).into_iter().filter_map(|k| self.body_of(ix, k)));
        v.sort_unstable();
        v.dedup();
        v.retain(|&i| !self.is_unseen(i));
        v
    }

    pub fn is_unseen(&self, i: usize) -> bool {
        self.unseen.get(i).copied().unwrap_or(false)
    }

    /// What `set_unseen` marked, for the key of a kept hit list.
    pub fn unseen_marks(&self) -> &[bool] {
        &self.unseen
    }

    #[cfg(test)]
    pub fn mark_unseen(&mut self, marks: Vec<bool>) {
        self.unseen = marks;
    }

    /// Marks what the view does not show: a body whose category has a coverage (`cov`, by
    /// category number) below `PICK_COVERAGE`, or whose target the view hides.
    pub fn set_unseen(&mut self, scene: &Scene, cov: &[f32; 16], hidden: &dyn Fn(Target) -> bool) {
        use crate::view3d::{scene::cat_index, PICK_COVERAGE};
        self.unseen = self
            .list
            .iter()
            .map(|b| {
                let cat = match &b.src {
                    Src::Scene(ms) => ms.first().map_or(0, |&m| scene.cat(m)),
                    Src::Inst { g, .. } => scene.cat(scene.meshes.len() + g),
                    // a body outside the scene: the category of its target
                    Src::Own { .. } => b.target.map_or(0, |t| match t.cat {
                        Cat::Wall => cat_index("wall"),
                        Cat::Curtain | Cat::Panel => cat_index("curtain"),
                        Cat::Slab => cat_index("floor"),
                        Cat::Mep => cat_index("mep"),
                        Cat::Room | Cat::Opening => 0,
                        _ if is_grid(t) => 0,
                        _ => cat_index(super::scene3d::rule_cat(t, 0).unwrap_or("other")),
                    }),
                };
                cov[usize::from(cat)] < PICK_COVERAGE || b.target.is_some_and(hidden)
            })
            .collect();
    }

    /// Bodies whose boxes are closer than `r` to point `p` (snaps to nearby ends).
    pub fn near(&self, scene: &Scene, p: Vec3, r: f32, q: &Query) -> Vec<usize> {
        let mut v = self.cands(scene, q, |ix| ix.near(p, r));
        v.retain(|&i| {
            self.list[i].aabb.min.cmple(p + r).all() && self.list[i].aabb.max.cmpge(p - r).all()
        });
        v
    }

    /// Scene bodies without the scene providers' parts (their bodies are rebuilt).
    pub fn build(ed: &Editor, scene: &Scene) -> Bodies {
        Bodies::build_with(ed, scene, &[])
    }

    /// Scene bodies per element (`ext` are the `scene3d::compose` part targets) plus the scene providers'
    /// bodies that are not in it (all of them when `ext` is empty), plus grip-provider bodies.
    pub fn build_with(ed: &Editor, scene: &Scene, ext: &[Target]) -> Bodies {
        Bodies::update(None, ed, scene, ext)
    }

    /// The bodies of `build_with` for a new scene, built from the previous set: an element whose
    /// meshes are the same `Arc`s in the same order, and a placement of a group with the same
    /// placement list, prototype and prototype box, keep their box and computed feature edges
    /// instead of walking the geometry again. Targets and provider bodies are always rebuilt, so
    /// the result (bodies, order, hits) equals a full build of the same scene.
    pub fn update(prev: Option<Bodies>, ed: &Editor, scene: &Scene, ext: &[Target]) -> Bodies {
        use super::scene3d;
        let Bodies {
            list: mut old,
            mesh_body: old_mesh_body,
            inst_body: old_inst,
            keep_meshes: old_meshes,
            keep_groups: old_groups,
            ..
        } = prev.unwrap_or_default();
        // previous mesh address -> its body
        let old_by_ptr: HashMap<usize, usize> = old_meshes
            .iter()
            .enumerate()
            .filter_map(|(i, m)| Some((Arc::as_ptr(m) as usize, *old_mesh_body.get(&i)?)))
            .collect();
        let old_group: HashMap<(usize, usize), usize> = old_groups
            .iter()
            .enumerate()
            .map(|(g, (inst, proto, _))| {
                (
                    (Arc::as_ptr(inst) as usize, Arc::as_ptr(proto) as usize),
                    g,
                )
            })
            .collect();
        // a number shared by many elements gives one body per category: a view hides them apart
        let mut by_el: BTreeMap<(u32, u8), Vec<usize>> = BTreeMap::new();
        for (i, m) in scene.meshes.iter().enumerate() {
            // a playing show packs the numbers: the pick works in the editor's own
            let el = crate::reveal::unpack(m.element);
            let cat = if crate::scene_ids::is_service(el) { scene.cat(i) } else { 0 };
            by_el.entry((el, cat)).or_default().push(i);
        }
        let placed: usize = scene.instanced.iter().map(|g| g.inst.len()).sum();
        let mut out = Bodies {
            list: Vec::with_capacity(by_el.len() + placed),
            by_target: HashMap::with_capacity(by_el.len() + placed),
            ..Bodies::default()
        };
        for ((el, _), ms) in by_el {
            // the AI draft's translucent shells are not in the model: a ray passes through them
            if el == AI_PREVIEW {
                continue;
            }
            let target = match scene3d::target_of(el, ext) {
                Some(Some(t)) => Some(t),
                // a provider part with no target map: its body comes from the provider below
                Some(None) => continue,
                None => ed.sel_of_element(el).map(|s| ed.whole(s)).and_then(Target::from_sel),
            };
            let same = old_by_ptr
                .get(&(Arc::as_ptr(&scene.meshes[ms[0]]) as usize))
                .copied()
                .filter(|&ob| match &old[ob].src {
                    Src::Scene(om) => {
                        om.len() == ms.len()
                            && om.iter().zip(&ms).all(|(&o, &n)| {
                                old_meshes
                                    .get(o)
                                    .is_some_and(|a| Arc::ptr_eq(a, &scene.meshes[n]))
                            })
                    }
                    _ => false,
                });
            let (aabb, feat) = match same {
                Some(ob) => (old[ob].aabb, old[ob].feat.take()),
                None => {
                    let mut aabb = Aabb::EMPTY;
                    for &mi in &ms {
                        for p in &scene.meshes[mi].positions {
                            aabb.grow(Vec3::from(*p));
                        }
                    }
                    (aabb, None)
                }
            };
            if aabb.is_empty() {
                continue;
            }
            if same.is_some() {
                out.reused += 1;
            } else {
                out.rebuilt += 1;
            }
            out.push(Body {
                target,
                src: Src::Scene(ms),
                aabb,
                rank: u8::from(target.is_some_and(|t| t.cat == Cat::Room)),
                feat,
            });
        }
        // components as instances (`mep3d::scene`): one body per placement
        for (g, grp) in scene.instanced.iter().enumerate() {
            let row: Option<&[usize]> = old_group
                .get(&group_id(grp))
                .copied()
                .filter(|&og| old_groups[og].2 == grp.local)
                .map(|og| old_inst.get(og).map_or(&[][..], |r| r.as_slice()));
            for (k, i) in grp.inst.iter().enumerate() {
                let was = row
                    .and_then(|r| r.get(k))
                    .copied()
                    .filter(|&ob| ob != NO_BODY);
                let (aabb, feat) = match was {
                    Some(ob) => (old[ob].aabb, old[ob].feat.take()),
                    None => (grp.world_bounds(i), None),
                };
                if aabb.is_empty() {
                    continue;
                }
                if was.is_some() {
                    out.reused += 1;
                } else {
                    out.rebuilt += 1;
                }
                // cache meshes use part slots; components use their own range
                let target = match scene3d::target_of(i.element, ext) {
                    Some(t) => t,
                    None => ed.sel_of_element(i.element).map(|s| ed.whole(s)).and_then(Target::from_sel),
                };
                out.push(Body {
                    target,
                    src: Src::Inst { g, k },
                    aabb,
                    rank: 0,
                    feat,
                });
            }
        }
        // an opening whose family is shown is also met between the parts of the family
        for o in ed.openings.iter().filter(|o| ed.opening_filled.contains_key(&o.id)) {
            let t = Target::new(Cat::Opening, o.id);
            let shown = out.by_target.contains_key(&t);
            if let Some(m) = shown.then(|| ed.pick_pane(o)).flatten() {
                let (mut pos, mut tris) = (vec![], vec![]);
                push_mesh(&mut pos, &mut tris, &m, ed.plan_origin);
                out.push(Body::own(t, pos, tris, 0));
            }
        }
        let mut extra: Vec<Body> = scene3d::parts(ed, ed.level, ext.is_empty(), true)
            .into_iter()
            .map(|(p, rank)| Body::own(p.target, p.pos, p.tris, rank))
            .collect();
        for p in super::grips::providers() {
            extra.extend(p.bodies(ed));
        }
        // a target with a scene body keeps it; among providers the first body of a target wins
        let mut seen = HashSet::new();
        for b in extra {
            if b
                .target
                .is_some_and(|t| !out.by_target.contains_key(&t) && seen.insert(t))
                && !b.aabb.is_empty()
            {
                out.push(b);
            }
        }
        out.keep_meshes = scene.meshes.clone();
        out.keep_groups = scene
            .instanced
            .iter()
            .map(|g| (g.inst.clone(), g.proto.clone(), g.local))
            .collect();
        out.key = Some(key(ed, scene, 0));
        out
    }

    /// Bodies the scene shows as they were before the last change of the model (its new bodies
    /// are still being built): neither picked nor snapped to.
    pub fn out_of_date(&self, ed: &Editor, scene: &Scene) -> Vec<usize> {
        use crate::editor::storeys_bg::Old;
        match ed.scene_old() {
            None => vec![],
            Some(Old::All) => (0..self.list.len()).collect(),
            Some(Old::Some { sels, others }) => {
                let mut v: Vec<usize> = sels.iter().filter_map(|s| self.of(Target::from_sel(*s)?)).collect();
                if *others {
                    v.extend(self.list.iter().enumerate().filter(|(_, b)| {
                        matches!(&b.src, Src::Scene(ms) if ms.first().is_some_and(|&m| scene.meshes.get(m).is_some_and(|m| crate::scene_ids::is_away(m.element))))
                    }).map(|(i, _)| i));
                }
                v
            }
        }
    }

    pub fn of(&self, t: Target) -> Option<usize> {
        self.by_target.get(&t).copied()
    }

    /// All pickable ray hits: one per body; hits occluded by bodies with no target are
    /// dropped; order is elements by distance, then rooms.
    pub fn hits(&self, scene: &Scene, r: &Ray) -> Vec<Hit3> {
        self.hits_in(scene, r, &ALL)
    }

    /// The same via the scene index and with a section: points outside the section box are not hits (behind a
    /// clipped part, whatever is inside gets picked).
    pub fn hits_in(&self, scene: &Scene, r: &Ray, q: &Query) -> Vec<Hit3> {
        let mut out: Vec<Hit3> = vec![];
        let mut occ = f32::INFINITY;
        for i in self.cands(scene, q, |ix| ix.along(r)) {
            let b = &self.list[i];
            if !q.clip.may_show(&b.aabb) {
                continue;
            }
            let Some(tb) = ray_aabb(r, &b.aabb) else {
                continue;
            };
            if tb > occ {
                continue;
            }
            let Some((t, normal)) = b.nearest(scene, r, &|t| q.keeps(r.at(t))) else {
                continue;
            };
            match b.target {
                None => occ = occ.min(t),
                Some(target) => out.push(Hit3 {
                    body: i,
                    target,
                    t,
                    point: r.at(t),
                    normal,
                }),
            }
        }
        out.retain(|h| h.t <= occ + 0.01);
        out.sort_by(|a, b| {
            let (ra, rb) = (self.list[a.body].rank, self.list[b.body].rank);
            ra.cmp(&rb).then(a.t.total_cmp(&b.t))
        });
        // an element made of several bodies (meshes + instances) gives one hit, the nearest
        let mut seen = HashSet::new();
        out.retain(|h| seen.insert(h.target));
        out
    }

    /// Pickable hits at the point `at` of the ray, whatever stands in front of it.
    pub fn hits_at(&self, scene: &Scene, r: &Ray, q: &Query, at: Vec3) -> Vec<Hit3> {
        let mut out: Vec<Hit3> = vec![];
        for i in self.cands(scene, q, |ix| ix.along(r)) {
            let b = &self.list[i];
            let Some(target) = b.target else { continue };
            if ray_aabb(r, &b.aabb).is_none() {
                continue;
            }
            if let Some((t, normal)) = b.nearest(scene, r, &|t| (r.at(t) - at).length() < 0.05) {
                out.push(Hit3 { body: i, target, t, point: r.at(t), normal });
            }
        }
        // the surface nearest to the clicked point first: a wall does not win over the floor at its base
        let off = |h: &Hit3| (h.point - at).length();
        out.sort_by(|a, b| self.list[a.body].rank.cmp(&self.list[b.body].rank).then(off(a).total_cmp(&off(b))));
        out
    }

    /// The nearest point of a body that is not pickable (another level, a linked model) under the
    /// ray, when no pickable body is in front of it; true: it lies on a linked model.
    pub fn other_level_point(&self, scene: &Scene, r: &Ray, q: &Query) -> Option<(Vec3, bool)> {
        self.other_level_hit(scene, r, q).map(|(p, _, link)| (p, link))
    }

    /// The same with the normal of the surface.
    pub fn other_level_hit(&self, scene: &Scene, r: &Ray, q: &Query) -> Option<(Vec3, Vec3, bool)> {
        let near = self.hits_in(scene, r, q).first().map_or(f32::INFINITY, |h| h.t);
        let (mut best, mut normal, mut link) = (f32::INFINITY, Vec3::Z, false);
        for i in self.cands(scene, q, |ix| ix.along(r)) {
            let b = &self.list[i];
            if b.target.is_some() || ray_aabb(r, &b.aabb).is_none() {
                continue;
            }
            if let Some((t, n)) = b.nearest(scene, r, &|t| q.keeps(r.at(t))) {
                if t < best {
                    (best, normal) = (t, n);
                    link = matches!(&b.src, Src::Inst { g, .. }
                        if scene.instanced.get(*g).is_some_and(|g| g.proto.element == crate::scene_ids::LINK));
                }
            }
        }
        (best < near).then(|| (r.at(best), normal, link))
    }

    /// More triangles than the feature edges are worked out for.
    pub fn is_big(&self, scene: &Scene, i: usize) -> bool {
        self.tri_count(scene, i) > FEATURE_TRIS
    }

    pub fn tri_count(&self, scene: &Scene, i: usize) -> usize {
        match &self.list[i].src {
            Src::Scene(ms) => ms.iter().filter_map(|&m| scene.meshes.get(m)).map(|m| m.triangles.len()).sum(),
            Src::Inst { g, .. } => scene.instanced.get(*g).map_or(0, |g| g.proto.triangles.len()),
            Src::Own { tris, .. } => tris.len(),
        }
    }

    /// The corners of the triangle of body `i` the ray hits first (the snaps of a big body).
    pub fn corners_at(&self, scene: &Scene, i: usize, ray: &Ray, q: &Query) -> Feature {
        let mut best: Option<(f32, [Vec3; 3])> = None;
        self.list[i].for_tris(scene, |[a, b, c]| {
            if let Some(t) = ray_triangle(ray, a, b, c) {
                if best.is_none_or(|x| t < x.0) && q.keeps(ray.at(t)) {
                    best = Some((t, [a, b, c]));
                }
            }
        });
        Feature {
            edges: vec![],
            verts: best.map_or_else(Vec::new, |x| x.1.to_vec()),
        }
    }

    /// What can hide a point within `r` px of the cursor, per element body whose screen box comes
    /// that close. A large body is binned on the screen once per camera, so a moving cursor does
    /// not walk its triangles again (`cover_walked` counts the walking).
    pub fn cover(&mut self, scene: &Scene, cam: &Cam, pos: Pos2, r: f32, q: &Query, skip: &[usize]) -> Vec<Cover> {
        let at = Rect::from_center_size(pos, egui::Vec2::splat(2.0 * r));
        let ndc = |p: Pos2| {
            let c = cam.rect;
            (
                (p.x - c.min.x) / c.width().max(1.0) * 2.0 - 1.0,
                1.0 - (p.y - c.min.y) / c.height().max(1.0) * 2.0,
            )
        };
        let (a, b) = (ndc(at.min), ndc(at.max));
        let (lo, hi) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
        let key = view_key(cam);
        let mut out = vec![];
        for i in self.cands(scene, q, |ix| ix.in_screen_rect(&cam.vp, lo, hi, false)) {
            let body = &self.list[i];
            if skip.contains(&i) || body.rank > 0 || body.target.is_some_and(is_grid) {
                continue;
            }
            let aabb = body.aabb;
            let corners: [Vec3; 8] = std::array::from_fn(|k| {
                Vec3::new(
                    if k & 1 == 0 { aabb.min.x } else { aabb.max.x },
                    if k & 2 == 0 { aabb.min.y } else { aabb.max.y },
                    if k & 4 == 0 { aabb.min.z } else { aabb.max.z },
                )
            });
            if !near_screen(cam, &corners, at) {
                continue;
            }
            let mut tris = vec![];
            if self.tri_count(scene, i) > BINNED_TRIS {
                if self.bins.get(&i).is_none_or(|b| b.key != key) {
                    let b = Binned::new(&self.list[i], scene, cam, key);
                    self.cover_walked += b.tris.len();
                    self.bins.insert(i, b);
                }
                self.bins[&i].near(cam, at, &mut tris);
            } else {
                let mut walked = 0;
                self.list[i].for_tris(scene, |t| {
                    walked += 1;
                    if near_screen(cam, &t, at) {
                        tris.push(t);
                    }
                });
                self.cover_walked += walked;
            }
            out.push(Cover { body: i, aabb, tris });
        }
        out
    }

    /// Screen box: window needs the body fully inside, crossing needs only a touch.
    pub fn in_box(&self, scene: &Scene, cam: &Cam, r: Rect, crossing: bool) -> Vec<Target> {
        self.in_box_in(scene, cam, r, crossing, &ALL)
    }

    /// The same via the index and with a section: bodies outside the section box are not picked; rooms
    /// (volumes behind elements) only by window.
    pub fn in_box_in(
        &self,
        scene: &Scene,
        cam: &Cam,
        r: Rect,
        crossing: bool,
        q: &Query,
    ) -> Vec<Target> {
        let c = cam.rect;
        let ndc = |p: Pos2| {
            (
                (p.x - c.min.x) / c.width().max(1.0) * 2.0 - 1.0,
                1.0 - (p.y - c.min.y) / c.height().max(1.0) * 2.0,
            )
        };
        let (a, b) = (ndc(r.min), ndc(r.max));
        let (lo, hi) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
        let mut out = vec![];
        for i in self.cands(scene, q, |ix| ix.in_screen_rect(&cam.vp, lo, hi, false)) {
            let b = &self.list[i];
            let Some(t) = b.target else {
                continue;
            };
            if b.rank > 0 && crossing {
                continue;
            }
            if !q.clip.may_show(&b.aabb) {
                continue;
            }
            // a body the cut crosses is judged by what is left of it on screen
            let cut = (!q.clip.holds(&b.aabb)).then_some(&q.clip);
            if box_test(b, scene, cam, r, crossing, cut) && !out.contains(&t) {
                out.push(t);
            }
        }
        out
    }

    /// Feature edges of a body (computed once per body set).
    pub fn feature(&mut self, i: usize, scene: &Scene) -> &Feature {
        if self.list[i].feat.is_none() {
            let mut tris = vec![];
            let mut big = false;
            let fills = self.list[i].fills(scene);
            self.list[i].tris(scene, false, |t| {
                if tris.len() < FEATURE_TRIS {
                    tris.push(t);
                } else {
                    big = true;
                }
            });
            let mut feat = if big {
                box_edges(&self.list[i].aabb)
            } else {
                feature_edges(&tris)
            };
            // a section fill gives its contour and corners, never the edges of its triangles
            for m in fills.iter().filter_map(|&m| scene.meshes.get(m)) {
                for e in ddc_render::caps::outline(&m.positions, &m.triangles) {
                    let e = e.map(Vec3::from);
                    feat.edges.push(e);
                    for v in e {
                        if !feat.verts.iter().any(|w| w.distance_squared(v) < 1e-8) {
                            feat.verts.push(v);
                        }
                    }
                }
            }
            self.list[i].feat = Some(feat);
        }
        self.list[i].feat.as_ref().expect("feature")
    }
}

/// Box edges (highlighting huge bodies without examining their triangles).
pub fn box_edges(b: &Aabb) -> Feature {
    let c = |k: u32| {
        Vec3::new(
            if k & 1 == 0 { b.min.x } else { b.max.x },
            if k & 2 == 0 { b.min.y } else { b.max.y },
            if k & 4 == 0 { b.min.z } else { b.max.z },
        )
    };
    let mut f = Feature::default();
    for k in 0..8u32 {
        f.verts.push(c(k));
        for bit in [1, 2, 4] {
            if k & bit == 0 {
                f.edges.push([c(k), c(k | bit)]);
            }
        }
    }
    f
}

fn box_test(
    b: &Body,
    scene: &Scene,
    cam: &Cam,
    r: Rect,
    crossing: bool,
    cut: Option<&ddc_render::Clip>,
) -> bool {
    use super::math::seg_hits_rect;
    let visible = |tri: [Vec3; 3]| match cut {
        Some(c) => c.visible(tri),
        None => tri.to_vec(),
    };
    if !crossing {
        let mut all = true;
        let mut any = false;
        b.for_tris(scene, |tri| {
            if !all {
                return;
            }
            for p in visible(tri) {
                any = true;
                if !cam.to_screen(p).is_some_and(|s| r.contains(s)) {
                    all = false;
                }
            }
        });
        return all && any;
    }
    let mut hit = false;
    b.for_tris(scene, |tri| {
        // a cut triangle is a convex polygon: its fan of triangles
        let poly = visible(tri);
        for k in 1..poly.len().saturating_sub(1) {
            if hit {
                return;
            }
            let s = [poly[0], poly[k], poly[k + 1]].map(|p| cam.to_screen(p));
            let [Some(a), Some(bb), Some(c)] = s else {
                continue;
            };
            // the fan's inner edges are no outline of the part, but they lie inside it
            hit = seg_hits_rect(a, bb, r)
                || seg_hits_rect(bb, c, r)
                || seg_hits_rect(c, a, r)
                || inside_tri(r.center(), a, bb, c);
        }
    });
    hit
}

fn inside_tri(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let s = |u: Pos2, v: Pos2| (v - u).x * (p - u).y - (v - u).y * (p - u).x;
    if ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() < 1e-6 {
        return false;
    }
    let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// Feature edges: after welding vertices (0.1 mm), boundary edges and those with a normal crease > 15°.
pub fn feature_edges(tris: &[[Vec3; 3]]) -> Feature {
    const MAX: usize = 50_000;
    let cos = 15f32.to_radians().cos();
    let mut ids: HashMap<(i64, i64, i64), u32> = HashMap::new();
    let mut pts: Vec<Vec3> = vec![];
    let mut weld = |p: Vec3| -> u32 {
        let k = (
            (p.x * 1e4).round() as i64,
            (p.y * 1e4).round() as i64,
            (p.z * 1e4).round() as i64,
        );
        *ids.entry(k).or_insert_with(|| {
            pts.push(p);
            (pts.len() - 1) as u32
        })
    };
    let mut edges: HashMap<(u32, u32), (Vec3, u32, bool)> = HashMap::new();
    let mut order: Vec<(u32, u32)> = vec![];
    for t in tris {
        let [a, b, c] = t.map(&mut weld);
        if a == b || b == c || c == a {
            continue;
        }
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let k = (u.min(v), u.max(v));
            match edges.get_mut(&k) {
                Some(e) => {
                    e.1 += 1;
                    if n.dot(e.0) < cos {
                        e.2 = true;
                    }
                }
                None => {
                    edges.insert(k, (n, 1, false));
                    order.push(k);
                }
            }
        }
    }
    let mut out = Feature::default();
    let mut used = HashSet::new();
    for k in order {
        let (_, n, sharp) = edges[&k];
        if n == 1 || sharp {
            out.edges.push([pts[k.0 as usize], pts[k.1 as usize]]);
            for i in [k.0, k.1] {
                if used.insert(i) {
                    out.verts.push(pts[i as usize]);
                }
            }
            if out.edges.len() >= MAX {
                break;
            }
        }
    }
    out
}

pub(crate) fn ids(m: &ddc_model::Model, sql: &str, level: i64) -> Vec<i64> {
    m.sql()
        .prepare(sql)
        .and_then(|mut st| st.query_map([level], |r| r.get(0))?.collect())
        .unwrap_or_default()
}

/// Model mesh (absolute elevations) to scene vertices (from the active level's elevation).
pub fn push_mesh(pos: &mut Vec<Vec3>, tris: &mut Vec<[u32; 3]>, m: &ddc_geom::mesh::Mesh, o: SceneOrigin) {
    let base = pos.len() as u32;
    pos.extend(
        m.positions
            .iter()
            .map(|p| o.to_scene([p.x, p.y, p.z])),
    );
    tris.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
}

/// A prism over an outline (holes cut out) from `zb` with height `h` (scene).
pub fn prism(rings: &[Vec<(f64, f64)>], zb: f64, h: f64) -> Option<ddc_geom::mesh::Mesh> {
    use ddc_geom::{v2, Profile, Solid, Tol};
    let tol = Tol::default();
    let ring = |r: &Vec<(f64, f64)>| r.iter().map(|&(x, y)| v2(x, y)).collect::<Vec<_>>();
    let (outer, holes) = rings.split_first()?;
    // drawing only: a spike saved before they were refused must not hide the element
    let p = Profile::new_keeping_spikes(ring(outer), holes.iter().map(ring).collect(), tol).ok()?;
    Solid::extrude(&p, h.max(1e-3), tol)
        .translated_z(zb)
        .triangulate()
        .ok()
}

/// A bar a→b with section w×h; `roll` is the section's "up" direction (for a vertical bar, a rotation).
pub fn bar(a: Vec3, b: Vec3, w: f32, h: f32, up: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let d = (b - a).normalize_or(Vec3::Z);
    let side = d.cross(up).normalize_or(Vec3::X);
    let upv = side.cross(d).normalize_or(Vec3::Z);
    let (sw, sh) = (side * (w * 0.5), upv * (h * 0.5));
    let corners = |c: Vec3| [c - sw - sh, c + sw - sh, c + sw + sh, c - sw + sh];
    let mut pos = corners(a).to_vec();
    pos.extend(corners(b));
    let mut tris = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        tris.push([i, j, j + 4]);
        tris.push([i, j + 4, i + 4]);
    }
    (pos, tris)
}

#[allow(unreachable_patterns)]
pub(crate) fn shape_wh(s: &ddc_model::MemberShape) -> (f64, f64) {
    use ddc_model::MemberShape as S;
    match s {
        S::Rect { b, h } => (*b, *h),
        S::Circle { d } => (*d, *d),
        S::I { h, b, .. } => (*b, *h),
        _ => (0.3, 0.3),
    }
}

pub(crate) fn elev(m: &ddc_model::Model, level: i64) -> f64 {
    m.sql()
        .query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| {
            r.get(0)
        })
        .unwrap_or(0.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui::pos2;

    pub(crate) fn cube(t: Target, o: Vec3, s: f32) -> Body {
        let (pos, tris) = bar(o, o + Vec3::Z * s, s, s, Vec3::X);
        Body::own(t, pos, tris, u8::from(t.cat == Cat::Room))
    }

    fn grid_body(id: i64, line: &[(f64, f64)]) -> (Target, Body) {
        let code = crate::editor::structx::code_of("grid").unwrap();
        let t = Target::new(Cat::Ext(code), id);
        let mut pos = vec![];
        let mut tris = vec![];
        for w in line.windows(2) {
            let (a, b) = (Vec3::new(w[0].0 as f32, w[0].1 as f32, 0.03), Vec3::new(w[1].0 as f32, w[1].1 as f32, 0.03));
            let (p, t3) = bar(a, b, 0.06, 0.04, Vec3::Z);
            let o = pos.len() as u32;
            pos.extend(p);
            tris.extend(t3.into_iter().map(|t| [t[0] + o, t[1] + o, t[2] + o]));
        }
        (t, Body::own(t, pos, tris, 0))
    }

    #[test]
    fn pick3d_arc_grid() {
        let line = crate::elem::datum::grid_line((0.0, 0.0), (10.0, 0.0), 0.5);
        assert!(line.len() > 2, "an arc is sampled");
        let (t, body) = grid_body(7, &line);
        let mut b = Bodies::from_list(vec![body]);
        b.add_grid_lines(&[(7, line.clone())]);
        let mut oc = ddc_render::OrbitCamera::default();
        oc.target = Vec3::new(5.0, line[line.len() / 2].1 as f32, 0.0);
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let s = Scene::default();
        let m = line[line.len() / 2];
        let on = cam.to_screen(Vec3::new(m.0 as f32, m.1 as f32, 0.03)).unwrap();
        let near = b.hits_px(&s, &cam, on + egui::vec2(0.0, 3.0), &ALL, GRID_PX);
        assert_eq!(near.first().map(|h| h.target), Some(t));
        assert_eq!(near.len(), 1, "one hit per grid");
        let far = b.hits_px(&s, &cam, on + egui::vec2(0.0, 60.0), &ALL, GRID_PX);
        assert!(far.is_empty());
    }

    #[test]
    fn pick3d_straight_grid_tolerance() {
        let line = [(0.0, 0.0), (10.0, 0.0)];
        let (t, body) = grid_body(4, &line);
        let mut b = Bodies::from_list(vec![body]);
        b.add_grid_lines(&[(4, line.to_vec())]);
        let mut oc = ddc_render::OrbitCamera::default();
        oc.target = Vec3::new(5.0, 0.0, 0.0);
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let s = Scene::default();
        let on = cam.to_screen(Vec3::new(5.0, 0.0, 0.03)).unwrap();
        let inside = b.hits_px(&s, &cam, on + egui::vec2(0.0, GRID_PX - 2.0), &ALL, GRID_PX);
        assert_eq!(inside.first().map(|h| h.target), Some(t));
        let outside = b.hits_px(&s, &cam, on + egui::vec2(0.0, GRID_PX + 14.0), &ALL, GRID_PX);
        assert!(outside.is_empty(), "beyond the tolerance nothing is hit");
        assert!(is_grid(t));
        assert!(!is_grid(Target::new(Cat::Column, 4)));
    }

    #[test]
    fn pick3d_grid_behind_a_wall_does_not_take_the_click() {
        let line = [(0.0, 0.0), (10.0, 0.0)];
        let (t, grid) = grid_body(4, &line);
        let mut oc = ddc_render::OrbitCamera::default();
        oc.target = Vec3::new(5.0, 0.0, 0.0);
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let on = cam.to_screen(Vec3::new(5.0, 0.0, 0.03)).unwrap();
        // a wall of another level (occludes, not pickable) between the eye and the axis
        let r = cam.ray(on);
        let mut wall = cube(Target::new(Cat::Wall, 9), r.at(2.0) - Vec3::Z * 0.5, 1.0);
        wall.target = None;
        let b = |extra: Option<Body>| {
            let mut b = Bodies::from_list([Some(grid.clone()), extra].into_iter().flatten().collect());
            b.add_grid_lines(&[(4, line.to_vec())]);
            b
        };
        let s = Scene::default();
        let open = b(None).hits_px(&s, &cam, on, &ALL, GRID_PX);
        assert_eq!(open.first().map(|h| h.target), Some(t), "a free axis is picked");
        let hidden = b(Some(wall)).hits_px(&s, &cam, on, &ALL, GRID_PX);
        assert!(hidden.is_empty(), "the axis behind the wall is not hit: {hidden:?}");
    }

    /// A rod of 1 cm, 60 m away: far thinner than a pixel.
    #[test]
    fn a_thin_rod_is_taken_beside_the_pointer_unless_hidden_or_cut_away() {
        use crate::edit3d::pick_fast::THIN_PX;
        let mut oc = ddc_render::OrbitCamera::default();
        (oc.target, oc.distance, oc.pitch) = (Vec3::ZERO, 60.0, 0.4);
        let s = Scene::default();
        let t = Target::new(Cat::Mep, 5);
        let (pos, tris) = bar(Vec3::Z * -4.0, Vec3::Z * 4.0, 0.01, 0.01, Vec3::X);
        let rod = Body::own(t, pos, tris, 0);
        for ortho in [false, true] {
            oc.ortho = ortho;
            let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
            let on = cam.to_screen(Vec3::ZERO).unwrap();
            let at = |x: f32| on + egui::vec2(x, 0.0);
            let take = |list: Vec<Body>, x: f32, q: &Query| Bodies::from_list(list).pointed(&s, &cam, at(x), q).first().map(|h| h.target);
            assert_eq!(take(vec![rod.clone()], 3.0, &ALL), Some(t), "ortho {ortho}");
            assert_eq!(take(vec![rod.clone()], -3.0, &ALL), Some(t), "ortho {ortho}");
            assert_eq!(take(vec![rod.clone()], THIN_PX + 3.0, &ALL), None, "ortho {ortho}: too far");
            // 10 m nearer to the eye, its edges many px away
            let wall = cube(Target::new(Cat::Wall, 9), oc.back() * 10.0 - Vec3::Z, 2.0);
            let b = Bodies::from_list(vec![rod.clone(), wall]);
            for x in [-3.0, 3.0] {
                // all that Tab goes through
                assert_eq!(ids(&b, &cam, at(x)), [(Cat::Wall, 9)], "ortho {ortho}: hidden");
            }
            let away = ddc_render::Clip { bx: Some(Aabb { min: Vec3::splat(9.0), max: Vec3::splat(10.0) }), ..Default::default() };
            assert_eq!(take(vec![rod.clone()], 3.0, &Query { clip: away, ..ALL }), None, "ortho {ortho}: cut away");
            let mut b = Bodies::from_list(vec![rod.clone()]);
            b.mark_unseen(vec![true]);
            assert!(b.pointed(&s, &cam, at(3.0), &ALL).is_empty(), "ortho {ortho}: not shown");
        }
    }

    /// A thick element is hit or missed: a click on the ground beside a wall stays a click beside it.
    #[test]
    fn nothing_thick_is_taken_beside_the_pointer() {
        let oc = ddc_render::OrbitCamera { target: Vec3::ZERO, pitch: 0.0, yaw: 0.0, distance: 20.0, ..Default::default() };
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let b = Bodies::from_list(vec![cube(Target::new(Cat::Wall, 9), Vec3::ZERO, 4.0)]);
        let s = Scene::default();
        let (mut x, y) = (400.0, cam.to_screen(Vec3::new(0.0, 0.0, 2.0)).unwrap().y);
        while !b.hits(&s, &cam.ray(pos2(x, y))).is_empty() {
            x += 1.0;
        }
        assert!(x > 420.0 && x < 700.0, "the side of the cube: {x}");
        assert!(b.pointed(&s, &cam, pos2(x + 2.0, y), &ALL).is_empty());
    }

    /// Looks along -Y at a wall 4 m high at y = 0 from 20 m; (camera, wall).
    fn before_a_wall() -> (Cam, Body) {
        let oc = ddc_render::OrbitCamera { target: Vec3::new(0.0, 0.0, 2.0), pitch: 0.0, yaw: std::f32::consts::FRAC_PI_2, distance: 20.0, ..Default::default() };
        let (pos, tris) = bar(Vec3::new(-6.0, -0.1, 2.0), Vec3::new(6.0, -0.1, 2.0), 0.2, 4.0, Vec3::Z);
        (Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0))), Body::own(Target::new(Cat::Wall, 1), pos, tris, 0))
    }

    fn pipe(id: i64, x: f32, y: f32) -> Body {
        let (pos, tris) = bar(Vec3::new(x, y, 0.5), Vec3::new(x, y, 3.5), 0.02, 0.02, Vec3::X);
        Body::own(Target::new(Cat::Mep, id), pos, tris, 0)
    }

    fn ids(b: &Bodies, cam: &Cam, at: Pos2) -> Vec<(Cat, i64)> {
        b.pointed(&Scene::default(), cam, at, &ALL).iter().map(|h| (h.target.cat, h.target.id)).collect()
    }

    /// A pipe before a wall is taken some px beside it, the wall is the next one; behind the wall
    /// it is not offered, and farther off the wall alone is.
    #[test]
    fn a_pipe_before_a_wall_wins_and_one_behind_it_does_not() {
        let (cam, wall) = before_a_wall();
        let on = |y: f32| cam.to_screen(Vec3::new(1.0, y, 2.0)).unwrap();
        let px = |p: Pos2, x: f32| p + egui::vec2(x, 0.0);
        let b = Bodies::from_list(vec![wall.clone(), pipe(5, 1.0, 0.3)]);
        let (w, p) = ((Cat::Wall, 1), (Cat::Mep, 5));
        for x in [-4.0, 0.0, 4.0] {
            assert_eq!(ids(&b, &cam, px(on(0.3), x)), [p, w], "{x} px");
        }
        assert_eq!(ids(&b, &cam, px(on(0.3), 9.0)), [w]);
        let b = Bodies::from_list(vec![wall, pipe(5, 1.0, -1.0)]);
        assert_eq!(ids(&b, &cam, px(on(-1.0), 3.0)), [w]);
        assert_eq!(ids(&b, &cam, on(-1.0))[0], w);
    }

    /// Beside an edge of a thin bar the face turned to the eye gives the normal, not the one the
    /// edge shares with it.
    #[test]
    fn a_thin_hit_has_the_normal_of_the_face_seen() {
        let (cam, _) = before_a_wall();
        let b = Bodies::from_list(vec![pipe(5, 1.0, 0.3)]);
        let on = cam.to_screen(Vec3::new(1.0, 0.3, 2.0)).unwrap();
        for x in [-3.0, 3.0] {
            let h = b.pointed(&Scene::default(), &cam, on + egui::vec2(x, 0.0), &ALL);
            assert!(h.len() == 1 && h[0].normal.y > 0.9, "{x} px: {h:?}");
        }
    }

    /// A low thin wall seen from above at an angle, taken from beside its far top edge: the hit is on
    /// its front, which shows most, and on the top only where the pointer is on the top.
    #[test]
    fn beside_a_thin_wall_seen_from_above_the_front_is_the_face() {
        let oc = ddc_render::OrbitCamera { target: Vec3::ZERO, pitch: 0.8, yaw: std::f32::consts::FRAC_PI_2, distance: 14.0, ..Default::default() };
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let (pos, tris) = bar(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), 0.05, 0.2, Vec3::Z);
        let b = Bodies::from_list(vec![Body::own(Target::new(Cat::Wall, 1), pos, tris, 0)]);
        let far = cam.to_screen(Vec3::new(0.3, -0.025, 0.1)).unwrap();
        let foot = cam.to_screen(Vec3::new(0.3, 0.025, -0.1)).unwrap();
        for at in [far - egui::vec2(0.0, 3.0), foot + egui::vec2(0.0, 3.0)] {
            let h = b.pointed(&Scene::default(), &cam, at, &ALL);
            assert!(h.len() == 1 && h[0].normal.y > 0.99 && (h[0].point.y - 0.025).abs() < 2e-3, "{at:?}: {h:?}");
        }
        let top = b.pointed(&Scene::default(), &cam, cam.to_screen(Vec3::new(0.3, 0.0, 0.1)).unwrap(), &ALL);
        assert!(top[0].normal.z > 0.99, "{top:?}");
        // the front half cut away: the point stays on what is left
        let back = ddc_render::Clip { bx: Some(Aabb { min: Vec3::new(-9.0, -9.0, -9.0), max: Vec3::new(9.0, 0.0, 9.0) }), ..Default::default() };
        let q = Query { clip: back, ..ALL };
        let h = b.pointed(&Scene::default(), &cam, far - egui::vec2(0.0, 3.0), &q);
        assert!(h.len() == 1 && q.keeps(h[0].point), "{h:?}");
    }

    /// A bar of a railing is taken by a click on it from 4 m to 400 m, before a wall and over
    /// nothing; between two bars that stand far apart on the screen the click goes through.
    #[test]
    fn a_bar_of_a_railing_is_taken_near_and_far() {
        let (mut pos, mut tris): (Vec<Vec3>, Vec<[u32; 3]>) = (vec![], vec![]);
        for k in -40..=40 {
            let x = k as f32 * 0.12;
            let (p, t) = bar(Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, 1.0), 0.015, 0.015, Vec3::X);
            let n = pos.len() as u32;
            pos.extend(p);
            tris.extend(t.into_iter().map(|t| t.map(|i| i + n)));
        }
        let rail = Body::own(Target::new(Cat::Mesh, 7), pos, tris, 0);
        let wall = cube(Target::new(Cat::Wall, 9), Vec3::new(0.0, -20.0, 0.0), 30.0);
        for d in [4.0, 10.0, 25.0, 60.0, 150.0, 400.0] {
            let oc = ddc_render::OrbitCamera { target: Vec3::new(0.0, 0.0, 0.5), pitch: 0.0, yaw: std::f32::consts::FRAC_PI_2, distance: d, ..Default::default() };
            let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
            let on = |x: f32| cam.to_screen(Vec3::new(x, 0.0, 0.5)).unwrap();
            for list in [vec![rail.clone()], vec![rail.clone(), wall.clone()]] {
                let b = Bodies::from_list(list);
                for (k, off) in (-10..=10).flat_map(|k| [-0.7, 0.0, 0.7].map(|o| (k, o))) {
                    let got = ids(&b, &cam, on(k as f32 * 0.12) + egui::vec2(off, 0.0));
                    assert_eq!(got.first(), Some(&(Cat::Mesh, 7)), "{d} m, bar {k}, {off} px: {got:?}");
                }
            }
        }
        let oc = ddc_render::OrbitCamera { target: Vec3::new(0.0, 0.0, 0.5), pitch: 0.0, yaw: std::f32::consts::FRAC_PI_2, distance: 4.0, ..Default::default() };
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        let b = Bodies::from_list(vec![rail, wall]);
        assert_eq!(ids(&b, &cam, cam.to_screen(Vec3::new(0.06, 0.0, 0.5)).unwrap()), [(Cat::Wall, 9)], "between two bars");
    }

    /// The corner of a wall is no thin element: a pipe before it wins there too, and right beside
    /// the corner the wall is not offered.
    #[test]
    fn a_pipe_before_the_corner_of_a_wall_wins() {
        let (cam, wall) = before_a_wall();
        let corner = cam.to_screen(Vec3::new(6.0, 0.0, 4.0)).unwrap();
        let mid = cam.to_screen(Vec3::new(0.0, 0.0, 2.0)).unwrap();
        let into = egui::vec2((mid.x - corner.x).signum(), (mid.y - corner.y).signum());
        let (pos, tris) = bar(Vec3::new(5.93, 0.3, 0.5), Vec3::new(5.93, 0.3, 4.5), 0.02, 0.02, Vec3::X);
        let pipe = Body::own(Target::new(Cat::Mep, 5), pos, tris, 0);
        let b = Bodies::from_list(vec![wall.clone(), pipe]);
        for d in [2.0, 3.0] {
            assert_eq!(ids(&b, &cam, corner + into * d), [(Cat::Mep, 5), (Cat::Wall, 1)], "{d} px inside the corner");
        }
        let b = Bodies::from_list(vec![wall]);
        for out in [egui::vec2(-into.x, 0.3 * into.y), egui::vec2(0.3 * into.x, -into.y), -into] {
            assert!(ids(&b, &cam, corner + out * 3.0).is_empty(), "{out:?}");
        }
    }

    /// An element whose far part lies under the pointer behind the wall is still taken by its thin
    /// part before the wall, and given once.
    #[test]
    fn the_part_behind_the_wall_does_not_hide_the_part_before_it() {
        let (cam, wall) = before_a_wall();
        let near = pipe(5, 1.0, 0.3);
        let far = cube(Target::new(Cat::Mep, 5), Vec3::new(1.0, -3.0, 1.0), 2.0);
        let b = Bodies::from_list(vec![wall, near, far]);
        let at = cam.to_screen(Vec3::new(1.0, 0.3, 2.0)).unwrap() + egui::vec2(3.0, 0.0);
        assert_eq!(ids(&b, &cam, at), [(Cat::Mep, 5), (Cat::Wall, 1)]);
    }

    /// Of two pipes close together the one hit wins, between them the nearer on the screen; the
    /// other is next.
    #[test]
    fn of_two_pipes_the_one_under_the_pointer_wins() {
        let (cam, wall) = before_a_wall();
        // b stands nearer to the eye and some px beside a
        let b = Bodies::from_list(vec![wall, pipe(5, 1.0, 0.3), pipe(6, 1.1, 0.6)]);
        let (a, c) = (cam.to_screen(Vec3::new(1.0, 0.3, 2.0)).unwrap(), cam.to_screen(Vec3::new(1.1, 0.6, 2.0)).unwrap());
        let gap = c.x - a.x;
        assert!((2.5..4.9).contains(&gap.abs()), "{gap} px");
        assert_eq!(ids(&b, &cam, a), [(Cat::Mep, 5), (Cat::Mep, 6), (Cat::Wall, 1)]);
        assert_eq!(ids(&b, &cam, c), [(Cat::Mep, 6), (Cat::Mep, 5), (Cat::Wall, 1)]);
        assert_eq!(ids(&b, &cam, a - egui::vec2(gap.signum() * 2.0, 0.0)), [(Cat::Mep, 5), (Cat::Wall, 1)]);
    }

    /// Beside the handle of a door the door is hit: the handle is the same element, given once.
    #[test]
    fn beside_the_handle_of_a_door_the_door_is_taken_once() {
        let (cam, wall) = before_a_wall();
        let door = Target::new(Cat::Opening, 7);
        let (pos, tris) = bar(Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 1.0), 0.1, 2.0, Vec3::Z);
        let leaf = Body::own(door, pos, tris, 0);
        let (pos, tris) = bar(Vec3::new(0.8, 0.1, 1.0), Vec3::new(0.9, 0.1, 1.0), 0.02, 0.02, Vec3::Z);
        let b = Bodies::from_list(vec![wall, leaf, Body::own(door, pos, tris, 0)]);
        let at = cam.to_screen(Vec3::new(0.85, 0.1, 1.0)).unwrap();
        for y in [0.0, 3.0, 5.0] {
            assert_eq!(ids(&b, &cam, at + egui::vec2(0.0, y)), [(Cat::Opening, 7), (Cat::Wall, 1)], "{y} px");
        }
    }

    /// 100 000 rods before a floor: the pointer meets the nearest by few boxes and triangles, from
    /// near to far, and a mesh far over the budget nearer to the eye does not use it up.
    #[test]
    fn a_pointer_move_in_a_dense_scene_looks_at_little() {
        use ddc_render::glam::Mat4;
        let mesh = |pos: Vec<Vec3>, tris: Vec<[u32; 3]>| {
            SceneMesh { positions: pos.iter().map(|p| p.to_array()).collect(), triangles: tris, ..Default::default() }
        };
        let (pos, tris) = bar(Vec3::Z * -0.5, Vec3::Z * 0.5, 0.01, 0.01, Vec3::X);
        let rod = Arc::new(mesh(pos, tris));
        let inst: Vec<Inst> = (0..100_000u32)
            .map(|i| Inst { m: Mat4::from_translation(Vec3::new((i % 100) as f32, (i / 100 % 100) as f32, (i / 10_000) as f32 * 1.5)), element: i + 1 })
            .collect();
        // a sheet of 80 000 triangles above everything, with a hole around the ray
        let (mut pos, mut tris) = (vec![], vec![]);
        for i in 0..40_000u32 {
            let p = Vec3::new((i % 200) as f32 * 0.5, (i / 200) as f32 * 0.5, 20.0);
            if (p + Vec3::new(0.25, 0.25, 0.0) - Vec3::new(50.25, 50.25, 20.0)).length() < 2.5 {
                continue;
            }
            let k = pos.len() as u32;
            pos.extend([p, p + Vec3::X * 0.5, p + Vec3::new(0.5, 0.5, 0.0), p + Vec3::Y * 0.5]);
            tris.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        }
        let s = Scene::new(vec![mesh(pos, tris)]).with_instanced(vec![Instanced::new(1, rod, inst.clone())]);
        let grp = &s.instanced[0];
        let sheet = Aabb { min: Vec3::new(0.0, 0.0, 20.0), max: Vec3::new(100.0, 100.0, 20.0) };
        let mut list = vec![Body { target: Some(Target::new(Cat::Roof, 1)), src: Src::Scene(vec![0]), aabb: sheet, rank: 0, feat: None }];
        list.extend(inst.iter().enumerate().map(|(k, i)| Body {
            target: Some(Target::new(Cat::Mep, k as i64)),
            src: Src::Inst { g: 0, k },
            aabb: grp.world_bounds(i),
            rank: 0,
            feat: None,
        }));
        let b = Bodies::from_list(list);
        let ix = crate::spatial::Index::build(&s);
        let q = Query { index: Some(&ix), ..ALL };
        let oc = ddc_render::OrbitCamera { target: Vec3::new(50.25, 50.25, 13.5), pitch: 1.4, yaw: 0.3, distance: 30.0, ..Default::default() };
        let cam = Cam::new(&oc, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1600.0, 1000.0)));
        let rod_at = |x: f32, y: f32| cam.to_screen(Vec3::new(x, y, 14.0)).unwrap();
        let at = rod_at(50.0, 50.0) + egui::vec2(3.0, 0.0);
        let got = b.pointed(&s, &cam, at, &q);
        assert!(got.first().is_some_and(|h| h.target.cat == Cat::Mep), "{got:?}");
        let (mut boxes, mut tris, mut rays) = (0, 0, 0);
        let n = 200;
        let (mut exact_ms, mut all_ms) = (0.0, 0.0);
        for i in 0..n {
            let p = pos2(200.0 + 6.0 * i as f32, 150.0 + 3.5 * i as f32);
            let t0 = web_time::Instant::now();
            let hits = b.hits_px(&s, &cam, p, &q, GRID_PX);
            exact_ms += t0.elapsed().as_secs_f64() * 1e3;
            let (_, c) = b.thin_px(&s, &cam, p, &q, &hits);
            all_ms += t0.elapsed().as_secs_f64() * 1e3;
            (boxes, tris, rays) = (boxes.max(c.boxes), tris.max(c.tris), rays.max(c.rays));
        }
        let n = n as f64;
        // straight to the stream: the log of a passing test shows it too
        let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("100k pick: exact {:.4} ms, with thin {:.4} ms per move; most boxes {boxes}, triangles {tris}, rays {rays}\n", exact_ms / n, all_ms / n).as_bytes());
        assert!(boxes < 6_000 && tris < 3_000 && rays < 200, "{boxes} boxes, {tris} triangles, {rays} rays");
    }

    fn down(x: f32, y: f32) -> Ray {
        Ray {
            origin: Vec3::new(x, y, 50.0),
            dir: Vec3::NEG_Z,
        }
    }

    #[test]
    fn hits_sorted_nearest_first_rooms_last() {
        let col = Target::new(Cat::Column, 1);
        let room = Target::new(Cat::Room, 2);
        let slab = Target::new(Cat::Slab, 3);
        let b = Bodies::from_list(vec![
            cube(room, Vec3::ZERO, 3.0),
            cube(slab, Vec3::new(0.0, 0.0, -0.2), 0.2),
            cube(col, Vec3::new(0.0, 0.0, 0.0), 0.4),
        ]);
        let s = Scene::default();
        let h = b.hits(&s, &down(0.0, 0.0));
        let order: Vec<Cat> = h.iter().map(|h| h.target.cat).collect();
        assert_eq!(order, vec![Cat::Column, Cat::Slab, Cat::Room]);
        assert!((h[0].point.z - 0.4).abs() < 1e-4 && h[0].normal.z > 0.9);
        assert!(b.hits(&s, &down(10.0, 10.0)).is_empty());
    }

    #[test]
    fn occluder_hides_what_is_behind() {
        let col = Target::new(Cat::Column, 1);
        let mut b = Bodies::from_list(vec![cube(col, Vec3::ZERO, 0.4)]);
        let mut occ = cube(col, Vec3::new(0.0, 0.0, 2.0), 1.0);
        occ.target = None;
        b.list.push(occ);
        assert!(b.hits(&Scene::default(), &down(0.0, 0.0)).is_empty());
    }

    #[test]
    fn body_of_another_level_is_found_only_when_nothing_pickable_is_in_front() {
        let col = Target::new(Cat::Column, 1);
        let mut b = Bodies::from_list(vec![cube(col, Vec3::ZERO, 0.4)]);
        let mut other = cube(col, Vec3::new(5.0, 0.0, 2.0), 1.0);
        other.target = None;
        b.list.push(other);
        let s = Scene::default();
        let q = ALL;
        let p = b.other_level_point(&s, &down(5.0, 0.0), &q).expect("point on the other level");
        assert!((p.0.z - 3.0).abs() < 1e-4 && !p.1, "{p:?}");
        assert!(b.other_level_point(&s, &down(0.0, 0.0), &q).is_none());
    }

    /// Walls and floors of the other levels share one number: the view hides one kind of them.
    #[test]
    fn a_hidden_kind_of_another_level_leaves_the_others_to_the_pointer() {
        use crate::view3d::scene::cat_index;
        let ed = Editor::new_in_memory().unwrap();
        let at = |z: f32| ddc_render::SceneMesh {
            element: crate::scene_ids::OTHER_LEVEL,
            tag: 0,
            positions: vec![[-1.0, -1.0, z], [1.0, -1.0, z], [1.0, 1.0, z], [-1.0, 1.0, z]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let (wall, floor) = (cat_index("wall"), cat_index("floor"));
        // the wall at 3 m, the floor at 1 m, whichever of them comes first
        for (zs, cats) in [([3.0, 1.0], vec![wall, floor]), ([1.0, 3.0], vec![floor, wall])] {
            let sc = Scene::new(zs.map(at).to_vec()).with_cats(cats);
            let mut b = Bodies::build(&ed, &sc);
            let mut z = |off: Option<u8>| {
                let mut cov = [1.0; 16];
                if let Some(c) = off {
                    cov[usize::from(c)] = 0.0;
                }
                b.set_unseen(&sc, &cov, &|_| false);
                b.other_level_point(&sc, &down(0.0, 0.0), &ALL).map(|p| p.0.z)
            };
            assert_eq!([z(None), z(Some(wall)), z(Some(floor))], [Some(3.0), Some(1.0), Some(3.0)]);
        }
    }

    /// A pending AI draft puts translucent shells over the model (`ai::preview::apply`): they must
    /// neither hide the wall under them nor turn the click into a level switch.
    #[test]
    fn ai_draft_shells_do_not_block_the_pick() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall = Target::from_sel(Sel::Wall(ed.walls[0].id)).unwrap();
        let (sc, ts) = super::super::scene3d::compose(&mut ed);
        let lv = ed.level;
        // a draft roof 1 m above the wall top, wider than the wall
        let roof = crate::ai::preview::PreviewMesh {
            kind: ddc_model::RowKind::Created,
            level: lv,
            positions: vec![[-1.0, -2.0, 4.0], [5.0, -2.0, 4.0], [5.0, 2.0, 4.0], [-1.0, 2.0, 4.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let set = crate::ai::preview::PreviewSet { meshes: vec![roof], ..Default::default() };
        crate::ai::preview::publish(Some(Arc::new(set)), false);
        let mut meshes = sc.meshes.clone();
        crate::ai::preview::apply(&ed, &mut meshes);
        crate::ai::preview::publish(None, false);
        assert!(meshes.iter().any(|m| m.element == AI_PREVIEW), "the draft shell is in the scene");
        let sc = Scene::shared(meshes);
        let b = Bodies::build_with(&ed, &sc, &ts);
        let r = Ray { origin: Vec3::new(2.0, 0.0, 20.0), dir: -Vec3::Z };
        assert_eq!(b.hits(&sc, &r).first().map(|h| h.target), Some(wall), "the wall under the draft roof");
        assert!(b.other_level_point(&sc, &r, &ALL).is_none(), "a click on the draft is no level switch");
        let beside = Ray { origin: Vec3::new(2.0, 1.5, 20.0), dir: -Vec3::Z };
        assert!(b.other_level_point(&sc, &beside, &ALL).is_none());
    }

    /// "Show the build" packs the scene numbers while it plays: the pick maps them back.
    #[test]
    fn a_playing_show_keeps_the_pick_on_the_right_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 3.0), (4.0, 3.0))]);
        let (sc, ts) = super::super::scene3d::compose(&mut ed);
        let map = crate::reveal::pack_map(&sc);
        let mut meshes = sc.meshes.clone();
        crate::reveal::repack(&mut meshes, &map);
        let packed = Scene::shared(meshes);
        crate::reveal::set_unpack(Some(&map));
        let b = Bodies::build_with(&ed, &packed, &ts);
        crate::reveal::set_unpack(None);
        let wall = |i: usize| Target::from_sel(Sel::Wall(ed.walls[i].id));
        let at = |y: f32| Ray { origin: Vec3::new(2.0, y, 20.0), dir: -Vec3::Z };
        assert_eq!(b.hits(&packed, &at(0.0)).first().map(|h| h.target), wall(0));
        assert_eq!(b.hits(&packed, &at(3.0)).first().map(|h| h.target), wall(1));
    }

    #[test]
    fn a_section_fill_snaps_to_its_corners_not_to_its_triangles() {
        // an L-shaped fill made of two rectangles, two triangles each
        let pts = [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [0.0, 1.0], [0.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]];
        let cap = ddc_render::SceneMesh {
            element: 1,
            tag: ddc_render::style::cap_tag([9, 9, 9]),
            positions: pts.iter().map(|p: &[f32; 2]| [p[0], p[1], 1.0]).collect(),
            triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
        };
        let scene = Scene::new(vec![cap]);
        let mut aabb = Aabb::EMPTY;
        scene.meshes[0].positions.iter().for_each(|p| aabb.grow(Vec3::from(*p)));
        let body = Body { target: None, src: Src::Scene(vec![0]), aabb, rank: 0, feat: None };
        let mut b = Bodies::from_list(vec![body]);
        let f = b.feature(0, &scene);
        assert_eq!((f.verts.len(), f.edges.len()), (6, 6), "{:?}", f.edges);
        for c in [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]] {
            let c = Vec3::new(c[0], c[1], 1.0);
            assert!(f.verts.iter().any(|v| v.distance(c) < 1e-4), "{c} is missing");
        }
    }

    #[test]
    fn feature_edges_of_box_skip_diagonals() {
        let (pos, tris) = bar(Vec3::ZERO, Vec3::Z, 1.0, 1.0, Vec3::X);
        let tris: Vec<[Vec3; 3]> = tris.iter().map(|t| t.map(|i| pos[i as usize])).collect();
        let f = feature_edges(&tris);
        assert_eq!(f.edges.len(), 12, "a box has 12 edges");
        assert_eq!(f.verts.len(), 8);
    }

    #[test]
    fn window_and_crossing_box() {
        let a = Target::new(Cat::Column, 1);
        let b = Bodies::from_list(vec![cube(a, Vec3::ZERO, 1.0)]);
        let mut c = ddc_render::OrbitCamera::default();
        c.target = Vec3::new(0.0, 0.0, 0.5);
        let cam = Cam::new(
            &c,
            Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)),
        );
        let s = Scene::default();
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
        assert_eq!(b.in_box(&s, &cam, all, false), vec![a]);
        let mid = cam.to_screen(Vec3::new(0.0, 0.0, 0.5)).unwrap();
        let small = Rect::from_center_size(mid, egui::vec2(4.0, 4.0));
        assert!(
            b.in_box(&s, &cam, small, false).is_empty(),
            "window needs all inside"
        );
        assert_eq!(b.in_box(&s, &cam, small, true), vec![a], "crossing touches");
    }

    #[test]
    fn section_box_clips_hits_and_box_select() {
        let near = Target::new(Cat::Column, 1);
        let far = Target::new(Cat::Slab, 2);
        let b = Bodies::from_list(vec![
            cube(near, Vec3::new(0.0, 0.0, 5.0), 1.0),
            cube(far, Vec3::ZERO, 1.0),
        ]);
        let s = Scene::default();
        assert_eq!(b.hits(&s, &down(0.0, 0.0))[0].target, near);
        // the section clips the upper column: under the cursor is the slab inside the box
        let clip = Aabb {
            min: Vec3::splat(-2.0),
            max: Vec3::splat(2.0),
        };
        let q = Query {
            index: None,
            clip: Some(clip).into(),
            full: false,
        };
        let h = b.hits_in(&s, &down(0.0, 0.0), &q);
        assert_eq!(h.iter().map(|h| h.target).collect::<Vec<_>>(), vec![far]);
        let cam = Cam::from_matrix(
            ddc_render::glam::Mat4::orthographic_rh(-20.0, 20.0, -20.0, 20.0, 0.1, 100.0)
                * ddc_render::glam::Mat4::look_at_rh(
                    Vec3::new(0.0, 0.0, 50.0),
                    Vec3::ZERO,
                    Vec3::Y,
                ),
            Vec3::new(0.0, 0.0, 50.0),
            Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 800.0)),
        );
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 800.0));
        assert_eq!(b.in_box_in(&s, &cam, all, true, &ALL).len(), 2);
        assert_eq!(b.in_box_in(&s, &cam, all, true, &q), vec![far]);
    }

    #[test]
    fn a_window_inside_a_cut_takes_what_the_cut_crosses() {
        // a wall 6 m along X, the section box keeps its first two metres
        let wall = Target::new(Cat::Column, 1);
        let gone = Target::new(Cat::Column, 2);
        let b = Bodies::from_list(vec![
            cube(wall, Vec3::new(3.0, 0.0, 0.0), 6.0),
            cube(gone, Vec3::new(20.0, 0.0, 0.0), 1.0),
        ]);
        let s = Scene::default();
        let q = Query {
            clip: Some(Aabb {
                min: Vec3::splat(-8.0),
                max: Vec3::new(2.0, 8.0, 8.0),
            })
            .into(),
            ..ALL
        };
        let cam = Cam::from_matrix(
            ddc_render::glam::Mat4::orthographic_rh(-40.0, 40.0, -40.0, 40.0, 0.1, 100.0)
                * ddc_render::glam::Mat4::look_at_rh(Vec3::new(0.0, 0.0, 50.0), Vec3::ZERO, Vec3::Y),
            Vec3::new(0.0, 0.0, 50.0),
            Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 800.0)),
        );
        // 10 px per metre from the centre: the window ends at x = 4 m, past the cut
        let window = Rect::from_min_max(pos2(300.0, 200.0), pos2(440.0, 600.0));
        assert_eq!(b.in_box_in(&s, &cam, window, false, &q), vec![wall]);
        // wholly beyond the cut: not picked by crossing either
        let beyond = Rect::from_min_max(pos2(430.0, 200.0), pos2(800.0, 600.0));
        assert!(b.in_box_in(&s, &cam, beyond, true, &q).is_empty());
    }

    #[test]
    fn crossing_box_skips_rooms_and_feature_falls_back_for_huge_bodies() {
        let room = Target::new(Cat::Room, 1);
        let b = Bodies::from_list(vec![cube(room, Vec3::ZERO, 1.0)]);
        let mut c = ddc_render::OrbitCamera::default();
        c.target = Vec3::new(0.0, 0.0, 0.5);
        let cam = Cam::new(
            &c,
            Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(800.0, 600.0)),
        );
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
        let s = Scene::default();
        assert!(
            b.in_box(&s, &cam, all, true).is_empty(),
            "crossing does not grab rooms"
        );
        assert_eq!(b.in_box(&s, &cam, all, false), vec![room]);
        let f = box_edges(&Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        });
        assert_eq!((f.edges.len(), f.verts.len()), (12, 8));
    }

    #[test]
    fn a_full_query_finds_bodies_of_a_big_scene_without_an_index() {
        use ddc_render::SceneMesh;
        let n = crate::spatial::BIG_SCENE;
        let tri = |i: usize| SceneMesh {
            element: crate::scene_ids::EXT_BASE + i as u32,
            tag: 0,
            positions: vec![
                [i as f32, -1.0, 0.0],
                [i as f32 + 1.0, -1.0, 0.0],
                [i as f32, 1.0, 0.0],
            ],
            triangles: vec![[0, 1, 2]],
        };
        let s = Scene::new((0..n).map(tri).collect());
        let ts: Vec<Target> = (0..n as i64).map(|i| Target::new(Cat::Column, i)).collect();
        let ed = Editor::new_in_memory().unwrap();
        let b = Bodies::build_with(&ed, &s, &ts);
        let r = down(5.2, 0.0);
        assert!(
            b.hits_in(&s, &r, &ALL).is_empty(),
            "the frame path does not scan a big scene"
        );
        let full = Query { full: true, ..ALL };
        let hits = b.hits_in(&s, &r, &full);
        assert_eq!(
            hits.first().map(|h| h.target),
            Some(Target::new(Cat::Column, 5))
        );
    }

    /// A wall with a window drawn by a family; the opening and its component.
    pub(crate) fn family_window(def: &str) -> (Editor, i64, i64) {
        use ddc_model::{LayerSpec, Swing, WallSpec};
        let mut ed = Editor::new_in_memory().unwrap();
        let wall_type = ed.model.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
        let level = ed.level;
        let w = ed
            .model
            .add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .unwrap();
        let f = ed.model.load_family(def).unwrap();
        let t = ed.model.comp_types(f).unwrap()[0].0;
        let (o, c) = ed.model.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        ed.reload().unwrap();
        (ed, o, c)
    }

    #[test]
    fn a_family_in_an_opening_is_drawn_alone_and_picked_as_the_opening() {
        use crate::editor::Sel;
        use ddc_geom::component::gen::{window, WindowKind};
        // the second family is a frame around nothing
        let bare = "family Bare\ncategory window\nhost wall\nparam Width length type 1m\nparam Height length type 1m\n\
            param Sill length type 0.9m\ntype \"1000 x 1000\" Width=1000mm\nextrude Frame frame(-Width / 2, 0, Width / 2, Height, 60mm) z(-40mm, 40mm) dir(y)\n";
        for def in [window(WindowKind::Fixed), bare.to_string()] {
            let (mut ed, o, c) = family_window(&def);
            let pane = |ed: &Editor, sc: &Scene| sc.meshes.iter().filter(|m| ed.sel_of_element(m.element) == Some(Sel::Opening(o))).count();
            let drawn = ed.scene_drawn();
            assert_eq!(pane(&ed, &drawn), 0, "the opening draws nothing of its own");
            let with = ed.scene();
            assert_eq!(pane(&ed, &with), 1, "a pane where no component is drawn");
            let sc = crate::mep3d::scene(&mut ed);
            assert_eq!(pane(&ed, &sc), 0);
            let own = ed.element_range(Sel::Comp(c)).unwrap();
            assert!(sc.instanced.iter().flat_map(|g| g.inst.iter()).any(|i| i.element == own.0), "the family is drawn");
            assert_eq!(ed.element_range(Sel::Opening(o)), Some(own), "the highlight of the opening is its family");
            let b = Bodies::build(&ed, &sc);
            let (w, h): (f64, f64) =
                ed.model.sql().query_row("SELECT width, height FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            for (x, z) in [(0.0, h / 2.0), (w / 2.0 - 0.02, h / 2.0), (0.0, 0.02)] {
                let r = Ray { origin: Vec3::new(3.0 + x as f32, -5.0, (0.9 + z) as f32), dir: Vec3::Y };
                assert_eq!(b.hits(&sc, &r).first().map(|h| h.target), Some(Target::new(Cat::Opening, o)), "at {x} {z}");
            }
            assert!(b.of(Target::new(Cat::Comp, c)).is_none(), "one element, not two");
            // hidden with its opening
            let mut vis = crate::isolate::Vis::default();
            vis.hidden.insert(Sel::Opening(o));
            assert!(!vis.visible(&ed, Sel::Comp(c)));
        }
    }

    #[test]
    fn hits_through_index_match_brute_force() {
        use ddc_render::SceneMesh;
        let mesh = |e: u32, o: Vec3| {
            let (pos, tris) = bar(o, o + Vec3::Z, 1.0, 1.0, Vec3::X);
            SceneMesh {
                element: e,
                tag: 0,
                positions: pos.iter().map(|p| p.to_array()).collect(),
                triangles: tris,
            }
        };
        let base = crate::scene_ids::EXT_BASE;
        let s = Scene::new(
            (0..50)
                .map(|i| mesh(base + i, Vec3::new(i as f32 * 3.0, 0.0, 0.0)))
                .collect(),
        );
        let ts: Vec<Target> = (0..50).map(|i| Target::new(Cat::Column, i)).collect();
        let ed = Editor::new_in_memory().unwrap();
        let b = Bodies::build_with(&ed, &s, &ts);
        let ix = crate::spatial::Index::build(&s);
        let q = Query {
            index: Some(&ix),
            clip: Default::default(),
            full: false,
        };
        for x in [0.0, 9.0, 30.0, 200.0] {
            let r = down(x, 0.0);
            let a: Vec<_> = b.hits(&s, &r).iter().map(|h| (h.body, h.t)).collect();
            let c: Vec<_> = b
                .hits_in(&s, &r, &q)
                .iter()
                .map(|h| (h.body, h.t))
                .collect();
            assert_eq!(a, c, "x = {x}");
            assert_eq!(a.len(), usize::from(x < 150.0 && (x % 3.0) < 0.6));
        }
    }

    /// Ray from outside onto the first triangle of the element's body.
    fn ray_at_first_tri(b: &Bodies, scene: &Scene, t: Target) -> Ray {
        let body = &b.list[b.of(t).expect("body of the element")];
        let mut tri = None;
        body.for_tris(scene, |x| {
            tri.get_or_insert(x);
        });
        let [a, bb, c] = tri.expect("body has triangles");
        let n = (bb - a).cross(c - a).normalize();
        let ctr = (a + bb + c) / 3.0;
        Ray {
            origin: ctr + n * 0.5,
            dir: -n,
        }
    }

    #[test]
    fn pick3d_stair_hits_flight() {
        let fx = crate::geom_props::tests::fixture();
        let s = Scene::default();
        let b = Bodies::build(&fx.ed, &s);
        let t = Target::new(Cat::Stair, fx.ids["stair"]);
        let r = ray_at_first_tri(&b, &s, t);
        assert_eq!(b.hits(&s, &r).first().map(|h| h.target), Some(t));
        assert_eq!(t.grip_kind(), Some(crate::grips::Kind::Stair));
        assert_eq!(Target::from_grip_kind(crate::grips::Kind::Stair, t.id), Some(t));
    }

    #[test]
    fn pick3d_railing_hits_rail() {
        let fx = crate::geom_props::tests::fixture();
        let s = Scene::default();
        let b = Bodies::build(&fx.ed, &s);
        let t = Target::new(Cat::Railing, fx.ids["railing"]);
        let r = ray_at_first_tri(&b, &s, t);
        assert_eq!(b.hits(&s, &r).first().map(|h| h.target), Some(t));
        assert_eq!(t.grip_kind(), Some(crate::grips::Kind::Railing));
    }

    #[test]
    fn sel_round_trip() {
        for s in [
            Sel::Wall(3),
            Sel::Opening(4),
            Sel::Panel(5, 2),
            Sel::Slab(6),
            Sel::Room(7),
            Sel::Mep(8),
            Sel::Comp(9),
            Sel::Body(BodyKind::Column, 1),
            Sel::Body(BodyKind::Mesh, 2),
            Sel::Ext(crate::editor::structx::ROOF_CODE, 3),
        ] {
            assert_eq!(Target::from_sel(s).and_then(|t| t.sel()), Some(s));
        }
        let roof = Sel::Ext(crate::editor::structx::ROOF_CODE, 1);
        assert_eq!(Target::new(Cat::Roof, 1).sel(), Some(roof));
        assert_eq!(Target::from_sel(roof), Some(Target::new(Cat::Roof, 1)));
        assert_eq!(
            Target::new(Cat::Beam, 9).grip_kind(),
            Some(crate::grips::Kind::Beam)
        );
    }
}
