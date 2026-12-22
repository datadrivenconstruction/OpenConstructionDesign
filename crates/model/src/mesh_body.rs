// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shared bodies of imported meshes: one `mesh_body` row (local positions, indices, content
//! hash) per distinct shape, and `mesh_ref(mesh, body, xf)` placing it for a `mesh` row whose
//! own `positions` blob is empty. Rule: a non-empty `mesh.positions` always wins, so any
//! writer that stores world blobs (edits, transforms, undo of them) turns the row back into a
//! plain mesh without touching `mesh_ref`. Refs are never deleted by triggers: an undo that
//! writes the empty blob back must find its ref again. Files without these tables open as
//! before (tables are created on open; no row of `mesh` changes).

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::{Error, Model};

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS mesh_body(id INTEGER PRIMARY KEY, hash INTEGER NOT NULL,
    positions BLOB NOT NULL, indices BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS mesh_body_hash ON mesh_body(hash);
CREATE TABLE IF NOT EXISTS mesh_ref(mesh INTEGER PRIMARY KEY, body INTEGER NOT NULL, xf BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS mesh_ref_body ON mesh_ref(body);
CREATE TRIGGER IF NOT EXISTS mesh_ref_plain AFTER INSERT ON mesh WHEN length(NEW.positions)>0
BEGIN DELETE FROM mesh_ref WHERE mesh=NEW.id; END;
";

/// Additive and idempotent; runs on every open.
pub(crate) fn ensure(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// Join and columns that let a query over `mesh m` read world geometry in one pass:
/// select `m.positions, m.indices, {COLS}` and resolve with [`world_at`].
pub const JOIN: &str =
    " LEFT JOIN mesh_ref mr ON mr.mesh=m.id LEFT JOIN mesh_body mb ON mb.id=mr.body";
pub const COLS: &str = "mb.positions, mb.indices, mr.xf";

/// `(COLS, JOIN)`, or NULL columns for a file that was never migrated (read-only links,
/// previews of old files), so the same query runs on both.
pub fn sel(db: &Connection) -> (&'static str, &'static str) {
    let has = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='mesh_ref'",
            [],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    if has {
        (COLS, JOIN)
    } else {
        ("NULL, NULL, NULL", "")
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

/// World `(positions, indices)` from a row holding `m.positions, m.indices, COLS` from
/// column `at`: the row's own blobs unless they are empty and a body is placed.
pub fn world_at(r: &Row, at: usize) -> rusqlite::Result<(Vec<u8>, Vec<u8>)> {
    let pb: Vec<u8> = r.get(at)?;
    let ib: Vec<u8> = r.get(at + 1)?;
    if !pb.is_empty() {
        return Ok((pb, ib));
    }
    let body: Option<Vec<u8>> = r.get(at + 2)?;
    let bi: Option<Vec<u8>> = r.get(at + 3)?;
    let xf: Option<Vec<u8>> = r.get(at + 4)?;
    match (body, bi, xf.as_deref().and_then(xf_of)) {
        (Some(b), Some(i), Some(m)) => Ok(place(&b, &i, &m)),
        _ => Ok((pb, ib)),
    }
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

/// Interns bodies while one import writes: by hash, verified against the stored blobs, and
/// by a caller key (e.g. the IFC representation map) so mapped items skip hashing.
#[derive(Default)]
pub struct Bodies {
    by_key: HashMap<u64, (i64, usize)>,
    by_hash: HashMap<i64, Vec<i64>>,
    pub stored: u64,
    pub refs: u64,
}

impl Bodies {
    /// Body id for `local` (body frame) and `indices`; stored when new.
    pub fn intern(
        &mut self,
        db: &Connection,
        key: Option<u64>,
        local: &[[f64; 3]],
        indices: &[u32],
    ) -> Result<i64, Error> {
        if let Some((id, n)) = key.and_then(|k| self.by_key.get(&k)) {
            if *n == local.len() {
                self.refs += 1;
                return Ok(*id);
            }
        }
        let h = hash(local, indices);
        let ib: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        if !self.by_hash.contains_key(&h) {
            let mut st = db.prepare_cached("SELECT id FROM mesh_body WHERE hash=?1 ORDER BY id")?;
            let ids = st.query_map([h], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
            self.by_hash.insert(h, ids);
        }
        for &id in self.by_hash.get(&h).into_iter().flatten() {
            let (pb, b2): (Vec<u8>, Vec<u8>) = db
                .prepare_cached("SELECT positions, indices FROM mesh_body WHERE id=?1")?
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if b2 == ib && same(&pb, local) {
                if let Some(k) = key {
                    self.by_key.insert(k, (id, local.len()));
                }
                self.refs += 1;
                return Ok(id);
            }
        }
        let pb: Vec<u8> = local.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        db.prepare_cached("INSERT INTO mesh_body(hash, positions, indices) VALUES (?1,?2,?3)")?
            .execute(params![h, pb, ib])?;
        let id = db.last_insert_rowid();
        self.by_hash.entry(h).or_default().push(id);
        if let Some(k) = key {
            self.by_key.insert(k, (id, local.len()));
        }
        self.stored += 1;
        self.refs += 1;
        Ok(id)
    }
}

/// Splits world positions into a body frame and a placement. With a rigid `hint` (e.g. the
/// mapped item's transform) the body is the shape in the hint's frame; otherwise a pure shift
/// to the box minimum, snapped to the hash grid so equal copies give equal local blobs.
/// A key for [`Bodies::intern`] is valid only with a hint that passes this check.
pub fn proper_rigid(m: &Xf) -> bool {
    det(m) > 0.0 && xf_rigid_inverse(m).is_some()
}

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

/// Places mesh `mesh` on `body` and empties its own blobs (the import's write path).
pub fn set_ref(db: &Connection, mesh: i64, body: i64, xf: &Xf) -> Result<(), Error> {
    db.prepare_cached("INSERT OR REPLACE INTO mesh_ref(mesh, body, xf) VALUES (?1,?2,?3)")?
        .execute(params![mesh, body, xf_blob(xf)])?;
    Ok(())
}

/// Schema step that introduced shared bodies; a file holding any becomes unreadable for builds
/// before it (`meta.min_reader`), which would show those meshes empty.
pub const SHARED_MIN_READER: i64 = 64;

/// Raises the file's `min_reader` to [`SHARED_MIN_READER`] once it holds a shared body; files
/// without any keep the build-wide claim, so older builds still open them.
pub fn claim_reader(db: &Connection) -> Result<(), Error> {
    let any: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM mesh_ref)", [], |r| r.get(0))?;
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

/// Copies the placement of mesh `from` to the new row `to` (generic row duplication copies
/// the empty blobs; without this the copy would have no geometry).
pub fn copy_ref(db: &Connection, from: i64, to: i64) -> Result<(), Error> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO mesh_ref(mesh, body, xf) SELECT ?2, body, xf FROM mesh_ref WHERE mesh=?1",
    )?
    .execute([from, to])?;
    Ok(())
}

/// Replaces the `positions`/`indices` values of `mesh` rows read generically (clipboard,
/// snapshots for another file) by their world blobs; needs the `id` column.
pub fn resolve_values(
    db: &Connection,
    cols: &[String],
    rows: &mut [Vec<rusqlite::types::Value>],
) -> Result<(), Error> {
    use rusqlite::types::Value as V;
    let at = |c: &str| cols.iter().position(|x| x == c);
    let (Some(i), Some(p), Some(x)) = (at("id"), at("positions"), at("indices")) else {
        return Ok(());
    };
    for r in rows.iter_mut() {
        let (V::Integer(id), V::Blob(pb)) = (&r[i], &r[p]) else { continue };
        if !pb.is_empty() {
            continue;
        }
        if let Some((pb, ib)) = world(db, *id)? {
            r[p] = V::Blob(pb);
            r[x] = V::Blob(ib);
        }
    }
    Ok(())
}

impl Model {
    /// (bodies, placed rows) of shared imported geometry.
    pub fn mesh_body_totals(&self) -> Result<(u64, u64), Error> {
        Ok(self.sql().query_row(
            "SELECT (SELECT count(*) FROM mesh_body), \
             (SELECT count(*) FROM mesh_ref r JOIN mesh m ON m.id=r.mesh WHERE length(m.positions)=0)",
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

    #[test]
    fn a_row_with_own_blobs_ignores_its_stale_ref() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE mesh(id INTEGER PRIMARY KEY, level INTEGER, category TEXT NOT NULL,
             name TEXT NOT NULL, positions BLOB NOT NULL, indices BLOB NOT NULL);",
        )
        .unwrap();
        ensure(&db).unwrap();
        let l = cube([0.0; 3]);
        let idx = vec![0u32, 1, 2];
        let body = Bodies::default().intern(&db, None, &l, &idx).unwrap();
        db.execute("INSERT INTO mesh(level,category,name,positions,indices) VALUES (NULL,'c','n',x'',x'')", [])
            .unwrap();
        let mut xf = XF_ID;
        xf[3] = 10.0;
        set_ref(&db, 1, body, &xf).unwrap();
        let (pb, _) = world(&db, 1).unwrap().unwrap();
        assert_eq!(f64s(&pb).next().unwrap(), [10.0, 0.0, 0.0]);
        let own: Vec<u8> = [7.0f64, 8.0, 9.0].iter().flat_map(|c| c.to_le_bytes()).collect();
        db.execute("UPDATE mesh SET positions=?1 WHERE id=1", [&own]).unwrap();
        let (pb, _) = world(&db, 1).unwrap().unwrap();
        assert_eq!(pb, own);
        // undo writes the empty blob back: the ref is still there
        db.execute("UPDATE mesh SET positions=x'' WHERE id=1", []).unwrap();
        let (pb, _) = world(&db, 1).unwrap().unwrap();
        assert_eq!(pb.len(), 8 * 24);
    }

    /// Lines of `src` that read `mesh.positions`/`indices` without resolving shared bodies:
    /// a `FROM mesh` (not `mesh_…`) or `length(indices…)` whose statement names a blob column
    /// but neither the join (`mb.`, `{cols}`, `COLS`, `mesh_body`) nor a `raw blobs:` note.
    fn offenders(src: &str) -> Vec<usize> {
        let lines: Vec<&str> = src.lines().collect();
        let mut out = vec![];
        for (k, l) in lines.iter().enumerate() {
            let from = l.match_indices("FROM mesh").any(|(i, _)| {
                !l[i + 9..].starts_with(|c: char| c == '_' || c.is_alphanumeric())
            });
            if !from && !l.contains("length(indices") && !l.contains("length(m.indices") {
                continue;
            }
            let w = lines[k.saturating_sub(5)..(k + 4).min(lines.len())].join("\n");
            let blob = ["positions", "indices"].iter().any(|c| w.contains(c));
            let ok = ["mb.", "{cols}", "COLS", "mesh_body", "raw blobs:"].iter().any(|c| w.contains(c));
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
        assert!(offenders("\"SELECT m.positions, m.indices, {cols} FROM mesh m{join}\"").is_empty());
        assert!(offenders("\"SELECT id, name FROM mesh ORDER BY id\"").is_empty());
        assert!(offenders("\"SELECT positions FROM mesh_proto WHERE id=?1\"").is_empty());
    }

    /// Every non-test source file of the workspace: new code must read mesh geometry through
    /// `mesh_body` (world, world_at with COLS/JOIN, sel, resolve_values), never the raw columns.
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
