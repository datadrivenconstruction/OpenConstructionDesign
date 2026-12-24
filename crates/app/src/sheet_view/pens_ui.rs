// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pen set editor, opened from the drawing set window: an own line-weight table, one row per
//! scale range, checked as typed with the reason beside every refused value. Save, Delete,
//! Export and Import call the same `ddc_io::sheets` functions as the assistant's `pen_set`.

use crate::ui_kit::GridExt as _;
use super::*;
use ddc_io::sheets::{PenIssue, PenRow, PenSet, PEN_ROWS_MAX, PEN_TEXT_COLS, PEN_WEIGHT_COLS};
use ddc_ui::widgets::{self, Button};

/// An edited set: `old` is the name it has in the project, None while it is new.
#[derive(Clone, Debug, PartialEq)]
pub struct PenEditor {
    pub old: Option<String>,
    pub set: PenSet,
    pub err: String,
    confirm_delete: bool,
}

fn invalid(e: io::SheetError) -> ddc_model::Error {
    ddc_model::Error::Invalid(e.0)
}

impl PenEditor {
    /// A new set with the rows of `base` under a free name.
    pub fn fresh(m: &ddc_model::Model, base: &str, ru: bool) -> Self {
        let name = io::free_name(m, &msg(ru, "pens.new_name", &[])).unwrap_or_default();
        let set = PenSet::from_profile(&name, base)
            .or_else(|_| PenSet::from_profile(&name, "iso"))
            .unwrap_or(PenSet { name, base: "iso".into(), rows: vec![] });
        Self { old: None, set, err: String::new(), confirm_delete: false }
    }

    /// The saved set of the project.
    pub fn of(set: PenSet) -> Self {
        Self { old: Some(set.name.clone()), set, err: String::new(), confirm_delete: false }
    }

    /// Issues against the project's other sets.
    pub fn issues(&self, m: &ddc_model::Model) -> Vec<PenIssue> {
        let others: Vec<String> = io::pen_sets(m)
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.name)
            .filter(|n| Some(n) != self.old.as_ref())
            .collect();
        io::validate_pen_set(&self.set, &others)
    }

    /// A row after the last closed one: it takes the coarser half of the open range.
    pub fn add_row(&mut self) {
        let rows = &mut self.set.rows;
        if rows.len() >= PEN_ROWS_MAX {
            return;
        }
        let Some(last) = rows.last().cloned() else {
            if let Ok(p) = PenSet::from_profile("", &self.set.base) {
                rows.extend(p.rows.last().cloned().map(|r| PenRow { max: None, ..r }));
            }
            return;
        };
        let prev = rows.iter().rev().find_map(|r| r.max).unwrap_or(25.0);
        let at = rows.len() - 1;
        rows.insert(at, PenRow { max: Some((prev * 2.0).min(100_000.0)), w: last.w });
    }

    /// Removes row `i`; the row before a removed last row takes every coarser scale.
    pub fn remove_row(&mut self, i: usize) {
        let rows = &mut self.set.rows;
        if i < rows.len() && rows.len() > 1 {
            rows.remove(i);
            if let Some(l) = rows.last_mut() {
                l.max = None;
            }
        }
    }

    /// The rows of the base profile again.
    pub fn reset_rows(&mut self) {
        if let Ok(p) = PenSet::from_profile(&self.set.name, &self.set.base) {
            self.set.rows = p.rows;
        }
    }
}

/// Words of an issue in the UI language.
pub fn issue_text(ru: bool, i: &PenIssue) -> String {
    let mut args = i.args();
    for a in &mut args {
        if a.0 == "field" {
            a.1 = msg(ru, &format!("pens.col.{}", a.1), &[]);
        }
    }
    let refs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    msg(ru, i.key(), &refs)
}

/// Saves the edited set as one undo step; the name it is saved under.
pub fn save(ed: &mut Editor, e: &PenEditor, ru: bool) -> Result<String, String> {
    let (old, set) = (e.old.clone(), e.set.clone());
    op_in(ed, ru, move |m| io::save_pen_set(m, old.as_deref(), &set).map(|_| ()).map_err(invalid))?;
    Ok(e.set.name.trim().to_string())
}

/// Removes the set as one undo step; its sheets go back to their title block's weights.
pub fn delete(ed: &mut Editor, name: &str, ru: bool) -> Result<(), String> {
    let name = name.to_string();
    op_in(ed, ru, move |m| io::delete_pen_set(m, &name).map_err(invalid))
}

/// Adds the set of a template file's text; the name it got.
pub fn import_text(ed: &mut Editor, text: &str, ru: bool) -> Result<String, String> {
    let set = io::pen_set_from_template(text).map_err(|e| e.0)?;
    let name = io::free_name(&ed.model, &set.name).map_err(|e| e.0)?;
    let text = text.to_string();
    op_in(ed, ru, move |m| io::import_pen_set(m, &text).map(|_| ()).map_err(invalid))?;
    Ok(name)
}

/// A file name for the template of `name`: letters, digits, space, '-' and '_' kept.
fn file_of(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .collect();
    let s = s.trim();
    format!("{}.pens.json", if s.is_empty() { "pens" } else { s })
}

/// Asks where to write the template of `set`, then writes it.
pub fn export(app: &mut EditorApp, set: &PenSet, ru: bool) {
    let text = io::pen_set_template(set);
    crate::file_pick::Dlg::new()
        .add_filter("JSON", &["json"])
        .set_file_name(file_of(&set.name))
        .save_file_then(app, move |app, path| {
            let Some(p) = path else { return };
            let shown = p.display().to_string();
            match ddc_io::fsutil::replace_durably_bytes(&p, text.as_ref()) {
                Ok(()) => app.sh.toasts.push(Level::Info, msg(ru, "pens.exported", &[("path", &shown)]), None),
                Err(e) => {
                    let e = e.to_string();
                    app.sh.toasts.push(Level::Error, msg(ru, "pens.write_failed", &[("path", &shown), ("err", &e)]), None)
                }
            }
        });
}

/// Asks for a template file and adds its set to the project.
pub fn import(app: &mut EditorApp, ru: bool) {
    crate::file_pick::Dlg::new().add_filter("JSON", &["json"]).pick_file_then(app, move |app, path| {
        let Some(p) = path else { return };
        let shown = p.display().to_string();
        let read = match ddc_model::fs::metadata(&p) {
            Ok(md) if md.len() > io::PEN_TEMPLATE_MAX_BYTES as u64 => Err(msg(
                ru,
                "pens.too_big",
                &[("path", &shown), ("max", &io::PEN_TEMPLATE_MAX_BYTES.to_string())],
            )),
            _ => ddc_model::fs::read_to_string(&p).map_err(|e| e.to_string()),
        };
        match read.and_then(|t| import_text(&mut app.ed, &t, ru)) {
            Ok(name) => app.sh.toasts.push(Level::Info, msg(ru, "pens.imported", &[("name", &name)]), None),
            Err(e) => app.sh.toasts.push(Level::Error, msg(ru, "pens.import_failed", &[("path", &shown), ("err", &e)]), None),
        }
    });
}

/// One number cell named `salt`; a refused value gets the error outline and its reason on
/// hover. True when the value changed.
fn cell(ui: &mut egui::Ui, th: &Theme, ru: bool, salt: (usize, &str), v: &mut f64, why: Option<String>) -> bool {
    let (step, dec) = match salt.1 {
        "max" => (10.0, 0),
        c if PEN_TEXT_COLS.contains(&c) => (0.5, 1),
        _ => (0.05, 2),
    };
    let before = *v;
    let fmt = ddc_ui::widgets::NumberFormat::for_lang(crate::flag_lang(ru));
    let col = msg(ru, &format!("pens.col.{}", salt.1), &[]);
    let name = format!("{col}, {}", salt.0 + 1);
    let out = widgets::NumberField::new(("pens.cell", salt.0, salt.1), v, fmt)
        .labelled_by(egui::Id::new(("pens.col", salt.1)), &name)
        .decimals(dec)
        .step(step)
        .width(CELL_W)
        .show(ui, th);
    mark(ui, th, &out.response, why);
    *v != before
}

/// Width of a number cell: "100000" or "20.00" with room to spare.
const CELL_W: f32 = 64.0;

fn mark(ui: &egui::Ui, th: &Theme, r: &egui::Response, why: Option<String>) {
    if let Some(w) = why {
        ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, Stroke::new(1.5, th.sem().error), egui::StrokeKind::Outside);
        r.clone().on_hover_text(w);
    }
}

/// Name, base and the table with its row actions; true when something changed.
fn table_ui(ui: &mut egui::Ui, ru: bool, e: &mut PenEditor, issues: &[PenIssue]) -> bool {
    let th = ddc_ui::theme::of(ui.ctx());
    let mut changed = false;
    let name_issue = issues.iter().find(|i| i.key().starts_with("pens.err.name")).map(|i| issue_text(ru, i));
    let name_key = msg(ru, "pens.name", &[]);
    widgets::form::field_row(ui, &th, &name_key, kit::ROW_LABEL_W, |ui, lid| {
        let w = ui.available_width();
        let r = widgets::TextField::new(&mut e.set.name)
            .id_salt("pens.name")
            .labelled_by(lid, &name_key)
            .width(w)
            .error(name_issue.is_some())
            .show(ui, &th)
            .response;
        if r.changed() {
            if let Some((cut, _)) = e.set.name.char_indices().nth(io::PEN_NAME_MAX) {
                e.set.name.truncate(cut);
            }
            changed = true;
        }
        mark(ui, &th, &r, name_issue);
    });
    let bases = super::dset::standard_names(ru);
    let items: Vec<&str> = bases.iter().map(String::as_str).collect();
    let mut at = super::dset::standard_at(&e.set.base);
    if super::props::pick_row(ui, &th, &msg(ru, "pens.base", &[]), "pens.base", &mut at, &items, "") {
        e.set.base = super::dset::STANDARDS[at].to_string();
        changed = true;
    }
    ui.horizontal(|ui| {
        let tip = msg(ru, "pens.reset.tip", &[]);
        if Button::secondary(&msg(ru, "pens.reset", &[])).small().show(ui, &th).on_hover_text(tip).clicked() {
            e.reset_rows();
            changed = true;
        }
    });
    ui.add_space(space::SM);
    let n = e.set.rows.len();
    egui::ScrollArea::horizontal().id_salt("pens.table").show(ui, |ui| {
        egui::Grid::new("pens.grid").striped(true).spacing([space::SM, space::XS]).show_sided(ui, "pens.grid", |ui| {
            // a header wraps inside its column: a long word of another language never widens the table
            let head = |ui: &mut egui::Ui, key: &str| {
                ui.scope(|ui| {
                    ui.set_max_width(CELL_W);
                    ui.add(egui::Label::new(RichText::new(msg(ru, &format!("pens.col.{key}"), &[])).strong()).wrap())
                })
                .inner
                .on_hover_text(msg(ru, &format!("pens.col.{key}.tip"), &[]));
            };
            head(ui, "max");
            for c in PEN_WEIGHT_COLS.iter().chain(&PEN_TEXT_COLS) {
                head(ui, *c);
            }
            ui.label("");
            ui.end_row();
            let mut remove = None;
            for (i, row) in e.set.rows.iter_mut().enumerate() {
                let why = |col: Option<&str>| {
                    issues
                        .iter()
                        .filter(|x| x.row() == Some(i))
                        .find(|x| match (x, col) {
                            (PenIssue::Value { col: c, .. }, Some(k)) => *c == k,
                            (PenIssue::Value { .. }, None) => false,
                            (_, None) => true,
                            _ => false,
                        })
                        .map(|x| issue_text(ru, x))
                };
                match row.max.as_mut() {
                    Some(m) => changed |= cell(ui, &th, ru, (i, "max"), m, why(None)),
                    None => {
                        let last = issues.iter().find(|x| matches!(x, PenIssue::LastClosed { .. })).map(|x| issue_text(ru, x));
                        let r = ui
                            .label(RichText::new(msg(ru, "pens.any_coarser", &[])).color(th.sem().text_secondary))
                            .on_hover_text(msg(ru, "pens.any_coarser.tip", &[]));
                        mark(ui, &th, &r, last);
                    }
                }
                for c in PEN_WEIGHT_COLS.iter().chain(&PEN_TEXT_COLS) {
                    let mut v = row.w.get(c);
                    if cell(ui, &th, ru, (i, *c), &mut v, why(Some(*c))) {
                        row.w.set(c, v);
                        changed = true;
                    }
                }
                let one = n <= 1;
                let remove_text = msg(ru, "pens.row.remove", &[]);
                let btn = Button::quiet(&remove_text).small();
                let want = btn.width(ui, &th);
                let btn = btn.min_width(want);
                let r = ui.add_enabled_ui(!one, |ui| btn.show(ui, &th)).inner;
                let r = r.on_disabled_hover_text(msg(ru, "pens.row.remove.one", &[]));
                if r.on_hover_text(msg(ru, "pens.row.remove.tip", &[])).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
            if let Some(i) = remove {
                e.remove_row(i);
                changed = true;
            }
        });
    });
    let full = n >= PEN_ROWS_MAX;
    let max = PEN_ROWS_MAX.to_string();
    let r = ui
        .add_enabled_ui(!full, |ui| Button::secondary(&msg(ru, "pens.row.add", &[])).small().show(ui, &th))
        .inner
        .on_disabled_hover_text(msg(ru, "pens.row.add.full", &[("max", &max)]));
    if r.on_hover_text(msg(ru, "pens.row.add.tip", &[])).clicked() {
        e.add_row();
        changed = true;
    }
    changed
}

/// The editor window; false when it closes. `saved` gets the name of a set saved or deleted
/// (empty after a delete), so the drawing set window can follow it.
pub(super) fn pens_window(
    ctx: &egui::Context,
    app: &mut EditorApp,
    ru: bool,
    e: &mut PenEditor,
    saved: &mut Option<String>,
) -> bool {
    let (mut keep, mut open) = (true, true);
    let (mut save_now, mut delete_now, mut export_now) = (false, false, false);
    let issues = e.issues(&app.ed.model);
    let title = msg(ru, "pens.title", &[]);
    kit::Dialog::new("pen_sets", title, kit::DialogSize::Wide).left_to_right("number table").open(&mut open).show(ctx, |ui| {
        let th = ddc_ui::theme::of(ui.ctx());
        ui.label(RichText::new(msg(ru, "pens.note", &[])).color(th.sem().text_secondary));
        ui.add_space(space::SM);
        if table_ui(ui, ru, e, &issues) {
            e.err.clear();
            e.confirm_delete = false;
        }
        let issues = e.issues(&app.ed.model);
        for i in &issues {
            ui.label(RichText::new(issue_text(ru, i)).color(th.sem().error));
        }
        if !e.err.is_empty() {
            ui.label(RichText::new(&e.err).color(th.sem().error));
        }
        if e.confirm_delete {
            let name = e.old.clone().unwrap_or_default();
            ui.label(msg(ru, "pens.delete.ask", &[("name", &name)]));
            ui.horizontal(|ui| {
                if kit::confirm_danger_button(ui, msg(ru, "pens.delete", &[]), true).clicked() {
                    delete_now = true;
                }
                if kit::cancel_button(ui, msg(ru, "sheets.cancel", &[])).clicked() {
                    e.confirm_delete = false;
                }
            });
        }
        let blocked = issues.first().map(|i| issue_text(ru, i));
        kit::dialog_footer_split(
            ui,
            |ui| {
                let r = kit::danger_button(ui, msg(ru, "pens.delete", &[]), e.old.is_some())
                    .on_disabled_hover_text(msg(ru, "pens.delete.new", &[]));
                if r.on_hover_text(msg(ru, "pens.delete.tip", &[])).clicked() {
                    e.confirm_delete = true;
                }
            },
            |ui| {
                if kit::primary_action_table(ui, msg(ru, "pens.save", &[]), blocked.as_deref()) {
                    save_now = true;
                }
                if kit::cancel_button(ui, msg(ru, "sheets.cancel", &[])).clicked() {
                    keep = false;
                }
                let why = blocked.clone().unwrap_or_default();
                let r = ui
                    .add_enabled_ui(blocked.is_none(), |ui| kit::secondary_button(ui, msg(ru, "pens.export", &[])))
                    .inner
                    .on_disabled_hover_text(why);
                if r.on_hover_text(msg(ru, "pens.export.tip", &[])).clicked() {
                    export_now = true;
                }
            },
        );
    });
    if save_now {
        match save(&mut app.ed, e, ru) {
            Ok(name) => {
                *saved = Some(name);
                keep = false;
            }
            Err(err) => e.err = err,
        }
    }
    if delete_now {
        let name = e.old.clone().unwrap_or_default();
        match delete(&mut app.ed, &name, ru) {
            Ok(()) => {
                *saved = Some(String::new());
                keep = false;
            }
            Err(err) => e.err = err,
        }
    }
    if export_now {
        export(app, &e.set, ru);
    }
    keep && open
}
