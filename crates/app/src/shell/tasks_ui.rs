// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Long tasks: status bar pill and the stage window. Under 0.3 s nothing shows, then the status
//! bar with cancel; after 10 s, or on a click, the window with stages, remaining time, cancel.
use crate::off_why::Why as _;
use super::EditorApp;
use crate::jobs::{
    calm_visible, stage_index, CalmIn, Ended, JobEnd, JobView, CALM_SHOW_AFTER,
};
use ddc_ui::rtl::display;
use ddc_ui::theme::{layout, Role};
use ddc_ui::widgets::{shell_kit, Button};
use ddc_ui::{Catalog, Theme};
use egui::{self, RichText, Sense, Vec2};
use std::sync::atomic::Ordering;
use web_time::{Duration, Instant};

pub const PILL_AFTER: f64 = CALM_SHOW_AFTER;
pub const WINDOW_AFTER: f64 = 10.0;
const FOLD_W: f32 = 36.0;
pub(crate) const CANCEL_W: f32 = 96.0;

#[derive(Default)]
pub struct TasksUi {
    /// The user folded the window to the status bar.
    pub hidden: bool,
    /// The user asked for the window before the 10 s mark.
    pub expanded: bool,
    /// Height of the window drawn this frame: toasts stack above it.
    pub window_h: f32,
    /// Room under the toast stack as of the last frame, from the screen's bottom edge.
    pub toast_base: f32,
    /// The same for the popup about updates, whether it is drawn or not: nothing in it follows the popup.
    pub popup_base: f32,
    /// The view canvas of the last frame: the card sits inside it.
    pub canvas: Option<egui::Rect>,
    since: Option<Instant>,
    pub calm: Calm,
    /// Esc went to this window while a task ran, in this pass: see [`esc_left`].
    esc_at: Option<(crate::ui_kit::KeyOwner, u64)>,
    /// The last pass a widget had the focus: egui drops it by Esc before the frame starts.
    focus_at: Option<u64>,
    /// Per source: how long its task has run, and which task of this session it is.
    runs: Vec<(Option<f64>, u64)>,
    /// The task a message offers to cancel: its source, its number there and its name.
    offered: Option<(usize, u64, &'static str)>,
}

/// Keeps the pill steady: a late start, a minimum time on screen and a short hold of the last frame at the end.
#[derive(Default)]
pub struct Calm {
    shown_at: Option<f64>,
    ended: Option<(Ended, f64)>,
    end: Option<JobEnd>,
    last: Option<JobView>,
}

impl Calm {
    /// The job to draw this frame. `now` is the UI clock, `live` the running job, `end` the
    /// outcome its poll recorded (read once the job has left `live`).
    pub fn step(
        &mut self,
        now: f64,
        live: Option<JobView>,
        end: Option<JobEnd>,
        expanded: bool,
    ) -> Option<JobView> {
        let mut view = match live {
            Some(v) => {
                self.ended = None;
                self.end = None;
                self.last = Some(v.clone());
                v
            }
            None => {
                // the hold freezes the last picture; failed and cancelled carry their own state
                let mut v = self.last.clone()?;
                let e = self
                    .end
                    .get_or_insert_with(|| end.unwrap_or_else(JobEnd::done))
                    .clone();
                self.ended.get_or_insert((e.ended, now));
                if e.ended != Ended::Done {
                    v.fraction = v.fraction.min(0.99);
                    v.end = Some(e);
                }
                v.cancellable = false;
                v.cancelling = false;
                v.eta = None;
                v
            }
        };
        let shown_for = self.shown_at.map(|s| now - s);
        let visible = expanded
            || calm_visible(CalmIn {
                elapsed: view.elapsed,
                shown_for,
                urgent: view.cancelling,
                ended: self.ended.map(|(e, at)| (e, now - at)),
            });
        if !visible {
            if self.ended.is_some() {
                *self = Calm::default();
            }
            return None;
        }
        self.shown_at.get_or_insert(now);
        view.cancellable &= self.ended.is_none();
        Some(view)
    }
}

pub fn show_pill(elapsed: f64, expanded: bool) -> bool {
    expanded || elapsed >= PILL_AFTER
}

pub fn show_window(elapsed: f64, expanded: bool, hidden: bool) -> bool {
    !hidden && (expanded || elapsed >= WINDOW_AFTER)
}

/// What the user pressed on the status bar pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillAct {
    Open,
    Cancel,
    /// Run this command again.
    Retry(&'static str),
}

/// One kind of background task: its picture this frame and how to stop it.
pub struct Source {
    pub view: fn(&EditorApp) -> Option<JobView>,
    pub cancel: fn(&mut EditorApp),
}

/// Every background task the status bar, the stage window and Esc know, first wins.
/// A new kind of job is one more line here.
pub const SOURCES: &[Source] = &[
    Source {
        view: |a| a.big.view(),
        cancel: |a| a.big.cancel_job(),
    },
    Source {
        view: crate::save::pill::view,
        cancel: crate::save::cancel,
    },
    Source {
        view: import_view,
        cancel: |a| {
            if let Some(j) = &a.import_job {
                j.cancel.store(true, Ordering::Relaxed);
            }
        },
    },
    Source {
        view: |a| a.ed.heavy_view(),
        cancel: |a| a.ed.cancel_heavy(),
    },
    Source {
        view: |a| a.sview.regen_view(),
        cancel: |a| a.sview.cancel_regen(),
    },
    Source {
        view: |a| a.clash.task_view(),
        cancel: |a| a.clash.cancel_job(),
    },
    Source {
        view: crate::export_job::view,
        cancel: crate::export_job::cancel,
    },
    Source {
        view: crate::ai::tool_progress::view,
        cancel: crate::ai::tool_progress::cancel,
    },
    #[cfg(feature = "link")]
    Source {
        view: crate::link::panel::view,
        cancel: crate::link::panel::cancel,
    },
    #[cfg(feature = "link")]
    Source {
        view: crate::erp_revisions::view,
        cancel: crate::erp_revisions::cancel,
    },
    #[cfg(feature = "link")]
    Source {
        view: crate::erp_progress::view,
        cancel: crate::erp_progress::cancel,
    },
    #[cfg(feature = "link")]
    Source {
        view: crate::erp_element::view,
        cancel: crate::erp_element::cancel,
    },
    Source {
        view: crate::erp_panel::view,
        cancel: crate::erp_panel::cancel,
    },
    Source {
        view: crate::sheet_view::dset_preview_view,
        cancel: crate::sheet_view::dset_preview_cancel,
    },
    Source {
        view: crate::sheet_view::dset_check_view,
        cancel: crate::sheet_view::dset_check_cancel,
    },
    Source {
        view: crate::web_files::save_view,
        cancel: crate::web_files::save_cancel,
    },
    Source {
        view: crate::web_io::reading,
        cancel: crate::web_io::stop_reading,
    },
    Source {
        view: crate::pointcloud::task_view,
        cancel: crate::pointcloud::task_cancel,
    },
];

/// The running task, if any, in the order of [`SOURCES`].
pub fn current(app: &EditorApp) -> Option<JobView> {
    SOURCES.iter().find_map(|s| (s.view)(app))
}

/// Any background task runs.
pub fn running(app: &EditorApp) -> bool {
    current(app).is_some()
}

/// Whether the next Esc is the task's. One already asked to stop needs no second Esc, and a tool
/// at work in the view comes before a task in the background; a heavy edit holds the view itself.
fn takes_esc(app: &EditorApp) -> bool {
    let stoppable = current(app).is_some_and(|v| v.cancellable && !v.cancelling);
    stoppable && (app.ed.heavy.is_some() || app.active_command().is_none())
}

/// The running module import, which the Import window also draws.
pub fn import_view(app: &EditorApp) -> Option<JobView> {
    let j = app.import_job.as_ref()?;
    let (d, t) = j.progress;
    let elapsed = app
        .chrome
        .tasks
        .since
        .map_or(0.0, |s| s.elapsed().as_secs_f64());
    Some(JobView {
        title: "job.title.import",
        stage: "job.stage.bridge",
        stages: &["job.stage.bridge"],
        fraction: if t > 0 { d as f32 / t as f32 } else { 0.0 },
        indeterminate: t == 0,
        elapsed,
        eta: None,
        counts: (d, t),
        cancelling: j.cancel.load(Ordering::Relaxed),
        cancellable: true,
        end: None,
        file: j
            .input
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()),
        ..JobView::default()
    })
}

/// Cancels the task [`current`] shows.
pub fn cancel(app: &mut EditorApp) {
    if let Some(s) = SOURCES.iter().find(|s| (s.view)(app).is_some()) {
        (s.cancel)(app);
    }
}

/// Opening writes its own status line over ours: the toast stays.
pub(crate) fn say_dropped_job(app: &mut EditorApp) {
    if std::mem::take(&mut app.ed.dropped_job) {
        app.sh.toasts.push(ddc_ui::notify::Level::Info, app.sh.cat.t("job.stale"), None);
    }
}

/// Per frame, before the panels: applies a finished heavy edit, and Esc cancels the running
/// task unless a text field has focus or an overlay (palette, menu, mode window) takes keys.
/// Returns whether Esc was taken.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context, overlay: bool) -> bool {
    say_dropped_job(app);
    if app.export_job.is_some() {
        ctx.request_repaint_after(Duration::from_millis(100));
        crate::export_job::pump(app);
    }
    if crate::jobs::run_later() {
        ctx.request_repaint();
    }
    crate::gfx_ui::warm_up(app, ctx);
    if crate::web_files::saving() {
        // one stage per frame: the next frame comes at once
        ctx.request_repaint();
        crate::web_files::pump(app);
    }
    app.ed.index_step();
    app.ed.weigh_step();
    crate::family_load::poll(ctx, &mut app.ed);
    if crate::gap_ui::tick(&mut app.ed) {
        ctx.request_repaint_after(crate::gap_ui::ASK);
    }
    if crate::schedule::linked::view().is_some() {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    let paging = app.paged.as_ref().is_some_and(|p| p.loading());
    let view_file = app.view_write.view().is_some() || app.opening.as_ref().is_some_and(|o| o.view().is_some());
    // the frame that starts the warm build has to come; its end wakes the window itself
    let warm = app.warm.as_ref().is_some_and(|w| w.asked() || w.view().is_some());
    if paging || view_file || warm || app.ed.big.storeys.busy() || (app.ed.bg && app.ed.index_job.pending()) || app.ed.weigh_job.pending() {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    if app.ed.heavy.is_some() {
        ctx.request_repaint_after(Duration::from_millis(50));
        if app.ed.pump_heavy().is_some() {
            ctx.request_repaint();
        }
    }
    note_runs(app);
    let overlay = overlay || super::tasks_list::is_open(ctx);
    let pass = ctx.cumulative_pass_nr();
    let focused = super::pane_focus::focused(ctx).is_some();
    let left_field = !focused && app.chrome.tasks.focus_at.is_some_and(|p| p + 1 >= pass);
    if focused {
        app.chrome.tasks.focus_at = Some(pass);
    }
    if !running(app) || overlay || focused {
        return false;
    }
    // an open dialog takes its own Esc: the work it started stops with it
    let owner = crate::ui_kit::key_owner(ctx);
    if owner != crate::ui_kit::KeyOwner::Canvas {
        if !left_field && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.chrome.tasks.esc_at = Some((owner, pass));
        }
        return false;
    }
    // on the canvas a tool or a selection ends first
    if !takes_esc(app) {
        return false;
    }
    let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if esc {
        cancel(app);
    }
    esc
}

/// Command of the toast that offers to cancel [`TasksUi::offered`].
pub(super) const STOP_CMD: &str = "job.stop_offered";

/// After the windows: Esc that no window took, and whose window still stands, does not pass in
/// silence. A message names the running task and offers to cancel it, or says why it cannot.
pub(super) fn esc_left(app: &mut EditorApp, ctx: &egui::Context) {
    let Some((owner, pass)) = app.chrome.tasks.esc_at else { return };
    let now = ctx.cumulative_pass_nr();
    let taken = now == pass && !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    // a window that closed itself by the key is gone from the stack two passes later
    if !taken && now < pass + 2 {
        ctx.request_repaint();
        return;
    }
    app.chrome.tasks.esc_at = None;
    if taken || crate::ui_kit::key_owner(ctx) != owner {
        return;
    }
    let (Some(at), Some(v)) = (super::tasks_list::current_at(app), current(app)) else { return };
    let text = running_text(&app.sh.cat, &v);
    if v.cancellable && !v.cancelling {
        withdraw_offer(app);
        note_runs(app);
        app.chrome.tasks.offered = Some((at, app.chrome.tasks.runs[at].1, v.title));
        let label = app.sh.cat.t("job.cancel");
        app.sh.toasts.push_cmd(ddc_ui::notify::Level::Info, text, label, STOP_CMD);
    } else {
        app.sh.toasts.push(ddc_ui::notify::Level::Info, text, None);
    }
}

/// Numbers the tasks of each source: one that starts, or whose clock went back, is another task.
fn note_runs(app: &mut EditorApp) {
    let now: Vec<Option<f64>> = SOURCES.iter().map(|s| (s.view)(app).map(|v| v.elapsed)).collect();
    let runs = &mut app.chrome.tasks.runs;
    runs.resize(now.len(), (None, 0));
    for (r, now) in runs.iter_mut().zip(now) {
        if now.is_some_and(|t| r.0.is_none_or(|was| t < was)) {
            r.1 += 1;
        }
        r.0 = now;
    }
}

/// The button of the message: cancels the task it names, never a later one of the same source;
/// once that task has ended it says so.
pub(super) fn stop_offered(app: &mut EditorApp) {
    let Some((at, run, title)) = app.chrome.tasks.offered.take() else { return };
    note_runs(app);
    if app.chrome.tasks.runs[at].0.is_some() && app.chrome.tasks.runs[at].1 == run {
        super::tasks_list::stop(app, at);
    } else {
        let c = &app.sh.cat;
        let text = format!("{}: {}", c.t(title), c.t("sb.tasks.ended"));
        app.ed.say(crate::status::Severity::Info, text);
    }
}

fn withdraw_offer(app: &mut EditorApp) {
    app.chrome.tasks.offered = None;
    app.sh.toasts.live.retain(|t| t.command.as_deref() != Some(STOP_CMD));
}

/// The task, its phase and how far it is; for one that cannot be stopped, that too.
fn running_text(c: &Catalog, v: &JobView) -> String {
    let mut text = format!("{}: {}", c.t(v.title), run_info(c, v));
    if v.cancelling {
        text = format!("{text}. {}", c.t("job.cancelling"));
    } else if !v.cancellable {
        text = format!("{text}. {}", c.t("job.no_cancel"));
    }
    text
}

pub(super) fn percent(v: &JobView) -> String {
    if v.indeterminate {
        String::new()
    } else {
        format!("{:.0} %", v.fraction.clamp(0.0, 1.0) * 100.0)
    }
}

/// Pill at the right of the status bar. The layout is right-to-left there; `keep` is the room
/// left free after the text.
pub fn pill(ui: &mut egui::Ui, th: &Theme, c: &Catalog, v: &JobView, keep: f32) -> Option<PillAct> {
    if let Some(end) = &v.end {
        return end_pill(ui, th, c, v, end, keep);
    }
    let mut act = None;
    if v.cancellable
        && ui
            .add_enabled(
                !v.cancelling,
                egui::Button::new(RichText::new(display(&c.t("job.cancel"))).font(th.font(Role::Caption)))
                    .frame(false),
            ).why_off("busy")
            .clicked()
    {
        act = Some(PillAct::Cancel);
    }
    let (track, _) = ui.allocate_exact_size(Vec2::new(64.0, 18.0), Sense::hover());
    let bar = egui::Rect::from_center_size(track.center(), Vec2::new(64.0, 4.0));
    let fraction = (!v.indeterminate).then_some(v.fraction);
    shell_kit::paint_bar(ui, th, bar, fraction);
    let mut text = c.t(v.title);
    if let Some(f) = &v.file {
        text = format!("{text} · {f}");
    }
    let pc = percent(v);
    if !pc.is_empty() {
        text = format!("{pc}  {text}");
    }
    let g = shell_kit::elided(
        ui,
        &display(&text),
        th.font(Role::Caption),
        th.c("text.primary"),
        text_room(ui, 170.0, keep),
    );
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
    let col = th.c("text.primary");
    ui.painter().galley(r.min, g, col);
    let tip = if v.cancellable {
        c.t(v.stage)
    } else {
        format!("{}\n{}", c.t(v.stage), c.t("job.no_cancel"))
    };
    if resp.on_hover_text(tip).clicked() {
        act = act.or(Some(PillAct::Open));
    }
    act
}

/// Width of the pill text: its usual `max`, less when something has to stand after it.
fn text_room(ui: &egui::Ui, max: f32, keep: f32) -> f32 {
    if keep > 0.0 {
        max.min(ui.available_width() - keep)
    } else {
        max
    }
}

/// A failed or cancelled job: its own state, reason on hover, Retry where the job can repeat.
fn end_pill(
    ui: &mut egui::Ui,
    th: &Theme,
    c: &Catalog,
    v: &JobView,
    end: &JobEnd,
    keep: f32,
) -> Option<PillAct> {
    let mut act = None;
    if let Some(cmd) = end.retry {
        let b = egui::Button::new(RichText::new(display(&c.t("job.retry"))).font(th.font(Role::Caption)))
            .frame(false);
        if ui.add(b).clicked() {
            act = Some(PillAct::Retry(cmd));
        }
    }
    let (state, col) = if end.ended == Ended::Failed {
        (c.t("job.state.failed"), th.c("danger"))
    } else {
        (c.t("job.state.cancelled"), th.c("warning"))
    };
    let mut text = format!("{state} · {}", c.t(v.title));
    if let Some(f) = &v.file {
        text = format!("{text} · {f}");
    }
    let g = shell_kit::elided(ui, &display(&text), th.font(Role::Caption), col, text_room(ui, 220.0, keep));
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, col);
    let tip = match &end.reason {
        Some(why) => format!("{text}
{why}"),
        None => text,
    };
    resp.on_hover_text(tip);
    act
}

/// A task that holds the model (an Apply on its worker): the window shows this card alone, in
/// its middle, with the same stages, bar, counts, times and Cancel as the stage window; Esc
/// cancels too. True when the person asked to stop.
pub fn modal(app: &EditorApp, ctx: &egui::Context, v: &JobView) -> bool {
    let (th, c) = (&app.sh.theme, &app.sh.cat);
    let mut stop = v.cancellable
        && !v.cancelling
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    // a context without the theme's fonts (a frame driven outside the app) gets a plain line
    let fams = ctx.fonts(|f| f.families());
    let bound = [Role::Body, Role::BodyStrong, Role::Caption, Role::Label, Role::Small, Role::Title, Role::Section]
        .iter()
        .all(|r| fams.contains(&th.font(*r).family));
    if !bound {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(format!("{} · {}", c.t(v.title), run_info(c, v)));
            });
        });
        return stop;
    }
    egui::CentralPanel::default().show(ctx, |_| {});
    let room = ctx.screen_rect().width() - 2.0 * ddc_ui::theme::space::MD;
    crate::ui_kit::Dialog::hud("ddc_task_modal", c.t(v.title), egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .size([layout::TOAST_W.min(room), 0.0])
        .stable()
        .no_title_bar()
        .show(ctx, |ui| body(ui, th, c, v, None, &mut stop));
    ctx.request_repaint_after(Duration::from_millis(100));
    stop
}

/// Per frame: keeps the elapsed clock of the current task and draws the stage window.
pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    app.chrome.tasks.window_h = 0.0;
    // saving and the clash check draw their own progress; the rest get the stage window
    let running = app.big.busy()
        || app.import_job.is_some()
        || app.ed.heavy.is_some()
        || app.sview.regen_view().is_some()
        || app.export_job.is_some()
        || crate::ai::tool_progress::view(app).is_some();
    if !running {
        app.chrome.tasks.since = None;
        app.chrome.tasks.hidden = false;
        app.chrome.tasks.expanded = false;
        return;
    }
    app.chrome.tasks.since.get_or_insert_with(Instant::now);
    let Some(v) = current(app) else { return };
    ctx.request_repaint_after(Duration::from_millis(100));
    if super::load_win::covers(app) {
        // the loading window shows this job from its first frame
        return;
    }
    // the import form draws its own progress while it is open
    let own_form = !app.big.busy() && app.import_open;
    let t = &app.chrome.tasks;
    if own_form || !show_window(v.elapsed, t.expanded, t.hidden) {
        return;
    }
    let mut fold = false;
    let mut stop = false;
    let early = app.open.early.texture();
    let th = &app.sh.theme;
    let c = &app.sh.cat;
    let screen = ctx.screen_rect();
    let canvas = app.chrome.tasks.canvas.filter(|r| r.is_positive()).unwrap_or(screen);
    let room = canvas.width() - 2.0 * ddc_ui::theme::space::MD;
    let shown = crate::ui_kit::Dialog::hud(
        "ddc_task",
        c.t(v.title),
        egui::Align2::RIGHT_BOTTOM,
        card_offset(screen, canvas),
    )
    .size([layout::TOAST_W.min(room), 0.0])
    .stable()
    .no_title_bar()
    .show(ctx, |ui| {
        let wd = ui.available_width();
        body(ui, th, c, &v, Some(&mut fold), &mut stop);
        // plan outlines of what the build has written so far
        if let Some(t) = early {
            ui.add_space(6.0);
            let w = wd.min(t.size_vec2().x);
            let h = w * t.size_vec2().y / t.size_vec2().x.max(1.0);
            ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::new(w, h)));
        }
    });
    if let Some(s) = shown {
        // toasts stack above the card, measured from the status bar
        let row = app.sh.theme.d().row;
        app.chrome.tasks.window_h = (screen.bottom() - s.response.rect.top() - row).max(1.0);
    }
    if fold {
        app.chrome.tasks.hidden = true;
        app.chrome.tasks.expanded = false;
    }
    if stop {
        cancel(app);
    }
}

/// Title row, stages, bar and a line with progress and Cancel. Width comes from the window; a
/// missing `fold` hides the fold button.
pub(crate) fn body(
    ui: &mut egui::Ui,
    th: &Theme,
    c: &Catalog,
    v: &JobView,
    fold: Option<&mut bool>,
    stop: &mut bool,
) {
    ui.horizontal(|ui| {
        let mut title = c.t(v.title);
        if let Some(f) = &v.file {
            title = format!("{title} · {f}");
        }
        let col = th.c("text.primary");
        let w = ui.available_width() - if fold.is_some() { FOLD_W } else { 0.0 };
        let g = shell_kit::elided(ui, &title, th.font(Role::BodyStrong), col, w);
        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, col);
        resp.on_hover_text(title);
        if let Some(fold) = fold {
            ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                if shell_kit::chevron_button(ui, th, false, &c.t("job.minimize")).clicked() {
                    *fold = true;
                }
            });
        }
    });
    ui.add_space(6.0);
    stage_rows(ui, th, c, v);
    ui.add_space(6.0);
    run_bar(ui, th, v);
    ui.add_space(6.0);
    // stage, detail, counts and time left wrap onto more lines: a count is never cut off
    ui.add(
        egui::Label::new(
            RichText::new(display(&run_info(c, v)))
                .font(th.font(Role::Numeric))
                .color(th.c("text.secondary")),
        )
        .wrap(),
    );
    ui.horizontal(|ui| {
        let w = ui.available_width()
            - if v.cancellable {
                CANCEL_W + ui.spacing().item_spacing.x
            } else {
                0.0
            };
        // how long it has run, so a slow stage is never a silent one
        crate::ui_kit::fixed_cell(ui, w, |ui| {
            ddc_ui::widgets::elided_label(
                ui,
                &c.tf("load.elapsed", &[("t", crate::jobs::clock(v.elapsed).as_str())]),
                th.font(Role::Caption),
                th.c("text.secondary"),
            );
        });
        if v.cancellable {
            let label = if v.cancelling {
                c.t("job.cancelling")
            } else {
                c.t("job.cancel")
            };
            let r = crate::off_why::gate(ui, !v.cancelling, "busy", |ui| {
                Button::secondary(&label).min_width(CANCEL_W).show(ui, th)
            });
            if r.inner.clicked() {
                *stop = true;
            }
        }
    });
    if !v.cancellable {
        ui.add(
            egui::Label::new(
                RichText::new(c.t("job.no_cancel"))
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
            )
            .wrap(),
        );
    }
}

/// The stage list; a job without a list shows its current stage alone.
pub(crate) fn stage_rows(ui: &mut egui::Ui, th: &Theme, c: &Catalog, v: &JobView) {
    let sec = th.c("text.secondary");
    let one = [v.stage];
    let stages: &[&str] = if v.stages.is_empty() { &one } else { v.stages };
    let cur = stage_index(stages, v.stage);
    for (i, s) in stages.iter().enumerate() {
        let (dot_col, text_col) = if i < cur {
            (th.c("success"), sec)
        } else if i == cur {
            (th.c("accent"), th.c("text.primary"))
        } else {
            (th.c("text.disabled"), th.c("text.disabled"))
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 18.0), Sense::hover());
            if i > cur {
                ui.painter()
                    .circle_stroke(r.center(), 3.5, egui::Stroke::new(1.0, dot_col));
            } else {
                ui.painter().circle_filled(r.center(), 4.0, dot_col);
            }
            let font = th.font(if i == cur {
                Role::BodyStrong
            } else {
                Role::Body
            });
            ddc_ui::widgets::elided_label(ui, &c.t(s), font, text_col);
        });
    }
}

/// The bar across the available width: a pulse when the amount of work is unknown.
pub(crate) fn run_bar(ui: &mut egui::Ui, th: &Theme, v: &JobView) {
    let w = ui.available_width();
    let (track, _) = ui.allocate_exact_size(Vec2::new(w, 6.0), Sense::hover());
    shell_kit::paint_bar(ui, th, track, (!v.indeterminate).then_some(v.fraction));
}

/// Stage, counted work and the time left in words: «Reading elements · 40 of 100 · about
/// 2 min left». The bar beside it already shows the percent.
pub(crate) fn run_info(c: &Catalog, v: &JobView) -> String {
    let mut parts = vec![c.t(v.stage)];
    // what the stage works on now: a level, a file, an assistant tool
    if !v.detail.is_empty() {
        parts.push(super::load_win::detail_text(c, &v.detail));
    }
    let (d, t) = v.counts;
    // «0 of 0 MB» says nothing: a transfer under one MB shows its step only
    if t > 0 && !(v.bytes && t < 1 << 20) {
        // a byte-counting stage reads in MB, the others count entities, rows or files
        let (key, d, t) = if v.bytes {
            ("job.of.mb", d >> 20, t >> 20)
        } else {
            ("job.of", d, t)
        };
        let n = |x: u64| crate::jobs::count_text(c.lang, x);
        parts.push(c.t(key).replace("{d}", &n(d.min(t))).replace("{t}", &n(t)));
    }
    if let Some(left) = v.eta {
        parts.push(time_left(c, left));
    }
    parts.join(" · ")
}

/// Time left rounded the way people say it: under a minute, or whole minutes up.
pub(crate) fn time_left(c: &Catalog, secs: f64) -> String {
    if secs < 60.0 {
        return c.t("job.left.under_minute");
    }
    let min = (secs / 60.0).ceil() as u64;
    c.t("job.left.minutes").replace("{n}", &min.to_string())
}

/// While the task card is open the status bar keeps only a small bar; a click opens the card,
/// the hover names the task.
pub fn mini(ui: &mut egui::Ui, th: &Theme, c: &Catalog, v: &JobView) -> Option<PillAct> {
    let (track, resp) = ui.allocate_exact_size(Vec2::new(64.0, 18.0), Sense::click());
    let bar = egui::Rect::from_center_size(track.center(), Vec2::new(64.0, 4.0));
    shell_kit::paint_bar(ui, th, bar, (!v.indeterminate).then_some(v.fraction));
    let name = c.t(v.title);
    let kind = egui::WidgetType::ProgressIndicator;
    resp.widget_info(|| egui::WidgetInfo::labeled(kind, true, &name));
    let tip = format!("{name}\n{}", run_info(c, v));
    resp.on_hover_text(tip).clicked().then_some(PillAct::Open)
}

/// Where the task card goes: inside the canvas at its bottom right, above the canvas' own
/// bottom row (scale bar, view chips). Offset from the screen's bottom-right corner.
pub fn card_offset(screen: egui::Rect, canvas: egui::Rect) -> Vec2 {
    let edge = ddc_ui::theme::space::MD;
    Vec2::new(
        canvas.right() - screen.right() - edge,
        canvas.bottom() - screen.bottom() - edge - CANVAS_FOOT,
    )
}

/// Height of the canvas' own bottom row the card keeps clear of.
pub const CANVAS_FOOT: f32 = 40.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn job(elapsed: f64, cancelling: bool) -> JobView {
        JobView {
            title: "t",
            stage: "a",
            stages: &["a", "b"],
            fraction: 0.4,
            indeterminate: false,
            elapsed,
            eta: None,
            counts: (0, 0),
            cancelling,
            cancellable: true,
            file: None,
            end: None,
            ..JobView::default()
        }
    }

    #[test]
    fn calm_hides_job_under_300ms() {
        let mut c = Calm::default();
        assert!(c.step(0.0, Some(job(0.0, false)), None, false).is_none());
        assert!(c.step(0.2, Some(job(0.2, false)), None, false).is_none());
        // it ends before the delay: nothing was shown, nothing appears
        assert!(c.step(0.25, None, None, false).is_none());
        assert!(c.step(0.5, None, None, false).is_none());
        assert!(c.step(0.3, Some(job(0.3, false)), None, false).is_some());
    }

    #[test]
    fn calm_keeps_shown_min_time() {
        let mut c = Calm::default();
        assert!(c.step(1.0, Some(job(0.3, false)), None, false).is_some());
        // ends 0.1 s after the first shown frame: the done state stays to 0.6 s
        let d = c.step(1.1, None, None, false).expect("held state");
        assert_eq!(d.fraction, 0.4, "no false 100 %: the outcome is unknown here");
        assert!(!d.cancellable);
        assert_eq!(d.stage, "a");
        assert!(c.step(1.5, None, None, false).is_some());
        assert!(c.step(1.65, None, None, false).is_none());
        assert!(c.step(1.7, None, None, false).is_none());
    }

    #[test]
    fn calm_shows_cancel_and_error_at_once() {
        let mut c = Calm::default();
        assert!(c.step(0.0, Some(job(0.01, true)), None, false).is_some());
        assert!(calm_visible(CalmIn {
            elapsed: 0.0,
            shown_for: None,
            urgent: false,
            ended: Some((Ended::Failed, 0.0)),
        }));
        assert!(!calm_visible(CalmIn {
            elapsed: 0.0,
            shown_for: None,
            urgent: false,
            ended: Some((Ended::Done, 0.0)),
        }));
    }

    #[test]
    fn calm_two_jobs_back_to_back_no_flicker() {
        let mut c = Calm::default();
        assert!(c.step(0.0, Some(job(0.4, false)), None, false).is_some());
        assert!(c.step(0.1, None, None, false).is_some());
        // the next job starts inside the hold and is on screen from its first frame
        assert!(c.step(0.2, Some(job(0.0, false)), None, false).is_some());
        assert!(c.step(0.3, Some(job(0.1, false)), None, false).is_some());
        assert!(c.step(0.4, None, None, false).is_some());
        assert!(c.step(1.5, None, None, false).is_none());
    }

    fn fail(why: &str, ended: Ended) -> JobEnd {
        JobEnd {
            ended,
            reason: Some(why.into()),
            retry: Some("file.save"),
        }
    }

    #[test]
    fn failed_job_ends_failed_not_done() {
        let mut c = Calm::default();
        assert!(c.step(1.0, Some(job(0.5, false)), None, false).is_some());
        let v = c
            .step(1.1, None, Some(fail("disk full", Ended::Failed)), false)
            .expect("shown");
        let e = v.end.expect("failed state");
        assert_eq!(e.ended, Ended::Failed);
        assert_eq!(e.reason.as_deref(), Some("disk full"));
        assert_eq!(e.retry, Some("file.save"));
        assert!(!v.cancellable && v.fraction < 1.0);
        // it outlasts the done hold, so Retry can be reached
        assert!(c.step(3.0, None, None, false).is_some_and(|v| v.end.is_some()));
        assert!(c.step(10.0, None, None, false).is_none());
    }

    #[test]
    fn cancelled_job_ends_cancelled() {
        let mut c = Calm::default();
        assert!(c.step(1.0, Some(job(0.5, true)), None, false).is_some());
        let v = c
            .step(1.2, None, Some(fail("x", Ended::Cancelled)), false)
            .expect("shown");
        assert_eq!(v.end.map(|e| e.ended), Some(Ended::Cancelled));
        assert!(c.step(2.5, None, None, false).is_some());
    }

    #[test]
    fn failed_unshown_job_shows_at_once() {
        let mut c = Calm::default();
        // a job under the show delay: nothing yet
        assert!(c.step(0.0, Some(job(0.05, false)), None, false).is_none());
        let v = c.step(0.1, None, Some(fail("bad", Ended::Failed)), false);
        assert!(v.is_some_and(|v| v.end.is_some()));
        // a plain finish in the same situation stays invisible
        let mut c = Calm::default();
        assert!(c.step(0.0, Some(job(0.05, false)), None, false).is_none());
        assert!(c.step(0.1, None, None, false).is_none());
    }

    #[test]
    fn done_job_keeps_hold() {
        let mut c = Calm::default();
        assert!(c.step(1.0, Some(job(0.5, false)), None, false).is_some());
        let v = c.step(1.7, None, Some(JobEnd::done()), false).expect("held");
        assert!(v.end.is_none(), "a finish carries no failure state");
        assert!(c.step(2.0, None, None, false).is_some());
        assert!(c.step(2.2, None, None, false).is_none());
    }

    #[test]
    fn failed_then_retried_shows_the_new_run() {
        let mut c = Calm::default();
        assert!(c.step(1.0, Some(job(0.5, false)), None, false).is_some());
        assert!(c
            .step(1.1, None, Some(fail("e", Ended::Failed)), false)
            .is_some_and(|v| v.end.is_some()));
        // the retry runs: a live picture with no failed state
        let v = c.step(2.0, Some(job(0.0, false)), None, false).expect("live");
        assert!(v.end.is_none() && v.cancellable);
        // and it finishes normally, with the usual short hold
        let v = c.step(2.5, None, Some(JobEnd::done()), false).expect("held");
        assert!(v.end.is_none());
        assert!(c.step(5.0, None, None, false).is_none());
    }

    #[test]
    fn surfaces_follow_the_time_table() {
        assert!(!show_pill(0.2, false));
        assert!(show_pill(0.3, false));
        assert!(show_pill(0.1, true));
        assert!(!show_window(5.0, false, false));
        assert!(show_window(10.0, false, false));
        assert!(show_window(1.0, true, false));
        assert!(!show_window(30.0, false, true));
    }

    #[test]
    fn percent_is_blank_when_amount_is_unknown() {
        let mut v = JobView {
            title: "t",
            stage: "s",
            stages: &["s"],
            fraction: 0.426,
            indeterminate: false,
            elapsed: 1.0,
            eta: None,
            counts: (0, 0),
            cancelling: false,
            cancellable: true,
            file: None,
            end: None,
            ..JobView::default()
        };
        assert_eq!(percent(&v), "43 %");
        v.indeterminate = true;
        assert_eq!(percent(&v), "");
    }

    #[test]
    fn progress_line_says_stage_counts_and_time_in_words() {
        let mut v = job(5.0, false);
        v.stage = "job.stage.plan";
        v.counts = (40, 100);
        v.eta = Some(75.0);
        let en = Catalog::new(ddc_ui::Lang::En);
        assert_eq!(run_info(&en, &v), "Reading elements · 40 of 100 · about 2 min left");
        let ru = Catalog::new(ddc_ui::Lang::Ru);
        let line = run_info(&ru, &v);
        // "40 of 100", "~2 min" in the UI language
        assert!(line.contains("40 \u{0438}\u{0437} 100 \u{00b7} "), "{line}");
        assert!(line.ends_with("~2 \u{043c}\u{0438}\u{043d}"), "{line}");
        v.eta = Some(20.0);
        assert!(run_info(&en, &v).ends_with("less than a minute left"));
        // no clock that reads 0:00, no percent beside the bar
        v.eta = None;
        v.counts = (0, 0);
        assert_eq!(run_info(&en, &v), "Reading elements");
    }

    #[test]
    fn task_card_sits_inside_the_canvas_above_its_bottom_row() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
        let canvas =
            egui::Rect::from_min_max(egui::pos2(236.0, 232.0), egui::pos2(1140.0, 872.0));
        let off = card_offset(screen, canvas);
        let card_br = screen.right_bottom() + off;
        assert!(canvas.contains(card_br), "{card_br:?} outside {canvas:?}");
        assert!(card_br.x <= canvas.right() - 12.0 && card_br.y <= canvas.bottom() - CANVAS_FOOT);
    }

    #[test]
    fn counts_use_the_thousands_mark_of_the_language() {
        let mut v = job(5.0, false);
        v.stage = "job.stage.plan";
        v.counts = (12_400, 100_000);
        let en = run_info(&Catalog::new(ddc_ui::Lang::En), &v);
        assert!(en.contains("12,400 of 100,000"), "{en}");
        let de = run_info(&Catalog::new(ddc_ui::Lang::De), &v);
        assert!(de.contains("12.400") && de.contains("100.000"), "{de}");
        // what the stage works on now is named between the stage and the counts
        v.detail = "job.kind.wall".into();
        let en = run_info(&Catalog::new(ddc_ui::Lang::En), &v);
        assert!(en.starts_with("Reading elements · Walls · 12,400"), "{en}");
    }

    /// On a narrow card the stage, detail and counts wrap onto more lines; the counts are never
    /// cut off, in German as in English.
    #[test]
    fn counts_on_a_narrow_card_wrap_and_are_never_cut_off() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Ar] {
            let a = crate::layout_contract::app_in(lang);
            let (ctx, mut th) = crate::layout_contract::driven_ctx();
            let mut v = job(40.0, true);
            v.stage = "job.stage.meshes";
            v.detail = "Level 3 with a long name the import gave it".into();
            v.counts = (8, 12);
            v.fraction = 0.6;
            v.indeterminate = false;
            let mut f = |c: &egui::Context| {
                egui::CentralPanel::default().show(c, |ui| {
                    // a card as narrow as on a phone
                    ui.allocate_ui(egui::vec2(220.0, 600.0), |ui| {
                        let mut stop = false;
                        body(ui, &a.sh.theme, &a.sh.cat, &v, None, &mut stop);
                    });
                });
            };
            let id = egui::Id::new("narrow_card");
            crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut f);
            let probe = crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut f);
            let info = run_info(&a.sh.cat, &v);
            let is_info = |t: &str| [false, true].iter().any(|r| t == ddc_ui::rtl::display_for(&info, *r).as_ref());
            // a galley keeps its whole text when cut: what tells is the ellipsis and the rows
            assert!(!probe.elided.iter().any(|t| is_info(t)), "{lang:?}: {info} is cut off");
            let line = probe.lines.iter().find(|l| is_info(&l.text)).expect("the counts are painted");
            assert!(line.rows > 1, "{lang:?}: {info} did not wrap at 220 px");
        }
    }

    /// Esc ends the wall tool while a task runs behind it; the next one stops the task, and once
    /// it is stopping Esc is free again for what is on screen.
    #[test]
    fn esc_is_the_tools_before_it_is_the_tasks() {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        let hold = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let go = hold.clone();
        let work = move |_: &mut crate::editor::Editor, _: &std::sync::Arc<crate::jobs::Progress>| {
            while !go.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        };
        assert!(crate::export_job::start_copy(&mut a, "job.title.export", &["save.stage.snapshot"], None, work, |_, _| {}));
        assert!(running(&a) && takes_esc(&a), "nothing else wants Esc");
        assert!(a.run("arch.wall"));
        assert!(!takes_esc(&a), "Esc ends the wall first");
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        crate::interact::Interaction::refresh(&mut a.ed);
        assert!(takes_esc(&a));
        cancel(&mut a);
        assert!(!running(&a) || !takes_esc(&a), "a task told to stop holds no more Esc");
        hold.store(true, Ordering::Relaxed);
    }

    /// A task that holds the model fills the window with its card: what it does, how far, how
    /// long it has run, and Cancel; Esc asks to stop like the button.
    #[test]
    fn a_blocking_task_shows_its_card_with_elapsed_time_and_esc_stops_it() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Ar] {
            let a = crate::layout_contract::app_in(lang);
            let (ctx, mut th) = crate::layout_contract::driven_ctx();
            let mut v = job(12.0, false);
            v.title = "ai.apply.starting";
            v.stage = "job.stage.commit";
            v.stages = &["job.stage.commit"];
            v.counts = (4_000, 12_000);
            v.fraction = 1.0 / 3.0;
            v.indeterminate = false;
            let id = egui::Id::new("ddc_task_modal");
            let stop = std::cell::Cell::new(false);
            // a discarded pass runs again without its events: a stop asked in either counts,
            // as the caller cancels at once
            let mut f = |c: &egui::Context| stop.set(modal(&a, c, &v) || stop.get());
            crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut f);
            let probe = crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut f);
            assert!(!stop.get(), "{lang:?}: nothing asked yet");
            let cat = &a.sh.cat;
            let all = probe.text.join(" | ");
            // right-to-left text is painted in display order
            let shown = |w: &str| [false, true].iter().any(|r| all.contains(ddc_ui::rtl::display_for(w, *r).as_ref()));
            let elapsed = cat.tf("load.elapsed", &[("t", "0:12")]);
            for want in [cat.t("ai.apply.starting"), cat.t("job.stage.commit"), cat.t("job.cancel"), elapsed] {
                assert!(shown(&want), "{lang:?}: {want} not in {all}");
            }
            let esc = egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            crate::layout_contract::pass(&ctx, &mut th, id, vec![esc], &mut f);
            assert!(stop.get(), "{lang:?}: Esc stops the task");
        }
    }
}
