// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Moving the base after a save over the source (contract 6.4, step 7): the base says what the file
//! holds, so the next save and the next update see only what changed since. The plan is taken from
//! the snapshot the file was written from: edits made during the save stay changes.

use std::collections::{BTreeMap, HashSet};

use ddc_geom::csg::Body;
use ddc_geom::V3;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value as J};

use super::{current_fields, fields_text, ident, load_base, props_of, ChangeKind, Shapes, GONE};
use crate::ops::Inv;
use crate::{Error, Model};

/// An element the write added to the file: it gets its link, and unless it is a second link of one
/// row (`opening_fill`) a base of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenLink {
    pub link: String,
    pub id: i64,
    pub guid: String,
    pub vals: Option<BTreeMap<String, J>>,
    /// Relations of the element the file could not hold: kept in the base, tried again next save.
    pub pending: Vec<String>,
}

/// An element in the file whose material or type link is still to be written.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingLink {
    pub guid: String,
    /// The element's table and row.
    pub table: String,
    pub id: i64,
    pub rels: Vec<String>,
}

/// Base key of the relations an appended element still lacks (ignored by every diff).
pub(crate) const PENDING: &str = "~link";

/// Base key of the measures of a solid form's body as the file holds it, kept when joined elements
/// or void forms cut it (ignored by every diff).
const CUTS: &str = "~cuts";

/// Base key of the openings cut into a roof or slab as the file holds them (ignored by every diff).
pub const HOLES: &str = "~holes";

/// Base keys of a roof's openings and skylights as the last import left them, sorted and joined.
pub const OPENINGS_HERE: &str = "~openings.here";
pub const LANTERNS_HERE: &str = "~lanterns.here";

/// Base key of what shapes a slab, wall or roof beside its own row, as the file holds it (ignored
/// by every diff).
pub const SHAPE: &str = "~shape";

/// What the last import left in `roof_ext`, as the importer notes it.
const EXT_HERE: &str = "~ext.here";

/// Text of a `roof_ext` row without arcs, offset and join.
const NO_EXT: &str = "[] 0.0 ";

/// Slab points and lines, bottom, niches and holes of a wall, arcs and join of a roof; empty for
/// an element without. None of it is a column of the element.
fn side_shape(db: &rusqlite::Connection, walls: &mut crate::cuts::Shapes, kind: &str, id: i64) -> Result<String, Error> {
    let q = match kind {
        "slab" => "SELECT mode || ' ' || data FROM slab_shape WHERE slab=?1",
        "roof" => "SELECT bulges || ' ' || w0 || ' ' || ifnull(join_roof, '') FROM roof_ext WHERE roof=?1",
        "wall" => {
            let base = crate::cuts::base_profile(db, walls, id)?.unwrap_or_default();
            let voids = crate::cuts::void_rings(db, id)?;
            if base.is_empty() && voids.is_empty() {
                return Ok(String::new());
            }
            // micrometres: a level moved with its walls may change the last bit
            let um = |r: &[(f64, f64)]| r.iter().map(|p| [p.0, p.1].map(|v| (v * 1e6).round() as i64)).collect::<Vec<_>>();
            return Ok(format!("{:?} {:?}", um(&base), voids.iter().map(|r| um(r)).collect::<Vec<_>>()));
        }
        _ => return Ok(String::new()),
    };
    let text: Option<String> = db.prepare_cached(q)?.query_row([id], |r| r.get(0)).optional()?;
    // a roof taken off its join keeps an empty row
    Ok(text.filter(|t| t != NO_EXT).unwrap_or_default())
}

/// The bottom and niches of a wall, as [`SHAPE`] of its base notes them.
pub fn wall_shape(db: &rusqlite::Connection, wall: i64) -> Result<String, Error> {
    side_shape(db, &mut crate::cuts::Shapes::default(), "wall", wall)
}

/// An element of the file whose shape beside its own row is not the one the file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeBehind {
    /// Key of its base.
    pub guid: String,
    pub ifc_guid: Option<String>,
    pub kind: String,
    pub id: i64,
    now: String,
}

/// Openings of one roof or slab by row, with all that shapes them.
fn holes(db: &rusqlite::Connection, kind: &str, host: i64) -> Result<serde_json::Map<String, J>, Error> {
    if !["roof", "slab"].contains(&kind) {
        return Ok(Default::default());
    }
    let q = "SELECT o.id, o.dormer||s.data FROM host_opening o JOIN sketch s ON s.host_kind='host_opening' AND s.host=o.id \
             WHERE o.host_kind=?1 AND o.host=?2";
    let rows = db
        .prepare_cached(q)?
        .query_map(params![kind, host], |r| Ok((r.get::<_, i64>(0)?.to_string(), J::String(r.get(1)?))))?
        .collect::<Result<serde_json::Map<String, J>, _>>()?;
    Ok(rows)
}

/// The openings a [`HOLES`] note lists: row, its text in the note and its outline.
pub fn held_openings(note: &J) -> Vec<(String, J, Vec<(f64, f64)>)> {
    let ring = |v: &J| {
        let sketch = crate::parse_sketch(v.as_str()?.get(1..)?).ok()?;
        crate::cuts::opening_ring(&sketch).ok()
    };
    let list = note.as_object().into_iter().flatten();
    list.filter_map(|(k, v)| Some((k.clone(), v.clone(), ring(v)?.iter().map(|p| (p.x, p.y)).collect()))).collect()
}

/// Whether something of `then` (sorted, joined by `;`) is not among `now` any more.
fn lost(then: Option<&J>, mut now: Vec<String>) -> bool {
    let Some(then) = then.and_then(J::as_str) else { return false };
    now.retain(|n| then.split(';').any(|t| t == n));
    now.sort();
    now.join(";") != then
}

/// Volume, area, box and centre of a body, heights from `z0`: equal for the same shape however its
/// faces are split.
fn measures(b: &Body, z0: f64) -> Vec<f64> {
    let Some((lo, hi)) = b.bbox() else { return vec![] };
    let (mut six, mut m) = (0.0, [0.0; 3]);
    let at = |p: &V3| [p.x - lo.x, p.y - lo.y, p.z - lo.z];
    for p in &b.polys {
        for w in 1..p.pts.len().saturating_sub(1) {
            let (a, b, c) = (at(&p.pts[0]), at(&p.pts[w]), at(&p.pts[w + 1]));
            let v = a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
            six += v;
            (0..3).for_each(|i| m[i] += v * (a[i] + b[i] + c[i]) / 4.0);
        }
    }
    let mid = m.map(|x| if six.abs() < 1e-12 { 0.0 } else { x / six });
    vec![b.volume(), b.area(), lo.x, lo.y, lo.z - z0, hi.x, hi.y, hi.z - z0, mid[0], mid[1], mid[2]]
}

fn same_body(now: &[f64], file: &J) -> bool {
    let near = |(a, b): (&f64, &J)| b.as_f64().is_some_and(|b| (a - b).abs() <= 1e-6 * a.abs().max(1.0));
    file.as_array().is_some_and(|f| f.len() == now.len() && now.iter().zip(f).all(near))
}

fn pending_json(rels: &[String]) -> J {
    J::Array(rels.iter().map(|r| J::String(r.clone())).collect())
}

fn pending_of(vals: &BTreeMap<String, J>) -> Vec<String> {
    vals.get(PENDING)
        .and_then(J::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceRebase {
    /// Base guid and the fields that now read as the file does.
    pub moved: Vec<(String, Vec<(String, J)>)>,
    /// No longer in the file.
    pub gone: Vec<String>,
    pub linked: Vec<WrittenLink>,
    /// Elements already in the file whose pending links were tried again: guid and what is still
    /// pending (empty clears it).
    pub relinked: Vec<(String, Vec<String>)>,
    /// All openings of the file that stand for a cut of ours: GlobalId of the element, part key
    /// ([`CUT_PART`] and what cuts) and GlobalId of the opening. `None`: as before.
    pub cuts: Option<Vec<(String, String, String)>>,
}

/// Start of the `ext_part` keys of openings that stand for a cut by a joined element.
pub const CUT_PART: &str = "cut|";

/// Every field a base of this row holds, as an import would record it.
fn row_fields(
    db: &rusqlite::Connection,
    table: &str,
    id: i64,
) -> Result<Option<BTreeMap<String, J>>, Error> {
    let table = ident(table)?;
    let mut keys: Vec<String> = db
        .prepare_cached("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    keys.retain(|k| k != "id");
    if table == "slab" {
        keys.push("rings".to_string());
    }
    keys.extend(
        props_of(db, table, id)?
            .into_keys()
            .map(|k| format!("p:{k}")),
    );
    current_fields(db, table, id, &keys)
}

/// An edit the file could not hold: (kind, row id, field). Id -1 stands for every row of the kind,
/// an empty field for every field of the row.
pub type Unwritten = HashSet<(String, i64, String)>;

fn held_back(u: &Unwritten, kind: &str, id: i64, field: &str) -> bool {
    [id, -1].into_iter().any(|i| {
        [field, ""]
            .into_iter()
            .any(|f| u.contains(&(kind.to_string(), i, f.to_string())))
    })
}

impl Model {
    fn level_of_mass(&self, id: i64) -> Result<f64, Error> {
        let q = "SELECT l.elevation FROM mass m JOIN level l ON l.id=m.level WHERE m.id=?1";
        Ok(self.db.query_row(q, [id], |r| r.get(0))?)
    }

    /// Solid forms of `source` whose body in the file lacks a cut by a joined element or void form,
    /// or keeps one the project took away or changed.
    pub fn cuts_behind(&self, source: &str) -> Result<Vec<i64>, Error> {
        let parts = self.source_operands(source)?;
        let mut st = self.db.prepare(
            "SELECT e.ref, b.vals FROM src_base b JOIN ext_ref e ON e.source=b.source AND e.guid=b.guid \
             JOIN mass m ON m.id=e.ref WHERE b.source=?1 AND b.kind='mass' AND e.kind='mass' AND m.void=0 \
             ORDER BY e.ref",
        )?;
        let rows = st
            .query_map([source], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = vec![];
        for (id, text) in rows {
            let vals = super::parse_fields(&text);
            if vals.contains_key(GONE) || parts.iter().any(|p| p.2 == id) {
                continue;
            }
            let file = vals.get(CUTS);
            if file.is_none() && !crate::mass::has_cutters(&self.db, id)? {
                continue;
            }
            let behind = match (self.joined_body("mass", id), file) {
                (Err(Error::Cancelled), _) => return Err(Error::Cancelled),
                (Err(_), _) => true,
                (Ok(b), Some(f)) => !same_body(&measures(&b, self.level_of_mass(id)?), f),
                // a cutter beside the body, or in a hole the file has, takes nothing
                (Ok(b), None) => self.mass_body(id)?.volume() - b.volume() > 1e-9,
            };
            if behind {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// Openings in roofs, slabs and ceilings that neither the import of `source` made nor a save put
    /// into the file with their host: opening, host kind, host. An opening of a new host goes with
    /// it; one in a ceiling goes nowhere.
    pub fn openings_not_in_source(&self, source: &str) -> Result<Vec<(i64, String, i64)>, Error> {
        let q = "SELECT o.id, o.host_kind, o.host, b.vals FROM host_opening o \
                 LEFT JOIN ext_ref e ON e.source=?1 AND e.kind=o.host_kind AND e.ref=o.host \
                 LEFT JOIN src_base b ON b.source=e.source AND b.guid=e.guid \
                 WHERE (e.guid IS NOT NULL OR o.host_kind='ceiling') \
                 AND NOT EXISTS (SELECT 1 FROM prop p WHERE p.kind='host_opening' AND p.ref=o.id AND p.key=?2) \
                 GROUP BY o.id ORDER BY o.id";
        let mut st = self.db.prepare(q)?;
        let rows = st
            .query_map(params![source, crate::keys::IMPORT_MADE_PROP], |r| {
                Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get::<_, Option<String>>(3)?))
            })?
            .collect::<Result<Vec<((i64, String, i64), Option<String>)>, _>>()?;
        let noted = |id: i64, vals: Option<String>| {
            let vals = vals.map(|v| super::parse_fields(&v)).unwrap_or_default();
            vals.get(HOLES).is_some_and(|h| h.get(id.to_string()).is_some())
        };
        Ok(rows.into_iter().filter_map(|(o, vals)| (!noted(o.0, vals)).then_some(o)).collect())
    }

    /// Roofs and slabs of `source` with an opening or skylight of the file moved, resized or
    /// deleted here.
    pub fn hosts_with_changed_openings(&self, source: &str) -> Result<Vec<(String, i64)>, Error> {
        Ok(self.changed_openings(source)?.into_iter().map(|(kind, id, _)| (kind, id)).collect())
    }

    /// The same, with whether a skylight is among them: it is an element of its own in the file, so
    /// writing the roof again does not carry it.
    pub fn changed_openings(&self, source: &str) -> Result<Vec<(String, i64, bool)>, Error> {
        let mut st = self.db.prepare(
            "SELECT e.kind, e.ref, b.vals FROM ext_ref e JOIN src_base b ON b.source=e.source AND b.guid=e.guid \
             WHERE e.source=?1 AND b.kind=e.kind \
             AND (e.kind='roof' AND e.ref IN (SELECT id FROM roof) OR e.kind='slab' AND e.ref IN (SELECT id FROM slab)) \
             AND (instr(CAST(b.vals AS TEXT), '\"~holes\"') > 0 OR instr(CAST(b.vals AS TEXT), '.here\"') > 0) ORDER BY e.kind, e.ref",
        )?;
        let rows = st
            .query_map([source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<(String, i64, String)>, _>>()?;
        let mut out = vec![];
        for (kind, id, text) in rows {
            let vals = super::parse_fields(&text);
            if vals.contains_key(GONE) {
                continue;
            }
            let now = holes(&self.db, &kind, id)?;
            let changed = match vals.get(HOLES).and_then(J::as_object) {
                Some(then) => then.iter().any(|(k, v)| now.get(k) != Some(v)),
                None => lost(vals.get(OPENINGS_HERE), now.values().filter_map(J::as_str).map(String::from).collect()),
            };
            let mut lantern = false;
            if kind == "roof" {
                let q = "SELECT x || ' ' || y || ' ' || width || ' ' || length || ' ' || curb FROM skylight WHERE roof=?1";
                let lanterns = self.db.prepare_cached(q)?.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
                lantern = lost(vals.get(LANTERNS_HERE), lanterns);
            }
            if changed || lantern {
                out.push((kind, id, lantern));
            }
        }
        Ok(out)
    }

    /// Slabs, walls and roofs of `source` shaped here by what their own row does not hold: points of
    /// a slab, the bottom or niches of a wall, arcs or join of a roof.
    pub fn shapes_behind(&self, source: &str) -> Result<Vec<ShapeBehind>, Error> {
        let mut st = self.db.prepare(
            "SELECT b.guid, b.ifc_guid, e.kind, e.ref, b.vals FROM ext_ref e JOIN src_base b ON b.source=e.source AND b.guid=e.guid \
             WHERE e.source=?1 AND b.kind=e.kind \
             AND (e.kind='slab' AND e.ref IN (SELECT id FROM slab) OR e.kind='wall' AND e.ref IN (SELECT id FROM wall) \
                  OR e.kind='roof' AND e.ref IN (SELECT id FROM roof)) \
             AND (e.kind='slab' AND e.ref IN (SELECT slab FROM slab_shape) \
                  OR e.kind='wall' AND e.ref IN (SELECT wall FROM wall_profile UNION SELECT wall FROM wall_attach) \
                  OR e.kind='roof' AND (e.ref IN (SELECT roof FROM roof_ext) OR instr(CAST(b.vals AS TEXT), '\"~ext.here\"') > 0) \
                  OR instr(CAST(b.vals AS TEXT), '\"~shape\"') > 0) ORDER BY e.kind, e.ref",
        )?;
        let rows = st
            .query_map([source], |r| {
                let of = ShapeBehind { guid: r.get(0)?, ifc_guid: r.get(1)?, kind: r.get(2)?, id: r.get(3)?, now: String::new() };
                Ok((of, r.get(4)?))
            })?
            .collect::<Result<Vec<(ShapeBehind, String)>, _>>()?;
        let made = "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='roof_ext' AND ref=?1 AND key=?2)";
        let mut walls = crate::cuts::Shapes::default();
        let mut out = vec![];
        for (mut s, text) in rows {
            let vals = super::parse_fields(&text);
            if vals.contains_key(GONE) {
                continue;
            }
            s.now = side_shape(&self.db, &mut walls, &s.kind, s.id)?;
            let file = match vals.get(SHAPE).or_else(|| vals.get(EXT_HERE)).and_then(J::as_str) {
                Some(v) => v,
                // made by an import that left no note of it
                None if s.kind == "roof" && self.db.query_row(made, params![s.id, crate::keys::IMPORT_MADE_PROP], |r| r.get::<_, bool>(0))? => continue,
                None => "",
            };
            if s.now != file && !(s.now.is_empty() && file == NO_EXT) {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// What to move once the file is in place. `unwritten` are the edits the file could not hold:
    /// they stay changes, one by one, so nothing reads as saved that is not in the file and
    /// nothing saved is written again. `linked`:
    /// (link kind, row, guid) of elements the write added.
    pub fn plan_source_rebase(
        &self,
        source: &str,
        unwritten: &Unwritten,
        linked: &[(String, i64, String)],
    ) -> Result<SourceRebase, Error> {
        let mut r = SourceRebase::default();
        let parts = self.source_operands(source)?;
        r.gone.extend(parts.iter().map(|p| p.0.clone()));
        for c in self.local_changes(source, false)? {
            if c.kind == "mass" && parts.iter().any(|p| p.2 == c.id) {
                continue;
            }
            match c.change {
                ChangeKind::Edited => {
                    let mut fields: Vec<_> = c
                        .fields
                        .into_iter()
                        .filter(|f| !f.field.starts_with('~'))
                        .filter(|f| !held_back(unwritten, &c.kind, c.id, &f.field))
                        .map(|f| (f.field, f.mine))
                        .collect();
                    // the next reading compares the type the file names with this note
                    if c.kind == "opening" && fields.iter().any(|f| f.0 == "etype") {
                        let q = "SELECT o.kind||':'||trim(t.name) FROM opening o JOIN elem_type t ON t.id=o.etype WHERE o.id=?1";
                        let said: Option<String> = self.db.query_row(q, [c.id], |r| r.get(0)).optional()?;
                        fields.extend(said.map(|s| ("~etype".to_string(), J::String(s))));
                    }
                    // the file now holds the joined body: `cuts_behind` compares against it
                    if c.kind == "mass" && fields.iter().any(|f| !f.0.starts_with("p:")) && !held_back(unwritten, &c.kind, c.id, "form") {
                        let had = load_base(&self.db, &mut Shapes::new(), source, &c.guid)?
                            .is_some_and(|b| b.vals.contains_key(CUTS));
                        if had || crate::mass::has_cutters(&self.db, c.id)? {
                            if let Ok(b) = self.joined_body("mass", c.id) {
                                fields.push((CUTS.to_string(), json!(measures(&b, self.level_of_mass(c.id)?))));
                            }
                        }
                    }
                    if fields.iter().any(|f| !f.0.starts_with("p:") && !f.0.starts_with('~')) {
                        let now = holes(&self.db, &c.kind, c.id)?;
                        // an opening taken away since must not read as held when it comes back
                        let had = load_base(&self.db, &mut Shapes::new(), source, &c.guid)?
                            .is_some_and(|b| b.vals.contains_key(HOLES) || b.vals.contains_key(OPENINGS_HERE));
                        if had || !now.is_empty() {
                            fields.push((HOLES.to_string(), J::Object(now)));
                        }
                    }
                    r.moved.push((c.guid, fields));
                }
                ChangeKind::DeletedLocally => {
                    if !held_back(unwritten, &c.kind, c.id, "") {
                        r.gone.push(c.guid)
                    }
                }
                ChangeKind::AddedLocally => {}
            }
        }
        for s in self.shapes_behind(source)? {
            // written with the geometry: held back with any part of it
            if unwritten.iter().any(|u| u.0 == s.kind && (u.1 == s.id || u.1 == -1) && !u.2.starts_with("p:") && !u.2.starts_with('~')) {
                continue;
            }
            let mut note = vec![(SHAPE.to_string(), J::String(s.now))];
            let at = r.moved.iter().position(|m| m.0 == s.guid);
            // its openings went into the file with it
            if !at.is_some_and(|at| r.moved[at].1.iter().any(|f| f.0 == HOLES)) {
                let now = holes(&self.db, &s.kind, s.id)?;
                let had = load_base(&self.db, &mut Shapes::new(), source, &s.guid)?
                    .is_some_and(|b| b.vals.contains_key(HOLES) || b.vals.contains_key(OPENINGS_HERE));
                if had || !now.is_empty() {
                    note.push((HOLES.to_string(), J::Object(now)));
                }
            }
            match at {
                Some(at) => r.moved[at].1.append(&mut note),
                None => r.moved.push((s.guid, note)),
            }
        }
        for (link, id, guid) in linked {
            let second = link == "opening_fill";
            let table = if second { "opening" } else { link.as_str() };
            if held_back(unwritten, table, *id, "") {
                continue;
            }
            let Some(mut vals) = row_fields(&self.db, table, *id)? else {
                continue;
            };
            // circuits are never written: all of a new panel are still to be told of
            if table == "comp" {
                vals.insert(super::CIRCUITS_HERE.to_string(), json!({}));
            }
            // nor are zones
            if table == "room" {
                vals.insert(super::ZONE_HERE.to_string(), json!(""));
            }
            // no property of a void form is in the file: the base must not claim one
            if table == "mass" && crate::mass::is_void(&self.db, table, *id)? {
                vals.retain(|k, _| !k.starts_with("p:"));
            }
            // without a joined body the write took the whole form
            if table == "mass" && crate::mass::has_cutters(&self.db, *id)? {
                if let Ok(b) = self.joined_body("mass", *id) {
                    vals.insert(CUTS.to_string(), json!(measures(&b, self.level_of_mass(*id)?)));
                }
            }
            let cut = holes(&self.db, table, *id)?;
            if !cut.is_empty() {
                vals.insert(HOLES.to_string(), J::Object(cut));
            }
            let shape = side_shape(&self.db, &mut crate::cuts::Shapes::default(), table, *id)?;
            if !shape.is_empty() {
                vals.insert(SHAPE.to_string(), J::String(shape));
            }
            r.linked.push(WrittenLink {
                link: link.clone(),
                id: *id,
                guid: guid.clone(),
                vals: (!second).then_some(vals),
                pending: vec![],
            });
        }
        Ok(r)
    }

    /// Elements the file holds without a material or type link that an earlier save could not
    /// write. A deleted element has nothing to link any more.
    pub fn pending_links(&self, source: &str) -> Result<Vec<PendingLink>, Error> {
        let mut st = self.db.prepare(
            "SELECT b.guid, b.kind, b.vals, e.kind, e.ref FROM src_base b              JOIN ext_ref e ON e.source=b.source AND e.guid=b.guid              WHERE b.source=?1 AND instr(CAST(b.vals AS TEXT), '\"~link\"') > 0 ORDER BY b.guid",
        )?;
        let rows = st
            .query_map([source], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = vec![];
        for (guid, text, kind, id) in rows {
            let vals: BTreeMap<String, J> = super::parse_fields(&text);
            let rels = pending_of(&vals);
            if rels.is_empty() || vals.contains_key(GONE) {
                continue;
            }
            let table = if kind == "opening_fill" { "opening" } else { kind.as_str() };
            let q = format!("SELECT EXISTS(SELECT 1 FROM {} WHERE id=?1)", ident(table)?);
            if self.db.query_row(&q, [id], |r| r.get::<_, i64>(0))? == 0 {
                continue;
            }
            out.push(PendingLink {
                guid,
                table: table.to_string(),
                id,
                rels,
            });
        }
        Ok(out)
    }

    /// Gives up the pending links of `source` (those of one table, or all): the file keeps what it
    /// holds, the model keeps its links, and the next save no longer retries them. One undo step.
    pub fn drop_pending_links(&mut self, source: &str, table: Option<&str>) -> Result<usize, Error> {
        let list: Vec<PendingLink> = self
            .pending_links(source)?
            .into_iter()
            .filter(|l| table.map_or(true, |t| l.table == t))
            .collect();
        if list.is_empty() {
            return Ok(0);
        }
        self.op("src_drop_link", |db| {
            let mut inv = Inv::default();
            let mut shapes = Shapes::new();
            let mut n = 0;
            for l in &list {
                let Some(mut base) = load_base(db, &mut shapes, source, &l.guid)? else {
                    continue;
                };
                inv = inv.restore(db, "src_base", "id", base.row)?;
                base.vals.remove(PENDING);
                db.execute(
                    "UPDATE src_base SET vals=?2 WHERE id=?1",
                    params![base.row, fields_text(&base.vals)],
                )?;
                n += 1;
            }
            Ok((n, 0, inv))
        })
    }

    /// Gives up one pending link of one element (`rel`), or all of its links when `rel` is None.
    /// Other elements of the same table keep theirs. Returns how many links were dropped. One undo
    /// step.
    pub fn drop_pending_link(
        &mut self,
        source: &str,
        guid: &str,
        rel: Option<&str>,
    ) -> Result<usize, Error> {
        let has = self
            .pending_links(source)?
            .into_iter()
            .find(|l| l.guid == guid)
            .map_or(0, |l| l.rels.iter().filter(|r| rel.map_or(true, |x| *r == x)).count());
        if has == 0 {
            return Ok(0);
        }
        self.op("src_drop_link", |db| {
            let mut shapes = Shapes::new();
            let Some(mut base) = load_base(db, &mut shapes, source, guid)? else {
                return Ok((0, 0, Inv::default()));
            };
            let inv = Inv::default().restore(db, "src_base", "id", base.row)?;
            let rest: Vec<String> = pending_of(&base.vals)
                .into_iter()
                .filter(|r| rel.is_some_and(|x| r != x))
                .collect();
            if rest.is_empty() {
                base.vals.remove(PENDING);
            } else {
                base.vals.insert(PENDING.to_string(), pending_json(&rest));
            }
            db.execute(
                "UPDATE src_base SET vals=?2 WHERE id=?1",
                params![base.row, fields_text(&base.vals)],
            )?;
            Ok((has, 0, inv))
        })
    }

    /// Applies a plan to the live model, whatever was edited since it was taken. Outside undo: the
    /// file does not change back with an undo, so an undone edit is an edit against this base.
    pub fn apply_source_rebase(&self, source: &str, r: &SourceRebase) -> Result<(), Error> {
        let tx = self.db.unchecked_transaction()?;
        let mut shapes = Shapes::new();
        for (guid, fields) in &r.moved {
            let Some(mut base) = load_base(&tx, &mut shapes, source, guid)? else {
                continue;
            };
            base.vals.extend(fields.iter().cloned());
            tx.execute(
                "UPDATE src_base SET vals=?2 WHERE id=?1",
                params![base.row, fields_text(&base.vals)],
            )?;
        }
        // the row stays: an undo that brings the element back must read as an addition
        let gone = json!({ GONE: true }).to_string();
        for guid in &r.gone {
            tx.execute(
                "UPDATE src_base SET shape=0, hashes=x'', vals=?3 WHERE source=?1 AND guid=?2",
                params![source, guid, gone],
            )?;
        }
        for l in &r.linked {
            tx.execute(
                "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,?3,?4)",
                params![source, l.guid, l.link, l.id],
            )?;
            let Some(vals) = &l.vals else { continue };
            let mut vals = vals.clone();
            if !l.pending.is_empty() {
                vals.insert(PENDING.to_string(), pending_json(&l.pending));
            }
            let text = fields_text(&vals);
            let n = tx.execute(
                "UPDATE src_base SET kind=?3, shape=0, hashes=x'', vals=?4, ifc_guid=?2 \
                 WHERE source=?1 AND guid=?2",
                params![source, l.guid, l.link, text],
            )?;
            if n == 0 {
                tx.execute(
                    "INSERT INTO src_base(source,guid,kind,shape,hashes,vals,ifc_guid) \
                     VALUES (?1,?2,?3,0,x'',?4,?2)",
                    params![source, l.guid, l.link, text],
                )?;
            }
        }
        for (guid, rels) in &r.relinked {
            let Some(mut base) = load_base(&tx, &mut shapes, source, guid)? else {
                continue;
            };
            if base.vals.contains_key(GONE) {
                continue;
            }
            if rels.is_empty() {
                base.vals.remove(PENDING);
            } else {
                base.vals.insert(PENDING.to_string(), pending_json(rels));
            }
            tx.execute(
                "UPDATE src_base SET vals=?2 WHERE id=?1",
                params![base.row, fields_text(&base.vals)],
            )?;
        }
        if let Some(cuts) = &r.cuts {
            tx.execute(
                "DELETE FROM ext_part WHERE source=?1 AND substr(part, 1, ?2)=?3",
                params![source, CUT_PART.len() as i64, CUT_PART],
            )?;
            for (parent, part, guid) in cuts {
                tx.execute(
                    "INSERT OR REPLACE INTO ext_part(source,parent,part,guid) VALUES (?1,?2,?3,?4)",
                    params![source, parent, part, guid],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
