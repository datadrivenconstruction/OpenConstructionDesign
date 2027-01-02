// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC patch back end: writes a changed copy of an imported file. Every statement that no edit
//! touches is copied byte for byte; changed elements get new geometry entities, their product
//! lines are rewritten by GlobalId, deleted ones leave their relations, new ones are appended above
//! the highest id. Anything uncertain returns [`PatchError::Doubt`] with no output kept: the caller
//! rewrites to a copy instead and says so. A doubt never replaces the source itself.

mod cuts;
mod graft;
mod lines;
mod props;
mod refs;
mod types;

use std::collections::{BTreeMap, HashMap, HashSet};
use ddc_model::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use ddc_model::source::file::hash_file;
use ddc_model::source::{ChangeKind, CircuitChange, PendingLink, SourceRebase, CIRCUITS_HERE, ZONE_HERE};
use ddc_model::Model;
use rusqlite::OptionalExtension;
use serde_json::Value as J;

use self::lines::{parse_ent, quick_id, single_ref, split_top, Stmts};
use self::refs::Index;
use super::export::cuts::one_plan;
use super::export::sink::{ExportStats, NotExported};
use super::import::{file_units, own_units, OwnUnit, Units, MADE_KEY};
use super::reader::{StepFile, StreamOptions};
use super::step::{compress_guid, hash128};
use crate::job::{Progress, CANCELLED};

pub const DOUBT_SOURCE: &str = "ifc_patch.fallback.source_changed";
pub const DOUBT_ZIP: &str = "ifc_patch.fallback.zipped";
pub const DOUBT_SOURCES: &str = "ifc_patch.fallback.sources";
pub const DOUBT_SCHEMA: &str = "ifc_patch.fallback.schema";
pub const DOUBT_STRUCTURE: &str = "ifc_patch.fallback.structure";
pub const DOUBT_EDIT: &str = "ifc_patch.fallback.edit";
pub const DOUBT_TYPES: &str = "ifc_patch.fallback.types";
/// A new level needs the one building of the file, and there is none or more than one.
pub const DOUBT_BUILDING: &str = "ifc_patch.fallback.building";
/// A new element has nested parts (ports and the like), which the patch does not write.
pub const DOUBT_NESTED: &str = "ifc_patch.fallback.nested";
/// A part of an edited stair or ramp is also used by something the patch cannot account for.
pub const DOUBT_SHARED: &str = "ifc_patch.fallback.shared_part";

pub const REASON_SCHEMA: &str = "ifc_patch.reason.schema";
/// A new element, by the same cause.
pub const REASON_NEW: &str = "ifc_patch.reason.new_schema";
pub const REASON_PROP: &str = "ifc_patch.reason.prop";
/// A weight of a source that an earlier build read without its unit.
pub const REASON_MASS: &str = "ifc_patch.reason.mass";
pub const REASON_EXPORT: &str = "ifc_patch.reason.no_export";
/// The kind goes into an exported IFC, not into the source.
pub const REASON_KIND: &str = "ifc_patch.reason.new_kind";
/// Openings or skylights of an element of the source were moved, resized or deleted.
pub const REASON_HOLES: &str = "ifc_patch.reason.openings";
/// Circuits of an imported panel were changed or deleted.
pub const REASON_CIRCUITS: &str = "ifc_patch.reason.circuits";
/// A room was put into a zone of the file or taken out of one.
pub const REASON_ZONE: &str = "ifc_patch.reason.zone";
pub const REASON_LINK: &str = "ifc_patch.reason.link";

/// Kinds whose geometry the exporter and importer carry through one product line, or through a
/// whole and its aggregated parts (stairs and ramps).
const GEOM_KINDS: [&str; 14] = [
    "wall", "opening", "slab", "col", "beam", "mesh", "roof", "ceiling", "room", "stair", "ramp",
    "railing", "mass", "iso_footing",
];
/// Kinds whose exported shape is local to the product placement, with the columns that move only
/// that placement. Stairs, railings and MEP runs are exported with world coordinates in the shape,
/// so a move of theirs changes the representation and stays a full edit.
const PLACE_FIELDS: [(&str, &[&str]); 1] = [("comp", &["x", "y", "z", "rotation", "level"])];
/// Model tables that can gain rows but are not in the journal of local additions. A new row of a
/// kind the patch cannot write is named in the report.
const OTHER_TABLES: [&str; 33] = [
    "comp", "roof", "mep_run", "room_sep", "level", "stair", "railing", "ramp", "iso_footing", "strip_footing",
    "raft", "brace", "truss", "beam_system", "toposolid", "topo_pad", "sweep", "skylight", "soffit", "roof_taper",
    "shaft", "rebar_set", "freeform", "gridshell", "panel_system", "shell_elem", "steel_conn", "zone", "mep_system",
    "host_opening", "wall_sweep", "roof_drain", "asm_joint",
];
const SPATIAL: [&str; 4] = ["IFCPROJECT", "IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY"];

#[derive(Clone, Debug, PartialEq)]
pub enum PatchError {
    /// The patch cannot be trusted; `key` is a catalog key for the report.
    Doubt { key: &'static str, detail: String },
    /// I/O, database or cancel: not a reason to change the writer.
    Failed(String),
}

impl std::fmt::Display for PatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatchError::Doubt { detail, .. } => f.write_str(detail),
            PatchError::Failed(e) => f.write_str(e),
        }
    }
}

fn doubt(key: &'static str, detail: impl Into<String>) -> PatchError {
    PatchError::Doubt {
        key,
        detail: detail.into(),
    }
}

fn failed(e: impl ToString) -> PatchError {
    PatchError::Failed(e.to_string())
}

/// What the check of a finished patch expects to read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Expect {
    pub schema_name: String,
    pub guids: HashSet<String>,
    pub dangling: u64,
    pub dup_guids: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatchOutput {
    pub stats: ExportStats,
    /// (kind, catalog key of the reason): edits the file's schema cannot hold.
    pub will_not: Vec<(String, String)>,
    /// Row id of an entry of `will_not` that is about one element, by its index.
    pub rows: BTreeMap<usize, i64>,
    /// (kind, row id or -1 for every row, field or "" for every field): the edits that are not in
    /// the output, one by one.
    pub unwritten: HashSet<(String, i64, String)>,
    pub edited: u64,
    pub added: u64,
    pub removed: u64,
    /// (link kind, row, guid) of elements the output holds and the model has no link for.
    pub linked: Vec<(String, i64, String)>,
    /// (guid, relation) of links the output still lacks, new elements and retried ones alike.
    pub pending_links: Vec<(String, String)>,
    /// Elements of the file whose pending links were tried again in this write.
    pub retried: Vec<String>,
    /// The model holds nothing the source lacks; false also when an edit cannot be written.
    pub no_changes: bool,
    /// The openings of ours the output holds ([`SourceRebase::cuts`]); None in a plain copy.
    pub cuts: Option<Vec<(String, String, String)>>,
    /// None when the output is a plain copy of the source.
    pub expect: Option<Expect>,
}

/// One property change of an element.
#[derive(Clone)]
struct PropEdit {
    pub guid: String,
    pub kind: String,
    pub id: i64,
    pub key: String,
    pub value: J,
}

/// One element whose type column changed; `name` is the new type's name in the model.
struct TypeEdit {
    pub guid: String,
    pub kind: String,
    pub id: i64,
    pub name: String,
}

/// One element with a geometry or attribute change.
struct GeomEdit {
    pub guid: String,
    pub kind: String,
    /// The model row, -1 when the edit is not one of its own.
    pub id: i64,
    pub renamed: bool,
    /// Only the placement changed: the file keeps its representation byte for byte.
    pub place_only: bool,
}

#[derive(Default)]
struct Work {
    pub deleted: Vec<String>,
    pub geom: Vec<GeomEdit>,
    pub props: Vec<PropEdit>,
    pub types: Vec<TypeEdit>,
    pub added: Vec<(String, i64)>,
    /// Roofs and slabs of the file with changed openings that are not written with their shape.
    pub holes: Vec<(String, i64)>,
    /// Circuits the file does not hold as they are here; a deleted one stands under its panel.
    pub circuits: Vec<CircuitChange>,
    /// Rooms in another zone than the file puts them in.
    pub zoned: Vec<i64>,
    /// Zones of the file with another name here.
    pub zone_names: Vec<i64>,
    /// Zones of the file deleted here: their rooms are in `zoned`, the file keeps the zone.
    pub zones_gone: Vec<i64>,
    /// Elements already in the file that lack a link an earlier save could not write.
    pub relink: Vec<PendingLink>,
    /// Openings for cuts by joined elements.
    pub cuts: cuts::Sync,
}

impl Work {
    fn is_empty(&self) -> bool {
        self.deleted.is_empty()
            && self.geom.is_empty()
            && self.props.is_empty()
            && self.types.is_empty()
            && self.added.is_empty()
            && self.holes.is_empty()
            && self.circuits.is_empty()
            && self.zoned.is_empty()
            && self.zone_names.is_empty()
            && self.relink.is_empty()
            && self.cuts.is_empty()
    }
}

/// Everything the patch will change in the output.
struct Out {
    next: u32,
    eol: &'static str,
    pub lines: Vec<u8>,
    pub replace: HashMap<u32, Vec<u8>>,
    pub remove: HashSet<u32>,
    pub will_not: Vec<(String, String)>,
    pub rows: BTreeMap<usize, i64>,
    pub unwritten: HashSet<(String, i64, String)>,
    pub warnings: Vec<String>,
    pub new_guids: HashSet<String>,
    pub touched: Vec<String>,
    pub linked: Vec<(String, i64, String)>,
    pub pending_links: Vec<(String, String)>,
    pub retried: Vec<String>,
    /// Elements of the file whose shape changed, so their measured quantities no longer hold.
    pub stale: HashSet<u32>,
    /// Kept parts whose quantity lines were measured again: their sets stay.
    pub remeasured: HashSet<u32>,
    pub by_kind: BTreeMap<String, u64>,
    pub edited: u64,
    pub added: u64,
    /// Parts of edited wholes that the model no longer has, removed with their lines.
    pub gone: u64,
}

impl Out {
    /// An edit the output does not hold: a row in the report, and the edit stays pending.
    /// `id` -1 and `field` "" stand for every row and every field.
    pub fn deny(&mut self, kind: &str, id: i64, field: &str, reason: &str) {
        if id >= 0 {
            self.rows.insert(self.will_not.len(), id);
        }
        self.will_not.push((kind.to_string(), reason.to_string()));
        self.unwritten
            .insert((kind.to_string(), id, field.to_string()));
    }

    /// A link of an appended element (material, type) the file cannot hold. The element itself is in
    /// the file and stays recorded as written (it is linked, so the next save edits it and never
    /// appends it again); only the link is listed as not written and kept pending under `~link`.
    pub fn deny_link(&mut self, table: &str, row: i64, guid: &str, rel: &str, why: &str) {
        self.warnings
            .push(format!("{guid}: {rel} not written, {why} does not fit the file"));
        self.deny(table, row, "~link", REASON_LINK);
        let key = (guid.to_string(), rel.to_string());
        if !self.pending_links.contains(&key) {
            self.pending_links.push(key);
        }
    }

    fn new(ix: &Index) -> Self {
        Self {
            next: ix.max_id,
            eol: if ix.crlf { "\r\n" } else { "\n" },
            lines: vec![],
            replace: HashMap::new(),
            remove: HashSet::new(),
            will_not: vec![],
            rows: BTreeMap::new(),
            unwritten: HashSet::new(),
            warnings: vec![],
            new_guids: HashSet::new(),
            touched: vec![],
            linked: vec![],
            pending_links: vec![],
            retried: vec![],
            stale: HashSet::new(),
            remeasured: HashSet::new(),
            by_kind: BTreeMap::new(),
            edited: 0,
            added: 0,
            gone: 0,
        }
    }

    pub fn alloc(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    pub fn put(&mut self, id: u32, ty: &str, args: &[u8]) {
        self.lines
            .extend_from_slice(format!("#{id}={ty}(").as_bytes());
        self.lines.extend_from_slice(args);
        self.lines.extend_from_slice(b");");
        self.lines.extend_from_slice(self.eol.as_bytes());
    }

    pub fn add(&mut self, ty: &str, args: &[u8]) -> u32 {
        let id = self.alloc();
        self.put(id, ty, args);
        id
    }

    /// Statement `id` becomes `TY(args)`.
    pub fn swap(&mut self, id: u32, ty: &str, args: &[u8]) {
        let mut b = format!("#{id}={ty}(").into_bytes();
        b.extend_from_slice(args);
        b.push(b')');
        self.replace.insert(id, b);
    }

    /// Arguments of a relation as this patch left them so far.
    pub fn current_args(&self, id: u32, orig: &[u8]) -> Vec<u8> {
        self.replace
            .get(&id)
            .and_then(|b| parse_ent(b).map(|e| e.args.to_vec()))
            .unwrap_or_else(|| orig.to_vec())
    }

    /// A GlobalId stable across saves, from `seed`.
    pub fn new_guid(&mut self, seed: &str, ix: &Index) -> String {
        let mut salt = 0u32;
        loop {
            let g = compress_guid(hash128(&format!("ddc-patch|{seed}|{salt}")));
            if !ix.rooted.contains_key(&g) && self.new_guids.insert(g.clone()) {
                return g;
            }
            salt += 1;
        }
    }

    pub fn count(&mut self, kind: &str, guid: &str) {
        *self.by_kind.entry(kind.to_string()).or_default() += 1;
        self.touched.push(guid.to_string());
    }
}

/// A row exists for this GlobalId in the model.
fn alive(model: &Model, source: &str, guid: &str) -> Result<bool, PatchError> {
    let sql = model.sql();
    let mut st = sql
        .prepare_cached("SELECT kind, ref FROM ext_ref WHERE source=?1 AND guid=?2")
        .map_err(failed)?;
    let rows: Vec<(String, i64)> = st
        .query_map([source, guid], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(failed)?
        .collect::<Result<_, _>>()
        .map_err(failed)?;
    for (kind, id) in rows {
        if matches!(kind.as_str(), "project" | "site" | "building") {
            return Ok(true);
        }
        let table = if kind == "opening_fill" {
            "opening"
        } else {
            kind.as_str()
        };
        if !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(doubt(DOUBT_STRUCTURE, format!("unknown link kind {kind}")));
        }
        let q = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)");
        let n: i64 = sql.query_row(&q, [id], |r| r.get(0)).map_err(failed)?;
        if n != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn table_exists(model: &Model, t: &str) -> Result<bool, PatchError> {
    let n: i64 = model
        .sql()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [t],
            |r| r.get(0),
        )
        .map_err(failed)?;
    Ok(n > 0)
}

/// A column that changes which other rows an element belongs to: the patch does not rebuild those.
/// The `kind` of a stair is its shape, which its parts follow.
fn is_link_field(table: &str, f: &str) -> bool {
    matches!(f, "wall" | "system") || (f == "kind" && table != "stair") || f.ends_with("type")
        || (table == "iso_footing" && matches!(f, "col" | "material"))
}

/// Every changed column of a `kind` row moves only its placement.
fn placement_only(kind: &str, fields: &[&str]) -> bool {
    PLACE_FIELDS
        .iter()
        .find(|(k, _)| *k == kind)
        .is_some_and(|(_, cols)| !fields.is_empty() && fields.iter().all(|f| cols.contains(f)))
}

/// Name of the type row a changed column now points at.
fn type_name(model: &Model, table: &str, v: &J) -> Result<Option<String>, PatchError> {
    let Some(id) = v.as_i64().or_else(|| v.as_f64().map(|x| x as i64)) else {
        return Ok(None);
    };
    model
        .sql()
        .query_row(&format!("SELECT name FROM {table} WHERE id=?1"), [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(failed)
}

/// The type of a door or window hangs on the product that fills the opening.
fn door_type(model: &Model, source: &str, id: i64, value: &J) -> Result<TypeEdit, PatchError> {
    let missing = |what: &str| doubt(DOUBT_EDIT, format!("opening {id}: {what} not in the file"));
    let name = type_name(model, "elem_type", value)?.ok_or_else(|| missing("type"))?;
    let q = "SELECT guid FROM ext_ref WHERE source=?1 AND kind='opening_fill' AND ref=?2";
    let guid = model
        .sql()
        .query_row(q, (source, id), |r| r.get(0))
        .optional()
        .map_err(failed)?
        .ok_or_else(|| missing("door or window"))?;
    Ok(TypeEdit { guid, kind: "opening".into(), id, name })
}

/// The component is the door or window of an opening.
fn fills_opening(model: &Model, comp: i64) -> Result<bool, PatchError> {
    model
        .sql()
        .query_row("SELECT EXISTS(SELECT 1 FROM opening_comp WHERE comp=?1)", [comp], |r| r.get(0))
        .map_err(failed)
}

/// A void form only cuts, and the result of a boolean stands for its parts: no elements of the file.
fn no_element(model: &Model, id: i64) -> Result<bool, PatchError> {
    let q = concat!(
        "SELECT EXISTS(SELECT 1 FROM mass WHERE id=?1 AND (void<>0 OR id IN (",
        ddc_model::mass_operands_sql!(),
        ")))"
    );
    model.sql().query_row(q, [id], |r| r.get(0)).map_err(failed)
}

/// (winner, loser) of one join.
type Join = ((String, i64), (String, i64));

/// The void form cuts an element of this source whose missing cut nothing else names.
fn cuts_unnamed(model: &Model, source: &str, id: i64, joins: &mut Option<Vec<Join>>) -> Result<bool, PatchError> {
    if !model.mass(id).map_err(failed)?.void {
        return Ok(false);
    }
    let is = |e: &(String, i64)| e.0 == "mass" && e.1 == id;
    if joins.is_none() {
        *joins = Some(model.joins().map_err(failed)?);
    }
    for (w, l) in joins.iter().flatten().cloned() {
        let (kind, row) = match (is(&w), is(&l)) {
            (true, _) => l,
            (_, true) => w,
            _ => continue,
        };
        // these are named by `cuts_left_out`
        if kind == "mass" || ddc_model::CUT_KINDS.contains(&kind.as_str()) {
            continue;
        }
        let q = "SELECT EXISTS(SELECT 1 FROM ext_ref WHERE source=?1 AND kind=?2 AND ref=?3)";
        if model.sql().query_row(q, (source, &kind, row), |r| r.get(0)).map_err(failed)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The openings written for a void form carry none of its properties.
fn name_form_props(model: &Model, o: &mut Out) -> Result<(), PatchError> {
    let forms: Vec<i64> = o.linked.iter().filter(|l| l.0 == "mass").map(|l| l.1).collect();
    for id in forms {
        if !is_void(model, "mass", id)? {
            continue;
        }
        let q = "SELECT key FROM prop WHERE kind='mass' AND ref=?1 ORDER BY key";
        let mut st = model.sql().prepare(q).map_err(failed)?;
        let keys: Vec<String> = st.query_map([id], |r| r.get(0)).map_err(failed)?.collect::<Result<_, _>>().map_err(failed)?;
        for key in keys {
            let field = format!("p:{key}");
            if !o.unwritten.contains(&("mass".to_string(), id, field.clone())) {
                o.deny("mass", id, &field, REASON_PROP);
            }
        }
    }
    Ok(())
}

/// A void form: the file holds it only with the openings it makes ([`cuts`]).
fn is_void(model: &Model, kind: &str, id: i64) -> Result<bool, PatchError> {
    let q = "SELECT void<>0 FROM mass WHERE id=?1";
    let void = || model.sql().query_row(q, [id], |r| r.get(0)).optional().map_err(failed);
    Ok(kind == "mass" && void()?.unwrap_or(false))
}

fn gather(model: &Model, source: &str) -> Result<Work, PatchError> {
    let mut w = Work::default();
    // read once, and only if a void form asks for them
    let mut joins = None;
    let parts = model.source_operands(source).map_err(failed)?;
    w.deleted.extend(parts.iter().map(|(guid, ifc, _)| ifc.clone().unwrap_or_else(|| guid.clone())));
    for c in model.local_changes(source, true).map_err(failed)? {
        if c.kind == "mass" && parts.iter().any(|p| p.2 == c.id) {
            continue;
        }
        // a void form is no element of the file; a solid turned into one is still there as solid
        let turned = c.change == ChangeKind::Edited && c.fields.iter().any(|f| f.field == "void");
        if !turned && is_void(model, &c.kind, c.id)? && !(c.change == ChangeKind::AddedLocally && cuts_unnamed(model, source, c.id, &mut joins)?) {
            // the file holds no element for its properties: they are named as not written
            for f in &c.fields {
                if let Some(key) = f.field.strip_prefix("p:") {
                    let guid = c.ifc_guid.clone().unwrap_or_else(|| c.guid.clone());
                    w.props.push(PropEdit { guid, kind: c.kind.clone(), id: c.id, key: key.to_string(), value: f.mine.clone() });
                }
            }
            continue;
        }
        // zones are never written
        if c.kind == "zone" {
            match c.change {
                ChangeKind::Edited => w.zone_names.push(c.id),
                _ => w.zones_gone.push(c.id),
            }
            continue;
        }
        let guid = c.ifc_guid.clone().unwrap_or_else(|| c.guid.clone());
        match c.change {
            // the door or window of its opening, which is listed by itself
            ChangeKind::AddedLocally if c.kind == "comp" && fills_opening(model, c.id)? => {}
            ChangeKind::AddedLocally if c.kind == "mass" && no_element(model, c.id)? && !cuts_unnamed(model, source, c.id, &mut joins)? => {}
            ChangeKind::AddedLocally => w.added.push((c.kind, c.id)),
            ChangeKind::DeletedLocally => w.deleted.push(guid),
            ChangeKind::Edited => {
                let (mut geom, mut renamed) = (false, false);
                let mut fields: Vec<&str> = vec![];
                for f in &c.fields {
                    if let Some(key) = f.field.strip_prefix("p:") {
                        w.props.push(PropEdit {
                            guid: guid.clone(),
                            kind: c.kind.clone(),
                            id: c.id,
                            key: key.to_string(),
                            value: f.mine.clone(),
                        });
                    } else if c.kind == "opening" && f.field == "etype" {
                        // only the type relations move: the door keeps its shape
                        w.types.push(door_type(model, source, c.id, &f.mine)?);
                    } else if !f.field.starts_with('~') {
                        let table = types::type_table(&f.field)
                            .filter(|_| GEOM_KINDS.contains(&c.kind.as_str()));
                        if let Some(table) = table {
                            let name = type_name(model, table, &f.mine)?.ok_or_else(|| {
                                doubt(
                                    DOUBT_EDIT,
                                    format!("{} {}: type not in the file", c.kind, c.id),
                                )
                            })?;
                            w.types.push(TypeEdit {
                                guid: guid.clone(),
                                kind: c.kind.clone(),
                                id: c.id,
                                name,
                            });
                            // another type has other layers or another profile
                            geom = true;
                            continue;
                        }
                        if is_link_field(&c.kind, &f.field) {
                            return Err(doubt(
                                DOUBT_EDIT,
                                format!("{} {}: field {}", c.kind, c.id, f.field),
                            ));
                        }
                        renamed |= f.field == "name";
                        geom = true;
                        fields.push(f.field.as_str());
                    }
                }
                if geom {
                    let place_only = !GEOM_KINDS.contains(&c.kind.as_str());
                    if place_only && !placement_only(&c.kind, &fields) {
                        return Err(doubt(
                            DOUBT_EDIT,
                            format!("{} {}: geometry edit", c.kind, c.id),
                        ));
                    }
                    w.geom.push(GeomEdit {
                        guid,
                        kind: c.kind,
                        id: c.id,
                        renamed,
                        place_only,
                    });
                }
            }
        }
    }
    // a shape beside the row of its element: written with the element
    let edited: HashSet<(String, i64)> = w.geom.iter().map(|g| (g.kind.clone(), g.id)).collect();
    for s in model.shapes_behind(source).map_err(failed)? {
        if !edited.contains(&(s.kind.clone(), s.id)) {
            w.geom.push(GeomEdit { guid: s.ifc_guid.unwrap_or(s.guid), kind: s.kind, id: s.id, renamed: false, place_only: false });
        }
    }
    w.relink = model.pending_links(source).map_err(failed)?;
    let new = new_rows(model, source)?;
    // the shape of an edited roof or slab goes into the file with its openings
    let with_host = |kind: &str, host: i64| kind != "ceiling" && w.geom.iter().any(|g| !g.place_only && g.kind == kind && g.id == host);
    let taken: HashSet<i64> = model
        .openings_not_in_source(source)
        .map_err(failed)?
        .into_iter()
        .filter(|(_, kind, host)| with_host(kind, *host))
        .map(|o| o.0)
        .collect();
    let mut holes = model.changed_openings(source).map_err(failed)?;
    holes.retain(|(kind, host, lantern)| *lantern || !with_host(kind, *host));
    w.holes = holes.into_iter().map(|(kind, host, _)| (kind, host)).collect();
    w.circuits = model.circuits_not_in_source(source).map_err(failed)?;
    w.zoned = model.rooms_zoned_anew(source).map_err(failed)?;
    w.added.extend(new.into_iter().filter(|(t, id)| t != "host_opening" || !taken.contains(id)));
    Ok(w)
}

/// Rows of [`OTHER_TABLES`] that no import made.
fn new_rows(model: &Model, source: &str) -> Result<Vec<(String, i64)>, PatchError> {
    let mut out = vec![];
    let q = "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='ifc_marks' AND ref=0 AND key=?1)";
    let marked: bool = model.sql().query_row(q, [source], |r| r.get(0)).map_err(failed)?;
    let unmade = |t: &str, what: &str| {
        format!(
            "AND NOT EXISTS (SELECT 1 FROM prop p WHERE p.kind='{t}' AND p.ref={t}.id AND p.key='{MADE_KEY}' AND p.unit={t}.{what})"
        )
    };
    for t in OTHER_TABLES {
        // added rows of deletable kinds already came from `local_changes`: listing them twice
        // would append the element twice
        if ddc_model::source::DELETABLE.contains(&t) || !table_exists(model, t)? {
            continue;
        }
        if t == "host_opening" {
            let open = model.openings_not_in_source(source).map_err(failed)?;
            out.extend(open.into_iter().map(|o| (t.to_string(), o.0)));
            continue;
        }
        // the importer makes these without a link of their own
        let made = match t {
            "skylight" => format!("AND id NOT IN (SELECT ref FROM prop WHERE kind='skylight' AND key='{MADE_KEY}')"),
            "mep_system" if marked => unmade(t, "name"),
            "mep_system" => "AND id NOT IN (SELECT r.system FROM mep_run r JOIN ext_ref e ON e.kind='mep_run' AND e.ref=r.id)".into(),
            _ => String::new(),
        };
        let q = format!("SELECT id FROM {t} WHERE id NOT IN (SELECT ref FROM ext_ref WHERE kind='{t}') {made} ORDER BY id");
        let mut st = model.sql().prepare(&q).map_err(failed)?;
        let ids: Vec<i64> = st
            .query_map([], |r| r.get(0))
            .map_err(failed)?
            .collect::<Result<_, _>>()
            .map_err(failed)?;
        out.extend(ids.into_iter().map(|id| (t.to_string(), id)));
    }
    Ok(out)
}

/// The file on disk is the one the model was imported from, or our own last write over it.
fn check_source(
    model: &Model,
    source: &str,
    src: &Path,
    ctl: Option<&Arc<Progress>>,
) -> Result<(), PatchError> {
    let Some(row) = model.source_file(source).map_err(failed)? else {
        return Err(doubt(DOUBT_SOURCE, format!("no record of source {source}")));
    };
    let stop = || ctl.is_some_and(|c| c.is_cancelled());
    let hash = hash_file(src, &stop)
        .map_err(|e| doubt(DOUBT_SOURCE, format!("{}: {e}", src.display())))?;
    if stop() {
        return Err(failed(CANCELLED));
    }
    if hash.is_empty() || (hash != row.content_hash && hash != row.written_hash) {
        return Err(doubt(
            DOUBT_SOURCE,
            format!("{} changed on disk", src.display()),
        ));
    }
    let mut head = [0u8; 4];
    let n = {
        use std::io::Read;
        File::open(src)
            .and_then(|mut f| f.read(&mut head))
            .map_err(failed)?
    };
    if super::zip::is_zip(&head[..n]) {
        return Err(doubt(DOUBT_ZIP, "a zipped source is not patched"));
    }
    let list = model.sources().map_err(failed)?;
    if list.len() != 1 {
        return Err(doubt(
            DOUBT_SOURCES,
            format!("{} sources in the project", list.len()),
        ));
    }
    Ok(())
}

/// Hash of `src`, when it is the file the model was read from or our own last write over it.
pub fn current_hash(
    model: &Model,
    source: &str,
    src: &Path,
    ctl: Option<&Arc<Progress>>,
) -> Option<String> {
    let row = model.source_file(source).ok().flatten()?;
    let stop = || ctl.is_some_and(|c| c.is_cancelled());
    let hash = hash_file(src, &stop).ok()?;
    (!hash.is_empty() && (hash == row.content_hash || hash == row.written_hash)).then_some(hash)
}

/// Levels, types and materials have no base rows, so `gather` cannot see their edits and the
/// patch cannot write them.
fn check_shared(model: &Model, source: &str) -> Result<(), PatchError> {
    match model.shared_rows_changed(source).map_err(failed)? {
        Some(false) => Ok(()),
        Some(true) => Err(doubt(
            DOUBT_TYPES,
            "levels, types or materials changed since the import",
        )),
        None => Err(doubt(
            DOUBT_TYPES,
            "the import left no record of levels, types and materials",
        )),
    }
}

/// Elements whose quantities a change makes wrong: the changed and removed ones, the hosts of
/// their openings and the wholes they are parts of.
fn quantity_owners(ix: &Index, o: &Out) -> HashSet<u32> {
    let mut work: Vec<u32> = o.stale.iter().chain(o.remove.iter()).copied().collect();
    let mut seen: HashSet<u32> = work.iter().copied().collect();
    while let Some(x) = work.pop() {
        let mut next = vec![];
        for ty in ["IFCRELVOIDSELEMENT", "IFCRELFILLSELEMENT"] {
            for r in ix.rels_of(x, ty) {
                let a = split_top(&r.args);
                if a.get(5).and_then(|v| single_ref(v)) == Some(x) {
                    next.extend(a.get(4).and_then(|v| single_ref(v)));
                }
            }
        }
        for r in ix.rels_of(x, "IFCRELAGGREGATES") {
            let a = split_top(&r.args);
            let whole = a.get(4).and_then(|v| single_ref(v)).filter(|w| *w != x);
            next.extend(whole.filter(|w| !ix.type_name(*w).is_some_and(|t| SPATIAL.contains(&t))));
        }
        for n in next {
            if seen.insert(n) {
                work.push(n);
            }
        }
    }
    seen.retain(|i| !o.remove.contains(i));
    seen
}

/// True when the model holds nothing the source lacks. Refuses as [`patch_file`] does.
pub fn has_changes(model: &Model, source: &str, src: &Path) -> Result<bool, PatchError> {
    has_changes_with(model, source, src, None)
}

/// [`has_changes`] that a cancel can stop.
pub fn has_changes_with(
    model: &Model,
    source: &str,
    src: &Path,
    ctl: Option<&Arc<Progress>>,
) -> Result<bool, PatchError> {
    check_source(model, source, src, ctl)?;
    check_shared(model, source)?;
    // exact cuts take longer than the rest: only when nothing else has changed
    Ok(!gather(model, source)?.is_empty() || !cuts::sync(model, source, src, ctl)?.is_empty())
}

/// How the base moves once `p` is in the source's place, read from the model it was written from.
/// An edit the file could not hold stays as it is, and only that one: it is still to be written.
pub fn base_rebase(
    model: &Model,
    source: &str,
    p: &PatchOutput,
) -> Result<SourceRebase, PatchError> {
    let mut r = model
        .plan_source_rebase(source, &p.unwritten, &p.linked)
        .map_err(failed)?;
    let rels_of = |guid: &str| -> Vec<String> {
        p.pending_links
            .iter()
            .filter(|(g, _)| g == guid)
            .map(|(_, rel)| rel.clone())
            .collect()
    };
    for l in &mut r.linked {
        l.pending = rels_of(&l.guid);
    }
    r.cuts = p.cuts.clone();
    for guid in &p.retried {
        r.relinked.push((guid.clone(), rels_of(guid)));
    }
    Ok(r)
}

/// Makes every link of every appended element unwritable on this thread (tests only).
#[cfg(feature = "test-hooks")]
pub fn set_links_blocked(on: bool) {
    LINKS_BLOCKED.with(|c| c.set(on));
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static LINKS_BLOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn links_blocked() -> bool {
    #[cfg(feature = "test-hooks")]
    {
        LINKS_BLOCKED.with(|c| c.get())
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        false
    }
}

/// The units of the file, and those single values name themselves.
fn units_of(src: &Path, ctl: Option<&Arc<Progress>>) -> Result<(Units, HashMap<u32, OwnUnit>), PatchError> {
    let opt = StreamOptions {
        tolerant: true,
        ..Default::default()
    };
    let f = StepFile::open_with(src, &opt, ctl.cloned()).map_err(|e| match e {
        // a cancel or a read error is a failure, not a reason to doubt the file
        crate::ifc::OpenError::Cancelled => failed(CANCELLED),
        crate::ifc::OpenError::Io(e) => failed(e),
        e => doubt(DOUBT_STRUCTURE, format!("{e:?}")),
    })?;
    let u = file_units(&f).map_err(|e| doubt(DOUBT_STRUCTURE, format!("units: {e:?}")))?;
    Ok((u, own_units(&f)))
}

/// Streams `src` to `out`, applying `o`. Unnamed bytes pass through untouched.
/// `created`: set once `out` is opened for writing (truncated), so only then may an error remove it.
fn copy(
    src: &Path,
    out: &Path,
    o: &Out,
    ctl: Option<&Arc<Progress>>,
    created: &mut bool,
) -> Result<u64, PatchError> {
    let f = File::open(src).map_err(failed)?;
    if let Some(c) = ctl {
        c.set_total(f.metadata().map_err(failed)?.len());
    }
    let mut st = Stmts::new(f);
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out).map_err(failed)?);
    *created = true;
    let (mut in_data, mut appended, mut bytes, mut n) = (false, false, 0u64, 0u64);
    let mut hits = 0usize;
    let mut put = |w: &mut BufWriter<File>, b: &[u8]| -> Result<(), PatchError> {
        bytes += b.len() as u64;
        w.write_all(b).map_err(failed)
    };
    while let Some(p) = st.next().map_err(failed)? {
        n += 1;
        if n % 4096 == 0 {
            if let Some(c) = ctl {
                if c.is_cancelled() {
                    return Err(failed(CANCELLED));
                }
                c.add(4096 * 64);
            }
        }
        if !in_data {
            put(&mut w, p.lead)?;
            put(&mut w, p.body)?;
            in_data = !appended && p.body.starts_with(b"DATA");
            continue;
        }
        if p.body.starts_with(b"ENDSEC") {
            put(&mut w, p.lead)?;
            put(&mut w, &o.lines)?;
            put(&mut w, p.body)?;
            in_data = false;
            appended = true;
            continue;
        }
        let id = quick_id(p.body);
        if id.is_some_and(|i| o.remove.contains(&i)) {
            // a comment before a removed statement stays; bare white space goes with it
            if !p.lead.iter().all(u8::is_ascii_whitespace) {
                put(&mut w, p.lead)?;
            }
            hits += 1;
            continue;
        }
        put(&mut w, p.lead)?;
        match id.and_then(|i| o.replace.get(&i)) {
            Some(b) => {
                put(&mut w, b)?;
                put(&mut w, b";")?;
                hits += 1;
            }
            None => put(&mut w, p.body)?,
        }
    }
    if !appended {
        return Err(doubt(DOUBT_STRUCTURE, "no end of the DATA section"));
    }
    // a statement the copy never met is an edit that would silently not be in the file
    let want = o.remove.len() + o.replace.keys().filter(|i| !o.remove.contains(*i)).count();
    if hits != want {
        return Err(doubt(
            DOUBT_STRUCTURE,
            format!("{want} statements to change, {hits} found"),
        ));
    }
    w.flush().map_err(failed)?;
    drop(put);
    Ok(bytes)
}

/// True when `out` already exists and is the same file as `src` (same canonical path; on
/// Windows also case-insensitively, which covers short 8.3 names the canonical form expands;
/// same volume and file index, which covers hard links), or when that cannot be told.
pub fn is_same_file(src: &Path, out: &Path) -> bool {
    let (Ok(a), Ok(b)) = (ddc_model::fs::canonicalize(src), ddc_model::fs::canonicalize(out)) else {
        return false;
    };
    if a == b {
        return true;
    }
    #[cfg(windows)]
    if a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() {
        return true;
    }
    // a hard link is another path to the same bytes: writing it would overwrite the source.
    // Both files exist here, so an identity that cannot be read is treated as the same file.
    match (file_identity(&a), file_identity(&b)) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

/// (volume, file index) of an existing file; equal values mean the same file on disk.
#[cfg(windows)]
fn file_identity(p: &Path) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        attrs: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let f = ddc_model::fs::File::open(p).ok()?;
    let mut info = Info::default();
    // SAFETY: the handle is open for the call and `info` matches BY_HANDLE_FILE_INFORMATION.
    let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle().cast(), &mut info) };
    (ok != 0).then(|| {
        (
            u64::from(info.volume),
            (u64::from(info.index_high) << 32) | u64::from(info.index_low),
        )
    })
}

#[cfg(unix)]
fn file_identity(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = ddc_model::fs::metadata(p).ok()?;
    Some((m.dev(), m.ino()))
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_: &Path) -> Option<(u64, u64)> {
    None
}

/// A patch addresses entities by GlobalId, so a repeated one could be edited on the wrong twin.
fn check_repeated(model: &Model, source: &str) -> Result<(), PatchError> {
    let twins: bool = model
        .sql()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ext_ref WHERE source=?1 AND guid GLOB '??????????????????????~*')",
            [source],
            |r| r.get(0),
        )
        .map_err(failed)?;
    if twins {
        return Err(doubt(DOUBT_STRUCTURE, "repeated GlobalId"));
    }
    Ok(())
}

#[cfg(test)]
mod new_kind_tests {
    use super::*;
    use ddc_model::source::DELETABLE;

    /// Tables with an `id` whose new rows a save over the source does not name, by reason.
    const NOT_ELEMENTS: [(&str, &str); 9] = [
        ("drawing, no body in the model", "anno anno_detail_def anno_dim_style anno_drafting anno_legend \
          anno_legend_place anno_legend_row anno_line_style anno_text_style d_arc d_attdef d_attr d_block d_insert \
          d_layer d_line d_ltype d_polyline d_text d_vertex datum_extent dim ref_plane site_ctx underlay"),
        ("view or sheet", "dependent_view sheet sheet_rev sheet_schedule sheet_set sheet_set_item tag_type view_def \
          view_filter view_template viewport"),
        ("type, material or library, written with its elements", "comp_family comp_type elem_type fam_doc material \
          member_type mesh_material mesh_proto rebar_cover rebar_mark rebar_type slab_type stack_type \
          sweep_profile wall_type wall_type_archive"),
        ("part of an element that has its own row", "mep_port topo_region wall_spline"),
        ("circuit: compared with the note on its panel", "elec_cable elec_circuit elec_circuit_dev"),
        ("analysis input", "analytical_adj calc_run load load_case load_combo"),
        ("group or option: its members have rows of their own", "ai_option design_option design_option_set el_group group_inst"),
        ("project data", "an_override attachment constraint_rule element gap_rule issue issue_comment measure \
          model_link phase pparam recipe scope_fact scope_intent scope_place site_info survey_point"),
        ("record of sources and merges", "merge_peer src_base src_batch src_conflict src_file src_param src_shape src_target src_view"),
    ];

    /// Wall sweeps get their table with the first of them.
    fn model() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let profile = [(0.0, 0.0), (0.1, 0.0), (0.1, 0.1), (0.0, 0.1)].map(|p| ddc_geom::v2(p.0, p.1)).to_vec();
        m.add_wall_sweep(1, &ddc_geom::wall_edit::Sweep { profile, s0: 0.0, s1: 1.0, reveal: false, left: true }).unwrap();
        m.sql().execute("DELETE FROM wall_sweep", []).unwrap();
        m
    }

    /// A row of `t` with something in every column that needs a value.
    fn put_row(m: &Model, t: &str) -> i64 {
        let q = "SELECT name, type FROM pragma_table_info(?1) WHERE \"notnull\"=1 AND dflt_value IS NULL AND pk=0";
        let mut st = m.sql().prepare(q).unwrap();
        let cols: Vec<(String, String)> =
            st.query_map([t], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
        let names: Vec<String> = cols.iter().map(|c| format!("\"{}\"", c.0)).collect();
        let values: Vec<&str> = cols.iter().map(|c| if c.1 == "TEXT" { "'x'" } else { "1" }).collect();
        let q = format!("INSERT INTO \"{t}\"({}) VALUES ({})", names.join(","), values.join(","));
        m.sql().execute(&q, []).unwrap_or_else(|e| panic!("{t}: {e}"));
        m.sql().last_insert_rowid()
    }

    #[test]
    fn a_new_joint_is_a_new_row() {
        let m = model();
        let row = ("asm_joint".to_string(), put_row(&m, "asm_joint"));
        assert!(new_rows(&m, "s").unwrap().contains(&row));
    }

    #[test]
    fn every_table_of_the_model_is_looked_at_for_new_rows_or_left_out_with_a_reason() {
        let m = model();
        let q = "SELECT t.name FROM sqlite_master t WHERE t.type='table' AND EXISTS \
                 (SELECT 1 FROM pragma_table_info(t.name) c WHERE c.name='id' AND c.pk=1) ORDER BY t.name";
        let mut st = m.sql().prepare(q).unwrap();
        let mut tables: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        tables.extend(ddc_model::PHASED.iter().map(|t| t.to_string()));
        let seen = |t: &str| OTHER_TABLES.contains(&t) || DELETABLE.contains(&t);
        let left_out = |t: &str| NOT_ELEMENTS.iter().any(|(_, l)| l.split_whitespace().any(|x| x == t));
        let unknown: Vec<&String> = tables.iter().filter(|t| !seen(t) && !left_out(t)).collect();
        assert!(unknown.is_empty(), "a new row of these is lost without a word when saving over the source: {unknown:?}");
    }

    #[test]
    fn a_new_row_counts_as_a_change_and_an_imported_one_does_not() {
        for t in OTHER_TABLES.iter().filter(|t| !DELETABLE.contains(t)) {
            let m = model();
            let q = "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('ifc_marks',0,'s',1,'')";
            m.sql().execute(q, []).unwrap();
            let id = put_row(&m, t);
            let q = "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s','host','x',1)";
            m.sql().execute(q, []).unwrap();
            let new = vec![(t.to_string(), id)];
            assert_eq!(new_rows(&m, "s").unwrap().into_iter().filter(|r| r.0 == *t).collect::<Vec<_>>(), new, "{t}");
            let q = "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s','g',?1,?2)";
            m.sql().execute(q, (t, id)).unwrap();
            let q = "INSERT INTO prop(kind,ref,key,value,unit) SELECT 'host_opening',id,?1,1,'' FROM host_opening";
            m.sql().execute(q, [MADE_KEY]).unwrap();
            assert!(!new_rows(&m, "s").unwrap().contains(&new[0]), "{t}");
        }
    }

    #[test]
    fn a_new_system_is_named_although_an_imported_run_uses_it() {
        let m = model();
        let (run, system) = (put_row(&m, "mep_run"), put_row(&m, "mep_system"));
        m.sql().execute("UPDATE mep_run SET system=?1 WHERE id=?2", (system, run)).unwrap();
        m.sql().execute("INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s','g','mep_run',?1)", [run]).unwrap();
        let listed = || new_rows(&m, "s").unwrap().into_iter().map(|r| r.0).collect::<Vec<_>>();
        assert!(listed().is_empty(), "imported before the marks: as before");
        let q = "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('ifc_marks',0,'s',1,'')";
        m.sql().execute(q, []).unwrap();
        assert_eq!(listed(), ["mep_system"]);
        let q = "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,1,'x')";
        m.sql().execute(q, ("mep_system", system, MADE_KEY)).unwrap();
        assert!(listed().is_empty(), "made by the import");
        m.sql().execute("UPDATE mep_system SET name='y' WHERE id=?1", [system]).unwrap();
        assert_eq!(listed(), ["mep_system"]);
    }

    #[test]
    fn what_the_importer_makes_without_a_link_is_not_new() {
        let m = Model::open(":memory:").unwrap();
        let (sky, run) = (put_row(&m, "skylight"), put_row(&m, "mep_run"));
        let system = put_row(&m, "mep_system");
        m.sql().execute("UPDATE mep_run SET system=?1 WHERE id=?2", (system, run)).unwrap();
        assert_eq!(new_rows(&m, "s").unwrap().len(), 3);
        let q = "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('skylight',?1,?2,1,'')";
        m.sql().execute(q, (sky, MADE_KEY)).unwrap();
        m.sql().execute("INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s','g','mep_run',?1)", [run]).unwrap();
        assert!(new_rows(&m, "s").unwrap().is_empty());
    }
}

#[cfg(test)]
mod repeated_tests {
    use super::*;

    #[test]
    fn a_source_with_a_repeated_global_id_is_not_patched() {
        let m = Model::open(":memory:").unwrap();
        assert!(check_repeated(&m, "s").is_ok());
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s','0123456789012345678901~00~00','wall',1)",
                [],
            )
            .unwrap();
        assert!(check_repeated(&m, "s").is_err());
    }
}

/// Writes the patched copy of `src` to `out` (the caller syncs, checks and places it). An
/// output that is the source is refused before anything is read or written.
pub fn patch_file(
    model: &Model,
    source: &str,
    src: &Path,
    out: &Path,
    ctl: Option<&Arc<Progress>>,
) -> Result<PatchOutput, PatchError> {
    if is_same_file(src, out) {
        return Err(failed("the output file is the source file; choose another name"));
    }
    one_plan(|| patch_into(model, source, src, out, ctl))
}

fn patch_into(
    model: &Model,
    source: &str,
    src: &Path,
    out: &Path,
    ctl: Option<&Arc<Progress>>,
) -> Result<PatchOutput, PatchError> {
    check_source(model, source, src, ctl)?;
    check_shared(model, source)?;
    check_repeated(model, source)?;
    let mut work = gather(model, source)?;
    work.cuts = cuts::sync(model, source, src, ctl)?;
    let cuts = std::mem::take(&mut work.cuts.left_out);
    let mut held = std::mem::take(&mut work.cuts.held);
    let stuck: Vec<(String, i64, String)> = work.cuts.stuck.iter().map(|id| ("mass".to_string(), *id, String::new())).collect();
    if work.is_empty() {
        let bytes = ddc_model::fs::copy(src, out).map_err(failed)?;
        return Ok(PatchOutput {
            stats: ExportStats {
                bytes,
                warnings: cuts.clone(),
                ..Default::default()
            },
            no_changes: cuts.is_empty(),
            unwritten: stuck.into_iter().collect(),
            ..Default::default()
        });
    }
    let ix = Index::scan(src, ctl)?;
    if ix.schema.is_none() {
        return Err(doubt(DOUBT_SCHEMA, format!("schema {}", ix.schema_name)));
    }
    if !ix.ended || ix.dup_ids > 0 || ix.max_id >= i32::MAX as u32 {
        return Err(doubt(
            DOUBT_STRUCTURE,
            "broken DATA section, repeated ids or ids near the limit",
        ));
    }
    let mut o = Out::new(&ix);
    o.unwritten.extend(stuck);
    for (kind, id) in &work.holes {
        o.deny(kind, *id, "~openings", REASON_HOLES);
    }
    for c in &work.circuits {
        let (kind, id, why) = match *c {
            CircuitChange::New { circuit } => ("elec_circuit", circuit, REASON_KIND),
            CircuitChange::Edited { circuit } => ("elec_circuit", circuit, REASON_CIRCUITS),
            CircuitChange::Deleted { panel } => ("comp", panel, REASON_CIRCUITS),
        };
        o.deny(kind, id, CIRCUITS_HERE, why);
    }
    for id in &work.zoned {
        o.deny("room", *id, ZONE_HERE, REASON_ZONE);
    }
    for id in &work.zone_names {
        o.deny("zone", *id, "name", REASON_PROP);
    }
    o.unwritten.extend(work.zones_gone.iter().map(|id| ("zone".to_string(), *id, String::new())));

    let mut seeds = vec![];
    for g in &work.deleted {
        // gone already: our own earlier write over the source removed it
        let Some(id) = ix.rooted.get(g).copied() else {
            continue;
        };
        if ix.type_name(id).is_some_and(|t| SPATIAL.contains(&t)) {
            return Err(doubt(DOUBT_EDIT, format!("spatial element {g} deleted")));
        }
        seeds.push(id);
    }
    seeds.extend(work.cuts.gone.iter().filter_map(|g| ix.rooted.get(g).copied()));
    let reshaped: HashSet<u32> = work
        .cuts
        .gone
        .iter()
        .chain(work.cuts.changed.iter().map(|c| &c.guid))
        .filter_map(|g| ix.rooted.get(g).copied())
        .collect();
    let removed_products;
    {
        let guids = ix.guid_by_id();
        let mut live = |id: u32| match guids.get(&id) {
            Some(g) => alive(model, source, g),
            None => Ok(false),
        };
        let c = refs::cut(&ix, &seeds, &mut live)?;
        if !c.removed.is_empty() {
            for (id, p) in refs::probe(src, &c.removed, ctl)? {
                if let Some(r) = p
                    .referrers
                    .iter()
                    .find(|r| !c.removed.contains(*r) && !c.rewrites.contains_key(*r))
                {
                    return Err(doubt(
                        DOUBT_STRUCTURE,
                        format!("#{r} still needs deleted #{id}"),
                    ));
                }
            }
        }
        for (id, args) in &c.rewrites {
            if let Some(t) = ix.type_name(*id) {
                let t = t.to_string();
                o.swap(*id, &t, args);
            }
        }
        removed_products = c
            .removed
            .iter()
            .filter(|i| ix.type_name(**i).is_some_and(|t| !t.starts_with("IFCREL")))
            .count() as u64;
        o.remove = c.removed;
    }
    props::drop_sets_of_removed(&ix, src, &mut o, ctl)?;

    let u = if work.geom.is_empty()
        && work.added.is_empty()
        && work.props.is_empty()
        && work.relink.is_empty()
        && work.cuts.is_empty()
    {
        None
    } else {
        Some(units_of(src, ctl)?)
    };
    if let Some((u, _)) = &u {
        let cut = !work.cuts.fresh.is_empty() || !work.cuts.changed.is_empty();
        if !work.geom.is_empty() || !work.added.is_empty() || !work.relink.is_empty() || cut {
            graft::run(model, &ix, src, out, u, &mut work, &mut o, ctl)?;
        }
    }
    refs::sweep_bodies(src, &reshaped, &mut o, ctl)?;
    if !work.types.is_empty() {
        types::apply(&ix, src, &work.types, &mut o, ctl)?;
    }
    let owners = quantity_owners(&ix, &o);
    let dropped = props::drop_quantities(&ix, src, &owners, &mut o, ctl)?;
    if dropped > 0 {
        o.warnings.push(format!(
            "{dropped} quantity sets of changed elements removed: they no longer held"
        ));
    }
    if let Some((u, own)) = &u {
        if !work.props.is_empty() {
            props::apply(model, source, &ix, src, u, own, &work.props, &mut o, ctl)?;
        }
    }
    name_form_props(model, &mut o)?;

    let mut created = false;
    let bytes = match copy(src, out, &o, ctl, &mut created) {
        Ok(b) => b,
        Err(e) => {
            // a cancel or a write error must not leave half a file under the output name;
            // a file this call never opened for writing is not touched
            if created {
                let _ = ddc_model::fs::remove_file(out);
            }
            return Err(e);
        }
    };

    let mut guids: HashSet<String> = ix
        .rooted
        .iter()
        .filter(|(_, id)| !o.remove.contains(*id))
        .map(|(g, _)| g.clone())
        .collect();
    guids.extend(o.new_guids.iter().cloned());
    held.retain(|(_, _, g)| guids.contains(g));
    let mut touched = o.touched.clone();
    touched.sort();
    touched.dedup();
    let elements = (ix.products + o.added).saturating_sub(removed_products + o.gone);
    let stats = ExportStats {
        bytes,
        written: o.by_kind.clone(),
        elements,
        ids_kept: o.edited,
        ids_new: o.added,
        warnings: o
            .warnings
            .iter()
            .cloned()
            .chain(cuts)
            .chain(crate::ifc::weights_unit_note(model, &crate::words::model_lang(model, "en")))
            .collect(),
        element_guids: touched,
        all_guids: guids.iter().cloned().collect(),
        not_written: Vec::<NotExported>::new(),
        ..Default::default()
    };
    Ok(PatchOutput {
        stats,
        will_not: o.will_not.clone(),
        rows: o.rows.clone(),
        unwritten: o.unwritten.clone(),
        edited: o.edited,
        added: o.added,
        removed: o.remove.len() as u64,
        linked: o.linked.clone(),
        pending_links: o.pending_links.clone(),
        retried: o.retried.clone(),
        no_changes: false,
        cuts: Some(held),
        expect: Some(Expect {
            schema_name: ix.schema_name.clone(),
            guids,
            dangling: ix.dangling,
            dup_guids: ix.dup_guids,
        }),
    })
}

/// Reads a finished patch back: same schema, unique ids, no new dangling reference, and exactly
/// the rooted entities expected.
pub fn check_patched(out: &Path, e: &Expect, ctl: Option<&Arc<Progress>>) -> Result<(), String> {
    let ix = Index::scan(out, ctl).map_err(|e| e.to_string())?;
    if ix.schema_name != e.schema_name {
        return Err(format!(
            "schema {} instead of {}",
            ix.schema_name, e.schema_name
        ));
    }
    if !ix.ended || ix.dup_ids > 0 {
        return Err("broken DATA section or repeated ids".into());
    }
    if ix.dangling > e.dangling {
        return Err(format!(
            "{} references to nothing, the source had {}",
            ix.dangling, e.dangling
        ));
    }
    if ix.dup_guids > e.dup_guids {
        return Err("repeated GlobalId".into());
    }
    if let Some(g) = e.guids.iter().find(|g| !ix.rooted.contains_key(*g)) {
        return Err(format!("{g} is missing from the file"));
    }
    if let Some(g) = ix.rooted.keys().find(|g| !e.guids.contains(*g)) {
        return Err(format!("{g} should not be in the file"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\nENDSEC;\nEND-ISO-10303-21;\n";

    fn paths(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("ddc-sv1-copy-{tag}-{}", std::process::id()));
        let _ = ddc_model::fs::remove_dir_all(&d);
        ddc_model::fs::create_dir_all(&d).unwrap();
        let src = d.join("a.ifc");
        ddc_model::fs::write(&src, FILE).unwrap();
        (src, d.join("out.ifc"))
    }

    #[test]
    fn an_unwritten_link_of_a_new_element_stays_pending_and_is_listed() {
        let (src, _) = paths("link");
        let ix = Index::scan(&src, None).unwrap();
        let mut o = Out::new(&ix);
        o.deny_link("wall", 7, "g1", "IFCRELASSOCIATESMATERIAL", "IFCFOO");
        assert!(o
            .unwritten
            .contains(&("wall".to_string(), 7, "~link".to_string())));
        // the element itself is not held back: it is recorded as written, so no second append
        assert!(!o
            .unwritten
            .contains(&("wall".to_string(), 7, String::new())));
        assert_eq!(o.will_not, [("wall".to_string(), REASON_LINK.to_string())]);
        assert_eq!(o.warnings.len(), 1);
    }

    #[test]
    fn a_replacement_the_copy_never_met_is_a_doubt() {
        let (src, out) = paths("miss");
        let ix = Index::scan(&src, None).unwrap();
        let mut o = Out::new(&ix);
        o.replace.insert(99, b"#99=IFCSIUNIT()".to_vec());
        let e = copy(&src, &out, &o, None, &mut false).unwrap_err();
        assert!(matches!(
            e,
            PatchError::Doubt {
                key: DOUBT_STRUCTURE,
                ..
            }
        ));
    }

    #[test]
    fn only_placement_columns_of_a_listed_kind_are_placement_only() {
        assert!(placement_only("comp", &["x", "y"]));
        assert!(placement_only("comp", &["rotation", "z", "level"]));
        for f in ["mirror", "ctype", "host_wall", "host_slab", "vals", "name"] {
            assert!(!placement_only("comp", &["x", f]), "{f}");
        }
        assert!(!placement_only("comp", &[]));
        for k in ["stair", "railing", "mep_run", "wall"] {
            assert!(!placement_only(k, &["x"]), "{k}");
        }
    }

    #[test]
    fn a_removal_the_copy_never_met_is_a_doubt() {
        let (src, out) = paths("gone");
        let ix = Index::scan(&src, None).unwrap();
        let mut o = Out::new(&ix);
        o.remove.insert(99);
        assert!(copy(&src, &out, &o, None, &mut false).is_err());
    }

    #[test]
    fn edits_that_all_land_pass_even_when_one_id_is_named_twice() {
        let (src, out) = paths("hit");
        let ix = Index::scan(&src, None).unwrap();
        let mut o = Out::new(&ix);
        o.replace.insert(2, b"#2=IFCUNITASSIGNMENT(())".to_vec());
        o.replace.insert(1, b"#1=IFCSIUNIT()".to_vec());
        o.remove.insert(1);
        copy(&src, &out, &o, None, &mut false).unwrap();
        let t = ddc_model::fs::read_to_string(&out).unwrap();
        assert!(t.contains("#2=IFCUNITASSIGNMENT(());") && !t.contains("#1="));
    }
}
