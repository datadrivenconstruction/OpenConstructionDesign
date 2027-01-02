// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generations of element ids. Ids have no AUTOINCREMENT, so SQLite gives the id of a deleted
//! last row to the next new row; an IFC GlobalId derived from the id alone would then pass to an
//! element that is not the deleted one. A row created under an id an earlier operation left
//! empty takes the next generation (`gid_gen.gen`), which the exporter mixes into the GlobalId;
//! a delete and insert within one operation is a rewrite of the same element. The counter moves
//! in the operation's own entry, so undo restores it exactly.

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

use rusqlite::{params, types::Value, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::Error;

/// `top`: the highest generation ever given under the id; `gen`: that of the current row, -1
/// while no row holds the id;
/// `ext_upto`: `ext_ref` rows of the id up to this rowid name an earlier element, not this one
/// (written by older versions, which could count a link of this one; now such links are released).
pub(crate) const TABLE: &str = "CREATE TABLE IF NOT EXISTS gid_gen(tbl TEXT NOT NULL, \
    id INTEGER NOT NULL, gen INTEGER NOT NULL, top INTEGER NOT NULL, \
    ext_upto INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(tbl, id));";

/// Tables of linked elements the row journal (`phases::TRACKED`) does not cover.
pub(crate) const UNTRACKED: [&str; 8] =
    ["mesh", "grid", "room_sep", "zone", "mep_system", "solid", "mass", "measure"];

impl crate::Model {
    /// Which element holds the number `id` of `table` now: a kept reference compares it, so it
    /// does not pass to the element that took the number of a deleted one. -1: none holds it.
    pub fn id_generation(&self, table: &str, id: i64) -> Result<i64, Error> {
        let gen = self
            .db
            .prepare_cached("SELECT gen FROM gid_gen WHERE tbl=?1 AND id=?2")?
            .query_row(params![table, id], |r| r.get(0))
            .optional()?;
        Ok(gen.unwrap_or(0))
    }
}

/// Whether a source link of this kind is released when its id passes to another element. A kind
/// that is not goes into `phases::TRACKED` or [`UNTRACKED`] before anything links it.
pub fn link_kind_watched(kind: &str) -> bool {
    let table = if kind == "opening_fill" { "opening" } else { kind };
    // project, site and building are linked without a row
    matches!(kind, "project" | "site" | "building")
        || crate::phases::TRACKED.contains(&table)
        || UNTRACKED.contains(&table)
}

/// Rows of [`UNTRACKED`] tables a source link names although they are gone: an older version
/// deleted them without a note in `gid_gen`. Read once when a project is opened.
pub(crate) fn vacant_links(db: &Connection) -> Result<HashSet<(String, i64)>, Error> {
    let mut case = String::new();
    for t in UNTRACKED {
        let there: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [t],
            |r| r.get(0),
        )?;
        if there {
            case += &format!(" WHEN '{t}' THEN ref NOT IN (SELECT id FROM {t})");
        }
    }
    if case.is_empty() {
        return Ok(HashSet::new());
    }
    let mut st = db.prepare(&format!("SELECT kind, ref FROM ext_ref WHERE ref>0 AND CASE kind{case} ELSE 0 END"))?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Links of a source to rows that do not exist: (rowid, guid).
pub(crate) fn links_without_row(db: &Connection, source: &str) -> Result<Vec<(i64, String)>, Error> {
    let kinds: Vec<String> = db
        .prepare_cached("SELECT DISTINCT kind FROM ext_ref WHERE source=?1")?
        .query_map([source], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    for kind in kinds {
        let table = if kind == "opening_fill" { "opening" } else { kind.as_str() };
        // project, site and building are linked without a row
        let has_rows: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name='id')",
            [table],
            |r| r.get(0),
        )?;
        if !has_rows {
            continue;
        }
        let mut st = db.prepare(&format!(
            "SELECT rowid, guid FROM ext_ref WHERE source=?1 AND kind=?2 \
             AND ref>0 AND ref NOT IN (SELECT id FROM \"{table}\")"
        ))?;
        for r in st.query_map(params![source, kind], |r| Ok((r.get(0)?, r.get(1)?)))? {
            out.push(r?);
        }
    }
    Ok(out)
}

/// Links to the `fresh` rows (table, id) that this operation did not write name the elements which
/// had the ids before: they keep the id only as a negative number, their conflicts too.
fn release_links(
    db: &Connection,
    fresh: &HashSet<(String, i64)>,
    written: &HashSet<i64>,
    mut inv: Inv,
) -> Result<Inv, Error> {
    let ids: HashSet<i64> = fresh.iter().map(|x| x.1).collect();
    let ids = serde_json::to_string(&ids)?;
    let links: Vec<(i64, String, String, String, i64)> = db
        .prepare_cached(
            "SELECT rowid, source, guid, kind, ref FROM ext_ref \
             WHERE ref IN (SELECT value FROM json_each(?1)) AND ref>0",
        )?
        .query_map([ids], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    // no AND in the WHERE: the rollback of an AI batch reads the row key from it
    let back = |t: &str, key: &str| format!("UPDATE {t} SET ref=CASE ref WHEN ?3 THEN ?2 ELSE ref END WHERE {key}=?1");
    for (rowid, source, guid, kind, id) in links {
        let table = if kind == "opening_fill" { "opening".to_string() } else { kind };
        if written.contains(&rowid) || !fresh.contains(&(table, id)) {
            continue;
        }
        let args = |row: i64| vec![Value::Integer(row), Value::Integer(id), Value::Integer(-id)];
        db.prepare_cached("UPDATE ext_ref SET ref=-ref WHERE rowid=?1")?.execute([rowid])?;
        inv = inv.sql(&back("ext_ref", "rowid"), args(rowid));
        let conflicts: Vec<i64> = db
            .prepare_cached("SELECT id FROM src_conflict WHERE source=?1 AND guid=?2 AND ref=?3")?
            .query_map(params![source, guid, id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for c in conflicts {
            db.prepare_cached("UPDATE src_conflict SET ref=-ref WHERE id=?1")?.execute([c])?;
            inv = inv.sql(&back("src_conflict", "id"), args(c));
        }
    }
    Ok(inv)
}

fn alive(db: &Connection, t: &str, id: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(&format!("SELECT 1 FROM {t} WHERE id=?1"))?
        .query_row([id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// After an operation, by the row journal (`ddc_dirty`, before `phases::settle` empties it):
/// an id the operation leaves empty is marked vacant; a row new under a vacant id takes the next
/// generation, and the source links the id had are released. `start`: `changes::tx_mark` when the
/// operation began.
pub(crate) fn settle(
    db: &Connection,
    mut inv: Inv,
    tracker: &Mutex<crate::changes::Tracker>,
    start: Option<(u64, usize)>,
) -> Result<Inv, Error> {
    // (deleted, the current row was inserted as a new one)
    let mut fate: BTreeMap<(String, i64), (bool, bool)> = BTreeMap::new();
    {
        let mut pending: BTreeMap<(String, i64), bool> = BTreeMap::new();
        let mut st =
            db.prepare_cached("SELECT tbl, id, ev FROM ddc_dirty WHERE ev IN ('r','i','d') ORDER BY seq")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
        })?;
        for x in rows {
            let (t, id, ev) = x?;
            if !crate::phases::TRACKED.contains(&t.as_str()) {
                continue;
            }
            let key = (t, id);
            let f = fate.entry(key.clone()).or_default();
            let p = pending.entry(key).or_default();
            match ev.as_str() {
                // an overwrite (INSERT OR REPLACE) of the row is the same element
                "r" => *p = true,
                "i" => {
                    if !*p {
                        f.1 = true;
                    }
                    *p = false;
                }
                _ => {
                    f.0 = true;
                    f.1 = false;
                    *p = false;
                }
            }
        }
    }
    // the same for the tables without a row journal
    let made = crate::changes::tx_made(tracker);
    let gone = crate::changes::touch_of(tracker);
    for (t, ids) in crate::changes::tx_rows(tracker, start, &UNTRACKED) {
        let deletes = gone.deleted(&[t.as_str()]);
        for id in ids {
            let new = made.contains(&(t.clone(), id));
            if new || deletes {
                let there = alive(db, &t, id)?;
                fate.insert((t.clone(), id), (!there, new && there));
            }
        }
    }
    let mut fresh: HashSet<(String, i64)> = HashSet::new();
    for ((t, id), (deleted, new)) in fate {
        if !deleted && !new {
            continue;
        }
        let have: Option<(i64, i64)> = db
            .prepare_cached("SELECT gen, top FROM gid_gen WHERE tbl=?1 AND id=?2")?
            .query_row(params![t, id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let key = vec![Value::Text(t.clone()), Value::Integer(id)];
        // undo: the row exactly as it was, or none
        let back = |inv: Inv| {
            inv.sql("DELETE FROM gid_gen WHERE tbl=?1 AND id=?2", key.clone())
                .restore_where(db, "gid_gen", "tbl=?1 AND id=?2", &key)
        };
        // one key lookup for a plain new row; whether a row holds the id only when it matters
        // `vacant` holds only what no row of `gid_gen` tells
        let have = have.or_else(|| {
            (new && crate::changes::was_vacant(tracker, &t, id)).then_some((-1, 0))
        });
        match have {
            Some((-1, top)) if new && alive(db, &t, id)? => {
                inv = back(inv)?;
                db.prepare_cached(
                    "INSERT OR REPLACE INTO gid_gen(tbl, id, gen, top, ext_upto) VALUES (?1,?2,?3,?3,0)",
                )?
                .execute(params![t, id, top + 1])?;
                fresh.insert((t, id));
            }
            Some((g, _)) if g >= 0 && deleted && !alive(db, &t, id)? => {
                inv = back(inv)?;
                db.prepare_cached("UPDATE gid_gen SET gen=-1 WHERE tbl=?1 AND id=?2")?
                    .execute(params![t, id])?;
            }
            None if deleted && !alive(db, &t, id)? => {
                inv = back(inv)?;
                db.prepare_cached("INSERT INTO gid_gen(tbl, id, gen, top) VALUES (?1,?2,-1,0)")?
                    .execute(params![t, id])?;
            }
            _ => {}
        }
    }
    if fresh.is_empty() {
        return Ok(inv);
    }
    let written = crate::changes::tx_rows(tracker, start, &["ext_ref"]).remove("ext_ref").unwrap_or_default();
    release_links(db, &fresh, &written, inv)
}

#[cfg(test)]
mod tests {
    use crate::{LayerSpec, Model, WallSpec};

    fn wall(m: &mut Model, lv: i64, t: i64, x: f64) -> i64 {
        m.add_wall(&WallSpec {
            a: (x, 0.0),
            b: (x + 4.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap()
    }

    fn gen(m: &Model, id: i64) -> Option<(i64, i64)> {
        m.sql()
            .query_row("SELECT gen, top FROM gid_gen WHERE tbl='wall' AND id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .ok()
    }

    #[test]
    fn every_kind_with_a_source_link_is_watched_for_reused_ids() {
        let all = crate::source::record::TRACKED.iter().chain(&crate::source::DELETABLE);
        let missing: Vec<_> = all.filter(|k| !super::link_kind_watched(k)).collect();
        assert!(missing.is_empty(), "in neither phases::TRACKED nor gid_gen::UNTRACKED: {missing:?}");
        assert!(!super::link_kind_watched("view_template"));
    }

    #[test]
    fn a_new_row_under_a_deleted_id_takes_the_next_generation_and_undo_restores_it() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layer = LayerSpec {
            material: "brick".into(),
            thickness: 0.2,
        };
        let t = m.add_wall_type("ext", &[layer]).unwrap();
        let w = wall(&mut m, lv, t, 0.0);
        assert_eq!(gen(&m, w), None, "a fresh id has generation 0 and no row");
        m.delete_wall(w).unwrap();
        assert_eq!(gen(&m, w), Some((-1, 0)));
        m.undo().unwrap();
        assert_eq!(gen(&m, w), None, "undo of the delete: the same element, no trace");
        m.delete_wall(w).unwrap();
        let again = wall(&mut m, lv, t, 10.0);
        assert_eq!(again, w, "SQLite reuses the id of the deleted last row");
        assert_eq!(gen(&m, w), Some((1, 1)));
        m.undo().unwrap();
        assert_eq!(gen(&m, w), Some((-1, 0)));
        let again = wall(&mut m, lv, t, 10.0);
        assert_eq!((again, gen(&m, w)), (w, Some((1, 1))));
        m.delete_wall(again).unwrap();
        assert_eq!(gen(&m, w), Some((-1, 1)));
        let third = wall(&mut m, lv, t, 20.0);
        assert_eq!((third, gen(&m, w)), (w, Some((2, 2))));
    }

    #[test]
    fn a_generation_never_forces_a_full_regeneration() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layer = LayerSpec {
            material: "brick".into(),
            thickness: 0.2,
        };
        let t = m.add_wall_type("ext", &[layer]).unwrap();
        wall(&mut m, lv, t, 0.0);
        let w = wall(&mut m, lv, t, 10.0);
        let full = crate::regen::stats().1;
        m.delete_wall(w).unwrap();
        assert_eq!(wall(&mut m, lv, t, 20.0), w);
        assert_eq!(gen(&m, w), Some((1, 1)));
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(crate::regen::stats().1, full, "id generations are read by no regeneration");
    }
}
