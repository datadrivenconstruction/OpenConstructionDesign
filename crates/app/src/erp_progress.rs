// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work status, dates and cost from the ERP, a part of the ERP page: colours by status or cost,
//! 4D playback over the ERP dates, the card of the selected element and "Open in ERP". Read only
//! after the person agreed to the ERP address; the values are shown, never edited here.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_link::{ErpUrl, StatusBook};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button};
use egui::Ui;

use crate::ai::sets::Key;
use crate::ai::view_state;
use crate::ai::view_tools::{Legend, ViewCmd};
use crate::erp_panel::page::say;
use crate::erp_revisions::fetch;
use crate::jobs::{self, Poll};
use crate::link::erp_status as es;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

const SWATCH: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    Status,
    Cost,
    Day,
}

const MODES: [(Mode, &str); 4] = [
    (Mode::Off, "erp_status.mode.off"),
    (Mode::Status, "erp_status.mode.status"),
    (Mode::Cost, "erp_status.mode.cost"),
    (Mode::Day, "erp_status.mode.day"),
];

/// The answer of an ERP: one without the route says so once and is not asked again.
enum Told {
    Book(StatusBook),
    NoRoute,
}

struct Job {
    model: u64,
    run: jobs::Job<Told>,
}

const TITLE: &str = "erp_revs.busy";
const STAGES: &[&str] = &["erp.step.connect", "erp_status.step"];

#[derive(Default)]
pub struct State {
    model: u64,
    path: Option<PathBuf>,
    pub(crate) base: Option<String>,
    pub(crate) project: Option<String>,
    /// Keys of a test; the key store of the system when there is none.
    pub(crate) keys: Option<Arc<dyn ddc_link::TokenStore>>,
    job: Option<Job>,
    failed: Option<String>,
    /// This ERP has no work status: asked once for a connection, not at every press.
    pub(crate) no_route: bool,
    /// A session was open at the last look; a new one may lead to a newer ERP.
    session: bool,
    pub(crate) book: Option<Arc<StatusBook>>,
    pub(crate) mode: Mode,
    /// Day of the 4D view, days since 1970-01-01.
    pub(crate) day: i64,
    mine: Option<Arc<Legend>>,
    /// What the colours were made from: mode, day, book, model.
    made: Option<(Mode, i64, usize, u64)>,
}

/// Days since 1970-01-01 of `YYYY-MM-DD`.
pub fn day_of(s: &str) -> Option<i64> {
    let mut it = s.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    Some(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468)
}

/// `YYYY-MM-DD` of a day count.
pub fn date_of(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// Range of the 4D slider in days; `None` without dates.
pub fn day_range(book: &StatusBook) -> Option<(i64, i64)> {
    let (lo, hi) = book.date_range()?;
    Some((day_of(&lo)?, day_of(&hi)?))
}

/// The legend of `mode` for the model, `None` when off or nothing is read.
pub(crate) fn legend_for(a: &EditorApp, s: &State) -> Option<Legend> {
    let book = s.book.as_deref()?;
    let stored = a.ed.model.element_keys().unwrap_or_default();
    let ids = |table: &str| -> Vec<i64> {
        let Ok(mut st) = a.ed.model.sql().prepare(&format!("SELECT id FROM \"{table}\"")) else { return vec![] };
        st.query_map([], |r| r.get::<_, i64>(0)).map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    let cat_of = |cat: &'static str, id: i64| match (cat, a.ed.model.opening_kind(id).as_deref()) {
        ("door", Ok("window")) => "window",
        _ => cat,
    };
    let model: HashMap<String, Key> = es::keys_by_element(&stored, &ids, &cat_of);
    let c = &a.sh.cat;
    let mut lg = match s.mode {
        Mode::Off => return None,
        Mode::Status => es::status_legend(&model, book, &|w| c.t(es::status_key(w))),
        Mode::Day => es::day_legend(&model, book, &date_of(s.day), &|b| c.t(es::state_key(b))),
        Mode::Cost => {
            let (cur, lang) = (book.currency.clone(), c.lang);
            es::cost_legend(&model, book, &|x| format!("{} {cur}", crate::units::fmt_num_lang(x, 2, lang)).trim().to_string())
        }
    };
    // the legend box names the colouring in the user's language
    if let Some(m) = MODES.iter().find(|m| m.0 == s.mode) {
        lg.by = c.t(m.1);
    }
    Some(lg)
}

pub(crate) fn its_own(a: &EditorApp, path: &Path) -> bool {
    use crate::link::erp;
    let uid = erp::project_uid(a.ed.model.sql());
    uid.is_some() && uid == path.parent().and_then(erp::work_uid)
}

fn watch_model(a: &mut EditorApp, s: &mut State) {
    let model = a.ed.project_id();
    let path = a.ed.project.path().map(Path::to_path_buf);
    let session = crate::link::panel::linked(a);
    if session && !s.session {
        s.no_route = false;
    }
    s.session = session;
    if model == s.model && path == s.path {
        return;
    }
    let ours = path.as_deref().filter(|p| its_own(a, p));
    let (base, project) = (ours.and_then(fetch::linked_base), ours.and_then(fetch::linked_project));
    if s.mine.is_some() && view_state::active() {
        view_state::apply(a, &ViewCmd::Reset);
    }
    // what was read belongs to the project of that address
    *s = State { model, path, base, project, session, keys: s.keys.take(), ..State::default() };
}

fn poll(s: &mut State, ctx: &egui::Context) {
    let Some(job) = &mut s.job else { return };
    let got = match job.run.poll() {
        Poll::Done(m) => Ok(m),
        Poll::Failed(e) => Err(e),
        Poll::Running => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Poll::Cancelled => {
            s.job = None;
            return;
        }
    };
    let ours = job.model == s.model;
    s.job = None;
    match got {
        _ if !ours => {}
        Ok(Told::NoRoute) => {
            s.no_route = true;
            s.failed = None;
        }
        Ok(Told::Book(b)) => {
            let (lo, hi) = day_range(&b).unwrap_or((s.day, s.day));
            s.day = s.day.clamp(lo, hi.max(lo));
            s.book = Some(Arc::new(b));
            s.failed = None;
            s.made = None;
        }
        Err(e) => s.failed = Some(e),
    }
}

/// Reset view or another colouring took ours away: the mode says so.
fn follow_view(s: &mut State) {
    let Some(mine) = &s.mine else { return };
    if !view_state::legend().is_some_and(|l| Arc::ptr_eq(&l, mine)) {
        s.mine = None;
        s.mode = Mode::Off;
        s.made = Some((Mode::Off, s.day, 0, s.model));
    }
}

fn retint(a: &mut EditorApp, s: &mut State) {
    let stamp = (s.mode, s.day, s.book.as_ref().map_or(0, |b| Arc::as_ptr(b) as usize), s.model);
    if s.made == Some(stamp) {
        return;
    }
    s.made = Some(stamp);
    match legend_for(a, s) {
        Some(lg) => {
            let lg = Arc::new(lg);
            view_state::apply(a, &ViewCmd::Color(lg.clone()));
            s.mine = Some(lg);
        }
        None => {
            if s.mine.take().is_some() && view_state::active() {
                view_state::apply(a, &ViewCmd::Reset);
            }
        }
    }
}

fn ask_erp(a: &mut EditorApp, s: &State) {
    let Some(base) = s.base.clone().filter(|_| s.job.is_none()) else { return };
    let (model, project, shown) = (s.model, s.project.clone(), base.clone());
    let go = move |a: &mut EditorApp| {
        let mut s = std::mem::take(&mut a.erp_progress);
        if s.model == model && s.base.as_ref() == Some(&base) && s.project == project {
            connect(a, &mut s, base);
        }
        a.erp_progress = s;
    };
    let _ = crate::link::ask::before_connect(a, &shown, "erp_status.sure", go);
}

/// "Progress and cost" of the ERP tab: the page, and the values read again.
pub(crate) fn ask(a: &mut EditorApp) {
    crate::erp_panel::show(a);
    let s = std::mem::take(&mut a.erp_progress);
    ask_erp(a, &s);
    a.erp_progress = s;
}

/// Text key of why the values cannot be read now.
pub(crate) fn ask_off(a: &EditorApp) -> Option<&'static str> {
    let s = &a.erp_progress;
    if !linked(a, s) {
        return Some("erp_tab.off.not_from_erp");
    }
    if s.job.is_some() {
        return Some("erp_revs.busy");
    }
    s.no_route.then_some("erp_status.no_route")
}

/// Page of the one selected element in the ERP; the text key says why there is none.
pub(crate) fn element_url(a: &EditorApp) -> Result<String, &'static str> {
    let s = &a.erp_progress;
    if !linked(a, s) {
        return Err("erp_tab.off.not_from_erp");
    }
    if s.no_route {
        return Err("erp_status.no_route");
    }
    if s.book.is_none() {
        return Err("erp_tab.off.no_status");
    }
    // one element is looked up at most: this runs every frame
    if a.ed.selection.len() > 1 || crate::link::pick::keys_of_selection(&a.ed).len() != 1 {
        return Err("erp_status.card.none");
    }
    let url = picked(a, s).and_then(|(_, e)| e.open_url(s.base.as_deref()?));
    url.ok_or("erp_status.open_off")
}

/// The running request for the status bar and the task card.
pub fn view(a: &EditorApp) -> Option<jobs::JobView> {
    a.erp_progress.view()
}

pub fn cancel(a: &mut EditorApp) {
    a.erp_progress.stop();
}

impl State {
    fn view(&self) -> Option<jobs::JobView> {
        self.job.as_ref().map(|j| j.run.view(STAGES, None))
    }

    /// Nothing is sent or locked, so Cancel lets go at once; the worker ends by itself.
    fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.run.cancel();
            jobs::record_end(TITLE, jobs::Ended::Cancelled, None);
        }
    }
}

pub(crate) fn connect(a: &EditorApp, s: &mut State, base: String) {
    if s.job.is_some() || s.no_route || !linked(a, s) {
        return;
    }
    let Some(project) = s.project.clone() else { return };
    let (no_key, kept) = (a.sh.cat.t("erp_revs.no_key"), a.sh.cat.t("erp_tab.key.kept"));
    let gone = a.sh.cat.t("erp_tab.no_access");
    let keys = s.keys.clone().unwrap_or_else(|| Arc::new(ddc_link::OsKeyring));
    s.failed = None;
    let run = jobs::Job::spawn(TITLE, move |c| {
        c.phase(STAGES[0], 0.0, 0.1);
        let url = ErpUrl::parse(&base).map_err(|e| e.to_string())?;
        let l = ddc_link::resume(&url, &project, &*keys).map_err(|e| e.to_string())?.ok_or(no_key)?;
        c.phase(STAGES[1], 0.1, 1.0);
        let on = |done, total| {
            c.set_total(total);
            c.set(done);
            !c.is_cancelled()
        };
        match l.client.element_status_with(&project, &on) {
            Ok(b) => Ok(Told::Book(b)),
            Err(ddc_link::LinkError::NoRoute(_)) => Ok(Told::NoRoute),
            Err(ddc_link::LinkError::NotFound(_)) => Err(gone),
            Err(e) if ddc_link::drop_refused(&e, &url, &project, &*keys) => Err(format!("{e}. {kept}", e = e.in_words())),
            Err(e) => Err(e.to_string()),
        }
    });
    s.job = Some(Job { model: s.model, run });
}

fn linked(a: &EditorApp, s: &State) -> bool {
    a.prefs.erp_link && s.base.is_some() && s.project.is_some()
}

/// The ERP entry of the one selected element, with its key.
pub(crate) fn picked<'a>(a: &EditorApp, s: &'a State) -> Option<(String, &'a ddc_link::ElementStatus)> {
    let keys = crate::link::pick::keys_of_selection(&a.ed);
    let [k] = keys.as_slice() else { return None };
    s.book.as_deref()?.get(k).map(|e| (k.clone(), e))
}

fn note(ui: &mut Ui, a: &EditorApp, text: &str) {
    let th = &a.sh.theme;
    say(ui, th, Role::Body, text, Some(th.sem().text_secondary));
}

enum Act {
    Ask,
    Stop,
    Mode(Mode),
    Day(i64),
    Open(String),
}

fn section(ui: &mut Ui, a: &mut EditorApp) {
    let mut s = std::mem::take(&mut a.erp_progress);
    if linked(a, &s) {
        let title = a.sh.cat.t("erp_status.title");
        if kit::heading_keyed(ui, "erp.page.status", &title, None) {
            let mut acts = vec![];
            draw(ui, a, &s, &mut acts);
            for act in acts {
                match act {
                    Act::Ask => ask_erp(a, &s),
                    Act::Stop => s.stop(),
                    Act::Mode(m) => s.mode = m,
                    Act::Day(d) => s.day = d,
                    Act::Open(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
                }
            }
            retint(a, &mut s);
        }
    }
    a.erp_progress = s;
}

fn draw(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let off = match (&s.job, s.no_route) {
        (Some(_), _) => Some("erp_revs.busy"),
        (_, true) => Some("erp_status.no_route"),
        _ => None,
    };
    let r = ui.add_enabled_ui(off.is_none(), |ui| Button::secondary(&c.t("erp_status.ask")).small().tooltip(&c.t("erp_status.ask_tip"), "").show(ui, th));
    match off {
        Some(why) => {
            r.inner.why_hover(c.t(why));
        }
        None if r.inner.clicked() => acts.push(Act::Ask),
        None => {}
    }
    if let Some(v) = s.view() {
        if crate::erp_panel::page::running(ui, a, &v) {
            acts.push(Act::Stop);
        }
    }
    if s.no_route {
        return note(ui, a, &c.t("erp_status.no_route"));
    }
    if let Some(e) = &s.failed {
        say(ui, th, Role::Body, &c.tf("erp_status.failed", &[("e", e)]), Some(th.c("error")));
    }
    let Some(book) = s.book.as_deref() else {
        note(ui, a, &c.t("erp_status.empty"));
        return;
    };
    note(ui, a, &c.tf("erp_status.as_of", &[("t", &crate::erp_revisions::win::time_text(&book.as_of)), ("n", &book.by_key.len().to_string())]));
    ui.add_space(space::SM);
    let names: Vec<String> = MODES.iter().map(|m| c.t(m.1)).collect();
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = MODES.iter().position(|m| m.0 == s.mode).unwrap_or(0);
    let w = ui.available_width();
    let r = ddc_ui::widgets::field::in_row_named(&c.t("erp_status.mode.tip"), || widgets::dropdown(ui, th, "ddc.erp_status.mode", &mut sel, &items, Some(w)));
    if r.changed() {
        acts.push(Act::Mode(MODES[sel].0));
    }
    r.on_hover_text(c.t("erp_status.mode.tip"));
    if s.mode == Mode::Day {
        match day_range(book) {
            Some((lo, hi)) if hi > lo => {
                let mut d = s.day.clamp(lo, hi);
                let sl = egui::Slider::new(&mut d, lo..=hi).show_value(false).step_by(1.0).trailing_fill(true);
                // the default rail is the panel colour in the light theme: give it the control border
                let r = ui
                    .scope(|ui| {
                        let v = ui.visuals_mut();
                        v.widgets.inactive.bg_fill = th.sem().border_strong;
                        v.selection.bg_fill = th.sem().accent;
                        // a slider draws its rail at `slider_width`, not at the size it is given
                        ui.spacing_mut().slider_width = (ui.available_width() - ui.spacing().interact_size.y).max(40.0);
                        ui.add(sl)
                    })
                    .inner;
                if r.changed() {
                    acts.push(Act::Day(d));
                }
                r.on_hover_text(c.t("erp_status.day.tip"));
                note(ui, a, &date_of(d));
            }
            Some((lo, _)) => note(ui, a, &date_of(lo)),
            None => note(ui, a, &c.t("erp_status.no_dates")),
        }
    }
    if let Some(lg) = &s.mine {
        for row in &lg.rows {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(SWATCH), egui::Sense::hover());
                let [_, red, green, blue] = row.rgb.to_be_bytes();
                let color = egui::Color32::from_rgb(red, green, blue); // design-lint: data
                ui.painter().rect_filled(r, th.radius("sm"), color);
                let text = if row.value.is_empty() { c.t("erp_status.unknown") } else { row.value.clone() };
                say(ui, th, Role::Body, &format!("{text}  {}", row.keys.len()), None);
            });
        }
    }
    card(ui, a, s, acts);
}

fn card(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.add_space(space::SM);
    let Some((key, e)) = picked(a, s) else {
        note(ui, a, &c.t("erp_status.card.none"));
        return;
    };
    let book = s.book.as_deref().map(|b| b.currency.as_str()).unwrap_or_default();
    say(ui, th, Role::Body, &format!("{key}: {}", c.t(es::status_key(e.status))), None);
    for (label, value) in es::card_lines(e, book) {
        note(ui, a, &format!("{}: {value}", c.t(label)));
    }
    let url = s.base.as_deref().and_then(|b| e.open_url(b));
    let r = ui.add_enabled_ui(url.is_some(), |ui| Button::secondary(&c.t("erp_status.open")).small().tooltip(&c.t("erp_status.open_tip"), "").show(ui, th));
    match url {
        Some(u) if r.inner.clicked() => acts.push(Act::Open(u)),
        Some(_) => {}
        None => {
            r.inner.why_hover(c.t("erp_status.open_off"));
        }
    }
}

pub fn register(a: &mut EditorApp) {
    crate::erp_panel::add_section(a, crate::erp_panel::Section { id: "erp_status", draw: section });
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut s = std::mem::take(&mut a.erp_progress);
    watch_model(a, &mut s);
    poll(&mut s, ctx);
    follow_view(&mut s);
    if s.made.is_none() && s.mode != Mode::Off {
        retint(a, &mut s);
    }
    a.erp_progress = s;
}

/// Pictures only: the made-up project, connected, nothing read yet.
pub(crate) fn demo_place(a: &mut EditorApp) {
    a.erp_progress = State {
        model: a.ed.project_id(),
        path: a.ed.project.path().map(Path::to_path_buf),
        base: Some(crate::erp_demo::BASE.into()),
        project: Some(crate::erp_demo::PROJECT.into()),
        session: crate::link::panel::linked(a),
        ..State::default()
    };
}

/// Pictures only (`ui-shot` step `erp-status-demo status|cost|day`): ERP values made up from the
/// open model as a mock ERP would answer, the ERP page open and one element selected.
pub fn demo(a: &mut EditorApp, mode: &str) -> Result<(), String> {
    let mode = match mode {
        "status" => Mode::Status,
        "cost" => Mode::Cost,
        "day" => Mode::Day,
        _ => return Err(format!("erp-status-demo status|cost|day|{}", crate::erp_demo::STATES.join("|"))),
    };
    let stored = a.ed.model.element_keys().map_err(|e| e.to_string())?;
    let ids = |table: &str| -> Vec<i64> {
        let Ok(mut st) = a.ed.model.sql().prepare(&format!("SELECT id FROM \"{table}\" ORDER BY id")) else { return vec![] };
        st.query_map([], |r| r.get::<_, i64>(0)).map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    let mut keys: Vec<(String, Key)> = es::keys_by_element(&stored, &ids, &|c, _| c).into_iter().collect();
    keys.sort_by_key(|(_, k)| (k.cat, k.id));
    let start = day_of("2027-03-01").unwrap_or(0);
    let n = keys.len().max(1) as i64;
    let mut by_key = HashMap::new();
    for (i, (key, _)) in keys.iter().enumerate() {
        let i = i as i64;
        let (ps, pf) = (start + i * 60 / n, start + i * 60 / n + 10);
        let status = match i % 7 {
            0..=2 => ddc_link::WorkStatus::Done,
            3 | 4 => ddc_link::WorkStatus::InProgress,
            5 => ddc_link::WorkStatus::NotStarted,
            _ => ddc_link::WorkStatus::OnHold,
        };
        let e = ddc_link::ElementStatus {
            key: key.clone(),
            status,
            progress: Some(["100", "100", "100", "60", "35", "0", "20"][(i % 7) as usize].into()),
            planned_start: Some(date_of(ps)),
            planned_finish: Some(date_of(pf)),
            actual_start: None,
            actual_finish: None,
            cost: Some(format!("{}.00", 400 + (i * 7919) % 9000)),
            activities: vec![ddc_link::Activity { id: "a1".into(), name: "Structure".into() }],
            url: Some(format!("/bim/demo?element={}", i + 1)),
        };
        by_key.insert(key.clone(), e);
    }
    let book = StatusBook { as_of: "2027-04-15T09:00:00Z".into(), currency: "EUR".into(), schedule_start: Some("2027-03-01".into()), by_key };
    a.prefs.erp_link = true;
    a.prefs.erp_hello_closed = true;
    let mut s = State {
        model: a.ed.project_id(),
        path: a.ed.project.path().map(Path::to_path_buf),
        base: Some("https://erp.example".into()),
        project: Some("00000000-0000-4000-8000-000000000001".into()),
        mode,
        day: start + 30,
        book: Some(Arc::new(book)),
        ..State::default()
    };
    if let Some((k, _)) = keys.get(keys.len() / 2) {
        crate::link::pick::select_keys(&mut a.ed, std::slice::from_ref(k))?;
    }
    retint(a, &mut s);
    a.erp_progress = s;
    crate::erp_panel::show(a);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_round_trip() {
        assert_eq!(day_of("1970-01-01"), Some(0));
        for z in [-1, 0, 59, 18_000, 20_000, 2_000_000] {
            assert_eq!(day_of(&date_of(z)), Some(z), "{z}");
        }
        assert_eq!(date_of(day_of("2028-02-29").unwrap()), "2028-02-29");
        assert_eq!(day_of("2027-13-01"), None);
        assert_eq!(day_of("bad"), None);
    }
}
