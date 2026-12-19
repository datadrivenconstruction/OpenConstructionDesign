// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents of the project as one PDF, in its document language, or as a Word file when
//! the name ends in .docx. The command `data.export_documents` asks which ones; the assistant's
//! card has them chosen.

use std::path::{Path, PathBuf};

use ddc_io::sheets as io;
use ddc_model::{increment_number, SchedulePlace, SheetDef};
use ddc_ui::notify::Level;

use crate::shell::EditorApp;
use crate::ui_kit as kit;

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
    /// Their titles in the project's document language.
    pub titles: String,
    pub end: Option<End>,
}

impl Card {
    pub fn new(keys: Vec<String>, titles: String) -> Card {
        Card { keys, titles, end: None }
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

fn title(ed: &crate::editor::Editor, key: &str) -> String {
    crate::sheet_view::with_doc_ctx(ed, |x| io::document_title(&ed.model, key, x.text)).unwrap_or_else(|| key.to_string())
}

/// "Save (PDF, Word)" in the language of the interface.
pub fn save_label(c: &ddc_ui::Catalog) -> String {
    format!("{} (PDF, Word)", c.t("dlg.save"))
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

pub struct Choice {
    pub key: String,
    pub title: String,
    pub on: bool,
    /// Chapters whose words may no longer fit the model, one line each.
    pub notes: Vec<String>,
}

/// The documents to save.
pub struct Dlg {
    pub list: Vec<Choice>,
}

/// What changed in a document after its texts were written, in the language of the interface.
fn notes(a: &EditorApp, key: &str) -> Vec<String> {
    if !a.ed.model.doc_texts().is_ok_and(|t| !t.seen.is_empty()) {
        return vec![];
    }
    let d = crate::sheet_view::with_doc_ctx(&a.ed, |x| io::document(&a.ed.model, key, x.units, x.text));
    let Ok(d) = d else { return vec![] };
    let line = |(chapter, what): (&str, &[String])| {
        let mut what: Vec<&str> = what.iter().map(String::as_str).take(5).collect();
        if d.outdated().iter().any(|o| o.0 == chapter && o.1.len() > 5) {
            what.push("...");
        }
        format!("{chapter}. {}", a.sh.cat.tf("doctext.changed", &[("what", &what.join(", "))]))
    };
    d.outdated().into_iter().map(line).collect()
}

fn command(a: &mut EditorApp) {
    let keys = io::documents(&a.ed.model).unwrap_or_default();
    let one = |key: String| Choice {
        title: title(&a.ed, &key),
        on: io::DOCUMENTS.contains(&key.as_str()),
        notes: notes(a, &key),
        key,
    };
    let list = keys.into_iter().map(one).collect();
    a.data.docs = Some(Dlg { list });
}

/// Which documents go into the file; a closed file dialog leaves the window up.
pub fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut dlg) = a.data.docs.take() else { return };
    let (mut open, mut go, mut cancel) = (true, false, false);
    {
        let (c, th) = (&a.sh.cat, &a.sh.theme);
        kit::Dialog::new("docs", c.t("cmd.data.export_documents"), kit::DialogSize::Form)
            .id(egui::Id::new("ddc.docs"))
            .open(&mut open)
            .show(ctx, |ui| {
                for d in &mut dlg.list {
                    ddc_ui::widgets::checkbox(ui, th, &mut d.on, &d.title);
                    for n in &d.notes {
                        let n = egui::RichText::new(ddc_ui::rtl::display(n).into_owned());
                        ui.add(egui::Label::new(n.color(th.sem().text_secondary)).wrap());
                    }
                }
                let any = dlg.list.iter().any(|d| d.on);
                kit::dialog_footer(ui, |ui| {
                    ui.add_enabled_ui(any, |ui| go = kit::primary_click(ui, save_label(c), None));
                    cancel = kit::secondary_button(ui, c.t("dlg.cancel")).clicked();
                });
            });
    }
    if go {
        let keys: Vec<&str> = dlg.list.iter().filter(|d| d.on).map(|d| d.key.as_str()).collect();
        if matches!(save(a, &keys, None), End::Saved(_)) {
            return;
        }
    }
    if open && !cancel {
        a.data.docs = Some(dlg);
    }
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
        Card::new(io::DOCUMENTS.map(String::from).to_vec(), "Description".into())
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
    fn the_window_offers_every_document_with_the_usual_pair_chosen() {
        let mut a = app();
        assert!(a.run(CMD));
        let list = &a.data.docs.as_ref().expect("the window is up").list;
        assert_eq!(list.len(), io::KINDS.len());
        let on: Vec<&str> = list.iter().filter(|d| d.on).map(|d| d.key.as_str()).collect();
        assert_eq!(on, io::DOCUMENTS);
        assert!(list.iter().all(|d| !d.title.is_empty() && !d.title.contains("doc")), "titles, not keys");
        assert!(list.iter().all(|d| d.notes.is_empty()), "nothing written, nothing out of date");
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |c| window(&mut a, c));
        assert!(a.data.docs.is_some(), "it stays up until it is answered");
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
