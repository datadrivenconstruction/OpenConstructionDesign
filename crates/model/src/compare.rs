// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Comparison of two file versions: per-table counters (restore dialog), a list of changed
//! elements with their plan location (compare dialog), a content hash.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};

pub use crate::compare_keys::{FieldChange, FieldGroup};
use crate::file::TableDiff;
use crate::merge::tables::{self, q, RefCol, Schema};
use crate::{Error, Model};

/// The list shows no more rows than this (`VersionDiff::total` counts all).
const LIST_CAP: usize = 20_000;

fn path_text(p: &Path) -> Result<&str, Error> {
    p.to_str()
        .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))
}

/// Derived tables: rebuilt from the rest, never counted or compared.
const NOT_COUNTED: [&str; 6] = ["mesh_proto", "mesh_geo", "param_lock", "calc_run", "calc_blob", "value_src"];

/// Rows of each table with an `id` column in the project file `path` (derived and empty tables
/// left out), by table name. Read only.
pub fn table_rows(path: &Path) -> Result<Vec<(String, u64)>, Error> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let names: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    for t in names.into_iter().filter(|t| !NOT_COUNTED.contains(&t.as_str())) {
        let id: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info(?1) WHERE name='id'",
            [&t],
            |r| r.get(0),
        )?;
        if id == 0 {
            continue;
        }
        let n: i64 = db.query_row(&format!("SELECT count(*) FROM {}", q(&t)), [], |r| r.get(0))?;
        if n > 0 {
            out.push((t, n as u64));
        }
    }
    Ok(out)
}

pub(crate) fn table_counts(db: &Connection, snap: &Path) -> Result<Vec<TableDiff>, Error> {
    use rusqlite::{functions::FunctionFlags as F, types::ValueRef};
    // length and digest of a mesh geometry value: the same for a token and the bytes it stands for
    db.create_scalar_function("ddc_mesh_tag", 1, F::SQLITE_UTF8 | F::SQLITE_DETERMINISTIC, |c| {
        Ok(match c.get_raw(0) {
            ValueRef::Blob(b) => {
                let (len, h) = crate::mesh_body::tag(b);
                Some(format!("{len}:{h:016x}"))
            }
            _ => None,
        })
    })?;
    db.execute("ATTACH DATABASE ?1 AS snap", [path_text(snap)?])?;
    let res = (|| -> Result<Vec<TableDiff>, Error> {
        let derived = NOT_COUNTED.map(|t| format!("'{t}'")).join(", ");
        let mut st = db.prepare(&format!(
            "SELECT m.name FROM main.sqlite_master m JOIN snap.sqlite_master s \
             ON s.name=m.name AND s.type='table' WHERE m.type='table' \
             AND m.name NOT LIKE 'sqlite_%' AND m.name NOT IN ({derived}) ORDER BY m.name"
        ))?;
        let names: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        // hashing every body costs time: only when a side holds shared ones
        let shared = crate::mesh_body::any_body(db, "main")? || crate::mesh_body::any_body(db, "snap")?;
        let mut out = vec![];
        for t in names {
            let cols = |schema: &str| -> Result<Vec<String>, Error> {
                let mut c = db.prepare(&format!(
                    "SELECT name FROM pragma_table_info('{t}', '{schema}')"
                ))?;
                let v = c.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
                Ok(v)
            };
            // columns of both files: a snapshot from before a column was added still compares
            let b = cols("snap")?;
            let a: Vec<String> = cols("main")?.into_iter().filter(|c| b.contains(c)).collect();
            if !a.iter().any(|c| c == "id") {
                continue;
            }
            let tagged = shared && t == "mesh";
            if tagged {
                db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS mesh_near(id INTEGER PRIMARY KEY); DELETE FROM temp.mesh_near;")?;
                for (id, _) in crate::mesh_body::near_rows(db, "snap", "main", "t.id")? {
                    db.execute("INSERT INTO temp.mesh_near(id) VALUES (?1)", [id])?;
                }
            }
            let list = a
                .iter()
                .map(|c| match c.as_str() {
                    "positions" | "indices" if tagged => {
                        format!("CASE WHEN id IN (SELECT id FROM temp.mesh_near) THEN NULL ELSE ddc_mesh_tag(\"{c}\") END")
                    }
                    _ => format!("\"{c}\""),
                })
                .collect::<Vec<_>>()
                .join(",");
            let n = |sql: String| -> Result<u64, Error> {
                Ok(db.query_row(&sql, [], |r| r.get::<_, i64>(0))? as u64)
            };
            let added = n(format!(
                "SELECT count(*) FROM snap.\"{t}\" WHERE id NOT IN (SELECT id FROM main.\"{t}\")"
            ))?;
            let removed = n(format!(
                "SELECT count(*) FROM main.\"{t}\" WHERE id NOT IN (SELECT id FROM snap.\"{t}\")"
            ))?;
            let differ = n(format!(
                "SELECT count(*) FROM (SELECT {list} FROM snap.\"{t}\" EXCEPT SELECT {list} FROM main.\"{t}\")"
            ))?;
            let changed = differ.saturating_sub(added);
            if added + removed + changed > 0 {
                out.push(TableDiff {
                    table: t,
                    added,
                    removed,
                    changed,
                });
            }
        }
        Ok(out)
    })();
    let _ = db.execute_batch("DROP TABLE IF EXISTS temp.mesh_near");
    let _ = db.execute("DETACH DATABASE snap", []);
    res
}

/// How an element differs from the other version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    /// Present only in the open model.
    HereOnly,
    /// Present only in the other version.
    ThereOnly,
    /// Present in both, fields differ.
    Differs,
}

/// Element location: plan bounding box and level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub min: [f64; 2],
    pub max: [f64; 2],
    pub level: Option<i64>,
    pub z: f64,
}

/// A single difference.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementDiff {
    pub table: String,
    /// Id in the version it exists in (the other version for `ThereOnly`).
    pub id: i64,
    pub kind: DiffKind,
    /// Element key (generator, script, imported or minted), when it has one.
    pub key: Option<String>,
    /// Id of the paired element in the other version (`Differs` only).
    pub other: Option<i64>,
    /// Differing fields (a `#`-prefixed entry denotes the row group of a part).
    pub fields: Vec<String>,
    /// Old (other version) and new (this one) value of every changed field.
    pub changes: Vec<FieldChange>,
    pub spot: Option<Spot>,
}

/// Result of comparing with another file version.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VersionDiff {
    /// First differences (up to the list limit), by table.
    pub elements: Vec<ElementDiff>,
    /// Total number of differences.
    pub total: usize,
    pub tables: Vec<TableDiff>,
}

fn has(cols: &[String], names: &[&str]) -> bool {
    names.iter().all(|n| cols.iter().any(|c| c == n))
}

fn box_of(pts: impl Iterator<Item = (f64, f64)>) -> Option<([f64; 2], [f64; 2])> {
    let mut b: Option<([f64; 2], [f64; 2])> = None;
    for (x, y) in pts {
        let (lo, hi) = b.get_or_insert(([x, y], [x, y]));
        lo[0] = lo[0].min(x);
        lo[1] = lo[1].min(y);
        hi[0] = hi[0].max(x);
        hi[1] = hi[1].max(y);
    }
    b
}

fn level_of(
    db: &Connection,
    schema: &str,
    t: &tables::Table,
    id: i64,
) -> Result<(Option<i64>, f64), Error> {
    if !has(&t.cols, &["level"]) {
        return Ok((None, 0.0));
    }
    let level: Option<i64> = db
        .query_row(
            &format!("SELECT level FROM {schema}.{} WHERE id=?1", q(&t.name)),
            [id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(l) = level else {
        return Ok((None, 0.0));
    };
    let z: f64 = db
        .query_row(
            &format!("SELECT elevation FROM {schema}.level WHERE id=?1"),
            [l],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0.0);
    Ok((Some(l), z))
}

fn extent(
    db: &Connection,
    s: &Schema,
    schema: &str,
    t: &tables::Table,
    id: i64,
) -> Result<Option<([f64; 2], [f64; 2])>, Error> {
    let tq = q(&t.name);
    if has(&t.cols, &["ax", "ay", "bx", "by"]) {
        let row: Option<(f64, f64, f64, f64)> = db
            .query_row(
                &format!("SELECT ax, ay, bx, \"by\" FROM {schema}.{tq} WHERE id=?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        return Ok(row.and_then(|(a, b, c, d)| box_of([(a, b), (c, d)].into_iter())));
    }
    if has(&t.cols, &["x", "y"]) {
        let row: Option<(f64, f64)> = db
            .query_row(
                &format!("SELECT x, y FROM {schema}.{tq} WHERE id=?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        return Ok(row.and_then(|p| box_of(std::iter::once(p))));
    }
    if t.name == "mep_run" {
        let text: Option<String> = db
            .query_row(
                &format!("SELECT points FROM {schema}.mep_run WHERE id=?1"),
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let pts = text.as_deref().and_then(crate::mep::parse_points);
        return Ok(pts.and_then(|v| box_of(v.into_iter().map(|p| (p.0, p.1)))));
    }
    for (_, c) in s.kids_of(&t.name) {
        if matches!(c.spec.owner, tables::Owner::Col(..)) && has(&c.cols, &["x", "y"]) {
            let pts: Vec<(f64, f64)> = db
                .prepare(&format!(
                    "SELECT x, y FROM {schema}.{} WHERE {}=?1",
                    q(c.spec.table),
                    q(c.owner_col())
                ))?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            if !pts.is_empty() {
                return Ok(box_of(pts.into_iter()));
            }
        }
    }
    Ok(None)
}

/// Element location; for openings and similar, the host's location.
fn spot(
    db: &Connection,
    s: &Schema,
    schema: &str,
    table: &str,
    id: i64,
    depth: u8,
) -> Result<Option<Spot>, Error> {
    let Some(t) = s.table(table) else {
        return Ok(None);
    };
    if let Some((min, max)) = extent(db, s, schema, t, id)? {
        let (level, z) = level_of(db, schema, t, id)?;
        return Ok(Some(Spot { min, max, level, z }));
    }
    if depth == 0 {
        return Ok(None);
    }
    for r in &t.refs {
        if let RefCol::To { col, parent } = r {
            if t.notnull.contains(col) {
                let host: Option<i64> = db
                    .query_row(
                        &format!("SELECT {} FROM {schema}.{} WHERE id=?1", q(col), q(table)),
                        [id],
                        |x| x.get(0),
                    )
                    .optional()?;
                if let Some(h) = host {
                    if let Some(sp) = spot(db, s, schema, parent, h, depth - 1)? {
                        return Ok(Some(sp));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Places of elements of this model, skipping those without one.
pub(crate) fn spots_here(db: &Connection, keys: &[(&str, i64)]) -> Result<Vec<Spot>, Error> {
    let s = tables::load(db, &[])?;
    let mut out = vec![];
    for (t, id) in keys {
        if let Some(sp) = spot(db, &s, "main", t, *id, 2)? {
            out.push(sp);
        }
    }
    Ok(out)
}

/// Copy of the other version migrated to this build's schema (callable from a background thread).
pub fn prepare_compare(source: &Path, work: &Path) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(work)?;
    let copy = work.join("other.ddc");
    drop(Model::open_snapshot(source, &copy)?);
    Ok(copy)
}

fn diff_on(db: &Connection, copy: &Path) -> Result<VersionDiff, Error> {
    let tables_diff = table_counts(db, copy)?;
    db.execute("ATTACH DATABASE ?1 AS their", [path_text(copy)?])?;
    let res = (|| -> Result<VersionDiff, Error> {
        let s = tables::load(db, &["their"])?;
        let mut p = crate::compare_keys::pair(db, &s)?;
        p.align_meshes(db, &s)?;
        let mut parts = p.part_changes(db, &s)?;
        // (table, id, other version) -> (kind, id in the other version, changes)
        type Found = BTreeMap<(String, i64, bool), (DiffKind, Option<i64>, Vec<FieldChange>)>;
        let mut found: Found = BTreeMap::new();
        for t in &s.tables {
            let n = &t.name;
            for id in p.here.ids(n) {
                if p.there_of(n, id).is_none() {
                    found.insert((n.clone(), id, false), (DiffKind::HereOnly, None, vec![]));
                }
            }
            for id in p.there.ids(n) {
                if p.here_of(n, id).is_none() {
                    found.insert((n.clone(), id, true), (DiffKind::ThereOnly, None, vec![]));
                }
            }
            for (here, there) in p.pairs_of(n) {
                let mut ch = p.column_changes(&s, t, here, there);
                if let Some(x) = parts.remove(&(n.clone(), here)) {
                    ch.extend(x);
                }
                if !ch.is_empty() {
                    found.insert((n.clone(), here, false), (DiffKind::Differs, Some(there), ch));
                }
            }
        }
        let total = found.len();
        let mut elements = Vec::with_capacity(total.min(LIST_CAP));
        for ((table, id, there), (kind, other, changes)) in found.into_iter().take(LIST_CAP) {
            let side = if there { &p.there } else { &p.here };
            let sp = spot(db, &s, side.schema, &table, id, 2)?;
            let key = if there {
                p.key_of(&table, None, Some(id))
            } else {
                p.key_of(&table, Some(id), other)
            };
            elements.push(ElementDiff {
                fields: changes.iter().map(|c| c.field.clone()).collect(),
                table,
                id,
                kind,
                key,
                other,
                changes,
                spot: sp,
            });
        }
        Ok(VersionDiff {
            elements,
            total,
            tables: vec![],
        })
    })();
    let _ = db.execute("DETACH DATABASE their", []);
    let mut d = res?;
    d.tables = tables_diff;
    Ok(d)
}

/// Differences of the project file `newer` from the project file `older`: `newer` stands where
/// the open model stands in [`compare_file`] (added = only in `newer`). Both are only read; the
/// migrated copies go to `work`.
pub fn compare_versions(newer: &Path, older: &Path, work: &Path) -> Result<VersionDiff, Error> {
    std::fs::create_dir_all(work)?;
    let here = work.join("newer.ddc");
    drop(Model::open_snapshot(newer, &here)?);
    let copy = prepare_compare(older, work)?;
    compare_file(path_text(&here)?, &copy)
}

/// Comparison on a separate connection to the model file (for a background thread).
pub fn compare_file(model_path: &str, copy: &Path) -> Result<VersionDiff, Error> {
    let db = Connection::open(model_path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    diff_on(&db, copy)
}

impl Model {
    /// Differences from the other version; `copy` is the result of [`prepare_compare`].
    pub fn compare_version(&self, copy: &Path) -> Result<VersionDiff, Error> {
        diff_on(&self.db, copy)
    }

    /// Hash of the model data (excluding derived tables and the journal): rows in rowid order, rowid included.
    /// `meta` counts by key (saved filters and other user keys); view state, the project
    /// identity and import bookkeeping there are left out ([`content_meta_key`]).
    /// Equal hashes mean equal rows; an empty table counts as a missing one.
    pub fn content_hash(&self) -> Result<u64, Error> {
        content_hash_db(&self.db)
    }
}

/// Streaming hash over raw bytes: 8 bytes per step, every field tagged by type and every
/// variable-length field prefixed by its length, so `("ab","c")` and `("a","bc")` differ.
struct Sum(u64);

impl Sum {
    const MUL: u64 = 0x9E37_79B1_85EB_CA87;
    /// Without a second product a flip of bit 63 is undone by bits 63 and 31 of the next word.
    const MUL2: u64 = 0xC2B2_AE3D_27D4_EB4F;

    fn word(&mut self, w: u64) {
        self.0 = (self.0 ^ w).wrapping_mul(Self::MUL);
        self.0 ^= self.0 >> 32;
        self.0 = self.0.wrapping_mul(Self::MUL2);
    }

    fn bytes(&mut self, b: &[u8]) {
        self.word(b.len() as u64);
        let (words, rest) = b.as_chunks::<8>();
        // `word` inlined by hand over an index: an unoptimized build pays for every call per 8 bytes
        let (mut h, mut i) = (self.0, 0);
        while i < words.len() {
            h = (h ^ u64::from_le_bytes(words[i])).wrapping_mul(Self::MUL);
            h = (h ^ (h >> 32)).wrapping_mul(Self::MUL2);
            i += 1;
        }
        self.0 = h;
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.word(u64::from_le_bytes(last));
        }
    }

    fn value(&mut self, v: rusqlite::types::ValueRef<'_>) {
        use rusqlite::types::ValueRef as V;
        match v {
            V::Null => self.word(0),
            V::Integer(i) => {
                self.word(1);
                self.word(i as u64);
            }
            V::Real(f) => {
                self.word(2);
                self.word(f.to_bits());
            }
            V::Text(t) => {
                self.word(3);
                self.bytes(t);
            }
            V::Blob(b) => {
                self.word(4);
                self.bytes(b);
            }
        }
    }
}

/// [`Model::content_hash`] of a database on its own connection (checksum key `content_checksum2`).
pub(crate) fn content_hash_db(db: &rusqlite::Connection) -> Result<u64, Error> {
    let own = tables::content_names(db)?;
    let names = own
        .iter()
        .map(String::as_str)
        .chain(["merge_peer", "merge_map", "view_phase", "view_option", "calc_settings"]);
    let mut h = Sum(0xcbf2_9ce4_8422_2325);
    for n in names {
        let mut st = db.prepare(&format!("SELECT rowid, * FROM {} ORDER BY rowid", q(n)))?;
        let width = st.column_count();
        let mut rows = st.query([])?;
        // a table made on first use and still empty counts as a missing one
        let mut any = false;
        while let Some(r) = rows.next()? {
            if !any {
                h.bytes(n.as_bytes());
                any = true;
            }
            h.word(0x524f_57); // row start
            for i in 0..width {
                h.value(r.get_ref(i)?);
            }
        }
        if any {
            h.word(0x454e_44);
        }
    }
    // by key, not rowid: an INSERT OR REPLACE of a view key moves the rowids of the rest
    for (k, v) in crate::changes::user_meta(db, "main")? {
        if content_meta_key(&k) {
            h.bytes(k.as_bytes());
            h.value(rusqlite::types::ValueRef::from(&v));
        }
    }
    Ok(h.0)
}

/// The second sum, of the hand-placed marks (`view_hand`), and their count. They are outside
/// [`content_hash_db`]: a release without the table must compute the same main sum.
pub(crate) fn hand_hash_db(db: &rusqlite::Connection) -> Result<(u64, usize), Error> {
    let mut h = Sum(0xcbf2_9ce4_8422_2325);
    let mut n = 0;
    let there = db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='view_hand'", [], |r| {
        r.get::<_, i64>(0)
    })?;
    if there > 0 {
        let mut st = db.prepare("SELECT vkind, ref, key, dx, dy FROM view_hand ORDER BY vkind, ref, key")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            n += 1;
            for i in 0..5 {
                h.value(r.get_ref(i)?);
            }
        }
    }
    Ok((h.0, n))
}

/// Hash of releases that wrote `content_checksum`: one `Debug` text per cell. Kept only so
/// that their files still verify; slow on blobs (the text is ~5x the bytes).
pub(crate) fn content_hash_db_legacy(db: &rusqlite::Connection) -> Result<u64, Error> {
    text_hash(db, content_meta_key_2_0)
}

/// The text hash of [`content_hash_db_legacy`] over the `meta` keys `counts` accepts.
pub(crate) fn text_hash(db: &rusqlite::Connection, counts: fn(&str) -> bool) -> Result<u64, Error> {
    let s = tables::load(db, &[])?;
    let names = s
        .tables
        .iter()
        .map(|t| t.name.as_str())
        .chain(s.children.iter().map(|c| c.spec.table))
        .chain(["merge_peer", "merge_map", "view_phase", "view_option", "calc_settings"]);
    let mut h = crate::source::fnv(b"");
    for n in names {
        let mut st = db.prepare(&format!("SELECT rowid, * FROM {} ORDER BY rowid", q(n)))?;
        let width = st.column_count();
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let mut text = format!("{h}|{n}");
            for i in 0..width {
                let v: rusqlite::types::Value = r.get(i)?;
                text += &format!("|{v:?}");
            }
            h = crate::source::fnv(text.as_bytes());
        }
    }
    // by key, not rowid: an INSERT OR REPLACE of a view key moves the rowids of the rest
    for (k, v) in crate::changes::user_meta(db, "main")? {
        if counts(&k) {
            h = crate::source::fnv(format!("{h}|meta|{k}|{v:?}").as_bytes());
        }
    }
    Ok(h)
}

/// [`content_meta_key`] as releases up to 2.0.9 had it. Frozen: they count every key added later
/// (`content_checksum2` too) as content, and their checksum verifies only with this list.
fn content_meta_key_2_0(k: &str) -> bool {
    let state = matches!(
        k,
        "phase_current"
            | "project_uid"
            | "schema_version"
            | "min_reader"
            | "min_reader_for"
            | "view3d.style"
            | "content_checksum"
    );
    !state && !k.starts_with("view:") && !k.starts_with("pref:") && !k.starts_with("src_shared_")
}

/// A `meta` key whose value is project content. Not content: view state (`view:`, `pref:`,
/// the current phase, the 3D view style), the random project identity, the format version and
/// its oldest reader, the import bookkeeping of sources (`src_shared_*`, like the `src_*` tables).
pub(crate) fn content_meta_key(k: &str) -> bool {
    let state = matches!(
        k,
        "phase_current"
            | "project_uid"
            | "schema_version"
            | "min_reader"
            | "min_reader_for"
            | "view3d.style"
            | crate::file::CHECKSUM_KEY
            | crate::file::CHECKSUM_KEY_V2
            | crate::finite::WRITER_KEY
            | crate::finite::SEAL_KEY
    );
    !state && !k.starts_with("view:") && !k.starts_with("pref:") && !k.starts_with("src_shared_")
}

#[cfg(test)]
mod hash_tests;
#[cfg(test)]
mod tests;
