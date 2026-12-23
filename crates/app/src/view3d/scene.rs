// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The 3D view scene on top of the base one (built by `prepare_3d`): the same `Arc` meshes (GPU chunks and
//! the picking index recognise them), minus elements hidden by the open saved view, plus
//! section-box cut fills in the material colour. Category visibility and transparency are
//! not handled here: they use the mesh category index (`Scene::cats`) and the coverage table in the frame uniform.
//! Fills are cached per face plane and body, so a moved face alone is recomputed; heavy computation
//! goes to a cancellable background thread (without threads: a slice of every frame) and the last
//! result, moved onto the plane, stays meanwhile.

use super::{cutlines, sel_category, Nav, CATS};
use crate::editor::{Editor, Sel};
use crate::shell::EditorApp;
use crate::ui_kit::Tokens;
use crate::RenderState;
use ddc_render::caps::{self, Budget, Plane};
use ddc_render::cutlines::CutLine;
use ddc_render::glam::Vec3;
use ddc_render::renderer::with_cat;
use ddc_render::scene::mesh_box;
use ddc_render::style::cap_tag;
#[cfg(feature = "gui")]
use ddc_render::Renderer;
use ddc_render::{Aabb, Clip, HalfSpace, Inst, Instanced, Scene, SceneMesh, VisualStyle};
use ddc_render::{TAG_DOOR, TAG_GLASS, TAG_MULLION, TAG_PANEL, TAG_SLAB, TAG_WINDOW};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use web_time::{Duration, Instant};

/// Fill computation budget on the UI thread, ms; anything longer goes to a background thread.
const LIVE_BUDGET_MS: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CapsKey {
    /// The section box, infinite without one; then its turn and the plane at any angle, as bits.
    b: [f32; 6],
    turn: u32,
    plane: Option<[u32; 4]>,
    gen: u64,
    poche: [[u8; 3]; 7],
}

/// Fills with a source index (a base-scene mesh or `meshes.len()` + group).
type Caps = Vec<(usize, Arc<SceneMesh>)>;

/// A body to cut: a base-scene mesh, or placement `inst` of the group `src - meshes.len()`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct Item {
    src: u32,
    inst: u32,
}

const NO_INST: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Work {
    item: Item,
    plane: Plane,
    tag: u32,
    /// The widest gap of a contour that is closed.
    gap: f64,
}

/// Faces of the cut: six of the box, then the plane at any angle.
const FACES: usize = 7;

impl CapsKey {
    fn of(cut: &Clip, gen: u64, poche: [[u8; 3]; 7]) -> Self {
        let b = cut.bx.map_or(
            [
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
            ],
            |b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z],
        );
        CapsKey {
            b,
            turn: cut.turn.to_bits(),
            plane: cut
                .plane
                .map(|p| [p.n.x, p.n.y, p.n.z, p.d].map(f32::to_bits)),
            gen,
            poche,
        }
    }

    fn cut(&self) -> Clip {
        let b = &self.b;
        Clip {
            bx: b[0].is_finite().then(|| Aabb {
                min: Vec3::new(b[0], b[1], b[2]),
                max: Vec3::new(b[3], b[4], b[5]),
            }),
            turn: f32::from_bits(self.turn),
            plane: self.plane.map(|p| {
                let p = p.map(f32::from_bits);
                HalfSpace {
                    n: Vec3::new(p[0], p[1], p[2]),
                    d: p[3],
                }
            }),
        }
    }

    /// Where the cut stands, without what it is painted with.
    fn place(&self) -> ([u32; 6], u32, Option<[u32; 4]>) {
        (self.b.map(f32::to_bits), self.turn, self.plane)
    }

    /// The half-space behind each face.
    fn half_spaces(&self) -> [Option<HalfSpace>; FACES] {
        let cut = self.cut();
        let mut all = cut.half_spaces();
        let mut out = [None; FACES];
        if cut.bx.is_some() {
            for o in out.iter_mut().take(6) {
                *o = all.next();
            }
        }
        out[6] = all.next();
        out
    }
}

/// Result for one body and plane. A failed computation is not the same as nothing to fill.
enum Cut {
    Fill(Arc<SceneMesh>),
    /// Part of the section is open: what closes is filled.
    Open(Option<Arc<SceneMesh>>),
    Nothing,
    Failed,
}

/// Fills of one plane.
struct Face {
    plane: Plane,
    /// Ordered: placing the fills needs no sort.
    done: BTreeMap<Item, Cut>,
}

/// Bodies still to cut for one box, kept between frames: the scene is scanned once per box.
struct Pending {
    key: CapsKey,
    planes: [Option<Plane>; FACES],
    work: Vec<Work>,
    at: usize,
}

/// One face of the cut: what is shown, and the newer position being computed.
#[derive(Default)]
struct Slot {
    shown: Option<Face>,
    next: Option<Face>,
}

type Done = Vec<(Work, Cut)>;

struct Job {
    key: CapsKey,
    work: Vec<Work>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Option<(Done, f32)>>,
    #[cfg(test)]
    thread: Option<std::thread::JoinHandle<Option<()>>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // new box or new scene: the previous computation is no longer needed
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Deco {
    /// Base scene (without fills and view-hidden elements).
    base: Option<Scene>,
    /// Category indices of the base scene: meshes, then instance groups.
    base_cats: Vec<u8>,
    /// Build number of the base scene.
    gen: u64,
    /// Build number of the scene handed to the viewport (a different one means the base was rebuilt).
    pub(crate) out_fp: Option<u64>,
    out_key: Option<(u64, u64, u64, bool)>,
    /// Bounds of the base scene.
    pub base_bounds: Option<Aabb>,
    /// Duration of the last fill computation, ms.
    pub cost_ms: f32,
    /// Tests: the UI-thread share of the fill computation.
    #[cfg(test)]
    pub(crate) test_budget_ms: Option<f32>,
    poche: Option<[[u8; 3]; 7]>,
    colors: HashMap<(u32, u32), [u8; 3]>,
    pub(crate) paint: Paint,
    slots: [Slot; FACES],
    /// The box whose fills are complete.
    complete: Option<CapsKey>,
    /// Fills handed to the view and the box they were placed for.
    caps: Caps,
    placed: Option<CapsKey>,
    dirty: bool,
    caps_rev: u64,
    job: Option<Job>,
    /// No thread could be started: the work is sliced over frames from then on.
    sliced: bool,
    /// Bodies are left for the next frames.
    slicing: bool,
    /// The box of the last step, whether a held pointer is moving it, and whether its last
    /// move came from that drag (old fills then ride on their faces; after a jump they are
    /// left out).
    box_at: Option<([u32; 6], u32, Option<[u32; 4]>)>,
    dragging: bool,
    follow: bool,
    pending: Option<Pending>,
    /// The body being cut across frames.
    partial: Option<(Work, Arc<SceneMesh>, caps::CapCut)>,
    /// Elements not filled, as of the last placing.
    unfilled_els: Vec<u32>,
    /// Fills cut by the box itself: (source fill, box) to (source kept alive, result).
    clipped: HashMap<(usize, [u32; 11]), (Arc<SceneMesh>, Option<Arc<SceneMesh>>)>,
    /// Material colours in use: a change of them colours the fills anew.
    gfx: Option<Arc<crate::view_gfx_ui::GfxLayer>>,
    /// Bodies cut so far.
    pub(crate) cuts: usize,
    /// Contours and hatch of the placed fills, and how often they were gathered.
    pub(crate) lines: cutlines::Lines,
    pub(crate) line_cache: cutlines::Cache,
    pub(crate) line_builds: usize,
    /// The shown fills are not yet those of the box (a computation is running).
    pub caps_stale: bool,
    /// Woken by a finished background fill, so the view does not poll while it runs.
    pub(crate) wake: Option<egui::Context>,
}

impl Deco {
    /// A background fill computation is running (the viewport keeps repainting to pick up the result).
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.slicing
    }

    /// The view draws the fills also while newer ones are computed.
    pub(crate) fn caps_hidden(&self) -> bool {
        false
    }

    /// Elements cut by the box whose section could not be filled, wholly or in part.
    pub(crate) fn unfilled(&self) -> Vec<u32> {
        self.placed
            .map_or_else(Vec::new, |_| self.unfilled_els.clone())
    }

    /// Tests: waits for the background computation.
    #[cfg(test)]
    pub(crate) fn join_job(&mut self) {
        if let Some(h) = self.job.as_mut().and_then(|j| j.thread.take()) {
            let _ = h.join();
        }
    }

    fn forget_fills(&mut self) {
        self.job = None;
        self.slicing = false;
        self.slots = Default::default();
        self.complete = None;
        self.pending = None;
        self.partial = None;
        self.clipped.clear();
        self.unfilled_els.clear();
        self.lines.clear();
        self.line_cache.clear();
        self.placed = None;
        self.caps.clear();
        self.caps_rev += 1;
    }
}

pub(crate) fn fp(s: &Scene) -> u64 {
    s.serial()
}

fn rgb(c: egui::Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// Category index for a vertex tag (1… by `CATS`; 0 — outside the rules).
pub fn cat_index(cat: &str) -> u8 {
    CATS.iter()
        .position(|c| *c == cat)
        .map_or(0, |i| i as u8 + 1)
}

/// Name of the category number `i` in the view's rules; None outside them.
pub fn cat_name(i: u8) -> Option<&'static str> {
    match i {
        super::focus::CAT_EQUIPMENT | super::focus::CAT_SMALL => Some("other"),
        _ => CATS.get(usize::from(i).checked_sub(1)?).copied(),
    }
}

/// Category number of a scene body: the one its maker put into the tag, else by element and tag.
/// On another level a colour alone does not make a service: painted walls and door hardware have
/// one too, and the runs carry their number.
fn cat_no(ed: &Editor, element: u32, tag: u32) -> u8 {
    let own = (tag & ddc_render::renderer::CAT_MASK) >> 24;
    if own != 0 && tag & 0x8000_0000 == 0 {
        return own as u8;
    }
    let lost = element == crate::editor::levels::OTHER_LEVEL && tag & 0xC000_0000 == 0x4000_0000;
    cat_index(if lost { "other" } else { element_category(ed, element, tag) })
}

/// Mesh category: from the pick element, otherwise from the tag (other levels, networks).
pub fn mesh_category(ed: &Editor, m: &SceneMesh) -> &'static str {
    element_category(ed, m.element, m.tag)
}

fn element_category(ed: &Editor, element: u32, tag: u32) -> &'static str {
    use crate::scene_ids::{range_of, EXT_BASE, EXT_END};
    // some 3D providers (roofs, columns, structure, edges) and terrain are not "walls" by tag
    if (EXT_BASE..=EXT_END).contains(&element) || range_of(element) == Some("topo") {
        return "other";
    }
    if let Some(s) = ed.sel_of_element(element) {
        return sel_category(ed, s);
    }
    tag_category(tag)
}

pub fn tag_category(tag: u32) -> &'static str {
    let t = ddc_render::style::base_tag(tag);
    if t & 0x8000_0000 != 0 {
        "other"
    } else if t & 0x4000_0000 != 0 {
        "mep"
    } else {
        match t {
            TAG_DOOR => "door",
            TAG_WINDOW => "window",
            TAG_GLASS | TAG_MULLION | TAG_PANEL => "curtain",
            TAG_SLAB => "floor",
            _ => "wall",
        }
    }
}

/// Scene category indices: meshes, then instance groups (by first placement).
pub fn categories(ed: &Editor, s: &Scene) -> Vec<u8> {
    let meshes = s.meshes.iter().map(|m| cat_no(ed, m.element, m.tag));
    let groups = s.instanced.iter().map(|g| {
        let e = g.inst.first().map_or(u32::MAX, |i| i.element);
        cat_no(ed, e, g.proto.tag)
    });
    meshes.chain(groups).collect()
}

/// Fill index (`Tokens::mat`, then 6 — the generic fill): the main layer is the first
/// load-bearing one (not insulation and not glass finish) in layer order.
fn mat_index(materials: &[String]) -> usize {
    let cls: Vec<usize> = materials
        .iter()
        .map(|m| crate::section_view::mat_class(m))
        .collect();
    cls.iter()
        .copied()
        .find(|c| *c != 2 && *c != 5)
        .or_else(|| cls.first().copied())
        .unwrap_or(6)
}

/// Fill materials prepared once: one model query per wall or slab type, not per cut element.
#[derive(Default)]
pub(crate) struct Paint {
    gfx: Option<Arc<crate::view_gfx_ui::GfxLayer>>,
    wall_type: Option<HashMap<i64, i64>>,
    slab_type: Option<HashMap<i64, i64>>,
    by_wall_type: HashMap<i64, Vec<String>>,
    by_slab_type: HashMap<i64, Vec<String>>,
    /// Wall list entries read and model queries made (the work of the colour step).
    pub(crate) listed: usize,
    /// Hatch of the material of each filled body, by (element, fill tag).
    pub(crate) kinds: HashMap<(u32, u32), String>,
    pub(crate) queries: usize,
}

impl Paint {
    /// Layer materials of a wall, in layer order.
    fn wall(&mut self, ed: &Editor, id: i64) -> Vec<String> {
        let listed = &mut self.listed;
        let types = self.wall_type.get_or_insert_with(|| {
            *listed += ed.walls.len();
            ed.walls.iter().map(|w| (w.id, w.wall_type)).collect()
        });
        let Some(&t) = types.get(&id) else {
            return vec![];
        };
        let queries = &mut self.queries;
        self.by_wall_type
            .entry(t)
            .or_insert_with(|| {
                *queries += 1;
                ed.model.wall_type_materials(t).unwrap_or_default()
            })
            .clone()
    }

    fn slab(&mut self, ed: &Editor, id: i64) -> Vec<String> {
        let queries = &mut self.queries;
        let types = self.slab_type.get_or_insert_with(|| {
            *queries += 1;
            ed.model
                .slab_type_ids()
                .map(|v| v.into_iter().collect())
                .unwrap_or_default()
        });
        let Some(&t) = types.get(&id) else {
            return vec![];
        };
        self.by_slab_type
            .entry(t)
            .or_insert_with(|| {
                *queries += 1;
                ed.model.slab_type_materials(t).unwrap_or_default()
            })
            .clone()
    }

    /// The colour of a cut of `material`, as in the 2D sections.
    fn of_material(
        &mut self,
        ed: &Editor,
        element: u32,
        material: &str,
        poche: &[[u8; 3]; 7],
    ) -> [u8; 3] {
        let gfx = self
            .gfx
            .get_or_insert_with(|| crate::view_gfx_ui::layer(ed, ddc_model::ViewKey::ThreeD));
        let colour = gfx
            .mat_color(material)
            .or_else(|| crate::mep3d::cut_fill(material))
            .map_or_else(
                || poche[crate::section_view::mat_class(material).min(6)],
                rgb,
            );
        // a coarse view has no hatch, as in 2D
        if !gfx.coarse() {
            self.kinds.insert(
                (element, cap_tag(colour)),
                gfx.mat_hatch(material).to_string(),
            );
        }
        colour
    }

    /// Section fill colour of one body of an element (sRGB): its wall layer's material, its own
    /// colour, or the element's main material.
    fn color(&mut self, ed: &Editor, element: u32, tag: u32, poche: &[[u8; 3]; 7]) -> [u8; 3] {
        let base = ddc_render::style::base_tag(tag);
        if base == TAG_GLASS {
            return poche[3];
        }
        let own = (base & 0xC000_0000 == ddc_render::scene::TAG_RGB)
            .then(|| [(base >> 16) as u8, (base >> 8) as u8, base as u8]);
        let sel = ed.sel_of_element(element);
        let (materials, layer) = match sel {
            Some(Sel::Wall(id)) => {
                let ms = self.wall(ed, id);
                // the tag of a layer is its number, or the finish colour of its material
                let layer = match own {
                    Some(c) => ms
                        .iter()
                        .position(|m| crate::editor::opening_fill::finish_rgb(m) == Some(c)),
                    None => (base < ms.len() as u32).then_some(base as usize),
                };
                (ms, layer)
            }
            Some(Sel::Slab(id)) => (self.slab(ed, id), None),
            _ => (vec![], None),
        };
        if let Some(m) = layer.and_then(|l| materials.get(l)) {
            return self.of_material(ed, element, m, poche);
        }
        if let Some(c) = own {
            return c;
        }
        // no layer of its own: the whole element is its main material
        if let Some(m) = materials
            .iter()
            .find(|m| crate::section_view::mat_class(m) == mat_index(&materials))
        {
            return self.of_material(ed, element, m, poche);
        }
        let i = match sel {
            Some(Sel::Wall(_)) | Some(Sel::Slab(_)) => mat_index(&materials),
            Some(Sel::Opening(_)) => 4,
            Some(Sel::Curtain(_)) | Some(Sel::Panel(..)) => 3,
            _ => match base {
                TAG_DOOR => 4,
                TAG_WINDOW | TAG_MULLION | TAG_PANEL => 3,
                _ => 6,
            },
        };
        poche[i.min(6)]
    }
}

/// Meshes without fill: lines, datums, see-through shells and rooms.
fn cappable(m: &SceneMesh) -> bool {
    let t = m.tag;
    t & 0x8000_0000 == 0 && !ddc_render::scene::is_datum(t) && t & 0x2000_0000 == 0
}

/// Scene for the viewport: base meshes as the same `Arc`s (no copies), except those hidden by the view;
/// fills carry the category of their source; instances are the same list if nothing is
/// hidden.
pub fn build(
    base: &Scene,
    cats: &[u8],
    hidden: &dyn Fn(u32) -> bool,
    caps: &[(usize, Arc<SceneMesh>)],
) -> Scene {
    let n = base.meshes.len();
    let cat = |i: usize| cats.get(i).copied().unwrap_or(0);
    let mut meshes = Vec::with_capacity(n + caps.len());
    let mut boxes = Vec::with_capacity(n + caps.len());
    let mut out_cats = Vec::with_capacity(n + caps.len() + base.instanced.len());
    for (i, (m, b)) in base.meshes.iter().zip(base.boxes()).enumerate() {
        if hidden(m.element) {
            continue;
        }
        meshes.push(Arc::clone(m));
        boxes.push(*b);
        out_cats.push(cat(i));
    }
    for (src, c) in caps {
        if hidden(c.element) {
            continue;
        }
        meshes.push(Arc::clone(c));
        boxes.push(mesh_box(c));
        out_cats.push(cat(*src));
    }
    let mut inst = Vec::with_capacity(base.instanced.len());
    for (g, grp) in base.instanced.iter().enumerate() {
        let keep: Vec<Inst> = grp
            .inst
            .iter()
            .filter(|i| !hidden(i.element))
            .copied()
            .collect();
        if keep.is_empty() {
            continue;
        }
        inst.push(if keep.len() == grp.inst.len() {
            grp.clone()
        } else {
            Instanced {
                inst: Arc::new(keep),
                ..grp.clone()
            }
        });
        out_cats.push(cat(n + g));
    }
    Scene::from_parts(meshes, boxes)
        .with_instanced(inst)
        .with_cats(out_cats)
}

#[cfg(feature = "gui")]
fn upload(rs: Option<&RenderState>, scene: &Scene) {
    if let Some(rs) = rs {
        if let Some(r) = rs.renderer.write().callback_resources.get_mut::<Renderer>() {
            r.set_scene(&rs.device, scene);
        }
    }
}

#[cfg(not(feature = "gui"))]
fn upload(rs: Option<&RenderState>, _: &Scene) {
    let _ = rs;
}

/// Whether the bounds are similar (a model edit rather than another project): the camera is then not reset.
fn same_place(a: &Aabb, b: &Aabb) -> bool {
    let (da, db) = ((a.max - a.min).length(), (b.max - b.min).length());
    // not by overlap: the only wall of a small model, dragged past its thickness, overlaps nothing
    let apart = ((a.min + a.max) - (b.min + b.max)).length() * 0.5;
    let near = ddc_render::nav::intersect(a, b).is_some() || apart <= 0.5 * da.max(db);
    near && db < da * 2.0 + 1.0 && da < db * 2.0 + 1.0
}

/// The widest contour gap closed, m: a ten-thousandth of the model, 0.1 mm to 1 cm.
fn gap_for(b: &Aabb) -> f64 {
    (f64::from((b.max - b.min).length()) * 1e-4).clamp(1e-4, 0.01)
}

/// The plane of each face. An upright box keeps its exact axis planes; the normals of the others
/// stay bit-equal while only the distance moves, so their fills can ride along a drag.
fn planes(k: &CapsKey) -> [Option<Plane>; FACES] {
    let turned = f32::from_bits(k.turn) != 0.0;
    let hs = k.half_spaces();
    std::array::from_fn(|i| {
        let h = hs[i]?;
        if i < 6 && !turned {
            return Some(Plane::axis(i / 2, k.b[i / 2 + 3 * (i % 2)]));
        }
        // a box face looks along its axis on both sides, as the upright ones do
        let s = if i < 6 && i % 2 == 0 { -1.0 } else { 1.0 };
        Some(Plane {
            normal: [h.n.x, h.n.y, h.n.z].map(|v| f64::from(v) * s),
            // rounded: moving one face of a turned box must not jitter the others
            dist: (f64::from(h.d) * s * 1e5).round() / 1e5,
        })
    })
}

/// The part of a fill kept by all of `others`; `None`: nothing is.
fn clip_to(m: &SceneMesh, others: &[HalfSpace]) -> Option<SceneMesh> {
    let mut out = SceneMesh {
        element: m.element,
        tag: m.tag,
        positions: vec![],
        triangles: vec![],
    };
    for t in &m.triangles {
        let mut poly: Vec<Vec3> = t.map(|i| Vec3::from(m.positions[i as usize])).to_vec();
        for h in others {
            poly = h.cut(&poly);
            if poly.is_empty() {
                break;
            }
        }
        for i in 1..poly.len().saturating_sub(1) {
            let base = out.positions.len() as u32;
            out.positions
                .extend([poly[0], poly[i], poly[i + 1]].map(|p| p.to_array()));
            out.triangles.push([base, base + 1, base + 2]);
        }
    }
    (!out.triangles.is_empty()).then_some(out)
}

fn item_box(base: &Scene, i: Item) -> Option<Aabb> {
    if i.inst == NO_INST {
        return base.boxes().get(i.src as usize).copied();
    }
    let g = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    Some(g.world_bounds(g.inst.get(i.inst as usize)?))
}

fn element_of(base: &Scene, i: Item) -> Option<u32> {
    if i.inst == NO_INST {
        return base.meshes.get(i.src as usize).map(|m| m.element);
    }
    let g = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    Some(g.inst.get(i.inst as usize)?.element)
}

/// Calls `f` for every body the plane meets within the cut: (item, element, tag).
fn met(base: &Scene, plane: &Plane, region: &Clip, mut f: impl FnMut(Item, u32, u32)) {
    let n = base.meshes.len();
    for (i, (m, mb)) in base.meshes.iter().zip(base.boxes()).enumerate() {
        if cappable(m) && plane.meets(mb) && region.may_show(mb) {
            f(
                Item {
                    src: i as u32,
                    inst: NO_INST,
                },
                m.element,
                m.tag,
            );
        }
    }
    for (g, grp) in base
        .instanced
        .iter()
        .enumerate()
        .filter(|(_, g)| cappable(&g.proto))
    {
        for (k, inst) in grp.inst.iter().enumerate() {
            let wb = grp.world_bounds(inst);
            if plane.meets(&wb) && region.may_show(&wb) {
                f(
                    Item {
                        src: (n + g) as u32,
                        inst: k as u32,
                    },
                    inst.element,
                    grp.proto.tag,
                );
            }
        }
    }
}

/// The mesh of a body in world coordinates.
fn body(base: &Scene, i: Item) -> Option<Arc<SceneMesh>> {
    if i.inst == NO_INST {
        return base.meshes.get(i.src as usize).cloned();
    }
    let grp = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    let inst = grp.inst.get(i.inst as usize)?;
    // a mirrored placement flips the winding: the nonzero winding rule tolerates it
    Some(Arc::new(SceneMesh {
        element: inst.element,
        tag: grp.proto.tag,
        positions: grp
            .proto
            .positions
            .iter()
            .map(|p| inst.m.transform_point3(Vec3::from(*p)).into())
            .collect(),
        triangles: grp.proto.triangles.clone(),
    }))
}

/// Terrain and flat sheets are open by nature: nothing to report about them.
fn a_surface(m: &SceneMesh) -> bool {
    if crate::scene_ids::range_of(m.element) == Some("topo") {
        return true;
    }
    // only the corners in use: a mesh may carry points that no triangle names
    let at = |i: u32| Vec3::from(m.positions[i as usize]);
    let Some((o, n)) = m.triangles.iter().find_map(|t| {
        let n = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0]));
        (n.length_squared() > 0.0).then(|| (at(t[0]), n.normalize()))
    }) else {
        return true;
    };
    m.triangles
        .iter()
        .flatten()
        .all(|i| (at(*i) - o).dot(n).abs() <= 1e-4)
}

fn finish(m: &SceneMesh, made: Option<SceneMesh>, open: bool) -> Cut {
    let made = made.map(Arc::new);
    if open && !a_surface(m) {
        Cut::Open(made)
    } else {
        made.map_or(Cut::Nothing, Cut::Fill)
    }
}

fn cut_one(base: &Scene, w: &Work, budget: &Budget) -> Result<Cut, caps::Over> {
    let Some(m) = body(base, w.item) else {
        return Ok(Cut::Failed);
    };
    let (made, open) = caps::plane_cap(&m, &w.plane, w.tag, w.gap, budget)?;
    Ok(finish(&m, made, open))
}

/// One slice of the frame on body `w`, inside its mesh too; `None`: more is left.
fn cut_slice(
    base: &Scene,
    partial: &mut Option<(Work, Arc<SceneMesh>, caps::CapCut)>,
    w: &Work,
    budget: &Budget,
) -> Option<Cut> {
    if !partial
        .as_ref()
        .is_some_and(|(p, _, _)| p.item == w.item && p.plane == w.plane)
    {
        let Some(m) = body(base, w.item) else {
            return Some(Cut::Failed);
        };
        *partial = Some((*w, m, caps::CapCut::new(w.plane, w.tag, w.gap)));
    }
    let (_, m, cut) = partial.as_mut()?;
    let (made, open) = cut.step(m, budget)?;
    let done = finish(m, made, open);
    *partial = None;
    Some(done)
}

/// All of `work` on every core; `None`: cancelled.
fn cut_all(base: &Scene, work: &[Work], budget: &Budget) -> Option<Done> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut out = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(w) = work.get(i) else { break };
            match cut_one(base, w, budget) {
                Ok(c) => out.push((i, c)),
                Err(_) => break,
            }
        }
        out
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(work.len());
    let mut all = std::thread::scope(|sc| {
        let helpers: Vec<_> = (1..threads)
            .filter_map(|_| crate::jobs::spawn_scoped_sized(sc, "ddc-caps-par", 2 << 20, &run).ok())
            .collect();
        let mut all = run();
        for h in helpers {
            all.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        all
    });
    if all.len() != work.len() {
        return None;
    }
    all.sort_by_key(|(i, _)| *i);
    Some(all.into_iter().map(|(i, c)| (work[i], c)).collect())
}

/// Stores a result in the face it was computed for; `true`: that face is on screen.
fn store(slots: &mut [Slot; FACES], w: &Work, cut: Cut) -> bool {
    for s in slots.iter_mut() {
        if let Some(f) = s.next.as_mut().filter(|f| f.plane == w.plane) {
            f.done.insert(w.item, cut);
            return false;
        }
        if let Some(f) = s.shown.as_mut().filter(|f| f.plane == w.plane) {
            f.done.insert(w.item, cut);
            return true;
        }
    }
    false
}

/// A computed newer position replaces the shown one.
fn promote(slots: &mut [Slot; FACES]) -> bool {
    let mut any = false;
    for s in slots.iter_mut() {
        if let Some(n) = s.next.take() {
            s.shown = Some(n);
            any = true;
        }
    }
    any
}

/// The shown fills placed on the planes of the box: a face still being computed is moved there.
fn place(d: &mut Deco, k: CapsKey) {
    let Some(base) = d.base.as_ref() else {
        return;
    };
    let mut out: Caps = vec![];
    let mut unfilled = vec![];
    let mut kept = HashMap::new();
    let (bits, turn, plane) = k.place();
    let mut cut_bits = [0u32; 11];
    cut_bits[..6].copy_from_slice(&bits);
    cut_bits[6] = turn;
    cut_bits[7..].copy_from_slice(&plane.unwrap_or_default());
    let region = k.cut();
    let faces = k.half_spaces();
    let upright = region.turn == 0.0 && region.plane.is_none();
    for (i, (slot, want)) in d.slots.iter().zip(planes(&k)).enumerate() {
        let (Some(face), Some(want)) = (slot.shown.as_ref(), want) else {
            continue;
        };
        // the other faces end this fill; its own face is where it lies
        let others: Vec<HalfSpace> = faces
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .filter_map(|(_, h)| *h)
            .collect();
        // an old section on a new plane is the right shape only for a small step of one drag
        if face.plane != want && !(d.follow && face.plane.normal == want.normal) {
            continue;
        }
        let shift = want.dist - face.plane.dist;
        for (item, cut) in &face.done {
            let (made, open) = match cut {
                Cut::Fill(m) => (Some(m), false),
                Cut::Open(m) => (m.as_ref(), true),
                Cut::Failed => (None, true),
                Cut::Nothing => continue,
            };
            let Some(bb) = item_box(base, *item).filter(|b| want.meets(b) && region.may_show(b))
            else {
                continue;
            };
            if open {
                unfilled.extend(element_of(base, *item));
            }
            let Some(m) = made else {
                continue;
            };
            let m = if shift == 0.0 {
                Arc::clone(m)
            } else {
                let by = [0, 1, 2].map(|a| (want.normal[a] * shift) as f32);
                Arc::new(SceneMesh {
                    element: m.element,
                    tag: m.tag,
                    positions: m
                        .positions
                        .iter()
                        .map(|p| [p[0] + by[0], p[1] + by[1], p[2] + by[2]])
                        .collect(),
                    triangles: m.triangles.clone(),
                })
            };
            // where the box itself ends the fill, the fill and its contour end there
            let inside = if upright {
                region.holds(&bb)
            } else {
                others.iter().all(|h| {
                    (0..8).all(|c| {
                        h.keeps(Vec3::new(
                            if c & 1 == 0 { bb.min.x } else { bb.max.x },
                            if c & 2 == 0 { bb.min.y } else { bb.max.y },
                            if c & 4 == 0 { bb.min.z } else { bb.max.z },
                        ))
                    })
                })
            };
            let m = if inside {
                Some(m)
            } else {
                let key = (Arc::as_ptr(&m) as usize, cut_bits);
                let (source, part) = d.clipped.remove(&key).unwrap_or_else(|| {
                    let part = if upright {
                        caps::clip_to_box(&m, &k.b)
                    } else {
                        clip_to(&m, &others)
                    }
                    .map(Arc::new);
                    (m, part)
                });
                kept.insert(key, (source, part.clone()));
                part
            };
            if let Some(m) = m {
                out.push((item.src as usize, m));
            }
        }
    }
    d.clipped = kept;
    unfilled.sort_unstable();
    unfilled.dedup();
    d.unfilled_els = unfilled;
    let same = out.len() == d.caps.len()
        && out
            .iter()
            .zip(&d.caps)
            .all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1));
    // hatch is left for the release: it is too much to build on every frame of a drag
    if !same || (d.line_cache.bare && !d.dragging) {
        d.caps = out;
        d.caps_rev += 1;
        d.lines = d.line_cache.build(&d.caps, &d.paint.kinds, !d.dragging);
        d.line_builds += 1;
    }
    d.placed = Some(k);
    d.dirty = false;
}

/// Brings the fills towards box `k`: finished background results, then what is still missing, on
/// the UI thread within the budget, the rest in the background. While a handle is held the
/// computation under way is finished first, so the fills follow the drag.
fn update_caps(d: &mut Deco, ed: &Editor, k: CapsKey, pointer_down: bool) {
    if d.complete == Some(k) {
        d.job = None;
        d.slicing = false;
        if d.placed != Some(k) || d.dirty {
            place(d, k);
        }
        return;
    }
    if let Some(job) = d.job.as_ref() {
        match job.rx.try_recv() {
            Ok(Some((done, ms))) => {
                d.cost_ms = ms;
                d.cuts += done.len();
                for (w, c) in done {
                    store(&mut d.slots, &w, c);
                }
                promote(&mut d.slots);
                d.job = None;
                d.dirty = true;
            }
            Err(mpsc::TryRecvError::Empty) if pointer_down || job.key == k => {
                if d.placed != Some(k) {
                    place(d, k);
                }
                return;
            }
            // outdated after the release
            Err(mpsc::TryRecvError::Empty) => d.job = None,
            // cancelled, or the thread panicked: these bodies are marked, not taken as empty
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                for w in &job.work {
                    store(&mut d.slots, w, Cut::Failed);
                }
                promote(&mut d.slots);
                d.job = None;
                d.dirty = true;
            }
        }
    }
    let Deco {
        base,
        colors,
        paint,
        slots,
        pending,
        ..
    } = d;
    let Some(base) = base.as_ref() else {
        return;
    };
    let gap = base.bounds.map_or(0.0, |b| gap_for(&b));
    let want = planes(&k);
    let region = k.cut();
    let mut targets = want;
    for (i, (slot, w)) in slots.iter_mut().zip(want).enumerate() {
        let Some(w) = w else {
            *slot = Slot::default();
            continue;
        };
        let target = match &slot.next {
            Some(n) if pointer_down || n.plane == w => n.plane,
            _ => w,
        };
        targets[i] = Some(target);
        if slot.shown.as_ref().is_some_and(|f| f.plane == target) {
            slot.next = None;
        } else if !slot.next.as_ref().is_some_and(|f| f.plane == target) {
            slot.next = Some(Face {
                plane: target,
                done: BTreeMap::new(),
            });
        }
    }
    let rest = pending.take().filter(|p| p.key == k && p.planes == targets);
    let (mut work, mut at) = match rest {
        Some(p) => (p.work, p.at),
        None => {
            let mut work = vec![];
            for (slot, target) in slots.iter().zip(targets) {
                let (Some(face), Some(target)) =
                    (slot.next.as_ref().or(slot.shown.as_ref()), target)
                else {
                    continue;
                };
                met(base, &target, &region, |item, element, tag| {
                    if !face.done.contains_key(&item) {
                        let c = *colors
                            .entry((element, tag))
                            .or_insert_with(|| paint.color(ed, element, tag, &k.poche));
                        work.push(Work {
                            item,
                            plane: target,
                            tag: cap_tag(c),
                            gap,
                        });
                    }
                });
            }
            (work, 0)
        }
    };
    // In a page there are no threads: a slice of every frame, at least one body each. Elsewhere the
    // UI thread takes its share unless the last run showed this model is too heavy for it.
    let sliced = d.sliced || crate::web_files::in_browser();
    if sliced || d.cost_ms <= d.budget_ms() {
        let t0 = Instant::now();
        let live = Budget {
            deadline: Some(t0 + Duration::from_secs_f32(d.budget_ms() / 1000.0)),
            cancel: None,
        };
        let first = at;
        while let Some(w) = work.get(at) {
            let Some(base) = d.base.as_ref() else { break };
            let Some(c) = cut_slice(base, &mut d.partial, w, &live) else {
                break;
            };
            d.dirty |= store(&mut d.slots, w, c);
            d.cuts += 1;
            at += 1;
            if live.over() {
                break;
            }
        }
        if at > first {
            d.cost_ms = t0.elapsed().as_secs_f32() * 1000.0;
        }
    }
    work.drain(..at);
    d.slicing = sliced && !work.is_empty();
    if work.is_empty() {
        d.dirty |= promote(&mut d.slots);
        if d.slots
            .iter()
            .zip(want)
            .all(|(s, w)| w.is_none_or(|w| s.shown.as_ref().is_some_and(|f| f.plane == w)))
        {
            d.complete = Some(k);
        } else if let Some(c) = &d.wake {
            c.request_repaint();
        }
    } else {
        if sliced {
            d.pending = Some(Pending {
                key: k,
                planes: targets,
                work,
                at: 0,
            });
        } else {
            d.partial = None;
            start(d, k, work);
            // nothing was started: the next frames take the work, it is not an empty result
            d.sliced = d.job.is_none();
        }
        if d.job.is_none() {
            if let Some(c) = &d.wake {
                c.request_repaint();
            }
        }
    }
    if d.dirty || d.placed != Some(k) {
        place(d, k);
    }
}

/// The rest of the computation on a background thread (meshes are shared: pointers are copied).
fn start(d: &mut Deco, k: CapsKey, work: Vec<Work>) {
    let Some(base) = d.base.as_ref() else {
        return;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let parts = (
        base.meshes.clone(),
        base.boxes().to_vec(),
        base.instanced.clone(),
    );
    let stop = cancel.clone();
    let wake = d.wake.clone();
    let list = work.clone();
    // pure computation on shared meshes; a crash drops the sender
    let spawned = crate::jobs::spawn_guarded(
        "ddc-caps",
        move || {
            let s = Scene::from_parts(parts.0, parts.1).with_instanced(parts.2);
            let budget = Budget {
                deadline: None,
                cancel: Some(&stop),
            };
            let t0 = Instant::now();
            let done = cut_all(&s, &list, &budget);
            let _ = tx.send(done.map(|v| (v, t0.elapsed().as_secs_f32() * 1000.0)));
            if let Some(c) = wake {
                c.request_repaint();
            }
        },
        |_| {},
    );
    if let Ok(_thread) = spawned {
        d.job = Some(Job {
            key: k,
            work,
            cancel,
            rx,
            #[cfg(test)]
            thread: Some(_thread),
        });
    }
}

impl Deco {
    /// New base scene: categories, reset of the colour cache and computation. `true` — the bounds
    /// are similar to the previous ones (a model edit): the camera stays.
    pub(crate) fn set_base(&mut self, ed: &Editor, base: Scene) -> bool {
        let prev = self.base_bounds;
        self.base_bounds = base.bounds;
        self.base_cats = categories(ed, &base);
        self.gen += 1;
        // wall types and materials may have changed
        self.colors.clear();
        self.paint = Paint::default();
        self.forget_fills();
        self.cost_ms = 0.0;
        self.out_key = None;
        let keep = matches!((prev, base.bounds), (Some(p), Some(n)) if same_place(&p, &n));
        self.base = Some(base);
        keep
    }

    /// Fill step for the cut (nothing cut, no fills); sets `caps_stale`.
    pub(crate) fn step_caps(
        &mut self,
        ed: &Editor,
        cut: impl Into<Clip>,
        poche: [[u8; 3]; 7],
        pointer_down: bool,
    ) -> Option<CapsKey> {
        if self.poche != Some(poche) {
            // theme change: fill colours from the new palette
            self.poche = Some(poche);
            self.colors.clear();
            self.forget_fills();
        }
        let cut: Clip = cut.into();
        if !cut.is_none() {
            let gfx = crate::view_gfx_ui::layer(ed, ddc_model::ViewKey::ThreeD);
            if self
                .gfx
                .as_ref()
                .is_some_and(|o| !Arc::ptr_eq(o, &gfx) && o.mats != gfx.mats)
            {
                self.colors.clear();
                self.paint = Paint::default();
                self.forget_fills();
            }
            self.gfx = Some(gfx);
        }
        let key = (!cut.is_none()).then(|| CapsKey::of(&cut, self.gen, poche));
        if let Some(k) = key {
            if self.box_at != Some(k.place()) {
                self.follow = pointer_down || self.dragging;
                self.dragging = pointer_down;
                self.box_at = Some(k.place());
            }
        }
        if !pointer_down {
            self.dragging = false;
            self.dirty |= self.line_cache.bare;
        }
        match key {
            Some(k) => {
                update_caps(self, ed, k, pointer_down);
                self.caps_stale = self.complete != Some(k);
            }
            None => {
                self.job = None;
                self.slicing = false;
                self.caps_stale = false;
                // nothing is shown: nothing is counted as unfilled
                self.placed = None;
            }
        }
        key
    }

    /// Scene for the viewport if its contents changed since the previous call.
    pub(crate) fn output(
        &mut self,
        ed: &Editor,
        key: Option<CapsKey>,
        vh: &HashSet<Sel>,
        hidden_rev: u64,
    ) -> Option<Scene> {
        let out_key = (self.gen, hidden_rev, self.caps_rev, key.is_some());
        if self.out_key == Some(out_key) {
            return None;
        }
        let base = self.base.as_ref()?;
        let hidden = |e: u32| {
            !vh.is_empty()
                && ed
                    .sel_of_element(e)
                    .is_some_and(|s| vh.contains(&s) || vh.contains(&ed.whole(s)))
        };
        let caps: &[(usize, Arc<SceneMesh>)] = if key.is_some() { &self.caps } else { &[] };
        let mut sc = build(base, &self.base_cats, &hidden, caps);
        if key.is_some() {
            let mut lines = vec![];
            for (src, l) in &self.lines {
                let cat = self.base_cats.get(*src).copied().unwrap_or(0);
                lines.extend(l.iter().filter(|l| !hidden(l.element)).map(|l| CutLine {
                    tag: with_cat(l.tag, cat),
                    ..*l
                }));
            }
            sc = sc.with_cut_lines(lines);
        }
        self.out_fp = Some(fp(&sc));
        self.out_key = Some(out_key);
        Some(sc)
    }

    /// Base scene (before fills and 3D-view hiding): the shape preview is overlaid on it.
    pub(crate) fn base_scene(&self) -> Option<&Scene> {
        self.base.as_ref()
    }

    /// Cached fills (source index, mesh).
    pub(crate) fn cached_caps(&self) -> Option<&[(usize, Arc<SceneMesh>)]> {
        self.placed.map(|_| self.caps.as_slice())
    }

    fn budget_ms(&self) -> f32 {
        #[cfg(test)]
        if let Some(b) = self.test_budget_ms {
            return b;
        }
        LIVE_BUDGET_MS
    }
}

/// Theme fill palette: materials, then the generic one.
pub fn poche_of(t: &Tokens) -> [[u8; 3]; 7] {
    let mut poche = [[0u8; 3]; 7];
    for (i, c) in t.mat.iter().take(6).enumerate() {
        poche[i] = rgb(*c);
    }
    poche[6] = rgb(t.poche);
    poche
}

/// "Elements not filled in the section: N", bottom left of the 3D view; a click selects them.
pub(crate) fn unfilled_notice(ui: &egui::Ui, rect: egui::Rect, nav: &Nav, ed: &mut Editor) {
    let els = on_screen(nav, ed, nav.deco.unfilled());
    if els.is_empty() || nav.deco.busy() {
        return;
    }
    let text = crate::tr("v3d.caps.unfilled", &[("n", &els.len().to_string())]);
    egui::Area::new(ui.id().with("caps_unfilled"))
        .fixed_pos(rect.left_bottom() + egui::vec2(8.0, -8.0))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .order(egui::Order::Middle)
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            let hint = crate::tr("v3d.caps.unfilled_tip", &[]);
            let th = ddc_ui::theme::of(ui.ctx());
            if ddc_ui::widgets::Button::secondary(&text).show(ui, &th).on_hover_text(hint).clicked() {
                let mut sels = vec![];
                for s in els.iter().filter_map(|&e| ed.sel_of_element(e)) {
                    let s = ed.whole(s);
                    if !sels.contains(&s) {
                        sels.push(s);
                    }
                }
                ed.selection = sels;
            }
        });
}

/// Without the elements the view hides.
pub(crate) fn on_screen(nav: &Nav, ed: &Editor, mut els: Vec<u32>) -> Vec<u32> {
    els.retain(|&e| {
        let hidden = ed.sel_of_element(e).is_some_and(|s| {
            nav.view_hidden.contains(&s) || nav.view_hidden.contains(&ed.whole(s))
        });
        !hidden && nav.cat_visible(element_category(ed, e, 0))
    });
    els
}

pub fn decorate(app: &mut EditorApp, rs: Option<&RenderState>, t: &Tokens) {
    super::index_job::poll(app);
    if Some(fp(&app.scene)) != app.view.nav.deco.out_fp {
        // the base scene was rebuilt (model edit, level or visibility change)
        let base = std::mem::take(&mut app.scene);
        if app.view.nav.deco.set_base(&app.ed, base) {
            app.view.keep_camera();
        }
    }
    let nav = &app.view.nav;
    let cut = if nav.caps && nav.drawn_style() != VisualStyle::Wireframe {
        app.view.clip()
    } else {
        Clip::default()
    };
    let pointer_down = nav.pointer_down;
    let nav = &mut app.view.nav;
    let key = nav.deco.step_caps(&app.ed, cut, poche_of(t), pointer_down);
    let Some(sc) = nav
        .deco
        .output(&app.ed, key, &nav.hidden_all, nav.hidden_rev)
    else {
        return;
    };
    app.scene = sc;
    upload(rs, &app.scene);
    // the picking index is built from the final scene (same `Arc`s: the update is cheap)
    super::index_job::refresh(app);
}

#[cfg(test)]
mod same_place_tests {
    use super::*;
    use ddc_render::glam::Vec3;

    #[test]
    fn a_dragged_only_wall_keeps_the_camera_and_a_far_model_does_not() {
        let wall = |x: f32, y: f32| Aabb { min: Vec3::new(x, y - 0.1, 0.0), max: Vec3::new(x + 6.0, y + 0.1, 3.0) };
        assert!(same_place(&wall(0.0, 0.0), &wall(0.0, 1.2)));
        assert!(!same_place(&wall(0.0, 0.0), &wall(500.0, 0.0)));
        // another model beside the old one, more than half a diagonal away, is framed anew
        assert!(!same_place(&wall(0.0, 0.0), &wall(0.0, 5.0)));
    }
}
