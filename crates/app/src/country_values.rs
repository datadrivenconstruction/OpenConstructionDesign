// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The "Country rules" window: what the program knows of the project's country for structures,
//! building design and drawings, where each value comes from, and the project's own value, which
//! wins. Edits go through `run_op`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ddc_model::country_profile::{self as country, CountryField, CountryValue, Field, Layer, Shape, Topic, Val};
use ddc_model::Model;
use ddc_ui::i18n::Catalog;
use ddc_ui::theme::space;
use ddc_ui::widgets::{self, field, Button, NumberFormat, TextField};
use ddc_ui::Theme;

use crate::hvac_values::{column, date_text, op, Act, Cx};
use crate::shell::EditorApp;
use crate::units::{fmt_num_lang, Units, INCH};

/// Widths in rows: the field's name, the value field, the country dropdown.
const NAME_W: f32 = 7.0;
const VALUE_W: f32 = 7.5;
const PICK_W: f32 = 9.0;

#[derive(Default)]
pub struct CountryValues {
    pub open: bool,
    topic: usize,
    /// What the project says, per model revision, unit system and topic.
    cache: Option<((u64, Units, usize), Arc<Data>)>,
    /// Text of each value field.
    texts: Vec<String>,
    msg: Option<String>,
    /// A press on a button of the office file, done after the window is drawn.
    file: Option<Office>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Office {
    Save,
    Load,
}

/// Largest office file that is read.
const OFFICE_MAX: u64 = 1 << 20;

#[derive(Default)]
struct Data {
    country: String,
    /// How many values of all sections the project states itself.
    own: usize,
    fields: Vec<CountryField>,
    /// Key of the line that says what the section lacks.
    note: Option<&'static str>,
}

/// What a section without any number says about itself: norms are named, or nothing is known. Read
/// off the values, so it goes when a number is added; the user's own values do not count.
fn lack_note(country: &str, topic: Topic, fields: &[CountryField]) -> Option<&'static str> {
    if country.is_empty() || topic != Topic::Structure {
        return None;
    }
    let mut known = fields.iter().flat_map(|f| &f.values).filter(|v| v.layer != Layer::Project).peekable();
    let named = known.peek().is_some() || fields.iter().any(|f| !f.links.is_empty());
    if known.any(|v| matches!(v.value, Val::Num(_))) {
        return None;
    }
    Some(if named { "country.norms_only" } else { "country.no_norms" })
}

/// Name of a country or state the program has rules for.
pub fn country_name(cat: &Catalog, id: &str) -> String {
    let key = format!("hvac_values.country.{id}");
    match cat.t(&key) {
        t if t == key => cat.t(&format!("country.name.{id}")),
        t => t,
    }
}

/// Dropdown of all countries by name, "none" first; `Some` when another one was picked.
pub fn pick(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, salt: &str, now: &str, w: f32) -> Option<String> {
    let mut ids: Vec<(String, String)> =
        country::countries().into_iter().map(|id| (country_name(cat, &id), id)).collect();
    ids.sort();
    let none = cat.t("country.none");
    let items: Vec<&str> = std::iter::once(none.as_str()).chain(ids.iter().map(|c| c.0.as_str())).collect();
    let mut sel = ids.iter().position(|c| c.1 == now).map_or(0, |k| k + 1);
    let r = widgets::dropdown(ui, th, salt, &mut sel, &items, Some(w)).on_hover_text(cat.t("country.tip"));
    r.changed().then(|| sel.checked_sub(1).map_or_else(String::new, |k| ids[k].1.clone()))
}

/// Button of the project data that opens the window.
pub fn open_button(ui: &mut egui::Ui, th: &Theme, cat: &Catalog) -> bool {
    let (label, tip) = (cat.t("country.open"), cat.t("country.open_tip"));
    Button::secondary(&label).tooltip(&tip, "").show(ui, th).clicked()
}

/// What a form says when values of paid standards are missing, with their documents.
pub fn need_text(cat: &Catalog, keys: &[&'static str]) -> String {
    let docs: Vec<&str> = keys.iter().filter_map(|k| country::document(k)).collect();
    need_docs(cat, &docs)
}

/// The same for documents by name.
pub fn need_docs(cat: &Catalog, docs: &[&str]) -> String {
    cat.tf("country.need", &[("docs", &docs.join("; "))])
}

/// `text` as a note with a button; true when the button that opens the values was pressed.
pub fn need_note(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, text: String) -> bool {
    let text = egui::RichText::new(text).color(th.sem().warning);
    ui.add(egui::Label::new(text).wrap());
    let (label, tip) = (cat.t("country.need_open"), cat.t("country.open_tip"));
    Button::secondary(&label).small().tooltip(&tip, "").show(ui, th).clicked()
}

/// How a stored unit is shown: factor, digits, key of its name; no key, no name.
fn unit(stored: &str, u: Units) -> (f64, usize, &'static str) {
    let lbf = 0.004_448_221_615_26; // kN
    let ft = 12.0 * INCH;
    match (stored, u) {
        ("m", Units::Metric) => (1.0, 3, "country.unit.m"),
        ("m", Units::Imperial) => (1.0 / INCH, 2, "country.unit.in"),
        ("mm", Units::Metric) => (1.0, 1, "mep_units.unit.mm"),
        ("mm", Units::Imperial) => (0.001 / INCH, 3, "country.unit.in"),
        ("m2", Units::Metric) => (1.0, 2, "country.unit.m2"),
        ("m2", Units::Imperial) => (1.0 / (ft * ft), 1, "country.unit.ft2"),
        ("m/s", Units::Metric) => (1.0, 2, "country.unit.ms"),
        ("m/s", Units::Imperial) => (3600.0 / (5280.0 * ft), 1, "country.unit.mph"),
        ("kN", Units::Metric) => (1.0, 3, "country.unit.kn"),
        ("kN", Units::Imperial) => (1.0 / lbf, 0, "country.unit.lbf"),
        ("kN/m", Units::Metric) => (1.0, 3, "country.unit.knm"),
        ("kN/m", Units::Imperial) => (ft / lbf, 1, "country.unit.plf"),
        ("kN/m2", Units::Metric) => (1.0, 3, "country.unit.knm2"),
        ("kN/m2", Units::Imperial) => (ft * ft / lbf, 1, "country.unit.psf"),
        ("kN/m3", Units::Metric) => (1.0, 2, "country.unit.knm3"),
        ("kN/m3", Units::Imperial) => (ft * ft * ft / lbf, 1, "country.unit.pcf"),
        ("N/mm2", Units::Metric) => (1.0, 1, "country.unit.nmm2"),
        ("N/mm2", Units::Imperial) => (INCH * INCH * 1000.0 / lbf, 0, "country.unit.psi"),
        ("min", _) => (1.0, 0, "country.unit.min"),
        ("year", _) => (1.0, 0, "country.unit.year"),
        ("diameters", _) => (1.0, 1, "country.unit.diameters"),
        ("g", _) => (1.0, 3, "country.unit.g"),
        ("s", _) => (1.0, 2, "country.unit.s"),
        ("%", _) => (1.0, 2, "country.unit.percent"),
        ("deg", _) => (1.0, 1, "country.unit.deg"),
        ("dB", _) => (1.0, 1, "country.unit.db"),
        ("A", _) => (1.0, 1, "country.unit.a"),
        _ => (1.0, 4, ""),
    }
}

fn unit_name(f: &Field, cx: &Cx) -> String {
    match unit(f.unit, cx.units).2 {
        "" => String::new(),
        k => cx.cat.t(k),
    }
}

/// Number in the project's units, without closing zeros. A number that a conversion made endless
/// is rounded to the safe side of its `bound`, so a limit never reads looser than it is.
fn num(x: f64, bound: &str, f: &Field, cx: &Cx) -> String {
    let (k, most, _) = unit(f.unit, cx.units);
    let v = x * k;
    let exact = |v: f64| {
        (0..=6usize).find(|d| {
            let p = 10f64.powi(*d as i32);
            ((v * p).round() / p - v).abs() < 1e-9 * v.abs().max(1.0)
        })
    };
    if let Some(d) = exact(v) {
        return fmt_num_lang(v, d, cx.cat.lang);
    }
    let p = 10f64.powi(most as i32);
    let v = match bound {
        ">=" | ">" => (v * p).ceil() / p,
        "<=" | "<" => (v * p).floor() / p,
        _ => (v * p).round() / p,
    };
    fmt_num_lang(v, exact(v).unwrap_or(most), cx.cat.lang)
}

/// A word or list item of a file in the language of the window.
fn word(w: &str, cat: &Catalog) -> String {
    let key = format!("country.word.{w}");
    match cat.t(&key) {
        t if t == key => w.to_string(),
        t => t,
    }
}

fn own(f: &CountryField) -> Option<&CountryValue> {
    f.values.first().filter(|v| v.layer == Layer::Project)
}

fn round_to(x: f64, digits: usize) -> f64 {
    let p = 10f64.powi(digits as i32);
    (x * p).round() / p
}

/// A table column as it is typed: `size=value; size=value`.
fn pairs_text(rows: &[(f64, f64)], cx: &Cx) -> String {
    let digits = |x: f64| (0..6usize).find(|d| (x - round_to(x, *d)).abs() < 1e-9).unwrap_or(6);
    let n = |x: f64| fmt_num_lang(x, digits(x), cx.cat.lang);
    rows.iter().map(|r| format!("{}={}", n(r.0), n(r.1))).collect::<Vec<_>>().join("; ")
}

fn own_text(f: &CountryField, cx: &Cx) -> String {
    let v = own(f).map(|v| &v.value);
    if let (Shape::Pairs(..), Some(rows)) = (f.field.shape, v.and_then(Val::pairs)) {
        return pairs_text(&rows, cx);
    }
    match v {
        Some(Val::Num(x)) => num(*x, "", f.field, cx),
        Some(Val::Word(w)) => w.clone(),
        Some(Val::List(l)) => l.join("; "),
        None => String::new(),
    }
}

fn load(m: &Model, topic: Topic) -> Result<Data, ddc_model::Error> {
    let mut d = Data { country: m.project_country()?, own: m.own_country_values()?.len(), ..Data::default() };
    for f in topic.fields() {
        d.fields.push(m.country_field(f.key)?);
    }
    d.note = lack_note(&d.country, topic, &d.fields);
    Ok(d)
}

pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.country_values.open {
        return;
    }
    let mut w = std::mem::take(&mut app.country_values);
    let th = ddc_ui::theme::of(ctx);
    let mut acts: Vec<Act> = vec![];
    let mut open = true;
    {
        let cat = &app.sh.cat;
        let cx = Cx { cat, th: &th, units: crate::units::active_units() };
        w.topic = w.topic.min(Topic::ALL.len() - 1);
        let at = (app.ed.revision, cx.units, w.topic);
        if w.cache.as_ref().is_none_or(|c| c.0 != at) {
            match load(&app.ed.model, Topic::ALL[w.topic]) {
                Ok(d) => {
                    w.texts = d.fields.iter().map(|f| own_text(f, &cx)).collect();
                    w.cache = Some((at, Arc::new(d)));
                }
                Err(e) => w.msg = Some(e.to_string()),
            }
        }
        crate::ui_kit::Dialog::new("country.values", cat.t("country.title"), crate::ui_kit::DialogSize::Wide)
            .open(&mut open)
            .show(ctx, |ui| body(ui, &cx, &mut w, &mut acts));
    }
    w.open = open;
    for act in acts {
        match act {
            Act::Op(f) => {
                w.msg = app.ed.run_op(f).err().map(|e| e.to_string());
                // an edit that changed nothing must still show what is stored
                w.cache = None;
            }
            Act::Url(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
            // room loads run from the Design values window only
            Act::RoomLoads => {}
        }
    }
    let file = w.file.take();
    app.country_values = w;
    match file {
        Some(Office::Save) => save_office(app),
        Some(Office::Load) => load_office(app),
        None => {}
    }
}

/// The project's own values as the text of an office file.
fn office_text(own: &BTreeMap<&'static str, Val>) -> String {
    let values: BTreeMap<&str, serde_json::Value> = own.iter().map(|(k, v)| (*k, v.json())).collect();
    format!("{:#}\n", serde_json::json!({ "country_values": values }))
}

/// The values of an office file; `None` when it is none.
fn office_values(text: &str) -> Option<BTreeMap<String, serde_json::Value>> {
    let mut j: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    serde_json::from_value(j.get_mut("country_values")?.take()).ok()
}

fn save_office(app: &mut EditorApp) {
    let text = match app.ed.model.own_country_values() {
        Ok(own) => office_text(&own),
        Err(e) => {
            app.country_values.msg = Some(e.to_string());
            return;
        }
    };
    crate::file_pick::Dlg::new()
        .add_filter("JSON", &["json"])
        .set_file_name("country-values.json")
        .save_file_then(app, move |app, path| {
            let Some(p) = path else { return };
            app.country_values.msg = ddc_model::fs::write(&p, text).err().map(|e| e.to_string());
        });
}

fn load_office(app: &mut EditorApp) {
    crate::file_pick::Dlg::new().add_filter("JSON", &["json"]).pick_file_then(app, |app, path| {
        let Some(p) = path else { return };
        let small = ddc_model::fs::metadata(&p).is_ok_and(|m| m.len() <= OFFICE_MAX);
        let text = small.then(|| ddc_model::fs::read_to_string(&p).ok()).flatten();
        let values = text.and_then(|t| office_values(&t));
        app.country_values.msg = match values {
            Some(v) => take_office(app, v),
            None => Some(app.sh.cat.t("country.file_bad")),
        };
        app.country_values.cache = None;
    });
}

/// Takes the values over in one undo step; the reason when they are refused.
fn take_office(app: &mut EditorApp, values: BTreeMap<String, serde_json::Value>) -> Option<String> {
    let Act::Op(f) = op(move |m| m.set_country_values(&values).map(|_| ())) else { return None };
    app.ed.run_op(f).err().map(|e| e.to_string())
}

fn body(ui: &mut egui::Ui, cx: &Cx, w: &mut CountryValues, acts: &mut Vec<Act>) {
    let s = cx.th.sem();
    let Some(data) = w.cache.as_ref().map(|c| c.1.clone()) else {
        if let Some(m) = &w.msg {
            crate::ui_kit::error_note(ui, m);
        }
        return;
    };
    ui.horizontal_wrapped(|ui| {
        cx.text(ui, &cx.cat.t("hvac_values.country_label"), s.text_secondary);
        let width = cx.th.d().row * PICK_W;
        if let Some(id) = pick(ui, cx.th, cx.cat, "country_values", &data.country, width) {
            acts.push(op(move |m| m.set_project_country(&id).map(|_| ())));
        }
        let names = Topic::ALL.map(|t| cx.cat.t(&format!("country.topic.{}", t.name())));
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let width = field::dropdown_want(ui, cx.th, &names, cx.th.d().row * PICK_W);
        if widgets::dropdown(ui, cx.th, "country_topic", &mut w.topic, &names, Some(width)).changed() {
            w.msg = None;
        }
        let (save, tip) = (cx.cat.t("country.file_save"), cx.cat.t("country.file_save_tip"));
        let r = ui.add_enabled_ui(data.own > 0, |ui| Button::quiet(&save).tooltip(&tip, "").show(ui, cx.th)).inner;
        if r.clicked() {
            w.file = Some(Office::Save);
        }
        let (load, tip) = (cx.cat.t("country.file_load"), cx.cat.t("country.file_load_tip"));
        if Button::quiet(&load).tooltip(&tip, "").show(ui, cx.th).clicked() {
            w.file = Some(Office::Load);
        }
    });
    if let Some(m) = &w.msg {
        crate::ui_kit::error_note(ui, m);
    }
    cx.text(ui, &cx.cat.t("hvac_values.intro"), s.text_secondary);
    if data.country.is_empty() {
        cx.text(ui, &cx.cat.t("country.no_country"), s.text_secondary);
    }
    if let Some(k) = data.note {
        let section = cx.cat.t(&format!("country.topic.{}", Topic::Structure.name()));
        cx.text(ui, &cx.cat.tf(k, &[("section", &section)]), s.warning);
    }
    ui.separator();
    egui::ScrollArea::vertical().id_salt(("country_values", w.topic)).auto_shrink([false, false]).show(ui, |ui| {
        for (f, text) in data.fields.iter().zip(&mut w.texts) {
            row(ui, cx, f, text, &mut w.msg, acts);
            ui.separator();
        }
        footer(ui, cx, &data);
    });
}

/// One field: name, the project's own value, what the program knows.
fn row(
    ui: &mut egui::Ui,
    cx: &Cx,
    f: &CountryField,
    text: &mut String,
    msg: &mut Option<String>,
    acts: &mut Vec<Act>,
) {
    let (cat, th) = (cx.cat, cx.th);
    let key = f.field.key;
    let row = th.d().row;
    let name = cat.t(&format!("country.field.{key}"));
    ui.horizontal_top(|ui| {
        let top = ((row - ui.text_style_height(&egui::TextStyle::Body)) * 0.5).max(0.0);
        let lr = column(ui, egui::Align::Min, row * NAME_W, |ui| {
            ui.add_space(top);
            cx.text(ui, &name, th.sem().text_primary)
        });
        column(ui, egui::Align::Min, row * VALUE_W, |ui| {
            if let Shape::Word(words) = f.field.shape {
                word_pick(ui, cx, f, words, acts);
                return;
            }
            let hint = match f.field.shape {
                Shape::Pairs(..) => cat.t("country.pairs_hint"),
                _ => cat.t("hvac_values.own_hint"),
            };
            let uname = unit_name(f.field, cx);
            let shown = ddc_ui::rtl::display_for(&uname, cat.lang.is_rtl());
            let out = TextField::new(text)
                .id_salt(("country_value", key))
                .hint(&hint)
                .unit(&shown)
                .width(row * VALUE_W)
                .labelled_by(lr.id, &name)
                .show(ui, th);
            if out.committed {
                *msg = None;
                match typed(text, f, cx) {
                    Ok(act) => acts.extend(act),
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
                    acts.push(op(move |m| m.set_country_value(key, None).map(|_| ())));
                }
            }
        });
        ui.add_space(space::SM);
        ui.vertical(|ui| {
            if f.values.is_empty() {
                ui.add_space(top);
            }
            known(ui, cx, f, acts)
        });
    });
}

/// Dropdown of a field of words; the first choice is the country's value.
fn word_pick(ui: &mut egui::Ui, cx: &Cx, f: &CountryField, words: &'static [&'static str], acts: &mut Vec<Act>) {
    let key = f.field.key;
    let mut items = vec![cx.cat.t("country.as_country")];
    items.extend(words.iter().map(|w| word(w, cx.cat)));
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let now = own(f).and_then(|v| v.value.as_word());
    let mut sel = words.iter().position(|w| Some(*w) == now).map_or(0, |k| k + 1);
    let r = widgets::dropdown(ui, cx.th, ("country_value", key), &mut sel, &refs, Some(cx.th.d().row * VALUE_W));
    if r.changed() {
        let v = sel.checked_sub(1).map(|k| words[k]);
        acts.push(op(move |m| m.set_country_value(key, v.map(|w| Val::Word(w.into()))).map(|_| ())));
    }
}

/// What a finished edit does; `Err` is a message for the user.
fn typed(text: &str, f: &CountryField, cx: &Cx) -> Result<Option<Act>, String> {
    let key = f.field.key;
    let t = text.trim();
    if t == own_text(f, cx) {
        return Ok(None);
    }
    if t.is_empty() {
        return Ok(Some(op(move |m| m.set_country_value(key, None).map(|_| ()))));
    }
    let name = cx.cat.t(&format!("country.field.{key}"));
    let v = match f.field.shape {
        Shape::Num(lo, hi) => {
            let range = || {
                let (min, max) = (num(lo, ">=", f.field, cx), num(hi, "<=", f.field, cx));
                let unit = unit_name(f.field, cx);
                let args = [("name", name.as_str()), ("min", &min), ("max", &max), ("unit", &unit)];
                cx.cat.tf("hvac_values.bad", &args).trim_end().to_string()
            };
            let x = field::parse_number(t, NumberFormat::for_lang(cx.cat.lang)).ok_or_else(range)?;
            let x = x / unit(f.field.unit, cx.units).0;
            // the shown limits are rounded, so a limit typed as shown is the limit
            let slack = 1e-3 * (hi - lo);
            if !x.is_finite() || x < lo - slack || x > hi + slack {
                return Err(range());
            }
            Val::Num(x.clamp(lo, hi))
        }
        Shape::Pairs(..) => {
            let nf = NumberFormat::for_lang(cx.cat.lang);
            let one = |i: &str| {
                let (x, y) = i.split_once('=')?;
                Some((field::parse_number(x.trim(), nf)?, field::parse_number(y.trim(), nf)?))
            };
            let rows = t.split(';').filter(|i| !i.trim().is_empty()).map(one).collect::<Option<Vec<_>>>();
            rows.map(|r| Val::from_pairs(&r))
                .filter(|v| country::fits(f.field, v))
                .ok_or_else(|| cx.cat.tf("country.bad_pairs", &[("name", &name)]))?
        }
        _ => {
            let items: Vec<String> = t.split(';').map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).collect();
            if items.is_empty() || items.len() > 64 || t.chars().count() > 500 {
                return Err(cx.cat.tf("country.bad_list", &[("name", &name)]));
            }
            Val::List(items)
        }
    };
    Ok(Some(op(move |m| m.set_country_value(key, Some(v.clone())).map(|_| ()))))
}

fn sign(v: &CountryValue) -> &'static str {
    match v.bound.as_str() {
        ">=" => "≥\u{a0}",
        "<=" => "≤\u{a0}",
        ">" => ">\u{a0}",
        "<" => "<\u{a0}",
        _ => "",
    }
}

fn unit_is_inch(f: &Field, cx: &Cx) -> bool {
    unit(f.unit, cx.units).2 == "country.unit.in"
}

fn printed_digits(x: f64) -> usize {
    (0..4usize).find(|d| (x * 10f64.powi(*d as i32)).fract() == 0.0).unwrap_or(4)
}

fn value_text(v: &CountryValue, f: &Field, cx: &Cx) -> String {
    let name = unit_name(f, cx);
    let unit = |t: String| if name.is_empty() { t } else { format!("{t}\u{a0}{name}") };
    match &v.value {
        Val::Num(x) => match v.to {
            Some(t) => unit(format!("{}\u{2013}{}", num(*x, ">=", f, cx), num(t, "<=", f, cx))),
            None => {
                let inch = unit_is_inch(f, cx);
                // the source's own inches, which the stored metres only come near to
                let n = match v.orig.as_ref().filter(|o| inch && o.unit == "in") {
                    Some(o) => fmt_num_lang(o.value, printed_digits(o.value), cx.cat.lang),
                    None => num(*x, &v.bound, f, cx),
                };
                format!("{}{}", sign(v), unit(n))
            }
        },
        Val::Word(w) => format!("{}{}", sign(v), word(w, cx.cat)),
        Val::List(_) if matches!(f.shape, Shape::Pairs(..)) => {
            unit(pairs_text(&v.value.pairs().unwrap_or_default(), cx))
        }
        // the numbers of a list are printed as the source has them
        Val::List(l) => {
            let l: Vec<String> = l.iter().map(|i| word(i, cx.cat)).collect();
            let list = l.join(", ");
            match f.unit {
                "mm" => format!("{list}\u{a0}{}", cx.cat.t("mep_units.unit.mm")),
                "N/mm2" => format!("{list}\u{a0}{}", cx.cat.t("country.unit.nmm2")),
                _ => list,
            }
        }
    }
}

fn layer_text(v: &CountryValue, cat: &Catalog) -> String {
    match v.layer {
        Layer::Project => cat.t("hvac_values.layer.project"),
        Layer::Region => cat.t("hvac_values.layer.region"),
        _ => country_name(cat, &v.origin),
    }
}

/// Number, zone, use and note, one after another: in a right-to-left language one line would turn
/// the sign of a limit around.
fn head_pieces(v: &CountryValue, f: &Field, cx: &Cx) -> Vec<String> {
    let mut out = vec![value_text(v, f, cx)];
    if !v.applies.is_empty() {
        out.push(cx.cat.t(&format!("country.applies.{}", v.applies)));
    }
    if !v.zone.is_empty() {
        out.push(v.zone.clone());
    }
    if !v.note.is_empty() {
        out.push(cx.cat.t(&format!("country.note.{}", v.note)));
    }
    if country::rules::checkable(f, v) {
        out.push(cx.cat.t("country.checked"));
    }
    match cx.cat.lang.is_rtl() {
        true => out,
        false => vec![out.join("; ")],
    }
}

/// Place, document, clause, start date and the day it was read.
fn origin_parts(v: &CountryValue, cat: &Catalog) -> Vec<String> {
    let mut parts = vec![layer_text(v, cat)];
    if let Some(s) = &v.source {
        parts.extend([&s.title, &s.edition, &v.clause].into_iter().filter(|p| !p.is_empty()).cloned());
        parts.push(match &v.valid_from {
            Some(d) => cat.tf("hvac_values.from", &[("date", &date_text(d, cat))]),
            None => cat.t("hvac_values.from_unknown"),
        });
        parts.push(cat.tf("hvac_values.read_on", &[("date", &date_text(&s.read_on, cat))]));
    }
    parts
}

/// The lines under a value; in a right-to-left language foreign names stand on their own line.
fn origin_lines(v: &CountryValue, cat: &Catalog) -> Vec<String> {
    if !cat.lang.is_rtl() {
        return vec![origin_parts(v, cat).join(" · ")];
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

fn link(ui: &mut egui::Ui, cx: &Cx, s: &country::Source, acts: &mut Vec<Act>) {
    let Some(url) = &s.url else { return };
    let label = cx.cat.t("hvac_values.open_page");
    let tip = format!("{}\n{url}", s.title);
    if Button::quiet(&label).small().tooltip(&tip, "").show(ui, cx.th).clicked() {
        acts.push(Act::Url(url.clone()));
    }
}

/// Text of a field without a value.
fn ask_key(f: &CountryField) -> &'static str {
    let page = f.links.first().is_some_and(|l| l.url.is_some());
    match (f.rule_not_shipped, page) {
        (true, true) => "hvac_values.ask_rule",
        (true, false) => "hvac_values.ask_document",
        (false, _) => "hvac_values.ask_unknown",
    }
}

fn known(ui: &mut egui::Ui, cx: &Cx, f: &CountryField, acts: &mut Vec<Act>) {
    let s = cx.th.sem();
    for (k, v) in f.values.iter().enumerate() {
        ui.push_id(k, |ui| {
            ui.horizontal_wrapped(|ui| {
                for p in head_pieces(v, f.field, cx) {
                    cx.text(ui, &p, s.text_primary);
                }
                if let Some(src) = &v.source {
                    link(ui, cx, src, acts);
                }
            });
            for l in origin_lines(v, cx.cat) {
                cx.text(ui, &l, s.text_secondary);
            }
        });
    }
    if !f.values.is_empty() {
        return;
    }
    if let Some(doc) = country::document(f.field.key) {
        cx.text(ui, &cx.cat.t("hvac_values.ask_document"), s.warning);
        cx.text(ui, doc, s.text_secondary);
        return;
    }
    cx.text(ui, &cx.cat.t(ask_key(f)), if f.rule_not_shipped { s.warning } else { s.text_secondary });
    // Where the project finds the value, for fields the program never fills itself.
    let hint_key = format!("country.hint.{}", f.field.key);
    let hint = cx.cat.t(&hint_key);
    if hint != hint_key {
        cx.text(ui, &hint, s.text_secondary);
    }
    for (k, l) in f.links.iter().enumerate() {
        ui.push_id(("link", k), |ui| {
            ui.horizontal_wrapped(|ui| {
                cx.text(ui, &l.title, s.text_secondary);
                link(ui, cx, l, acts);
            });
        });
    }
}

/// The lines the licences ask for, and that this replaces no engineer.
fn footer(ui: &mut egui::Ui, cx: &Cx, d: &Data) {
    let s = cx.th.sem();
    let lines: BTreeSet<&str> = d
        .fields
        .iter()
        .flat_map(|f| f.values.iter())
        .filter_map(|v| v.source.as_ref())
        .map(|s| s.attribution.as_str())
        .filter(|a| !a.is_empty())
        .collect();
    for a in lines {
        cx.text(ui, a, s.text_secondary);
    }
    cx.text(ui, &cx.cat.t("country.engineer"), s.text_secondary);
    ui.add_space(space::SM);
}

/// The window open on the values of paid standards.
pub(crate) fn open_standards(app: &mut EditorApp) {
    open_on(app, Topic::Standards as usize);
}

/// The window open on `topic`, for the screenshot script.
pub(crate) fn open_on(app: &mut EditorApp, topic: usize) {
    app.country_values = CountryValues { open: true, topic, ..Default::default() };
}

/// The window as the layout contract opens it.
#[cfg(test)]
pub(crate) fn open_for_layout(app: &mut EditorApp, id: &'static str, topic: usize) {
    if !id.is_empty() {
        app.ed.run_op(crate::editor::OpFn(Arc::new(move |m| m.set_project_country(id).map(|_| ())))).unwrap();
    }
    app.ed.project.mark_clean(&app.ed.model);
    app.country_values = CountryValues { open: true, topic, ..Default::default() };
}

#[cfg(test)]
#[path = "country_values_tests.rs"]
mod tests;
