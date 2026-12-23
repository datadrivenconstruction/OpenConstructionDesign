// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which edits can change a composed sheet. The cache key of the editor moves on every write;
//! a sheet is laid out again only when the journal of changed rows touches what it shows.
//!
//! A sheet shows: its own rows, schedules (the whole model), saved views (the whole model) and
//! plan views. A plan without a saved view range shows its level and the levels at or below its
//! elevation (columns that pass through); a ranged plan and any sheet of a drawing set (typical
//! floors, the roof over all levels) show everything. Rows of the tables in [`OWN`] count when
//! they were on a shown level at layout time (a row moved away), are on one now, or cut, carry or
//! host an element that was; rows of a child table ([`CHILDREN`]) through their parent, and
//! `join_cache` never. A row of any other table (bodies a plan takes by their height too), a
//! lost journal window, settings and placed drawings always count: the layout then is the same as
//! before.

use crate::editor::Editor;
use ddc_model::{Model, ViewRef, DSET_CONTENT, DSET_FIELD, DSET_LEVELS};
use std::collections::{HashMap, HashSet};

/// Child tables whose rows belong to a parent row with a level: (child, column, parent).
const CHILDREN: [(&str, &str, &str); 6] = [
    ("opening", "wall", "wall"),
    ("wall_qty", "wall", "wall"),
    ("room_qty", "room", "room"),
    ("dim_geo", "dim", "dim"),
    ("ceiling_vertex", "ceiling", "ceiling"),
    ("slab_vertex", "slab", "slab"),
];

/// Tables whose rows a plan draws only on the level they name. Solids, meshes, masses, runs, stairs
/// and the frame are drawn by height or by their top level: an edit of them always counts.
const OWN: [&str; 8] = ["wall", "slab", "ceiling", "curtain_wall", "room", "room_sep", "comp", "dim"];

/// Pairs of elements where one changes the drawing of the other across levels.
const LINKS: &str = "SELECT winner_kind, winner, loser_kind, loser FROM geom_join
    UNION ALL SELECT 'comp', comp, kind, ref FROM host_cut
    UNION ALL SELECT 'slab', slab, 'wall', wall FROM wall_attach
    UNION ALL SELECT 'comp', id, 'wall', host_wall FROM comp WHERE host_wall IS NOT NULL
    UNION ALL SELECT 'comp', id, 'slab', host_slab FROM comp WHERE host_slab IS NOT NULL";

/// More changed rows of one table than this: not looked up, the sheet is laid out again.
const MAX_ROWS: usize = 20_000;

struct State {
    sheet: i64,
    /// The key handed out while nothing the sheet shows has changed.
    stable: (u64, u64),
    /// The editor key last seen (an equal one needs no journal read).
    seen: (u64, u64),
    /// Journal position the state is valid at.
    head: u64,
    /// Levels the sheet shows; `None` means the whole model.
    levels: Option<HashSet<i64>>,
    /// Rows on a shown level at layout time, per table (rowids).
    rows: HashMap<String, HashSet<i64>>,
    /// Elements of other levels that change a shown one, per table (rowids).
    linked: HashMap<String, HashSet<i64>>,
}

/// Dependency state of the sheet shown last (UI thread).
#[derive(Default)]
pub(super) struct Track {
    st: Option<State>,
}

impl Track {
    /// Key for the picture of `sheet`: equal to the previous one while the edits since then
    /// cannot change it, else the editor's current key (a new layout).
    pub(super) fn key(&mut self, ed: &Editor, sheet: i64) -> (u64, u64) {
        let now = ed.cache_key();
        // inside a transaction the key is new on every call: no reuse
        if now.0 == u64::MAX {
            self.st = None;
            return now;
        }
        if let Some(s) = &mut self.st {
            if s.sheet == sheet {
                if now == s.seen {
                    return s.stable;
                }
                if let Some(head) = unaffected(&ed.model, s) {
                    s.seen = now;
                    s.head = head;
                    return s.stable;
                }
            }
        }
        self.st = Some(State::new(&ed.model, sheet, now));
        now
    }
}

impl State {
    fn new(m: &Model, sheet: i64, now: (u64, u64)) -> Self {
        let head = m.change_head();
        let mut levels = shown_levels(m, sheet);
        let mut rows: HashMap<String, HashSet<i64>> = HashMap::new();
        let mut linked: HashMap<String, HashSet<i64>> = HashMap::new();
        if let Some(lv) = &levels {
            for t in OWN {
                let sql = format!(
                    "SELECT rowid FROM \"{t}\" WHERE level IS NULL OR level IN ({})",
                    list(lv)
                );
                rows.insert(t.to_string(), column(m, &sql));
            }
            match links(m, &rows) {
                Some(l) => linked = l,
                None => levels = None,
            }
        }
        if let Some(lv) = &levels {
            for (child, col, parent) in CHILDREN {
                let sql = format!(
                    "SELECT rowid FROM \"{child}\" WHERE {}",
                    child_cond(col, parent, lv, &linked)
                );
                rows.insert(child.to_string(), column(m, &sql));
            }
            for (t, ids) in &linked {
                if let Some(r) = rows.get_mut(t) {
                    r.extend(ids);
                }
            }
        }
        State { sheet, stable: now, seen: now, head, levels, rows, linked }
    }
}

/// Elements outside `rows` that are paired by [`LINKS`] with one inside; `None`: not readable.
fn links(m: &Model, rows: &HashMap<String, HashSet<i64>>) -> Option<HashMap<String, HashSet<i64>>> {
    // a kind drawn by height may be in the plan from any level
    let shown = |t: &str, id: i64| rows.get(t).is_none_or(|r| r.contains(&id));
    let mut out: HashMap<String, HashSet<i64>> = HashMap::new();
    let mut st = m.sql().prepare(LINKS).ok()?;
    let mut all = st.query([]).ok()?;
    while let Some(r) = all.next().ok()? {
        let a: (String, i64) = (r.get(0).ok()?, r.get(1).ok()?);
        let b: (String, i64) = (r.get(2).ok()?, r.get(3).ok()?);
        match (shown(&a.0, a.1), shown(&b.0, b.1)) {
            (true, false) => out.entry(b.0).or_default().insert(b.1),
            (false, true) => out.entry(a.0).or_default().insert(a.1),
            _ => continue,
        };
    }
    Some(out)
}

/// Rows of a child table that belong to a parent on `levels` or to a linked one.
fn child_cond(
    col: &str,
    parent: &str,
    levels: &HashSet<i64>,
    linked: &HashMap<String, HashSet<i64>>,
) -> String {
    let more = linked.get(parent).map_or_else(|| list([]), list);
    format!(
        "{col} IN (SELECT rowid FROM \"{parent}\" WHERE level IS NULL OR level IN ({}) OR rowid IN ({more}))",
        list(levels)
    )
}

/// Levels a sheet shows, or `None` for the whole model.
fn shown_levels(m: &Model, sheet: i64) -> Option<HashSet<i64>> {
    let def = m.sheet(sheet).ok()?;
    if [DSET_FIELD, DSET_LEVELS, DSET_CONTENT].iter().any(|k| def.fields.contains_key(*k)) {
        return None;
    }
    if !m.schedule_places(sheet).ok()?.is_empty() {
        return None;
    }
    let list = m.level_list().ok()?;
    let mut out = HashSet::new();
    for (_, v) in m.viewports(sheet).ok()? {
        let ViewRef::Plan { level, .. } = v.view else {
            return None;
        };
        if m.plan_range_saved(level).ok()?.is_some() {
            return None;
        }
        let elev = list.iter().find(|l| l.0 == level)?.2;
        out.extend(list.iter().filter(|l| l.2 <= elev).map(|l| l.0));
    }
    Some(out)
}

/// The journal position when nothing the sheet shows changed since `s.head`.
fn unaffected(m: &Model, s: &State) -> Option<u64> {
    let ch = m.changes_since(s.head);
    if ch.all || m.underlays_written_since(s.head) || m.meta_written_since(s.head) {
        return None;
    }
    let Some(levels) = &s.levels else {
        return ch.is_empty().then_some(ch.head);
    };
    for (t, ids) in &ch.rows {
        // volumes cut at joins: a sheet that shows them has a schedule, so it shows the whole model
        if t == "join_cache" {
            continue;
        }
        let known = s.rows.get(t)?;
        if ch.whole(t) || ids.len() > MAX_ROWS {
            return None;
        }
        if ids.iter().any(|i| known.contains(i)) {
            return None;
        }
        let cond = match CHILDREN.iter().find(|c| c.0 == t) {
            Some((_, col, parent)) => child_cond(col, parent, levels, &s.linked),
            None => format!("level IS NULL OR level IN ({})", list(levels)),
        };
        let now = list(ids);
        let sql = format!("SELECT count(*) FROM \"{t}\" WHERE rowid IN ({now}) AND ({cond})");
        let n: i64 = m.sql().query_row(&sql, [], |r| r.get(0)).ok()?;
        if n > 0 {
            return None;
        }
    }
    Some(ch.head)
}

fn column(m: &Model, sql: &str) -> HashSet<i64> {
    let Ok(mut st) = m.sql().prepare(sql) else {
        return HashSet::new();
    };
    st.query_map([], |r| r.get(0))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

/// Integers as an SQL list (numbers only: nothing to escape).
fn list<'a>(v: impl IntoIterator<Item = &'a i64>) -> String {
    let s: Vec<String> = v.into_iter().map(|i| i.to_string()).collect();
    if s.is_empty() {
        "NULL".into()
    } else {
        s.join(",")
    }
}
