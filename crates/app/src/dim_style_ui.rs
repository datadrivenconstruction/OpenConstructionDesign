// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Styles of the selected dimensions and the text size of the selected notes in Properties: the
//! style is given to all of them at once, and a change of the style changes everything that wears
//! it. Each choice is one undo step.

use crate::fault::Said as _;
use std::collections::BTreeSet;
use std::sync::Arc;

use ddc_model::{DimEnds, DimStyle, DimUnits, TextStyle};

use crate::editor::{Editor, OpFn, Sel};
use crate::status::Severity;
use crate::ui_kit::{self, NumKind};

/// Rounding steps offered, mm.
const ROUND: [f64; 6] = [0.1, 1.0, 5.0, 10.0, 50.0, 100.0];

fn t(k: &str) -> String {
    crate::tr(k, &[])
}

fn mm(v: f64) -> String {
    format!("{}\u{a0}{}", crate::units::fmt_num(v, crate::units::decimals_of(v)), t("annot_text.unit.mm"))
}

/// What the panel shows of the selection, read once per state of the model.
#[derive(Clone, Default)]
struct Seen {
    dims: Vec<i64>,
    chains: Vec<i64>,
    texts: Vec<i64>,
    dim_styles: Vec<DimStyle>,
    text_styles: Vec<TextStyle>,
    dim_worn: BTreeSet<Option<i64>>,
    text_worn: BTreeSet<Option<i64>>,
    /// Everything in the project that wears the one style shown: dimensions, outer chains of views.
    /// Dimensions, views, view templates.
    dim_users: (usize, usize, usize),
    text_users: usize,
}

fn one(worn: &BTreeSet<Option<i64>>) -> Option<i64> {
    if worn.len() == 1 { worn.first().copied().flatten() } else { None }
}

fn read(ed: &Editor, dims: &[i64]) -> Result<Seen, ddc_model::Error> {
    let m = &ed.model;
    let annos: Vec<i64> = ed.selection.iter().filter_map(|s| if let Sel::Anno(id) = s { Some(*id) } else { None }).collect();
    let (texts, chains) = m.annos_with_text(&annos)?;
    if dims.is_empty() && texts.is_empty() && chains.is_empty() {
        return Ok(Seen::default());
    }
    let dim_worn = m.dim_styles_of(dims, &chains)?;
    let text_worn = m.text_styles_of(&texts)?;
    Ok(Seen {
        dim_users: one(&dim_worn).map_or(Ok((0, 0, 0)), |i| m.dim_style_users(i))?,
        text_users: one(&text_worn).map_or(Ok(0), |i| m.text_style_users(i))?,
        dims: dims.to_vec(),
        chains,
        texts,
        dim_styles: m.dim_styles()?,
        text_styles: m.text_styles()?,
        dim_worn,
        text_worn,
    })
}

fn run(ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
    if let Err(e) = ed.run_op(OpFn(Arc::new(f))) {
        ed.say(Severity::Refusal, crate::tr("dims.err", &[("e", &e.in_words())]));
    }
}

/// The blocks for the selected dimensions `dims` of the shown view and for the selected
/// annotations. True: placed dimensions are selected, so the panel is theirs.
pub fn props(ui: &mut egui::Ui, ed: &mut Editor, dims: &[i64]) -> bool {
    // an element picked in another view since: the panel is the element's
    let dims = if ed.selection.is_empty() { dims } else { &[] };
    if dims.is_empty() && !ed.selection.iter().any(|s| matches!(s, Sel::Anno(_))) {
        return false;
    }
    let (rk, ck) = ((ed.cache_key(), dims.to_vec(), ed.selection.clone()), egui::Id::new("ddc.props.dim_style"));
    type Key = ((u64, u64), Vec<i64>, Vec<Sel>);
    let seen = match ui.data(|d| d.get_temp::<(Key, Seen)>(ck)).filter(|c| c.0 == rk) {
        Some(c) => c.1,
        None => {
            let v = read(ed, dims).unwrap_or_default();
            ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
            v
        }
    };
    if !(seen.dims.is_empty() && seen.chains.is_empty()) {
        dim_block(ui, ed, &seen);
    }
    if !seen.texts.is_empty() {
        text_block(ui, ed, &seen);
    }
    !dims.is_empty()
}

/// The style row: the choice made, if any. `closed` names a selection of several styles.
fn pick(ui: &mut egui::Ui, salt: &str, worn: &BTreeSet<Option<i64>>, items: &[(Option<i64>, String)]) -> Option<Option<i64>> {
    let mixed = worn.len() > 1;
    let was = worn.first().and_then(|w| items.iter().position(|i| i.0 == *w)).unwrap_or(0);
    let words: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
    let several = t("dim_style.mixed");
    let mut at = if mixed { usize::MAX } else { was };
    ui_kit::kv_dropdown_whole(ui, &t("dim_style.style"), salt, &mut at, &words, mixed.then_some(several.as_str()));
    let got = items.get(at)?.0;
    (mixed || at != was).then_some(got)
}

/// The choices of a style: none first, then the styles of the project.
pub(crate) fn choices(styles: &[DimStyle]) -> Vec<(Option<i64>, String)> {
    let mut items = vec![(None, t("dim_style.unset"))];
    items.extend(styles.iter().map(|s| (Some(s.id), s.name.clone())));
    items
}

/// The style new dimensions take, in the options of the tools that place them.
pub(crate) fn now_row(ui: &mut egui::Ui, th: &ddc_ui::theme::Theme, ed: &mut Editor) {
    type Kept = ((u64, u64), Option<i64>, Vec<(Option<i64>, String)>);
    let (key, ck) = (ed.cache_key(), egui::Id::new("ddc.opt.dim_style"));
    let (now, items) = match ui.data(|d| d.get_temp::<Kept>(ck)).filter(|c| c.0 == key) {
        Some(c) => (c.1, c.2),
        None => {
            let now = ed.model.dim_style_now().unwrap_or_default();
            let items = choices(&ed.model.dim_styles().unwrap_or_default());
            ui.data_mut(|d| d.insert_temp(ck, (key, now, items.clone())));
            (now, items)
        }
    };
    let words: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
    let was = items.iter().position(|i| i.0 == now).unwrap_or(0);
    let mut at = was;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = ddc_ui::theme::space::XS;
        ddc_ui::widgets::form::label(ui, th, &t("dim_style.now"), f32::INFINITY);
        // the bar scrolls sideways, so the closed list takes the width its text needs
        let shown = words.get(was).copied().unwrap_or("");
        let w = ddc_ui::widgets::field::dropdown_want(ui, th, &[shown], ddc_ui::sem::control::DROPDOWN_W);
        ddc_ui::widgets::field::in_row_named(&t("dim_style.now"), || ddc_ui::widgets::field::dropdown(ui, th, "opt.dim_style", &mut at, &words, Some(w))).on_hover_text(t("dim_style.now_tip"));
    });
    if at != was {
        let c = items.get(at).and_then(|i| i.0);
        run(ed, move |m| m.set_dim_style(c, &[], &[]).map(|_| ()));
    }
}

/// The name of the style; the text when it was entered.
fn name_row(ui: &mut egui::Ui, salt: egui::Id, name: &str) -> Option<String> {
    let mut buf = ui.data(|d| d.get_temp::<String>(salt)).unwrap_or_else(|| name.to_string());
    let r = ui_kit::kv_text(ui, &t("dim_style.name"), &mut buf, "", "", "", egui::Align::Min);
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(salt, buf));
        return None;
    }
    ui.data_mut(|d| d.remove_temp::<String>(salt));
    let new = buf.trim();
    (r.lost_focus() && !new.is_empty() && new != name && !ui.input(|i| i.key_pressed(egui::Key::Escape))).then(|| new.to_string())
}

/// "New style" and "Delete style"; each true when pressed.
fn buttons(ui: &mut egui::Ui, has: bool) -> (bool, bool) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        let new = ddc_ui::widgets::Button::secondary(&t("dim_style.new")).show(ui, &th).clicked();
        let del = has && ddc_ui::widgets::Button::danger_text(&t("dim_style.delete")).show(ui, &th).clicked();
        (new, del)
    })
    .inner
}

fn ask_id() -> egui::Id {
    egui::Id::new("props.dim_style.ask_delete")
}

/// The question of style `id`, as its Delete button asks it; for pictures.
#[cfg(any(test, feature = "gui"))]
pub(crate) fn ask_shown(ctx: &egui::Context, id: i64) {
    ui_kit::asking(ctx, ask_id(), &id, true);
}

/// The question before the shown style goes; true when it is to go. `pressed`: the delete button.
fn ask_delete(ui: &mut egui::Ui, shown: Option<&DimStyle>, users: (usize, usize, usize), pressed: bool) -> bool {
    let key = ask_id();
    let Some(s) = shown.filter(|s| ui_kit::asking(ui.ctx(), key, &s.id, pressed)) else {
        return false;
    };
    ui_kit::warn_note(ui, crate::tr("dim_style.delete_ask", &[("name", &s.name), ("n", &users.0.to_string()), ("m", &users.1.to_string())]));
    if users.2 > 0 {
        ui_kit::warn_note(ui, crate::tr("dim_style.templates", &[("n", &users.2.to_string())]));
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let answers = ui.horizontal_wrapped(|ui| {
        let yes = ui_kit::confirm_danger_button(ui, t("dim_style.delete"), true).clicked();
        let no = ddc_ui::widgets::Button::quiet(&t("sheet_tools.keep")).show(ui, &th).clicked();
        if yes || no {
            ui_kit::asked::<i64>(ui.ctx(), key);
        }
        yes
    });
    if pressed {
        answers.response.scroll_to_me(None);
    }
    answers.inner
}

fn dim_block(ui: &mut egui::Ui, ed: &mut Editor, seen: &Seen) {
    let Some(mut rows_ui) = ui_kit::section(ui, &t("dim_style.title")) else { return };
    let ui = rows_ui.ui();
    let items = choices(&seen.dim_styles);
    let shown = one(&seen.dim_worn).and_then(|i| seen.dim_styles.iter().find(|s| s.id == i));
    let mut edit = shown.cloned();
    let mut choice = None;
    let n = seen.dims.len() + seen.chains.len();
    ui_kit::props(ui, "sel.dim_style", |ui| {
        if n > 1 {
            ui_kit::kv(ui, &t("dim_style.selected"), n.to_string());
        }
        choice = pick(ui, "sel.dim_style.pick", &seen.dim_worn, &items);
        if let Some(s) = &mut edit {
            style_rows(ui, s);
        }
    });
    if shown.is_some() {
        // two counts are wider than a value cell, which would cut the second one
        let (n, views) = (seen.dim_users.0.to_string(), seen.dim_users.1.to_string());
        ui_kit::quiet_note(ui, t("dim_style.users"));
        ui_kit::quiet_note(ui, crate::tr("dim_style.used", &[("n", &n), ("m", &views)]));
        if seen.dim_users.2 > 0 {
            ui_kit::quiet_note(ui, crate::tr("dim_style.templates", &[("n", &seen.dim_users.2.to_string())]));
        }
    }
    let (new, pressed) = buttons(ui, shown.is_some());
    let del = ask_delete(ui, shown, seen.dim_users, pressed);
    let (dims, chains) = (seen.dims.clone(), seen.chains.clone());
    if let Some(c) = choice {
        run(ed, move |m| m.set_dim_style(c, &dims, &chains).map(|_| ()));
    } else if new {
        let s = shown.cloned().unwrap_or_else(|| DimStyle { name: t("dim_style.title"), ..Default::default() });
        run(ed, move |m| m.add_dim_style(&s, &dims, &chains).map(|_| ()));
    } else if let (true, Some(s)) = (del, shown) {
        let id = s.id;
        run(ed, move |m| m.delete_dim_style(id));
    } else if let Some(s) = edit.filter(|s| Some(s) != shown) {
        run(ed, move |m| m.update_dim_style(&s));
    }
    ui_kit::hint(ui, t(if shown.is_some() { "dim_style.hint" } else { "dim_style.hint_unset" }));
}

fn style_rows(ui: &mut egui::Ui, s: &mut DimStyle) {
    let id = s.id;
    let salt = |k: &str| egui::Id::new(("props.dim_style", id, k.to_string()));
    let unit = t("annot_text.unit.mm");
    let num = NumKind::Plain { decimals: 2, step: 0.5 };
    if let Some(n) = name_row(ui, salt("name"), &s.name) {
        s.name = n;
    }
    ui_kit::kv_field(ui, salt("height"), &t("dim_style.height"), &mut s.height_mm, num, 0.5, 50.0, &unit);
    let ends: Vec<String> = DimEnds::ALL.iter().map(|e| t(&format!("annot_text.head.{}", e.code()))).collect();
    let words: Vec<&str> = ends.iter().map(String::as_str).collect();
    let mut at = DimEnds::ALL.iter().position(|e| *e == s.ends).unwrap_or(0);
    ui_kit::kv_dropdown(ui, &t("dim_style.ends"), salt("ends"), &mut at, &words);
    s.ends = DimEnds::ALL.get(at).copied().unwrap_or(s.ends);
    ui_kit::kv_field(ui, salt("ends_mm"), &t("dim_style.ends_size"), &mut s.ends_mm, num, 0.0, 50.0, &unit);
    ui_kit::kv_field(ui, salt("text_gap"), &t("dim_style.text_gap"), &mut s.text_gap_mm, num, 0.0, 50.0, &unit);
    if let Some(on) = ui_kit::kv_check(ui, &t("dim_style.witness"), Some(s.witness)) {
        s.witness = on;
    }
    if s.witness {
        ui_kit::kv_field(ui, salt("gap"), &t("dim_style.gap"), &mut s.gap_mm, num, 0.0, 50.0, &unit);
        ui_kit::kv_field(ui, salt("over"), &t("dim_style.over"), &mut s.over_mm, num, 0.0, 50.0, &unit);
    }
    let units = ["dim_style.units.project", "dlg.dw.unit.mm", "dlg.dw.unit.cm", "dlg.dw.unit.m", "dim_style.units.feet"].map(t);
    let words: Vec<&str> = units.iter().map(String::as_str).collect();
    let mut at = DimUnits::ALL.iter().position(|u| *u == s.units).unwrap_or(0);
    ui_kit::kv_dropdown(ui, &t("dim_style.units"), salt("units"), &mut at, &words);
    s.units = DimUnits::ALL.get(at).copied().unwrap_or(s.units);
    if s.units != DimUnits::Feet {
        let steps = ROUND.map(mm);
        let words: Vec<&str> = steps.iter().map(String::as_str).collect();
        let was = ROUND.iter().position(|r| (r - s.round_mm).abs() < 1e-9);
        let own = mm(s.round_mm);
        let mut at = was.unwrap_or(usize::MAX);
        ui_kit::kv_dropdown_shown(ui, &t("dim_style.round"), salt("round"), &mut at, &words, was.is_none().then_some(own.as_str()));
        if let Some(r) = ROUND.get(at).filter(|_| Some(at) != was) {
            s.round_mm = *r;
        }
    }
    color_row(ui, salt("color"), s);
}

/// The colour is stored when the pointer lets go: a drag over the palette is one undo step.
fn color_row(ui: &mut egui::Ui, salt: egui::Id, s: &mut DimStyle) {
    let packed = |c: [u8; 3]| (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
    let held = ui.data(|d| d.get_temp::<Option<u32>>(salt));
    let mut c = held.unwrap_or(s.color.map(packed));
    let changed = ui_kit::kv_widget(ui, &t("dim_style.color"), |ui| crate::view_gfx_ui::opt_color(ui, &mut c));
    if !changed && held.is_none() {
        return;
    }
    if ui.input(|i| i.pointer.any_down()) {
        ui.data_mut(|d| d.insert_temp(salt, c));
    } else {
        ui.data_mut(|d| d.remove_temp::<Option<u32>>(salt));
        s.color = c.map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
}

fn text_block(ui: &mut egui::Ui, ed: &mut Editor, seen: &Seen) {
    let Some(mut rows_ui) = ui_kit::section(ui, &t("dim_style.text_title")) else { return };
    let ui = rows_ui.ui();
    let mut items = vec![(None, t("annot_text.style.default"))];
    items.extend(seen.text_styles.iter().map(|s| (Some(s.id), crate::annot_text::text_style_label(s))));
    let shown = one(&seen.text_worn).and_then(|i| seen.text_styles.iter().find(|s| s.id == i));
    // without a style the size shown is the default one; a typed size makes a style of its own
    let base = shown.cloned().unwrap_or_default();
    let mut edit = base.clone();
    let (mut choice, mut typed) = (None, false);
    let mixed = seen.text_worn.len() > 1;
    ui_kit::props(ui, "sel.text_style", |ui| {
        if seen.texts.len() > 1 {
            ui_kit::kv(ui, &t("dim_style.selected"), seen.texts.len().to_string());
        }
        choice = pick(ui, "sel.text_style.pick", &seen.text_worn, &items);
        if !mixed {
            let salt = egui::Id::new(("props.text_style", base.id, seen.texts.first().copied()));
            let num = NumKind::Plain { decimals: 2, step: 0.5 };
            typed = ui_kit::kv_field(ui, salt, &t("dim_style.height"), &mut edit.height_mm, num, 0.5, 50.0, &t("annot_text.unit.mm"));
        }
        if shown.is_some() {
            ui_kit::kv(ui, &t("dim_style.users"), seen.text_users.to_string());
        }
    });
    let (new, _) = buttons(ui, false);
    let texts = seen.texts.clone();
    if let Some(c) = choice {
        run(ed, move |m| m.set_text_style(c, &texts).map(|_| ()));
    } else if new || (typed && shown.is_none() && edit != base) {
        edit.name = crate::annot_text::sized_name(edit.height_mm);
        run(ed, move |m| m.add_text_style_to(&edit, &texts).map(|_| ()));
    } else if typed && edit != base {
        run(ed, move |m| m.update_text_style(&edit));
    }
    ui_kit::hint(ui, t(if shown.is_some() { "dim_style.hint" } else { "dim_style.hint_unset_text" }));
}

#[cfg(test)]
#[path = "dim_style_ui_tests.rs"]
mod tests;
