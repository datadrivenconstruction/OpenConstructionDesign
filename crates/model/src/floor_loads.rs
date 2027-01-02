// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored gravity loads as calculations read them: characteristic values, SI, downwards positive.

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value as J;

use crate::ops::{Inv, Snapshots};
use crate::{Error, Model};

/// Load target prefixes and the table of the element they name.
const HOSTS: [(&str, &str); 5] =
    [("p:slab:", "slab"), ("p:wall:", "wall"), ("m:beam:", "beam"), ("m:column:", "col"), ("m:brace:", "brace")];

/// Tables whose deletion can leave a load without its element.
pub(crate) const HOST_TABLES: [&str; 5] = ["slab", "wall", "beam", "col", "brace"];

fn host(key: &str) -> Option<(&'static str, &'static str, i64)> {
    let key = key.split_once('@').map_or(key, |k| k.0);
    HOSTS.iter().find_map(|(p, t)| Some((*p, *t, key.strip_prefix(p)?.parse().ok()?)))
}

fn keys(target: &str) -> Vec<String> {
    match serde_json::from_str::<J>(target) {
        Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
        _ => vec![target.to_string()],
    }
}

fn targets(db: &Connection) -> Result<Vec<(i64, String)>, Error> {
    let mut st = db.prepare("SELECT id, target FROM load ORDER BY id")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Loads go with their element, in the same undo step: a load left with no target is deleted.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    for (id, target) in targets(db)? {
        let all = keys(&target);
        let mut alive = vec![];
        for k in &all {
            let gone = match host(k) {
                Some((_, table, n)) => {
                    let sql = format!("SELECT count(*) FROM {table} WHERE id=?1");
                    db.query_row(&sql, [n], |r| r.get::<_, i64>(0))? == 0
                }
                None => false,
            };
            if !gone {
                alive.push(k.clone());
            }
        }
        if alive.len() == all.len() {
            continue;
        }
        if alive.is_empty() {
            inv = inv.restore(db, "load", "id", id)?;
            db.execute("DELETE FROM load WHERE id=?1", [id])?;
        } else {
            inv = inv.sql("UPDATE load SET target=?1 WHERE id=?2", vec![Value::Text(target), Value::Integer(id)]);
            db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![J::from(alive).to_string(), id])?;
        }
    }
    Ok(inv)
}

/// A load as the clipboard carries it, so that it survives its element: table, element id, load case
/// (name, category), kind, frame, direction, value, group, locked, source, note. The case goes by
/// name: an id means another case in another project.
pub type ClipLoad =
    (String, i64, (String, String), String, String, String, String, Option<String>, i64, String, Option<String>);

/// Loads that could not be placed: table, old element id, why.
pub(crate) type LeftOut = Vec<(String, i64, String)>;

/// The loads of the elements `wanted` names, one entry per load and element.
pub(crate) fn read(db: &Connection, wanted: impl Fn(&str, i64) -> bool) -> Result<Vec<ClipLoad>, Error> {
    let sql = "SELECT c.name, c.category, l.kind, l.frame, l.dir, l.value, l.grp, l.locked, l.src, l.why \
               FROM load l JOIN load_case c ON c.id=l.lcase WHERE l.id=?1";
    let mut out = vec![];
    for (id, target) in targets(db)? {
        for (_, table, n) in keys(&target).iter().filter_map(|k| host(k)) {
            if !wanted(table, n) {
                continue;
            }
            let row = db.query_row(sql, [id], |r| {
                Ok((
                    table.to_string(),
                    n,
                    (r.get(0)?, r.get(1)?),
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            });
            out.extend(row.optional()?);
        }
    }
    Ok(out)
}

fn case_id(db: &Connection, case: &(String, String)) -> Result<Option<i64>, Error> {
    let sql = "SELECT id FROM load_case WHERE name=?1 AND category=?2 ORDER BY id LIMIT 1";
    Ok(db.query_row(sql, [&case.0, &case.1], |r| r.get(0)).optional()?)
}

fn loaded(db: &Connection) -> Result<HashSet<(&'static str, i64)>, Error> {
    Ok(targets(db)?.iter().flat_map(|r| keys(&r.1)).filter_map(|k| host(&k).map(|h| (h.1, h.2))).collect())
}

/// New elements get the loads of the ones they were made from; `pairs`: (table, old, new). An
/// element that already has loads keeps its own. A load whose case is not here is left out and named.
pub(crate) fn insert(db: &Connection, loads: &[ClipLoad], pairs: &[(&str, i64, i64)]) -> Result<LeftOut, Error> {
    let had = loaded(db)?;
    let mut left = vec![];
    for l in loads {
        let Some(&(prefix, table)) = HOSTS.iter().find(|h| h.1 == l.0) else { continue };
        for (_, _, new) in pairs.iter().filter(|p| p.0 == l.0 && p.1 == l.1) {
            if had.contains(&(table, *new)) {
                continue;
            }
            let Some(lcase) = case_id(db, &l.2)? else {
                let why = format!("load case \"{}\" is not in this project: the load is left out", l.2 .0);
                left.push(("load".to_string(), l.1, why));
                continue;
            };
            db.execute(
                "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params![lcase, l.3, format!("{prefix}{new}"), l.4, l.5, l.6, l.7, l.8, l.9, l.10],
            )?;
        }
    }
    Ok(left)
}

/// Copies of elements get copies of their loads.
pub(crate) fn copy(db: &Connection, pairs: &[(&str, i64, i64)]) -> Result<(), Error> {
    let loads = read(db, |t, i| pairs.iter().any(|p| p.0 == t && p.1 == i))?;
    insert(db, &loads, pairs)?;
    Ok(())
}

/// What a new copy of group `group` starts with, by definition key: the loads of the first copy that
/// has some (they may be younger than the definition). Those of the definition only when no copy is
/// left, so that a deleted load does not come back.
pub(crate) fn of_group(db: &Connection, group: i64, def: &[ClipLoad]) -> Result<Vec<ClipLoad>, Error> {
    let sql = "SELECT m.kind, m.ref, m.key FROM group_member m JOIN group_inst i ON i.id=m.inst \
               WHERE i.grp=?1 ORDER BY i.id";
    let mut st = db.prepare(sql)?;
    let members: Vec<(String, i64, i64)> =
        st.query_map([group], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut out: Vec<ClipLoad> = vec![];
    for (kind, element, key) in members {
        if out.iter().any(|l| l.0 == kind && l.1 == key) {
            continue;
        }
        let mine = read(db, |t, i| t == kind && i == element)?;
        out.extend(mine.into_iter().map(|mut l| {
            l.1 = key;
            l
        }));
    }
    let placed: i64 = db.query_row("SELECT count(*) FROM group_inst WHERE grp=?1", [group], |r| r.get(0))?;
    Ok(if placed == 0 { def.to_vec() } else { out })
}

/// What a group update did to the loads of the other copies (instance ids).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadSync {
    pub updated: Vec<i64>,
    pub kept: Vec<i64>,
}

/// Loads without their element, order free: what two sets are compared by.
fn mark(loads: &[&ClipLoad]) -> Vec<String> {
    let one = |l: &&ClipLoad| format!("{:?}", (&l.2, &l.3, &l.4, &l.5, &l.6, &l.7, &l.8, &l.9, &l.10));
    let mut v: Vec<String> = loads.iter().map(one).collect();
    v.sort();
    v
}

fn on<'a>(loads: &'a [ClipLoad], table: &str, element: i64) -> Vec<&'a ClipLoad> {
    loads.iter().filter(|l| l.0 == table && l.1 == element).collect()
}

/// What instance `inst` last received, by element id; none for a copy made before this was kept.
pub(crate) fn base_of(db: &Connection, inst: i64) -> Result<Option<Vec<ClipLoad>>, Error> {
    let sql = "SELECT loads FROM group_load_base WHERE inst=?1";
    let text: Option<String> = db.query_row(sql, [inst], |r| r.get(0)).optional()?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

pub(crate) fn write_base(db: &Connection, inst: i64, loads: &[ClipLoad]) -> Result<(), Error> {
    let text = serde_json::to_string(loads).map_err(|e| Error::Invalid(format!("load: {e}")))?;
    db.execute("INSERT OR REPLACE INTO group_load_base(inst, loads) VALUES (?1, ?2)", rusqlite::params![inst, text])?;
    Ok(())
}

/// Records what the members of `inst` carry now as received.
pub(crate) fn receive(db: &Connection, s: &mut Snapshots, inst: i64, members: &[(String, i64)]) -> Result<(), Error> {
    let loads = read(db, |t, i| members.iter().any(|m| m.0 == t && m.1 == i))?;
    s.watermark(db, "group_load_base")?;
    s.save(db, "group_load_base", "inst", inst)?;
    s.push_front("DELETE FROM group_load_base WHERE inst=?1", vec![rusqlite::types::Value::Integer(inst)]);
    write_base(db, inst, &loads)
}

/// Takes every load off one element.
fn strip(db: &Connection, s: &mut Snapshots, table: &str, element: i64) -> Result<(), Error> {
    for (id, target) in targets(db)? {
        let all = keys(&target);
        let left: Vec<&String> =
            all.iter().filter(|k| !host(k).is_some_and(|h| h.1 == table && h.2 == element)).collect();
        if left.len() == all.len() {
            continue;
        }
        s.save(db, "load", "id", id)?;
        if left.is_empty() {
            db.execute("DELETE FROM load WHERE id=?1", [id])?;
        } else {
            let left = serde_json::json!(left).to_string();
            db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![left, id])?;
        }
    }
    Ok(())
}

/// A member of a copy at a group update: (table, element, definition key, new in this update).
pub(crate) type SyncMember = (String, i64, i64, bool);

/// Three-way: a copy that still carries what it last received follows the source (added, changed
/// and deleted loads); one changed by hand keeps its own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn follow(
    db: &Connection,
    s: &mut Snapshots,
    inst: i64,
    members: &[SyncMember],
    base: &[ClipLoad],
    source: &[ClipLoad],
    sync: &mut LoadSync,
) -> Result<(), Error> {
    s.watermark(db, "load")?;
    let (mut updated, mut kept) = (false, false);
    let mut received = vec![];
    for (table, element, key, new) in members {
        let mine = read(db, |t, i| t == table && i == *element)?;
        let mine: Vec<&ClipLoad> = mine.iter().collect();
        let had = on(base, table, *element);
        let from = on(source, table, *key);
        let as_given = *new || mark(&mine) == mark(&had);
        let same = mark(&mine) == mark(&from);
        if !same && !as_given {
            kept = true;
            received.extend(had.into_iter().cloned());
            continue;
        }
        if !same {
            strip(db, s, table, *element)?;
            insert(db, source, &[(table.as_str(), *key, *element)])?;
            updated = true;
        }
        received.extend(from.into_iter().map(|l| {
            let mut l = l.clone();
            l.1 = *element;
            l
        }));
    }
    s.watermark(db, "group_load_base")?;
    s.save(db, "group_load_base", "inst", inst)?;
    s.push_front("DELETE FROM group_load_base WHERE inst=?1", vec![rusqlite::types::Value::Integer(inst)]);
    write_base(db, inst, &received)?;
    if updated {
        sync.updated.push(inst);
    }
    if kept {
        sync.kept.push(inst);
    }
    Ok(())
}

impl Model {
    /// Copies of one group member whose loads are not the same, as sentences.
    pub fn group_load_differences(&self) -> Result<Vec<String>, Error> {
        let has = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='group_member'";
        if self.db.query_row(has, [], |r| r.get::<_, i64>(0))? == 0 {
            return Ok(vec![]);
        }
        let sql = "SELECT i.grp, m.kind, m.key, m.ref FROM group_member m JOIN group_inst i ON i.id=m.inst \
                   ORDER BY i.grp, m.kind, m.key, i.id";
        let mut st = self.db.prepare(sql)?;
        let rows: Vec<(i64, String, i64, i64)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let all = read(&self.db, |_, _| true)?;
        let of = |kind: &str, id: i64| {
            let mut v: Vec<String> = all
                .iter()
                .filter(|l| l.0 == kind && l.1 == id)
                .map(|l| format!("{:?} {} {} {} {}", l.2, l.3, l.4, l.5, l.6))
                .collect();
            v.sort();
            v
        };
        let mut out = vec![];
        let mut first: Option<&(i64, String, i64, i64)> = None;
        for r in &rows {
            match first {
                Some(f) if (f.0, &f.1, f.2) == (r.0, &r.1, r.2) => {
                    if of(&f.1, f.3) != of(&r.1, r.3) {
                        out.push(format!(
                            "{}:{} carries other loads than {}:{}, its twin in a group",
                            r.1, r.3, f.1, f.3
                        ));
                    }
                }
                _ => first = Some(r),
            }
        }
        let sql = "SELECT name, def FROM el_group g WHERE EXISTS (SELECT 1 FROM group_inst i WHERE i.grp=g.id)";
        let mut st = self.db.prepare(sql)?;
        let defs: Vec<(String, String)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (name, text) in defs {
            for l in crate::clip::Clip::from_text(&text).map_or(vec![], |c| c.loads) {
                if case_id(&self.db, &l.2)?.is_none() {
                    out.push(format!("group {name}: its load case \"{}\" is not in this project, left out", l.2 .0));
                }
            }
        }
        Ok(out)
    }
}

/// A copy of load `id` on `target`, with `value` in place of its own.
fn insert_as(db: &Connection, id: i64, target: &str, value: Option<&J>) -> Result<i64, Error> {
    db.execute(
        "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
         SELECT lcase, kind, ?1, frame, dir, COALESCE(?3, value), grp, locked, src, why FROM load WHERE id=?2",
        rusqlite::params![target, id, value.map(J::to_string)],
    )?;
    Ok(db.last_insert_rowid())
}

/// The values of a line load on the two parts of a member of length `len` cut at `t`.
fn cut_line(v: &J, t: f64, len: f64) -> (Option<J>, Option<J>) {
    const EPS: f64 = 1e-6;
    let num = |k: &str| v.get(k).and_then(J::as_f64);
    let (q1, x1, x2) = (num("q1").unwrap_or(0.0), num("x1").unwrap_or(0.0), num("x2"));
    let q2 = num("q2").unwrap_or(q1);
    let end = x2.unwrap_or(len);
    let at = q1 + (q2 - q1) * ((t - x1) / (end - x1).max(EPS)).clamp(0.0, 1.0);
    let part = |q1: f64, q2: f64, x1: f64, x2: Option<f64>| {
        let mut v = serde_json::json!({ "q1": q1, "q2": q2, "x1": x1 });
        if let Some(x2) = x2 {
            v["x2"] = J::from(x2);
        }
        v
    };
    let left = (x1 < t - EPS).then(|| part(q1, if end > t { at } else { q2 }, x1, x2.map(|e| e.min(t))));
    let right = (end > t + EPS).then(|| part(if x1 < t { at } else { q1 }, q2, (x1 - t).max(0.0), x2.map(|e| e - t)));
    (left, right)
}

/// A point load stays on the part that holds its station, counted from that part's start.
fn cut_point(v: &J, t: f64) -> (Option<J>, Option<J>) {
    let x = v.get("x").and_then(J::as_f64).unwrap_or(0.0);
    if x <= t {
        return (Some(v.clone()), None);
    }
    let mut right = v.clone();
    right["x"] = J::from(x - t);
    (None, Some(right))
}

/// A split element: both parts carry the load, per m2 as it was, per m each over its own length.
pub(crate) fn split(db: &Connection, table: &str, old: i64, new: i64, t: f64, len: f64) -> Result<Inv, Error> {
    // `t` and `len` come in plan; stations of loads run along the member
    let (mut t, mut len) = (t, len);
    if matches!(table, "beam" | "brace") {
        let sql = format!("SELECT bz - az FROM {table} WHERE id=?1");
        let rise: f64 = db.query_row(&sql, [old], |r| r.get(0))?;
        if len > 1e-9 {
            // `len` is the plan length, of the arc too
            let along = len.hypot(rise) / len;
            (t, len) = (t * along, len * along);
        }
    }
    let mut inv = Inv::default();
    for (id, target) in targets(db)? {
        let all = keys(&target);
        let Some(key) = all.iter().find(|k| host(k).is_some_and(|h| h.1 == table && h.2 == old)) else { continue };
        let Some((prefix, ..)) = host(key) else { continue };
        let (kind, text): (String, String) =
            db.query_row("SELECT kind, value FROM load WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let value: J = serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("load {id}: {e}")))?;
        let (left, right) = match kind.as_str() {
            "line" if len > 0.0 => cut_line(&value, t, len),
            "point" if len > 0.0 => cut_point(&value, t),
            // uniform over the element: each part keeps it as it was
            "area" | "temp" => (Some(value.clone()), Some(value)),
            other => return Err(Error::Invalid(format!("load {id} ({other}) cannot be shared between two parts"))),
        };
        // the new rows first, so that no id of a deleted row is used again
        if let Some(v) = &right {
            let n = insert_as(db, id, &format!("{prefix}{new}"), Some(v))?;
            inv = inv.delete("load", "id", n);
        }
        let rest: Vec<String> = all.iter().filter(|k| *k != key).cloned().collect();
        if let Some(v) = left.as_ref().filter(|_| !rest.is_empty()) {
            let n = insert_as(db, id, key, Some(v))?;
            inv = inv.delete("load", "id", n);
        }
        inv = inv.delete("load", "id", id).restore(db, "load", "id", id)?;
        match (&left, rest.is_empty()) {
            (Some(v), true) => {
                db.execute("UPDATE load SET value=?1 WHERE id=?2", rusqlite::params![v.to_string(), id])?;
            }
            (None, true) => {
                db.execute("DELETE FROM load WHERE id=?1", [id])?;
            }
            _ => {
                let one = if rest.len() == 1 { rest[0].clone() } else { J::from(rest).to_string() };
                db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![one, id])?;
            }
        }
    }
    Ok(inv)
}

/// Piece `n.0` of length `n.2` becomes part of element `k.0` of length `k.1`, from its station `n.1`
/// on: the loads of both act as before. False, when one element cannot carry them.
pub(crate) fn unite(
    db: &Connection,
    s: &mut Snapshots,
    table: &str,
    k: (i64, f64),
    n: (i64, f64, f64),
) -> Result<bool, Error> {
    const EPS: f64 = 1e-6;
    struct On {
        id: i64,
        kind: String,
        keys: Vec<String>,
        value: J,
        same: String,
    }
    let on = |element: i64| -> Result<Vec<On>, Error> {
        let mut out = vec![];
        for id in loads_on(db, table, element)? {
            let sql = "SELECT kind, target, value, lcase||'|'||kind||'|'||frame||'|'||dir||'|'||COALESCE(grp,'')||'|'||\
                       locked||'|'||src||'|'||COALESCE(why,'') FROM load WHERE id=?1";
            let (kind, target, text, same): (String, String, String, String) =
                db.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            let value: J = serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("load {id}: {e}")))?;
            out.push(On { id, kind, keys: keys(&target), value, same });
        }
        Ok(out)
    };
    let (mut ours, theirs) = (on(k.0)?, on(n.0)?);
    let num = |v: &J, c: &str| v.get(c).and_then(J::as_f64);
    let even = |l: &&On| matches!(l.kind.as_str(), "area" | "temp");
    let all = |v: &[On]| {
        let mut v: Vec<String> = v.iter().filter(even).map(|l| format!("{}|{}", l.same, l.value)).collect();
        v.sort();
        v
    };
    let single = |l: &On| l.keys.len() == 1 && !l.keys[0].contains('@');
    let fits = |l: &On| matches!(l.kind.as_str(), "line" | "point") && single(l);
    if all(&ours) != all(&theirs)
        || theirs.iter().any(|l| !even(&l) && !fits(l))
        || ours.iter().any(|l| l.kind == "line" && num(&l.value, "x2").is_none() && !single(l))
    {
        return Ok(false);
    }
    for l in ours.iter_mut().filter(|l| l.kind == "line" && num(&l.value, "x2").is_none()) {
        s.save(db, "load", "id", l.id)?;
        l.value["x2"] = J::from(k.1);
        db.execute("UPDATE load SET value=?1 WHERE id=?2", rusqlite::params![l.value.to_string(), l.id])?;
    }
    // start, end and both values of a line load on the joined element
    let line = |v: &J, from: f64, len: f64| {
        let q1 = num(v, "q1").unwrap_or(0.0);
        let (x1, x2) = (num(v, "x1").unwrap_or(0.0), num(v, "x2").unwrap_or(len));
        (x1 + from, x2 + from, q1, num(v, "q2").unwrap_or(q1))
    };
    // a line takes one of the piece's: a second would write over the first
    let mut done = vec![];
    for l in &theirs {
        s.save(db, "load", "id", l.id)?;
        if even(&l) {
            let rest: Vec<&String> = l.keys.iter().filter(|x| host(x).is_none_or(|h| (h.1, h.2) != (table, n.0))).collect();
            if rest.is_empty() {
                db.execute("DELETE FROM load WHERE id=?1", [l.id])?;
            } else {
                let one = if rest.len() == 1 { rest[0].clone() } else { J::from(rest.into_iter().cloned().collect::<Vec<_>>()).to_string() };
                db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![one, l.id])?;
            }
            continue;
        }
        let mut v = l.value.clone();
        if l.kind == "point" {
            v["x"] = J::from(num(&v, "x").unwrap_or(0.0) + n.1);
        } else {
            let b = line(&v, n.1, n.2);
            v["x1"] = J::from(b.0);
            if num(&v, "x2").is_some() {
                v["x2"] = J::from(b.1);
            }
            // the other half of one load: its line goes on across the joint
            let goes_on = |o: &&mut On| {
                let a = line(&o.value, 0.0, k.1);
                let slope = |a: (f64, f64, f64, f64)| (a.3 - a.2) / (a.1 - a.0).max(EPS);
                let meet = (a.1 - n.1).abs() < EPS && (b.0 - n.1).abs() < EPS && (a.3 - b.2).abs() < EPS * a.3.abs().max(1.0);
                o.kind == "line" && !done.contains(&o.id) && single(o) && o.same == l.same && meet && (slope(a) - slope(b)).abs() < EPS * slope(a).abs().max(1.0)
            };
            if let Some(o) = ours.iter_mut().find(goes_on) {
                done.push(o.id);
                s.save(db, "load", "id", o.id)?;
                o.value["q2"] = J::from(b.3);
                match num(&v, "x2") {
                    Some(x2) => o.value["x2"] = J::from(x2),
                    None => drop(o.value.as_object_mut().map(|m| m.remove("x2"))),
                }
                db.execute("UPDATE load SET value=?1 WHERE id=?2", rusqlite::params![o.value.to_string(), o.id])?;
                db.execute("DELETE FROM load WHERE id=?1", [l.id])?;
                continue;
            }
        }
        let prefix = host(&l.keys[0]).map_or("", |h| h.0);
        db.execute(
            "UPDATE load SET target=?1, value=?2 WHERE id=?3",
            rusqlite::params![format!("{prefix}{}", k.0), v.to_string(), l.id],
        )?;
    }
    Ok(true)
}

/// Ids of the loads that name the element: what an edit has to save before it splits it.
pub(crate) fn loads_on(db: &Connection, table: &str, id: i64) -> Result<Vec<i64>, Error> {
    let named = |t: &str| keys(t).iter().any(|k| host(k).is_some_and(|h| h.1 == table && h.2 == id));
    Ok(targets(db)?.into_iter().filter(|r| named(&r.1)).map(|r| r.0).collect())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityShape {
    /// Pa.
    Area(f64),
    /// N/m from station `x1` to `x2` (m from the member's start; no `x2`: to its end).
    Line { q1: f64, q2: f64, x1: f64, x2: Option<f64> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityPart {
    Permanent,
    Imposed,
    Snow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GravityLoad {
    pub load_id: i64,
    pub case_id: i64,
    pub category: String,
    /// `p:slab:3`, `m:beam:4`, `p:wall:2`.
    pub target: String,
    pub shape: GravityShape,
    pub src: String,
}

impl GravityLoad {
    pub fn part(&self) -> GravityPart {
        match self.category.as_str() {
            "permanent" => GravityPart::Permanent,
            "snow" => GravityPart::Snow,
            _ => GravityPart::Imposed,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gravity {
    pub loads: Vec<GravityLoad>,
    /// Loads of gravity cases this reader cannot take: points, filters, horizontal directions.
    pub unread: Vec<i64>,
}

fn down(dir: &str) -> Option<f64> {
    match dir {
        "-z" => Some(1.0),
        "z" => Some(-1.0),
        _ => {
            let v: Vec<f64> = serde_json::from_str(dir).ok()?;
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            (v.len() == 3 && v[0] == 0.0 && v[1] == 0.0 && n > 0.0).then(|| -v[2] / n)
        }
    }
}

impl Model {
    /// The caller resolves the queries before it calculates; a calculation never guesses them.
    pub fn set_load_filters(&self, mut filters: crate::LoadFilters) {
        for keys in filters.iter_mut().filter_map(|f| f.1.as_mut().ok()) {
            keys.sort();
            keys.dedup();
        }
        *self.load_filters.borrow_mut() = filters;
        self.load_filters_at.set(self.filters_mark());
    }

    fn filters_mark(&self) -> Option<crate::changes::ContentMark> {
        self.content_mark(&["calc_run", "calc_blob"]).ok()
    }

    /// The model is as it was when the filters were last resolved.
    pub fn load_filters_current(&self) -> bool {
        let at = self.load_filters_at.get();
        at.is_some() && at == self.filters_mark()
    }

    /// A stored run has to be judged and a filter load has to be resolved for that.
    pub fn needs_load_filters(&self) -> bool {
        let sql = "SELECT EXISTS(SELECT 1 FROM calc_run) AND EXISTS(SELECT 1 FROM load WHERE target LIKE 'filter:%')";
        let any = self.db.prepare_cached(sql).and_then(|mut s| s.query_row([], |r| r.get(0)));
        any.unwrap_or(false) && !self.load_filters_current()
    }

    /// What the query of a filter load hits in the model as it is now; none when that is not known.
    pub(crate) fn known_filter_hits(&self, query: &str) -> Option<Vec<String>> {
        let filters = self.load_filters.borrow();
        let keys = filters.iter().find(|f| f.0 == query)?.1.as_ref().ok()?;
        self.load_filters_current().then(|| keys.clone())
    }

    pub fn load_filters(&self) -> crate::LoadFilters {
        self.load_filters.borrow().clone()
    }

    /// Gravity loads entered on a filter: (load id, kind, query).
    fn gravity_filter_loads(&self) -> Vec<(i64, String, String)> {
        let cases = self.load_cases().unwrap_or_default();
        let gravity = |id: i64| {
            cases.iter().any(|c| {
                c.id == id && (c.category == "permanent" || c.category == "snow" || c.category.starts_with("imposed_"))
            })
        };
        self.loads(None)
            .unwrap_or_default()
            .into_iter()
            .filter(|l| gravity(l.lcase))
            .filter_map(|l| Some((l.id, l.kind.clone(), l.target.strip_prefix("filter:")?.to_string())))
            .collect()
    }

    /// The elements a filter load of `kind` acts on; none when the query was not run.
    fn filter_hits(&self, kind: &str, query: &str) -> Option<Vec<String>> {
        let filters = self.load_filters.borrow();
        let keys = filters.iter().find(|f| f.0 == query)?.1.as_ref().ok()?;
        let fits = |k: &&String| match kind {
            "area" => k.starts_with("p:slab:"),
            // columns and braces stay in: sizing names what it cannot carry
            "line" => k.starts_with("m:") || k.starts_with("p:wall:"),
            _ => true,
        };
        Some(keys.iter().filter(fits).cloned().collect())
    }

    /// Why a calculation must not run: a filter load whose query fails or hits nothing it can act on.
    pub fn filter_load_failure(&self) -> Option<String> {
        self.gravity_filter_loads().into_iter().find_map(|(id, kind, q)| {
            let why = match self.filter_hits(&kind, &q) {
                None => "cannot be resolved",
                Some(k) if k.is_empty() => "hits no element it can act on",
                Some(_) => return None,
            };
            Some(format!(
                "load #{id} is entered on the filter \"{q}\", which {why}: nothing was calculated, so that this load is not left out. Correct or delete that load"
            ))
        })
    }

    /// How many filter loads act in a calculation.
    pub fn filter_loads_acting(&self) -> usize {
        // what the reader lists as not taken (points, upward, local frame) does not count
        let taken: HashSet<i64> = self.gravity_loads().unwrap_or_default().loads.iter().map(|l| l.load_id).collect();
        let acts = |l: &(i64, String, String)| {
            taken.contains(&l.0) && self.filter_hits(&l.1, &l.2).is_some_and(|k| !k.is_empty())
        };
        self.gravity_filter_loads().iter().filter(|l| acts(l)).count()
    }

    /// Loads of the permanent, imposed and snow cases, one entry per load and target.
    pub fn gravity_loads(&self) -> Result<Gravity, Error> {
        let cases = self.load_cases()?;
        let mut out = Gravity::default();
        for l in self.loads(None)? {
            let Some(case) = cases.iter().find(|c| c.id == l.lcase) else { continue };
            let c = case.category.as_str();
            if !(c == "permanent" || c == "snow" || c.starts_with("imposed_")) {
                continue;
            }
            let num = |k: &str| l.value.get(k).and_then(J::as_f64);
            let sign = if l.frame == "local" { None } else { down(&l.dir) };
            let shape = sign.and_then(|s| match l.kind.as_str() {
                "area" => num("p").map(|p| GravityShape::Area(s * p)),
                "line" => num("q1").map(|q1| GravityShape::Line {
                    q1: s * q1,
                    q2: s * num("q2").unwrap_or(q1),
                    x1: num("x1").unwrap_or(0.0),
                    x2: num("x2"),
                }),
                _ => None,
            });
            let hits = l.target.strip_prefix("filter:").map(|q| self.filter_hits(&l.kind, q));
            let Some(shape) = shape.filter(|_| !matches!(hits, Some(None))) else {
                out.unread.push(l.id);
                continue;
            };
            let targets = match (hits.flatten(), serde_json::from_str::<J>(&l.target)) {
                (Some(keys), _) => keys,
                (None, Ok(J::Array(a))) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
                _ => vec![l.target.clone()],
            };
            for target in targets {
                out.loads.push(GravityLoad {
                    load_id: l.id,
                    case_id: case.id,
                    category: case.category.clone(),
                    target,
                    shape,
                    src: l.src.clone(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        BeamJoin, BeamSpec, BraceSpec, Clip, GravityShape, LayerSpec, Load, LoadCase, MemberShape, Model, PasteOpts,
        PlaceLevel, SlabSpec, Spacing, Target, WallSpec,
    };

    fn loaded() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let l1 = m.add_level("B", 3.0).unwrap();
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let slab = m.add_slab(&SlabSpec { level: l0, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let c = LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        let lcase = m.add_load_case(&c).unwrap();
        let l = Load {
            id: 0,
            lcase,
            kind: "area".into(),
            target: format!("p:slab:{slab}"),
            frame: "global".into(),
            dir: "-z".into(),
            value: serde_json::json!({"p": 2000.0}),
            grp: None,
            locked: false,
            src: "manual".into(),
            why: None,
        };
        m.add_load(&l).unwrap();
        (m, slab, l1)
    }

    #[test]
    fn a_deleted_slab_takes_its_loads_and_undo_brings_both_back() {
        let (mut m, slab, _) = loaded();
        let before = m.loads(None).unwrap();
        m.delete_slab(slab).unwrap();
        assert!(m.loads(None).unwrap().is_empty());
        m.undo().unwrap();
        assert_eq!(m.loads(None).unwrap(), before);
    }

    /// Stored loads in N: slab area by its outline, line loads over their own stretch.
    fn total(m: &Model) -> f64 {
        let length = |table: &str, id: &str| -> f64 {
            let sql = format!("SELECT ax, ay, bx, by FROM {table} WHERE id={id}");
            let p: (f64, f64, f64, f64) =
                m.db.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
            (p.2 - p.0).hypot(p.3 - p.1)
        };
        let one = |l: &crate::GravityLoad| {
            let (kind, id) = l.target.rsplit_once(':').unwrap();
            match l.shape {
                GravityShape::Area(p) => {
                    let rings = m.slab_rings(id.parse().unwrap()).unwrap();
                    let r = &rings[0];
                    let twice: f64 =
                        (0..r.len()).map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1).sum();
                    p * twice.abs() / 2.0
                }
                GravityShape::Line { q1, q2, x1, x2 } => {
                    let table = if kind == "p:wall" { "wall" } else { "beam" };
                    (q1 + q2) / 2.0 * (x2.unwrap_or_else(|| length(table, id)) - x1)
                }
            }
        };
        m.gravity_loads().unwrap().loads.iter().map(one).sum()
    }

    /// 2 kN/m2 on a 6 x 6 slab, 4 kN/m on a beam, on a wall and again from 1 m to 5 m of it:
    /// 72 + 24 + 24 + 16 = 136 kN.
    fn four_loads() -> (Model, i64, i64, i64, i64) {
        let (mut m, slab, l1) = loaded();
        let l0 = m.level_list().unwrap()[0].0;
        let wt = m.add_wall_type("W 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let wall = WallSpec {
            a: (0.0, 8.0),
            b: (6.0, 8.0),
            level: l0,
            base_offset: 0.0,
            height: 2.8,
            wall_type: wt,
            offset0: None,
        };
        let wall = m.add_wall(&wall).unwrap();
        let bt = m.add_member_type("B", &MemberShape::Rect { b: 0.25, h: 0.4 }, "Concrete").unwrap();
        let beam = BeamSpec {
            level: l0,
            member_type: bt,
            a: (0.0, 10.0, 3.0),
            b: (6.0, 10.0, 3.0),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
            top_level: None,
        };
        let beam = m.add_beam(&beam).unwrap();
        let lcase = m.load_cases().unwrap()[0].id;
        let first = m.loads(None).unwrap()[0].clone();
        for (target, value) in [
            (format!("m:beam:{beam}"), serde_json::json!({"q1": 4000.0})),
            (format!("p:wall:{wall}"), serde_json::json!({"q1": 4000.0})),
            (format!("p:wall:{wall}"), serde_json::json!({"q1": 4000.0, "x1": 1.0, "x2": 5.0})),
        ] {
            m.add_load(&Load { lcase, kind: "line".into(), target, value, ..first.clone() }).unwrap();
        }
        assert!((total(&m) - 136_000.0).abs() < 1.0, "{}", total(&m));
        (m, slab, wall, beam, l1)
    }

    fn all(slab: i64, wall: i64, beam: i64) -> [Target; 3] {
        [Target::Slab(slab), Target::Wall(wall), Target::Beam(beam)]
    }

    #[test]
    fn every_copy_carries_the_loads_and_undo_takes_them_back() {
        let (mut m, slab, wall, beam, l1) = four_loads();
        let ts = all(slab, wall, beam);
        let check = |m: &mut Model, times: f64, what: &str| {
            assert!((total(m) - times * 136_000.0).abs() < 1.0, "{what}: {}", total(m));
            m.undo().unwrap();
            assert!((total(m) - 136_000.0).abs() < 1.0, "undo of {what}: {}", total(m));
        };
        m.copy_elements(&ts, &[(20.0, 0.0)]).unwrap();
        check(&mut m, 2.0, "copy");
        m.mirror_elements(&ts, (20.0, 0.0), (20.0, 1.0), true).unwrap();
        check(&mut m, 2.0, "mirror copy");
        m.array_linear(&ts, 3, Spacing::Step((20.0, 0.0))).unwrap();
        check(&mut m, 3.0, "array");
        let clip = m.clip_copy(&[("slab", slab)]).unwrap();
        m.clip_paste_levels(&clip, &[l1]).unwrap();
        assert!((total(&m) - 208_000.0).abs() < 1.0, "storey copy: {}", total(&m));
        m.move_elements(&ts, (1.0, 1.0)).unwrap();
        assert!((total(&m) - 208_000.0).abs() < 1.0, "move: {}", total(&m));
    }

    #[test]
    fn a_point_load_goes_to_the_part_that_holds_it() {
        let (mut m, _, _, beam, _) = four_loads();
        let lcase = m.load_cases().unwrap()[0].id;
        let first = m.loads(None).unwrap()[0].clone();
        let value = serde_json::json!({"f": 5000.0, "x": 4.0});
        let l = Load { lcase, kind: "point".into(), target: format!("m:beam:{beam}"), value, ..first };
        m.add_load(&l).unwrap();
        let new = m.split_line("beam", beam, (2.0, 10.0)).unwrap();
        let points: Vec<Load> = m.loads(None).unwrap().into_iter().filter(|l| l.kind == "point").collect();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].target, format!("m:beam:{new}"));
        assert_eq!(points[0].value["x"].as_f64(), Some(2.0));
        // moment about the old start: the new part begins 2 m along
        assert_eq!(points[0].value["f"].as_f64().unwrap() * (2.0 + 2.0), 5000.0 * 4.0);
        // at the cut it stays on one part
        m.undo().unwrap();
        m.split_line("beam", beam, (4.0, 10.0)).unwrap();
        let points: Vec<Load> = m.loads(None).unwrap().into_iter().filter(|l| l.kind == "point").collect();
        assert_eq!(points.len(), 1);
        assert_eq!((points[0].target.clone(), points[0].value["x"].as_f64()), (format!("m:beam:{beam}"), Some(4.0)));
    }

    #[test]
    fn a_split_shares_the_loads_and_changes_no_total() {
        let (mut m, slab, wall, beam, _) = four_loads();
        let same = |m: &Model, rows: usize, what: &str| {
            assert!((total(m) - 136_000.0).abs() < 1.0, "{what}: {}", total(m));
            assert_eq!(m.loads(None).unwrap().len(), rows, "{what}");
        };
        m.split_slab(slab, (3.0, -1.0), (3.0, 7.0)).unwrap();
        same(&m, 5, "slab");
        m.undo().unwrap();
        same(&m, 4, "slab undone");
        m.split_wall_at(wall, (2.0, 8.0)).unwrap();
        same(&m, 6, "wall");
        m.undo().unwrap();
        same(&m, 4, "wall undone");
        m.split_wall(wall, 5.5).unwrap();
        same(&m, 5, "wall at its end part");
        m.undo().unwrap();
        same(&m, 4, "that undone");
        m.split_line("beam", beam, (2.0, 10.0)).unwrap();
        same(&m, 5, "beam");
        m.undo().unwrap();
        same(&m, 4, "beam undone");
    }

    #[test]
    fn a_sloped_brace_is_cut_along_its_length() {
        let (mut m, ..) = four_loads();
        let l0 = m.level_list().unwrap()[0].0;
        let mt = m.add_member_type("R", &MemberShape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap();
        let spec = BraceSpec {
            level: l0,
            member_type: mt,
            a: (0.0, 20.0, 0.0),
            b: (4.0, 20.0, 4.0),
            start: None,
            end: None,
            rotation: 0.0,
        };
        let brace = m.add_brace(&spec).unwrap();
        let lcase = m.load_cases().unwrap()[0].id;
        let first = m.loads(None).unwrap()[0].clone();
        let long = 4.0 * std::f64::consts::SQRT_2;
        for (kind, value) in
            [("point", serde_json::json!({"f": 5000.0, "x": 4.0})), ("line", serde_json::json!({"q1": 1000.0}))]
        {
            let l = Load { lcase, kind: kind.into(), target: format!("m:brace:{brace}"), value, ..first.clone() };
            m.add_load(&l).unwrap();
        }
        // cut at the plan middle: half of the length along
        let new = m.split_line("brace", brace, (2.0, 20.0)).unwrap();
        let (mut force, mut moment) = (0.0, 0.0);
        for l in m.loads(None).unwrap() {
            let start = if l.target == format!("m:brace:{new}") { long / 2.0 } else { 0.0 };
            if start == 0.0 && l.target != format!("m:brace:{brace}") {
                continue;
            }
            let num = |k: &str| l.value[k].as_f64();
            let (f, at) = if l.kind == "point" {
                (num("f").unwrap(), num("x").unwrap())
            } else {
                let (x1, x2) = (num("x1").unwrap_or(0.0), num("x2").unwrap_or(long / 2.0));
                (num("q1").unwrap() * (x2 - x1), (x1 + x2) / 2.0)
            };
            force += f;
            moment += f * (start + at);
        }
        assert!((force - (5000.0 + 1000.0 * long)).abs() < 0.1, "{force}");
        assert!((moment - (20_000.0 + 1000.0 * long * long / 2.0)).abs() < 0.5, "{moment}");
    }

    #[test]
    fn a_divided_wall_made_one_again_carries_the_same_loads() {
        let (mut m, _, wall, ..) = four_loads();
        let before = m.loads(None).unwrap();
        let parts = m.divide_wall(wall, 3).unwrap();
        let split = m.loads(None).unwrap();
        assert!(split.len() > before.len());
        m.unite_walls(&parts).unwrap();
        assert!((total(&m) - 136_000.0).abs() < 1.0, "{}", total(&m));
        let of = |m: &Model| {
            let on: Vec<_> = m.loads(None).unwrap().into_iter().filter(|l| l.target == format!("p:wall:{}", parts[0])).collect();
            let num = |l: &Load, k: &str| l.value[k].as_f64();
            let mut v: Vec<_> = on.iter().map(|l| (num(l, "x1").unwrap_or(0.0), num(l, "x2"), num(l, "q1"))).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v
        };
        // the whole length again, and 1 m to 5 m
        let got = of(&m);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0] == (0.0, None, Some(4000.0)), "{got:?}");
        assert!((got[1].0 - 1.0).abs() < 1e-6 && got[1].1.is_some_and(|x| (x - 5.0).abs() < 1e-6), "{got:?}");
        m.undo().unwrap();
        assert_eq!(m.loads(None).unwrap(), split);
    }

    /// Every command that makes an element out of another one; a new one belongs here.
    #[test]
    fn no_command_makes_an_element_and_drops_its_loads() {
        let (mut m, slab, wall, beam, l1) = four_loads();
        let ts = all(slab, wall, beam);
        let far = (20.0, 20.0);
        let check = |m: &mut Model, want: f64, what: &str| {
            assert!((total(m) - want).abs() < 1.0, "{what}: {} for {want}", total(m));
            m.undo().unwrap();
            assert!((total(m) - 136_000.0).abs() < 1.0, "undo of {what}: {}", total(m));
        };
        m.rotate_elements(&ts, far, 1.0, true).unwrap();
        check(&mut m, 272_000.0, "rotated copy");
        m.array_radial(&ts, 3, far, std::f64::consts::TAU).unwrap();
        check(&mut m, 408_000.0, "radial array");
        m.offset_wall(wall, 3.0, true).unwrap();
        check(&mut m, 176_000.0, "offset wall");
        m.divide_wall(wall, 3).unwrap();
        check(&mut m, 136_000.0, "divided wall");
        m.offset_line("beam", beam, 3.0, true).unwrap();
        check(&mut m, 160_000.0, "offset beam");
        m.divide_line("beam", beam, 3).unwrap();
        check(&mut m, 136_000.0, "divided beam");
        // cut and paste gives back what the cut took away
        let items = [("slab", slab), ("wall", wall), ("beam", beam)];
        let clip = m.clip_cut(&items).unwrap();
        assert!(total(&m).abs() < 1.0, "cut: {}", total(&m));
        m.undo().unwrap();
        assert!((total(&m) - 136_000.0).abs() < 1.0, "undo of cut: {}", total(&m));
        let clip_again = m.clip_cut(&items).unwrap();
        assert_eq!(clip.loads.len(), clip_again.loads.len());
        let back = Clip::from_text(&clip_again.to_text()).unwrap();
        let o = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(l1) };
        m.clip_paste(&back, &o).unwrap();
        assert!((total(&m) - 136_000.0).abs() < 1.0, "cut and paste: {}", total(&m));
    }

    #[test]
    fn a_group_places_its_loads_and_keeps_those_set_on_a_copy() {
        let (mut m, slab, _, _, _) = four_loads();
        let l0 = m.level_list().unwrap()[0].0;
        // the group is made before its member gets the load: a copy placed later still has it
        let slab_load = m.loads(None).unwrap()[0].clone();
        m.delete_load(slab_load.id, "manual").unwrap();
        let (group, inst) = m.group_create("G", &[("slab", slab)]).unwrap();
        m.add_load(&slab_load).unwrap();
        m.group_place(group, l0, 30.0, 30.0).unwrap();
        assert!((total(&m) - 208_000.0).abs() < 1.0, "placed: {}", total(&m));
        assert!(m.group_load_differences().unwrap().is_empty());
        let on_copy = m.loads(None).unwrap().into_iter().find(|l| l.kind == "area" && l.target != slab_load.target);
        let on_copy = on_copy.unwrap();
        m.delete_load(on_copy.id, "manual").unwrap();
        m.add_load(&Load { value: serde_json::json!({"p": 3000.0}), ..on_copy }).unwrap();
        m.group_finish_edit(inst, &[], &[]).unwrap();
        // 72 on the source, 108 by hand on the copy, 64 on the wall and the beam
        assert!((total(&m) - 244_000.0).abs() < 1.0, "updated: {}", total(&m));
        assert_eq!(m.group_load_differences().unwrap().len(), 1);
        // removed by hand on the copy: an update does not bring it back
        let by_hand = m.loads(None).unwrap().into_iter().find(|l| l.value["p"] == 3000.0).unwrap();
        m.delete_load(by_hand.id, "manual").unwrap();
        m.group_finish_edit(inst, &[], &[]).unwrap();
        assert!((total(&m) - 136_000.0).abs() < 1.0, "removed: {}", total(&m));
        assert_eq!(m.group_load_differences().unwrap().len(), 1);
    }

    #[test]
    fn in_another_project_a_load_finds_its_case_by_name_or_is_named() {
        let (mut m, slab, ..) = four_loads();
        let clip = m.clip_copy(&[("slab", slab)]).unwrap();
        let case = m.load_cases().unwrap()[0].clone();
        for (name, want) in [("Other", 0.0), (case.name.as_str(), 72_000.0)] {
            let mut to = Model::open(":memory:").unwrap();
            let level = to.add_level("A", 0.0).unwrap();
            // the first case takes the id the source load was in
            to.add_load_case(&LoadCase { name: "First".into(), ..case.clone() }).unwrap();
            to.add_load_case(&LoadCase { name: name.into(), ..case.clone() }).unwrap();
            let o = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(level) };
            let report = to.clip_paste(&Clip::from_text(&clip.to_text()).unwrap(), &o).unwrap();
            assert!((total(&to) - want).abs() < 1.0, "{name}: {}", total(&to));
            assert_eq!(report.skipped.iter().filter(|s| s.0 == "load").count(), usize::from(want == 0.0));
        }
    }

    #[test]
    fn an_arc_beam_is_cut_along_the_arc() {
        let (mut m, ..) = four_loads();
        let l0 = m.level_list().unwrap()[0].0;
        let bt = m.add_member_type("A", &MemberShape::Rect { b: 0.2, h: 0.3 }, "Concrete").unwrap();
        let spec = BeamSpec {
            level: l0,
            member_type: bt,
            a: (0.0, 30.0, 0.0),
            // the model has no sloped arc beams: an arc ends at one height
            b: (4.0, 30.0, 0.0),
            bulge: 1.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
            top_level: None,
        };
        let beam = m.add_beam(&spec).unwrap();
        let first = m.loads(None).unwrap()[0].clone();
        let value = serde_json::json!({"f": 5000.0, "x": 5.0});
        m.add_load(&Load { kind: "point".into(), target: format!("m:beam:{beam}"), value, ..first }).unwrap();
        m.divide_line("beam", beam, 2).unwrap();
        // half a circle of radius 2, cut in the middle of its length
        let half = std::f64::consts::PI;
        let point = m.loads(None).unwrap().into_iter().find(|l| l.kind == "point").unwrap();
        assert_ne!(point.target, format!("m:beam:{beam}"));
        assert!((point.value["x"].as_f64().unwrap() - (5.0 - half)).abs() < 1e-6, "{}", point.value);
    }

    #[test]
    fn a_group_update_carries_the_source_loads_to_untouched_copies_only() {
        let (mut m, slab, l1) = loaded();
        let l0 = m.level_list().unwrap()[0].0;
        let l2 = m.add_level("C", 6.0).unwrap();
        let first = m.loads(None).unwrap()[0].clone();
        let (group, source) = m.group_create("G", &[("slab", slab)]).unwrap();
        let one = m.group_place(group, l1, 30.0, 0.0).unwrap();
        let two = m.group_place(group, l2, 30.0, 0.0).unwrap();
        let of = |m: &Model, inst: i64| m.group_members(inst).unwrap()[0].1;
        // per storey, kN: what stands on the slab of each instance
        let kn = |m: &Model| {
            [source, one, two].map(|i| {
                let key = format!("p:slab:{}", of(m, i));
                let on = m.loads(None).unwrap().into_iter().filter(|l| l.target == key);
                on.map(|l| l.value["p"].as_f64().unwrap() * 36.0 / 1000.0).sum::<f64>().round()
            })
        };
        let area = |m: &Model, inst: i64, p: f64| Load {
            target: format!("p:slab:{}", of(m, inst)),
            value: serde_json::json!({ "p": p }),
            ..first.clone()
        };
        assert_eq!(kn(&m), [72.0, 72.0, 72.0]);
        // the second copy is altered by hand
        let mine = area(&m, two, 500.0);
        m.add_load(&mine).unwrap();
        assert_eq!(kn(&m), [72.0, 72.0, 90.0]);

        // added on the source
        let added = m.add_load(&area(&m, source, 1000.0)).unwrap();
        let sync = m.group_finish_edit(source, &[], &[]).unwrap();
        assert_eq!((sync.updated.as_slice(), sync.kept.as_slice()), ([one].as_slice(), [two].as_slice()));
        assert_eq!(kn(&m), [108.0, 108.0, 90.0]);
        m.undo().unwrap();
        assert_eq!(kn(&m), [108.0, 72.0, 90.0]);
        m.group_finish_edit(source, &[], &[]).unwrap();

        // changed
        m.delete_load(added, "manual").unwrap();
        let changed = m.add_load(&area(&m, source, 1500.0)).unwrap();
        m.group_finish_edit(source, &[], &[]).unwrap();
        assert_eq!(kn(&m), [126.0, 126.0, 90.0]);

        // deleted
        m.delete_load(changed, "manual").unwrap();
        let sync = m.group_finish_edit(source, &[], &[]).unwrap();
        assert_eq!(kn(&m), [72.0, 72.0, 90.0]);
        assert_eq!((sync.updated.as_slice(), sync.kept.as_slice()), ([one].as_slice(), [two].as_slice()));
    }

    #[test]
    fn a_pasted_group_copy_follows_later_source_loads() {
        let (mut m, slab, l1) = loaded();
        let (group, source) = m.group_create("G", &[("slab", slab)]).unwrap();
        let one = m.group_place(group, l1, 30.0, 0.0).unwrap();
        let member = m.group_members(one).unwrap()[0].clone();
        let l2 = m.add_level("C", 6.0).unwrap();
        let clip = m.clip_copy(&[("slab", member.1)]).unwrap();
        m.clip_paste(&clip, &crate::PasteOpts { dx: 0.0, dy: 20.0, level: crate::PlaceLevel::Base(l2) }).unwrap();
        let extra = crate::Load {
            target: format!("p:slab:{}", m.group_members(source).unwrap()[0].1),
            ..m.loads(None).unwrap()[0].clone()
        };
        m.add_load(&extra).unwrap();
        let sync = m.group_finish_edit(source, &[], &[]).unwrap();
        assert!(sync.kept.is_empty(), "no copy was altered by hand: {sync:?}");
        assert_eq!(sync.updated.len(), 2, "the placed and the pasted copy: {sync:?}");
        assert!(sync.updated.contains(&one));
    }
}
