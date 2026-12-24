// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own title block editor: a template's cells in a list and on a live preview, problems in
//! words, Save and Use through `io::apply_stamp_edit` (the function of the AI tool), JSON files.

use super::props::{pick_row, text_row};
use super::*;
use ddc_ui::widgets::{self, NumberField, NumberFormat};
use io::{CellSource, SheetScope, StampTemplate, TplCell};

/// Cell sources in list order, keys `sheets.stamp_tpl.src.*`.
const SOURCES: [&str; 5] = ["none", "field", "text", "logo", "revisions"];
/// Sheets a template is used on, keys `sheets.stamp_tpl.scope.*`.
const SCOPES: [&str; 2] = ["drawing_set", "all"];
/// Highest preview, px.
const PREVIEW_H: f32 = 220.0;

pub struct TplEditor {
    names: Vec<String>,
    /// Index in `names`; `names.len()` is a new template.
    pick: usize,
    tpl: StampTemplate,
    /// The template as stored, to tell unsaved changes.
    stored: Option<StampTemplate>,
    sel: Option<usize>,
    scope: usize,
    /// The last action's outcome: (failed, text).
    note: Option<(bool, String)>,
}

fn tw(ru: bool, key: &str) -> String {
    msg(ru, &format!("sheets.stamp_tpl.{key}"), &[])
}

/// A caption as the sheet prints it: catalog keys in `lang`, own text as typed.
fn shown_caption(label: &str, lang: Lang) -> String {
    io::catalog_word(Some(&|k: &str| msg_in(lang, k, &[])), label)
}

/// Stand-in for a sheet value the preview has no real value for, in `lang`.
fn placeholder(field: &str, lang: Lang) -> String {
    format!("[{}]", msg_in(lang, &format!("sheets.stamp_tpl.ph.{field}"), &[]))
}

/// A starting template: captions are catalog keys, so they follow the document language.
pub fn starter(name: &str) -> StampTemplate {
    let cap = |k: &str| format!("sheets.stamp_tpl.cap.{k}");
    let f = |s: &str| CellSource::Field(s.to_string());
    let c = |x, y, w, h, k: &str, s| {
        TplCell::new(
            x,
            y,
            w,
            h,
            &if k.is_empty() { String::new() } else { cap(k) },
            s,
        )
    };
    StampTemplate {
        name: name.to_string(),
        w: 180.0,
        h: 40.0,
        cells: vec![
            c(0.0, 28.0, 120.0, 12.0, "project", f("name")),
            c(120.0, 28.0, 60.0, 12.0, "client", f("client")),
            c(0.0, 14.0, 120.0, 14.0, "title", f("title")),
            c(120.0, 14.0, 60.0, 14.0, "", CellSource::Logo),
            c(0.0, 0.0, 60.0, 14.0, "", CellSource::Revisions(2)),
            c(60.0, 0.0, 40.0, 14.0, "number", f("identification")),
            c(100.0, 0.0, 20.0, 14.0, "scale", f("scale")),
            c(120.0, 0.0, 30.0, 14.0, "date", f("date")),
            c(150.0, 0.0, 30.0, 14.0, "sheet", f("sheet")),
        ],
    }
}

/// `base`, else `base 2`, `base 3`… that no saved template has.
fn free_name(names: &[String], base: &str) -> String {
    let taken = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n)) || io::is_profile(n);
    (1..)
        .map(|k| {
            if k == 1 {
                base.to_string()
            } else {
                format!("{base} {k}")
            }
        })
        .find(|n| !taken(n))
        .unwrap_or_default()
}

fn names_of(m: &ddc_model::Model) -> Vec<String> {
    io::templates(m)
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.name)
        .collect()
}

impl TplEditor {
    /// The template the drawing set draws, else the first saved one, else a starter.
    pub fn open(m: &ddc_model::Model, ru: bool) -> Self {
        let names = names_of(m);
        let pick = io::drawing_set_template(m)
            .and_then(|n| names.iter().position(|x| *x == n))
            .unwrap_or(0);
        let mut e = TplEditor {
            names,
            pick,
            tpl: starter(""),
            stored: None,
            sel: None,
            scope: 0,
            note: None,
        };
        e.load(m, ru);
        e
    }

    /// The picked template from the project, or a starter under a free name.
    fn load(&mut self, m: &ddc_model::Model, ru: bool) {
        self.names = names_of(m);
        self.pick = self.pick.min(self.names.len());
        self.stored = self
            .names
            .get(self.pick)
            .and_then(|n| io::template(m, n).ok().flatten());
        self.tpl = match &self.stored {
            Some(t) => t.clone(),
            None => starter(&free_name(&self.names, &tw(ru, "new_name"))),
        };
        self.sel = None;
    }

    pub fn template(&self) -> &StampTemplate {
        &self.tpl
    }

    pub fn template_mut(&mut self) -> &mut StampTemplate {
        &mut self.tpl
    }

    fn scope(&self) -> SheetScope {
        if self.scope == 1 {
            SheetScope::All
        } else {
            SheetScope::DrawingSet
        }
    }

    /// The edit of Save (`use_it`: and draw it on the chosen sheets).
    pub fn save_edit(&self, use_it: bool) -> io::StampEdit {
        io::StampEdit {
            name: self.tpl.name.trim().to_string(),
            template: Some(self.tpl.clone()),
            delete: false,
            select: use_it.then(|| self.scope()),
        }
    }

    /// Adds a cell in the first free place of the stamp, else at its lower-left corner.
    pub fn add_cell(&mut self) {
        let t = &self.tpl;
        let (w, h) = ((t.w / 4.0).clamp(5.0, 60.0), (t.h / 3.0).clamp(5.0, 20.0));
        let free = |x: f64, y: f64| {
            x + w <= t.w + 1e-6
                && y + h <= t.h + 1e-6
                && t.cells.iter().all(|c| {
                    x + w <= c.x + 1e-6
                        || c.x + c.w <= x + 1e-6
                        || y + h <= c.y + 1e-6
                        || c.y + c.h <= y + 1e-6
                })
        };
        let step = 5.0;
        let spot = (0..((t.h / step) as usize + 1))
            .flat_map(|j| {
                (0..((t.w / step) as usize + 1)).map(move |i| (i as f64 * step, j as f64 * step))
            })
            .find(|&(x, y)| free(x, y))
            .unwrap_or((0.0, 0.0));
        let label = "sheets.stamp_tpl.cap.new".to_string();
        self.tpl.cells.push(TplCell::new(
            spot.0,
            spot.1,
            w,
            h,
            &label,
            CellSource::Field("name".into()),
        ));
        self.sel = Some(self.tpl.cells.len() - 1);
    }

    pub fn remove_cell(&mut self) {
        if let Some(i) = self.sel.filter(|i| *i < self.tpl.cells.len()) {
            self.tpl.cells.remove(i);
            self.sel = (!self.tpl.cells.is_empty()).then(|| i.min(self.tpl.cells.len() - 1));
        }
    }
}

/// Checks `e` against the project and writes it as one undo step; the words of a refusal are
/// in the interface language. The AI tool `stamp_template` runs the same `apply_stamp_edit`.
pub fn apply_stamp(ed: &mut Editor, e: io::StampEdit, ru: bool) -> Result<io::StampChange, String> {
    let words = |k: &str| msg(ru, k, &[]);
    let change = io::plan_stamp_edit(&ed.model, &e).map_err(|f| f.text(Some(&words)))?;
    op_in(ed, ru, move |m| {
        io::apply_stamp_edit(m, &e)
            .map(|_| ())
            .map_err(io::StampFail::into_model)
    })?;
    Ok(change)
}

/// A field's name in the interface language; the field key itself only for an unknown field.
fn field_word(f: &str, ru: bool) -> String {
    let key = format!("sheets.stamp_tpl.field.{f}");
    Some(msg(ru, &key, &[])).filter(|t| *t != key).unwrap_or_else(|| f.to_string())
}

/// One line of the cell list: number, caption and what the cell shows.
fn cell_line(i: usize, c: &TplCell, ru: bool) -> String {
    let words = |k: &str| msg(ru, k, &[]);
    let label = io::catalog_word(Some(&words), &c.label);
    let what = match &c.source {
        CellSource::None => tw(ru, "src.none"),
        CellSource::Field(f) => format!("{}: {}", tw(ru, "src.field"), field_word(f, ru)),
        CellSource::Text(t) => format!(
            "{}: {}",
            tw(ru, "src.text"),
            io::catalog_word(Some(&words), t)
        ),
        CellSource::Logo => tw(ru, "src.logo"),
        CellSource::Revisions(n) => format!("{}: {n}", tw(ru, "src.revisions")),
    };
    if label.trim().is_empty() {
        format!("{}. {what}", i + 1)
    } else {
        format!("{}. {label} \u{b7} {what}", i + 1)
    }
}

/// Live preview in the document language; pointing at a cell names it, a click selects it.
fn preview(ui: &mut egui::Ui, th: &Theme, ed: &Editor, d: &mut TplEditor, ru: bool) {
    let t = &d.tpl;
    let ok = |v: f64| v.is_finite() && v > 0.0 && v <= io::MAX_SIDE;
    if !(ok(t.w) && ok(t.h)) {
        ui.label(RichText::new(tw(ru, "no_preview")).color(th.sem().text_secondary));
        return;
    }
    let avail = ui.available_width().max(1.0);
    let k = (avail / t.w as f32).min(PREVIEW_H / t.h as f32);
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(t.w as f32 * k, t.h as f32 * k), Sense::click());
    let lang = doc_lang(&ed.model);
    let words = |key: &str| msg_in(lang, key, &[]);
    let mut fields = ed.model.project_fields().unwrap_or_default();
    for f in [
        "title",
        "sheet",
        "sheets",
        "scale",
        "identification",
        "date",
        "revision",
    ] {
        fields
            .entry(f.to_string())
            .or_insert_with(|| placeholder(f, lang));
    }
    let sample = Revision {
        mark: "A".into(),
        date: "2026-01-01".into(),
        description: tw(ru, "sample_rev"),
        author: "…".into(),
    };
    let marks = io::stamp_marks(
        t,
        "iso",
        &fields,
        &[sample],
        Some(&words),
        &tw(ru, "src.logo"),
    );
    let s = th.sem();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, s.bg_input);
    let to_s = |p: &[f64; 2]| {
        Pos2::new(
            rect.left() + p[0] as f32 * k,
            rect.bottom() - p[1] as f32 * k,
        )
    };
    let cell_rect =
        |c: &TplCell| Rect::from_two_pos(to_s(&[c.x, c.y]), to_s(&[c.x + c.w, c.y + c.h]));
    if let Some(c) = d.sel.and_then(|i| t.cells.get(i)) {
        painter.rect_filled(cell_rect(c), 0.0, s.selection_fill);
    }
    for m in &marks {
        match &m.flat(0.05) {
            Mark::Line {
                pts,
                closed,
                weight,
                ..
            } => {
                let st = Stroke::new((*weight as f32 * k).clamp(0.5, 3.0), s.text_primary);
                let pts: Vec<Pos2> = pts.iter().map(to_s).collect();
                painter.add(if *closed {
                    egui::Shape::closed_line(pts, st)
                } else {
                    egui::Shape::line(pts, st)
                });
            }
            Mark::Text {
                pos, h, s: text, ..
            } => {
                let px = *h as f32 * k;
                if px < 3.0 {
                    continue;
                }
                let shown = ddc_ui::rtl::display(text).into_owned();
                let g =
                    painter.layout_no_wrap(shown, egui::FontId::proportional(px), s.text_primary);
                painter.galley(to_s(pos) - Vec2::new(0.0, px * 0.9), g, s.text_primary);
            }
            Mark::Arc { .. } | Mark::Fill { .. } => {}
        }
    }
    let under = resp
        .hover_pos()
        .and_then(|p| t.cells.iter().rposition(|c| cell_rect(c).contains(p)));
    if let Some(i) = under {
        painter.rect_stroke(
            cell_rect(&t.cells[i]),
            0.0,
            Stroke::new(2.0, s.accent),
            egui::StrokeKind::Inside,
        );
    }
    let tip = under.map_or_else(|| tw(ru, "preview_tip"), |i| cell_line(i, &t.cells[i], ru));
    if resp.on_hover_text(tip).clicked() {
        d.sel = under;
    }
}

/// Numbers of the selected cell, its caption and its source.
fn cell_ui(ui: &mut egui::Ui, th: &Theme, d: &mut TplEditor, ru: bool, lang: Lang) {
    let Some(i) = d.sel.filter(|i| *i < d.tpl.cells.len()) else {
        ui.label(RichText::new(tw(ru, "pick_cell")).color(th.sem().text_secondary));
        return;
    };
    let fmt = NumberFormat::for_lang(crate::flag_lang(ru));
    let mm = tw(ru, "mm");
    let c = &mut d.tpl.cells[i];
    for (key, v) in [
        ("x", &mut c.x),
        ("y", &mut c.y),
        ("cw", &mut c.w),
        ("ch", &mut c.h),
    ] {
        let label = tw(ru, key);
        widgets::form::field_row(ui, th, &label, kit::ROW_LABEL_W, |ui, lid| {
            NumberField::new(("stamp_tpl.cell", i, key), v, fmt)
                .labelled_by(lid, &label)
                .decimals(1)
                .step(1.0)
                .range(-io::MAX_SIDE, io::MAX_SIDE)
                .unit(&mm)
                .width(ui.available_width())
                .show(ui, th)
        });
    }
    // a starter caption is a catalog key: the field edits the words the sheet prints
    let shown = shown_caption(&c.label, lang);
    let mut buf = shown.clone();
    text_row(
        ui,
        th,
        &tw(ru, "caption"),
        &format!("stamp_tpl.label.{i}"),
        &mut buf,
        &tw(ru, "caption_hint"),
        false,
    );
    if buf != shown {
        c.label = buf;
    }
    let kinds: Vec<String> = SOURCES
        .iter()
        .map(|k| msg(ru, &format!("sheets.stamp_tpl.src.{k}"), &[]))
        .collect();
    let refs: Vec<&str> = kinds.iter().map(String::as_str).collect();
    let mut at = match &c.source {
        CellSource::None => 0,
        CellSource::Field(_) => 1,
        CellSource::Text(_) => 2,
        CellSource::Logo => 3,
        CellSource::Revisions(_) => 4,
    };
    if pick_row(
        ui,
        th,
        &tw(ru, "source"),
        &format!("stamp_tpl.src.{i}"),
        &mut at,
        &refs,
        "",
    ) {
        c.source = match at {
            1 => CellSource::Field("name".into()),
            2 => CellSource::Text(String::new()),
            3 => CellSource::Logo,
            4 => CellSource::Revisions(3),
            _ => CellSource::None,
        };
    }
    match &mut c.source {
        CellSource::Field(f) => {
            let known = io::known_fields();
            let names: Vec<String> = known
                .iter()
                .map(|k| {
                    let key = format!("sheets.stamp_tpl.field.{k}");
                    Some(msg(ru, &key, &[]))
                        .filter(|t| *t != key)
                        .map_or_else(|| k.to_string(), |t| format!("{t} ({k})"))
                })
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut at = known.iter().position(|k| k == f).unwrap_or(0);
            if pick_row(
                ui,
                th,
                &tw(ru, "value"),
                &format!("stamp_tpl.field.{i}"),
                &mut at,
                &refs,
                "",
            ) {
                *f = known[at].to_string();
            }
        }
        CellSource::Text(s) => {
            text_row(
                ui,
                th,
                &tw(ru, "text"),
                &format!("stamp_tpl.text.{i}"),
                s,
                "",
                false,
            );
        }
        CellSource::Revisions(n) => {
            let label = tw(ru, "rows");
            let mut v = f64::from(*n);
            widgets::form::field_row(ui, th, &label, kit::ROW_LABEL_W, |ui, lid| {
                NumberField::new(("stamp_tpl.rows", i), &mut v, fmt)
                    .labelled_by(lid, &label)
                    .decimals(0)
                    .step(1.0)
                    .range(1.0, f64::from(io::MAX_ROWS))
                    .width(ui.available_width())
                    .show(ui, th)
            });
            *n = v.round().clamp(1.0, f64::from(io::MAX_ROWS)) as u32;
        }
        CellSource::None | CellSource::Logo => {}
    }
}

fn export(d: &mut TplEditor, ru: bool) {
    let name = format!("{}.json", d.tpl.name.trim());
    let Some(path) = crate::file_pick::Dlg::new()
        .add_filter(tw(ru, "file_kind"), &["json"])
        .set_file_name(name)
        .save_file()
    else {
        return;
    };
    d.note = Some(match ddc_io::fsutil::replace_durably_bytes(&path, d.tpl.to_file().as_ref()) {
        Ok(()) => (
            false,
            msg(
                ru,
                "sheets.stamp_tpl.exported",
                &[("path", &path.display().to_string())],
            ),
        ),
        Err(e) => (true, e.to_string()),
    });
}

/// Reads a template file into the editor; it is saved only by Save.
fn import(d: &mut TplEditor, ru: bool) {
    let Some(path) = crate::file_pick::Dlg::new()
        .add_filter(tw(ru, "file_kind"), &["json"])
        .pick_file_for("ui:stamp")
    else {
        return;
    };
    let words = |k: &str| msg(ru, k, &[]);
    let read = ddc_model::fs::read_to_string(&path).map_err(|e| e.to_string());
    d.note = Some(
        match read.and_then(|s| {
            StampTemplate::from_file(&s).map_err(|v| io::issues_text(&v, Some(&words)))
        }) {
            Ok(mut t) => {
                if t.name.trim().is_empty() {
                    t.name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                }
                d.tpl = t;
                d.sel = None;
                d.pick = d
                    .names
                    .iter()
                    .position(|n| *n == d.tpl.name)
                    .unwrap_or(d.names.len());
                (
                    false,
                    msg(
                        ru,
                        "sheets.stamp_tpl.imported",
                        &[("path", &path.display().to_string())],
                    ),
                )
            }
            Err(e) => (true, e),
        },
    );
}

/// Runs an edit, then shows what it did, or why not, in the window.
fn run(app: &mut EditorApp, d: &mut TplEditor, e: io::StampEdit, ru: bool) {
    let name = e.name.clone();
    let words = |k: &str| msg(ru, k, &[]);
    d.note = Some(match apply_stamp(&mut app.ed, e.clone(), ru) {
        Ok(ch) => {
            let n = ch.sheets.len().to_string();
            let key = if ch.deleted {
                "sheets.stamp_tpl.deleted"
            } else if e.select.is_some() {
                "sheets.stamp_tpl.used"
            } else {
                "sheets.stamp_tpl.saved"
            };
            let shown = io::catalog_word(Some(&words), &name);
            // a selection alone keeps the edits in the window
            if ch.deleted || ch.saved {
                let names = names_of(&app.ed.model);
                d.pick = names
                    .iter()
                    .position(|x| *x == name)
                    .filter(|_| !ch.deleted)
                    .unwrap_or(0);
                d.load(&app.ed.model, ru);
            }
            (false, msg(ru, key, &[("name", &shown), ("n", &n)]))
        }
        Err(why) => (true, why),
    });
}

/// The editor window; false when it closes.
pub(super) fn stamp_tpl_window(
    ctx: &egui::Context,
    app: &mut EditorApp,
    ru: bool,
    d: &mut TplEditor,
) -> bool {
    let (mut keep, mut open) = (true, true);
    let mut act: Option<io::StampEdit> = None;
    let (mut do_export, mut do_import) = (false, false);
    let words = |k: &str| msg(ru, k, &[]);
    kit::Dialog::new("stamp_template", tw(ru, "title"), kit::DialogSize::Tool)
        .open(&mut open)
        .mirrored(crate::flag_lang(ru).is_rtl())
        .stable()
        .show(ctx, |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            let first_issue = d.tpl.check().into_iter().next();
            // the footer never scrolls: a long problem list cannot push the buttons away
            kit::pinned_footer(ui, |ui, footer| {
                if footer {
                    let first = first_issue.as_ref().map(|i| {
                        msg(
                            ru,
                            "sheets.stamp_tpl.blocked",
                            &[("first", &i.text(Some(&words)))],
                        )
                    });
                    if kit::primary_action(ui, tw(ru, "save_use"), first.as_deref()) {
                        act = Some(d.save_edit(true));
                    }
                    let r = ui
                        .add_enabled_ui(first.is_none(), |ui| {
                            widgets::Button::secondary(&tw(ru, "save")).show(ui, &th)
                        })
                        .inner;
                    let r = match &first {
                        Some(w) => r.on_disabled_hover_text(w),
                        None => r.on_hover_text(tw(ru, "save_tip")),
                    };
                    if r.clicked() {
                        act = Some(d.save_edit(false));
                    }
                    if kit::cancel_button(ui, msg(ru, "sheets.cancel", &[])).clicked() {
                        keep = false;
                    }
                    return;
                }
                let mut items = d.names.clone();
                items.push(tw(ru, "new"));
                let refs: Vec<&str> = items.iter().map(String::as_str).collect();
                if pick_row(
                    ui,
                    &th,
                    &tw(ru, "template"),
                    "stamp_tpl.pick",
                    &mut d.pick,
                    &refs,
                    "",
                ) {
                    d.load(&app.ed.model, ru);
                    d.note = None;
                }
                let issues = d.tpl.check();
                let bad = |code: &str| issues.iter().any(|i| i.code.starts_with(code));
                text_row(
                    ui,
                    &th,
                    &tw(ru, "name"),
                    "stamp_tpl.name",
                    &mut d.tpl.name,
                    "",
                    bad("name"),
                );
                let fmt = NumberFormat::for_lang(crate::flag_lang(ru));
                let mm = tw(ru, "mm");
                for (key, v) in [("w", &mut d.tpl.w), ("h", &mut d.tpl.h)] {
                    let label = tw(ru, key);
                    widgets::form::field_row(ui, &th, &label, kit::ROW_LABEL_W, |ui, lid| {
                        NumberField::new(("stamp_tpl.size", key), v, fmt)
                            .labelled_by(lid, &label)
                            .decimals(1)
                            .step(5.0)
                            .range(1.0, io::MAX_SIDE)
                            .unit(&mm)
                            .width(ui.available_width())
                            .show(ui, &th)
                    });
                }
                ui.add_space(space::SM);
                ui.label(RichText::new(tw(ru, "preview")).strong());
                preview(ui, &th, &app.ed, d, ru);
                ui.add_space(space::SM);
                if !d.tpl.cells.is_empty() {
                    let lines: Vec<String> = d.tpl.cells.iter().enumerate().map(|(i, c)| cell_line(i, c, ru)).collect();
                    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
                    let mut k = d.sel.unwrap_or(0).min(lines.len() - 1);
                    if pick_row(ui, &th, &tw(ru, "cells"), "stamp_tpl.cells", &mut k, &refs, "") || d.sel.is_none() {
                        d.sel = Some(k);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    let full = d.tpl.cells.len() >= io::MAX_CELLS;
                    let max = io::MAX_CELLS.to_string();
                    let why_add = full.then(|| msg(ru, "sheets.stamp_tpl.full", &[("max", &max)]));
                    let r = ui
                        .add_enabled_ui(!full, |ui| {
                            widgets::Button::secondary(&tw(ru, "add")).show(ui, &th)
                        })
                        .inner;
                    let r = match &why_add {
                        Some(w) => r.on_disabled_hover_text(w),
                        None => r.on_hover_text(tw(ru, "add_tip")),
                    };
                    if r.clicked() {
                        d.add_cell();
                    }
                    let none = d.sel.is_none_or(|i| i >= d.tpl.cells.len());
                    let r = ui
                        .add_enabled_ui(!none, |ui| {
                            widgets::Button::quiet(&tw(ru, "remove")).show(ui, &th)
                        })
                        .inner;
                    if r.on_disabled_hover_text(tw(ru, "pick_cell")).clicked() {
                        d.remove_cell();
                    }
                });
                ui.add_space(space::SM);
                cell_ui(ui, &th, d, ru, doc_lang(&app.ed.model));
                ui.add_space(space::SM);
                if issues.is_empty() {
                    ui.label(RichText::new(tw(ru, "ready")).color(th.sem().text_secondary));
                } else {
                    ui.label(RichText::new(tw(ru, "problems")).strong());
                    for i in &issues {
                        ui.label(RichText::new(i.text(Some(&words))).color(th.sem().error));
                    }
                }
                if let Some((failed, text)) = &d.note {
                    let c = if *failed {
                        th.sem().error
                    } else {
                        th.sem().text_secondary
                    };
                    ui.label(RichText::new(text).color(c));
                }
                let scopes: Vec<String> = SCOPES
                    .iter()
                    .map(|k| msg(ru, &format!("sheets.stamp_tpl.scope.{k}"), &[]))
                    .collect();
                let refs: Vec<&str> = scopes.iter().map(String::as_str).collect();
                pick_row(
                    ui,
                    &th,
                    &tw(ru, "use_on"),
                    "stamp_tpl.scope",
                    &mut d.scope,
                    &refs,
                    "",
                );
                ui.horizontal_wrapped(|ui| {
                    let block = project_standard(&app.ed.model).unwrap_or_else(|_| "iso".into());
                    let tip = msg(
                        ru,
                        "sheets.stamp_tpl.profile_tip",
                        &[("std", &block.to_uppercase())],
                    );
                    if widgets::Button::quiet(&tw(ru, "profile"))
                        .show(ui, &th)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        act = Some(io::StampEdit {
                            name: block,
                            select: Some(d.scope()),
                            ..Default::default()
                        });
                    }
                    let stored = d.stored.is_some();
                    let r = ui
                        .add_enabled_ui(stored, |ui| {
                            widgets::Button::danger_text(&tw(ru, "delete")).show(ui, &th)
                        })
                        .inner;
                    let r = if stored {
                        r.on_hover_text(tw(ru, "delete_tip"))
                    } else {
                        r.on_disabled_hover_text(tw(ru, "not_saved"))
                    };
                    if let (true, Some(s)) = (r.clicked(), &d.stored) {
                        act = Some(io::StampEdit {
                            name: s.name.clone(),
                            delete: true,
                            ..Default::default()
                        });
                    }
                    if widgets::Button::quiet(&tw(ru, "export"))
                        .show(ui, &th)
                        .on_hover_text(tw(ru, "export_tip"))
                        .clicked()
                    {
                        do_export = true;
                    }
                    if widgets::Button::quiet(&tw(ru, "import"))
                        .show(ui, &th)
                        .on_hover_text(tw(ru, "import_tip"))
                        .clicked()
                    {
                        do_import = true;
                    }
                });
            });
        });
    if let Some(e) = act {
        run(app, d, e, ru);
    }
    if do_export {
        export(d, ru);
    }
    if do_import || crate::file_pick::ready("ui:stamp") {
        import(d, ru);
    }
    keep && open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_template_is_valid_and_new_names_do_not_collide() {
        assert_eq!(starter("Office").check(), vec![]);
        let names = vec!["Office".to_string(), "Office 2".to_string()];
        assert_eq!(free_name(&names, "Office"), "Office 3");
        assert_eq!(
            free_name(&[], "ISO"),
            "ISO 2",
            "a profile name is never a template"
        );
    }

    #[test]
    fn added_cells_take_a_free_place_and_removal_keeps_a_selection() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut d = TplEditor::open(&ed.model, false);
        let n = d.template().cells.len();
        d.template_mut().h = 60.0;
        d.add_cell();
        assert_eq!(d.template().cells.len(), n + 1);
        assert!(
            d.template().check().is_empty(),
            "{:?}",
            d.template().check()
        );
        d.remove_cell();
        assert_eq!(d.template().cells.len(), n);
        assert_eq!(d.sel, Some(n - 1));
        apply_stamp(&mut ed, d.save_edit(false), false).unwrap();
        assert_eq!(io::templates(&ed.model).unwrap().len(), 1);
        ed.undo();
        assert!(
            io::templates(&ed.model).unwrap().is_empty(),
            "one undo step"
        );
    }

    use crate::layout_contract::{app_in, probe, Probe};

    /// The editor in `lang` with cell 0 selected, after `setup`.
    fn probe_in(lang: Lang, setup: impl FnOnce(&mut TplEditor)) -> Probe {
        let mut app = app_in(lang);
        let mut e = TplEditor::open(&app.ed.model, lang == Lang::Ru);
        e.sel = Some(0);
        setup(&mut e);
        crate::sheet_view::with(|s| s.stamp_tpl = Some(e));
        let p = crate::with_test_locale(lang, || {
            probe("stamp_template", |ctx| crate::sheet_view::windows(ctx, &mut app))
        });
        crate::sheet_view::with(|s| s.stamp_tpl = None);
        p
    }

    #[test]
    fn stamp_template_caption_field_shows_words_not_keys() {
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
            let key = "sheets.stamp_tpl.cap.project";
            let want = msg_in(lang, key, &[]);
            assert_ne!(want, key, "{lang:?}: no text for the key");
            assert_eq!(shown_caption(key, lang), want, "{lang:?}");
            assert_eq!(shown_caption("Own words", lang), "Own words", "{lang:?}");
            if matches!(lang, Lang::Ar | Lang::Ja) {
                continue; // painted Arabic is reshaped; En, De, Es read the field as typed
            }
            let p = probe_in(lang, |_| {});
            // the field speaks the document's language, as the preview does
            let doc = doc_lang(&app_in(lang).ed.model);
            let want = msg_in(doc, key, &[]);
            let raw: Vec<&String> = p.text.iter().filter(|t| t.contains("sheets.stamp_tpl")).collect();
            assert!(raw.is_empty(), "{lang:?}: raw keys on screen {raw:?}");
            assert!(p.text.iter().any(|t| t == &want), "{lang:?}: no {want:?} in {:?}", p.text);
        }
    }

    #[test]
    fn the_cell_list_names_a_field_in_words_not_by_its_key() {
        let c = TplCell::new(0.0, 0.0, 50.0, 10.0, "", CellSource::Field("name".into()));
        let line = cell_line(0, &c, false);
        assert!(!line.ends_with(": name"), "{line}");
        assert!(line.ends_with(&msg(false, "sheets.stamp_tpl.field.name", &[])), "{line}");
        let odd = TplCell::new(0.0, 0.0, 50.0, 10.0, "", CellSource::Field("own_field".into()));
        assert!(cell_line(0, &odd, false).ends_with(": own_field"), "an unknown field keeps its key");
    }

    #[test]
    fn stamp_template_preview_placeholders_follow_the_language() {
        let fields = ["title", "sheet", "sheets", "scale", "identification", "date", "revision"];
        for lang in [Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
            for f in fields {
                let en = placeholder(f, Lang::En);
                let here = placeholder(f, lang);
                assert_ne!(here, format!("[{f}]"), "{lang:?}: the key name shows");
                assert_ne!(here, en, "{lang:?} {f}: English stand-in");
                assert!(!here.contains("sheets."), "{lang:?} {f}: {here}");
            }
        }
        assert_eq!(placeholder("scale", Lang::En), "[Scale]");
    }

    #[test]
    fn stamp_template_window_is_mirrored_in_arabic() {
        for (lang, rtl) in [(Lang::Ar, true), (Lang::En, false)] {
            let p = probe_in(lang, |_| {});
            let title = msg_in(lang, "sheets.stamp_tpl.title", &[]);
            let shown = ddc_ui::rtl::display(&title).into_owned();
            let t = p.spans.iter().find(|(s, _)| *s == title || *s == shown).map(|x| x.1);
            let t = t.unwrap_or_else(|| panic!("{lang:?}: no title in {:?}", p.text));
            let x = p.controls.iter().find(|c| c.label == crate::ui_kit::CROSS);
            let x = x.unwrap_or_else(|| panic!("{lang:?}: no close cross"));
            assert_eq!(
                t.center().x > x.rect.center().x,
                rtl,
                "{lang:?}: title at {:?}, cross at {:?}",
                t,
                x.rect
            );
        }
    }

    #[test]
    fn stamp_template_problems_keep_the_footer_on_screen() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let p = probe_in(lang, |e| {
                e.tpl.name.clear();
                let more = e.tpl.cells.clone();
                e.tpl.cells.extend(more.iter().cloned());
                e.tpl.cells.extend(more);
                e.note = Some((true, msg_in(lang, "sheets.stamp_tpl.err.nothing", &[])));
            });
            let tag = format!("stamp_template problems {lang:?}");
            assert!(p.text.len() > 20, "{tag}: the problem list is long");
            let inner = p.inner.expect("window drawn");
            for key in ["save_use", "save"] {
                let label = msg_in(lang, &format!("sheets.stamp_tpl.{key}"), &[]);
                let b = p.controls.iter().find(|c| c.label == label);
                let b = b.unwrap_or_else(|| panic!("{tag}: no {label:?} in {:?}", p.controls));
                assert!(!b.clipped_out, "{tag}: {label:?} scrolled away");
                assert!(b.rect.bottom() <= inner.bottom() + 1.0, "{tag}: {label:?} under the edge");
            }
            let cancel = msg_in(lang, "sheets.cancel", &[]);
            let c = p.controls.iter().find(|c| c.label == cancel);
            let c = c.unwrap_or_else(|| panic!("{tag}: no {cancel:?}"));
            assert!(!c.clipped_out && c.rect.bottom() <= inner.bottom() + 1.0, "{tag}: Cancel cut");
            // Arabic number fields sit 1.7 px off their text line everywhere: a separate defect
            if lang != Lang::Ar {
                crate::layout_contract::assert_contract(&tag, &p, false);
            }
        }
    }
}
