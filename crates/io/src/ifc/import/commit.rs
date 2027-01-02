// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan → model rows. Elements with a GlobalId are linked in `ext_ref` (source = the project
//! GlobalId); a re-import of the same project updates linked rows in place (undoable through
//! snapshots) instead of adding duplicates.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ddc_model::source::{Merge, Policy};
use ddc_model::{Error, Snapshots};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};

use super::circuits;
use super::mep_links::{self, StoredPorts};
use super::source::{self as isrc, RowState};
use super::{unique, ImportReport, Mark, MemberExact, PCompHost, PElem, PProp, PVal, Plan};

/// Hand and side of an opening with the placement of the family in it.
struct Stand {
    side: bool,
    hinge: bool,
    comp: i64,
    rotation: f64,
    mirror: bool,
}

fn stand(db: &Connection, opening: i64) -> Result<Option<Stand>, Error> {
    let sql = "SELECT o.swing_side, o.swing_hinge, c.id, c.rotation, c.mirror FROM opening o \
               JOIN opening_comp l ON l.opening=o.id JOIN comp c ON c.id=l.comp WHERE o.id=?1";
    Ok(one(db, sql, [opening], |r| {
        Ok(Stand { side: r.get(0)?, hinge: r.get(1)?, comp: r.get(2)?, rotation: r.get(3)?, mirror: r.get(4)? })
    })
    .optional()?)
}

/// Outcome of linking elements to existing rows.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    pub updated: usize,
    pub unchanged: usize,
    pub missing: usize,
    pub properties: usize,
    pub warnings: Vec<String>,
    /// Re-import merge: fields kept because they were edited here / in conflict with the file /
    /// rows removed because the file no longer has them.
    pub kept_local: usize,
    pub conflicts: usize,
    pub removed: usize,
    pub added: usize,
    /// Locked parameter values the file would change, kept: (table, id, parameter).
    pub locked: Vec<(String, i64, String)>,
    /// IFC classes of component categories the file chose and this project did not take.
    pub classes_left: ddc_model::ClassTable,
}

impl Outcome {
    /// Copies the link and merge outcome into the report.
    pub fn fill(self, rep: &mut ImportReport) {
        rep.updated = self.updated;
        rep.unchanged = self.unchanged;
        rep.missing = self.missing;
        rep.properties = self.properties;
        rep.kept_local = self.kept_local;
        rep.conflicts = self.conflicts;
        rep.removed = self.removed;
        rep.added = self.added;
        rep.locked = self.locked;
        rep.classes_left = self.classes_left;
        rep.warnings.extend(self.warnings);
    }
}

/// The grid of a curtain wall whose doors or windows cover several cells: the lines between
/// those cells taken out.
fn merged_grid(c: &super::PCurtain) -> ddc_geom::curtain_edit::CurtainEdit {
    use ddc_geom::curtain_edit::{CurtainEdit, PanelType};
    let u = ddc_geom::curtain::explicit_lines(ddc_geom::arc::axis_length(
        ddc_geom::v2(c.a.0, c.a.1),
        ddc_geom::v2(c.b.0, c.b.1),
        c.bulge,
    ), &c.u);
    let v = ddc_geom::curtain::explicit_lines(c.height, &c.v);
    let mut e = CurtainEdit::new(u, v, c.interior, c.border);
    for i in 0..e.u.len() - 1 {
        for j in 0..e.v.len() - 1 {
            let kind = c.panels.iter().find(|p| (p.0, p.1) == (i, j)).map_or("empty", |p| p.2);
            e.panel.insert((i, j), PanelType::parse(kind).unwrap_or_default());
        }
    }
    for g in &c.merged {
        for &(i, j) in g {
            if g.contains(&(i + 1, j)) {
                e.removed.insert((true, i + 1, j));
            }
            if g.contains(&(i, j + 1)) {
                e.removed.insert((false, j + 1, i));
            }
        }
        for c in &g[1..] {
            e.panel.remove(c);
        }
    }
    e
}

/// Child tables (table, parent column) dumped with a row.
fn children(table: &str) -> &'static [(&'static str, &'static str)] {
    match table {
        "slab" => &[("slab_vertex", "slab")],
        "curtain_wall" => &[("curtain_panel", "cw"), ("curtain_edit", "cw")],
        "roof" => &[("roof_vertex", "roof")],
        "ceiling" => &[("ceiling_vertex", "ceiling")],
        "railing" => &[("railing_vertex", "railing")],
        _ => &[],
    }
}

fn dump(
    db: &Connection,
    table: &str,
    col: &str,
    id: i64,
    kind: &str,
) -> Result<Vec<Vec<SqlValue>>, Error> {
    let sql = if table == "prop" {
        "SELECT key, value, unit FROM prop WHERE kind=?2 AND ref=?1 ORDER BY key".to_string()
    } else {
        format!("SELECT * FROM {table} WHERE {col}=?1 ORDER BY rowid")
    };
    let mut st = db.prepare_cached(&sql)?;
    let n = st.column_count();
    let row = |r: &rusqlite::Row| {
        (0..n)
            .map(|i| r.get(i))
            .collect::<Result<Vec<SqlValue>, _>>()
    };
    let rows = if table == "prop" {
        st.query_map(params![id, kind], row)?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        st.query_map([id], row)?.collect::<Result<Vec<_>, _>>()?
    };
    Ok(rows)
}

/// What a wall had before the file was read onto it: its outline as text, its shape.
struct OutlineHere {
    text: Option<String>,
    shape: String,
}

/// The join and arcs of a roof as they stand here.
const EXT_HERE: &str = "SELECT group_concat(bulges || ' ' || w0 || ' ' || ifnull(join_roof, '')) FROM roof_ext WHERE roof=?1";

/// The openings of a roof as they stand here.
const OPENINGS_NOW: &str = "SELECT group_concat(v, ';') FROM (SELECT o.dormer || s.data AS v FROM host_opening o \
     JOIN sketch s ON s.host_kind='host_opening' AND s.host=o.id WHERE o.host_kind='roof' AND o.host=?1 ORDER BY v)";

/// Whether two outlines have the same corners, from whichever they start.
fn same_ring(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    const TOL: f64 = 1e-4;
    let on = |p: &(f64, f64), r: &[(f64, f64)]| r.iter().any(|q| (p.0 - q.0).abs() <= TOL && (p.1 - q.1).abs() <= TOL);
    a.iter().all(|p| on(p, b)) && b.iter().all(|p| on(p, a))
}

struct Linker<'a> {
    db: &'a Connection,
    snaps: &'a mut Snapshots,
    source: String,
    /// (kind, plan index) → (guid, props)
    elems: HashMap<(&'static str, usize), (&'a str, &'a [PProp])>,
    /// (kind, plan index) → type name of a stair, railing or curtain wall
    etypes: HashMap<(&'static str, usize), &'a str>,
    /// guid → (kind, row) already linked for this source
    linked: HashMap<String, (String, i64)>,
    /// (kind, plan index) → parts folded into the element
    parts: HashMap<(&'static str, usize), &'a [(String, String)]>,
    /// GlobalIds of all plan elements
    guids: HashSet<&'a str>,
    seen: HashSet<String>,
    sync: Outcome,
    /// (table, id, state before) of rows being rewritten
    pending: Option<(&'static str, i64, Vec<Vec<Vec<SqlValue>>>)>,
    /// 3-way merge with the last import of this source.
    merge: Merge,
    /// (guid, table, id, row as it was here) of the row being rewritten.
    mine: Option<(String, &'static str, i64, RowState)>,
    /// (guid, table, stale id): the guid is linked to a row deleted here.
    dead: Option<(String, &'static str, i64)>,
    /// Rows inserted for elements that stay deleted here; dropped at the end.
    zombies: Vec<(&'static str, i64)>,
    /// The id a row of `zombies` had before it was deleted here.
    old_ids: HashMap<(&'static str, i64), i64>,
    /// Counts written elements and names their category; a cancel stops the commit.
    ctl: Option<&'a crate::job::Progress>,
    /// Phases the file states, the project's phases, and the phase of an element with none.
    said: &'a HashMap<(&'static str, usize), super::phasing::FilePhase>,
    phases: Vec<ddc_model::Phase>,
    rest: i64,
    /// Mark the new elements the file says nothing about.
    unstated: bool,
    /// Rows whose phases changed both in the file and here: the local ones stay.
    phases_kept: usize,
    /// Openings whose type here is not the file's, with no sure note of the last import: the one here stays.
    types_kept: Vec<String>,
    /// (kind, name) → type row, asked once per import: no type row is removed while it runs.
    known_types: HashMap<(&'static str, &'a str), i64>,
    /// GlobalIds of rows whose values an earlier version had left in the file's units.
    restated: HashSet<String>,
}

/// Catalog key naming an element category while it is written.
fn kind_key(kind: &str) -> &'static str {
    match kind {
        "wall" => "job.kind.wall",
        "opening" => "job.kind.opening",
        "slab" => "job.kind.slab",
        "roof" => "job.kind.roof",
        "ceiling" => "job.kind.ceiling",
        "stair" | "ramp" | "railing" => "job.kind.stair",
        "curtain_wall" => "job.kind.curtain_wall",
        "room" | "room_sep" => "job.kind.room",
        "grid" => "job.kind.grid",
        "mep_run" => "job.kind.mep",
        "comp" => "job.kind.comp",
        "mesh" => "job.kind.mesh",
        _ => "job.kind.other",
    }
}

impl<'a> Linker<'a> {
    fn guid(&self, kind: &'static str, index: usize) -> Option<&'a str> {
        self.elems.get(&(kind, index)).map(|e| e.0).filter(|g| !g.is_empty())
    }

    /// What the file says of a wall field that is not written with its row.
    fn wall_base(&mut self, index: usize, id: i64, field: &str, value: serde_json::Value) {
        if let Some(g) = self.guid("wall", index) {
            self.merge.base_only(g, "wall", id, field, value);
        }
    }

    /// The drawn outline of wall `id` and its shape before the file is read onto it.
    fn outline_here(&self, id: i64) -> Result<OutlineHere, Error> {
        let q = "SELECT data FROM wall_profile WHERE wall=?1";
        let text: Option<String> = one(self.db, q, [id], |r| r.get(0)).optional()?;
        Ok(OutlineHere { text, shape: ddc_model::source::wall_shape(self.db, id)? })
    }

    /// Before [`Self::done`] of wall `id`: the outline of the file goes on it. None: the file says
    /// nothing of one. Else what the file gives the base, and whether the one here was changed here.
    fn file_outline(
        &mut self,
        index: usize,
        id: i64,
        here: Option<&OutlineHere>,
        file: Option<&str>,
        plain: bool,
    ) -> Result<Option<(String, bool)>, Error> {
        use ddc_model::source::{wall_shape, SHAPE};
        if file.is_none() && !(plain && here.is_some_and(|h| h.text.is_some())) {
            return Ok(None);
        }
        let base = match self.guid("wall", index) {
            Some(g) => self.merge.base_value(self.db, g, SHAPE)?,
            None => None,
        };
        let base = base.as_ref().and_then(|v| v.as_str()).unwrap_or_default();
        // a plain body takes away only a niche the file had before
        if file.is_none() && base.is_empty() {
            return Ok(None);
        }
        self.snaps.save_over(self.db, "wall_profile", "wall", id)?;
        ddc_model::put_wall_outline(self.db, id, file)?;
        let theirs = wall_shape(self.db, id)?;
        let changed = here.is_some_and(|h| h.shape != base && h.shape != theirs);
        Ok(Some((theirs, changed)))
    }

    /// After [`Self::done`]: an outline changed here, or of a pinned wall, comes back.
    fn outline_done(&mut self, index: usize, id: i64, here: Option<OutlineHere>, file: (String, bool)) -> Result<(), Error> {
        if self.zombies.contains(&("wall", id)) {
            return ddc_model::put_wall_outline(self.db, id, None);
        }
        let pinned = self.merge.stats.pinned_ids.contains(&("wall".to_string(), id));
        if let Some(h) = here.filter(|_| file.1 || pinned) {
            ddc_model::put_wall_outline(self.db, id, h.text.as_deref())?;
        }
        self.wall_base(index, id, ddc_model::source::SHAPE, serde_json::Value::String(file.0));
        Ok(())
    }

    /// A new network system, under a free name.
    fn add_system(&mut self, name: &str, kind: ddc_model::SystemKind) -> Result<i64, Error> {
        let n = unique(self.db, "mep_system", name)?;
        let c = ddc_model::material_look::service_rgb(name, kind);
        exec(
            self.db,
            "INSERT INTO mep_system(name,kind,color) VALUES (?1,?2,?3)",
            params![n, kind.name(), (c[0] as i64) << 16 | (c[1] as i64) << 8 | c[2] as i64],
        )?;
        let s = self.db.last_insert_rowid();
        super::host_voids::note_made(self.db, &mut *self.snaps, "mep_system", s, &n)?;
        Ok(s)
    }

    /// The system keeps its GlobalId in the next export.
    fn link_system(&mut self, guid: &str, system: i64) -> Result<(), Error> {
        if super::super::step::is_global_id(guid) {
            self.seen.insert(guid.to_string());
            self.save_link(guid)?;
            self.db.execute(
                "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,'mep_system',?3)",
                params![self.source, guid, system],
            )?;
        }
        Ok(())
    }

    /// The system a port of the file is in: the row linked to its group, else one of its name and
    /// kind, else a new one. `None`: the file does not say of what kind it is.
    fn port_system(&mut self, p: &super::PPort) -> Result<Option<i64>, Error> {
        let linked = self.linked.get(&p.system_guid).filter(|l| l.0 == "mep_system").map(|l| l.1);
        if let Some(s) = linked {
            if one(self.db, "SELECT EXISTS(SELECT 1 FROM mep_system WHERE id=?1)", [s], |r| r.get(0))? {
                self.seen.insert(p.system_guid.clone());
                return Ok(Some(s));
            }
        }
        let Some(kind) = p.kind else { return Ok(None) };
        let same: Option<i64> = one(
            self.db,
            "SELECT id FROM mep_system WHERE name=?1 AND kind=?2",
            params![p.system, kind.name()],
            |r| r.get(0),
        )
        .optional()?;
        let s = match same {
            Some(s) => s,
            None => {
                self.snaps.watermark(self.db, "mep_system")?;
                self.add_system(&p.system, kind)?
            }
        };
        self.link_system(&p.system_guid, s)?;
        Ok(Some(s))
    }

    fn tick(&self, kind: &str) -> Result<(), Error> {
        let Some(c) = self.ctl else { return Ok(()) };
        c.add(1);
        c.set_detail(kind_key(kind));
        if c.is_cancelled() {
            return Err(Error::Invalid(crate::job::CANCELLED.into()));
        }
        Ok(())
    }

    fn state(&self, table: &str, id: i64) -> Result<Vec<Vec<Vec<SqlValue>>>, Error> {
        let mut v = vec![dump(self.db, table, "id", id, "")?];
        for (t, c) in children(table) {
            v.push(dump(self.db, t, c, id, "")?);
        }
        v.push(dump(self.db, "prop", "ref", id, table)?);
        Ok(v)
    }

    /// A roof that comes as a mesh, or a mesh that comes as a roof: the old row goes, so that
    /// no duplicate stands beside the new one. True: the old one is pinned, nothing is written.
    fn change_kind(&mut self, kind: &'static str, index: usize) -> Result<bool, Error> {
        let Some((guid, _)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(false);
        };
        let Some((old, _)) = self.linked.get(guid) else {
            return Ok(false);
        };
        if !matches!((old.as_str(), kind), ("roof", "mesh") | ("mesh", "roof")) {
            return Ok(false);
        }
        if self.merge.replace_blocked(self.db, guid, kind)? {
            self.seen.insert(guid.to_string());
            self.sync.warnings.push(format!("'{guid}' stays as it is: the element is pinned"));
            return Ok(true);
        }
        if self.merge.replace_kind(self.db, &mut *self.snaps, guid, kind)? == Some(true) {
            self.sync.warnings.push(format!("'{guid}' is now a {kind}: what was edited here is replaced"));
        }
        self.linked.remove(guid);
        Ok(false)
    }

    /// Three-way rule for one thing `DDC_Roof` states beyond the roof's row: the file's is
    /// written when the file changed it and it was not edited here since the last import.
    #[allow(clippy::too_many_arguments)]
    fn stated_part(
        &mut self,
        guid: &str,
        id: i64,
        field: &str,
        theirs: String,
        // pinned: nothing is written, the base still moves on
        pinned: bool,
        here: &str,
        write: impl FnOnce(&Connection, &mut Snapshots) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let db = self.db;
        let now = |db: &Connection| -> Result<serde_json::Value, Error> {
            let v: Option<String> = db.query_row(here, [id], |r| r.get(0))?;
            Ok(serde_json::Value::String(v.unwrap_or_default()))
        };
        let theirs = serde_json::Value::String(theirs);
        let written = format!("{field}.here");
        let base = self.merge.base_value(db, guid, field)?;
        let was = self.merge.base_value(db, guid, &written)?;
        let apply = match &base {
            _ if pinned => false,
            None => true,
            Some(b) if *b == theirs => false,
            Some(_) => {
                let untouched = was == Some(now(db)?);
                if !untouched {
                    self.sync.warnings.push(format!("'{guid}': changed here and in the file, kept as here"));
                }
                untouched
            }
        };
        let after = if apply {
            write(db, &mut *self.snaps)?;
            Some(now(db)?)
        } else {
            was
        };
        self.merge.base_only(guid, "roof", id, field, theirs);
        if let Some(after) = after {
            self.merge.base_only(guid, "roof", id, &written, after);
        }
        Ok(())
    }

    /// Joins roof `id` to a target that is here again: the file's statement did not change, so
    /// [`Self::stated_part`] leaves it. Arcs edited here stay.
    fn join_again(
        &mut self,
        guid: &str,
        id: i64,
        x: &super::RoofExtras,
        target: i64,
        was: Option<serde_json::Value>,
    ) -> Result<(), Error> {
        let db = self.db;
        let here = |db: &Connection| -> Result<String, Error> {
            let v: Option<String> = db.query_row(EXT_HERE, [id], |r| r.get(0))?;
            Ok(v.unwrap_or_default())
        };
        let joined: Option<bool> = db
            .query_row("SELECT join_roof IS NOT NULL FROM roof_ext WHERE roof=?1", [id], |r| r.get(0))
            .optional()?;
        if joined == Some(true) {
            return Ok(());
        }
        let shape = |v: &str| v.rsplit_once(' ').map_or("", |p| p.0).to_string();
        let untouched = was.as_ref().and_then(|v| v.as_str()).is_some_and(|w| shape(w) == shape(&here(db).unwrap_or_default()));
        if joined.is_some() {
            self.snaps.save(db, "roof_ext", "roof", id)?;
            exec(db, "UPDATE roof_ext SET join_roof=?2 WHERE roof=?1", params![id, target])?;
        } else {
            super::host_voids::commit_roof_ext(db, &mut *self.snaps, id, x, Some(target))?;
        }
        if untouched {
            let now = serde_json::Value::String(here(db)?);
            self.merge.base_only(guid, "roof", id, "~ext.here", now);
        }
        Ok(())
    }

    /// Existing row for plan element (kind, index); snapshots it before the rewrite.
    fn existing(&mut self, kind: &'static str, index: usize) -> Result<Option<i64>, Error> {
        self.pending = None;
        self.mine = None;
        self.dead = None;
        let Some((guid, _)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(None);
        };
        if guid.is_empty() {
            return Ok(None);
        }
        self.seen.insert(guid.to_string());
        let Some((k, id)) = self.linked.get(guid).cloned() else {
            return Ok(None);
        };
        if k != kind {
            return Ok(None);
        }
        let alive: Option<i64> =
            one(self.db, &format!("SELECT id FROM {kind} WHERE id=?1"), [id], |r| r.get(0)).optional()?;
        if alive.is_none() {
            self.dead = Some((guid.to_string(), kind, id));
            return Ok(None);
        }
        self.mine = isrc::read_row(self.db, kind, id)?.map(|s| (guid.to_string(), kind, id, s));
        let before = self.state(kind, id)?;
        self.snaps.save(self.db, kind, "id", id)?;
        for (t, c) in children(kind) {
            self.snaps.save(self.db, t, c, id)?;
        }
        self.snaps.save(self.db, "prop", "ref", id)?;
        if kind == "railing" {
            self.snaps.save_over(self.db, "railing_host", "railing", id)?;
        }
        self.pending = Some((kind, id, before));
        Ok(Some(id))
    }

    /// Keeps the link `guid` has now: undo deletes the row that is about to replace it.
    fn save_link(&mut self, guid: &str) -> Result<(), Error> {
        if !self.linked.contains_key(guid) {
            return Ok(());
        }
        let row: Option<i64> = one(
            self.db,
            "SELECT rowid FROM ext_ref WHERE source=?1 AND guid=?2",
            params![self.source, guid],
            |r| r.get(0),
        )
        .optional()?;
        match row {
            Some(row) => self.snaps.save(self.db, "ext_ref", "rowid", row),
            None => Ok(()),
        }
    }

    /// Links plan element (kind, index) to row `id` without data (levels, door/window fillers).
    fn link_only(&mut self, kind: &'static str, index: usize, id: i64) -> Result<(), Error> {
        let Some((guid, _)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(());
        };
        if guid.is_empty() {
            return Ok(());
        }
        self.seen.insert(guid.to_string());
        self.save_link(guid)?;
        exec(
            self.db,
            "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,?3,?4)",
            params![self.source, guid, kind, id],
        )?;
        Ok(())
    }

    /// Row the user made from this element's imported mesh (a native element converted from
    /// it, or a merged mesh): marked by `ddc.converted_from` / `ddc.merged_from`. It stays as
    /// edited; only its properties are refreshed ([`Self::done_kept`]).
    fn kept(&mut self, kind: &'static str, index: usize) -> Result<Option<(String, i64)>, Error> {
        const KINDS: [&str; 7] = ["wall", "slab", "roof", "col", "beam", "solid", "mesh"];
        let Some((guid, _)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(None);
        };
        if guid.is_empty() {
            return Ok(None);
        }
        let Some((k, id)) = self.linked.get(guid).cloned() else {
            return Ok(None);
        };
        if !KINDS.contains(&k.as_str()) {
            return Ok(None);
        }
        let table: i64 = one(
            self.db,
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [&k],
            |r| r.get(0),
        )?;
        if table == 0 {
            return Ok(None);
        }
        let alive: Option<i64> =
            one(self.db, &format!("SELECT id FROM {k} WHERE id=?1"), [id], |r| r.get(0)).optional()?;
        let marked: Option<i64> = one(
            self.db,
            "SELECT 1 FROM prop WHERE kind=?1 AND ref=?2 AND key IN (?3,?4) LIMIT 1",
            params![k, id, ddc_model::CONVERTED_FROM, ddc_model::MERGED_FROM],
            |r| r.get(0),
        )
        .optional()?;
        if alive.is_none() || marked.is_none() {
            return Ok(None);
        }
        self.seen.insert(guid.to_string());
        Ok(Some((k, id)))
    }

    /// The element came as `old` before and comes as `kind` now (a mass that something cuts is a
    /// plain body): the old row goes, so that it does not stand twice in one place. False: the
    /// old row is pinned and stays, the new one is not made.
    fn swap(&mut self, kind: &'static str, index: usize, old: &str) -> Result<bool, Error> {
        let guid = self.elems.get(&(kind, index)).map_or("", |e| e.0);
        if guid.is_empty() || self.linked.get(guid).is_none_or(|l| l.0 != old) {
            return Ok(true);
        }
        if self.merge.replace_blocked(self.db, guid, kind)? {
            return Ok(false);
        }
        if self.merge.replace_kind(self.db, &mut *self.snaps, guid, kind)? == Some(true) {
            self.sync.warnings.push(format!("{guid}: changed here as a {old}, replaced by the {kind} of the file"));
        }
        Ok(true)
    }

    /// Kept row (see [`Self::kept`]): properties are upserted (user keys and markers stay),
    /// geometry is untouched; counts as updated when a property changed.
    fn done_kept(
        &mut self,
        kind: &'static str,
        index: usize,
        row: (&str, i64),
    ) -> Result<(), Error> {
        let Some((guid, props)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(());
        };
        self.tick(kind)?;
        let (table, id) = row;
        let db = self.db;
        let was = super::phasing::before(db, table, id)?;
        let before = dump(db, "prop", "ref", id, table)?;
        self.snaps.save(db, "prop", "ref", id)?;
        self.merge.ifc_guid(guid, guid);
        // merged like a linked row: local edits of the properties survive a re-import
        let theirs = generic_props(db, table, id, props)?;
        isrc::merge_props(db, &mut *self.snaps, &mut self.merge, guid, table, id, &theirs)?;
        write_params(db, &mut *self.snaps, &mut self.merge, guid, table, id, props)?;
        self.sync.properties += props.len();
        if dump(self.db, "prop", "ref", id, table)? == before && !self.restated.contains(guid) {
            self.sync.unchanged += 1;
        } else {
            self.sync.updated += 1;
        }
        // a mesh row has no phases; a converted element does
        self.phase_row(kind, index, (table, id), Some(was))
    }

    /// Part GlobalIds of an element that the importer folded into one row. Replaced as a set:
    /// a re-import of the same element rewrites them. A GlobalId that is an element of its own
    /// here is not a part.
    fn store_parts(&mut self, parent: &str, parts: &[(String, String)]) -> Result<(), Error> {
        if parent.is_empty() {
            return Ok(());
        }
        let old: Vec<(i64, String, String)> = self
            .db
            .prepare_cached("SELECT rowid, part, guid FROM ext_part WHERE source=?1 AND parent=?2 ORDER BY rowid")?
            .query_map(params![self.source, parent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let new: Vec<&(String, String)> = parts.iter().filter(|p| !self.guids.contains(p.1.as_str())).collect();
        if old.iter().map(|o| (&o.1, &o.2)).eq(new.iter().map(|p| (&p.0, &p.1))) {
            return Ok(());
        }
        self.snaps.watermark(self.db, "ext_part")?;
        for o in &old {
            self.snaps.save(self.db, "ext_part", "rowid", o.0)?;
        }
        exec(
            self.db,
            "DELETE FROM ext_part WHERE source=?1 AND parent=?2",
            params![self.source, parent],
        )?;
        for (key, g) in new {
            exec(
                self.db,
                "INSERT OR REPLACE INTO ext_part(source,parent,part,guid) VALUES (?1,?2,?3,?4)",
                params![self.source, parent, key, g],
            )?;
        }
        Ok(())
    }

    fn phase_row(&mut self, kind: &'static str, index: usize, (table, id): (&str, i64), was: Option<super::phasing::Before>) -> Result<(), Error> {
        // a pinned element keeps its phases, as it keeps everything else
        let pinned = self.merge.stats.pinned_ids.iter().any(|x| x.0 == table && x.1 == id);
        let said = self.said.get(&(kind, index)).filter(|_| !pinned);
        let db = self.db;
        if super::phasing::row(db, &mut *self.snaps, (table, id), said, was, &self.phases, self.rest, self.unstated)? {
            self.phases_kept += 1;
        }
        Ok(())
    }

    /// After writing row `id` of plan element (kind, index): merge with the last import (or link
    /// a new row), properties, change count.
    fn done(&mut self, kind: &'static str, index: usize, id: i64) -> Result<(), Error> {
        let Some((guid, props)) = self.elems.get(&(kind, index)).copied() else {
            return Ok(());
        };
        self.tick(kind)?;
        let db = self.db;
        let parts = self.parts.get(&(kind, index)).copied().unwrap_or(&[]);
        self.store_parts(guid, parts)?;
        if let Some(&name) = self.etypes.get(&(kind, index)) {
            let ty = match self.known_types.get(&(kind, name)) {
                Some(&ty) => ty,
                None => {
                    let ty = ddc_model::put_elem_type(db, kind, name)?;
                    self.known_types.insert((kind, name), ty);
                    ty
                }
            };
            ddc_model::put_elem_type_of(db, kind, id, Some(ty))?;
        }
        // no type in the file says nothing: the base keeps the last one the file named, so a type
        // given here is still seen as a change of this project
        let silent = ddc_model::elem_types::KINDS.contains(&kind) && !self.etypes.contains_key(&(kind, index));
        let noted = match silent && !guid.is_empty() {
            true => self.merge.base_value(db, guid, "etype")?.unwrap_or_default(),
            false => serde_json::Value::Null,
        };
        if silent && self.dead.as_ref().is_some_and(|d| d.0 == guid && d.1 == kind) {
            let ty = ddc_model::source::dec(&noted).unwrap_or(SqlValue::Null);
            exec(
                db,
                &format!("UPDATE {kind} SET etype=(SELECT id FROM elem_type WHERE kind=?2 AND id=?3) WHERE id=?1"),
                params![id, kind, ty],
            )?;
        }
        // read before the properties are rewritten
        let was = match &self.pending {
            Some((k, pid, _)) if *k == kind && *pid == id => Some(super::phasing::before(db, kind, id)?),
            _ => None,
        };
        // parameter values held in `pparam_val` are merged one by one in `write_params`
        let theirs = generic_props(db, kind, id, props)?;
        let mine = self
            .mine
            .take()
            .filter(|m| m.0 == guid && m.1 == kind && m.2 == id)
            .map(|m| m.3);
        let dead = self.dead.take().filter(|d| d.0 == guid && d.1 == kind);
        if !guid.is_empty() {
            self.merge.ifc_guid(guid, guid);
        }
        match (self.pending.take(), mine) {
            (Some((k, pid, before)), Some(mine)) if k == kind && pid == id => {
                let mut ap = isrc::merge_row(
                    db,
                    &mut *self.snaps,
                    &mut self.merge,
                    guid,
                    kind,
                    id,
                    &mine,
                    &theirs,
                )?;
                if silent {
                    self.merge.base_only(guid, kind, id, "etype", noted);
                }
                if kind == "railing" && self.merge.policy.delete_removed {
                    let (src, seen) = (&self.source, &self.seen);
                    isrc::keep_host_of_dropped_stair(db, src, seen, id, &mine, &mut ap)?;
                }
                self.restore_children(kind, id, &before, ap)?;
                write_params(db, &mut *self.snaps, &mut self.merge, guid, kind, id, props)?;
                self.sync.properties += props.len();
                if self.state(kind, id)? == before && !self.restated.contains(guid) {
                    self.sync.unchanged += 1;
                } else {
                    self.sync.updated += 1;
                }
            }
            (pending, _) => {
                if let (Some((_, _, stale)), true) = (&dead, !guid.is_empty()) {
                    // deleted here: stays deleted unless the file changed it
                    if isrc::merge_dead(
                        db,
                        &mut *self.snaps,
                        &mut self.merge,
                        guid,
                        kind,
                        *stale,
                        id,
                        &theirs,
                    )? {
                        self.zombies.push((kind, id));
                        self.old_ids.insert((kind, id), stale.abs());
                        return Ok(());
                    }
                }
                exec(
                    db,
                    "DELETE FROM prop WHERE kind=?1 AND ref=?2",
                    params![kind, id],
                )?;
                let written = write_props(db, &mut *self.snaps, kind, id, props)?;
                if !guid.is_empty() {
                    // base of the parameter values for the next re-import
                    for (f, v) in written {
                        self.merge.base_only(guid, kind, id, &f, v);
                    }
                }
                self.sync.properties += props.len();
                match pending {
                    Some((k, pid, before)) if k == kind && pid == id => {
                        if self.state(kind, id)? == before {
                            self.sync.unchanged += 1;
                        } else {
                            self.sync.updated += 1;
                        }
                    }
                    _ => {
                        if !guid.is_empty() {
                            self.save_link(guid)?;
                            exec(
                                db,
                                "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,?3,?4)",
                                params![self.source, guid, kind, id],
                            )?;
                            isrc::merge_added(db, &mut self.merge, guid, kind, id, &theirs)?;
                        }
                    }
                }
            }
        }
        self.phase_row(kind, index, (kind, id), was)?;
        Ok(())
    }

    /// Child rows (slab outline, panels, vertices) go back to what they were here when the merge
    /// kept the fields they belong to.
    fn restore_children(
        &self,
        kind: &'static str,
        id: i64,
        before: &[Vec<Vec<SqlValue>>],
        ap: isrc::Applied,
    ) -> Result<(), Error> {
        let restore = if kind == "slab" {
            ap.restore_rings
        } else {
            ap.restore_children
        };
        if !restore {
            return Ok(());
        }
        for (i, (table, col)) in children(kind).iter().enumerate() {
            exec(self.db, &format!("DELETE FROM {table} WHERE {col}=?1"), [id])?;
            for row in before.get(i + 1).into_iter().flatten() {
                let ph: Vec<String> = (1..=row.len()).map(|n| format!("?{n}")).collect();
                exec(
                    self.db,
                    &format!("INSERT INTO {table} VALUES ({})", ph.join(",")),
                    rusqlite::params_from_iter(row.iter()),
                )?;
            }
        }
        Ok(())
    }

    /// Whether the path the file gave row `id` just now differs from the one of the last import.
    fn path_changed_in_file(&mut self, kind: &'static str, index: usize, id: i64) -> Result<bool, Error> {
        let theirs = ddc_model::source::kids_text(self.db, kind, id)?.map(serde_json::Value::String);
        let was = match self.guid(kind, index) {
            Some(g) => self.merge.base_value(self.db, g, "kids")?,
            None => None,
        };
        Ok(was.is_some() && was != theirs)
    }

    /// [`Self::done`] of a row on `host` (table, column of the row, id). A host that stays deleted
    /// here has only a passing id: the row is compared under the id of the last import.
    fn done_on_host(
        &mut self,
        kind: &'static str,
        index: usize,
        id: i64,
        host: Option<(&'static str, &str, i64)>,
    ) -> Result<(), Error> {
        let Some((on, col, passing)) = host.filter(|h| self.zombies.contains(&(h.0, h.2))) else {
            return self.done(kind, index, id);
        };
        // a row that lives on was moved to another host here, and the merge keeps that one
        let lives = self.pending.is_some();
        let sql = format!("UPDATE {kind} SET {col}=?2 WHERE id=?1");
        let was = match self.guid(kind, index) {
            Some(g) => self.merge.base_value(self.db, g, col)?.as_ref().and_then(ddc_model::source::dec),
            None => None,
        };
        // no note of the last import: a row that lives on keeps what it has here
        let here = |f: &str| self.mine.as_ref().filter(|m| lives && m.1 == kind && m.2 == id).and_then(|m| m.3.col(f)).cloned();
        let was = was.or_else(|| here(col));
        let old = self.old_ids.get(&(on, passing)).map(|o| SqlValue::Integer(*o));
        if let (true, Some(g), false) = (lives, self.guid(kind, index), was == old) {
            // the file moves it to a host deleted here: to the merge its place did not change
            let place: &[&str] = match kind {
                "comp" => &["level", "x", "y", "z", "rotation", "mirror", "host_wall", "host_slab", "host_roof"],
                _ => &["wall", "along"],
            };
            for f in place {
                let base = self.merge.base_value(self.db, g, f)?.as_ref().and_then(ddc_model::source::dec);
                if let Some(v) = base.or_else(|| here(f)) {
                    exec(self.db, &format!("UPDATE {kind} SET {f}=?2 WHERE id=?1"), params![id, v])?;
                }
            }
            // a host that is gone as well is a passing id an older version noted, not a move
            let moved = match &was {
                Some(SqlValue::Integer(h)) => self
                    .db
                    .query_row(&format!("SELECT EXISTS(SELECT 1 FROM {on} WHERE id=?1)"), [h], |r| r.get(0))?,
                _ => true,
            };
            if moved {
                self.sync.warnings.push(format!("'{g}' stays where it is: the file moves it to a {on} deleted here"));
            }
        } else if let Some(was) = was {
            exec(self.db, &sql, params![id, was])?;
        }
        self.done(kind, index, id)?;
        if !lives {
            // `bury` finds the row by its host
            exec(self.db, &sql, params![id, passing])?;
        }
        Ok(())
    }

    /// Gives opening `id` the door or window type `name`, made when new.
    fn put_opening_type(&mut self, id: i64, kind: &str, name: Option<&'a str>) -> Result<(), Error> {
        let Some(name) = name else { return Ok(()) };
        let key = (if kind == "door" { "door" } else { "window" }, name);
        let ty = match self.known_types.get(&key) {
            Some(&ty) => ty,
            None => {
                let spec = ddc_model::DoorWindowTypeSpec { kind: kind.into(), name: name.into(), material: None, prefix: None };
                let (ty, _) = ddc_model::put_door_window_type(self.db, &spec)?;
                self.known_types.insert(key, ty);
                ty
            }
        };
        ddc_model::put_door_window_type_of(self.db, id, Some(ty))
    }

    /// [`Self::done_on_host`] of an opening in `wall`, with the type its IfcDoorType / IfcWindowType
    /// names. The base notes that name in `~etype`: a file that says the same again changes nothing.
    fn opening_done(&mut self, index: usize, id: i64, kind: &str, wall: i64) -> Result<(), Error> {
        const SAID: &str = "~etype";
        let db = self.db;
        let host = Some(("wall", "wall", wall));
        let name = self.etypes.get(&("opening_fill", index)).copied().filter(|_| matches!(kind, "door" | "window"));
        let Some(guid) = self.guid("opening", index) else {
            self.put_opening_type(id, kind, name)?;
            return self.done_on_host("opening", index, id, host);
        };
        let said = name.map(|n| format!("{kind}:{}", n.trim()));
        let before = self.merge.base_value(db, guid, SAID)?.and_then(|v| v.as_str().map(str::to_string));
        let gone = self.dead.as_ref().map(|d| d.2);
        let linked = self.pending.is_some() || gone.is_some();
        if !linked || (before.is_some() && said.is_some() && said != before) {
            self.put_opening_type(id, kind, name)?;
            self.done_on_host("opening", index, id, host)?;
            let at = gone.filter(|_| self.zombies.contains(&("opening", id))).unwrap_or(id);
            self.merge.base_only(guid, "opening", at, SAID, serde_json::Value::String(said.unwrap_or_default()));
            return Ok(());
        }
        let noted = self.merge.base_value(db, guid, "etype")?;
        let theirs = match (&before, name) {
            (Some(_), _) => noted.clone().unwrap_or_default(),
            // an import before this note left no sure type: the one here stays
            (None, Some(n)) => {
                let here: Option<(Option<i64>, Option<String>)> = one(
                    db,
                    "SELECT t.id, t.name FROM opening o LEFT JOIN elem_type t ON t.id=o.etype WHERE o.id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
                let here = here.and_then(|h| h.1);
                if gone.is_none() && here.as_deref() != Some(n.trim()) {
                    self.types_kept.push(format!("{guid} '{}' ('{}')", here.unwrap_or_default(), n.trim()));
                }
                let ty: Option<i64> =
                    one(db, "SELECT id FROM elem_type WHERE kind=?1 AND name=?2", params![kind, n.trim()], |r| r.get(0))
                        .optional()?;
                ddc_model::source::enc(&ty.map_or(SqlValue::Null, SqlValue::Integer))
            }
            (None, None) => serde_json::Value::Null,
        };
        if gone.is_some() {
            // compared with the last import, not with the type a new row has none of
            let same = noted.as_ref().and_then(ddc_model::source::dec).unwrap_or(SqlValue::Null);
            exec(db, "UPDATE opening SET etype=?2 WHERE id=?1", params![id, same])?;
        }
        self.done_on_host("opening", index, id, host)?;
        let buried = self.zombies.contains(&("opening", id));
        if gone.is_some() && !buried {
            self.put_opening_type(id, kind, name)?;
        }
        let at = gone.filter(|_| buried).unwrap_or(id);
        self.merge.base_only(guid, "opening", at, "etype", theirs);
        let said = said.or(before).unwrap_or_default();
        self.merge.base_only(guid, "opening", at, SAID, serde_json::Value::String(said));
        Ok(())
    }

    /// Whether the file states `said` anew: not when the last import of this element noted the
    /// same words in `field`. `None`: the element or the note is new, so nothing tells.
    fn said_anew(&mut self, guid: &str, field: &str, said: &str, known: bool) -> Result<Option<bool>, Error> {
        if !known {
            return Ok(Some(true));
        }
        Ok(self.merge.base_value(self.db, guid, field)?.and_then(|v| v.as_str().map(|before| before != said)))
    }

    /// A door the file made a window (or the reverse) keeps no type of its old kind.
    fn drop_type_of_other_kind(&mut self, index: usize, id: i64) -> Result<(), Error> {
        let old: Option<(String, String, String)> = one(
            self.db,
            "SELECT t.name, t.kind, o.kind FROM opening o JOIN elem_type t ON t.id=o.etype WHERE o.id=?1 AND t.kind<>o.kind",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
        let Some((name, was, now)) = old else { return Ok(()) };
        exec(self.db, "UPDATE opening SET etype=NULL WHERE id=?1", [id])?;
        let guid = self.guid("opening", index).unwrap_or_default();
        self.sync.warnings.push(format!("'{guid}': the file makes it a {now}, the {was} type '{name}' is taken off"));
        Ok(())
    }

    /// Drops the rows inserted for elements that stay deleted here (with their children,
    /// properties and what stands on them).
    fn bury(&mut self) -> Result<(), Error> {
        let db = self.db;
        for (kind, id) in std::mem::take(&mut self.zombies) {
            // what stands on a host that stays deleted goes with it: no host left dangling,
            // and no link left that a later row with the same id could be mistaken for
            let standing: &[(&str, &str)] = match kind {
                "wall" => &[("opening", "wall"), ("comp", "host_wall")],
                "slab" => &[("comp", "host_slab")],
                "roof" => &[("comp", "host_roof")],
                _ => &[],
            };
            for (table, host) in standing {
                let ids = format!("SELECT id FROM {table} WHERE {host}=?1");
                exec(
                    db,
                    &format!("DELETE FROM prop WHERE kind='{table}' AND ref IN ({ids})"),
                    [id],
                )?;
                exec(
                    db,
                    &format!("DELETE FROM ext_ref WHERE source=?2 AND kind='{table}' AND ref IN ({ids})"),
                    params![id, self.source],
                )?;
                exec(db, &format!("DELETE FROM opening_comp WHERE {table} IN ({ids})"), [id])?;
                exec(db, &format!("DELETE FROM {table} WHERE {host}=?1"), [id])?;
            }
            for (table, col) in children(kind) {
                exec(db, &format!("DELETE FROM {table} WHERE {col}=?1"), [id])?;
            }
            if matches!(kind, "opening" | "comp") {
                exec(db, &format!("DELETE FROM opening_comp WHERE {kind}=?1"), [id])?;
            }
            exec(
                db,
                "DELETE FROM prop WHERE kind=?1 AND ref=?2",
                params![kind, id],
            )?;
            exec(db, &format!("DELETE FROM {kind} WHERE id=?1"), [id])?;
        }
        Ok(())
    }
}

/// `db.execute` through the statement cache: the import runs the same few statements once or
/// more per element, and preparing each anew was most of the time of a big commit.
fn exec<P: rusqlite::Params>(db: &Connection, sql: &str, p: P) -> rusqlite::Result<usize> {
    db.prepare_cached(sql)?.execute(p)
}

/// `db.query_row` through the statement cache, for lookups made once or more per element.
fn one<T, P: rusqlite::Params>(
    db: &Connection,
    sql: &str,
    p: P,
    f: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    db.prepare_cached(sql)?.query_row(p, f)
}

pub(super) fn sql_value(v: &PVal) -> SqlValue {
    match v {
        PVal::Int(i) => SqlValue::Integer(*i),
        PVal::Real(r) => SqlValue::Real(*r),
        PVal::Text(s) => SqlValue::Text(s.clone()),
        PVal::Bool(b) => SqlValue::Integer(*b as i64),
    }
}

/// A property of the `DDC_Depth` set on a row of a table that carries a depth.
fn is_depth(kind: &str, key: &str) -> bool {
    key.strip_prefix(ddc_model::depth::PSET)
        .is_some_and(|r| r.starts_with('.'))
        && ddc_model::Discipline::of_table(kind).is_some()
}

/// `DDC_Depth` of the file onto row `id` (`elem_depth`), within the import's undo step.
fn write_depth(
    db: &Connection,
    snaps: &mut Snapshots,
    kind: &str,
    id: i64,
    props: &[PProp],
) -> Result<(), Error> {
    use ddc_model::depth::{PROP_DEPTH, PROP_DISCIPLINE, PSET};
    let (mut depth, mut disc) = (None, None);
    for p in props.iter().filter(|p| is_depth(kind, &p.key)) {
        let name = &p.key[PSET.len() + 1..];
        match (name, &p.value) {
            (n, PVal::Int(i)) if n == PROP_DEPTH => depth = Some(*i),
            (n, PVal::Real(x)) if n == PROP_DEPTH && x.fract() == 0.0 => depth = Some(*x as i64),
            (n, PVal::Text(t)) if n == PROP_DISCIPLINE => disc = Some(t.as_str()),
            _ => {}
        }
    }
    if depth.is_some() || disc.is_some() {
        ddc_model::depth::import_prop(db, snaps, kind, id, depth, disc)?;
    }
    Ok(())
}

/// File properties of row `id` merged as generic fields: all but the `DDC_Parameters` values
/// the row holds as project parameter values (those go through `write_params`).
fn generic_props(
    db: &Connection,
    kind: &str,
    id: i64,
    props: &[PProp],
) -> Result<Vec<(String, SqlValue, String)>, Error> {
    let mut out = Vec::with_capacity(props.len());
    for p in props {
        if is_depth(kind, &p.key) {
            continue;
        }
        if super::uparams::is_param(&p.key) && super::uparams::held(db, kind, id, p)? {
            continue;
        }
        out.push((p.key.clone(), sql_value(&p.value), p.unit.clone()));
    }
    Ok(out)
}

/// Whether wall `id` keeps its top and its roof link when the file states no link for `w`: both
/// while the body agrees with them, neither when it does not; a wall without a link takes the top.
fn kept_top(db: &Connection, id: i64, w: &super::PWall) -> Result<(bool, bool), Error> {
    let mut st = db.prepare_cached(
        "SELECT top_profile, top_core FROM wall WHERE id=?1 AND top_profile IS NOT NULL \
         AND (top_auto=1 OR top_roof IS NOT NULL OR top_core IS NOT NULL)",
    )?;
    let now: Option<(String, Option<String>)> = st.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((top, core)) = now else { return Ok((false, true)) };
    let lines: Vec<_> = [Some(top), core].into_iter().flatten().filter_map(|t| ddc_model::parse_top_profile(&t)).collect();
    let lines: Vec<&[(f64, f64)]> = lines.iter().map(Vec::as_slice).collect();
    let flat = [(0.0, w.height)];
    let length = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1);
    let same = super::wall_top::same(&lines, &[w.top.as_deref().unwrap_or(&flat)], length);
    Ok((same, same))
}

/// Link fields of row `id`, inserted for a wall deleted here: those of the last import where the
/// file does not change them, so that they alone never bring the wall up as a conflict.
fn dead_link(lk: &mut Linker, index: usize, id: i64, w: &super::PWall, states: bool) -> Result<(), Error> {
    let db = lk.db;
    let Some(guid) = lk.guid("wall", index) else { return Ok(()) };
    let mut was = vec![];
    for f in ["top_profile", "top_core", "top_auto", "top_roof"] {
        let Some(v) = lk.merge.base_value(db, guid, f)?.as_ref().and_then(ddc_model::source::dec) else { return Ok(()) };
        was.push(v);
    }
    exec(db, "UPDATE wall SET top_roof=?2 WHERE id=?1", params![id, was[3]])?;
    if states {
        return Ok(());
    }
    let new: (Option<String>, Option<String>, i64) =
        db.query_row("SELECT top_profile, top_core, top_auto FROM wall WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    exec(db, "UPDATE wall SET top_profile=?2, top_core=?3, top_auto=?4 WHERE id=?1", params![id, was[0], was[1], was[2]])?;
    let (keep_top, keep_link) = kept_top(db, id, w)?;
    if !keep_top {
        exec(db, "UPDATE wall SET top_profile=?2 WHERE id=?1", params![id, new.0])?;
    }
    if !keep_link {
        exec(db, "UPDATE wall SET top_core=?2, top_auto=?3, top_roof=NULL WHERE id=?1", params![id, new.1, new.2])?;
    }
    Ok(())
}

/// Properties of the file onto row `id` without a merge; returns the merge fields of the
/// project parameter values written (for the base).
fn write_props(
    db: &Connection,
    snaps: &mut Snapshots,
    kind: &str,
    id: i64,
    props: &[PProp],
) -> Result<Vec<(String, serde_json::Value)>, Error> {
    let mut params_written = vec![];
    write_depth(db, snaps, kind, id, props)?;
    for p in props {
        if is_depth(kind, &p.key) {
            continue;
        }
        if let Some(f) = super::uparams::put(db, snaps, kind, id, p)? {
            params_written.push(f);
            continue;
        }
        db.prepare_cached(
            "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,?5)",
        )?
        .execute(params![kind, id, p.key, sql_value(&p.value), p.unit])?;
    }
    Ok(params_written)
}

/// Project parameter values of the file (`DDC_Parameters`) onto linked row `id`, each 3-way
/// merged with the last import; generic properties are left to `merge_row` / `merge_props`.
#[allow(clippy::too_many_arguments)]
fn write_params(
    db: &Connection,
    snaps: &mut Snapshots,
    merge: &mut Merge,
    guid: &str,
    kind: &str,
    id: i64,
    props: &[PProp],
) -> Result<(), Error> {
    // the file's depth is taken as it is: a depth is the run's mark, not a hand edit to merge
    write_depth(db, snaps, kind, id, props)?;
    for p in props.iter().filter(|p| super::uparams::is_param(&p.key)) {
        // false: not held as a parameter value; merged as a generic property (`generic_props`)
        super::uparams::merge(db, snaps, merge, guid, kind, id, p)?;
    }
    Ok(())
}

fn layered_type(
    db: &Connection,
    snaps: &mut Snapshots,
    table: &str,
    layer_table: &str,
    fk: &str,
    t: &super::PType,
) -> Result<i64, Error> {
    // the type of that name, then those an earlier import had to number: "W (2)", "W (3)"
    let mut same: Vec<(u32, i64)> = vec![];
    {
        let mut st = db.prepare_cached(&format!(
            "SELECT id, substr(name, length(?1)+1) FROM {table} WHERE substr(name, 1, length(?1))=?1"
        ))?;
        let mut found = st.query([&t.name])?;
        while let Some(r) = found.next()? {
            let rest: String = r.get(1)?;
            let number = rest.strip_prefix(" (").and_then(|x| x.strip_suffix(')')).and_then(|x| x.parse().ok());
            if let Some(n) = if rest.is_empty() { Some(0) } else { number } {
                same.push((n, r.get(0)?));
            }
        }
    }
    same.sort_unstable();
    for (_, i) in same {
        let mut st = db.prepare_cached(&format!(
            "SELECT material, thickness FROM {layer_table} WHERE {fk}=?1 ORDER BY pos"
        ))?;
        let ls: Vec<(String, f64)> = st
            .query_map([i], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        if ls == t.layers {
            return Ok(i);
        }
    }
    let n = unique(db, table, &t.name)?;
    exec(db, &format!("INSERT INTO {table}(name) VALUES (?1)"), [n])?;
    let id = db.last_insert_rowid();
    for (pos, (m, th)) in t.layers.iter().enumerate() {
        exec(
            db,
            &format!("INSERT INTO {layer_table} VALUES (?1,?2,?3,?4)"),
            params![id, pos as i64, m, th],
        )?;
    }
    if table == "wall_type" {
        ddc_model::put_layer_roles(db, snaps, id, &t.roles)?;
    } else {
        ddc_model::type_facts::put_slab_layer_roles(db, snaps, id, &t.layers, &t.roles)?;
    }
    Ok(id)
}

fn rings(
    db: &Connection,
    table: &str,
    id: i64,
    outer: &[(f64, f64)],
    holes: &[Vec<(f64, f64)>],
) -> Result<(), Error> {
    exec(
        db,
        &format!("DELETE FROM {table} WHERE {}=?1", &table[..table.len() - 7]),
        [id],
    )?;
    let mut st = db.prepare_cached(&format!("INSERT INTO {table} VALUES (?1,?2,?3,?4,?5)"))?;
    for (ring, pts) in std::iter::once(outer)
        .chain(holes.iter().map(Vec::as_slice))
        .enumerate()
    {
        for (idx, p) in pts.iter().enumerate() {
            st.execute(params![id, ring as i64, idx as i64, p.0, p.1])?;
        }
    }
    Ok(())
}

/// Material of imported mesh `id` (scope 'element'), as `Model::set_mesh_material` stores it;
/// a name that is no material row yet becomes one. Undo removes or restores both.
/// `known`: names that have a material row, so each is asked once per import.
fn mesh_material<'a>(
    db: &Connection,
    snaps: &mut Snapshots,
    known: &mut HashSet<&'a str>,
    id: i64,
    name: &'a str,
) -> Result<(), Error> {
    if name.trim().is_empty() || name.trim() != name || name.chars().count() > 120 {
        return Ok(());
    }
    if !known.contains(name) {
        let have: i64 = one(db, "SELECT count(*) FROM material WHERE name=?1", [name], |r| r.get(0))?;
        if have == 0 {
            snaps.watermark(db, "material")?;
            exec(
                db,
                "INSERT INTO material(name,color,hatch,density,conductivity,specific_heat,note) \
                 VALUES (?1,NULL,?2,NULL,NULL,NULL,'')",
                params![name, ddc_model::material_default_hatch(name)],
            )?;
        }
        known.insert(name);
    }
    let key = id.to_string();
    let old: Option<(i64, String)> = one(
        db,
        "SELECT id, material FROM mesh_material WHERE scope='element' AND key=?1",
        [&key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?;
    match old {
        Some((_, m)) if m == name => {}
        Some((row, _)) => {
            snaps.save(db, "mesh_material", "id", row)?;
            exec(db, "UPDATE mesh_material SET material=?2 WHERE id=?1", params![row, name])?;
        }
        None => {
            snaps.watermark(db, "mesh_material")?;
            exec(
                db,
                "INSERT INTO mesh_material(scope,key,material) VALUES ('element',?1,?2)",
                params![key, name],
            )?;
        }
    }
    Ok(())
}

/// New material rows from the file's colours and values; a name that already has a row is left
/// untouched. Rows added here are removed by undo.
fn add_materials(db: &Connection, snaps: &mut Snapshots, pl: &Plan) -> Result<(), Error> {
    for m in &pl.materials {
        let have: i64 = db.query_row(
            "SELECT count(*) FROM material WHERE name=?1",
            [&m.name],
            |r| r.get(0),
        )?;
        if have > 0 || m.name.trim() != m.name || m.name.chars().count() > 120 {
            continue;
        }
        snaps.watermark(db, "material")?;
        exec(
            db,
            "INSERT INTO material(name,color,hatch,density,conductivity,specific_heat,note) \
             VALUES (?1,?2,?3,?4,?5,?6,'')",
            params![
                m.name,
                m.color.filter(|c| *c <= 0xFF_FFFF).map(i64::from),
                ddc_model::material_default_hatch(&m.name),
                m.density,
                m.conductivity,
                m.specific_heat
            ],
        )?;
    }
    Ok(())
}

/// The `ext_ref` key of every plan element. It is the GlobalId, unless the id is repeated in
/// this file or was at an earlier import: then `g~named~placed~shape`. An element that cannot
/// be told apart for certain is new (and reported), never joined to another one's row; the
/// second value is the keys of those added beside earlier ones, the third the earlier links
/// they might have been, which therefore stay.
fn link_keys(
    elems: &[PElem],
    linked: &HashMap<String, (String, i64)>,
) -> (Vec<String>, Vec<String>, HashSet<String>) {
    let mut owners: HashMap<&str, HashSet<u32>> = HashMap::new();
    for e in elems.iter().filter(|e| !e.guid.is_empty()) {
        if let Some(m) = e.mark {
            owners.entry(&e.guid).or_default().insert(m.id);
        }
    }
    let mut twins_before: HashSet<&str> = HashSet::new();
    // (guid, named, placed) -> the keys linked for them
    let mut by_place: HashMap<(&str, &str, &str), Vec<&String>> = HashMap::new();
    for k in linked.keys() {
        let mut it = k.split('~');
        if let (Some(g), Some(named), Some(placed)) = (it.next(), it.next(), it.next()) {
            twins_before.insert(g);
            by_place.entry((g, named, placed)).or_default().push(k);
        }
    }
    let mut keys: Vec<String> = elems.iter().map(|e| e.guid.clone()).collect();
    let mut todo: Vec<(usize, Mark)> = elems
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let m = e.mark?;
            let twin = owners.get(e.guid.as_str()).is_some_and(|o| o.len() > 1);
            (twin || twins_before.contains(e.guid.as_str())).then_some((i, m))
        })
        .collect();
    // key -> the entity that took it
    let mut taken: HashMap<String, u32> = HashMap::new();
    let own = |g: &str, m: &Mark| format!("{g}~{:016x}~{:016x}~{:016x}", m.named, m.placed, m.shape);
    // the very same element
    todo.retain(|&(i, m)| {
        let k = own(&elems[i].guid, &m);
        if !linked.contains_key(&k) || taken.get(&k).is_some_and(|x| *x != m.id) {
            return true;
        }
        taken.insert(k.clone(), m.id);
        keys[i] = k;
        false
    });
    // only the geometry changed: one element and one link with that name at that place
    let hex = |m: &Mark| (format!("{:016x}", m.named), format!("{:016x}", m.placed));
    let mut claims: HashMap<(&str, u64, u64), HashSet<u32>> = HashMap::new();
    for &(i, m) in &todo {
        claims.entry((&elems[i].guid, m.named, m.placed)).or_default().insert(m.id);
    }
    todo.retain(|&(i, m)| {
        let g = elems[i].guid.as_str();
        if claims.get(&(g, m.named, m.placed)).is_none_or(|c| c.len() != 1) {
            return true;
        }
        let (named, placed) = hex(&m);
        let Some(all) = by_place.get(&(g, named.as_str(), placed.as_str())) else {
            return true;
        };
        let mut free = all.iter().filter(|k| !taken.contains_key(k.as_str()));
        match (free.next(), free.next()) {
            (Some(k), None) => {
                taken.insert(k.to_string(), m.id);
                keys[i] = k.to_string();
                false
            }
            _ => true,
        }
    });
    let mut unmatched = vec![];
    let mut unsure: HashSet<&str> = HashSet::new();
    let mut next: HashMap<String, u32> = HashMap::new();
    let mut given: HashMap<(String, u32), String> = HashMap::new();
    for (i, m) in todo {
        let g = elems[i].guid.as_str();
        let base = own(g, &m);
        let k = given.entry((base.clone(), m.id)).or_insert_with(|| {
            let mut k = base.clone();
            // exact copies: nothing tells them apart, so nothing can be edited on the wrong one
            if taken.contains_key(&k) {
                let n = next.entry(base.clone()).or_default();
                while taken.contains_key(&k) {
                    *n += 1;
                    k = format!("{base}~{n}");
                }
            }
            taken.insert(k.clone(), m.id);
            if !linked.contains_key(&k) && (linked.contains_key(g) || twins_before.contains(g)) {
                unmatched.push(k.clone());
                unsure.insert(g);
            }
            k
        });
        keys[i] = k.clone();
    }
    let held = linked
        .keys()
        .filter(|k| !taken.contains_key(k.as_str()) && unsure.contains(k.split('~').next().unwrap_or_default()))
        .cloned()
        .collect();
    (keys, unmatched, held)
}

/// Elements named one by one in the report of the ones added again.
const ADDED_AGAIN_SHOWN: usize = 20;

/// Which rows were added beside earlier ones, and what the next import does to those.
fn added_again(db: &Connection, source: &str, keys: &[String], kept: bool) -> Result<String, Error> {
    let mut rows = vec![];
    for k in keys.iter().take(ADDED_AGAIN_SHOWN) {
        let row: Option<(String, i64)> = db
            .query_row("SELECT kind, ref FROM ext_ref WHERE source=?1 AND guid=?2", params![source, k], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((kind, id)) = row {
            rows.push(format!("{kind}:{id} (GlobalId {})", ddc_model::ifc_guid(k)));
        }
    }
    if keys.len() > ADDED_AGAIN_SHOWN {
        rows.push(format!("{} more", keys.len() - ADDED_AGAIN_SHOWN));
    }
    let mut text = format!(
        "repeated GlobalId: {} element(s) could not be matched to the earlier import and are added again: {}",
        keys.len(),
        rows.join(", ")
    );
    if kept {
        text.push_str(". The earlier ones are kept this time only: the next import of this file removes those not edited here (when removing deleted elements is on) and keeps the edited ones as a conflict");
    }
    Ok(text)
}

/// Properties of the elements (by place in `elems`) with a value saved from a key without a set
/// name: the file has it in [`super::PLAIN_SET`], the project goes on under its own key.
/// `IFC.ValueTypes` keeps the name of the file: an export looks a type up by set and name.
fn plain_keys(db: &Connection, merge: &mut Merge, elems: &[PElem], keys: &[String]) -> Result<HashMap<usize, Vec<PProp>>, Error> {
    let mut out: HashMap<usize, Vec<PProp>> = HashMap::new();
    for (i, (e, guid)) in elems.iter().zip(keys).enumerate() {
        for (at, p) in e.props.iter().enumerate() {
            let Some(key) = p.key.strip_prefix(super::PLAIN_SET).and_then(|k| k.strip_prefix('.')) else { continue };
            // both keys in the file: neither takes the place of the other
            if guid.is_empty() || key.is_empty() || key.contains('.') || e.props.iter().any(|x| x.key == key) {
                continue;
            }
            if merge.base_has(db, guid, &format!("p:{key}"))? && !merge.base_has(db, guid, &format!("p:{}", p.key))? {
                out.entry(i).or_insert_with(|| e.props.clone())[at].key = key.to_string();
            }
        }
    }
    Ok(out)
}

/// Writes the plan; returns the link outcome. Linked rows are merged with the last import of the
/// source (`policy`: removed elements, mass-change guard), not overwritten.
pub(in crate::ifc) fn commit_with(
    db: &Connection,
    snaps: &mut Snapshots,
    pl: &Plan,
    policy: Policy,
) -> Result<Outcome, Error> {
    commit_with_ctl(db, snaps, pl, policy, None)
}

/// [`commit_with`] that counts written elements of `pl.elems` on `ctl`.
pub(in crate::ifc) fn commit_with_ctl(
    db: &Connection,
    snaps: &mut Snapshots,
    pl: &Plan,
    policy: Policy,
    ctl: Option<&crate::job::Progress>,
) -> Result<Outcome, Error> {
    if let Some(c) = ctl {
        c.set_total(pl.elems.len() as u64);
        c.set(0);
    }
    snaps.track_free_ids(db)?;
    add_materials(db, snaps, pl)?;
    #[cfg(debug_assertions)]
    for e in &pl.elems {
        assert!(ddc_model::link_kind_watched(e.kind), "links of {} are not watched for reused ids", e.kind);
    }
    let source = isrc::namespace(db, pl)?;
    let mut merge = Merge::new(&source, policy);
    merge.begin(db, snaps)?;
    // tables beside those every wall batch marks; undo removes the rows above the mark
    for (table, written) in [
        ("stair", !pl.stairs.is_empty()),
        ("railing", !pl.railings.is_empty()),
        ("railing_vertex", !pl.railings.is_empty()),
        ("ramp", !pl.ramps.is_empty()),
        ("iso_footing", !pl.footings.is_empty()),
        ("strip_footing", !pl.strip_footings.is_empty()),
        ("brace", pl.members.iter().any(|m| m.table() == "brace")),
        ("elem_type", !pl.etypes.is_empty()),
    ] {
        if written {
            snaps.watermark(db, table)?;
        }
    }
    let mut linked = HashMap::new();
    {
        let mut st = db.prepare("SELECT guid, kind, ref FROM ext_ref WHERE source=?1")?;
        let rows = st.query_map([&source], |r| {
            Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))
        })?;
        for r in rows {
            let (g, v) = r?;
            linked.insert(g, v);
        }
    }
    // a re-import saves the properties of each linked number whatever their kind: without an
    // index every save scans the table. It lives only for this commit; an error or a cancel
    // rolls it back with everything else
    if !linked.is_empty() {
        exec(db, "CREATE INDEX IF NOT EXISTS import_prop_ref ON prop(ref)", [])?;
    }
    let (phases, rest) = ddc_model::phases_in_batch(db)?;
    let (keys, unmatched, held) = link_keys(&pl.elems, &linked);
    let kept = !held.is_empty();
    let plain = plain_keys(db, &mut merge, &pl.elems, &keys)?;
    // only a first import marks all it makes; without this row the save names no new system on an imported run
    if linked.is_empty() {
        snaps.watermark(db, "prop")?;
        db.execute(
            "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('ifc_marks',0,?1,1,'')",
            [&source],
        )?;
    }
    let mut last_cuts = super::cuts::last(db, &source)?;
    // after an undone import nothing is linked, and the cuts of the file are new again
    last_cuts.retain(|(h, b)| linked.contains_key(h) && linked.contains_key(b));
    let restated = {
        let elems = pl.elems.iter().zip(&keys).enumerate();
        let elems = elems.map(|(i, (e, k))| (k.as_str(), plain.get(&i).unwrap_or(&e.props).as_slice()));
        super::restate::run(db, snaps, &mut merge, elems, &linked)?
    };
    let mut lk = Linker {
        db,
        snaps,
        source,
        elems: pl
            .elems
            .iter()
            .zip(&keys)
            .enumerate()
            .map(|(i, (e, k))| ((e.kind, e.index), (k.as_str(), plain.get(&i).unwrap_or(&e.props).as_slice())))
            .collect(),
        etypes: pl.etypes.iter().map(|t| ((t.kind, t.index), t.name.as_str())).collect(),
        linked,
        parts: pl.elems.iter().map(|e| ((e.kind, e.index), e.parts.as_slice())).collect(),
        guids: pl.elems.iter().map(|e| e.guid.as_str()).collect(),
        seen: held,
        sync: Outcome::default(),
        pending: None,
        merge,
        mine: None,
        dead: None,
        zombies: vec![],
        old_ids: HashMap::new(),
        ctl,
        said: &pl.phases,
        phases,
        rest,
        unstated: super::phasing::leaves_unstated(pl),
        phases_kept: 0,
        types_kept: vec![],
        known_types: HashMap::new(),
        restated,
    };

    let mut lv = vec![];
    for l in &pl.levels {
        let same: Option<i64> = db
            .query_row(
                "SELECT id FROM level WHERE name=?1 AND elevation=?2",
                params![l.name, l.elevation],
                |r| r.get(0),
            )
            .optional()?;
        lv.push(match same {
            Some(i) => i,
            None => {
                let n = unique(db, "level", &l.name)?;
                exec(
                    db,
                    "INSERT INTO level(name, elevation) VALUES (?1,?2)",
                    params![n, l.elevation],
                )?;
                db.last_insert_rowid()
            }
        });
    }
    for (i, id) in lv.iter().enumerate() {
        lk.link_only("level", i, *id)?;
    }
    // project, site and building have no rows: their GlobalIds are linked under ref 0
    for (kind, g) in [
        ("project", &pl.project_guid),
        ("site", &pl.site_guid),
        ("building", &pl.building_guid),
    ] {
        if !g.is_empty() {
            lk.seen.insert(g.clone());
            lk.save_link(g)?;
            exec(
                db,
                "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,?3,0)",
                params![lk.source, g, kind],
            )?;
        }
    }
    ddc_model::ensure_curtain_tables(db)?;
    crate::ifc::foreign::store(db, &mut *lk.snaps, &lk.source, &pl.foreign)?;
    let ty = pl
        .types
        .iter()
        .map(|t| layered_type(db, &mut *lk.snaps, "wall_type", "wall_type_layer", "wtype", t))
        .collect::<Result<Vec<_>, _>>()?;
    for (k, guid) in pl.type_guids.iter().filter(|(_, g)| crate::ifc::step::is_global_id(g)) {
        lk.snaps.save(db, "prop", "ref", ty[*k])?;
        exec(
            db,
            "INSERT OR IGNORE INTO prop(kind,ref,key,value,unit) VALUES ('wall_type',?1,?2,?3,'')",
            params![ty[*k], super::TYPE_GID, guid],
        )?;
    }
    let sty = pl
        .slab_types
        .iter()
        .map(|t| layered_type(db, &mut *lk.snaps, "slab_type", "slab_type_layer", "stype", t))
        .collect::<Result<Vec<_>, _>>()?;

    crate::ifc::laps::mark("c_setup");
    let mut wl = vec![];
    let tops: HashMap<usize, &super::WallTop> = pl.wall_tops.iter().map(|t| (t.0, &t.1)).collect();
    let loose: HashSet<usize> = pl.wall_loose.iter().copied().collect();
    // only roofs that still stand: the id of a deleted one may go to another row of this import
    let standing: HashSet<i64> =
        db.prepare("SELECT id FROM roof")?.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<_, _>>()?;
    let was_roof: HashMap<String, i64> = lk
        .linked
        .iter()
        .filter(|(_, l)| l.0 == "roof" && standing.contains(&l.1))
        .map(|(g, l)| (g.to_string(), l.1))
        .collect();
    let mut silent: Vec<(usize, Option<i64>)> = vec![];
    // walls with niches or holes that the file would bend
    let mut straight: Vec<i64> = vec![];
    let cut: HashSet<usize> = pl.wall_cut.iter().copied().collect();
    let outlines: HashMap<usize, &str> = pl.wall_outlines.iter().map(|o| (o.0, o.1.as_str())).collect();
    let plain: HashSet<usize> = pl.wall_plain.iter().copied().collect();
    let drawn: HashSet<i64> =
        db.prepare("SELECT wall FROM wall_profile")?.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<_, _>>()?;
    // walls new here whose top is only a line so far: row, plan index
    let mut unlinked: BTreeMap<i64, usize> = BTreeMap::new();
    for (i, w) in pl.walls.iter().enumerate() {
        let link = tops.get(&i);
        let top = link.map_or(w.top.as_deref(), |t| t.top.as_deref()).map(ddc_model::top_profile_text);
        let core = link.and_then(|t| t.core.as_deref()).map(ddc_model::top_profile_text);
        let auto = link.map_or(0, |t| t.auto);
        let mut before: Option<(i64, Option<String>, Option<i64>)> = None;
        let outline = outlines.get(&i).copied();
        let mut here = None;
        let id = match lk.existing("wall", i)? {
            Some(id) => {
                if outline.is_some() || drawn.contains(&id) {
                    here = Some(lk.outline_here(id)?);
                }
                let was = one(db, "SELECT top_auto, top_core, top_roof FROM wall WHERE id=?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                // a file that states no link takes one away only together with the top it gave
                let states = link.is_some() || loose.contains(&i);
                let (keep_top, keep_link) = if states { (false, false) } else { kept_top(db, id, w)? };
                if keep_link {
                    silent.push((i, was.2));
                }
                before = Some(was);
                let mut bulge = w.bulge;
                if bulge != 0.0 && ddc_model::wall_has_voids(db, id)? {
                    straight.push(id);
                    bulge = 0.0;
                }
                exec(
                    db,
                    "UPDATE wall SET level=?2,wtype=?3,ax=?4,ay=?5,bx=?6,by=?7,base_offset=?8,height=?9,\
                     offset0=?10,axis_kind=?11,bulge=?12,top_profile=CASE WHEN ?16 THEN top_profile ELSE ?13 END,\
                     top_core=CASE WHEN ?17 THEN top_core ELSE ?14 END,top_auto=CASE WHEN ?17 THEN top_auto ELSE ?15 END,\
                     top_roof=CASE WHEN ?18 THEN top_roof END WHERE id=?1",
                    params![
                        id,
                        lv[w.level],
                        ty[w.wall_type],
                        w.a.0,
                        w.a.1,
                        w.b.0,
                        w.b.1,
                        w.base_offset,
                        w.height,
                        w.offset0,
                        (bulge != 0.0) as i64,
                        bulge,
                        top,
                        core,
                        auto,
                        keep_top,
                        keep_link,
                        keep_link || link.is_some_and(|t| t.roof.is_some())
                    ],
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,offset0,axis_kind,bulge,top_profile,\
                     top_core,top_auto) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                    params![
                        lv[w.level],
                        ty[w.wall_type],
                        w.a.0,
                        w.a.1,
                        w.b.0,
                        w.b.1,
                        w.base_offset,
                        w.height,
                        w.offset0,
                        (w.bulge != 0.0) as i64,
                        w.bulge,
                        top,
                        core,
                        auto
                    ],
                )?;
                let id = db.last_insert_rowid();
                if lk.dead.is_some() {
                    dead_link(&mut lk, i, id, w, link.is_some() || loose.contains(&i))?;
                } else if cut.contains(&i) && link.is_none() && !loose.contains(&i) {
                    unlinked.insert(id, i);
                }
                id
            }
        };
        if link.is_some_and(|t| t.top.is_some()) {
            // the body has shown the top: it shows with it whether the wall leans
            let [angle, scale, _] = w.lean.unwrap_or([0.0, 1.0, 0.0]);
            exec(db, "UPDATE wall SET lean=?2, top_scale=?3 WHERE id=?1", params![id, angle, scale])?;
        }
        let said = lk.file_outline(i, id, here.as_ref(), outline, plain.contains(&i))?;
        lk.done("wall", i, id)?;
        if let Some(said) = said {
            lk.outline_done(i, id, here, said)?;
        }
        if silent.last().is_some_and(|l| l.0 == i) {
            // the file says nothing of the link: what it said before stays the base
            for (f, none) in [("top_auto", SqlValue::Integer(0)), ("top_core", SqlValue::Null), ("top_roof", SqlValue::Null)] {
                let old = match lk.guid("wall", i) {
                    Some(g) => lk.merge.base_value(db, g, f)?,
                    None => None,
                };
                lk.wall_base(i, id, f, old.unwrap_or_else(|| ddc_model::source::enc(&none)));
            }
        } else if let Some((auto, core, roof)) = before {
            // a top kept against the file keeps its mode, its core and its roof
            exec(
                db,
                "UPDATE wall SET top_auto=?2, top_core=?3, top_roof=?4 WHERE id=?1 AND top_profile IS NOT ?5",
                params![id, auto, core, roof, top],
            )?;
        }
        wl.push(id);
    }
    crate::ifc::laps::mark("c_walls");
    let mut opening_ids: HashMap<usize, i64> = HashMap::new();
    // doors and windows written again, as they stood with their family
    let mut stood: Vec<(i64, Stand)> = Vec::new();
    for (i, o) in pl.openings.iter().enumerate() {
        if o.width <= 0.0 {
            continue;
        }
        let p =
            params![wl[o.wall], o.along, o.width, o.sill, o.height, o.kind, o.swing.0, o.swing.1];
        let id = match lk.existing("opening", i)? {
            Some(id) => {
                stood.extend(stand(db, id)?.map(|s| (id, s)));
                exec(
                    db,
                    "UPDATE opening SET wall=?1,along=?2,width=?3,sill=?4,height=?5,kind=?6,swing_side=?7,\
                     swing_hinge=?8 WHERE id=?9",
                    params![wl[o.wall], o.along, o.width, o.sill, o.height, o.kind, o.swing.0, o.swing.1, id],
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO opening(wall,along,width,sill,height,kind,swing_side,swing_hinge) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    p,
                )?;
                db.last_insert_rowid()
            }
        };
        // a file without the rule says nothing of it: the one set here stays
        if let Some(t) = &o.reveal {
            exec(db, "UPDATE opening SET reveal=?2 WHERE id=?1", params![id, t])?;
        }
        opening_ids.insert(i, id);
        lk.opening_done(i, id, &o.kind, wl[o.wall])?;
        lk.drop_type_of_other_kind(i, id)?;
        lk.link_only("opening_fill", i, id)?;
    }
    for (k, c) in pl.curtains.iter().enumerate() {
        let vals = params![
            lv[c.level],
            c.name,
            c.a.0,
            c.a.1,
            c.b.0,
            c.b.1,
            c.bulge,
            c.base_offset,
            c.height,
            ddc_model::GridLines::At(c.u.clone()).text(),
            ddc_model::GridLines::At(c.v.clone()).text(),
            ddc_model::section_text(&c.interior),
            ddc_model::section_text(&c.border)
        ];
        let id = match lk.existing("curtain_wall", k)? {
            Some(id) => {
                exec(
                    db,
                    "UPDATE curtain_wall SET level=?1,name=?2,ax=?3,ay=?4,bx=?5,by=?6,bulge=?7,base_offset=?8,\
                     height=?9,ugrid=?10,vgrid=?11,mullion_in=?12,mullion_border=?13 WHERE id=?14",
                    rusqlite::params_from_iter(vals.iter().copied().chain([&id as &dyn rusqlite::ToSql])),
                )?;
                exec(db, "DELETE FROM curtain_panel WHERE cw=?1", [id])?;
                // the merge brings a grid edited here back
                exec(db, "DELETE FROM curtain_edit WHERE cw=?1", [id])?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO curtain_wall(level,name,ax,ay,bx,by,bulge,base_offset,height,ugrid,vgrid,\
                     mullion_in,mullion_border) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                    vals,
                )?;
                db.last_insert_rowid()
            }
        };
        let (nu, nv) = (c.u.len() + 1, c.v.len() + 1);
        let mut filled = HashSet::new();
        for (i, j, kind, name, side, hinge) in &c.panels {
            filled.insert((*i, *j));
            exec(
                db,
                "INSERT INTO curtain_panel(cw,i,j,kind,name,swing_side,swing_hinge) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, *i as i64, *j as i64, kind, name, side, hinge],
            )?;
        }
        for i in 0..nu {
            for j in 0..nv {
                if !filled.contains(&(i, j)) {
                    exec(
                        db,
                        "INSERT INTO curtain_panel(cw,i,j,kind,name,swing_side,swing_hinge) \
                         VALUES (?1,?2,?3,'empty','',0,0)",
                        params![id, i as i64, j as i64],
                    )?;
                }
            }
        }
        if !c.merged.is_empty() {
            let e = merged_grid(c);
            ddc_model::put_imported_curtain_edit(db, lk.snaps, id, &e)?;
        }
        lk.done("curtain_wall", k, id)?;
    }
    let mut sl = vec![];
    for (k, s) in pl.slabs.iter().enumerate() {
        let slope = s
            .slope
            .map(|(p, g)| format!("{} {} {} {}", p.0, p.1, g.0, g.1));
        let id = match lk.existing("slab", k)? {
            Some(id) => {
                exec(
                    db,
                    "UPDATE slab SET level=?2, stype=?3, offset=?4, slope=?5 WHERE id=?1",
                    params![id, lv[s.level], sty[s.slab_type], s.offset, slope],
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO slab(level, stype, offset, slope) VALUES (?1,?2,?3,?4)",
                    params![lv[s.level], sty[s.slab_type], s.offset, slope],
                )?;
                db.last_insert_rowid()
            }
        };
        // a hole a save put there for an opening that is a row of its own here is no hole of the slab
        let guid = lk.guid("slab", k).filter(|_| lk.pending.is_some());
        let note = match guid {
            Some(g) => lk.merge.base_value(db, g, ddc_model::source::HOLES)?,
            None => None,
        };
        let (mut own, mut held) = (s.holes.clone(), serde_json::Map::new());
        for (row, text, ring) in note.iter().flat_map(ddc_model::source::held_openings) {
            if let Some(i) = own.iter().position(|h| same_ring(h, &ring)) {
                own.remove(i);
                held.insert(row, text);
            }
        }
        rings(db, "slab_vertex", id, &s.outer, &own)?;
        lk.done("slab", k, id)?;
        if let Some(g) = guid.filter(|_| !held.is_empty()) {
            lk.merge.base_only(g, "slab", id, ddc_model::source::HOLES, serde_json::Value::Object(held));
        }
        sl.push(id);
    }
    let mut room_ids = Vec::with_capacity(pl.rooms.len());
    for (k, r) in pl.rooms.iter().enumerate() {
        let id =
            match lk.existing("room", k)? {
                Some(id) => {
                    exec(
                    db,
                    "UPDATE room SET level=?2,name=?3,number=?4,px=?5,py=?6,height=?7 WHERE id=?1",
                    params![id, lv[r.level], r.name, r.number, r.point.0, r.point.1, r.height],
                )?;
                    id
                }
                None => {
                    exec(
                    db,
                    "INSERT INTO room(level,name,number,px,py,height) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![lv[r.level], r.name, r.number, r.point.0, r.point.1, r.height],
                )?;
                    db.last_insert_rowid()
                }
            };
        lk.done("room", k, id)?;
        room_ids.push(id);
    }
    zones(db, &mut lk, pl, &room_ids)?;
    if lk.merge.unsure > 0 {
        let n = lk.merge.unsure.to_string();
        lk.sync.warnings.push(crate::words::said("io.w.ifcImpOlderVersion", &[("n", &n)]));
    }
    for (k, g) in pl.grids.iter().enumerate() {
        let ex = lk.existing("grid", k)?;
        let old: Option<String> = match ex {
            Some(id) => db
                .query_row("SELECT name FROM grid WHERE id=?1", [id], |r| r.get(0))
                .optional()?,
            None => None,
        };
        let n = if old.as_deref() == Some(g.name.as_str()) {
            g.name.clone()
        } else {
            unique(db, "grid", &g.name)?
        };
        let vals = params![
            n,
            g.a.0,
            g.a.1,
            g.b.0,
            g.b.1,
            g.bulge,
            g.base.map(|i| lv[i]),
            g.top.map(|i| lv[i]),
            g.bubbles
        ];
        let id = match ex {
            Some(id) => {
                exec(
                    db,
                    "UPDATE grid SET name=?1,ax=?2,ay=?3,bx=?4,by=?5,bulge=?6,base_level=?7,top_level=?8,\
                     bubbles=?9 WHERE id=?10",
                    rusqlite::params_from_iter(vals.iter().copied().chain([&id as &dyn rusqlite::ToSql])),
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO grid(name,ax,ay,bx,by,bulge,base_level,top_level,bubbles) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    vals,
                )?;
                db.last_insert_rowid()
            }
        };
        lk.done("grid", k, id)?;
    }
    for (k, x) in pl.seps.iter().enumerate() {
        let id = match lk.existing("room_sep", k)? {
            Some(id) => {
                exec(
                    db,
                    "UPDATE room_sep SET level=?2,ax=?3,ay=?4,bx=?5,by=?6 WHERE id=?1",
                    params![id, lv[x.level], x.a.0, x.a.1, x.b.0, x.b.1],
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO room_sep(level,ax,ay,bx,by) VALUES (?1,?2,?3,?4,?5)",
                    params![lv[x.level], x.a.0, x.a.1, x.b.0, x.b.1],
                )?;
                db.last_insert_rowid()
            }
        };
        lk.done("room_sep", k, id)?;
    }
    lk.sync.classes_left = ddc_model::adopt_classes(db, &mut *lk.snaps, &pl.comp_classes)?;
    // model id of each planned roof; before the components that stand on them
    let mut ru: Vec<Option<i64>> = vec![None; pl.roofs.len()];
    // hosts for components; a kept roof is here only, so the passes over `ru` leave it as it is
    let mut stands: Vec<Option<i64>> = vec![None; pl.roofs.len()];
    let extras: HashMap<usize, &super::RoofExtras> = pl.roof_extras.iter().map(|e| (e.0, &e.1)).collect();
    let by_source: HashMap<&str, usize> = pl.roof_extras.iter().map(|e| (e.1.source.as_str(), e.0)).collect();
    for (k, r) in pl.roofs.iter().enumerate() {
        let s = ddc_model::RoofSpec {
            level: lv[r.level],
            slab_type: sty[r.roof_type],
            offset: r.offset,
            overhang: r.overhang,
            fascia: r.fascia,
            kind: r.kind.clone(),
        };
        // converted or merged here from its mesh: stays as edited
        if let Some((t, id)) = lk.kept("roof", k)? {
            lk.done_kept("roof", k, (&t, id))?;
            if t == "roof" {
                stands[k] = Some(id);
            }
            continue;
        }
        if lk.change_kind("roof", k)? {
            continue;
        }
        let ex = lk.existing("roof", k)?;
        match ddc_model::put_roof(db, &s, ex) {
            Ok(id) => {
                match extras.get(&k) {
                    // the overhang per edge is part of the vertices the merge compares
                    Some(x) => {
                        if ex.is_some() || !x.eaves.is_empty() {
                            ddc_model::put_roof_eaves(db, id, &x.eaves)?;
                        }
                    }
                    None => {
                        let holes = pl.roof_holes.iter().filter(|h| h.0 == k).map(|h| (&h.1, h.2));
                        super::host_voids::commit_roof_holes(db, &mut *lk.snaps, id, holes)?;
                    }
                }
                (ru[k], stands[k]) = (Some(id), Some(id));
                lk.done("roof", k, id)?;
                // roofs with extras note theirs in `stated_part`
                let guid = lk.elems.get(&("roof", k)).map(|e| e.0).filter(|g| !g.is_empty() && !extras.contains_key(&k));
                let cut: Option<String> = db.query_row(OPENINGS_NOW, [id], |r| r.get(0))?;
                if let (Some(guid), Some(cut)) = (guid, cut) {
                    lk.merge.base_only(guid, "roof", id, ddc_model::source::OPENINGS_HERE, serde_json::Value::String(cut));
                }
            }
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpRoofSkipped", &[("why", &e.to_string())])),
        }
    }
    let mut comp_ids: Vec<i64> = Vec::with_capacity(pl.comps.len());
    // by plan index: whether an earlier import brought the component, and the id its base is kept under
    let mut comp_known: Vec<(bool, i64)> = Vec::with_capacity(pl.comps.len());
    for (k, c) in pl.comps.iter().enumerate() {
        let fam = ddc_model::family_into(db, &c.def)?;
        let cty = ddc_model::type_into(db, fam, &c.type_name, &c.type_vals)?;
        let (wall, slab, roof) = match c.host {
            PCompHost::Wall(w) => (Some(wl[w]), None, None),
            PCompHost::Slab(s) => (None, Some(sl[s]), None),
            PCompHost::Roof(r) => (None, None, stands[r]),
            PCompHost::None => (None, None, None),
        };
        // a host that did not come along leaves the element where it stood, as it lay
        let free = wall.or(slab).or(roof).is_none();
        let ([x, y, z, r], m) = if free { c.world } else { c.local };
        let tilt = c.tilt[free as usize].map(|q| q.map(|v| v.to_string()).join(" "));
        let plumb = roof.and(c.plumb).map(|p| p as i64);
        let found = lk.existing("comp", k)?;
        let (known, gone) = (lk.pending.is_some() || lk.dead.is_some(), lk.dead.as_ref().map(|d| d.2));
        let id = match found {
            Some(id) => {
                exec(
                    db,
                    "UPDATE comp SET level=?2,ctype=?3,x=?4,y=?5,z=?6,rotation=?7,mirror=?8,host_wall=?9,\
                     host_slab=?10,vals=?11,host_roof=?12,host_plumb=?13,tilt=COALESCE(?14, tilt) WHERE id=?1",
                    params![id, lv[c.level], cty, x, y, z, r, m as i64, wall, slab, c.vals, roof, plumb, tilt],
                )?;
                id
            }
            None => {
                exec(
                    db,
                    "INSERT INTO comp(level,ctype,x,y,z,rotation,mirror,host_wall,host_slab,vals,host_roof,host_plumb,tilt) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                    params![lv[c.level], cty, x, y, z, r, m as i64, wall, slab, c.vals, roof, plumb, tilt],
                )?;
                db.last_insert_rowid()
            }
        };
        let host = wall.map(|w| ("wall", "host_wall", w)).or(slab.map(|s| ("slab", "host_slab", s)));
        let host = host.or(roof.map(|r| ("roof", "host_roof", r)));
        lk.done_on_host("comp", k, id, host)?;
        comp_ids.push(id);
        let at = gone.filter(|_| lk.zombies.contains(&("comp", id))).unwrap_or(id);
        comp_known.push((known, at));
        const FILLS: &str = "~fills";
        let said = c.fills.and_then(|o| lk.guid("opening", o)).unwrap_or_default();
        let guid = lk.guid("comp", k);
        let anew = match guid {
            Some(g) => lk.said_anew(g, FILLS, said, known)?,
            None => Some(true),
        };
        if let Some(opening) = c.fills.and_then(|o| opening_ids.get(&o)) {
            let other: bool = one(
                db,
                "SELECT EXISTS(SELECT 1 FROM opening_comp WHERE (opening=?1 AND comp<>?2) OR (comp=?2 AND opening<>?1))",
                params![opening, id],
                |r| r.get(0),
            )?;
            // with no note of the last import, what is filled here stays; a row brought back links again
            if anew.unwrap_or(!other && !lk.zombies.contains(&("comp", id))) {
                lk.snaps.save_over(db, "opening_comp", "opening", *opening)?;
                lk.snaps.save(db, "opening_comp", "comp", id)?;
                exec(db, "INSERT OR REPLACE INTO opening_comp(opening, comp) VALUES (?1,?2)", params![opening, id])?;
            }
        }
        if let Some(g) = guid {
            lk.merge.base_only(g, "comp", at, FILLS, serde_json::Value::String(said.into()));
        }
    }
    // a changed hand or side turns the family the file left standing, as a flip does; a family
    // the file moved itself is as the file says
    for (opening, was) in stood {
        let Some(now) = stand(db, opening)? else { continue };
        let turned = (now.rotation - was.rotation).rem_euclid(std::f64::consts::TAU);
        let same = now.mirror == was.mirror && turned.min(std::f64::consts::TAU - turned) < 1e-6;
        if same && (now.side, now.hinge) != (was.side, was.hinge) {
            lk.snaps.save(db, "comp", "id", now.comp)?;
            ddc_model::turn_fill(db, now.comp, now.hinge != was.hinge, now.side != was.side)?;
        }
    }
    let mut systems: HashMap<&str, i64> = HashMap::new();
    for (k, m) in pl.meps.iter().enumerate() {
        // a run linked by a previous import is rewritten in place, in its system by name
        let prior = lk.existing("mep_run", k)?;
        let sys = match systems.get(m.system.as_str()) {
            Some(&s) => s,
            None => {
                let same: Option<i64> = match prior {
                    Some(_) => db
                        .query_row(
                            "SELECT id FROM mep_system WHERE name=?1 AND kind=?2",
                            params![m.system, m.kind.name()],
                            |r| r.get(0),
                        )
                        .optional()?,
                    None => None,
                };
                let s = match same {
                    Some(s) => s,
                    None => lk.add_system(&m.system, m.kind)?,
                };
                lk.link_system(&m.system_guid, s)?;
                systems.insert(&m.system, s);
                s
            }
        };
        let mut spec = m.spec.clone();
        spec.system = sys;
        spec.level = lv[m.level];
        let id = match prior {
            Some(id) => {
                ddc_model::replace_mep_run(db, id, &spec)?;
                id
            }
            None => ddc_model::insert_mep_run(db, &spec)?,
        };
        lk.done("mep_run", k, id)?;
    }
    if !pl.mep_links.is_empty() {
        // what the file says of each port, and the row as it is here where the file says nothing new
        let mut kept = vec![];
        for p in mep_links::stated_ports(pl) {
            let Some(g) = lk.guid("comp", p.comp) else { continue };
            let (known, at) = comp_known[p.comp];
            let id = comp_ids[p.comp];
            let here: Option<(Option<i64>, Option<f64>)> = mep_links::port_here(db, id, p.connector)?;
            let flow = p.flow.map(|f| f.to_string()).unwrap_or_default();
            let mut keep = [false; 2];
            for (i, (field, said)) in [("system", p.system), ("flow", flow.as_str())].into_iter().enumerate() {
                let field = format!("~{field}:{}", p.connector);
                // with no note of the last import, a port stored here stays
                keep[i] = !lk.said_anew(g, &field, said, known)?.unwrap_or(here.is_none());
                lk.merge.base_only(g, "comp", at, &field, serde_json::Value::String(said.into()));
            }
            if keep.contains(&true) {
                kept.push((id, p.connector, keep, here));
            }
        }
        let mut sink = StoredPorts::new(&mut *lk.snaps);
        mep_links::apply(
            pl,
            &comp_ids,
            &systems,
            db,
            &mut sink,
            &mut lk.sync.warnings,
        );
        for (comp, connector, keep, here) in kept {
            mep_links::keep_port(db, comp, connector, keep, here)?;
        }
    }
    for p in &pl.mep_ports {
        let Some(g) = lk.guid("comp", p.comp) else { continue };
        let ((known, at), id) = (comp_known[p.comp], comp_ids[p.comp]);
        if lk.zombies.contains(&("comp", id)) {
            continue;
        }
        let here = mep_links::port_here(db, id, &p.connector)?;
        let flow = p.flow.map(|f| f.to_string()).unwrap_or_default();
        let mut take = [false; 2];
        for (i, (field, said)) in [("system", p.system.as_str()), ("flow", flow.as_str())].into_iter().enumerate() {
            let field = format!("~{field}:{}", p.connector);
            let anew = lk.said_anew(g, &field, said, known)?;
            // with no note of the last import, a port stored here stays
            take[i] = anew.unwrap_or(here.is_none());
            // a port the file never said anything of needs no note
            if !said.is_empty() || (known && anew.is_some()) {
                lk.merge.base_only(g, "comp", at, &field, serde_json::Value::String(said.into()));
            }
        }
        let (was_system, was_flow) = here.unwrap_or_default();
        let system = match systems.get(p.system.as_str()) {
            _ if !take[0] => was_system,
            _ if p.system.is_empty() => None,
            Some(&s) => Some(s),
            None => {
                let s = lk.port_system(p)?;
                match s {
                    Some(s) => {
                        systems.insert(&p.system, s);
                    }
                    None => lk.sync.warnings.push(crate::words::said(
                        "io.w.ifcImpConnectorNoSystem",
                        &[("connector", &p.connector), ("name", &p.system)],
                    )),
                }
                s
            }
        };
        let flow = if take[1] { p.flow } else { was_flow };
        if (system, flow) != (was_system, was_flow) {
            mep_links::put_port(db, &mut *lk.snaps, (id, p.connector.as_str()), system, flow)?;
        }
    }

    let dead: HashSet<i64> = lk.zombies.iter().filter(|z| z.0 == "comp").map(|z| z.1).collect();
    let unnumbered: HashSet<usize> = pl.circuits.iter().filter(|c| c.number == 0).map(|c| c.panel).collect();
    let mut noted: HashMap<usize, BTreeSet<u32>> = HashMap::new();
    for k in unnumbered {
        let mut ways: BTreeSet<u32> = db
            .prepare_cached("SELECT number FROM elec_circuit WHERE panel=?1")?
            .query_map([comp_ids[k]], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if let Some(g) = lk.guid("comp", k) {
            let note = lk.merge.base_value(db, g, ddc_model::source::CIRCUITS_HERE)?;
            ways.extend(note.iter().filter_map(|n| n.as_object()).flat_map(|m| m.keys()).filter_map(|n| n.parse::<u32>().ok()));
        }
        noted.insert(k, ways);
    }
    let mut ways = circuits::ways(pl, &comp_ids, &systems, &dead, |k| noted.get(&k), db, &mut lk.sync.warnings)?;
    let fresh: HashSet<i64> = comp_known.iter().zip(&comp_ids).filter(|(c, id)| !c.0 || dead.contains(*id)).map(|(_, id)| *id).collect();
    let mut merged = ddc_model::source::CircuitMerge::new(db, pl.circuits.is_empty(), &fresh)?;
    for (k, (_, at)) in comp_known.iter().enumerate() {
        let Some(g) = lk.guid("comp", k) else { continue };
        let file = ways.remove(&k).unwrap_or_default();
        if dead.contains(&comp_ids[k]) {
            let note = file.iter().map(|(n, s)| (n.to_string(), ddc_model::source::circuit_note(s))).collect();
            lk.merge.base_only(g, "comp", *at, ddc_model::source::CIRCUITS_HERE, serde_json::Value::Object(note));
            continue;
        }
        merged.panel(&mut lk.merge, db, &mut *lk.snaps, (g, comp_ids[k]), file)?;
    }
    merged.write(db, &mut *lk.snaps)?;

    crate::ifc::laps::mark("c_slabs_comps");
    // members
    let mut mtypes: HashMap<(String, String, String), i64> = HashMap::new();
    for (k, m) in pl.members.iter().enumerate() {
        let shape = m.shape.text();
        let key = (m.type_name.clone(), shape.clone(), m.material.clone());
        let mt = match mtypes.get(&key) {
            Some(&t) => t,
            None => {
                let same: Option<i64> = db
                    .query_row(
                        "SELECT id FROM member_type WHERE name=?1 AND shape=?2 AND material=?3",
                        params![key.0, key.1, key.2],
                        |r| r.get(0),
                    )
                    .optional()?;
                let t = match same {
                    Some(t) => t,
                    None => {
                        let n = unique(db, "member_type", &m.type_name)?;
                        exec(
                            db,
                            "INSERT INTO member_type(name, shape, material) VALUES (?1,?2,?3)",
                            params![n, shape, m.material],
                        )?;
                        db.last_insert_rowid()
                    }
                };
                mtypes.insert(key, t);
                t
            }
        };
        let elev: f64 = one(
            db,
            "SELECT elevation FROM level WHERE id=?1",
            [lv[m.level]],
            |r| r.get(0),
        )?;
        let kind = m.table();
        let ex = lk.existing(kind, k)?;
        let id = match &m.exact {
            Some(MemberExact::Column(sp, top)) => {
                let mut s = sp.clone();
                s.level = lv[m.level];
                s.member_type = mt;
                s.top_level = top.map(|i| lv[i]);
                ddc_model::put_column(db, &s, ex)
            }
            Some(MemberExact::Beam(sp)) => {
                let mut s = sp.clone();
                s.level = lv[m.level];
                s.member_type = mt;
                ddc_model::put_beam(db, &s, ex)
            }
            Some(MemberExact::Brace(sp)) => {
                let s = ddc_model::BraceSpec { level: lv[m.level], member_type: mt, ..sp.clone() };
                ddc_model::put_brace(db, &s, ex)
            }
            None if m.column => {
                let vertical = (m.a[0] - m.b[0]).abs() < 1e-9 && (m.a[1] - m.b[1]).abs() < 1e-9;
                let s = ddc_model::ColumnSpec {
                    level: lv[m.level],
                    top_level: None,
                    member_type: mt,
                    structural: true,
                    at: (m.a[0], m.a[1]),
                    base_offset: m.a[2] - elev,
                    top_offset: m.b[2] - elev,
                    rotation: m.rotation,
                    top_at: (!vertical).then_some((m.b[0], m.b[1])),
                };
                ddc_model::put_column(db, &s, ex)
            }
            None => {
                let s = ddc_model::BeamSpec {
                    top_level: None,
                    level: lv[m.level],
                    member_type: mt,
                    a: (m.a[0], m.a[1], m.a[2] - elev),
                    b: (m.b[0], m.b[1], m.b[2] - elev),
                    bulge: 0.0,
                    yjust: ddc_model::Just::Center,
                    zjust: ddc_model::Just::Center,
                    rotation: m.rotation,
                    start_ext: 0.0,
                    end_ext: 0.0,
                    join_start: ddc_model::BeamJoin::None,
                    join_end: ddc_model::BeamJoin::None,
                };
                ddc_model::put_beam(db, &s, ex)
            }
        };
        // a member the model rejects is skipped, not fatal
        match id {
            Ok(id) => lk.done(kind, k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpSkipped", &[("kind", kind), ("why", &e.to_string())])),
        }
    }
    crate::ifc::laps::mark("c_members");
    // after all roofs: a join names another of them
    for (k, x) in &pl.roof_extras {
        let Some(id) = ru[*k] else { continue };
        let guid = lk.elems.get(&("roof", *k)).map_or("", |e| e.0);
        // deleted here: nothing of it is written
        if lk.zombies.contains(&("roof", id)) {
            continue;
        }
        let pinned = lk.merge.blocked_by_pin(db, "roof", id)?;
        let mut join = x.join.as_deref().and_then(|g| by_source.get(g)).and_then(|at| ru[*at]);
        // a target kept as edited here, or not rewritten, still stands under its old row
        if join.is_none() {
            if let Some((_, row)) = x.join.as_ref().and_then(|g| lk.linked.get(g)).filter(|l| l.0 == "roof") {
                join = db.query_row("SELECT id FROM roof WHERE id=?1", [row], |r| r.get(0)).optional()?;
            }
        }
        // a target that stays deleted here goes with `bury`: nothing may name its row
        let found = join.is_some();
        let join = join.filter(|t| !lk.zombies.contains(&("roof", *t)));
        // the join was last lost to the very target stated now: it is here again (deleted here and
        // taken back). A target merely new in the file is `stated_part`'s work.
        let was_lost = x.join.is_some()
            && lk.merge.base_value(db, guid, "~join.lost")?.as_ref().and_then(|v| v.as_str()) == x.join.as_deref();
        // removed by hand: not joined again, and no loss to tell of
        let off = lk.merge.base_value(db, guid, "~join.off")?.as_ref().and_then(|v| v.as_str()) == Some("1");
        lk.merge.base_only(guid, "roof", id, "~join.off", serde_json::Value::String(if off { "1" } else { "" }.into()));
        if !pinned {
            // warned once: the base notes the target the join was last lost to
            let lost = x.join.as_deref().filter(|_| join.is_none()).unwrap_or_default();
            if !lost.is_empty() && !was_lost && !off {
                lk.sync.warnings.push(format!("'{guid}': the roof it is joined to was not written, the join is lost"));
            }
            lk.merge.base_only(guid, "roof", id, "~join.lost", serde_json::Value::String(lost.into()));
        }
        let was = lk.merge.base_value(db, guid, "~ext.here")?;
        let holes: Vec<_> = pl.roof_holes.iter().filter(|h| h.0 == *k).map(|h| (&h.1, h.2)).collect();
        lk.stated_part(
            guid,
            id,
            "~openings",
            format!("{:?}", x.openings),
            pinned,
            OPENINGS_NOW,
            |db, snaps| super::host_voids::commit_roof_holes(db, snaps, id, holes.into_iter()),
        )?;
        lk.stated_part(
            guid,
            id,
            "~ext",
            // a join that could not be written is taken up again when its target comes back
            format!("{:?} {:?} {found}", x.arcs, x.join),
            pinned,
            EXT_HERE,
            |db, snaps| super::host_voids::commit_roof_ext(db, snaps, id, x, join.filter(|_| !off)),
        )?;
        if let Some(target) = join.filter(|_| was_lost && !off && !pinned) {
            lk.join_again(guid, id, x, target, was)?;
        }
        lk.stated_part(
            guid,
            id,
            "~lanterns",
            format!("{:?}", x.skylights),
            pinned,
            "SELECT group_concat(v, ';') FROM (SELECT x || ' ' || y || ' ' || width || ' ' || length || ' ' || curb AS v \
             FROM skylight WHERE roof=?1 ORDER BY v)",
            |db, snaps| super::host_voids::commit_roof_lanterns(db, snaps, id, x),
        )?;
    }
    for (k, c) in pl.ceilings.iter().enumerate() {
        let s = ddc_model::CeilingSpec {
            level: lv[c.level],
            slab_type: sty[c.ceiling_type],
            height: c.height,
            outer: c.outer.clone(),
            holes: c.holes.clone(),
        };
        let ex = lk.existing("ceiling", k)?;
        match ddc_model::put_ceiling(db, &s, ex) {
            Ok(id) => lk.done("ceiling", k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpCeilingSkipped", &[("why", &e.to_string())])),
        }
    }
    for (k, p) in pl.footings.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        let ex = lk.existing("iso_footing", k)?;
        match put_footing(db, &s, ex) {
            Ok(id) => lk.done("iso_footing", k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpFootingSkipped", &[("why", &e.to_string())])),
        }
    }
    for (k, p) in pl.strip_footings.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        let ex = lk.existing("strip_footing", k)?;
        match put_strip(db, &s, ex) {
            Ok(id) => lk.done("strip_footing", k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpStripFootingSkipped", &[("why", &e.to_string())])),
        }
    }
    let mut stair_ids: Vec<Option<i64>> = vec![None; pl.stairs.len()];
    for (k, p) in pl.stairs.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        s.top_level = lv[p.top.unwrap_or(p.level)];
        let ex = lk.existing("stair", k)?;
        match ddc_model::put_stair(db, &s, ex) {
            Ok(id) => {
                stair_ids[k] = Some(id);
                lk.done("stair", k, id)?
            }
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpStairSkipped", &[("why", &e.to_string())])),
        }
    }
    let mut on_edge = vec![];
    for (k, p) in pl.railings.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        if let Some((ix, side)) = p.host {
            let Some(stair) = stair_ids.get(ix).copied().flatten() else {
                lk.sync
                    .warnings
                    .push(crate::words::said("io.w.ifcImpRailingNoStair", &[]));
                continue;
            };
            s.host = ddc_model::RailingHost::Stair { stair, side };
        }
        let ex = lk.existing("railing", k)?;
        let edge = match ex {
            Some(id) => ddc_model::railing_on_edge(db, id)?,
            None => None,
        };
        match ddc_model::put_railing(db, &s, ex) {
            Ok(id) => {
                let moved = edge.is_some() && lk.path_changed_in_file("railing", k, id)?;
                lk.done("railing", k, id)?;
                on_edge.extend(edge.map(|e| (k, id, e, moved)));
            }
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpRailingSkipped", &[("why", &e.to_string())])),
        }
    }
    for (k, p) in pl.ramps.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        s.top_level = p.top.map(|i| lv[i]);
        let ex = lk.existing("ramp", k)?;
        match ddc_model::put_ramp(db, &s, ex) {
            Ok(id) => lk.done("ramp", k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpRampSkipped", &[("why", &e.to_string())])),
        }
    }
    // every host is written now: the edge is compared as the file leaves it
    for (k, id, edge, moved) in on_edge {
        let what = match ddc_model::put_back_on_edge(db, id, &edge)? {
            Some(true) if moved => "the file moves this railing, it stays on the edge it was put on here",
            Some(_) => continue,
            None => "the file moves this railing, it no longer follows the edge it was put on here",
        };
        let guid = lk.guid("railing", k).unwrap_or_default();
        lk.sync.warnings.push(format!("'{guid}': {what}"));
    }
    for (k, p) in pl.solids.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        let ex = lk.existing("solid", k)?;
        match ddc_model::put_solid(db, &s, ex) {
            Ok(id) => lk.done("solid", k, id)?,
            Err(e) => lk.sync.warnings.push(crate::words::said("io.w.ifcImpSolidSkipped", &[("why", &e.to_string())])),
        }
    }
    for (k, p) in pl.masses.iter().enumerate() {
        let mut s = p.spec.clone();
        s.level = lv[p.level];
        if let Some((t, id)) = lk.kept("mass", k)? {
            lk.done_kept("mass", k, (&t, id))?;
            continue;
        }
        let ex = lk.existing("mass", k)?;
        if ex.is_none() && !lk.swap("mass", k, "mesh")? {
            continue;
        }
        lk.snaps.watermark(db, "mass")?;
        match ddc_model::put_mass(db, &s, ex) {
            Ok(id) => lk.done("mass", k, id)?,
            Err(e) => lk.sync.warnings.push(format!("mass skipped: {e}")),
        }
    }
    crate::ifc::laps::mark("c_roofs_solids");
    let mut materials: HashSet<&str> = HashSet::new();
    for (k, m) in pl.meshes.iter().enumerate() {
        // converted or merged by the user: refresh data, never re-insert the mesh
        if let Some((t, id)) = lk.kept("mesh", k)? {
            lk.done_kept("mesh", k, (&t, id))?;
            continue;
        }
        // spooled geometry is read one mesh at a time: only this row's bytes are in memory
        let (pb, ib) = match (m.spooled, pl.spool.as_deref()) {
            (Some(i), Some(sp)) => sp
                .read(i)
                .map_err(|e| Error::Invalid(format!("mesh spool: {e}")))?,
            (Some(i), None) => return Err(Error::Invalid(format!("mesh {i}: spool missing"))),
            (None, _) => {
                let mut pb = Vec::with_capacity(m.positions.len() * 24);
                for p in &m.positions {
                    for c in p {
                        pb.extend_from_slice(&c.to_le_bytes());
                    }
                }
                (pb, m.indices.iter().flat_map(|i| i.to_le_bytes()).collect())
            }
        };
        if lk.change_kind("mesh", k)? {
            continue;
        }
        let id = match lk.existing("mesh", k)? {
            Some(id) => {
                exec(
                    db,
                    "UPDATE mesh SET level=?2,category=?3,name=?4,positions=?5,indices=?6 WHERE id=?1",
                    params![id, lv[m.level], m.category, m.name, pb, ib],
                )?;
                id
            }
            None if !lk.swap("mesh", k, "mass")? => continue,
            None => {
                exec(
                    db,
                    "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,?2,?3,?4,?5)",
                    params![lv[m.level], m.category, m.name, pb, ib],
                )?;
                db.last_insert_rowid()
            }
        };
        lk.done("mesh", k, id)?;
        if let Some(mat) = m.material.as_deref() {
            mesh_material(db, &mut *lk.snaps, &mut materials, id, mat)?;
        }
    }
    // after the roofs and meshes: either may take the place of the other
    for (i, t) in &pl.wall_tops {
        let Some(guid) = &t.roof else { continue };
        let at = by_source.get(guid.as_str()).copied();
        // a pinned roof stays also when the file brings something else in its place
        let kept = was_roof.get(guid).filter(|_| lk.seen.contains(guid)).copied();
        let roof = match (at.and_then(|k| ru[k]), kept) {
            (None, Some(id)) => db.query_row("SELECT id FROM roof WHERE id=?1", [id], |r| r.get(0)).optional()?,
            (roof, _) => roof,
        };
        // a roof that stays deleted here is dropped at the end of the import
        let roof = roof.filter(|id| !lk.zombies.contains(&("roof", *id)));
        // a top changed here since the last import keeps what it is attached to
        let top = t.top.as_deref().map(ddc_model::top_profile_text);
        exec(
            db,
            "UPDATE wall SET top_roof=?2, top_auto=CASE WHEN ?2 IS NULL THEN 0 ELSE top_auto END \
             WHERE id=?1 AND top_auto=?3 AND top_profile IS ?4",
            params![wl[*i], roof, t.auto, top],
        )?;
        lk.wall_base(*i, wl[*i], "top_roof", ddc_model::source::enc(&roof.map_or(SqlValue::Null, SqlValue::Integer)));
    }
    let ids: Vec<i64> = unlinked.keys().copied().collect();
    for (id, roof) in ddc_model::link_matching_tops(db, &ids)? {
        let Some(&i) = unlinked.get(&id) else { continue };
        lk.wall_base(i, id, "top_roof", ddc_model::source::enc(&roof.map_or(SqlValue::Null, SqlValue::Integer)));
        lk.wall_base(i, id, "top_auto", ddc_model::source::enc(&SqlValue::Integer(1)));
    }
    // the base of a kept link ends with its roof; the link itself goes when the roof is deleted
    let gone: HashSet<i64> = was_roof.iter().filter(|(g, _)| !lk.seen.contains(*g)).map(|r| *r.1).collect();
    for (i, before) in silent {
        let Some(roof) = before else { continue };
        let now: Option<i64> = one(db, "SELECT top_roof FROM wall WHERE id=?1", [wl[i]], |r| r.get(0))?;
        if now.is_none() || gone.contains(&roof) {
            lk.wall_base(i, wl[i], "top_roof", ddc_model::source::enc(&SqlValue::Null));
            lk.wall_base(i, wl[i], "top_auto", ddc_model::source::enc(&SqlValue::Integer(0)));
        }
    }
    crate::ifc::laps::mark("c_meshes");
    if !pl.project_props.is_empty() {
        lk.snaps.save(db, "prop", "ref", 0)?;
        exec(db, "DELETE FROM prop WHERE kind='project' AND ref=0", [])?;
        write_props(db, &mut *lk.snaps, "project", 0, &pl.project_props)?;
        lk.sync.properties += pl.project_props.len();
    }
    close_rooms(db, pl, &lv, &mut lk.sync.warnings)?;
    lk.bury()?;
    if lk.phases_kept > 0 {
        lk.sync.warnings.push(crate::words::said("io.w.ifcImpPhasesKept", &[("n", &lk.phases_kept.to_string())]));
    }
    if !lk.types_kept.is_empty() {
        let (n, some) = (lk.types_kept.len(), lk.types_kept.iter().take(5).cloned().collect::<Vec<_>>().join(", "));
        lk.sync.warnings.push(crate::words::said("io.w.ifcImpKeptHere", &[("n", &n.to_string()), ("list", &some)]));
    }
    if !unmatched.is_empty() {
        lk.sync.warnings.push(added_again(db, &lk.source, &unmatched, kept)?);
    }
    if !straight.is_empty() {
        let (n, list) = (straight.len().to_string(), straight.iter().take(20).map(i64::to_string).collect::<Vec<_>>().join(", "));
        lk.sync.warnings.push(crate::words::said("io.w.ifcImpKeptStraight", &[("n", &n), ("list", &list)]));
    }
    super::loads::commit(db, &mut *lk.snaps, &lk.source, &pl.loads, &mut lk.sync.warnings)?;
    super::cuts::commit(db, &mut *lk.snaps, &lk.source, pl, &lk.elems, &last_cuts, &mut lk.sync.warnings)?;
    lk.sync.missing = lk.linked.keys().filter(|g| !lk.seen.contains(*g)).count();
    lk.sync.removed = isrc::finish(db, &mut *lk.snaps, &mut lk.merge, &lk.seen, pl)?;
    lk.sync.added = lk.merge.stats.added;
    lk.sync.kept_local = lk.merge.stats.kept_local;
    lk.sync.conflicts = lk.merge.stats.conflicts;
    lk.sync.locked = std::mem::take(&mut lk.merge.stats.locked);
    crate::ifc::laps::mark("c_finish");
    exec(db, "DROP INDEX IF EXISTS import_prop_ref", [])?;
    Ok(lk.sync)
}

/// Writes (or rewrites row `id` of) a footing without a host column; same row layout and checks
/// as the model's own insert.
fn put_footing(db: &Connection, s: &ddc_model::FootingSpec, id: Option<i64>) -> Result<i64, Error> {
    ddc_geom::footing::Isolated {
        round: s.round,
        steps: s.steps.clone(),
        center: ddc_geom::v2(s.at.0, s.at.1),
        rotation: s.rotation,
        top: s.top_offset,
    }
    .check()
    .map_err(Error::Invalid)?;
    let steps = s
        .steps
        .iter()
        .map(|t| format!("{} {} {}", t.w, t.l, t.h))
        .collect::<Vec<_>>()
        .join(";");
    exec(
        db,
        "INSERT OR REPLACE INTO iso_footing(id,level,col,x,y,ex,ey,rotation,round,steps,top_offset,\
         material,frot,ftop,etype) VALUES (?1,?2,NULL,?3,?4,0,0,?5,?6,?7,?8,?9,?5,?8,\
         (SELECT etype FROM iso_footing WHERE id=?1))",
        params![
            id,
            s.level,
            s.at.0,
            s.at.1,
            s.rotation,
            s.round as i64,
            steps,
            s.top_offset,
            s.material
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// Writes (or rewrites row `id` of) a straight strip footing without a host wall.
fn put_strip(
    db: &Connection,
    s: &ddc_model::StripFootingSpec,
    id: Option<i64>,
) -> Result<i64, Error> {
    let v = [s.a.0, s.a.1, s.b.0, s.b.1, s.width, s.depth, s.top_offset];
    let len = (s.b.0 - s.a.0).hypot(s.b.1 - s.a.1);
    if !v.iter().all(|x| x.is_finite()) || s.width <= 0.0 || s.depth <= 0.0 || len < 1e-6 {
        return Err(Error::Invalid(
            "strip footing: width, depth and length must be positive".into(),
        ));
    }
    exec(
        db,
        "INSERT OR REPLACE INTO strip_footing(id,level,wall,ax,ay,bx,by,bulge,width,depth,ecc,\
         top_offset,material,ftop,etype) VALUES (?1,?2,NULL,?3,?4,?5,?6,0,?7,?8,0,?9,?10,?9,\
         (SELECT etype FROM strip_footing WHERE id=?1))",
        params![
            id,
            s.level,
            s.a.0,
            s.a.1,
            s.b.0,
            s.b.1,
            s.width,
            s.depth,
            s.top_offset,
            s.material
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// Rooms the walls leave open get separators along the space outline where no wall stands;
/// a room still open is reported (its area stays 0).
fn close_rooms(
    db: &Connection,
    pl: &Plan,
    lv: &[i64],
    warnings: &mut Vec<String>,
) -> Result<(), Error> {
    let mut by_level: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (k, r) in pl.rooms.iter().enumerate() {
        if r.ring.len() >= 3 {
            by_level.entry(r.level).or_default().push(k);
        }
    }
    let query = |ks: &[usize]| -> Vec<((f64, f64), Vec<(f64, f64)>)> {
        ks.iter()
            .map(|&k| (pl.rooms[k].point, pl.rooms[k].ring.clone()))
            .collect()
    };
    let label = |k: usize| {
        let r = &pl.rooms[k];
        crate::words::said("io.w.ifcImpRoomName", &[("number", &r.number.to_string()), ("name", &r.name.to_string())])
    };
    let mut closed = 0;
    for (level, ks) in by_level {
        let Ok(closers) = ddc_model::room_closers(db, lv[level], &query(&ks)) else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut added = vec![];
        for (&k, c) in ks.iter().zip(closers) {
            let Some(segs) = c else { continue };
            if segs.is_empty() {
                warnings.push(crate::words::said("io.w.ifcImpRoomOpenOnWalls", &[("room", &label(k))]));
                continue;
            }
            for (a, b) in segs {
                let key = |p: (f64, f64)| ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
                let (ka, kb) = (key(a), key(b));
                if !seen.insert((ka.min(kb), ka.max(kb))) {
                    continue;
                }
                exec(
                    db,
                    "INSERT INTO room_sep(level,ax,ay,bx,by) VALUES (?1,?2,?3,?4,?5)",
                    params![lv[level], a.0, a.1, b.0, b.1],
                )?;
            }
            added.push(k);
        }
        if added.is_empty() {
            continue;
        }
        let Ok(again) = ddc_model::room_closers(db, lv[level], &query(&added)) else {
            continue;
        };
        for (&k, c) in added.iter().zip(again) {
            match c {
                None => closed += 1,
                Some(_) => warnings.push(crate::words::said("io.w.ifcImpRoomOpen", &[("room", &label(k))])),
            }
        }
    }
    if closed > 0 {
        warnings.push(crate::words::said("io.w.ifcImpRoomsClosed", &[("n", &closed.to_string())]));
    }
    Ok(())
}

/// Zones of the file and the rooms in them. A room moved here while the file says what it said
/// at the last import stays where it is; moved on both sides, it is a conflict.
fn zones(db: &Connection, lk: &mut Linker, pl: &Plan, room_ids: &[i64]) -> Result<(), Error> {
    if !pl.zones.is_empty() {
        lk.snaps.watermark(db, "zone")?;
    }
    // zones sharing one id (a placeholder) stay apart: the repeats are linked as `id~n`
    let mut used: HashMap<&str, usize> = HashMap::new();
    let mut links: Vec<String> = Vec::with_capacity(pl.zones.len());
    let mut rows: Vec<Option<i64>> = Vec::with_capacity(pl.zones.len());
    let mut zone_of: HashMap<usize, usize> = HashMap::new();
    for (n, z) in pl.zones.iter().enumerate() {
        zone_of.extend(z.rooms.iter().map(|r| (*r, n)));
        let again = used.entry(z.guid.as_str()).or_insert(0);
        let link = match *again {
            _ if z.guid.is_empty() => String::new(),
            0 => z.guid.clone(),
            k => format!("{}~{k}", z.guid),
        };
        *again += 1;
        let was: Option<Option<i64>> = db
            .query_row(
                "SELECT z.id FROM ext_ref e LEFT JOIN zone z ON z.id=e.ref WHERE e.source=?1 AND e.guid=?2 AND e.kind='zone'",
                params![lk.source, link],
                |r| r.get(0),
            )
            .optional()?;
        rows.push(match was {
            Some(Some(id)) => {
                let here: String = db.query_row("SELECT name FROM zone WHERE id=?1", [id], |r| r.get(0))?;
                let was = lk.merge.base_value(db, &link, "name")?;
                let shown = [was.clone().unwrap_or_default(), here.into(), z.name.clone().into()];
                let [_, mine, theirs] = &shown;
                let at = (link.as_str(), "zone", id);
                let d = lk.merge.noted(db, &mut *lk.snaps, at, "name", was.as_ref(), mine, theirs, [&shown[0], mine, theirs])?;
                if d == ddc_model::source::Decision::Take {
                    lk.snaps.save(db, "zone", "id", id)?;
                    db.execute("UPDATE zone SET name=?2 WHERE id=?1", params![id, z.name])?;
                }
                Some(id)
            }
            // deleted here: made again only for a room the file puts into it
            Some(None) => None,
            // a zone without rooms is only known to be in the file
            None if z.rooms.is_empty() => None,
            None => Some(insert_zone(db, &z.name)?),
        });
        links.push(link);
    }
    for (k, &id) in room_ids.iter().enumerate() {
        if lk.zombies.contains(&("room", id)) {
            continue;
        }
        let at = zone_of.get(&k).copied();
        let theirs = at.map_or("", |n| links[n].as_str());
        let guid = lk.guid("room", k);
        let (mine, name) = ddc_model::source::zone_here(db, &lk.source, id)?;
        let base = match guid {
            Some(g) => lk.merge.base_value(db, g, ddc_model::source::ZONE_HERE)?.and_then(|b| b.as_str().map(String::from)),
            None => None,
        };
        let in_file = |link: &str| links.iter().any(|l| l == link);
        let mut note = theirs.to_string();
        let take = match (guid, at) {
            // a zone that nothing links is a new one with every import
            (_, Some(_)) if theirs.is_empty() => true,
            // its zone is not in the file: the zone stays, and so does the room
            (_, None) if !in_file(base.as_ref().unwrap_or(&mine)) && base.as_deref() != Some("") => {
                note = base.unwrap_or_default();
                false
            }
            (Some(g), _) => {
                let named = |link: &str| match links.iter().position(|l| l == link) {
                    Some(n) => pl.zones[n].name.clone(),
                    None => String::new(),
                };
                let side = |link: &str, name: &str| serde_json::json!({ "zone": link, "name": name });
                let was = base.as_deref().unwrap_or("");
                let shown = [side(was, &named(was)), side(&mine, &name), side(theirs, &named(theirs))];
                let d = lk.merge.noted(
                    db,
                    &mut *lk.snaps,
                    (g, "room", id),
                    ddc_model::source::ZONE_HERE,
                    base.clone().map(serde_json::Value::String).as_ref(),
                    &serde_json::Value::String(mine.clone()),
                    &serde_json::Value::String(theirs.to_string()),
                    [&shown[0], &shown[1], &shown[2]],
                )?;
                d == ddc_model::source::Decision::Take && mine != theirs
            }
            (None, _) => mine != theirs,
        };
        if take {
            lk.snaps.save_over(db, "zone_room", "room", id)?;
            db.execute("DELETE FROM zone_room WHERE room=?1", [id])?;
            if let Some(n) = at {
                let zone = match rows[n] {
                    Some(zone) => zone,
                    None => insert_zone(db, &pl.zones[n].name)?,
                };
                rows[n] = Some(zone);
                db.execute("INSERT INTO zone_room(room,zone) VALUES (?1,?2)", params![id, zone])?;
            }
        }
        if let Some(g) = guid {
            lk.merge.base_only(g, "room", id, ddc_model::source::ZONE_HERE, serde_json::Value::String(note));
        }
    }
    // linked under any id: without the link a re-import makes a second zone
    for ((link, row), z) in links.iter().zip(rows).zip(&pl.zones).filter(|l| !l.0 .0.is_empty()) {
        // an element of the file with the same id keeps its own base
        let alone = lk.seen.insert(link.clone());
        if let Some(id) = row {
            if alone {
                lk.merge.base_only(link, "zone", id, "name", z.name.clone().into());
            }
            lk.save_link(link)?;
            db.execute(
                "INSERT OR REPLACE INTO ext_ref(source,guid,kind,ref) VALUES (?1,?2,'zone',?3)",
                params![lk.source, link, id],
            )?;
        }
    }
    Ok(())
}

fn insert_zone(db: &Connection, name: &str) -> Result<i64, Error> {
    db.execute("INSERT INTO zone(name) VALUES (?1)", [name])?;
    Ok(db.last_insert_rowid())
}

#[cfg(test)]
mod link_key_tests {
    use super::*;

    fn wall(index: usize, id: u32) -> PElem {
        PElem {
            kind: "wall",
            index,
            guid: "g".into(),
            props: vec![],
            parts: vec![],
            mark: Some(Mark { id, named: 1, placed: 2, shape: 3 }),
        }
    }

    #[test]
    fn many_exact_copies_of_one_id_are_keyed_in_linear_time() {
        let elems: Vec<PElem> = (0..20_000).map(|n| wall(n, n as u32 + 1)).collect();
        let start = web_time::Instant::now();
        let (first, ..) = link_keys(&elems, &HashMap::new());
        let linked = first.iter().map(|k| (k.clone(), ("wall".to_string(), 1))).collect();
        let (again, unmatched, _) = link_keys(&elems, &linked);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!(first, again);
        assert!(unmatched.is_empty(), "{unmatched:?}");
        assert_eq!(first.iter().collect::<HashSet<_>>().len(), elems.len());
    }
}

#[cfg(test)]
mod zone_id_tests {
    use crate::ifc::{export_ifc, import_ifc};
    use ddc_model::{LayerSpec, Model, RoomSpec, WallSpec, ZoneSpec};

    #[test]
    fn a_zone_with_an_invalid_global_id_is_not_doubled_by_a_second_import() {
        let mut src = Model::open(":memory:").unwrap();
        let level = src.add_level("L1", 0.0).unwrap();
        let wall_type = src.add_wall_type("W", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        for (i, x) in [0.0, 20.0].into_iter().enumerate() {
            let p = [(x, 0.0), (x + 5.0, 0.0), (x + 5.0, 4.0), (x, 4.0)];
            for k in 0..4 {
                let (a, b) = (p[k], p[(k + 1) % 4]);
                src.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
            }
            let spec = RoomSpec { level, name: "R".into(), number: format!("{i}"), point: (x + 2.0, 2.0), height: 2.7 };
            let room = src.add_room(&spec).unwrap();
            src.add_zone(&ZoneSpec { name: format!("Fire {i}"), rooms: vec![room] }).unwrap();
        }
        let mut text = export_ifc(&src).unwrap();
        let ids: Vec<String> = text.lines().filter(|l| l.contains("=IFCZONE(")).map(|l| l.split('\'').nth(1).unwrap().to_string()).collect();
        assert_eq!(ids.len(), 2);
        for id in ids {
            text = text.replace(&id, "bad-zone");
        }

        let mut m = Model::open(":memory:").unwrap();
        let count = |m: &Model, t: &str| -> i64 { m.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap() };
        import_ifc(&mut m, text.as_bytes()).unwrap();
        assert_eq!((count(&m, "zone"), count(&m, "zone_room")), (2, 2));
        import_ifc(&mut m, text.as_bytes()).unwrap();
        assert_eq!((count(&m, "zone"), count(&m, "zone_room")), (2, 2));
    }
}
