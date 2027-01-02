// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Neutral triangle exchange: every mesh writer (STL, OBJ, DXF)
//! takes a [`MeshSet`], every mesh reader (glTF, STEP, STL, OBJ) returns one, and
//! [`import_into`] is the only way such a set enters the model.

use std::collections::{HashMap, HashSet};

use ddc_model::Model;
use rusqlite::{params, OptionalExtension};

use crate::job::{Progress, CANCELLED};

/// Category of imported parts a reader cannot classify.
pub const GENERIC: &str = "Generic Model";

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// Linear RGBA, 0..1.
    pub rgba: [f32; 4],
}

/// One element: world positions in metres, Z up; triangles counter-clockwise from outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// `<table>:<id>` for a model element; a source-stable key for a read part.
    pub key: String,
    pub name: String,
    pub category: String,
    pub level: Option<String>,
    pub material: Option<usize>,
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl Part {
    pub fn bbox(&self) -> Option<([f64; 3], [f64; 3])> {
        bbox_of(self.triangles.iter().flatten().map(|&i| self.positions[i as usize]))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshSet {
    pub materials: Vec<Material>,
    pub parts: Vec<Part>,
}

fn bbox_of(pts: impl Iterator<Item = [f64; 3]>) -> Option<([f64; 3], [f64; 3])> {
    let mut b: Option<([f64; 3], [f64; 3])> = None;
    for p in pts {
        let e = b.get_or_insert((p, p));
        for k in 0..3 {
            e.0[k] = e.0[k].min(p[k]);
            e.1[k] = e.1[k].max(p[k]);
        }
    }
    b
}

/// Linear 0..1 to 8-bit sRGB.
pub fn linear_to_srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// 8-bit sRGB to linear 0..1.
pub fn srgb8_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl MeshSet {
    /// Material by name; a repeated name returns the first one.
    pub fn material(&mut self, name: &str, rgba: [f32; 4]) -> usize {
        if let Some(i) = self.materials.iter().position(|m| m.name == name) {
            return i;
        }
        self.materials.push(Material {
            name: name.into(),
            rgba,
        });
        self.materials.len() - 1
    }

    /// Adds a part with at least one valid triangle; triangles with an index out of range or
    /// a non-finite corner are dropped. Returns false when nothing was left to add.
    pub fn push(&mut self, mut p: Part) -> bool {
        let n = p.positions.len();
        let ok = |t: &[u32; 3], pos: &[[f64; 3]]| {
            t.iter().all(|&i| (i as usize) < n)
                && t.iter().all(|&i| pos[i as usize].iter().all(|c| c.is_finite()))
        };
        let pos = std::mem::take(&mut p.positions);
        p.triangles.retain(|t| ok(t, &pos));
        p.positions = pos;
        if p.triangles.is_empty() {
            return false;
        }
        if p.material.is_some_and(|m| m >= self.materials.len()) {
            p.material = None;
        }
        self.parts.push(p);
        true
    }

    pub fn triangle_count(&self) -> usize {
        self.parts.iter().map(|p| p.triangles.len()).sum()
    }

    /// Bounding box of every used vertex.
    pub fn bbox(&self) -> Option<([f64; 3], [f64; 3])> {
        bbox_of(self.parts.iter().flat_map(|p| {
            p.triangles
                .iter()
                .flatten()
                .map(move |&i| p.positions[i as usize])
        }))
    }

    /// Only the parts whose key is in `keys`; materials stay as they are.
    pub fn only(&self, keys: &HashSet<String>) -> MeshSet {
        MeshSet {
            materials: self.materials.clone(),
            parts: self
                .parts
                .iter()
                .filter(|p| keys.contains(&p.key))
                .cloned()
                .collect(),
        }
    }

    /// Flattens a glTF export scene: node placement applied, element key from the node extras
    /// (`ddc.table`/`ddc.id`), several nodes of one element merged into one part.
    pub fn from_gltf(s: &crate::gltf::Scene) -> MeshSet {
        let mut out = MeshSet::default();
        for m in &s.materials {
            out.material(&m.name, m.color);
        }
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for (ni, n) in s.nodes.iter().enumerate() {
            let Some(mesh) = s.meshes.get(n.mesh) else {
                continue;
            };
            let d = &n.extras["ddc"];
            let key = match (d["table"].as_str(), d["id"].as_i64()) {
                (Some(t), Some(id)) => format!("{t}:{id}"),
                _ => format!("node:{ni}"),
            };
            let place = |p: &[f32; 3]| -> [f64; 3] {
                let v = p.map(f64::from);
                match &n.matrix {
                    Some(m) => {
                        let m = m.map(f64::from);
                        [0, 1, 2].map(|r| m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r])
                    }
                    None => [0, 1, 2].map(|k| v[k] + f64::from(n.translation[k])),
                }
            };
            let flip = n.matrix.is_some_and(|m| det3(&m) < 0.0);
            let i = *by_key.entry(key.clone()).or_insert_with(|| {
                out.parts.push(Part {
                    key,
                    name: n.name.clone(),
                    category: d["category"].as_str().unwrap_or(GENERIC).to_string(),
                    level: d["level"].as_str().map(str::to_string),
                    material: Some(mesh.material).filter(|&m| m < s.materials.len()),
                    ..Default::default()
                });
                out.parts.len() - 1
            });
            let p = &mut out.parts[i];
            let base = p.positions.len() as u32;
            p.positions.extend(mesh.positions.iter().map(place));
            p.triangles.extend(mesh.triangles.iter().map(|t| {
                let t = if flip { [t[0], t[2], t[1]] } else { *t };
                t.map(|k| k + base)
            }));
        }
        out.parts.retain(|p| !p.triangles.is_empty());
        out
    }

    /// Model-level bodies, for callers without the editor (the `ddc` CLI): imported meshes,
    /// layered bodies after joins, structure, stairs, components, terrain and MEP runs: the
    /// bodies the 3D view draws. Returns the set and warnings that count what is left out.
    pub fn from_model(m: &Model) -> Result<(MeshSet, Vec<String>), String> {
        Self::from_model_with(m, false)
    }

    /// [`MeshSet::from_model`] with the reinforcing bars as parts of their own when asked for.
    pub fn from_model_with(m: &Model, rebar: bool) -> Result<(MeshSet, Vec<String>), String> {
        let e = |e: ddc_model::Error| e.to_string();
        let mut out = MeshSet::default();
        let mut warns = vec![];
        let levels: HashMap<i64, String> = m
            .level_list()
            .map_err(e)?
            .into_iter()
            .map(|l| (l.0, l.1))
            .collect();
        let db = m.sql();
        let level_of = |table: &str, id: i64| -> Option<String> {
            // an opening stands on the level of its wall
            let sql = match table {
                "opening" => "SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1".to_string(),
                _ => format!("SELECT level FROM {table} WHERE id=?1"),
            };
            let lv: Option<i64> = db
                .query_row(&sql, [id], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
                .flatten();
            lv.and_then(|l| levels.get(&l).cloned())
        };
        let ids = |table: &str| -> Vec<i64> {
            let Ok(mut st) = db.prepare(&format!("SELECT id FROM {table} ORDER BY id")) else {
                return vec![];
            };
            st.query_map([], |r| r.get(0))
                .map(|r| r.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };
        let add = |out: &mut MeshSet, table: &str, id: i64, cat: &str, mesh: &ddc_geom::mesh::Mesh, name: String| {
            let mat = out.material(cat, category_rgba(cat));
            out.push(Part {
                key: format!("{table}:{id}"),
                name,
                category: cat.to_string(),
                level: level_of(table, id),
                material: Some(mat),
                positions: mesh.positions.iter().map(|v| [v.x, v.y, v.z]).collect(),
                triangles: mesh.triangles.clone(),
            })
        };
        for im in m.imported_meshes(None).map_err(e)? {
            let cat = if im.category.trim().is_empty() {
                GENERIC.to_string()
            } else {
                im.category.clone()
            };
            add(&mut out, "mesh", im.id, &cat, &im.mesh, im.name.clone());
        }
        let bodies = [
            ("wall", "wall"),
            ("slab", "floor"),
            ("roof", "roof"),
            ("col", "column"),
            ("beam", "beam"),
            ("curtain_wall", "curtain"),
            ("mass", "mass"),
        ];
        let mut failed = 0usize;
        let hidden = m.mass_operands().map_err(e)?;
        for (table, cat) in bodies {
            // one pass per table: shared level footprints and member bodies, not one per element
            for (id, parts) in m.joined_parts_all(table).map_err(e)? {
                if table == "mass" && hidden.contains(&id) {
                    continue;
                }
                let parts = match parts {
                    Ok(p) => p,
                    Err(_) => {
                        failed += 1;
                        continue;
                    }
                };
                let mut mesh = ddc_geom::mesh::Mesh {
                    positions: vec![],
                    triangles: vec![],
                    face_of: vec![],
                };
                for (_, b) in parts {
                    let pm = b.to_mesh();
                    let base = mesh.positions.len() as u32;
                    mesh.positions.extend(pm.positions);
                    mesh.triangles.extend(pm.triangles.iter().map(|t| t.map(|k| k + base)));
                }
                if !add(&mut out, table, id, cat, &mesh, format!("{cat} {id}")) {
                    failed += 1;
                }
            }
        }
        for id in ids("ceiling") {
            match m.ceiling_mesh(id) {
                Ok(mesh) if add(&mut out, "ceiling", id, "ceiling", &mesh, format!("ceiling {id}")) => {}
                _ => failed += 1,
            }
        }
        // runs with their fittings and insulation
        let mut runs: std::collections::BTreeMap<i64, Vec<ddc_geom::mesh::Mesh>> = Default::default();
        for b in m.mep_bodies(None).map_err(e)? {
            if b.part != ddc_model::MepPart::Lining {
                runs.entry(b.run).or_default().push(b.mesh);
            }
        }
        for (id, ms) in runs {
            add(&mut out, "mep_run", id, "mep", &ddc_geom::mep::merge(&ms), format!("mep {id}"));
        }
        // footings, rafts, braces, trusses, beam systems, gridshells, steel connections
        for (kind, id, mesh) in m.struct_meshes(None).map_err(e)? {
            let table = if kind == "footing" { "iso_footing" } else { kind };
            if !add(&mut out, table, id, "structure", &mesh, format!("{} {id}", kind.replace('_', " "))) {
                failed += 1;
            }
        }
        type Build = fn(&Model, i64) -> Result<Vec<ddc_geom::mesh::Mesh>, ddc_model::Error>;
        let more: [(&str, Build); 6] = [
            ("stair", Model::stair_meshes),
            ("railing", Model::railing_meshes),
            ("ramp", Model::ramp_meshes),
            ("shell_elem", |m, id| Ok(m.shell_elem_mesh(id)?.layers)),
            ("panel_system", |m, id| m.panel_system_geom(id).map(|g| [g.glass, g.frames].concat())),
            ("toposolid", |m, id| Ok(m.topo_pieces_shared(id)?.iter().map(|p| p.mesh.clone()).collect())),
        ];
        for (table, build) in more {
            for id in ids(table) {
                let mesh = build(m, id).map(|v| ddc_geom::mep::merge(&v));
                match mesh {
                    Ok(mesh) if add(&mut out, table, id, table, &mesh, format!("{} {id}", table.replace('_', " "))) => {}
                    _ => failed += 1,
                }
            }
        }
        for (kind, id, mesh, _) in m.roof_edge_bodies(None).map_err(e)? {
            add(&mut out, kind, id, "roof_edge", &mesh, format!("{} {id}", kind.replace('_', " ")));
        }
        let doors: HashMap<i64, String> = {
            let sql = "SELECT l.comp, o.kind FROM opening_comp l JOIN opening o ON o.id=l.opening";
            let mut st = db.prepare(sql).map_err(|x| x.to_string())?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|x| x.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|x| x.to_string())?
        };
        let cs = m.component_scene(ddc_model::Lod::Fine, None).map_err(e)?;
        for i in &cs.instances {
            let Some(own) = cs.meshes.get(i.mesh) else { continue };
            let mut mesh = (**own).clone();
            for p in &mut mesh.positions {
                let (x, y, z) = i.apply((p.x, p.y, p.z));
                *p = ddc_geom::v3(x, y, z);
            }
            if i.placement.mirror {
                mesh.triangles.iter_mut().for_each(|t| t.swap(1, 2));
            }
            let cat = doors.get(&i.id).map_or("comp", |k| if k == "door" { "door" } else { "window" });
            add(&mut out, "comp", i.id, cat, &mesh, format!("{cat} {}", i.id));
        }
        // plain doors and windows, at the detail the 3D view shows
        let lod = m.view_lod(ddc_model::ViewKey::ThreeD).unwrap_or(ddc_model::Lod::Medium);
        let fills = m.plain_opening_fills(lod).map_err(e)?;
        for f in &fills {
            let cat = if f.door { "door" } else { "window" };
            add(&mut out, "opening", f.opening, cat, &f.mesh, format!("{cat} {}", f.opening));
        }
        // solids and freeform patches are model bodies too: every mesh export carries them
        crate::exact::model::add_solids(m, &mut out)?;
        // family components, at the detail the 3D view shows; one that is a solid's copy is written there
        let solid_comps: Vec<i64> = {
            let mut st = db.prepare("SELECT comp FROM solid_comp").map_err(|x| x.to_string())?;
            let rows = st.query_map([], |r| r.get(0)).map_err(|x| x.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|x| x.to_string())?
        };
        for rec in m.component_records(None).map_err(e)? {
            if solid_comps.contains(&rec.id) {
                continue;
            }
            let Ok((_, _, built)) = m.component_built(rec.id, lod) else {
                failed += 1;
                continue;
            };
            let mut mesh = built.mesh;
            for v in &mut mesh.positions {
                let (x, y, z) = rec.placement.apply((v.x, v.y, v.z));
                (v.x, v.y, v.z) = (x, y, z);
            }
            // a mirrored body keeps its faces outward
            if rec.placement.mirror {
                mesh.triangles.iter_mut().for_each(|t| t.swap(1, 2));
            }
            if !add(&mut out, "comp", rec.id, rec.category, &mesh, format!("{}:{}", rec.family, rec.type_name)) {
                failed += 1;
            }
        }
        if failed > 0 {
            warns.push(format!("{failed} element(s) have no body to export"));
        }
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        let plain = count("SELECT COUNT(*) FROM opening WHERE kind<>'void' AND id NOT IN (SELECT opening FROM opening_comp)");
        let bare = plain - fills.len() as i64;
        if bare > 0 {
            warns.push(format!("{bare} door or window opening(s) in a wall too thin for a frame are written as holes only"));
        }
        let bars = count("SELECT COUNT(*) FROM rebar_set");
        if rebar && bars > 0 {
            for (set, mesh) in m.rebar_meshes(None, None).map_err(e)? {
                add(&mut out, "rebar_set", set, "rebar", &mesh, format!("reinforcement {set}"));
            }
        } else if bars > 0 {
            warns.push(format!("{bars} reinforcement set(s) are left out: IFC carries them"));
        }
        Ok((out, warns))
    }
}

/// Extensions [`read_file`] takes.
pub const READ_EXTS: [&str; 6] = ["glb", "gltf", "step", "stp", "stl", "obj"];

/// Largest extent (in file units) above which a unitless file (STL, OBJ) is read as
/// millimetres: a 500 m part is unlikely, a 500 mm one is common.
const MM_GUESS: f64 = 500.0;

/// Unitless file read in metres, then turned to millimetres when its size says so.
fn guess_units(
    mut set: MeshSet,
    mut warns: Vec<String>,
    name: &str,
) -> (MeshSet, Vec<String>) {
    let Some((lo, hi)) = set.bbox() else {
        return (set, warns);
    };
    let ext = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
    if ext > MM_GUESS {
        for p in &mut set.parts {
            for v in &mut p.positions {
                *v = v.map(|c| c / 1000.0);
            }
        }
        warns.push(format!(
            "{name} has no units; read as millimetres (largest size {ext:.0})"
        ));
    } else {
        warns.push(format!("{name} has no units; read as metres"));
    }
    (set, warns)
}

/// Any mesh file by extension. STL and OBJ carry no units beyond the note this program writes
/// into them; without it see [`MM_GUESS`].
pub fn read_file(
    path: &std::path::Path,
    progress: Option<&Progress>,
) -> Result<(MeshSet, Vec<String>), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match ext.as_str() {
        "glb" | "gltf" => crate::gltf::read_file(path, progress),
        "step" | "stp" => crate::step::read_file(path, progress),
        "stl" => {
            let (s, w, noted) = crate::stl::read_noted(path, Units::Metre, progress)?;
            Ok(if noted { (s, w) } else { guess_units(s, w, &name) })
        }
        "obj" => {
            let o = crate::obj::ObjOptions::default();
            let (s, w, noted) = crate::obj::read_noted(path, o, progress)?;
            Ok(if noted { (s, w) } else { guess_units(s, w, &name) })
        }
        e => Err(format!(
            "{name}: .{e} is not a mesh format (expected {})",
            READ_EXTS.map(|x| format!(".{x}")).join(", ")
        )),
    }
}

fn det3(m: &[f32; 16]) -> f32 {
    m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2])
        + m[8] * (m[1] * m[6] - m[5] * m[2])
}

/// Neutral colours (linear) per category for sets without their own materials.
pub fn category_rgba(cat: &str) -> [f32; 4] {
    let c = match cat {
        "wall" => [0.80, 0.79, 0.76],
        "door" => [0.55, 0.38, 0.24],
        "window" | "curtain" => [0.62, 0.80, 0.90],
        "floor" | "ceiling" => [0.65, 0.65, 0.67],
        "roof" => [0.55, 0.35, 0.30],
        _ => [0.70, 0.70, 0.70],
    };
    [c[0], c[1], c[2], 1.0]
}

/// Length units of a mesh file without its own unit (STL, OBJ).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Units {
    #[default]
    Metre,
    Millimetre,
}

impl Units {
    /// File units per metre.
    pub fn per_metre(self) -> f64 {
        match self {
            Units::Metre => 1.0,
            Units::Millimetre => 1000.0,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "m" | "metre" | "meter" | "metres" | "meters" => Some(Units::Metre),
            "mm" | "millimetre" | "millimeter" | "millimetres" | "millimeters" => Some(Units::Millimetre),
            _ => None,
        }
    }
}

/// What [`import_into`] wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportStats {
    pub meshes: usize,
    pub triangles: usize,
    pub materials: usize,
    /// Mesh row ids, in part order.
    pub ids: Vec<i64>,
}

fn rgb_int(rgba: [f32; 4]) -> i64 {
    let c = rgba.map(linear_to_srgb8);
    (i64::from(c[0]) << 16) | (i64::from(c[1]) << 8) | i64::from(c[2])
}

/// Writes `set` as generic meshes in one undo step. Each part goes to the highest level at or
/// below its lowest point (the lowest level when below all; no level in a model without
/// levels), keeps its name, gets its material as an element material, and props
/// `Source` (file name), `SourceKey`, `SourceName`. Cancelling through `progress` before the
/// commit leaves the model as it was.
pub fn import_into(
    m: &mut Model,
    set: &MeshSet,
    source: &str,
    progress: Option<&Progress>,
) -> Result<ImportStats, String> {
    if set.parts.is_empty() {
        return Err(format!("{source}: the file has no triangles to import"));
    }
    let mut levels: Vec<(i64, f64)> = m
        .level_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|l| (l.0, l.2))
        .collect();
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));
    let level_for = |zmin: f64| -> Option<i64> {
        levels
            .iter()
            .rev()
            .find(|l| l.1 <= zmin + 1e-6)
            .or(levels.first())
            .map(|l| l.0)
    };
    if let Some(p) = progress {
        p.phase("job.stage.commit", 0.8, 1.0);
        p.set_bytes(false);
        p.set_total(set.parts.len() as u64);
        p.set(0);
        if p.is_cancelled() {
            return Err(CANCELLED.into());
        }
    }
    let used: Vec<bool> = (0..set.materials.len())
        .map(|i| set.parts.iter().any(|p| p.material == Some(i)))
        .collect();
    let res = m.batch_walls_edit("wall_import_mesh", |db, snaps| {
        snaps.watermark(db, "material")?;
        snaps.watermark(db, "mesh_material")?;
        let mut st = ImportStats::default();
        let mut mat_names = vec![];
        for (i, mat) in set.materials.iter().enumerate() {
            let name: String = mat.name.trim().chars().take(120).collect();
            let name = if name.is_empty() {
                format!("Material {}", i + 1)
            } else {
                name
            };
            if used[i] {
                let have: Option<i64> = db
                    .query_row("SELECT id FROM material WHERE name=?1", [&name], |r| r.get(0))
                    .optional()?;
                if have.is_none() {
                    db.execute(
                        "INSERT INTO material(name,color,hatch,note) VALUES (?1,?2,?3,'')",
                        params![name, rgb_int(mat.rgba), ddc_model::material_default_hatch(&name)],
                    )?;
                    st.materials += 1;
                }
            }
            mat_names.push(name);
        }
        for (k, p) in set.parts.iter().enumerate() {
            if progress.is_some_and(|p| p.is_cancelled()) {
                return Err(ddc_model::Error::Invalid(CANCELLED.into()));
            }
            let zmin = p.bbox().map_or(0.0, |b| b.0[2]);
            let mut pb = Vec::with_capacity(p.positions.len() * 24);
            for v in &p.positions {
                for c in v {
                    pb.extend_from_slice(&c.to_le_bytes());
                }
            }
            let ib: Vec<u8> = p.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
            let cat = if p.category.trim().is_empty() {
                GENERIC
            } else {
                p.category.as_str()
            };
            let name = if p.name.trim().is_empty() {
                format!("{cat} {}", k + 1)
            } else {
                p.name.clone()
            };
            db.execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,?2,?3,?4,?5)",
                params![level_for(zmin), cat, name, pb, ib],
            )?;
            let id = db.last_insert_rowid();
            for (key, val) in [("Source", source), ("SourceKey", p.key.as_str()), ("SourceName", p.name.as_str())] {
                if !val.is_empty() {
                    db.execute(
                        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('mesh',?1,?2,?3,'')",
                        params![id, key, val],
                    )?;
                }
            }
            if let Some(mi) = p.material {
                db.execute(
                    "INSERT INTO mesh_material(scope,key,material) VALUES ('element',?1,?2)",
                    params![id.to_string(), mat_names[mi]],
                )?;
            }
            st.meshes += 1;
            st.triangles += p.triangles.len();
            st.ids.push(id);
            if let Some(p) = progress {
                p.set(k as u64 + 1);
            }
        }
        Ok(st)
    });
    match res {
        Ok(st) => {
            if let Some(p) = progress {
                p.finish();
            }
            Ok(st)
        }
        Err(ddc_model::Error::Invalid(s)) if s == CANCELLED => Err(CANCELLED.into()),
        Err(e) => Err(format!("{source}: could not write the meshes: {e}")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn cube(key: &str, at: [f64; 3]) -> Part {
        let mut p = Part {
            key: key.into(),
            name: key.into(),
            category: "box".into(),
            ..Default::default()
        };
        for i in 0..8u32 {
            p.positions.push([
                at[0] + f64::from(i & 1),
                at[1] + f64::from((i >> 1) & 1),
                at[2] + f64::from((i >> 2) & 1),
            ]);
        }
        p.triangles = vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
            [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ];
        p
    }

    pub(crate) fn two_cubes() -> MeshSet {
        let mut s = MeshSet::default();
        let red = s.material("red", [1.0, 0.0, 0.0, 1.0]);
        let mut a = cube("wall:1", [0.0, 0.0, 0.0]);
        a.material = Some(red);
        assert!(s.push(a));
        assert!(s.push(cube("mesh:2", [3.0, 0.0, 1.0])));
        s
    }

    /// Seconds `MeshSet::from_model` takes for `n` isolated columns or walls on one level.
    fn from_model_secs(walls: bool, n: usize) -> f64 {
        use ddc_model::{ColumnSpec, LayerSpec, MemberShape, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let top = m.add_level("L1", 3.0).unwrap();
        let wt = m
            .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
            .unwrap();
        let mt = m
            .add_member_type("C30", &MemberShape::Rect { b: 0.3, h: 0.4 }, "concrete")
            .unwrap();
        let side = (n as f64).sqrt().ceil() as usize;
        let at = |i: usize| ((i % side) as f64 * 3.0, (i / side) as f64 * 3.0);
        if walls {
            let ws: Vec<WallSpec> = (0..n)
                .map(|i| WallSpec {
                    a: at(i),
                    b: (at(i).0 + 2.0, at(i).1),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: None,
                })
                .collect();
            m.add_walls(&ws).unwrap();
        } else {
            for i in 0..n {
                m.add_column(&ColumnSpec {
                    level: lv,
                    top_level: Some(top),
                    member_type: mt,
                    structural: true,
                    at: at(i),
                    base_offset: 0.0,
                    top_offset: 0.0,
                    rotation: 0.0,
                    top_at: None,
                })
                .unwrap();
            }
        }
        let t = web_time::Instant::now();
        let (set, warns) = MeshSet::from_model(&m).unwrap();
        let secs = t.elapsed().as_secs_f64();
        assert_eq!(set.parts.len(), n, "one body per element");
        let _ = warns;
        secs
    }

    /// Scaling, not wall-clock: `factor` times the elements must cost about `factor` times the
    /// time. One element at a time over the whole model (the old behaviour) costs `factor`^2.
    fn assert_scales_linearly(walls: bool, n: usize, factor: usize, limit: f64) {
        let best = |n: usize| (0..3).map(|_| from_model_secs(walls, n)).fold(f64::MAX, f64::min);
        let small = best(n);
        let big = best(n * factor);
        let ratio = big / small.max(0.02);
        eprintln!("from_model {} n={n}: {small:.3} s, n={}: {big:.3} s, ratio {ratio:.1}",
            if walls { "walls" } else { "columns" }, n * factor);
        assert!(
            ratio < limit,
            "{}x the elements took {ratio:.1}x the time ({small:.3} s -> {big:.3} s), limit {limit}x",
            factor
        );
    }

    #[test]
    fn from_model_columns_scale_linearly() {
        // linear is about 4x for 4x the columns, quadratic about 16x
        assert_scales_linearly(false, 100, 4, 8.0);
    }

    #[test]
    fn from_model_walls_on_one_level_scale_linearly() {
        // linear is about 4x for 4x the walls, quadratic about 16x or worse
        assert_scales_linearly(true, 40, 4, 8.0);
    }

    #[test]
    fn from_model_bodies_match_one_call_per_element() {
        use ddc_model::{ColumnSpec, LayerSpec, MemberShape, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let top = m.add_level("L1", 3.0).unwrap();
        let wt = m
            .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
            .unwrap();
        let mt = m
            .add_member_type("C30", &MemberShape::Rect { b: 0.3, h: 0.4 }, "concrete")
            .unwrap();
        let p = [(0., 0.), (6., 0.), (6., 4.), (0., 4.)];
        let ws: Vec<WallSpec> = (0..4)
            .map(|i| WallSpec {
                a: p[i],
                b: p[(i + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .collect();
        let ids = m.add_walls(&ws).unwrap();
        for at in [(1.0, 1.0), (3.0, 0.0)] {
            m.add_column(&ColumnSpec {
                level: lv,
                top_level: Some(top),
                member_type: mt,
                structural: true,
                at,
                base_offset: 0.0,
                top_offset: 0.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        }
        let (set, warns) = MeshSet::from_model(&m).unwrap();
        let _ = warns;
        assert_eq!(set.parts.len(), 6);
        for id in ids {
            let part = set.parts.iter().find(|p| p.key == format!("wall:{id}")).unwrap();
            let mut tris = 0;
            for (_, b) in m.joined_parts("wall", id).unwrap() {
                tris += b.to_mesh().triangles.len();
            }
            assert_eq!(part.triangles.len(), tris, "wall {id}");
        }
    }

    /// A footing alone is a body of the model: OBJ carries it.
    #[test]
    fn a_footing_reaches_the_obj_file() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let id = m
            .add_footing(&ddc_model::FootingSpec {
                level,
                column: None,
                at: (1.0, 2.0),
                rotation: 0.0,
                round: false,
                steps: vec![ddc_model::FootingStep { w: 1.2, l: 1.4, h: 0.5 }],
                top_offset: 0.0,
                material: "Concrete".into(),
            })
            .unwrap();
        let (set, warns) = MeshSet::from_model(&m).unwrap();
        let part = set.parts.iter().find(|p| p.key == format!("iso_footing:{id}"));
        let part = part.unwrap_or_else(|| panic!("no footing among {} bodies, warnings {warns:?}", set.parts.len()));
        assert_eq!(part.level.as_deref(), Some("L0"));
        let (lo, hi) = set.bbox().unwrap();
        assert!((hi[0] - lo[0] - 1.2).abs() < 1e-9 && (hi[1] - lo[1] - 1.4).abs() < 1e-9 && (hi[2] - lo[2] - 0.5).abs() < 1e-9);
        let (obj, _) = crate::obj::write(&set, "m.mtl", crate::obj::ObjOptions { units: Units::Metre, y_up: false }).unwrap();
        assert!(obj.lines().any(|l| l.starts_with("f ")), "no face in the file");
    }

    #[test]
    fn push_drops_bad_triangles_and_counts() {
        let mut s = two_cubes();
        let mut bad = cube("x", [0.0; 3]);
        bad.triangles = vec![[0, 1, 99]];
        assert!(!s.push(bad));
        assert_eq!(s.triangle_count(), 24);
        assert_eq!(s.bbox(), Some(([0.0, 0.0, 0.0], [4.0, 1.0, 2.0])));
        let only: HashSet<String> = ["mesh:2".to_string()].into();
        assert_eq!(s.only(&only).triangle_count(), 12);
    }

    #[test]
    fn import_writes_one_undo_step_with_materials_and_levels() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let l1 = m.add_level("L1", 1.0).unwrap();
        let st = import_into(&mut m, &two_cubes(), "two.glb", None).unwrap();
        assert_eq!((st.meshes, st.triangles, st.materials), (2, 24, 1));
        let ms = m.imported_meshes(None).unwrap();
        assert_eq!(ms[0].level, Some(l0));
        assert_eq!(ms[1].level, Some(l1));
        assert_eq!(ms[0].name, "wall:1");
        let (own, _) = m.mesh_material_of(ms[0].id).unwrap();
        assert_eq!(own.as_deref(), Some("red"));
        let props = m.props("mesh", ms[1].id).unwrap();
        assert!(props.iter().any(|p| p.0 == "SourceKey"));
        m.undo().unwrap();
        assert!(m.imported_meshes(None).unwrap().is_empty());
    }

    #[test]
    fn cancelled_import_leaves_the_model_alone() {
        let mut m = Model::open(":memory:").unwrap();
        let p = Progress::new();
        p.cancel();
        let r = import_into(&mut m, &two_cubes(), "x.stl", Some(&p));
        assert_eq!(r, Err(CANCELLED.to_string()));
        assert!(m.imported_meshes(None).unwrap().is_empty());
    }

    #[test]
    fn empty_set_is_a_clear_error() {
        let mut m = Model::open(":memory:").unwrap();
        let e = import_into(&mut m, &MeshSet::default(), "a.obj", None).unwrap_err();
        assert!(e.contains("no triangles"), "{e}");
    }

    /// Plain doors and windows stand in their holes: raised and off-axis walls, arcs, leaning walls.
    #[test]
    fn from_model_carries_the_leaves_and_panes_of_plain_openings() {
        use ddc_model::{LayerSpec, OpeningSpec, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 3.0).unwrap();
        let wall_type = m
            .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.3 }])
            .unwrap();
        let mut wall = |y: f64, offset0| {
            m.add_wall(&WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.5, height: 3.0, wall_type, offset0 })
                .unwrap()
        };
        let (plain, side, leaning) = (wall(0.0, None), wall(5.0, Some(0.0)), wall(10.0, None));
        m.set_wall_lean(leaning, ddc_geom::wall_lean::Lean::new(0.2, 1.0)).unwrap();
        let hole = |along: f64, sill: f64, kind: &str| OpeningSpec { along, width: 1.0, sill, height: 1.5, kind: kind.into() };
        let door = m.add_opening(plain, &hole(1.0, 0.0, "door")).unwrap();
        let window = m.add_opening(side, &hole(3.0, 0.9, "window")).unwrap();
        let tilted = m.add_opening(leaning, &hole(3.0, 0.9, "window")).unwrap();
        let void = m.add_opening(plain, &hole(4.0, 0.0, "void")).unwrap();
        let (set, warns) = MeshSet::from_model(&m).unwrap();
        assert!(!warns.iter().any(|w| w.contains("opening")), "{warns:?}");
        let part = |id: i64| set.parts.iter().find(|p| p.key == format!("opening:{id}"));
        assert!(part(void).is_none(), "a void has no leaf");
        // (opening, middle in plan, lowest and highest edge of the hole)
        for (id, at, z) in [(door, (1.5, 0.0), (3.5, 5.0)), (window, (3.5, 5.15), (4.4, 5.9))] {
            let p = part(id).unwrap_or_else(|| panic!("no body for {id}"));
            assert_eq!(p.level.as_deref(), Some("L1"));
            let (lo, hi) = p.bbox().unwrap();
            // casings, sill and board reach a little past the hole
            assert!(((lo[0] + hi[0]) / 2.0 - at.0).abs() < 0.05, "{id}: {lo:?} {hi:?}");
            assert!(lo[1] > at.1 - 0.4 && hi[1] < at.1 + 0.4, "{id}: {lo:?} {hi:?}");
            assert!((lo[2] - z.0).abs() < 0.1 && (hi[2] - z.1).abs() < 0.1, "{id}: {lo:?} {hi:?}");
        }
        assert_eq!((part(door).unwrap().category.as_str(), part(window).unwrap().category.as_str()), ("door", "window"));
        // the leaning window: its top stands to the left of its foot
        let p = part(tilted).unwrap();
        let (lo, hi) = p.bbox().unwrap();
        let mean = |top: bool| {
            let mid = (lo[2] + hi[2]) / 2.0;
            let y: Vec<f64> = p.positions.iter().filter(|q| (q[2] > mid) == top).map(|q| q[1]).collect();
            y.iter().sum::<f64>() / y.len() as f64
        };
        assert!(mean(true) > mean(false) + 0.1, "{} {}", mean(true), mean(false));
    }

    #[test]
    fn from_model_carries_family_components_where_they_stand() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let fid = m
            .load_family("family Peg\ncategory generic\nextrude Body rect(0, 0, 100mm, 100mm) z(0, 200mm)\ntype \"T1\"\n")
            .unwrap();
        let t = m.comp_type_id(fid, "T1").unwrap().unwrap();
        let id = m.add_component(&ddc_model::CompSpec::at(lv, t, 1.0, 2.0)).unwrap();
        let (set, warns) = MeshSet::from_model(&m).unwrap();
        let part = set.parts.iter().find(|p| p.key == format!("comp:{id}")).expect("the component is in the set");
        let near = |v: f64, k: usize| part.positions.iter().any(|p| (p[k] - v).abs() < 1e-6);
        assert!(near(1.0, 0) && near(1.1, 0) && near(2.0, 1) && near(0.2, 2), "{:?}", part.positions);
        assert!(!warns.iter().any(|w| w.contains("component")), "{warns:?}");
    }
}
