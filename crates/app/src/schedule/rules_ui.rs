// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The editor of cell colours, one for the schedule table and the project schedules window: a
//! rule is a column, a condition, a value and a colour, each picked, with the rows it colours
//! counted and shown. A condition stays stored as the text of the filter row; [`split`] and
//! [`join`] turn it into the picked parts and back, and it is written only when one changes.

use crate::off_why::Why as _;
use super::paint::{winners, Rule, Tint, INK};
use super::{fmt, header, is_empty_word, operand, split_unit, Col, Kind, Val};
use crate::units::{fmt_num, ui_decimal_mark, Units};
use ddc_ui::i18n::Lang;
use ddc_ui::theme::{control, space, Role, Theme};
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table, TextField};

/// Width of a value field.
const VALUE_W: f32 = 110.0;
/// Width of the condition list; the longest names take half as much again.
const OP_W: f32 = 130.0;
/// Width of the example table.
const SAMPLE_W: f32 = 560.0;
/// Rows and columns of the example at most.
const SAMPLE_ROWS: usize = 6;
const SAMPLE_COLS: usize = 4;
/// Rows counted in one frame: a big table is counted over several, the window stays alive.
const SLICE: usize = 2000;

/// How the condition of a rule compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Has,
    HasNot,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Between,
    Filled,
    Empty,
    /// A typed condition without a name here: its text is shown whole.
    Other,
}

impl Op {
    const TEXT: [Op; 4] = [Op::Has, Op::HasNot, Op::Filled, Op::Empty];
    const NUMBER: [Op; 11] = [
        Op::Lt, Op::Le, Op::Gt, Op::Ge, Op::Eq, Op::Ne, Op::Between, Op::Has, Op::HasNot, Op::Filled, Op::Empty,
    ];

    fn label_key(self) -> &'static str {
        match self {
            Op::Has => "view_gfx.op.contains",
            Op::HasNot => "view_gfx.op.not_contains",
            Op::Eq => "view_gfx.op.eq",
            Op::Ne => "view_gfx.op.ne",
            Op::Lt => "view_gfx.op.lt",
            Op::Le => "view_gfx.op.le",
            Op::Gt => "view_gfx.op.gt",
            Op::Ge => "view_gfx.op.ge",
            Op::Between => "sch.fmt.between",
            Op::Filled => "view_gfx.op.exists",
            Op::Empty => "view_gfx.op.missing",
            Op::Other => "sch.fmt.other",
        }
    }

    /// The operands are numbers.
    fn counts(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Between)
    }
}

/// The picked parts of a condition.
#[derive(Clone, Debug, PartialEq)]
pub struct Cond {
    pub op: Op,
    pub a: String,
    /// The other end of a range.
    pub b: String,
}

/// The parts of a stored condition, read as `matches` reads it; `number`: the column has numbers.
pub fn split(when: &str, number: bool) -> Cond {
    let cond = |op, a: &str, b: &str| Cond { op, a: a.trim().into(), b: b.trim().into() };
    let f = when.trim();
    if let Some(rest) = f.strip_prefix('!') {
        if is_empty_word(rest.trim()) {
            return cond(Op::Filled, "", "");
        }
        let inner = split(rest, number);
        return match inner.op {
            Op::Has => cond(Op::HasNot, &inner.a, ""),
            _ => cond(Op::Other, f, ""),
        };
    }
    if let Some(rest) = f.strip_prefix("<>") {
        return if number { cond(Op::Ne, rest, "") } else { cond(Op::Other, f, "") };
    }
    if is_empty_word(f) {
        return cond(Op::Empty, "", "");
    }
    if number {
        for (mark, op) in [(">=", Op::Ge), ("<=", Op::Le), (">", Op::Gt), ("<", Op::Lt), ("=", Op::Eq)] {
            if let Some(rest) = f.strip_prefix(mark) {
                return cond(op, rest, "");
            }
        }
        if let Some((a, b)) = f.split_once("..") {
            return cond(Op::Between, a, b);
        }
    }
    cond(Op::Has, f, "")
}

pub fn join(c: &Cond) -> String {
    let a = &c.a;
    match c.op {
        Op::Has | Op::Other => a.clone(),
        Op::HasNot => format!("!{a}"),
        Op::Eq => format!("={a}"),
        Op::Ne => format!("<>{a}"),
        Op::Lt => format!("<{a}"),
        Op::Le => format!("<={a}"),
        Op::Gt => format!(">{a}"),
        Op::Ge => format!(">={a}"),
        Op::Between => format!("{a}..{}", c.b),
        Op::Filled => "!empty".into(),
        Op::Empty => "empty".into(),
    }
}

/// The rows the rules are tried on.
pub struct Source<'a> {
    /// Columns a rule can read.
    pub cols: &'a [Col],
    /// Places in `cols` of the columns the schedule shows.
    pub shown: &'a [usize],
    /// Shown rows, in display order.
    pub rows: &'a [u32],
    /// Value of a row in a column of `cols`.
    pub val: &'a dyn Fn(u32, usize) -> Option<&'a Val>,
    /// Changes whenever the rows do.
    pub stamp: u64,
}

/// What the rules do to the rows, counted over one or more frames.
#[derive(Clone)]
struct Tally {
    key: (Vec<Rule>, u64, Units, Lang),
    /// Frame it was last used in: an editor opened again counts anew.
    pass: u64,
    next: usize,
    /// Rows each rule colours.
    n: Vec<usize>,
    /// Rows of the example.
    pick: Vec<u32>,
    plain: bool,
}

impl Tally {
    fn new(key: (Vec<Rule>, u64, Units, Lang)) -> Self {
        let n = vec![0; key.0.len()];
        Self { key, pass: 0, next: 0, n, pick: vec![], plain: false }
    }

    fn done(&self, src: &Source) -> bool {
        self.next >= src.rows.len()
    }

    /// Counts the next rows; the example takes the first row of every rule and one without colour.
    fn step(&mut self, src: &Source) {
        let end = (self.next + SLICE).min(src.rows.len());
        for &i in &src.rows[self.next..end] {
            let mut won: Vec<usize> =
                winners(&self.key.0, src.cols, |j| (src.val)(i, j), src.shown, self.key.2).into_iter().flatten().collect();
            won.sort_unstable();
            won.dedup();
            let fresh = won.iter().any(|&n| self.n[n] == 0) || (won.is_empty() && !self.plain);
            self.plain |= won.is_empty();
            for n in won {
                self.n[n] += 1;
            }
            if fresh && self.pick.len() < SAMPLE_ROWS {
                self.pick.push(i);
            }
        }
        self.next = end;
    }
}

fn tally(ui: &egui::Ui, id: egui::Id, rules: &[Rule], src: &Source, u: Units, lang: Lang) -> Tally {
    let pass = ui.ctx().cumulative_pass_nr();
    let key = (rules.to_vec(), src.stamp, u, lang);
    let kept = ui.data(|d| d.get_temp::<Tally>(id)).filter(|t| t.key == key && pass <= t.pass + 2);
    let mut t = kept.unwrap_or_else(|| Tally::new(key));
    t.pass = pass;
    if !t.done(src) {
        t.step(src);
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// The parts as the person types them: a half typed word may already read as another condition.
#[derive(Clone)]
struct Typing {
    when: String,
    cond: Cond,
}

fn swatch(ui: &mut egui::Ui, c: Tint) {
    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(space::LG), egui::Sense::hover());
    ui.painter().rect_filled(r, 2.0, super::ui::rgb(c.rgb()));
    ui.painter().rect_stroke(r, 2.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
}

/// What a click on the buttons of a row asks for.
enum Act {
    Drop(usize),
    Swap(usize, usize),
}

/// The rules as rows with an example of the result. `salt` keeps two editors apart.
pub fn editor(ui: &mut egui::Ui, th: &Theme, salt: &str, rules: &mut Vec<Rule>, src: &Source, u: Units, lang: Lang) {
    let tr = |k: &str| crate::tr_in(lang, k, &[]);
    let id = ui.id().with(("ddc.fmt", salt));
    ui.label(th.rich(Role::Body, &tr("sch.fmt.help")));
    let t = tally(ui, id.with("tally"), rules, src, u, lang);
    let done = t.done(src);
    let titles: Vec<String> = src.cols.iter().map(|c| header(c, u)).collect();
    let last = rules.len().saturating_sub(1);
    let mut act = None;
    for (n, r) in rules.iter_mut().enumerate() {
        ui.push_id((salt, n), |ui| {
            if r.raw.as_ref().is_none_or(|j| j.is_object()) {
                let amiss = ui.horizontal(|ui| condition(ui, th, id.with(("typing", n)), r, src.cols, &titles, u, lang)).inner;
                // on its own line: beside two values it would leave the window
                if amiss {
                    ui.label(egui::RichText::new(tr("click.err.number")).color(th.sem().error));
                }
            }
            if let Some(text) = r.unread() {
                let say = crate::tr_in(lang, "sch.fmt.unread", &[("t", &text)]);
                ui.label(egui::RichText::new(say).color(th.sem().error));
            }
            ui.horizontal(|ui| {
                if r.raw.as_ref().is_none_or(|j| j.is_object()) {
                    colour(ui, th, r, lang);
                    widgets::checkbox(ui, th, &mut r.row, &tr("sch.fmt.row"));
                }
                if widgets::glyph_button(ui, "move-up", n > 0, &tr("features.up")).why_off("end").clicked() {
                    act = Some(Act::Swap(n, n - 1));
                }
                if widgets::glyph_button(ui, "move-down", n < last, &tr("features.down")).why_off("end").clicked() {
                    act = Some(Act::Swap(n, n + 1));
                }
                if widgets::glyph_button(ui, "delete", true, &tr("sch.fmt.delete")).clicked() {
                    act = Some(Act::Drop(n));
                }
                if r.acts() {
                    let rows = match done {
                        true => fmt_num(t.n.get(n).copied().unwrap_or(0) as f64, 0),
                        false => "\u{2026}".into(),
                    };
                    let say = crate::tr_in(lang, "sch.fmt.count", &[("n", &rows)]);
                    ui.label(egui::RichText::new(say).color(th.sem().text_secondary));
                }
            });
        });
        ui.add_space(space::XS);
    }
    match act {
        Some(Act::Drop(n)) => {
            rules.remove(n);
        }
        Some(Act::Swap(a, b)) => rules.swap(a, b),
        None => {}
    }
    if Button::secondary(&tr("sch.fmt.add")).small().show(ui, th).clicked() {
        let key = src.shown.first().and_then(|&j| src.cols.get(j)).map(|c| c.key.clone()).unwrap_or_default();
        rules.push(Rule { key, ..Default::default() });
    }
    // the rules may have changed in this frame: the example shows those that were counted
    if done && t.key.0.iter().any(Rule::acts) && !t.pick.is_empty() {
        sample(ui, th, salt, &t, src, &titles, lang);
    }
}

/// Column, condition and value; true when a value that has to be a number is none.
#[allow(clippy::too_many_arguments)]
fn condition(ui: &mut egui::Ui, th: &Theme, id: egui::Id, r: &mut Rule, cols: &[Col], titles: &[String], u: Units, lang: Lang) -> bool {
    let tr = |k: &str| crate::tr_in(lang, k, &[]);
    let at = cols.iter().position(|c| c.key == r.key);
    let kind = at.map(|j| cols[j].kind);
    // without its column the text is read as numbers: ">5" is no word to look for
    let number = |k: Option<Kind>| k.is_none_or(Kind::numeric);
    let held = ui.data(|d| d.get_temp::<Typing>(id)).filter(|t| t.when == r.when);
    let mut c = held.map_or_else(|| split(&r.when, number(kind)), |t| t.cond);

    // a rule on a column the schedule no longer has keeps its key until another is picked
    let mut names: Vec<&str> = titles.iter().map(String::as_str).collect();
    if at.is_none() {
        names.push(&r.key);
    }
    let mut i = at.unwrap_or(cols.len());
    let moved = ddc_ui::widgets::field::in_row_named(&tr("xlcell.col_col"), || widgets::dropdown(ui, th, "col", &mut i, &names, None)).changed();

    let mut ops = if number(kind) { Op::NUMBER.to_vec() } else { Op::TEXT.to_vec() };
    if !ops.contains(&c.op) {
        ops.push(c.op);
    }
    let words: Vec<String> = ops.iter().map(|o| tr(o.label_key())).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut k = ops.iter().position(|o| *o == c.op).unwrap_or(0);
    let asked = ddc_ui::widgets::field::in_row_named(&tr("sch.fmt.when"), || widgets::dropdown(ui, th, "op", &mut k, &words, Some(OP_W)));
    if asked.on_hover_text(tr("sch.fmt.when")).changed() {
        if c.op == Op::Other {
            c.a.clear();
        }
        c.op = ops[k];
        r.when = join(&c);
    }

    let (mut typed, mut focus, mut amiss) = (false, false, false);
    if !matches!(c.op, Op::Filled | Op::Empty) {
        let name = tr("fe.col.value");
        let mark = ui_decimal_mark();
        // the end without a unit takes the unit of the other, as the condition does
        let bad = |s: &str, other: &str| match kind {
            Some(k) if c.op.counts() && !s.trim().is_empty() => {
                let unit = Some(split_unit(other).1).filter(|w| !w.is_empty() && split_unit(s).1.is_empty());
                operand(s, k, u, mark, unit).is_none()
            }
            _ => false,
        };
        let wrong = (bad(&c.a, &c.b), bad(&c.b, &c.a));
        let not_number = tr("click.err.number");
        let mut one = |ui: &mut egui::Ui, salt: &str, s: &mut String, wrong: bool| {
            let out = TextField::new(s)
                .id_salt(salt)
                .hint(&name)
                .labelled_by(id.with((salt, "lbl")), &name)
                .error(wrong)
                .error_text(if wrong { not_number.as_str() } else { "" })
                .width(VALUE_W)
                .show(ui, th);
            typed |= out.changed;
            focus |= out.response.has_focus();
        };
        one(ui, "a", &mut c.a, wrong.0);
        if c.op == Op::Between {
            ui.label("\u{2013}");
            one(ui, "b", &mut c.b, wrong.1);
        }
        amiss = wrong.0 || wrong.1;
    }
    if typed {
        r.when = join(&c);
    }
    if typed || focus {
        ui.data_mut(|d| d.insert_temp(id, Typing { when: r.when.clone(), cond: c.clone() }));
    } else {
        ui.data_mut(|d| d.remove::<Typing>(id));
    }

    if let (true, Some(col)) = (moved, cols.get(i)) {
        r.key = col.key.clone();
        // words have no order: a comparison with a number becomes a search for its text
        if !col.kind.numeric() && c.op.counts() {
            r.when = join(&Cond { op: Op::Has, ..c });
        }
    }
    amiss
}

fn colour(ui: &mut egui::Ui, th: &Theme, r: &mut Rule, lang: Lang) {
    let names = Tint::ALL.map(|c| crate::tr_in(lang, c.label_key(), &[]));
    let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
    let odd = r.odd_tint().map(str::to_string);
    if let Some(o) = &odd {
        names.push(o);
    }
    let mut k = match &odd {
        Some(_) => Tint::ALL.len(),
        None => Tint::ALL.iter().position(|c| *c == r.tint).unwrap_or(0),
    };
    swatch(ui, r.tint);
    let mark = |ui: &mut egui::Ui, i: usize| swatch(ui, Tint::ALL.get(i).copied().unwrap_or(Tint::Gray));
    let picked = ddc_ui::widgets::field::in_row_named(&crate::tr_in(lang, "view_gfx.mat.color", &[]), || widgets::dropdown_marked(ui, th, "tint", &mut k, &names, Some(control::DROPDOWN_W), None, Some(&mark))).changed();
    if let (true, Some(t)) = (picked, Tint::ALL.get(k)) {
        r.set_tint(*t);
    }
}

/// A few rows as the schedule will show them: the first column and those the rules read.
fn sample(ui: &mut egui::Ui, th: &Theme, salt: &str, t: &Tally, src: &Source, titles: &[String], lang: Lang) {
    let (rules, _, u, _) = &t.key;
    let mut at: Vec<usize> = src.shown.first().copied().into_iter().collect();
    for r in rules.iter().filter(|r| r.acts()) {
        if let Some(j) = src.cols.iter().position(|c| c.key == r.key).filter(|j| !at.contains(j)) {
            at.push(j);
        }
    }
    at.truncate(SAMPLE_COLS);
    let heads: Vec<Column> = at.iter().map(|&j| Column::text(&titles[j]).sortable(false)).collect();
    ui.add_space(space::SM);
    ui.label(egui::RichText::new(crate::tr_in(lang, "norms.example", &[])).strong());
    let won: Vec<Vec<Option<usize>>> =
        t.pick.iter().map(|&i| winners(rules, src.cols, |j| (src.val)(i, j), &at, *u)).collect();
    ui.scope(|ui| {
        ui.set_max_width(SAMPLE_W.min(ui.available_width()));
        Table::new(("ddc.fmt.sample", salt), &heads, t.pick.len()).show(
            ui,
            th,
            &mut None,
            |_| RowState::Normal,
            |r, c| {
                let text = (src.val)(t.pick[r], at[c]).map_or_else(String::new, |v| fmt(v, src.cols[at[c]].kind, *u));
                let fill = won[r][c].map(|n| (super::ui::rgb(rules[n].tint.rgb()), super::ui::rgb(INK)));
                Cell::text(text).with_fill(fill)
            },
        );
    });
}

#[cfg(test)]
#[path = "rules_ui_tests.rs"]
mod tests;
