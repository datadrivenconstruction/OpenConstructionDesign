// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edit a family in place. Begin puts the parts of one instance into the model beside it (the
//! instance stays, so its id and what refers to it stay; the app hides it while editing). The
//! ordinary tools edit the parts, each edit its own step. Finish compiles the parts back into
//! the family, reloads it so every instance updates, and removes the parts, in one undo step.
//! Cancel steps back to where Begin started.

use ddc_geom::component::doc::{FamDoc, Stmt};
use ddc_geom::component::meshbody::MeshBody;
use ddc_geom::component::{Family, Shape};

use crate::components::CompSpec;
use crate::family_capture::{elevation, fam_err, quoted, Frame};
use crate::{Error, Model};

/// Tables whose new rows become parts of the family on finish.
const PART_TABLES: [&str; 4] = ["comp", "mass", "solid", "mesh"];

const SOLID_HEADS: [&str; 7] = ["extrude", "revolve", "sweep", "blend", "mesh", "feature", "plant"];

/// What a part put into the model stands for in a parametric family: the solid or nest of the
/// definition it came from, as it was when the session began.
#[derive(Clone, Debug, PartialEq)]
pub enum Rec {
    Solid { name: String, id: i64, pos: Vec<[f64; 3]>, tris: Vec<[u32; 3]>, mat: Option<String> },
    Nest { name: String, id: i64, spec: CompSpec },
}

/// A family of plain mesh bodies and nests only: its parts are the definition itself.
fn plain(f: &Family) -> bool {
    f.params.is_empty()
        && f.refs.is_empty()
        && f.ext.origin.is_none()
        && f.ext.visible.is_empty()
        && f.symbols.is_empty()
        && f.connectors.is_empty()
        && f.solids.iter().all(|s| {
            matches!(&s.shape, Shape::Mesh { scale: None, .. }) && !s.void && !s.alt
        })
}

/// An edit-in-place session.
#[derive(Clone, Debug, PartialEq)]
pub struct InPlace {
    pub family: i64,
    /// The opened instance; its placement is the frame of the parts.
    pub inst: i64,
    pub spec: CompSpec,
    /// Journal top before the session: cancel goes back to it.
    pub mark: i64,
    /// The parts put into the model, (table, id).
    pub members: Vec<(&'static str, i64)>,
    /// Highest id of each part table after begin: rows above it were added while editing.
    pub top: Vec<(&'static str, i64)>,
    /// A family with parameters, planes, formulas or built solids: the parts are meshes of this
    /// instance, and the definition keeps everything the person did not change.
    pub parametric: bool,
    pub recs: Vec<Rec>,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

impl Model {
    /// Edit in place: the parts of `inst` go into the model to be edited with the ordinary tools.
    /// A family with its own parameters, planes or formulas opens in the Advanced editor, which
    /// keeps them.
    pub fn family_edit_begin(&mut self, inst: i64) -> Result<InPlace, Error> {
        let spec = self.component(inst)?;
        if spec.mirror {
            return invalid("family: a mirrored instance cannot be edited in place");
        }
        let fid: i64 =
            self.db
                .query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| {
                    r.get(0)
                })?;
        let f = self.family(fid)?;
        let parametric = !plain(&f);
        let mark = self.op_top()?;
        let (members, recs) = self.compound("family_edit_begin", |m| {
            if !parametric {
                return Ok((m.family_parts(inst)?, vec![]));
            }
            let parts = m.parts_inner(inst, true)?;
            let mut recs = vec![];
            let mut members = vec![];
            for (k, id, name) in parts {
                if k == "mesh" {
                    let im = m.imported_mesh(id)?;
                    let pos = im.mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
                    let mat = m.mesh_material_of(id)?.0;
                    recs.push(Rec::Solid { name, id, pos, tris: im.mesh.triangles.clone(), mat });
                } else {
                    recs.push(Rec::Nest { name, id, spec: m.component(id)? });
                }
                members.push((k, id));
            }
            Ok((members, recs))
        })?;
        let mut top = vec![];
        for t in PART_TABLES {
            let v: i64 = self
                .db
                .query_row(&format!("SELECT coalesce(max(id),0) FROM {t}"), [], |r| r.get(0))?;
            top.push((t, v));
        }
        Ok(InPlace { family: fid, inst, spec, mark, members, top, parametric, recs })
    }

    /// The parts that go back into the family: the members still in the model, rows added while
    /// editing, and `extra`.
    pub fn family_edit_parts(
        &self,
        s: &InPlace,
        extra: &[(&str, i64)],
    ) -> Result<Vec<(String, i64)>, Error> {
        let mut out: Vec<(String, i64)> = vec![];
        let mut push = |k: &str, id: i64| {
            if !(k == "comp" && id == s.inst) && !out.iter().any(|x| x.0 == k && x.1 == id) {
                out.push((k.to_string(), id));
            }
        };
        for (t, id) in &s.members {
            let alive: bool = self.db.query_row(
                &format!("SELECT count(*)>0 FROM {t} WHERE id=?1"),
                [id],
                |r| r.get(0),
            )?;
            if alive {
                push(t, *id);
            }
        }
        for (t, top) in &s.top {
            let mut st = self.db.prepare(&format!("SELECT id FROM {t} WHERE id>?1 ORDER BY id"))?;
            for id in st.query_map([top], |r| r.get::<_, i64>(0))? {
                push(t, id?);
            }
        }
        for (k, id) in extra {
            push(k, *id);
        }
        Ok(out)
    }

    /// Finishes editing in place: the parts become the family content, every instance of the
    /// family is rebuilt (ids stay), and the parts leave the model, in one undo step.
    pub fn family_edit_finish(&mut self, s: &InPlace, extra: &[(&str, i64)]) -> Result<i64, Error> {
        Ok(self.family_edit_finish_report(s, extra)?.0)
    }

    /// `family_edit_finish`, and the names of the parametric parts that were changed and are
    /// literals now (a part the person left alone keeps its formulas).
    pub fn family_edit_finish_report(
        &mut self,
        s: &InPlace,
        extra: &[(&str, i64)],
    ) -> Result<(i64, Vec<String>), Error> {
        if self.op_top()? <= s.mark {
            return invalid("family: the edit was undone; open it again");
        }
        if self.component(s.inst).is_err() {
            return invalid("family: the edited instance was deleted; cancel the edit");
        }
        let (name, def): (String, String) = self.db.query_row(
            "SELECT name, def FROM comp_family WHERE id=?1",
            [s.family],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let parts = self.family_edit_parts(s, extra)?;
        let (text, literals) = if s.parametric {
            self.parametric_text(s, &def, &parts)?
        } else {
            let old = Family::parse(&def).map_err(fam_err)?;
            let frame = Frame { level: s.spec.level, at: s.spec.at, rotation: s.spec.rotation };
            let items: Vec<(&str, i64)> = parts.iter().map(|x| (x.0.as_str(), x.1)).collect();
            (self.capture_text(&name, old.category, old.meta.uid.as_deref(), &items, &frame)?, vec![])
        };
        self.compound("family_edit_in_place", |m| {
            m.reload_family(s.family, &text)?;
            for (k, id) in &parts {
                m.delete_captured(k, *id)?;
            }
            Ok((s.inst, literals))
        })
    }

    /// The definition with the edits of the parts applied to its statements: a part left alone
    /// keeps its line (and formulas), a deleted one loses it, a changed solid becomes a literal
    /// mesh of the same name, new parts are appended. Returns the text and the literal names.
    fn parametric_text(
        &self,
        s: &InPlace,
        def: &str,
        parts: &[(String, i64)],
    ) -> Result<(String, Vec<String>), Error> {
        let f = Family::parse(def).map_err(fam_err)?;
        let tv = self.comp_type_values(s.spec.ctype)?;
        let r = f.resolve(&tv, &s.spec.values).map_err(fam_err)?;
        let o = f.ext.origin_at(&r).map_err(fam_err)?;
        // the frame whose origin is the definition origin: parts convert straight to its coordinates
        let (wx, wy, wz, rotation) = self.comp_world(s.inst)?;
        let (sn, cs) = rotation.sin_cos();
        let at = (
            wx + (cs * -o.x - sn * -o.y),
            wy + (sn * -o.x + cs * -o.y),
            wz - elevation(self, s.spec.level)? - o.z,
        );
        let frame = Frame { level: s.spec.level, at, rotation };
        let base = elevation(self, s.spec.level)? + at.2;
        let (sn, cs) = (-rotation).sin_cos();
        let alive = |t: &str, id: i64| -> Result<bool, Error> {
            Ok(self.db.query_row(
                &format!("SELECT count(*)>0 FROM {t} WHERE id=?1"),
                [id],
                |r| r.get(0),
            )?)
        };
        let find = |doc: &FamDoc, heads: &[&str], name: &str| -> Option<Stmt> {
            doc.stmts().into_iter().find(|x| heads.contains(&x.head.as_str()) && x.name == name)
        };
        let mut doc = FamDoc::new(def);
        let mut literals = vec![];
        let mut fresh: Vec<(&str, i64)> = vec![];
        for rec in &s.recs {
            match rec {
                Rec::Solid { name, id, pos, tris, mat } => {
                    let Some(st) = find(&doc, &SOLID_HEADS, name) else { continue };
                    if !alive("mesh", *id)? {
                        doc.remove_stmt(&st).map_err(fam_err)?;
                        continue;
                    }
                    let im = self.imported_mesh(*id)?;
                    let own = self.mesh_material_of(*id)?.0;
                    let same = im.mesh.triangles == *tris
                        && im.mesh.positions.len() == pos.len()
                        && im.mesh.positions.iter().zip(pos).all(|(p, q)| {
                            (p.x - q[0]).abs() < 1e-6
                                && (p.y - q[1]).abs() < 1e-6
                                && (p.z - q[2]).abs() < 1e-6
                        });
                    if same && own == *mat {
                        continue;
                    }
                    let pts = im
                        .mesh
                        .positions
                        .iter()
                        .map(|p| {
                            let (dx, dy) = (p.x - at.0, p.y - at.1);
                            ddc_geom::v3(dx * cs - dy * sn, dx * sn + dy * cs, p.z - base)
                        })
                        .collect();
                    let enc = MeshBody::new(pts, im.mesh.triangles.clone())
                        .map_err(fam_err)?
                        .welded()
                        .encode();
                    let mut line = format!("mesh {name} data({enc})");
                    if own == *mat {
                        if let Some(c) = clause(&st.text, "mat") {
                            line.push_str(&format!(" {c}"));
                        }
                    } else if let Some(m) = &own {
                        line.push_str(&format!(" mat({})", quoted(m, "material")?));
                    }
                    if let Some(c) = clause(&st.text, "show") {
                        line.push_str(&format!(" {c}"));
                    }
                    doc.replace_stmt(&st, &line).map_err(fam_err)?;
                    literals.push(name.clone());
                }
                Rec::Nest { name, id, spec } => {
                    let Some(st) = find(&doc, &["nest"], name) else { continue };
                    if !alive("comp", *id)? {
                        doc.remove_stmt(&st).map_err(fam_err)?;
                    } else if self.component(*id)? != *spec {
                        doc.remove_stmt(&st).map_err(fam_err)?;
                        fresh.push(("comp", *id));
                        literals.push(name.clone());
                    }
                }
            }
        }
        for (k, id) in parts {
            let known = s.recs.iter().any(|r| match r {
                Rec::Solid { id: i, .. } => k == "mesh" && i == id,
                Rec::Nest { id: i, .. } => k == "comp" && i == id,
            });
            if !known {
                fresh.push((k.as_str(), *id));
            }
        }
        if !fresh.is_empty() {
            let used = |doc: &FamDoc, heads: &[&str], p: &str| {
                doc.stmts()
                    .iter()
                    .filter(|x| heads.contains(&x.head.as_str()))
                    .filter_map(|x| x.name.strip_prefix(p)?.parse::<usize>().ok())
                    .max()
                    .unwrap_or(0)
            };
            let (b0, n0) = (used(&doc, &SOLID_HEADS, "B"), used(&doc, &["nest"], "N"));
            let (lines, defs) = self.capture_lines(&fresh, &frame, b0, n0)?;
            for l in lines {
                doc.add_stmt(&l).map_err(fam_err)?;
            }
            for d in defs.values() {
                doc.add_nested(d).map_err(fam_err)?;
            }
        }
        Ok((doc.text().to_string(), literals))
    }

    /// Abandons editing in place: the model returns to the state before the session.
    pub fn family_edit_cancel(&mut self, s: &InPlace) -> Result<(), Error> {
        self.rollback_to(s.mark)?;
        Ok(())
    }
}

/// `key(...)` clause of a statement, parentheses balanced.
fn clause(text: &str, key: &str) -> Option<String> {
    let pat = format!(" {key}(");
    let i = text.find(&pat)? + 1;
    let mut depth = 0;
    for (k, c) in text[i..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[i..=i + k].to_string());
                }
            }
            _ => {}
        }
    }
    None
}
