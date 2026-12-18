// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The design description and the outline specification as one PDF, in the project's document
//! language. One command, `data.export_documents`, serves the palette and the assistant's card.

use std::cell::RefCell;
use std::path::PathBuf;

use ddc_io::sheets as io;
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
