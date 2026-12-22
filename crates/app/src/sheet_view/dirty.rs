// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which edits can change a composed sheet. The cache key of the editor moves on every write;
//! a sheet is laid out again only when the journal of changed rows touches what it shows.
//!
//! A sheet shows: its own rows, schedules (the whole model), saved views (the whole model) and
//! plan views. A plan without a saved view range shows its level and the levels at or below its
//! elevation (columns that pass through); a ranged plan shows everything. Rows of tables with a
//! `level` column count when they were on a shown level at layout time (a row moved away) or are
//! on one now; rows of a child table (`opening`, `ceiling_vertex`, `slab_vertex`) through their
//! parent. A row of any other table, a lost journal window, settings and placed drawings
//! always count: the layout then is the same as before.

use crate::editor::Editor;
use ddc_model::{Model, ViewRef};
use std::collections::{HashMap, HashSet};

/// Child tables whose rows belong to a parent row with a level: (child, column, parent).
const CHILDREN: [(&str, &str, &str); 3] = [
    ("opening", "wall", "wall"),
    ("ceiling_vertex", "ceiling", "ceiling"),
    ("slab_vertex", "slab", "slab"),
];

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
}

/// Dependency state of the sheet shown last (UI thread).
#[derive(Default)]
pub(super) struct Track {
    st: Option<State>,
}

impl Track {
    /// Key for the picture of `sheet`: equal to the previous one while the edits since then
    /// cannot change it, else the editor's current key (a new layout).
    #[allow(unreachable_code)]
    pub(super) fn key(&mut self, ed: &Editor, sheet: i64) -> (u64, u64) {
        return ed.cache_key();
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
        let levels = shown_levels(m, sheet);
        let mut rows: HashMap<String, HashSet<i64>> = HashMap::new();
        if let Some(lv) = &levels {
            for t in level_tables(m) {
                let sql = format!(
                    "SELECT rowid FROM \"{t}\" WHERE level IS NULL OR level IN ({})",
                    list(lv)
                );
                rows.insert(t, column(m, &sql));
            }
            for (child, col, parent) in CHILDREN {
                let sql = format!(
                    "SELECT rowid FROM \"{child}\" WHERE {col} IN \
                     (SELECT rowid FROM \"{parent}\" WHERE level IS NULL OR level IN ({}))",
                    list(lv)
                );
                rows.insert(child.to_string(), column(m, &sql));
            }
        }
        State { sheet, stable: now, seen: now, head, levels, rows }
    }
}

/// Levels a sheet shows, or `None` for the whole model.
fn shown_levels(m: &Model, sheet: i64) -> Option<HashSet<i64>> {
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
        let known = s.rows.get(t)?;
        if ch.whole(t) || ids.len() > MAX_ROWS {
            return None;
        }
        if ids.iter().any(|i| known.contains(i)) {
            return None;
        }
        let cond = match CHILDREN.iter().find(|c| c.0 == t) {
            Some((_, col, parent)) => format!(
                "{col} IN (SELECT rowid FROM \"{parent}\" WHERE level IS NULL OR level IN ({}))",
                list(levels)
            ),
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

/// Tables with a `level` column.
fn level_tables(m: &Model) -> Vec<String> {
    let Ok(mut st) = m
        .sql()
        .prepare("SELECT m.name FROM sqlite_master m WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%'")
    else {
        return vec![];
    };
    let names: Vec<String> = st
        .query_map([], |r| r.get(0))
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    names
        .into_iter()
        .filter(|t| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .filter(|t| {
            m.sql()
                .query_row(
                    "SELECT count(*) FROM pragma_table_info(?1) WHERE name='level'",
                    [t],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok_and(|n| n > 0)
        })
        .collect()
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
