// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Level" window: create and edit (name, elevation and storey height in project units).
use crate::off_why::Why as _;
use super::EditorApp;
use crate::editor::Editor;
use crate::ui_kit as kit;
use crate::units::{self, Units};
use ddc_ui::theme::space;
use ddc_ui::widgets::TextField;

/// Elevation (metres) beyond which the dialog warns about a wrong unit.
const FAR_M: f64 = 1000.0;

/// Dialog state; `err` is a model refusal shown inline while the typed text stays.
#[derive(Clone, Default)]
pub struct LevelEdit {
    pub id: Option<i64>,
    pub name: String,
    /// The name of a new level follows its elevation until the person types one.
    pub name_auto: bool,
    /// Elevation text, measured from `from`.
    pub z: String,
    /// Reference level the elevation is measured from; `None`: project zero.
    pub from: Option<i64>,
    /// Put the plan of the new level on a sheet of its own.
    pub sheet: bool,
    /// Give the new level a copy of what stands on `copy_from`.
    pub copy: bool,
    /// The level that was active when a new level was asked for, when something stands on it.
    pub copy_from: Option<(i64, String)>,
    /// The window is stored for a save: what it makes is written at once.
    pub now: bool,
    /// Storey height text: an existing level up to the next one, a new level from the one below,
    /// a new lowest level up to the one above.
    pub h: String,
    /// The person typed `h`; otherwise it follows the elevation.
    pub h_typed: bool,
    /// The neighbour `h` is measured to.
    pub base: Option<(String, f64)>,
    pub err: Option<String>,
    /// Something was typed or ticked: closing asks first.
    pub typed: bool,
    /// That question is on screen.
    pub asking: bool,
}

#[derive(Debug)]
pub enum LevelWarn {
    Far,
    /// Another level stands at this height already.
    Same(String),
    Past(String),
}

/// Language of the dialog: text, and the decimal mark its numbers are typed in.
#[derive(Clone, Copy)]
pub struct Loc {
    pub ru: bool,
    pub mark: units::DecimalMark,
}

impl Loc {
    pub fn ui() -> Self {
        Self { ru: crate::ui_is_ru(), mark: units::ui_decimal_mark() }
    }

    pub fn of(ru: bool) -> Self {
        Self { ru, mark: units::flag_mark(ru) }
    }
}

/// Elevation text in project units → metres, numbers read in the UI language.
pub fn parse_elevation_in(s: &str, u: Units) -> Option<f64> {
    parse_elevation_lang(s, u, units::ui_decimal_mark())
}

/// Elevation text in project units → metres. Metric: bare number = mm; imperial: bare = inches.
/// `10'-6"`, `10 ft 6 in`, `3 m`, `+3000`, `±0`; numbers by the locale of `mark` (en `1,000` is a
/// thousand, ru `10,5'` is ten and a half). Size is not limited here (see [`level_warning`]).
pub fn parse_elevation_lang(s: &str, u: Units, mark: units::DecimalMark) -> Option<f64> {
    let t = s.trim().trim_start_matches('\u{b1}').trim();
    let mut t = t.strip_prefix('+').unwrap_or(t).trim().to_string();
    if t.contains("ft") {
        t = t.replace("ft", "'");
        if let Some(r) = t.trim_end().strip_suffix("in") {
            t = format!("{}\"", r.trim_end());
        }
    }
    let t = units::edit_text_canonical(&t, mark).ok()?;
    units::parse_signed_unbounded(&t, u).ok().filter(|z| z.is_finite())
}

/// Elevation as the dialog field shows it.
pub fn format_elevation(z: f64, u: Units) -> String {
    units::format_length(z, u)
}

/// Unit shown muted at the right edge of the elevation field.
pub fn unit_text(u: Units, ru: bool) -> String {
    match u {
        Units::Metric => crate::tr_str(ru, "unit_fmt.unit.mm").to_string(),
        Units::Imperial => crate::tr_lang(ru, "dlg.level.unit_imp", &[]),
    }
}

pub fn elevation_label(u: Units, ru: bool) -> String {
    crate::tr_lang(ru, "dlg.level.elevation", &[("u", unit_text(u, ru).as_str())])
}

/// "Not a number" hint with an example in project units (a bare metric number is mm).
pub fn elevation_bad(u: Units, ru: bool) -> String {
    let ex = match u {
        Units::Metric => format_elevation(3.0, u),
        Units::Imperial => format_elevation(10.0 * units::FOOT + 6.0 * units::INCH, u),
    };
    crate::tr_lang(ru, "dlg.level.elevation_bad", &[("ex", ex.as_str())])
}

/// Elevations closer than this are one height.
const SAME_M: f64 = 0.001;

/// The level a storey height is measured to: the one below a new level, or the lowest one above
/// a new level under all others; for an existing level the first one that a typed height moves.
pub fn storey_base(levels: &[(i64, String, f64)], id: Option<i64>, z: f64) -> Option<(String, f64)> {
    if let Some(id) = id {
        return crate::editor::levels::moved_by_storey(levels, id).into_iter().next().map(|l| (l.1, l.2));
    }
    let below = levels.iter().filter(|l| l.2 < z - SAME_M).max_by(|a, b| a.2.total_cmp(&b.2));
    // a level at this very height leaves no storey to measure
    let lowest = || levels.iter().min_by(|a, b| a.2.total_cmp(&b.2)).filter(|l| l.2 > z + SAME_M);
    below.or_else(lowest).map(|l| (l.1.clone(), l.2))
}

/// Storey height text in project units to metres; None unless it is a length above zero.
pub fn parse_storey(s: &str, u: Units, mark: units::DecimalMark) -> Option<f64> {
    parse_elevation_lang(s, u, mark).filter(|h| *h > SAME_M)
}

/// "Not a height" hint with an example in project units.
pub fn storey_bad(u: Units, ru: bool) -> String {
    let ex = match u {
        Units::Metric => format_elevation(3.0, u),
        Units::Imperial => format_elevation(10.0 * units::FOOT, u),
    };
    crate::tr_lang(ru, "level_props.level.storey_bad", &[("ex", ex.as_str())])
}

/// Non-blocking hint: very far elevation, another level at that height, or the level jumping
/// over a neighbour.
pub fn level_warning(levels: &[(i64, String, f64)], id: Option<i64>, z: f64) -> Option<LevelWarn> {
    if z.abs() > FAR_M {
        return Some(LevelWarn::Far);
    }
    // two levels at one height: one of them is usually a slip of the copied elevation
    if let Some(l) = levels.iter().find(|l| Some(l.0) != id && (l.2 - z).abs() < SAME_M) {
        let moved = levels.iter().find(|l| Some(l.0) == id).is_none_or(|o| (o.2 - z).abs() >= SAME_M);
        return moved.then(|| LevelWarn::Same(l.1.clone()));
    }
    let old = levels.iter().find(|l| Some(l.0) == id)?.2;
    levels
        .iter()
        .filter(|l| Some(l.0) != id)
        .find(|l| (l.2 - old) * (l.2 - z) < 0.0)
        .map(|l| LevelWarn::Past(l.1.clone()))
}

pub fn warning_text(w: &LevelWarn, z: f64, u: Units, ru: bool) -> String {
    match w {
        LevelWarn::Far => {
            let v = units::display_length_lang(z, u, crate::units::lang_of(ru));
            crate::tr_lang(ru, "dlg.level.warn_high", &[("v", v.as_str())])
        }
        LevelWarn::Same(n) => format!("{}: {n}", crate::tr_lang(ru, "tool.err.level_taken", &[])),
        LevelWarn::Past(n) => crate::tr_lang(ru, "dlg.level.warn_past", &[("name", n.as_str())]),
    }
}

/// Field the person changed this frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Typed {
    Nothing,
    Elevation,
    Storey,
}

impl LevelEdit {
    /// Height of the reference level above project zero.
    fn origin(&self, levels: &[(i64, String, f64)]) -> f64 {
        levels.iter().find(|l| Some(l.0) == self.from).map_or(0.0, |l| l.2)
    }

    /// The typed elevation above project zero.
    fn elevation(&self, levels: &[(i64, String, f64)], u: Units, mark: units::DecimalMark) -> Option<f64> {
        parse_elevation_lang(&self.z, u, mark).map(|z| z + self.origin(levels))
    }

    /// Another reference level: the level stays where it is, only its elevation reads from there.
    pub fn measure_from(&mut self, from: Option<i64>, levels: &[(i64, String, f64)], u: Units, mark: units::DecimalMark) {
        // the text is rounded: an untouched elevation is taken from the model, not from the text
        let stored = levels.iter().find(|l| Some(l.0) == self.id).map(|l| l.2);
        let kept = stored.filter(|z| format_elevation(z - self.origin(levels), u) == self.z.trim());
        let z = kept.or_else(|| self.elevation(levels, u, mark));
        self.from = from;
        if let Some(z) = z {
            self.z = format_elevation(z - self.origin(levels), u);
        }
    }

    /// Keeps the elevation and the storey height in step: the elevation gives the height; the
    /// height of a new level gives its elevation, that of an existing level waits for Save.
    pub fn sync(&mut self, levels: &[(i64, String, f64)], u: Units, mark: units::DecimalMark, typed: Typed) {
        match typed {
            Typed::Storey => {
                self.h_typed = true;
                if let (None, Some(h), Some((_, base))) = (self.id, parse_storey(&self.h, u, mark), &self.base) {
                    let under = self.elevation(levels, u, mark).is_some_and(|z| z < *base);
                    let z = if under { base - h } else { base + h };
                    self.z = format_elevation(z - self.origin(levels), u);
                }
            }
            // the new level was moved by its elevation: the height follows again
            Typed::Elevation if self.id.is_none() => self.h_typed = false,
            _ => {}
        }
        let z = self.elevation(levels, u, mark);
        if let (true, None, Some(z)) = (self.name_auto, self.id, z) {
            self.name = crate::editor::levels::next_name(levels, z);
        }
        // while the height of a new level is typed, its level below stays the same one
        if self.id.is_some() || !self.h_typed {
            self.base = z.and_then(|z| storey_base(levels, self.id, z));
        }
        if self.base.is_none() {
            self.h_typed = false;
        }
        if !self.h_typed {
            // raised to the next level or past it, the storey has the height it had
            let old = levels.iter().find(|l| Some(l.0) == self.id).map(|l| l.2);
            let z = z.map(|z| old.filter(|_| self.base.as_ref().is_some_and(|b| b.1 <= z + SAME_M)).unwrap_or(z));
            self.h = match (&self.base, z) {
                (Some((_, b)), Some(z)) => format_elevation((b - z).abs(), u),
                _ => String::new(),
            };
        }
    }

    /// The typed storey height is no length above zero.
    fn storey_wrong(&self, u: Units, mark: units::DecimalMark) -> bool {
        self.h_typed && parse_storey(&self.h, u, mark).is_none()
    }

    /// Why the level cannot be stored as typed.
    fn blocked(&self, levels: &[(i64, String, f64)], u: Units, loc: Loc) -> Option<String> {
        if self.name.trim().is_empty() {
            Some(crate::tr_lang(loc.ru, "dlg.level.name_empty", &[]))
        } else if self.elevation(levels, u, loc.mark).is_none() {
            Some(elevation_bad(u, loc.ru))
        } else {
            self.storey_wrong(u, loc.mark).then(|| storey_bad(u, loc.ru))
        }
    }

    /// Apply in one undo step. On refusal the typed text is kept and `err` is set.
    pub fn commit(&mut self, ed: &mut Editor, u: Units, loc: Loc) -> bool {
        let levels = ed.levels();
        let old = levels.iter().find(|l| Some(l.0) == self.id);
        // an untouched field keeps the exact stored value (the field shows rounded text)
        let z = match old {
            Some(l) if format_elevation(l.2 - self.origin(&levels), u) == self.z.trim() => Some(l.2),
            _ => self.elevation(&levels, u, loc.mark),
        };
        let Some(z) = z else {
            self.err = Some(elevation_bad(u, loc.ru));
            return false;
        };
        if self.storey_wrong(u, loc.mark) {
            self.err = Some(storey_bad(u, loc.ru));
            return false;
        }
        let storey = parse_storey(&self.h, u, loc.mark).filter(|_| self.h_typed);
        let r = match self.id {
            Some(id) => match storey {
                Some(h) => ed.try_edit_storey(id, &self.name, z, h),
                None => ed.try_edit_level(id, &self.name, z),
            },
            None if self.copy && self.copy_from.is_some() => {
                let from = self.copy_from.as_ref().map_or(0, |c| c.0);
                ed.try_add_level_copy(from, &self.name, z, self.now)
            }
            None if self.sheet => ed.try_add_level_with_sheet(&self.name, z, loc.ru).map(drop),
            None => ed.try_add_level(&self.name, z).map(drop),
        };
        match r {
            Ok(()) => {
                self.err = None;
                true
            }
            Err(e) => {
                self.err = Some(e);
                false
            }
        }
    }
}

/// What the user asked for this frame.
#[derive(Default, Clone, Copy)]
pub struct FormOut {
    pub done: bool,
    pub cancel: bool,
}

/// Dialog body on kit widgets: name and elevation fields in the shared label column, unit muted
/// inside the field, red field state for an elevation that is not a length, Enter = primary.
pub fn level_form(
    ui: &mut egui::Ui,
    st: &mut LevelEdit,
    u: Units,
    loc: Loc,
    levels: &[(i64, String, f64)],
) -> FormOut {
    let th = ddc_ui::theme::of(ui.ctx());
    let ru = loc.ru;
    st.sync(levels, u, loc.mark, Typed::Nothing);
    let zv = st.elevation(levels, u, loc.mark);
    let warn = zv.and_then(|z| level_warning(levels, st.id, z).map(|w| warning_text(&w, z, u, ru)));
    let before = (st.name.clone(), st.z.clone(), st.h.clone());
    let (sheet, copy) = (st.sheet, st.copy);
    let err = st.err.clone();
    let name_l = crate::tr_lang(ru, "dlg.level.name", &[]);
    let elev_l = crate::tr_lang(ru, "level_props.level.elevation", &[]);
    let unit = unit_text(u, ru);
    let bad = elevation_bad(u, ru);
    kit::labeled_row_id(ui, &name_l, |ui, lid| {
        TextField::new(&mut st.name)
            .id_salt("ux56a.level.name")
            .labelled_by(lid, &name_l)
            .show(ui, &th);
    });
    ui.add_space(space::XS);
    kit::labeled_row_id(ui, &elev_l, |ui, lid| {
        let r = TextField::new(&mut st.z)
            .id_salt("level_props.level.elevation")
            .labelled_by(lid, &elev_l)
            .unit(&unit)
            .right_aligned()
            .error(zv.is_none())
            .error_text(&bad)
            .show(ui, &th);
        if zv.is_none() {
            r.response.on_hover_text(&bad);
        }
    });
    let mut from = st.from;
    if levels.iter().any(|l| Some(l.0) != st.id) {
        ui.add_space(space::XS);
        from = from_row(ui, st, levels, loc);
        if let (Some(_), Some(z)) = (st.from, zv) {
            let v = units::display_length_lang(z, u, crate::units::lang_of(ru));
            let abs = crate::tr_lang(ru, "level_props.level.from_zero", &[("v", v.as_str())]);
            ui.add(egui::Label::new(egui::RichText::new(abs).color(th.sem().text_secondary)).wrap());
        }
    }
    ui.add_space(space::XS);
    let storey_l = crate::tr_lang(ru, "level_props.level.storey", &[]);
    let h_wrong = st.storey_wrong(u, loc.mark);
    let h_bad = storey_bad(u, ru);
    let h_tip = match &st.base {
        Some(_) if h_wrong => h_bad.clone(),
        Some((n, _)) if st.id.is_some() => crate::tr_lang(ru, "level_props.level.storey_up", &[("name", n.as_str())]),
        Some((n, b)) if zv.is_some_and(|z| z < *b) => {
            crate::tr_lang(ru, "level_props.level.storey_under", &[("name", n.as_str())])
        }
        Some((n, _)) => crate::tr_lang(ru, "level_props.level.storey_down", &[("name", n.as_str())]),
        None => crate::tr_lang(ru, "level_props.level.storey_none", &[]),
    };
    kit::labeled_row_id(ui, &storey_l, |ui, lid| {
        ui.add_enabled_ui(st.base.is_some(), |ui| {
            let r = TextField::new(&mut st.h)
                .id_salt("level_props.level.storey")
                .labelled_by(lid, &storey_l)
                .unit(&unit)
                .right_aligned()
                .error(h_wrong)
                .error_text(&h_bad)
                .show(ui, &th);
            r.response.on_hover_text(&h_tip).why_hover(&h_tip);
        });
    });
    // other levels will move: said beside the field, not only on hover
    if st.id.is_some() && st.h_typed && !h_wrong {
        ui.add(egui::Label::new(egui::RichText::new(&h_tip).color(th.sem().text_secondary)).wrap());
        // what moves, before it is saved
        for line in storey_moves(st, levels, u, loc.mark) {
            ui.add(egui::Label::new(egui::RichText::new(line).color(th.sem().text_secondary)).wrap());
        }
    }
    if st.id.is_none() {
        ui.add_space(space::XS);
        let label = crate::tr_lang(ru, "level_props.level.plan_sheet", &[]);
        let tip = crate::tr_lang(ru, "level_props.level.plan_sheet_tip", &[]);
        ddc_ui::widgets::checkbox(ui, &th, &mut st.sheet, &label).on_hover_text(tip);
        if let Some((_, name)) = &st.copy_from {
            let label = crate::tr_lang(ru, "level_props.level.copy", &[("name", name.as_str())]);
            ddc_ui::widgets::checkbox(ui, &th, &mut st.copy, &label);
        }
        // a copy and a new sheet are two steps: one at a time
        if st.copy && !copy {
            st.sheet = false;
        } else if st.sheet && !sheet {
            st.copy = false;
        }
    }
    if let Some(w) = &warn {
        kit::warn_note(ui, w.clone());
    }
    if let Some(e) = &err {
        kit::error_note(ui, e);
    }
    let mut out = FormOut::default();
    kit::dialog_footer(ui, |ui| {
        let why = st.blocked(levels, u, loc);
        let label = crate::tr_lang(ru, if st.id.is_some() { "dlg.save" } else { "dlg.create" }, &[]);
        out.done = kit::primary_action(ui, label, why.as_deref());
        out.cancel = kit::cancel_button(ui, crate::tr_lang(ru, "dlg.cancel", &[])).clicked();
    });
    st.typed |= (&st.name, &st.z, &st.h) != (&before.0, &before.1, &before.2) || st.sheet != sheet || st.copy != copy;
    if st.name != before.0 {
        st.name_auto = false;
    }
    if from != st.from {
        st.measure_from(from, levels, u, loc.mark);
    } else if st.z != before.1 {
        st.sync(levels, u, loc.mark, Typed::Elevation);
    } else if st.h != before.2 {
        st.sync(levels, u, loc.mark, Typed::Storey);
    }
    if (&st.name, &st.z, &st.h) != (&before.0, &before.1, &before.2) {
        st.err = None;
    }
    out
}

/// "name: old \u{2192} new" for each level the typed storey height moves.
fn storey_moves(st: &LevelEdit, levels: &[(i64, String, f64)], u: Units, mark: units::DecimalMark) -> Vec<String> {
    let (Some(id), Some(z), Some(h)) = (st.id, st.elevation(levels, u, mark), parse_storey(&st.h, u, mark)) else {
        return vec![];
    };
    let above = crate::editor::levels::moved_by_storey(levels, id);
    let rise = above.first().map_or(0.0, |l| z + h - l.2);
    if rise.abs() < 1e-4 {
        return vec![];
    }
    let mut out: Vec<String> = above
        .iter()
        .take(8)
        .map(|l| format!("{}: {} \u{2192} {}", l.1, format_elevation(l.2, u), format_elevation(l.2 + rise, u)))
        .collect();
    if above.len() > 8 {
        out.push("\u{2026}".into());
    }
    out
}

/// "Reference level" row: the level the elevation is measured from, as chosen this frame.
fn from_row(ui: &mut egui::Ui, st: &LevelEdit, levels: &[(i64, String, f64)], loc: Loc) -> Option<i64> {
    let th = ddc_ui::theme::of(ui.ctx());
    let label = crate::tr_lang(loc.ru, "level_props.level.from", &[]);
    let zero = crate::tr_lang(loc.ru, "level_props.level.zero", &[]);
    let others: Vec<&(i64, String, f64)> = levels.iter().filter(|l| Some(l.0) != st.id).collect();
    let names: Vec<&str> = std::iter::once(zero.as_str()).chain(others.iter().map(|l| l.1.as_str())).collect();
    let mut i = others.iter().position(|l| Some(l.0) == st.from).map_or(0, |i| i + 1);
    kit::labeled_row_id(ui, &label, |ui, _| {
        let r = ddc_ui::widgets::dropdown(ui, &th, "level_props.level.from", &mut i, &names, None);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &label));
    });
    i.checked_sub(1).and_then(|i| others.get(i)).map(|l| l.0)
}

impl EditorApp {
    /// Open the window: `None` creates a new level with the default name and elevation.
    pub fn start_level_edit(&mut self, id: Option<i64>) {
        let (name, z) = match id.and_then(|id| self.ed.levels().into_iter().find(|l| l.0 == id)) {
            Some((_, n, z)) => (n, z),
            None => self.ed.next_level_defaults(),
        };
        let z = format_elevation(z, self.ed.tool.units);
        let active = self.ed.level;
        let copy_from = (id.is_none() && self.ed.model.level_has_elements(active).unwrap_or(false))
            .then(|| self.ed.levels().into_iter().find(|l| l.0 == active).map(|l| (l.0, l.1)))
            .flatten();
        self.level_edit = Some(LevelEdit { id, name, name_auto: id.is_none(), z, copy_from, ..Default::default() });
    }

    pub(super) fn level_window(&mut self, ctx: &egui::Context) {
        self.level_window_in(ctx, Loc::ui());
    }

    /// One frame of the open level window in the given language.
    #[cfg(test)]
    pub(crate) fn layout_level(&mut self, ctx: &egui::Context, ru: bool) {
        self.level_window_in(ctx, Loc::of(ru));
    }

    fn level_window_in(&mut self, ctx: &egui::Context, loc: Loc) {
        let Some(mut st) = self.level_edit.take() else {
            return;
        };
        let u = self.ed.tool.units;
        let mut open = true;
        let title = crate::tr_lang(loc.ru, if st.id.is_some() { "dlg.level.title" } else { "dlg.level.new" }, &[]);
        let levels = self.ed.levels();
        let mut out = FormOut::default();
        let was = st.clone();
        kit::Dialog::new("level", title.clone(), kit::DialogSize::Confirm)
            .open(&mut open)
            .show(ctx, |ui| out = level_form(ui, &mut st, u, loc, &levels));
        // Esc closes the dialog also from inside a field: it is the form's only way out by key
        let esc = open && !st.asking && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let mut done = out.done;
        if out.cancel {
            return;
        }
        if !done && (!open || esc) {
            if !was.typed {
                return;
            }
            // Esc gave the field its old text back: the question is about what was typed
            st = LevelEdit { asking: true, ..was };
        }
        if st.asking {
            let bad = st.blocked(&levels, u, loc);
            match kit::ask_unsaved(ctx, "level.ask", title, bad.as_deref()) {
                Some(kit::Unsaved::Keep) => st.asking = false,
                Some(kit::Unsaved::Save) => (done, st.asking) = (true, false),
                Some(kit::Unsaved::Discard) => return,
                None => {}
            }
        }
        if done && st.commit(&mut self.ed, u, loc) {
            if st.id.is_none() {
                self.show_plan();
            }
            return;
        }
        self.level_edit = Some(st);
    }

    /// Stores the open level window before the project is saved or left; a refusal keeps it open.
    pub(crate) fn save_level_edit(&mut self) -> bool {
        let Some(mut st) = self.level_edit.take_if(|l| l.typed) else {
            return true;
        };
        let u = self.ed.tool.units;
        st.now = true;
        let done = st.commit(&mut self.ed, u, Loc::ui());
        st.now = false;
        if !done {
            st.asking = false;
            self.level_edit = Some(st);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use units::DecimalMark;

    fn dlg(id: Option<i64>, name: &str, z: &str) -> LevelEdit {
        LevelEdit { id, name: name.into(), z: z.into(), ..Default::default() }
    }

    #[test]
    fn level_dialog_parses_feet_inches_in_imperial() {
        let want = 10.0 * units::FOOT + 6.0 * units::INCH;
        for mark in [DecimalMark::Point, DecimalMark::Comma] {
            for s in ["10'-6\"", "10 ft 6 in", "10'6\""] {
                let z = parse_elevation_lang(s, Units::Imperial, mark).unwrap_or(f64::NAN);
                assert!((z - want).abs() < 1e-9, "{s}: {z}");
            }
            let neg = parse_elevation_lang("-3'", Units::Imperial, mark).unwrap();
            assert!((neg + 3.0 * units::FOOT).abs() < 1e-9);
            assert!(parse_elevation_lang("abc", Units::Imperial, mark).is_none());
            for z in [want, 10.0 * units::FOOT + 6.5 * units::INCH, -2.0 * units::FOOT] {
                let t = format_elevation(z, Units::Imperial);
                let back = parse_elevation_lang(&t, Units::Imperial, mark).unwrap_or(f64::NAN);
                assert!((back - z).abs() < 1e-9, "{t}: {back}");
            }
        }
        assert!(elevation_label(Units::Imperial, false).contains("ft-in"));
    }

    #[test]
    fn ft_in_comma_follows_the_ui_language() {
        let ten_half = 10.5 * units::FOOT;
        let ru = parse_elevation_lang("10,5'", Units::Imperial, DecimalMark::Comma).unwrap();
        assert!((ru - ten_half).abs() < 1e-9, "{ru}");
        let en = parse_elevation_lang("10.5'", Units::Imperial, DecimalMark::Point).unwrap();
        assert!((en - ten_half).abs() < 1e-9, "{en}");
        // an English comma is a group mark, not a decimal one
        assert!(parse_elevation_lang("10,5'", Units::Imperial, DecimalMark::Point).is_none());
        assert!(parse_elevation_lang("10,5 ft", Units::Imperial, DecimalMark::Point).is_none());
    }

    #[test]
    fn metric_groups_follow_the_ui_language() {
        assert_eq!(parse_elevation_lang("1,000", Units::Metric, DecimalMark::Point), Some(1.0));
        assert_eq!(parse_elevation_lang("1 000", Units::Metric, DecimalMark::Comma), Some(1.0));
        assert_eq!(parse_elevation_lang("3,5 m", Units::Metric, DecimalMark::Comma), Some(3.5));
        assert_eq!(parse_elevation_lang("3.5 m", Units::Metric, DecimalMark::Point), Some(3.5));
        let t = format_elevation(3.2, Units::Metric);
        assert_eq!(parse_elevation_lang(&t, Units::Metric, DecimalMark::Point), Some(3.2));
        assert_eq!(parse_elevation_lang(&t, Units::Metric, DecimalMark::Comma), Some(3.2));
    }

    #[test]
    fn bad_elevation_example_is_in_project_units() {
        for ru in [false, true] {
            let m = elevation_bad(Units::Metric, ru);
            assert!(m.contains("3000") && !m.contains("3.000") && !m.contains("3,000"), "{m}");
            let i = elevation_bad(Units::Imperial, ru);
            assert!(i.contains("10'"), "{i}");
        }
        assert_eq!(parse_elevation_in("3000", Units::Metric), Some(3.0));
    }

    #[test]
    fn metric_mm_project_parses_3000_as_3m() {
        assert_eq!(parse_elevation_in("3000", Units::Metric), Some(3.0));
        assert_eq!(parse_elevation_in("+3000", Units::Metric), Some(3.0));
        let ru = DecimalMark::Comma;
        assert_eq!(parse_elevation_lang("-1 200", Units::Metric, ru), Some(-1.2));
        assert_eq!(parse_elevation_lang("\u{b1}0", Units::Metric, ru), Some(0.0));
        assert_eq!(parse_elevation_lang("3,5 m", Units::Metric, ru), Some(3.5));
        assert_eq!(parse_elevation_lang("abc", Units::Metric, ru), None);
        assert_eq!(format_elevation(3.0, Units::Metric), "3000");
        assert!(elevation_label(Units::Metric, false).contains("mm"));
    }

    #[test]
    fn level_dialog_warns_on_3000_metres() {
        let z = parse_elevation_lang("3000 m", Units::Metric, DecimalMark::Point).unwrap();
        assert_eq!(z, 3000.0);
        let ls = vec![(1, "L1".to_string(), 0.0), (2, "L2".to_string(), 3.0)];
        let w = level_warning(&ls, Some(2), z).unwrap();
        assert!(matches!(w, LevelWarn::Far));
        assert!(warning_text(&w, z, Units::Metric, false).contains("1000 m"));
        assert!(level_warning(&ls, Some(2), 3.5).is_none());
        // 3 m -> -1 m passes L1 at 0
        assert!(matches!(level_warning(&ls, Some(2), -1.0), Some(LevelWarn::Past(n)) if n == "L1"));
        assert!(level_warning(&ls, None, 5.0).is_none());
        // a second level at the height of L1 is allowed, with a hint that names it
        let w = level_warning(&ls, None, 0.0).unwrap();
        assert!(matches!(&w, LevelWarn::Same(n) if n == "L1"), "{w:?}");
        assert!(warning_text(&w, 0.0, Units::Metric, false).ends_with("elevation: L1"));
        assert!(matches!(level_warning(&ls, Some(2), 0.0), Some(LevelWarn::Same(_))));
        // the level's own height is no news
        assert!(level_warning(&ls, Some(2), 3.0).is_none());
    }

    #[test]
    fn refused_edit_keeps_dialog_text() {
        let mut ed = Editor::new_in_memory().unwrap();
        let n = ed.levels().len();
        let loc = Loc::of(false);
        let mut d = dlg(Some(987_654), "Roof", "6000");
        assert!(!d.commit(&mut ed, Units::Metric, loc));
        assert!(d.err.is_some());
        assert_eq!((d.name.as_str(), d.z.as_str()), ("Roof", "6000"));
        assert_eq!(ed.levels().len(), n);
        let mut bad = dlg(None, "X", "abc");
        assert!(!bad.commit(&mut ed, Units::Metric, loc));
        assert_eq!(bad.z, "abc");
        // success: one undo step restores
        let mut ok = dlg(None, "Roof", "6000");
        assert!(ok.commit(&mut ed, Units::Metric, loc) && ok.err.is_none());
        assert_eq!(ed.levels().len(), n + 1);
        ed.undo();
        assert_eq!(ed.levels().len(), n);
    }

    #[test]
    fn invalid_text_writes_nothing_and_a_valid_edit_is_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let n = ed.levels().len();
        let en = Loc::of(false);
        // an English comma is not a decimal mark: refused, nothing written
        for z in ["10,5'", "abc", ""] {
            let mut d = dlg(None, "Bad", z);
            assert!(!d.commit(&mut ed, Units::Imperial, en), "{z}");
            assert!(d.err.is_some() && d.z == z);
            assert_eq!(ed.levels().len(), n);
        }
        let mut add = dlg(None, "Roof", "6000");
        assert!(add.commit(&mut ed, Units::Metric, en));
        let id = ed.levels().into_iter().find(|l| l.1 == "Roof").unwrap().0;
        let mut edit = dlg(Some(id), "Roof 2", "7,000");
        assert!(edit.commit(&mut ed, Units::Metric, en));
        let now = ed.levels().into_iter().find(|l| l.0 == id).unwrap();
        assert_eq!((now.1.as_str(), now.2), ("Roof 2", 7.0));
        ed.undo();
        let back = ed.levels().into_iter().find(|l| l.0 == id).unwrap();
        assert_eq!((back.1.as_str(), back.2), ("Roof", 6.0));
    }

    #[test]
    fn the_storey_height_of_a_new_level_sets_its_elevation() {
        let ls = vec![(1, "L1".to_string(), 0.0), (2, "L2".to_string(), 3.0)];
        let (u, mark) = (Units::Metric, DecimalMark::Point);
        let mut d = dlg(None, "L3", "6000");
        d.sync(&ls, u, mark, Typed::Nothing);
        assert_eq!((d.h.as_str(), d.base.clone()), ("3000", Some(("L2".to_string(), 3.0))));
        // digit by digit, as it is typed: always from the same level below
        for (h, z) in [("0", "6000"), ("4", "3004"), ("42", "3042"), ("4200", "7200")] {
            d.h = h.into();
            d.sync(&ls, u, mark, Typed::Storey);
            assert_eq!((d.h.as_str(), d.z.as_str()), (h, z));
            d.sync(&ls, u, mark, Typed::Nothing);
            assert_eq!(d.h, h, "the next frame keeps the typed text");
        }
        // the elevation gives the height back
        d.z = "2500".into();
        d.sync(&ls, u, mark, Typed::Elevation);
        assert_eq!((d.h.as_str(), d.base.clone().unwrap().0.as_str()), ("2500", "L1"));
        // nothing below: a basement is as high as it reaches up to the lowest level
        d.z = "-3000".into();
        d.sync(&ls, u, mark, Typed::Elevation);
        assert_eq!((d.h.as_str(), d.base.clone()), ("3000", Some(("L1".to_string(), 0.0))));
        for (h, z) in [("2", "-2"), ("2800", "-2800")] {
            d.h = h.into();
            d.sync(&ls, u, mark, Typed::Storey);
            assert_eq!((d.h.as_str(), d.z.as_str()), (h, z), "a higher basement goes deeper");
        }
        // at the height of the only level there is no storey
        d.z = "0".into();
        d.sync(&ls[..1], u, mark, Typed::Elevation);
        assert!(d.base.is_none() && d.h.is_empty());
    }

    #[test]
    fn a_storey_height_moves_the_levels_above_in_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let first = ed.levels()[0].0;
        ed.try_add_level("Second", 3.0).unwrap();
        ed.try_add_level("Third", 6.5).unwrap();
        ed.try_add_level("Cellar", -2.5).unwrap();
        let at = |ed: &Editor| ed.levels().into_iter().map(|l| (l.1, (l.2 * 1000.0).round() as i64)).collect::<Vec<_>>();
        let before = at(&ed);
        let name = before.iter().find(|l| l.1 == 0).unwrap().0.clone();
        let (u, loc) = (Units::Metric, Loc::of(false));
        let mut d = dlg(Some(first), &name, "0");
        d.sync(&ed.levels(), u, loc.mark, Typed::Nothing);
        assert_eq!(d.h, "3000");
        for bad in ["0", "-3000", "abc", ""] {
            d.h = bad.into();
            d.sync(&ed.levels(), u, loc.mark, Typed::Storey);
            assert!(!d.commit(&mut ed, u, loc) && d.err.is_some(), "{bad}");
            assert_eq!(at(&ed), before, "{bad}");
        }
        d.h = "4200".into();
        d.sync(&ed.levels(), u, loc.mark, Typed::Storey);
        let told = storey_moves(&d, &ed.levels(), u, loc.mark);
        assert!(told.len() == 2 && told[0].starts_with("Second: ") && told[0].ends_with("4200"), "{told:?}");
        assert!(d.commit(&mut ed, u, loc), "{:?}", d.err);
        let z = |ed: &Editor| at(ed).into_iter().map(|l| l.1).collect::<Vec<_>>();
        assert_eq!(z(&ed), [-2500, 0, 4200, 7700], "the levels above move, the cellar stays");
        ed.undo();
        assert_eq!(at(&ed), before, "one undo step");
        ed.redo();
        assert_eq!(z(&ed), [-2500, 0, 4200, 7700]);
        // lower, with a new elevation of the level itself
        let mut d = dlg(Some(first), &name, "500");
        d.h = "2500".into();
        d.sync(&ed.levels(), u, loc.mark, Typed::Storey);
        assert!(d.commit(&mut ed, u, loc), "{:?}", d.err);
        assert_eq!(z(&ed), [-2500, 500, 3000, 6500]);
        // the elevation alone moves only its level, as before
        let mut d = dlg(Some(first), &name, "0");
        d.sync(&ed.levels(), u, loc.mark, Typed::Elevation);
        assert!(d.commit(&mut ed, u, loc));
        assert_eq!(z(&ed), [-2500, 0, 3000, 6500]);
    }

    #[test]
    fn a_lowered_level_with_a_height_leaves_the_levels_it_passes() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.try_add_level("Second", 3.0).unwrap();
        ed.try_add_level("Third", 6.0).unwrap();
        ed.try_add_level("Fourth", 9.0).unwrap();
        let third = ed.levels().into_iter().find(|l| l.1 == "Third").unwrap().0;
        let z = |ed: &Editor, name: &str| {
            let l = ed.levels().into_iter().find(|l| l.1 == name).unwrap();
            (l.2 * 1000.0).round() as i64
        };
        // from 6 m to 1 m, under the second level at 3 m; the window names the level that moves
        assert_eq!(storey_base(&ed.levels(), Some(third), 1.0), Some(("Fourth".to_string(), 9.0)));
        ed.try_edit_storey(third, "Third", 1.0, 4.0).unwrap();
        assert_eq!((z(&ed, "Second"), z(&ed, "Third"), z(&ed, "Fourth")), (3000, 1000, 5000));
        ed.undo();
        assert_eq!((z(&ed, "Second"), z(&ed, "Third"), z(&ed, "Fourth")), (3000, 6000, 9000), "one undo step");
    }

    #[test]
    fn a_reference_level_changes_the_reading_and_not_the_level() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.try_add_level("Second", 3.0).unwrap();
        // the stored elevation is finer than the text of the field
        let third = ed.try_add_level("Third", 6.200_04).unwrap();
        let second = ed.levels()[1].0;
        let (u, loc) = (Units::Metric, Loc::of(false));
        let mut d = dlg(Some(third), "Third", "6200");
        d.measure_from(Some(second), &ed.levels(), u, loc.mark);
        assert_eq!(d.z, "3200", "6.2 m less the 3 m of the second level");
        assert!(d.commit(&mut ed, u, loc), "{:?}", d.err);
        assert_eq!(ed.levels()[2].2, 6.200_04, "looking from another level moves nothing");
        d.z = "3500".into();
        assert!(d.commit(&mut ed, u, loc));
        assert!((ed.levels()[2].2 - 6.5).abs() < 1e-9);
        d.measure_from(None, &ed.levels(), u, loc.mark);
        assert_eq!(d.z, "6500");
        // a new level: the height goes on giving the elevation, read from the reference
        let mut n = dlg(None, "Fourth", "9500");
        n.measure_from(Some(second), &ed.levels(), u, loc.mark);
        n.sync(&ed.levels(), u, loc.mark, Typed::Nothing);
        assert_eq!((n.z.as_str(), n.h.as_str()), ("6500", "3000"));
        n.h = "2500".into();
        n.sync(&ed.levels(), u, loc.mark, Typed::Storey);
        assert_eq!(n.z, "6000", "6.5 + 2.5 - 3");
        assert!(n.commit(&mut ed, u, loc), "{:?}", n.err);
        assert!((ed.levels()[3].2 - 9.0).abs() < 1e-9);
    }

    #[test]
    fn three_storeys_and_a_basement_step_by_step() {
        crate::set_ui_lang(ddc_ui::Lang::En);
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        let (u, loc) = (Units::Metric, Loc::of(false));
        a.ed.tool.units = u;
        let ground = a.ed.levels()[0].0;
        assert_eq!(a.ed.levels().len(), 1);
        a.ed.try_edit_level(ground, "Level 1", 0.0).unwrap();
        // two storeys by their heights: 3.2 m and 2.9 m
        for (h, name, z) in [("3200", "Level 2", 3.2), ("2900", "Level 3", 6.1)] {
            a.start_level_edit(None);
            let mut d = a.level_edit.take().unwrap();
            d.sync(&a.ed.levels(), u, loc.mark, Typed::Nothing);
            d.h = h.into();
            d.sync(&a.ed.levels(), u, loc.mark, Typed::Storey);
            assert_eq!(d.name, name);
            assert!(d.commit(&mut a.ed, u, loc), "{:?}", d.err);
            assert!((a.ed.levels().last().unwrap().2 - z).abs() < 1e-9);
        }
        // a basement by its elevation, digit by digit: the name follows it below ground
        a.start_level_edit(None);
        let mut d = a.level_edit.take().unwrap();
        assert_eq!(d.name, "Level 4");
        for t in ["-", "-2", "-28", "-280", "-2800"] {
            d.z = t.into();
            d.sync(&a.ed.levels(), u, loc.mark, Typed::Elevation);
        }
        assert_eq!((d.name.as_str(), d.h.as_str()), ("Basement 1", "2800"));
        d.sheet = true;
        assert!(d.commit(&mut a.ed, u, loc), "{:?}", d.err);
        let mm = |a: &EditorApp| a.ed.levels().iter().map(|l| (l.2 * 1000.0).round() as i64).collect::<Vec<_>>();
        assert_eq!(mm(&a), [-2800, 0, 3200, 6100]);
        let cellar = a.ed.levels()[0].0;
        assert_eq!(a.ed.level, cellar, "the new level is the active one");
        assert_eq!(a.ed.model.sheets().unwrap().len(), 1);
        // one undo takes the level and its sheet, one redo brings both back
        a.ed.undo();
        assert_eq!((mm(&a), a.ed.model.sheets().unwrap().len()), (vec![0, 3200, 6100], 0));
        a.ed.redo();
        assert_eq!((mm(&a), a.ed.model.sheets().unwrap().len()), (vec![-2800, 0, 3200, 6100], 1));
        // a higher ground floor: everything above moves by 0.3 m, the basement stays
        let mut d = dlg(Some(ground), "Level 1", "0");
        d.sync(&a.ed.levels(), u, loc.mark, Typed::Nothing);
        assert_eq!(d.h, "3200");
        d.h = "3500".into();
        d.sync(&a.ed.levels(), u, loc.mark, Typed::Storey);
        assert!(d.commit(&mut a.ed, u, loc), "{:?}", d.err);
        assert_eq!(mm(&a), [-2800, 0, 3500, 6400]);
        a.ed.undo();
        assert_eq!(mm(&a), [-2800, 0, 3200, 6100]);
    }

    #[test]
    fn a_level_raised_past_the_next_one_with_its_height_is_one_move() {
        use crate::wall_tool::Mode;
        let mut ed = Editor::new_in_memory().unwrap();
        ed.try_add_level("Second", 3.0).unwrap();
        let first = ed.levels()[0].0;
        ed.set_level(first);
        ed.set_mode(Mode::Polyline);
        crate::schedule::test_room(&mut ed);
        ed.set_mode(Mode::Select);
        let name = ed.level_name();
        let n: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
        assert!(n > 0);
        // from 0 to 3.5 m, over the second level at 3 m, which comes to 6.5 m
        ed.try_edit_storey(first, &name, 3.5, 3.0).unwrap();
        let z: Vec<i64> = ed.levels().iter().map(|l| (l.2 * 1000.0).round() as i64).collect();
        assert_eq!(z, [3500, 6500]);
        ed.undo();
        let z: Vec<i64> = ed.levels().iter().map(|l| (l.2 * 1000.0).round() as i64).collect();
        assert_eq!(z, [0, 3000], "one undo step");
    }

    /// Whatever the new elevation, the level the window names and those above it move, no other.
    #[test]
    fn the_window_names_the_levels_that_a_storey_height_moves() {
        // a cellar, a basement, half levels at -1.5 m and 1.5 m, storeys at 0, 3 and 6 m
        const Z: [f64; 7] = [-6.0, -3.0, -1.5, 0.0, 1.5, 3.0, 6.0];
        let (u, loc) = (Units::Metric, Loc::of(false));
        for (from, old) in Z.iter().enumerate() {
            for new in [-7000, -4000, -2000, -500, 500, 2000, 3000, 3500, 7000] {
                let case = format!("from {old} m to {new} mm");
                let mut ed = Editor::new_in_memory().unwrap();
                for z in Z.iter().filter(|z| **z != 0.0) {
                    ed.try_add_level(&format!("At {z}"), *z).unwrap();
                }
                let before = ed.levels();
                let (id, name, _) = before.iter().find(|l| (l.2 - old).abs() < 1e-9).unwrap().clone();
                let mut d = dlg(Some(id), &name, &new.to_string());
                d.sync(&before, u, loc.mark, Typed::Elevation);
                let named = d.base.clone();
                assert_eq!(named.as_ref().map(|b| b.1), Z.get(from + 1).copied(), "{case}");
                let Some((_, first)) = named else {
                    assert!(d.h.is_empty(), "{case}: nothing above");
                    continue;
                };
                let was = if first * 1000.0 > f64::from(new) { first * 1000.0 - f64::from(new) } else { (first - old) * 1000.0 };
                assert_eq!(d.h, format!("{was:.0}"), "{case}");
                d.h = "10000".into();
                d.sync(&before, u, loc.mark, Typed::Storey);
                assert!(d.commit(&mut ed, u, loc), "{case}: {:?}", d.err);
                let after = ed.levels();
                let at = |id: i64| after.iter().find(|l| l.0 == id).unwrap().2;
                assert!((at(id) - f64::from(new) / 1000.0).abs() < 1e-6, "{case}");
                let rise = f64::from(new) / 1000.0 + 10.0 - first;
                for l in before.iter().filter(|l| l.0 != id) {
                    let want = if l.2 >= first { l.2 + rise } else { l.2 };
                    assert!((at(l.0) - want).abs() < 1e-6, "{case}: {} at {}", l.1, at(l.0));
                }
                ed.undo();
                assert_eq!(ed.levels(), before, "{case}: one undo step");
            }
        }
    }

    fn key_ev(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn frame(
        ctx: &egui::Context,
        st: &mut LevelEdit,
        u: Units,
        loc: Loc,
        events: Vec<egui::Event>,
    ) -> (FormOut, usize) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            events,
            ..Default::default()
        };
        let mut out = FormOut::default();
        let full = ctx.run(input, |c| {
            kit::Dialog::new("t.ux56a.level", "T", kit::DialogSize::Confirm)
                .show(c, |ui| out = level_form(ui, &mut *st, u, loc, &[]));
        });
        (out, full.shapes.len())
    }

    #[test]
    fn enter_fires_the_primary_once_and_only_when_valid() {
        for (z, fires) in [("6000", true), ("abc", false)] {
            let ctx = ddc_ui::theme::headless_ctx();
            let mut st = dlg(None, "Roof", z);
            let (u, loc) = (Units::Metric, Loc::of(false));
            for _ in 0..2 {
                frame(&ctx, &mut st, u, loc, vec![]);
            }
            frame(&ctx, &mut st, u, loc, vec![key_ev(egui::Key::Enter, false)]);
            let (first, _) = frame(&ctx, &mut st, u, loc, vec![key_ev(egui::Key::Enter, true)]);
            assert_eq!(first.done, fires, "{z}");
            let (again, _) = frame(&ctx, &mut st, u, loc, vec![]);
            assert!(!again.done && !first.cancel, "{z}");
        }
    }

    #[test]
    fn headless_render_in_both_languages_and_unit_systems() {
        for (ru, u, z) in [
            (false, Units::Metric, "3000"),
            (true, Units::Metric, "junk"),
            (false, Units::Imperial, "10'-6\""),
            (true, Units::Imperial, "10,5'"),
        ] {
            let ctx = ddc_ui::theme::headless_ctx();
            let mut st = dlg(Some(1), "Level 1", z);
            let mut shapes = 0;
            for _ in 0..3 {
                shapes = frame(&ctx, &mut st, u, Loc::of(ru), vec![]).1;
            }
            assert!(shapes > 0, "{ru} {z}");
            assert_eq!(st.z, z);
        }
    }

    #[test]
    fn esc_closes_the_new_level_dialog_and_the_canvas_waits() {
        use crate::layout_contract::{app_in, driven_ctx, pass_on};
        let mut a = app_in(ddc_ui::Lang::En);
        a.start_level_edit(None);
        let (ctx, mut th) = driven_ctx();
        let id = egui::Id::new("uxfix4.level");
        let mut draw = |c: &egui::Context| a.layout_level(c, false);
        for _ in 0..3 {
            pass_on(&ctx, &mut th, id, (1440.0, 900.0), vec![], &mut draw);
        }
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        pass_on(&ctx, &mut th, id, (1440.0, 900.0), vec![esc], &mut draw);
        assert!(a.level_edit.is_none(), "Esc left the New level dialog open");
    }

    #[test]
    fn a_new_level_takes_a_copy_of_the_active_one_in_one_undo_step() {
        use crate::layout_contract::app_in;
        let mut a = app_in(ddc_ui::Lang::En);
        let walls = (0..3).map(|k| (ddc_geom::v2(0.0, f64::from(k)), ddc_geom::v2(3.0, f64::from(k)))).collect();
        a.ed.commit_walls(walls);
        let from = a.ed.level;
        let made = a.ed.walls.len();
        a.start_level_edit(None);
        let mut st = a.level_edit.take().unwrap();
        assert_eq!(st.copy_from.as_ref().map(|c| c.0), Some(from));
        (st.name, st.z, st.copy) = ("Copy".into(), "9000".into(), true);
        let (steps, levels) = (a.ed.undo_len(), a.ed.levels().len());
        assert!(st.commit(&mut a.ed, Units::Metric, Loc::of(false)), "{:?}", st.err);
        assert!(a.ed.level != from && a.ed.walls.len() == made);
        assert_eq!((a.ed.undo_len(), a.ed.levels().len()), (steps + 1, levels + 1));
        a.ed.undo();
        assert_eq!(a.ed.levels().len(), levels);
    }

    /// A long copy asked from the window waits for the next frame; a save needs it written at once.
    #[test]
    fn a_save_writes_a_long_level_copy_at_once() {
        use crate::layout_contract::app_in;
        let mut a = app_in(ddc_ui::Lang::En);
        let walls = (0..200).map(|k| (ddc_geom::v2(0.0, f64::from(k)), ddc_geom::v2(3.0, f64::from(k)))).collect();
        a.ed.commit_walls(walls);
        a.ed.bg = true;
        a.start_level_edit(None);
        let st = a.level_edit.as_mut().unwrap();
        (st.name, st.z, st.copy, st.typed) = ("Copy".into(), "9000".into(), true, true);
        let levels = a.ed.levels().len();
        assert!(a.save_level_edit(), "{:?}", a.level_edit.as_ref().and_then(|l| l.err.clone()));
        assert!(!crate::ai::apply_job::busy());
        assert_eq!(a.ed.levels().len(), levels + 1);
    }

    #[test]
    fn a_typed_level_is_not_left_without_an_answer() {
        use crate::layout_contract::{app_in, driven_ctx, pass_on};
        let mut a = app_in(ddc_ui::Lang::En);
        a.start_level_edit(None);
        let (ctx, mut th) = driven_ctx();
        let id = egui::Id::new("uxfix4.level");
        let mut go = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            pass_on(&ctx, &mut th, id, (1440.0, 900.0), ev, &mut |c| a.layout_level(c, false));
        };
        for _ in 0..3 {
            go(&mut a, vec![]);
        }
        let st = a.level_edit.as_mut().unwrap();
        assert!(!st.typed, "an untouched dialog has nothing to ask about");
        (st.name, st.name_auto, st.typed) = ("Attic".into(), false, true);
        go(&mut a, vec![]);
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        go(&mut a, vec![esc.clone()]);
        assert!(a.level_edit.as_ref().is_some_and(|l| l.asking && l.name == "Attic"));
        // Esc on the question goes back to the dialog with the text
        for _ in 0..2 {
            go(&mut a, vec![]);
        }
        go(&mut a, vec![esc]);
        assert!(a.level_edit.as_ref().is_some_and(|l| !l.asking && l.name == "Attic"));
        let levels = a.ed.levels().len();
        assert!(a.save_level_edit());
        assert!(a.level_edit.is_none());
        assert_eq!(a.ed.levels().len(), levels + 1);
    }

    #[test]
    fn form_uses_kit_widgets_only() {
        let src = include_str!("level_win.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        for raw in ["TextEdit::singleline", "desired_width(200.0)", "[12.0, 8.0]", "egui::Grid", "DragValue"] {
            assert!(!body.contains(raw), "raw widget left: {raw}");
        }
        assert!(body.contains("TextField::new(") && body.contains("labeled_row_id("));
    }

    #[test]
    fn locale_json_is_paired() {
        let en = include_str!("../../../ui/data/i18n/en/level_props.json");
        let ru = include_str!("../../../ui/data/i18n/ru/level_props.json");
        let (en, ru): (serde_json::Value, serde_json::Value) =
            (serde_json::from_str(en).unwrap(), serde_json::from_str(ru).unwrap());
        let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&en), keys(&ru));
        assert_eq!(crate::tr_lang(false, "level_props.level.elevation", &[]), "Elevation");
    }
}
