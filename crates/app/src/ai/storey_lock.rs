// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A locked storey refuses the assistant whole: what lies on its level is read before an edit and
//! after it, any difference refuses the edit. A person's own edit does not come here.

use super::project_plan;
use ddc_model::{ElKey, Model};
use rusqlite::types::Value;
use std::collections::{BTreeMap, HashSet};

/// Tables whose rows lie on the storey of their `level`.
const ON_LEVEL: &[&str] = &[
    "wall",
    "room_sep",
    "slab",
    "curtain_wall",
    "mesh",
    "col",
    "beam",
    "roof",
    "shaft",
    "ceiling",
    "stair",
    "railing",
    "comp",
    "mep_run",
    "ramp",
    "sweep",
    "freeform",
    "gridshell",
    "mass",
    "solid",
    "shell_elem",
    "steel_conn",
    "iso_footing",
    "strip_footing",
    "raft",
    "brace",
    "truss",
    "beam_system",
    "elec_cable",
    "wall_spline",
    "group_inst",
    "room",
    "roof_taper",
];

/// Tables with a `level` that hold no element of the storey: quantities, annotations, checks,
/// and rows read as parts of their element.
#[cfg(test)]
const NOT_HELD: &[&str] = &[
    "mass_host",
    "mass_qty",
    "dim",
    "underlay",
    "viewport",
    "clash_item",
    "wall_attach_level",
    // a view listed in the source file (`source::merge`): its `level` is a name, it places no element
    "src_view",
];

/// Rows of an element: (table, owner column, table of the owner).
const PARTS: &[(&str, &str, &str)] = &[
    ("opening", "wall", "wall"),
    ("wall_profile", "wall", "wall"),
    ("wall_attach", "wall", "wall"),
    ("wall_attach_level", "wall", "wall"),
    ("curtain_panel", "cw", "curtain_wall"),
    ("slab_vertex", "slab", "slab"),
    ("slab_shape", "slab", "slab"),
    ("ceiling_vertex", "ceiling", "ceiling"),
    ("roof_vertex", "roof", "roof"),
    ("skylight", "roof", "roof"),
    ("soffit", "roof", "roof"),
    ("shaft_vertex", "shaft", "shaft"),
    ("railing_vertex", "railing", "railing"),
    ("raft_vertex", "raft", "raft"),
    ("beam_system_vertex", "sys", "beam_system"),
];

/// A locked storey of a stored project and its level.
#[derive(Clone, Debug)]
pub struct Held {
    pub pid: String,
    pub label: String,
    pub level: i64,
}

type Rows = BTreeMap<ElKey, Vec<String>>;

/// What lies on the locked storeys before an edit; empty without a lock.
pub struct Before {
    held: Vec<Held>,
    rows: Vec<Rows>,
}

fn cols(m: &Model, t: &str) -> Result<Vec<String>, ddc_model::Error> {
    let mut st = m
        .sql()
        .prepare_cached("SELECT name FROM pragma_table_info(?1)")?;
    let v = st.query_map([t], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn texts(m: &Model, sql: &str, id: i64) -> Result<Vec<String>, ddc_model::Error> {
    let mut st = m.sql().prepare_cached(sql)?;
    let n = st.column_count();
    let rows = st.query_map([id], |r| {
        let v: Vec<Value> = (0..n).map(|i| r.get(i)).collect::<Result<_, _>>()?;
        Ok(format!("{v:?}"))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Lowest and highest point of a run's stored points.
fn rise(points: &str) -> Option<(f64, f64)> {
    let z = points
        .split(';')
        .filter_map(|p| ddc_model::parse_invariant(p.split_whitespace().nth(2)?));
    z.fold(None, |acc: Option<(f64, f64)>, z| {
        Some(acc.map_or((z, z), |(lo, hi)| (lo.min(z), hi.max(z))))
    })
}

/// Runs of any level that rise through the storey: a riser belongs to every storey it crosses.
fn crossing(m: &Model, level: i64) -> Result<Vec<i64>, ddc_model::Error> {
    let lo: f64 = m
        .sql()
        .query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| {
            r.get(0)
        })?;
    let hi: Option<f64> = m.sql().query_row(
        "SELECT min(elevation) FROM level WHERE elevation>?1",
        [lo],
        |r| r.get(0),
    )?;
    let hi = hi.unwrap_or(f64::INFINITY);
    let mut st = m
        .sql()
        .prepare_cached("SELECT id, points FROM mep_run WHERE level<>?1 ORDER BY id")?;
    let rows = st
        .query_map([level], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // a run that only touches the boundary of the storey is not in it
    let eps = 1e-3;
    let inside =
        |p: &str| rise(p).is_some_and(|(a, b)| b - a > eps && a < hi - eps && b > lo + eps);
    Ok(rows
        .into_iter()
        .filter(|r| inside(&r.1))
        .map(|r| r.0)
        .collect())
}

fn element(m: &Model, t: &str, id: i64, out: &mut Rows) -> Result<(), ddc_model::Error> {
    let mut v = texts(m, &format!("SELECT * FROM {t} WHERE id=?1"), id)?;
    for (part, owner, _) in PARTS.iter().filter(|p| p.2 == t) {
        let mut rows = texts(m, &format!("SELECT * FROM {part} WHERE {owner}=?1"), id)?;
        rows.sort();
        v.extend(rows);
    }
    let props =
        format!("SELECT key, value, unit FROM prop WHERE kind='{t}' AND ref=?1 ORDER BY key");
    v.extend(texts(m, &props, id)?);
    out.insert((t.to_string(), id), v);
    Ok(())
}

fn rows_on(m: &Model, level: i64) -> Result<Rows, ddc_model::Error> {
    let mut out = Rows::new();
    let own = texts(m, "SELECT * FROM level WHERE id=?1", level)?;
    if own.is_empty() {
        return Ok(out);
    }
    out.insert(("level".into(), level), own);
    for t in ON_LEVEL {
        if cols(m, t)?.is_empty() {
            continue;
        }
        let ids: Vec<i64> = m
            .sql()
            .prepare_cached(&format!("SELECT id FROM {t} WHERE level=?1 ORDER BY id"))?
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in ids {
            element(m, t, id, &mut out)?;
        }
    }
    for id in crossing(m, level)? {
        element(m, "mep_run", id, &mut out)?;
    }
    Ok(out)
}

/// Reads the locked storeys; `but` is a project whose own rebuild works around its locks itself.
pub fn before(m: &Model, but: Option<&str>) -> Result<Before, ddc_model::Error> {
    let held = project_plan::locked_storeys(m).map_err(|e| ddc_model::Error::Invalid(e.0))?;
    let held: Vec<Held> = held
        .into_iter()
        .filter(|h| Some(h.pid.as_str()) != but)
        .collect();
    let rows = held
        .iter()
        .map(|h| rows_on(m, h.level))
        .collect::<Result<_, _>>()?;
    Ok(Before { held, rows })
}

impl Before {
    /// Why the edit that brought the model to what it is now is refused; names lock and element.
    pub fn refusal(&self, m: &Model) -> Result<Option<String>, ddc_model::Error> {
        for (h, was) in self.held.iter().zip(&self.rows) {
            let now = rows_on(m, h.level)?;
            let keys: HashSet<&ElKey> = was.keys().chain(now.keys()).collect();
            let hit = keys
                .into_iter()
                .filter(|k| was.get(*k) != now.get(*k))
                .min();
            if let Some((t, id)) = hit {
                let word = if t == "mep_run" { "mep" } else { t.as_str() };
                return Ok(Some(format!(
                    "{word}:{id} lies on a locked storey ({}, {}): the lock refuses this edit, unlock it first",
                    h.pid, h.label
                )));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new table with a level is decided here: held by a storey lock or not.
    #[test]
    fn every_table_with_a_level_is_decided() {
        let m = Model::open(":memory:").unwrap();
        let tables: Vec<String> = m
            .sql()
            .prepare("SELECT name FROM main.sqlite_master WHERE type='table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut open = vec![];
        for t in tables {
            let c = cols(&m, &t).unwrap();
            let on_level = c.iter().any(|c| c == "level");
            let held = ON_LEVEL.contains(&t.as_str());
            if held && !(on_level && c.iter().any(|c| c == "id")) {
                open.push(format!("{t}: held without id and level"));
            }
            if on_level && !held && !NOT_HELD.contains(&t.as_str()) {
                open.push(t);
            }
        }
        assert!(open.is_empty(), "{open:?}");
        for (t, owner, _) in PARTS {
            let c = cols(&m, t).unwrap();
            assert!(c.iter().any(|c| c == owner), "{t}.{owner}: {c:?}");
        }
    }

    #[test]
    fn a_run_knows_its_lowest_and_highest_point() {
        assert_eq!(rise("0 0 2.5;0 0 9"), Some((2.5, 9.0)));
        assert_eq!(rise(""), None);
    }
}
