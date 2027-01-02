// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The selected elements in the ERP, a part of the ERP page: the works of one with their prices,
//! and the quantities, documents and open remarks of up to 500 together. Read only on a press and after the person agreed to
//! the address; a price the ERP does not have is named as missing, never as zero.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use std::sync::Arc;

use ddc_link::{ElementContext, ErpUrl, LineRow, LinesBook, LinkError};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::Button;
use egui::Ui;

use crate::erp_panel::page::say;
use crate::jobs::{self, Poll};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

const TITLE: &str = "erp_revs.busy";
const STAGES: &[&str] = &["erp.step.connect", "erp_revs.step.list", "erp_el.ask", "erp_el.about"];

/// Element keys of a selection.
pub(crate) type Keys = Arc<Vec<String>>;

/// The works of one revision.
#[derive(Clone, Debug)]
pub(crate) struct Works {
    pub(crate) number: u32,
    pub(crate) book: Arc<LinesBook>,
    /// Elements of the estimate to look at, by key: without a price, and with the prices of
    /// another revision.
    pub(crate) no_price: Arc<Vec<String>>,
    pub(crate) other_rev: Arc<Vec<String>>,
}

impl Works {
    pub(crate) fn new(number: u32, book: LinesBook) -> Works {
        let keys = |of: &dyn Fn(&LineRow) -> bool| {
            let mut v: Vec<String> = book.by_key.iter().filter(|(_, r)| of(r)).map(|(k, _)| k.clone()).collect();
            v.sort();
            Arc::new(v)
        };
        let no_price = keys(&|r| r.cost().is_none());
        let other_rev = keys(&|r| r.state.as_deref() == Some("changed"));
        Works { number, book: Arc::new(book), no_price, other_rev }
    }
}

pub(crate) enum Told {
    Works(Works),
    NoWorks,
    /// Nothing was sent to the ERP yet.
    NoRevision,
    About(Keys, ElementContext),
    NoAbout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Works,
    /// Quantities, documents and remarks of these elements together.
    About(Keys),
}

struct Job {
    run: jobs::Job<Told>,
}

#[derive(Default)]
pub struct State {
    model: u64,
    project: Option<String>,
    job: Option<Job>,
    failed: Option<String>,
    /// An older ERP: asked once for a connection.
    no_works: bool,
    no_about: bool,
    no_revision: bool,
    session: bool,
    pub(crate) works: Option<Works>,
    pub(crate) about: Option<(Keys, ElementContext)>,
    /// The selection the keys were looked up for, with the state of the model.
    picked: Option<(u64, Vec<crate::editor::Sel>, Keys)>,
}

/// The ERP and its project this model came from, when the person allows the link.
fn place(a: &EditorApp) -> Option<(String, String)> {
    let p = &a.erp_progress;
    Some((p.base.clone()?, p.project.clone()?)).filter(|_| a.prefs.erp_link)
}

/// Keys of the selected elements, looked up once per selection: this runs every frame.
fn picked(a: &mut EditorApp) -> Keys {
    if let Some((rev, of, keys)) = &a.erp_element.picked {
        if *rev == a.ed.revision && *of == a.ed.selection {
            return keys.clone();
        }
    }
    let keys = Arc::new(crate::link::pick::keys_of_selection(&a.ed));
    a.erp_element.picked = Some((a.ed.revision, a.ed.selection.clone(), keys.clone()));
    keys
}

/// Asks the ERP after the person agreed to its address.
pub(crate) fn ask(a: &mut EditorApp, what: What) {
    let Some(at) = place(a).filter(|_| a.erp_element.job.is_none()) else { return };
    let (model, shown) = (a.ed.project_id(), at.0.clone());
    let go = move |a: &mut EditorApp| {
        if a.ed.project_id() == model && place(a).as_ref() == Some(&at) {
            connect(a, at, what);
        }
    };
    let _ = crate::link::ask::before_connect(a, &shown, "erp_el.sure", go);
}

fn connect(a: &mut EditorApp, (base, project): (String, String), what: What) {
    if a.erp_element.job.is_some() {
        return;
    }
    let c = &a.sh.cat;
    let (no_key, kept, gone) = (c.t("erp_revs.no_key"), c.t("erp_tab.key.kept"), c.t("erp_tab.no_access"));
    let keys = a.erp_progress.keys.clone().unwrap_or_else(|| Arc::new(ddc_link::OsKeyring));
    a.erp_element.failed = None;
    let run = jobs::Job::spawn(TITLE, move |c| {
        c.phase(STAGES[0], 0.0, 0.1);
        let url = ErpUrl::parse(&base).map_err(|e| e.to_string())?;
        let l = ddc_link::resume(&url, &project, &*keys).map_err(|e| e.to_string())?.ok_or(no_key)?;
        read(&l.client, &project, what, c).map_err(|e| match e {
            LinkError::NotFound(_) => gone,
            e if ddc_link::drop_refused(&e, &url, &project, &*keys) => format!("{e}. {kept}", e = e.in_words()),
            e => e.in_words(),
        })
    });
    a.erp_element.job = Some(Job { run });
}

/// The published revision carries the prices; before the first one, the newest that waits.
fn priced(mut all: Vec<ddc_link::RevisionView>) -> Option<ddc_link::RevisionView> {
    all.retain(|r| !r.imported());
    all.sort_by_key(|r| (r.status == "published", r.status == "shared", r.number));
    all.pop().filter(|r| r.status == "published" || r.status == "shared")
}

fn read(client: &ddc_link::Client, project: &str, what: What, c: &jobs::Progress) -> Result<Told, LinkError> {
    let on = |done, total| {
        c.set_total(total);
        c.set(done);
        !c.is_cancelled()
    };
    match what {
        What::Works => {
            c.phase(STAGES[1], 0.1, 0.3);
            let Some(rev) = priced(client.revisions_with(project, &on)?) else { return Ok(Told::NoRevision) };
            c.phase(STAGES[2], 0.3, 1.0);
            match client.lines_with(&rev.revision_id, &on) {
                Ok(b) => Ok(Told::Works(Works::new(rev.number, b))),
                Err(LinkError::NoRoute(_)) => Ok(Told::NoWorks),
                Err(e) => Err(e),
            }
        }
        What::About(keys) => {
            c.phase(STAGES[3], 0.1, 1.0);
            match client.element_context(project, &keys, &on) {
                Ok(x) => Ok(Told::About(keys, x)),
                Err(LinkError::NoRoute(_)) => Ok(Told::NoAbout),
                Err(e) => Err(e),
            }
        }
    }
}

/// The running request for the status bar and the task card.
pub fn view(a: &EditorApp) -> Option<jobs::JobView> {
    a.erp_element.job.as_ref().map(|j| j.run.view(STAGES, None))
}

/// Nothing is sent or locked, so Cancel lets go at once; the worker ends by itself.
pub fn cancel(a: &mut EditorApp) {
    if let Some(j) = a.erp_element.job.take() {
        j.run.cancel();
        jobs::record_end(TITLE, jobs::Ended::Cancelled, None);
    }
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let (model, project, session) = (a.ed.project_id(), a.erp_progress.project.clone(), crate::link::panel::linked(a));
    let s = &mut a.erp_element;
    if (s.model, &s.project) != (model, &project) {
        if let Some(j) = s.job.take() {
            j.run.cancel();
        }
        *s = State { model, project, session, ..State::default() };
    }
    // a new connection may lead to a newer ERP
    if session && !s.session {
        (s.no_works, s.no_about) = (false, false);
    }
    s.session = session;
    let Some(job) = &mut s.job else { return };
    let got = match job.run.poll() {
        Poll::Running => return ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Poll::Cancelled => None,
        Poll::Done(t) => Some(Ok(t)),
        Poll::Failed(e) => Some(Err(e)),
    };
    s.job = None;
    match got {
        None => {}
        Some(Err(e)) => s.failed = Some(e),
        Some(Ok(Told::Works(w))) => (s.works, s.no_revision) = (Some(w), false),
        Some(Ok(Told::NoWorks)) => s.no_works = true,
        Some(Ok(Told::NoRevision)) => (s.works, s.no_revision) = (None, true),
        Some(Ok(Told::About(k, x))) => s.about = Some((k, x)),
        Some(Ok(Told::NoAbout)) => s.no_about = true,
    }
}

enum Act {
    Ask(What),
    Stop,
    Open(String),
    /// Elements to select, by the keys of the ERP.
    Show(Arc<Vec<String>>),
}

fn note(ui: &mut Ui, a: &EditorApp, text: &str) {
    let th = &a.sh.theme;
    say(ui, th, Role::Body, text, Some(th.sem().text_secondary));
}

fn button(ui: &mut Ui, a: &EditorApp, key: &str, off: Option<&str>) -> bool {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let r = ui.add_enabled_ui(off.is_none(), |ui| Button::secondary(&c.t(key)).small().tooltip(&c.t("erp_el.sure"), "").show(ui, th)).inner;
    match off {
        Some(why) => {
            r.why_hover(c.t(why));
            false
        }
        None => r.clicked(),
    }
}

fn section(ui: &mut Ui, a: &mut EditorApp) {
    if place(a).is_none() {
        return;
    }
    let title = a.sh.cat.t("erp_el.title");
    if !kit::heading_keyed(ui, "erp.page.element", &title, None) {
        return;
    }
    let mut acts = vec![];
    let keys = picked(a);
    draw(ui, a, &keys, &mut acts);
    for act in acts {
        match act {
            Act::Ask(w) => ask(a, w),
            Act::Stop => cancel(a),
            Act::Show(keys) => show(a, &keys),
            Act::Open(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

/// Selects these elements and says how many of them this model has.
pub(crate) fn show(a: &mut EditorApp, keys: &[String]) {
    let found = crate::erp_revisions::show_keys(a, keys);
    if let Some(t) = crate::link::pick::picked_text(&a.sh.cat, found, keys.len()) {
        a.sh.toasts.push(ddc_ui::notify::Level::Info, t, None);
    }
}

/// What the whole estimate still lacks, each with the way to its elements.
fn lacks(ui: &mut Ui, a: &EditorApp, w: &Works, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    if w.book.by_key.is_empty() {
        return;
    }
    // under a title of its own: these counts are not about the selection
    ui.add_space(space::SM);
    say(ui, th, Role::BodyStrong, &c.t("erp_revs.cost.title"), None);
    if w.no_price.is_empty() {
        note(ui, a, &c.t("erp_el.all_priced"));
    }
    for (text, keys) in [("erp_el.no_price", &w.no_price), ("erp_el.other_rev", &w.other_rev)] {
        if keys.is_empty() {
            continue;
        }
        let n = crate::units::fmt_num_lang(keys.len() as f64, 0, c.lang);
        say(ui, th, Role::Body, &c.tf(text, &[("n", &n)]), Some(th.c("warning")));
        let press = ui.push_id(text, |ui| Button::secondary(&c.t("erp_revs.show")).small().tooltip(&c.t("erp_revs.show_tip"), "").show(ui, th).clicked());
        if press.inner {
            acts.push(Act::Show(keys.clone()));
        }
    }
}

fn draw(ui: &mut Ui, a: &EditorApp, keys: &Keys, acts: &mut Vec<Act>) {
    let (c, th, s) = (&a.sh.cat, &a.sh.theme, &a.erp_element);
    let busy = s.job.is_some().then_some("erp_revs.busy");
    let off = busy.or(s.no_works.then_some("erp_el.no_route"));
    if button(ui, a, "erp_el.ask", off) {
        acts.push(Act::Ask(What::Works));
    }
    let off = busy.or(s.no_about.then_some("erp_el.no_route")).or(keys.is_empty().then_some("erp_el.pick"));
    if button(ui, a, "erp_el.about", off) {
        acts.push(Act::Ask(What::About(keys.clone())));
    }
    if view(a).is_some_and(|v| crate::erp_panel::page::running(ui, a, &v)) {
        acts.push(Act::Stop);
    }
    if let Some(e) = &s.failed {
        say(ui, th, Role::Body, &c.tf("erp_status.failed", &[("e", e)]), Some(th.c("error")));
    }
    for (shown, text) in [(s.no_works || s.no_about, "erp_el.no_route"), (s.no_revision, "erp_el.no_revision")] {
        if shown {
            note(ui, a, &c.t(text));
        }
    }
    match (&s.works, keys.as_slice()) {
        (_, []) => note(ui, a, &c.t("erp_el.pick")),
        (Some(w), [key]) => works(ui, a, w, key),
        (Some(_), _) => note(ui, a, &c.t("erp_el.pick_one")),
        _ => {}
    }
    if let Some((_, x)) = s.about.as_ref().filter(|(k, _)| k == keys && !k.is_empty()) {
        about(ui, a, x, keys.len(), acts);
    }
    if let Some(w) = &s.works {
        lacks(ui, a, w, acts);
    }
}

fn num(a: &EditorApp, v: f64, digits: usize) -> String {
    let t = crate::units::fmt_num_lang(v.abs(), digits, a.sh.cat.lang);
    if v < 0.0 {
        format!("\u{2212}{t}")
    } else {
        t
    }
}

/// The line under the works: their sum, or how many of them have no price.
pub(crate) fn total_line(a: &EditorApp, r: &LineRow, currency: &str) -> String {
    let c = &a.sh.cat;
    match r.cost() {
        Some(v) => format!("{}: {} {currency}", c.t("erp_status.cost"), num(a, v, 2)).trim_end().to_string(),
        None => c.tf("erp_el.incomplete", &[("n", &r.unpriced().to_string())]),
    }
}

fn works(ui: &mut Ui, a: &EditorApp, w: &Works, key: &str) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.add_space(space::SM);
    say(ui, th, Role::Body, &format!("{} (R{})", c.t("erp_status.activities"), w.number), None);
    let Some(r) = w.book.by_key.get(key).filter(|r| !r.works.is_empty()) else {
        return note(ui, a, &c.t("erp_el.no_lines"));
    };
    if r.state.as_deref() == Some("changed") {
        say(ui, th, Role::Body, &c.t("erp_el.changed"), Some(th.c("warning")));
    }
    let cur = w.book.currency.as_deref().unwrap_or_default();
    let money = |v: f64| format!("{} {cur}", num(a, v, 2)).trim_end().to_string();
    for x in &r.works {
        let name = x.text.clone().unwrap_or_else(|| "\u{2013}".into());
        let share = x.share.map_or_else(|| c.t("erp_revs.cost.no_price"), money);
        say(ui, th, Role::Body, &format!("{name}: {share}"), None);
        // the position belongs to several elements: its quantity is not the element's
        if let Some(q) = x.quantity {
            let q = format!("{} {}", num(a, q, 2), x.unit.as_deref().unwrap_or_default());
            let rate = x.unit_rate.map_or_else(|| c.t("erp_revs.cost.no_price"), money);
            note(ui, a, &c.tf("erp_el.position", &[("qty", q.trim_end()), ("rate", &rate)]));
        }
    }
    let color = r.cost().is_none().then(|| th.c("warning"));
    say(ui, th, Role::Body, &total_line(a, r, cur), color);
}

/// Name and unit of a quantity kind of the ERP; `None` for one this editor does not know.
fn kind(k: &str) -> Option<(&'static str, &'static str)> {
    Some(match k {
        "length_m" => ("erp_tab.q.length_m", "m"),
        "area_m2" => ("erp_tab.q.area_m2", "m²"),
        "volume_m3" => ("erp_tab.q.volume_m3", "m³"),
        "weight_kg" => ("erp_tab.q.weight_kg", "kg"),
        "count" => ("erp_tab.q.count", ""),
        _ => return None,
    })
}

fn about(ui: &mut Ui, a: &EditorApp, x: &ElementContext, picked: usize, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.add_space(space::SM);
    let asked = picked.min(ddc_link::KEYS_MAX);
    let whole = |v: f64| num(a, v, 0);
    if picked > asked {
        let t = c.tf("erp_el.first", &[("n", &whole(asked as f64)), ("m", &whole(picked as f64))]);
        say(ui, th, Role::Body, &t, Some(th.c("warning")));
    }
    match x.found {
        Some(n) if asked > 1 => note(ui, a, &c.tf("erp_el.found", &[("n", &whole(n)), ("m", &whole(asked as f64))])),
        Some(0.0) => note(ui, a, &c.t("erp_el.not_found")),
        _ => {}
    }
    for q in &x.quantities {
        if let (Some((name, unit)), Some(v)) = (q.kind.as_deref().and_then(kind), q.value) {
            note(ui, a, format!("{}: {} {unit}", c.t(name), num(a, v, if unit.is_empty() { 0 } else { 2 })).trim_end());
            // a sum says how many of the elements are not in it
            let lack: f64 = x.empty.iter().filter(|e| e.kind == q.kind).filter_map(|e| e.elements).sum();
            if asked > 1 && lack > 0.0 {
                note(ui, a, &c.tf("erp_el.lacking", &[("name", &c.t(name)), ("n", &whole(lack))]));
            }
        }
    }
    let base = a.erp_progress.base.as_deref().unwrap_or_default();
    if x.documents.is_empty() && x.remarks.is_empty() {
        note(ui, a, &c.t("erp_el.nothing"));
    }
    for (title, list, more) in [("erp_el.documents", &x.documents, x.more.0), ("erp_el.remarks", &x.remarks, x.more.1)] {
        if list.is_empty() {
            continue;
        }
        // the ERP stops at this number without a word
        let more = if more { "+" } else { "" };
        say(ui, th, Role::Body, &format!("{} ({}{more})", c.t(title), list.len()), None);
        for e in list {
            let name = e.name.clone().unwrap_or_else(|| "\u{2013}".into());
            let text = match &e.due {
                Some(d) => format!("{name} ({d})"),
                None => name,
            };
            match e.url.as_deref().and_then(|p| ddc_link::page_url(base, p)) {
                Some(url) => {
                    let side = egui::Layout::top_down(ddc_ui::i18n::text_align());
                    let link = ui.with_layout(side, |ui| kit::link_named(ui, &ddc_ui::rtl::display(&text), &text)).inner;
                    if link.on_hover_text(c.t("erp_status.open")).clicked() {
                        acts.push(Act::Open(url));
                    }
                }
                None => note(ui, a, &text),
            }
        }
    }
}

/// Pictures only: these answers, as if the ERP had just given them.
pub(crate) fn demo(a: &mut EditorApp, works: Works, about: (Keys, ElementContext)) {
    a.erp_element = State {
        model: a.ed.project_id(),
        project: a.erp_progress.project.clone(),
        session: crate::link::panel::linked(a),
        works: Some(works),
        about: Some(about),
        ..State::default()
    };
}

pub fn register(a: &mut EditorApp) {
    crate::erp_panel::add_section(a, crate::erp_panel::Section { id: "erp_element", draw: section });
}

#[cfg(test)]
#[path = "erp_element_tests.rs"]
mod tests;
