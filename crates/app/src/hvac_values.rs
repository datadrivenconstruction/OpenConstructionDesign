// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The "Design values" window: what the program knows about each heating, ventilation and cooling
//! number, where it comes from, and the project's own value, which wins. Edits go through `run_op`.

use crate::fault::Said as _;
use std::collections::BTreeSet;
use std::sync::Arc;

use ddc_model::hvac_profile::{self as hvac, HvacField, HvacSource, HvacValue, Layer, Status};
use ddc_model::Model;
use ddc_ui::i18n::Catalog;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, field, Button, NumberFormat, TextField};
use ddc_ui::Theme;

use crate::editor::OpFn;
use crate::hvac_units::{self, HvacUnit};
use crate::shell::EditorApp;
use crate::ui_kit::KitScroll;
use crate::units::Units;

/// Widths in rows: the field's name, the value field, a dropdown.
const NAME_W: f32 = 7.0;
const VALUE_W: f32 = 7.5;
const PICK_W: f32 = 9.0;
/// Least height of the fields list, so a short screen still scrolls a usable strip.
const LEAST_LIST_H: f32 = 120.0;

#[derive(Default)]
pub struct HvacValues {
    pub open: bool,
    /// What the project says, per model revision and unit system.
    cache: Option<(u64, Units, Arc<Data>)>,
    /// Text of each value field.
    texts: Vec<String>,
    msg: Option<String>,
    /// The last room load run: model revision after it, and what it wrote or why not.
    pub(crate) loads: Option<(u64, Result<Arc<ddc_model::room_loads::LoadsWritten>, String>)>,
    /// Frames left in which the list scrolls to the room loads button.
    pub(crate) seek_loads: u8,
    /// The engineer's check of the stored heating loads and its fields.
    pub(crate) review: crate::room_loads::ReviewUi,
}

#[derive(Default)]
struct Data {
    /// Chosen country; empty: that of the norm pack.
    choice: String,
    country: String,
    fields: Vec<HvacField>,
    /// Engineer's check of the stored heating loads.
    review: Option<ddc_model::ReviewState>,
    /// Newest structural run with its check status.
    structural: Option<(String, ddc_model::ReviewState, String)>,
    /// Text keys of the warnings that belong to that run.
    warnings: Vec<&'static str>,
    /// Mode shapes of that run, when it has a modal analysis.
    modes: Option<Arc<crate::mode_shapes::Shapes>>,
}

pub(crate) enum Act {
    Op(OpFn),
    Url(String),
    RoomLoads,
}

pub(crate) fn op(f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> Act {
    Act::Op(OpFn(Arc::new(f)))
}

pub(crate) struct Cx<'a> {
    pub(crate) cat: &'a Catalog,
    pub(crate) th: &'a Theme,
    pub(crate) units: Units,
}

impl Cx<'_> {
    /// Wrapped text whose right-to-left lines read in the right order.
    pub(crate) fn text(&self, ui: &mut egui::Ui, text: &str, color: egui::Color32) -> egui::Response {
        widgets::text::state_label(ui, text, self.th.font(Role::Body), color)
    }
}

fn load(m: &Model) -> Result<Data, ddc_model::Error> {
    let mut d = Data {
        choice: m.hvac_country_choice()?,
        country: m.hvac_country()?,
        fields: vec![],
        review: m.review_items()?.into_iter().find(|i| i.scope == ddc_model::SCOPE_HEATING).map(|i| i.state),
        structural: None,
        warnings: vec![],
        modes: None,
    };
    for f in hvac::FIELDS.iter() {
        d.fields.push(m.hvac_field(f.key)?);
    }
    if let Some(r) = m.calc_runs()?.into_iter().next() {
        let scope = ddc_model::scope_run(r.id);
        let state = m.calc_run_review(&r)?;
        let blob = m.calc_blob(r.id, "modes")?;
        let notes = m.calc_run_notes(&r)?;
        let shapes = blob.and_then(|b| crate::mode_shapes::Shapes::parse(r.id, &b, &r.stats));
        d.modes = shapes.map(|mut s| {
            s.notes = notes;
            Arc::new(s)
        });
        d.warnings = m.calc_run_warnings(&r)?;
        d.structural = Some((scope, state, r.input_hash));
    }
    Ok(d)
}

impl HvacValues {
    /// Reads the project again on the next frame: a run was stored outside an edit.
    pub(crate) fn forget(&mut self) {
        self.cache = None;
    }
}

/// The project's own value of a field.
fn own(f: &HvacField) -> Option<&HvacValue> {
    f.values.first().filter(|v| v.layer == Layer::Project)
}

fn own_text(f: &HvacField, cx: &Cx) -> String {
    let u = hvac_units::of(f.field.unit, cx.units);
    own(f).map_or_else(String::new, |v| u.exact(v.value, &v.bound, cx.cat.lang))
}

/// Height the window opens with; a smaller screen bounds it.
const LAW_LIST_WINDOW_H: f32 = 720.0;

pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.hvac_values.open {
        return;
    }
    let mut w = std::mem::take(&mut app.hvac_values);
    let th = ddc_ui::theme::of(ctx);
    let mut acts: Vec<Act> = vec![];
    let mut open = true;
    {
        let cat = &app.sh.cat;
        let cx = Cx { cat, th: &th, units: crate::units::active_units() };
        let rev = app.ed.revision;
        if w.cache.as_ref().is_none_or(|c| (c.0, c.1) != (rev, cx.units)) {
            crate::modal_run::refresh_filters(&app.ed);
            match load(&app.ed.model) {
                Ok(d) => {
                    w.texts = d.fields.iter().map(|f| own_text(f, &cx)).collect();
                    w.cache = Some((rev, cx.units, Arc::new(d)));
                }
                Err(e) => w.msg = Some(crate::said(&e)),
            }
        }
        let title = cat.t("hvac_values.title");
        let wide = crate::ui_kit::DialogSize::Wide;
        crate::ui_kit::Dialog::new("hvac.values", title, wide)
            // law rows are tall with their notes: three need more than the class height
            .size([wide.size().x, LAW_LIST_WINDOW_H])
            .tall(LAW_LIST_WINDOW_H)
            .open(&mut open)
            .mirrored(cat.lang.is_rtl())
            .show(ctx, |ui| {
                // rows follow the side their column is aligned to
                let side = egui::Layout::top_down(side(cat));
                ui.with_layout(side, |ui| body(ui, &cx, &mut w, &mut acts));
            });
    }
    w.open = open;
    for act in acts {
        match act {
            Act::Op(f) => {
                w.msg = app.ed.run_op(f).err().map(|e| e.in_words());
                // an edit that changed nothing must still show what is stored
                w.cache = None;
            }
            Act::Url(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
            Act::RoomLoads => {
                let r = crate::room_loads::run(&mut app.ed, None);
                w.loads = Some((app.ed.revision, r));
                w.cache = None;
            }
        }
    }
    app.hvac_values = w;
}

/// The side a line starts at.
fn side(cat: &Catalog) -> egui::Align {
    match cat.lang.is_rtl() {
        true => egui::Align::Max,
        false => egui::Align::Min,
    }
}

fn body(ui: &mut egui::Ui, cx: &Cx, w: &mut HvacValues, acts: &mut Vec<Act>) {
    let Some(data) = w.cache.as_ref().map(|c| c.2.clone()) else {
        if let Some(m) = &w.msg {
            crate::ui_kit::error_note(ui, m);
        }
        return;
    };
    let s = cx.th.sem();
    ui.horizontal_wrapped(|ui| {
        country_pick(ui, cx, &data, acts);
        station_pick(ui, cx, &data, acts);
    });
    if let Some(m) = &w.msg {
        crate::ui_kit::error_note(ui, m);
    }
    cx.text(ui, &cx.cat.t("hvac_values.intro"), s.text_secondary);
    ui.separator();
    let revision = w.cache.as_ref().map_or(0, |c| c.0);
    // capped to the room the window has left: an unbounded area inside the dialog's own scroll
    // never scrolls itself, and the room-loads button below the fields stays out of reach
    let room = crate::ui_kit::room_left(ui).max(LEAST_LIST_H);
    egui::ScrollArea::vertical().id_salt("hvac_values").max_height(room).auto_shrink([false, false]).kit_show(ui, |ui| {
        for (k, f) in data.fields.iter().enumerate() {
            if let Some(text) = w.texts.get_mut(k) {
                row(ui, cx, f, text, &mut w.msg, acts);
            }
            ui.separator();
        }
        let mut run_it = false;
        w.review.state = data.review.clone();
        w.review.structural = data.structural.clone();
        w.review.warnings = data.warnings.clone();
        w.review.modes = data.modes.clone();
        crate::room_loads::section(ui, cx, &w.loads, revision, &mut run_it, &mut w.seek_loads, &mut w.review, acts);
        if run_it {
            acts.push(Act::RoomLoads);
        }
        ui.separator();
        footer(ui, cx, &data);
    });
}

/// Dropdown of the country; the first choice follows the norm pack.
fn country_pick(ui: &mut egui::Ui, cx: &Cx, d: &Data, acts: &mut Vec<Act>) {
    let cat = cx.cat;
    let mut ids: Vec<(String, &str)> = hvac::countries()
        .into_iter()
        .map(|id| (cat.t(&format!("hvac_values.country.{id}")), id))
        .collect();
    ids.sort();
    let mut items = vec![cat.t("hvac_values.country_auto")];
    items.extend(ids.iter().map(|(n, _)| n.clone()));
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut sel = ids.iter().position(|(_, id)| *id == d.choice).map_or(0, |k| k + 1);
    cx.text(ui, &cat.t("hvac_values.country_label"), cx.th.sem().text_secondary);
    let w = field::dropdown_want(ui, cx.th, &refs, cx.th.d().row * PICK_W);
    let r = ddc_ui::widgets::field::in_row_named(&cat.t("hvac_values.country_label"), || widgets::dropdown(ui, cx.th, "hvac_country", &mut sel, &refs, Some(w)));
    if r.changed() {
        let id = if sel == 0 { String::new() } else { ids[sel - 1].1.to_string() };
        acts.push(op(move |m| m.set_hvac_country(&id).map(|_| ())));
    }
}

/// Dropdown of weather stations; shown where the program has computed temperatures.
fn station_pick(ui: &mut egui::Ui, cx: &Cx, d: &Data, acts: &mut Vec<Act>) {
    let list = hvac::stations(&d.country);
    if list.is_empty() {
        return;
    }
    let mut items = vec![cx.cat.t("hvac_values.station_none")];
    items.extend(list.iter().map(|s| s.name.clone()));
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let now = d.fields.first().and_then(own).map_or("", |v| v.origin.as_str());
    let mut sel = list.iter().position(|s| s.name == now).map_or(0, |k| k + 1);
    cx.text(ui, &cx.cat.t("hvac_values.station"), cx.th.sem().text_secondary);
    let w = field::dropdown_want(ui, cx.th, &refs, cx.th.d().row * PICK_W);
    let r = ddc_ui::widgets::field::in_row_named(&cx.cat.t("hvac_values.station"), || widgets::dropdown(ui, cx.th, "hvac_station", &mut sel, &refs, Some(w)))
        .on_hover_text(cx.cat.t("hvac_values.station_tip"));
    if r.changed() {
        let id = if sel == 0 { String::new() } else { list[sel - 1].id.clone() };
        acts.push(op(move |m| m.set_hvac_station(&id)));
    }
}

/// One field: name, the project's own value, what the program knows.
fn row(
    ui: &mut egui::Ui,
    cx: &Cx,
    f: &HvacField,
    text: &mut String,
    msg: &mut Option<String>,
    acts: &mut Vec<Act>,
) {
    let (cat, th) = (cx.cat, cx.th);
    let unit = hvac_units::of(f.field.unit, cx.units);
    let row = th.d().row;
    let name = cat.t(&format!("hvac_values.f.{}", f.field.key));
    ui.horizontal_top(|ui| {
        let top = ((row - ui.text_style_height(&egui::TextStyle::Body)) * 0.5).max(0.0);
        let lr = column(ui, side(cat), row * NAME_W, |ui| {
            ui.add_space(top);
            cx.text(ui, &name, th.sem().text_primary)
        });
        column(ui, side(cat), row * VALUE_W, |ui| {
            let hint = cat.t("hvac_values.own_hint");
            let uname = unit.name(cat);
            let out = TextField::new(text)
                .id_salt(("hvac_value", f.field.key))
                .hint(&hint)
                .unit(&ddc_ui::rtl::display_for(&uname, cat.lang.is_rtl()))
                .width(row * VALUE_W)
                .labelled_by(lr.id, &name)
                .show(ui, th);
            if out.committed {
                match typed(text, f, &unit, cx) {
                    Ok(Some(act)) => {
                        *msg = None;
                        acts.push(act);
                    }
                    Ok(None) => *msg = None,
                    Err(e) => {
                        *msg = Some(e);
                        *text = own_text(f, cx);
                    }
                }
            }
            if own(f).is_some() {
                let tip = cat.t("hvac_values.clear_tip");
                let clear = cat.t("hvac_values.clear");
                if Button::quiet(&clear).small().tooltip(&tip, "").show(ui, th).clicked() {
                    let key = f.field.key;
                    acts.push(op(move |m| m.set_hvac_value(key, None).map(|_| ())));
                }
            }
        });
        ui.add_space(space::SM);
        ui.with_layout(egui::Layout::top_down(side(cat)), |ui| {
            if f.values.is_empty() {
                ui.add_space(top);
            }
            known(ui, cx, f, &unit, acts)
        });
    });
}

/// A column of fixed width whose content starts at the top.
pub(crate) fn column<R>(
    ui: &mut egui::Ui,
    side: egui::Align,
    w: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let layout = egui::Layout::top_down(side);
    ui.allocate_ui_with_layout(egui::vec2(w, 0.0), layout, |ui| {
        ui.set_width(w);
        add(ui)
    })
    .inner
}

/// What a finished edit does; `Err` is a message for the user.
fn typed(text: &str, f: &HvacField, unit: &HvacUnit, cx: &Cx) -> Result<Option<Act>, String> {
    let key = f.field.key;
    let t = text.trim();
    if t == own_text(f, cx) {
        return Ok(None);
    }
    if t.is_empty() {
        return Ok(Some(op(move |m| m.set_hvac_value(key, None).map(|_| ()))));
    }
    let (lo, hi) = (f.field.min, f.field.max);
    let range = || {
        cx.cat.tf(
            "hvac_values.bad",
            &[
                ("name", &cx.cat.t(&format!("hvac_values.f.{key}"))),
                ("min", &unit.exact(lo, ">=", cx.cat.lang)),
                ("max", &unit.exact(hi, "<=", cx.cat.lang)),
                ("unit", &unit.name(cx.cat)),
            ],
        )
    };
    let v = field::parse_number(t, NumberFormat::for_lang(cx.cat.lang)).ok_or_else(range)?;
    let v = unit.stored(v);
    // a limit typed as shown is the limit
    let slack = 1e-6 * (hi - lo);
    if !v.is_finite() || v < lo - slack || v > hi + slack {
        return Err(range());
    }
    let v = v.clamp(lo, hi);
    Ok(Some(op(move |m| m.set_hvac_value(key, Some(v)).map(|_| ()))))
}

/// "≥ 17.5 °C", "19 to 25 °C", "12.5 l/s".
fn sign(v: &HvacValue) -> &'static str {
    match v.bound.as_str() {
        ">=" => "≥\u{a0}",
        "<=" => "≤\u{a0}",
        ">" => ">\u{a0}",
        "<" => "<\u{a0}",
        _ => "",
    }
}

/// The number and the upper end of a range. Without a sign, outdoor air is a least amount and any
/// other range a band to stay in.
fn numbers(v: &HvacValue, unit: &HvacUnit, cat: &Catalog) -> (String, Option<String>) {
    let (lo, hi) = match (v.to, v.bound.as_str()) {
        (_, "") if v.unit.starts_with("m3") => (">=", ">="),
        (Some(_), "") => (">=", "<="),
        (_, b) => (b, b),
    };
    let n = unit.exact(v.value, lo, cat.lang);
    (n, v.to.map(|t| unit.exact(t, hi, cat.lang)))
}

fn value_text(v: &HvacValue, unit: &HvacUnit, cat: &Catalog) -> String {
    let (n, to) = numbers(v, unit, cat);
    let name = unit.name(cat);
    let sign = sign(v);
    match to {
        Some(t) => cat.tf("hvac_values.range", &[("a", &n), ("b", &t), ("unit", &name)]),
        None => format!("{sign}{n}\u{a0}{name}"),
    }
}

fn layer_text(v: &HvacValue, cat: &Catalog) -> String {
    let place = |id: &str| cat.t(&format!("hvac_values.country.{id}"));
    match v.layer {
        Layer::Project => cat.t("hvac_values.layer.project"),
        Layer::State | Layer::Country => place(&v.origin),
        Layer::Region => cat.t("hvac_values.layer.region"),
        Layer::Default => cat.t("hvac_values.layer.default"),
    }
}

fn status_key(s: Status) -> &'static str {
    match s {
        Status::Read => "hvac_values.status.read",
        Status::NotVerified => "hvac_values.status.not_verified",
        Status::Computed => "hvac_values.status.computed",
        Status::User => "hvac_values.status.user",
    }
}

/// Line under a number that was not checked against the official source.
fn unverified_key(v: &HvacValue) -> Option<&'static str> {
    (v.status == Status::NotVerified).then_some("hvac_values.not_verified_note")
}

/// Text beside a number taken from a law.
fn check_key(v: &HvacValue) -> Option<&'static str> {
    (v.status == Status::Read).then_some("hvac_values.check_law")
}

/// Number, unit and use, as pieces drawn one after another. In a right-to-left language one line
/// would swap "°C" and turn the sign of a limit around.
fn head_pieces(v: &HvacValue, unit: &HvacUnit, cat: &Catalog) -> Vec<String> {
    let applies =
        (!v.applies.is_empty()).then(|| cat.t(&format!("hvac_values.a.{}", v.applies)));
    if !cat.lang.is_rtl() {
        let head = value_text(v, unit, cat);
        return vec![match applies {
            Some(a) => format!("{head}, {a}"),
            None => head,
        }];
    }
    let (n, to) = numbers(v, unit, cat);
    let n = match to {
        Some(t) => format!("{n}\u{2013}{t}"),
        None => format!("{}{n}", sign(v)),
    };
    let name = unit.name(cat);
    let mut out = match ddc_ui::rtl::contains_rtl(&name) {
        true => vec![n, name],
        false => vec![format!("{n}\u{a0}{name}")],
    };
    out.extend(applies);
    out
}

/// In Arabic text the bidi rules keep slashes between digits, hyphens turn the date around.
pub(crate) fn date_text(d: &str, cat: &Catalog) -> String {
    match cat.lang.is_rtl() {
        true => d.replace('-', "/"),
        false => d.to_string(),
    }
}

/// The lines under a value. In a right-to-left language foreign names stand on a line of their own,
/// so that a law keeps its number in front and a clause its brackets.
fn origin_lines(v: &HvacValue, cat: &Catalog) -> Vec<String> {
    if !cat.lang.is_rtl() {
        return vec![origin_text(v, cat)];
    }
    let mut lines: Vec<(bool, String)> = Vec::new();
    for p in origin_parts(v, cat) {
        let rtl = ddc_ui::rtl::contains_rtl(&p);
        match lines.last_mut() {
            Some((r, l)) if *r == rtl => *l = format!("{l} · {p}"),
            _ => lines.push((rtl, p)),
        }
    }
    lines.into_iter().map(|l| l.1).collect()
}

fn origin_text(v: &HvacValue, cat: &Catalog) -> String {
    origin_parts(v, cat).join(" · ")
}

/// Place, document, clause, start date, how far the value was checked.
fn origin_parts(v: &HvacValue, cat: &Catalog) -> Vec<String> {
    let mut parts = vec![layer_text(v, cat)];
    if let Some(s) = &v.source {
        parts.extend([&s.title, &s.edition, &v.clause].into_iter().filter(|p| !p.is_empty()).cloned());
        if v.status == Status::Computed {
            parts.push(v.origin.clone());
        } else {
            parts.push(match &v.valid_from {
                Some(d) => cat.tf("hvac_values.from", &[("date", &date_text(d, cat))]),
                None => cat.t("hvac_values.from_unknown"),
            });
        }
        if v.status == Status::Read && !s.read_on.is_empty() {
            parts.push(cat.tf("hvac_values.read_on", &[("date", &date_text(&s.read_on, cat))]));
        }
    }
    parts
}

fn link(ui: &mut egui::Ui, cx: &Cx, s: &HvacSource, acts: &mut Vec<Act>) {
    let Some(url) = &s.url else { return };
    let label = cx.cat.t("hvac_values.open_page");
    let tip = format!("{}\n{url}", s.title);
    if Button::quiet(&label).small().tooltip(&tip, "").show(ui, cx.th).clicked() {
        acts.push(Act::Url(url.clone()));
    }
}

/// Text of a field without a value.
fn ask_key(f: &HvacField) -> &'static str {
    let page = f.links.first().is_some_and(|l| l.url.is_some());
    match (f.rule_not_shipped, page) {
        (true, true) => "hvac_values.ask_rule",
        (true, false) => "hvac_values.ask_document",
        (false, _) => "hvac_values.ask_unknown",
    }
}

fn known(ui: &mut egui::Ui, cx: &Cx, f: &HvacField, unit: &HvacUnit, acts: &mut Vec<Act>) {
    let (cat, s) = (cx.cat, cx.th.sem());
    for (k, v) in f.values.iter().enumerate() {
        ui.push_id(k, |ui| {
            ui.horizontal_wrapped(|ui| {
                for p in head_pieces(v, unit, cat) {
                    cx.text(ui, &p, s.text_primary);
                }
                let col = match v.status {
                    Status::NotVerified => s.warning,
                    _ => s.text_secondary,
                };
                // The note starts with the status words, so it stands in for the status label.
                match unverified_key(v) {
                    Some(key) => cx.text(ui, &cat.t(key), s.warning),
                    None => cx.text(ui, &cat.t(status_key(v.status)), col),
                };
                if let Some(src) = &v.source {
                    link(ui, cx, src, acts);
                }
            });
            if let Some(key) = check_key(v) {
                cx.text(ui, &cat.t(key), s.warning);
            }
            for l in origin_lines(v, cat) {
                cx.text(ui, &l, s.text_secondary);
            }
            if !v.note.is_empty() {
                cx.text(ui, &cat.t(&format!("hvac_values.n.{}", v.note)), s.text_secondary);
            }
        });
    }
    if !f.values.is_empty() {
        return;
    }
    cx.text(ui, &cat.t(ask_key(f)), s.warning);
    for (k, l) in f.links.iter().enumerate() {
        ui.push_id(("link", k), |ui| {
            ui.horizontal_wrapped(|ui| {
                cx.text(ui, &l.title, s.text_secondary);
                link(ui, cx, l, acts);
            });
        });
    }
}

/// Duct sizes, symbols, the lines the licences ask for, and that this replaces no engineer.
fn footer(ui: &mut egui::Ui, cx: &Cx, d: &Data) {
    let (cat, s) = (cx.cat, cx.th.sem());
    let line = |ui: &mut egui::Ui, t: String| {
        cx.text(ui, &t, s.text_secondary);
    };
    let sizes: Vec<String> = hvac::ROUND_DUCTS_MM
        .iter()
        .map(|mm| match cx.units {
            Units::Metric => crate::units::fmt_num_lang(f64::from(*mm), 0, cat.lang),
            Units::Imperial => crate::units::fmt_num_lang(f64::from(*mm) / 25.4, 1, cat.lang),
        })
        .collect();
    let unit = match cx.units {
        Units::Metric => cat.t("mep_units.unit.mm"),
        Units::Imperial => cat.t("mep_units.unit.in"),
    };
    line(ui, cat.tf("hvac_values.ducts", &[("sizes", &sizes.join("; ")), ("unit", &unit)]));
    line(ui, cat.t("hvac_values.symbols"));
    let lines: BTreeSet<&str> = d
        .fields
        .iter()
        .flat_map(|f| f.values.iter())
        .filter_map(|v| v.source.as_ref())
        .map(|s| s.attribution.as_str())
        .filter(|a| !a.is_empty())
        .collect();
    for a in lines {
        line(ui, a.to_string());
    }
    line(ui, cat.t("hvac_values.engineer"));
    ui.add_space(space::SM);
}

/// The window as the layout contract opens it: a country with values, gaps and a station.
#[cfg(test)]
pub(crate) fn open_for_layout(app: &mut EditorApp, country: &'static str) {
    app.ed.run_op(OpFn(Arc::new(move |m| m.set_hvac_country(country).map(|_| ())))).unwrap();
    app.ed.project.mark_clean(&app.ed.model);
    app.hvac_values.open = true;
}

#[cfg(test)]
#[path = "hvac_values_tests.rs"]
mod tests;
