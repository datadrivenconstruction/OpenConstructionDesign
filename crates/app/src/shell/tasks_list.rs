// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! All running tasks: the list behind the "+N" of the status bar, with a Cancel for each task
//! that has one. Work whose own window is closed is a task here too.
use crate::off_why::Why as _;
use super::tasks_ui::{self, Source, SOURCES};
use super::EditorApp;
use crate::jobs::JobView;
use ddc_ui::sem::{control, space};
use ddc_ui::theme::Role;
use ddc_ui::widgets::{self, Button};
use ddc_ui::{Catalog, Theme};
use egui::{self, Vec2};

/// Work that shows its progress in its own window, listed only while that window is closed, and
/// 3D bodies and sheets built while their view stays usable.
/// Esc never cancels it: the person cannot see what the key would stop.
pub struct Quiet {
    pub source: Source,
    /// Shows its window again.
    pub open: fn(&mut EditorApp),
}

/// The bar shows the first that runs: what the person started stands before view building.
pub const QUIET: &[Quiet] = &[
    Quiet {
        source: Source {
            view: |_| crate::ai::ui::unseen_turn(),
            cancel: crate::ai::ui::stop_turn,
        },
        open: crate::ai::ui::open_panel,
    },
    Quiet {
        source: Source {
            view: |_| crate::deliver::ui::unseen_run(),
            cancel: |_| crate::deliver::ui::stop(),
        },
        open: |_| crate::deliver::ui::show_again(),
    },
    Quiet {
        source: Source {
            view: |_| crate::family_load::view(),
            cancel: |_| crate::family_load::cancel(),
        },
        open: |_| {},
    },
    Quiet {
        source: Source {
            view: |a| a.paged.as_ref().and_then(|p| p.view()),
            cancel: |a| {
                if let Some(p) = &mut a.paged {
                    p.cancel();
                }
            },
        },
        open: |a| a.show_3d(),
    },
    Quiet {
        source: Source {
            view: |a| a.opening.as_ref().and_then(|o| o.view()),
            cancel: |_| {},
        },
        open: |a| a.show_3d(),
    },
    Quiet {
        source: Source {
            view: |a| a.warm.as_ref().and_then(|w| w.view()),
            cancel: |a| {
                if let Some(w) = &a.warm {
                    w.cancel();
                }
            },
        },
        open: |a| a.show_3d(),
    },
    Quiet {
        source: Source {
            view: |_| super::panels::library_ai::job_view(),
            cancel: |_| super::panels::library_ai::cancel(),
        },
        open: |_| super::panels::browser::open_library_window(),
    },
    Quiet {
        source: Source {
            view: |a| a.view_write.view(),
            cancel: |a| a.view_write.cancel(),
        },
        open: |_| {},
    },
    Quiet {
        source: Source {
            view: |a| a.ed.big.storeys.view(),
            cancel: |a| a.ed.big.storeys.cancel(),
        },
        open: |a| a.show_3d(),
    },
    Quiet {
        source: Source {
            view: |a| a.ed.index_job.view(),
            cancel: |a| a.ed.index_job.cancel(),
        },
        open: |_| {},
    },
    Quiet {
        source: Source {
            view: |a| a.ed.weigh_job.view(),
            cancel: |a| a.ed.weigh_job.cancel(),
        },
        open: |_| {},
    },
    Quiet {
        source: Source {
            view: |_| crate::schedule::linked::view(),
            cancel: |_| crate::schedule::linked::stop(),
        },
        open: |_| {},
    },
    Quiet {
        source: Source {
            view: |_| crate::sheet_view::canvas_job(),
            cancel: |_| crate::sheet_view::canvas_stop(),
        },
        open: |_| {},
    },
];

/// One running task; `at` names its source for [`stop`] and [`open`].
#[derive(Clone)]
pub struct Row {
    pub at: usize,
    pub view: JobView,
}

fn source(at: usize) -> Option<&'static Source> {
    SOURCES.iter().chain(QUIET.iter().map(|q| &q.source)).nth(at)
}

/// Every running task a person can notice, the status bar's own first.
pub fn rows(app: &EditorApp) -> Vec<Row> {
    let n = SOURCES.len() + QUIET.len();
    (0..n)
        .filter_map(|at| Some(Row { at, view: (source(at)?.view)(app)? }))
        .filter(|r| r.view.cancelling || tasks_ui::show_pill(r.view.elapsed, false))
        .collect()
}

/// The task the bar shows when it has none of its own.
pub fn quiet(rows: &[Row]) -> Option<&Row> {
    rows.iter().find(|r| r.at >= SOURCES.len())
}

/// Source of the task [`tasks_ui::current`] shows.
pub fn current_at(app: &EditorApp) -> Option<usize> {
    SOURCES.iter().position(|s| (s.view)(app).is_some())
}

/// Cancels the task of one row, if it still runs and can be cancelled.
pub fn stop(app: &mut EditorApp, at: usize) {
    let Some(s) = source(at) else { return };
    if (s.view)(app).is_some_and(|v| v.cancellable && !v.cancelling) {
        (s.cancel)(app);
    }
}

/// Shows the window of a quiet task.
pub fn open(app: &mut EditorApp, at: usize) {
    if let Some(q) = at.checked_sub(SOURCES.len()).and_then(|i| QUIET.get(i)) {
        (q.open)(app);
    }
}

fn popup_id() -> egui::Id {
    egui::Id::new("ddc.sb.tasks")
}

/// The list is open: Esc closes it and cancels nothing.
pub fn is_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_id_open(ctx, popup_id())
}

const LIST_W: f32 = control::DROPDOWN_W * 3.0;

fn more_text(more: usize) -> String {
    format!("+{more}")
}

/// Room the "+N" button takes beside the pill; none without other tasks.
pub fn chip_width(ui: &egui::Ui, th: &Theme, more: usize) -> f32 {
    if more == 0 {
        return 0.0;
    }
    let pad = 2.0 * ui.spacing().button_padding.x;
    let font = th.font(Role::Caption);
    let g = ui.painter().layout_no_wrap(more_text(more), font, th.c("text.primary"));
    (g.size().x + pad).max(control::HIT_MIN) + ui.spacing().item_spacing.x
}

/// "+N": how many tasks run besides the one in the pill; opens the list. The row to cancel.
pub fn chip(ui: &mut egui::Ui, th: &Theme, c: &Catalog, rows: &[Row], more: usize) -> Option<usize> {
    if more == 0 {
        return None;
    }
    let text = egui::RichText::new(more_text(more)).font(th.font(Role::Caption));
    let h = control::HIT_MIN.min(ui.max_rect().height());
    let b = egui::Button::new(text).frame(false).min_size(Vec2::new(control::HIT_MIN, h));
    let resp = ui.add(b);
    let name = c.plural("sb.tasks.more", more as u64);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    let resp = widgets::rich_tooltip(resp, th, &name, &c.t("sb.tasks.desc"), "");
    let mut stopped = None;
    egui::Popup::menu(&resp)
        .id(popup_id())
        .align(egui::RectAlign::TOP_END)
        .gap(space::XS)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| stopped = list(ui, th, c, rows));
    stopped
}

/// One block per task: name, share, bar, stage and Cancel. Returns the row to cancel.
pub fn list(ui: &mut egui::Ui, th: &Theme, c: &Catalog, rows: &[Row]) -> Option<usize> {
    ui.set_width(LIST_W);
    let mut stopped = None;
    let title = c.t("sb.tasks.title");
    line(ui, th, |ui, w| cell(ui, w, &title, th.font(Role::Section), th.c("text.secondary")));
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        ui.push_id(("ddc.sb.task", r.at), |ui| {
            if entry(ui, th, c, &r.view) {
                stopped = Some(r.at);
            }
        });
    }
    stopped
}

/// One line of the list in reading direction.
fn line(ui: &mut egui::Ui, th: &Theme, add: impl FnOnce(&mut egui::Ui, f32)) {
    let size = Vec2::new(ui.available_width(), th.d().row);
    ui.allocate_ui_with_layout(size, ddc_ui::i18n::layout_dir(), |ui| {
        ui.set_min_size(size);
        ui.spacing_mut().item_spacing.x = space::SM;
        add(ui, size.x);
    });
}

/// Text in a fixed width, at the reading side of it.
fn cell(ui: &mut egui::Ui, w: f32, text: &str, font: egui::FontId, col: egui::Color32) {
    let size = Vec2::new(w.max(0.0), ui.available_height());
    ui.allocate_ui_with_layout(size, ddc_ui::i18n::layout_dir(), |ui| {
        ui.set_min_size(size);
        widgets::elided_label(ui, text, font, col);
    });
}

fn entry(ui: &mut egui::Ui, th: &Theme, c: &Catalog, v: &JobView) -> bool {
    let mut stop = false;
    let name = match &v.file {
        Some(f) => format!("{} · {f}", c.t(v.title)),
        None => c.t(v.title),
    };
    let pc = tasks_ui::percent(v);
    let width = |ui: &egui::Ui, s: &str| {
        let font = th.font(Role::Numeric);
        ui.painter().layout_no_wrap(s.to_owned(), font, th.c("text.secondary")).size().x
    };
    line(ui, th, |ui, w| {
        let keep = if pc.is_empty() { 0.0 } else { width(ui, &pc) + space::SM };
        let (font, col) = (th.font(Role::BodyStrong), th.c("text.primary"));
        match &v.file {
            // the kind of the task stays whole in either reading direction, only the file is cut
            Some(f) => {
                let kind = format!("{} ·", c.t(v.title));
                let shown = ddc_ui::rtl::display(&kind).into_owned();
                let g = ui.painter().layout_no_wrap(shown, font.clone(), col);
                let kind_w = (g.size().x.ceil() + 1.0).min(w - keep);
                cell(ui, kind_w, &kind, font.clone(), col);
                cell(ui, w - keep - kind_w - space::SM, f, font, col);
            }
            None => cell(ui, w - keep, &name, font, col),
        }
        if !pc.is_empty() {
            ui.label(egui::RichText::new(&pc).font(th.font(Role::Numeric)).color(th.c("text.secondary")));
        }
    });
    tasks_ui::run_bar(ui, th, v);
    let info = tasks_ui::run_info(c, v);
    let info_col = th.c("text.secondary");
    line(ui, th, |ui, w| {
        if !v.cancellable {
            return cell(ui, w, &info, th.font(Role::Numeric), info_col);
        }
        cell(ui, w - tasks_ui::CANCEL_W - space::SM, &info, th.font(Role::Numeric), info_col);
        let label = c.t(if v.cancelling { "job.cancelling" } else { "job.cancel" });
        let tip = c.tf("sb.tasks.stop", &[("name", &name)]);
        let r = ui
            .add_enabled_ui(!v.cancelling, |ui| {
                Button::secondary(&label).min_width(tasks_ui::CANCEL_W).show(ui, th)
            })
            .inner;
        let r = r.on_hover_text(tip).why_hover(c.t("job.cancelling"));
        stop = r.clicked();
    });
    if !v.cancellable {
        let note = egui::RichText::new(c.t("job.no_cancel"));
        ui.add(egui::Label::new(note.font(th.font(Role::Caption)).color(info_col)).wrap());
    }
    stop
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliver::{Outputs, Run, State, Target, SCHEMAS};
    use crate::layout_contract::{app_in, driven_ctx, pass_on, Probe};
    use ddc_ui::Lang;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const DELIVERY: usize = SOURCES.len() + 1;

    /// A delivery that no frame steps: nothing is written.
    fn delivery(shown: bool) {
        let target = Target { dir: "never".into(), stem: "never".into() };
        let o = Outputs { pdf: true, ifc: true, schema: SCHEMAS[0].0 };
        crate::deliver::ui::with(|d| {
            d.run = Some(Run::start(o, target, vec![], false));
            d.shown = shown;
        });
    }

    fn cancelled() -> bool {
        crate::deliver::ui::with(|d| {
            d.run.as_ref().is_some_and(|r| r.rows().iter().all(|r| r.state == State::Cancelled))
        })
    }

    /// Longer than the time a task stays invisible.
    fn wait() {
        std::thread::sleep(Duration::from_millis(400));
    }

    struct Bar {
        a: EditorApp,
        ctx: egui::Context,
        th: Theme,
    }

    impl Bar {
        fn new(lang: Lang) -> Self {
            let mut a = app_in(lang);
            let (ctx, th) = driven_ctx();
            a.import_job = Some(crate::import::Job::demo("b.ifc".into(), (1, 2)));
            delivery(false);
            let mut s = Self { a, ctx, th };
            s.pass(vec![]);
            wait();
            s.pass(vec![]);
            s.pass(vec![]);
            s
        }

        fn pass(&mut self, ev: Vec<egui::Event>) -> Probe {
            let a = &mut self.a;
            pass_on(&self.ctx, &mut self.th, popup_id(), (1280.0, 800.0), ev, &mut |c| {
                tasks_ui::frame(a, c, false);
                tasks_ui::window(a, c);
                a.panel_status(c, true, false);
            })
        }

        fn click(&mut self, r: egui::Rect) -> Probe {
            let b = |pressed| egui::Event::PointerButton {
                pos: r.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.pass(vec![egui::Event::PointerMoved(r.center())]);
            self.pass(vec![b(true)]);
            self.pass(vec![b(false)]);
            self.pass(vec![]);
            self.pass(vec![])
        }

        fn rects(&mut self, label: &str) -> Vec<egui::Rect> {
            let p = self.pass(vec![]);
            // the pill stores its Arabic label as drawn, the list as written
            let drawn = ddc_ui::rtl::display(label);
            p.controls.iter().filter(|c| c.label == label || c.label == *drawn).map(|c| c.rect).collect()
        }

        fn open_list(&mut self) {
            let more = self.a.sh.cat.plural("sb.tasks.more", 1);
            let at = *self.rects(&more).first().unwrap_or_else(|| panic!("no «{more}» in the bar"));
            self.click(at);
            assert!(is_open(&self.ctx), "the list is open");
        }
    }

    fn esc() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_delivery_is_a_task_only_while_its_window_is_closed() {
        let mut a = app_in(Lang::En);
        delivery(true);
        wait();
        assert!(rows(&a).is_empty(), "its window shows it");
        delivery(false);
        assert!(rows(&a).is_empty(), "too young to be noticed");
        wait();
        let r = rows(&a);
        assert_eq!(r.iter().map(|r| r.at).collect::<Vec<_>>(), [DELIVERY]);
        assert_eq!(quiet(&r).map(|r| r.at), Some(DELIVERY));
        open(&mut a, DELIVERY);
        assert!(rows(&a).is_empty() && crate::deliver::ui::with(|d| d.shown), "its window is back");
    }

    #[test]
    fn esc_never_stops_quiet_work() {
        let mut a = app_in(Lang::En);
        delivery(false);
        wait();
        let (ctx, mut th) = driven_ctx();
        let mut took = true;
        pass_on(&ctx, &mut th, popup_id(), (800.0, 600.0), vec![esc()], &mut |c| {
            took = tasks_ui::frame(&mut a, c, false);
        });
        assert!(!took && !cancelled());
        stop(&mut a, DELIVERY);
        assert!(cancelled(), "its own Cancel stops it");
        assert!(rows(&a).is_empty());
    }

    #[test]
    fn the_list_shows_every_task_and_cancels_the_chosen_one() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let mut b = Bar::new(lang);
            b.open_list();
            let cancel = b.a.sh.cat.t("job.cancel");
            let mut at = b.rects(&cancel);
            at.sort_by(|x, y| x.top().total_cmp(&y.top()));
            assert_eq!(at.len(), 3, "{lang:?}: one per task of the list and the pill's own: {at:?}");
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
            assert!(at.iter().all(|r| screen.contains_rect(*r)), "{lang:?}: {at:?}");
            b.click(at[1]);
            assert!(cancelled(), "{lang:?}: the second row is the delivery");
            let j = b.a.import_job.as_ref().expect("the import goes on");
            assert!(!j.cancel.load(Ordering::Relaxed), "{lang:?}: the other task goes on");
        }
    }

    #[test]
    fn esc_closes_the_open_list_and_cancels_nothing() {
        let mut b = Bar::new(Lang::En);
        b.open_list();
        b.pass(vec![esc()]);
        b.pass(vec![]);
        assert!(!is_open(&b.ctx));
        let stopped = |b: &Bar| b.a.import_job.as_ref().is_some_and(|j| j.cancel.load(Ordering::Relaxed));
        assert!(!stopped(&b) && !cancelled());
        b.pass(vec![esc()]);
        assert!(stopped(&b) && !cancelled(), "with the list closed Esc cancels the bar's own task");
    }

    /// Esc in a dialog belongs to the dialog: the task beside it goes on until the dialog is gone.
    #[test]
    fn esc_in_an_open_dialog_cancels_no_task() {
        let mut b = Bar::new(Lang::En);
        let mut open = true;
        let mut pass = |b: &mut Bar, ev: Vec<egui::Event>| {
            let a = &mut b.a;
            pass_on(&b.ctx, &mut b.th, popup_id(), (1280.0, 800.0), ev, &mut |c| {
                crate::ui_kit::keys_frame_begin(c, false);
                tasks_ui::frame(a, c, false);
                if open {
                    crate::ui_kit::Dialog::new("t.esc", "T", crate::ui_kit::DialogSize::Form)
                        .open(&mut open)
                        .show(c, |ui| ui.label("x"));
                }
                tasks_ui::esc_left(a, c);
            });
            open
        };
        for _ in 0..3 {
            assert!(pass(&mut b, vec![]));
        }
        let stopped = |b: &Bar| b.a.import_job.as_ref().is_some_and(|j| j.cancel.load(Ordering::Relaxed));
        assert!(!pass(&mut b, vec![esc()]) && !stopped(&b), "Esc closes the dialog alone");
        for _ in 0..3 {
            pass(&mut b, vec![]);
        }
        assert!(b.a.sh.toasts.live.is_empty(), "the window took the key: no message");
        pass(&mut b, vec![esc()]);
        assert!(stopped(&b), "with the dialog gone Esc cancels the task");
    }

    /// Under a window without a close button Esc offers to cancel the running task, or says
    /// that it runs and in which phase; the task itself goes on.
    #[test]
    fn esc_under_a_window_that_stays_names_the_task() {
        for can_stop in [true, false] {
            let mut b = Bar::new(Lang::En);
            if !can_stop {
                // asked to stop already: nothing is left to offer
                b.a.import_job.as_ref().unwrap().cancel.store(true, Ordering::Relaxed);
            }
            for ev in [vec![], vec![], vec![esc()], vec![], vec![], vec![]] {
                let a = &mut b.a;
                pass_on(&b.ctx, &mut b.th, popup_id(), (1280.0, 800.0), ev, &mut |c| {
                    crate::ui_kit::keys_frame_begin(c, false);
                    tasks_ui::frame(a, c, false);
                    crate::ui_kit::Dialog::new("t.stay", "T", crate::ui_kit::DialogSize::Form)
                        .show(c, |ui| ui.label("x"));
                    tasks_ui::esc_left(a, c);
                });
            }
            let live = &b.a.sh.toasts.live;
            assert_eq!(live.len(), 1, "{can_stop}: one message");
            let stage = b.a.sh.cat.t("job.stage.bridge");
            assert!(live[0].text.contains(&stage), "{:?}", live[0].text);
            assert_eq!(live[0].command.is_some(), can_stop);
            if can_stop {
                let job = b.a.import_job.as_ref().unwrap();
                assert!(!job.cancel.load(Ordering::Relaxed), "Esc alone stops nothing");
                tasks_ui::stop_offered(&mut b.a);
                assert!(b.a.import_job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
            }
        }
    }

    /// An offer made for one import, pressed when that import has ended: a second import goes
    /// on, and the press is answered in words.
    #[test]
    fn an_old_offer_never_stops_a_later_task() {
        for second in [true, false] {
            let mut b = Bar::new(Lang::En);
            let step = |b: &mut Bar, ev: Vec<egui::Event>| {
                let a = &mut b.a;
                pass_on(&b.ctx, &mut b.th, popup_id(), (1280.0, 800.0), ev, &mut |c| {
                    crate::ui_kit::keys_frame_begin(c, false);
                    tasks_ui::frame(a, c, false);
                    tasks_ui::window(a, c);
                    crate::ui_kit::Dialog::new("t.old", "T", crate::ui_kit::DialogSize::Form)
                        .show(c, |ui| ui.label("x"));
                    tasks_ui::esc_left(a, c);
                });
            };
            for ev in [vec![], vec![], vec![esc()], vec![], vec![], vec![]] {
                step(&mut b, ev);
            }
            assert_eq!(b.a.sh.toasts.live.len(), 1, "the offer stands");
            b.a.import_job = None;
            step(&mut b, vec![]);
            if second {
                b.a.import_job = Some(crate::import::Job::demo("c.ifc".into(), (1, 2)));
                step(&mut b, vec![]);
            }
            let seq = b.a.ed.status_seq;
            tasks_ui::stop_offered(&mut b.a);
            assert!(b.a.ed.status_seq > seq, "{second}: the press is not answered");
            let said = b.a.ed.status.as_deref().unwrap_or_default();
            assert!(said.ends_with("This task has already ended."), "{said:?}");
            let stopped = b.a.import_job.as_ref().is_some_and(|j| j.cancel.load(Ordering::Relaxed));
            assert!(!stopped, "the second import was stopped by the offer for the first");
        }
    }

    /// Esc in a text field leaves the field: the window stays and there is nothing to say.
    #[test]
    fn esc_in_a_field_of_a_window_says_nothing() {
        let mut b = Bar::new(Lang::En);
        let field = egui::Id::new("t.field");
        let mut text = String::new();
        for (n, ev) in [vec![], vec![], vec![], vec![], vec![esc()], vec![], vec![], vec![]].into_iter().enumerate() {
            let a = &mut b.a;
            pass_on(&b.ctx, &mut b.th, popup_id(), (1280.0, 800.0), ev, &mut |c| {
                crate::ui_kit::keys_frame_begin(c, false);
                tasks_ui::frame(a, c, false);
                crate::ui_kit::Dialog::new("t.typing", "T", crate::ui_kit::DialogSize::Form).show(c, |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    if n == 1 {
                        r.request_focus();
                    }
                });
                tasks_ui::esc_left(a, c);
            });
            let has = b.ctx.memory(|m| m.focused() == Some(field));
            assert_eq!(has, (1..4).contains(&n), "pass {n}: the field and the focus");
        }
        assert!(b.a.sh.toasts.live.is_empty());
    }

    #[test]
    fn the_pill_shows_the_bars_own_task_before_quiet_work() {
        let mut b = Bar::new(Lang::En);
        let title = |b: &mut Bar, key: &str| {
            let t = b.a.sh.cat.t(key);
            b.pass(vec![]).text.iter().any(|s| s.contains(&t))
        };
        assert!(title(&mut b, "job.title.import") && !title(&mut b, "deliver.title"));
        b.a.import_job = None;
        for _ in 0..90 {
            b.pass(vec![]);
        }
        assert!(!title(&mut b, "job.title.import") && title(&mut b, "deliver.title"));
    }

    #[test]
    fn a_long_file_name_cuts_neither_the_kind_of_the_task_nor_its_stage() {
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar] {
            let mut b = Bar::new(lang);
            let file = format!("{}.ifc", "Building_North_Wing_Existing_".repeat(5));
            b.a.import_job = Some(crate::import::Job::demo(file.into(), (1, 2)));
            b.open_list();
            let v = tasks_ui::import_view(&b.a).expect("the import runs");
            let whole = [format!("{} ·", b.a.sh.cat.t(v.title)), tasks_ui::run_info(&b.a.sh.cat, &v)];
            let p = b.pass(vec![]);
            for t in whole {
                let t = ddc_ui::rtl::display(&t).into_owned();
                assert!(p.text.contains(&t), "{lang:?}: no {t:?}");
                assert!(!p.elided.contains(&t), "{lang:?}: {t:?} is cut");
            }
        }
    }
}
