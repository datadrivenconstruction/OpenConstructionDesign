// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Model state" on top of the lists of errors and warnings: faults, checks, AI values nobody
//! verified and, with the ERP link on, what blocks publishing. The checks run on a copy off the
//! UI thread; their result belongs to one revision of one project and says so once it is old.
use super::faults::{self, Counts};
use super::EditorApp;
use crate::ai::ui::checks::{self, Summary};
use crate::editor::Editor;
use crate::jobs::{Job, Poll, Progress};
use ddc_model::checks::{run_all, CheckScope, Finding};
use ddc_model::Model;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{badge, Button, Tone};
use ddc_ui::Catalog;
use egui::{self, Ui};
use std::sync::Arc;

type Found = Vec<Finding>;

#[derive(Default)]
pub struct State {
    job: Option<(checks::Stamp, Job<Found>)>,
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Check,
    Stop,
    Show,
}

/// What the section shows this frame.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub faults: Counts,
    /// Result of the last check of this project and when it ran.
    pub last: Option<(Summary, String)>,
    /// The model was edited after that check.
    pub old: bool,
    pub running: bool,
    pub failed: bool,
    pub erp: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    /// Value badges; the words carry the meaning, the tone repeats it.
    pub values: Vec<(String, Tone)>,
    /// "Show": ready, or why it is not.
    pub show: Option<Result<(), String>>,
}

pub fn rows(v: &View, c: &Catalog) -> Vec<Row> {
    let counted = |parts: &[(&str, usize, Tone)]| -> Vec<(String, Tone)> {
        let some: Vec<_> = parts.iter().filter(|p| p.1 > 0).map(|p| (c.plural(p.0, p.1 as u64), p.2)).collect();
        if some.is_empty() {
            vec![(c.t("ms.none"), Tone::Success)]
        } else {
            some
        }
    };
    let f = v.faults;
    let mut out = vec![Row {
        label: c.t("ms.faults"),
        values: counted(&[
            ("ms.errors", f.errors as usize, Tone::Danger),
            ("ms.warnings", f.warnings as usize, Tone::Warning),
        ]),
        show: None,
    }];
    let checked = |label: &str, some: &dyn Fn(&Summary) -> (Vec<(String, Tone)>, bool)| {
        let (values, show) = match &v.last {
            None => (vec![(c.t("ms.never"), Tone::Neutral)], Err(c.t("ms.show.never"))),
            Some((s, _)) => {
                let (values, any) = some(s);
                let ready = match (any, v.old) {
                    (false, _) => Err(c.t("ms.show.none")),
                    (true, true) => Err(c.t("ms.show.old")),
                    (true, false) => Ok(()),
                };
                (values, ready)
            }
        };
        Row { label: c.t(label), values, show: Some(show) }
    };
    out.push(checked("ms.checks", &|s| {
        let parts = [
            ("ms.errors", s.errors, Tone::Danger),
            ("ms.warnings", s.warnings, Tone::Warning),
            ("ms.notes", s.notes, Tone::Neutral),
        ];
        (counted(&parts), s.errors + s.warnings + s.notes > 0)
    }));
    out.push(checked("ms.ai", &|s| (counted(&[("ms.values", s.ai, Tone::Warning)]), s.ai > 0)));
    if v.erp {
        out.push(checked("ms.erp", &|s| (counted(&[("ms.findings", s.stops, Tone::Danger)]), s.stops > 0)));
    }
    out
}

/// The line under the rows: when the checks ran, and whether that still describes the model.
pub fn note(v: &View, c: &Catalog) -> Option<String> {
    if v.running {
        return Some(c.t("ms.running"));
    }
    if v.failed {
        return Some(c.t("ms.failed"));
    }
    let (_, at) = v.last.as_ref()?;
    Some(c.tf(if v.old { "ms.old" } else { "ms.at" }, &[("time", at)]))
}

/// One line in reading direction that wraps when it has to.
fn line(ui: &mut Ui, th: &ddc_ui::Theme, add: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(ui.available_width(), th.d().control);
    ui.allocate_ui_with_layout(size, ddc_ui::i18n::layout_dir().with_main_wrap(true), |ui| {
        ui.set_min_size(size);
        ui.spacing_mut().item_spacing.x = space::SM;
        add(ui);
    });
}

pub fn section(ui: &mut Ui, th: &ddc_ui::Theme, c: &Catalog, v: &View) -> Option<Act> {
    let mut act = None;
    let tip = |key: &str| ddc_ui::rtl::display(&c.t(key)).into_owned();
    if !crate::ui_kit::heading_keyed(ui, "ms.section", &tip("ms.title"), None) {
        ui.separator();
        return None;
    }
    for (i, r) in rows(v, c).iter().enumerate() {
        ui.push_id(("ms.row", i), |ui| {
            line(ui, th, |ui| {
                let label = ddc_ui::rtl::display(&r.label).into_owned();
                ui.label(egui::RichText::new(label).font(th.font(Role::Body)));
                for (text, tone) in &r.values {
                    badge(ui, th, text, *tone);
                }
                let Some(ready) = &r.show else { return };
                let label = c.t("ms.show");
                let b = Button::quiet(&label).small();
                let b = ui.add_enabled_ui(ready.is_ok(), |ui| b.show(ui, th)).inner;
                let b = match ready {
                    Ok(()) => b.on_hover_text(tip("ms.show.tip")),
                    Err(why) => b.on_disabled_hover_text(ddc_ui::rtl::display(why).into_owned()),
                };
                if b.clicked() {
                    act = Some(Act::Show);
                }
            });
        });
    }
    line(ui, th, |ui| {
        let (key, about, what) = match (v.running, v.last.is_some()) {
            (true, _) => ("ms.stop", "ms.stop.tip", Act::Stop),
            (false, true) => ("ms.again", "ms.run.tip", Act::Check),
            (false, false) => ("ms.run", "ms.run.tip", Act::Check),
        };
        let label = c.t(key);
        if Button::secondary(&label).small().show(ui, th).on_hover_text(tip(about)).clicked() {
            act = Some(what);
        }
    });
    // the line keeps its place while it is empty: the list below does not jump
    let size = egui::vec2(ui.available_width(), th.d().row);
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(ddc_ui::i18n::text_align()), |ui| {
        ui.set_min_size(size);
        if let Some(text) = note(v, c) {
            let col = if v.failed && !v.running { th.c("error") } else { th.c("text.secondary") };
            ddc_ui::widgets::wrapped_label(ui, &text, th.font(Role::Body), col, 3);
        }
    });
    ui.separator();
    act
}

/// The checks over a copy of the project: the window stays live on a large model.
fn start(ed: &Editor) -> Result<Job<Found>, String> {
    let snap = crate::deliver::snapshot_of(ed)?;
    Ok(Job::spawn("job.title.checks", move |_: &Arc<Progress>| {
        let m = Model::open_work_snapshot(snap.path()).map_err(|e| e.to_string())?;
        match run(&m) {
            // a rule that creates a table on first use cannot run read-only: a private copy
            Err(e) if e.contains("readonly") => {
                let copy = crate::save::temp_copy();
                let res = ddc_model::save_project_file(snap.path(), &copy, &mut |_, _| Ok(()))
                    .map_err(|e| e.to_string())
                    .and_then(|_| Model::open(&copy.to_string_lossy()).map_err(|e| e.to_string()))
                    .and_then(|m| run(&m));
                ddc_model::remove_db_files(&copy);
                res
            }
            r => r,
        }
    }))
}

fn run(m: &Model) -> Result<Found, String> {
    run_all(m, None, &CheckScope::All, usize::MAX).map_err(|e| match e {
        ddc_model::Error::Cancelled => crate::jobs::CANCELLED.into(),
        e => e.to_string(),
    })
}

impl EditorApp {
    /// Takes the result of a finished check, once per frame.
    pub(super) fn poll_model_state(&mut self, ctx: &egui::Context) {
        if super::FREEZE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Some((stamp, job)) = &mut self.model_state.job else { return };
        match job.poll() {
            Poll::Running => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Poll::Done(f) => checks::keep(stamp.clone(), f),
            Poll::Failed(_) => self.model_state.failed = true,
            Poll::Cancelled => {}
        }
        self.model_state.job = None;
        ctx.request_repaint();
    }

    pub(super) fn model_state_view(&self) -> View {
        let now = checks::Stamp::of(&self.ed);
        let last = checks::last(&now);
        View {
            faults: faults::counts(&self.faults.list),
            old: last.as_ref().is_some_and(|l| l.0 != now),
            last: last.map(|(_, s, at)| (s, at)),
            running: self.model_state.job.is_some(),
            failed: self.model_state.failed,
            erp: self.prefs.erp_link,
        }
    }

    pub(super) fn model_state_act(&mut self, act: Option<Act>) {
        match act {
            None => {}
            Some(Act::Check) => {
                let stamp = checks::Stamp::of(&self.ed);
                match start(&self.ed) {
                    Ok(job) => {
                        self.model_state = State { job: Some((stamp, job)), failed: false };
                    }
                    Err(_) => self.model_state.failed = true,
                }
            }
            Some(Act::Stop) => {
                if let Some((_, job)) = &self.model_state.job {
                    job.cancel();
                }
            }
            Some(Act::Show) => {
                // the findings open in the panel these windows would cover
                (self.faults.open, self.warnings_open) = (false, false);
                crate::ai::ui::show_checks(self);
            }
        }
    }
}

/// Throw-away: scenes for pictures and frame times on a big model.
pub(crate) fn picture(a: &mut EditorApp, ctx: &egui::Context, what: &str, pass: &mut dyn FnMut(&mut EditorApp)) {
    let t = std::time::Instant::now();
    let (verb, arg) = what.split_once(' ').unwrap_or((what, ""));
    match verb {
        "check" => {
            a.model_state_act(Some(Act::Check));
            println!("check: ui thread {:?}", t.elapsed());
            while a.model_state.job.is_some() {
                pass(a);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            println!("check: done after {:?}", t.elapsed());
        }
        "running" => a.model_state_act(Some(Act::Check)),
        "freeze" => super::FREEZE.store(arg != "off", std::sync::atomic::Ordering::Relaxed),
        "show" => a.model_state_act(Some(Act::Show)),
        "erp" => a.prefs.erp_link = true,
        "faults" => a.faults.open = true,
        "closefaults" => a.faults.open = false,
        "warnings" => a.warnings_open = arg != "off",
        "undo" => a.ed.undo(),
        "tasks" => {
            a.import_job = Some(crate::import::Job::demo(arg.into(), (1, 2)));
            let o = crate::deliver::Outputs::defaults();
            let target = crate::deliver::Target { dir: "never".into(), stem: "never".into() };
            crate::deliver::ui::with(|d| {
                d.run = Some(crate::deliver::Run::start(o, target, vec![], false));
                d.shown = false;
            });
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        "list" => egui::Popup::open_id(ctx, egui::Id::new("ddc.sb.tasks")),
        "longtype" => {
            let name = "Exterior wall with a very long descriptive type name that nobody can read in one line 365 mm";
            let ids: Vec<i64> = a.ed.types.iter().map(|t| t.id).collect();
            for id in ids {
                if let Err(e) = a.ed.model.rename_wall_type(id, &format!("{name} {id}")) {
                    eprintln!("longtype: {e}");
                }
            }
            let _ = a.ed.reload();
        }
        "walls" => {
            let n: usize = arg.parse().unwrap_or(10_000);
            let (ty, level) = (a.ed.types[0].id, a.ed.level);
            let specs: Vec<_> = (0..n)
                .map(|k| {
                    let (x, y) = ((k % 100) as f64 * 6.0, (k / 100) as f64 * 6.0);
                    ddc_model::WallSpec {
                        a: (x, y),
                        b: (x + 5.0, y),
                        level,
                        base_offset: 0.0,
                        height: 3.0,
                        wall_type: ty,
                        offset0: None,
                    }
                })
                .collect();
            let _ = a.ed.model.add_walls(&specs);
            let _ = a.ed.reload();
            a.ed.revision += 1;
            println!("walls: {} in {:?}", a.ed.walls.len(), t.elapsed());
        }
        "all" => a.ed.selection = a.ed.walls.iter().map(|w| crate::editor::Sel::Wall(w.id)).collect(),
        "none" => a.ed.selection.clear(),
        "hudoff" => a.quick.ux.hud_off = arg != "0",
        "time" => {
            for _ in 0..3 {
                pass(a);
            }
            let t = std::time::Instant::now();
            for _ in 0..10 {
                pass(a);
            }
            println!("time {arg}: {:?} per pass call, selected {}", t.elapsed() / 10, a.ed.selection.len());
        }
        _ => println!("tb: unknown {what}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wall_tool::{Event, Mode};
    use ddc_geom::v2;
    use ddc_ui::Lang;

    fn cat() -> Catalog {
        Catalog::new(Lang::En)
    }

    fn view(s: Summary) -> View {
        View { last: Some((s, "09:12".into())), ..View::default() }
    }

    fn app() -> EditorApp {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Release(v2(6.0, 4.0)));
        ed.set_mode(Mode::Select);
        EditorApp::new(ed, None, "test".into())
    }

    fn finish(a: &mut EditorApp) {
        let ctx = egui::Context::default();
        for _ in 0..600 {
            a.poll_model_state(&ctx);
            if a.model_state.job.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the checks did not end");
    }

    fn texts(v: &View) -> Vec<(String, Vec<String>)> {
        rows(v, &cat()).into_iter().map(|r| (r.label, r.values.into_iter().map(|x| x.0).collect())).collect()
    }

    #[test]
    fn every_row_says_its_state_in_words() {
        let c = cat();
        let never = texts(&View::default());
        assert_eq!(never.len(), 3, "no ERP row while the link is off");
        assert_eq!(never[0].1, [c.t("ms.none")]);
        assert_eq!(never[1].1, [c.t("ms.never")]);
        let s = Summary { errors: 1, warnings: 2, notes: 0, ai: 3, stops: 4 };
        let v = View { erp: true, faults: Counts { errors: 0, warnings: 5 }, ..view(s) };
        let got = texts(&v);
        assert_eq!(got[0].1, ["5 warnings"]);
        assert_eq!(got[1].1, ["1 error", "2 warnings"]);
        assert_eq!(got[2].1, ["3 values"]);
        assert_eq!(got[3].1, ["4 findings"]);
    }

    #[test]
    fn show_is_ready_only_for_findings_of_the_model_as_it_is() {
        let s = Summary { errors: 1, ..Summary::default() };
        let show = |v: &View| rows(v, &cat())[1].show.clone().unwrap();
        assert_eq!(show(&view(s)), Ok(()));
        for v in [View::default(), view(Summary::default()), View { old: true, ..view(s) }] {
            let why = show(&v).unwrap_err();
            assert!(!why.is_empty() && !why.contains("ms."), "{why}");
        }
    }

    #[test]
    fn the_note_tells_a_running_a_failed_an_old_and_a_fresh_check_apart() {
        let c = cat();
        let v = view(Summary::default());
        let all = [
            note(&v, &c),
            note(&View { old: true, ..v.clone() }, &c),
            note(&View { running: true, ..v.clone() }, &c),
            note(&View { failed: true, ..v.clone() }, &c),
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(a.is_some() && !all[..i].contains(a), "{a:?}");
        }
        assert_eq!(note(&View::default(), &c), None);
    }

    #[test]
    fn a_check_belongs_to_its_revision_and_undo_makes_it_old() {
        let mut a = app();
        assert!(a.model_state_view().last.is_none());
        a.model_state_act(Some(Act::Check));
        assert!(a.model_state_view().running);
        finish(&mut a);
        let v = a.model_state_view();
        assert!(v.last.is_some() && !v.old && !v.failed, "{v:?}");
        a.ed.undo();
        let v = a.model_state_view();
        assert!(v.last.is_some() && v.old, "{v:?}");
    }

    #[test]
    fn an_edit_while_the_check_runs_leaves_an_old_result() {
        let mut a = app();
        a.model_state_act(Some(Act::Check));
        a.ed.undo();
        finish(&mut a);
        assert!(a.model_state_view().old);
    }

    #[test]
    fn a_cancelled_check_leaves_no_result() {
        let mut a = app();
        a.model_state_act(Some(Act::Check));
        a.model_state_act(Some(Act::Stop));
        finish(&mut a);
        let v = a.model_state_view();
        assert!(v.last.is_none() && !v.failed, "{v:?}");
    }

    #[test]
    fn another_project_does_not_take_over_the_result() {
        let mut a = app();
        a.model_state_act(Some(Act::Check));
        finish(&mut a);
        let mut now = checks::Stamp::of(&a.ed);
        assert!(checks::last(&now).is_some());
        now.project = Some("C:/other.ocd".into());
        assert!(checks::last(&now).is_none());
    }

    #[test]
    fn the_summary_counts_all_findings_and_not_only_the_listed_ones() {
        let mut a = app();
        let m = &mut a.ed.model;
        let w: Vec<i64> = {
            let mut st = m.sql().prepare("SELECT id FROM wall").unwrap();
            let r = st.query_map([], |r| r.get(0)).unwrap().flatten().collect();
            r
        };
        assert_eq!(w.len(), 4);
        let all = run_all(m, None, &CheckScope::All, usize::MAX).unwrap();
        let s = Summary::of(&all);
        assert_eq!(s.errors + s.warnings + s.notes, all.len());
    }

    #[test]
    fn show_opens_the_findings_without_a_connected_model_and_closes_its_window() {
        let mut a = app();
        a.model_state_act(Some(Act::Check));
        finish(&mut a);
        (a.faults.open, a.warnings_open) = (true, true);
        a.model_state_act(Some(Act::Show));
        assert!(!a.faults.open && !a.warnings_open);
        assert!(crate::ai::ui::shows_checks_alone());
    }
}
