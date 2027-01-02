// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A file of an older version shows its rolled steel members with the weights of the section
//! tables: they are counted on a copy after opening and written to the working copy. The file
//! itself changes only with the next save.

use std::sync::Arc;

use ddc_model::Weights;

use super::Editor;
use crate::fault::Said as _;
use crate::jobs::{Job, JobView, Poll, CANCELLED};

const STAGES: &[&str] = &["job.stage.requant"];

#[derive(Default)]
pub(crate) struct WeighJob {
    /// The count and the change head it began at.
    job: Option<(Job<Weights>, u64)>,
}

impl Drop for WeighJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl WeighJob {
    pub(crate) fn pending(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn view(&self) -> Option<JobView> {
        self.job.as_ref().map(|j| j.0.view(STAGES, None))
    }

    /// The figures of the older version stay.
    pub(crate) fn cancel(&self) {
        if let Some(j) = &self.job {
            j.0.cancel();
        }
    }
}

impl Editor {
    /// One step per frame, after the check of the model just opened.
    pub(crate) fn weigh_step(&mut self) {
        if crate::ai::apply_job::away() || !self.model.sql().is_autocommit()
            || self.index_job.pending()
            || self.heavy.is_some()
        {
            return;
        }
        if let Some((job, since)) = &mut self.weigh_job.job {
            let since = *since;
            let done = match job.poll() {
                Poll::Running => return,
                Poll::Done(w) => Some(w),
                Poll::Failed(_) | Poll::Cancelled => None,
            };
            self.weigh_job.job = None;
            match done {
                // edited meanwhile: counted again from what is there now
                Some(_) if self.model.change_head() != since => {}
                Some(w) => match self.model.take_weights(w) {
                    Ok(wrote) => {
                        if wrote {
                            self.revision += 1;
                            if !self.project.read_only() {
                                self.mark_unsaved();
                            }
                        }
                    }
                    Err(e) => {
                        self.model.keep_weights();
                        self.status = Some(e.in_words());
                    }
                },
                None => self.model.keep_weights(),
            }
            return;
        }
        if !self.model.weights_due() {
            return;
        }
        let since = self.model.change_head();
        let Ok(copy) = self.model.weighing() else {
            self.model.keep_weights();
            return;
        };
        let job = Job::spawn_sized("job.title.checks", Some(64 << 20), move |c| {
            c.phase("job.stage.requant", 0.0, 1.0);
            let count = c.clone();
            let tick: ddc_model::TickFn = Arc::new(move |_, done, total| {
                count.set_total(total);
                count.set(done);
            });
            let new = ddc_model::with_ticks(tick, || ddc_geom::cancel::scope(&c.token(), || copy.run()));
            if c.is_cancelled() {
                return Err(CANCELLED.into());
            }
            new.map_err(crate::heavy::err_text)
        });
        self.weigh_job.job = Some((job, since));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, Model};

    /// A beam as 2.1.5 left it, with its volume by the plate outline.
    fn old_file() -> (Vec<u8>, i64, i64, f64) {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let ipe = m.add_catalog_member_type("IPE 300").unwrap();
        let spec = BeamSpec {
            top_level: None,
            level: l0,
            member_type: ipe,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: ddc_geom::member::Just::Center,
            zjust: ddc_geom::member::Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        };
        let id = m.add_beam(&spec).unwrap();
        let plate = ddc_geom::steel::rolled::find("IPE 300").unwrap().shape.area() * 6.0;
        m.sql().execute("UPDATE member_qty SET volume=?1", [plate]).unwrap();
        m.sql().execute("UPDATE meta SET value='ddc 2.1.5' WHERE key='writer_stamp'", []).unwrap();
        m.sql().execute_batch("PRAGMA user_version=0").unwrap();
        (m.to_bytes().unwrap(), l0, id, plate)
    }

    fn run(ed: &mut Editor, cancel: bool) {
        for _ in 0..2000 {
            ed.index_step();
            ed.weigh_step();
            if cancel {
                ed.weigh_job.cancel();
            }
            if !ed.index_job.pending() && !ed.weigh_job.pending() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the count did not end");
    }

    #[test]
    fn an_old_file_gets_table_weights_after_opening_or_keeps_its_own_on_cancel() {
        let (bytes, level, beam, plate) = old_file();
        let table = ddc_geom::steel::rolled::find("IPE 300").unwrap().props.area * 6.0;
        for cancel in [false, true] {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.swap_model(Model::from_bytes(&bytes).unwrap(), Some(level)).unwrap();
            run(&mut ed, cancel);
            let got = ed.model.beam_quantities(beam).unwrap().volume;
            let want = if cancel { plate } else { table };
            assert!((got - want).abs() < 1e-6, "cancel {cancel}: {got} instead of {want}");
            assert_eq!(ed.model.weights_refigured(), !cancel);
            assert_eq!(ed.model.weights_kept(), cancel);
            assert!(cancel || ed.is_model_dirty(), "the file does not have these figures yet");
        }
    }
}
