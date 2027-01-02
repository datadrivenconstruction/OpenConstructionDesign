// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The table of a big project is built on a worker from a copy of the model, so the window keeps
//! drawing. The former table stays, marked, until the new one is ready. One build at a time.

use super::{Action, View};
use crate::editor::Editor;
use crate::jobs::{Job, Poll};
use crate::schedule::{build_scope_until, count_scope, Cat, Scope, Table};
use crate::shell::EditorApp;
use crate::units::{precision, Units};
use ddc_ui::Theme;

/// From this many elements a table is built on a worker.
pub(crate) const BIG: i64 = 20_000;

const STAGES: &[&str] = &["save.stage.snapshot", "job.stage.kernel"];

/// The model, category, units, precision and language a table was built for.
pub(super) type Key = ((u64, u64), Cat, Units, (usize, usize), ddc_ui::i18n::Lang);

pub(super) struct Built {
    counts: Vec<usize>,
    table: Table,
}

pub(super) struct Work {
    key: Key,
    scope: Scope,
    /// `None`: ended without a table.
    job: Option<Job<Built>>,
    /// The person stopped it: it starts again only by "Read again" or a newer state.
    stopped: bool,
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel();
        }
    }
}

pub(crate) fn big(ed: &Editor, limit: i64) -> bool {
    let mut tables: Vec<&str> = Cat::ALL.iter().filter_map(|c| c.table()).collect();
    tables.sort_unstable();
    tables.dedup();
    let rows = |t: &&str| ed.model.sql().query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    tables.iter().map(rows).sum::<i64>() >= limit
}

fn start(a: &mut EditorApp, key: Key) {
    let (cat, lang, scope) = (a.table.cat, a.table.lang, a.table.scope.clone());
    let (listed, level) = (scope.clone(), a.ed.level);
    let job = crate::export_job::copy_job(a, "job.title.view", STAGES, move |ed, c| {
        ed.set_level(level);
        let stop = || c.is_cancelled();
        let mut counts = vec![];
        for x in Cat::ALL {
            if stop() {
                return Err(crate::jobs::CANCELLED.to_string());
            }
            counts.push(count_scope(ed, x, &listed));
        }
        let table = build_scope_until(ed, cat, lang, &listed, &stop);
        if stop() {
            return Err(crate::jobs::CANCELLED.to_string());
        }
        Ok(Built { counts, table })
    });
    match job {
        Ok(job) => a.table.work = Some(Work { key, scope, job: Some(job), stopped: false }),
        // no copy to work on: built here, as a small one is
        Err(_) => a.table.sync(&a.ed),
    }
}

/// Cancels a build nobody waits for; it is kept until its worker has ended, so that there is
/// never a second copy of the model.
fn retire(v: &mut View) {
    let running = v.work.as_mut().and_then(|w| w.job.as_mut()).is_some_and(|j| {
        j.cancel();
        matches!(j.poll(), Poll::Running)
    });
    if !running {
        v.work = None;
    }
}

/// Brings the table up to the model. `false`: the table shown is of a former state.
pub(crate) fn ready(a: &mut EditorApp) -> bool {
    // the stand-in of a model that is away has no rows: a table of it would release a waiting file
    if crate::ai::apply_job::away() {
        return false;
    }
    let current = build(a);
    let u = a.ed.tool.units;
    a.table.mark_renewing(!current, u);
    current
}

fn build(a: &mut EditorApp) -> bool {
    a.table.follow_mark(&a.ed);
    let key: Key = (a.ed.cache_key(), a.table.cat, a.ed.tool.units, precision(), a.table.lang);
    a.table.adopt_level_step(&a.ed, key);
    if a.table.is_current(key) || !a.ed.bg || !big(&a.ed, a.table.limit) {
        retire(&mut a.table);
        a.table.sync(&a.ed);
        return true;
    }
    // inside a transaction every key is new: the build waits for its end
    if !a.ed.model.sql().is_autocommit() {
        return false;
    }
    let rest = |k: Key| (k.1, k.2, k.3, k.4);
    if let Some(w) = a.table.work.as_mut() {
        let same = w.scope == a.table.scope && rest(w.key) == rest(key) && (w.key.0 == key.0 || a.ed.level_only(w.key.0, key.0));
        if let Some(job) = w.job.as_mut() {
            if !same {
                job.cancel();
            }
            match job.poll() {
                Poll::Running => return false,
                Poll::Done(b) if same => {
                    a.table.work = None;
                    a.table.install(&a.ed, key, b.counts, b.table);
                    return true;
                }
                Poll::Failed(e) => {
                    w.job = None;
                    a.sh.toasts.push(ddc_ui::notify::Level::Warning, e, None);
                    a.table.drop_waiting();
                    return false;
                }
                // stopped by the person; otherwise it was replaced and the newer one starts
                _ if same && w.stopped => {
                    w.job = None;
                    return false;
                }
                _ => {}
            }
        } else if same {
            return false;
        }
    }
    a.table.work = None;
    start(a, key);
    a.table.is_current(key)
}

/// What a waiting command would have written or read.
fn name_of(a: &Action) -> String {
    match a {
        Action::Export(p) | Action::Import(p) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        _ => crate::tr("sched_import.preview_title", &[]),
    }
}

impl View {
    /// Every command of the table passes here. A typed value is written at once, by the id of
    /// its row's element. Export and import wait for a table built after every write; what
    /// writes or copies by the contents of the shown rows is refused while it is renewed.
    /// Returns what runs now and whether anything was refused.
    pub(crate) fn gate(&mut self, current: bool, acts: Vec<Action>) -> (Vec<Action>, bool) {
        // a tab picked this frame: the table is still the former one
        let current = current && self.key.is_some() && self.table.as_ref().is_some_and(|t| t.cat == self.cat);
        let files_now = current && !acts.iter().any(|a| matches!(a, Action::Edit(..) | Action::Paste(_) | Action::Fill));
        let mut refused = false;
        let mut run = vec![];
        if files_now {
            for (cat, a) in std::mem::take(&mut self.held) {
                if cat == self.cat {
                    run.push(a);
                } else {
                    self.lost.push(name_of(&a));
                }
            }
        }
        for a in acts {
            match a {
                Action::Select(_)
                | Action::Show(_)
                | Action::SaveView
                | Action::UpdateView(_)
                | Action::Close
                | Action::Fold
                | Action::Edit(..) => run.push(a),
                Action::Export(_) | Action::Import(_) | Action::ImportApply if files_now => run.push(a),
                Action::Export(_) | Action::Import(_) | Action::ImportApply => {
                    let kind = std::mem::discriminant(&a);
                    // a second choice replaces the first
                    self.held.retain(|(_, b)| std::mem::discriminant(b) != kind);
                    self.held.push((self.cat, a));
                }
                Action::Copy | Action::Paste(_) | Action::Fill if current => run.push(a),
                Action::Copy | Action::Paste(_) | Action::Fill => refused = true,
            }
        }
        (run, refused)
    }

    /// Another model: nothing shown, waiting or being read stands for it.
    pub(crate) fn forget_project(&mut self) {
        self.drop_waiting();
        self.cancel_read();
        self.import = None;
        self.work = None;
        (self.table, self.key, self.counted) = (None, None, None);
        (self.active, self.editing, self.anchor) = (None, None, None);
        self.dirty = true;
        self.reorder(Units::Metric);
    }

    /// The build was stopped or failed: no new table comes by itself.
    pub(crate) fn build_ended(&self) -> bool {
        self.work.as_ref().is_some_and(|w| w.stopped || w.job.is_none())
    }

    /// Nothing waits any longer: each file is named.
    pub(crate) fn drop_waiting(&mut self) {
        let dropped = std::mem::take(&mut self.held);
        self.lost.extend(dropped.iter().map(|(_, a)| name_of(a)));
    }

    pub(crate) fn has_waiting(&self) -> bool {
        !self.held.is_empty()
    }

    /// The element of a row of a former table is still there.
    pub(crate) fn row_lives(&self, ed: &Editor, ri: usize) -> bool {
        let Some(tb) = self.table.as_ref() else { return false };
        let Some(r) = tb.rows.get(ri) else { return false };
        let Some(from) = tb.cat.table() else { return true };
        let sql = format!("SELECT COUNT(*) FROM {from} WHERE id = ?1");
        ed.model.sql().query_row(&sql, [r.id], |n| n.get::<_, i64>(0)).map_or(true, |n| n > 0)
    }

    /// A written or waiting value shows in its cell until the table is built again.
    pub(crate) fn echo(&mut self, ri: usize, j: usize, text: &str, u: Units) {
        self.searched.clear();
        let Some(tb) = self.table.as_mut() else { return };
        let Some(kind) = tb.cols.get(j).map(|c| c.kind) else { return };
        let Some(cell) = tb.rows.get_mut(ri).and_then(|r| r.vals.get_mut(j)) else { return };
        let number = super::super::cell_num(text, kind, u, super::super::ui_decimal_mark());
        match (kind.numeric(), number) {
            (false, _) => *cell = crate::schedule::Val::T(text.trim().to_string()),
            (true, Ok(x)) => *cell = crate::schedule::Val::N(x),
            (true, Err(_)) => {}
        }
    }

    /// Marks the table as of a former state or not. Rows built for other levels or filters mean
    /// something else, so they are taken off until the new ones are there.
    fn mark_renewing(&mut self, renewing: bool, u: Units) {
        self.renewing = renewing;
        let now = (self.scope.clone(), self.tabs[self.cat.index()].filters.clone());
        if !renewing {
            self.built_for = now;
            return;
        }
        if now == self.built_for {
            return;
        }
        let Some(tb) = self.table.as_mut().filter(|t| t.cat == self.cat && !t.rows.is_empty()) else { return };
        tb.rows.clear();
        tb.row_phase.clear();
        tb.gaps.clear();
        self.searched.clear();
        (self.active, self.editing, self.anchor) = (None, None, None);
        // no key stands for a table without its rows
        self.key = None;
        self.dirty = true;
        self.reorder(u);
    }

    /// Over a table of a former state: the progress with Cancel, or, once stopped, the way to
    /// start again.
    pub(crate) fn show_renewing(&mut self, ui: &mut egui::Ui, th: &Theme) {
        let Some(work) = &mut self.work else { return };
        let mut cancelled = false;
        match &work.job {
            Some(job) => {
                let text = crate::tr("job.title.view", &[]);
                if crate::ui_kit::progress_row(ui, job.fraction(), &text, crate::tr("job.cancel", &[])) {
                    job.cancel();
                    work.stopped = true;
                    cancelled = true;
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            None => {
                if ddc_ui::widgets::Button::secondary(&crate::tr("schm.links.again", &[])).show(ui, th).clicked() {
                    self.work = None;
                    ui.ctx().request_repaint();
                }
            }
        }
        if cancelled {
            self.drop_waiting();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> EditorApp {
        // the room is drawn before the app arms Select
        let mut ed = Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut ed);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.bg = true;
        a.table.limit = 1;
        a
    }

    fn wait(a: &mut EditorApp) {
        for _ in 0..2000 {
            if ready(a) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the table never came");
    }

    fn delete_a_wall(a: &mut EditorApp) {
        let w = a.ed.walls[0].id;
        a.ed.selection = vec![crate::editor::Sel::Wall(w)];
        a.ed.delete_selection();
    }

    #[test]
    fn a_big_table_is_built_off_the_window_thread_and_the_former_one_stays() {
        let mut a = app();
        assert!(!ready(&mut a), "a worker builds it");
        assert!(a.table.table.is_none());
        wait(&mut a);
        let rows = a.table.table.as_ref().unwrap().rows.len();
        assert!(rows > 0);
        assert_eq!(a.table.counts[Cat::Walls.index()], rows);
        a.table.active = Some((0, 0));
        delete_a_wall(&mut a);
        assert!(!ready(&mut a), "the table of before the change is not current");
        assert_eq!(a.table.table.as_ref().unwrap().rows.len(), rows, "and stays meanwhile");
        wait(&mut a);
        assert_eq!(a.table.table.as_ref().unwrap().rows.len(), rows - 1);
    }

    /// Every command of the table: (name, the command, passes, waits) while it is renewed;
    /// neither: refused.
    #[test]
    fn while_the_table_is_renewed_no_command_acts_on_the_former_rows() {
        use crate::editor::Sel;
        let cases: Vec<(&str, fn() -> Action, bool, bool)> = vec![
            ("select", || Action::Select(vec![Sel::Wall(1)]), true, false),
            ("show", || Action::Show(vec![Sel::Wall(1)]), true, false),
            ("save view", || Action::SaveView, true, false),
            ("update view", || Action::UpdateView("k".into()), true, false),
            ("close", || Action::Close, true, false),
            ("fold", || Action::Fold, true, false),
            ("typed value", || Action::Edit(0, 0, "1".into()), true, false),
            ("export", || Action::Export("a.xlsx".into()), false, true),
            ("import", || Action::Import("a.xlsx".into()), false, true),
            ("copy", || Action::Copy, false, false),
            ("paste", || Action::Paste("1".into()), false, false),
            ("fill down", || Action::Fill, false, false),
            ("apply import", || Action::ImportApply, false, true),
        ];
        let mut a = app();
        wait(&mut a);
        for (name, make, passes, waits) in cases {
            a.table.held.clear();
            let (run, refused) = a.table.gate(false, vec![make()]);
            assert_eq!((run.len() == 1, a.table.held.len() == 1, refused), (passes, waits, !passes && !waits), "{name}");
            let (run, refused) = a.table.gate(true, vec![]);
            assert_eq!((run.len() == 1, refused), (waits, false), "{name}: runs with the new table");
        }
        // a tab picked in the same frame: the former category takes no write
        a.table.cat = Cat::Doors;
        let (run, refused) = a.table.gate(true, vec![Action::Paste("1".into())]);
        assert!(run.is_empty() && refused);
    }

    #[test]
    fn a_file_waits_for_a_table_built_after_the_typed_value() {
        let mut a = app();
        wait(&mut a);
        let edit = Action::Edit(0, 0, "7".into());
        let (run, _) = a.table.gate(true, vec![edit, Action::Export("a.xlsx".into())]);
        assert!(matches!(&run[..], [Action::Edit(..)]));
        a.table.gate(false, vec![Action::Export("b.xlsx".into())]);
        let (run, refused) = a.table.gate(true, vec![]);
        assert!(!refused && matches!(&run[..], [Action::Export(p)] if p.ends_with("b.xlsx")));
    }

    #[test]
    fn a_waiting_file_is_not_released_while_the_model_is_away() {
        let mut a = app();
        wait(&mut a);
        a.table.gate(false, vec![Action::Export("a.xlsx".into())]);
        delete_a_wall(&mut a);
        crate::ai::apply_job::set_away_for_test(true);
        a.ed.bg = false;
        let current = ready(&mut a);
        crate::ai::apply_job::set_away_for_test(false);
        assert!(!current);
        assert_eq!(a.table.held.len(), 1);
    }

    #[test]
    fn a_waiting_file_that_will_not_be_written_is_named() {
        let mut a = app();
        wait(&mut a);
        a.table.gate(false, vec![Action::Export("a.xlsx".into())]);
        a.table.cat = Cat::Doors;
        wait(&mut a);
        assert!(a.table.gate(true, vec![]).0.is_empty());
        a.table.gate(false, vec![Action::Export("b.xlsx".into())]);
        a.table.drop_waiting();
        assert_eq!(a.table.lost, ["a.xlsx", "b.xlsx"]);
    }

    #[test]
    fn a_row_of_a_deleted_element_takes_no_value() {
        let mut a = app();
        wait(&mut a);
        assert!(a.table.row_lives(&a.ed, 0));
        let w = a.table.table.as_ref().unwrap().rows[0].id;
        a.ed.selection = vec![crate::editor::Sel::Wall(w)];
        a.ed.delete_selection();
        assert!(!a.table.row_lives(&a.ed, 0));
    }

    #[test]
    fn a_refused_value_of_a_row_on_another_level_is_not_shown_as_written() {
        let mut a = app();
        let top = a.ed.add_level("Upper", 3.0).unwrap();
        a.table.scope = Scope::Building;
        wait(&mut a);
        a.ed.set_level(top);
        wait(&mut a);
        let j = a.table.table.as_ref().unwrap().cols.iter().position(|c| c.key == "h").unwrap();
        let shown = |a: &EditorApp| match a.table.table.as_ref().unwrap().rows[0].vals[j] {
            crate::schedule::Val::N(x) => x,
            _ => panic!("a height"),
        };
        let was = shown(&a);
        a.run_table_acts(&egui::Context::default(), vec![Action::Edit(0, j, "0".into())]);
        assert_eq!(shown(&a), was);
    }

    #[test]
    fn another_project_takes_the_rows_and_the_waiting_files_away() {
        let mut a = app();
        wait(&mut a);
        a.table.gate(false, vec![Action::Export("a.xlsx".into())]);
        a.table.forget_project();
        assert!(a.table.table.is_none() && a.table.work.is_none() && !a.table.has_waiting());
        assert_eq!(a.table.lost, ["a.xlsx"]);
    }

    #[test]
    fn a_new_filter_on_a_renewed_table_takes_its_former_rows_off() {
        let mut a = app();
        wait(&mut a);
        delete_a_wall(&mut a);
        assert!(!ready(&mut a));
        assert!(!a.table.table.as_ref().unwrap().rows.is_empty());
        a.table.tabs[Cat::Walls.index()].filters[0] = "1".into();
        assert!(!ready(&mut a) || !a.table.renewing);
        if a.table.renewing {
            assert!(a.table.table.as_ref().unwrap().rows.is_empty());
        }
        wait(&mut a);
        assert!(!a.table.renewing);
    }

    #[test]
    fn a_switch_of_the_level_keeps_a_big_table() {
        let mut a = app();
        let ground = a.ed.level;
        let top = a.ed.add_level("Upper", 3.0).unwrap();
        wait(&mut a);
        a.ed.set_level(top);
        assert!(ready(&mut a) && a.table.work.is_none(), "no build for a level switch");
        a.ed.set_level(ground);
        a.ed.set_level(top);
        assert!(ready(&mut a) && a.table.work.is_none());
    }

    #[test]
    fn a_stopped_table_stays_stopped_and_a_newer_state_starts_again() {
        let mut a = app();
        assert!(!ready(&mut a));
        let w = a.table.work.as_mut().unwrap();
        w.job.as_ref().unwrap().cancel();
        w.stopped = true;
        for _ in 0..50 {
            assert!(!ready(&mut a));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        delete_a_wall(&mut a);
        wait(&mut a);
    }
}
