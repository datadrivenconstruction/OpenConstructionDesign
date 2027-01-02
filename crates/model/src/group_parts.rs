// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What makes the shape of a group member beside its place: the other columns of its row, the rows
//! of its parts and what its top or base is attached to.

use crate::groups::{has_table, table_cols, PIN_VERTICES};
use crate::Error;
use rusqlite::{types::Value, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

/// Kinds whose every column counts but [`APART`]: a column added later is compared by itself.
const WHOLE_ROW: &[&str] = &[
    "wall", "curtain_wall", "col", "beam", "brace", "truss", "beam_system", "slab", "ceiling", "roof", "shaft", "stair",
    "ramp", "railing", "opening", "comp", "iso_footing", "strip_footing", "raft", "mep_run", "solid", "mass", "mesh", "room",
];

/// Columns that are no shape a person gave: names, hosts, connections and what the model derives.
const APART: &[&str] = &[
    "id", "name", "number", "mark", "category", "ifc_class", "ifc_type", "etype", "wall", "col", "stair", "side", "host_wall",
    "host_slab", "host_ceiling", "host_roof", "host_a", "ref_a", "t_a", "host_b", "ref_b", "t_b", "cap0", "cap1", "outline",
    "top_profile", "top_roof", "top_core", "top_auto", "ftop", "frot", "count",
];

/// Columns a footing takes from the column or wall over it; its place itself is pinned.
const OF_HOST: &[(&str, &str)] = &[
    ("iso_footing", "ex"),
    ("iso_footing", "ey"),
    ("iso_footing", "rotation"),
    ("iso_footing", "top_offset"),
    ("strip_footing", "top_offset"),
];

/// (table, column of the owner, kind of the owner, which rows of the table are of that kind). A
/// window, a hole or a taper put on a member is an element of its own, in the group or beside it.
type Of = (&'static str, &'static str, &'static str, &'static str);

const PARTS: &[Of] = &[
    ("wall_profile", "wall", "wall", ""),
    ("wall_sweep", "wall", "wall", ""),
    ("wall_join", "wall", "wall", ""),
    ("wall_stack", "wall", "wall", ""),
    ("slab_shape", "slab", "slab", ""),
    ("skylight", "roof", "roof", ""),
    ("soffit", "roof", "roof", ""),
    ("curtain_panel", "cw", "curtain_wall", ""),
    ("curtain_edit", "cw", "curtain_wall", ""),
    ("rebar_set", "host", "col", "host_kind='column'"),
    ("rebar_set", "host", "beam", "host_kind='beam'"),
    ("rebar_set", "host", "wall", "host_kind='wall'"),
    ("rebar_set", "host", "slab", "host_kind='slab'"),
    ("rebar_set", "host", "raft", "host_kind='raft'"),
    ("rebar_set", "host", "strip_footing", "host_kind='strip_footing'"),
    ("rebar_set", "host", "iso_footing", "host_kind IN ('footing','pile')"),
    ("rebar_cover", "host", "col", "host_kind='column'"),
    ("rebar_cover", "host", "beam", "host_kind='beam'"),
    ("rebar_cover", "host", "wall", "host_kind='wall'"),
    ("rebar_cover", "host", "slab", "host_kind='slab'"),
    ("rebar_cover", "host", "raft", "host_kind='raft'"),
    ("rebar_cover", "host", "strip_footing", "host_kind='strip_footing'"),
    ("rebar_cover", "host", "iso_footing", "host_kind IN ('footing','pile')"),
];

/// Rows of `table` belong to one element and never stand for themselves.
pub(crate) fn is_part(table: &str) -> bool {
    PARTS.iter().any(|p| p.0 == table) || ["wall_spline", "analytical_adj", "mep_port"].contains(&table)
}

/// A statement that reads rows of a member, with the columns it reads.
#[derive(Clone)]
pub(crate) struct Query {
    /// The same for the same rows, whatever else is read.
    pub no: i64,
    pub sql: String,
    pub of: String,
    pub cols: Vec<String>,
}

impl Query {
    pub(crate) fn new(no: i64, of: &str, cols: Vec<String>, rest: &str) -> Query {
        Query { no, sql: format!("SELECT {} FROM {of} WHERE {rest}", cols.join(",")), of: of.to_string(), cols }
    }
}

/// Statements beside the one that reads the columns `have`.
pub(crate) fn queries(db: &Connection, kind: &str, have: &[String]) -> Result<Vec<Query>, Error> {
    let mut out = vec![];
    if WHOLE_ROW.contains(&kind) {
        let counts = |c: &String| {
            !have.contains(c) && !APART.contains(&c.as_str()) && !OF_HOST.contains(&(kind, c.as_str()))
        };
        let more: Vec<String> = table_cols(db, kind)?.into_iter().filter(counts).collect();
        if !more.is_empty() {
            out.push(Query::new(1, kind, more, "id=?1"));
        }
    }
    if kind == "wall" {
        // taken off its roof by hand
        out.push(Query::new(2, kind, vec!["top_auto".into()], "id=?1 AND top_auto=2"));
    }
    for (n, (t, owner, of, which)) in (100..).zip(PARTS) {
        if *of == kind && filled(db, t)? {
            let counts = |c: &String| !["id", "mark", "host_kind", owner].contains(&c.as_str());
            let cols = table_cols(db, t)?.into_iter().filter(counts).collect();
            let and = if which.is_empty() { "" } else { " AND " };
            out.push(Query::new(n, t, cols, &format!("{owner}=?1{and}{which}")));
        }
    }
    Ok(out)
}

fn filled(db: &Connection, table: &str) -> Result<bool, Error> {
    Ok(has_table(db, table)? && db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table})"), [], |r| r.get(0))?)
}

/// What the top or base of a wall hangs on: (table of the host, its id, how).
pub(crate) type Ties = Vec<(String, i64, Value)>;

pub(crate) fn tie_queries(db: &Connection) -> Result<Vec<&'static str>, Error> {
    let mut out = vec!["SELECT 'roof', top_roof, 'top' FROM wall WHERE id=?1 AND top_roof IS NOT NULL AND top_auto=0"];
    if filled(db, "wall_attach")? {
        out.push("SELECT 'slab', slab, side FROM wall_attach WHERE wall=?1 ORDER BY side");
    }
    if filled(db, "wall_attach_level")? {
        out.push("SELECT 'level', level, offset FROM wall_attach_level WHERE wall=?1");
    }
    Ok(out)
}

pub(crate) fn ties(db: &Connection, wall: i64, sql: &[&'static str]) -> Result<Ties, Error> {
    let mut out = Ties::new();
    for q in sql {
        let mut st = db.prepare_cached(q)?;
        for row in st.query_map([wall], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            out.push(row?);
        }
    }
    Ok(out)
}

/// A wall whose roof or slab is deleted lets go of it: that is no change of the wall.
pub(crate) fn same_ties(db: &Connection, was: &Ties, now: &Ties) -> Result<bool, Error> {
    let standing = |t: &Ties| -> Result<Ties, Error> {
        let mut out = vec![];
        for x in t {
            if exists(db, &x.0, x.1)? {
                out.push(x.clone());
            }
        }
        Ok(out)
    };
    Ok(was == now || standing(was)? == standing(now)?)
}

pub(crate) fn exists(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    if !has_table(db, table)? {
        return Ok(false);
    }
    let mut st = db.prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"))?;
    Ok(st.query_row([id], |r| r.get(0))?)
}

/// Tables that hold a part of an element of `kinds`.
pub(crate) fn part_tables(kinds: &HashSet<String>) -> Vec<Of> {
    let parts = PARTS.iter().copied();
    let held = [("wall_attach", "wall", "wall", ""), ("wall_attach_level", "wall", "wall", "")];
    let all = PIN_VERTICES.iter().map(|v| (v.0, v.1, v.2, "")).chain(parts).chain(held);
    all.filter(|p| kinds.contains(p.2)).collect()
}

/// The elements whose rows `rows` are; the kinds where a row is gone, so that nobody can tell.
pub(crate) fn owners(
    db: &Connection,
    kinds: &HashSet<String>,
    rows: &HashMap<String, HashSet<i64>>,
) -> Result<(HashSet<(String, i64)>, HashSet<String>), Error> {
    let (mut of, mut lost) = (HashSet::new(), HashSet::new());
    for k in kinds {
        of.extend(rows.get(k).into_iter().flatten().map(|id| (k.clone(), *id)));
    }
    for (t, owner, kind, which) in part_tables(kinds) {
        let Some(ids) = rows.get(t) else { continue };
        let which = if which.is_empty() { "1" } else { which };
        let mut st = db.prepare_cached(&format!("SELECT {owner},{which} FROM {t} WHERE rowid=?1"))?;
        for id in ids {
            match st.query_row([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))).optional()? {
                Some((o, true)) => {
                    of.insert((kind.to_string(), o));
                }
                // of an element of another kind
                Some(_) => {}
                None => {
                    lost.insert(kind.to_string());
                }
            }
        }
    }
    Ok((of, lost))
}
