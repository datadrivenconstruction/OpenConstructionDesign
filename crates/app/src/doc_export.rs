// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The design description and the outline specification as one PDF, in the project's document
//! language. One command, `data.export_documents`, serves the palette and the assistant's card.

use std::cell::RefCell;
use std::path::PathBuf;

use ddc_io::sheets as io;
use ddc_model::{increment_number, SchedulePlace, SheetDef};
use ddc_ui::notify::Level;

use crate::shell::EditorApp;

pub const CMD: &str = "data.export_documents";

thread_local! {
    static KEYS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// The next run of the command writes these documents; without it, both. Taken once.
pub fn request(keys: Vec<String>) {
    KEYS.with(|k| *k.borrow_mut() = Some(keys));
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, command);
}

/// The PDF of the documents `keys`.
pub fn pdf(ed: &crate::editor::Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    crate::sheet_view::with_doc_ctx(ed, |x| io::documents_pdf(&ed.model, keys, x.units, x.text)).map_err(|e| e.0)
}

/// Both documents on sheets of their own at the end of the project, cut over as many as they
/// need; paper and title block are those of the first sheet. The new sheets.
pub fn place_on_sheets(ed: &mut crate::editor::Editor) -> Result<Vec<i64>, String> {
    let me = |e: ddc_model::Error| e.to_string();
    let all = ed.model.sheets().map_err(me)?;
    let mut def = all.first().map_or_else(|| SheetDef::new("A-100", ""), |s| s.1.clone());
    for k in [ddc_model::DSET_FIELD, ddc_model::DSET_LEVELS, "title"] {
        def.fields.remove(k);
    }
    let mut number = all.last().map_or_else(|| "A-100".to_string(), |s| s.1.number.clone());
    let pages = crate::sheet_view::with_doc_ctx(ed, |x| {
        let mut out = vec![];
        for key in io::DOCUMENTS {
            let Some(t) = io::table_on(&ed.model, &def, key, x) else { continue };
            let title = t.title.clone();
            for p in io::arrange(&ed.model, &def, &[], &[(key.to_string(), t)], x.text)? {
                out.push((title.clone(), p.tables));
            }
        }
        Ok(out)
    })
    .map_err(|e: io::SheetError| e.0)?;
    let mut made = vec![];
    for (name, tables) in pages {
        number = increment_number(&number);
        let id = ed.model.add_sheet(&SheetDef { number: number.clone(), name, ..def.clone() }).map_err(me)?;
        for (schedule, pos) in tables {
            ed.model.add_schedule_place(&SchedulePlace { sheet: id, schedule, pos }).map_err(me)?;
        }
        made.push(id);
    }
    Ok(made)
}

fn command(a: &mut EditorApp) {
    let wanted = KEYS.with(|k| k.borrow_mut().take());
    let keys: Vec<&str> = match &wanted {
        Some(w) if !w.is_empty() => w.iter().map(String::as_str).collect(),
        _ => io::DOCUMENTS.to_vec(),
    };
    let web = crate::web_files::in_browser();
    let path = if web {
        PathBuf::from(crate::web_files::file_name(a, "pdf"))
    } else {
        let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
        let picked = crate::file_pick::Dlg::new()
            .set_title(a.sh.cat.t("cmd.data.export_documents"))
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{}.pdf", crate::data_ui::safe_stem(&name)))
            .save_file();
        let Some(p) = picked else { return };
        p
    };
    let shown = path.to_string_lossy().into_owned();
    let end = pdf(&a.ed, &keys).and_then(|bytes| match web {
        true => crate::web_files::download(&shown, &bytes),
        false => std::fs::write(&path, bytes).map_err(|e| e.to_string()),
    });
    let c = &a.sh.cat;
    let (level, text) = match end {
        Ok(()) => (Level::Success, c.tf("doctext.pdf.done", &[("path", &shown)])),
        Err(e) => (Level::Error, c.tf("doctext.pdf.failed", &[("error", &e)])),
    };
    a.sh.toasts.push(level, text, None);
}
