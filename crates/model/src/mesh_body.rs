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

fn has_bodies(db: &Connection, schema: &str) -> Result<bool, Error> {
    Ok(db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name='mesh_body')"),
        [],
        |r| r.get(0),
    )?)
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
/// column `at`. A token whose body is missing is an error, never an empty mesh.
pub fn world_at(r: &Row, at: usize) -> rusqlite::Result<(Vec<u8>, Vec<u8>)> {
    let one = |raw: usize, body: usize| -> rusqlite::Result<Vec<u8>> {
        let v: Vec<u8> = r.get(raw)?;
        if !is_shared(&v) {
            return Ok(v);
        }
        let b: Option<Vec<u8>> = r.get(body)?;
        part(&v, b.as_deref()).ok_or_else(|| missing(raw))
    };
    Ok((one(at, at + 2)?, one(at + 1, at + 3)?))
}

/// World blobs of mesh `id` (None: no such row).
pub fn world(db: &Connection, id: i64) -> Result<Option<(Vec<u8>, Vec<u8>)>, Error> {
    let (cols, join) = sel(db);
    Ok(db
        .prepare_cached(&format!(
            "SELECT m.positions, m.indices, {cols} FROM mesh m{join} WHERE m.id=?1"
        ))?
        .query_row([id], |r| world_at(r, 0))
        .optional()?)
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
pub fn keep_form(db: &Connection, id: i64, pb: Vec<u8>, ib: Vec<u8>) -> Result<(Vec<u8>, Vec<u8>), Error> {
    // raw blobs: compared by what they stand for
    let old: Option<(Vec<u8>, Vec<u8>)> = db
        .prepare_cached("SELECT positions, indices FROM mesh WHERE id=?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((p0, i0)) = old else { return Ok((pb, ib)) };
    let pick = |old: Vec<u8>, new: Vec<u8>| if tag(&old) == tag(&new) { old } else { new };
    Ok((pick(p0, pb), pick(i0, ib)))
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

/// Interns bodies while one import writes: by hash, and by a caller key (e.g. the IFC
/// representation map) so mapped items skip hashing. Either way the stored body is compared.
#[derive(Default)]
pub struct Bodies {
    by_key: HashMap<u64, Key>,
    by_hash: HashMap<i64, Vec<Key>>,
    pub stored: u64,
    pub refs: u64,
}

impl Bodies {
    /// The `(positions, indices)` values to write into a `mesh` row for world geometry: tokens
    /// of a shared body. `key` names the shape in the frame of `hint` and is used only with it.
    pub fn values(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        hint: Option<&Xf>,
        world: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let wb: Vec<u8> = world.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        if world.is_empty() || indices.is_empty() {
            return Ok((wb, ib));
        }
        let hint = hint.filter(|m| proper_rigid(m));
        let (local, xf) = localize(world, hint);
        let body = self.intern(db, key.filter(|_| hint.is_some()), &local, indices)?;
        Ok((Token::new(body, &wb, Some(xf)).bytes(), Token::new(body, &ib, None).bytes()))
    }

    /// Key of the body for `local` (body frame) and `indices`; stored when new.
    fn intern(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        local: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<Key, Error> {
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let fits = |k: &Key| -> Result<bool, Error> {
            let r: Option<(Vec<u8>, Vec<u8>)> = db
                .prepare_cached("SELECT positions, indices FROM mesh_body WHERE key=?1")?
                .query_row([&k[..]], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            Ok(r.is_some_and(|(p, i)| i == ib && same(&p, local)))
        };
        if let Some(b) = key.and_then(|k| self.by_key.get(&k)).copied() {
            if fits(&b)? {
                self.refs += 1;
                return Ok(b);
            }
        }
        let h = hash(local, indices);
        if !self.by_hash.contains_key(&h) {
            let mut st = db.prepare_cached("SELECT key FROM mesh_body WHERE hash=?1 ORDER BY rowid")?;
            let keys = st.query_map([h], |r| r.get(0))?.collect::<Result<Vec<Key>, _>>()?;
            self.by_hash.insert(h, keys);
        }
        let mut found = None;
        for b in self.by_hash.get(&h).into_iter().flatten() {
            if fits(b)? {
                found = Some(*b);
                break;
            }
        }
        let body = match found {
            Some(b) => b,
            None => {
                let pb: Vec<u8> = local.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
                let b = body_key(&pb, &ib);
                db.prepare_cached("INSERT INTO mesh_body(key, hash, positions, indices) VALUES (?1,?2,?3,?4)")?
                    .execute(params![&b[..], h, pb, ib])?;
                self.by_hash.entry(h).or_default().push(b);
                self.stored += 1;
                b
            }
        };
        if let Some(k) = key {
            self.by_key.insert(k, body);
        }
        self.refs += 1;
        Ok(body)
    }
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
pub const SHARED_MIN_READER: i64 = 64;

/// Raises the file's `min_reader` to [`SHARED_MIN_READER`] once it holds a shared body; files
/// without any keep the build-wide claim, so older builds still open them.
pub fn claim_reader(db: &Connection) -> Result<(), Error> {
    let any: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM mesh_body)", [], |r| r.get(0))?;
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
/// in, checked against their key. Not journalled: undo leaves them for [`sweep`], since a copy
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
    if !keys.is_empty() {
        claim_reader(db)?;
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

/// Gives every row its own world blobs, for a file format without shared bodies. True when the
/// undo journal still names a body.
pub(crate) fn expand(db: &Connection) -> Result<bool, Error> {
    if !has_bodies(db, "main")? {
        return Ok(false);
    }
    // raw blobs: only the ids of rows with a token
    let ids: Vec<i64> = db
        .prepare("SELECT id FROM mesh WHERE length(positions)=152 OR length(indices)=56")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        if let (true, Some((pb, ib))) = (row_shared(db, id)?, world(db, id)?) {
            db.prepare_cached("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1")?
                .execute(params![id, pb, ib])?;
        }
    }
    Ok(!journal_keys(db)?.is_empty())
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
        assert_eq!((b.stored, b.refs), (1, 50));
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
        let (tp, ti) = Bodies::default().values(&db, None, None, &w, &idx).unwrap();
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

    /// The caller's key is a hint: another shape under the same key gets its own body.
    #[test]
    fn a_reused_caller_key_never_gives_another_shape() {
        let db = Connection::open_in_memory().unwrap();
        ensure(&db).unwrap();
        let idx = vec![0u32, 1, 2];
        let mut b = Bodies::default();
        let one = cube([0.0; 3]);
        let two: Vec<_> = one.iter().map(|p| [p[0] * 2.0, p[1], p[2]]).collect();
        for w in [&one, &two] {
            let (p, _) = b.values(&db, Some(7), Some(&XF_ID), w, &idx).unwrap();
            let back = resolve(&db, &p).unwrap();
            assert!(f64s(&back).zip(w).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() <= QUANT)));
        }
        assert_eq!(b.stored, 2);
    }

    /// Lines of `src` that read `mesh.positions`/`indices` without resolving shared bodies:
    /// a `FROM mesh` (not `mesh_…`) or `length(` of a blob column whose statement names a blob column
    /// but neither the accessor (`{cols}`, `COLS`, `mesh_body`) nor a `raw blobs:` note.
    fn offenders(src: &str) -> Vec<usize> {
        let lines: Vec<&str> = src.lines().collect();
        let mut out = vec![];
        for (k, l) in lines.iter().enumerate() {
            let from = l.match_indices("FROM mesh").any(|(i, _)| {
                !l[i + 9..].starts_with(|c: char| c == '_' || c.is_alphanumeric())
            });
            if !from && !l.contains("length(indices") && !l.contains("length(m.indices") && !l.contains("length(positions") && !l.contains("length(m.positions") {
                continue;
            }
            let w = lines[k.saturating_sub(5)..(k + 4).min(lines.len())].join("\n");
            let blob = ["positions", "indices"].iter().any(|c| w.contains(c));
            let ok = ["{cols}", "COLS", "mesh_body", "raw blobs:"].iter().any(|c| w.contains(c));
            if blob && !ok && !l.trim_start().starts_with("INSERT") && !w.contains("INSERT INTO mesh") && !w.contains("UPDATE mesh") {
                out.push(k + 1);
            }
        }
        out
    }

    #[test]
    fn the_lint_catches_a_direct_blob_read_and_passes_the_accessor() {
        assert_eq!(offenders("let q = \"SELECT positions, indices FROM mesh WHERE id=?1\";"), vec![1]);
        assert_eq!(offenders("db.prepare(\"SELECT length(indices) / 12 FROM mesh\")"), vec![1]);
        assert_eq!(offenders("db.prepare(\"SELECT length(positions) / 24 FROM mesh\")"), vec![1]);
        assert!(offenders("\"SELECT m.positions, m.indices, {cols} FROM mesh m{join}\"").is_empty());
        assert!(offenders("\"SELECT id, name FROM mesh ORDER BY id\"").is_empty());
        assert!(offenders("\"SELECT positions FROM mesh_proto WHERE id=?1\"").is_empty());
    }

    /// Every non-test source file of the workspace: new code must read mesh geometry through
    /// `mesh_body` (world, world_at with COLS/JOIN, sel, resolve, resolve_values), never the raw columns.
    #[test]
    fn no_source_reads_mesh_blobs_without_resolving_shared_bodies() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut bad = vec![];
        let mut stack = vec![root];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if p.is_dir() {
                    if !["target", "tests", ".git", "node_modules"].contains(&name) {
                        stack.push(p);
                    }
                    continue;
                }
                // tests insert and inspect raw rows on purpose; this file defines the accessor
                if !name.ends_with(".rs") || name.contains("test") || name == "mesh_body.rs" {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                let body = src.split("#[cfg(test)]").next().unwrap_or("");
                for l in offenders(body) {
                    bad.push(format!("{}:{l}", p.display()));
                }
            }
        }
        assert!(bad.is_empty(), "read mesh blobs via ddc_model::mesh_body:\n{}", bad.join("\n"));
    }
}

#[cfg(test)]
#[path = "mesh_body_tests.rs"]
pub(crate) mod shared_tests;
