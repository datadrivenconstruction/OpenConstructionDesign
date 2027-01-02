// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sheet properties window: number, format, stamp, title-block fields, revisions.

use super::*;
use ddc_ui::widgets::{self, Cell, Column, RowState, Table, TextField};

/// Sheet properties window (a new sheet has `id` None).
pub struct Props {
    pub id: Option<i64>,
    pub def: SheetDef,
    pub revs: Vec<Revision>,
    revs0: Vec<Revision>,
    err: String,
    /// Revision row open in the fields under the table.
    pub(super) sel: Option<usize>,
}

impl Props {
    pub(super) fn load(ed: &Editor, def: SheetDef, id: Option<i64>) -> Self {
        let revs = id
            .and_then(|i| ed.model.revisions(i).ok())
            .unwrap_or_default();
        Props {
            id,
            def,
            revs0: revs.clone(),
            revs,
            err: String::new(),
            sel: None,
        }
    }
}

/// The open sheet in the Properties panel, where a plan or a section shows its view settings.
pub(crate) fn panel(ui: &mut egui::Ui, def: &SheetDef, ru: bool) {
    let name = format!("{} {}", def.number, def.name);
    if !kit::heading(ui, &crate::tr_lang(ru, "view_props.title", &[("name", name.trim())])) {
        return;
    }
    let turn = tr(ru, if def.landscape { "shv.landscape_2" } else { "shv.portrait_2" });
    kit::props(ui, "sheet_props", |ui| {
        kit::kv(ui, tr(ru, "shv.number"), def.number.clone());
        kit::kv(ui, tr(ru, "shv.name_2"), def.name.clone());
        kit::kv(ui, tr(ru, "shv.paper"), format!("{} {turn}", def.paper));
    });
}

/// Fields that sheet assembly fills in itself when the user leaves them empty.
const AUTO: [&str; 8] = [
    "title",
    "scale",
    "sheet",
    "sheets",
    "identification",
    "issue_date",
    "revision",
    "date",
];

fn stamp_fields(standard: &str, ru: bool) -> Vec<(&'static str, &'static str)> {
    let f = |k, key| (k, crate::tr_str(ru, key));
    if standard == "gost" {
        vec![
            f("designation", "shv.fld.iso.designation"),
            f("title", "shv.fld.iso.title"),
            f("organization", "shv.fld.iso.organization"),
            f("stage", "shv.fld.iso.stage"),
            f("developer", "shv.fld.iso.developer"),
            f("checker", "shv.fld.iso.checker"),
            f("norm_control", "shv.fld.iso.norm_control"),
            f("tech_control", "shv.fld.iso.tech_control"),
            f("approver", "shv.fld.iso.approver"),
            f("date", "shv.fld.iso.date"),
            f("sheet", "shv.fld.iso.sheet"),
            f("sheets", "shv.fld.iso.sheets"),
            f("scale", "shv.fld.iso.scale"),
            f("mass", "shv.fld.iso.mass"),
            f("material", "shv.fld.iso.material"),
        ]
    } else if standard == "us" {
        vec![
            f("name", "sheets.stamp_tpl.field.name"),
            f("client", "sheets.stamp_tpl.field.client"),
            f("organization", "shv.fld.iso.organization"),
            f("number", "sheets.stamp_tpl.field.number"),
            f("author", "sheets.stamp_tpl.field.author"),
            f("checker", "shv.fld.iso.checker"),
            f("approver", "shv.fld.iso.approver"),
            f("status", "shv.fld.iso.status"),
            f("title", "shv.fld.iso.title"),
            f("scale", "shv.fld.iso.scale"),
            f("revision", "shv.fld.iso.revision"),
            f("issue_date", "shv.fld.iso.issue_date"),
            f("sheet", "shv.fld.iso.sheet"),
            f("identification", "shv.fld.iso.identification"),
        ]
    } else {
        vec![
            f("title", "shv.fld.iso.title"),
            f("identification", "shv.fld.iso.identification"),
            f("legal_owner", "shv.fld.iso.legal_owner"),
            f("department", "shv.fld.iso.department"),
            f("tech_ref", "shv.fld.iso.tech_ref"),
            f("project", "sheets.stamp_tpl.cap.project"),
            f("creator", "shv.fld.iso.creator"),
            f("checker", "shv.fld.iso.checker"),
            f("approver", "shv.fld.iso.approver"),
            f("document_type", "shv.fld.iso.document_type"),
            f("status", "shv.fld.iso.status"),
            f("revision", "shv.fld.iso.revision"),
            f("issue_date", "shv.fld.iso.issue_date"),
            f("sheet", "shv.fld.iso.sheet"),
            f("scale", "shv.fld.iso.scale"),
        ]
    }
}

pub(super) fn props_window(
    ctx: &egui::Context,
    ed: &mut Editor,
    ru: bool,
    p: &mut Props,
) -> Option<Option<i64>> {
    let title = if p.id.is_some() {
        tr(ru, "shv.sheet_properties")
    } else {
        tr(ru, "shv.new_sheet_2")
    };
    let mut out = None;
    let mut open = true;
    kit::Dialog::new("sheet_properties", title, kit::DialogSize::Tool)
        .stable()
        .open(&mut open)
        .show(ctx, |ui| {
            kit::pinned_footer(ui, |ui, footer| {
                let blocked = number_block(ed, ru, p.id, &p.def.number);
                if footer {
                    if kit::primary_action_table(ui, tr(ru, "shv.ok"), blocked.as_deref()) {
                        match save_props(ed, ru, p) {
                            Ok(id) => out = Some(Some(id)),
                            Err(e) => p.err = e,
                        }
                    }
                    if kit::cancel_button(ui, tr(ru, "shv.cancel")).clicked() {
                        out = Some(None);
                    }
                    let th = ddc_ui::theme::of(ui.ctx());
                    if widgets::Button::quiet(&msg(ru, "sheets.project.open", &[]))
                        .show(ui, &th)
                        .clicked()
                    {
                        with(|s| s.open_project = true);
                    }
                    return;
                }
                let th = ddc_ui::theme::of(ui.ctx());
                let th = &*th;
                if p.id.is_none() {
                    ui.label(th.rich(Role::Caption, &msg(ru, "sheets.new.empty_hint", &[])));
                    if widgets::Button::secondary(&msg(ru, "cmd.view.drawing_set", &[]))
                        .show(ui, th)
                        .clicked()
                    {
                        with(|s| s.dset = Some(DsetDialog::for_project(&ed.model).in_units(&ed.model, ed.tool.units)));
                        out = Some(None);
                    }
                }
                let bad_number = number_block(ed, ru, p.id, &p.def.number).is_some();
                text_row(ui, th, tr(ru, "shv.number"), "sheet.props.number", &mut p.def.number, "", bad_number);
                text_row(ui, th, tr(ru, "shv.name_2"), "sheet.props.name", &mut p.def.name, "", false);
                let mut at = PAPERS.iter().position(|s| *s == p.def.paper).unwrap_or(0);
                let size = paper_note(&p.def.paper, p.def.landscape, ru);
                if pick_row(ui, th, tr(ru, "shv.paper"), "sheet.paper", &mut at, &PAPERS, &size) {
                    p.def.paper = PAPERS[at].to_string();
                }
                let orient = [tr(ru, "shv.landscape_2"), tr(ru, "shv.portrait_2")];
                let mut at = usize::from(!p.def.landscape);
                if pick_row(ui, th, tr(ru, "sheet_props.orientation"), "sheet.orient", &mut at, &orient, "") {
                    p.def.landscape = at == 0;
                }
                let stds = super::dset::standard_names(ru);
                let mut at = super::dset::standard_at(&p.def.standard);
                if pick_row(ui, th, tr(ru, "shv.title_block"), "sheet.std", &mut at, &stds.each_ref().map(String::as_str), "") {
                    p.def.standard = super::dset::STANDARDS[at].to_string();
                }
                widgets::section(ui, th, tr(ru, "shv.title_block_fields"), |ui| {
                    for (k, label) in stamp_fields(&p.def.standard, ru) {
                        let v = p.def.fields.entry(k.to_string()).or_default();
                        let hint = if AUTO.contains(&k) { tr(ru, "shv.auto") } else { "" };
                        text_row(ui, th, label, &format!("sheet.props.f.{k}"), v, hint, false);
                    }
                });
                if p.def.fields.contains_key(ddc_io::sheets::FAMILY_FIELD) {
                    let key = ddc_io::sheets::EXPLODE_FIELD;
                    let mut spread = p.def.fields.get(key).and_then(|v| v.parse().ok()).unwrap_or(1.0_f64);
                    ui.horizontal(|ui| {
                        ui.label(msg(ru, "fsheet.explode", &[]));
                        if ui.add(egui::Slider::new(&mut spread, 0.0..=3.0).max_decimals(2)).changed() {
                            p.def.fields.insert(key.into(), format!("{spread:.2}"));
                        }
                    });
                }
                let also = p.id.and_then(|id| ed.model.revision_rename(id, &p.revs).ok()).map_or(0, |r| r.sheets.len());
                widgets::section(ui, th, tr(ru, "shv.revisions"), |ui| {
                    revisions_block(ui, th, ru, p);
                    if also > 0 {
                        kit::warn_note(ui, &msg(ru, "sheets.rev.also", &[("n", &also.to_string())]));
                    }
                });
                if !p.err.is_empty() {
                    kit::error_note(ui, &p.err);
                } else if let Some(why) = &blocked {
                    kit::error_note(ui, why);
                }
            });
        });
    if !open {
        out = Some(None);
    }
    out
}

/// Labelled text field on the shared label column; the field takes the value column.
pub(super) fn text_row(
    ui: &mut egui::Ui,
    th: &Theme,
    key: &str,
    salt: &str,
    buf: &mut String,
    hint: &str,
    bad: bool,
) -> widgets::field::FieldOutput {
    // a dialog form row: the field takes the width the label column leaves (names read whole)
    widgets::form::field_row(ui, th, key, kit::ROW_LABEL_W, |ui, lid| {
        let w = ui.available_width();
        TextField::new(buf)
            .id_salt(salt)
            .hint(hint)
            .labelled_by(lid, key)
            .width(w)
            .error(bad)
            .show(ui, th)
    })
}

/// Labelled dropdown; `note` is a muted caption on the right of the control. True when the pick moved.
pub(super) fn pick_row(
    ui: &mut egui::Ui,
    th: &Theme,
    key: &str,
    salt: &str,
    at: &mut usize,
    items: &[&str],
    note: &str,
) -> bool {
    widgets::form::field_row(ui, th, key, kit::ROW_LABEL_W, |ui, _| {
        let room = if note.is_empty() {
            0.0
        } else {
            widgets::form::text_w(ui, th, note) + ui.spacing().item_spacing.x
        };
        let w = (ui.available_width() - room).max(ddc_ui::theme::control::DROPDOWN_W);
        let changed = widgets::dropdown(ui, th, salt, at, items, Some(w)).changed();
        if !note.is_empty() {
            widgets::form::unit(ui, th, note);
        }
        changed
    })
}

/// Paper size in mm for the dropdown note, e.g. "420 × 297 mm".
fn paper_note(paper: &str, landscape: bool, ru: bool) -> String {
    let mm = crate::units::unit_label_in(crate::units::Units::Metric, crate::units::lang_of(ru));
    io::paper_size(paper, landscape)
        .map(|(w, h)| format!("{w:.0} \u{d7} {h:.0} {mm}"))
        .unwrap_or_default()
}

/// Revision table columns; weights, not widths, so the table follows the dialog.
pub(super) fn rev_cols(ru: bool) -> [Column<'static>; 4] {
    [
        Column::text(tr(ru, "shv.rev")).fill(0.9).sortable(false),
        Column::text(tr(ru, "shv.date")).fill(1.3).sortable(false),
        Column::text(tr(ru, "shv.description")).fill(2.8).sortable(false),
        Column::text(tr(ru, "shv.by")).fill(1.4).sortable(false),
    ]
}

/// Read-only revision table, the selected row's fields below it, quiet Add.
fn revisions_block(ui: &mut egui::Ui, th: &Theme, ru: bool, p: &mut Props) {
    if p.revs.is_empty() {
        ui.label(RichText::new(tr(ru, "sheet_props.rev.none")).color(th.sem().text_secondary));
    } else {
        let cols = rev_cols(ru);
        let sel = p.sel;
        let revs = &p.revs;
        let mut sort = None;
        let out = Table::new("sheet.props.r", &cols, revs.len())
            .max_height(th.d().row * 6.0)
            .show(
                ui,
                th,
                &mut sort,
                |i| {
                    if Some(i) == sel {
                        RowState::Selected
                    } else {
                        RowState::Normal
                    }
                },
                |i, c| {
                    let r = &revs[i];
                    match c {
                        0 => Cell::text(r.mark.clone()),
                        1 => Cell::muted(r.date.clone()),
                        2 => Cell::text(r.description.clone()),
                        _ => Cell::muted(r.author.clone()),
                    }
                },
            );
        if let Some(i) = out.clicked {
            p.sel = Some(i);
        }
    }
    let mut drop = None;
    if let Some(i) = p.sel.filter(|i| *i < p.revs.len()) {
        ui.add_space(space::XS);
        let r = &mut p.revs[i];
        text_row(ui, th, tr(ru, "shv.rev"), "sheet.props.r.mark", &mut r.mark, "", false);
        text_row(ui, th, tr(ru, "shv.date"), "sheet.props.r.date", &mut r.date, "", false);
        text_row(ui, th, tr(ru, "shv.description"), "sheet.props.r.desc", &mut r.description, "", false);
        text_row(ui, th, tr(ru, "shv.by"), "sheet.props.r.by", &mut r.author, "", false);
        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
            let ctx = ui.ctx().clone();
            let tip = tr(ru, "sheet_props.rev.delete");
            let hit = widgets::with_icons(&ctx, |icons| {
                widgets::icon_button_danger(ui, icons, th, "delete", tip)
            });
            if hit.clicked() {
                drop = Some(i);
            }
        });
    }
    if let Some(i) = drop {
        p.revs.remove(i);
        p.sel = None;
    }
    if widgets::Button::quiet(tr(ru, "shv.revision")).show(ui, th).clicked() {
        p.revs.push(Revision {
            mark: ddc_model::next_revision_mark(&p.revs),
            ..Default::default()
        });
        p.sel = Some(p.revs.len() - 1);
    }
}

/// Why OK is off for this number (empty, or used by another sheet), in the UI language.
pub(super) fn number_block(
    ed: &Editor,
    ru: bool,
    id: Option<i64>,
    number: &str,
) -> Option<String> {
    let number = number.trim();
    if number.is_empty() {
        return Some(msg(ru, "sheets.err.no_number", &[]));
    }
    let other = ed
        .model
        .sheets()
        .ok()?
        .into_iter()
        .find(|(i, s)| Some(*i) != id && s.number == number)?;
    Some(msg(
        ru,
        "sheets.err.number_taken",
        &[("number", number), ("name", other.1.name.as_str())],
    ))
}

/// Sheet properties and revisions are one operation (a single undo step, no partial result).
pub(super) fn save_props(ed: &mut Editor, ru: bool, p: &Props) -> Result<i64, String> {
    let mut def = p.def.clone();
    def.number = def.number.trim().to_string();
    def.fields.retain(|_, v| !v.trim().is_empty());
    if def.number.is_empty() {
        return Err(msg(ru, "sheets.err.no_number", &[]));
    }
    let revs: Vec<Revision> = p
        .revs
        .iter()
        .filter(|r| [&r.mark, &r.date, &r.description, &r.author].iter().any(|v| !v.trim().is_empty()))
        .cloned()
        .collect();
    let def_changed =
        p.id.is_none_or(|id| ed.model.sheet(id).ok().as_ref() != Some(&def));
    if def_changed || revs != p.revs0 {
        let (id, d) = (p.id, def.clone());
        let renamed = id.and_then(|i| ed.model.revision_rename(i, &revs).ok()).filter(|r| !r.marks.is_empty());
        let shared = id.zip(renamed.as_ref()).and_then(|(i, r)| ed.model.clouds_shared(i, r).ok()).unwrap_or_default();
        op_in(ed, ru, move |m| {
            m.save_sheet_with_revisions(id, &d, &revs).map(|_| ())
        })?;
        if let Some(r) = renamed.filter(|r| !r.sheets.is_empty() || !r.left.is_empty() || !shared.is_empty()) {
            // said so that a revision already sent out is noticed and the step undone
            let numbers = |ids: &[i64]| ids.iter().filter_map(|s| ed.model.sheet(*s).ok()).map(|s| s.number).collect::<Vec<_>>();
            let mut said = msg(ru, "sheets.rev.renamed", &[("n", &(r.sheets.len() + 1).to_string())]);
            for (key, ids) in [("sheets.rev.left", &r.left), ("sheets.rev.shared", &shared)] {
                if !ids.is_empty() {
                    said = format!("{said} {}", msg(ru, key, &[("sheets", &numbers(ids).join(", "))]));
                }
            }
            ed.say(Severity::Warning, said);
        }
    }
    match p.id {
        Some(id) => Ok(id),
        // the sheet number is unique: the new sheet is found by it
        None => ed
            .model
            .sheets()
            .map_err(|e| err_text(ru, &e))?
            .into_iter()
            .find(|s| s.1.number == def.number)
            .map(|s| s.0)
            .ok_or_else(|| msg(ru, "sheets.err.not_created", &[])),
    }
}

impl Props {
    /// New sheet modelled on the open one (format, stamp, constant fields), with the next number.
    pub(super) fn new_with(ed: &Editor, ru: bool, active: Option<i64>) -> Self {
        let tpl = active
            .and_then(|id| ed.model.sheet(id).ok())
            .map(|mut s| {
                // a sheet made by hand is none of the drawing set's: a later run would delete it.
                // An assembly's fields would hide everything but its elements in the new views
                let own = [ddc_model::DSET_FIELD, ddc_model::ASSEMBLY_FIELD];
                s.fields.retain(|k, _| !AUTO.contains(&k.as_str()) && !own.iter().any(|o| k.starts_with(o)));
                s
            })
            .unwrap_or_else(|| {
                let mut d = SheetDef::new("", "");
                if ed.tool.units == Units::Imperial {
                    d.paper = "ARCH D".into();
                    d.standard = "us".into();
                }
                d
            });
        Props {
            id: None,
            def: SheetDef {
                number: ed
                    .model
                    .next_sheet_number()
                    .unwrap_or_else(|_| "A-101".into()),
                name: msg(ru, "sheets.default_name", &[]),
                ..tpl
            },
            revs: vec![],
            revs0: vec![],
            err: String::new(),
            sel: None,
        }
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;

    #[test]
    fn a_revision_with_only_date_and_author_is_stored() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut p = Props::new_with(&ed, false, None);
        p.revs.push(Revision { date: "2027-01-05".into(), author: "Zz".into(), ..Default::default() });
        p.revs.push(Revision::default());
        let id = save_props(&mut ed, false, &p).unwrap();
        let got = ed.model.revisions(id).unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].author, "Zz");
    }

    #[test]
    fn the_first_sheet_of_a_project_in_feet_is_an_arch_sheet() {
        let mut ed = Editor::new_in_memory().unwrap();
        let def = Props::new_with(&ed, false, None).def;
        assert_eq!((def.paper.as_str(), def.standard.as_str()), ("A3", "iso"));
        ed.tool.units = Units::Imperial;
        let def = Props::new_with(&ed, false, None).def;
        assert_eq!((def.paper.as_str(), def.standard.as_str()), ("ARCH D", "us"));
    }
}
