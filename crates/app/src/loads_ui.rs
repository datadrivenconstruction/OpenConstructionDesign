// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Loads in the interface: the section of the selected elements, the list of load cases and the
//! values drawn in plan and 3D. Stored loads are downward, in Pa, N/m or N.

use crate::fault::Said as _;
use crate::project_ui::drafts::Held;
use crate::ui_kit::GridExt as _;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use ddc_model::{LoadCase, LoadPlace, LoadRow, LoadSet, LoadSetDone, Model, ViewKey};
use ddc_ui::i18n::Catalog;
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use serde_json::Value as J;

use crate::editor::bodies::BodyKind;
use crate::editor::{Editor, OpFn, Sel};
use crate::ui_kit;
use crate::units::Units;

const CATEGORIES: [&str; 9] = [
    "permanent",
    "imposed_residential",
    "imposed_office",
    "imposed_assembly",
    "imposed_storage",
    "imposed_roof",
    "imposed_shopping",
    "imposed_traffic",
    "snow",
];
const KINDS: [&str; 3] = ["area", "line", "point"];
const G: f64 = 9806.65;
const KIP: f64 = 4448.221_6;

/// (unit, SI per unit) of a load of `kind`.
pub fn unit(kind: &str, u: Units) -> (&'static str, f64) {
    match (kind, u) {
        ("area", Units::Metric) => ("kN/m\u{b2}", 1000.0),
        ("area", Units::Imperial) => ("psf", 47.880_259),
        ("line", Units::Metric) => ("kN/m", 1000.0),
        ("line", Units::Imperial) => ("plf", 14.593_903),
        (_, Units::Metric) => ("kN", 1000.0),
        (_, Units::Imperial) => ("lbf", 4.448_221_6),
    }
}

/// Station unit along an element: (unit, metres per unit).
fn length_unit(u: Units) -> (&'static str, f64) {
    match u {
        Units::Metric => ("m", 1.0),
        Units::Imperial => ("ft", 0.3048),
    }
}

/// Up to `places` decimals, no trailing zeros, in the decimal mark of the interface language.
pub fn number(v: f64, places: usize) -> String {
    let s = crate::units::fmt_fixed_mark(v, places, crate::units::ui_decimal_mark());
    match s.contains(['.', ',']) {
        true => s.trim_end_matches('0').trim_end_matches(['.', ',']).to_string(),
        false => s,
    }
}

pub fn parse_number(s: &str) -> Option<f64> {
    use ddc_ui::numparse::{parse, DecimalMark, NumError};
    let (t, mark) = (s.trim(), crate::units::ui_decimal_mark());
    // "62,5" can only be a decimal, also where the point is the mark
    match parse(t, mark) {
        Err(NumError::CommaDecimal) => parse(t, DecimalMark::Comma).ok(),
        v => v.ok(),
    }
}

/// The elements of the selection that can carry a load.
pub fn targets(selection: &[Sel]) -> Vec<(String, i64)> {
    let one = |s: &Sel| {
        let (t, id) = match *s {
            Sel::Slab(id) => ("slab", id),
            Sel::Wall(id) => ("wall", id),
            Sel::Body(BodyKind::Column, id) => ("col", id),
            Sel::Body(BodyKind::Beam, id) => ("beam", id),
            _ => crate::editor::structx::of_sel(*s).filter(|k| matches!(k.0, "col" | "beam" | "brace"))?,
        };
        Some((t.to_string(), id))
    };
    selection.iter().filter_map(one).collect()
}

fn takes(kind: &str, table: &str) -> bool {
    match kind {
        "area" => table == "slab",
        "line" => matches!(table, "wall" | "beam" | "brace"),
        _ => matches!(table, "beam" | "brace"),
    }
}

/// Where a stored value acts; a line load that changes along the element has none here.
fn place_of(kind: &str, v: &J) -> Option<(LoadPlace, f64)> {
    let at = |k: &str| v.get(k).and_then(J::as_f64);
    match kind {
        "area" => Some((LoadPlace::Area, at("p")?)),
        "line" => {
            let q = at("q1")?;
            // a load that changes along the element has a place but no single value
            let q = if at("q2").is_some_and(|b| (b - q).abs() > 1e-9) { f64::NAN } else { q };
            let span = match (at("x1"), at("x2")) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            };
            Some((LoadPlace::Line { span }, q))
        }
        _ => Some((LoadPlace::Point { x: at("x")? }, at("f")?)),
    }
}

/// One line of the section: the loads of one case, kind and place on the selection.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub case: String,
    pub category: String,
    pub kind: String,
    pub place: Option<LoadPlace>,
    /// SI; `None` when the elements differ.
    pub value: Option<f64>,
    /// `None` when the elements differ.
    pub src: Option<String>,
    pub filter: Option<String>,
    /// The value changes along the element: shown and deleted here, not edited.
    pub uneven: bool,
    /// Elements that carry it.
    pub elements: Vec<(String, i64)>,
}

/// `rows` of the selection gathered; the value is common only when every element that can take the
/// kind carries the same.
pub fn lines(rows: &[LoadRow], selected: &[(String, i64)]) -> Vec<Line> {
    let mut out: Vec<(Line, BTreeMap<(String, i64), f64>)> = vec![];
    for r in rows {
        let at = place_of(&r.kind, &r.value);
        let place = at.map(|a| a.0);
        let i = out
            .iter()
            .position(|(l, _)| l.case == r.case && l.kind == r.kind && l.place == place && l.filter == r.filter)
            .unwrap_or_else(|| {
                let line = Line {
                    case: r.case.clone(),
                    category: r.category.clone(),
                    kind: r.kind.clone(),
                    place,
                    value: None,
                    src: Some(r.src.clone()),
                    filter: r.filter.clone(),
                    uneven: false,
                    elements: vec![],
                };
                out.push((line, BTreeMap::new()));
                out.len() - 1
            });
        let (line, by) = &mut out[i];
        if line.src.as_ref().is_some_and(|s| *s != r.src) {
            line.src = None;
        }
        line.uneven |= at.is_none_or(|a| !a.1.is_finite());
        *by.entry((r.table.clone(), r.element)).or_default() += at.map_or(f64::NAN, |a| a.1);
    }
    let done = |(mut line, by): (Line, BTreeMap<(String, i64), f64>)| {
        let able = selected.iter().filter(|t| takes(&line.kind, &t.0)).count();
        let first = by.values().next().copied().filter(|v| v.is_finite());
        line.value = first.filter(|v| by.len() == able && by.values().all(|x| (x - v).abs() < 1e-6));
        line.elements = by.into_keys().collect();
        line
    };
    out.into_iter().map(done).collect()
}

/// Total force per case name, N.
pub fn totals(rows: &[LoadRow]) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for r in rows {
        *out.entry(r.case.clone()).or_default() += r.force;
    }
    out
}

/// Slabs of the model that carry none of `rows`.
pub fn bare_slabs(m: &Model, rows: &[LoadRow]) -> Vec<i64> {
    let loaded: BTreeSet<i64> = rows.iter().filter(|r| r.table == "slab").map(|r| r.element).collect();
    let mut all: Vec<i64> = m.slab_areas().unwrap_or_default().into_keys().filter(|s| !loaded.contains(s)).collect();
    all.sort_unstable();
    all
}

/// Which state of which model: the file, the editor's revision and the model's change count.
type Key = (Option<String>, u64, u64);

fn key_of(ed: &Editor) -> Key {
    (ed.model.sql().path().map(str::to_string), ed.revision, ed.model.change_head())
}

#[derive(Default)]
struct All {
    key: Option<Key>,
    rows: Rc<Vec<LoadRow>>,
    cases: Rc<Vec<LoadCase>>,
}

/// What the case window says below the list.
#[derive(Default)]
struct Notes {
    key: Option<Key>,
    unread: usize,
    bare: Rc<Vec<i64>>,
}

/// Loaded elements of the 3D view with the top of their bodies: finding one scans the scene.
#[derive(Default)]
struct Tops {
    key: Option<(Key, u64, Units)>,
    at: Vec<(Sel, ddc_render::glam::Vec3, String)>,
}

thread_local! {
    static ALL: RefCell<All> = RefCell::new(All::default());
    static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
    static TOPS: RefCell<Tops> = RefCell::new(Tops::default());
    static FORM: RefCell<Form> = RefCell::new(Form::default());
    static CASES: RefCell<Cases> = RefCell::new(Cases::default());
    /// Filled forms of selections left for another one.
    static LEFT: RefCell<Held<Vec<(String, i64)>, Form>> = RefCell::new(Held::default());
}

/// Every stored load and case of the model, re-read when the model changed.
fn all(ed: &Editor) -> (Rc<Vec<LoadRow>>, Rc<Vec<LoadCase>>) {
    let key = key_of(ed);
    ALL.with(|a| {
        let mut a = a.borrow_mut();
        if a.key.as_ref() != Some(&key) {
            let filters = crate::ai::modify_plan::load_filters(ed);
            a.rows = Rc::new(ed.model.load_rows_with(None, &filters).unwrap_or_default());
            a.cases = Rc::new(ed.model.load_cases().unwrap_or_default());
            a.key = Some(key);
        }
        (a.rows.clone(), a.cases.clone())
    })
}

/// The add or edit form of the section.
#[derive(Clone, Default)]
struct Form {
    open: bool,
    /// The selection it was opened for.
    on: Vec<(String, i64)>,
    /// Case, value and position as it opened.
    first: [String; 3],
    editing: bool,
    case: String,
    category: usize,
    kind: usize,
    value: String,
    at: String,
    /// Kept while a line load is edited.
    span: Option<(f64, f64)>,
    /// Where the edited load was.
    was: Option<LoadPlace>,
    /// Its stored value.
    was_value: Option<f64>,
    error: Option<String>,
    /// Elements a filter load already loads: (count, the write to repeat on top).
    held: Option<(usize, LoadSet)>,
}

impl Form {
    fn texts(&self) -> [String; 3] {
        [&self.case, &self.value, &self.at].map(|t| t.trim().to_string())
    }

    /// Something typed is not in the project.
    fn typed(&self) -> bool {
        self.open && self.texts() != self.first
    }
}

/// Shows the form of `selected`: a filled one of another selection waits until that is picked again.
fn turn_form(f: &mut Form, selected: &[(String, i64)]) {
    LEFT.with(|l| {
        let mut l = l.borrow_mut();
        if f.open && f.on != selected {
            let old = std::mem::take(f);
            if old.typed() {
                l.put(old.on.clone(), old);
            }
        }
        if !f.open {
            *f = l.take(&selected.to_vec()).unwrap_or_else(|| std::mem::take(f));
        }
    });
}

/// Case names typed and not stored yet.
fn typed_names(ed: &Editor) -> Vec<LoadCase> {
    CASES.with(|c| {
        let c = c.borrow();
        if c.key.as_ref() != Some(&key_of(ed)) {
            return vec![];
        }
        let new = |k: &LoadCase| c.names.get(&k.id).map(|n| n.trim()).filter(|n| !n.is_empty() && *n != k.name).map(str::to_string);
        all(ed).1.iter().filter_map(|k| Some(LoadCase { name: new(k)?, ..k.clone() })).collect()
    })
}

/// Filled load forms and case names the project does not hold.
pub(crate) fn draft_count(ed: &Editor) -> usize {
    let open = FORM.with(|f| f.borrow().typed());
    usize::from(open) + LEFT.with(|l| l.borrow().iter().count()) + typed_names(ed).len()
}

pub(crate) fn discard_drafts() {
    FORM.with(|f| *f.borrow_mut() = Form::default());
    LEFT.with(|l| l.borrow_mut().clear());
    CASES.with(|c| c.borrow_mut().names.clear());
}

#[cfg(test)]
pub(crate) fn seed_draft_for_test(table: &str, id: i64) {
    let f = Form { open: true, on: vec![(table.into(), id)], value: "2".into(), ..Default::default() };
    FORM.with(|s| *s.borrow_mut() = f);
}

/// Stores every filled form; false when one is refused: its elements are selected and it says why.
pub(crate) fn save_drafts(ed: &mut Editor, cat: &Catalog) -> bool {
    for mut case in typed_names(ed) {
        let id = case.id;
        case.src = "manual".into();
        if let Err(e) = ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.set_load_case(id, &case)))) {
            CASES.with(|c| {
                let mut c = c.borrow_mut();
                // the names stored before this one moved the model: the rest stay typed
                c.key = Some(key_of(ed));
                (c.open, c.error) = (true, Some(e.in_words()));
            });
            return false;
        }
    }
    let mut open = FORM.with(|f| std::mem::take(&mut *f.borrow_mut()));
    if open.typed() {
        LEFT.with(|l| l.borrow_mut().put(open.on.clone(), std::mem::take(&mut open)));
    }
    while let Some((on, mut f)) = LEFT.with(|l| l.borrow_mut().pop()) {
        f.on.retain(|t| ed.model.topic_elem_alive(&t.0, t.1));
        if f.on.is_empty() {
            continue;
        }
        match build(&f, &f.on, ed.tool.units) {
            Ok(set) => submit(ed, cat, &mut f, set),
            Err(key) => f.error = Some(cat.t(key)),
        }
        if f.open {
            ed.selection = on.iter().filter_map(|t| sel_of(&t.0, t.1)).collect();
            f.on = targets(&ed.selection);
            FORM.with(|s| *s.borrow_mut() = f);
            return false;
        }
    }
    true
}

/// The write of the form, or the key of the message that says why not.
fn build(f: &Form, targets: &[(String, i64)], u: Units) -> Result<LoadSet, &'static str> {
    let kind = KINDS[f.kind.min(2)];
    if f.case.trim().is_empty() {
        return Err("struct_loads.err_case");
    }
    let si = unit(kind, u).1;
    let value = match crate::units::kept(&f.value, f.was_value, |v| number(v / si, 3)) {
        Some(v) => v,
        None => parse_number(&f.value).filter(|v| *v > 0.0).ok_or("struct_loads.err_number")? * si,
    };
    let place = match kind {
        "area" => LoadPlace::Area,
        "line" => LoadPlace::Line { span: f.span },
        _ => {
            let m = length_unit(u).1;
            let was = f.was.and_then(|p| match p {
                LoadPlace::Point { x } => Some(x),
                _ => None,
            });
            let x = match crate::units::kept(&f.at, was, |x| number(x / m, 3)) {
                Some(x) => x,
                None => parse_number(&f.at).filter(|x| *x >= 0.0).ok_or("struct_loads.err_position")? * m,
            };
            LoadPlace::Point { x }
        }
    };
    Ok(LoadSet {
        targets: targets.iter().filter(|t| takes(kind, &t.0)).cloned().collect(),
        case: f.case.trim().to_string(),
        category: None,
        place,
        value,
        src: "manual".into(),
        why: None,
        add: false,
        filters: vec![],
    })
}

/// One undo step; a case that already exists keeps its category. `was`: the place of the edited
/// load, taken off in the same step when the edit moved it; nothing changes if the new one is not written.
fn write(ed: &mut Editor, mut set: LoadSet, category: &str, was: Option<LoadPlace>) -> Result<LoadSetDone, String> {
    set.filters = crate::ai::modify_plan::load_filters(ed);
    if !all(ed).1.iter().any(|c| c.name.eq_ignore_ascii_case(&set.case)) {
        set.category = Some(category.to_string());
    }
    let moved = was.filter(|w| *w != set.place);
    let kind = match set.place {
        LoadPlace::Area => "area",
        LoadPlace::Line { .. } => "line",
        LoadPlace::Point { .. } => "point",
    };
    let out = Arc::new(Mutex::new(LoadSetDone::default()));
    let slot = out.clone();
    let run = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        if let Some(old) = moved {
            m.delete_loads_at(&set.targets, Some(&set.case), Some(kind), Some(old))?;
            // a locked load stays, and writing the new one beside it would double it
            let left = m.load_rows(Some(&set.targets))?.into_iter().any(|r| {
                r.case.eq_ignore_ascii_case(&set.case)
                    && r.kind == kind
                    && place_of(&r.kind, &r.value).is_some_and(|a| a.0 == old)
            });
            if left {
                return Err(ddc_model::Error::Invalid("its load is locked".into()));
            }
        }
        let done = m.set_loads(&set)?;
        let stopped = !done.refused.is_empty() || !done.held.is_empty();
        if let Ok(mut s) = slot.lock() {
            *s = done;
        }
        match moved.is_some() && stopped {
            true => Err(ddc_model::Error::Invalid("not written".into())),
            false => Ok(()),
        }
    })));
    let done = out.lock().map(|d| d.clone()).unwrap_or_default();
    match run {
        Err(e) if done.refused.is_empty() && done.held.is_empty() => Err(e.to_string()),
        _ => Ok(done),
    }
}

/// A refusal in words; the model's own reasons are English.
fn said(cat: &Catalog, why: &str) -> String {
    match why.contains("its load is locked") {
        true => cat.t("struct_loads.locked"),
        false => cat.tf_iso("struct_loads.refused", &[("why", why)]),
    }
}

fn submit(ed: &mut Editor, cat: &Catalog, f: &mut Form, mut set: LoadSet) {
    let category = CATEGORIES[f.category.min(CATEGORIES.len() - 1)];
    f.error = None;
    f.held = None;
    let moved = f.was.is_some_and(|w| w != set.place);
    match write(ed, set.clone(), category, f.was) {
        Err(e) => f.error = Some(said(cat, &e)),
        Ok(done) => {
            if let Some(r) = done.refused.first() {
                let why = format!("{} #{}: {}", r.0, r.1, r.2);
                f.error = Some(said(cat, &why));
            } else if !done.held.is_empty() {
                set.add = true;
                // a moved load was rolled back as a whole, so all of it is written again
                if !moved {
                    set.targets = done.held.iter().map(|h| (h.0.clone(), h.1)).collect();
                }
                f.held = Some((done.held.len(), set));
            } else {
                f.open = false;
            }
        }
    }
}

/// False when nothing could be taken off: the load is locked.
fn delete(ed: &mut Editor, line: &Line) -> bool {
    let (elements, case, kind, place) = (line.elements.clone(), line.case.clone(), line.kind.clone(), line.place);
    let n = Arc::new(Mutex::new(0));
    let slot = n.clone();
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let gone = m.delete_loads_at(&elements, Some(&case), Some(&kind), place)?;
        if let Ok(mut s) = slot.lock() {
            *s = gone;
        }
        Ok(())
    })));
    if let Err(e) = r {
        ed.status = Some(crate::said(&e));
        return true;
    }
    let gone = n.lock().is_ok_and(|n| *n > 0);
    gone
}

fn source_name(cat: &Catalog, src: Option<&str>) -> String {
    match src {
        None => cat.t("struct_loads.varies"),
        Some("manual") => cat.t("struct_loads.src_manual"),
        Some("import") => cat.t("struct_loads.src_import"),
        Some("generated") => cat.t("struct_loads.src_generated"),
        Some(_) => cat.t("struct_loads.src_ai"),
    }
}

fn line_text(cat: &Catalog, l: &Line, u: Units) -> String {
    let (name, si) = unit(&l.kind, u);
    let value = match l.value {
        Some(v) => format!("{}\u{a0}{name}", number(v / si, 2)),
        None => cat.t("struct_loads.varies"),
    };
    let place = match l.place {
        Some(LoadPlace::Point { x }) => {
            let (lu, m) = length_unit(u);
            format!(" @ {}\u{a0}{lu}", number(x / m, 2))
        }
        Some(LoadPlace::Line { span: Some((a, b)) }) => {
            let (lu, m) = length_unit(u);
            format!(" @ {}\u{2013}{}\u{a0}{lu}", number(a / m, 2), number(b / m, 2))
        }
        _ => String::new(),
    };
    format!("{value}{place}")
}

fn open_form(f: &mut Form, targets: &[(String, i64)], cases: &[LoadCase], line: Option<&Line>, u: Units) {
    let first = KINDS.iter().position(|k| targets.iter().any(|t| takes(k, &t.0))).unwrap_or(0);
    *f = Form { open: true, on: targets.to_vec(), kind: first, ..Form::default() };
    let case = line.map(|l| l.case.clone()).or_else(|| cases.first().map(|c| c.name.clone()));
    f.case = case.unwrap_or_default();
    if let Some(l) = line {
        f.editing = true;
        f.was = l.place;
        f.kind = KINDS.iter().position(|k| *k == l.kind).unwrap_or(first);
        f.was_value = l.value;
        if let Some(v) = l.value {
            f.value = number(v / unit(&l.kind, u).1, 3);
        }
        match l.place {
            Some(LoadPlace::Point { x }) => f.at = number(x / length_unit(u).1, 3),
            Some(LoadPlace::Line { span }) => f.span = span,
            _ => {}
        }
    }
    f.first = f.texts();
}

fn input(ui: &mut egui::Ui, label: &str, text: &mut String) -> bool {
    let name = ui.label(label);
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0)).labelled_by(name.id);
    crate::ui_kit::enter_runs(ui, &r)
}

/// [`input`] as a row of the form.
fn input_row(ui: &mut egui::Ui, label: &str, text: &mut String) -> bool {
    let key = egui::Id::new(("ddc.loads.label", label));
    let mut enter = false;
    ui_kit::form_row(ui, |ui, name| {
        if name {
            let id = ui.label(label).id;
            ui.data_mut(|d| d.insert_temp(key, id));
        } else {
            let at = ui.data(|d| d.get_temp(key)).unwrap_or(key);
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0)).labelled_by(at);
            enter = crate::ui_kit::enter_runs(ui, &r);
        }
    });
    enter
}

fn form_ui(ui: &mut egui::Ui, cat: &Catalog, ed: &mut Editor, f: &mut Form, cases: &[LoadCase]) {
    let u = ed.tool.units;
    let mut enter = false;
    let th = ddc_ui::theme::of(ui.ctx());
    egui::Grid::new("ddc.loads.form").num_columns(2).show_form(ui, "ddc.loads.form", |ui| {
        ui_kit::form_row(ui, |ui, name| {
            if name {
                ui.label(cat.t("struct_loads.case"));
            } else if f.editing {
                ui.label(&f.case);
            } else {
                ui_kit::column(ui, |ui| {
                    for c in cases.iter().filter(|c| CATEGORIES.contains(&c.category.as_str())) {
                        if ddc_ui::widgets::radio(ui, &th, f.case == c.name, &c.name).clicked() {
                            f.case = c.name.clone();
                        }
                    }
                    enter |= input(ui, &cat.t("struct_loads.new_case"), &mut f.case);
                });
            }
        });
        if !f.editing && !cases.iter().any(|c| c.name.eq_ignore_ascii_case(f.case.trim())) {
            ui_kit::form_row(ui, |ui, name| {
                if name {
                    ui.label(cat.t("struct_loads.category"));
                } else {
                    ddc_ui::widgets::field::in_row_named(&cat.t("struct_loads.category"), || category_box(ui, cat, "ddc.loads.cat", &mut f.category, None));
                }
            });
        }
        let able: Vec<usize> = (0..3).filter(|k| f.on.iter().any(|t| takes(KINDS[*k], &t.0))).collect();
        if !f.editing && able.len() > 1 {
            ui_kit::form_row(ui, |ui, name| {
                if name {
                    ui.label(cat.t("struct_loads.kind"));
                    return;
                }
                ui_kit::column(ui, |ui| {
                    for &k in &able {
                        let name = cat.t(&format!("struct_loads.{}", KINDS[k]));
                        if ddc_ui::widgets::radio(ui, &th, f.kind == k, &name).clicked() {
                            f.kind = k;
                        }
                    }
                });
            });
        }
        let kind = KINDS[f.kind.min(2)];
        let label = format!("{}, {}", cat.t("struct_loads.value"), unit(kind, u).0);
        enter |= input_row(ui, &label, &mut f.value);
        if kind == "point" {
            let label = format!("{}, {}", cat.t("struct_loads.position"), length_unit(u).0);
            enter |= input_row(ui, &label, &mut f.at);
        }
    });
    if let Some(e) = &f.error {
        ui.colored_label(ui.visuals().error_fg_color, ddc_ui::rtl::display(e));
    }
    if let Some((n, set)) = f.held.clone() {
        ui.label(cat.tf("struct_loads.held", &[("n", &n.to_string())]));
        if ui_kit::secondary_button(ui, cat.t("struct_loads.add_top")).clicked() {
            submit(ed, cat, f, set);
        }
    }
    ui.horizontal(|ui| {
        if ui_kit::secondary_button(ui, cat.t("struct_loads.save")).clicked() || enter {
            match build(f, &f.on, u) {
                Ok(set) => submit(ed, cat, f, set),
                Err(key) => f.error = Some(cat.t(key)),
            }
        }
        if ui_kit::secondary_button(ui, cat.t("struct_loads.cancel")).clicked() {
            f.open = false;
        }
    });
}

/// The "Loads" section of the selected elements.
pub fn props(ui: &mut egui::Ui, cat: &Catalog, ed: &mut Editor) {
    let selected = targets(&ed.selection);
    if selected.is_empty() {
        return;
    }
    let Some(mut rows_ui) = ui_kit::section(ui, &cat.t("struct_loads.title")) else { return };
    let ui = rows_ui.ui();
    let (rows, cases) = all(ed);
    let mine: Vec<LoadRow> = rows
        .iter()
        .filter(|r| selected.iter().any(|t| t.0 == r.table && t.1 == r.element))
        .cloned()
        .collect();
    let u = ed.tool.units;
    let mut f = FORM.with(|f| std::mem::take(&mut *f.borrow_mut()));
    turn_form(&mut f, &selected);
    let list = lines(&mine, &selected);
    if list.is_empty() {
        ui.label(egui::RichText::new(cat.t("struct_loads.none")).weak());
    }
    for (i, l) in list.iter().enumerate() {
        ui.push_id(("ddc.loads.line", i), |ui| {
            ui.label(format!(
                "{} \u{b7} {}",
                l.case,
                cat.t(&format!("struct_loads.{}", l.kind))
            ));
            ui.horizontal_wrapped(|ui| {
                ui.strong(line_text(cat, l, u));
                ui.label(egui::RichText::new(source_name(cat, l.src.as_deref())).weak());
                if let Some(q) = &l.filter {
                    let said = cat.tf_iso("struct_loads.filter", &[("q", q)]);
                    ui.label(egui::RichText::new(ddc_ui::rtl::display(&said)).weak());
                } else {
                    if !l.uneven
                        && ui_kit::secondary_button(ui, cat.t("struct_loads.edit")).clicked()
                    {
                        // a filled form comes back once this one is closed
                        if f.typed() {
                            LEFT.with(|h| h.borrow_mut().put(f.on.clone(), f.clone()));
                        }
                        open_form(&mut f, &selected, &cases, Some(l), u);
                    }
                    if ui_kit::secondary_button(ui, cat.t("struct_loads.delete")).clicked()
                        && !delete(ed, l)
                    {
                        ed.status = Some(cat.t("struct_loads.locked"));
                    }
                }
            });
        });
    }
    if f.open {
        form_ui(ui, cat, ed, &mut f, &cases);
    } else {
        ui.horizontal_wrapped(|ui| {
            if ui_kit::secondary_button(ui, cat.t("struct_loads.add")).clicked() {
                open_form(&mut f, &selected, &cases, None, u);
            }
            if ui_kit::secondary_button(ui, cat.t("struct_loads.cases")).clicked() {
                CASES.with(|c| c.borrow_mut().open = true);
            }
        });
    }
    FORM.with(|s| *s.borrow_mut() = f);
}

fn category_box(ui: &mut egui::Ui, cat: &Catalog, id: &str, at: &mut usize, width: Option<f32>) -> bool {
    let name = |k: usize| cat.t(&format!("struct_loads.cat_{}", CATEGORIES[k]));
    let before = *at;
    let th = ddc_ui::theme::of(ui.ctx());
    let names: Vec<String> = (0..CATEGORIES.len()).map(name).collect();
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    *at = (*at).min(CATEGORIES.len() - 1);
    ddc_ui::widgets::dropdown(ui, &th, id, at, &items, width);
    *at != before
}

#[derive(Default)]
struct Cases {
    open: bool,
    /// The model state the names were taken from.
    key: Option<Key>,
    /// Names being typed, by case id.
    names: BTreeMap<i64, String>,
    error: Option<String>,
}

const CASE_NAME_W: f32 = 160.0;
const CASE_CAT_W: f32 = 160.0;
/// Least room of the total column.
const CASE_TOTAL_W: f32 = 60.0;
/// Padding and arrow of a closed dropdown.
const DROPDOWN_EXTRA_W: f32 = 44.0;

/// The list of load cases with their totals, and what carries no load.
pub fn window(ctx: &egui::Context, cat: &Catalog, ed: &mut Editor) {
    let mut st = CASES.with(|c| std::mem::take(&mut *c.borrow_mut()));
    if !st.open {
        CASES.with(|c| *c.borrow_mut() = st);
        return;
    }
    let (rows, cases) = all(ed);
    let key = key_of(ed);
    if st.key.as_ref() != Some(&key) {
        st.names.clear();
        st.key = Some(key.clone());
    }
    let (unread, bare) = NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.key.as_ref() != Some(&key) {
            n.unread = ed.model.gravity_loads().map_or(0, |g| g.unread.len());
            n.bare = Rc::new(bare_slabs(&ed.model, &rows));
            n.key = Some(key);
        }
        (n.unread, n.bare.clone())
    });
    let (mass, mass_unit) = match ed.tool.units {
        Units::Metric => (G, "t"),
        Units::Imperial => (KIP, "kip"),
    };
    let sum = totals(&rows);
    let mut open = true;
    ui_kit::dialog::Dialog::new(
        "loads.cases",
        cat.t("struct_loads.cases"),
        ui_kit::dialog::DialogSize::Tool,
    )
    .open(&mut open)
    .stable()
    .scroll_body()
    .show(ctx, |ui| {
        // read outside the grid: inside it the width is the first column's
        // wide enough for the longest category of the language: a cut name cannot be told apart
        let font = egui::TextStyle::Button.resolve(ui.style());
        let cat_w = CATEGORIES.iter().fold(CASE_CAT_W, |w, k| {
            let name = cat.t(&format!("struct_loads.cat_{k}"));
            w.max(ui.painter().layout_no_wrap(name, font.clone(), Color32::PLACEHOLDER).size().x + DROPDOWN_EXTRA_W)
        });
        let total_w = cases.iter().fold(CASE_TOTAL_W, |w, c| {
            let text = format!("{}\u{a0}{mass_unit}", number(sum.get(&c.name).copied().unwrap_or(0.0) / mass, 2));
            w.max(ui.painter().layout_no_wrap(text, font.clone(), Color32::PLACEHOLDER).size().x)
        });
        // the total, the delete button and the three gaps of the grid
        let rest = total_w + ddc_ui::theme::control::HIT_MIN + 3.0 * ui.spacing().item_spacing.x;
        let wide = (ui.available_width() - cat_w - rest).clamp(CASE_NAME_W, 2.0 * CASE_NAME_W);
            let order = ui_kit::grid_order::<4>(ui);
            egui::Grid::new("ddc.loads.cases").num_columns(4).striped(true).show_sided(ui, "ddc.loads.cases", |ui| {
                for c in cases.iter() {
                    let mut changed = None;
                    for column in order {
                        match column {
                            0 => {
                                let name = st.names.entry(c.id).or_insert_with(|| c.name.clone());
                                let field = egui::TextEdit::singleline(name).desired_width(wide);
                                let r = ui.add(field.min_size(egui::vec2(wide, 0.0)));
                                r.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, cat.t("struct_loads.name"))
                                });
                                // only an edited name is written: a new category may already stand in `changed`
                                if !r.has_focus() && *name != c.name {
                                    let typed = std::mem::replace(name, c.name.clone()).trim().to_string();
                                    if r.lost_focus() && !typed.is_empty() && typed != c.name && !ui_kit::given_up(ui) {
                                        changed.get_or_insert_with(|| c.clone()).name = typed;
                                    }
                                }
                            }
                            1 => {
                                match CATEGORIES.iter().position(|k| *k == c.category) {
                                    Some(mut k) => {
                                        if ddc_ui::widgets::field::in_row_named(&cat.t("struct_loads.category"), || category_box(ui, cat, &format!("ddc.loads.case.{}", c.id), &mut k, Some(cat_w))) {
                                            changed = Some(LoadCase { category: CATEGORIES[k].to_string(), ..c.clone() });
                                        }
                                    }
                                    None => _ = ui.label(&c.category),
                                }
                            }
                            2 => {
                                let total = sum.get(&c.name).copied().unwrap_or(0.0);
                                ui.label(format!("{}\u{a0}{mass_unit}", number(total / mass, 2)));
                            }
                            _ => {
                                let tip = cat.t("struct_loads.delete_case");
                                if ddc_ui::widgets::glyph_button(ui, "delete", true, &tip).clicked() {
                                    let id = c.id;
                                    let r = ed
                                        .run_op(OpFn(Arc::new(move |m: &mut Model| m.delete_load_case(id, "manual").map(|_| ()))));
                                    st.error = r.err().map(|e| e.in_words());
                                }
                            }
                        }
                    }
                    ui.end_row();
                    if let Some(mut case) = changed {
                        case.src = "manual".into();
                        let id = c.id;
                        let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
                            m.set_load_case(id, &case)
                        })));
                        st.error = r.err().map(|e| e.in_words());
                        st.names.remove(&id);
                    }
                }
            });
        if let Some(e) = &st.error {
            let said = cat.tf_iso("struct_loads.refused", &[("why", e)]);
            ui.colored_label(ui.visuals().error_fg_color, ddc_ui::rtl::display(&said));
        }
        if unread > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                cat.plural("struct_loads.unread", unread as u64),
            );
        }
        if !bare.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                cat.plural("struct_loads.bare", bare.len() as u64),
            );
            // only what the shown level has: a selection nobody can see would mislead
            let here: Vec<Sel> = ed
                .slabs
                .iter()
                .filter(|s| bare.contains(&s.id))
                .map(|s| Sel::Slab(s.id))
                .collect();
            if !here.is_empty()
                && ui_kit::secondary_button(ui, cat.t("struct_loads.select")).clicked()
            {
                ed.selection = here;
            }
        }
    });
    st.open = open;
    CASES.with(|c| *c.borrow_mut() = st);
}

/// What is written at one element: its values, kind by kind.
pub fn labels(rows: &[LoadRow], u: Units) -> BTreeMap<(String, i64), String> {
    let mut by: BTreeMap<(String, i64), Vec<String>> = BTreeMap::new();
    for r in rows {
        let Some((_, v)) = place_of(&r.kind, &r.value).filter(|a| a.1.is_finite()) else { continue };
        let (name, si) = unit(&r.kind, u);
        by.entry((r.table.clone(), r.element)).or_default().push(format!("{}\u{a0}{name}", number(v / si, 2)));
    }
    by.into_iter().map(|(k, v)| (k, v.join(" + "))).collect()
}

pub(crate) fn sel_of(table: &str, id: i64) -> Option<Sel> {
    match table {
        "slab" => Some(Sel::Slab(id)),
        "wall" => Some(Sel::Wall(id)),
        "col" => Some(Sel::Body(BodyKind::Column, id)),
        "beam" => Some(Sel::Body(BodyKind::Beam, id)),
        _ => crate::editor::structx::sel("brace", id),
    }
}

fn color(ctx: &egui::Context) -> Color32 {
    ddc_ui::theme::of(ctx).c("warning")
}

/// A free box near `at`: itself, then below and above; `None` when all are taken.
pub fn free_box(placed: &[Rect], at: Pos2, size: Vec2) -> Option<Rect> {
    let step = size.y + 2.0;
    [0.0, 1.0, -1.0, 2.0, -2.0]
        .into_iter()
        .map(|k| Rect::from_center_size(at + Vec2::new(0.0, k * step), size))
        .find(|r| !placed.iter().any(|p| p.intersects(*r)))
}

fn tag(
    p: &egui::Painter,
    placed: &mut Vec<Rect>,
    at: Pos2,
    text: &str,
    col: Color32,
    back: Color32,
) {
    let font = ddc_ui::theme::of(p.ctx()).font(ddc_ui::typo::Role::Small);
    let galley = p.layout_no_wrap(text.to_string(), font, col);
    let size = galley.size() + Vec2::new(8.0, 4.0);
    let Some(r) = free_box(placed, at, size) else {
        return;
    };
    p.rect_filled(r, 3.0, back);
    p.galley(r.min + Vec2::new(4.0, 2.0), galley, col);
    placed.push(r);
}

/// Downward arrow ending at `tip`.
fn arrow(p: &egui::Painter, tip: Pos2, col: Color32) {
    let s = Stroke::new(1.5, col);
    p.line_segment([tip - Vec2::new(0.0, 14.0), tip], s);
    p.line_segment([tip - Vec2::new(3.5, 5.0), tip], s);
    p.line_segment([tip - Vec2::new(-3.5, 5.0), tip], s);
}

/// Parallel strokes clipped to a ring.
fn hatch(p: &egui::Painter, ring: &[Pos2], col: Color32) {
    let key = |q: &Pos2| q.x + q.y;
    let lo = ring.iter().map(key).fold(f32::MAX, f32::min);
    let hi = ring.iter().map(key).fold(f32::MIN, f32::max);
    let step = 14.0_f32.max((hi - lo) / 200.0);
    let mut c = lo + step;
    while c < hi {
        let mut cuts: Vec<Pos2> = vec![];
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let (da, db) = (key(a) - c, key(&b) - c);
            if (da < 0.0) != (db < 0.0) {
                cuts.push(*a + (b - *a) * (da / (da - db)));
            }
        }
        cuts.sort_by(|a, b| a.x.total_cmp(&b.x));
        for pair in cuts.chunks_exact(2) {
            p.line_segment([pair[0], pair[1]], Stroke::new(1.0, col.gamma_multiply(0.5)));
        }
        c += step;
    }
}

fn shown(ed: &Editor, v: ViewKey) -> bool {
    ed.model.view_gfx(v).is_ok_and(|g| g.effective.show_loads)
}

/// Loads of the elements of the shown level, over the plan.
pub fn paint_plan(
    p: &egui::Painter,
    ed: &Editor,
    vis: &crate::isolate::Vis,
    to_s: &dyn Fn(ddc_geom::V2) -> Pos2,
) {
    if !shown(ed, ViewKey::Plan(ed.level)) {
        return;
    }
    let col = color(p.ctx());
    let back = p.ctx().style().visuals.panel_fill;
    let mut placed = vec![];
    for ((table, id), text) in labels(&all(ed).0, ed.tool.units) {
        let Some(sel) = sel_of(&table, id).filter(|s| vis.visible(ed, *s)) else {
            continue;
        };
        for ring in crate::selection::outlines(ed, sel) {
            let ring: Vec<Pos2> = ring.iter().map(|q| to_s(*q)).collect();
            if ring.is_empty() {
                continue;
            }
            let mid = ring.iter().fold(Vec2::ZERO, |a, q| a + q.to_vec2()) / ring.len() as f32;
            if table == "slab" && ring.len() > 2 {
                hatch(p, &ring, col);
            } else {
                for f in [-0.3_f32, 0.0, 0.3] {
                    let far = ring.iter().copied().max_by(|a, b| {
                        a.distance(mid.to_pos2())
                            .total_cmp(&b.distance(mid.to_pos2()))
                    });
                    if let Some(far) = far {
                        arrow(p, mid.to_pos2() + (far - mid.to_pos2()) * f, col);
                    }
                }
            }
            tag(p, &mut placed, mid.to_pos2(), &text, col, back);
        }
    }
}

/// Loads in the 3D view, on top of each loaded element.
pub fn paint_3d(app: &crate::shell::EditorApp, ctx: &egui::Context) {
    let ed = &app.ed;
    if !shown(ed, ViewKey::ThreeD) {
        return;
    }
    let Some(rect) = app.view.frame_rect() else {
        return;
    };
    let col = color(ctx);
    let back = ctx.style().visuals.panel_fill;
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("ddc.loads3d"));
    ddc_ui::z::canvas(ctx, layer);
    let p = egui::Painter::new(ctx.clone(), layer, rect);
    // hidden elements carry no value; the same layers as the 3D view draws with
    let mut vis = app.plan.b.vis.clone();
    vis.phase = crate::phase_ui::layer_3d(ed);
    vis.gfx = crate::view_gfx_ui::layer(ed, ViewKey::ThreeD);
    vis.range = None;
    let key = Some((key_of(ed), app.scene_rev, ed.tool.units));
    let mut placed = vec![];
    TOPS.with(|t| {
        let mut t = t.borrow_mut();
        if t.key != key {
            let top = |((table, id), text): ((String, i64), String)| {
                let sel = sel_of(&table, id)?;
                let b = app.scene.bounds_of(ed.element_range(sel)?)?;
                let mut top = (b.min + b.max) * 0.5;
                top.z = b.max.z;
                Some((sel, top, text))
            };
            t.at = labels(&all(ed).0, ed.tool.units)
                .into_iter()
                .filter_map(top)
                .collect();
            t.key = key;
        }
        for (sel, top, text) in &t.at {
            if !vis.visible(ed, *sel) {
                continue;
            }
            let Some(at) = app.view.screen_of(*top) else {
                continue;
            };
            arrow(&p, at, col);
            tag(&p, &mut placed, at - Vec2::new(0.0, 24.0), text, col, back);
        }
    });
}

/// Loads on the open model for the pictures of `ui_shot`; `what`: `form` or `window` also opens that.
pub(crate) fn demo(ed: &mut Editor, what: &str) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let slabs: Vec<(String, i64)> = ed.slabs.iter().map(|s| ("slab".to_string(), s.id)).collect();
    let walls: Vec<(String, i64)> = ed.walls.iter().take(2).map(|w| ("wall".to_string(), w.id)).collect();
    let set = |targets: &[(String, i64)], case: &str, category: &str, place, value| LoadSet {
        targets: targets.to_vec(),
        case: case.into(),
        category: Some(category.into()),
        place,
        value,
        src: "manual".into(),
        why: None,
        add: false,
        filters: vec![],
    };
    ed.model.set_loads(&set(&slabs, "Live", "imposed_office", LoadPlace::Area, 3000.0)).map_err(e)?;
    ed.model
        .set_loads(&set(&slabs[..slabs.len().min(1)], "Finishes", "permanent", LoadPlace::Area, 1500.0))
        .map_err(e)?;
    ed.model.set_loads(&set(&walls, "Facade", "permanent", LoadPlace::Line { span: None }, 5000.0)).map_err(e)?;
    for v in [ViewKey::Plan(ed.level), ViewKey::ThreeD] {
        let mut g = ed.model.view_gfx(v).map_err(e)?.effective;
        g.show_loads = true;
        ed.model.set_view_gfx(v, &g).map_err(e)?;
    }
    ed.reload().map_err(|e| e.to_string())?;
    ed.selection = slabs.iter().map(|s| Sel::Slab(s.1)).collect();
    match what {
        "form" => {
            let cases = all(ed).1;
            FORM.with(|f| open_form(&mut f.borrow_mut(), &slabs, &cases, None, ed.tool.units));
        }
        "window" => CASES.with(|c| c.borrow_mut().open = true),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(table: &str, element: i64, p: f64, src: &str) -> LoadRow {
        LoadRow {
            id: element,
            table: table.into(),
            element,
            case: "Live".into(),
            category: "imposed_office".into(),
            kind: "area".into(),
            value: serde_json::json!({ "p": p }),
            src: src.into(),
            why: None,
            force: p * 36.0,
            filter: None,
        }
    }

    #[test]
    fn struct_loads_of_a_selection_share_a_value_or_vary() {
        let both = vec![("slab".to_string(), 1), ("slab".to_string(), 2)];
        let same = lines(&[row("slab", 1, 3000.0, "manual"), row("slab", 2, 3000.0, "ai:x")], &both);
        assert_eq!((same.len(), same[0].value, same[0].src.clone()), (1, Some(3000.0), None));
        assert_eq!(lines(&[row("slab", 1, 3000.0, "manual")], &both)[0].value, None);
        let differ = [row("slab", 1, 3000.0, "manual"), row("slab", 2, 2000.0, "manual")];
        assert_eq!(lines(&differ, &both)[0].value, None);
        // two 6 x 6 m slabs at 3 and 2 kN/m2: 180 kN
        assert_eq!(totals(&differ)["Live"], 180_000.0);
        assert_eq!(labels(&differ, Units::Metric)[&("slab".to_string(), 1)], "3\u{a0}kN/m\u{b2}");
    }

    /// "1.234" in a German field was read back as 1234.
    #[test]
    fn struct_loads_numbers_take_the_decimal_mark_of_the_language() {
        use crate::units::{set_ui_decimal_mark, DecimalMark};
        for (mark, text) in [(DecimalMark::Point, "1.234"), (DecimalMark::Comma, "1,234")] {
            set_ui_decimal_mark(mark);
            assert_eq!(number(1.234, 3), text);
            assert_eq!(parse_number(&number(1.234, 3)), Some(1.234));
            assert_eq!(number(3.0, 2), "3");
        }
        set_ui_decimal_mark(DecimalMark::Point);
    }

    #[test]
    fn struct_loads_on_two_places_are_two_lines() {
        let at = |x: f64| LoadRow {
            kind: "point".into(),
            value: serde_json::json!({ "f": 1000.0, "x": x }),
            ..row("beam", 1, 0.0, "manual")
        };
        let found = lines(&[at(1.0), at(2.0)], &[("beam".to_string(), 1)]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].place, Some(LoadPlace::Point { x: 2.0 }));
    }

    #[test]
    fn a_filled_load_form_waits_for_its_selection_and_is_stored_on_exit() {
        discard_drafts();
        let mut ed = Editor::new_in_memory().unwrap();
        let made = ddc_io::sheets::dset_fixture::build_unmarked_into(&mut ed.model, 2).unwrap();
        ed.reload().unwrap();
        ed.set_level(made.levels[0]);
        let cat = Catalog::new(ddc_ui::Lang::En);
        let slab = vec![("slab".to_string(), ed.slabs[0].id)];
        let wall = vec![("wall".to_string(), ed.walls[0].id)];
        let mut f = Form::default();
        open_form(&mut f, &slab, &[], None, ed.tool.units);
        assert!(!f.typed(), "an untouched form is no edit");
        (f.case, f.value) = ("Snow".into(), "many".into());
        turn_form(&mut f, &wall);
        assert!(!f.open, "the wall has no form yet");
        assert_eq!(draft_count(&ed), 1);
        turn_form(&mut f, &slab);
        assert_eq!((f.case.as_str(), f.value.as_str()), ("Snow", "many"));
        FORM.with(|s| *s.borrow_mut() = f);
        assert!(!save_drafts(&mut ed, &cat), "no number");
        assert_eq!(targets(&ed.selection), slab);
        FORM.with(|s| {
            assert!(s.borrow().error.is_some());
            s.borrow_mut().value = "2".into();
        });
        assert!(save_drafts(&mut ed, &cat));
        assert_eq!(draft_count(&ed), 0);
        assert!(ed.model.load_rows(Some(&slab)).unwrap().iter().any(|r| r.case == "Snow"));
    }

    #[test]
    fn struct_loads_form_converts_units_and_refuses() {
        let on = vec![("slab".to_string(), 1), ("beam".to_string(), 2)];
        let mut f = Form { case: " Live ".into(), value: "62,5".into(), ..Form::default() };
        let set = build(&f, &on, Units::Imperial).unwrap();
        assert!((set.value - 62.5 * 47.880_259).abs() < 1e-6);
        assert_eq!((set.case.as_str(), set.targets.len(), set.src.as_str()), ("Live", 1, "manual"));
        for bad in ["-1", "0", "x"] {
            f.value = bad.into();
            assert_eq!(build(&f, &on, Units::Metric).err(), Some("struct_loads.err_number"), "{bad}");
        }
        (f.value, f.kind, f.at) = ("10".into(), 2, "3".into());
        let point = build(&f, &on, Units::Metric).unwrap();
        assert_eq!((point.value, point.place), (10_000.0, LoadPlace::Point { x: 3.0 }));
        assert_eq!(point.targets, vec![("beam".to_string(), 2)]);
    }

    #[test]
    fn struct_loads_labels_never_overlap() {
        let mut placed = vec![];
        for _ in 0..8 {
            if let Some(r) = free_box(&placed, Pos2::new(100.0, 100.0), Vec2::new(60.0, 16.0)) {
                assert!(!placed.iter().any(|p: &Rect| p.intersects(r)));
                placed.push(r);
            }
        }
        assert_eq!(placed.len(), 5);
    }
}
