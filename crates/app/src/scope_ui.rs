// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work wanted: the section in the properties of the selected element, and the window with every
//! work text of the project. Every edit is one Ctrl+Z step. No prices here.

use crate::editor::{Editor, OpFn, Sel};
use crate::phase_ui::{kind_name, sel_ref};
use crate::project_ui::drafts::Held;
use crate::ui_kit as kit;
use ddc_model::scope::{
    Effective, Fact, FactSource, FactSpec, Found, Intent, IntentSpec, Moment, Subject, GROUP, MEASURE, PLACE, PROJECT,
    ZONE,
};
use ddc_model::Model;
use ddc_ui::theme::{control, space, Role};
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table, TextField};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

/// Rows of the list that show before it scrolls.
const LIST_ROWS: f32 = 10.0;

#[derive(Default)]
struct PropState {
    text: String,
    level: usize,
    fact: String,
    value: String,
    unit: String,
    moment: usize,
    /// Set while the value comes from a saved measurement.
    drawn: bool,
    msg: Option<String>,
    of: Option<Subject>,
}

impl PropState {
    fn fact_typed(&self) -> bool {
        [&self.fact, &self.value, &self.unit].iter().any(|t| !t.trim().is_empty())
    }

    fn typed(&self) -> bool {
        self.fact_typed() || !self.text.trim().is_empty()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    NoIntent,
    Conflict,
}

#[derive(Default)]
struct WinState {
    open: bool,
    filter: Filter,
    sel: Option<i64>,
    /// The text field of the selected work: its id and the text being edited.
    edit: Option<(i64, String)>,
    /// Changed texts of works left for another one.
    held: Held<i64, String>,
    msg: Option<String>,
}

thread_local! {
    static PROP: RefCell<PropState> = RefCell::new(PropState::default());
    static WIN: RefCell<WinState> = RefCell::new(WinState::default());
    /// What was typed for elements left for another one.
    static LEFT: RefCell<Held<Subject, PropState>> = RefCell::new(Held::default());
}

/// The form of `s`; a filled one of another element waits until that is selected again.
fn turn_props(st: PropState, s: &Subject) -> PropState {
    if st.of.as_ref() == Some(s) {
        return st;
    }
    LEFT.with(|l| {
        let mut l = l.borrow_mut();
        if let Some(of) = st.of.clone().filter(|_| st.typed()) {
            l.put(of, st);
        }
        l.take(s).unwrap_or_else(|| PropState { of: Some(s.clone()), ..Default::default() })
    })
}

fn text_changed(m: &Model, id: i64, text: &str) -> bool {
    m.intent(id).is_ok_and(|i| i.text != text.trim())
}

/// Shows work `next` in the text field; a changed text left behind waits until it is picked again.
fn turn_edit(m: &Model, st: &mut WinState, next: Option<(i64, String)>) {
    if let Some((id, text)) = st.edit.take().filter(|(id, t)| text_changed(m, *id, t)) {
        st.held.put(id, text);
    }
    st.edit = next.map(|(id, stored)| (id, st.held.take(&id).unwrap_or(stored)));
}

/// Texts and facts typed in the section and the window, not in the project.
pub(crate) fn draft_count(m: &Model) -> usize {
    let props = PROP.with(|p| usize::from(p.borrow().typed())) + LEFT.with(|l| l.borrow().iter().count());
    WIN.with(|w| {
        let w = w.borrow();
        props + w.edit.iter().chain(w.held.iter()).filter(|(id, t)| text_changed(m, *id, t)).count()
    })
}

pub(crate) fn discard_drafts() {
    PROP.with(|p| *p.borrow_mut() = PropState::default());
    LEFT.with(|l| l.borrow_mut().clear());
    WIN.with(|w| {
        let mut w = w.borrow_mut();
        (w.edit, w.sel) = (None, None);
        w.held.clear();
    });
}

#[cfg(test)]
pub(crate) fn seed_draft_for_test(kind: &str, id: i64) {
    let st = PropState { text: "Repaint".into(), of: Some(Subject::new(kind, id)), ..Default::default() };
    PROP.with(|p| *p.borrow_mut() = st);
}

/// Stores what is typed; false when something is refused: it is shown with the reason.
pub(crate) fn save_drafts(ed: &mut Editor) -> bool {
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    turn_edit(&ed.model, &mut st, None);
    while let Some((id, text)) = st.held.pop() {
        if !text_changed(&ed.model, id, &text) {
            continue;
        }
        let (new, by, at) = (text.trim().to_string(), who(), now());
        st.msg = run(ed, move |m| m.edit_intent(id, &new, &by, at).map(|_| ()));
        if st.msg.is_some() {
            (st.open, st.edit) = (true, Some((id, text)));
            break;
        }
    }
    let ok = st.edit.is_none();
    WIN.with(|w| *w.borrow_mut() = st);
    if !ok {
        return false;
    }
    let open = PROP.with(|p| std::mem::take(&mut *p.borrow_mut()));
    LEFT.with(|l| {
        if let Some(of) = open.of.clone().filter(|_| open.typed()) {
            l.borrow_mut().put(of, open);
        }
    });
    while let Some((s, mut st)) = LEFT.with(|l| l.borrow_mut().pop()) {
        let places = levels(ed, &s);
        for (act, on) in [(Act::Add, !st.text.trim().is_empty()), (Act::Fact, st.fact_typed())] {
            st.msg = if on { apply(ed, &s, &mut st, &places, act) } else { None };
            if st.msg.is_some() {
                let on = sels_of(ed, std::slice::from_ref(&s));
                if on.is_empty() {
                    // the element is gone, and the text with it
                    break;
                }
                ed.selection = on;
                PROP.with(|p| *p.borrow_mut() = st);
                return false;
            }
        }
    }
    true
}

pub fn open_window() {
    WIN.with(|w| w.borrow_mut().open = true);
}

fn run(
    ed: &mut Editor,
    f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> Option<String> {
    ed.run_op(OpFn(Arc::new(f))).err().map(|e| e.to_string())
}

fn now() -> i64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Name written beside work and confirmations.
fn who() -> String {
    let n = crate::issues_ui::author();
    if n.trim().is_empty() {
        "user".into()
    } else {
        n
    }
}

/// The subject as the person knows it.
pub fn subject_name(ed: &Editor, s: &Subject, ru: bool) -> String {
    let t = |k: &'static str| crate::tr_str(ru, k);
    let sql = match s.kind.as_str() {
        GROUP => "SELECT g.name FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1".to_string(),
        PLACE => "SELECT label FROM scope_place WHERE id=?1".to_string(),
        k => format!("SELECT name FROM \"{k}\" WHERE id=?1"),
    };
    let named = || -> Option<String> {
        ed.model.sql().query_row(&sql, [s.id], |r| r.get::<_, String>(0)).ok().filter(|n| !n.trim().is_empty())
    };
    let one;
    let word = match s.kind.as_str() {
        PROJECT => return t("scope.project").to_string(),
        ZONE => t("scope.zone"),
        GROUP => t("scope.group"),
        PLACE => t("scope.place"),
        MEASURE => t("scope.measure"),
        k if ddc_model::scope::TYPES.contains(&k) => t("scope.type"),
        k => {
            one = crate::level_ask::kind_name(ru, k);
            // kinds without a word for one element keep the group's name
            if one == k { kind_name(k, ru) } else { one.as_str() }
        }
    };
    let head = match named() {
        Some(n) => format!("{word} {n}"),
        None => format!("{word} {}", s.id),
    };
    match s.part.split_once(':') {
        Some(("layer", n)) => format!("{head}, {} {n}", t("scope.layer")),
        Some(("face", n)) => format!("{head}, {} {n}", t("scope.face")),
        _ => head,
    }
}

fn source_name(s: FactSource, ru: bool) -> &'static str {
    crate::tr_str(
        ru,
        match s {
            FactSource::Entered => "scope.src.entered",
            FactSource::Drawn => "scope.src.drawn",
            FactSource::Assumed => "scope.src.assumed",
            FactSource::Extracted => "scope.src.extracted",
            FactSource::Document => "scope.src.document",
        },
    )
}

fn moment_name(m: Moment, ru: bool) -> &'static str {
    crate::tr_str(
        ru,
        match m {
            Moment::Always => "scope.moment.always",
            Moment::Before => "scope.moment.before",
            Moment::After => "scope.moment.after",
        },
    )
}

/// The places new work can be attached to for this subject, the element itself first.
fn levels(ed: &Editor, s: &Subject) -> Vec<Subject> {
    ed.model.scope_chain(s).unwrap_or_else(|_| vec![vec![s.clone()]]).into_iter().flatten().collect()
}

/// What the section shows, read once per cache key: the chain looks at rooms and zones.
#[derive(Clone, Default)]
struct Shown {
    eff: Effective,
    levels: Vec<Subject>,
    /// Label, value and unit of the measurements on this element.
    measures: Vec<(String, f64, &'static str)>,
}

fn measures_on(ed: &Editor, s: &Subject) -> Vec<(String, f64, &'static str)> {
    let ids: Vec<i64> = ed
        .model
        .sql()
        .prepare("SELECT measure FROM measure_ref WHERE kind=?1 AND elem=?2 ORDER BY measure")
        .and_then(|mut st| st.query_map((&s.kind, s.id), |r| r.get(0))?.collect())
        .unwrap_or_default();
    ids.into_iter()
        .filter_map(|id| {
            let i = ed.model.measure_info(id).ok()?;
            let v = i.value.parts().0?;
            let label = if i.spec.label.is_empty() { format!("{} {id}", i.spec.kind.code()) } else { i.spec.label.clone() };
            Some((label, v, i.spec.kind.unit()))
        })
        .collect()
}

fn read(ed: &Editor, s: &Subject) -> Shown {
    Shown {
        eff: ed.model.scope_effective(s).unwrap_or_default(),
        levels: levels(ed, s),
        measures: measures_on(ed, s),
    }
}

fn fact_value(f: &FactSpec) -> String {
    let v = match f.range {
        Some((lo, hi)) if f.value.is_empty() => format!("{lo} - {hi}"),
        Some((lo, hi)) => format!("{} ({lo} - {hi})", f.value),
        None => f.value.clone(),
    };
    format!("{v} {}", f.unit).trim().to_string()
}

/// What a click in the section asks for.
enum Act {
    Wanted(i64, bool),
    Inherit(i64),
    Delete(i64),
    Add,
    Fact,
    DropFact(i64),
    Confirm(i64),
}

fn intent_row(ui: &mut egui::Ui, ed: &Editor, f: &Found<Intent>, off: bool, ru: bool) -> Option<Act> {
    let th = ddc_ui::theme::of(ui.ctx());
    let t = |k: &'static str| crate::tr_str(ru, k);
    let id = f.value.id;
    let mut text = th.rich(Role::Body, &f.value.text);
    if off {
        text = text.strikethrough();
    }
    if off || f.inherited {
        text = text.color(kit::weak(ui));
    }
    ui.add(egui::Label::new(text).wrap());
    let mut act = None;
    // where it comes from has its own line: the buttons below always start at the left edge
    if f.inherited {
        let from = subject_name(ed, &f.from, ru);
        let line = crate::tr_lang(ru, "scope.from", &[("from", &from)]);
        ui.add(egui::Label::new(th.rich(Role::Caption, &line).color(kit::weak(ui))).wrap());
    }
    ui.horizontal_wrapped(|ui| {
        if off {
            let (label, a) = if f.inherited {
                (t("scope.here"), Act::Wanted(id, true))
            } else {
                (t("scope.inherit"), Act::Inherit(id))
            };
            if Button::quiet(label).show(ui, &th).clicked() {
                act = Some(a);
            }
            return;
        }
        if Button::quiet(t("scope.not_here")).show(ui, &th).clicked() {
            act = Some(Act::Wanted(id, false));
        }
        if !f.inherited && Button::quiet(t("scope.remove")).show(ui, &th).clicked() {
            act = Some(Act::Delete(id));
        }
    });
    act
}

fn fact_row(ui: &mut egui::Ui, ed: &Editor, f: &Found<Fact>, ru: bool) -> Option<Act> {
    let th = ddc_ui::theme::of(ui.ctx());
    let s = &f.value.spec;
    let mut act = None;
    let name = match s.moment {
        Moment::Always => s.name.clone(),
        m => format!("{} ({})", s.name, moment_name(m, ru)),
    };
    let marked = matches!(s.source, FactSource::Assumed | FactSource::Drawn);
    let wait = !f.value.counts();
    ui.horizontal_wrapped(|ui| {
        ui.label(th.rich(Role::Body, &format!("{name}: {}", fact_value(s))));
        let color = if wait || marked { th.c("warning") } else { kit::weak(ui) };
        let src = ui.label(th.rich(Role::Caption, source_name(s.source, ru)).color(color));
        if !s.evidence.is_empty() {
            src.on_hover_text(&s.evidence);
        }
        if f.inherited {
            let from = subject_name(ed, &f.from, ru);
            let line = crate::tr_lang(ru, "scope.from", &[("from", &from)]);
            ui.label(th.rich(Role::Caption, &line).color(kit::weak(ui)));
        }
    });
    if f.inherited {
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        if wait && Button::quiet(crate::tr_str(ru, "scope.confirm")).show(ui, &th).clicked() {
            act = Some(Act::Confirm(f.value.id));
        }
        if Button::quiet(crate::tr_str(ru, "scope.remove")).show(ui, &th).clicked() {
            act = Some(Act::DropFact(f.value.id));
        }
    });
    act
}

/// "Work wanted" of the first selected element.
pub fn props(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) {
    let Some((kind, id)) = ed.selection.first().and_then(|s| sel_ref(*s)) else {
        return;
    };
    let s = Subject::new(kind, id);
    let rk = ed.cache_key();
    let ck = egui::Id::new(("ddc.props.scope", kind, id));
    let hit = ui.data(|d| d.get_temp::<((u64, u64), Shown)>(ck)).filter(|c| c.0 == rk);
    let shown = match hit {
        Some(c) => c.1,
        None => {
            let v = read(ed, &s);
            ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
            v
        }
    };
    let t = |k: &'static str| crate::tr_str(ru, k);
    let n = shown.eff.intents.len();
    let e = &shown.eff;
    let empty = n + e.excluded.len() + e.facts.len() + e.conflicts.len() == 0;
    // nothing here yet: one closed line, so the form does not make every panel scroll
    let key = if empty { "scope.title.empty" } else { "scope.title" };
    ui.data_mut(|d| *d.get_persisted_mut_or(kit::section_id(key), !empty));
    if !kit::heading_keyed(ui, key, t("scope.title"), (n > 0).then_some(n)) {
        return;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let mut st = PROP.with(|p| std::mem::take(&mut *p.borrow_mut()));
    st = turn_props(st, &s);
    let mut act = None;
    for f in &shown.eff.intents {
        act = intent_row(ui, ed, f, false, ru).or(act);
    }
    for f in &shown.eff.excluded {
        act = intent_row(ui, ed, f, true, ru).or(act);
    }
    ui.add_space(space::XS);
    TextField::new(&mut st.text)
        .id_salt("ddc.scope.text")
        .hint(t("scope.text_hint"))
        .labelled_by(egui::Id::new("ddc.scope.text.lbl"), t("scope.text_hint"))
        .width(ui.available_width())
        .show(ui, &th);
    let names: Vec<String> = shown.levels.iter().map(|l| subject_name(ed, l, ru)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    st.level = st.level.min(names.len().saturating_sub(1));
    ddc_ui::widgets::field::in_row_named(t("scope.place"), || widgets::dropdown(ui, &th, "ddc.scope.level", &mut st.level, &names, Some(ui.available_width())));
    ui.horizontal_wrapped(|ui| {
        if Button::secondary(t("scope.add")).show(ui, &th).clicked() {
            act = Some(Act::Add);
        }
        if Button::quiet(t("scope.all")).show(ui, &th).clicked() {
            open_window();
        }
    });
    ui.add_space(space::SM);
    ui.label(th.rich(Role::Label, t("scope.facts")).color(th.sem().text_secondary));
    for f in &shown.eff.facts {
        act = fact_row(ui, ed, f, ru).or(act);
    }
    for c in &shown.eff.conflicts {
        ui.label(th.rich(Role::Caption, t("scope.conflict")).color(th.c("warning")));
        for f in c {
            act = fact_row(ui, ed, f, ru).or(act);
        }
    }
    let full = ui.available_width();
    let half = ((full - ui.spacing().item_spacing.x) / 2.0).floor().max(control::FIELD_MIN_W);
    crate::ui_kit::column(ui, |ui| {
        TextField::new(&mut st.fact).id_salt("ddc.scope.fact").hint(t("scope.fact_name")).labelled_by(egui::Id::new("ddc.scope.fact.lbl"), t("scope.fact_name")).width(full).show(ui, &th);
        let before = (st.value.clone(), st.unit.clone());
        ui.horizontal(|ui| {
            TextField::new(&mut st.value).id_salt("ddc.scope.value").hint(t("scope.value")).labelled_by(egui::Id::new("ddc.scope.value.lbl"), t("scope.value")).width(half).show(ui, &th);
            TextField::new(&mut st.unit).id_salt("ddc.scope.unit").hint(t("scope.unit")).labelled_by(egui::Id::new("ddc.scope.unit.lbl"), t("scope.unit")).width(half).show(ui, &th);
        });
        // a number changed by hand is no longer the measured one
        st.drawn &= before == (st.value.clone(), st.unit.clone());
        let moments = Moment::ALL.map(|m| moment_name(m, ru));
        ddc_ui::widgets::field::in_row_named(&crate::tr("data_export.info.stage", &[]), || widgets::dropdown(ui, &th, "ddc.scope.moment", &mut st.moment, &moments, Some(full)));
        if !shown.measures.is_empty() {
            let r = Button::quiet(t("scope.use_measure")).show(ui, &th);
            egui::Popup::menu(&r).show(|ui| {
                for (label, v, unit) in &shown.measures {
                    let line = format!("{label}: {v:.3} {unit}");
                    if widgets::menu_item(ui, &th, &line, "", widgets::MenuTone::Normal, true).clicked() {
                        (st.value, st.unit, st.drawn) = (format!("{v:.3}"), unit.to_string(), true);
                    }
                }
            });
        }
        if Button::secondary(t("scope.add_fact")).show(ui, &th).clicked() {
            act = Some(Act::Fact);
        }
    });
    if let Some(a) = act {
        st.msg = apply(ed, &s, &mut st, &shown.levels, a);
    }
    if let Some(m) = &st.msg {
        ui.label(th.rich(Role::Caption, m).color(th.c("warning")));
    }
    PROP.with(|p| *p.borrow_mut() = st);
}

fn apply(ed: &mut Editor, s: &Subject, st: &mut PropState, levels: &[Subject], a: Act) -> Option<String> {
    let on = vec![s.clone()];
    match a {
        Act::Wanted(id, w) => run(ed, move |m| m.set_intent_on(id, &on, w).map(|_| ())),
        Act::Inherit(id) => run(ed, move |m| m.clear_intent_on(id, &on).map(|_| ())),
        Act::Delete(id) => run(ed, move |m| m.clear_intent_on(id, &on).map(|_| ())),
        Act::DropFact(id) => run(ed, move |m| m.delete_fact(id).map(|_| ())),
        Act::Confirm(id) => {
            let (by, at) = (who(), now());
            run(ed, move |m| m.confirm_fact(id, &by, at).map(|_| ()))
        }
        Act::Add => {
            let spec = IntentSpec {
                uid: String::new(),
                text: st.text.trim().to_string(),
                lang: String::new(),
                author: who(),
                at: now(),
                on: levels.get(st.level).cloned().into_iter().collect(),
            };
            let r = run(ed, move |m| m.add_intent(&spec).map(|_| ()));
            if r.is_none() {
                st.text.clear();
            }
            r
        }
        Act::Fact => {
            let mut f = FactSpec::new(s.clone(), st.fact.trim(), st.value.trim(), st.unit.trim());
            f.moment = Moment::ALL[st.moment.min(Moment::ALL.len() - 1)];
            if st.drawn {
                f.source = FactSource::Drawn;
            }
            let r = run(ed, move |m| m.set_fact(&f).map(|_| ()));
            if r.is_none() {
                (st.fact, st.value, st.unit, st.drawn) = Default::default();
            }
            r
        }
    }
}

/// The selection of a subject: the element, or the elements of its zone, group or type.
fn sels_of(ed: &Editor, subjects: &[Subject]) -> Vec<Sel> {
    let all = crate::ai::rows::rows(ed);
    let mut out = vec![];
    let mut seen = HashSet::new();
    for r in all.iter() {
        let k = crate::ai::sets::Key { cat: r.cat, id: r.id() };
        let me = Subject::new(k.table(), k.id);
        let near = subjects.iter().any(|s| {
            let whole = Subject::new(&s.kind, s.id);
            if s.is_project() || ddc_model::scope::TYPES.contains(&s.kind.as_str()) || s.kind == ZONE || s.kind == GROUP {
                return ed.model.scope_chain(&me).is_ok_and(|c| c.iter().flatten().any(|x| *x == whole));
            }
            me == whole
        });
        if near {
            if let Some(s) = crate::ai::rows::sel_of(k).filter(|s| seen.insert(*s)) {
                out.push(s);
            }
        }
    }
    out
}

/// Elements with no work wanted, or with facts that disagree.
fn elements(ed: &Editor, filter: Filter) -> Vec<Subject> {
    let all = crate::ai::rows::rows(ed);
    all.iter()
        .map(|r| {
            let k = crate::ai::sets::Key { cat: r.cat, id: r.id() };
            Subject::new(k.table(), k.id)
        })
        .filter(|s| {
            ed.model.scope_effective(s).is_ok_and(|e| match filter {
                Filter::NoIntent => e.intents.is_empty(),
                Filter::Conflict => !e.conflicts.is_empty(),
                Filter::All => true,
            })
        })
        .collect()
}

/// One row of the window: the subject text, the work, and what a click selects.
#[derive(Clone)]
struct Row {
    intent: Option<i64>,
    text: String,
    place: String,
    on: Vec<Subject>,
}

fn rows(ed: &Editor, filter: Filter, ru: bool) -> Vec<Row> {
    if filter != Filter::All {
        return elements(ed, filter)
            .into_iter()
            .map(|s| Row { intent: None, text: String::new(), place: subject_name(ed, &s, ru), on: vec![s] })
            .collect();
    }
    ed.model
        .intents()
        .unwrap_or_default()
        .into_iter()
        .map(|i| {
            let names: Vec<String> = i.on.iter().map(|s| subject_name(ed, s, ru)).collect();
            let text = if i.done { crate::tr_lang(ru, "scope.done_row", &[("text", &i.text)]) } else { i.text };
            Row { intent: Some(i.id), text, place: names.join(", "), on: i.on }
        })
        .collect()
}

/// The window with every work text and where it applies.
pub fn window(ctx: &egui::Context, ed: &mut Editor, ru: bool) {
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if !st.open {
        WIN.with(|w| *w.borrow_mut() = st);
        return;
    }
    let t = |k: &'static str| crate::tr_str(ru, k);
    let th = ddc_ui::theme::of(ctx);
    let mut open = true;
    kit::Dialog::new("scope", t("scope.window"), kit::DialogSize::Tool).open(&mut open).stable().show(ctx, |ui| {
        let tabs = [t("scope.filter_all"), t("scope.filter_none"), t("scope.filter_conflict")];
        let all = [Filter::All, Filter::NoIntent, Filter::Conflict];
        let at = all.iter().position(|f| *f == st.filter).unwrap_or(0);
        if let Some(i) = widgets::segmented(ui, &th, &tabs, at) {
            st.filter = all[i];
            st.sel = None;
        }
        ui.add_space(space::SM);
        let rk = (ed.cache_key(), at, ru);
        let ck = egui::Id::new("ddc.scope.rows");
        let hit = ui.data(|d| d.get_temp::<(((u64, u64), usize, bool), Vec<Row>)>(ck)).filter(|c| c.0 == rk);
        let list = match hit {
            Some(c) => c.1,
            None => {
                let v = rows(ed, all[at], ru);
                ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
                v
            }
        };
        if list.is_empty() {
            kit::empty_note(ui, t("scope.empty"), Some(t("scope.empty_hint")));
        } else {
            let cols = [
                Column::text(t("scope.col_work")).sortable(false),
                Column::text(t("scope.col_place")).sortable(false),
            ];
            let cur = st.sel;
            let mut sort = None;
            let out = Table::new("ddc.scope.list", &cols, list.len()).max_height(th.d().row * LIST_ROWS).show(
                ui,
                &th,
                &mut sort,
                |r| {
                    if cur == Some(r as i64) {
                        RowState::Selected
                    } else {
                        RowState::Normal
                    }
                },
                |r, c| match c {
                    0 => Cell::text(list[r].text.clone()).with_tip(list[r].text.clone()),
                    _ => Cell::muted(list[r].place.clone()).with_tip(list[r].place.clone()),
                },
            );
            if let Some(i) = out.clicked.or(out.double_clicked).filter(|i| *i < list.len()) {
                st.sel = Some(i as i64);
                let next = list[i].intent.and_then(|id| Some((id, ed.model.intent(id).ok()?.text)));
                turn_edit(&ed.model, &mut st, next);
                let on = list[i].on.clone();
                ed.selection = sels_of(ed, &on);
            }
        }
        edit_row(ui, ed, &mut st, ru);
        if let Some(m) = &st.msg {
            ui.label(th.rich(Role::Caption, m).color(th.c("warning")));
        }
    });
    st.open = open;
    WIN.with(|w| *w.borrow_mut() = st);
}

/// Text, done mark and delete of the selected work.
fn edit_row(ui: &mut egui::Ui, ed: &mut Editor, st: &mut WinState, ru: bool) {
    let t = |k: &'static str| crate::tr_str(ru, k);
    let Some((id, mut text)) = st.edit.take() else {
        return;
    };
    let Ok(i) = ed.model.intent(id) else {
        return;
    };
    let th = ddc_ui::theme::of(ui.ctx());
    ui.add_space(space::SM);
    TextField::new(&mut text).id_salt("ddc.scope.edit").labelled_by(egui::Id::new("ddc.scope.edit.lbl"), t("scope.col_work")).width(ui.available_width()).show(ui, &th);
    let mut gone = false;
    ui.horizontal_wrapped(|ui| {
        let changed = text.trim() != i.text;
        if changed && Button::secondary(t("scope.save")).show(ui, &th).clicked() {
            let (new, by, at) = (text.trim().to_string(), who(), now());
            st.msg = run(ed, move |m| m.edit_intent(id, &new, &by, at).map(|_| ()));
        }
        let mut done = i.done;
        if widgets::checkbox(ui, &th, &mut done, t("scope.done")).changed() {
            st.msg = run(ed, move |m| m.set_intent_done(id, done).map(|_| ()));
        }
        if Button::quiet(t("scope.delete")).show(ui, &th).clicked() {
            st.msg = run(ed, move |m| m.delete_intent(id).map(|_| ()));
            gone = st.msg.is_none();
        }
    });
    if gone {
        st.sel = None;
    } else {
        st.edit = Some((id, text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.model.add_level("Scope", 30.0).unwrap();
        let layer = ddc_model::LayerSpec { material: "brick".into(), thickness: 0.2 };
        let wall_type = ed.model.add_wall_type("scope", &[layer]).unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        let w = ed.model.add_wall(&spec).unwrap();
        ed.reload().unwrap();
        (ed, w)
    }

    #[test]
    fn work_of_the_project_is_switched_off_on_one_wall_and_back_by_undo() {
        let (mut ed, w) = wall();
        let s = Subject::new("wall", w);
        let places = levels(&ed, &s);
        let project = places.iter().position(Subject::is_project).expect("the project is a level");
        let mut st = PropState { text: "Repaint".into(), level: project, ..Default::default() };
        assert_eq!(apply(&mut ed, &s, &mut st, &places, Act::Add), None);
        assert!(st.text.is_empty());
        let e = ed.model.scope_effective(&s).unwrap();
        assert!(e.intents[0].inherited);
        let id = e.intents[0].value.id;
        assert_eq!(apply(&mut ed, &s, &mut st, &places, Act::Wanted(id, false)), None);
        assert!(ed.model.scope_effective(&s).unwrap().intents.is_empty());
        ed.undo();
        assert_eq!(ed.model.scope_effective(&s).unwrap().intents.len(), 1, "one undo step");
    }

    #[test]
    fn typed_work_waits_for_its_element_and_is_stored_on_exit() {
        discard_drafts();
        let (mut ed, w) = wall();
        let s = Subject::new("wall", w);
        let mut st = turn_props(PropState::default(), &s);
        assert_eq!(draft_count(&ed.model), 0);
        (st.text, st.value) = ("Repaint".into(), "4".into());
        st = turn_props(st, &Subject::new("slab", 1));
        assert!(st.text.is_empty());
        assert_eq!(draft_count(&ed.model), 1);
        st = turn_props(st, &s);
        assert_eq!(st.text, "Repaint");
        PROP.with(|p| *p.borrow_mut() = st);
        assert!(!save_drafts(&mut ed), "a value without a name is refused");
        assert_eq!(ed.selection, [Sel::Wall(w)]);
        PROP.with(|p| {
            assert!(p.borrow().msg.is_some());
            p.borrow_mut().fact = "coats".into();
        });
        assert!(save_drafts(&mut ed));
        assert_eq!(draft_count(&ed.model), 0);
        let e = ed.model.scope_effective(&s).unwrap();
        assert_eq!((e.intents.len(), e.facts.len()), (1, 1), "the work was added once");
        // the text of a work left for another row
        let id = e.intents[0].value.id;
        let mut win = WinState { edit: Some((id, "Repaint twice".into())), ..Default::default() };
        turn_edit(&ed.model, &mut win, None);
        turn_edit(&ed.model, &mut win, Some((id, "Repaint".into())));
        assert_eq!(win.edit, Some((id, "Repaint twice".to_string())));
        WIN.with(|w| *w.borrow_mut() = win);
        assert_eq!(draft_count(&ed.model), 1);
        assert!(save_drafts(&mut ed));
        assert_eq!(ed.model.intent(id).unwrap().text, "Repaint twice");
        discard_drafts();
    }

    #[test]
    fn a_measured_number_is_marked_drawn_and_empty_work_says_why() {
        let (mut ed, w) = wall();
        let s = Subject::new("wall", w);
        let mut st = PropState::default();
        assert!(apply(&mut ed, &s, &mut st, &[s.clone()], Act::Add).is_some(), "no text");
        st = PropState { fact: "area".into(), value: "4".into(), unit: "m2".into(), drawn: true, ..Default::default() };
        assert_eq!(apply(&mut ed, &s, &mut st, &[], Act::Fact), None);
        let e = ed.model.scope_effective(&s).unwrap();
        assert_eq!(e.facts[0].value.spec.source, FactSource::Drawn);
    }

    #[test]
    fn the_filters_find_elements_without_work_and_a_click_selects_them() {
        let (mut ed, w) = wall();
        let s = Subject::new("wall", w);
        assert!(elements(&ed, Filter::NoIntent).contains(&s));
        let mut st = PropState { text: "Repaint".into(), ..Default::default() };
        assert_eq!(apply(&mut ed, &s, &mut st, &[s.clone()], Act::Add), None);
        assert!(!elements(&ed, Filter::NoIntent).contains(&s));
        assert!(elements(&ed, Filter::Conflict).is_empty());
        let list = rows(&ed, Filter::All, false);
        assert_eq!((list.len(), list[0].text.as_str()), (1, "Repaint"));
        assert_eq!(sels_of(&ed, &list[0].on), vec![Sel::Wall(w)]);
    }
}
