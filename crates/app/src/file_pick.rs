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

/// Native file dialog builder with a screenshot-mode gate.
pub struct Dlg {
    inner: FileDialog,
    blocked: bool,
}

impl Dlg {
    pub fn new() -> Self {
        Self::with_blocked(crate::shot_press::native_blocked())
    }

    /// Explicit gate, for tests that must not flip the global screenshot flag.
    pub fn with_blocked(blocked: bool) -> Self {
        Self { inner: FileDialog::new(), blocked: blocked || cfg!(not(feature = "desktop")) }
    }

    pub fn add_filter(mut self, name: impl Into<String>, exts: &[impl ToString]) -> Self {
        self.inner = self.inner.add_filter(name, exts);
        self
    }

    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.inner = self.inner.set_title(title);
        self
    }

    pub fn set_directory<P: AsRef<Path>>(mut self, dir: P) -> Self {
        self.inner = self.inner.set_directory(dir);
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.inner = self.inner.set_file_name(name);
        self
    }

    /// Blocking pickers: only for flows in which no frame can run (a lost graphics device).
    pub fn pick_file_sync(self) -> Option<PathBuf> {
        if let Some(p) = scripted() {
            return p;
        }
        let Self { inner, blocked } = self;
        crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.pick_file(),
        })
    }

    pub fn pick_files_sync(self) -> Option<Vec<PathBuf>> {
        if scripted().is_some() {
            return None;
        }
        let Self { inner, blocked } = self;
        crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r,
            None => inner.pick_files(),
        })
    }

    pub fn save_file_sync(self) -> Option<PathBuf> {
        if scripted().is_some() {
            return None;
        }
        let Self { inner, blocked } = self;
        crate::shot_press::guarded(blocked, || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.save_file(),
        })
    }

    pub fn pick_folder_sync(self) -> Option<PathBuf> {
        if scripted().is_some() {
            return None;
        }
        let Self { inner, blocked } = self;
        crate::shot_press::guarded(blocked, || inner.pick_folder())
    }
}

/// Work a closed dialog leaves for the next frame: the app applies it as a command.
type Done = Box<dyn FnOnce(&mut crate::shell::EditorApp) + Send>;

static INBOX: std::sync::Mutex<Vec<Done>> = std::sync::Mutex::new(Vec::new());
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
    let done = INBOX.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    for f in done {
        f(app);
    }
}

/// Runs `ask` on a worker thread so the frame loop keeps painting while the OS dialog is up;
/// `then` gets the answer on the UI thread in a later frame. A scripted or blocked picker
/// answers at once, without a thread.
fn later<T: Send + 'static>(
    app: Option<&mut crate::shell::EditorApp>,
    blocked: bool,
    scripted: Option<Option<T>>,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
    then: impl FnOnce(&mut crate::shell::EditorApp, Option<T>) + Send + 'static,
) {
    use std::sync::atomic::Ordering::SeqCst;
    // without an app at hand a scripted or blocked answer is applied by the next `frame`
    if let Some(r) = scripted.or(blocked.then_some(None)) {
        match app {
            Some(app) => then(app, r),
            None => {
                if let Ok(mut q) = INBOX.lock() {
                    q.push(Box::new(move |app| then(app, r)));
                }
            }
        }
        return;
    }
    if OPEN.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let r = ask();
        if let Ok(mut q) = INBOX.lock() {
            q.push(Box::new(move |app| {
                OPEN.store(false, SeqCst);
                then(app, r)
            }));
        }
        if let Ok(w) = WAKE.lock() {
            if let Some(c) = w.as_ref() {
                c.request_repaint();
            }
        }
    });
}

type App = crate::shell::EditorApp;

impl Dlg {
    /// Like `pick_file`, but the frame is not blocked: `then` runs in a later frame (at once when
    /// scripted or blocked). `None` means cancelled.
    pub fn pick_file_then(self, app: &mut App, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.file(Some(app), then)
    }

    /// For code without the app at hand: `then` always runs in the next `frame`.
    pub fn pick_file_queued(self, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.file(None, then)
    }

    pub fn pick_files_then(self, app: &mut App, then: impl FnOnce(&mut App, Option<Vec<PathBuf>>) + Send + 'static) {
        self.files(Some(app), then)
    }

    pub fn pick_files_queued(self, then: impl FnOnce(&mut App, Option<Vec<PathBuf>>) + Send + 'static) {
        self.files(None, then)
    }

    pub fn save_file_then(self, app: &mut App, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.save(Some(app), then)
    }

    pub fn save_file_queued(self, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.save(None, then)
    }

    pub fn pick_folder_then(self, app: &mut App, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.folder(Some(app), then)
    }

    pub fn pick_folder_queued(self, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        self.folder(None, then)
    }

    fn file(self, app: Option<&mut App>, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        let Self { inner, blocked } = self;
        let ask = move || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.pick_file(),
        };
        later(app, blocked, scripted(), ask, then)
    }

    fn files(self, app: Option<&mut App>, then: impl FnOnce(&mut App, Option<Vec<PathBuf>>) + Send + 'static) {
        let Self { inner, blocked } = self;
        let ask = move || match fake_os() {
            Some(r) => r,
            None => inner.pick_files(),
        };
        later(app, blocked, scripted().map(|_| None), ask, then)
    }

    fn save(self, app: Option<&mut App>, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        let Self { inner, blocked } = self;
        let ask = move || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.save_file(),
        };
        later(app, blocked, scripted().map(|_| None), ask, then)
    }

    fn folder(self, app: Option<&mut App>, then: impl FnOnce(&mut App, Option<PathBuf>) + Send + 'static) {
        let Self { inner, blocked } = self;
        let ask = move || match fake_os() {
            Some(r) => r.and_then(|v| v.into_iter().next()),
            None => inner.pick_folder(),
        };
        later(app, blocked, scripted().map(|_| None), ask, then)
    }
}

impl Default for Dlg {
    fn default() -> Self {
        Self::new()
    }
}

/// Yes/No question; `false` without a dialog in screenshot mode.
pub fn confirm_yes_no(title: impl Into<String>, text: impl Into<String>) -> bool {
    confirm_gated(crate::shot_press::native_blocked(), title, text)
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

/// No OS message box without `desktop`: the answer is No.
#[cfg(not(feature = "desktop"))]
fn ask_os(_title: String, _text: String) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_helpers_return_none_without_os() {
        assert!(Dlg::with_blocked(true).add_filter("X", &["x"]).set_title("t").pick_file_sync().is_none());
        assert!(Dlg::with_blocked(true).pick_files_sync().is_none());
        assert!(Dlg::with_blocked(true).set_file_name("a.x").set_directory(".").save_file_sync().is_none());
        assert!(Dlg::with_blocked(true).pick_folder_sync().is_none());
        assert!(!confirm_gated(true, "t", "d"));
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
        let t0 = std::time::Instant::now();
        later(
            Some(&mut app),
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
        later(Some(&mut app), false, None, || Some(PathBuf::new()), |_, _| panic!("second dialog"));
        release.send(()).unwrap();
        let t = std::time::Instant::now();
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

    /// The real Open and Import commands return before the OS dialog answers.
    #[test]
    fn the_open_and_import_commands_return_while_the_dialog_is_up() {
        use std::sync::{atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}, mpsc, Arc, Mutex};
        let _one = DIALOG.lock().unwrap_or_else(|e| e.into_inner());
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
            let t = std::time::Instant::now();
            while dialog_open() {
                frame(&mut app, &ctx);
                assert!(t.elapsed() < std::time::Duration::from_secs(5), "{cmd}: the answer never came");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(asked.load(SeqCst), 1, "{cmd}");
            *FAKE_OS.lock().unwrap() = None;
        }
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

    fn lines_with(dir: &Path, needles: &[&str], hits: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                lines_with(&p, needles, hits);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("file_pick.rs") {
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                for (i, l) in text.lines().enumerate() {
                    let code = l.trim_start();
                    if !code.starts_with("//") && needles.iter().any(|n| l.contains(n)) {
                        hits.push(format!("{}:{}", p.display(), i + 1));
                    }
                }
            }
        }
    }

    /// UI code never waits for a native file dialog: it asks with `*_then` / `*_queued` and
    /// gets the answer in a later frame.
    #[test]
    fn no_synchronous_file_dialog_is_left_in_ui_code() {
        let mut hits = Vec::new();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        lines_with(&dir, &[".pick_file()", ".pick_files()", ".save_file()", ".pick_folder()"], &mut hits);
        assert!(hits.is_empty(), "synchronous file dialogs: {hits:#?}");
    }

    /// The blocking pickers exist for the device-loss path only: no frame can run there.
    #[test]
    fn blocking_pickers_are_only_for_the_device_loss_path() {
        let mut hits = Vec::new();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        lines_with(&dir, &["_file_sync(", "_files_sync(", "_folder_sync("], &mut hits);
        let known = ["gfx_guard.rs", "project_ui.rs"];
        let stray: Vec<_> = hits.iter().filter(|h| !known.iter().any(|k| h.contains(k))).collect();
        assert!(stray.is_empty(), "blocking file dialogs: {stray:?}");
    }

    /// The Yes/No message box is not a file dialog and its answer decides the step in progress,
    /// so these callers (and only these) wait for it.
    #[test]
    fn only_known_callers_wait_for_the_yes_no_box() {
        let mut hits = Vec::new();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        lines_with(&dir, &["confirm_yes_no("], &mut hits);
        let known = ["issues_ui.rs", "project_ui.rs"];
        let stray: Vec<_> = hits.iter().filter(|h| !known.iter().any(|k| h.contains(k))).collect();
        assert!(stray.is_empty(), "new blocking Yes/No boxes: {stray:?}");
    }

    #[test]
    fn no_direct_dialog_calls_outside_module() {
        let needle = concat!("rf", "d::");
        let mut hits = Vec::new();
        scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), needle, &mut hits);
        assert!(hits.is_empty(), "direct dialog calls: {hits:?}");
    }
}
