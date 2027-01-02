// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whole model -> glTF: every level, absolute heights, materials by category, element ids and
//! properties in node extras, repeated bodies as shared meshes. Built level by level from the
//! model, not from the viewport scene: that one identifies only the active level and carries
//! section caps, linked models and clash colours.

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_io::gltf::{json, Props, Scene as Gltf, Value};
use ddc_model::{Lod, Model};
use ddc_render::glam::Vec3;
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
use crate::view3d::CATS;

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
    if let Some(alpha) = ddc_render::see_opacity(t) {
        let rgb = t & 0x00FE_FEFE;
        let c = |shift: u32| srgb_to_linear(((rgb >> shift) & 255) as f32 / 255.0);
        let name = format!("{cat} #{rgb:06x} {:.0}%", alpha * 100.0);
        let (m, r, ior) = surface(true);
        return g.material_pbr(&name, [c(16), c(8), c(0), alpha], m, r, ior, json!({"category": cat}));
    }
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
/// Glass bodies and MEP system colours keep their own. `paint` is the set colour of the layer
/// the faces wear, which may be another material than the element's row.
fn material_of(g: &mut Gltf, cat: &str, tag: u32, paint: Option<[u8; 3]>, row: Option<(&str, &ddc_model::material_look::Resolved)>) -> usize {
    let t = base_tag(tag);
    let other = |c: &[u8; 3]| row.is_none_or(|(_, r)| r.rgb != u32::from_be_bytes([0, c[0], c[1], c[2]]));
    if let Some(c) = paint.filter(|c| !is_translucent(t) && other(c)) {
        return material(g, cat, tag_rgb(c, false));
    }
    let Some((name, r)) = row.filter(|_| !is_translucent(t) && t & TAG_RGB == 0) else {
        return material(g, cat, tag);
    };
    look_material(g, cat, name, r)
}

fn look_material(g: &mut Gltf, cat: &str, name: &str, r: &ddc_model::material_look::Resolved) -> usize {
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

/// The body of a component in runs of one material each: its triangles sorted by run, and the
/// material and length of every run. Empty when no part has a colour or a look of its own.
fn part_runs(
    g: &mut Gltf,
    m: &Model,
    cat: &str,
    mesh: &ddc_geom::mesh::Mesh,
    (names, colors): (&[String], &[Option<u32>]),
) -> Option<(Vec<[u32; 3]>, Vec<(usize, usize)>)> {
    let mut runs: BTreeMap<(&str, Option<u32>), Vec<[u32; 3]>> = BTreeMap::new();
    for (i, t) in mesh.triangles.iter().enumerate() {
        let part = mesh.face_of.get(i).copied().unwrap_or(0) as usize;
        let key = (names.get(part).map_or("", String::as_str), colors.get(part).copied().flatten());
        runs.entry(key).or_default().push(*t);
    }
    let (mut tris, mut split, mut own) = (Vec::with_capacity(mesh.triangles.len()), vec![], false);
    for ((name, color), ts) in runs {
        let look = m.material_look(name).ok().flatten();
        let mat = match (color, look) {
            (None, None) => material(g, cat, 0),
            (None, Some(r)) => {
                own = true;
                look_material(g, cat, name, &r)
            }
            (Some(c), look) => {
                own = true;
                let name = format!("{name} #{c:06x}");
                match look {
                    Some(r) => look_material(g, cat, name.trim(), &ddc_model::material_look::Resolved { rgb: c, ..r }),
                    None => material(g, cat, tag_rgb([(c >> 16) as u8, (c >> 8) as u8, c as u8], false)),
                }
            }
        };
        split.push((mat, ts.len()));
        tris.extend(ts);
    }
    own.then_some((tris, split))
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

#[allow(clippy::too_many_arguments)]
fn add(g: &mut Gltf, m: &Model, mats: &Mats, o: &Owner, tag: u32, paint: Option<[u8; 3]>, pos: &[[f32; 3]], tris: &[[u32; 3]]) {
    let mat = material_of(g, o.cat, tag, paint, mats.row(o.at));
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
        "other" | "roof" | "stair" | "structure" => ed.sel_of_element(m.element).map_or("other", |s| crate::selection::category(ed, s)),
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
    build_shown(ed, name, None, ctl)
}

/// [`build_ctl`] without what `shown` leaves out.
pub fn build_shown(
    ed: &mut Editor,
    name: &str,
    shown: Option<Shown>,
    ctl: Option<&crate::jobs::Progress>,
) -> Result<Export, String> {
    let mut b = Steps::new(&ed.model, name)?;
    b.shown = shown;
    if let Some(c) = ctl {
        c.set_total(b.total);
    }
    with_export_view(ed, |ed| {
        while b.next < b.levels.len() {
            if let Some(c) = ctl {
                if c.is_cancelled() {
                    return Err(crate::jobs::CANCELLED.to_string());
                }
                c.set(b.done);
                c.set_detail(&b.levels[b.next].1);
            }
            b.level(ed)?;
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
    web_shown(cell, ed, name, None, c)
}

/// [`web_share`] without what `shown` leaves out.
pub fn web_shown(
    cell: &std::cell::RefCell<Option<Steps>>,
    ed: &mut Editor,
    name: &str,
    shown: Option<&Shown>,
    c: &crate::jobs::Progress,
) -> Result<Option<Export>, String> {
    let mut s = cell.borrow_mut();
    if s.is_none() {
        let mut b = Steps::new(&ed.model, name)?;
        b.shown = shown.cloned();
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
    // without the window nobody has connected the bodies of footings, ramps and the like
    scene3d::connect();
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

/// A glTF build that goes a level at a time, so a caller without threads (the browser) can
/// spread it over frames; it counts elements.
pub struct Steps {
    g: Gltf,
    mats: Mats,
    issues: Vec<String>,
    levels: Vec<(i64, String, f64)>,
    loose: HashSet<i64>,
    shown: Option<Shown>,
    /// Elements on each level, for the count.
    on_level: HashMap<i64, u64>,
    next: usize,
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
            shown: None,
            on_level,
            next: 0,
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

    /// One frame's share: levels until `budget` is spent (one at least), or, once they are all
    /// built, the model-wide part and the export. The editor is as it was between calls.
    pub fn some(&mut self, ed: &mut Editor, budget: std::time::Duration) -> Result<Option<Export>, String> {
        let t = web_time::Instant::now();
        with_export_view(ed, |ed| {
            if self.levels_done() {
                // the model-wide part sees the last level, as in one go
                if let Some(l) = self.levels.last() {
                    ed.level = l.0;
                    ed.reload().map_err(err)?;
                }
                return self.finish(ed).map(Some);
            }
            while !self.levels_done() {
                self.level(ed)?;
                if t.elapsed() >= budget {
                    break;
                }
            }
            Ok(None)
        })
    }

    /// The bodies of the next level; the editor must be in the export view.
    fn level(&mut self, ed: &mut Editor) -> Result<(), String> {
        let i = self.next;
        let (id, lname, _) = self.levels[i].clone();
        let (g, mats, shown) = (&mut self.g, &self.mats, self.shown.as_ref());
        ed.level = id;
        ed.reload().map_err(err)?;
        let dz = ed.elevation as f32;
        let texl = crate::mat_tex::layers(ed);
        let (scene, problems) = ed.scene_report();
        self.issues.extend(problems);
        for m in &scene.meshes {
            let m: &SceneMesh = m;
            // solids of all levels come with every level's report: added once below
            if (SOLID_BASE..SOLID_BASE + SOLID_SPAN).contains(&m.element) {
                continue;
            }
            let sel = ed.sel_of_element(m.element);
            // the pane that marks a filled opening in the view: its component is the door
            if matches!(sel, Some(Sel::Opening(o)) if ed.opening_filled.contains_key(&o)) {
                continue;
            }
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
            if left_out(shown, ed, &o) {
                continue;
            }
            add(
                g,
                &ed.model,
                mats,
                &o,
                tag,
                texl.paint_on(tag),
                &lift(&m.positions, dz),
                &m.triangles,
            );
        }
        for (p, _) in scene3d::parts(ed, id, true, false) {
            let is_loose = p.target.cat == Cat::Mesh && self.loose.contains(&p.target.id);
            if p.target.cat == Cat::Ext(EXT_SOLID) || (is_loose && i > 0) {
                continue;
            }
            let at = part_ref(p.target);
            if scene3d::stands_in(&ed.model, p.target) {
                let kind = at.map_or("element", |a| a.0);
                self.issues.push(format!("{kind} {}: cannot be built", p.target.id));
                continue;
            }
            let o = Owner {
                cat: part_category(ed, p.target, at),
                at,
                level: (!is_loose).then_some(lname.as_str()),
            };
            if left_out(shown, ed, &o) {
                continue;
            }
            let pos: Vec<[f32; 3]> = p.pos.iter().map(|v| [v.x, v.y, v.z + dz]).collect();
            let paint = at.and_then(|(t, id)| texl.outer_paint(t, id, p.tag));
            add(g, &ed.model, mats, &o, p.tag, paint, &pos, &p.tris);
        }
        if let Some(n) = self.on_level.get(&id) {
            self.done += n;
        }
        self.next += 1;
        Ok(())
    }

    /// The model-wide bodies (solids, masses, terrain, MEP, components) and the export.
    fn finish(&mut self, ed: &Editor) -> Result<Export, String> {
        let mut g = std::mem::replace(&mut self.g, Gltf::new(""));
        let mut issues = std::mem::take(&mut self.issues);
        let (mats, shown) = (&self.mats, self.shown.as_ref());
        let names: HashMap<i64, &str> = self.levels.iter().map(|l| (l.0, l.1.as_str())).collect();
    let m = &ed.model;

    let (solids, bad) = crate::solid_scene::parts(m, None, Default::default());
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
        if left_out(shown, ed, &o) {
            continue;
        }
        add(&mut g, m, mats, &o, p.tag, None, &p.pos, &p.tris);
    }

    let mut bodies = vec![];
    crate::mass_tools::scene_meshes(m, Default::default(), &mut bodies);
    for b in &bodies {
        let b: &SceneMesh = b;
        let o = Owner {
            cat: "mass",
            at: ed.sel_of_element(b.element).and_then(sel_ref),
            level: None,
        };
        if left_out(shown, ed, &o) {
            continue;
        }
        add(&mut g, m, mats, &o, b.tag, None, &b.positions, &b.triangles);
    }

    let topo = m.toposolids().map_err(err)?;
    g.copyright = ddc_io::site::web::export_credit(m);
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
        if left_out(shown, ed, &o) {
            continue;
        }
        add(&mut g, m, mats, &o, b.tag, None, &lift(&b.positions, dz), &b.triangles);
    }

    let info = m.mep_run_info().map_err(err)?;
    for b in m.mep_bodies(None).map_err(err)? {
        let Some(ri) = info.get(&b.run) else { continue };
        let o = Owner {
            cat: "mep",
            at: Some(("mep_run", b.run)),
            level: names.get(&ri.level).copied(),
        };
        if left_out(shown, ed, &o) {
            continue;
        }
        add(
            &mut g,
            m,
            mats,
            &o,
            tag_rgb(crate::mep3d::part_rgb(&b.part, ri.color), false),
            None,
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
    let loose = crate::selection::category(ed, Sel::Comp(0));
    let doors = door_components(m).map_err(err)?;
    // one node set per shared mesh and category
    let mut by: BTreeMap<(usize, &str), Vec<([f32; 16], Value)>> = BTreeMap::new();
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
        // the component of a door or window is that opening's body
        let door = doors.get(&i.id);
        let cat = door.map_or(loose, |d| if d.1 == "door" { "door" } else { "window" });
        let o = Owner {
            cat,
            at: Some(door.map_or(("comp", i.id), |d| ("opening", d.0))),
            level: comp_levels
                .get(&i.id)
                .copied()
                .flatten()
                .and_then(|l| names.get(&l).copied()),
        };
        if i.mesh < cs.meshes.len() && !left_out(shown, ed, &o) {
            let mut x = o.extras(m);
            if let Some(r) = recs.get(&i.id) {
                comp_extras(&mut x["ddc"], r);
            }
            by.entry((i.mesh, cat)).or_default().push((place, x));
        }
    }
    for (&(k, cat), places) in &by {
        let mat = material(&mut g, cat, 0);
        let name = format!("{cat} x{}", places.len());
        let at = mesh_positions(&cs.meshes[k]);
        match part_runs(&mut g, m, cat, &cs.meshes[k], (&cs.materials[k], &cs.colors[k])) {
            Some((tris, split)) => g.add_split_instances(&name, mat, (&at, &tris), split, places),
            None => g.add_instances(&name, mat, &at, &cs.meshes[k].triangles, places),
        };
    }

    let bars: i64 = m.sql().query_row("SELECT COUNT(*) FROM rebar_set", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if bars > 0 && shown.is_none() && !g.nodes.iter().any(|n| n.extras["ddc"]["table"] == "rebar_set") {
        issues.push(format!("{bars} reinforcement set(s) are left out: IFC carries them"));
    }
    issues.sort();
    issues.dedup();
    Ok(Export { gltf: g, issues })
}
}

/// Component -> the opening it fills and the kind of that opening.
pub(crate) fn door_components(m: &Model) -> Result<HashMap<i64, (i64, String)>, rusqlite::Error> {
    let sql = "SELECT l.comp, o.id, o.kind FROM opening_comp l JOIN opening o ON o.id=l.opening";
    let mut st = m.sql().prepare(sql)?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    rows.collect()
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
    fn family_parts_keep_their_colour_and_material_in_gltf() {
        let mut ed = Editor::new_in_memory().unwrap();
        let def = "family Two\nextrude A rect(0, 0, 1m, 1m) z(0, 1m) color(\"#FF0000\")\n\
            extrude B rect(2m, 0, 3m, 1m) z(0, 1m) mat(\"Steel\") color(\"#0000FF\")\n\
            extrude C rect(4m, 0, 5m, 1m) z(0, 1m) mat(\"Steel\")\ntype T\n";
        let fam = ed.model.load_family(def).unwrap();
        let ctype = ed.model.comp_types(fam).unwrap()[0].0;
        let level = ed.level;
        ed.model.add_component(&CompSpec::at(level, ctype, 0.0, 0.0)).unwrap();
        ed.reload().unwrap();
        let g = build(&mut ed, "t").unwrap().gltf;
        let back = glb_json(&ddc_io::gltf::write_glb(&g).unwrap());
        let n = back["nodes"].as_array().unwrap().iter().find(|n| n["extras"]["ddc"]["table"] == "comp").unwrap();
        let prims = back["meshes"][n["mesh"].as_u64().unwrap() as usize]["primitives"].as_array().unwrap();
        let mut seen = vec![];
        for p in prims {
            let m = &back["materials"][p["material"].as_u64().unwrap() as usize];
            let c: Vec<f64> = (0..3).map(|k| m["pbrMetallicRoughness"]["baseColorFactor"][k].as_f64().unwrap()).collect();
            seen.push((c, back["accessors"][p["indices"].as_u64().unwrap() as usize]["count"].as_u64().unwrap()));
        }
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen.iter().all(|s| s.1 == 36), "a box is 12 triangles: {seen:?}");
        for want in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
            assert!(seen.iter().any(|s| s.0 == want), "{want:?} in {seen:?}");
        }
        // the third body has the look of its material
        let steel = ed.model.material_look("Steel").unwrap().expect("steel has a look").rgb;
        let lin = srgb_to_linear(((steel >> 8) & 255) as f32 / 255.0);
        assert!(seen.iter().any(|s| (s.0[1] - f64::from(lin)).abs() < 1e-5 && lin > 0.0), "{seen:?}");
    }

    #[test]
    fn a_host_thickness_part_is_as_long_as_its_wall_in_gltf() {
        let mut ed = Editor::new_in_memory().unwrap();
        let def = r#"{"name": "Wall sleeve", "category": "generic", "host": "wall",
    "params": [{"name": "HostThickness", "type": "length", "scope": "instance", "unit": "mm", "default": 100}],
    "forms": [{"name": "Tube", "extrude": {"rect": ["-60mm", "1140mm", "60mm", "1260mm"]}, "dir": "y", "z": ["0", "HostThickness"]}],
    "types": [{"name": "D120", "values": {}}]}"#;
        let (fam, _) = ed.model.define_family_json(def).unwrap().unwrap();
        let ctype = ed.model.comp_types(fam).unwrap()[0].0;
        let level = ed.level;
        for (k, t) in [0.2, 0.365].into_iter().enumerate() {
            let wt = ed.model.add_wall_type(&format!("W{k}"), &[ddc_model::LayerSpec { material: "Brick".into(), thickness: t }]).unwrap();
            let y = k as f64 * 4.0;
            let spec = ddc_model::WallSpec { a: (0.0, y), b: (8.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            let w = ed.model.add_wall(&spec).unwrap();
            let mut s = CompSpec::at(level, ctype, 2.0, 0.0);
            s.host = ddc_model::CompHost::Wall(w);
            ed.model.add_component(&s).unwrap();
        }
        ed.reload().unwrap();
        let g = build(&mut ed, "t").unwrap().gltf;
        let back = glb_json(&ddc_io::gltf::write_glb(&g).unwrap());
        let mut seen: Vec<(f64, f64)> = back["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["extras"]["ddc"]["table"] == "comp")
            .map(|n| {
                let mesh = &back["meshes"][n["mesh"].as_u64().unwrap() as usize];
                let a = &back["accessors"][mesh["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize];
                let span = (0..3).map(|k| a["max"][k].as_f64().unwrap() - a["min"][k].as_f64().unwrap()).fold(0.0, f64::max);
                (n["extras"]["ddc"]["params"]["HostThickness"]["value"].as_f64().unwrap(), span)
            })
            .collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(seen.len(), 2);
        for ((param, span), want) in seen.into_iter().zip([0.2, 0.365]) {
            assert!((param - want).abs() < 1e-9 && (span - want).abs() < 1e-5, "param {param}, body {span}, wall {want}");
        }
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

    /// Terrain and surroundings from map services carry their credit in the file; a model without them has none.
    #[test]
    fn map_data_is_credited_in_the_file() {
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let mut ed = Editor::new_in_memory().unwrap();
        let plain = glb_json(&ddc_io::gltf::write_glb(&build(&mut ed, "t").unwrap().gltf).unwrap());
        assert!(plain["asset"].get("copyright").is_none());
        crate::site_map::demo_load(&mut ed).unwrap();
        let j = glb_json(&ddc_io::gltf::write_glb(&build(&mut ed, "t").unwrap().gltf).unwrap());
        let c = j["asset"]["copyright"].as_str().unwrap();
        assert!(c.contains("OpenStreetMap contributors, ODbL") && c.contains("Kartverket"), "{c}");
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
    fn a_curved_curtain_wall_is_curved_in_the_glb() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sec = ddc_model::MullionSection::Rect { w: 0.05, d: 0.1 };
        let id = ed
            .model
            .add_curtain_wall(&ddc_model::CurtainSpec {
                level: ed.level,
                name: "CW".into(),
                a: (0.0, 0.0),
                b: (8.0, 0.0),
                bulge: 0.4,
                base_offset: 0.0,
                height: 3.0,
                u: ddc_model::GridLines::Spacing(1.0),
                v: ddc_model::GridLines::Spacing(1.5),
                interior: sec,
                border: sec,
                lines: Default::default(),
                top: vec![],
            })
            .unwrap();
        ed.reload().unwrap();
        let g = build(&mut ed, "t").unwrap().gltf;
        let ys: Vec<f32> = g
            .nodes
            .iter()
            .filter(|n| n.extras["ddc"]["table"] == "curtain_wall" && n.extras["ddc"]["id"] == id)
            .flat_map(|n| g.meshes[n.mesh].positions.iter().map(|p| p[1] + n.translation[1]))
            .collect();
        let off = ys.iter().fold(0f32, |m, y| m.max(y.abs()));
        assert!((off - 1.6).abs() < 0.12, "the bodies stand {off} m off the chord");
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
    fn a_see_through_material_keeps_its_opacity_in_the_export() {
        let mut g = Gltf::new("t");
        for (set, out) in [(0.2, 0.22), (0.8, 0.82)] {
            let wall = material(&mut g, "wall", ddc_render::tag_see([128, 128, 128], set));
            assert!((g.materials[wall].color[3] - out).abs() < 1e-3, "{set}");
        }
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

/// Direct sunlight on a clear day, lux: what physically based renderers expect of a sun.
const SUN_LUX: f32 = 100_000.0;

/// What the open 3D view leaves out: hidden and isolated elements and categories. The section
/// box is not applied, and room markers are drawing aids, not bodies.
#[derive(Clone)]
pub struct Shown {
    vis: crate::isolate::Vis,
    cats_off: Vec<&'static str>,
}

impl Shown {
    fn hides(&self, ed: &Editor, cat: &str, at: Option<(&str, i64)>) -> bool {
        if matches!(cat, "room" | "room_sep" | "zone") {
            return true;
        }
        // the view's categories: everything it has no name for is "other"
        let c = match cat {
            "column" | "beam" => "structure",
            "sweep" | "skylight" | "soffit" | "roof_taper" => "roof",
            c => CATS.into_iter().find(|x| *x == c).unwrap_or("other"),
        };
        if self.cats_off.contains(&c) {
            return true;
        }
        let rest = !matches!(self.vis.temp, crate::isolate::Temp::Isolate(_));
        let Some((table, id)) = at else { return !rest };
        // a door or window goes with its wall, also on a level that is not the loaded one
        if table == "opening" {
            let wall = ed.model.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0));
            if wall.is_ok_and(|w| !self.vis.visible(ed, Sel::Wall(w))) {
                return true;
            }
        }
        match crate::section_view::sel_of(table, id).filter(|s| !matches!(s, Sel::Body(..))) {
            Some(s) => !self.vis.visible(ed, s),
            None => match crate::elem::by_table(table).map(|f| f.grips) {
                Some(crate::elem::Cap::Yes(k)) => !self.vis.part_visible((k, id)),
                _ => !rest,
            },
        }
    }
}

fn left_out(shown: Option<&Shown>, ed: &Editor, o: &Owner) -> bool {
    shown.is_some_and(|s| s.hides(ed, o.cat, o.at))
}

/// The open view as a render export takes it, captured when the command runs.
#[derive(Clone)]
pub struct RenderView {
    camera: ddc_render::OrbitCamera,
    /// Towards the sun; `None`: it is below the horizon.
    sun: Option<[f32; 3]>,
    /// The camera is relative to the active level, the bodies are absolute.
    elevation: f32,
    pub shown: Shown,
}

impl RenderView {
    pub fn of(a: &crate::shell::EditorApp) -> Self {
        // the same elements as `prepare_3d` shows, plus the open saved view's hidden set
        let mut vis = a.plan.b.vis.clone();
        vis.phase = crate::phase_ui::layer_3d(&a.ed);
        vis.gfx = crate::view_gfx_ui::layer(&a.ed, ddc_model::ViewKey::ThreeD);
        vis.range = None;
        vis.hidden.extend(a.view.nav.view_hidden.iter().copied());
        let cats_off = CATS
            .into_iter()
            .filter(|c| !a.view.nav.cat_visible(c) || vis.gfx.nav_hidden.iter().any(|h| h.as_str() == *c))
            .collect();
        Self {
            camera: a.view.camera.clone(),
            sun: view_sun(&a.view, a.ed.model.true_north_deg()),
            elevation: a.ed.elevation as f32,
            shown: Shown { vis, cats_off },
        }
    }
}

/// Towards the sun as the viewport lights the model: the render settings and the sky preset in
/// the realistic style, else the sun study, else the studio light.
fn view_sun(v: &crate::viewport::Viewport, north_deg: f64) -> Option<[f32; 3]> {
    use ddc_model::SunSetting;
    let plan = |d: [f32; 3]| {
        let (x, y) = ddc_model::true_north::plan_dir(north_deg, (f64::from(d[0]), f64::from(d[1])));
        [x as f32, y as f32, d[2]]
    };
    if v.nav.style == ddc_render::VisualStyle::Realistic {
        match &v.settings.sun {
            SunSetting::Place { lat, lon, date, hour, tz, dst } => {
                let d = crate::render_look::place_sun(*lat, *lon, date, *hour, *tz, *dst);
                return (d.z > 0.0).then(|| plan(d.to_array()));
            }
            SunSetting::Angle { azimuth, altitude } => {
                let d = crate::render_look::sun_dir(*azimuth, *altitude);
                return (d.z >= 0.0).then(|| plan(d.to_array()));
            }
            SunSetting::Sky => {
                if let (None, Some(p)) = (v.sun, v.sky) {
                    return Some(plan(p.to_sun().to_array()));
                }
            }
        }
    }
    match v.sun {
        Some(at) => at.to_sun().map(|d| plan(d.to_array())),
        // the light of `FrameUniforms::new`, seen from the model
        None => Some(Vec3::new(-0.62, -0.3, 0.85).normalize().to_array()),
    }
}

/// Every corner of every placed body's bounding box.
fn corners(g: &Gltf) -> Vec<Vec3> {
    let boxes: Vec<(Vec3, Vec3)> = g
        .meshes
        .iter()
        .map(|m| {
            m.positions.iter().map(|p| Vec3::from_array(*p)).fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(lo, hi), p| (lo.min(p), hi.max(p)),
            )
        })
        .collect();
    let mut out = vec![];
    for n in &g.nodes {
        let (lo, hi) = boxes[n.mesh];
        for k in 0..8 {
            let p = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            out.push(match n.matrix {
                Some(m) => Vec3::new(
                    m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
                    m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
                    m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
                ),
                None => p + Vec3::from_array(n.translation),
            });
        }
    }
    out
}

/// The current view as glTF camera and sun, so a renderer opens it framed and lit like the editor.
pub fn add_view(g: &mut Gltf, v: &RenderView) {
    let cam = &v.camera;
    if cam.distance.is_finite() && cam.distance > 0.01 && cam.fov_y.is_finite() && cam.fov_y > 0.0 {
        let lift = Vec3::new(0.0, 0.0, v.elevation);
        let target = cam.target + lift;
        let mut eye = cam.render_eye() + lift;
        let ahead = (target - eye).normalize_or_zero();
        let depths: Vec<f32> = corners(g).iter().map(|p| (*p - eye).dot(ahead)).collect();
        let mut far = depths.iter().copied().fold(2.0 * eye.distance(target), f32::max);
        // an orthographic eye has no viewpoint of its own: it steps back until everything is ahead
        let near = depths.iter().copied().fold(0.0, f32::min);
        if cam.ortho && near < 0.0 {
            eye += ahead * (near - 1.0);
            far += 1.0 - near;
        }
        g.camera = Some(ddc_io::gltf::Camera {
            name: "View".into(),
            eye: eye.to_array(),
            target: target.to_array(),
            up: cam.up().to_array(),
            yfov: cam.fov_y.min(3.0),
            aspect: None,
            znear: 0.1,
            zfar: far * 1.05 + 10.0,
            ortho_half_height: cam.ortho.then(|| cam.distance * (cam.fov_y * 0.5).tan()),
        });
    }
    g.sun = v.sun.map(|to_sun| ddc_io::gltf::Sun { to_sun, color: [1.0, 0.96, 0.9], lux: SUN_LUX });
}
