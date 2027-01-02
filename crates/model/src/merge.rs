// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Merge with a peer's file: three-way comparison of this model and the peer's copy against a common base.
//! The base is the peer's file rolled back through the journal to the last common entry (or to the
//! previous merge point), so the base file and the peer file always share one id space. Checks: the
//! project tag and a shared journal history; without them the merge is refused. Comparison runs as SQL
//! set operations over attached files (ATTACH); only elements changed on both sides are loaded into
//! Rust; the per-field decision is [`crate::source::decide`], the conflict choice is
//! [`crate::source::Pick`] (same as re-import).
//! A copy with no shared history (another project tag) is merged by element key, the GlobalId
//! ([`crate::keys`]): the base is empty, so elements known on both sides and different are
//! conflicts, the peer's other elements are added, and deletions are not detected.
//! Preview writes nothing; apply is a single journal operation (one undo).
//! The peer's new elements get fresh ids in this file; the mapping is stored in `merge_map`, so
//! merging again creates no copies. Not merged: `src_*`, `geom_join`, `clash_item`, view state
//! (`view_phase`, `view_option`).

mod analyze;
mod apply;
mod base;
mod issues;
mod left;
mod settings;
pub(crate) mod tables;
#[cfg(test)]
mod tests;

/// A stop asked for ends the merge here; its transaction takes back what was written.
fn stop() -> Result<(), Error> {
    if ddc_geom::cancel::requested() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// [`stop`], and one of the five passes over the tables moved on.
fn step(pass: usize, table: usize, tables: usize) -> Result<(), Error> {
    if let Some(t) = crate::tick::current() {
        t("merge", (pass * tables + table) as u64, (5 * tables) as u64);
    }
    stop()
}

use std::collections::HashMap;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::Value as J;

use crate::source::Pick;
use crate::{Error, Model, Snapshots};

pub(crate) use apply::{drop_row, HOSTED};
pub use base::{prepare_merge, Lineage, MergeError};

/// Files prepared for a merge (working copies in a temp folder).
#[derive(Clone, Debug)]
pub struct Prepared {
    /// The file the user picked.
    pub source: PathBuf,
    /// Copy of that file in this build's schema.
    pub their: PathBuf,
    /// Copy rolled back to the common point.
    pub base: PathBuf,
    /// The `merge_peer` row, if this file continues an already merged history.
    pub peer: Option<i64>,
    pub base_seq: i64,
    pub tip_seq: i64,
    pub tip_hash: i64,
    /// `merge_peer` rows of the peer's file that this model continues.
    pub reverse: Vec<i64>,
    /// No shared history: elements are matched by key and nothing is deleted.
    pub by_key: bool,
    /// When the file was prepared (unix s): the merge point is stamped with it, so a redo
    /// replays the same value.
    pub at: i64,
}

/// Kind of conflict on an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MergeCase {
    /// The same field was changed differently.
    EditEdit,
    /// Deleted there, changed here (or new work here depends on it).
    DeletedThere,
    /// Deleted here, changed there (or new work there depends on it).
    DeletedHere,
    /// Added on both sides with different values.
    AddAdd,
}

impl MergeCase {
    pub fn key(self) -> &'static str {
        match self {
            MergeCase::EditEdit => "edit_edit",
            MergeCase::DeletedThere => "deleted_there",
            MergeCase::DeletedHere => "deleted_here",
            MergeCase::AddAdd => "add_add",
        }
    }
}

/// Difference in one field (`field` is a column or `#part`/`#part:key`).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldConflict {
    pub field: String,
    pub base: J,
    pub mine: J,
    pub theirs: J,
}

/// A conflict is resolved per whole element: all its fields are "mine" or "theirs".
#[derive(Clone, Debug, PartialEq)]
pub struct MergeConflict {
    pub table: String,
    /// Id in this model.
    pub id: i64,
    pub case: MergeCase,
    pub fields: Vec<FieldConflict>,
}

/// Per-table totals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeCounts {
    pub table: String,
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub conflicts: usize,
}

/// Preview: what will be taken from the peer's file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergePlan {
    /// Last journal entry of the model at preview time.
    pub head: i64,
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub conflicts: Vec<MergeConflict>,
    pub by_table: Vec<MergeCounts>,
    /// Hand-placed marks of views an apply would take over, and those it would leave out.
    pub marks: usize,
    pub marks_left: usize,
    /// Gap rules the colleague set or changed; they stay in that file.
    pub gaps_left: usize,
    /// Schedules and IFC classes an apply would take over, and those both sides changed: they
    /// stay as they are here.
    pub settings: usize,
    pub settings_left: usize,
    /// Looks and annotation scales of views and area schemes without areas an apply would take over.
    pub views: usize,
    /// Pens, line patterns, hatches and issues an apply would take over, by kind.
    pub more: Vec<(&'static str, usize)>,
    /// What stays in the colleague's file only, by kind.
    pub left_out: Vec<(&'static str, usize)>,
    /// Nothing to apply; something may still be left out.
    pub nothing: bool,
}

/// Result of applying.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub restored: usize,
    pub kept_mine: usize,
    pub took_theirs: usize,
    /// The peer's new elements whose host stayed deleted here.
    pub skipped: usize,
    /// Locked parameter values the colleague's file would change, kept as they are here.
    pub locked: usize,
    /// Hand-placed marks of views taken from the colleague's file, and those left out.
    pub marks: usize,
    pub marks_left: usize,
    /// Gap rules the colleague set or changed; they stay in that file.
    pub gaps_left: usize,
    /// Schedules and IFC classes taken from the colleague's file, and those both sides changed:
    /// they stayed as they were here.
    pub settings: usize,
    pub settings_left: usize,
    /// Looks and annotation scales of views and area schemes without areas that were taken over.
    pub views: usize,
    /// Pens, line patterns, hatches and issues taken over, by kind.
    pub more: Vec<(&'static str, usize)>,
    /// What stayed in the colleague's file only, by kind.
    pub left_out: Vec<(&'static str, usize)>,
    /// Areas of the colleague's scheme left out over areas of the same scheme here.
    pub areas_left: usize,
}

fn attach(db: &Connection, p: &Prepared) -> Result<(), Error> {
    let text = |x: &PathBuf| {
        x.to_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))
    };
    // an apply run as an editor op cannot DETACH inside its transaction: drop the leftover here
    detach(db);
    db.execute("ATTACH DATABASE ?1 AS their", [text(&p.their)?])?;
    if let Err(e) = db.execute("ATTACH DATABASE ?1 AS base", [text(&p.base)?]) {
        let _ = db.execute("DETACH DATABASE their", []);
        return Err(e.into());
    }
    Ok(())
}

pub(crate) fn detach(db: &Connection) {
    let _ = db.execute("DETACH DATABASE their", []);
    let _ = db.execute("DETACH DATABASE base", []);
}

fn head(db: &Connection) -> Result<i64, Error> {
    Ok(db.query_row("SELECT COALESCE(MAX(seq),0) FROM main.op", [], |r| r.get(0))?)
}

fn preview_on(db: &Connection, p: &Prepared) -> Result<MergePlan, Error> {
    attach(db, p)?;
    let res = (|| {
        // only temp tables are written; dropping the transaction forgets them
        let tx = db.unchecked_transaction()?;
        let mut a = analyze::analyze(&tx, p)?;
        // written and forgotten with the transaction: the preview only counts
        let (marks, left, _) = crate::view_hand::merge(&tx, Default::default())?;
        (a.plan.marks, a.plan.marks_left) = (marks, left);
        a.plan.gaps_left = crate::gap_rule::left_by_merge(&tx)?;
        a.plan.nothing &= marks == 0 && left == 0;
        drop(tx);
        Ok(a.plan)
    })();
    detach(db);
    res
}

/// Preview on a separate connection to the model file (for a background thread).
pub fn preview_file(model_path: &str, p: &Prepared) -> Result<MergePlan, Error> {
    let db = Connection::open(model_path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    preview_on(&db, p)
}

impl Model {
    /// Path of the model file; None for an in-memory model.
    pub fn db_path(&self) -> Option<String> {
        self.db.path().filter(|p| !p.is_empty()).map(str::to_string)
    }

    /// The name of a row of `table` for a person; None without such a table, row or name.
    pub fn row_name(&self, table: &str, id: i64) -> Option<String> {
        if !table.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return None;
        }
        self.db.query_row(&format!("SELECT name FROM {table} WHERE id=?1"), [id], |r| r.get(0)).ok()
    }

    /// Merge preview (writes nothing).
    pub fn merge_preview(&self, p: &Prepared) -> Result<MergePlan, Error> {
        preview_on(&self.db, p)
    }

    /// Applies the merge as one operation. `picks` are the conflict choices (table, id, pick);
    /// without a pick "mine" is kept. A model changed after the preview is refused.
    pub fn merge_apply(
        &mut self,
        p: &Prepared,
        plan: &MergePlan,
        picks: &[(String, i64, Pick)],
    ) -> Result<MergeReport, Error> {
        if head(&self.db)? != plan.head {
            return Err(Error::Conflict("model changed since the preview".into()));
        }
        let picks: HashMap<(String, i64), Pick> = picks
            .iter()
            .map(|(t, id, k)| ((t.clone(), *id), *k))
            .collect();
        attach(&self.db, p)?;
        let res = self.op("wall_merge", |db| {
            let a = analyze::analyze(db, p)?;
            let mut snaps = Snapshots::new();
            let mut rep = apply::apply(db, &mut snaps, p, &a, &picks)?;
            analyze::drop_temp(db)?;
            let (marks, left, inv) = crate::view_hand::merge(db, snaps.into_inv())?;
            (rep.marks, rep.marks_left) = (marks, left);
            rep.gaps_left = crate::gap_rule::left_by_merge(db)?;
            Ok((rep, 0, inv))
        });
        detach(&self.db);
        res
    }
}
