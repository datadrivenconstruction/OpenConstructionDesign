// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A large model whose file another version of the program wrote: whether its joins, areas and
//! quantities are what this version computes is checked on a copy right after opening. Edits
//! recompute their own neighbourhood meanwhile; if the check finds a difference, the next edit
//! recomputes the whole model. A file of this version needs no check.

use std::sync::{Arc, Mutex};

use ddc_model::Warm;

use super::Editor;
use crate::jobs::{Job, JobView, Poll, CANCELLED};

const STAGES: &[&str] = &["job.stage.check"];

/// The first picture of the model comes first: both at once would slow it.
const SETTLED: u8 = 3;

#[derive(Default)]
pub(crate) struct IndexJob {
    check: Option<Job<bool>>,
    /// The index the check builds first, till a frame takes it.
    warm: Arc<Mutex<Option<Warm>>>,
    /// Frames since the model was opened, up to `SETTLED`.
    frames: u8,
    tried: bool,
}

impl Drop for IndexJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl IndexJob {
    /// The next frames are wanted: the check waits for them or runs.
    pub(crate) fn pending(&self) -> bool {
        self.check.is_some() || self.frames < SETTLED
    }

    pub(crate) fn view(&self) -> Option<JobView> {
        self.check.as_ref().map(|j| j.view(STAGES, None))
    }

    /// The next edit then recomputes the whole model.
    pub(crate) fn cancel(&self) {
        if let Some(j) = &self.check {
            j.cancel();
        }
    }
}

impl Editor {
    /// One step per frame: begins the check of a large model just opened or takes its answer.
    pub(crate) fn index_step(&mut self) {
        // an Apply holds the model; a draft in a transaction is not the file
        if crate::ai::apply_job::away() || !self.model.sql().is_autocommit() {
            return;
        }
        if let Some(job) = &mut self.index_job.check {
            if let Some(w) = self.index_job.warm.lock().ok().and_then(|mut w| w.take()) {
                self.model.adopt_warm(w);
            }
            let current = match job.poll() {
                Poll::Running => return,
                Poll::Done(c) => c,
                Poll::Failed(_) | Poll::Cancelled => false,
            };
            self.index_job.check = None;
            self.model.derived_checked(current);
            return;
        }
        if self.index_job.frames == 0 && self.bg && self.model.derived_unknown() && (self.large_model() || self.model.old_figures()) {
            self.model.derived_checking();
        }
        if self.index_job.frames < SETTLED {
            self.index_job.frames += 1;
            return;
        }
        if std::mem::replace(&mut self.index_job.tried, true) || !self.model.derived_awaits() {
            return;
        }
        let Ok(copy) = self.model.derived_copy() else {
            self.model.derived_checked(false);
            return;
        };
        let warm = self.index_job.warm.clone();
        self.index_job.check = Some(Job::spawn_sized("job.title.checks", Some(64 << 20), move |c| {
            c.phase("job.stage.check", 0.0, 1.0);
            c.set_total(3);
            let mut go = || {
                c.add(1);
                !c.is_cancelled()
            };
            let current = copy.derived_current(&mut go, &mut |w| {
                if let Ok(mut slot) = warm.lock() {
                    *slot = Some(w);
                }
            });
            if c.is_cancelled() {
                return Err(CANCELLED.into());
            }
            current.map_err(crate::heavy::err_text)
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elem::big_model::{storey, types};
    use ddc_model::Model;

    /// The same file opened twice and its walls. `unknown`: written by another version.
    fn opened(unknown: bool) -> (Editor, Editor, Vec<i64>) {
        let mut m = Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        let walls = storey(&mut m, lv, ty, 4, 3);
        if unknown {
            m.sql().execute_batch("PRAGMA user_version=0").unwrap();
        }
        let bytes = m.to_bytes().unwrap();
        let open = || {
            let mut e = Editor::new_in_memory().unwrap();
            e.swap_model(Model::from_bytes(&bytes).unwrap(), Some(lv)).unwrap();
            e
        };
        let (mut a, b) = (open(), open());
        // the second one recomputes the whole model at its first edit
        b.model.sql().execute_batch("PRAGMA user_version=0").unwrap();
        let b = {
            let mut e = Editor::new_in_memory().unwrap();
            e.swap_model(Model::from_bytes(&b.model.to_bytes().unwrap()).unwrap(), Some(lv)).unwrap();
            e
        };
        a.bg = true;
        a.set_large(0);
        for _ in 0..=SETTLED {
            a.index_step();
        }
        assert_eq!(a.index_job.view().is_some(), unknown, "a file of this version needs no check");
        (a, b, walls)
    }

    fn land(e: &mut Editor) {
        let t = web_time::Instant::now();
        while e.index_job.check.is_some() {
            e.index_step();
            assert!(t.elapsed().as_secs() < 120, "the check never came");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Every row of the model's tables but the journal.
    fn rows(e: &Editor) -> Vec<String> {
        let db = e.model.sql();
        let mut st = db.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT IN ('op','gid_gen') ORDER BY name").unwrap();
        let names: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        let mut out = vec![];
        for n in names {
            let Ok(mut st) = db.prepare(&format!("SELECT * FROM \"{n}\"")) else { continue };
            let k = st.column_count();
            let mut v: Vec<String> = st
                .query_map([], |r| Ok((0..k).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")))
                .unwrap()
                .map(|r| format!("{n}: {}", r.unwrap()))
                .filter(|r| !r.contains("project_uid"))
                .collect();
            v.sort();
            out.extend(v);
        }
        out
    }

    fn lists(e: &Editor) -> String {
        let rooms: Vec<_> = e.rooms.iter().map(|r| (&r.number, &r.rings)).collect();
        format!("{:?} {:?} {rooms:?}", e.walls, e.plan)
    }

    fn same(a: &Editor, b: &Editor, what: &str) {
        let (x, y) = (rows(a), rows(b));
        let d = x.iter().zip(&y).find(|(p, q)| p != q);
        assert!(x.len() == y.len() && d.is_none(), "{what}: {} and {} rows, {d:?}", x.len(), y.len());
        assert_eq!(lists(a), lists(b), "{what}");
    }

    fn heights(e: &mut Editor, ids: &[i64], h: f64) {
        assert!(crate::shell::panels::edit_walls(e, ids, None, Some(h)));
    }

    #[test]
    fn edits_right_after_opening_leave_nothing_for_later() {
        for unknown in [false, true] {
            let (mut a, mut b, w) = opened(unknown);
            for (ids, h) in [(&w[5..6], 2.9), (&w[8..12], 2.6)] {
                heights(&mut a, ids, h);
                heights(&mut b, ids, h);
                // every table, so every reader: schedules, panels, exports, the assistant
                same(&a, &b, "an early edit");
            }
            a.undo();
            b.undo();
            same(&a, &b, "its undo");
            land(&mut a);
            assert!(!a.model.derived_unknown());
            for e in [&mut a, &mut b] {
                heights(e, &w[1..2], 2.7);
            }
            same(&a, &b, "after the check");
            a.undo();
            b.undo();
            a.redo();
            b.redo();
            same(&a, &b, "undo and redo");
        }
    }

    #[test]
    fn tables_another_version_computed_otherwise_are_mended_by_the_next_edit() {
        let (a, mut b, w) = opened(true);
        a.model.sql().execute_batch("UPDATE wall_qty SET volume=volume*2").unwrap();
        let bytes = a.model.to_bytes().unwrap();
        let lv = a.level;
        let mut a = Editor::new_in_memory().unwrap();
        a.swap_model(Model::from_bytes(&bytes).unwrap(), Some(lv)).unwrap();
        a.bg = true;
        a.set_large(0);
        for _ in 0..=SETTLED {
            a.index_step();
        }
        land(&mut a);
        for e in [&mut a, &mut b] {
            heights(e, &w[1..2], 2.7);
        }
        same(&a, &b, "the whole model was recomputed");
    }
}
