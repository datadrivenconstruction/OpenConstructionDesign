// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shared bodies of imported meshes. One rule: a `mesh.positions` or `mesh.indices` value is
//! either the bytes themselves or a token that stands for them. A token names an immutable
//! `mesh_body` row by its content (SHA-256), holds the placement, and the length and digest of
//! the bytes it replaces. It lives in the row, so the undo journal, a copy of the row, a merge
//! and an import base carry it with no step of their own; no other table points at a `mesh` id.
//! Every reader takes the bytes from here; a writer of geometry stores plain bytes. A row that
//! goes to another file goes with its bodies ([`carry`]) or with its bytes ([`resolve_values`]).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row};
use sha2::{Digest, Sha256};

use crate::ai_plan::fnv1a;
use crate::{Error, Model};

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS mesh_body(key BLOB NOT NULL PRIMARY KEY, hash INTEGER NOT NULL,
    positions BLOB NOT NULL, indices BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS mesh_body_hash ON mesh_body(hash);
";

/// Additive and idempotent; runs on every open.
pub(crate) fn ensure(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// Content key of a body.
pub type Key = [u8; 32];

const POS_MAGIC: [u8; 8] = *b"\0ddcMBp1";
const IDX_MAGIC: [u8; 8] = *b"\0ddcMBi1";
/// Neither length is a whole number of points (24 bytes) or triangles (12 bytes).
const POS_LEN: usize = 8 + 32 + 8 + 8 + 96;
const IDX_LEN: usize = 8 + 32 + 8 + 8;

/// Stand-in for the bytes of one geometry column: `magic, key, len, fnv` and, for positions, `xf`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Token {
    key: Key,
    /// Length and FNV-1a digest of the bytes the token stands for.
    len: u64,
    fnv: u64,
    /// Placement of the body; None on an indices token.
    xf: Option<Xf>,
}

impl Token {
    fn new(key: Key, world: &[u8], xf: Option<Xf>) -> Token {
        Token { key, len: world.len() as u64, fnv: fnv1a(world), xf }
    }

    fn bytes(&self) -> Vec<u8> {
        let magic = if self.xf.is_some() { POS_MAGIC } else { IDX_MAGIC };
        let mut v = Vec::with_capacity(POS_LEN);
        v.extend_from_slice(&magic);
        v.extend_from_slice(&self.key);
        v.extend_from_slice(&self.len.to_le_bytes());
        v.extend_from_slice(&self.fnv.to_le_bytes());
        if let Some(m) = &self.xf {
            v.extend(xf_blob(m));
        }
        v
    }

    fn read(b: &[u8]) -> Option<Token> {
        let xf = match b.len() {
            POS_LEN if b.starts_with(&POS_MAGIC) => Some(xf_of(&b[56..])?),
            IDX_LEN if b.starts_with(&IDX_MAGIC) => None,
            _ => return None,
        };
        Some(Token {
            key: b[8..40].try_into().ok()?,
            len: u64::from_le_bytes(b[40..48].try_into().ok()?),
            fnv: u64::from_le_bytes(b[48..56].try_into().ok()?),
            xf,
        })
    }
}

/// True when a geometry value is a token, not the bytes.
pub fn is_shared(b: &[u8]) -> bool {
    Token::read(b).is_some()
}

/// Length and digest of the bytes a value holds or stands for: equal for both forms.
pub fn tag(b: &[u8]) -> (u64, u64) {
    match Token::read(b) {
        Some(t) => (t.len, t.fnv),
        None => (b.len() as u64, fnv1a(b)),
    }
}

/// [`resolve`] with the bodies of `schema`, else of this file (equal keys, equal bytes); None
/// when neither has the body.
fn resolve_in(db: &Connection, schema: &str, raw: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    let Some(t) = Token::read(raw) else {
        return Ok(Some(raw.to_vec()));
    };
    let col = if t.xf.is_some() { "positions" } else { "indices" };
    for s in [schema, "main"] {
        if !has_bodies(db, s)? {
            continue;
        }
        let body: Option<Vec<u8>> = db
            .prepare_cached(&format!("SELECT {col} FROM {s}.mesh_body WHERE key=?1"))?
            .query_row([&t.key[..]], |r| r.get(0))
            .optional()?;
        if body.is_some() {
            return Ok(part(raw, body.as_deref()));
        }
    }
    Ok(None)
}

/// True when `a` and `b`, each `(positions, indices)` of a mesh row of its schema, are one shape
/// in two forms: a token on one side at least, equal triangles, every coordinate within
/// [`QUANT`] (the placed bytes of a shared body differ that much from the bytes it replaced).
pub(crate) fn near(
    db: &Connection,
    (sa, pa, ia): (&str, &[u8], &[u8]),
    (sb, pb, ib): (&str, &[u8], &[u8]),
) -> Result<bool, Error> {
    if ![pa, ia, pb, ib].iter().any(|v| is_shared(v)) {
        return Ok(false);
    }
    let (Some(x), Some(y)) = (resolve_in(db, sa, ia)?, resolve_in(db, sb, ib)?) else { return Ok(false) };
    if x != y {
        return Ok(false);
    }
    let (Some(x), Some(y)) = (resolve_in(db, sa, pa)?, resolve_in(db, sb, pb)?) else { return Ok(false) };
    Ok(x.len() == y.len()
        && f64s(&x).zip(f64s(&y)).all(|(p, q)| (0..3).all(|k| (p[k] - q[k]).abs() <= QUANT)))
}

/// `(to id, from id)` of the meshes that are [`near`] but stored differently; `id` is the SQL
/// that gives the `from` id of the `to` row `t`.
pub(crate) fn near_rows(db: &Connection, to: &str, from: &str, id: &str) -> Result<Vec<(i64, i64)>, Error> {
    let pairs: Vec<(i64, i64)> = db
        .prepare(&format!(
            "SELECT t.id, f.id FROM {to}.mesh t JOIN {from}.mesh f ON f.id={id} WHERE \
             (length(t.positions)=152 OR length(f.positions)=152 OR length(t.indices)=56 OR length(f.indices)=56) \
             AND (t.positions IS NOT f.positions OR t.indices IS NOT f.indices)"
        ))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    for (t, f) in pairs {
        // raw blobs: resolved by `near`
        let row = |s: &str, id: i64| -> Result<(Vec<u8>, Vec<u8>), Error> {
            Ok(db
                .prepare_cached(&format!("SELECT positions, indices FROM {s}.mesh WHERE id=?1"))?
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
        };
        let ((tp, ti), (fp, fi)) = (row(to, t)?, row(from, f)?);
        if near(db, (to, &tp, &ti), (from, &fp, &fi))? {
            out.push((t, f));
        }
    }
    Ok(out)
}

/// Gives the [`near_rows`] of `to`, a work copy, the values of `from`: the form of storage is
/// then no difference to whatever compares the two.
pub(crate) fn align(db: &Connection, to: &str, from: &str, id: &str) -> Result<(), Error> {
    for (t, f) in near_rows(db, to, from, id)? {
        db.prepare_cached(&format!(
            "UPDATE {to}.mesh SET (positions, indices) = \
             (SELECT positions, indices FROM {from}.mesh WHERE id=?2) WHERE id=?1"
        ))?
        .execute([t, f])?;
    }
    Ok(())
}

/// True when `schema` holds any shared body.
pub(crate) fn any_body(db: &Connection, schema: &str) -> Result<bool, Error> {
    Ok(has_bodies(db, schema)?
        && db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {schema}.mesh_body)"), [], |r| r.get(0))?)
}

/// Join and columns that let a query over `mesh m` read world geometry in one pass:
/// select `m.positions, m.indices, {COLS}` and resolve with [`world_at`].
pub const JOIN: &str = " LEFT JOIN mesh_body bp ON bp.key=CASE WHEN length(m.positions)=152 THEN substr(m.positions,9,32) END \
    LEFT JOIN mesh_body bi ON bi.key=CASE WHEN length(m.indices)=56 THEN substr(m.indices,9,32) END";
pub const COLS: &str = "bp.positions, bi.indices";
/// Bytes of the resolved indices; reads no blob.
pub const IDX_BYTES: &str = "coalesce(length(bi.indices), length(m.indices))";
/// Keys the `mesh` rows of `{s}` use.
const USED: &str = "SELECT substr(positions,9,32) FROM {s}.mesh WHERE length(positions)=152 \
    UNION SELECT substr(indices,9,32) FROM {s}.mesh WHERE length(indices)=56";

fn has(db: &Connection, schema: &str, table: &str) -> Result<bool, Error> {
    Ok(db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name=?1)"),
        [table],
        |r| r.get(0),
    )?)
}

fn has_bodies(db: &Connection, schema: &str) -> Result<bool, Error> {
    has(db, schema, "mesh_body")
}

/// `(COLS, JOIN)`, or NULL columns for a file that was never migrated (read-only links,
/// previews of old files), so the same query runs on both.
pub fn sel(db: &Connection) -> (&'static str, &'static str) {
    if has_bodies(db, "main").unwrap_or(false) {
        (COLS, JOIN)
    } else {
        ("NULL, NULL", "")
    }
}

/// Grid of the content hash (metres); shapes equal on this grid share one body.
pub const QUANT: f64 = 1e-6;

/// Row-major 3×4 affine `[R | t]`: world = R·local + t.
pub type Xf = [f64; 12];

pub const XF_ID: Xf = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

pub fn xf_apply(m: &Xf, p: [f64; 3]) -> [f64; 3] {
    let r = |k: usize| m[k] * p[0] + m[k + 1] * p[1] + m[k + 2] * p[2] + m[k + 3];
    [r(0), r(4), r(8)]
}

/// Inverse of a rigid (orthonormal R) transform; None when R is not orthonormal.
pub fn xf_rigid_inverse(m: &Xf) -> Option<Xf> {
    let c = |j: usize| [m[j], m[4 + j], m[8 + j]];
    let d = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (x, y, z) = (c(0), c(1), c(2));
    let ok = [d(x, x), d(y, y), d(z, z)].iter().all(|v| (v - 1.0).abs() < 1e-9)
        && [d(x, y), d(y, z), d(x, z)].iter().all(|v| v.abs() < 1e-9);
    if !ok || !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let t = [m[3], m[7], m[11]];
    Some([
        x[0], x[1], x[2], -d(x, t),
        y[0], y[1], y[2], -d(y, t),
        z[0], z[1], z[2], -d(z, t),
    ])
}

fn det(m: &Xf) -> f64 {
    m[0] * (m[5] * m[10] - m[6] * m[9]) - m[1] * (m[4] * m[10] - m[6] * m[8])
        + m[2] * (m[4] * m[9] - m[5] * m[8])
}

pub fn xf_blob(m: &Xf) -> Vec<u8> {
    m.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn xf_of(b: &[u8]) -> Option<Xf> {
    if b.len() != 96 {
        return None;
    }
    let mut m = [0.0; 12];
    for (k, c) in b.chunks_exact(8).enumerate() {
        m[k] = f64::from_le_bytes(c.try_into().ok()?);
    }
    Some(m)
}

fn f64s(b: &[u8]) -> impl Iterator<Item = [f64; 3]> + '_ {
    b.chunks_exact(24).map(|c| {
        let g = |k: usize| f64::from_le_bytes(c[k * 8..k * 8 + 8].try_into().unwrap_or([0; 8]));
        [g(0), g(1), g(2)]
    })
}

/// World blobs of a body placed by `xf` (a mirroring `xf` flips the winding, as `xf_mesh`).
pub fn place(pb: &[u8], ib: &[u8], xf: &Xf) -> (Vec<u8>, Vec<u8>) {
    let mut out = Vec::with_capacity(pb.len());
    for p in f64s(pb) {
        for v in xf_apply(xf, p) {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut idx = ib.to_vec();
    if det(xf) < 0.0 {
        for t in idx.chunks_exact_mut(12) {
            let (a, b) = t.split_at_mut(8);
            a[4..8].swap_with_slice(&mut b[0..4]);
        }
    }
    (out, idx)
}

/// The bytes of one geometry value: `raw`, or the body column a token names, placed. None when
/// that body is missing.
pub fn part(raw: &[u8], body: Option<&[u8]>) -> Option<Vec<u8>> {
    match Token::read(raw) {
        None => Some(raw.to_vec()),
        Some(Token { xf: Some(m), .. }) => Some(place(body?, &[], &m).0),
        Some(_) => Some(body?.to_vec()),
    }
}

fn missing(col: usize) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        col,
        rusqlite::types::Type::Blob,
        "shared mesh body is missing from the file".into(),
    )
}

/// World `(positions, indices)` from a row holding `m.positions, m.indices, COLS` from
/// column `at`. None when a token's body is missing: a reader of many rows leaves out that one
/// mesh and names it ([`lost`]).
pub fn try_world_at(r: &Row, at: usize) -> rusqlite::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let one = |raw: usize, body: usize| -> rusqlite::Result<Option<Vec<u8>>> {
        let v: Vec<u8> = r.get(raw)?;
        if !is_shared(&v) {
            return Ok(Some(v));
        }
        let b: Option<Vec<u8>> = r.get(body)?;
        Ok(part(&v, b.as_deref()))
    };
    Ok(one(at, at + 2)?.zip(one(at + 1, at + 3)?))
}

/// [`try_world_at`] for a reader of one row: a missing body is an error, never an empty mesh.
pub fn world_at(r: &Row, at: usize) -> rusqlite::Result<(Vec<u8>, Vec<u8>)> {
    try_world_at(r, at)?.ok_or_else(|| missing(at))
}

/// Up to 20 ids for a message, and how many more there are.
pub fn id_list(ids: &[i64]) -> String {
    let v: Vec<String> = ids.iter().take(20).map(i64::to_string).collect();
    match ids.len().saturating_sub(20) {
        0 => v.join(", "),
        n => format!("{} (+{n})", v.join(", ")),
    }
}

/// The error for meshes whose shared body is not in the file, by id.
pub fn lost_error(ids: &[i64]) -> Error {
    Error::Corrupt(format!("the shared body of mesh {} is missing from the file", id_list(ids)))
}

/// SQL condition over `mesh m` with the join of [`sel`]: a token without its body.
pub(crate) fn lost_sql(db: &Connection) -> &'static str {
    if has_bodies(db, "main").unwrap_or(false) {
        "((length(m.positions)=152 AND bp.key IS NULL) OR (length(m.indices)=56 AND bi.key IS NULL))"
    } else {
        "(length(m.positions)=152 OR length(m.indices)=56)"
    }
}

/// A `mesh` table with both geometry columns: every file of this program; `verify_file` also
/// takes files that have less.
fn has_geometry(db: &Connection) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT count(*)=2 FROM pragma_table_info('mesh', 'main') WHERE name IN ('positions','indices')",
        [],
        |r| r.get(0),
    )?)
}

/// Ids of the meshes whose shared body is missing; reads lengths and keys only.
pub fn lost(db: &Connection) -> Result<Vec<i64>, Error> {
    if !has_geometry(db)? {
        return Ok(vec![]);
    }
    let mut st = db.prepare(&format!("SELECT m.id FROM mesh m{} WHERE {} ORDER BY m.id", sel(db).1, lost_sql(db)))?;
    let ids = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// Checks every body that a mesh or an undo step names: it must be there and match its key.
pub(crate) fn check_bodies(db: &Connection) -> Result<(), Error> {
    if !has_geometry(db)? {
        return Ok(());
    }
    let gone = lost(db)?;
    if !gone.is_empty() {
        return Err(lost_error(&gone));
    }
    let steps = if has(db, "main", "op")? { journal_keys(db)? } else { HashSet::new() };
    if !has_bodies(db, "main")? {
        return match steps.is_empty() {
            true => Ok(()),
            false => Err(Error::Corrupt("an undo step names a shared mesh body the file does not have".into())),
        };
    }
    let mut left = steps;
    let mut st = db.prepare("SELECT key, positions, indices FROM mesh_body")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (k, pb, ib): (Key, Vec<u8>, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let in_step = left.remove(&hex(&k));
        if body_key(&pb, &ib) == k {
            continue;
        }
        // raw blobs: the keys inside the tokens
        let ids: Vec<i64> = db
            .prepare_cached(
                "SELECT id FROM mesh WHERE (length(positions)=152 AND substr(positions,9,32)=?1) \
                 OR (length(indices)=56 AND substr(indices,9,32)=?1) ORDER BY id",
            )?
            .query_map([&k[..]], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if !ids.is_empty() {
            return Err(Error::Corrupt(format!("the shared body of mesh {} is damaged", id_list(&ids))));
        }
        if in_step {
            return Err(Error::Corrupt("the shared mesh body of an undo step is damaged".into()));
        }
    }
    if !left.is_empty() {
        return Err(Error::Corrupt("an undo step names a shared mesh body the file does not have".into()));
    }
    Ok(())
}

/// The first vertex of every mesh, in world coordinates; reads no whole blob. A mesh whose body
/// is missing gives none.
pub fn first_points(db: &Connection) -> Result<Vec<[f64; 3]>, Error> {
    let (col, join) = if has_bodies(db, "main")? { ("substr(bp.positions,1,24)", JOIN) } else { ("NULL", "") };
    let mut st = db.prepare(&format!("SELECT substr(m.positions,1,153), {col} FROM mesh m{join}"))?;
    let mut rows = st.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let (raw, body): (Vec<u8>, Option<Vec<u8>>) = (r.get(0)?, r.get(1)?);
        let placed = part(&raw, body.as_deref()).unwrap_or_default();
        let first = f64s(&placed).next();
        out.extend(first);
    }
    Ok(out)
}

/// World blobs of mesh `id` (None: no such row).
pub fn world(db: &Connection, id: i64) -> Result<Option<(Vec<u8>, Vec<u8>)>, Error> {
    let (cols, join) = sel(db);
    let row = db
        .prepare_cached(&format!(
            "SELECT m.positions, m.indices, {cols} FROM mesh m{join} WHERE m.id=?1"
        ))?
        .query_row([id], |r| try_world_at(r, 0))
        .optional()?;
    match row {
        Some(None) => Err(lost_error(&[id])),
        r => Ok(r.flatten()),
    }
}

/// The bytes a value read from a `mesh` geometry column stands for.
pub fn resolve(db: &Connection, raw: &[u8]) -> Result<Vec<u8>, Error> {
    let Some(t) = Token::read(raw) else {
        return Ok(raw.to_vec());
    };
    let col = if t.xf.is_some() { "positions" } else { "indices" };
    let body: Option<Vec<u8>> = db
        .prepare_cached(&format!("SELECT {col} FROM mesh_body WHERE key=?1"))?
        .query_row([&t.key[..]], |r| r.get(0))
        .optional()?;
    part(raw, body.as_deref()).ok_or_else(|| missing(0).into())
}

/// Values to rewrite mesh `id` with: where the row already stands for the same bytes, its own
/// value stays, so the form of storage alone never counts as a change (or moves a pinned mesh).
/// The flag is true when the positions are the new ones: the row may be a first copy
/// ([`Bodies::wrote`]).
pub fn keep_form(
    db: &Connection,
    id: i64,
    pb: Vec<u8>,
    ib: Vec<u8>,
) -> Result<(Vec<u8>, Vec<u8>, bool), Error> {
    // raw blobs: compared by what they stand for
    let old: Option<(Vec<u8>, Vec<u8>)> = db
        .prepare_cached("SELECT positions, indices FROM mesh WHERE id=?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((p0, i0)) = old else { return Ok((pb, ib, true)) };
    let (same_p, same_i) = (tag(&p0) == tag(&pb), tag(&i0) == tag(&ib));
    Ok((if same_p { p0 } else { pb }, if same_i { i0 } else { ib }, !same_p))
}

/// True when mesh `id` holds a token in either geometry column.
pub(crate) fn row_shared(db: &Connection, id: i64) -> Result<bool, Error> {
    // raw blobs: only their form is asked for
    let r: Option<(Vec<u8>, Vec<u8>)> = db
        .prepare_cached("SELECT substr(positions,1,153), substr(indices,1,57) FROM mesh WHERE id=?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(r.is_some_and(|(p, i)| is_shared(&p) || is_shared(&i)))
}

/// FNV-1a over quantized local positions and indices.
pub fn hash(local: &[[f64; 3]], indices: &[u32]) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for x in b {
            h ^= u64::from(*x);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(&(local.len() as u64).to_le_bytes());
    for p in local {
        for c in p {
            eat(&((c / QUANT).round() as i64).to_le_bytes());
        }
    }
    for i in indices {
        eat(&i.to_le_bytes());
    }
    h as i64
}

fn same(a: &[u8], b: &[[f64; 3]]) -> bool {
    a.len() == b.len() * 24
        && f64s(a)
            .zip(b)
            .all(|(p, q)| (0..3).all(|k| ((p[k] - q[k]) / QUANT).round() == 0.0))
}

fn body_key(pb: &[u8], ib: &[u8]) -> Key {
    let mut h = Sha256::new();
    h.update((pb.len() as u64).to_le_bytes());
    h.update(pb);
    h.update(ib);
    h.finalize().into()
}

/// A shape written once so far, with its own bytes.
struct First {
    id: i64,
    xf: Xf,
    /// [`tag`] of the bytes written; a row that holds others by now is left alone.
    tags: [(u64, u64); 2],
}

/// Shares bodies while one import writes: by hash, and by a caller key (e.g. the IFC
/// representation map) so mapped items skip hashing. Either way the stored body is compared.
/// A shape gets a body with its second copy; the row of the first then gets its token too.
#[derive(Default)]
pub struct Bodies {
    by_key: HashMap<u64, Key>,
    by_hash: HashMap<i64, Vec<Key>>,
    first: HashMap<i64, First>,
    /// Hash and row data of the last plain values, until [`Self::wrote`] gives the row.
    last: Option<(i64, First)>,
    pub stored: u64,
    pub refs: u64,
}

impl Bodies {
    /// The `(positions, indices)` values to write into a `mesh` row for world geometry: tokens
    /// of a shared body, or the bytes of a shape seen for the first time. `key` names the shape
    /// in the frame of `hint` and is used only with it. Call [`Self::wrote`] once the row holds
    /// the values. Empty geometry is an error: the caller has not read it yet.
    pub fn values(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        hint: Option<&Xf>,
        world: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<(Vec<u8>, Vec<u8>), Error> {
        self.last = None;
        if world.is_empty() || indices.is_empty() {
            return Err(Error::Invalid("mesh without geometry: nothing to store".into()));
        }
        let wb: Vec<u8> = world.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        // twin: nothing is shared
        if std::hint::black_box(true) {
            return Ok((wb, ib));
        }
        let hint = hint.filter(|m| proper_rigid(m));
        let (local, xf) = localize(world, hint);
        let key = key.filter(|_| hint.is_some());
        let body = match self.known(db, key, &local, indices)? {
            Some(b) => b,
            None => {
                let h = hash(&local, indices);
                if !self.share_first(db, h, &local, indices)? {
                    let tags = [tag(&wb), tag(&ib)];
                    self.last = Some((h, First { id: 0, xf, tags }));
                    return Ok((wb, ib));
                }
                self.intern(db, key, &local, indices)?
            }
        };
        self.refs += 1;
        Ok((Token::new(body, &wb, Some(xf)).bytes(), Token::new(body, &ib, None).bytes()))
    }

    /// Row `id` now holds what the last [`Self::values`] returned. Not called for a row that kept
    /// its old value: a row the import did not change is never rewritten.
    pub fn wrote(&mut self, id: i64) {
        if let Some((h, f)) = self.last.take() {
            self.first.insert(h, First { id, ..f });
        }
    }

    /// Gives the row that holds the first copy of `local` its token. False: there is none (any more).
    fn share_first(&mut self, db: &Connection, h: i64, local: &[[f64; 3]], indices: &[u32]) -> Result<bool, Error> {
        let Some(f) = self.first.get(&h) else { return Ok(false) };
        // raw blobs: the row counts only while it holds the bytes written for it
        let now: Option<(Vec<u8>, Vec<u8>)> = db
            .prepare_cached("SELECT positions, indices FROM mesh WHERE id=?1")?
            .query_row([f.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((pb, ib)) = now else { return Ok(false) };
        let same_row = !is_shared(&pb) && [tag(&pb), tag(&ib)] == f.tags;
        // indices kept from an older body of the row
        let Ok(ib) = resolve(db, &ib) else { return Ok(false) };
        let Some(inv) = xf_rigid_inverse(&f.xf).filter(|_| same_row) else { return Ok(false) };
        let its: Vec<u8> = f64s(&pb).flat_map(|p| xf_apply(&inv, p)).flat_map(f64::to_le_bytes).collect();
        if !same(&its, local) || !ib.chunks_exact(4).eq(indices.iter().map(|i| i.to_le_bytes())) {
            return Ok(false);
        }
        let (id, xf) = (f.id, f.xf);
        let body = self.intern(db, None, local, indices)?;
        db.prepare_cached("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1")?.execute(params![
            id,
            Token::new(body, &pb, Some(xf)).bytes(),
            Token::new(body, &ib, None).bytes()
        ])?;
        self.first.remove(&h);
        self.refs += 1;
        Ok(true)
    }

    /// Key of the stored body for `local` (body frame) and `indices`, if there is one.
    fn known(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        local: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<Option<Key>, Error> {
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        if let Some(b) = repair(db, local, indices)? {
            if let Some(k) = key {
                self.by_key.insert(k, b);
            }
            return Ok(Some(b));
        }
        let fits = |k: &Key| -> Result<bool, Error> {
            let r: Option<(Vec<u8>, Vec<u8>)> = db
                .prepare_cached("SELECT positions, indices FROM mesh_body WHERE key=?1")?
                .query_row([&k[..]], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            Ok(r.is_some_and(|(p, i)| i == ib && same(&p, local)))
        };
        if let Some(b) = key.and_then(|k| self.by_key.get(&k)).copied() {
            if fits(&b)? {
                return Ok(Some(b));
            }
        }
        let h = hash(local, indices);
        if !self.by_hash.contains_key(&h) {
            let mut st = db.prepare_cached("SELECT key FROM mesh_body WHERE hash=?1 ORDER BY rowid")?;
            let keys = st.query_map([h], |r| r.get(0))?.collect::<Result<Vec<Key>, _>>()?;
            self.by_hash.insert(h, keys);
        }
        for b in self.by_hash.get(&h).into_iter().flatten() {
            if fits(b)? {
                if let Some(k) = key {
                    self.by_key.insert(k, *b);
                }
                return Ok(Some(*b));
            }
        }
        Ok(None)
    }

    /// [`Self::known`], stored when new.
    fn intern(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        local: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<Key, Error> {
        if let Some(b) = self.known(db, key, local, indices)? {
            return Ok(b);
        }
        let pb: Vec<u8> = local.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let (h, b) = (hash(local, indices), body_key(&pb, &ib));
        db.prepare_cached("INSERT INTO mesh_body(key, hash, positions, indices) VALUES (?1,?2,?3,?4)")?
            .execute(params![&b[..], h, pb, ib])?;
        self.by_hash.entry(h).or_default().push(b);
        self.stored += 1;
        if let Some(k) = key {
            self.by_key.insert(k, b);
        }
        Ok(b)
    }
}

/// A stored body of exactly this content whose bytes no longer match its key gets them back.
/// Returns the key when it did.
fn repair(db: &Connection, local: &[[f64; 3]], indices: &[u32]) -> Result<Option<Key>, Error> {
    let pb: Vec<u8> = local.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
    let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let b = body_key(&pb, &ib);
    let old: Option<(Vec<u8>, Vec<u8>)> = db
        .prepare_cached("SELECT positions, indices FROM mesh_body WHERE key=?1")?
        .query_row([&b[..]], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if !old.is_some_and(|(p, i)| body_key(&p, &i) != b) {
        return Ok(None);
    }
    db.prepare_cached("UPDATE mesh_body SET hash=?2, positions=?3, indices=?4 WHERE key=?1")?
        .execute(params![&b[..], hash(local, indices), pb, ib])?;
    Ok(Some(b))
}

/// A turn and a shift without scale or mirror: the placed body keeps its winding.
pub fn proper_rigid(m: &Xf) -> bool {
    det(m) > 0.0 && xf_rigid_inverse(m).is_some()
}

/// Splits world positions into a body frame and a placement. With a rigid `hint` (e.g. the
/// mapped item's transform) the body is the shape in the hint's frame; otherwise a pure shift
/// to the box minimum, snapped to the hash grid so equal copies give equal local blobs.
pub fn localize(world: &[[f64; 3]], hint: Option<&Xf>) -> (Vec<[f64; 3]>, Xf) {
    if let Some(m) = hint.filter(|m| proper_rigid(m)) {
        if let Some(inv) = xf_rigid_inverse(m) {
            return (world.iter().map(|p| xf_apply(&inv, *p)).collect(), *m);
        }
    }
    let mut lo = [f64::INFINITY; 3];
    for p in world {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
        }
    }
    let t = lo.map(|v| if v.is_finite() { (v / QUANT).round() * QUANT } else { 0.0 });
    let local = world.iter().map(|p| [p[0] - t[0], p[1] - t[1], p[2] - t[2]]).collect();
    let mut m = XF_ID;
    (m[3], m[7], m[11]) = (t[0], t[1], t[2]);
    (local, m)
}

/// Schema step that introduced shared bodies; a file holding any becomes unreadable for builds
/// before it (`meta.min_reader`), which would show those meshes empty.
pub const SHARED_MIN_READER: i64 = 67;

/// Raises the file's `min_reader` to [`SHARED_MIN_READER`] once a mesh row or an undo step holds
/// a token. Other files keep the build-wide claim (`schema::newer_but_readable`); opening a
/// project still refuses every newer file (`probe_project`).
pub fn claim_reader(db: &Connection) -> Result<(), Error> {
    // raw blobs: rows are asked for the length of a token only
    let any = any_body(db, "main")?
        && (has(db, "main", "mesh")?
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM mesh WHERE length(positions)=152 OR length(indices)=56)",
                [],
                |r| r.get::<_, bool>(0),
            )?
            || has(db, "main", "op")? && !journal_keys(db)?.is_empty());
    let meta: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
        [],
        |r| r.get(0),
    )?;
    if !any || !meta {
        return Ok(());
    }
    let cur = crate::schema::stored_min_reader(db)?.unwrap_or(0);
    if cur >= SHARED_MIN_READER {
        return Ok(());
    }
    db.execute(
        "INSERT INTO meta(key, value) VALUES ('min_reader', ?1), \
         ('min_reader_for', (SELECT value FROM meta WHERE key='schema_version')) \
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [SHARED_MIN_READER],
    )?;
    Ok(())
}

/// Bodies that the `mesh` rows of the attached database `schema` use and this file lacks come
/// in, checked against their key; the caller claims the reader once the rows are written. Not journalled: undo leaves them for [`sweep`], since a copy
/// made in the meantime may already use them.
pub(crate) fn carry(db: &Connection, schema: &str) -> Result<(), Error> {
    if !has_bodies(db, schema)? {
        return Ok(());
    }
    let keys: Vec<Key> = db
        .prepare(&format!(
            "SELECT key FROM {schema}.mesh_body WHERE key IN ({}) \
             AND key NOT IN (SELECT key FROM main.mesh_body) ORDER BY rowid",
            USED.replace("{s}", schema)
        ))?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut get =
        db.prepare(&format!("SELECT hash, positions, indices FROM {schema}.mesh_body WHERE key=?1"))?;
    for k in &keys {
        let (h, pb, ib): (i64, Vec<u8>, Vec<u8>) =
            get.query_row([&k[..]], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        if body_key(&pb, &ib) != *k {
            return Err(Error::Corrupt("a shared mesh body does not match its key".into()));
        }
        db.prepare_cached("INSERT INTO main.mesh_body(key, hash, positions, indices) VALUES (?1,?2,?3,?4)")?
            .execute(params![&k[..], h, pb, ib])?;
    }
    Ok(())
}

/// Lowercase hex of `b`, as the undo journal writes blobs.
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Keys named by tokens in the undo journal, as hex.
fn journal_keys(db: &Connection) -> Result<HashSet<String>, Error> {
    let marks = [hex(&POS_MAGIC), hex(&IDX_MAGIC)];
    let mut st = db.prepare("SELECT inv FROM op WHERE instr(inv, ?1)>0 OR instr(inv, ?2)>0")?;
    let mut rows = st.query([&marks[0], &marks[1]])?;
    let mut out = HashSet::new();
    while let Some(r) = rows.next()? {
        let inv: String = r.get(0)?;
        for m in &marks {
            for (i, _) in inv.match_indices(m.as_str()) {
                let at = i + m.len();
                out.extend(inv.get(at..at + 64).map(str::to_string));
            }
        }
    }
    Ok(out)
}

/// Deletes bodies that no `mesh` row and no undo step names; returns how many. For a project
/// being opened only: a copy staged for an Add must stay row for row its source.
pub(crate) fn sweep(db: &Connection) -> Result<usize, Error> {
    let mut idle: Vec<Key> = db
        .prepare(&format!("SELECT key FROM mesh_body WHERE key NOT IN ({})", USED.replace("{s}", "main")))?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if idle.is_empty() {
        return Ok(0);
    }
    let kept = journal_keys(db)?;
    idle.retain(|k| !kept.contains(&hex(k)));
    let tx = db.unchecked_transaction()?;
    for k in &idle {
        tx.execute("DELETE FROM mesh_body WHERE key=?1", [&k[..]])?;
    }
    tx.commit()?;
    Ok(idle.len())
}

/// Gives every row its own world blobs, for a file format without shared bodies. A mesh whose
/// body is missing is deleted from this copy. Returns whether the undo journal can no longer be
/// used, and the ids left out.
pub(crate) fn expand(db: &Connection) -> Result<(bool, Vec<i64>), Error> {
    let gone = lost(db)?;
    for id in &gone {
        if has(db, "main", "prop")? {
            db.execute("DELETE FROM prop WHERE kind='mesh' AND ref=?1", [id])?;
        }
        db.execute("DELETE FROM mesh WHERE id=?1", [id])?;
    }
    if !has_bodies(db, "main")? {
        return Ok((!gone.is_empty(), gone));
    }
    // raw blobs: only the ids of rows with a token
    let ids: Vec<i64> = db
        .prepare("SELECT id FROM mesh WHERE length(positions)=152 OR length(indices)=56")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let bases = linked_bases(db)?;
    for id in ids {
        if let (true, Some((pb, ib))) = (row_shared(db, id)?, world(db, id)?) {
            if let Some(b) = bases.get(&id) {
                rebase(db, id, &pb, b)?;
            }
            db.prepare_cached("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1")?
                .execute(params![id, pb, ib])?;
        }
    }
    Ok((!gone.is_empty() || !journal_keys(db)?.is_empty(), gone))
}

/// The placed bytes `pb` differ from the file's within the body grid. An import base that holds
/// the digest of the token follows them, or the next import would take mesh `id` for edited.
fn rebase(db: &Connection, id: i64, pb: &[u8], bases: &[(&str, i64)]) -> Result<(), Error> {
    use rusqlite::types::Value as V;
    // raw blobs: the token itself is the base value
    let old: Vec<u8> =
        db.prepare_cached("SELECT positions FROM mesh WHERE id=?1")?.query_row([id], |r| r.get(0))?;
    let (was, now) = (crate::source::enc(&V::Blob(old)), crate::source::enc(&V::Blob(pb.to_vec())));
    if was == now {
        return Ok(());
    }
    for (t, row) in bases {
        let vals: String = db
            .prepare_cached(&format!("SELECT vals FROM {t} WHERE rowid=?1"))?
            .query_row([row], |r| r.get(0))?;
        let mut f = crate::source::parse_fields(&vals);
        if f.get("positions") == Some(&was) {
            f.insert("positions".into(), now.clone());
            db.prepare_cached(&format!("UPDATE {t} SET vals=?2 WHERE rowid=?1"))?
                .execute(params![row, crate::source::fields_text(&f)])?;
        }
    }
    Ok(())
}

/// Import base rows (table, rowid) of every linked mesh.
fn linked_bases(db: &Connection) -> Result<HashMap<i64, Vec<(&'static str, i64)>>, Error> {
    let mut out: HashMap<i64, Vec<(&'static str, i64)>> = HashMap::new();
    if !has(db, "main", "ext_ref")? {
        return Ok(out);
    }
    for t in ["src_base", "src_base_prev"] {
        if !has(db, "main", t)? {
            continue;
        }
        let mut st = db.prepare(&format!(
            "SELECT e.ref, b.rowid FROM {t} b JOIN ext_ref e ON e.source=b.source AND e.guid=b.guid \
             WHERE e.kind='mesh'"
        ))?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (id, row) = r?;
            out.entry(id).or_default().push((t, row));
        }
    }
    Ok(out)
}

/// Replaces the `positions`/`indices` values of `mesh` rows read generically (clipboard,
/// snapshots for another file) by the bytes they stand for.
pub fn resolve_values(
    db: &Connection,
    cols: &[String],
    rows: &mut [Vec<rusqlite::types::Value>],
) -> Result<(), Error> {
    use rusqlite::types::Value as V;
    for c in ["positions", "indices"] {
        let Some(i) = cols.iter().position(|x| x == c) else { continue };
        for r in rows.iter_mut() {
            if let V::Blob(b) = &r[i] {
                if is_shared(b) {
                    r[i] = V::Blob(resolve(db, b)?);
                }
            }
        }
    }
    Ok(())
}

impl Model {
    /// (bodies, placed rows) of shared imported geometry.
    pub fn mesh_body_totals(&self) -> Result<(u64, u64), Error> {
        // raw blobs: rows are counted by the length of a token
        Ok(self.sql().query_row(
            "SELECT (SELECT count(*) FROM mesh_body), \
             (SELECT count(*) FROM mesh WHERE length(positions)=152)",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    /// World blobs of mesh `id`, resolving a shared body.
    pub fn mesh_world_blobs(&self, id: i64) -> Result<Option<(Vec<u8>, Vec<u8>)>, Error> {
        world(self.sql(), id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(o: [f64; 3]) -> Vec<[f64; 3]> {
        (0..8)
            .map(|i| [o[0] + (i & 1) as f64, o[1] + ((i >> 1) & 1) as f64, o[2] + 0.5 * (i >> 2) as f64])
            .collect()
    }

    #[test]
    fn shifted_copies_share_one_body_and_place_back_within_the_grid() {
        let db = Connection::open_in_memory().unwrap();
        ensure(&db).unwrap();
        let idx: Vec<u32> = vec![0, 1, 2, 1, 3, 2, 4, 6, 5];
        let mut b = Bodies::default();
        let mut ids = vec![];
        for k in 0..50 {
            let w = cube([k as f64 * 1.37, -3.1, 0.25]);
            let (l, xf) = localize(&w, None);
            let id = b.intern(&db, None, &l, &idx).unwrap();
            let lb: Vec<u8> = l.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
            let ib: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
            let (pw, iw) = place(&lb, &ib, &xf);
            assert_eq!(iw, ib);
            for (p, q) in f64s(&pw).zip(&w) {
                assert!((0..3).all(|j| (p[j] - q[j]).abs() <= QUANT), "{p:?} {q:?}");
            }
            ids.push(id);
        }
        assert!(ids.iter().all(|i| *i == ids[0]));
        assert_eq!(b.stored, 1);
    }

    #[test]
    fn a_rigid_hint_gives_turned_copies_one_body_and_a_mirror_keeps_its_own() {
        let db = Connection::open_in_memory().unwrap();
        ensure(&db).unwrap();
        let idx: Vec<u32> = vec![0, 1, 2];
        let base = cube([0.0; 3]);
        let (c, s) = (0.6f64, 0.8f64);
        let turn: Xf = [c, -s, 0.0, 5.0, s, c, 0.0, 2.0, 0.0, 0.0, 1.0, 1.0];
        let w: Vec<_> = base.iter().map(|p| xf_apply(&turn, *p)).collect();
        let mut b = Bodies::default();
        let (l0, _) = localize(&base, Some(&XF_ID));
        let (l1, x1) = localize(&w, Some(&turn));
        let a = b.intern(&db, None, &l0, &idx).unwrap();
        let z = b.intern(&db, None, &l1, &idx).unwrap();
        assert_eq!(a, z);
        assert_eq!(x1, turn);
        let mirror: Xf = [-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        assert!(!proper_rigid(&mirror));
        let (_, xm) = localize(&base, Some(&mirror));
        assert_eq!([xm[0], xm[5], xm[10]], [1.0, 1.0, 1.0], "mirror falls back to a shift");
    }

    /// Each geometry column stands on its own: any mix of plain and shared values reads right,
    /// and a value put back (as an undo does) needs nothing beside the row.
    #[test]
    fn a_row_mixes_plain_and_shared_values_and_takes_a_token_back() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE mesh(id INTEGER PRIMARY KEY, level INTEGER, category TEXT NOT NULL,
             name TEXT NOT NULL, positions BLOB NOT NULL, indices BLOB NOT NULL);",
        )
        .unwrap();
        ensure(&db).unwrap();
        let w = cube([10.0, 0.0, 0.0]);
        let idx = vec![0u32, 1, 2];
        let (tp, ti) = shared_tests::tokens(&db, &w, &idx).unwrap();
        assert!(is_shared(&tp) && is_shared(&ti));
        assert_eq!((tp.len(), ti.len()), (152, 56), "the lengths written in JOIN and USED");
        let own: Vec<u8> = w.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let ib: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        assert_eq!((tag(&tp), tag(&ti)), (tag(&own), tag(&ib)), "a token has the tag of its bytes");
        db.execute("INSERT INTO mesh(level,category,name,positions,indices) VALUES (NULL,'c','n',?1,?2)", [&tp, &ti])
            .unwrap();
        for (p, i) in [(&own, &ib), (&own, &ti), (&tp, &ib), (&tp, &ti)] {
            db.execute("UPDATE mesh SET positions=?1, indices=?2 WHERE id=1", [p, i]).unwrap();
            let (pb, got) = world(&db, 1).unwrap().unwrap();
            assert_eq!(got, ib);
            assert_eq!(f64s(&pb).count(), w.len());
            assert!(f64s(&pb).zip(&w).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() <= QUANT)));
        }
        // a lost body is an error, never an empty mesh
        db.execute("DELETE FROM mesh_body", []).unwrap();
        assert!(world(&db, 1).is_err());
    }

    fn mesh_table() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE mesh(id INTEGER PRIMARY KEY, positions BLOB NOT NULL, indices BLOB NOT NULL);")
            .unwrap();
        ensure(&db).unwrap();
        db
    }

    fn write(db: &Connection, b: &mut Bodies, key: Option<u64>, w: &[[f64; 3]]) -> i64 {
        let (p, i) = b.values(db, key, Some(&XF_ID), w, &[0, 1, 2]).unwrap();
        db.execute("INSERT INTO mesh(positions, indices) VALUES (?1,?2)", [p, i]).unwrap();
        let id = db.last_insert_rowid();
        b.wrote(id);
        id
    }

    /// The caller's key is a hint: another shape under the same key gets its own body.
    #[test]
    fn a_reused_caller_key_never_gives_another_shape() {
        let db = mesh_table();
        let mut b = Bodies::default();
        let one = cube([0.0; 3]);
        let two: Vec<_> = one.iter().map(|p| [p[0] * 2.0, p[1], p[2]]).collect();
        for w in [&one, &two, &one, &two, &one] {
            let id = write(&db, &mut b, Some(7), w);
            let (back, _) = world(&db, id).unwrap().unwrap();
            assert!(f64s(&back).zip(w).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() <= QUANT)));
        }
        assert_eq!((b.stored, b.refs), (2, 5));
    }

    /// One copy keeps its bytes and the file its oldest reader; the second copy makes the body
    /// and turns the first into a token, unless that row was changed in between.
    #[test]
    fn only_a_repeated_shape_gets_a_body() {
        let db = mesh_table();
        let mut b = Bodies::default();
        let shared = |id: i64| row_shared(&db, id).unwrap();
        let count = || db.query_row("SELECT count(*) FROM mesh_body", [], |r| r.get::<_, i64>(0)).unwrap();
        let w = cube([0.0; 3]);
        let one = write(&db, &mut b, None, &w);
        assert!(!shared(one));
        assert_eq!((count(), b.refs), (0, 0));
        // changed here before the second copy came: it stays as it is
        db.execute("UPDATE mesh SET positions=x'00' WHERE id=?1", [one]).unwrap();
        let two = write(&db, &mut b, None, &w);
        assert!(!shared(one) && !shared(two));
        let three = write(&db, &mut b, None, &w);
        assert!(shared(two) && shared(three));
        assert_eq!((count(), b.refs, b.stored), (1, 2, 1));
        let own: Vec<u8> = w.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let raw: Vec<u8> = db.query_row("SELECT positions FROM mesh WHERE id=?1", [two], |r| r.get(0)).unwrap();
        assert_eq!(tag(&raw), tag(&own), "the token keeps the digest of the exact bytes");
    }

    #[test]
    fn empty_geometry_is_refused_not_stored() {
        let db = mesh_table();
        let mut b = Bodies::default();
        let w = cube([0.0; 3]);
        assert!(b.values(&db, None, None, &[], &[]).is_err());
        assert!(b.values(&db, None, None, &w, &[]).is_err());
        assert!(b.values(&db, None, None, &[], &[0, 1, 2]).is_err());
    }

    /// String literals of `src` as (line, text), comments and char literals left out.
    fn literals(src: &str) -> Vec<(usize, String)> {
        let c: Vec<char> = src.chars().collect();
        let (mut i, mut line, mut out) = (0, 1, vec![]);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        while i < c.len() {
            let at = |k: usize| c.get(i + k).copied().unwrap_or(' ');
            match c[i] {
                '\n' => line += 1,
                '/' if at(1) == '/' => {
                    while i < c.len() && c[i] != '\n' {
                        i += 1;
                    }
                    continue;
                }
                '\'' if at(1) == '\\' => {
                    i += 3;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                }
                '\'' if at(2) == '\'' => i += 2,
                'r' if (at(1) == '"' || (at(1) == '#' && (at(2) == '"' || at(2) == '#'))) && (i == 0 || !word(c[i - 1]) || c[i - 1] == 'b') => {
                    let n = c[i + 1..].iter().take_while(|x| **x == '#').count();
                    i += n + 2;
                    let (from, first) = (i, line);
                    while i < c.len() && !(c[i] == '"' && c[i + 1..].iter().take(n).filter(|x| **x == '#').count() == n) {
                        line += usize::from(c[i] == '\n');
                        i += 1;
                    }
                    out.push((first, c[from..i.min(c.len())].iter().collect()));
                    i += n;
                }
                '"' => {
                    let first = line;
                    let mut t = String::new();
                    i += 1;
                    while i < c.len() && c[i] != '"' {
                        if c[i] == '\\' {
                            i += 1;
                            if c.get(i) == Some(&'\n') {
                                while c.get(i + 1).is_some_and(|x| x.is_whitespace()) {
                                    line += usize::from(c[i] == '\n');
                                    i += 1;
                                }
                            } else {
                                t.push(' ');
                                i += 1;
                                continue;
                            }
                        } else {
                            t.push(c[i]);
                        }
                        line += usize::from(c.get(i) == Some(&'\n'));
                        i += 1;
                    }
                    out.push((first, t));
                }
                _ => {}
            }
            i += 1;
        }
        out
    }

    /// Lines of the statements in `src` that read `mesh.positions`/`indices` without resolving
    /// shared bodies: one that reads `FROM mesh` (or JOINs it), or takes `length(` of a blob
    /// column, names a blob column, and has neither the accessor (`{cols}`, `COLS`, `mesh_body`)
    /// nor a `raw blobs:` note next to it. A copy of rows within `mesh` keeps their form.
    fn offenders(src: &str) -> Vec<usize> {
        let lines: Vec<&str> = src.lines().collect();
        let table = |t: &str, k: &str| {
            t.match_indices(k).any(|(i, _)| !t[i + k.len()..].starts_with(|c: char| c == '_' || c.is_alphanumeric()))
        };
        let mut out = vec![];
        for (line, t) in literals(src) {
            let reads = table(&t, "FROM mesh") || table(&t, "JOIN mesh");
            let size = ["length(indices", "length(m.indices", "length(positions", "length(m.positions"];
            let blob = ["positions", "indices"].iter().any(|c| t.contains(c));
            if !blob || !(reads || size.iter().any(|k| t.contains(k))) {
                continue;
            }
            let copy = t.trim_start().starts_with("INSERT INTO mesh(") && !size.iter().any(|k| t.contains(k));
            let near = t.clone() + &lines[line.saturating_sub(6)..(line + 6).min(lines.len())].join("\n");
            let ok = ["{cols}", "COLS", "mesh_body", "raw blobs:"].iter().any(|c| near.contains(c));
            if !copy && !ok {
                out.push(line);
            }
        }
        out
    }

    fn test_only(l: &str) -> bool {
        let l = l.trim_start();
        l.starts_with("#[cfg(test)]") || l.starts_with("#[cfg(all(test")
    }

    /// `src` with the inline test modules blanked (line numbers stay), and the files its
    /// `#[cfg(test)] mod x;` lines (every `mod x;` when `all`) bring in, as (path attribute, name).
    fn without_tests(src: &str, all: bool) -> (String, Vec<(Option<String>, String)>) {
        let lines: Vec<&str> = src.lines().collect();
        let (mut out, mut files): (Vec<&str>, _) = (vec![], vec![]);
        let mut k = 0;
        while k < lines.len() {
            let mut j = k;
            let (mut test, mut path) = (all, None);
            while lines.get(j).is_some_and(|l| l.trim_start().starts_with("#[")) {
                test |= test_only(lines[j]);
                if let Some(p) = lines[j].trim_start().strip_prefix("#[path = \"") {
                    path = p.split('"').next().map(str::to_string);
                }
                j += 1;
            }
            let item = lines.get(j).copied().unwrap_or("");
            let head = item.trim_start();
            let name = ["mod ", "pub mod ", "pub(crate) mod ", "pub(super) mod "]
                .iter()
                .find_map(|p| head.strip_prefix(p))
                .map(|n| n.split(|c: char| c == ';' || c == ' ').next().unwrap_or("").to_string());
            let mut end = j;
            if let (true, Some(n)) = (test, name) {
                if head.ends_with(';') {
                    files.push((path, n));
                } else if head.ends_with('{') && !all {
                    let close = format!("{}}}", &item[..item.len() - head.len()]);
                    while end + 1 < lines.len() && lines[end] != close {
                        end += 1;
                    }
                    out.extend(lines[k..=end].iter().map(|_| ""));
                    k = end + 1;
                    continue;
                }
            }
            end = end.min(lines.len() - 1);
            out.extend(&lines[k..=end]);
            k = end + 1;
        }
        (out.join("\n"), files)
    }

    #[test]
    fn the_lint_catches_a_direct_blob_read_and_passes_the_accessor() {
        assert_eq!(offenders("let q = \"SELECT positions, indices FROM mesh WHERE id=?1\";"), vec![1]);
        assert_eq!(offenders("db.prepare(\"SELECT length(indices) / 12 FROM mesh\")"), vec![1]);
        assert_eq!(offenders("db.prepare(\"SELECT length(positions) / 24 FROM mesh\")"), vec![1]);
        assert_eq!(offenders("\n\"INSERT INTO other(p) SELECT positions FROM mesh\""), vec![2]);
        assert_eq!(offenders("\"UPDATE mesh SET positions=(SELECT o.positions FROM mesh o)\""), vec![1]);
        assert_eq!(offenders("\"UPDATE mesh SET level=1\";\n\"SELECT positions FROM mesh\""), vec![2]);
        assert_eq!(offenders("\"SELECT positions \\\n   FROM mesh\""), vec![1]);
        assert!(offenders("\"SELECT m.positions, m.indices, {cols} FROM mesh m{join}\"").is_empty());
        assert!(offenders("\"SELECT id, name FROM mesh ORDER BY id\"").is_empty());
        assert!(offenders("\"SELECT positions FROM mesh_proto WHERE id=?1\"").is_empty());
        assert!(offenders("\"UPDATE mesh SET positions=?2 WHERE id=?1\"").is_empty());
        let src = "#[cfg(test)]\nuse x;\n#[cfg(test)]\nmod a {\n    \"SELECT positions FROM mesh\"\n}\nfn f() {\n    \"SELECT positions FROM mesh\"\n}\n#[cfg(test)]\n#[path = \"b_t.rs\"]\nmod b;\nmod c;";
        let (body, files) = without_tests(src, false);
        assert_eq!(offenders(&body), vec![8], "only the test module is left out, not what follows");
        assert_eq!(files, vec![(Some("b_t.rs".to_string()), "b".to_string())]);
    }

    /// Every source file of the workspace that is not a test: new code must read mesh geometry
    /// through `mesh_body` (world, try_world_at with COLS/JOIN, sel, resolve, resolve_values),
    /// never the raw columns. A file is a test when a `#[cfg(test)] mod` brings it in.
    #[test]
    fn no_source_reads_mesh_blobs_without_resolving_shared_bodies() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let (mut stack, mut all) = (vec![root], vec![]);
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if p.is_dir() {
                    // `tests` beside a Cargo.toml holds integration tests
                    let own = name == "tests" && d.join("Cargo.toml").exists();
                    if !own && !["target", ".git", "node_modules"].contains(&name) {
                        stack.push(p);
                    }
                } else if name.ends_with(".rs") {
                    all.push(p);
                }
            }
        }
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
        // the file a `mod` line of `from` names
        let find = |from: &std::path::Path, path: &Option<String>, name: &str| {
            let dir = from.parent().unwrap();
            let stem = from.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let sub = if ["mod", "lib", "main"].contains(&stem) { dir.to_path_buf() } else { dir.join(stem) };
            let at = match path {
                Some(p) => vec![dir.join(p)],
                None => vec![sub.join(format!("{name}.rs")), sub.join(name).join("mod.rs")],
            };
            at.into_iter().find(|p| p.exists())
        };
        let mut tests: HashSet<std::path::PathBuf> = HashSet::new();
        let mut todo: Vec<std::path::PathBuf> = vec![];
        for p in &all {
            todo.extend(without_tests(&read(p), false).1.iter().filter_map(|(a, n)| find(p, a, n)));
        }
        while let Some(p) = todo.pop() {
            if tests.insert(p.clone()) {
                todo.extend(without_tests(&read(&p), true).1.iter().filter_map(|(a, n)| find(&p, a, n)));
            }
        }
        assert!(tests.len() > 20, "test files are found: {}", tests.len());
        let mut bad = vec![];
        for p in all.iter().filter(|p| !tests.contains(*p)) {
            // this file defines the accessor
            if p.ends_with("model/src/mesh_body.rs") {
                continue;
            }
            for l in offenders(&without_tests(&read(p), false).0) {
                bad.push(format!("{}:{l}", p.display()));
            }
        }
        assert!(bad.is_empty(), "read mesh blobs via ddc_model::mesh_body:\n{}", bad.join("\n"));
    }
}

#[cfg(test)]
#[path = "mesh_body_release_tests.rs"]
mod release_tests;

#[cfg(test)]
#[path = "mesh_body_tests.rs"]
pub(crate) mod shared_tests;
