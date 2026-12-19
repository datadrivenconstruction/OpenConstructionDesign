// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Autosave of a page without a host: copies of the unsaved project in this browser's own storage,
//! offered back after a reload or a crash. Nothing leaves the computer. A hosted page keeps its
//! drafts by itself (tools/web/entry.js), the desktop has `shell/recover_win.rs`.

use std::time::Duration;

use ddc_ui::i18n::Catalog;
use web_time::Instant;

use crate::shell::EditorApp;
use crate::ui_kit as kit;

#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub mod idb;

/// Time between two copies while edits go on, and the quiet time before one is taken: taking the
/// bytes holds the page for a moment, which must not fall into a drag or a series of clicks.
pub const EVERY: Duration = Duration::from_secs(20);
pub const QUIET: Duration = Duration::from_millis(1500);
/// Edits that never pause are copied at least this often.
pub const LONGEST: Duration = Duration::from_secs(60);
/// Complete copies of one page's work that stay.
pub const GENERATIONS: usize = 2;
/// Copies nobody asked for go after this long.
pub const MAX_AGE_MS: f64 = 30.0 * 24.0 * 3600.0 * 1000.0;

/// One complete copy. `session` names the page that wrote it, `at` is its time (ms since 1970).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Head {
    pub v: u32,
    pub session: String,
    pub at: f64,
    pub parts: u32,
    pub bytes: u64,
    /// Local time as the person reads it.
    pub when: String,
    pub name: Option<String>,
}

pub const VERSION: u32 = 1;

impl Head {
    /// Key of this copy; its parts are `<key>/<n>`.
    pub fn key(&self) -> String {
        format!("{}/{:015.0}", self.session, self.at)
    }
}

/// What the keys of the copies of `h`'s page start with.
fn own(h: &Head) -> String {
    format!("{}/", h.session)
}

/// Why no copy could be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Full,
    Refused,
}

/// What the storage answered.
pub enum Event {
    /// Copies of pages that are gone, newest first; may come a second time.
    Found(Vec<Head>),
    /// The copy of revision `.0` is complete, or why not.
    Kept(u64, Result<String, Why>),
    /// The copy that was asked for; `None`: it cannot be read.
    Opened(Option<Vec<u8>>),
}

/// The storage, as the editor uses it: every call returns at once, answers come as [`Event`]s.
pub trait Store {
    fn find(&self);
    /// Writes a copy and drops this page's copies beyond [`GENERATIONS`].
    fn keep(&self, rev: u64, name: Option<String>, bytes: &[u8]);
    fn open(&self, h: &Head);
    /// Drops the copies whose key starts with `prefix`; `None`: this page's own. Copies another open
    /// page may still count on stay and are only not offered again.
    fn forget(&self, prefix: Option<&str>);
    fn events(&self) -> Vec<Event>;
}

/// The last-copy state of one page.
pub struct Keep {
    store: Box<dyn Store>,
    started: bool,
    /// The page has put in its own first model, and the person chose the kept work.
    loaded: bool,
    resumed: bool,
    /// Asked the storage for earlier work; no copy is written before the answer.
    ready: bool,
    offers: Vec<Head>,
    opening: bool,
    /// The session whose copy was opened: it goes once this page has its own.
    opened: Option<String>,
    /// The revision being written.
    writing: Option<u64>,
    /// The revision of the last complete copy and its time.
    kept: Option<(u64, String)>,
    trouble: Option<Why>,
    /// The revision of the last attempt: one that failed is repeated only after another edit.
    tried: Option<u64>,
    seen: u64,
    edited_at: Instant,
    last_at: Option<Instant>,
    first_unkept: Option<Instant>,
}

impl Keep {
    pub fn new(store: Box<dyn Store>) -> Self {
        store.find();
        Keep {
            store,
            started: false,
            loaded: false,
            resumed: false,
            ready: false,
            offers: vec![],
            opening: false,
            opened: None,
            writing: None,
            kept: None,
            trouble: None,
            tried: None,
            seen: 0,
            edited_at: Instant::now(),
            last_at: None,
            first_unkept: None,
        }
    }

    /// The last copy holds everything up to revision `rev`.
    pub fn holds(&self, rev: u64) -> bool {
        self.kept.as_ref().is_some_and(|k| k.0 == rev)
    }

    /// The page brings a model. Its first one may arrive after the person opened the kept work
    /// (a slow download): that one stays out.
    pub fn admits_load(&mut self) -> bool {
        std::mem::replace(&mut self.loaded, true) || !self.resumed
    }

    /// There is a copy a reload would offer.
    pub fn any(&self) -> bool {
        self.kept.is_some()
    }

    /// Text key and time for the status bar; the flag marks trouble.
    pub fn label(&self) -> (&'static str, Option<&str>, bool) {
        match (&self.trouble, &self.writing, &self.kept) {
            (Some(_), _, _) => ("autosave.failed", None, true),
            (None, Some(_), _) => ("autosave.saving", None, false),
            (None, None, Some(k)) => ("autosave.saved_at", Some(&k.1), false),
            (None, None, None) => ("autosave.idle", None, false),
        }
    }

    /// Time until a copy is due; `None`: nothing to copy now.
    fn wait(&self, rev: u64, now: Instant) -> Option<Duration> {
        if !self.ready || !self.offers.is_empty() || self.writing.is_some() || self.tried == Some(rev) {
            return None;
        }
        let left = |from: Instant, d: Duration| d.saturating_sub(now.saturating_duration_since(from));
        let quiet = left(self.edited_at, QUIET).max(self.last_at.map_or(Duration::ZERO, |t| left(t, EVERY)));
        Some(self.first_unkept.map_or(quiet, |t| quiet.min(left(t, LONGEST))))
    }
}

/// Every frame of a page that keeps its work itself.
pub fn tick(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut k) = a.web_keep.take() else { return };
    if !std::mem::replace(&mut k.started, true) {
        // the empty project or the example a page starts with is nobody's work yet
        let m = a.ed.save_mark();
        a.ed.draft_saved(m);
    }
    answers(a, &mut k);
    offer(a, &mut k, ctx);
    let rev = a.ed.revision;
    if !a.ed.is_dirty() {
        // the work is in a file now, or undone: no copy is needed
        if k.kept.take().is_some() {
            k.store.forget(None);
        }
        if let Some(old) = k.opened.take() {
            k.store.forget(Some(&old));
        }
        (k.seen, k.first_unkept, k.tried, k.trouble) = (rev, None, None, None);
    } else {
        let now = Instant::now();
        if k.seen != rev {
            (k.seen, k.edited_at) = (rev, now);
            k.first_unkept.get_or_insert(now);
        }
        let held = ctx.input(|i| i.pointer.any_down()) || ctx.dragged_id().is_some();
        match k.wait(rev, now) {
            Some(d) if d.is_zero() && !held => {
                write(a, &mut k);
                ctx.request_repaint_after(EVERY);
            }
            Some(d) => ctx.request_repaint_after(d.max(Duration::from_millis(250))),
            None => {}
        }
    }
    a.web_keep = Some(k);
}

/// The page is being hidden or left: what is not copied yet goes now, without the quiet time.
pub fn now(a: &mut EditorApp) {
    let Some(mut k) = a.web_keep.take() else { return };
    if k.wait(a.ed.revision, Instant::now()).is_some() && a.ed.is_dirty() {
        write(a, &mut k);
    }
    a.web_keep = Some(k);
}

fn write(a: &mut EditorApp, k: &mut Keep) {
    if a.ed.model.query_only() || crate::ai::apply_job::away() {
        return;
    }
    (k.last_at, k.first_unkept) = (Some(Instant::now()), None);
    // the copy carries the placed drawings; without them it is still most of the work
    if let Err(e) = crate::drawing::store::persist(a) {
        a.ed.status = Some(e);
    }
    let (rev, name) = (a.ed.revision, a.ed.project_name());
    k.tried = Some(rev);
    let done = a.ed.model.with_file_bytes(|b| k.store.keep(rev, name, b));
    match done {
        Ok(()) => k.writing = Some(rev),
        // a write is open: the same state is tried again after the usual time
        Err(_) => k.tried = None,
    }
}

fn answers(a: &mut EditorApp, k: &mut Keep) {
    for e in k.store.events() {
        match e {
            Event::Found(v) if !k.ready => (k.ready, k.offers) = (true, v),
            // found late: not over work that has begun here, the next page offers it
            Event::Found(v) => {
                if !a.ed.is_dirty() && k.offers.is_empty() && !k.opening {
                    k.offers = v;
                }
            }
            Event::Kept(rev, r) => {
                k.writing = None;
                match r {
                    Ok(when) => {
                        (k.kept, k.trouble) = (Some((rev, when)), None);
                        if let Some(old) = k.opened.take() {
                            k.store.forget(Some(&old));
                        }
                    }
                    Err(why) => {
                        // said once; the status bar keeps showing it
                        if k.trouble.replace(why) != Some(why) {
                            let key = if why == Why::Full { "web_keep.full" } else { "web_keep.refused" };
                            let text = a.sh.cat.t(key);
                            a.sh.toasts.push(ddc_ui::notify::Level::Warning, text, None);
                        }
                    }
                }
            }
            Event::Opened(_) if k.offers.is_empty() => k.opening = false,
            Event::Opened(bytes) => {
                k.opening = false;
                let came = bytes.is_some();
                let m = bytes.and_then(|b| ddc_model::Model::from_bytes(&b).ok());
                let shown = m.is_some_and(|m| a.ed.replace_model(m).is_ok());
                if shown {
                    crate::project_ui::after_swap(a);
                    a.ed.mark_unsaved();
                    k.opened = Some(own(&k.offers[0]));
                    k.offers.clear();
                } else {
                    // the copy before it may be whole; one the storage did not give now stays there
                    let bad = k.offers.remove(0);
                    if came {
                        k.store.forget(Some(&bad.key()));
                    }
                    let text = a.sh.cat.t("web_keep.damaged");
                    a.sh.toasts.push(ddc_ui::notify::Level::Error, text, None);
                }
            }
        }
    }
}

/// "Your work of 14:32 is here": Open or Discard; nothing is written before the answer.
fn offer(a: &mut EditorApp, k: &mut Keep, ctx: &egui::Context) {
    let Some(h) = k.offers.first().cloned() else { return };
    // a view-only page could not go on with it
    if k.opening || a.ed.model.query_only() {
        return;
    }
    match ask(&a.sh.cat, &h, ctx) {
        Some(true) => {
            (k.opening, k.resumed) = (true, true);
            k.store.open(&h);
        }
        Some(false) => {
            k.store.forget(Some(&own(&h)));
            k.offers.retain(|o| o.session != h.session);
        }
        None => {}
    }
}

/// The question itself: `true` opens the copy `h`, `false` discards it.
pub(crate) fn ask(c: &Catalog, h: &Head, ctx: &egui::Context) -> Option<bool> {
    let (mut open, mut discard) = (false, false);
    // Esc and a click beside it decide nothing: one of them would throw the work away
    kit::modal_dialog("web_keep", ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        kit::modal_title(ui, c.t("web_keep.title"));
        ui.label(c.tf("web_keep.body", &[("time", &h.when)]));
        if let Some(n) = &h.name {
            ui.label(egui::RichText::new(n).strong());
        }
        kit::dialog_footer(ui, |ui| {
            open = kit::primary_action(ui, c.t("web_keep.open"), None);
            discard = kit::confirm_danger_button(ui, c.t("web_keep.discard"), true).clicked();
        });
    });
    (open || discard).then_some(open)
}

#[cfg(test)]
pub(crate) fn sample() -> Head {
    Head { v: VERSION, session: "old".into(), at: 1.0, parts: 1, bytes: 1, when: "14:32".into(), name: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::v2;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Log {
        kept: Vec<(u64, Vec<u8>)>,
        forgot: Vec<Option<String>>,
        opened: Vec<String>,
        events: Vec<Event>,
    }

    struct Fake(Rc<RefCell<Log>>);

    impl Store for Fake {
        fn find(&self) {}
        fn keep(&self, rev: u64, _: Option<String>, bytes: &[u8]) {
            self.0.borrow_mut().kept.push((rev, bytes.to_vec()));
        }
        fn open(&self, h: &Head) {
            self.0.borrow_mut().opened.push(h.key());
        }
        fn forget(&self, p: Option<&str>) {
            self.0.borrow_mut().forgot.push(p.map(str::to_owned));
        }
        fn events(&self) -> Vec<Event> {
            std::mem::take(&mut self.0.borrow_mut().events)
        }
    }

    fn app(found: Vec<Head>) -> (EditorApp, Rc<RefCell<Log>>) {
        let ed = crate::editor::Editor::start_project().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        let log = Rc::new(RefCell::new(Log::default()));
        a.web_keep = Some(Keep::new(Box::new(Fake(log.clone()))));
        log.borrow_mut().events.push(Event::Found(found));
        (a, log)
    }

    fn wall(a: &mut EditorApp, y: f64) {
        a.ed.commit_walls(vec![(v2(0.0, y), v2(5.0, y))]);
    }

    fn frame(a: &mut EditorApp, keys: Vec<egui::Event>) {
        let ctx = a_ctx();
        let input = egui::RawInput { events: keys, ..Default::default() };
        let _ = ctx.run(input, |c| tick(a, c));
    }

    thread_local!(static CTX: egui::Context = {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        ctx
    });
    fn a_ctx() -> egui::Context {
        CTX.with(Clone::clone)
    }

    /// As if the last edit and the last copy were `d` ago.
    fn ago(a: &mut EditorApp, d: Duration) {
        let k = a.web_keep.as_mut().unwrap();
        let back = |t: Instant| t.checked_sub(d).unwrap();
        k.edited_at = back(k.edited_at);
        k.last_at = k.last_at.map(back);
        k.first_unkept = k.first_unkept.map(back);
    }

    fn answer(log: &Rc<RefCell<Log>>, r: Result<String, Why>) {
        let rev = log.borrow().kept.last().unwrap().0;
        log.borrow_mut().events.push(Event::Kept(rev, r));
    }

    fn head(session: &str, at: f64) -> Head {
        Head { session: session.into(), at, ..sample() }
    }

    #[test]
    fn a_copy_waits_for_a_quiet_moment_and_goes_once_per_state() {
        let (mut a, log) = app(vec![]);
        ago(&mut a, LONGEST);
        frame(&mut a, vec![]);
        assert!(log.borrow().kept.is_empty(), "nothing was edited");
        wall(&mut a, 0.0);
        frame(&mut a, vec![]);
        assert!(log.borrow().kept.is_empty(), "the edit is a moment old");
        ago(&mut a, QUIET);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().kept.len(), 1);
        let m = ddc_model::Model::from_bytes(&log.borrow().kept[0].1).unwrap();
        let walls = crate::headless_file::counts(&m).into_iter().find(|c| c.0.to_string() == "wall").map(|c| c.1 as usize);
        assert_eq!(walls, Some(1), "the copy holds the wall");
        assert_eq!(a.autosave_label().0, a.sh.cat.t("autosave.saving"));
        answer(&log, Ok("14:32".into()));
        ago(&mut a, LONGEST);
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().holds(a.ed.revision));
        assert!(a.autosave_label().0.contains("14:32"));
        ago(&mut a, LONGEST);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().kept.len(), 1, "the same state is not written again");
        wall(&mut a, 1.0);
        ago(&mut a, QUIET);
        frame(&mut a, vec![]);
        ago(&mut a, EVERY);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().kept.len(), 2);
    }

    #[test]
    fn a_page_put_away_is_copied_without_the_wait() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        now(&mut a);
        assert!(log.borrow().kept.is_empty(), "nothing to copy");
        wall(&mut a, 0.0);
        now(&mut a);
        now(&mut a);
        assert_eq!(log.borrow().kept.len(), 1);
    }

    #[test]
    fn a_storage_that_takes_nothing_is_said_once_and_not_tried_every_frame() {
        for (why, key) in [(Why::Full, "web_keep.full"), (Why::Refused, "web_keep.refused")] {
            let (mut a, log) = app(vec![]);
            frame(&mut a, vec![]);
            let want = a.sh.cat.t(key);
            for n in 1..=2 {
                wall(&mut a, f64::from(n));
                now(&mut a);
                assert_eq!(log.borrow().kept.len(), n as usize, "another edit tries again");
                answer(&log, Err(why));
                for _ in 0..3 {
                    frame(&mut a, vec![]);
                    ago(&mut a, LONGEST);
                }
                assert_eq!(log.borrow().kept.len(), n as usize, "the same state does not");
            }
            assert_eq!(a.sh.toasts.live.iter().filter(|t| t.text == want).count(), 1);
            assert_eq!(a.autosave_label(), (a.sh.cat.t("autosave.failed"), true));
            assert!(!a.web_keep.as_ref().unwrap().holds(a.ed.revision), "leaving still asks");
        }
    }

    #[test]
    fn work_in_a_file_needs_no_copy() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        assert!(log.borrow().forgot.is_empty());
        a.ed.undo();
        frame(&mut a, vec![]);
        frame(&mut a, vec![]);
        assert!(!a.ed.is_dirty());
        assert_eq!(log.borrow().forgot, [None], "dropped once");
    }

    #[test]
    fn work_found_late_is_offered_only_before_the_first_edit() {
        for edited in [false, true] {
            let (mut a, log) = app(vec![]);
            frame(&mut a, vec![]);
            if edited {
                wall(&mut a, 0.0);
            }
            log.borrow_mut().events.push(Event::Found(vec![head("crashed", 1.0)]));
            frame(&mut a, vec![]);
            assert_eq!(a.web_keep.as_ref().unwrap().offers.is_empty(), edited);
        }
    }

    #[test]
    fn earlier_work_is_offered_and_opened() {
        let (mut a, log) = app(vec![head("old", 2.0), head("old", 1.0)]);
        let mut kept = crate::editor::Editor::start_project().unwrap();
        kept.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0)), (v2(0.0, 1.0), v2(5.0, 1.0))]);
        let bytes = kept.model.to_bytes().unwrap();
        frame(&mut a, vec![]);
        frame(&mut a, vec![]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&mut a, vec![enter]);
        assert_eq!(log.borrow().opened, [head("old", 2.0).key()], "Enter opens the newest");
        let k = a.web_keep.as_mut().unwrap();
        assert_eq!((k.admits_load(), k.admits_load()), (false, true), "the page's own sample comes too late");
        log.borrow_mut().events.push(Event::Opened(Some(b"cut".to_vec())));
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().forgot, [Some(head("old", 2.0).key())], "a broken copy goes, the one before stays");
        assert_eq!(a.web_keep.as_ref().unwrap().offers.len(), 1);
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(bytes)));
        frame(&mut a, vec![]);
        assert_eq!(a.ed.walls.len(), 2);
        assert!(a.ed.is_dirty(), "the work is still in no file");
        assert_eq!(log.borrow().forgot.len(), 1, "its copy stays until this page has its own");
        now(&mut a);
        answer(&log, Ok("14:40".into()));
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().forgot.last().unwrap().as_deref(), Some("old/"));
    }
}
