// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Groups and pinning. A group definition is a clipboard snapshot (`Clip`) in `el_group.def`;
//! instance rows are ordinary elements, and `group_member.key` ties them to the definition row.
//! Editing a definition updates the live rows in place: ids do not change, so dimensions and tags
//! attached to an instance survive. Pinning uses temporary triggers: they catch every edit path
//! (grips, 3D, tools) and never end up in the model file.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, types::Value, Connection, OptionalExtension as _};

use crate::clip::{self, Clip, ClipInst, IdSet, PasteOpts, Paster, PlaceLevel, SnapOpts};
use crate::integrity::Issue;
use crate::modify::{Target, Xf};
use crate::ops::{Inv, Snapshots};
use crate::{Error, Model};

pub(crate) const PINNED_MSG: &str = "element is pinned";

/// Element position: when these columns change, a pinned element rejects the edit.
/// Heights that regeneration or a host may adjust are left out; heights only a hand edits are held.
/// `frot` is the real turn of a footing.
pub(crate) const PIN_TABLES: &[(&str, &[&str])] = &[
    ("wall", &["ax", "ay", "bx", "by", "bulge", "base_offset", "level"]),
    ("curtain_wall", &["ax", "ay", "bx", "by", "bulge", "base_offset", "level"]),
    ("room_sep", &["ax", "ay", "bx", "by", "level"]),
    ("col", &["x", "y", "tx", "ty", "rotation", "base_offset", "level"]),
    ("beam", &["ax", "ay", "az", "bx", "by", "bz", "bulge", "rotation", "level"]),
    ("comp", &["x", "y", "rotation", "mirror", "level"]),
    ("room", &["px", "py", "level"]),
    ("mep_run", &["points", "level"]),
    ("roof", &["ax", "ay", "bx", "by", "offset", "level"]),
    ("stair", &["x", "y", "angle", "base_offset", "level"]),
    ("opening", &["along", "wall"]),
    ("solid", &["plane", "level"]),
    ("mesh", &["positions", "level"]),
    ("mass", &["form", "level"]),
    ("grid", &["ax", "ay", "bx", "by", "bulge"]),
    ("level", &["elevation"]),
    ("ref_plane", &["ax", "ay", "bx", "by"]),
    ("iso_footing", &["x", "y", "frot", "level"]),
    ("strip_footing", &["ax", "ay", "bx", "by", "bulge", "level"]),
    ("brace", &["ax", "ay", "az", "bx", "by", "bz", "rotation", "level"]),
    ("truss", &["ax", "ay", "az", "bx", "by", "bz", "level"]),
    ("slab", &["offset", "level"]),
    ("ceiling", &["height", "level"]),
    ("shaft", &["base_offset", "level"]),
    ("raft", &["top_offset", "level"]),
    ("railing", &["level"]),
    ("beam_system", &["z", "level"]),
    ("toposolid", &["boundary"]),
    ("topo_region", &["ring"]),
    ("topo_pad", &["outline"]),
    ("skylight", &["x", "y"]),
    ("d_line", &["x1", "y1", "x2", "y2"]),
    ("d_polyline", &["block"]),
    ("d_arc", &["cx", "cy"]),
    ("d_text", &["x", "y"]),
    ("d_insert", &["x", "y"]),
];
/// (table, column, condition on the row `{r}`): the pin holds the column only while it is true,
/// otherwise the host moves it.
const PIN_FOLLOWS: &[(&str, &str, &str)] = &[
    ("brace", "az", "{r}.ref_a IS NULL"),
    ("brace", "bz", "{r}.ref_b IS NULL"),
    (
        "railing",
        "level",
        "{r}.stair IS NULL AND NOT EXISTS(SELECT 1 FROM main.railing_host h WHERE h.railing={r}.id)",
    ),
];
/// An edit that rewrites the whole row (INSERT OR REPLACE) fires no update trigger, so an insert
/// trigger holds the place too. Not for runs: the merge of an import decides about their place.
const PIN_FREE_REWRITE: &str = "mep_run";
/// Contours: (vertices, parent column, parent table).
pub(crate) const PIN_VERTICES: &[(&str, &str, &str)] = &[
    ("slab_vertex", "slab", "slab"),
    ("ceiling_vertex", "ceiling", "ceiling"),
    ("roof_vertex", "roof", "roof"),
    ("shaft_vertex", "shaft", "shaft"),
    ("railing_vertex", "railing", "railing"),
    ("raft_vertex", "raft", "raft"),
    ("beam_system_vertex", "sys", "beam_system"),
    ("topo_point", "topo", "toposolid"),
    ("d_vertex", "polyline", "d_polyline"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct GroupInfo {
    pub id: i64,
    pub name: String,
    pub rev: i64,
    pub instances: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstInfo {
    pub id: i64,
    pub group: i64,
    pub level: i64,
    pub x: f64,
    pub y: f64,
}

fn invalid<T>(m: &str) -> Result<T, Error> {
    Err(Error::Invalid(m.to_string()))
}

/// Schema step 33; additive.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS el_group(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
            def TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS group_inst(id INTEGER PRIMARY KEY, grp INTEGER NOT NULL,
            level INTEGER NOT NULL, x REAL NOT NULL, y REAL NOT NULL);
         CREATE TABLE IF NOT EXISTS group_member(inst INTEGER NOT NULL, kind TEXT NOT NULL,
            ref INTEGER NOT NULL, key INTEGER NOT NULL, PRIMARY KEY(kind, ref));
         CREATE INDEX IF NOT EXISTS group_member_inst ON group_member(inst);
         CREATE TABLE IF NOT EXISTS el_pin(kind TEXT NOT NULL, ref INTEGER NOT NULL,
            PRIMARY KEY(kind, ref));
         CREATE TABLE IF NOT EXISTS group_load_base(inst INTEGER PRIMARY KEY, loads TEXT NOT NULL);",
    )?;
    // turn of an instance against its definition: flip (mirror) first, then rotate, about (x, y)
    for (c, def) in [("rot", "REAL NOT NULL DEFAULT 0"), ("mirror", "INTEGER NOT NULL DEFAULT 0")] {
        if !table_cols(db, "group_inst")?.iter().any(|x| x == c) {
            db.execute_batch(&format!("ALTER TABLE group_inst ADD COLUMN {c} {def}"))?;
        }
    }
    Ok(())
}

/// Schema step 43: parameter locks `param_lock` (additive). Project settings, not content:
/// compare, merge and the content hash skip the table; a pasted copy is never locked.
pub(crate) fn migrate_locks(db: &Connection) -> Result<(), Error> {
    db.execute_batch(LOCK_SQL)?;
    Ok(())
}

pub(crate) fn has_table(db: &Connection, t: &str) -> Result<bool, Error> {
    let n: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [t],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

pub(crate) fn table_cols(db: &Connection, t: &str) -> Result<Vec<String>, Error> {
    let mut st = db.prepare(&format!("PRAGMA table_info({t})"))?;
    let v = st
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Trigger condition: a held column leaves the value it had in row `was`.
fn place_changed(table: &str, col: &str, was: &str) -> String {
    let host = PIN_FOLLOWS.iter().find(|f| f.0 == table && f.1 == col);
    let free = host.map_or(String::new(), |f| format!(" AND {}", f.2.replace("{r}", was)));
    format!("(NEW.{col} IS NOT {was}.{col}{free})")
}

/// Per-connection triggers: without them pinning has no effect; with them the file hash is unchanged.
pub(crate) fn pin_triggers(db: &Connection) -> Result<(), Error> {
    let mut sql = String::new();
    for (t, cols) in PIN_TABLES.iter().chain(clip::reg::LANE_PINS) {
        if !has_table(db, t)? {
            continue;
        }
        let raise = format!("BEGIN SELECT RAISE(ABORT,'{PINNED_MSG}: {t}'); END;");
        let have = table_cols(db, t)?;
        let cols: Vec<&str> = cols
            .iter()
            .copied()
            .filter(|c| have.iter().any(|h| h == c))
            .collect();
        let pinned = format!("EXISTS(SELECT 1 FROM el_pin WHERE kind='{t}' AND ref=OLD.id)");
        if !cols.is_empty() {
            let changed = cols
                .iter()
                .map(|c| place_changed(t, c, "OLD"))
                .collect::<Vec<_>>()
                .join(" OR ");
            sql += &format!(
                "CREATE TEMP TRIGGER IF NOT EXISTS ddc_pin_{t}_u BEFORE UPDATE OF {} ON main.{t} \
                 WHEN ({changed}) AND {pinned} {raise}",
                cols.join(",")
            );
            if *t != PIN_FREE_REWRITE {
                let moved = cols
                    .iter()
                    .map(|c| place_changed(t, c, "o"))
                    .collect::<Vec<_>>()
                    .join(" OR ");
                sql += &format!(
                    "CREATE TEMP TRIGGER IF NOT EXISTS ddc_pin_{t}_i BEFORE INSERT ON main.{t} \
                     WHEN EXISTS(SELECT 1 FROM el_pin WHERE kind='{t}' AND ref=NEW.id) AND \
                     EXISTS(SELECT 1 FROM main.{t} o WHERE o.id=NEW.id AND ({moved})) {raise}"
                );
            }
        }
        sql += &format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS ddc_pin_{t}_d BEFORE DELETE ON main.{t} \
             WHEN {pinned} {raise}"
        );
    }
    for (v, owner, parent) in PIN_VERTICES {
        if !has_table(db, v)? {
            continue;
        }
        let raise = format!("BEGIN SELECT RAISE(ABORT,'{PINNED_MSG}: {parent}'); END;");
        let mut pinned =
            format!("EXISTS(SELECT 1 FROM el_pin WHERE kind='{parent}' AND ref=OLD.{owner})");
        if *parent == "railing" {
            // a derived path follows its host; editing it by hand is refused where it is written
            pinned += " AND NOT EXISTS(SELECT 1 FROM main.railing_host h WHERE h.railing=OLD.railing)";
        }
        sql += &format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS ddc_pin_{v}_u BEFORE UPDATE ON main.{v} WHEN {pinned} {raise}\
             CREATE TEMP TRIGGER IF NOT EXISTS ddc_pin_{v}_d BEFORE DELETE ON main.{v} WHEN {pinned} {raise}"
        );
    }
    db.execute_batch(&sql)?;
    Ok(())
}

/// What the pins hold now: pinned element to the values of its held columns and of its outline.
pub(crate) fn held_rows(
    db: &Connection,
) -> Result<std::collections::HashMap<(String, i64), Vec<Vec<Value>>>, Error> {
    let pins: Vec<(String, i64)> = db
        .prepare_cached("SELECT kind,ref FROM el_pin")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let read = |sql: &str, id: i64| -> Result<Vec<Vec<Value>>, Error> {
        let mut st = db.prepare_cached(sql)?;
        let n = st.column_count();
        let rows = st
            .query_map([id], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    };
    let mut out = std::collections::HashMap::new();
    for (kind, id) in pins {
        let mut vals = vec![];
        for (t, cols) in PIN_TABLES.iter().chain(clip::reg::LANE_PINS) {
            if *t != kind.as_str() || !has_table(db, t)? {
                continue;
            }
            let have = table_cols(db, t)?;
            let mut cols: Vec<&str> =
                cols.iter().copied().filter(|c| have.iter().any(|h| h == c)).collect();
            cols.insert(0, "id");
            vals.extend(read(&format!("SELECT {} FROM {t} WHERE id=?1", cols.join(",")), id)?);
        }
        for (v, owner, parent) in PIN_VERTICES {
            if *parent == kind.as_str() && has_table(db, v)? {
                vals.extend(read(&format!("SELECT * FROM {v} WHERE {owner}=?1 ORDER BY rowid"), id)?);
            }
        }
        out.insert((kind, id), vals);
    }
    Ok(out)
}

/// Whether the element is pinned: batch paths skip such rows instead of failing the whole operation.
pub(crate) fn is_pinned_in(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    let n: i64 = db
        .prepare_cached("SELECT count(*) FROM el_pin WHERE kind=?1 AND ref=?2")?
        .query_row(params![kind, id], |r| r.get(0))?;
    Ok(n > 0)
}

/// Deleting the element would hit a pin: on the element itself or on something hosted on it.
pub(crate) fn pin_blocks_delete(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    if is_pinned_in(db, kind, id)? {
        return Ok(true);
    }
    if crate::edge_host::host_kind(kind).is_some() {
        for r in crate::edge_host::hosted_on(db, kind, id)? {
            if is_pinned_in(db, "railing", r)? {
                return Ok(true);
            }
        }
    }
    let hosted: &[(&str, &str)] = match kind {
        "wall" => &[("opening", "wall"), ("comp", "host_wall")],
        "slab" => &[("comp", "host_slab")],
        "ceiling" => &[("comp", "host_ceiling")],
        "roof" => &[("comp", "host_roof")],
        _ => &[],
    };
    for (t, col) in hosted {
        let n: i64 = db
            .prepare_cached(&format!(
                "SELECT count(*) FROM el_pin p JOIN {t} c ON c.id=p.ref WHERE p.kind='{t}' AND c.{col}=?1"
            ))?
            .query_row([id], |r| r.get(0))?;
        if n > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Member rows of deleted elements and emptied instances are removed in the same journal entry.
pub(crate) fn after_op(db: &Connection, mut inv: Inv) -> Result<Inv, Error> {
    let any: i64 = db.query_row("SELECT EXISTS(SELECT 1 FROM group_inst)", [], |r| r.get(0))?;
    if any == 0 {
        return Ok(inv);
    }
    let kinds: Vec<String> = {
        let mut st = db.prepare("SELECT DISTINCT kind FROM group_member")?;
        let v = st
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    for k in kinds {
        if !has_table(db, &k)? {
            continue;
        }
        let gone: Vec<(i64, i64, i64, i64)> = {
            let mut st = db.prepare(&format!(
                "SELECT rowid,inst,ref,key FROM group_member WHERE kind=?1 AND ref NOT IN (SELECT id FROM {k})"
            ))?;
            let v = st
                .query_map([&k], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        for (rowid, inst, rf, key) in gone {
            inv = inv.sql(
                "INSERT OR REPLACE INTO group_member(rowid,inst,kind,ref,key) VALUES (?1,?2,?3,?4,?5)",
                vec![
                    Value::Integer(rowid),
                    Value::Integer(inst),
                    Value::Text(k.clone()),
                    Value::Integer(rf),
                    Value::Integer(key),
                ],
            );
            db.execute("DELETE FROM group_member WHERE rowid=?1", [rowid])?;
        }
    }
    let empty: Vec<i64> = {
        let mut st = db.prepare(
            "SELECT id FROM group_inst WHERE id NOT IN (SELECT inst FROM group_member) \
             OR level NOT IN (SELECT id FROM level)",
        )?;
        let v = st
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    for id in empty {
        inv = inv.restore(db, "group_member", "inst", id)?;
        inv = inv.restore(db, "group_inst", "id", id)?;
        inv = drop_values(db, id, inv)?;
        db.execute("DELETE FROM group_member WHERE inst=?1", [id])?;
        db.execute("DELETE FROM group_inst WHERE id=?1", [id])?;
    }
    Ok(inv)
}

pub(crate) fn issues(db: &Connection) -> Result<Vec<Issue>, Error> {
    let mut out = vec![];
    let mut add = |table: &str, id: i64, problem: &str| {
        out.push(Issue {
            table: table.into(),
            id,
            problem: problem.into(),
        });
    };
    for (sql, table, problem) in [
        (
            "SELECT rowid FROM group_inst WHERE grp NOT IN (SELECT id FROM el_group)",
            "group_inst",
            "instance of a missing group",
        ),
        (
            "SELECT rowid FROM group_inst WHERE level NOT IN (SELECT id FROM level)",
            "group_inst",
            "instance on a missing level",
        ),
        (
            "SELECT rowid FROM group_member WHERE inst NOT IN (SELECT id FROM group_inst)",
            "group_member",
            "member of a missing instance",
        ),
    ] {
        let mut st = db.prepare(sql)?;
        for id in st.query_map([], |r| r.get::<_, i64>(0))? {
            add(table, id?, problem);
        }
    }
    for (table, sql) in [
        ("group_member", "SELECT DISTINCT kind FROM group_member"),
        ("el_pin", "SELECT DISTINCT kind FROM el_pin"),
    ] {
        let kinds: Vec<String> = {
            let mut st = db.prepare(sql)?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        for k in kinds {
            let exists = has_table(db, &k)?;
            let query = if exists {
                format!(
                    "SELECT rowid FROM {table} WHERE kind=?1 AND ref NOT IN (SELECT id FROM {k})"
                )
            } else {
                format!("SELECT rowid FROM {table} WHERE kind=?1")
            };
            let mut st = db.prepare(&query)?;
            for id in st.query_map([&k], |r| r.get::<_, i64>(0))? {
                add(table, id?, "reference to a missing element");
            }
        }
    }
    Ok(out)
}

/// Turn of an instance against its definition: `rot` radians after a flip across the vertical
/// axis through the anchor when `mirror`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turned {
    pub inst: i64,
    pub anchor: (f64, f64),
    pub rot: f64,
    pub mirror: bool,
}

impl Turned {
    pub(crate) fn xf(&self) -> Xf {
        Xf::about(self.anchor, self.rot, self.mirror)
    }
}

fn turned_row(db: &Connection, inst: i64) -> Result<Turned, Error> {
    Ok(db.query_row(
        "SELECT x,y,rot,mirror FROM group_inst WHERE id=?1",
        [inst],
        |r| {
            Ok(Turned {
                inst,
                anchor: (r.get(0)?, r.get(1)?),
                rot: r.get(2)?,
                mirror: r.get::<_, i64>(3)? != 0,
            })
        },
    )?)
}

/// Instances of a group that are rotated or mirrored against the definition.
fn turned_of(db: &Connection, group: i64) -> Result<Vec<Turned>, Error> {
    let ids: Vec<i64> = {
        let mut st = db.prepare(
            "SELECT id FROM group_inst WHERE grp=?1 AND (rot<>0 OR mirror<>0) ORDER BY id",
        )?;
        let v = st
            .query_map([group], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    ids.into_iter().map(|i| turned_row(db, i)).collect()
}

/// Instances turned by rotating or mirroring `ts`: a member alone cannot be turned, because the
/// instance would no longer match its definition; a whole instance can. A copy leaves instances alone.
pub(crate) fn whole_instances(
    db: &Connection,
    ts: &[Target],
    copy: bool,
) -> Result<Vec<i64>, Error> {
    if copy {
        return Ok(vec![]);
    }
    let picked: HashSet<(&str, i64)> = ts.iter().map(|t| crate::modify::table_of(*t)).collect();
    let mut st = db.prepare_cached("SELECT inst FROM group_member WHERE kind=?1 AND ref=?2")?;
    let mut insts: Vec<i64> = vec![];
    for (k, id) in &picked {
        if let Ok(i) = st.query_row(params![k, id], |r| r.get::<_, i64>(0)) {
            if !insts.contains(&i) {
                insts.push(i);
            }
        }
    }
    insts.sort_unstable();
    for i in &insts {
        let left: Vec<(String, i64, i64)> = members_of(db, *i)?
            .into_iter()
            .filter(|(k, r, _)| !picked.contains(&(k.as_str(), *r)) && !rides(db, &picked, k, *r))
            .collect();
        if left.iter().any(|(k, r, _)| crate::modify::target_in(k, *r).is_some()) {
            return invalid(
                "group members cannot be rotated or mirrored alone: select the whole group or ungroup first",
            );
        }
        // it cannot be selected either: selecting the whole group would not help
        if let Some((k, r, _)) = left.first() {
            return invalid(&format!("group: {k} {r} stands on an element outside the group and cannot go along: ungroup first"));
        }
    }
    Ok(insts)
}

/// What stands on an element of the selection goes along with it: a door, a component, a gutter or
/// skirting on all its hosts, a soffit, a skylight, insulation with its drains, a railing.
pub(crate) fn rides(db: &Connection, picked: &HashSet<(&str, i64)>, kind: &str, id: i64) -> bool {
    let (on, sql) = match kind {
        "opening" => ("wall", "SELECT wall FROM opening WHERE id=?1"),
        "comp" => ("wall", "SELECT host_wall FROM comp WHERE id=?1"),
        "soffit" => ("roof", "SELECT roof FROM soffit WHERE id=?1"),
        "skylight" => ("roof", "SELECT roof FROM skylight WHERE id=?1"),
        "roof_taper" => ("slab", "SELECT slab FROM roof_taper WHERE id=?1"),
        "roof_drain" => ("slab", "SELECT t.slab FROM roof_drain d JOIN roof_taper t ON t.id=d.taper WHERE d.id=?1"),
        "railing" => return matches!(crate::edge_host::host_of(db, id), Ok(Some(h)) if picked.contains(&h)),
        "sweep" => {
            let row = db.query_row("SELECT host_kind,hosts FROM sweep WHERE id=?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            });
            let Ok((on, hosts)) = row else { return false };
            let hosts: Vec<i64> = serde_json::from_str(&hosts).unwrap_or_default();
            return !hosts.is_empty() && hosts.iter().all(|h| picked.contains(&(on.as_str(), *h)));
        }
        _ => return false,
    };
    let host = db.query_row(sql, [id], |x| x.get::<_, Option<i64>>(0)).ok().flatten();
    host.is_some_and(|h| picked.contains(&(on, h)))
}

/// Instances that `ts` move as a whole. What cannot be chosen by itself follows its host.
fn carried_whole(db: &Connection, ts: &[Target]) -> Result<Vec<i64>, Error> {
    if !has_table(db, "group_member")? {
        return Ok(vec![]);
    }
    let picked: HashSet<(&str, i64)> = ts.iter().map(|t| crate::modify::table_of(*t)).collect();
    let mut st = db.prepare_cached("SELECT inst FROM group_member WHERE kind=?1 AND ref=?2")?;
    let mut insts = std::collections::BTreeSet::new();
    for (k, id) in &picked {
        insts.extend(st.query_row(params![k, id], |r| r.get::<_, i64>(0)).optional()?);
    }
    let mut out = vec![];
    for i in insts {
        let stays = members_of(db, i)?.into_iter().any(|(k, r, _)| {
            !picked.contains(&(k.as_str(), r)) && !rides(db, &picked, &k, r) && crate::modify::target_in(&k, r).is_some()
        });
        if !stays {
            out.push(i);
        }
    }
    Ok(out)
}

/// The anchors of the instances that `ts` move as a whole go along by `by`.
pub(crate) fn note_move(db: &Connection, s: &mut Snapshots, ts: &[Target], by: P) -> Result<(), Error> {
    for i in carried_whole(db, ts)? {
        s.save(db, "group_inst", "id", i)?;
        db.execute("UPDATE group_inst SET x=x+?2,y=y+?3 WHERE id=?1", params![i, by.0, by.1])?;
    }
    Ok(())
}

/// Records a turn applied to whole instances: the anchor moves and the turn composes.
pub(crate) fn note_turn(
    db: &Connection,
    s: &mut Snapshots,
    insts: &[i64],
    xf: &Xf,
) -> Result<(), Error> {
    for i in insts {
        let t = turned_row(db, *i)?;
        let (a, b) = (xf.m, t.xf().m);
        let m = [
            [
                a[0][0] * b[0][0] + a[0][1] * b[1][0],
                a[0][0] * b[0][1] + a[0][1] * b[1][1],
            ],
            [
                a[1][0] * b[0][0] + a[1][1] * b[1][0],
                a[1][0] * b[0][1] + a[1][1] * b[1][1],
            ],
        ];
        let mirror = m[0][0] * m[1][1] - m[0][1] * m[1][0] < 0.0;
        let rot = if mirror {
            (-m[1][0]).atan2(-m[0][0])
        } else {
            m[1][0].atan2(m[0][0])
        };
        let c = xf.p(t.anchor);
        s.save(db, "group_inst", "id", *i)?;
        db.execute(
            "UPDATE group_inst SET x=?2,y=?3,rot=?4,mirror=?5 WHERE id=?1",
            params![i, c.0, c.1, rot, mirror as i64],
        )?;
    }
    Ok(())
}

/// A copy of a whole instance is an instance of the same group. `pairs` are (table, original,
/// copy) of everything just copied by `xf`.
pub(crate) fn copied(db: &Connection, s: &mut Snapshots, pairs: &[(&str, i64, i64)], xf: &Xf) -> Result<(), Error> {
    if !has_table(db, "group_member")? {
        return Ok(());
    }
    let twin: HashMap<(&str, i64), i64> = pairs.iter().map(|p| ((p.0, p.1), p.2)).collect();
    let mut find = db.prepare_cached("SELECT inst FROM group_member WHERE kind=?1 AND ref=?2")?;
    let mut insts = std::collections::BTreeSet::new();
    for (k, old, _) in pairs {
        let found = find.query_row(params![k, old], |r| r.get::<_, i64>(0));
        if let Ok(i) = found {
            insts.insert(i);
        }
    }
    for inst in insts {
        let ms = members_of(db, inst)?;
        let twin_of = |k: &str, id: i64| twin.get(&(k, id)).copied();
        let mut all: Vec<(&str, i64, i64)> = vec![];
        let mut part = false;
        for (k, id, key) in &ms {
            let n = match twin_of(k.as_str(), *id) {
                Some(n) => Some(n),
                None => clip::twin_child(db, k, *id, &twin_of)?,
            };
            // an element that could have been chosen was not: this is a copy of elements, not of a group
            part |= n.is_none() && crate::modify::target_in(k, *id).is_some();
            all.extend(n.map(|n| (k.as_str(), n, *key)));
        }
        if all.len() < ms.len() {
            if !part {
                note_loose(db, inst)?;
            }
            continue;
        }
        for t in ["group_inst", "group_member", "group_load_base", "pparam_val"] {
            if has_table(db, t)? {
                s.watermark(db, t)?;
            }
        }
        db.execute(
            "INSERT INTO group_inst(grp,level,x,y,rot,mirror) SELECT grp,level,x,y,rot,mirror FROM group_inst WHERE id=?1",
            [inst],
        )?;
        let new = db.last_insert_rowid();
        for (k, r, key) in all {
            db.execute(
                "INSERT OR IGNORE INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?4)",
                params![new, k, r, key],
            )?;
        }
        db.execute(
            "INSERT OR IGNORE INTO group_load_base(inst,loads) SELECT ?2,loads FROM group_load_base WHERE inst=?1",
            [inst, new],
        )?;
        if has_table(db, "pparam_val")? {
            db.execute(
                "INSERT OR IGNORE INTO pparam_val(param,kind,ref,value) \
                 SELECT param,kind,?2,value FROM pparam_val WHERE kind='group_inst' AND ref=?1",
                [inst, new],
            )?;
        }
        note_turn(db, s, &[new], xf)?;
    }
    Ok(())
}

/// Notes a copied instance that stays loose elements, for [`Model::take_loose_groups`].
fn note_loose(db: &Connection, inst: i64) -> Result<(), Error> {
    note_name(db, "ddc_loose_group", inst)
}

/// Notes the name of the group of `inst` in the temporary table `t`.
fn note_name(db: &Connection, t: &str, inst: i64) -> Result<(), Error> {
    db.execute_batch(&format!("CREATE TEMP TABLE IF NOT EXISTS {t}(name TEXT PRIMARY KEY)"))?;
    db.execute(
        &format!(
            "INSERT OR IGNORE INTO temp.{t}(name) \
             SELECT g.name FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1"
        ),
        [inst],
    )?;
    Ok(())
}

/// A copy `new` made beside the group member `of`: a member as well while its instance `open` is
/// edited (its key is that of `of`, negative, as in [`parts_join`]), else noted for
/// [`Model::take_loose_copies`].
pub(crate) fn copy_joins(
    db: &Connection,
    s: &mut Snapshots,
    open: Option<i64>,
    of: (&str, i64),
    new: (&str, i64),
) -> Result<(), Error> {
    if !has_table(db, "group_member")? {
        return Ok(());
    }
    let sql = "SELECT inst,key FROM group_member WHERE kind=?1 AND ref=?2";
    let row: Option<(i64, i64)> = db.query_row(sql, params![of.0, of.1], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((inst, key)) = row else { return Ok(()) };
    if open != Some(inst) {
        return note_name(db, "ddc_loose_copy", inst);
    }
    s.watermark(db, "group_member")?;
    db.execute(
        "INSERT OR IGNORE INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?4)",
        params![inst, new.0, new.1, -key.abs()],
    )?;
    Ok(())
}

/// The groups [`note_loose`] noted in the operation just written; the notes go with it.
pub(crate) fn drain_loose(db: &Connection) -> Vec<String> {
    drain_names(db, "ddc_loose_group")
}

/// The groups [`copy_joins`] noted in the operation just written; the notes go with it.
pub(crate) fn drain_loose_copies(db: &Connection) -> Vec<String> {
    drain_names(db, "ddc_loose_copy")
}

fn drain_names(db: &Connection, t: &str) -> Vec<String> {
    let read = || -> rusqlite::Result<Vec<String>> {
        let mut st = db.prepare(&format!("SELECT name FROM temp.{t} ORDER BY name"))?;
        let names = st.query_map([], |r| r.get(0))?.collect();
        names
    };
    let names = read().unwrap_or_default();
    if !names.is_empty() {
        let _ = db.execute(&format!("DELETE FROM temp.{t}"), []);
    }
    names
}

/// Turns the members of an instance by `xf` (kinds that cannot turn refuse).
fn turn_instance(db: &Connection, s: &mut Snapshots, inst: i64, xf: &Xf) -> Result<(), Error> {
    let ms: Vec<(String, i64)> = members_of(db, inst)?
        .into_iter()
        .map(|m| (m.0, m.1))
        .collect();
    crate::modify::turn_members(db, s, &ms, xf)
}

/// Parameter values of an instance go with it (undo brings them back).
fn drop_values(db: &Connection, inst: i64, inv: Inv) -> Result<Inv, Error> {
    let inv = inv.restore_where(
        db,
        "pparam_val",
        "kind='group_inst' AND ref=?1",
        &[Value::Integer(inst)],
    )?;
    db.execute("DELETE FROM pparam_val WHERE kind='group_inst' AND ref=?1", [inst])?;
    let inv = inv.restore(db, "group_load_base", "inst", inst)?;
    db.execute("DELETE FROM group_load_base WHERE inst=?1", [inst])?;
    Ok(inv)
}

/// The edited instance is the source: it has what it carries.
fn receive_source(db: &Connection, s: &mut Snapshots, inst: i64) -> Result<(), Error> {
    let members: Vec<(String, i64)> = members_of(db, inst)?.into_iter().map(|m| (m.0, m.1)).collect();
    crate::floor_loads::receive(db, s, inst, &members)
}

/// Parts cut off element `of` while its instance `open` is edited are members of it: finishing the
/// edit gives them to every instance. Until then a part has no row in the definition: its key is
/// that of `of`, negative.
pub(crate) fn parts_join(
    db: &Connection,
    s: &mut Snapshots,
    open: Option<i64>,
    (kind, of): (&str, i64),
    parts: &[i64],
) -> Result<(), Error> {
    if !has_table(db, "group_member")? {
        return Ok(());
    }
    // only with all its parts does a cut member still show where its instance stands
    let sql = "SELECT inst,key FROM group_member WHERE kind=?1 AND ref=?2";
    let row: Option<(i64, i64)> = db.query_row(sql, params![kind, of], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if let Some((i, key)) = row {
        let cut: Vec<(String, i64, i64)> = parts.iter().map(|p| (kind.to_string(), *p, -key.abs())).collect();
        if let Some((at, level)) = settled(db, i, &cut)? {
            s.save(db, "group_inst", "id", i)?;
            write_stand(db, i, at, level)?;
        }
    }
    let Some(inst) = open else { return Ok(()) };
    let sql = "SELECT key FROM group_member WHERE inst=?1 AND kind=?2 AND ref=?3";
    let key: Option<i64> = db.query_row(sql, params![inst, kind, of], |r| r.get(0)).optional()?;
    let Some(key) = key else { return Ok(()) };
    s.watermark(db, "group_member")?;
    for p in parts {
        db.execute(
            "INSERT OR IGNORE INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?4)",
            params![inst, kind, p, -key.abs()],
        )?;
    }
    Ok(())
}

fn members_of(db: &Connection, inst: i64) -> Result<Vec<(String, i64, i64)>, Error> {
    let mut st =
        db.prepare_cached("SELECT kind,ref,key FROM group_member WHERE inst=?1 ORDER BY rowid")?;
    let v = st
        .query_map([inst], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// The snapshot includes instances selected in full: pasting creates new instances.
pub(crate) fn snapshot_instances(
    db: &Connection,
    clip: &mut Clip,
    set: &IdSet,
) -> Result<(), Error> {
    let rows: Vec<(i64, String, f64, f64, i64, String, f64, bool)> = {
        let mut st = db.prepare(
            "SELECT i.id,g.name,i.x,i.y,i.level,g.def,i.rot,i.mirror<>0 FROM group_inst i JOIN el_group g ON g.id=i.grp ORDER BY i.id",
        )?;
        let v = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    for (id, group, x, y, level, def, rot, mirror) in rows {
        let members = members_of(db, id)?;
        if !members.is_empty() && members.iter().all(|m| clip::contains(set, &m.0, m.1)) {
            clip.instances.push(ClipInst {
                group,
                def,
                level,
                at: (x, y),
                rot,
                mirror,
                members,
            });
        }
    }
    Ok(())
}

/// New instances for the snapshot's instances; another model also receives the definition.
pub(crate) fn paste_instances(
    db: &Connection,
    snaps: &mut Snapshots,
    clip: &Clip,
    p: &Paster,
    o: &PasteOpts,
) -> Result<(), Error> {
    let foreign = !clip::same_project(db, clip)?;
    for ci in &clip.instances {
        let new: Vec<(&str, i64, i64)> = ci
            .members
            .iter()
            .filter_map(|m| {
                p.map
                    .get(&m.0)
                    .and_then(|x| x.get(&m.1))
                    .map(|n| (m.0.as_str(), *n, m.2))
            })
            .collect();
        let Some(level) = p.level_of(ci.level) else {
            continue;
        };
        if new.is_empty() {
            continue;
        }
        let def = if foreign { def_from(&ci.def, &clip.project) } else { ci.def.clone() };
        let grp = ensure_group(db, &ci.group, &def)?;
        db.execute(
            "INSERT INTO group_inst(grp,level,x,y,rot,mirror) VALUES (?1,?2,?3,?4,?5,?6)",
            params![grp, level, ci.at.0 + o.dx, ci.at.1 + o.dy, ci.rot, ci.mirror as i64],
        )?;
        let inst = db.last_insert_rowid();
        let mut member = db.prepare_cached(
            "INSERT OR IGNORE INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?4)",
        )?;
        for (k, r, key) in &new {
            member.execute(params![inst, k, r, key])?;
        }
        let members: Vec<(String, i64)> = new.iter().map(|m| (m.0.to_string(), m.1)).collect();
        crate::floor_loads::receive(db, snaps, inst, &members)?;
    }
    Ok(())
}

/// A definition taken into another model keeps the source's token, so its rows are remapped
/// there as any paste from that project.
fn def_from(def: &str, source: &str) -> String {
    match Clip::from_text(def) {
        Some(mut c) if c.project == clip::THIS_MODEL => {
            c.project = source.to_string();
            c.to_text()
        }
        _ => def.to_string(),
    }
}

/// A group with the same definition, or a new one; a foreign definition with the same name gets a suffix.
fn ensure_group(db: &Connection, name: &str, def: &str) -> Result<i64, Error> {
    let mut cand = name.to_string();
    let mut n = 1;
    loop {
        let got: Option<(i64, String)> = db
            .query_row("SELECT id,def FROM el_group WHERE name=?1", [&cand], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .ok();
        match got {
            Some((id, d)) if d == def => return Ok(id),
            Some(_) => {
                n += 1;
                cand = format!("{name}-{n}");
            }
            None => {
                db.execute(
                    "INSERT INTO el_group(name,def) VALUES (?1,?2)",
                    params![cand, def],
                )?;
                return Ok(db.last_insert_rowid());
            }
        }
    }
}

type P = (f64, f64);

/// The offset most of `all` name; of equal ones `anchor`, then `first`.
fn most_named(all: impl Iterator<Item = P>, anchor: P, first: P) -> Option<P> {
    let slot = |d: P| ((d.0 * 1e6).round() as i64, (d.1 * 1e6).round() as i64);
    let mut votes: HashMap<(i64, i64), (usize, P)> = HashMap::new();
    for d in all {
        votes.entry(slot(d)).or_insert((0, d)).0 += 1;
    }
    let (anchor, first) = (slot(anchor), slot(first));
    votes
        .into_iter()
        .max_by_key(|(k, (n, _))| (*n, *k == anchor, *k == first, std::cmp::Reverse(*k)))
        .map(|(_, (_, d))| d)
}

/// The offset more of `all` name than any other; of equal ones only `anchor`.
fn agreed(all: impl Iterator<Item = P>, anchor: P) -> Option<P> {
    let slot = |d: P| ((d.0 * 1e6).round() as i64, (d.1 * 1e6).round() as i64);
    let mut votes: HashMap<(i64, i64), (usize, P)> = HashMap::new();
    for d in all {
        votes.entry(slot(d)).or_insert((0, d)).0 += 1;
    }
    let most = votes.values().map(|v| v.0).max()?;
    if votes.get(&slot(anchor)).is_some_and(|v| v.0 == most) {
        return Some(anchor);
    }
    let mut first = votes.into_values().filter(|v| v.0 == most).map(|v| v.1);
    first.next().filter(|_| first.next().is_none())
}

fn bounds(ps: &[P]) -> Option<(P, P)> {
    let first = *ps.first()?;
    Some(ps.iter().fold((first, first), |(a, b), p| ((a.0.min(p.0), a.1.min(p.1)), (b.0.max(p.0), b.1.max(p.1)))))
}

/// How far a member of the size of its row `was` in the definition stands from it.
fn same_size(all: &[P], was: &[P]) -> Option<P> {
    let ((a0, a1), (b0, b1)) = (bounds(all)?, bounds(was)?);
    let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
    (near(a1.0 - a0.0, b1.0 - b0.0) && near(a1.1 - a0.1, b1.1 - b0.1)).then_some((a0.0 - b0.0, a0.1 - b0.1))
}

/// How far a member stands from its row `was` in the definition. `all`: its points with those of
/// the parts cut off it. An outline of another size is matched by the corners it kept: its first
/// one may be new.
fn member_offset(own: Option<&[P]>, all: &[P], was: &[P], anchor: P) -> Option<P> {
    if let Some(d) = same_size(all, was) {
        return Some(d);
    }
    let own = own?;
    let (p, q) = (own.first()?, was.first()?);
    let first = (p.0 - q.0, p.1 - q.1);
    if own.len() * was.len() > 250_000 {
        return Some(first);
    }
    most_named(own.iter().flat_map(|p| was.iter().map(move |q| (p.0 - q.0, p.1 - q.1))), anchor, first)
}

type Outlines = HashMap<(String, i64), Vec<P>>;

/// The members by definition row: the member itself and its points with those of its parts.
fn by_row<'a>(members: &'a [(String, i64, i64)], now: &'a Outlines) -> BTreeMap<(String, i64), (Option<&'a [P]>, Vec<P>)> {
    let mut rows: BTreeMap<(String, i64), (Option<&[P]>, Vec<P>)> = BTreeMap::new();
    for (k, r, key) in members {
        let Some(ps) = now.get(&(k.clone(), *r)) else { continue };
        let e = rows.entry((k.clone(), key.abs())).or_default();
        if *key > 0 {
            e.0 = Some(ps.as_slice());
        }
        e.1.extend(ps);
    }
    rows
}

fn live_members(db: &Connection, members: &[(String, i64, i64)]) -> Result<Clip, Error> {
    let items: Vec<(&str, i64)> = members.iter().map(|m| (m.0.as_str(), m.1)).collect();
    clip::snapshot(db, &items, SnapOpts { relations: false })
}

/// Offset of a live instance from the definition: by majority over its members, so a
/// one-off edit of a single member does not shift the whole instance. `at`: its anchor.
fn offset_from_def(db: &Connection, inst: i64, def: &Clip, at: P) -> Result<P, Error> {
    let members = members_of(db, inst)?;
    let (now, was) = (clip::outlines(&live_members(db, &members)?), clip::outlines(def));
    let c = def.center();
    let anchor = (at.0 - c.0, at.1 - c.1);
    let rows = by_row(&members, &now);
    let found =
        rows.iter().filter_map(|(row, (own, all))| member_offset(*own, all, was.get(row)?, anchor));
    Ok(most_named(found, anchor, anchor).unwrap_or(anchor))
}

/// Where the members that kept their size say the instance stands, turned as its row says, and the
/// level most of them went to. None: they do not agree.
fn standing(db: &Connection, t: &Turned, def: &Clip, members: &[(String, i64, i64)]) -> Result<(Option<P>, Option<i64>), Error> {
    let live = live_members(db, members)?;
    let (mut now, was) = (clip::outlines(&live), clip::outlines(def));
    let turned = t.rot != 0.0 || t.mirror;
    if turned {
        let back = t.xf().inv();
        now.values_mut().flatten().for_each(|p| *p = back.p(*p));
    }
    let c = def.center();
    let anchor = (t.anchor.0 - c.0, t.anchor.1 - c.1);
    let rows = by_row(members, &now);
    let d = agreed(rows.iter().filter_map(|(row, (_, all))| same_size(all, was.get(row)?)), anchor);
    let at = d.map(|d| if d == anchor { t.anchor } else { t.xf().p((c.0 + d.0, c.1 + d.1)) });
    let (floors, base) = (clip::floors(&live), clip::floors(def));
    let mut votes: BTreeMap<i64, usize> = BTreeMap::new();
    for (k, r, key) in members {
        if def.base_level.is_some() && base.get(&(k.clone(), *key)).copied() == def.base_level {
            if let Some(l) = floors.get(&(k.clone(), *r)) {
                *votes.entry(*l).or_default() += 1;
            }
        }
    }
    let most = votes.values().copied().max();
    let mut top = votes.iter().filter(|v| Some(*v.1) == most).map(|v| *v.0);
    let level = top.next().filter(|_| top.next().is_none());
    Ok((at, level))
}

/// The anchor and level to write for instance `inst` when its members, with `cut` parts of them
/// that are no members, stand elsewhere than its row says.
fn settled(db: &Connection, inst: i64, cut: &[(String, i64, i64)]) -> Result<Option<(P, i64)>, Error> {
    let sql = "SELECT g.def,i.level FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1";
    let row: Option<(String, i64)> = db.query_row(sql, [inst], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((text, level)) = row else { return Ok(None) };
    let Some(def) = Clip::from_text(&text) else { return Ok(None) };
    let t = turned_row(db, inst)?;
    let mut members = members_of(db, inst)?;
    for c in cut {
        if !members.iter().any(|m| m.0 == c.0 && m.1 == c.1) {
            members.push(c.clone());
        }
    }
    let (at, on) = standing(db, &t, &def, &members)?;
    let (at, on) = (at.unwrap_or(t.anchor), on.unwrap_or(level));
    let off = (at.0 - t.anchor.0).hypot(at.1 - t.anchor.1) > 1e-6;
    Ok((off || on != level).then_some((if off { at } else { t.anchor }, on)))
}

fn write_stand(db: &Connection, inst: i64, at: P, level: i64) -> Result<(), Error> {
    db.execute("UPDATE group_inst SET x=?2,y=?3,level=?4 WHERE id=?1", params![inst, at.0, at.1, level])?;
    Ok(())
}

/// The level the members of `inst` stand on; None when they do not say.
pub(crate) fn level_of_members(db: &Connection, inst: i64) -> Result<Option<i64>, Error> {
    let sql = "SELECT g.def FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1";
    let Some(def) = Clip::from_text(&db.query_row(sql, [inst], |r| r.get::<_, String>(0))?) else { return Ok(None) };
    Ok(standing(db, &turned_row(db, inst)?, &def, &members_of(db, inst)?)?.1)
}

/// Tables whose rows place the members of instances; empty without an instance.
pub(crate) fn placed_tables(db: &Connection) -> Result<Vec<String>, Error> {
    let mut st = db.prepare_cached("SELECT DISTINCT kind FROM group_member")?;
    let mut out: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for (v, _, parent) in PIN_VERTICES {
        if out.iter().any(|k| k == parent) {
            out.push(v.to_string());
        }
    }
    Ok(out)
}

/// Up to this many members the anchor is looked at after every change of one of them.
const SMALL: usize = 200;

/// After an operation that wrote `wrote`: an instance whose members now stand elsewhere, by
/// whichever command, has its anchor and level there. While a group edit is being finished its
/// turned instances stand unturned, so that operation writes the anchors itself.
pub(crate) fn anchors_follow(
    db: &Connection,
    kind: &str,
    wrote: &HashMap<String, HashSet<i64>>,
    inv: Inv,
) -> Result<Inv, Error> {
    if kind == "wall_group_edit" || wrote.is_empty() {
        return Ok(inv);
    }
    let mut touched: BTreeMap<i64, HashSet<(&str, i64)>> = BTreeMap::new();
    let mut find = db.prepare_cached("SELECT inst FROM group_member WHERE kind=?1 AND ref=?2")?;
    for (table, ids) in wrote {
        let vertex = PIN_VERTICES.iter().find(|v| v.0 == table);
        let parent = vertex.map_or(table.as_str(), |v| v.2);
        for id in ids {
            let own = match vertex {
                Some((v, owner, _)) => db
                    .prepare_cached(&format!("SELECT {owner} FROM {v} WHERE rowid=?1"))?
                    .query_row([id], |r| r.get::<_, i64>(0))
                    .optional()?,
                None => Some(*id),
            };
            let Some(own) = own else { continue };
            if let Some(i) = find.query_row(params![parent, own], |r| r.get::<_, i64>(0)).optional()? {
                touched.entry(i).or_default().insert((parent, own));
            }
        }
    }
    let mut mine = Inv::default();
    for (inst, rows) in touched {
        let n = members_of(db, inst)?.len();
        if n > SMALL && rows.len() * 2 < n {
            continue;
        }
        if let Some((at, level)) = settled(db, inst, &[])? {
            mine = mine.restore(db, "group_inst", "id", inst)?;
            write_stand(db, inst, at, level)?;
        }
    }
    Ok(mine.then(inv))
}

/// The anchor in the row of `inst` and the one its members show, when they differ.
pub(crate) fn shown_anchor(db: &Connection, inst: i64) -> Result<Option<(P, P)>, Error> {
    if !has_table(db, "group_inst")? {
        return Ok(None);
    }
    let Some((at, _)) = settled(db, inst, &[])? else { return Ok(None) };
    let row = turned_row(db, inst)?.anchor;
    Ok((row != at).then_some((row, at)))
}

pub(crate) fn save_members(db: &Connection, s: &mut Snapshots, inst: i64) -> Result<(), Error> {
    s.save(db, "group_member", "inst", inst)?;
    s.push_front(
        "DELETE FROM group_member WHERE inst=?1",
        vec![Value::Integer(inst)],
    );
    db.execute("DELETE FROM group_member WHERE inst=?1", [inst])?;
    Ok(())
}

impl Model {
    /// Groups copied whole since the last call whose copy is loose elements: a part kept beside
    /// them, such as a moulding that also runs over other walls, has no copy.
    pub fn take_loose_groups(&mut self) -> Vec<String> {
        std::mem::take(&mut self.loose_groups)
    }

    /// Groups beside whose members the last distribution put new doors, windows or components
    /// that are no members themselves; reading takes the list.
    pub fn take_loose_copies(&mut self) -> Vec<String> {
        std::mem::take(&mut self.loose_copies)
    }

    /// New group from the selection; the selected elements become its first instance.
    pub fn group_create(&mut self, name: &str, items: &[(&str, i64)]) -> Result<(i64, i64), Error> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("group: name is empty");
        }
        let taken: i64 =
            self.db
                .query_row("SELECT count(*) FROM el_group WHERE name=?1", [name], |r| {
                    r.get(0)
                })?;
        if taken > 0 {
            return invalid("group: this name is taken");
        }
        let mut def = clip::snapshot(&self.db, items, SnapOpts { relations: false })?;
        if !def.unsupported.is_empty() {
            return invalid("group: some of these elements cannot be grouped");
        }
        let Some(level) = def.base_level else {
            return invalid("group: elements have no level");
        };
        let members = clip::members(&def);
        for (k, id) in &members {
            if self.group_of(k, *id)?.is_some() {
                return invalid("group: an element already belongs to a group");
            }
        }
        let at = def.center();
        def.project = clip::THIS_MODEL.to_string();
        let text = def.to_text();
        self.op("group_add", |db| {
            db.execute(
                "INSERT INTO el_group(name,def) VALUES (?1,?2)",
                params![name, text],
            )?;
            let grp = db.last_insert_rowid();
            db.execute(
                "INSERT INTO group_inst(grp,level,x,y) VALUES (?1,?2,?3,?4)",
                params![grp, level, at.0, at.1],
            )?;
            let inst = db.last_insert_rowid();
            for (k, id) in &members {
                db.execute(
                    "INSERT INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?3)",
                    params![inst, k, id],
                )?;
            }
            let base = crate::floor_loads::read(db, |t, i| members.iter().any(|m| m.0 == t && m.1 == i))?;
            crate::floor_loads::write_base(db, inst, &base)?;
            let inv = Inv::default()
                .sql(
                    "DELETE FROM group_member WHERE inst=?1",
                    vec![Value::Integer(inst)],
                )
                .delete("group_inst", "id", inst)
                .delete("el_group", "id", grp)
                .delete("group_load_base", "inst", inst);
            Ok(((grp, inst), grp, inv))
        })
    }

    /// New group instance: the definition center is placed at (x, y) on the given level.
    pub fn group_place(&mut self, group: i64, level: i64, x: f64, y: f64) -> Result<i64, Error> {
        self.group_place_turned(group, level, x, y, 0.0, false)
    }

    /// New instance turned against the definition: flipped across the vertical axis through
    /// (x, y) when `mirror`, then rotated by `rot` radians about it. It follows definition edits.
    pub fn group_place_turned(
        &mut self,
        group: i64,
        level: i64,
        x: f64,
        y: f64,
        rot: f64,
        mirror: bool,
    ) -> Result<i64, Error> {
        if !x.is_finite() || !y.is_finite() || !rot.is_finite() {
            return invalid("group: bad position");
        }
        if let Some(only) = self.lone_instance(group)? {
            return self.compound("wall_group_place", |m| {
                m.define_by(only)?;
                m.place_turned(group, level, x, y, rot, mirror)
            });
        }
        self.place_turned(group, level, x, y, rot, mirror)
    }

    fn place_turned(&mut self, group: i64, level: i64, x: f64, y: f64, rot: f64, mirror: bool) -> Result<i64, Error> {
        let text: String =
            self.db
                .query_row("SELECT def FROM el_group WHERE id=?1", [group], |r| {
                    r.get(0)
                })?;
        let Some(def) = Clip::from_text(&text) else {
            return invalid("group: definition is unreadable");
        };
        let c = def.center();
        let o = PasteOpts {
            dx: x - c.0,
            dy: y - c.1,
            level: PlaceLevel::Base(level),
        };
        let tables = clip::write_tables(&self.db)?;
        self.batch_in("wall_group_place", &tables, |db, s| {
            let mut p = Paster::new(db, &def, &o)?;
            p.run(s)?;
            s.watermark(db, "load")?;
            let loads = crate::floor_loads::of_group(db, group, &def.loads)?;
            crate::floor_loads::insert(db, &loads, &p.pairs())?;
            db.execute(
                "INSERT INTO group_inst(grp,level,x,y,rot,mirror) VALUES (?1,?2,?3,?4,?5,?6)",
                params![group, level, x, y, rot, mirror as i64],
            )?;
            let inst = db.last_insert_rowid();
            let n = add_members(db, inst, &def, &p)?;
            if n == 0 {
                return invalid("group: no member could be placed");
            }
            if rot != 0.0 || mirror {
                turn_instance(db, s, inst, &Xf::about((x, y), rot, mirror))?;
            }
            let placed: Vec<(String, i64)> = members_of(db, inst)?.into_iter().map(|m| (m.0, m.1)).collect();
            crate::floor_loads::receive(db, s, inst, &placed)?;
            crate::constraints::verify(db)?;
            Ok(inst)
        })
    }

    /// Ungroups: the elements stay ordinary; the definition remains for new instances.
    pub fn group_ungroup(&mut self, inst: i64) -> Result<(), Error> {
        self.op("group_ungroup", |db| {
            let inv = Inv::default()
                .restore(db, "group_inst", "id", inst)?
                .restore(db, "group_member", "inst", inst)?;
            let inv = drop_values(db, inst, inv)?;
            db.execute("DELETE FROM group_member WHERE inst=?1", [inst])?;
            db.execute("DELETE FROM group_inst WHERE id=?1", [inst])?;
            Ok(((), inst, inv))
        })
    }

    /// Ungroups several instances in one undo step.
    pub fn group_ungroup_many(&mut self, insts: &[i64]) -> Result<(), Error> {
        self.compound("group_ungroup", |m| {
            for i in insts {
                m.group_ungroup(*i)?;
            }
            Ok(())
        })
    }

    /// Deletes a definition that has no instances.
    pub fn group_delete(&mut self, group: i64) -> Result<(), Error> {
        let n: i64 = self.db.query_row(
            "SELECT count(*) FROM group_inst WHERE grp=?1",
            [group],
            |r| r.get(0),
        )?;
        if n > 0 {
            return invalid("group: instances still exist");
        }
        self.op("group_delete", |db| {
            let inv = Inv::default().restore(db, "el_group", "id", group)?;
            db.execute("DELETE FROM el_group WHERE id=?1", [group])?;
            Ok(((), group, inv))
        })
    }

    /// Finishes editing: instance `inst` with the `add`/`remove` amendments becomes the definition,
    /// and the other instances are updated in place. One undo step.
    pub fn group_finish_edit(
        &mut self,
        inst: i64,
        add: &[(&str, i64)],
        remove: &[(&str, i64)],
    ) -> Result<crate::floor_loads::LoadSync, Error> {
        let group: i64 =
            self.db
                .query_row("SELECT grp FROM group_inst WHERE id=?1", [inst], |r| r.get(0))?;
        let mut turned = turned_of(&self.db, group)?;
        if turned.is_empty() {
            return self.finish_edit_in(inst, add, remove, &[]);
        }
        for t in &mut turned {
            t.anchor = self.anchor_of(t.inst)?;
        }
        // turned instances are edited in the definition frame: turn them back, edit, turn again
        self.compound("wall_group_edit", |m| {
            let tables = clip::write_tables(&m.db)?;
            m.batch_in("wall_group_edit", &tables, |db, s| {
                for t in &turned {
                    let mut ms: Vec<(String, i64)> = members_of(db, t.inst)?
                        .into_iter()
                        .map(|x| (x.0, x.1))
                        .filter(|x| t.inst != inst || !remove.iter().any(|r| r.0 == x.0 && r.1 == x.1))
                        .collect();
                    if t.inst == inst {
                        for a in add {
                            if !ms.iter().any(|x| x.0 == a.0 && x.1 == a.1) {
                                ms.push((a.0.to_string(), a.1));
                            }
                        }
                    }
                    crate::modify::turn_members(db, s, &ms, &t.xf().inv())?;
                }
                Ok(())
            })?;
            m.finish_edit_in(inst, add, remove, &turned)
        })
    }

    /// Where instance `inst` stands: as its members show, else as they showed when its edit began,
    /// else as its row says. Files hold rows that did not go along with their members.
    fn anchor_of(&self, inst: i64) -> Result<P, Error> {
        if let Some((_, at)) = shown_anchor(&self.db, inst)? {
            return Ok(at);
        }
        let row = turned_row(&self.db, inst)?.anchor;
        Ok(self.group_guard.shown.get(&inst).filter(|s| s.0 == row).map_or(row, |s| s.1))
    }

    /// The edit itself; `turned` instances are already back in the definition frame and are
    /// turned again at their new anchors.
    fn finish_edit_in(
        &mut self,
        inst: i64,
        add: &[(&str, i64)],
        remove: &[(&str, i64)],
        turned: &[Turned],
    ) -> Result<crate::floor_loads::LoadSync, Error> {
        let (group, old_text): (i64, String) = self.db.query_row(
            "SELECT g.id,g.def FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1",
            [inst],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let Some(old_def) = Clip::from_text(&old_text) else {
            return invalid("group: definition is unreadable");
        };
        let own = members_of(&self.db, inst)?;
        let mut items: Vec<(&str, i64)> = own
            .iter()
            .map(|m| (m.0.as_str(), m.1))
            .filter(|m| !remove.contains(m))
            .collect();
        for a in add {
            match self.group_of(a.0, a.1)? {
                Some(i) if i != inst => {
                    return invalid("group: an element already belongs to a group")
                }
                _ if !items.contains(a) => items.push(*a),
                _ => {}
            }
        }
        if items.is_empty() {
            return invalid("group: an instance needs a member");
        }
        // removed items stay in the definition: otherwise the next edit would bring them back along with the host
        let mut except: Vec<(String, i64)> = old_def
            .except
            .iter()
            .filter(|e| !add.contains(&(e.0.as_str(), e.1)))
            .cloned()
            .collect();
        for r in remove {
            if !except.iter().any(|e| e.0 == r.0 && e.1 == r.1) {
                except.push((r.0.to_string(), r.1));
            }
        }
        let mut def = {
            let out: Vec<(&str, i64)> = except.iter().map(|e| (e.0.as_str(), e.1)).collect();
            clip::snapshot_except(&self.db, &items, SnapOpts { relations: false }, &out)?
        };
        def.except = except;
        let new_members = clip::members(&def);
        for (k, id) in &new_members {
            if matches!(self.group_of(k, *id)?, Some(i) if i != inst) {
                return invalid("group: an element already belongs to a group");
            }
        }
        // old definition key -> new key (id of the edited instance's member); a part cut off in this
        // edit (key below zero) has no old one and is new to the other instances
        let rekey: HashMap<(String, i64), i64> =
            own.iter().filter(|m| m.2 > 0).map(|m| ((m.0.clone(), m.2), m.1)).collect();
        let c = def.center();
        let c_old = old_def.center();
        let base = def.base_level;
        def.project = clip::THIS_MODEL.to_string();
        let text = def.to_text();
        let turn_of = |i: i64| turned.iter().find(|t| t.inst == i);
        let own_items: Vec<(String, i64)> = items.iter().map(|i| (i.0.to_string(), i.1)).collect();
        // the new definition is captured at the edited instance's live position, not the old one
        let stands = |i: i64| turn_of(i).map_or_else(|| self.anchor_of(i), |t| Ok(t.anchor));
        let e = offset_from_def(&self.db, inst, &old_def, stands(inst)?)?;
        let others: Vec<(i64, i64)> = {
            let mut st = self
                .db
                .prepare("SELECT id,level FROM group_inst WHERE grp=?1 AND id<>?2 ORDER BY id")?;
            let v = st
                .query_map([group, inst], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut plans = vec![];
        let mut removed: Vec<(String, i64)> = vec![];
        for (other, level) in others {
            let d = offset_from_def(&self.db, other, &old_def, stands(other)?)?;
            // anchor of a turned instance: its elements sit in the definition frame at `d`, shifted
            // by the turn about the stored anchor; with no turn the anchor is the centre plus `d`
            let t = turn_of(other);
            let lin = t.map_or([[1.0, 0.0], [0.0, 1.0]], |t| t.xf().m);
            let anchor = match t {
                Some(t) => {
                    let g = (t.anchor.0 - c_old.0, t.anchor.1 - c_old.1);
                    let v = (d.0 - g.0, d.1 - g.1);
                    (
                        t.anchor.0 + lin[0][0] * v.0 + lin[0][1] * v.1,
                        t.anchor.1 + lin[1][0] * v.0 + lin[1][1] * v.1,
                    )
                }
                None => (c_old.0 + d.0, c_old.1 + d.1),
            };
            // elements of the unedited members stay where they are: the anchor follows the
            // change of the definition centre, turned like the instance
            let dc = (c.0 - c_old.0 - e.0, c.1 - c_old.1 - e.1);
            let new_anchor = (
                anchor.0 + lin[0][0] * dc.0 + lin[0][1] * dc.1,
                anchor.1 + lin[1][0] * dc.0 + lin[1][1] * dc.1,
            );
            let d = (new_anchor.0 - c.0, new_anchor.1 - c.1);
            let live = members_of(&self.db, other)?;
            // a definition member deleted in this instance only is not recreated
            let have: HashSet<(&str, i64)> = live.iter().map(|m| (m.0.as_str(), m.2)).collect();
            let omit: Vec<(String, i64)> = rekey
                .iter()
                .filter(|((k, old), _)| !have.contains(&(k.as_str(), *old)))
                .map(|((k, _), nk)| (k.clone(), *nk))
                .collect();
            let mut keep = vec![];
            for (k, r, key) in live.iter().cloned() {
                match rekey.get(&(k.clone(), key)) {
                    Some(nk) if new_members.iter().any(|m| m.0 == k && m.1 == *nk) => {
                        keep.push((k, *nk, r))
                    }
                    _ => removed.push((k, r)),
                }
            }
            // what this copy last received; for one made before that was kept, the old definition
            let base = match crate::floor_loads::base_of(&self.db, other)? {
                Some(b) => b,
                None => live
                    .iter()
                    .flat_map(|(k, r, key)| {
                        old_def.loads.iter().filter(move |l| &l.0 == k && l.1 == *key).map(move |l| {
                            let mut l = l.clone();
                            l.1 = *r;
                            l
                        })
                    })
                    .collect(),
            };
            let mut own_vals = vec![];
            for (k, nk, r) in &keep {
                if let Some(was) = own.iter().find(|m| &m.0 == k && m.1 == *nk).map(|m| m.2) {
                    own_vals.push(crate::group_diff::own_values(&self.db, &old_def, &def, e, (k.as_str(), was, *nk, *r))?);
                }
            }
            plans.push((other, level, d, keep, omit, base, own_vals));
        }
        let tables = clip::write_tables(&self.db)?;
        let mut sync = crate::floor_loads::LoadSync::default();
        self.compound("wall_group_edit", |m| {
            m.batch_in("wall_group_edit", &tables, |db, s| {
                s.save(db, "el_group", "id", group)?;
                db.execute(
                    "UPDATE el_group SET def=?2, rev=rev+1 WHERE id=?1",
                    params![group, text],
                )?;
                s.save(db, "group_inst", "id", inst)?;
                let at = turn_of(inst).map_or(c, |t| t.xf().p(c));
                db.execute(
                    "UPDATE group_inst SET x=?2,y=?3,level=COALESCE(?4,level) WHERE id=?1",
                    params![inst, at.0, at.1, base],
                )?;
                save_members(db, s, inst)?;
                for (k, id) in &new_members {
                    db.execute(
                        "INSERT INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?3)",
                        params![inst, k, id],
                    )?;
                }
                if let Some(t) = turn_of(inst) {
                    // back to where the user left it: the same turn about the same anchor
                    let own: Vec<(String, i64)> = own_items.clone();
                    crate::modify::turn_members(db, s, &own, &t.xf())?;
                }
                for (other, level, d, keep, omit, base, own_vals) in &plans {
                    let o = PasteOpts {
                        dx: d.0,
                        dy: d.1,
                        level: PlaceLevel::Base(*level),
                    };
                    let mut p = Paster::new(db, &def, &o)?;
                    for (k, key, r) in keep {
                        p.prefill(k, *key, *r);
                    }
                    for (k, key) in omit {
                        p.omit(k, *key);
                    }
                    p.run(s)?;
                    for v in own_vals {
                        crate::group_diff::restore(db, s, v)?;
                    }
                    save_members(db, s, *other)?;
                    add_members(db, *other, &def, &p)?;
                    let members: Vec<crate::floor_loads::SyncMember> = members_of(db, *other)?
                        .into_iter()
                        .map(|(k, r, key)| {
                            let new = !keep.iter().any(|x| x.0 == k && x.2 == r);
                            (k, r, key, new)
                        })
                        .collect();
                    crate::floor_loads::follow(db, s, *other, &members, base, &def.loads, &mut sync)?;
                    s.save(db, "group_inst", "id", *other)?;
                    db.execute(
                        "UPDATE group_inst SET x=?2,y=?3 WHERE id=?1",
                        params![other, c.0 + d.0, c.1 + d.1],
                    )?;
                    if let Some(t) = turn_of(*other) {
                        let at = (c.0 + d.0, c.1 + d.1);
                        turn_instance(db, s, *other, &Xf::about(at, t.rot, t.mirror))?;
                    }
                }
                receive_source(db, s, inst)?;
                crate::constraints::verify(db)?;
                Ok(())
            })?;
            if !removed.is_empty() {
                let list: Vec<(&str, i64)> = removed.iter().map(|r| (r.0.as_str(), r.1)).collect();
                m.delete_items("wall_group_edit", &list)?;
            }
            Ok(())
        })?;
        Ok(sync)
    }

    pub fn groups(&self) -> Result<Vec<GroupInfo>, Error> {
        let mut st = self.db.prepare(
            "SELECT g.id,g.name,g.rev,(SELECT count(*) FROM group_inst i WHERE i.grp=g.id) \
             FROM el_group g ORDER BY g.name",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(GroupInfo {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    rev: r.get(2)?,
                    instances: r.get::<_, i64>(3)? as usize,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    pub fn group_instances(&self, group: i64) -> Result<Vec<InstInfo>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id,grp,level,x,y FROM group_inst WHERE grp=?1 ORDER BY id")?;
        let v = st
            .query_map([group], |r| {
                Ok(InstInfo {
                    id: r.get(0)?,
                    group: r.get(1)?,
                    level: r.get(2)?,
                    x: r.get(3)?,
                    y: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    /// The instance the element belongs to.
    pub fn group_of(&self, kind: &str, id: i64) -> Result<Option<i64>, Error> {
        let mut st = self
            .db
            .prepare_cached("SELECT inst FROM group_member WHERE kind=?1 AND ref=?2")?;
        let r = st.query_row(params![kind, id], |r| r.get(0));
        match r {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Instance members: (table, id).
    pub fn group_members(&self, inst: i64) -> Result<Vec<(String, i64)>, Error> {
        Ok(members_of(&self.db, inst)?
            .into_iter()
            .map(|m| (m.0, m.1))
            .collect())
    }

    /// Selection expanded to whole instances: a group is selected and copied as a unit.
    pub fn group_expand(&self, items: &[(&str, i64)]) -> Result<Vec<(String, i64)>, Error> {
        let mut out: Vec<(String, i64)> = vec![];
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut insts: HashSet<i64> = HashSet::new();
        for (k, id) in items {
            let more = match self.group_of(k, *id)? {
                Some(inst) if insts.insert(inst) => self.group_members(inst)?,
                Some(_) => vec![],
                None => vec![((*k).to_string(), *id)],
            };
            for m in more {
                if seen.insert(m.clone()) {
                    out.push(m);
                }
            }
        }
        Ok(out)
    }

    /// Rotating or mirroring a group member by other paths (3D manipulator): the same prohibition.
    pub fn reject_group_turn(&self, items: &[(&str, i64)]) -> Result<(), Error> {
        for (k, id) in items {
            if self.group_of(k, *id)?.is_some() {
                return invalid("group members cannot be rotated or mirrored: ungroup first");
            }
        }
        Ok(())
    }

    /// Whether the category can be pinned: otherwise the command reports a skip.
    pub fn can_pin(&self, kind: &str) -> bool {
        pinnable(kind)
    }

    /// An edit batch without the edits that would hit a pin: (the rest, what was skipped).
    pub fn split_pinned(
        &self,
        edits: &[crate::Edit],
    ) -> Result<(Vec<crate::Edit>, Vec<(String, i64)>), Error> {
        let (mut keep, mut skipped) = (vec![], vec![]);
        for e in edits {
            let blocked = match e.target() {
                Some((k, id, true)) => pin_blocks_delete(&self.db, k, id)?.then_some((k, id)),
                Some((k, id, false)) => is_pinned_in(&self.db, k, id)?.then_some((k, id)),
                None => None,
            };
            match blocked {
                Some((k, id)) => {
                    let it = (k.to_string(), id);
                    if !skipped.contains(&it) {
                        skipped.push(it);
                    }
                }
                None => keep.push(e.clone()),
            }
        }
        Ok((keep, skipped))
    }

    /// Pins elements: position changes and deletion are rejected until unpinned. One undo step.
    pub fn pin(&mut self, items: &[(&str, i64)]) -> Result<usize, Error> {
        self.op("el_pin", |db| {
            let mut inv = Inv::default();
            let mut n = 0;
            for (k, id) in items {
                if !pinnable(k) {
                    continue;
                }
                if db.execute(
                    "INSERT OR IGNORE INTO el_pin(kind,ref) VALUES (?1,?2)",
                    params![k, id],
                )? > 0
                {
                    n += 1;
                    inv = inv.sql(
                        "DELETE FROM el_pin WHERE kind=?1 AND ref=?2",
                        vec![Value::Text((*k).to_string()), Value::Integer(*id)],
                    );
                }
            }
            if n == 0 {
                return invalid("pin: nothing to pin");
            }
            Ok((n, 0, inv))
        })
    }

    pub fn unpin(&mut self, items: &[(&str, i64)]) -> Result<usize, Error> {
        self.op("el_unpin", |db| {
            let mut inv = Inv::default();
            let mut n = 0;
            for (k, id) in items {
                let rowid: Option<i64> = db
                    .query_row(
                        "SELECT rowid FROM el_pin WHERE kind=?1 AND ref=?2",
                        params![k, id],
                        |r| r.get(0),
                    )
                    .ok();
                let Some(rowid) = rowid else { continue };
                n += db.execute("DELETE FROM el_pin WHERE rowid=?1", [rowid])?;
                inv = inv.sql(
                    "INSERT INTO el_pin(rowid,kind,ref) VALUES (?1,?2,?3)",
                    vec![
                        Value::Integer(rowid),
                        Value::Text((*k).to_string()),
                        Value::Integer(*id),
                    ],
                );
            }
            if n == 0 {
                return invalid("unpin: nothing is pinned here");
            }
            Ok((n, 0, inv))
        })
    }

    pub fn is_pinned(&self, kind: &str, id: i64) -> Result<bool, Error> {
        let n: i64 = self
            .db
            .prepare_cached("SELECT count(*) FROM el_pin WHERE kind=?1 AND ref=?2")?
            .query_row(params![kind, id], |r| r.get(0))?;
        Ok(n > 0)
    }

    pub fn pinned(&self) -> Result<Vec<(String, i64)>, Error> {
        let mut st = self
            .db
            .prepare("SELECT kind,ref FROM el_pin ORDER BY rowid")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    /// The batch without the edits that would change a locked parameter value: (the rest,
    /// skipped (table, id, parameter)). Workbook import, bulk edit and AI apply call it.
    pub fn split_locked(
        &self,
        edits: &[crate::Edit],
    ) -> Result<(Vec<crate::Edit>, Vec<LockKey>), Error> {
        if !has_table(&self.db, LOCK_TABLE)? {
            return Ok((edits.to_vec(), vec![]));
        }
        let (mut keep, mut skipped) = (vec![], vec![]);
        for e in edits {
            if let crate::Edit::ParamValue {
                param, kind, id, ..
            } = e
            {
                if is_locked_in(&self.db, kind, *id, param)? {
                    let it = (kind.clone(), *id, param.trim().to_string());
                    if !skipped.contains(&it) {
                        skipped.push(it);
                    }
                    continue;
                }
            }
            keep.push(e.clone());
        }
        Ok((keep, skipped))
    }

    /// [`Model::split_locked`] for value sets by parameter id (schedule cells and other
    /// per-cell writers): the sets to write and the locked ones left alone.
    pub fn split_locked_sets(
        &self,
        sets: &[crate::ParamSet],
    ) -> Result<(Vec<crate::ParamSet>, Vec<crate::ParamSet>), Error> {
        if !has_table(&self.db, LOCK_TABLE)? {
            return Ok((sets.to_vec(), vec![]));
        }
        let (mut keep, mut skipped) = (vec![], vec![]);
        for s in sets {
            if is_locked_param(&self.db, &s.kind, s.id, s.param)? {
                skipped.push(s.clone());
            } else {
                keep.push(s.clone());
            }
        }
        Ok((keep, skipped))
    }

    /// Locks parameter values (table, id, parameter): no import, bulk edit or AI apply writes
    /// them until unlocked. One undo step; the table appears with the first lock.
    pub fn set_param_lock(&mut self, items: &[(&str, i64, &str)]) -> Result<usize, Error> {
        self.op("param_lock", |db| {
            db.execute_batch(LOCK_SQL)?;
            let mut inv = Inv::default();
            let mut n = 0;
            for (t, id, name) in items {
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                if db.execute(
                    "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
                    params![t, id, name],
                )? > 0
                {
                    n += 1;
                    inv = inv.sql(
                        "DELETE FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3",
                        lock_row(t, *id, name),
                    );
                }
            }
            if n == 0 {
                return invalid("lock: the value is already locked");
            }
            Ok((n, 0, inv))
        })
    }

    /// Unlocks parameter values; one undo step.
    pub fn clear_param_lock(&mut self, items: &[(&str, i64, &str)]) -> Result<usize, Error> {
        if !has_table(&self.db, LOCK_TABLE)? {
            return invalid("unlock: the value is not locked");
        }
        self.op("param_unlock", |db| {
            let mut inv = Inv::default();
            let mut n = 0;
            for (t, id, name) in items {
                let name = name.trim();
                let k = db.execute(
                    "DELETE FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3",
                    params![t, id, name],
                )?;
                if k > 0 {
                    n += k;
                    inv = inv.sql(
                        "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
                        lock_row(t, *id, name),
                    );
                }
            }
            if n == 0 {
                return invalid("unlock: the value is not locked");
            }
            Ok((n, 0, inv))
        })
    }

    pub fn param_locked(&self, tbl: &str, id: i64, name: &str) -> Result<bool, Error> {
        is_locked_in(&self.db, tbl, id, name)
    }

    pub fn param_locks(&self) -> Result<Vec<LockKey>, Error> {
        if !has_table(&self.db, LOCK_TABLE)? {
            return Ok(vec![]);
        }
        let mut st = self
            .db
            .prepare("SELECT tbl,id,name FROM param_lock ORDER BY rowid")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }
}

/// A locked parameter value: (table of the row, row id, parameter name).
pub type LockKey = (String, i64, String);

const LOCK_TABLE: &str = "param_lock";
const LOCK_SQL: &str = "CREATE TABLE IF NOT EXISTS param_lock(tbl TEXT NOT NULL, \
     id INTEGER NOT NULL, name TEXT NOT NULL, PRIMARY KEY(tbl, id, name))";

fn lock_row(t: &str, id: i64, name: &str) -> Vec<Value> {
    vec![
        Value::Text(t.to_string()),
        Value::Integer(id),
        Value::Text(name.to_string()),
    ]
}

/// Is the value of parameter `name` of row (`tbl`, `id`) locked. The value writer refuses a
/// locked value, so a path that forgot `split_locked` fails instead of overwriting it.
pub(crate) fn is_locked_in(db: &Connection, tbl: &str, id: i64, name: &str) -> Result<bool, Error> {
    if !has_table(db, LOCK_TABLE)? {
        return Ok(false);
    }
    let n: i64 = db
        .prepare_cached("SELECT count(*) FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3")?
        .query_row(params![tbl, id, name.trim()], |r| r.get(0))?;
    Ok(n > 0)
}

/// [`is_locked_in`] by parameter id (paths that copy values by id).
pub(crate) fn is_locked_param(db: &Connection, tbl: &str, id: i64, param: i64) -> Result<bool, Error> {
    if !has_table(db, LOCK_TABLE)? {
        return Ok(false);
    }
    let n: i64 = db
        .prepare_cached(
            "SELECT count(*) FROM param_lock l JOIN pparam p ON p.name=l.name WHERE l.tbl=?1 AND l.id=?2 AND p.id=?3",
        )?
        .query_row(params![tbl, id, param], |r| r.get(0))?;
    Ok(n > 0)
}

/// Built-in column names per table, read once per call. A lock on such a name belongs to the
/// built-in field, not to a user parameter that happens to share the name.
#[derive(Default)]
struct Builtin(HashMap<String, HashSet<String>>);

impl Builtin {
    fn has(&mut self, db: &Connection, tbl: &str, name: &str) -> Result<bool, Error> {
        if !self.0.contains_key(tbl) {
            let mut st = db.prepare(&format!("PRAGMA table_info(\"{}\")", tbl.replace('"', "\"\"")))?;
            let v = st
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            self.0.insert(tbl.to_string(), v.iter().map(|c| c.to_lowercase()).collect());
        }
        Ok(self.0[tbl].contains(&name.trim().to_lowercase()))
    }
}

/// Ids of the parameters whose value on row (`tbl`, `id`) is locked (merge keeps them).
pub(crate) fn locked_param_ids(db: &Connection, tbl: &str, id: i64) -> Result<Vec<i64>, Error> {
    if !has_table(db, LOCK_TABLE)? {
        return Ok(vec![]);
    }
    let mut st = db.prepare_cached(
        "SELECT p.id FROM param_lock l JOIN pparam p ON p.name=l.name WHERE l.tbl=?1 AND l.id=?2",
    )?;
    let v = st
        .query_map(params![tbl, id], |r| r.get(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    Ok(v)
}

/// A parameter was renamed: its locks follow the new name (undo moves them back).
pub(crate) fn rename_locks(db: &Connection, old: &str, new: &str) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if old == new || !has_table(db, LOCK_TABLE)? {
        return Ok(inv);
    }
    let mut cols = Builtin::default();
    for (t, id) in locks_named(db, old)? {
        if cols.has(db, &t, old)? {
            continue;
        }
        db.execute(
            "DELETE FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3",
            params![t, id, old],
        )?;
        if db.execute(
            "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
            params![t, id, new],
        )? > 0
        {
            inv = inv.sql(
                "DELETE FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3",
                lock_row(&t, id, new),
            );
        }
        inv = inv.sql(
            "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
            lock_row(&t, id, old),
        );
    }
    Ok(inv)
}

/// A parameter was deleted: its locks go with it (undo brings them back).
pub(crate) fn drop_locks(db: &Connection, name: &str) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if !has_table(db, LOCK_TABLE)? {
        return Ok(inv);
    }
    let mut cols = Builtin::default();
    for (t, id) in locks_named(db, name)? {
        if cols.has(db, &t, name)? {
            continue;
        }
        db.execute(
            "DELETE FROM param_lock WHERE tbl=?1 AND id=?2 AND name=?3",
            params![t, id, name],
        )?;
        inv = inv.sql(
            "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
            lock_row(&t, id, name),
        );
    }
    Ok(inv)
}

fn locks_named(db: &Connection, name: &str) -> Result<Vec<(String, i64)>, Error> {
    let mut st = db.prepare("SELECT tbl,id FROM param_lock WHERE name=?1 ORDER BY rowid")?;
    let v = st
        .query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Removes locks whose row is gone, so a reused rowid never inherits one: one set-based DELETE
/// per lock table. Locks on a table that does not exist or has no rowid are left alone. Undo
/// restores the rows.
pub(crate) fn prune_locks(db: &Connection) -> Result<Inv, Error> {
    Ok(prune_tables(db)?.0)
}

/// [`prune_locks`] plus the number of DELETE statements it ran.
fn prune_tables(db: &Connection) -> Result<(Inv, usize), Error> {
    let mut inv = Inv::default();
    let mut stmts = 0;
    if !has_table(db, LOCK_TABLE)? {
        return Ok((inv, stmts));
    }
    let tables: Vec<String> = {
        let mut st = db.prepare_cached("SELECT DISTINCT tbl FROM param_lock")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        v
    };
    for t in tables {
        if !has_table(db, &t)? {
            continue;
        }
        // a table without a rowid cannot be checked: its locks stay
        let sql = format!(
            "DELETE FROM param_lock WHERE tbl=?1 AND NOT EXISTS (SELECT 1 FROM \"{}\" WHERE rowid=param_lock.id) RETURNING id,name",
            t.replace('"', "\"\"")
        );
        let Ok(mut st) = db.prepare(&sql) else {
            continue;
        };
        let gone = st
            .query_map([&t], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        stmts += 1;
        for (id, name) in gone {
            inv = inv.sql(
                "INSERT OR IGNORE INTO param_lock(tbl,id,name) VALUES (?1,?2,?3)",
                lock_row(&t, id, &name),
            );
        }
    }
    Ok((inv, stmts))
}

fn pinnable(kind: &str) -> bool {
    PIN_TABLES
        .iter()
        .chain(clip::reg::LANE_PINS)
        .any(|t| t.0 == kind)
        || PIN_VERTICES.iter().any(|t| t.2 == kind)
}

/// Instance member rows from the snapshot and its map of new ids.
fn add_members(db: &Connection, inst: i64, def: &Clip, p: &Paster) -> Result<usize, Error> {
    let mut n = 0;
    for (k, key) in clip::members(def) {
        if let Some(r) = p.map.get(&k).and_then(|m| m.get(&key)) {
            n += db.execute(
                "INSERT OR IGNORE INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?4)",
                params![inst, k, r, key],
            )?;
        }
    }
    Ok(n)
}

#[cfg(test)]
#[path = "param_lock_tests.rs"]
mod lock_tests;

#[cfg(test)]
#[path = "groups_lock_tests.rs"]
mod groups_lock_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_tables_have_unique_names() {
        let mut t: Vec<&str> = PIN_TABLES.iter().map(|x| x.0).collect();
        t.sort_unstable();
        let n = t.len();
        t.dedup();
        assert_eq!(n, t.len());
    }

    #[test]
    fn triggers_install_on_a_fresh_model() {
        let m = Model::open(":memory:").unwrap();
        let n: i64 = m
            .sql()
            .query_row(
                "SELECT count(*) FROM sqlite_temp_master WHERE type='trigger' AND name LIKE 'ddc_pin_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(n > 0);
    }
}
