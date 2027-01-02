// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The project's layer table for the DWG export, opened from the sheet sets window: a layer
//! name, colour and line weight for each part of a drawing and each element category, saved in
//! the project or as a file.

use crate::fault::Said as _;
use super::*;
use crate::off_why::Why as _;
use crate::ui_kit::GridExt as _;
use ddc_io::sheets::{LayerFileError, LayerIssue, LayerRow, LayerTable, LAYERS, LAYER_FILE_MAX, LAYER_NAME_MAX, LAYER_WEIGHT_MAX};
use ddc_ui::widgets;

const NAME_W: f32 = 160.0;
const CELL_W: f32 = 72.0;
const TABLE_MAX_H: f32 = 390.0;

pub struct LayersWin {
    pub table: LayerTable,
    /// The table as it was opened or put in its place.
    start: LayerTable,
    err: String,
    /// What waits for the answer about an edited table.
    pub(super) ask: Option<Next>,
}

/// A step that leaves the edited table.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Close,
    /// The standard layers or a loaded file.
    Take(LayerTable),
}

impl LayersWin {
    pub fn new(ed: &Editor, ru: bool) -> Self {
        let (table, err) = match io::dwg_layers(&ed.model) {
            Ok(t) => (t.unwrap_or_default(), String::new()),
            Err(e) => (LayerTable::default(), file_error_text(ru, &e)),
        };
        Self { start: table.clone(), table, err, ask: None }
    }

    /// The table has edits nobody saved.
    pub fn dirty(&self) -> bool {
        self.table != self.start
    }

    /// Takes the step, or asks first when it would lose edits. False: the window closes.
    pub fn leave(&mut self, next: Next) -> bool {
        if self.dirty() {
            self.ask = Some(next);
            return true;
        }
        self.go(next)
    }

    /// Close, Esc and the cross. False: the window closes.
    pub fn close(&mut self) -> bool {
        self.leave(Next::Close)
    }

    fn go(&mut self, next: Next) -> bool {
        let Next::Take(t) = next else { return false };
        self.table = t;
        self.err.clear();
        true
    }

    /// The answer to the question; a refused save keeps the table. False: the window closes.
    pub fn answer(&mut self, ed: &mut Editor, ru: bool, a: kit::Unsaved) -> bool {
        let Some(next) = self.ask.take() else { return true };
        match a {
            kit::Unsaved::Keep => return true,
            kit::Unsaved::Save => {
                if let Err(e) = save(ed, ru, &self.table) {
                    self.err = e;
                    return true;
                }
                self.start = self.table.clone();
            }
            kit::Unsaved::Discard => self.table = self.start.clone(),
        }
        self.go(next)
    }
}

/// Name of a table row, counted as in [`LayerIssue`]: the drawing parts, then the categories.
pub fn row_label(ru: bool, row: usize) -> String {
    if let Some(l) = LAYERS.get(row) {
        if *l == "Unbuilt" {
            let end = |c: char| c.is_whitespace() || matches!(c, ':' | '\u{ff1a}');
            return msg(ru, "topo.info.warnings", &[]).trim_end_matches(end).to_string();
        }
        return msg(ru, &format!("dwg_layers.part.{}", l.to_lowercase()), &[]);
    }
    let Some((cat, cut)) = io::layer_cat(row - LAYERS.len()) else { return String::new() };
    let name = msg(ru, &format!("view_gfx.cat.{cat}"), &[]);
    msg(ru, if cut { "dwg_layers.band.cut" } else { "dwg_layers.band.view" }, &[("category", &name)])
}

pub fn issue_text(ru: bool, i: &LayerIssue) -> String {
    let at = row_label(ru, i.row());
    match i {
        LayerIssue::Name(_) => msg(ru, "dwg_layers.err.name", &[("part", &at), ("max", &LAYER_NAME_MAX.to_string())]),
        LayerIssue::Weight(_) => msg(ru, "dwg_layers.err.weight", &[("part", &at), ("max", &LAYER_WEIGHT_MAX.to_string())]),
        LayerIssue::Same(_, o) => msg(ru, "dwg_layers.err.same", &[("part", &at), ("other", &row_label(ru, *o))]),
    }
}

pub fn file_error_text(ru: bool, e: &LayerFileError) -> String {
    match e {
        LayerFileError::Size => msg(ru, "dwg_layers.err.size", &[("max", &(LAYER_FILE_MAX / 1024).to_string())]),
        LayerFileError::Format => msg(ru, "dwg_layers.err.format", &[]),
        LayerFileError::Version(v) => msg(ru, "dwg_layers.err.version", &[("version", v)]),
        LayerFileError::Part(row, name) => msg(ru, "dwg_layers.err.part", &[("row", &row.to_string()), ("part", name)]),
        LayerFileError::Value(k) => msg(ru, "dwg_layers.err.value", &[("part", &row_label(ru, *k))]),
        LayerFileError::Row(i) => issue_text(ru, i),
        LayerFileError::Project(e) => e.clone(),
    }
}

/// Keeps the table in the project: one undo step.
pub fn save(ed: &mut Editor, ru: bool, t: &LayerTable) -> Result<(), String> {
    let t = t.clone();
    op_in(ed, ru, move |m| io::save_dwg_layers(m, &t).map_err(|e| ddc_model::Error::Invalid(e.0)))
}

fn export(app: &mut EditorApp, ru: bool, text: String) {
    let pick = crate::file_pick::Dlg::new().add_filter("JSON", &["json"]).set_file_name("layers.dwg-layers.json".to_string());
    pick.save_file_then(app, move |app, path| {
        let Some(p) = path else { return };
        let shown = p.display().to_string();
        let (level, m) = match ddc_io::fsutil::replace_durably_bytes(&p, text.as_ref()) {
            Ok(()) => (Level::Info, msg(ru, "dwg_layers.exported", &[("path", &shown)])),
            Err(e) => (Level::Error, format!("{shown}: {e}")),
        };
        app.sh.toasts.push(level, m, None);
    });
}

/// Reads a layer file into the open window; the project changes with Save only.
fn import(app: &mut EditorApp, ru: bool) {
    crate::file_pick::Dlg::new().add_filter("JSON", &["json"]).pick_file_then(app, move |app, path| {
        let Some(p) = path else { return };
        let shown = p.display().to_string();
        let small = ddc_model::fs::metadata(&p).map(|m| m.len() <= LAYER_FILE_MAX as u64);
        let text = match small {
            Ok(false) => Err(file_error_text(ru, &LayerFileError::Size)),
            _ => ddc_model::fs::read_to_string(&p).map_err(|e| e.to_string()),
        };
        match text.and_then(|t| LayerTable::from_text(&t).map_err(|e| file_error_text(ru, &e))) {
            Ok(table) => {
                let mut w = with(|s| s.layers.take()).unwrap_or_else(|| LayersWin::new(&app.ed, ru));
                w.leave(Next::Take(table));
                with(|s| s.layers = Some(w));
            }
            Err(e) => app.sh.toasts.push(Level::Error, format!("{shown}: {e}", e = e.in_words()), None),
        }
    });
}

/// Width of one line of `t` in the body font.
fn text_w(ui: &egui::Ui, t: egui::WidgetText) -> f32 {
    t.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x
}

fn bold_w(ui: &egui::Ui, s: &str) -> f32 {
    text_w(ui, RichText::new(s).strong().into())
}

/// The rows from number `from` on: the drawing parts from 0, else the categories.
fn rows_ui(ui: &mut egui::Ui, th: &Theme, ru: bool, from: usize, first_w: f32, rows: &mut [LayerRow], bad: &[usize]) {
    let fmt = widgets::NumberFormat::for_lang(crate::flag_lang(ru));
    let cols = ["name", "color", "weight"].map(|c| msg(ru, &format!("dwg_layers.col.{c}"), &[]));
    let (id, first) = if from == 0 { ("dwg_layers.grid", "dwg_layers.col.part") } else { ("dwg_layers.cats", "dwg_layers.col.category") };
    let widths = [NAME_W, CELL_W, CELL_W];
    let widths: Vec<f32> = cols.iter().zip(widths).map(|(c, w)| w.max(bold_w(ui, c))).collect();
    let cell = |ui: &mut egui::Ui, k: usize, add: &mut dyn FnMut(&mut egui::Ui)| {
        let h = ui.spacing().interact_size.y;
        ui.allocate_ui(Vec2::new(widths[k], h), |ui| {
            ui.horizontal(|ui| {
                ui.set_width(widths[k]);
                add(ui);
            });
        });
    };
    // a form: from right to left the names stand on the right and the fields follow them
    egui::Grid::new(id).striped(true).spacing([space::SM, space::XS]).show_form(ui, id, |ui| {
        kit::form_row(ui, |ui, name| {
            if name {
                ui.horizontal(|ui| {
                    ui.set_min_width(first_w);
                    ui.strong(msg(ru, first, &[]));
                });
                return;
            }
            ui.horizontal(|ui| {
                for (k, c) in cols.iter().enumerate() {
                    cell(ui, k, &mut |ui| {
                        ui.strong(c);
                    });
                }
            });
        });
        for (i, r) in rows.iter_mut().enumerate().map(|(k, r)| (from + k, r)) {
            let at = row_label(ru, i);
            let lid = egui::Id::new(("dwg_layers.part", i));
            kit::form_row(ui, |ui, name| {
                if name {
                    ui.label(&at);
                    return;
                }
                ui.horizontal(|ui| {
                    cell(ui, 0, &mut |ui| {
                        widgets::TextField::new(&mut r.name)
                            .id_salt(("dwg_layers.name", i))
                            .labelled_by(lid, &format!("{}, {at}", cols[0]))
                            .width(NAME_W)
                            .error(bad.contains(&i))
                            .show(ui, th);
                    });
                    let mut color = f64::from(r.color);
                    cell(ui, 1, &mut |ui| {
                        widgets::NumberField::new(("dwg_layers.color", i), &mut color, fmt)
                            .labelled_by(lid, &format!("{}, {at}", cols[1]))
                            .range(0.0, 255.0)
                            .width(CELL_W)
                            .show(ui, th);
                    });
                    r.color = color.round().clamp(0.0, 255.0) as u8;
                    cell(ui, 2, &mut |ui| {
                        widgets::NumberField::new(("dwg_layers.weight", i), &mut r.weight, fmt)
                            .labelled_by(lid, &format!("{}, {at}", cols[2]))
                            .decimals(2)
                            .step(0.05)
                            .range(0.0, LAYER_WEIGHT_MAX)
                            .width(CELL_W)
                            .show(ui, th);
                    });
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(control::CHECK), Sense::hover());
                    if let Some([r, g, b]) = ddc_io::drawing_model::aci_rgb(i32::from(r.color)).filter(|_| r.color > 0) {
                        ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
                    }
                });
            });
        }
    });
}

fn table_ui(ui: &mut egui::Ui, th: &Theme, ru: bool, t: &mut LayerTable, bad: &[usize]) {
    // two tables, one under the other: their first columns are equally wide
    let heads = ["part", "category"].map(|c| bold_w(ui, &msg(ru, &format!("dwg_layers.col.{c}"), &[])));
    let rows = (0..LAYERS.len() + t.cats.len()).map(|i| text_w(ui, row_label(ru, i).into()));
    let first_w = rows.chain(heads).fold(0.0, f32::max);
    rows_ui(ui, th, ru, 0, first_w, &mut t.rows, bad);
    ui.add_space(space::MD);
    ui.strong(msg(ru, "dwg_layers.by_category", &[]));
    ui.label(RichText::new(msg(ru, "dwg_layers.by_category_note", &[])).color(th.sem().text_secondary));
    ui.add_space(space::XS);
    rows_ui(ui, th, ru, LAYERS.len(), first_w, &mut t.cats, bad);
}

/// False when it closes.
pub(super) fn window(ctx: &egui::Context, app: &mut EditorApp, ru: bool, w: &mut LayersWin) -> bool {
    let (mut keep, mut open) = (true, true);
    let (mut save_now, mut out, mut read, mut reset) = (false, false, false, false);
    let title = msg(ru, "dwg_layers.title", &[]);
    kit::Dialog::new("dwg_layers", title, kit::DialogSize::Wide).open(&mut open).show(ctx, |ui| {
        let th = ddc_ui::theme::of(ui.ctx());
        for k in ["dwg_layers.note", "dwg_layers.note_colors"] {
            ui.label(RichText::new(msg(ru, k, &[])).color(th.sem().text_secondary));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(msg(ru, "dwg_layers.presets", &[]));
            let ready: [(&str, fn() -> LayerTable); 2] = [("category", LayerTable::by_category), ("weight", LayerTable::by_weight)];
            for (k, table) in ready {
                if kit::secondary_button(ui, msg(ru, &format!("dwg_layers.preset.{k}"), &[])).clicked() {
                    w.table = table();
                }
            }
        });
        ui.add_space(space::SM);
        let bad: Vec<usize> = w.table.issues().iter().map(LayerIssue::row).collect();
        egui::ScrollArea::both().id_salt("dwg_layers.table").max_height(TABLE_MAX_H).show(ui, |ui| table_ui(ui, &th, ru, &mut w.table, &bad));
        let issues: Vec<String> = w.table.issues().iter().map(|i| issue_text(ru, i)).collect();
        for t in issues.iter().chain(Some(&w.err).filter(|e| !e.is_empty())) {
            kit::error_note(ui, t);
        }
        let why = issues.first().map(String::as_str);
        kit::dialog_footer_split(
            ui,
            |ui| {
                reset = kit::secondary_button(ui, msg(ru, "dwg_layers.reset", &[])).clicked();
            },
            |ui| {
                save_now = kit::primary_action_table(ui, tr(ru, "shv.save"), why);
                if kit::cancel_button(ui, tr(ru, "shv.close")).clicked() {
                    keep = false;
                }
                // a table with a fault gives no file
                let file = ui.add_enabled_ui(why.is_none(), |ui| kit::secondary_button(ui, msg(ru, "dwg_layers.export", &[])));
                out = file.inner.why_hover(why.unwrap_or_default()).clicked();
                read = kit::secondary_button(ui, msg(ru, "dwg_layers.import", &[])).clicked();
            },
        );
    });
    if w.ask.is_some() {
        // the window under the question takes no input, Esc included
        let why = w.table.issues().first().map(|i| issue_text(ru, i));
        let title = msg(ru, "dwg_layers.title", &[]);
        return match kit::ask_unsaved(ctx, "dwg_layers.ask", title, why.as_deref()) {
            Some(a) => w.answer(&mut app.ed, ru, a),
            None => true,
        };
    }
    if save_now {
        match save(&mut app.ed, ru, &w.table) {
            Ok(()) => return false,
            Err(e) => w.err = e,
        }
    }
    if reset {
        w.leave(Next::Take(LayerTable::default()));
    }
    if out {
        export(app, ru, w.table.to_text());
    }
    if read {
        import(app, ru);
        // a picker that answers at once has put its table in a window of its own
        if let Some(new) = with(|s| s.layers.take()) {
            w.leave(Next::Take(new.table));
        }
    }
    (keep && open) || w.close()
}
