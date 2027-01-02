// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Sheets for levels" window: the levels to put on sheets and one scale for all of them. A level
//! whose plan is on a sheet already is shown with that sheet and cannot be chosen again.

use super::*;

struct Row {
    id: i64,
    name: String,
    /// Sheet its plan is on already.
    on: Option<String>,
    pick: bool,
    /// Scale its plan fits the sheet at.
    fit: f64,
}

pub(super) struct LevelsDlg {
    /// Sheet the new ones are modelled on.
    model: Option<i64>,
    rows: Vec<Row>,
    /// 0: the scale every chosen plan fits at.
    scale: f64,
    err: String,
}

impl LevelsDlg {
    pub(super) fn new(ed: &Editor, ru: bool, model: Option<i64>) -> Self {
        let (_, paper) = levels_tpl(ed, ru, model);
        let sheets = ed.model.sheets().unwrap_or_default();
        let number = |id: i64| sheets.iter().find(|s| s.0 == id).map_or_else(String::new, |s| s.1.number.clone());
        let row = |(id, name, _): (i64, String, f64)| {
            let placed = ed.model.placements(level_plan(id)).unwrap_or_default();
            let on = placed.first().map(|p| number(p.1));
            // the plan of a level that cannot be chosen is not drawn for its scale
            let fit = if on.is_some() { 0.0 } else { auto_scale(ed, level_plan(id), paper) };
            Row { id, name, pick: on.is_none(), on, fit }
        };
        Self { model, rows: ed.levels().into_iter().map(row).collect(), scale: 0.0, err: String::new() }
    }

    fn picked(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| r.pick && r.on.is_none())
    }

    /// The scale the sheets get now.
    fn scale_now(&self) -> f64 {
        if self.scale > 0.0 {
            return self.scale;
        }
        self.picked().map(|r| r.fit).fold(0.0, f64::max)
    }

    /// Makes the sheets of the chosen levels: one undo step. A level gone or placed since the
    /// window opened is passed over.
    fn make(&self, ed: &mut Editor, ru: bool) -> Result<Vec<i64>, String> {
        let have = ed.levels();
        let there = |id: i64| have.iter().any(|l| l.0 == id) && on_no_sheet(ed, id);
        let levels: Vec<i64> = self.picked().map(|r| r.id).filter(|id| there(*id)).collect();
        if levels.is_empty() {
            return Ok(vec![]);
        }
        let plan = level_sheets_at(ed, ru, self.model, levels, self.scale_now());
        add_sheets(ed, ru, plan)
    }
}

/// A scale of the list; "fit to sheet" names the scale the chosen plans fit at.
fn choice_label(s: f64, fit: f64, ru: bool, u: Units) -> String {
    match s > 0.0 || fit <= 0.0 {
        true => offered_label(s, ru, u),
        false => format!("{} ({})", scale_label(0.0, ru), offered_label(fit, ru, u)),
    }
}

/// The command: the window, or a word that nothing is left to do.
pub(super) fn open(app: &mut EditorApp) {
    let ru = app.sh.cat.lang == Lang::Ru;
    let d = LevelsDlg::new(&app.ed, ru, active());
    if d.rows.iter().all(|r| r.on.is_some()) {
        app.sh.toasts.push(Level::Info, tr(ru, "shv.every_level_plan_is_already_on_a_s"), None);
        return;
    }
    with(|s| s.levels = Some(d));
}

/// One frame of the window; false once it is closed.
pub(super) fn window(ctx: &egui::Context, app: &mut EditorApp, ru: bool, d: &mut LevelsDlg) -> bool {
    let th = ddc_ui::theme::of(ctx);
    let u = app.ed.tool.units;
    let (mut keep, mut open, mut go) = (true, true, false);
    let title = msg(ru, "cmd.view.sheets_for_levels", &[]);
    kit::Dialog::new("sheet_levels", title.trim_end_matches(['\u{2026}', '.']), kit::DialogSize::Confirm)
        .open(&mut open)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(LIST_H).show(ui, |ui| {
                for r in &mut d.rows {
                    match &r.on {
                        Some(n) => {
                            let label = format!("{}  ({} {n})", r.name, tr(ru, "shv.on_sheet"));
                            crate::off_why::gate(ui, false, "done", |ui| ddc_ui::widgets::checkbox(ui, &th, &mut true, &label));
                        }
                        None => {
                            ddc_ui::widgets::checkbox(ui, &th, &mut r.pick, &r.name);
                        }
                    }
                }
            });
            ui.add_space(space::SM);
            ui.horizontal(|ui| {
                let name = tr(ru, "shv.scale");
                ui.label(name.to_string());
                let vals = scale_choices(0.0, true, u);
                let fit = d.picked().map(|r| r.fit).fold(0.0, f64::max);
                let labels: Vec<String> = vals.iter().map(|s| choice_label(*s, fit, ru, u)).collect();
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let mut i = vals.iter().position(|s| *s == d.scale).unwrap_or(0);
                let r = ddc_ui::widgets::field::in_row_named(tr(ru, "shv.scale"), || ddc_ui::widgets::dropdown(ui, &th, "sheet.levels.scale", &mut i, &names, None));
                if r.changed() {
                    d.scale = vals[i];
                }
            });
            if !d.err.is_empty() {
                kit::error_note(ui, &d.err);
            }
            let none = d.picked().next().is_none().then(|| msg(ru, "level_props.sheets.pick", &[]));
            kit::dialog_footer(ui, |ui| {
                go = kit::primary_action(ui, crate::tr_lang(ru, "dlg.create", &[]), none.as_deref());
                if kit::cancel_button(ui, tr(ru, "shv.cancel")).clicked() {
                    keep = false;
                }
            });
        });
    if !go {
        return keep && open;
    }
    let scale = d.scale_now();
    match d.make(&mut app.ed, ru) {
        Ok(new) => {
            if let Some(first) = new.first() {
                with(|st| open_sheet(st, *first));
                let m = format!("{}: {} · {}", tr(ru, "shv.sheets_created"), new.len(), offered_label(scale, ru, u));
                app.sh.toasts.push(Level::Success, m, None);
            } else {
                app.sh.toasts.push(Level::Info, tr(ru, "shv.every_level_plan_is_already_on_a_s"), None);
            }
            false
        }
        Err(e) => {
            d.err = e;
            true
        }
    }
}

#[cfg(test)]
#[path = "levels_dlg_tests.rs"]
mod tests;
