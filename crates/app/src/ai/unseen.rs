// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What tools without a window deleted since a person last changed the project, judged as the
//! editor's card judges one plan. The list itself is `ddc_model::tool_steps`.

use std::path::Path;

use ddc_model::tool_steps::{self, Ids, ToolSteps};
use ddc_model::{Model, RowKind};

use super::validate::{mass_delete_of, Tally};

pub(super) fn steps(m: &Model) -> Result<ToolSteps, String> {
    ToolSteps::of(m).map_err(|e| format!("journal: {e}"))
}

pub(super) fn now(m: &Model) -> Result<String, String> {
    tool_steps::top(m).map_err(|e| format!("journal: {e}"))
}

pub(super) fn store(steps: ToolSteps, m: &Model) -> Result<(), String> {
    steps.store(m).map_err(|e| format!("journal: {e}"))
}

/// The deleted and the created elements of `t`.
pub(super) fn gone_made(t: &Tally) -> (Ids, Ids) {
    let (mut gone, mut made) = (Ids::new(), Ids::new());
    for ((table, id), kind) in t.keys() {
        let to = match kind {
            RowKind::Created => &mut made,
            RowKind::Deleted => &mut gone,
            RowKind::Changed => continue,
        };
        to.entry(table.clone()).or_default().insert(*id);
    }
    (gone, made)
}

/// Why the newest run of `steps` is not saved: with the runs before it, it deletes more of what
/// they did not make than goes without a click, or anything while those runs are unknown. A run
/// that deletes nothing goes on, unless the project is a kept copy of refused work.
pub(super) fn refusal(steps: &ToolSteps, after: &Model) -> Option<String> {
    if steps.unknown() && steps.from_held() {
        return Some("this project is a kept copy of work that was not saved, with deletions a person has to confirm in the editor; what earlier runs deleted is not known: nothing of this run is saved. Let the person open this copy there and go on in it, or work on from the project it was made from".into());
    }
    if steps.unknown() && steps.deleted().0 > 0 {
        return Some(format!(
            "this deletes {} elements, and what earlier runs deleted in this project is not known, so a person has to confirm it in the editor: nothing of it is saved. Let the person open the project there and delete them, or go on without this deletion (drop_item takes a queued one back)",
            steps.deleted().0
        ));
    }
    let d = mass_delete_of(after, &Tally::of_counts(steps.counts()))?;
    if steps.from_held() {
        return Some(format!(
            "this project is a kept copy of work that was not saved: {} of {} elements are already deleted in it, which a person has to confirm in the editor: nothing of this run is saved. Let the person open this copy there and go on in it, or work on from the project it was made from",
            d.n, d.of
        ));
    }
    let (run, all) = steps.deleted();
    if run == 0 {
        return None;
    }
    let since = if run < all { ", counted since a person last changed the project," } else { "," };
    Some(format!(
        "this deletes {} of {} elements{since} which a person has to confirm in the editor: nothing of it is saved. Let the person open the project there and delete them, or go on without this deletion (drop_item takes a queued one back)",
        d.n, d.of
    ))
}

/// A copy of the project the deletions of a run are counted against; removed when this goes.
pub(super) struct Before(std::path::PathBuf);

impl Before {
    pub(super) fn of(m: &Model) -> Result<Before, String> {
        static COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let was = Before(ddc_model::temp_dir().join(format!("ddc_was_{}_{n}.ddc", ddc_model::process_id())));
        let _ = std::fs::remove_file(&was.0);
        m.snapshot_to(&was.0).map_err(|e| format!("snapshot: {e}"))?;
        Ok(was)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Before {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
