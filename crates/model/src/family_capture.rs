// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Make family from the selection. Family instances become `nest`s with their types and values
//! (every distinct family an embedded `begin … end` copy); bodies (forms, masses, meshes) become
//! `mesh` bodies with their materials. The selection is replaced by one instance at the same
//! place, in one undo step. Explode is the inverse: nests become instances again, mesh bodies
//! become mesh elements of the same shape.
//!
//! System elements (walls, slabs, rooms and the like) stay elements: a Group holds those. Hosted,
//! mirrored and tilted instances, voids and masses that host elements are refused with the reason:
//! a nest has a position and a plan rotation only, and a body in a family cuts and hosts nothing.

use std::collections::BTreeMap;

use ddc_geom::component::meshbody::MeshBody;
use ddc_geom::component::{ddcf, ext, expr, Category, Family, Lod, Shape, Value};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v3, V3};
use rusqlite::OptionalExtension;

use crate::components::{CompHost, CompSpec, Placement};
use crate::{Error, MeshScope, Model};

/// Element kinds that go into a family as bodies.
const BODY_KINDS: [&str; 3] = ["mass", "solid", "mesh"];

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

pub(crate) fn fam_err(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("family: {e}"))
}

/// Local frame of a definition: level, insertion point (level coordinates), plan rotation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub level: i64,
    pub at: (f64, f64, f64),
    pub rotation: f64,
}

/// One captured instance in the definition frame.
struct Member {
    family: String,
    def: String,
    ty: Option<String>,
    set: Vec<(String, Value)>,
    at: [f64; 3],
    rot: f64,
    child: Family,
}

/// One captured body of one material in the definition frame.
struct BodyPart {
    material: Option<String>,
    body: MeshBody,
}

/// A body element in world coordinates: its level and its triangles by material.
struct WorldBody {
    level: Option<i64>,
    parts: Vec<(Option<String>, Mesh)>,
}

/// Definition lines of captured bodies (`mesh B<n>`) and instances (`nest N<n>`), numbered from
/// `b0` and `n0`, and the embedded definition of every distinct nested family.
fn members_text(
    members: &[Member],
    bodies: &[BodyPart],
    b0: usize,
    n0: usize,
) -> Result<(Vec<String>, BTreeMap<String, String>), Error> {
    let len = |v: f64| expr::literal(expr::q(v, expr::LENGTH));
    let mut lines = vec![];
    for (k, b) in bodies.iter().enumerate() {
        let mut l = format!("mesh B{} data({})", b0 + k + 1, b.body.encode());
        if let Some(mat) = &b.material {
            l.push_str(&format!(" mat({})", quoted(mat, "material")?));
        }
        lines.push(l);
    }
    let mut defs: BTreeMap<String, String> = BTreeMap::new();
    for (k, m) in members.iter().enumerate() {
        let mut l = format!("nest N{} {}", n0 + k + 1, quoted(&m.family, "family name")?);
        if let Some(t) = &m.ty {
            l.push_str(&format!(" type({})", quoted(t, "type name")?));
        }
        l.push_str(&format!(
            " at({}, {}, {}) rot({})",
            len(m.at[0]),
            len(m.at[1]),
            len(m.at[2]),
            expr::literal(expr::q(m.rot, expr::ANGLE))
        ));
        if !m.set.is_empty() {
            let parts: Vec<String> = m
                .set
                .iter()
                .map(|kv| m.child.assignments_text(std::slice::from_ref(kv)))
                .collect();
            l.push_str(&format!(" set({})", parts.join(", ")));
        }
        lines.push(l);
        defs.insert(m.family.clone(), m.def.clone());
    }
    Ok((lines, defs))
}

pub(crate) fn elevation(m: &Model, level: i64) -> Result<f64, Error> {
    m.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("family: no level {level}")))
}

/// `name` among `f` and its embedded definitions (a family cannot contain itself).
fn contains(f: &Family, name: &str) -> bool {
    f.name == name || f.ext.children.iter().any(|c| contains(c, name))
}

pub(crate) fn quoted(s: &str, what: &str) -> Result<String, Error> {
    if s.contains('"') || s.contains('#') || s.trim().is_empty() || s.contains('\n') {
        return invalid(format!("family: {what} '{s}' cannot be written"));
    }
    Ok(format!("\"{s}\""))
}

/// Same evaluated values: what decides the geometry and the schedule.
fn same_values(f: &Family, a: &[(String, Value)], b: &[(String, Value)]) -> bool {
    match (f.resolve(a, &[]), f.resolve(b, &[])) {
        (Ok(x), Ok(y)) => x.nums == y.nums && x.texts == y.texts,
        _ => false,
    }
}

/// Triangles of `m` whose index passes `keep`, with their own vertex list.
fn sub_mesh(m: &Mesh, keep: impl Fn(usize) -> bool) -> Mesh {
    let mut map: BTreeMap<u32, u32> = BTreeMap::new();
    let mut out = Mesh::default();
    for (k, t) in m.triangles.iter().enumerate() {
        if !keep(k) {
            continue;
        }
        let mut nt = [0u32; 3];
        for (j, v) in t.iter().enumerate() {
            let next = map.len() as u32;
            nt[j] = *map.entry(*v).or_insert_with(|| {
                out.positions.push(m.positions[*v as usize]);
                next
            });
        }
        out.triangles.push(nt);
        out.face_of.push(0);
    }
    out
}

impl Model {
    /// World triangles of a body element by material; refuses what a family body cannot be.
    fn world_body(&self, kind: &str, id: i64) -> Result<WorldBody, Error> {
        match kind {
            "mass" => {
                let s = self.mass(id)?;
                if s.void {
                    return invalid(format!("family: mass {id} is a void; a body in a family cuts nothing"));
                }
                let hosts: i64 =
                    self.db
                        .query_row("SELECT count(*) FROM mass_host WHERE mass=?1", [id], |r| r.get(0))?;
                if hosts > 0 {
                    return invalid(format!(
                        "family: mass {id} hosts {hosts} element(s) on its faces; they would lose their host"
                    ));
                }
                let mesh = self.mass_body(id)?.to_mesh();
                let mut paint: BTreeMap<u32, String> = BTreeMap::new();
                let mut st = self.db.prepare("SELECT face, material FROM mass_paint WHERE mass=?1")?;
                for r in st.query_map([id], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))? {
                    let (f, m) = r?;
                    paint.insert(f, m);
                }
                let mut mats: Vec<Option<String>> =
                    mesh.face_of.iter().map(|f| paint.get(f).cloned()).collect();
                let tri_mat = mats.clone();
                mats.sort();
                mats.dedup();
                let parts = mats
                    .into_iter()
                    .map(|mat| {
                        let sm = sub_mesh(&mesh, |k| tri_mat[k] == mat);
                        (mat, sm)
                    })
                    .collect();
                Ok(WorldBody { level: Some(s.level), parts })
            }
            "solid" => {
                let s = self.solid(id)?;
                if s.void {
                    return invalid(format!("family: solid {id} is a void; a body in a family cuts nothing"));
                }
                let mesh = self.solid_mesh(id)?;
                let mat = Some(s.material).filter(|m| !m.trim().is_empty());
                Ok(WorldBody { level: Some(s.level), parts: vec![(mat, mesh)] })
            }
            "mesh" => {
                let im = self.imported_mesh(id)?;
                let (own, cat) = self.mesh_material_of(id)?;
                Ok(WorldBody { level: im.level, parts: vec![(own.or(cat), im.mesh)] })
            }
            k => invalid(format!("family: {k} is not a body")),
        }
    }

    /// Kinds that cannot go into a family are refused; instances and bodies in `frame`.
    fn capture_members(
        &self,
        items: &[(&str, i64)],
        frame: &Frame,
    ) -> Result<(Vec<Member>, Vec<BodyPart>), Error> {
        let other: Vec<&str> = {
            let mut k: Vec<&str> = items
                .iter()
                .map(|x| x.0)
                .filter(|k| *k != "comp" && !BODY_KINDS.contains(k))
                .collect();
            k.sort_unstable();
            k.dedup();
            k
        };
        if !other.is_empty() {
            return invalid(format!(
                "family: only family instances and bodies (forms, masses, meshes) go into a family \
                 ({} stay elements: use a Group)",
                other.join(", ")
            ));
        }
        let base = elevation(self, frame.level)? + frame.at.2;
        let (s, c) = (-frame.rotation).sin_cos();
        let to_frame = |p: V3| {
            let (dx, dy) = (p.x - frame.at.0, p.y - frame.at.1);
            v3(dx * c - dy * s, dx * s + dy * c, p.z - base)
        };
        let mut out = vec![];
        let mut bodies = vec![];
        for (kind, id) in items {
            if self.group_of(kind, *id)?.is_some() {
                return invalid(format!("family: {kind} {id} belongs to a group: ungroup it first"));
            }
            if *kind != "comp" {
                for (material, mesh) in self.world_body(kind, *id)?.parts {
                    if mesh.triangles.is_empty() {
                        continue;
                    }
                    let pos = mesh.positions.iter().map(|p| to_frame(*p)).collect();
                    let body = MeshBody::new(pos, mesh.triangles).map_err(fam_err)?.welded();
                    bodies.push(BodyPart { material, body });
                }
                continue;
            }
            let spec = self.component(*id)?;
            if spec.host != CompHost::None {
                return invalid(format!(
                    "family: instance {id} is hosted; a hosted instance stays in its host"
                ));
            }
            if spec.mirror || spec.tilt.is_some() {
                return invalid(format!(
                    "family: instance {id} is mirrored or tilted; a nested instance has a plan rotation only"
                ));
            }
            let (fid, tname, pvals): (i64, String, String) = self.db.query_row(
                "SELECT family, name, vals FROM comp_type WHERE id=?1",
                [spec.ctype],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let (family, def): (String, String) = self.db.query_row(
                "SELECT name, def FROM comp_family WHERE id=?1",
                [fid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let child = Family::parse(&def).map_err(fam_err)?;
            let pv = child.assignments(&pvals).map_err(fam_err)?;
            // the type of the embedded copy when it exists there; values that differ go to set()
            let (ty, base_vals): (Option<String>, Vec<(String, Value)>) =
                match child.type_values(&tname) {
                    Some(v) => (Some(tname), v.to_vec()),
                    None => (None, vec![]),
                };
            let mut set: Vec<(String, Value)> = pv
                .iter()
                .filter(|(k, v)| !base_vals.iter().any(|b| b.0 == *k && b.1 == *v))
                .cloned()
                .collect();
            for (k, _) in &base_vals {
                if !pv.iter().any(|p| p.0 == *k) {
                    if let Some(p) = child.param(k) {
                        set.push((k.clone(), p.default.clone()));
                    }
                }
            }
            set.extend(spec.values.iter().cloned());
            let (dx, dy) = (spec.at.0 - frame.at.0, spec.at.1 - frame.at.1);
            let z = elevation(self, spec.level)? + spec.at.2 - base;
            out.push(Member {
                family,
                def,
                ty,
                set,
                at: [dx * c - dy * s, dx * s + dy * c, z],
                rot: spec.rotation - frame.rotation,
                child,
            });
        }
        out.sort_by(|a, b| {
            (a.family.as_str(), a.ty.as_deref(), a.at[0], a.at[1], a.at[2], a.rot)
                .partial_cmp(&(b.family.as_str(), b.ty.as_deref(), b.at[0], b.at[1], b.at[2], b.rot))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok((out, bodies))
    }

    /// New statements for `items` appended to an existing definition: body and nest lines
    /// numbered from `b0`/`n0`, and the embedded definitions to add.
    pub(crate) fn capture_lines(
        &self,
        items: &[(&str, i64)],
        frame: &Frame,
        b0: usize,
        n0: usize,
    ) -> Result<(Vec<String>, BTreeMap<String, String>), Error> {
        let (members, bodies) = self.capture_members(items, frame)?;
        members_text(&members, &bodies, b0, n0)
    }

    /// Definition text of a family made of `items` in `frame`.
    pub(crate) fn capture_text(
        &self,
        name: &str,
        category: Category,
        uid: Option<&str>,
        items: &[(&str, i64)],
        frame: &Frame,
    ) -> Result<String, Error> {
        let name = name.trim();
        if name.is_empty() || name.contains('"') || name.contains('#') || name.contains('\n') {
            return invalid("family: the name is empty or has a quote, # or line break");
        }
        if items.is_empty() {
            return invalid("family: nothing selected");
        }
        let (members, bodies) = self.capture_members(items, frame)?;
        if members.is_empty() && bodies.is_empty() {
            return invalid("family: the selection has no geometry");
        }
        if let Some(m) = members.iter().find(|m| contains(&m.child, name)) {
            return invalid(format!("family: {} contains {name}; a family cannot contain itself", m.family));
        }
        let mut body = format!(
            "family {name}\ncategory {}\nhost none\ntype {}\n",
            category.name(),
            quoted(name, "name")?
        );
        let (lines, defs) = members_text(&members, &bodies, 0, 0)?;
        for l in lines {
            body.push_str(&l);
            body.push('\n');
        }
        for def in defs.values() {
            body.push_str("begin\n");
            body.push_str(def.trim_end());
            body.push_str("\nend\n");
        }
        let uid = uid.map_or_else(|| ddcf::uid_for(&body), str::to_string);
        let text = body.replacen(
            &format!("family {name}\n"),
            &format!("ddcf 2\nfamily {name}\nuid {uid}\n"),
            1,
        );
        let f = Family::parse(&text).map_err(fam_err)?;
        let r = f.resolve(&[], &[]).map_err(fam_err)?;
        f.build(&r, Lod::Medium).map_err(fam_err)?;
        Ok(text)
    }

    /// Deletes a captured element of any kind `capture_members` accepts.
    pub(crate) fn delete_captured(&mut self, kind: &str, id: i64) -> Result<(), Error> {
        match kind {
            "comp" => self.delete_component(id),
            "mass" => self.delete_mass(id),
            "solid" => self.delete_solid(id),
            "mesh" => self.delete_mesh(id),
            k => invalid(format!("family: {k} cannot go into a family")),
        }
    }

    /// Make family: the selected instances and bodies become one family `name`, and the
    /// selection is replaced by one instance of it at the same place: the plan centre of the
    /// selection on its lowest level. One undo step. Returns (family, instance).
    pub fn family_capture(
        &mut self,
        name: &str,
        category: Category,
        items: &[(&str, i64)],
    ) -> Result<(i64, i64), Error> {
        if self.family_id(name.trim())?.is_some() {
            return invalid(format!("family: {} already exists", name.trim()));
        }
        let mut level: Option<(f64, i64)> = None;
        let mut take_level = |m: &Model, l: i64| -> Result<(), Error> {
            let e = (elevation(m, l)?, l);
            if level.is_none_or(|x| e < x) {
                level = Some(e);
            }
            Ok(())
        };
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut grow = |x: f64, y: f64| {
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        };
        for (k, id) in items {
            if *k == "comp" {
                let s = self.component(*id)?;
                take_level(self, s.level)?;
                grow(s.at.0, s.at.1);
            } else if BODY_KINDS.contains(k) {
                let w = self.world_body(k, *id)?;
                if let Some(l) = w.level {
                    take_level(self, l)?;
                }
                for p in w.parts.iter().flat_map(|p| &p.1.positions) {
                    grow(p.x, p.y);
                }
            }
        }
        let level = match level {
            Some(l) => l.1,
            None => {
                let lowest: Option<i64> = self
                    .db
                    .query_row("SELECT id FROM level ORDER BY elevation, id LIMIT 1", [], |r| r.get(0))
                    .optional()?;
                match lowest {
                    Some(l) if lo[0].is_finite() => l,
                    _ => {
                        // nothing that can go in: the member check names what cannot
                        if let Some(l) = lowest {
                            let f = Frame { level: l, at: (0.0, 0.0, 0.0), rotation: 0.0 };
                            self.capture_members(items, &f)?;
                        }
                        return invalid("family: nothing selected that can go into a family");
                    }
                }
            }
        };
        let frame = Frame {
            level,
            at: ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, 0.0),
            rotation: 0.0,
        };
        let text = self.capture_text(name, category, None, items, &frame)?;
        let items: Vec<(String, i64)> = items.iter().map(|x| (x.0.to_string(), x.1)).collect();
        self.compound("family_capture", |m| {
            let fid = m.load_family(&text)?;
            let ctype = m
                .comp_type_id(fid, name.trim())?
                .ok_or_else(|| Error::Invalid("family: the new type is missing".into()))?;
            let mut spec = CompSpec::at(frame.level, ctype, frame.at.0, frame.at.1);
            spec.at.2 = frame.at.2;
            let inst = m.add_component(&spec)?;
            for (k, id) in &items {
                m.delete_captured(k, *id)?;
            }
            Ok((fid, inst))
        })
    }

    /// World origin (z with the level elevation) and plan rotation of an instance; a hosted one
    /// follows its host.
    pub(crate) fn comp_world(&self, inst: i64) -> Result<(f64, f64, f64, f64), Error> {
        let spec = self.component(inst)?;
        if spec.host == CompHost::None {
            let e = elevation(self, spec.level)?;
            return Ok((spec.at.0, spec.at.1, spec.at.2 + e, spec.rotation));
        }
        Ok(self.db.query_row(
            "SELECT wx, wy, wz, wrot FROM comp_qty WHERE comp=?1",
            [inst],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    }

    /// The parts of instance `inst` as model elements: nests become instances with their types
    /// and values, mesh bodies become mesh elements. The instance itself stays. Returns
    /// (table, id) of the new elements.
    pub(crate) fn family_parts(&mut self, inst: i64) -> Result<Vec<(&'static str, i64)>, Error> {
        Ok(self.parts_inner(inst, false)?.into_iter().map(|x| (x.0, x.1)).collect())
    }

    /// `family_parts`, with the name of the solid or nest each element stands for. With
    /// `parametric`, every visible solid becomes a mesh element built for this instance.
    pub(crate) fn parts_inner(
        &mut self,
        inst: i64,
        parametric: bool,
    ) -> Result<Vec<(&'static str, i64, String)>, Error> {
        let spec = self.component(inst)?;
        if (!parametric && spec.host != CompHost::None) || spec.tilt.is_some() {
            return invalid("family: explode needs an instance without a host or tilt");
        }
        let fid: i64 =
            self.db
                .query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| {
                    r.get(0)
                })?;
        let def: String =
            self.db
                .query_row("SELECT def FROM comp_family WHERE id=?1", [fid], |r| r.get(0))?;
        let f = Family::parse(&def).map_err(fam_err)?;
        if let Some(s) = f.solids.iter().filter(|_| !parametric).find(|s| {
            !matches!(&s.shape, Shape::Mesh { scale: None, .. }) || s.void || s.alt
        }) {
            return invalid(format!(
                "family: {} has the body {} that is not a plain mesh; open it in the Advanced editor",
                f.name, s.name
            ));
        }
        if !parametric && (!f.symbols.is_empty() || !f.connectors.is_empty()) {
            return invalid(format!(
                "family: {} has plan symbols or connectors; explode would lose them",
                f.name
            ));
        }
        if f.ext.nests.is_empty() && f.solids.is_empty() {
            return invalid(format!("family: {} has no parts", f.name));
        }
        let tv = self.comp_type_values(spec.ctype)?;
        let r = f.resolve(&tv, &spec.values).map_err(fam_err)?;
        let places = f.ext.nest_places(&r).map_err(fam_err)?;
        let o = f.ext.origin_at(&r).map_err(fam_err)?;
        let texts = ext::nested_texts(&def).map_err(fam_err)?;
        let elev = elevation(self, spec.level)?;
        let (wx, wy, wz, wrot) = self.comp_world(inst)?;
        let pl = Placement { origin: (wx, wy, wz - elev), rotation: wrot, mirror: spec.mirror, tilt: None };
        self.compound("family_explode", |m| {
            let mut out: Vec<(&'static str, i64, String)> = vec![];
            if parametric {
                let metas = f.solid_meshes(&r, Lod::Medium).map_err(fam_err)?;
                for (name, sm) in metas {
                    let positions = sm
                        .positions
                        .iter()
                        .map(|p| {
                            let w = pl.apply((p.x - o.x, p.y - o.y, p.z - o.z));
                            v3(w.0, w.1, w.2 + elev)
                        })
                        .collect();
                    let triangles: Vec<[u32; 3]> = sm
                        .triangles
                        .iter()
                        .map(|t| if spec.mirror { [t[0], t[2], t[1]] } else { *t })
                        .collect();
                    let face_of = vec![0; triangles.len()];
                    let mesh = Mesh { positions, triangles, face_of };
                    let id = m.add_mesh(Some(spec.level), f.category.name(), &name, &mesh)?;
                    let mat = f
                        .solids
                        .iter()
                        .find(|x| x.name == name)
                        .and_then(|x| x.material.as_ref())
                        .map(|x| r.material_name(x))
                        .filter(|x| !x.trim().is_empty());
                    if let Some(mat) = mat {
                        m.set_mesh_material(MeshScope::Element, &[id.to_string()], Some(&mat))?;
                    }
                    out.push(("mesh", id, name));
                }
            } else {
                for s in &f.solids {
                    let Shape::Mesh { body, .. } = &s.shape else {
                        continue;
                    };
                    if r.hidden.contains(&s.name) {
                        continue;
                    }
                    let positions = body
                        .pos
                        .iter()
                        .map(|p| {
                            let w = pl.apply((p.x - o.x, p.y - o.y, p.z - o.z));
                            v3(w.0, w.1, w.2 + elev)
                        })
                        .collect();
                    let triangles: Vec<[u32; 3]> = body
                        .tris
                        .iter()
                        .map(|t| if spec.mirror { [t[0], t[2], t[1]] } else { *t })
                        .collect();
                    let face_of = vec![0; triangles.len()];
                    let mesh = Mesh { positions, triangles, face_of };
                    let id = m.add_mesh(Some(spec.level), f.category.name(), &s.name, &mesh)?;
                    if let Some(mat) = &s.material {
                        let name = r.material_name(mat);
                        if !name.trim().is_empty() {
                            m.set_mesh_material(MeshScope::Element, &[id.to_string()], Some(&name))?;
                        }
                    }
                    out.push(("mesh", id, s.name.clone()));
                }
            }
            let mut specs = vec![];
            let mut names = vec![];
            for p in &places {
                let cname = &p.family.name;
                let cfid = match m.family_id(cname)? {
                    Some(id) => id,
                    None => {
                        let text = texts
                            .iter()
                            .find(|t| Family::parse(t).is_ok_and(|c| c.name == *cname))
                            .ok_or_else(|| Error::Invalid(format!("family: no definition of {cname}")))?;
                        m.load_family(text)?
                    }
                };
                let child = m.family(cfid)?;
                let is_inst = |k: &str| child.param(k).is_some_and(|q| q.instance);
                let tvals: Vec<(String, Value)> =
                    p.values.iter().filter(|v| !is_inst(&v.0)).cloned().collect();
                let ivals: Vec<(String, Value)> =
                    p.values.iter().filter(|v| is_inst(&v.0)).cloned().collect();
                let mut types = m.comp_types(cfid)?;
                if let Some(t) = &p.ty {
                    types.sort_by_key(|x| x.1 != *t);
                }
                let mut ctype = None;
                for (tid, _) in &types {
                    if same_values(&child, &m.comp_type_values(*tid)?, &tvals) {
                        ctype = Some(*tid);
                        break;
                    }
                }
                let ctype = match ctype {
                    Some(t) => t,
                    None => {
                        let base = p.ty.clone().unwrap_or_else(|| cname.clone());
                        let mut n = base.clone();
                        let mut k = 2;
                        while m.comp_type_id(cfid, &n)?.is_some() {
                            n = format!("{base} ({k})");
                            k += 1;
                        }
                        m.add_comp_type(cfid, &n, &tvals)?
                    }
                };
                let at = pl.apply((p.at[0] - o.x, p.at[1] - o.y, p.at[2] - o.z));
                let rotation = if spec.mirror { pl.rotation - p.rot } else { pl.rotation + p.rot };
                names.push(p.name.clone());
                specs.push(CompSpec {
                    level: spec.level,
                    ctype,
                    at,
                    rotation,
                    mirror: spec.mirror,
                    tilt: None,
                    host: CompHost::None,
                    values: ivals,
                });
            }
            if !specs.is_empty() {
                out.extend(m.add_components(&specs)?.into_iter().zip(names).map(|(i, n)| ("comp", i, n)));
            }
            Ok(out)
        })
    }

    /// Explode: an instance of a family made of nests and mesh bodies becomes those parts in
    /// the model. One undo step. Returns (table, id) of the new elements.
    pub fn family_explode(&mut self, inst: i64) -> Result<Vec<(&'static str, i64)>, Error> {
        self.compound("family_explode", |m| {
            let parts = m.family_parts(inst)?;
            m.delete_component(inst)?;
            Ok(parts)
        })
    }
}
