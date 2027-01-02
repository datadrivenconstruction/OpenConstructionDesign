// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents of the project as one PDF, in its document language, or as a Word file when
//! the name ends in .docx, or an OpenDocument file when it ends in .odt. The command `data.export_documents` asks which ones; the assistant's
//! card has them chosen.

use crate::off_why::Why as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ddc_io::sheets as io;
use ddc_model::{increment_number, Model, SchedulePlace, SheetDef};
use ddc_ui::notify::Level;

use crate::editor::Editor;
use crate::jobs::Progress;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

pub const CMD: &str = "data.export_documents";

/// Stages of a save in the task card; the second counts the pictures.
pub const STAGES: &[&str] = &["save.stage.snapshot", "cmd.data.export_documents", "save.stage.write"];

/// How a save ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Saved(String),
    /// The person closed the file dialog.
    Cancelled,
    /// The person stopped the work; the file at the target is as it was.
    Stopped,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    Runs,
    Ended(End),
}

/// Where a save under way leaves its end. One that goes without a word was stopped.
struct Ending(Arc<Mutex<State>>);

impl Ending {
    fn set(&self, s: State) {
        put(&self.0, s);
    }
}

fn put(to: &Mutex<State>, s: State) {
    *to.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

impl Drop for Ending {
    fn drop(&mut self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if *s == State::Runs {
            *s = State::Ended(End::Stopped);
        }
    }
}

/// The assistant's offer of the documents `keys`, and how its last save ended.
#[derive(Clone, Debug)]
pub struct Card {
    pub keys: Vec<String>,
    /// Their titles in the project's document language.
    pub titles: String,
    state: Arc<Mutex<State>>,
}

impl Card {
    pub fn new(keys: Vec<String>, titles: String) -> Card {
        Card { keys, titles, state: Default::default() }
    }

    /// Saves to `path`, or where the person picks.
    pub fn press(&self, a: &mut EditorApp, path: Option<PathBuf>) {
        if self.state() == State::Runs {
            return;
        }
        let ending = Ending(self.state.clone());
        if !self.in_project(&a.ed.model) {
            return ending.set(State::Ended(End::Failed(a.sh.cat.t("doctext.pdf.first"))));
        }
        save(a, self.keys.clone(), path, ending);
    }

    /// The documents are there to save: one the assistant proposes comes with its changes.
    pub fn in_project(&self, m: &Model) -> bool {
        let built_in = |k: &String| io::KINDS.iter().any(|b| b.0 == k);
        self.keys.iter().all(built_in) || {
            let have = io::documents(m).unwrap_or_default();
            self.keys.iter().all(|k| have.contains(k))
        }
    }

    fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How the last save ended; `None` before the first press and while one runs.
    pub fn end(&self) -> Option<End> {
        match self.state() {
            State::Ended(e) => Some(e),
            State::Idle | State::Runs => None,
        }
    }

    pub fn saved(&self) -> bool {
        matches!(self.end(), Some(End::Saved(_)))
    }

    /// The button works: nothing saved yet and no save under way.
    pub fn idle(&self) -> bool {
        !self.saved() && self.state() != State::Runs
    }

    /// What happened, in words; nothing before the first press.
    pub fn status(&self, c: &ddc_ui::Catalog) -> Option<String> {
        self.end().map(|e| told(&e, c))
    }
}

fn told(end: &End, c: &ddc_ui::Catalog) -> String {
    match end {
        End::Saved(p) => c.tf("doctext.pdf.done", &[("path", p)]),
        End::Cancelled => c.t("doctext.pdf.cancelled").to_string(),
        End::Stopped => c.t("job.cancelled").to_string(),
        End::Failed(e) => c.tf("doctext.pdf.failed", &[("error", e)]),
    }
}

fn title(ed: &crate::editor::Editor, key: &str) -> String {
    crate::sheet_view::with_doc_ctx(ed, |x| io::document_title(&ed.model, key, x.text)).unwrap_or_else(|| key.to_string())
}

/// "Save (PDF, Word)" in the language of the interface.
pub fn save_label(c: &ddc_ui::Catalog) -> String {
    format!("{} (PDF, Word, ODT)", c.t("dlg.save"))
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, command);
}

/// The PDF of the documents `keys`. Draws their pictures: on a worker for the window.
pub fn pdf(ed: &Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    made(ed, keys, Format::Pdf, None)
}

/// The documents `keys` as one Word file. Draws their pictures: on a worker for the window.
pub fn docx(ed: &Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    made(ed, keys, Format::Word, None)
}

/// The documents `keys` as one OpenDocument text file. Draws their pictures: on a worker for the window.
pub fn odt(ed: &Editor, keys: &[&str]) -> Result<Vec<u8>, String> {
    made(ed, keys, Format::Odt, None)
}

/// The file kinds a save can make; the ending of the name tells which.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Pdf,
    Word,
    Odt,
}

impl Format {
    fn of(path: &std::path::Path) -> Format {
        let ends = |e: &str| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
        if ends("docx") {
            Format::Word
        } else if ends("odt") {
            Format::Odt
        } else {
            Format::Pdf
        }
    }
}

fn made(ed: &Editor, keys: &[&str], format: Format, ctl: Option<&Progress>) -> Result<Vec<u8>, String> {
    let lang = crate::doc_lang::doc_lang(&ed.model).code();
    crate::sheet_view::with_doc_ctx(ed, |x| match format {
        Format::Word => io::documents_docx_ctl(&ed.model, keys, x.units, x.text, lang, ctl),
        Format::Odt => io::documents_odt_ctl(&ed.model, keys, x.units, x.text, lang, ctl),
        Format::Pdf => io::documents_pdf_ctl(&ed.model, keys, x.units, x.text, ctl),
    })
    .map_err(|e| e.0)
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
    /// Id of the template pack picked to apply; empty: none.
    pub pack: String,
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

/// The documents of the project as choices; those in `on` (or the usual pair) are chosen.
fn choices(a: &EditorApp, on: Option<&[String]>) -> Vec<Choice> {
    let keys = io::documents(&a.ed.model).unwrap_or_default();
    let one = |key: String| Choice {
        title: title(&a.ed, &key),
        on: on.map_or_else(|| io::DOCUMENTS.contains(&key.as_str()), |on| on.contains(&key)),
        notes: notes(a, &key),
        key,
    };
    keys.into_iter().map(one).collect()
}

fn command(a: &mut EditorApp) {
    a.data.docs = Some(Dlg { list: choices(a, None), pack: String::new() });
}

/// Applies the template pack `id` to the project's documents in one undo step, keeping what a
/// person wrote. The message for the status line.
fn apply_pack(a: &mut EditorApp, id: &str) -> Result<String, String> {
    let new = crate::sheet_view::with_doc_ctx(&a.ed, |x| io::doc_pack_texts(&a.ed.model, id, true, x.units, x.text))
        .map_err(|e| e.0)?;
    let step = crate::ai::doc_tool::DocStep { add: new };
    let name = io::doc_packs().into_iter().find(|p| p.id == id).map_or_else(|| id.to_string(), |p| p.name);
    let pushes = a.ed.pushes;
    let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| step.run(m).map(|_| ())));
    a.ed.run_op(f).map_err(|e| e.to_string())?;
    if a.ed.pushes > pushes {
        a.ed.name_top_step(name.clone());
    }
    Ok(name)
}

/// Which documents go into the file; a save that does not start leaves the window up.
pub fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut dlg) = a.data.docs.take() else { return };
    let (mut open, mut go, mut cancel, mut pack) = (true, false, false, false);
    let packs = io::doc_packs();
    {
        let (c, th) = (&a.sh.cat, &a.sh.theme);
        kit::Dialog::new("docs", c.t("cmd.data.export_documents"), kit::DialogSize::Form)
            .open(&mut open)
            .show(ctx, |ui| {
                for d in &mut dlg.list {
                    ddc_ui::widgets::checkbox(ui, th, &mut d.on, &d.title);
                    for n in &d.notes {
                        let n = egui::RichText::new(ddc_ui::rtl::display(n).into_owned());
                        ui.add(egui::Label::new(n.color(th.sem().text_secondary)).wrap());
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(c.t("doctext.pack"));
                    let none = c.t("doctext.pack.none").to_string();
                    let names: Vec<&str> = std::iter::once(none.as_str()).chain(packs.iter().map(|p| p.name.as_str())).collect();
                    let items = names;
                    let mut at = packs.iter().position(|p| p.id == dlg.pack).map_or(0, |i| i + 1);
                    ddc_ui::widgets::field::dropdown_named(ui, th, &c.t("doctext.pack"), "doc_pack", &mut at, &items, None);
                    dlg.pack = at.checked_sub(1).and_then(|i| packs.get(i)).map_or_else(String::new, |p| p.id.clone());
                    ui.add_enabled_ui(!dlg.pack.is_empty(), |ui| {
                        let r = kit::secondary_button(ui, c.t("doctext.pack.apply"));
                        pack = r.clone().on_hover_text(c.t("doctext.pack.hint")).clicked();
                        r.why_hover(c.t("doctext.pack.none"));
                    });
                });
                let any = dlg.list.iter().any(|d| d.on);
                kit::dialog_footer(ui, |ui| {
                    crate::off_why::gate(ui, any, "pick", |ui| go = kit::primary_click(ui, save_label(c), None));
                    cancel = kit::secondary_button(ui, c.t("dlg.cancel")).clicked();
                });
            });
    }
    if pack {
        let id = dlg.pack.clone();
        let (level, text) = match apply_pack(a, &id) {
            Ok(name) => (Level::Success, a.sh.cat.tf("doctext.pack.done", &[("name", &name)])),
            Err(e) => (Level::Error, a.sh.cat.tf("doctext.pack.failed", &[("error", &e)])),
        };
        a.sh.toasts.push(level, text, None);
        let on: Vec<String> = dlg.list.iter().filter(|d| d.on).map(|d| d.key.clone()).collect();
        dlg.list = choices(a, Some(&on));
    }
    if go {
        let keys = dlg.list.iter().filter(|d| d.on).map(|d| d.key.clone()).collect();
        if save(a, keys, None, Ending(Default::default())) {
            return;
        }
    }
    if open && !cancel {
        a.data.docs = Some(dlg);
    }
}

/// What the worker hands back: the file it wrote, or the bytes a browser has yet to download.
enum Out {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// Saves the documents `keys` to `path`, or where the person picks: a worker reads a copy of the
/// project, draws the pictures and puts the finished file in place. A toast and `ending` tell the
/// end. False when it did not start.
fn save(a: &mut EditorApp, keys: Vec<String>, path: Option<PathBuf>, ending: Ending) -> bool {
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
                .add_filter("OpenDocument", &["odt"])
                .set_file_name(format!("{}.pdf", crate::data_ui::safe_stem(&name)))
                .save_file();
            let Some(p) = picked else {
                ending.set(State::Ended(End::Cancelled));
                return false;
            };
            p
        }
    };
    let format = Format::of(&path);
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let state = ending.0.clone();
    let to = path.clone();
    let work = move |ed: &mut Editor, c: &Arc<Progress>| -> Result<Out, String> {
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let bytes = made(ed, &keys, format, Some(c))?;
        if c.is_cancelled() {
            return Err(crate::jobs::CANCELLED.to_string());
        }
        c.phase("save.stage.write", 0.85, 1.0);
        if web {
            return Ok(Out::Bytes(bytes));
        }
        // a file open in a viewer is left alone: the new one goes next to it
        let other = crate::sheet_view::write_or_beside(&to, &bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        Ok(Out::File(other.unwrap_or(to)))
    };
    let finish = move |a: &mut EditorApp, done: Result<Out, String>| {
        let shown = path.to_string_lossy().into_owned();
        let end = match done {
            Ok(Out::File(p)) => End::Saved(p.to_string_lossy().into_owned()),
            Ok(Out::Bytes(b)) => match crate::web_files::download(&shown, &b) {
                Ok(()) => End::Saved(shown),
                Err(e) => End::Failed(e),
            },
            Err(e) => End::Failed(e),
        };
        if matches!(end, End::Saved(_)) {
            crate::star::succeeded(a);
        }
        let level = if matches!(end, End::Saved(_)) { Level::Success } else { Level::Error };
        let text = told(&end, &a.sh.cat);
        a.sh.toasts.push(level, text, None);
        ending.set(State::Ended(end));
    };
    let started = crate::export_job::start_copy(a, "job.title.export", STAGES, file, work, finish);
    let busy = || State::Ended(End::Failed(a.ed.status.clone().unwrap_or_else(|| a.sh.cat.t("job.busy"))));
    put(&state, if started { State::Runs } else { busy() });
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> EditorApp {
        EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into())
    }

    #[test]
    fn a_document_template_is_one_undo_step() {
        let mut a = app();
        let pack = io::doc_packs().into_iter().next().unwrap().id;
        let id = pack.to_string();
        let mut ed = std::mem::replace(&mut a.ed, crate::editor::Editor::new_in_memory().unwrap());
        ed.assert_one_step(
            |e| {
                std::mem::swap(&mut a.ed, e);
                apply_pack(&mut a, &id).unwrap();
                std::mem::swap(&mut a.ed, e);
            },
            |e| e.model.doc_texts().unwrap(),
        );
    }

    fn until_done(a: &mut EditorApp) {
        let t = web_time::Instant::now();
        while a.export_job.is_some() {
            assert!(t.elapsed().as_secs() < 120, "the save never ended");
            crate::export_job::pump(a);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The next job waits on its worker until the flag is set.
    fn held() -> Arc<std::sync::atomic::AtomicBool> {
        let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
        crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
        go
    }

    /// A new folder of this test, so that what a save leaves in it can be listed.
    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-docs-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(d: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(d).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    fn card() -> Card {
        Card::new(io::DOCUMENTS.map(String::from).to_vec(), "Description".into())
    }

    #[test]
    fn a_saved_card_names_the_file_that_is_there() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-docs-{}.pdf", std::process::id()));
        let c = card();
        assert_eq!((c.saved(), c.status(&a.sh.cat)), (false, None));
        c.press(&mut a, Some(file.clone()));
        until_done(&mut a);
        assert!(c.saved(), "{:?}", c.end());
        assert!(c.status(&a.sh.cat).unwrap().contains(&*file.to_string_lossy()));
        assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_name_ending_in_docx_gives_a_word_file() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-docs-{}.DOCX", std::process::id()));
        let c = card();
        c.press(&mut a, Some(file.clone()));
        until_done(&mut a);
        assert!(c.saved(), "{:?}", c.end());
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
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let _ = ctx.run(egui::RawInput::default(), |c| window(&mut a, c));
        assert!(a.data.docs.is_some(), "it stays up until it is answered");
    }

    #[test]
    fn a_closed_dialog_is_cancelled_not_saved() {
        let mut a = app();
        crate::file_pick::script_picks(vec![]);
        let c = card();
        c.press(&mut a, None);
        crate::file_pick::clear_script();
        assert_eq!(c.end(), Some(End::Cancelled));
        assert!(!c.saved(), "the button stays on for another try");
        assert_eq!(c.status(&a.sh.cat), Some(a.sh.cat.t("doctext.pdf.cancelled").to_string()));
    }

    #[test]
    fn a_failed_write_gives_its_reason() {
        let mut a = app();
        let file = std::env::temp_dir().join(format!("ddc-no-such-dir-{}", std::process::id())).join("a.pdf");
        let c = card();
        c.press(&mut a, Some(file.clone()));
        until_done(&mut a);
        let Some(End::Failed(why)) = c.end() else { panic!("{:?}", c.end()) };
        assert!(why.contains("a.pdf"), "{why}");
        assert!(!c.saved() && !file.exists());
        assert!(c.status(&a.sh.cat).unwrap().contains(&why));
    }

    #[test]
    fn the_window_s_thread_starts_the_save_and_draws_nothing() {
        use std::sync::atomic::Ordering;
        let mut a = app();
        crate::shot_scenes::doc_house(&mut a.ed, ddc_ui::Lang::En).unwrap();
        let d = folder("thread");
        let file = d.join("house.pdf");
        let (go, c, before) = (held(), Card::new(vec![io::ROOM_BOOK.into()], "Rooms".into()), io::pictures_drawn_here());
        c.press(&mut a, Some(file.clone()));
        assert!(a.export_job.is_some() && !file.exists(), "the save runs on a worker");
        assert!(!c.idle() && c.end().is_none(), "the card waits for it");
        let v = crate::shell::tasks_ui::current(&a).expect("the status bar has the save");
        assert!(v.cancellable && v.file.as_deref() == Some("house.pdf"));
        c.press(&mut a, Some(d.join("second.pdf")));
        assert!(c.end().is_none(), "a second press while it runs changes nothing");
        go.store(true, Ordering::Relaxed);
        until_done(&mut a);
        assert!(c.saved(), "{:?}", c.end());
        assert_eq!(io::pictures_drawn_here(), before, "the thread of the window drew a picture");
        assert_eq!(names(&d), ["house.pdf"]);
        // the room book has pictures to draw: here this thread does it
        pdf(&a.ed, &[io::ROOM_BOOK]).unwrap();
        assert!(io::pictures_drawn_here() > before);
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&d);
    }

    #[test]
    fn a_stopped_save_leaves_the_file_that_was_there() {
        let mut a = app();
        let d = folder("stop");
        let file = d.join("a.docx");
        std::fs::write(&file, "the one before").unwrap();
        let (go, c) = (held(), card());
        c.press(&mut a, Some(file.clone()));
        crate::shell::tasks_ui::cancel(&mut a);
        go.store(true, std::sync::atomic::Ordering::Relaxed);
        until_done(&mut a);
        assert_eq!(c.end(), Some(End::Stopped));
        assert!(c.idle(), "the button works again");
        assert_eq!(c.status(&a.sh.cat), Some(a.sh.cat.t("job.cancelled")));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "the one before");
        assert_eq!(names(&d), ["a.docx"], "no half-written file beside it");
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&d);
    }

    #[test]
    fn a_save_under_way_finishes_with_its_own_project() {
        let mut a = app();
        a.ed = Editor::start_project().unwrap();
        let info = ddc_model::ProjectInfo { issue_date: "2026-12-09".into(), ..Default::default() };
        a.ed.model.set_project_info(&info).unwrap();
        let d = folder("switch");
        let file = d.join("first.pdf");
        let (go, c) = (held(), card());
        c.press(&mut a, Some(file.clone()));
        a.ed.new_project().unwrap();
        go.store(true, std::sync::atomic::Ordering::Relaxed);
        until_done(&mut a);
        assert!(c.saved(), "{:?}", c.end());
        let made = std::fs::read(&file).unwrap();
        assert!(String::from_utf8_lossy(&made).contains("/CreationDate (D:20261209)"), "the first project's date");
        assert!(!String::from_utf8_lossy(&pdf(&a.ed, &io::DOCUMENTS).unwrap()).contains("D:20261209"));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&d);
    }

    #[test]
    fn a_proposed_document_waits_for_its_changes() {
        let mut a = app();
        let c = Card::new(vec!["doc:permit".into()], "Permit".into());
        assert!(!c.in_project(&a.ed.model) && card().in_project(&a.ed.model));
        c.press(&mut a, Some(std::env::temp_dir().join("ddc-docs-never.pdf")));
        assert!(a.export_job.is_none());
        let told = c.status(&a.sh.cat).unwrap();
        assert!(told.contains(&a.sh.cat.t("doctext.pdf.first")) && !told.contains("doc:"), "{told}");
        let mut t = ddc_model::DocTexts::default();
        let own = ddc_model::OwnDoc { title: "Permit".into(), chapters: vec!["building".into()] };
        t.documents.insert("doc:permit".into(), own);
        a.ed.model.set_doc_texts(&t).unwrap();
        assert!(c.in_project(&a.ed.model) && c.idle(), "applied: the button works");
    }
}
