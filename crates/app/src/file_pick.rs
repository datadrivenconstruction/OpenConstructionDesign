// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The only place that talks to the native file dialogs. Builder methods mirror the dialog crate;
//! the terminal calls return `None` (or `false`) without touching the OS while the screenshot
//! flag is set, so an offscreen run can never block on a picker. A build without the `desktop`
//! feature (headless CLI, browser) has no OS dialog: every call is blocked there.
use std::path::{Path, PathBuf};

#[cfg(feature = "desktop")]
use rfd::FileDialog;

/// Headless and browser builds: the builder keeps nothing, and the pickers are never reached
/// (always blocked).
#[cfg(not(feature = "desktop"))]
struct FileDialog;

#[cfg(not(feature = "desktop"))]
impl FileDialog {
    fn new() -> Self {
        Self
    }
    fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self {
        self
    }
    fn set_title(self, _: impl Into<String>) -> Self {
        self
    }
    fn set_directory<P: AsRef<Path>>(self, _: P) -> Self {
        self
    }
    fn set_file_name(self, _: impl Into<String>) -> Self {
        self
    }
    fn pick_file(self) -> Option<PathBuf> {
        None
    }
    fn pick_files(self) -> Option<Vec<PathBuf>> {
        None
    }
    fn save_file(self) -> Option<PathBuf> {
        None
    }
    fn pick_folder(self) -> Option<PathBuf> {
        None
    }
}

thread_local! {
    /// Headless script of this thread: `Some` means no native dialog is ever opened here, and
    /// each file pick takes the next preset path (`None` once the queue is empty).
    static SCRIPT: std::cell::RefCell<Option<std::collections::VecDeque<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// The open project shows figures of an earlier version ([`ddc_model::Model::old_figures`]).
    static OLD_FIGURES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    #[cfg(test)]
    pub(crate) static GO_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// What an assistant's answer says instead of the question it must never wait on.
pub(crate) const OLD_NOTE: &str =
    "Quantities are from an earlier version of the program; tell the person to recalculate.";

pub(crate) fn figures_old() -> bool {
    OLD_FIGURES.with(|o| o.get())
}

pub fn set_old_figures(on: bool) {
    OLD_FIGURES.with(|o| o.set(on));
}

/// The one question before figures of an earlier version leave the editor. `true`: go on.
pub fn old_figures_ok() -> bool {
    if !OLD_FIGURES.with(|o| o.get()) {
        return true;
    }
    #[cfg(test)]
    return GO_ON.with(|g| g.get());
    #[cfg(not(test))]
    {
        // nobody to ask without a window
        if scripted().is_some() || crate::shot_press::native_blocked() {
            return true;
        }
        let body = format!("{} {}?", crate::tr("requant.old.warn", &[]), crate::tr("requant.continue", &[]));
        confirm_yes_no(crate::tr("requant.old.title", &[]), body)
    }
}

/// [`old_figures_ok`] for a file of these endings: only those that carry quantities ask.
pub(crate) fn may_leave(exts: &[String]) -> bool {
    const CARRY: [&str; 22] = [
        "ifc", "ifczip", "xlsx", "csv", "tsv", "pdf", "svg", "dxf", "dwg", "obj", "gltf", "glb", "stl", "xml",
        "idf", "html", "zip", "docx", "odt", "step", "stp", "3mf",
    ];
    !exts.iter().any(|e| CARRY.iter().any(|c| e.eq_ignore_ascii_case(c))) || old_figures_ok()
}

/// Test seam: from now on this thread's pickers answer from `paths` (in order) instead of a
/// native dialog. An empty list makes every picker cancel without touching the OS.
pub fn script_picks(paths: Vec<PathBuf>) {
    SCRIPT.with(|s| *s.borrow_mut() = Some(paths.into()));
}

/// Ends the scripted mode of this thread.
pub fn clear_script() {
    SCRIPT.with(|s| *s.borrow_mut() = None);
}

/// `Some(answer)` while scripted; `None` means "ask the OS".
fn scripted() -> Option<Option<PathBuf>> {
    SCRIPT.with(|s| s.borrow_mut().as_mut().map(|q| q.pop_front()))
}

/// Tests: stands in for the OS dialog (blocks like one); every native picker asks it first.
#[cfg(test)]
type FakeOs = std::sync::Arc<dyn Fn() -> Option<Vec<PathBuf>> + Send + Sync>;
#[cfg(test)]
static FAKE_OS: std::sync::Mutex<Option<FakeOs>> = std::sync::Mutex::new(None);

#[cfg(test)]
fn fake_os() -> Option<Option<Vec<PathBuf>>> {
    let f = FAKE_OS.lock().ok()?.clone()?;
    Some(f())
}

#[cfg(not(test))]
fn fake_os() -> Option<Option<Vec<PathBuf>>> {
    None
}

#[cfg(test)]
thread_local! {
    /// Tests: this thread asks `FAKE_OS` even while another test of the same binary holds the
    /// global screenshot flag (it is set and never cleared by many UI tests).
    static FAKE_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// The browser was asked for a system dialog since the last frame.
    static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// No system dialog in a page: remembered so the next frame says so.
fn refuse_in_browser() {
    if crate::web_files::in_browser() {
        REFUSED.with(|r| r.set(true));
        wake();
    }
}

/// Tests that play the page: a dialog it does not have was asked for since the last call.
#[cfg(test)]
pub(crate) fn refused() -> bool {
    REFUSED.with(|r| r.take())
}

/// Asks for the next frame, from outside the frame loop.
pub fn wake() {
    if let Some(c) = WAKE.lock().ok().and_then(|w| w.clone()) {
        c.request_repaint();
    }
}

/// `f` gets the app in the next frame of this thread's window.
pub fn later_on_ui(f: impl FnOnce(&mut crate::shell::EditorApp) + Send + 'static) {
    if let Ok(mut q) = INBOX.lock() {
        q.push((std::thread::current().id(), Box::new(f)));
    }
    wake();
}

/// The screenshot gate for a new dialog (`shot_press::native_blocked`, with the test seam).
pub fn native_blocked() -> bool {
    #[cfg(test)]
    if FAKE_HERE.with(|c| c.get()) {
        return false;
    }
    crate::shot_press::native_blocked()
}

/// Tests: what a save window was asked to suggest.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub name: String,
    pub dir: Option<PathBuf>,
    pub types: Vec<String>,
}

#[cfg(test)]
thread_local! {
    static ASKED: std::cell::RefCell<Vec<Asked>> = const { std::cell::RefCell::new(vec![]) };
}

/// Tests: the save windows of this thread since the last call.
#[cfg(test)]
pub fn take_asked() -> Vec<Asked> {
    ASKED.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

#[cfg(test)]
thread_local! {
    /// Tests: the answer to "replace the file?" on this thread, and the files asked about.
    static REPLACE: std::cell::RefCell<(bool, Vec<PathBuf>)> = const { std::cell::RefCell::new((false, vec![])) };
}

/// The question before a file is replaced, in the current language; `{file}` stays for the name.
fn replace_question() -> String {
    crate::tr("file_pick.replace", &[("file", "{file}")])
}

#[cfg(not(test))]
fn confirm_replace(file: &Path, question: &str) -> bool {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    confirm_yes_no(name.clone(), question.replace("{file}", &name))
}

#[cfg(test)]
fn confirm_replace(file: &Path, _question: &str) -> bool {
    REPLACE.with(|r| {
        let mut r = r.borrow_mut();
        r.1.push(file.to_path_buf());
        r.0
    })
}

/// The file a save writes: a name with none of the dialog's types gets the first one. The dialog
/// asked about the name as typed, so a different final name that exists is asked about here.
fn final_path(picked: PathBuf, exts: &[String], question: &str) -> Option<PathBuf> {
    let Some(first) = exts.first() else { return Some(picked) };
    let name = picked.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if exts.iter().any(|e| e == "*" || name.ends_with(&format!(".{}", e.to_ascii_lowercase()))) {
        return Some(picked);
    }
    let mut out = picked.into_os_string();
    out.push(".");
    out.push(first);
    let out = PathBuf::from(out);
    (!out.exists() || true || confirm_replace(&out, question)).then_some(out)
}

/// Native file dialog builder with a screenshot-mode gate.
pub struct Dlg {
    inner: FileDialog,
    blocked: bool,
    /// The page's own dialog takes these: the types of every filter, and the suggested name.
    exts: Vec<String>,
    name: String,
    #[cfg(test)]
    asked: Asked,
}

impl Dlg {
    pub fn new() -> Self {
        Self::with_blocked(native_blocked())
    }

    /// Explicit gate, for tests that must not flip the global screenshot flag.
    pub fn with_blocked(blocked: bool) -> Self {
        Self {
            inner: FileDialog::new(),
            blocked: blocked || cfg!(not(feature = "desktop")) || crate::web_files::in_browser(),
            exts: Vec::new(),
            name: String::new(),
            #[cfg(test)]
            asked: Asked::default(),
        }
    }

    pub fn add_filter(mut self, name: impl Into<String>, exts: &[impl ToString]) -> Self {
        #[cfg(test)]
        self.asked.types.extend(exts.iter().map(ToString::to_string));
        for e in exts.iter().map(ToString::to_string) {
            if !self.exts.contains(&e) {
                self.exts.push(e);
            }
        }
        self.inner = self.inner.add_filter(name, exts);
        self
    }

    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.inner = self.inner.set_title(title);
        self
    }

    pub fn set_directory<P: AsRef<Path>>(mut self, dir: P) -> Self {
        #[cfg(test)]
        {
            self.asked.dir = Some(dir.as_ref().to_path_buf());
        }
        self.inner = self.inner.set_directory(dir);
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        let name: String = name.into();
        #[cfg(test)]
        {
            self.asked.name.clone_from(&name);
        }
        self.name.clone_from(&name);
        self.inner = self.inner.set_file_name(name);
        self
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        if let Some(p) = scripted() {
            return p;
        }
        refuse_in_browser();
        let Self { inner, blocked, .. } = self;
        crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.pick_file(),
        })
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        if scripted().is_some() {
            return None;
        }
        refuse_in_browser();
        let Self { inner, blocked, .. } = self;
        crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r,
            None => inner.pick_files(),
        })
    }

    pub fn save_file(self) -> Option<PathBuf> {
        #[cfg(test)]
        ASKED.with(|a| a.borrow_mut().push(self.asked.clone()));
        if scripted().is_some() {
            return None;
        }
        if crate::web_files::in_browser() {
            return Some(crate::web_io::download_path(&self.name, &self.exts));
        }
        if !may_leave(&self.exts) {
            return None;
        }
        let Self { inner, blocked, exts, .. } = self;
        let picked = crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.save_file(),
        });
        picked.and_then(|p| final_path(p, &exts, &replace_question()))
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        if scripted().is_some() {
            return None;
        }
        refuse_in_browser();
        let Self { inner, blocked, .. } = self;
        crate::shot_press::guarded(blocked, || inner.pick_folder())
    }
}

/// Work a closed dialog leaves for the next frame: the app applies it as a command.
type Done = Box<dyn FnOnce(&mut crate::shell::EditorApp) + Send>;

/// Each result waits for the thread that opened its dialog: another window loop (a test) must not apply it.
static INBOX: std::sync::Mutex<Vec<(std::thread::ThreadId, Done)>> = std::sync::Mutex::new(Vec::new());
static WAKE: std::sync::Mutex<Option<egui::Context>> = std::sync::Mutex::new(None);
/// One native dialog at a time: a second request while one is up is dropped.
static OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True while a dialog opened by a `*_then` call is up.
pub fn dialog_open() -> bool {
    OPEN.load(std::sync::atomic::Ordering::SeqCst)
}

/// Once per frame: remembers the context so a closing dialog can wake the UI, then applies
/// every finished dialog's result.
pub fn frame(app: &mut crate::shell::EditorApp, ctx: &egui::Context) {
    if let Ok(mut w) = WAKE.lock() {
        if w.is_none() {
            *w = Some(ctx.clone());
        }
    }
    #[cfg(target_arch = "wasm32")]
    crate::web_io::listen_drops();
    if crate::web_files::in_browser() {
        crate::web_io::deliver(app);
        let held = !SLOTS.with(|s| s.borrow().is_empty())
            || !app.drawing_form.files.is_empty()
            || app.xlsx_load.is_some()
            || crate::shell::tasks_ui::running(app);
        crate::web_io::let_go(held);
    }
    if REFUSED.with(|r| r.take()) {
        app.ed.status = Some(app.sh.cat.t(crate::web_files::DESKTOP));
    }
    let me = std::thread::current().id();
    let done: Vec<Done> = INBOX
        .lock()
        .map(|mut q| {
            let (mine, rest) = std::mem::take(&mut *q).into_iter().partition::<Vec<_>, _>(|(t, _)| *t == me);
            *q = rest;
            mine.into_iter().map(|(_, f)| f).collect()
        })
        .unwrap_or_default();
    for f in done {
        f(app);
    }
}

/// Runs `ask` on a worker thread so the frame loop keeps painting while the OS dialog is up;
/// `then` gets the answer on the UI thread in a later frame. A scripted or blocked picker
/// answers at once, without a thread.
fn later<T: Send + 'static>(
    app: &mut crate::shell::EditorApp,
    blocked: bool,
    scripted: Option<Option<T>>,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
    then: impl FnOnce(&mut crate::shell::EditorApp, Option<T>) + Send + 'static,
) {
    use std::sync::atomic::Ordering::SeqCst;
    if let Some(r) = scripted {
        return then(app, r);
    }
    refuse_in_browser();
    if blocked {
        return then(app, None);
    }
    if OPEN.swap(true, SeqCst) {
        return;
    }
    let ui = std::thread::current().id();
    let spawned = crate::jobs::spawn_guarded(
        "file-pick",
        move || {
            let r = ask();
            if let Ok(mut q) = INBOX.lock() {
                q.push((
                    ui,
                    Box::new(move |app| {
                        OPEN.store(false, SeqCst);
                        then(app, r)
                    }),
                ));
            }
            if let Ok(w) = WAKE.lock() {
                if let Some(c) = w.as_ref() {
                    c.request_repaint();
                }
            }
        },
        |_| OPEN.store(false, SeqCst),
    );
    if spawned.is_err() {
        OPEN.store(false, SeqCst);
    }
}

thread_local! {
    /// The page's answers to [`Dlg::pick_file_for`], each until its slot asks again.
    static SLOTS: std::cell::RefCell<Vec<(&'static str, Vec<PathBuf>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The page read the files asked for under `slot`: the code that asked runs again and gets them.
pub fn ready(slot: &'static str) -> bool {
    SLOTS.with(|s| s.borrow().iter().any(|x| x.0 == slot))
}

/// Files read for `slot`, as the page does it; a slot that is a command runs again.
pub(crate) fn answer(app: &mut crate::shell::EditorApp, slot: &'static str, files: Vec<PathBuf>) {
    SLOTS.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|x| x.0 != slot);
        s.push((slot, files));
    });
    if !slot.starts_with("ui:") {
        app.run(slot);
    }
    wake();
}

impl Dlg {
    /// `pick_file` for the desktop. A page cannot wait for its dialog: the first call opens it and
    /// answers `None`; once the file is read, `slot` runs again (a command id) or is [`ready`]
    /// (`ui:...`, asked every frame by its button), and that call gets the file.
    pub fn pick_file_for(self, slot: &'static str) -> Option<PathBuf> {
        if crate::web_files::in_browser() {
            return self.page_files(slot, false).and_then(|v| v.into_iter().next());
        }
        self.pick_file()
    }

    pub fn pick_files_for(self, slot: &'static str) -> Option<Vec<PathBuf>> {
        if crate::web_files::in_browser() {
            return self.page_files(slot, true);
        }
        self.pick_files()
    }

    fn page_files(self, slot: &'static str, many: bool) -> Option<Vec<PathBuf>> {
        let got = SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            s.iter().position(|x| x.0 == slot).map(|i| s.remove(i).1)
        });
        if got.is_none() {
            let exts = self.exts;
            later_on_ui(move |app| {
                crate::web_io::choose(app, &exts, many, false, move |app, files| {
                    if let Some(files) = files {
                        answer(app, slot, files);
                    }
                });
            });
        }
        got
    }

    /// Like `pick_file`, but the frame is not blocked: `then` runs in a later frame (at once when
    /// scripted or blocked). `None` means cancelled.
    pub fn pick_file_then(
        self,
        app: &mut crate::shell::EditorApp,
        then: impl FnOnce(&mut crate::shell::EditorApp, Option<PathBuf>) + Send + 'static,
    ) {
        if crate::web_files::in_browser() {
            let first = |v: Vec<PathBuf>| v.into_iter().next();
            return crate::web_io::choose(app, &self.exts, false, false, move |a, v| then(a, v.and_then(first)));
        }
        let Self { inner, blocked, .. } = self;
        later(
            app,
            blocked,
            scripted(),
            move || match fake_os() {
                Some(r) => r.and_then(|v| v.into_iter().next()),
                None => inner.pick_file(),
            },
            then,
        )
    }

    /// In the page a model file among the answers is not read yet (`web_io::heavy`): the import
    /// worker reads it, or `web_io::read_then` does.
    pub fn pick_files_then(
        self,
        app: &mut crate::shell::EditorApp,
        then: impl FnOnce(&mut crate::shell::EditorApp, Option<Vec<PathBuf>>) + Send + 'static,
    ) {
        if crate::web_files::in_browser() {
            return crate::web_io::choose(app, &self.exts, true, true, then);
        }
        let Self { inner, blocked, .. } = self;
        let scripted = scripted().map(|_| None);
        later(
            app,
            blocked,
            scripted,
            move || match fake_os() {
                Some(r) => r,
                None => inner.pick_files(),
            },
            then,
        )
    }

    pub fn save_file_then(
        self,
        app: &mut crate::shell::EditorApp,
        then: impl FnOnce(&mut crate::shell::EditorApp, Option<PathBuf>) + Send + 'static,
    ) {
        if crate::web_files::in_browser() {
            let p = crate::web_io::download_path(&self.name, &self.exts);
            return then(app, Some(p));
        }
        if !may_leave(&self.exts) {
            return then(app, None);
        }
        let Self { inner, blocked, exts, .. } = self;
        let scripted = scripted().map(|_| None);
        let question = replace_question();
        later(
            app,
            blocked,
            scripted,
            move || {
                let picked = match fake_os() {
                    Some(r) => r.and_then(|v| v.into_iter().next()),
                    None => inner.save_file(),
                };
                picked.and_then(|p| final_path(p, &exts, &question))
            },
            then,
        )
    }
}

impl Default for Dlg {
    fn default() -> Self {
        Self::new()
    }
}

/// Yes/No question; `false` without a dialog in screenshot mode.
pub fn confirm_yes_no(title: impl Into<String>, text: impl Into<String>) -> bool {
    confirm_gated(crate::shot_press::native_blocked() || os_box_in_page(), title, text)
}

/// A desktop build that plays the page has no OS message box: the answer is No. The real page asks
/// with the browser's own question.
fn os_box_in_page() -> bool {
    cfg!(not(target_arch = "wasm32")) && crate::web_files::in_browser()
}

fn confirm_gated(blocked: bool, title: impl Into<String>, text: impl Into<String>) -> bool {
    if blocked {
        return false;
    }
    ask_os(title.into(), text.into())
}

#[cfg(feature = "desktop")]
fn ask_os(title: String, text: String) -> bool {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(target_arch = "wasm32")]
fn ask_os(title: String, text: String) -> bool {
    web_sys::window().and_then(|w| w.confirm_with_message(&format!("{title}\n\n{text}")).ok()).unwrap_or(false)
}

/// No OS message box without `desktop`: the answer is No.
#[cfg(all(not(feature = "desktop"), not(target_arch = "wasm32")))]
fn ask_os(_title: String, _text: String) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_helpers_return_none_without_os() {
        assert!(Dlg::with_blocked(true).add_filter("X", &["x"]).set_title("t").pick_file().is_none());
        assert!(Dlg::with_blocked(true).pick_files().is_none());
        assert!(Dlg::with_blocked(true).set_file_name("a.x").set_directory(".").save_file().is_none());
        assert!(Dlg::with_blocked(true).pick_folder().is_none());
        assert!(!confirm_gated(true, "t", "d"));
    }

    /// The screenshot flag is shared by the whole process, so the page needs a gate of its own.
    #[test]
    fn a_played_page_opens_no_os_message_box() {
        assert!(!os_box_in_page());
        crate::web_files::play(true);
        let gated = os_box_in_page();
        crate::web_files::play(false);
        assert!(gated);
    }

    /// While the OS dialog is up the frame returns at once; the answer is applied as a command
    /// in a later frame, on the UI thread.
    #[test]
    fn an_open_dialog_does_not_block_the_frame_and_its_answer_is_applied_later() {
        use std::sync::mpsc;
        let _one = DIALOG.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = egui::Context::default();
        let mut app = crate::shell::EditorApp::new(
            crate::editor::Editor::start_project().unwrap(),
            None,
            "test".into(),
        );
        let (release, gate) = mpsc::channel::<()>();
        let (got, seen) = mpsc::channel::<(std::thread::ThreadId, Option<PathBuf>)>();
        let ui = std::thread::current().id();
        let t0 = web_time::Instant::now();
        later(
            &mut app,
            false,
            None,
            move || {
                gate.recv().unwrap();
                Some(PathBuf::from("a.ddc"))
            },
            move |_, p| got.send((std::thread::current().id(), p)).unwrap(),
        );
        assert!(t0.elapsed() < std::time::Duration::from_millis(500), "the call waited for the dialog");
        assert!(dialog_open());
        // frames keep running while the dialog is up, and nothing is applied yet
        for _ in 0..3 {
            frame(&mut app, &ctx);
        }
        assert!(seen.try_recv().is_err());
        // a second request is dropped while one dialog is up
        later(&mut app, false, None, || Some(PathBuf::new()), |_, _| panic!("second dialog"));
        release.send(()).unwrap();
        let t = web_time::Instant::now();
        let (on, answer) = loop {
            frame(&mut app, &ctx);
            if let Ok(v) = seen.try_recv() {
                break v;
            }
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "answer never applied");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(on, ui, "applied off the UI thread");
        assert_eq!(answer, Some(PathBuf::from("a.ddc")));
        assert!(!dialog_open());
    }

    /// One native-dialog test at a time: the dialog slot and the fake are global.
    static DIALOG: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_name_that_gets_its_extension_after_the_dialog_never_replaces_a_file_unasked() {
        use std::sync::Arc;
        let _one = DIALOG.lock().unwrap_or_else(|e| e.into_inner());
        FAKE_HERE.with(|c| c.set(true));
        let dir = std::env::temp_dir().join(format!("ddc-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("model.step");
        std::fs::write(&old, b"old").unwrap();
        let picked = dir.join("model");
        *FAKE_OS.lock().unwrap() = Some(Arc::new(move || Some(vec![picked.clone()])));
        let save = || Dlg::new().add_filter("STEP", &["step", "stp"]).save_file();
        REPLACE.with(|r| *r.borrow_mut() = (false, vec![]));
        assert_eq!(save(), None, "the person said no");
        assert_eq!(REPLACE.with(|r| r.borrow().1.clone()), vec![old.clone()]);
        REPLACE.with(|r| *r.borrow_mut() = (true, vec![]));
        assert_eq!(save(), Some(old.clone()), "the person said yes");
        std::fs::remove_file(&old).unwrap();
        REPLACE.with(|r| *r.borrow_mut() = (false, vec![]));
        assert_eq!(save(), Some(old), "a new file needs no question");
        assert!(REPLACE.with(|r| r.borrow().1.is_empty()));
        *FAKE_OS.lock().unwrap() = None;
        FAKE_HERE.with(|c| c.set(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real Open and Import commands return before the OS dialog answers.
    #[test]
    fn the_open_and_import_commands_return_while_the_dialog_is_up() {
        use std::sync::{atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}, mpsc, Arc, Mutex};
        let _one = DIALOG.lock().unwrap_or_else(|e| e.into_inner());
        FAKE_HERE.with(|c| c.set(true));
        let ctx = egui::Context::default();
        for cmd in ["file.open", "file.import"] {
            let mut app = crate::shell::EditorApp::new(
                crate::editor::Editor::start_project().unwrap(),
                None,
                "test".into(),
            );
            let (release, gate) = mpsc::channel::<()>();
            let gate = Mutex::new(gate);
            let asked = Arc::new(AtomicUsize::new(0));
            let n = asked.clone();
            let closed = Arc::new(AtomicBool::new(false));
            let c = closed.clone();
            // a dialog that stays up until released (or 8 s, so a blocking caller finishes)
            *FAKE_OS.lock().unwrap() = Some(Arc::new(move || {
                n.fetch_add(1, SeqCst);
                let _ = gate.lock().unwrap().recv_timeout(std::time::Duration::from_secs(8));
                c.store(true, SeqCst);
                Some(vec![])
            }));
            assert!(app.run(cmd), "{cmd} is not a command");
            // the command is back while the dialog has not been answered
            assert!(!closed.load(SeqCst), "{cmd} returned only after the dialog closed");
            assert!(dialog_open(), "{cmd}: no dialog is up");
            frame(&mut app, &ctx);
            release.send(()).unwrap();
            let t = web_time::Instant::now();
            while dialog_open() {
                frame(&mut app, &ctx);
                assert!(t.elapsed() < std::time::Duration::from_secs(5), "{cmd}: the answer never came");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(asked.load(SeqCst), 1, "{cmd}");
            *FAKE_OS.lock().unwrap() = None;
        }
        FAKE_HERE.with(|c| c.set(false));
    }

    fn scan(dir: &Path, needle: &str, hits: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                scan(&p, needle, hits);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("file_pick.rs") {
                if std::fs::read_to_string(&p).is_ok_and(|s| s.contains(needle)) {
                    hits.push(p.display().to_string());
                }
            }
        }
    }

    #[test]
    fn no_direct_dialog_calls_outside_module() {
        let needle = concat!("rf", "d::");
        let mut hits = Vec::new();
        scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), needle, &mut hits);
        assert!(hits.is_empty(), "direct dialog calls: {hits:?}");
    }
}

#[cfg(test)]
mod old_figures_tests {
    use super::*;

    #[test]
    fn old_figures_leave_only_after_a_yes() {
        set_old_figures(true);
        GO_ON.with(|g| g.set(false));
        assert!(!may_leave(&["xlsx".into()]) && !may_leave(&["ifc".into()]));
        assert!(may_leave(&["ddc".into()]), "saving the project is never held up");
        GO_ON.with(|g| g.set(true));
        assert!(may_leave(&["xlsx".into()]));
        set_old_figures(false);
        GO_ON.with(|g| g.set(false));
        assert!(may_leave(&["xlsx".into()]));
        GO_ON.with(|g| g.set(true));
    }
}
