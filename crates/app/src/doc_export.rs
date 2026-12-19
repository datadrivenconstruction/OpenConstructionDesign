// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The design description and the outline specification as one PDF, in the project's document
//! language, or as a Word file when the name ends in .docx. One command, `data.export_documents`, serves the palette and the assistant's card.

use std::path::{Path, PathBuf};

use ddc_io::sheets as io;
use ddc_model::{increment_number, SchedulePlace, SheetDef};
use ddc_ui::notify::Level;

use crate::shell::EditorApp;

pub const CMD: &str = "data.export_documents";

/// How a save ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Saved(String),
    /// The person closed the file dialog.
    Cancelled,
    Failed(String),
}

/// The assistant's offer of the documents `keys`, and how its last save ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub keys: Vec<String>,
    pub end: Option<End>,
}

impl Card {
    pub fn new(keys: Vec<String>) -> Card {
        Card { keys, end: None }
    }

    /// Saves to `path`, or where the person picks.
    pub fn press(&mut self, a: &mut EditorApp, path: Option<PathBuf>) {
        let keys: Vec<&str> = self.keys.iter().map(String::as_str).collect();
        self.end = Some(save(a, &keys, path));
    }

    pub fn saved(&self) -> bool {
        matches!(self.end, Some(End::Saved(_)))
    }

    /// What happened, in words; nothing before the first press.
    pub fn status(&self, c: &ddc_ui::Catalog) -> Option<String> {
        self.end.as_ref().map(|e| told(e, c))
    }
}

fn told(end: &End, c: &ddc_ui::Catalog) -> String {
    match end {
        End::Saved(p) => c.tf("doctext.pdf.done", &[("path", p)]),
        End::Cancelled => c.t("doctext.pdf.cancelled").to_string(),
        End::Failed(e) => c.tf("doctext.pdf.failed", &[("error", e)]),
    }
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, command);
}

/// The PDF of the documents `keys`.
pub fn pdf(ed: &crate::editor::Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    crate::sheet_view::with_doc_ctx(ed, |x| io::documents_pdf(&ed.model, keys, x.units, x.text)).map_err(|e| e.0)
}

/// The documents `keys` as one Word file.
pub fn docx(ed: &crate::editor::Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    let lang = crate::doc_lang::doc_lang(&ed.model).code();
    crate::sheet_view::with_doc_ctx(ed, |x| io::documents_docx(&ed.model, keys, x.units, x.text, lang)).map_err(|e| e.0)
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
    save(a, &io::DOCUMENTS, None);
}

/// Writes the PDF of `keys` to `path`, or where the person picks, and tells the end in a toast.
fn save(a: &mut EditorApp, keys: &[&str], path: Option<PathBuf>) -> End {
    let web = crate::web_files::in_browser();
    let path = match path {
        Some(p) => p,
        None if web => PathBuf::from(crate::web_files::file_name(a, "pdf")),
        None => {
            let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
            let picked = crate::file_pick::Dlg::new()
                .set_title(a.sh.cat.t("cmd.data.export_documents"))
                .add_filter("PDF", &["pdf"])
                .add_filter("Word", &["docx"])
                .set_file_name(format!("{}.pdf", crate::data_ui::safe_stem(&name)))
                .save_file();
            let Some(p) = picked else { return End::Cancelled };
            p
        }
    };
    let word = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("docx"));
    let made = if word { docx(&a.ed, keys) } else { pdf(&a.ed, keys) };
    let end = match made.and_then(|bytes| write(&path, &bytes, web)) {
        Ok(()) => End::Saved(path.to_string_lossy().into_owned()),
        Err(e) => End::Failed(e),
    };
    let level = if matches!(end, End::Saved(_)) { Level::Success } else { Level::Error };
    let text = told(&end, &a.sh.cat);
    a.sh.toasts.push(level, text, None);
    end
}

fn write(path: &Path, bytes: &[u8], web: bool) -> Result<(), String> {
    match web {
        true => crate::web_files::download(&path.to_string_lossy(), bytes),
        false => std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> EditorApp {
        EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into())
    }

    fn card() -> Card {
        Card::new(io::DOCUMENTS.iter().map(|k| k.to_string()).collect())
    }

    #[test]
    fn a_saved_card_names_the_file_that_is_there() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-docs-{}.pdf", std::process::id()));
        let mut c = card();
        assert_eq!((c.saved(), c.status(&a.sh.cat)), (false, None));
        c.press(&mut a, Some(file.clone()));
        assert!(c.saved(), "{:?}", c.end);
        assert!(c.status(&a.sh.cat).unwrap().contains(&*file.to_string_lossy()));
        assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_name_ending_in_docx_gives_a_word_file() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-docs-{}.DOCX", std::process::id()));
        let mut c = card();
        c.press(&mut a, Some(file.clone()));
        assert!(c.saved(), "{:?}", c.end);
        assert!(std::fs::read(&file).unwrap().starts_with(b"PK"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_closed_dialog_is_cancelled_not_saved() {
        let mut a = app();
        crate::file_pick::script_picks(vec![]);
        let mut c = card();
        c.press(&mut a, None);
        crate::file_pick::clear_script();
        assert_eq!(c.end, Some(End::Cancelled));
        assert!(!c.saved(), "the button stays on for another try");
        assert_eq!(c.status(&a.sh.cat), Some(a.sh.cat.t("doctext.pdf.cancelled").to_string()));
    }

    #[test]
    fn a_failed_write_gives_its_reason() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-no-such-dir-{}", std::process::id())).join("a.pdf");
        let mut c = card();
        c.press(&mut a, Some(file.clone()));
        let Some(End::Failed(why)) = c.end.clone() else { panic!("{:?}", c.end) };
        assert!(why.contains("a.pdf"), "{why}");
        assert!(!c.saved() && !file.exists());
        assert!(c.status(&a.sh.cat).unwrap().contains(&why));
    }
}
