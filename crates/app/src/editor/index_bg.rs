// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The first edit of a large model just opened. The index that makes a recompute partial is
//! built on a worker right after opening. An edit or undo that comes earlier writes its rows
//! and shows them at once; joints, room areas and quantities follow when the index is there.
//! Commands that read them (save, export, data, the assistant) recompute first.

use super::Editor;
use crate::jobs::{Job, JobView, Poll, CANCELLED};
use ddc_model::RegenIndex;

const STAGES: &[&str] = &["job.stage.prepare"];

/// The first picture of the model comes first: both at once would slow it.
const SETTLED: u8 = 3;

/// The worker's index and the model change it was begun at.
type Build = (Job<Option<RegenIndex>>, u64);

#[derive(Default)]
pub(crate) struct IndexJob {
    build: Option<Build>,
    /// Frames since the model was opened, up to `SETTLED`.
    frames: u8,
    tried: bool,
}

impl Drop for IndexJob {
    fn drop(&mut self) {
        if let Some((j, _)) = &self.build {
            j.cancel();
        }
    }
}

impl IndexJob {
    /// The next frames are wanted: the build waits for them or runs.
    pub(crate) fn pending(&self) -> bool {
        self.build.is_some() || self.frames < SETTLED
    }

    pub(crate) fn view(&self) -> Option<JobView> {
        self.build.as_ref().map(|b| b.0.view(STAGES, None))
    }

    /// The next edit then recomputes the whole model itself.
    pub(crate) fn cancel(&self) {
        if let Some((j, _)) = &self.build {
            j.cancel();
        }
    }
}

impl Editor {
    /// One step per frame: begins the index of a large model just opened or takes it in.
    pub(crate) fn index_step(&mut self) {
        // a drag keeps the lists it began with; an Apply holds the model
        if self.drag.is_some() || crate::ai::apply_job::away() || !self.model.sql().is_autocommit() {
            return;
        }
        if let Some((job, head)) = &mut self.index_job.build {
            let got = match job.poll() {
                Poll::Running => return,
                Poll::Done(i) => i.map(|i| (i, *head)),
                Poll::Failed(_) | Poll::Cancelled => None,
            };
            self.index_job.build = None;
            return self.index_land(got);
        }
        if self.model.index_warming() {
            return self.index_land(None);
        }
        if self.index_job.frames < SETTLED {
            self.index_job.frames += 1;
            return;
        }
        if std::mem::replace(&mut self.index_job.tried, true) || !self.bg || !self.model.index_missing() || !self.large_model() {
            return;
        }
        let Ok((copy, head)) = self.model.warm_index() else { return };
        let job = Job::spawn_sized("job.title.open", Some(64 << 20), move |c| {
            c.phase("job.stage.prepare", 0.0, 1.0);
            c.set_total(3);
            let got = copy.recompute_index(&mut || {
                c.add(1);
                !c.is_cancelled()
            });
            if c.is_cancelled() {
                return Err(CANCELLED.into());
            }
            got.map_err(crate::heavy::err_text)
        });
        self.index_job.build = Some((job, head));
    }

    /// Derived tables an edit right after opening left to the index are recomputed now.
    pub(crate) fn settle_index(&mut self) {
        if self.model.derived_owed() && !crate::ai::apply_job::away() {
            self.index_job.cancel();
            self.index_job.build = None;
            self.index_land(None);
        }
    }

    fn index_land(&mut self, got: Option<(RegenIndex, u64)>) {
        let since = self.model.change_head();
        let done = match self.model.end_warm(got) {
            Ok(false) => return,
            Ok(true) => self.reload_since(since),
            Err(e) => Err(e),
        };
        if let Err(e) = done {
            self.status = Some(e.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elem::big_model::{storey, types};
    use ddc_model::Model;

    /// The same file opened twice and its walls; the index of the first is being built.
    fn opened() -> (Editor, Editor, Vec<i64>) {
        let mut m = Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        let walls = storey(&mut m, lv, ty, 4, 3);
        let bytes = m.to_bytes().unwrap();
        let open = || {
            let mut e = Editor::new_in_memory().unwrap();
            e.swap_model(Model::from_bytes(&bytes).unwrap(), Some(lv)).unwrap();
            e
        };
        let (mut a, b) = (open(), open());
        a.bg = true;
        a.set_large(0);
        for _ in 0..=SETTLED {
            a.index_step();
        }
        assert!(a.model.index_warming(), "begun once the first frames are out");
        (a, b, walls)
    }

    fn land(e: &mut Editor) {
        let t = web_time::Instant::now();
        while e.index_job.build.is_some() {
            e.index_step();
            assert!(t.elapsed().as_secs() < 120, "the index never came");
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
    fn the_first_edit_recomputes_only_what_it_touched() {
        let (mut a, mut b, w) = opened();
        land(&mut a);
        assert!(!a.model.index_missing() && b.model.index_missing());
        same(&a, &b, "opened");
        for e in [&mut a, &mut b] {
            heights(e, &w[3..4], 2.5);
        }
        same(&a, &b, "the first edit");
        a.undo();
        b.undo();
        same(&a, &b, "its undo");
    }

    #[test]
    fn edits_before_the_index_show_at_once_and_end_as_without_it() {
        let (mut a, mut b, w) = opened();
        for e in [&mut a, &mut b] {
            heights(e, &w[5..6], 2.9);
            heights(e, &w[8..12], 2.6);
            e.undo();
            heights(e, &w[1..2], 2.7);
        }
        assert!(a.model.derived_owed(), "the recompute waits");
        let h = |e: &Editor, id: i64| e.walls.iter().find(|x| x.id == id).map(|x| x.height);
        assert_eq!((h(&a, w[5]), h(&a, w[1])), (Some(2.9), Some(2.7)), "the edit itself is there");
        land(&mut a);
        assert!(!a.model.derived_owed());
        same(&a, &b, "the index arrived");
        for k in 0..2 {
            a.undo();
            b.undo();
            same(&a, &b, &format!("undo {k}"));
        }
        a.redo();
        b.redo();
        same(&a, &b, "redo");
    }

    #[test]
    fn a_command_that_reads_the_quantities_does_not_see_old_ones() {
        let (mut a, mut b, w) = opened();
        for e in [&mut a, &mut b] {
            heights(e, &w[5..6], 2.9);
        }
        // a worker's copy is right too
        let m = a.model.worker_copy().unwrap().open().unwrap();
        let sum = |m: &Model| m.sql().query_row("SELECT sum(volume) FROM wall_qty", [], |r| r.get::<_, f64>(0)).unwrap();
        assert!((sum(&m) - sum(&b.model)).abs() < 1e-9 && (sum(&a.model) - sum(&b.model)).abs() > 1e-3);
        a.settle_index();
        assert!(!a.model.derived_owed() && !a.model.index_warming());
        same(&a, &b, "recomputed before the command");
    }
}
