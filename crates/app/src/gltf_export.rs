// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whole model -> glTF: every level, absolute heights, materials by category, element ids and
//! properties in node extras, repeated bodies as shared meshes. Built level by level from the
//! model, not from the viewport scene: that one identifies only the active level and carries
//! section caps, linked models and clash colours.

use std::collections::{HashMap, HashSet};

use ddc_io::gltf::{json, Props, Scene as Gltf, Value};
use ddc_model::{Lod, MepPart, Model};
use ddc_render::scene::{TAG_GLASS, TAG_RGB, TAG_TRANSLUCENT, TAG_WINDOW};
use ddc_render::style::base_tag;
use ddc_render::{is_translucent, tag_rgb, SceneMesh};
use rusqlite::types::Value as Sql;

use crate::edit3d::pick::{Cat, Target};
use crate::edit3d::scene3d;
use crate::editor::{Editor, Sel};
use crate::phase_ui::sel_ref;
use crate::scene_ids::{EXT_ROOF_EDGE, EXT_SOLID, TOPO_BASE};
use crate::solid_tools::{SOLID_BASE, SOLID_SPAN};
use crate::view3d::scene::mesh_category;

const GLASS_ALPHA: f32 = 0.4;

pub struct Export {
    pub gltf: Gltf,
    /// Bodies that could not be built exactly (or at all), one line each.
    pub issues: Vec<String>,
}

/// Export colours (linear RGB) per category; mep takes the system colour of the tag.
fn category_color(cat: &str) -> [f32; 3] {
    match cat {
        "wall" => [0.80, 0.79, 0.76],
        "door" => [0.55, 0.38, 0.24],
        "window" => [0.62, 0.80, 0.90],
        "curtain" => [0.55, 0.75, 0.85],
        "floor" => [0.65, 0.65, 0.67],
        _ => [0.70, 0.70, 0.70],
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Material for a mesh: by category, MEP by system colour (the tag holds sRGB, glTF wants
/// linear). Only glass and translucent shells are see-through, not a whole category.
fn material(g: &mut Gltf, cat: &str, tag: u32) -> usize {
    let t = base_tag(tag);
    let glass = is_translucent(t);
    let alpha = if glass { GLASS_ALPHA } else { 1.0 };
    if t & TAG_RGB != 0 && t & 0x8000_0000 == 0 {
        let rgb = t & 0x00FF_FFFF;
        let c = |shift: u32| srgb_to_linear(((rgb >> shift) & 255) as f32 / 255.0);
        let name = format!(
            "{cat} #{rgb:06x}{}",
            if t & TAG_TRANSLUCENT != 0 {
                " shell"
            } else {
                ""
            }
        );
        let (m, r, ior) = surface(glass);
        return g.material_pbr(&name, [c(16), c(8), c(0), alpha], m, r, ior, json!({"category": cat}));
    }
    let [r, gr, b] = category_color(cat);
    let name = if glass {
        format!("{cat} glass")
    } else {
        cat.to_string()
    };
    let (m, ro, ior) = surface(glass);
    g.material_pbr(&name, [r, gr, b, alpha], m, ro, ior, json!({"category": cat}))
}

/// Material text of every element and what it looks like, so a mesh takes its own row's
/// colour, metallic, roughness, opacity and refraction index.
struct Mats {
    of: HashMap<(String, i64), String>,
    looks: HashMap<String, ddc_model::material_look::Resolved>,
}

impl Mats {
    fn new(m: &Model) -> Self {
        let mut of = HashMap::new();
        let mut looks = HashMap::new();
        for (table, id, name) in m.element_materials().unwrap_or_default() {
            if !looks.contains_key(&name) {
                if let Ok(Some(r)) = m.material_look(&name) {
                    looks.insert(name.clone(), r);
                }
            }
            of.insert((table, id), name);
        }
        Mats { of, looks }
    }

    fn row(&self, at: Option<(&'static str, i64)>) -> Option<(&str, &ddc_model::material_look::Resolved)> {
        let (t, id) = at?;
        let name = self.of.get(&(t.to_string(), id))?;
        Some((name.as_str(), self.looks.get(name)?))
    }
}

/// Like [`material`], but a plain body whose element has a material row takes that row's values.
/// Glass bodies and MEP system colours keep their own.
fn material_of(g: &mut Gltf, cat: &str, tag: u32, row: Option<(&str, &ddc_model::material_look::Resolved)>) -> usize {
    let t = base_tag(tag);
    let Some((name, r)) = row.filter(|_| !is_translucent(t) && t & TAG_RGB == 0) else {
        return material(g, cat, tag);
    };
    let c = |shift: u32| srgb_to_linear(((r.rgb >> shift) & 255) as f32 / 255.0);
    let alpha = match r.opacity {
        Some(o) => o.clamp(0.0, 1.0),
        None if matches!(r.look.key, "glass" | "polycarbonate") => GLASS_ALPHA,
        None => 1.0,
    };
    g.material_pbr(
        &format!("{cat} {name}"),
        [c(16), c(8), c(0), alpha],
        r.metallic,
        r.roughness,
        r.ior,
        json!({"category": cat, "material": name}),
    )
}

/// Metallic, roughness and refraction index: glass is smooth and refractive, the rest matt.
fn surface(glass: bool) -> (f32, f32, Option<f32>) {
    if glass {
        (0.0, 0.05, Some(1.5))
    } else {
        (0.0, 0.85, None)
    }
}

fn sql_json(v: &Sql) -> Option<Value> {
    Some(match v {
        Sql::Integer(i) => json!(i),
        Sql::Real(f) => json!(f),
        Sql::Text(s) => json!(s),
        Sql::Null | Sql::Blob(_) => return None,
    })
}

/// What a body belongs to.
struct Owner<'a> {
    cat: &'static str,
    at: Option<(&'static str, i64)>,
    level: Option<&'a str>,
}

impl Owner<'_> {
    fn node_name(&self) -> String {
        match self.at {
            Some((_, id)) => format!("{} {id}", self.cat),
            None => self.cat.to_string(),
        }
    }

    /// `{"ddc": {category, level, table, id, props, ifc_guid}}`.
    fn extras(&self, m: &Model) -> Value {
        let mut o = json!({"category": self.cat});
        if let Some(l) = self.level {
            o["level"] = json!(l);
        }
        if let Some((table, id)) = self.at {
            o["table"] = json!(table);
            o["id"] = json!(id);
            let mut props = Props::new();
            for (k, v, unit) in m.props(table, id).unwrap_or_default() {
                if let Some(j) = sql_json(&v) {
                    props.insert(
                        k,
                        if unit.is_empty() {
                            j
                        } else {
                            json!({"value": j, "unit": unit})
                        },
                    );
                }
            }
            if !props.is_empty() {
                o["props"] = Value::Object(props);
            }
            if let Ok(Some((_, guid))) = m.ext_guid(table, id) {
                o["ifc_guid"] = json!(guid);
            }
        }
        json!({ "ddc": o })
    }
}

/// Component identity in node extras: family, type, component category, IFC class, every
/// parameter (`{value, unit, instance}`, SI) and classification codes.
fn comp_extras(o: &mut Value, r: &ddc_model::CompRecord) {
    let mut params = Props::new();
    for p in &r.params {
        let v = match &p.value {
            ddc_model::ParamValue::Num(x) => json!(x),
            ddc_model::ParamValue::Text(t) => json!(t),
        };
        params.insert(
            p.name.clone(),
            json!({ "value": v, "unit": ddc_model::unit_of(p.kind), "instance": p.instance }),
        );
    }
    o["family"] = json!(r.family);
    o["type"] = json!(r.type_name);
    o["comp_category"] = json!(r.category);
    o["ifc_class"] = json!(r.ifc_class);
    o["ifc_predefined"] = json!(r.ifc_predefined);
    o["params"] = Value::Object(params);
    if !r.classification.is_empty() {
        let c: Props = r
            .classification
            .iter()
            .map(|(s, code)| (s.clone(), json!(code)))
            .collect();
        o["classification"] = Value::Object(c);
    }
}

fn add(g: &mut Gltf, m: &Model, mats: &Mats, o: &Owner, tag: u32, pos: &[[f32; 3]], tris: &[[u32; 3]]) {
    let mat = material_of(g, o.cat, tag, mats.row(o.at));
    g.add_part(&o.node_name(), mat, pos, tris, o.extras(m));
}

fn lift(positions: &[[f32; 3]], dz: f32) -> Vec<[f32; 3]> {
    positions.iter().map(|p| [p[0], p[1], p[2] + dz]).collect()
}

fn mesh_positions(m: &ddc_geom::mesh::Mesh) -> Vec<[f32; 3]> {
    m.positions
        .iter()
        .map(|p| [p.x as f32, p.y as f32, p.z as f32])
        .collect()
}

/// Model row of a provider's body. Roofs, stairs and railings have no editor selection.
/// The scene category, except that structural providers (ramps, foundations, ...) that the
/// scene lumps together as "other" are named by the element they draw.
fn export_category(ed: &Editor, m: &SceneMesh) -> &'static str {
    match mesh_category(ed, m) {
        "other" => ed.sel_of_element(m.element).map_or("other", |s| crate::selection::category(ed, s)),
        c => c,
    }
}

fn part_ref(t: Target) -> Option<(&'static str, i64)> {
    match t.cat {
        Cat::Roof => Some(("roof", t.id)),
        Cat::Stair => Some(("stair", t.id)),
        Cat::Railing => Some(("railing", t.id)),
        // keyed `freeform:<id>` so the exact STEP writer rebuilds the patch
        Cat::Ext(c) if c == crate::freeform_edit3d::CAT => Some(("freeform", t.id)),
        Cat::Ext(EXT_ROOF_EDGE) => crate::roof_edge_scene::elem(t).map(|e| {
            let table = match e.kind() {
                "taper" => "roof_taper",
                k => k,
            };
            (table, t.id)
        }),
        _ => t.sel().and_then(sel_ref),
    }
}

/// The scene's coarse key, except that bodies it cannot name (structural kinds, components)
/// carry the category of the element they draw.
fn part_category(ed: &Editor, t: Target, at: Option<(&'static str, i64)>) -> &'static str {
    let named = || t.sel().map(|s| crate::selection::category(ed, s)).filter(|c| *c != "other");
    match t.cat {
        Cat::Ext(_) => named().or(at.map(|a| a.0)).unwrap_or("other"),
        c => match c.key() {
            "other" => named().unwrap_or("other"),
            k => k,
        },
    }
}

/// `SELECT id, level` as a map; `NULL` level stays `None`.
fn levels_of(m: &Model, sql: &str) -> Result<HashMap<i64, Option<i64>>, rusqlite::Error> {
    let mut st = m.sql().prepare(sql)?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
    })?;
    rows.collect()
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The whole model as glTF. Walks the levels on `ed` (as `scene_all` does) and puts level,
/// selection and revision back, also when a level fails.
pub fn build(ed: &mut Editor, name: &str) -> Result<Export, String> {
    build_ctl(ed, name, None)
}

/// [`build`] that counts levels into `ctl` and stops on its cancel.
pub fn build_ctl(ed: &mut Editor, name: &str, ctl: Option<&crate::jobs::Progress>) -> Result<Export, String> {
    let mut b = Steps::new(&ed.model, name)?;
    if let Some(c) = ctl {
        c.set_total(b.total);
    }
    with_export_view(ed, |ed| {
        let mut fresh = false;
        while b.next < b.levels.len() {
            if let Some(c) = ctl {
                if c.is_cancelled() {
                    return Err(crate::jobs::CANCELLED.to_string());
                }
                c.set(b.done);
                c.set_detail(&b.levels[b.next].1);
            }
            b.unit(ed, &mut fresh)?;
        }
        b.finish(ed)
    })
}

/// A browser stage: builds the bodies a frame's share at a time, counting elements on `c`;
/// gives the export once it is whole.
pub fn web_share(
    cell: &std::cell::RefCell<Option<Steps>>,
    ed: &mut Editor,
    name: &str,
    c: &crate::jobs::Progress,
) -> Result<Option<Export>, String> {
    let mut s = cell.borrow_mut();
    if s.is_none() {
        let mut b = Steps::new(&ed.model, name)?;
        b.split_big = true;
        c.set_total(b.total);
        *s = Some(b);
    }
    let Some(b) = s.as_mut() else { return Err("no build".into()) };
    let out = b.some(ed, crate::web_files::FRAME_BUDGET)?;
    c.set(b.done);
    if let Some(n) = b.next_level() {
        c.set_detail(n);
    }
    if out.is_some() {
        *s = None;
    }
    Ok(out)
}

/// Runs `f` with the editor set up the way the export sees it, then puts the view back.
fn with_export_view<R>(ed: &mut Editor, f: impl FnOnce(&mut Editor) -> Result<R, String>) -> Result<R, String> {
    let (level, sel, rev) = (ed.level, ed.selection.clone(), ed.revision);
    let (under, providers, pads) = (ed.underlay_on, ed.scene_providers, ed.rooms3d_pref);
    ed.underlay_on = false;
    ed.scene_providers = true;
    // the export carries every room, whatever the viewport shows
    ed.rooms3d_pref = true;
    let out = f(ed);
    ed.rooms3d_pref = pads;
    ed.level = level;
    ed.underlay_on = under;
    ed.scene_providers = providers;
    let back = ed.reload();
    ed.selection = sel;
    ed.restore_revision(rev);
    let out = out?;
    back.map_err(err)?;
    Ok(out)
}

/// Walls on a level past this are built in shares of about this many.
const SHARE: usize = 400;
/// Walls nearer than this to a share's walls are cut with it: a body depends only on the walls
/// it touches.
const REACH: f64 = 2.0;

/// A level whose walls are built in shares. Each share is cut together with every wall near it
/// and keeps only its own bodies, so the joins come out as in one go.
struct Split {
    /// Ids of the walls kept, ids of the walls cut with, and the kept walls' boxes.
    shares: Vec<(HashSet<i64>, HashSet<i64>, Vec<[f64; 4]>)>,
    next: usize,
    /// Node fillers come with every share near them: added once.
    seen: HashSet<Vec<u32>>,
    done_before: u64,
    /// A level off view is built on a copy of the project, loaded once: the view stays as is.
    copy: Option<Box<Editor>>,
}

fn wall_box(w: &crate::editor::Wall, grow: f64) -> [f64; 4] {
    // an arc bows out by at most its bulge times half the chord
    let bow = w.bulge.abs() * (w.b.x - w.a.x).hypot(w.b.y - w.a.y) * 0.5;
    let g = grow + bow;
    [w.a.x.min(w.b.x) - g, w.a.y.min(w.b.y) - g, w.a.x.max(w.b.x) + g, w.a.y.max(w.b.y) + g]
}

fn overlap(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

impl Split {
    /// Shares of nearby walls (sorted in strips across the plan) and what each is cut with.
    fn new(walls: &[crate::editor::Wall], done_before: u64) -> Self {
        let boxes: Vec<[f64; 4]> = walls.iter().map(|w| wall_box(w, REACH)).collect();
        const CELL: f64 = 8.0;
        let cells = |b: &[f64; 4]| {
            let (x0, y0) = ((b[0] / CELL).floor() as i64, (b[1] / CELL).floor() as i64);
            let (x1, y1) = ((b[2] / CELL).floor() as i64, (b[3] / CELL).floor() as i64);
            (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
        };
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (k, b) in boxes.iter().enumerate() {
            for c in cells(b) {
                grid.entry(c).or_default().push(k);
            }
        }
        let mut order: Vec<usize> = (0..walls.len()).collect();
        let mid = |k: usize| ((walls[k].a.x + walls[k].b.x) * 0.5, (walls[k].a.y + walls[k].b.y) * 0.5);
        order.sort_by(|&p, &q| {
            let (a, b) = (mid(p), mid(q));
            ((a.1 / 20.0).floor(), a.0).partial_cmp(&((b.1 / 20.0).floor(), b.0)).unwrap_or(std::cmp::Ordering::Equal)
        });
        let shares = order
            .chunks(SHARE)
            .map(|part| {
                let keep: HashSet<i64> = part.iter().map(|&k| walls[k].id).collect();
                let mut with = keep.clone();
                for &k in part {
                    for c in cells(&boxes[k]) {
                        for &n in grid.get(&c).into_iter().flatten() {
                            if overlap(&boxes[k], &boxes[n]) {
                                with.insert(walls[n].id);
                            }
                        }
                    }
                }
                let near = part.iter().map(|&k| wall_box(&walls[k], 1.0)).collect();
                (keep, with, near)
            })
            .collect();
        Self { shares, next: 0, seen: HashSet::new(), done_before, copy: None }
    }
}

/// A glTF build that goes a level, or a share of a big level's walls, at a time, so a caller
/// without threads (the browser) can spread it over frames; it counts elements.
pub struct Steps {
    g: Gltf,
    mats: Mats,
    issues: Vec<String>,
    levels: Vec<(i64, String, f64)>,
    loose: HashSet<i64>,
    /// Elements on each level, for the count.
    on_level: HashMap<i64, u64>,
    next: usize,
    split: Option<Split>,
    /// Big levels go in shares of walls (the browser); a worker builds a level in one go.
    split_big: bool,
    pub done: u64,
    pub total: u64,
}

impl Steps {
    pub fn new(m: &Model, name: &str) -> Result<Self, String> {
        let levels = m.level_list().map_err(err)?;
        // a mesh without a level comes from every level's provider call: once is enough
        let loose: HashSet<i64> = levels_of(m, "SELECT id, level FROM mesh")
            .map_err(err)?
            .into_iter()
            .filter(|x| x.1.is_none())
            .map(|x| x.0)
            .collect();
        let on_level = elements_per_level(m).map_err(err)?;
        let total = levels.iter().map(|l| on_level.get(&l.0).copied().unwrap_or(0)).sum();
        Ok(Self {
            g: Gltf::new(name),
            mats: Mats::new(m),
            issues: vec![],
            levels,
            loose,
            on_level,
            next: 0,
            split: None,
            split_big: false,
            done: 0,
            total,
        })
    }

    /// The levels are all built; what is left is the model-wide part ([`Steps::finish`]).
    pub fn levels_done(&self) -> bool {
        self.next >= self.levels.len()
    }

    /// The name of the level built next.
    pub fn next_level(&self) -> Option<&str> {
        self.levels.get(self.next).map(|l| l.1.as_str())
    }

    /// The next level is past the share size: it is built in shares, not in a loop of levels.
    fn big_next(&self, m: &Model) -> bool {
        let Some(l) = self.levels.get(self.next) else { return false };
        self.split_big
            && m.sql()
                .query_row("SELECT COUNT(*) FROM wall WHERE level = ?1", [l.0], |r| r.get::<_, i64>(0))
                .is_ok_and(|n| n as usize > SHARE)
    }

    /// The project copy a level off view is built on: export view, on that level.
    fn copy_on(ed: &Editor, level: i64) -> Result<Editor, String> {
        let m = Model::from_bytes(&ed.model.to_bytes().map_err(err)?).map_err(err)?;
        let mut c = Editor::new_in_memory().map_err(err)?;
        // a plain swap: `replace_model` would reset the panels of the project on view
        c.model = m;
        c.underlay_on = false;
        c.scene_providers = true;
        c.rooms3d_pref = true;
        c.level = level;
        c.reload().map_err(err)?;
        Ok(c)
    }

    /// Shares and the rest of a level off view, on its copy, until `budget` is spent; the last
    /// level's copy also gives the model-wide part.
    fn on_copy(&mut self, mut c: Box<Editor>, t: web_time::Instant, budget: std::time::Duration) -> Result<Option<Export>, String> {
        loop {
            let more = self.split.as_ref().is_some_and(|s| s.next < s.shares.len());
            if more {
                self.share(&mut c)?;
            } else {
                self.rest_of_split(&mut c)?;
                if self.levels_done() {
                    return self.finish(&c).map(Some);
                }
                return Ok(None);
            }
            if t.elapsed() >= budget {
                break;
            }
        }
        if let Some(s) = self.split.as_mut() {
            s.copy = Some(c);
        }
        Ok(None)
    }

    /// Roof edges, curtain walls and solids of a split level, its parts; then the next level.
    fn rest_of_split(&mut self, ed: &mut Editor) -> Result<(), String> {
        let (mut meshes, mut problems) = (vec![], vec![]);
        ed.rest_scene(&mut meshes, &mut problems);
        self.issues.extend(problems);
        self.emit(ed, meshes.iter(), |_, _| true);
        self.level_end(ed)
    }

    /// A share of walls of the level on view is next: it needs no change of the view.
    fn share_on_view(&self, ed: &Editor) -> bool {
        self.split.as_ref().is_some_and(|s| s.next < s.shares.len())
            && self.levels.get(self.next).is_some_and(|l| l.0 == ed.level)
    }

    /// One frame's share: levels or wall shares until `budget` is spent (one at least), or, once
    /// all are built, the model-wide part and the export. The editor is as it was between calls.
    pub fn some(&mut self, ed: &mut Editor, budget: std::time::Duration) -> Result<Option<Export>, String> {
        let t = web_time::Instant::now();
        // a big level on view is split from the walls already loaded: no reload in this frame
        let on_view = self.levels.get(self.next).is_some_and(|l| l.0 == ed.level);
        if self.split.is_none() && self.split_big && on_view && ed.walls.len() > SHARE {
            self.split = Some(Split::new(&ed.walls, self.done));
            return Ok(None);
        }
        if let Some(c) = self.split.as_mut().and_then(|s| s.copy.take()) {
            return self.on_copy(c, t, budget);
        }
        if self.split.is_none() && !on_view && self.big_next(&ed.model) {
            let id = self.levels[self.next].0;
            let c = Self::copy_on(ed, id)?;
            let mut sp = Split::new(&c.walls, self.done);
            sp.copy = Some(Box::new(c));
            self.split = Some(sp);
            return Ok(None);
        }
        if self.share_on_view(ed) {
            // the walls are swapped and put back: no reload, the frame stays short
            while self.share_on_view(ed) {
                self.share(ed)?;
                if t.elapsed() >= budget {
                    break;
                }
            }
            return Ok(None);
        }
        with_export_view(ed, |ed| {
            if self.levels_done() {
                // the model-wide part sees the last level, as in one go
                if let Some(l) = self.levels.last() {
                    ed.level = l.0;
                    ed.reload().map_err(err)?;
                }
                return self.finish(ed).map(Some);
            }
            let mut fresh = false;
            while !self.levels_done() {
                // a big level waits for the next frame: it goes in shares there
                if self.split.is_none() && self.big_next(&ed.model) {
                    break;
                }
                self.unit(ed, &mut fresh)?;
                if t.elapsed() >= budget {
                    break;
                }
            }
            Ok(None)
        })
    }

    /// The next piece of work in the export view: a whole level, the start of a big one, one
    /// share of its walls, or the rest of it. `fresh`: the level was loaded in this view.
    fn unit(&mut self, ed: &mut Editor, fresh: &mut bool) -> Result<(), String> {
        let id = self.levels[self.next].0;
        if ed.level != id || !*fresh {
            ed.level = id;
            ed.reload().map_err(err)?;
            *fresh = true;
        }
        let state = match &self.split {
            None if self.split_big && ed.walls.len() > SHARE => 0,
            None => 1,
            Some(s) if s.next < s.shares.len() => 2,
            Some(_) => 3,
        };
        match state {
            0 => {
                self.split = Some(Split::new(&ed.walls, self.done));
                Ok(())
            }
            1 => {
                let (scene, problems) = ed.scene_report();
                self.issues.extend(problems);
                self.emit(ed, scene.meshes.iter().map(|m| &**m), |_, _| true);
                self.level_end(ed)
            }
            2 => self.share(ed),
            _ => self.rest_of_split(ed),
        }
    }

    /// One share of a big level's walls: cut with its neighbours, its own bodies kept.
    fn share(&mut self, ed: &mut Editor) -> Result<(), String> {
        let Some(sp) = self.split.as_mut() else { return Ok(()) };
        let (keep, with, near) = std::mem::take(&mut sp.shares[sp.next]);
        sp.next += 1;
        let walls = std::mem::take(&mut ed.walls);
        let ops = std::mem::take(&mut ed.openings);
        ed.walls = walls.iter().filter(|w| with.contains(&w.id)).cloned().collect();
        ed.openings = ops.iter().filter(|o| with.contains(&o.wall)).copied().collect();
        let (meshes, problems) = ed.wall_scene();
        let (nw, no) = (ed.walls.len(), ed.openings.len());
        let mut seen = self.split.as_mut().map(|s| std::mem::take(&mut s.seen)).unwrap_or_default();
        let keep_mesh = |ed: &Editor, m: &SceneMesh| {
            let e = m.element as usize;
            if e < nw {
                return keep.contains(&ed.walls[e].id);
            }
            if e < nw + no {
                return keep.contains(&ed.openings[e - nw].wall);
            }
            // a node filler: near a kept wall, and once
            let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for p in &m.positions {
                b = [b[0].min(p[0] as f64), b[1].min(p[1] as f64), b[2].max(p[0] as f64), b[3].max(p[1] as f64)];
            }
            near.iter().any(|n| overlap(n, &b))
                && seen.insert(m.positions.iter().flat_map(|p| p.map(f32::to_bits)).collect())
        };
        self.emit(ed, meshes.iter(), keep_mesh);
        if let Some(sp) = self.split.as_mut() {
            sp.seen = seen;
        }
        self.issues.extend(problems);
        self.done += keep.len() as u64;
        ed.walls = walls;
        ed.openings = ops;
        Ok(())
    }

    /// Adds the meshes `keep` lets through, as bodies of the next level.
    fn emit<'m>(&mut self, ed: &Editor, meshes: impl Iterator<Item = &'m SceneMesh>, mut keep: impl FnMut(&Editor, &SceneMesh) -> bool) {
        let lname = self.levels[self.next].1.clone();
        let dz = ed.elevation as f32;
        for m in meshes {
            // solids of all levels come with every level's report: added once in `finish`
            if (SOLID_BASE..SOLID_BASE + SOLID_SPAN).contains(&m.element) || !keep(ed, m) {
                continue;
            }
            let sel = ed.sel_of_element(m.element);
            // the window body is a thin pane in the wall's hole; curtain frames share its tag
            let tag = if matches!(sel, Some(Sel::Opening(_))) && base_tag(m.tag) == TAG_WINDOW {
                TAG_GLASS
            } else {
                m.tag
            };
            let o = Owner {
                cat: export_category(ed, m),
                at: sel.and_then(sel_ref),
                level: Some(lname.as_str()),
            };
            add(&mut self.g, &ed.model, &self.mats, &o, tag, &lift(&m.positions, dz), &m.triangles);
        }
    }

    /// The level's parts (slabs, rooms, imported meshes ...); then the next level.
    fn level_end(&mut self, ed: &mut Editor) -> Result<(), String> {
        let i = self.next;
        let (id, lname, _) = self.levels[i].clone();
        let dz = ed.elevation as f32;
        for (p, _) in scene3d::parts(ed, id, true, false) {
            let is_loose = p.target.cat == Cat::Mesh && self.loose.contains(&p.target.id);
            if p.target.cat == Cat::Ext(EXT_SOLID) || (is_loose && i > 0) {
                continue;
            }
            let at = part_ref(p.target);
            let o = Owner {
                cat: part_category(ed, p.target, at),
                at,
                level: (!is_loose).then_some(lname.as_str()),
            };
            let pos: Vec<[f32; 3]> = p.pos.iter().map(|v| [v.x, v.y, v.z + dz]).collect();
            add(&mut self.g, &ed.model, &self.mats, &o, p.tag, &pos, &p.tris);
        }
        let before = self.split.take().map_or(self.done, |s| s.done_before);
        self.done = before + self.on_level.get(&id).copied().unwrap_or(0);
        self.next += 1;
        Ok(())
    }

    /// The model-wide bodies (solids, masses, terrain, MEP, components) and the export.
    fn finish(&mut self, ed: &Editor) -> Result<Export, String> {
        let mut g = std::mem::replace(&mut self.g, Gltf::new(""));
        let mut issues = std::mem::take(&mut self.issues);
        let mats = &self.mats;
        let names: HashMap<i64, &str> = self.levels.iter().map(|l| (l.0, l.1.as_str())).collect();
    let m = &ed.model;

    let (solids, bad) = crate::solid_scene::parts(m, None, 0.0);
    issues.extend(bad.into_iter().map(|(id, e)| format!("solid {id}: {e}")));
    for p in solids.iter().filter(|p| !p.void) {
        let o = Owner {
            cat: "solid",
            at: Some(("solid", p.id)),
            level: m
                .solid(p.id)
                .ok()
                .and_then(|s| names.get(&s.level).copied()),
        };
        add(&mut g, m, mats, &o, p.tag, &p.pos, &p.tris);
    }

    let mut bodies = vec![];
    crate::mass_tools::scene_meshes(m, 0.0, &mut bodies);
    for b in &bodies {
        let b: &SceneMesh = b;
        let o = Owner {
            cat: "mass",
            at: ed.sel_of_element(b.element).and_then(sel_ref),
            level: None,
        };
        add(&mut g, m, mats, &o, b.tag, &b.positions, &b.triangles);
    }

    let topo = m.toposolids().map_err(err)?;
    let mut bodies = vec![];
    crate::topo::append_scene(ed, &mut bodies);
    let dz = ed.elevation as f32;
    for b in &bodies {
        let b: &SceneMesh = b;
        let row = b
            .element
            .checked_sub(TOPO_BASE)
            .and_then(|k| topo.get(k as usize));
        let o = Owner {
            cat: "topo",
            at: row.map(|r| ("toposolid", r.0)),
            level: None,
        };
        add(&mut g, m, mats, &o, b.tag, &lift(&b.positions, dz), &b.triangles);
    }

    let info = m.mep_run_info().map_err(err)?;
    for b in m.mep_bodies(None).map_err(err)? {
        let Some(ri) = info.get(&b.run) else { continue };
        let shell = matches!(b.part, MepPart::Insulation | MepPart::Lining);
        let o = Owner {
            cat: "mep",
            at: Some(("mep_run", b.run)),
            level: names.get(&ri.level).copied(),
        };
        add(
            &mut g,
            m,
            mats,
            &o,
            tag_rgb(ri.color, shell),
            &mesh_positions(&b.mesh),
            &b.mesh.triangles,
        );
    }

    let comp_levels = levels_of(m, "SELECT id, level FROM comp").map_err(err)?;
    let cs = m.component_scene(Lod::Fine, None).map_err(err)?;
    let recs: HashMap<i64, ddc_model::CompRecord> = m
        .component_records(None)
        .map_err(err)?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let cat = crate::selection::category(ed, Sel::Comp(0));
    let mut by: Vec<Vec<([f32; 16], Value)>> = vec![vec![]; cs.meshes.len()];
    for i in &cs.instances {
        let r = i.matrix();
        let f = |k: usize| r[k] as f32;
        let place = [
            f(0),
            f(4),
            f(8),
            0.0,
            f(1),
            f(5),
            f(9),
            0.0,
            f(2),
            f(6),
            f(10),
            0.0,
            f(3),
            f(7),
            f(11),
            1.0,
        ];
        let o = Owner {
            cat,
            at: Some(("comp", i.id)),
            level: comp_levels
                .get(&i.id)
                .copied()
                .flatten()
                .and_then(|l| names.get(&l).copied()),
        };
        if let Some(v) = by.get_mut(i.mesh) {
            let mut x = o.extras(m);
            if let Some(r) = recs.get(&i.id) {
                comp_extras(&mut x["ddc"], r);
            }
            v.push((place, x));
        }
    }
    for (k, places) in by.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
        let mat = material(&mut g, cat, 0);
        g.add_instances(
            &format!("{cat} x{}", places.len()),
            mat,
            &mesh_positions(&cs.meshes[k]),
            &cs.meshes[k].triangles,
            places,
        );
    }

    issues.sort();
    issues.dedup();
    Ok(Export { gltf: g, issues })
}
}

/// Rows on each level over every table with a `level` column: the elements a level build counts.
fn elements_per_level(m: &Model) -> Result<HashMap<i64, u64>, rusqlite::Error> {
    let db = m.sql();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out: HashMap<i64, u64> = HashMap::new();
    for t in tables {
        let has = db
            .prepare(&format!("SELECT 1 FROM pragma_table_info('{t}') WHERE name='level'"))?
            .exists([])?;
        if !has || t == "level" || t == "levels" {
            continue;
        }
        let mut st = db.prepare(&format!("SELECT level, COUNT(*) FROM \"{t}\" WHERE typeof(level) = 'integer' GROUP BY level"))?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (l, n) = r?;
            *out.entry(l).or_default() += n.max(0) as u64;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wall_tool::{Event, Mode};
    use ddc_geom::v2;
    use ddc_model::{CompHost, CompSpec, WallSpec};
    use ddc_render::scene::TAG_MULLION;

    fn node<'a>(g: &'a Gltf, table: &str, id: i64) -> &'a ddc_io::gltf::Node {
        g.nodes
            .iter()
            .find(|n| n.extras["ddc"]["table"] == table && n.extras["ddc"]["id"] == id)
            .unwrap()
    }

    /// The JSON chunk of a .glb, as a reader sees it.
    fn glb_json(bytes: &[u8]) -> Value {
        assert_eq!(&bytes[0..4], b"glTF");
        let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        assert_eq!(&bytes[16..20], b"JSON");
        serde_json::from_slice(&bytes[20..20 + n]).unwrap()
    }

    #[test]
    fn components_carry_family_type_class_and_params_and_share_meshes() {
        let mut ed = Editor::new_in_memory().unwrap();
        let fam = ed.model.load_library_family("Table").unwrap();
        let ctype = ed.model.comp_types(fam).unwrap()[0].0;
        let level = ed.level;
        let mut ids = vec![];
        for x in [0.0, 3.0] {
            ids.push(
                ed.model
                    .add_component(&CompSpec::at(level, ctype, x, 0.0))
                    .unwrap(),
            );
        }
        let pid = ed
            .model
            .add_param(&ddc_model::ParamSpec {
                name: format!("{}OmniClass", ddc_model::CLASSIFICATION_PREFIX),
                ptype: ddc_model::ParamType::Text,
                per_type: false,
                unit: String::new(),
                group: String::new(),
                guid: None,
                categories: vec!["comp".into()],
            })
            .unwrap();
        ed.model
            .set_param_values(&[ddc_model::ParamSet {
                param: pid,
                kind: "comp".into(),
                id: ids[0],
                value: Some(ddc_model::PVal::Text("23-21 11 13".into())),
            }])
            .unwrap();
        ed.reload().unwrap();
        let g = build(&mut ed, "t").unwrap().gltf;
        let back = glb_json(&ddc_io::gltf::write_glb(&g).unwrap());
        let nodes: Vec<&Value> = back["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["extras"]["ddc"]["table"] == "comp")
            .collect();
        assert_eq!(nodes.len(), 2);
        // one mesh, two placements
        assert_eq!(nodes[0]["mesh"], nodes[1]["mesh"]);
        let d = &nodes
            .iter()
            .find(|n| n["extras"]["ddc"]["id"] == ids[0])
            .unwrap()["extras"]["ddc"];
        assert_eq!(d["family"], "Table");
        assert_eq!(d["type"], ed.model.comp_types(fam).unwrap()[0].1);
        assert_eq!((&d["ifc_class"], &d["ifc_predefined"]), (&json!("IfcFurniture"), &json!("TABLE")));
        assert_eq!(d["comp_category"], "furniture");
        let w = &d["params"]["Width"];
        assert!((w["value"].as_f64().unwrap() - 1.6).abs() < 1e-12);
        assert_eq!((&w["unit"], &w["instance"]), (&json!("m"), &json!(false)));
        assert_eq!(d["params"]["Wood"]["value"], "Oak");
        assert_eq!(d["params"]["Seats"]["value"], 4.0);
        assert_eq!(
            d["classification"],
            json!({ "OmniClass": "23-21 11 13", "DIN276": "610", "Uniclass": "Pr_40" })
        );
        let other = &nodes
            .iter()
            .find(|n| n["extras"]["ddc"]["id"] == ids[1])
            .unwrap()["extras"]["ddc"];
        assert_eq!(
            other["classification"],
            json!({ "DIN276": "610", "Uniclass": "Pr_40" })
        );
    }

    #[test]
    fn walls_export_with_ids_and_categories() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Release(v2(4.0, 3.0)));
        ed.set_mode(Mode::Select);
        let g = build(&mut ed, "t").unwrap().gltf;
        assert!(!g.nodes.is_empty());
        let first = &g.nodes[0].extras["ddc"];
        assert_eq!(first["category"], "wall");
        assert_eq!(first["table"], "wall");
        assert!(g.materials.iter().any(|m| m.name == "wall" || m.name.starts_with("wall ")));
        let bytes = ddc_io::gltf::write_glb(&g).unwrap();
        assert_eq!(&bytes[0..4], b"glTF");
    }

    #[test]
    fn a_body_takes_the_surface_values_of_its_material_row() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Release(v2(4.0, 3.0)));
        ed.set_mode(Mode::Select);
        let name = ed.model.element_materials().unwrap().into_iter().find(|e| e.0 == "wall").map(|e| e.2).unwrap();
        let s = ddc_model::MaterialSurface { roughness: Some(0.2), metallic: Some(0.9), ..Default::default() };
        ed.model.set_material_surface(&name, &s).unwrap();
        let g = build(&mut ed, "t").unwrap().gltf;
        let row = g.materials.iter().find(|m| m.extras["material"] == name.as_str()).expect("row material");
        assert_eq!((row.roughness, row.metallic), (0.2, 0.9));
        assert_eq!(row.color[3], 1.0);
    }

    #[test]
    fn an_empty_model_has_no_nodes() {
        let mut ed = Editor::new_in_memory().unwrap();
        assert!(build(&mut ed, "t").unwrap().gltf.nodes.is_empty());
    }

    #[test]
    fn inactive_level_comes_with_ids_heights_and_categories() {
        let mut ed = Editor::new_in_memory().unwrap();
        let t = ed.types[1].id;
        let up = ed.model.add_level("L2", 3.0).unwrap();
        let wall = ed
            .model
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: up,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        let fam = ed
            .model
            .load_family(ddc_model::library_sources()[0])
            .unwrap();
        let ctype = ed.model.comp_types(fam).unwrap()[0].0;
        let comp = ed
            .model
            .add_component(&CompSpec {
                level: up,
                ctype,
                at: (1.0, 2.0, 0.0),
                rotation: 0.0,
                mirror: false,
                tilt: None,
                host: CompHost::None,
                values: vec![],
            })
            .unwrap();
        ed.reload().unwrap();
        let (level, rev, elev) = (ed.level, ed.revision, ed.elevation);
        assert_ne!(level, up);

        let g = build(&mut ed, "t").unwrap().gltf;

        let w = node(&g, "wall", wall);
        assert_eq!(w.extras["ddc"]["category"], "wall");
        assert_eq!(w.extras["ddc"]["level"], "L2");
        assert!(
            (w.translation[2] - 3.0).abs() < 1e-3,
            "{}",
            w.translation[2]
        );

        let c = node(&g, "comp", comp);
        assert_eq!(c.extras["ddc"]["level"], "L2");
        let place = c.matrix.unwrap();
        assert!((place[12] - 1.0).abs() < 1e-3 && (place[14] - 3.0).abs() < 1e-3);
        // furniture is not MEP
        assert_eq!(g.materials[g.meshes[c.mesh].material].name, "comp");

        assert_eq!((ed.level, ed.revision, ed.elevation), (level, rev, elev));
    }

    #[test]
    fn colours_are_linear_and_only_glass_is_see_through() {
        let mut g = Gltf::new("t");
        let frame = material(&mut g, "curtain", TAG_MULLION);
        let pane = material(&mut g, "curtain", TAG_GLASS);
        assert_eq!(g.materials[frame].color[3], 1.0);
        assert_eq!(g.materials[pane].color[3], GLASS_ALPHA);
        let run = material(&mut g, "mep", tag_rgb([128, 128, 128], false));
        let c = g.materials[run].color;
        assert!((c[0] - 0.2158).abs() < 1e-3 && c[3] == 1.0, "{c:?}");
        let shell = material(&mut g, "mep", tag_rgb([128, 128, 128], true));
        assert_eq!(g.materials[shell].color[3], GLASS_ALPHA);
    }

    #[test]
    fn glass_is_smooth_and_refractive_and_the_rest_matt() {
        let mut g = Gltf::new("t");
        let glass = material(&mut g, "window", TAG_GLASS);
        let wall = material(&mut g, "wall", 0);
        assert_eq!(g.materials[glass].ior, Some(1.5));
        assert!(g.materials[glass].roughness < 0.2);
        assert_eq!(g.materials[wall].ior, None);
        assert!(g.materials[wall].roughness > 0.5);
    }

    /// One element of every selection category goes into a model; each category must come out
    /// of the export as a node. A category the export cannot carry is named in the failure.
    #[test]
    fn every_selection_category_reaches_the_glb() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        use ddc_model::{Form, MassSpec, RampSpec, SepSpec, ShaftSpec, ZoneSpec};
        let e = |e: ddc_model::Error| e.to_string();
        let mut ed = Editor::new_in_memory().unwrap();
        ed.replace_model(crate::help::sample::build(false).unwrap()).unwrap();
        let levels = ed.model.level_list().unwrap();
        let (l1, l2) = (levels[0].0, levels[1].0);
        let first = |ed: &Editor, table: &str| -> i64 {
            ed.model.sql().query_row(&format!("SELECT min(id) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        // providers are registered by the app at start-up
        crate::edit3d::struct3d::register();
        crate::edit3d::ramp3d::register();
        let room = first(&ed, "room");
        let wall = first(&ed, "wall");
        let m = &mut ed.model;
        m.add_ramp(&RampSpec::new(l1, Some(l2), vec![(1.0, 1.0), (1.0, 9.0)])).map_err(e).unwrap();
        m.add_shaft(&ShaftSpec {
            level: l1,
            top_level: l2,
            base_offset: 0.0,
            top_offset: 0.0,
            ring: vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)],
        })
        .map_err(e)
        .unwrap();
        m.add_mass(&MassSpec {
            level: l1,
            name: "m".into(),
            void: false,
            inplace: false,
            form: Form::Cuboid { lo: (20.0, 0.0, 0.0), hi: (22.0, 2.0, 2.0) },
        })
        .map_err(e)
        .unwrap();
        m.add_footing(&ddc_model::FootingSpec {
            level: l1,
            column: None,
            at: (-4.0, -4.0),
            rotation: 0.0,
            round: false,
            steps: vec![ddc_geom::footing::Step { w: 1.5, l: 1.5, h: 0.4 }],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .map_err(e)
        .unwrap();
        m.add_room_sep(&SepSpec { level: l1, a: (0.5, 0.5), b: (3.0, 0.5) }).map_err(e).unwrap();
        m.add_zone(&ZoneSpec { name: "z".into(), rooms: vec![room] }).map_err(e).unwrap();
        m.add_ref_plane("rp", (0.0, -3.0), (5.0, -3.0)).map_err(e).unwrap();
        m.add_opening(
            wall,
            &ddc_model::OpeningSpec { along: 3.0, width: 0.4, sill: 1.0, height: 0.4, kind: "void".into() },
        )
        .map_err(e)
        .unwrap();
        let tri = ddc_geom::mesh::Mesh {
            positions: vec![
                ddc_geom::v3(30.0, 0.0, 0.0),
                ddc_geom::v3(31.0, 0.0, 0.0),
                ddc_geom::v3(30.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
            face_of: vec![0],
        };
        let (pos, idx) = ddc_model::mesh_blobs(&tri);
        m.sql()
            .execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'imported','tri',?2,?3)",
                rusqlite::params![l1, pos, idx],
            )
            .unwrap();
        let fam = ed.model.load_library_family("Table").unwrap();
        let ctype = ed.model.comp_types(fam).unwrap()[0].0;
        ed.model.add_component(&CompSpec::at(l1, ctype, 6.0, 6.0)).unwrap();
        ed.level = l1;
        ed.reload().unwrap();
        crate::mep3d::demo(&mut ed).unwrap();
        let g = build(&mut ed, "all").unwrap().gltf;
        let nodes: std::collections::BTreeMap<(String, i64), String> = g
            .nodes
            .iter()
            .filter_map(|n| {
                let d = &n.extras["ddc"];
                Some(((d["table"].as_str()?.to_string(), d["id"].as_i64()?), d["category"].as_str()?.to_string()))
            })
            .collect();
        // category -> (table, kind): the element added above, found by its table
        let tables: [(&str, &str, Option<&str>); 20] = [
            ("wall", "wall", None),
            ("door", "opening", Some("door")),
            ("window", "opening", Some("window")),
            ("opening", "opening", Some("void")),
            ("curtain", "curtain_wall", None),
            ("floor", "slab", None),
            ("room", "room", None),
            ("imported", "mesh", None),
            ("column", "col", None),
            ("beam", "beam", None),
            ("ceiling", "ceiling", None),
            ("mass", "mass", None),
            ("mep", "mep_run", None),
            ("comp", "comp", None),
            ("structure", "iso_footing", None),
            ("ramp", "ramp", None),
            ("roof", "roof", None),
            ("stair", "stair", None),
            ("railing", "railing", None),
            ("shaft", "shaft", None),
        ];
        // drawn on the plan only: a note, a dividing line, a zone outline, a grid line and a
        // reference plane have no body, so there is nothing for a mesh export to carry;
        // and a void opening is a hole in its wall: the wall's body already shows it
        let flat = ["anno", "room_sep", "zone", "grid", "ref_plane", "opening"];
        let mut lost = vec![];
        for c in crate::selection::CATEGORIES {
            if flat.contains(&c) {
                continue;
            }
            let Some((_, table, kind)) = tables.iter().find(|t| t.0 == c) else {
                lost.push(format!("{c}: no table in the test"));
                continue;
            };
            let q = match kind {
                Some(k) => format!("SELECT min(id) FROM {table} WHERE kind='{k}'"),
                None => format!("SELECT min(id) FROM {table}"),
            };
            let id: Option<i64> = ed.model.sql().query_row(&q, [], |r| r.get(0)).unwrap_or(None);
            match id {
                None => lost.push(format!("{c}: the test model has no {table} element")),
                Some(id) => match nodes.get(&(table.to_string(), id)) {
                    None => lost.push(format!("{c}: {table} {id} has no node")),
                    // ramps and foundations once came out as "other"
                    Some(got) if ["ramp", "structure", "comp"].contains(&c) && got != c => {
                        lost.push(format!("{c}: {table} {id} is exported as {got}"))
                    }
                    _ => {}
                },
            }
        }
        assert!(lost.is_empty(), "categories that did not reach the glb: {lost:?}; nodes: {nodes:?}");
    }
}
