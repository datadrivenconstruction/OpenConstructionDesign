// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Checks tab: run the model's rules, go to a finding, ask the assistant to fix it.

use super::kit::{self, space, Button, Tone};
use super::{Action, Cx, PanelUi};
use crate::editor::Editor;
use crate::ui_kit::KitScroll;
use crate::units::{self, DecimalMark, Units};
use ddc_model::checks::{
    totals,
    build_rules, family_rule_findings, family_rule_lines, family_rules_unchecked, finalize, rules, run_with_build, CheckScope,
    Finding, RuleInput, Severity,
};
use ddc_model::{ElKey, Model};
use ddc_ui::theme::Role;
use ddc_ui::{Catalog, Lang};
use egui::{self, RichText, Ui};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const FINDINGS_MAX: usize = ddc_ai::limits::UI_FINDINGS.us();
/// Height share of the tab the requirements section takes at most.
const REQ_SHARE: f32 = 0.45;

/// The model a check result describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub project: Option<String>,
    pub revision: u64,
}

impl Stamp {
    pub fn of(ed: &Editor) -> Self {
        Stamp { project: super::connect::project_of(&ed.model), revision: ed.revision }
    }
}

/// Numbers of one run over the whole model, whatever the list below them is cut to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub errors: usize,
    pub warnings: usize,
    pub notes: usize,
    /// Values the AI filled in that no person verified.
    pub ai: usize,
    /// Findings that stop a package for the ERP.
    pub stops: usize,
}

impl Summary {
    pub fn of(all: &[Finding]) -> Self {
        let [errors, warnings, notes] = totals(all);
        let ai = all.iter().filter(|f| f.rule == "ai_unverified");
        let gate = all.iter().filter(|f| crate::link::qa::RULES.contains(&f.rule));
        Summary {
            errors,
            warnings,
            notes,
            ai: ai.map(|f| f.measure.map_or(1, |m| m.value as usize)).sum(),
            stops: gate.filter(|f| crate::link::qa::blocks(f, false)).count(),
        }
    }
}

struct Last {
    stamp: Stamp,
    summary: Summary,
    at: i64,
    findings: Vec<Finding>,
    total: usize,
    cut: [usize; 3],
}

thread_local! {
    static LAST: std::cell::RefCell<Option<Last>> = const { std::cell::RefCell::new(None) };
}

/// Keeps the result of a run, errors first; the list is cut to what the tab shows.
pub fn keep(stamp: Stamp, mut all: Vec<Finding>) {
    let summary = Summary::of(&all);
    let (total, cut) = cut_to_tab(&mut all);
    let since = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
    let at = since.map_or(0, |d| d.as_secs() as i64);
    LAST.with(|l| *l.borrow_mut() = Some(Last { stamp, summary, at, findings: all, total, cut }));
}

/// The last run over the project of `now`: the model it saw, its numbers and its local time.
pub fn last(now: &Stamp) -> Option<(Stamp, Summary, String)> {
    LAST.with(|l| {
        let l = l.borrow();
        let l = l.as_ref().filter(|l| l.stamp.project == now.project)?;
        Some((l.stamp.clone(), l.summary, super::logic::fmt_local(l.at)))
    })
}

type Measured = Vec<(i64, RuleInput, Arc<Vec<String>>)>;

/// The family rules of the placed instances, being measured off the UI thread.
struct FamilyRun {
    stamp: Stamp,
    base: Vec<Finding>,
    rx: std::sync::mpsc::Receiver<Measured>,
    done: Arc<AtomicUsize>,
    total: usize,
    started: web_time::Instant,
    token: ddc_geom::cancel::Token,
}

impl FamilyRun {
    fn start(stamp: Stamp, base: Vec<Finding>, work: Vec<(i64, RuleInput)>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let token = ddc_geom::cancel::Token::new();
        let total = work.len();
        let (count, own) = (done.clone(), token.clone());
        let job = move || {
            let measured: Measured = work
                .into_iter()
                .map(|(id, input)| {
                    let mut lines = ddc_geom::cancel::scope(&own, || family_rule_lines(&input));
                    if own.is_cancelled() {
                        lines = family_rules_unchecked("cancelled");
                    }
                    count.fetch_add(1, Ordering::Relaxed);
                    (id, input, lines)
                })
                .collect();
            let _ = tx.send(measured);
        };
        // the browser has no worker threads; a thread that cannot start drops the sender
        if cfg!(target_arch = "wasm32") {
            job();
        } else {
            let _ = crate::jobs::spawn_guarded("check-family-rules", job, |_| {});
        }
        FamilyRun { stamp, base, rx, done, total, started: web_time::Instant::now(), token }
    }
}

impl Drop for FamilyRun {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

/// All rules of a large model, run one by one on a worker over a copy of it.
struct RulesRun {
    stamp: Stamp,
    /// None: a rule failed.
    rx: std::sync::mpsc::Receiver<Option<Vec<Finding>>>,
    done: Arc<AtomicUsize>,
    total: usize,
    started: web_time::Instant,
    token: ddc_geom::cancel::Token,
}

impl RulesRun {
    /// None when no copy or thread can be had: the caller runs the rules in place.
    fn start(ed: &Editor) -> Option<Self> {
        let copy = ed.model.worker_copy().ok()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let token = ddc_geom::cancel::Token::new();
        let ids: Vec<&'static str> = rules().iter().chain(build_rules()).map(|r| r.id()).collect();
        let total = ids.len();
        let (count, own) = (done.clone(), token.clone());
        let job = move || {
            let Ok(m) = copy.open() else { return };
            let found = ddc_geom::cancel::scope(&own, || {
                let mut all = vec![];
                for id in ids {
                    if own.is_cancelled() {
                        return None;
                    }
                    all.extend(run_with_build(&m, Some(&[id]), &CheckScope::All, usize::MAX).ok()?);
                    count.fetch_add(1, Ordering::Relaxed);
                }
                all.sort_by_key(|f| f.severity);
                Some(all)
            });
            let _ = tx.send(found);
        };
        crate::jobs::spawn_guarded_sized("check-model", Some(64 << 20), job, |_| {}).ok()?;
        Some(RulesRun { stamp: Stamp::of(ed), rx, done, total, started: web_time::Instant::now(), token })
    }
}

impl Drop for RulesRun {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[derive(Default)]
pub struct Checks {
    /// A run of all rules on its worker.
    rules: Option<RulesRun>,
    /// Tests: a model of any size goes to the worker.
    #[cfg(test)]
    worker_always: bool,
    pub(super) ran: bool,
    findings: Vec<Finding>,
    /// Findings the rules produced, before the list was cut to `FINDINGS_MAX`.
    total: usize,
    /// Errors, warnings and notes the cut to `FINDINGS_MAX` took off the list.
    cut: [usize; 3],
    failed: bool,
    family: Option<FamilyRun>,
    pub reqs: super::requirements::Reqs,
    pub norms: super::norms::Norms,
    pub ids: super::ids::IdsState,
}

impl Checks {
    /// Errors, warnings and notes of the last run, listed or not; None before a run.
    pub fn counts(&self) -> Option<[usize; 3]> {
        if !self.ran || self.failed {
            return None;
        }
        let listed = totals(&self.findings);
        Some(std::array::from_fn(|i| listed[i] + self.cut[i]))
    }

    /// A run has results to show, or is still at work.
    pub(super) fn begun(&self) -> bool {
        self.ran || self.rules.is_some()
    }

    /// The findings of the last kept run.
    pub fn take_last(&mut self) {
        LAST.with(|l| {
            let Some(l) = &*l.borrow() else { return };
            (self.ran, self.failed, self.total, self.cut) = (true, false, l.total, l.cut);
            self.findings = l.findings.clone();
        });
    }

    /// `run`, and the result counts as the state of the model.
    pub fn run_on(&mut self, ed: &Editor) {
        self.family = None;
        self.rules = None;
        if ed.bg && !cfg!(target_arch = "wasm32") && self.too_slow_here(&ed.model) {
            self.rules = RulesRun::start(ed);
            if self.rules.is_some() {
                return;
            }
        }
        // the family rules measure bodies: the other rules run here, those on a worker
        let ids: Vec<&str> = rules().iter().chain(build_rules()).map(|r| r.id()).filter(|id| *id != "family_rules").collect();
        let found = run_with_build(&ed.model, Some(&ids), &CheckScope::All, usize::MAX);
        let work = ed.model.family_rule_work(&CheckScope::All);
        match (found, work) {
            (Ok(all), Ok(work)) => {
                if !work.is_empty() {
                    self.family = Some(FamilyRun::start(Stamp::of(ed), all.clone(), work));
                }
                keep(Stamp::of(ed), all);
                self.take_last();
            }
            _ => self.fail(),
        }
    }

    /// The size from which the warnings leave the frame too.
    fn too_slow_here(&self, m: &Model) -> bool {
        #[cfg(test)]
        if self.worker_always {
            return true;
        }
        crate::shell::warn_bg::Bg::default().is_large(m)
    }

    /// Takes the finished run of all rules; true while it still runs.
    fn poll_rules(&mut self) -> bool {
        let Some(run) = &self.rules else { return false };
        match run.rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Ok(Some(all)) => {
                keep(run.stamp.clone(), all);
                self.rules = None;
                self.take_last();
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rules = None;
                self.fail();
            }
        }
        false
    }

    /// Count, time and cancel of the run of all rules; a cancel keeps the earlier result.
    fn rules_progress(&mut self, ui: &mut Ui, th: &ddc_ui::Theme, cat: &Catalog) {
        if !self.poll_rules() {
            return;
        }
        let Some(run) = &self.rules else { return };
        let (done, total) = (run.done.load(Ordering::Relaxed), run.total);
        let time = crate::jobs::clock(run.started.elapsed().as_secs_f64());
        let mut stop = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}: {done} / {total} · {time}", cat.t("job.title.checks")));
            stop = Button::quiet(&cat.t("job.cancel")).show(ui, th).clicked();
        });
        if stop {
            self.rules = None;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }

    /// Takes the worker's result when it is there; shows count, time and cancel until then.
    fn family_progress(&mut self, ui: &mut Ui, m: &Model, th: &ddc_ui::Theme, cat: &Catalog) {
        self.rules_progress(ui, th, cat);
        let Some(run) = &self.family else { return };
        match run.rx.try_recv() {
            Ok(measured) => {
                let mut extra = vec![];
                family_rule_findings(&measured, &mut extra);
                finalize(m, &mut extra);
                let mut all = run.base.clone();
                all.extend(extra);
                all.sort_by_key(|f| f.severity);
                keep(run.stamp.clone(), all);
                self.family = None;
                self.take_last();
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.family = None;
                self.fail();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let done = run.done.load(Ordering::Relaxed);
                let (done, total, secs) = (done.to_string(), run.total.to_string(), run.started.elapsed().as_secs().to_string());
                ui.horizontal_wrapped(|ui| {
                    ui.label(cat.tf("fam.val.rule_progress", &[("done", &done), ("total", &total), ("s", &secs)]));
                    if Button::quiet(&cat.t("job.cancel")).show(ui, th).clicked() {
                        run.token.cancel();
                    }
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    }

    pub fn run(&mut self, m: &Model) {
        self.ran = true;
        // Errors sort first, so cutting the sorted list keeps the most important ones.
        match run_with_build(m, None, &CheckScope::All, usize::MAX) {
            Ok(mut f) => {
                (self.total, self.cut) = cut_to_tab(&mut f);
                self.findings = f;
                self.failed = false;
            }
            Err(_) => self.fail(),
        }
    }

    fn fail(&mut self) {
        self.ran = true;
        self.findings.clear();
        (self.total, self.cut) = (0, [0; 3]);
        self.failed = true;
    }
}

/// Cuts the list to what the tab shows: the true total of the run, and what the cut took off.
fn cut_to_tab(all: &mut Vec<Finding>) -> (usize, [usize; 3]) {
    let whole = totals(all);
    all.truncate(FINDINGS_MAX);
    let listed = totals(all);
    (whole.iter().sum(), std::array::from_fn(|i| whole[i] - listed[i]))
}

/// One number in project units: lengths in mm or ft-in, areas and volumes in m or ft, in the
/// decimal mark of the catalog language.
pub(super) fn fmt_value(cat: &Catalog, v: f64, unit: &str, u: Units) -> String {
    let ru = cat.lang == Lang::Ru;
    let mark = DecimalMark::for_lang(cat.lang);
    let num = |x: f64, d: usize| match mark {
        DecimalMark::Comma => units::fmt_num_comma(x, d),
        DecimalMark::Point => units::fmt_num_en(x, d),
    };
    let (area_d, vol_d) = units::precision();
    match (unit, u) {
        ("m", Units::Metric) => format!(
            "{}\u{a0}{}",
            units::edit_length_den_mark(v, u, units::frac_denominator(), mark),
            crate::tr_str(ru, "unit_fmt.unit.mm")
        ),
        ("m", Units::Imperial) => units::format_length_den(v, u, units::frac_denominator()),
        ("m2", Units::Metric) => {
            format!(
                "{}\u{a0}{}",
                num(v, area_d),
                crate::tr_str(ru, "unit_fmt.unit.m2")
            )
        }
        ("m2", Units::Imperial) => {
            format!("{}\u{a0}ft\u{b2}", num(units::area_in_units(v, u), area_d))
        }
        ("m3", Units::Metric) => {
            format!(
                "{}\u{a0}{}",
                num(v, vol_d),
                crate::tr_str(ru, "unit_fmt.unit.m3")
            )
        }
        ("m3", Units::Imperial) => {
            format!("{}\u{a0}ft\u{b3}", num(units::volume_in_units(v, u), vol_d))
        }
        ("mm", _) => fmt_value(cat, v / 1000.0, "m", u),
        ("count", _) => format!("{}\u{a0}{}", num(v, 0), cat.t("ai.unit.count")),
        _ => num(v, 3),
    }
}

pub(super) fn message(cat: &Catalog, f: &Finding, u: Units) -> String {
    let text = super::logic::finding_text(cat, f);
    let Some(ms) = f.measure else { return text };
    let (value, limit) = (
        fmt_value(cat, ms.value, ms.unit, u),
        fmt_value(cat, ms.limit, ms.unit, u),
    );
    let shown = cat.tf(
        "ai_checks.check.measure",
        &[("value", &value), ("limit", &limit)],
    );
    format!("{text} ({shown})")
}

/// Set when the list was cut: how many are shown of how many exist.
fn cap_note(cat: &Catalog, shown: usize, total: usize) -> Option<String> {
    (total > shown).then(|| {
        cat.tf(
            "ai_checks.check.cap",
            &[("shown", &shown.to_string()), ("total", &total.to_string())],
        )
    })
}

pub(super) const fn tone_of(s: Severity) -> (Tone, &'static str) {
    match s {
        Severity::Error => (Tone::Danger, "ai.check.error"),
        Severity::Warning => (Tone::Warning, "ai.check.warning"),
        Severity::Info => (Tone::Neutral, "ai.check.info"),
    }
}

/// `wall:12, door:55`, the form the tools take back.
pub(super) fn element_list(keys: &[ElKey]) -> String {
    keys.iter()
        .map(|(t, id)| format!("{t}:{id}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Names of the structures that stand in the project with the load check of an earlier version.
fn older_checks(m: &Model) -> Vec<String> {
    let old = m.recipes().unwrap_or_default().into_iter().filter(|r| ddc_script::older_check(&r.script, r.version));
    old.filter(|r| m.recipe_parts(r.id).is_ok_and(|p| !p.is_empty()))
        .map(|r| if r.name.is_empty() { format!("#{}", r.id) } else { r.name })
        .collect()
}

/// One line for them, before any run of the checks.
fn older_note(ui: &mut Ui, cx: &Cx<'_>) {
    const NAMED: usize = 3;
    let (key, id) = (cx.ed.cache_key(), egui::Id::new("ai.checks.older_method"));
    let hit = ui.data(|d| d.get_temp::<((u64, u64), Vec<String>)>(id)).filter(|h| h.0 == key);
    let names = hit.map(|h| h.1).unwrap_or_else(|| {
        let names = older_checks(&cx.ed.model);
        ui.data_mut(|d| d.insert_temp(id, (key, names.clone())));
        names
    });
    if names.is_empty() {
        return;
    }
    let mut list = names[..names.len().min(NAMED)].join(", ");
    if names.len() > NAMED {
        list += &format!(" (+{})", names.len() - NAMED);
    }
    kit::warn_note(ui, cx.th, &cx.cat.tf("ai_checks.older_method", &[("names", &list)]));
    ui.add_space(space::XS);
}

pub fn tab(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    st.checks.family_progress(ui, &cx.ed.model, cx.th, cx.cat);
    older_note(ui, cx);
    // the run stays in reach under the lists, however low the panel is
    let offer = run_key(&st.checks);
    let all = ui.available_rect_before_wrap();
    let foot_h = offer.map_or(0.0, |_| cx.th.d().control + 2.0 * space::XS);
    let line = (all.bottom() - foot_h).max(all.top());
    let top = egui::Rect::from_min_max(all.min, egui::pos2(all.right(), line));
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(top).layout(*ui.layout()));
    lists(&mut body, st, cx, acts, hot);
    if let Some(key) = offer {
        let edge = egui::Stroke::new(ddc_ui::theme::stroke::HAIRLINE, cx.th.c("border.subtle"));
        ui.painter().hline(all.x_range(), line, edge);
        let foot = egui::Rect::from_min_size(egui::pos2(all.left(), line), egui::vec2(all.width(), foot_h));
        let mut foot = ui.new_child(egui::UiBuilder::new().max_rect(foot).layout(ddc_ui::i18n::layout_dir()));
        let text = cx.cat.t(key);
        let button = if st.checks.ran { Button::secondary(&text) } else { Button::primary(&text) };
        if button.tooltip(&cx.cat.t("cmd.data.check.desc"), "").show(&mut foot, cx.th).clicked() {
            st.checks.run_on(cx.ed);
        }
    }
    ui.advance_cursor_after_rect(all);
}

/// Name of the button that runs the checks; None during a run, whose progress line has the stop.
fn run_key(ch: &Checks) -> Option<&'static str> {
    let busy = ch.rules.is_some() || ch.family.is_some();
    (!busy).then_some(if ch.ran { "ai_checks.check.run_again" } else { "ai.check.run" })
}

/// The sections and the findings in scroll areas that take the room there is.
fn lists(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>, hot: &mut Option<Vec<ElKey>>) {
    if !shares_with_findings(&st.checks) || st.checks.ids.has_report() {
        // nothing but a note below the sections: one scroll, so no section header is cut off
        egui::ScrollArea::vertical()
            .id_salt("ai.checks.all")
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .kit_show(ui, |ui| {
                // a result on show leads the tab: it starts at the top, not under the other sections
                let lead = st.checks.ids.has_report();
                if lead {
                    super::ids::section(ui, &mut st.checks.ids, cx, acts, hot);
                    ui.separator();
                }
                super::requirements::section(ui, &mut st.checks.reqs, cx, acts, hot);
                ui.separator();
                super::norms::section(ui, &mut st.checks.norms, cx, acts, hot);
                ui.separator();
                if !lead {
                    super::ids::section(ui, &mut st.checks.ids, cx, acts, hot);
                    ui.separator();
                }
                view(ui, &st.checks, cx.th, cx.cat, units::active_units(), acts, hot, true);
            });
        return;
    }
    // the requirements report scrolls on its own, so the findings below stay reachable
    egui::ScrollArea::vertical()
        .id_salt("ai.checks.req")
        .max_height(ui.available_height() * REQ_SHARE)
        .auto_shrink([false, true])
        .min_scrolled_height(0.0)
        .kit_show(ui, |ui| {
            super::requirements::section(ui, &mut st.checks.reqs, cx, acts, hot);
            ui.separator();
            super::norms::section(ui, &mut st.checks.norms, cx, acts, hot);
            ui.separator();
            super::ids::section(ui, &mut st.checks.ids, cx, acts, hot);
        });
    ui.separator();
    view(ui, &st.checks, cx.th, cx.cat, units::active_units(), acts, hot, true);
}

/// The tab for a parent that scrolls: the sections and the findings in one column, no scroll
/// area of their own.
pub fn flat(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>, hot: &mut Option<Vec<ElKey>>) {
    st.checks.family_progress(ui, &cx.ed.model, cx.th, cx.cat);
    older_note(ui, cx);
    super::requirements::section(ui, &mut st.checks.reqs, cx, acts, hot);
    ui.separator();
    super::norms::section(ui, &mut st.checks.norms, cx, acts, hot);
    ui.separator();
    super::ids::section(ui, &mut st.checks.ids, cx, acts, hot);
    ui.separator();
    if view(ui, &st.checks, cx.th, cx.cat, units::active_units(), acts, hot, false) {
        st.checks.run_on(cx.ed);
    }
}

/// Findings get their own list under the sections only when there are some to list.
fn shares_with_findings(ch: &Checks) -> bool {
    ch.ran && !ch.failed && !ch.findings.is_empty()
}

/// The findings: true when the user asked for a run. With `scroll` they fill the room with a
/// list of their own, and the caller has the button.
fn view(
    ui: &mut Ui,
    ch: &Checks,
    th: &ddc_ui::Theme,
    cat: &Catalog,
    u: Units,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
    scroll: bool,
) -> bool {
    let offer = !scroll && run_key(ch).is_some();
    if !ch.ran {
        return kit::empty_state(
            ui,
            th,
            &cat.t("ai_checks.check.never_title"),
            &cat.t("ai_checks.check.never_hint"),
            offer.then(|| cat.t("ai.check.run")).as_deref(),
        );
    }
    let run = offer
        && Button::quiet(&cat.t("ai_checks.check.run_again"))
            .tooltip(&cat.t("cmd.data.check.desc"), "")
            .show(ui, th)
            .clicked();
    ui.add_space(space::XS);
    if ch.failed {
        kit::error_note(ui, th, &cat.t("ai.check.failed"));
        return run;
    }
    if ch.findings.is_empty() {
        kit::empty_state(
            ui,
            th,
            &cat.t("ai.check.clean"),
            &cat.t("ai.check.clean_hint"),
            None,
        );
        return run;
    }
    let shown = ch.findings.iter().filter(|f| f.msg_key != "ai.check.more").count();
    match cap_note(cat, shown, ch.total) {
        Some(note) => kit::warn_note(ui, th, &note),
        None => {
            kit::caption(
                ui,
                th,
                &cat.tf("ai.check.count", &[("n", &shown.to_string())]),
            );
        }
    }
    let mut list = |ui: &mut Ui| {
        for sev in [Severity::Error, Severity::Warning, Severity::Info] {
            let group: Vec<&Finding> = ch.findings.iter().filter(|f| f.severity == sev).collect();
            if group.is_empty() {
                continue;
            }
            let n = ch.counts().map_or(group.len(), |n| n[sev as usize]);
            let title = format!("{} ({n})", cat.t(section_key(sev)));
            kit::section_title(ui, th, &title);
            for f in group {
                row(ui, th, cat, u, f, acts, hot);
                ui.add_space(space::XS);
            }
        }
    };
    if scroll {
        egui::ScrollArea::vertical().auto_shrink([false, false]).min_scrolled_height(0.0).kit_show(ui, |ui| list(ui));
    } else {
        list(ui);
    }
    run
}

const fn section_key(s: Severity) -> &'static str {
    match s {
        Severity::Error => "ai_checks.check.sec.error",
        Severity::Warning => "ai_checks.check.sec.warning",
        Severity::Info => "ai_checks.check.sec.info",
    }
}

/// One finding makes one issue: the key is the rule, the message key and the elements.
fn issue_draft(f: &Finding, text: &str) -> crate::issues_ui::Draft {
    let ids: Vec<String> = f.elements.iter().map(|(t, i)| format!("{t}:{i}")).collect();
    crate::issues_ui::Draft {
        title: text.to_string(),
        description: element_list(&f.elements),
        elements: f
            .elements
            .iter()
            .map(|(t, i)| ddc_model::TopicElem::local(t, *i))
            .collect(),
        source: format!("check:{}", f.rule),
        source_key: format!("{}|{}", f.key(), ids.join(",")),
        priority: Some(match f.severity {
            Severity::Error => "high",
            Severity::Warning => "normal",
            Severity::Info => "low",
        }),
    }
}

pub(super) fn row(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    cat: &Catalog,
    u: Units,
    f: &Finding,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (tone, key) = tone_of(f.severity);
    let text = message(cat, f, u);
    let target = Target {
        elements: &f.elements,
        at: f.at,
    };
    finding_card(
        ui,
        th,
        cat,
        target,
        hot,
        acts,
        |ui| {
            ui.horizontal(|ui| {
                kit::badge(ui, th, &cat.t(key), tone);
                ui.add(
                    egui::Label::new(
                        RichText::new(&text)
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    )
                    .wrap()
                    .sense(egui::Sense::click()),
                )
            })
            .inner
        },
        |ui, acts| {
            kit::row_wrapped(ui, |ui| {
            if Button::quiet(&cat.t("ai_modes.check.explain"))
                .small()
                .show(ui, th)
                .clicked()
            {
                let prompt = cat.tf(
                    "ai_modes.check.explain_prompt",
                    &[("what", &text), ("els", &element_list(&f.elements))],
                );
                acts.push(Action::AskExplain(prompt));
            }
            if Button::quiet(&cat.t("ai.check.ask_fix"))
                .small()
                .show(ui, th)
                .clicked()
            {
                let prompt = cat.tf(
                    "ai.check.fix_prompt",
                    &[("what", &text), ("els", &element_list(&f.elements))],
                );
                acts.push(Action::AskFix(prompt));
            }
            if Button::quiet(&cat.t("issues.issue.from_finding"))
                .small()
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::NewIssue(Box::new(issue_draft(f, &text))));
            }
            });
        },
    );
}

/// What a finding points at: the elements to highlight and select, and a point to centre on.
pub(super) struct Target<'a> {
    pub elements: &'a [ElKey],
    pub at: Option<[f64; 3]>,
}

/// A finding in a card: `head` draws the clickable part (its response is the hit area, hover
/// highlights the elements, a click selects the first and centres the view), `tail` adds the
/// buttons below. Shared by the model checks and the norm checks.
pub(super) fn finding_card(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    cat: &Catalog,
    target: Target<'_>,
    hot: &mut Option<Vec<ElKey>>,
    acts: &mut Vec<Action>,
    head: impl FnOnce(&mut Ui) -> egui::Response,
    tail: impl FnOnce(&mut Ui, &mut Vec<Action>),
) {
    kit::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        // Reserved first so the hover fill lands under the text.
        let bg = ui.painter().add(egui::Shape::Noop);
        let r = head(ui)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(cat.t("ai_checks.check.goto"));
        if r.hovered() {
            *hot = Some(target.elements.to_vec());
            ui.painter().set(
                bg,
                egui::Shape::rect_filled(r.rect.expand(2.0), th.radius("sm"), th.c("bg.hover")),
            );
        }
        if r.clicked() {
            if let Some(el) = target.elements.first() {
                acts.push(Action::SelectEl(el.clone()));
            }
            if let Some(at) = target.at {
                acts.push(Action::Center(at));
            }
        }
        tail(ui, acts);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_still_at_work_keeps_its_tab_without_an_assistant() {
        let ed = Editor::new_in_memory().unwrap();
        let mut app = crate::shell::EditorApp::new(ed, None, "test".into());
        app.welcome_closed = true;
        app.ed.bg = true;
        super::super::with(|st| st.checks.worker_always = true);
        assert!(app.run("data.check"));
        let ctx = crate::layout_contract::font_ctx();
        for _ in 0..3 {
            let size = egui::vec2(1280.0, 800.0);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let _ = ctx.run(input, |c| app.ui(c, None));
        }
        assert!(super::super::with(|st| st.checks_alone && st.tab == 1));
    }

    /// The button that runs the checks is whole on a low screen and at a larger text size, before
    /// the first run and after it, and the lists above it scroll.
    #[test]
    fn the_run_button_stays_under_the_lists() {
        use super::super::tests_modes::{connect, Shell};
        let mut bad = vec![];
        for lang in [Lang::En, Lang::De, Lang::Ar, Lang::Hi] {
            // 1280x720 at 100 and at 150 %
            for (w, h) in [(1280.0, 720.0), (1280.0 / 1.5, 720.0 / 1.5)] {
                let mut s = Shell::new(lang, (w, h));
                connect();
                for ran in [false, true] {
                    if ran {
                        assert!(s.app.run("data.check"));
                    } else {
                        s.app.prefs.ai_panel_open = true;
                        super::super::with(|st| (st.open, st.tab) = (true, 1));
                    }
                    let p = s.settle();
                    assert_eq!(super::super::with(|st| (st.tab, st.checks.ran)), (1, ran));
                    let name = s.app.sh.cat.t(if ran { "ai_checks.check.run_again" } else { "ai.check.run" });
                    let shaped = ddc_ui::rtl::display(&name).into_owned();
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
                    let button = p.controls.iter().find(|c| c.label == name || c.label == shaped);
                    let Some(r) = button.filter(|c| !c.clipped_out).map(|c| c.rect) else {
                        bad.push(format!("{lang:?} {w:.0}x{h:.0} ran {ran}: no button"));
                        continue;
                    };
                    let over = |v: &&egui::Rect| v.x_range().contains(r.center().x) && v.bottom() <= r.top() + 1.0;
                    if !screen.contains_rect(r) || !p.scrolls.iter().filter(over).any(|v| v.height() >= r.height()) {
                        bad.push(format!("{lang:?} {w:.0}x{h:.0} ran {ran}: button {r:?}, lists {:?}", p.scrolls));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn family_rules_are_measured_off_the_ui_thread_with_a_count() {
        let def = "family T\nparam D length type 5mm\nextrude A circle(0, 0, D) z(0, 1mm)\nrule D >= 8mm\n";
        let input = RuleInput { def: def.into(), type_values: vec![], values: vec![] };
        let stamp = Stamp { project: None, revision: 1 };
        let run = FamilyRun::start(stamp, vec![], vec![(7, input)]);
        let got = run.rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        assert_eq!((run.total, run.done.load(Ordering::Relaxed)), (1, 1));
        assert!(got[0].0 == 7 && got[0].2.len() == 1, "{got:?}");
    }

    #[test]
    fn a_structure_with_an_older_load_check_is_named_while_it_stands() {
        let (mut ed, w1, _) = crate::value_src_ui::test_editor();
        assert!(older_checks(&ed.model).is_empty());
        let rec = ddc_model::Recipe {
            id: 0,
            name: "Footbridge".into(),
            script: "bridge{span = 20}".into(),
            params_json: "{}".into(),
            hash: "h".into(),
            version: 2,
        };
        // no part of this one stands in the model
        ed.model.recipe_add(&ddc_model::Recipe { name: "Gone".into(), ..rec.clone() }, &[]).unwrap();
        let part = ddc_model::RecipePart { key: "p".into(), tbl: "wall".into(), el: w1 };
        let id = ed.model.recipe_add(&rec, &[part]).unwrap();
        assert_eq!(older_checks(&ed.model), ["Footbridge"]);
        ed.model.recipe_update(id, "{}", "h", ddc_script::STD_VERSION as i64, &[], &[], &[]).unwrap();
        assert!(older_checks(&ed.model).is_empty());
    }

    #[test]
    fn element_list_reads_as_references() {
        assert_eq!(
            element_list(&[("wall".to_string(), 12), ("door".to_string(), 55)]),
            "wall:12, door:55"
        );
    }

    fn finding(sev: Severity, measure: Option<ddc_model::checks::Measure>) -> Finding {
        Finding {
            rule: "t",
            severity: sev,
            elements: vec![("wall".to_string(), 1)],
            at: None,
            measure,
            msg_key: "ai.check.opening_overlap",
            args: vec![],
            fix: ddc_model::checks::Fix::None,
        }
    }

    fn measured(v: f64, l: f64, unit: &'static str) -> Finding {
        finding(
            Severity::Error,
            Some(ddc_model::checks::Measure::new(v, l, unit)),
        )
    }

    #[test]
    fn length_shows_in_mm_and_in_ft_in() {
        let en = Catalog::new(Lang::En);
        let ru = Catalog::new(Lang::Ru);
        let f = measured(0.25, 0.5, "m");
        let s = message(&en, &f, Units::Metric);
        assert!(s.contains("measured 250\u{a0}mm, limit 500\u{a0}mm"), "{s}");
        let s = message(&ru, &measured(0.2505, 0.5, "m"), Units::Metric);
        assert!(s.contains("250,5\u{a0}\u{43c}\u{43c}"), "{s}");
        assert!(!s.contains("0.2505") && !s.contains("0,251"), "{s}");
        let s = message(
            &en,
            &measured(2.5 * units::FOOT, 3.0 * units::FOOT, "m"),
            Units::Imperial,
        );
        assert!(s.contains("measured 2'-6\", limit 3'-0\""), "{s}");
        assert!(!s.contains("mm"), "{s}");
    }

    /// A clash text numbers its slots: both element ids must reach the receipt.
    #[test]
    fn clash_message_names_both_elements() {
        let f = Finding {
            msg_key: "ai.check.clash",
            args: vec![("a", "wall:7".to_string()), ("b", "duct:9".to_string())],
            ..measured(0.06, 0.0, "m3")
        };
        for lang in [Lang::En, Lang::De, Lang::Ja] {
            let s = message(&Catalog::new(lang), &f, Units::Metric);
            assert!(s.contains("wall:7") && s.contains("duct:9") && !s.contains("{0}") && !s.contains("{1}"), "{s}");
        }
    }


    #[test]
    fn numbered_gaps_are_filled_and_categories_are_named() {
        let mut f = finding(Severity::Error, None);
        f.msg_key = "ai.check.clash";
        f.args = vec![("a", "wall".to_string()), ("b", "mep_run".to_string())];
        for lang in [Lang::En, Lang::Ru] {
            let cat = Catalog::new(lang);
            let s = message(&cat, &f, Units::Metric);
            assert!(!s.contains('{') && !s.contains("mep_run"), "{s}");
            assert!(s.contains(&cat.t("ai.ctx.cat.wall")), "{s}");
        }
    }

    #[test]
    fn clash_sides_are_named_like_the_elements_they_are() {
        let cat = Catalog::new(Lang::De);
        let mut f = finding(Severity::Error, None);
        f.msg_key = "ai.check.clash";
        for side in ["duct", "pipe", "tray", "conduit"] {
            f.args = vec![("a", side.to_string()), ("b", "column".to_string())];
            let s = message(&cat, &f, Units::Metric);
            assert!(s.contains(&cat.t("ai.ctx.cat.mep_run")), "{s}");
            assert!(s.contains(&cat.t("ai.ctx.cat.col")), "{s}");
            assert!(!s.contains(side) && !s.contains("column"), "{s}");
        }
    }

    #[test]
    fn area_volume_and_count_follow_units() {
        let en = Catalog::new(Lang::En);
        let ru = Catalog::new(Lang::Ru);
        let (ad, vd) = units::precision();
        let s = message(&en, &measured(12.5, 10.0, "m2"), Units::Metric);
        assert!(
            s.contains(&format!("{}\u{a0}m\u{b2}", units::fmt_num_en(12.5, ad))),
            "{s}"
        );
        let s = message(&ru, &measured(12.5, 10.0, "m2"), Units::Metric);
        assert!(
            s.contains(&format!(
                "{}\u{a0}\u{43c}\u{b2}",
                units::fmt_num_comma(12.5, ad)
            )),
            "{s}"
        );
        let s = message(&en, &measured(1.0, 2.0, "m3"), Units::Imperial);
        assert!(s.contains("ft\u{b3}") && !s.contains("m\u{b3}"), "{s}");
        assert!(
            s.contains(&units::fmt_num_en(1.0 / 0.3048_f64.powi(3), vd)),
            "{s}"
        );
        let s = message(&en, &measured(3.0, 0.0, "count"), Units::Metric);
        assert!(s.contains("measured 3\u{a0}pcs, limit 0\u{a0}pcs"), "{s}");
        assert_eq!(
            message(&en, &finding(Severity::Info, None), Units::Metric).contains('('),
            false
        );
    }

    #[test]
    fn cap_note_names_shown_and_total() {
        let en = Catalog::new(Lang::En);
        assert_eq!(cap_note(&en, 3, 3), None);
        let s = cap_note(&en, FINDINGS_MAX, 1234).unwrap();
        assert!(s.contains("500") && s.contains("1234"), "{s}");
        let ru = Catalog::new(Lang::Ru);
        let s = cap_note(&ru, FINDINGS_MAX, 1234).unwrap();
        assert!(
            s.contains("500") && s.contains("1234") && !s.contains("ai_checks."),
            "{s}"
        );
    }

    #[test]
    fn keys_exist_in_both_languages() {
        for lang in [Lang::En, Lang::Ru] {
            let cat = Catalog::new(lang);
            for k in [
                "ai_checks.check.measure",
                "ai_checks.check.cap",
                "ai_checks.check.run_again",
                "ai_checks.check.goto",
                "ai_checks.check.never_title",
                "ai_checks.check.never_hint",
                "ai_checks.check.sec.error",
                "ai_checks.check.sec.warning",
                "ai_checks.check.sec.info",
            ] {
                assert_ne!(cat.t_in(lang, k), k, "{k} in {lang:?}");
            }
        }
    }

    /// Renders the tab twice (layout settles on the second pass); returns whether Run was asked.
    fn render(ch: &Checks, lang: Lang) -> (bool, Vec<Action>) {
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = Catalog::new(lang);
        let ctx = ddc_ui::theme::headless_ctx();
        let (mut run, mut acts) = (false, vec![]);
        for _ in 0..2 {
            acts.clear();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut hot = None;
                    run = view(ui, ch, &th, &cat, Units::Metric, &mut acts, &mut hot, true);
                });
            });
        }
        (run, acts)
    }

    fn settle(c: &mut Checks) {
        let t = web_time::Instant::now();
        while c.poll_rules() {
            assert!(t.elapsed().as_secs() < 120, "the check never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_large_model_is_checked_off_the_window_thread_with_the_same_findings() {
        let (mut ed, _, _) = crate::room_watch::tests::square_room();
        let mut here = Checks::default();
        here.run_on(&ed);
        ed.bg = true;
        let mut there = Checks { worker_always: true, ..Checks::default() };
        there.run_on(&ed);
        assert!(there.rules.is_some() && !there.ran, "nothing shown before the worker ends");
        settle(&mut there);
        assert_eq!(there.total, here.total);
        assert_eq!(there.counts(), here.counts());

        // cancel: the earlier result stays
        there.run_on(&ed);
        there.rules = None;
        assert_eq!(there.counts(), here.counts());
    }

    #[test]
    fn every_state_renders_in_both_languages() {
        let mut capped = Checks::default();
        capped.ran = true;
        capped.findings = (0..FINDINGS_MAX).map(|_| measured(0.1, 0.2, "m")).collect();
        capped.total = FINDINGS_MAX + 7;
        let mut mixed = Checks::default();
        mixed.ran = true;
        mixed.total = 3;
        mixed.findings = vec![
            finding(Severity::Info, None),
            measured(1.0, 2.0, "m2"),
            finding(Severity::Warning, None),
        ];
        let clean = Checks {
            ran: true,
            ..Checks::default()
        };
        let failed = Checks {
            ran: true,
            failed: true,
            ..Checks::default()
        };
        for lang in [Lang::En, Lang::Ru] {
            for ch in [&Checks::default(), &clean, &failed, &mixed, &capped] {
                let (run, acts) = render(ch, lang);
                assert!(!run && acts.is_empty(), "{lang:?}: nothing clicked");
            }
        }
    }

    #[test]
    fn an_empty_state_never_shares_the_tab_with_a_cut_section() {
        let mut with = Checks::default();
        with.ran = true;
        with.findings = vec![finding(Severity::Info, None)];
        with.total = 1;
        assert!(shares_with_findings(&with));
        assert!(!shares_with_findings(&Checks::default()), "never run");
        assert!(!shares_with_findings(&Checks { ran: true, ..Checks::default() }), "clean");
        assert!(!shares_with_findings(&Checks { ran: true, failed: true, ..Checks::default() }));
    }

    #[test]
    fn run_fills_total_and_cap() {
        let m = Model::open(":memory:").unwrap();
        let mut c = Checks::default();
        c.run(&m);
        assert!(c.findings.len() <= FINDINGS_MAX && c.total >= c.findings.len());
    }

    #[test]
    fn checks_on_an_empty_model_run_clean() {
        let m = Model::open(":memory:").unwrap();
        let mut c = Checks::default();
        c.run(&m);
        assert!(c.ran && !c.failed);
    }
}
