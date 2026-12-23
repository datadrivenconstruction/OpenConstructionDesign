// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Changed tab of an applied result: what it created, changed and deleted. A click goes to
//! the element. New elements can be unticked and removed together, through the same delete as
//! the Delete key: it names what goes along, asks when that is much, and is one undo step.

use crate::off_why::Why as _;
use super::kit::{self, space, Button};
use super::result_tabs::{self, Count, ResultInfo, BODY_MAX};
use super::{Action, Cx};
use crate::editor::delete::{Extra, Item};
use crate::editor::delete_deps;
use crate::shell::EditorApp;
use ddc_model::{ElKey, OpMark};
use egui::{self, Ui};
use std::collections::HashSet;

/// False keeps the tab off the strip.
pub const READY: bool = true;
/// Room the buttons and notes under the list keep.
const FOOT: f32 = 140.0;
const ROW_H: f32 = 28.0;

#[derive(Default)]
pub struct State {
    mark: Option<OpMark>,
    key: Option<result_tabs::ModelKey>,
    /// New elements the person unticked.
    off: HashSet<ElKey>,
    /// What deleting the unticked ones takes along.
    along: Option<delete_deps::Deps>,
    dirty: bool,
    /// "Back to before this step" was pressed: the whole turn goes back only after a yes.
    asking_back: bool,
}

/// What a button of the tab asks for; runs after the draw.
pub enum Do {
    Tick(ElKey, bool),
    TickAll,
    RemoveUnticked,
    /// Ask before the whole result goes back; a stray click undoes nothing.
    AskBack,
    CancelBack,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Created,
    Changed,
    Deleted,
}

impl Part {
    const fn title(self) -> &'static str {
        match self {
            Part::Created => "ai_result.changed.created",
            Part::Changed => "ai_result.changed.changed",
            Part::Deleted => "ai_result.changed.deleted",
        }
    }
}

enum Row<'a> {
    Head(Part, usize),
    El(Part, &'a ElKey),
}

fn rows(r: &ResultInfo) -> Vec<Row<'_>> {
    let mut out = vec![];
    let parts = [(Part::Created, &r.created), (Part::Changed, &r.changed), (Part::Deleted, &r.deleted)];
    for (p, list) in parts {
        if !list.is_empty() {
            out.push(Row::Head(p, list.len()));
            out.extend(list.iter().map(|k| Row::El(p, k)));
        }
    }
    out
}

/// The unticked elements, in list order, as the delete takes them.
fn unticked(st: &State, r: &ResultInfo) -> Vec<Item> {
    r.created.iter().filter(|k| st.off.contains(*k)).cloned().collect()
}

/// Before the draw: ticks belong to one result, and only to rows that are still in the model.
pub fn sync(st: &mut State, app: &mut EditorApp, r: &ResultInfo, open: bool) {
    if st.mark != Some(r.mark) {
        *st = State { mark: Some(r.mark), ..State::default() };
    }
    if st.key != Some(r.key) {
        st.key = Some(r.key);
        st.dirty = true;
        let there: HashSet<&ElKey> = r.created.iter().collect();
        st.off.retain(|k| there.contains(k));
    }
    if st.dirty && open {
        st.dirty = false;
        let items = unticked(st, r);
        st.along = (!items.is_empty())
            .then(|| delete_deps::collect_exact(&app.ed.model, &items, app.ed.level));
    }
}

pub fn count(_st: &State, r: &ResultInfo) -> Option<Count> {
    Some(Count { n: r.len(), alert: false })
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
    let list = rows(r);
    egui::ScrollArea::vertical()
        .id_salt("ddc.ai.result.changed")
        .max_height(BODY_MAX - FOOT)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_H, list.len(), |ui, range| {
            for i in range {
                let Some(row) = list.get(i) else { continue };
                let w = ui.available_width();
                ui.allocate_ui_with_layout(egui::vec2(w, ROW_H), ddc_ui::i18n::layout_dir(), |ui| {
                    ui.set_min_height(ROW_H);
                    match row {
                        Row::Head(p, n) => {
                            let t = cat.tf(p.title(), &[("n", &n.to_string())]);
                            kit::say(ui, th, &t, ddc_ui::theme::Role::BodyStrong, "text.primary");
                        }
                        Row::El(p, k) => element(ui, cx, st, *p, k, acts, hot),
                    }
                });
            }
        });
    ui.add_space(space::XS);
    foot(ui, cx, st, r, acts, hot);
}

fn element(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    part: Part,
    k: &ElKey,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let name = format!("{} #{}", super::ctx_chips::cat_name(cat, &k.0), k.1);
    if part == Part::Created {
        let mut on = !st.off.contains(k);
        let b = kit::checkbox(ui, th, &mut on, "");
        b.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, name.as_str()));
        if b.on_hover_text(cat.t("ai_result.changed.tick.tip")).changed() {
            acts.push(result(Do::Tick(k.clone(), on)));
        }
    }
    let tip = cat.t(match part {
        Part::Created => "ai_result.changed.row.tip",
        Part::Changed => "ai_result.changed.row_changed.tip",
        Part::Deleted => "ai_result.changed.row_deleted.tip",
    });
    let b = Button::quiet(&name)
        .small()
        .enabled(part != Part::Deleted)
        .tooltip(&tip, "")
        .show(ui, th).why_off("unavailable");
    if part == Part::Deleted {
        return;
    }
    if b.hovered() || b.has_focus() {
        *hot = Some(vec![k.clone()]);
    }
    if b.clicked() {
        acts.push(Action::Result(result_tabs::Do::Goto(vec![k.clone()])));
    }
}

fn result(d: Do) -> Action {
    Action::Result(result_tabs::Do::Changed(d))
}

fn foot(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    r: &ResultInfo,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let n = r.created.iter().filter(|k| st.off.contains(*k)).count();
    if let Some(d) = st.along.as_ref().filter(|_| n > 0) {
        if d.total() > 0 {
            kit::warn_note(ui, th, &cat.tf("ai_result.changed.along", &[("list", &d.list())]));
        }
    }
    kit::row_wrapped(ui, |ui| {
        if !r.created.is_empty() {
            let label = if n > 0 {
                cat.plural("ai_result.changed.remove", n as u64)
            } else {
                cat.t("ai_result.changed.remove_none")
            };
            let tip = cat.t(if n > 0 {
                "ai_result.changed.remove.tip"
            } else {
                "ai_result.changed.remove_none.tip"
            });
            let b = Button::secondary(&label).small().enabled(n > 0).tooltip(&tip, "").show(ui, th).why_off("empty");
            if n > 0 && b.hovered() {
                *hot = Some(unticked(st, r));
            }
            if b.clicked() {
                acts.push(result(Do::RemoveUnticked));
            }
        }
        if n > 0 {
            let tip = cat.t("ai_result.changed.tick_all.tip");
            if Button::quiet(&cat.t("ai_result.changed.tick_all")).small().tooltip(&tip, "").show(ui, th).clicked() {
                acts.push(result(Do::TickAll));
            }
        }
    });
    if st.asking_back && r.on_stack {
        return ask_back(ui, cx, r, acts);
    }
    // on a row of its own: beside the others its label is broken into two lines
    kit::row_wrapped(ui, |ui| {
        let tip = cat.t(if r.on_stack {
            "ai_result.changed.back.tip"
        } else {
            "ai_result.changed.back_off.tip"
        });
        if Button::secondary(&cat.t("ai_result.changed.back"))
            .small()
            .enabled(r.on_stack)
            .tooltip(&tip, "")
            .show(ui, th).why_off("unavailable")
            .clicked()
        {
            acts.push(back_pressed());
        }
    });
}

/// The Back button only asks; the rollback waits for the yes of [`ask_back`].
fn back_pressed() -> Action {
    result(Do::AskBack)
}

/// The in-place question before the whole turn goes back: the yes is the danger button, Keep is
/// quiet, and neither is a key default.
fn ask_back(ui: &mut Ui, cx: &Cx<'_>, r: &ResultInfo, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    kit::warn_note(ui, th, &cat.tf("ai_result.changed.back.ask", &[("n", &r.len().to_string())]));
    kit::row_wrapped(ui, |ui| {
        let yes = cat.t("ai_result.changed.back.yes");
        let tip = cat.t("ai_result.changed.back.tip");
        if Button::danger(&yes).small().tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(result(Do::CancelBack));
            acts.push(Action::RollbackApplied(r.receipt));
        }
        let keep = cat.t("ai_result.changed.back.no");
        let tip = cat.t("ai_result.changed.back.no.tip");
        if Button::quiet(&keep).small().tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(result(Do::CancelBack));
        }
    });
}

pub fn act(st: &mut State, app: &mut EditorApp, r: &ResultInfo, d: Do) {
    match d {
        Do::Tick(k, on) => {
            if on {
                st.off.remove(&k);
            } else if r.created.contains(&k) {
                st.off.insert(k);
            }
            st.dirty = true;
        }
        Do::TickAll => {
            st.off.clear();
            st.dirty = true;
        }
        Do::AskBack => st.asking_back = r.on_stack,
        Do::CancelBack => st.asking_back = false,
        Do::RemoveUnticked => {
            let items = unticked(st, r);
            if items.is_empty() {
                return;
            }
            // only these: not what was selected, not a picked solid or terrain point
            crate::solid_tools::select(None);
            app.ed.topo.picked.clear();
            app.ed.selection =
                items.iter().filter_map(|(t, id)| crate::clip_tools::sel_of(t, *id)).collect();
            app.ed.delete_with(Extra { items, ..Extra::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::result_tabs::{act as press, tests as t, Do as Tab, ModelKey, State as Tabs, TabId};
    use super::super::{receipt::Receipt, Entry};
    use super::*;
    use crate::editor::OpFn;
    use ddc_model::{Edit, Model, OpeningSpec};
    use std::sync::Arc;

    fn open(a: &mut EditorApp, st: &mut Tabs, log: &[Entry]) {
        press(st, a, Tab::Toggle(TabId::Changed));
        t::look(st, log, a);
    }

    fn tick(a: &mut EditorApp, st: &mut Tabs, log: &[Entry], id: i64, on: bool) {
        press(st, a, Tab::Changed(Do::Tick(t::key(id), on)));
        t::look(st, log, a);
    }

    fn steps(a: &EditorApp) -> usize {
        a.ed.undo_entries().1.len()
    }

    #[test]
    fn unticked_elements_go_in_one_step_and_come_back_with_one_undo() {
        let mut a = t::app();
        let ids = t::draw(&mut a, &[0.0, 20.0, 40.0]);
        let log = vec![Entry::Applied(t::receipt(&a, &ids))];
        let mut st = Tabs::default();
        t::look(&mut st, &log, &mut a);
        open(&mut a, &mut st, &log);
        tick(&mut a, &mut st, &log, ids[0], false);
        tick(&mut a, &mut st, &log, ids[2], false);
        // what is selected by hand is none of its business
        a.ed.selection = vec![crate::editor::Sel::Wall(ids[1])];
        let n = steps(&a);
        press(&mut st, &mut a, Tab::Changed(Do::RemoveUnticked));
        assert_eq!(t::wall_ids(&a), vec![ids[1]]);
        assert_eq!(steps(&a), n + 1);
        t::look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created, vec![t::key(ids[1])]);
        assert!(st.changed.off.is_empty(), "a removed row has no tick");
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created.len(), 3);
        assert!(st.changed.off.is_empty(), "they come back ticked");
    }

    #[test]
    fn what_goes_along_is_said_before_and_much_of_it_is_asked() {
        let mut a = t::app();
        let ids = t::draw(&mut a, &[0.0, 20.0]);
        let log = vec![Entry::Applied(t::receipt(&a, &ids))];
        let mut st = Tabs::default();
        t::look(&mut st, &log, &mut a);
        open(&mut a, &mut st, &log);
        let host = ids[0];
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
            for along in [0.4, 1.0, 1.6, 2.2, 2.8, 3.4] {
                let o = OpeningSpec { along, width: 0.4, sill: 1.0, height: 1.0, kind: "window".into() };
                m.add_opening(host, &o)?;
            }
            Ok(())
        })))
        .unwrap();
        t::look(&mut st, &log, &mut a);
        tick(&mut a, &mut st, &log, ids[1], false);
        assert_eq!(st.changed.along.as_ref().unwrap().total(), 0);
        tick(&mut a, &mut st, &log, host, false);
        let along = st.changed.along.clone().unwrap();
        assert_eq!(along.total(), 6, "six windows stand in the wall");
        let r = st.info().unwrap().clone();
        let (_, texts) = t::drawn(&a, ddc_ui::Lang::En, 320.0, |ui, cx, acts, hot| {
            show(ui, cx, &st.changed, &r, acts, hot);
        });
        assert!(texts.iter().any(|x| x.starts_with("Also removed")), "{texts:?}");
        let walls = t::wall_ids(&a);
        press(&mut st, &mut a, Tab::Changed(Do::RemoveUnticked));
        assert_eq!(t::wall_ids(&a), walls, "nothing goes before the answer");
        assert!(a.ed.pending_delete.is_some());
    }

    #[test]
    fn undo_redo_a_manual_edit_and_reopening_keep_the_list_true() {
        let mut a = t::app();
        let old = t::draw(&mut a, &[100.0, 120.0]);
        let (raise, gone) = (old[0], old[1]);
        let (fresh, taller) = (t::spec(&a, 0.0), ddc_model::WallSpec { height: 3.4, ..t::spec(&a, 100.0) });
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
            m.add_wall(&fresh)?;
            m.apply_edits(&[Edit::Wall { id: raise, spec: taller.clone(), bulge: 0.0 }])?;
            m.delete_items("wall_x", &[("wall", gone)])
        })))
        .unwrap();
        let new = *t::wall_ids(&a).iter().find(|i| **i != raise).unwrap();
        let r = Receipt { ids: vec![t::key(new), t::key(raise)], ..t::receipt(&a, &[new, raise, gone]) };
        let log = vec![Entry::Applied(r)];
        let mut st = Tabs::default();
        t::look(&mut st, &log, &mut a);
        open(&mut a, &mut st, &log);
        let lists = |st: &Tabs| st.info().map(|r| (r.created.clone(), r.changed.clone(), r.deleted.clone()));
        // the new wall may take the freed number only after the delete, so all three differ
        let full = Some((vec![t::key(new)], vec![t::key(raise)], vec![t::key(gone)]));
        assert_eq!(lists(&st), full);
        assert_eq!(count(&st.changed, st.info().unwrap()), Some(Count { n: 3, alert: false }));
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert_eq!(lists(&st), None);
        a.ed.redo();
        t::look(&mut st, &log, &mut a);
        assert_eq!(lists(&st), full);
        assert_eq!(st.changed.key, Some(ModelKey::of(&a.ed)));
        t::delete(&mut a, raise);
        t::look(&mut st, &log, &mut a);
        assert_eq!(lists(&st), Some((vec![t::key(new)], vec![], vec![t::key(gone)])));
        let saved = Receipt { undone: false, ..t::receipt(&a, &[]) };
        let mark = st.info().unwrap().mark;
        let saved = Receipt {
            op_seq: mark.seq,
            stamp: mark.stamp,
            n: 3,
            cats: vec![("wall".to_string(), 3)],
            ids: vec![t::key(new), t::key(raise)],
            ..saved
        };
        let p = std::env::temp_dir().join(format!("ddc-changed-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&p);
        a.ed.model.snapshot_to(&p).unwrap();
        a.ed.replace_model(Model::open(&p.to_string_lossy()).unwrap()).unwrap();
        t::look(&mut st, &[Entry::Applied(saved)], &mut a);
        assert_eq!(lists(&st), Some((vec![t::key(new)], vec![], vec![t::key(gone)])));
        assert!(st.changed.off.is_empty());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn ticks_belong_to_one_result() {
        let (mut a, mut st, mut log, ids) = t::applied();
        open(&mut a, &mut st, &log);
        tick(&mut a, &mut st, &log, ids[0], false);
        assert_eq!(st.changed.off.len(), 1);
        let next = t::draw(&mut a, &[60.0]);
        log.push(Entry::Applied(t::receipt(&a, &next)));
        t::look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created, vec![t::key(next[0])]);
        assert!(st.changed.off.is_empty());
        tick(&mut a, &mut st, &log, ids[1], false);
        assert!(st.changed.off.is_empty(), "another result's element takes no tick");
    }

    #[test]
    fn back_takes_the_result_off_through_the_usual_undo() {
        let (mut a, mut st, log, ids) = t::applied();
        open(&mut a, &mut st, &log);
        let r = st.info().unwrap().clone();
        let back = |r: &ResultInfo| {
            let (seen, _) = t::drawn(&a, ddc_ui::Lang::En, 320.0, |ui, cx, acts, hot| {
                show(ui, cx, &st.changed, r, acts, hot);
            });
            seen.iter().find(|s| s.label == "Back to before this step").map(|s| s.enabled)
        };
        assert_eq!(back(&r), Some(true));
        assert_eq!(back(&ResultInfo { on_stack: false, ..r.clone() }), Some(false));
        a.ed.undo();
        t::look(&mut st, &log, &mut a);
        assert!(t::wall_ids(&a).iter().all(|i| !ids.contains(i)) && st.info().is_none());
    }

    /// #67: one stray click on Back never rolls the turn back: it asks in place, Keep leaves
    /// everything as it was, and the question fits the narrowest card in every language.
    #[test]
    fn back_asks_before_the_whole_turn_goes_back() {
        let (mut a, mut st, log, ids) = t::applied();
        open(&mut a, &mut st, &log);
        assert!(matches!(back_pressed(), Action::Result(Tab::Changed(Do::AskBack))), "Back only asks");
        let labels = |st: &Tabs, a: &EditorApp, lang: ddc_ui::Lang, w: f32| {
            let r = st.info().unwrap().clone();
            let (seen, texts) = t::drawn(a, lang, w, |ui, cx, acts, hot| {
                show(ui, cx, &st.changed, &r, acts, hot);
            });
            assert!(seen.iter().all(|s| s.right <= w + 0.5), "{lang:?} {w}: {seen:?}");
            (seen.into_iter().map(|s| s.label).collect::<Vec<_>>(), texts)
        };
        let en = ddc_ui::Lang::En;
        assert!(labels(&st, &a, en, 320.0).0.contains(&"Back to before this step".to_string()));
        press(&mut st, &mut a, Tab::Changed(Do::AskBack));
        assert!(st.changed.asking_back);
        let walls = t::wall_ids(&a);
        assert!(ids.iter().all(|i| walls.contains(i)), "asking changes nothing");
        for lang in t::LANGS {
            let cat = ddc_ui::Catalog::new(lang);
            let (yes, no) = (cat.t("ai_result.changed.back.yes"), cat.t("ai_result.changed.back.no"));
            let (seen, texts) = labels(&st, &a, lang, 320.0);
            assert!(seen.contains(&yes) && seen.contains(&no), "{lang:?}: {seen:?}");
            assert!(!seen.contains(&cat.t("ai_result.changed.back")), "{lang:?}: the question replaces Back");
            let n = st.info().unwrap().len().to_string();
            let ask = cat.tf("ai_result.changed.back.ask", &[("n", &n)]);
            assert!(!ask.contains("ai_result") && ask.contains(&n), "{lang:?}: {ask}");
            assert!(texts.iter().any(|x| x.contains(&n)), "{lang:?}: {texts:?}");
        }
        press(&mut st, &mut a, Tab::Changed(Do::CancelBack));
        assert!(!st.changed.asking_back);
        assert!(labels(&st, &a, en, 320.0).0.contains(&"Back to before this step".to_string()));
        assert_eq!(t::wall_ids(&a), walls, "Keep leaves the result");
        // a result that can no longer go back from here never asks
        let mut off = Tabs::default();
        let r = ResultInfo { on_stack: false, ..st.info().unwrap().clone() };
        act(&mut off.changed, &mut a, &r, Do::AskBack);
        assert!(!off.changed.asking_back);
    }

    #[test]
    fn buttons_fit_the_narrowest_card_in_every_language() {
        let (mut a, mut st, log, ids) = t::applied();
        open(&mut a, &mut st, &log);
        tick(&mut a, &mut st, &log, ids[0], false);
        let r = st.info().unwrap();
        for lang in t::LANGS {
            for w in [320.0f32, 376.0] {
                let (seen, _) = t::drawn(&a, lang, w, |ui, cx, acts, hot| {
                    show(ui, cx, &st.changed, r, acts, hot);
                });
                // two rows, remove, tick all, back
                assert!(seen.len() >= 5, "{lang:?}: {seen:?}");
                assert!(seen.iter().all(|s| s.right <= w + 0.5), "{lang:?} {w}: {seen:?}");
                assert!(seen.iter().all(|s| s.enabled), "{lang:?}: {seen:?}");
            }
        }
    }

    #[test]
    fn ten_thousand_elements_draw_only_what_is_seen() {
        let (a, st, _, _) = t::applied();
        let mut r = st.info().unwrap().clone();
        r.created = (1..=10_000).map(t::key).collect();
        let (seen, _) = t::drawn(&a, ddc_ui::Lang::En, 320.0, |ui, cx, acts, hot| {
            show(ui, cx, &st.changed, &r, acts, hot);
        });
        assert!(seen.len() < 40, "{}", seen.len());
        assert_eq!(count(&st.changed, &r).unwrap().n, 10_000);
    }
}
