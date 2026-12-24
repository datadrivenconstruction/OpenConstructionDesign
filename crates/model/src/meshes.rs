// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Imported solids without a parametric model (`mesh`) and native imported rows:
//! deletion is a single undo step; move/rotate/mirror of meshes are journaled as a transform
//! (`MESH_XF`), not as a copy of the body. Reading solids and properties lives in `imported.rs`.
//!
//! `ext_ref` policy on delete: the link row stays. A link to a missing row means
//! "deleted here": re-import does not resurrect it (the merge decides by the import base), and undo
//! of the delete returns the element to the same link.

use rusqlite::{params, types::Value, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

/// Journal inverse command: apply a plan transform to a mesh (args: id, m00, m01,
/// m10, m11, tx, ty, dz). Executed by `undo` in Rust, not SQL.
pub(crate) const MESH_XF: &str = "@mesh_xf";

type M2 = [[f64; 2]; 2];

/// `p' = m·p + t`, `z' = z + dz` for all vertices of mesh `id`; a mirroring `m` reverses face winding.
/// Both columns are written: a row on a shared body gets its own full copy here.
pub(crate) fn xf_mesh(
    db: &Connection,
    id: i64,
    m: M2,
    t: (f64, f64),
    dz: f64,
) -> Result<(), Error> {
    let Some((pb, mut ib)) = crate::mesh_body::world(db, id)? else {
        return Err(Error::Invalid(format!("no such mesh {id}")));
    };
    let out = xf_points(&pb, m, t, dz);
    if m[0][0] * m[1][1] - m[0][1] * m[1][0] < 0.0 {
        for t in ib.chunks_exact_mut(12) {
            let (a, b) = t.split_at_mut(8);
            a[4..8].swap_with_slice(&mut b[0..4]);
        }
    }
    db.execute("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1", params![id, out, ib])?;
    Ok(())
}

fn xf_points(pb: &[u8], m: M2, t: (f64, f64), dz: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(pb.len());
    for c in pb.chunks_exact(24) {
        let g = |k: usize| f64::from_le_bytes(c[k * 8..k * 8 + 8].try_into().unwrap_or([0; 8]));
        let (x, y) = (g(0), g(1));
        for v in [
            m[0][0] * x + m[0][1] * y + t.0,
            m[1][0] * x + m[1][1] * y + t.1,
            g(2) + dz,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// Above this many bytes of geometry a move journals its numbers only, exact or not.
const EXACT_UNDO_BYTES: i64 = 64 * 1024;

/// True when the undo of a coming `xf_mesh(id, m, t, dz)` may be the inverse transform: the row
/// owns its bytes, and the round trip gives them back (or the body is too large to journal). Else
/// undo would leave other bytes, which a re-import or a merge reads as an edit made here.
pub(crate) fn compact_inverse(db: &Connection, id: i64, m: M2, t: (f64, f64), dz: f64) -> Result<bool, Error> {
    if crate::mesh_body::row_shared(db, id)? {
        return Ok(false);
    }
    // raw blobs: a row with its own bytes, asked above
    let pb: Option<Vec<u8>> = db
        .query_row(
            "SELECT positions FROM mesh WHERE id=?1 AND length(positions)+length(indices)<=?2",
            params![id, EXACT_UNDO_BYTES],
            |r| r.get(0),
        )
        .optional()?;
    let Some(pb) = pb else { return Ok(true) };
    let (_, args) = xf_inverse(id, m, t, dz)?;
    let f: Vec<f64> = args[1..].iter().map(|v| if let Value::Real(x) = v { *x } else { f64::NAN }).collect();
    let back = xf_points(&xf_points(&pb, m, t, dz), [[f[0], f[1]], [f[2], f[3]]], (f[4], f[5]), f[6]);
    Ok(back == pb)
}

/// True when the inverse of `m` restores every coordinate bit for bit: entries 0 or ±1.
pub(crate) fn exact_inverse(m: M2) -> bool {
    m.iter().flatten().all(|v| *v == 0.0 || v.abs() == 1.0)
}

/// Journal entry that undoes `xf_mesh(id, m, t, dz)`: the inverse transform, a few numbers
/// instead of the body (a move of thousands of meshes stays a small log row).
pub(crate) fn xf_inverse(
    id: i64,
    m: M2,
    t: (f64, f64),
    dz: f64,
) -> Result<(String, Vec<Value>), Error> {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(Error::Invalid("mesh transform is not invertible".into()));
    }
    let mi = [
        [m[1][1] / det, -m[0][1] / det],
        [-m[1][0] / det, m[0][0] / det],
    ];
    let ti = (
        -(mi[0][0] * t.0 + mi[0][1] * t.1),
        -(mi[1][0] * t.0 + mi[1][1] * t.1),
    );
    let args = [
        id as f64, mi[0][0], mi[0][1], mi[1][0], mi[1][1], ti.0, ti.1, -dz,
    ];
    let mut v = vec![Value::Integer(id)];
    v.extend(args[1..].iter().map(|&x| Value::Real(x)));
    Ok((MESH_XF.to_string(), v))
}

/// Undo of a coming `xf_mesh(id, m, t, dz)`, taken before it runs: the inverse transform where
/// [`compact_inverse`] allows it, else the row as it is.
pub(crate) fn move_inverse(db: &Connection, id: i64, m: M2, t: (f64, f64), dz: f64) -> Result<Inv, Error> {
    if !compact_inverse(db, id, m, t, dz)? {
        return Inv::default().restore(db, "mesh", "id", id);
    }
    let (sql, args) = xf_inverse(id, m, t, dz)?;
    Ok(Inv::default().sql(&sql, args))
}

/// Applies a `MESH_XF` journal entry.
pub(crate) fn undo_xf(db: &Connection, args: &[Value]) -> Result<(), Error> {
    let bad = || Error::Invalid("bad mesh transform in op log".into());
    let id = match args.first() {
        Some(Value::Integer(i)) => *i,
        _ => return Err(bad()),
    };
    let mut f = [0.0; 7];
    for (k, slot) in f.iter_mut().enumerate() {
        *slot = match args.get(k + 1) {
            Some(Value::Real(x)) => *x,
            Some(Value::Integer(i)) => *i as f64,
            _ => return Err(bad()),
        };
    }
    xf_mesh(db, id, [[f[0], f[1]], [f[2], f[3]]], (f[4], f[5]), f[6])
}

impl Model {
    /// Solid ids, by level (None for all).
    pub fn meshes(&self, level: Option<i64>) -> Result<Vec<i64>, Error> {
        let mut st = self
            .sql()
            .prepare("SELECT id FROM mesh WHERE ?1 IS NULL OR level=?1 ORDER BY id")?;
        let v = st
            .query_map([level], |r| r.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        Ok(v)
    }

    /// Adds a mesh element (world metres) as one undo step; returns its id.
    pub fn add_mesh(
        &mut self,
        level: Option<i64>,
        category: &str,
        name: &str,
        mesh: &ddc_geom::mesh::Mesh,
    ) -> Result<i64, Error> {
        let (p, i) = crate::mesh_blobs(mesh);
        self.op("mesh_add", |db| {
            db.execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,?2,?3,?4,?5)",
                params![level, category, name, p, i],
            )?;
            let id = db.last_insert_rowid();
            // a deleted mesh keeps its element material for undo; a new mesh with its id must not inherit it
            let key = Value::Text(id.to_string());
            let inv = Inv::default().restore_where(
                db,
                "mesh_material",
                "scope='element' AND key=?1",
                std::slice::from_ref(&key),
            )?;
            db.execute("DELETE FROM mesh_material WHERE scope='element' AND key=?1", [id.to_string()])?;
            Ok((id, id, inv.delete("mesh", "id", id)))
        })
    }

    /// Deletes a solid with its properties; the `ext_ref` link stays (see the module docs).
    pub fn delete_mesh(&mut self, id: i64) -> Result<(), Error> {
        self.delete_meshes(&[id])
    }

    /// Deletes solids with their properties in one operation (one undo).
    pub fn delete_meshes(&mut self, ids: &[i64]) -> Result<(), Error> {
        let v: Vec<(&str, i64)> = ids.iter().map(|&i| ("mesh", i)).collect();
        self.delete_imported(&v)
    }

    /// Deletes elements (`mesh`, `col`, `beam`, `mep_run`, `ceiling`: table and id) together with
    /// properties and outlines in one operation (one undo). `ext_ref` links stay.
    pub fn delete_imported(&mut self, items: &[(&str, i64)]) -> Result<(), Error> {
        let Some(&(_, first)) = items.first() else {
            return Ok(());
        };
        if let Some((t, _)) = items
            .iter()
            .find(|(t, _)| !matches!(*t, "mesh" | "col" | "beam" | "mep_run" | "ceiling"))
        {
            return Err(Error::Invalid(format!("not an imported kind: {t}")));
        }
        // members and ceilings have derived quantities (`member_qty`, `ceiling_qty`, column cuts
        // in walls): the "member" kind regenerates them; plain meshes skip the regeneration
        let kind = if items.iter().any(|(t, _)| *t != "mesh") {
            "member_imported_delete"
        } else {
            "imported_delete"
        };
        self.op(kind, |db| {
            let mut inv = Inv::default();
            for &(table, id) in items {
                inv = inv.restore(db, table, "id", id)?;
                if table == "ceiling" {
                    inv = inv.restore(db, "ceiling_vertex", "ceiling", id)?;
                }
                let rows: Vec<Vec<Value>> = {
                    let mut st = db.prepare_cached(
                        "SELECT rowid, kind, ref, key, value, unit FROM prop WHERE kind=?1 AND ref=?2",
                    )?;
                    let v = st
                        .query_map(params![table, id], |r| {
                            (0..6).map(|i| r.get::<_, Value>(i)).collect()
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    v
                };
                // rowid is preserved: otherwise undoing an earlier batch operation would delete the row
                for r in rows {
                    inv = inv.sql(
                        "INSERT INTO prop(rowid,kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,?5,?6)",
                        r,
                    );
                }
                if db.execute(&format!("DELETE FROM {table} WHERE id=?1"), [id])? == 0 {
                    return Err(Error::Invalid(format!("no such {table} {id}")));
                }
                db.execute("DELETE FROM prop WHERE kind=?1 AND ref=?2", params![table, id])?;
                if table == "ceiling" {
                    db.execute("DELETE FROM ceiling_vertex WHERE ceiling=?1", [id])?;
                    inv = crate::components::drop_hosted(db, inv, "host_ceiling", id)?;
                }
            }
            Ok(((), first, inv))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_transform_restores_points_and_winding() {
        let m = Model::open(":memory:").unwrap();
        let pb: Vec<u8> = [[0.0f64, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 2.0]]
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let ib: Vec<u8> = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
        let db = m.sql();
        db.execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES (NULL,'x','x',?1,?2)",
            params![pb, ib],
        )
        .unwrap();
        // mirror about x = 1, then shift
        let mx = [[-1.0, 0.0], [0.0, 1.0]];
        xf_mesh(db, 1, mx, (2.0, 0.5), 0.25).unwrap();
        let (sql, args) = xf_inverse(1, mx, (2.0, 0.5), 0.25).unwrap();
        assert_eq!(sql, MESH_XF);
        undo_xf(db, &args).unwrap();
        let (p2, i2): (Vec<u8>, Vec<u8>) = db
            .query_row("SELECT positions, indices FROM mesh WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(i2, ib, "winding back");
        for (a, b) in p2.chunks_exact(8).zip(pb.chunks_exact(8)) {
            let f = |c: &[u8]| f64::from_le_bytes(c.try_into().unwrap());
            assert!((f(a) - f(b)).abs() < 1e-12);
        }
        assert!(xf_inverse(1, [[0.0, 0.0], [0.0, 0.0]], (0.0, 0.0), 0.0).is_err());
    }
    #[test]
    fn rotate_off_axis_undoes_bit_for_bit() {
        let mut m = Model::open(":memory:").unwrap();
        let pb: Vec<u8> = [[0.1f64, 0.3, 0.0], [1.7, 0.2, 0.0], [0.4, 1.9, 2.0]]
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let ib: Vec<u8> = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
        m.sql()
            .execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (NULL,'x','x',?1,?2)",
                params![pb, ib],
            )
            .unwrap();
        let body = |m: &Model| -> Vec<u8> {
            m.sql()
                .query_row("SELECT positions FROM mesh WHERE id=1", [], |r| r.get(0))
                .unwrap()
        };
        m.rotate_elements(&[crate::Target::Mesh(1)], (0.0, 0.0), 0.5, false)
            .unwrap();
        assert_ne!(body(&m), pb);
        m.undo().unwrap();
        assert_eq!(body(&m), pb);
    }
}
