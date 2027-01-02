// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What "Apply to view" hid, kept per view and saved with the project: one row per element, named
//! by its table (a curtain panel by `panel.N` and its wall). The drawing of the view, its sheet
//! and its exports leave these out; schedules and quantities never do. A single curtain panel is
//! left out where panels are drawn, sections and elevations; a plan draws the wall as one.

use rusqlite::{params, types::Value, Connection};

use crate::ops::Inv;
use crate::phases::ViewKey;
use crate::view_gfx::GFX_CATEGORIES;
use crate::{AnnoView, Error, Model};

const PUT: &str = "INSERT OR IGNORE INTO view_hidden(vkind, ref, tbl, elem) VALUES (?1,?2,?3,?4)";
const DROP: &str = "DELETE FROM view_hidden WHERE vkind=?1 AND ref=?2 AND tbl=?3 AND elem=?4";

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS view_hidden(vkind TEXT NOT NULL, ref INTEGER NOT NULL, tbl TEXT NOT NULL,
            elem INTEGER NOT NULL, UNIQUE(vkind, ref, tbl, elem));",
    )?;
    Ok(())
}

fn key(k: &str, r: i64, tbl: &str, elem: i64) -> Vec<Value> {
    vec![Value::Text(k.to_string()), Value::Integer(r), Value::Text(tbl.to_string()), Value::Integer(elem)]
}

/// Marks as hidden the elements stored for `v`; `scope` limits them to the changed ones.
pub(crate) fn mark(
    db: &Connection,
    v: ViewKey,
    scope: Option<&std::collections::HashMap<&'static str, Vec<i64>>>,
    out: &mut std::collections::HashMap<(&'static str, i64), crate::view_gfx::ElemPaint>,
) -> Result<(), Error> {
    let (k, r) = v.parts();
    let mut st = db.prepare_cached("SELECT tbl, elem FROM view_hidden WHERE vkind=?1 AND ref=?2")?;
    let rows = st.query_map(params![k, r], |x| Ok((x.get::<_, String>(0)?, x.get::<_, i64>(1)?)))?;
    for row in rows {
        let (tbl, elem) = row?;
        let known = GFX_CATEGORIES
            .iter()
            .map(|c| c.1)
            .chain(crate::phases::TRACKED)
            // drawn under their own table name, outside both lists
            .chain(["mesh", "freeform", "analytical_adj"])
            .find(|t| *t == tbl);
        let Some(t) = known else { continue };
        if scope.is_none_or(|s| s.get(t).is_some_and(|ids| ids.contains(&elem))) {
            out.entry((t, elem)).or_default().hidden = true;
        }
    }
    Ok(())
}

/// Rows whose view or element is gone, so that whatever takes the number next is not hidden.
/// Undo restores them.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    let tables: Vec<String> = {
        let mut st = db.prepare_cached("SELECT DISTINCT tbl FROM view_hidden")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        v
    };
    if tables.is_empty() {
        return Ok(inv);
    }
    let mut gone = |sql: String, args: &[&dyn rusqlite::ToSql]| -> Result<(), Error> {
        let mut st = db.prepare(&sql)?;
        let rows = st
            .query_map(args, |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (k, r, t, e) in rows {
            inv = std::mem::take(&mut inv).sql(PUT, key(&k, r, &t, e));
        }
        Ok(())
    };
    for view in ["level", "view_def"] {
        gone(
            format!(
                "DELETE FROM view_hidden WHERE vkind=?1 AND ref NOT IN (SELECT id FROM {view}) \
                 RETURNING vkind, ref, tbl, elem"
            ),
            &[&view],
        )?;
    }
    for t in &tables {
        let table = if t.starts_with("panel.") { "curtain_wall" } else { t.as_str() };
        if !crate::rebar::has_table(db, table)? {
            continue;
        }
        gone(
            format!(
                "DELETE FROM view_hidden WHERE tbl=?1 AND elem NOT IN (SELECT id FROM \"{}\") \
                 RETURNING vkind, ref, tbl, elem",
                table.replace('"', "\"\"")
            ),
            &[t],
        )?;
    }
    Ok(inv)
}

impl Model {
    /// The elements hidden in the view: (table, id).
    pub fn view_hidden(&self, v: ViewKey) -> Result<Vec<(String, i64)>, Error> {
        crate::perf::count("model.view_hidden", 1);
        let (k, r) = v.parts();
        let mut st = self
            .db
            .prepare_cached("SELECT tbl, elem FROM view_hidden WHERE vkind=?1 AND ref=?2 ORDER BY tbl, elem")?;
        let rows = st.query_map(params![k, r], |x| Ok((x.get(0)?, x.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Annotations hidden by hand in the view they are drawn on.
    pub fn hidden_annos(&self, view: AnnoView) -> Result<std::collections::HashSet<i64>, Error> {
        let v = match view {
            AnnoView::Plan(l) => ViewKey::Plan(l),
            AnnoView::Section(s) => ViewKey::Section(s),
            AnnoView::Legend(_) | AnnoView::Drafting(_) => return Ok(Default::default()),
        };
        Ok(self.view_hidden(v)?.into_iter().filter(|r| r.0 == "anno").map(|r| r.1).collect())
    }

    /// Hides elements in one view, one undo step. Returns how many were not hidden there before.
    pub fn hide_in_view(&mut self, v: ViewKey, items: &[(String, i64)]) -> Result<usize, Error> {
        let now: std::collections::HashSet<(String, i64)> = self.view_hidden(v)?.into_iter().collect();
        let new: std::collections::BTreeSet<(String, i64)> =
            items.iter().filter(|i| !now.contains(*i)).cloned().collect();
        if new.is_empty() {
            return Ok(0);
        }
        let n = new.len();
        self.op("view_hidden", move |db| {
            let (k, r) = v.parts();
            let mut inv = Inv::default();
            for (t, e) in &new {
                db.execute(PUT, params![k, r, t, e])?;
                inv = inv.sql(DROP, key(k, r, t, *e));
            }
            Ok(((), r, inv))
        })?;
        Ok(n)
    }

    /// Shows again everything hidden in the view, one undo step. Returns how many there were.
    pub fn show_in_view(&mut self, v: ViewKey) -> Result<usize, Error> {
        let now = self.view_hidden(v)?;
        if now.is_empty() {
            return Ok(0);
        }
        let n = now.len();
        self.op("view_hidden", move |db| {
            let (k, r) = v.parts();
            db.execute("DELETE FROM view_hidden WHERE vkind=?1 AND ref=?2", params![k, r])?;
            let inv = now.iter().fold(Inv::default(), |inv, (t, e)| inv.sql(PUT, key(k, r, t, *e)));
            Ok(((), r, inv))
        })?;
        Ok(n)
    }
}

#[cfg(test)]
#[path = "view_hidden_tests.rs"]
mod tests;
