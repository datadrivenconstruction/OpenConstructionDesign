// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Checks tab of an applied result: what the model's rules find on its elements now and did
//! not find, or found less badly, just before it. The earlier state comes from a trial run.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use super::checks::{element_list, message, tone_of};
use super::kit::{self, space, Button, Tone};
use super::result_tabs::{self, Count, ModelKey, ResultInfo, AUTO_MAX, BODY_MAX};
use super::{Action, Cx};
use crate::shell::EditorApp;
use ddc_model::checks::{family_rules_touched, run_all, CheckScope, Finding, Fix, AFTER_CHANGE_BUDGET};
use ddc_model::{ElKey, OpMark};
use ddc_ui::notify::Level;
use ddc_ui::theme::Role;
use egui::{self, Ui};
use std::collections::HashSet;

/// False keeps the tab off the strip.
pub const READY: bool = true;
/// Findings listed; errors come first.
const LISTED: usize = 60;
/// Room the notes and the button under the list keep.
const FOOT: f32 = 96.0;
/// A run shorter than this follows every edit while the tab is open.
const FAST: std::time::Duration = std::time::Duration::from_millis(150);

/// One finding the result brought.
#[derive(Clone, Debug)]
struct Hit {
    f: Finding,
    /// It was there before and got worse.
    worse: bool,
}

#[derive(Default)]
pub struct State {
    /// What the list was made from.
    ran: Option<(OpMark, ModelKey)>,
    /// What was looked at last, checked or not.
    seen: Option<(OpMark, ModelKey)>,
    hits: Vec<Hit>,
    /// Findings the rules counted but left out: each rule keeps only so many.
    over: usize,
    failed: bool,
    /// Findings on the changed elements just before the result, kept while the step stands.
    before: Option<(OpMark, Vec<Finding>)>,
    /// The step checked last and how long that took.
    checked: Option<OpMark>,
    took: std::time::Duration,
    again: bool,
}

/// What a button of the tab asks for; runs after the draw.
pub enum Do {
    Run,
    Fix(usize),
}

/// Before the draw: a list made from another model goes; a quick check follows by itself.
pub fn sync(st: &mut State, app: &mut EditorApp, r: &ResultInfo, open: bool) {
    let now = (r.mark, r.key);
    if st.ran == Some(now) && !st.again {
        return;
    }
    let first = st.checked != Some(r.mark);
    st.hits.clear();
    st.failed = false;
    st.ran = None;
    if st.seen == Some(now) && !st.again && !(open && first) {
        return;
    }
    let small = || {
        app.ed
            .model
            .rows_count(&crate::ai::rows::ELEMENT_TABLES)
            .is_ok_and(|n| n <= AUTO_MAX)
    };
    // a big model is checked when the tab opens or a person asks, never while they edit
    let go = st.again || small() || (open && (first || st.took < FAST));
    st.seen = Some(now);
    if go {
        st.again = false;
        run(st, app, r);
    }
}

fn run(st: &mut State, app: &mut EditorApp, r: &ResultInfo) {
    let start = web_time::Instant::now();
    let m = &mut app.ed.model;
    // the registry's rules, and the family rules of the result within their budget
    let with_family = |m: &ddc_model::Model, mut found: Vec<Finding>, els: &[ElKey]| {
        found.extend(family_rules_touched(m, els, AFTER_CHANGE_BUDGET)?);
        Ok::<_, ddc_model::Error>(found)
    };
    let live = r.live();
    let found = run_all(m, None, &CheckScope::Elements(live.clone()), usize::MAX).and_then(|f| with_family(m, f, &live));
    if st.before.as_ref().is_none_or(|b| b.0 != r.mark) {
        let scope = CheckScope::Elements(r.changed.clone());
        st.before = if r.changed.is_empty() {
            Some((r.mark, vec![]))
        } else {
            m.trial(|m| {
                m.rollback_to(r.mark.seq - 1)?;
                let f = run_all(m, None, &scope, usize::MAX)?;
                with_family(m, f, &r.changed)
            })
            .ok()
            .map(|f| (r.mark, f))
        };
    }
    st.ran = Some((r.mark, r.key));
    match (found, &st.before) {
        (Ok(now), Some((_, before))) => {
            st.over = left_out(&now);
            st.hits = brought(now, before, r);
        }
        _ => st.failed = true,
    }
    st.checked = Some(r.mark);
    st.took = start.elapsed();
}

/// A rule that hit its limit ends with one summary line that names no element.
fn left_out(now: &[Finding]) -> usize {
    now.iter()
        .filter(|f| f.msg_key == "ai.check.more")
        .filter_map(|f| f.args.first()?.1.parse::<usize>().ok())
        .sum()
}

/// The findings on elements of the result that are new or worse than before it.
fn brought(now: Vec<Finding>, before: &[Finding], r: &ResultInfo) -> Vec<Hit> {
    let mine: HashSet<&ElKey> = r.created.iter().chain(&r.changed).collect();
    now.into_iter()
        .filter(|f| f.elements.iter().any(|k| mine.contains(k)))
        .filter_map(|f| {
            let was: Vec<&Finding> = before.iter().filter(|b| same(b, &f)).collect();
            if was.is_empty() {
                return Some(Hit { f, worse: false });
            }
            let worse = was.iter().all(|b| worse(&f, b));
            worse.then_some(Hit { f, worse })
        })
        .collect()
}

/// The same thing found on the same elements. A measured value may be part of the text, so
/// measured findings are told apart by rule, message and elements only.
fn same(a: &Finding, b: &Finding) -> bool {
    let els = |f: &Finding| {
        let mut v = f.elements.clone();
        v.sort();
        v
    };
    a.rule == b.rule
        && a.msg_key == b.msg_key
        && els(a) == els(b)
        && (a.measure.is_some() && b.measure.is_some() || a.key() == b.key())
}

fn worse(now: &Finding, was: &Finding) -> bool {
    if now.severity != was.severity {
        return now.severity < was.severity;
    }
    match (now.measure, was.measure) {
        (Some(n), Some(w)) => {
            let miss = |v: f64, limit: f64| (v - limit).abs();
            miss(n.value, n.limit) > miss(w.value, w.limit) + 1e-6
        }
        _ => false,
    }
}

/// No number before a run: an unchecked result is not a clean one.
pub fn count(st: &State, r: &ResultInfo) -> Option<Count> {
    (st.ran == Some((r.mark, r.key)) && !st.failed).then_some(Count { n: st.hits.len() + st.over, alert: true })
}

pub fn show(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    r: &ResultInfo,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let busy = crate::ai::session::with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()));
    let ran = st.ran == Some((r.mark, r.key));
    if st.failed && ran {
        kit::error_note(ui, th, &cat.t("ai.check.failed"));
    } else if !ran {
        kit::caption(ui, th, &cat.t("ai_result.checks.idle"));
    } else if st.hits.is_empty() && st.over == 0 {
        kit::say(ui, th, &cat.t("ai_result.checks.clean"), Role::Body, "text.primary");
    } else {
        let title = cat.plural("ai_result.checks.title", (st.hits.len() + st.over) as u64);
        kit::say(ui, th, &title, Role::BodyStrong, "text.primary");
        egui::ScrollArea::vertical()
            .id_salt("ddc.ai.result.checks")
            .max_height(BODY_MAX - FOOT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, h) in st.hits.iter().take(LISTED).enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    hit(ui, cx, i, h, busy, acts, hot);
                }
                let rest = st.hits.len().saturating_sub(LISTED) + st.over;
                if rest > 0 {
                    kit::caption(ui, th, &cat.plural("ai_result.checks.more", rest as u64));
                }
            });
    }
    ui.add_space(space::XS);
    kit::caption(ui, th, &cat.t("ai_result.checks.note"));
    if !ran || st.failed {
        let tip = cat.t("ai_result.checks.run.tip");
        if Button::secondary(&cat.t("ai_result.checks.run")).small().tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(result(Do::Run));
        }
    }
}

fn result(d: Do) -> Action {
    Action::Result(result_tabs::Do::Checks(d))
}

fn fix_tip(f: &Fix) -> Option<&'static str> {
    match f {
        Fix::Edits(e) if e.is_empty() => None,
        Fix::Edits(_) => Some("ai.fix.edit"),
        Fix::Clash(_) => Some("ai.fix.clash"),
        Fix::Delete(k) if k.is_empty() => None,
        Fix::Delete(_) => Some("ai.fix.delete"),
        Fix::None => None,
    }
}

fn hit(
    ui: &mut Ui,
    cx: &Cx<'_>,
    i: usize,
    h: &Hit,
    busy: bool,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat, f) = (cx.th, cx.cat, &h.f);
    let (tone, name) = tone_of(f.severity);
    let text = message(cat, f, crate::units::active_units());
    let shown = ui.scope(|ui| {
        kit::row_wrapped(ui, |ui| {
            kit::badge(ui, th, &cat.t(name), tone);
            let kind = if h.worse { "ai_result.checks.worse" } else { "ai_result.checks.new" };
            kit::badge(ui, th, &cat.t(kind), Tone::Neutral);
        });
        kit::say(ui, th, &text, Role::Label, "text.primary");
        kit::row_wrapped(ui, |ui| {
            let tip = cat.t("ai_result.checks.show.tip");
            if Button::secondary(&cat.t("ai_result.checks.show")).small().tooltip(&tip, "").show(ui, th).clicked() {
                acts.push(Action::Result(result_tabs::Do::Goto(f.elements.clone())));
            }
            if let Some(what) = fix_tip(&f.fix) {
                let tip = format!("{}. {}", cat.t(what), cat.t("ai_result.checks.fix.tip"));
                if Button::secondary(&cat.t("ai_result.checks.fix")).small().tooltip(&tip, "").show(ui, th).clicked() {
                    acts.push(result(Do::Fix(i)));
                }
            }
            let tip = cat.t(if busy { "ai_result.checks.ask_busy.tip" } else { "ai_result.checks.ask.tip" });
            if Button::quiet(&cat.t("ai_result.checks.ask"))
                .small()
                .enabled(!busy)
                .tooltip(&tip, "")
                .show(ui, th).why_off("busy")
                .clicked()
            {
                let els = element_list(&f.elements);
                acts.push(Action::AskFix(cat.tf("ai.check.fix_prompt", &[("what", &text), ("els", &els)])));
            }
        });
    });
    if ui.rect_contains_pointer(shown.response.rect) {
        *hot = Some(f.elements.clone());
    }
}

pub fn act(st: &mut State, app: &mut EditorApp, r: &ResultInfo, d: Do) {
    match d {
        Do::Run => st.again = true,
        Do::Fix(i) => {
            if st.ran != Some((r.mark, r.key)) {
                return;
            }
            let Some(h) = st.hits.get(i) else { return };
            let (level, text) = match crate::ai::fix::fix_now(&mut app.ed, &h.f) {
                Ok(()) => (Level::Success, crate::tr("ai_result.checks.fixed", &[])),
                Err(e) => (Level::Warning, crate::tr("ai_result.checks.not_fixed", &[("e", &e.in_words())])),
            };
            app.sh.toasts.push(level, text, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::result_tabs::{act as press, tests as t, Do as Tab, State as Tabs, TabId};
    use super::super::{receipt::Receipt, Entry};
    use super::*;
    use ddc_model::checks::{Measure, Severity};
    use ddc_model::Model;

    fn dups(st: &Tabs) -> usize {
        st.checks.hits.iter().filter(|h| h.f.msg_key == "ai.check.wall_overlap").count()
    }

    /// A result of two walls in one place, after a file that has such a pair already.
    fn doubled() -> (EditorApp, Tabs, Vec<Entry>, Vec<i64>) {
        let mut a = t::app();
        t::draw(&mut a, &[200.0, 200.0]);
        let ids = t::draw(&mut a, &[0.0, 0.0]);
        let log = vec![Entry::Applied(t::receipt(&a, &ids))];
        let mut st = Tabs::default();
        t::look(&mut st, &log, &mut a);
        (a, st, log, ids)
    }

    fn fix_of_dup(st: &Tabs) -> usize {
        st.checks.hits.iter().position(|h| h.f.msg_key == "ai.check.wall_overlap").unwrap()
    }

    #[test]
    fn only_what_the_result_brought_is_listed() {
        let (_, st, _, ids) = doubled();
        assert_eq!(dups(&st), 1, "the pair that was there before is not the result's");
        let h = &st.checks.hits[fix_of_dup(&st)];
        assert!(!h.worse);
        assert!(h.f.elements.iter().all(|k| ids.contains(&k.1)));
        let r = st.info().unwrap();
        assert_eq!(count(&st.checks, r), Some(Count { n: st.checks.hits.len(), alert: true }));
        assert_eq!(count(&State::default(), r), None, "no number before a run");
    }

    #[test]
    fn a_fix_is_one_step_and_the_list_follows_it_and_its_undo() {
        let (mut a, mut st, log, ids) = doubled();
        let (steps, walls) = (a.ed.undo_entries().1.len(), t::wall_ids(&a).len());
        let i = fix_of_dup(&st);
        press(&mut st, &mut a, Tab::Checks(Do::Fix(i)));
        assert_eq!(a.ed.undo_entries().1.len(), steps + 1);
        assert_eq!(t::wall_ids(&a).len(), walls - 1);
        t::look(&mut st, &log, &mut a);
        assert_eq!(dups(&st), 0);
        assert_eq!(st.info().unwrap().created, vec![t::key(ids[0])]);
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert_eq!(dups(&st), 1, "the undo brought the double back");
    }

    #[test]
    fn a_click_on_a_list_from_before_an_edit_does_nothing() {
        let (mut a, mut st, _, _) = doubled();
        let i = fix_of_dup(&st);
        t::draw(&mut a, &[60.0]);
        let walls = t::wall_ids(&a);
        press(&mut st, &mut a, Tab::Checks(Do::Fix(i)));
        assert_eq!(t::wall_ids(&a), walls);
    }

    #[test]
    fn undo_redo_a_manual_edit_and_reopening_never_show_an_old_list() {
        let (mut a, mut st, log, ids) = doubled();
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert!(st.info().is_none());
        a.ed.redo();
        t::look(&mut st, &log, &mut a);
        let r = st.info().unwrap();
        assert_eq!(st.checks.ran, Some((r.mark, r.key)), "made again from the redone model");
        assert_eq!(dups(&st), 1);
        t::delete(&mut a, ids[1]);
        t::look(&mut st, &log, &mut a);
        assert_eq!(dups(&st), 0, "deleted by hand");
        let p = std::env::temp_dir().join(format!("ddc-checks-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&p);
        a.ed.model.snapshot_to(&p).unwrap();
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert_eq!(dups(&st), 1);
        // the redone step has a stamp of its own: the file's receipt carries it
        let saved = Receipt { stamp: st.info().unwrap().mark.stamp, ..t::receipt(&a, &ids) };
        a.ed.replace_model(Model::open(&p.to_string_lossy()).unwrap()).unwrap();
        t::look(&mut st, &[Entry::Applied(saved)], &mut a);
        assert!(st.info().is_some());
        assert_eq!(dups(&st), 0, "the file has one of the two walls");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_big_model_is_not_checked_while_a_person_edits_it() {
        let (mut a, mut st, log, _) = doubled();
        let r = st.info().unwrap().clone();
        let now = (r.mark, r.key);
        st.checks = State { checked: Some(r.mark), seen: Some(now), took: FAST, ..State::default() };
        sync(&mut st.checks, &mut a, &r, true);
        assert!(st.checks.ran.is_none() && count(&st.checks, &r).is_none(), "asks before it runs");
        press(&mut st, &mut a, Tab::Checks(Do::Run));
        t::look(&mut st, &log, &mut a);
        assert_eq!(dups(&st), 1);
    }

    fn finding(severity: Severity, value: f64, els: &[i64]) -> Finding {
        Finding {
            rule: "x",
            severity,
            elements: els.iter().map(|i| t::key(*i)).collect(),
            at: None,
            measure: Some(Measure::new(value, 0.9, "m")),
            msg_key: "x.msg",
            args: vec![("v", value.to_string())],
            fix: Fix::None,
        }
    }

    #[test]
    fn a_finding_from_before_counts_only_when_it_got_worse() {
        let (_, st, _, ids) = doubled();
        let r = st.info().unwrap();
        let w = [ids[0], ids[1]];
        let hits = |now: Finding, was: Finding| brought(vec![now], &[was], r);
        let was = finding(Severity::Warning, 0.8, &w);
        assert!(hits(was.clone(), was.clone()).is_empty());
        assert!(hits(finding(Severity::Warning, 0.85, &w), was.clone()).is_empty(), "better");
        let worse = hits(finding(Severity::Warning, 0.7, &[ids[1], ids[0]]), was.clone());
        assert!(worse.len() == 1 && worse[0].worse);
        let error = hits(finding(Severity::Error, 0.8, &w), was.clone());
        assert!(error.len() == 1 && error[0].worse);
        let other = hits(finding(Severity::Warning, 0.8, &w[..1]), was.clone());
        assert!(other.len() == 1 && !other[0].worse, "other elements: another finding");
        assert!(hits(finding(Severity::Warning, 0.1, &[9999]), was).is_empty(), "not of the result");
    }

    #[test]
    fn the_buttons_fit_the_narrowest_card_and_say_what_they_are_for() {
        let (a, st, _, _) = doubled();
        let r = st.info().unwrap();
        for lang in t::LANGS {
            for w in [320.0f32, 376.0] {
                let (seen, texts) = t::drawn(&a, lang, w, |ui, cx, acts, hot| {
                    show(ui, cx, &st.checks, r, acts, hot);
                });
                let cat = ddc_ui::Catalog::new(lang);
                let b = |k: &str| seen.iter().find(|s| s.label == cat.t(k));
                assert!(b("ai_result.checks.fix").is_some_and(|b| b.enabled), "{lang:?}");
                assert!(b("ai_result.checks.show").is_some(), "{lang:?}");
                assert!(b("ai_result.checks.ask").is_some(), "{lang:?}");
                assert!(seen.iter().all(|s| s.right <= w + 0.5), "{lang:?} {w}: {seen:?}");
                let note = ddc_ui::rtl::display(&cat.t("ai_result.checks.note")).into_owned();
                assert!(
                    texts.iter().any(|x| x.replace('\n', " ") == note) || lang == ddc_ui::Lang::Ar,
                    "{lang:?} {w}: {texts:?}"
                );
            }
        }
    }

    #[test]
    fn findings_a_rule_left_out_are_in_the_number() {
        let (_, mut st, _, _) = doubled();
        let mut more = finding(Severity::Info, 0.0, &[]);
        more.msg_key = "ai.check.more";
        more.args = vec![("count", "7".to_string())];
        st.checks.over = left_out(&[more.clone(), finding(Severity::Error, 1.0, &[1]), more]);
        assert_eq!(st.checks.over, 14);
        let n = count(&st.checks, st.info().unwrap()).unwrap().n;
        assert_eq!(n, st.checks.hits.len() + 14);
    }

    #[test]
    fn a_closed_tab_has_a_number_an_open_one_the_list() {
        let (mut a, mut st, log, _) = doubled();
        assert_eq!(st.open(), None);
        let n = count(&st.checks, st.info().unwrap()).unwrap().n;
        press(&mut st, &mut a, Tab::Toggle(TabId::Checks));
        t::look(&mut st, &log, &mut a);
        assert_eq!(count(&st.checks, st.info().unwrap()).unwrap().n, n);
    }
}
