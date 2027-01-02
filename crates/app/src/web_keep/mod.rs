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
/// Copies nobody asked for go after this long; those that cannot be opened, this long after the answer.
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

/// Never raise it: pages of 2.1.4 and 2.1.5 may still be open or cached, and they delete a copy
/// whose head has another number. A new optional field does not need it, they skip what they do not know.
pub const VERSION: u32 = 1;

/// What the storage lists, told apart by [`readable`].
#[derive(Debug, Default, PartialEq)]
pub struct Listed {
    pub own: Vec<Head>,
    /// Keys of copies a newer page wrote: they stay stored and the person is told.
    pub newer: Vec<String>,
    /// Keys of records no page can read.
    pub broken: Vec<String>,
}

/// Tells the heads apart, each given as its key and its text.
pub fn readable<'a>(heads: impl IntoIterator<Item = (&'a str, &'a str)>) -> Listed {
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Any {
        v: Option<u32>,
    }
    let mut out = Listed::default();
    for (key, text) in heads {
        let any: Any = serde_json::from_str(text).unwrap_or_default();
        match serde_json::from_str::<Head>(text) {
            Ok(h) if h.v == VERSION => out.own.push(h),
            _ if any.v.is_some_and(|v| v > VERSION) => out.newer.push(key.to_owned()),
            _ => out.broken.push(key.to_owned()),
        }
    }
    out
}

/// Local storage: when the work of a session was discarded.
pub const NO: &str = "ddc-editor-work:no:";
/// Local storage: the person was asked about this copy, which cannot be opened.
pub const TOLD: &str = "ddc-editor-work:told:";
/// Local storage: the person was told that this copy needs a newer page.
pub const NEWER: &str = "ddc-editor-work:newer:";

/// Local storage: this copy was handed over as a download as well.
pub const GOT: &str = "ddc-editor-work:got:";
/// Local storage: the person was asked about this old copy of a newer page and left it stored.
pub const LEFT: &str = "ddc-editor-work:left:";

/// The keys among `newer` the person was not told about; `seen` looks up a stamp.
pub fn untold(newer: &[String], seen: &dyn Fn(&str, &str) -> bool) -> Vec<String> {
    newer.iter().filter(|k| !seen(NEWER, k)).cloned().collect()
}

/// Whether the readable copy `key` is offered to be opened. One an older page could not read is.
pub fn opens(key: &str, seen: &dyn Fn(&str, &str) -> bool) -> bool {
    !seen(TOLD, key)
}

/// A copy that cannot be opened, as the person is asked about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub key: String,
    pub when: String,
    pub name: Option<String>,
}

impl From<Head> for Stored {
    fn from(h: Head) -> Self {
        Stored { key: h.key(), when: h.when, name: h.name }
    }
}

/// The session a key belongs to.
pub fn session_of(key: &str) -> &str {
    key.split('/').next().unwrap_or(key)
}

/// The time a key ends with, ms since 1970.
pub fn time_of(key: &str) -> Option<f64> {
    // num-lint: milliseconds the program wrote into the key
    key.rsplit_once('/').and_then(|(_, at)| at.parse::<f64>().ok()).filter(|at| *at > 0.0)
}

/// First and last key to delete among the heads and among the parts: `prefix` is a session with its
/// slash, or one copy, which does not take along another whose key only begins the same.
pub fn spans(prefix: &str) -> [(String, String); 2] {
    let below = |p: &str| (p.to_owned(), format!("{p}\u{ffff}"));
    if prefix.ends_with('/') {
        [below(prefix), below(prefix)]
    } else {
        [(prefix.to_owned(), prefix.to_owned()), below(&format!("{prefix}/"))]
    }
}

/// The copies of pages that are gone, by what happens to them now.
#[derive(Debug, Default, PartialEq)]
pub struct Sifted {
    /// To be offered, newest first.
    pub found: Vec<Head>,
    /// Keys of copies of a newer page, as far as the person was not told.
    pub newer: Vec<String>,
    /// Copies that cannot be opened here; `true`: the person was asked before.
    pub bad: Vec<(Stored, bool)>,
    /// Keys among `bad` which a newer page can open.
    pub aged: Vec<String>,
    /// Keys whose time is over.
    pub drop: Vec<String>,
}

/// Work goes [`MAX_AGE_MS`] after its last copy. What cannot be opened goes only that long after the
/// person was asked about it; a copy of a newer page is asked about once it is that old.
/// `gone`: no open page holds the session; `stamp` looks up a time in the local storage.
pub fn sift(all: &Listed, gone: &dyn Fn(&str) -> bool, stamp: &dyn Fn(&str, &str) -> Option<f64>, now: f64) -> Sifted {
    let old = |t: f64| now - t > MAX_AGE_MS;
    let seen = |what: &str, key: &str| stamp(what, key).is_some();
    let mut out = Sifted::default();
    for h in all.own.iter().filter(|h| gone(&h.session)) {
        let key = h.key();
        // announced or left by a page that could not read it: the time runs from then
        let said = [NEWER, LEFT].iter().filter_map(|w| stamp(w, &key)).fold(h.at, f64::max);
        if old(stamp(TOLD, &key).unwrap_or(said)) {
            out.drop.push(key);
        } else if stamp(NO, &h.session).is_some_and(|no| h.at <= no) {
            continue;
        } else if opens(&key, &seen) {
            out.found.push(h.clone());
        } else {
            out.bad.push((h.clone().into(), true));
        }
    }
    out.found.sort_by(|a, b| b.at.total_cmp(&a.at));
    let stored = |key: &String| Stored { key: key.clone(), when: String::new(), name: None };
    for key in all.broken.iter().filter(|k| gone(session_of(k))) {
        match stamp(TOLD, key) {
            Some(t) if old(t) => out.drop.push(key.clone()),
            t => out.bad.push((stored(key), t.is_some() || stamp(NO, session_of(key)).is_some_and(|no| !old(no)))),
        }
    }
    for key in all.newer.iter().filter(|k| gone(session_of(k))) {
        let since = time_of(key).filter(|at| *at <= now).or_else(|| stamp(NEWER, key));
        match stamp(LEFT, key) {
            Some(t) if old(t) => out.drop.push(key.clone()),
            t if t.is_some() || since.is_some_and(old) => {
                out.aged.push(key.clone());
                out.bad.push((stored(key), t.is_some()));
            }
            _ => out.newer.extend(untold(std::slice::from_ref(key), &seen)),
        }
    }
    out
}

/// The copies that go so that `need` bytes fit into a full storage, in this order; `true`: the
/// person is told. First the oldest ones of work that was downloaded, then the older one of `own`,
/// last the downloaded state this page itself started from (`own`, or a session in `opened`).
/// Work that is in no download keeps its newest copy, and so does a session that is not `free`: a
/// page still open may count on it. When all of that is too little, only the older one of `own` goes.
pub fn room(
    heads: &[Head],
    need: u64,
    own: &str,
    opened: &[String],
    free: &dyn Fn(&str) -> bool,
    seen: &dyn Fn(&str, &str) -> bool,
) -> Vec<(Head, bool)> {
    let later = |h: &Head| heads.iter().any(|o| o.session == h.session && o.at > h.at);
    // a download of a later state holds the earlier one too; a damaged copy was put by on purpose
    let got = |h: &Head| {
        !seen(TOLD, &h.key()) && heads.iter().any(|o| o.session == h.session && o.at >= h.at && seen(GOT, &o.key()))
    };
    let rank = |h: &Head| {
        if h.session == own && later(h) {
            Some(1)
        } else if !got(h) {
            None
        } else if h.session == own || opened.contains(&h.session) {
            Some(2)
        } else {
            free(&h.session).then_some(0)
        }
    };
    let mut all: Vec<(u8, &Head)> = heads.iter().filter_map(|h| Some((rank(h)?, h))).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.at.total_cmp(&b.1.at)));
    let (mut left, mut out) = (need, vec![]);
    for (rank, h) in all {
        if left == 0 {
            break;
        }
        left = left.saturating_sub(h.bytes);
        out.push((h.clone(), rank != 1));
    }
    if left > 0 {
        out.retain(|(_, told)| !told);
    }
    out
}

/// Copies among the part keys `parts` that have no head among `heads` (every key there is, also of
/// copies this page cannot read): they were cut short.
pub fn headless<'a>(parts: impl IntoIterator<Item = &'a str>, heads: &[String]) -> Vec<String> {
    let of = |p: &str, h: &str| p.strip_prefix(h).is_some_and(|rest| rest.starts_with('/'));
    let mut cut: Vec<String> = parts
        .into_iter()
        .filter(|p| !heads.iter().any(|h| of(p, h)))
        .filter_map(|p| Some(p.rsplit_once('/')?.0.to_owned()))
        .collect();
    cut.dedup();
    cut
}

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
    /// The storage holds a copy only a newer page can read.
    Newer,
    /// Keys among the next [`Event::Unreadable`] which a newer page can open.
    Aged(Vec<String>),
    /// Copies of downloaded work that went to make room; `true`: the last one of this page too.
    Gone(Vec<Stored>, bool),
    /// Copies that cannot be opened; the flag: the person was asked about it at an earlier visit.
    Unreadable(Vec<(Stored, bool)>),
    /// The bytes asked for with [`Store::raw`]; `None`: the storage gave nothing.
    Raw(Option<Vec<u8>>),
    /// The copy with the number `.0` is complete, or why not.
    Kept(u64, Result<String, Why>),
    /// The copy that was asked for; `None`: it cannot be read.
    Opened(Option<Vec<u8>>),
}

/// The storage, as the editor uses it: every call returns at once, answers come as [`Event`]s.
pub trait Store {
    fn find(&self);
    /// Writes a copy and drops this page's copies beyond [`GENERATIONS`]; `id` comes back in the
    /// answer, answers may come in any order.
    fn keep(&self, id: u64, name: Option<String>, bytes: &[u8]);
    fn open(&self, h: &Head);
    /// The next copies belong to another project: the ones written so far stay for the next visit.
    fn part(&self);
    /// Drops the copies whose key starts with `prefix`; `None`: this page's own. Copies another open
    /// page may still count on stay and are only not offered again.
    fn forget(&self, prefix: Option<&str>);
    /// Whatever is stored under `key`, unchecked.
    fn raw(&self, key: &str);
    /// The person was asked about the copy `key`: later visits do not ask again.
    fn told(&self, key: &str);
    /// The same for a copy that a newer page can open.
    fn left(&self, key: &str);
    /// The copy `id` holds what was handed over as a download.
    fn handed(&self, id: u64);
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
    /// Sessions with a copy this page could not open, though it is not damaged: that copy stays.
    refused: Vec<String>,
    /// A damaged copy as it was stored, until the person has answered, and whether they are being
    /// asked if it shall really go.
    damaged: Option<(Stored, Vec<u8>)>,
    sure: bool,
    /// Unreadable copies still to be asked about, and the one whose bytes are on their way.
    unseen: Vec<Stored>,
    reading: Option<Stored>,
    /// Those the person has seen; the autosave window lists them.
    seen_bad: Vec<Stored>,
    /// Keys of all of them: a list that arrives late does not bring one back.
    asked: Vec<String>,
    /// Keys of those which a newer page can open.
    aged: Vec<String>,
    newer_told: bool,
    /// The number of the last copy, and of all that are still on their way.
    next: u64,
    flying: Vec<u64>,
    /// The number and the revision of the copy being written. A later one takes its place.
    writing: Option<(u64, u64)>,
    /// The storage may hold copies of this page's work, also when the last one failed.
    stored: bool,
    /// The revision of the last complete copy and its time.
    kept: Option<(u64, String)>,
    /// The number of that copy, and of the one that goes with the download being made.
    last: Option<u64>,
    given: Option<u64>,
    trouble: Option<Why>,
    /// The revision of the last attempt: one that failed is repeated only after another edit.
    tried: Option<u64>,
    /// Drawing edits so far: the model revision does not count them.
    side: u64,
    /// `side` in the last copy written and in the last complete one; `None`: it lacks drawings.
    side_writing: Option<u64>,
    side_kept: Option<u64>,
    /// The project (its `project_id`) that was handed over as a download. Nobody can tell whether
    /// the file arrived, so its copy stays until a real file holds the work.
    handed: Option<u64>,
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
            refused: vec![],
            damaged: None,
            sure: false,
            unseen: vec![],
            reading: None,
            seen_bad: vec![],
            asked: vec![],
            aged: vec![],
            newer_told: false,
            next: 0,
            flying: vec![],
            writing: None,
            stored: false,
            kept: None,
            last: None,
            given: None,
            trouble: None,
            tried: None,
            side: 0,
            side_writing: None,
            side_kept: None,
            handed: None,
            seen: 0,
            edited_at: Instant::now(),
            last_at: None,
            first_unkept: None,
        }
    }

    /// The last copy holds everything up to revision `rev`, the placed drawings too.
    pub fn holds(&self, rev: u64) -> bool {
        self.side_kept == Some(self.side) && self.kept.as_ref().is_some_and(|k| k.0 == rev)
    }

    /// Drawing edits counted so far: a new one makes a copy due, as a model edit does.
    fn drawings_at(&mut self, side: u64) {
        if self.side != side {
            let now = Instant::now();
            (self.side, self.tried, self.edited_at) = (side, None, now);
            self.first_unkept.get_or_insert(now);
        }
    }

    /// The page brings a model. Its first one may arrive after the person opened the kept work
    /// (a slow download): that one stays out.
    pub fn admits_load(&mut self) -> bool {
        std::mem::replace(&mut self.loaded, true) || !self.resumed
    }

    /// A copy is complete or on its way: a reload has something to offer.
    pub fn will_offer(&self) -> bool {
        self.kept.is_some() || self.writing.is_some()
    }

    /// There is a copy a reload would offer.
    pub fn any(&self) -> bool {
        self.kept.is_some()
    }

    /// Copies that cannot be opened and stay stored.
    pub fn unreadable(&self) -> &[Stored] {
        &self.seen_bad
    }

    /// What is said about such a copy.
    pub fn says(&self, c: &Catalog, s: &Stored) -> String {
        says(c, s, self.aged.contains(&s.key))
    }

    /// Asks once more about copy `i` of [`Keep::unreadable`].
    pub fn review(&mut self, i: usize) {
        if i < self.seen_bad.len() {
            self.unseen.push(self.seen_bad.remove(i));
        }
    }

    /// The copy stays stored until its time is over, and is not asked about again by itself.
    fn put_by(&mut self, s: Stored) {
        if self.aged.contains(&s.key) {
            self.store.left(&s.key);
        } else {
            self.store.told(&s.key);
        }
        self.refused.push(session_of(&s.key).to_owned());
        self.seen_bad.push(s);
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
    follow(a, &mut k);
    let rev = a.ed.revision;
    if !a.ed.is_dirty() && k.handed.is_none() {
        // the work is in a file now, or undone: no copy is needed
        let last = k.kept.take().is_some();
        if k.stored && (last || k.flying.is_empty()) {
            k.store.forget(None);
            // one still on its way would come after that
            k.stored = !k.flying.is_empty();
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
    follow(a, &mut k);
    if k.wait(a.ed.revision, Instant::now()).is_some() && (a.ed.is_dirty() || k.handed.is_some()) {
        write(a, &mut k);
    }
    a.web_keep = Some(k);
}

/// Takes in the drawing edits, and that another project is open than the one handed over.
fn follow(a: &EditorApp, k: &mut Keep) {
    k.drawings_at(a.autosave.side_mark());
    if k.handed.is_some_and(|p| p != a.ed.project_id()) {
        k.store.part();
        k.flying.clear();
        (k.writing, k.stored) = (None, false);
        (k.handed, k.kept, k.side_kept, k.opened, k.tried) = (None, None, None, None, None);
    }
}

/// The project is about to be handed to the browser as a download: the copy takes the same state.
pub fn hand_over(a: &mut EditorApp) {
    let Some(mut k) = a.web_keep.take() else { return };
    follow(a, &mut k);
    k.given = None;
    if a.ed.is_dirty() {
        k.handed = Some(a.ed.project_id());
        let rev = a.ed.revision;
        k.given = match k.writing {
            Some((id, r)) if r == rev && k.side_writing == Some(k.side) => Some(id),
            _ if k.holds(rev) => k.last,
            _ if k.ready && k.offers.is_empty() => write(a, &mut k),
            _ => None,
        };
    }
    a.web_keep = Some(k);
}

/// The browser took the download: the copy that goes with it may make room for other work.
pub fn given(a: &mut EditorApp) {
    if let Some(k) = &mut a.web_keep {
        if let Some(id) = k.given.take() {
            k.store.handed(id);
        }
    }
}

/// A file the person picked holds the project: its copy may go.
pub fn in_file(a: &mut EditorApp) {
    if let Some(k) = &mut a.web_keep {
        k.handed = None;
    }
}

/// The page is about to close: takes in what is still being typed, copies it, and answers whether
/// to ask. Drafts of open windows are in no copy.
pub fn leaving(a: &mut EditorApp) -> bool {
    // the model is with the assistant's write: it would refuse the typed text, which stays in its box
    if crate::ai::apply_job::away() {
        return true;
    }
    crate::project_ui::commit_typed(a);
    now(a);
    let held = a.web_keep.as_ref().is_some_and(|k| k.holds(a.ed.revision));
    (a.ed.is_dirty() && !held) || crate::project_ui::only_in_windows(a)
}

/// Starts a copy; its number, unless none could be taken.
fn write(a: &mut EditorApp, k: &mut Keep) -> Option<u64> {
    if a.ed.model.query_only() || crate::ai::apply_job::away() {
        return None;
    }
    (k.last_at, k.first_unkept) = (Some(Instant::now()), None);
    // the copy carries the placed drawings; without them it is still most of the work
    k.side_writing = Some(k.side);
    if let Err(e) = crate::drawing::store::persist(a) {
        a.ed.status = Some(e);
        if a.plan.drawings.unsaved_count() > 0 {
            k.side_writing = None;
        }
    }
    let (rev, name) = (a.ed.revision, a.ed.project_name());
    k.tried = Some(rev);
    let id = k.next + 1;
    if a.ed.model.with_file_bytes(|b| k.store.keep(id, name, b)).is_err() {
        // a write is open: the same state is tried again after the usual time
        k.tried = None;
        return None;
    }
    k.flying.push(id);
    (k.next, k.writing, k.stored) = (id, Some((id, rev)), true);
    Some(id)
}

fn answers(a: &mut EditorApp, k: &mut Keep) {
    for mut e in k.store.events() {
        if let Event::Found(v) = &mut e {
            v.retain(|h| !k.asked.contains(&h.key()));
        }
        match e {
            Event::Found(v) if !k.ready => (k.ready, k.offers) = (true, v),
            // found late: not over work that has begun here, the next page offers it
            Event::Found(v) => {
                if !a.ed.is_dirty() && k.offers.is_empty() && !k.opening {
                    k.offers = v;
                }
            }
            Event::Aged(keys) => k.aged.extend(keys),
            Event::Gone(list, last) => {
                if last {
                    (k.kept, k.side_kept) = (None, None);
                }
                let of = |s: &Stored| s.name.as_ref().map_or_else(|| s.when.clone(), |n| format!("{} ({n})", s.when));
                let list = list.iter().map(of).collect::<Vec<_>>().join(", ");
                let text = a.sh.cat.tf("web_keep.gone", &[("time", &list)]);
                a.sh.toasts.push(ddc_ui::notify::Level::Warning, text, None);
            }
            Event::Unreadable(list) => {
                for (s, seen) in list {
                    if k.asked.contains(&s.key) {
                        continue;
                    }
                    k.asked.push(s.key.clone());
                    // whatever is said about another copy of its session does not take it along
                    k.refused.push(session_of(&s.key).to_owned());
                    if seen {
                        k.seen_bad.push(s);
                    } else {
                        k.unseen.push(s);
                    }
                }
            }
            Event::Raw(bytes) => {
                let Some(s) = k.reading.take() else { continue };
                match bytes {
                    Some(raw) => k.damaged = Some((s, raw)),
                    // not said to be seen: the next visit tries again
                    None => k.seen_bad.push(s),
                }
            }
            Event::Newer => {
                if !std::mem::replace(&mut k.newer_told, true) {
                    let text = a.sh.cat.t("web_keep.newer");
                    a.sh.toasts.push(ddc_ui::notify::Level::Warning, text, None);
                }
            }
            Event::Kept(id, r) => {
                k.flying.retain(|f| *f != id);
                // one that a later copy replaced says nothing about the last one
                let Some((_, rev)) = k.writing.filter(|w| w.0 == id) else { continue };
                k.writing = None;
                match r {
                    Ok(when) => {
                        (k.kept, k.side_kept, k.trouble) = (Some((rev, when)), k.side_writing, None);
                        k.last = Some(id);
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
                let read = bytes.as_deref().map(ddc_model::Model::project_from_bytes);
                let damaged = matches!(read, Some(Err(ddc_model::Error::Corrupt(_))));
                let newer = matches!(read, Some(Err(ddc_model::Error::NewerVersion { .. })));
                let shown = read.and_then(Result::ok).is_some_and(|m| a.ed.replace_model(m).is_ok());
                if shown {
                    crate::project_ui::after_swap(a);
                    // the swap drops the file's name: a later Save would suggest another one
                    if let Some(n) = &k.offers[0].name {
                        a.ed.set_host_name(n);
                    }
                    a.ed.mark_unsaved();
                    let h = &k.offers[0];
                    k.opened = (!k.refused.contains(&h.session)).then(|| own(h));
                    k.offers.clear();
                } else {
                    // the copy before it may be whole; a damaged one may go, but only the person says
                    // so, and a newer version of the page or a later visit can open any other
                    let bad = k.offers.remove(0);
                    if let Some(raw) = bytes.filter(|_| damaged) {
                        k.asked.push(bad.key());
                        k.damaged = Some((bad.into(), raw));
                        continue;
                    }
                    k.refused.push(bad.session);
                    let text = a.sh.cat.t(if newer { "web_keep.newer" } else { "web_keep.damaged_next" });
                    a.sh.toasts.push(ddc_ui::notify::Level::Error, text, None);
                }
            }
        }
    }
}

/// "Your work of 14:32 is here": Open or Discard; nothing is written before the answer.
fn offer(a: &mut EditorApp, k: &mut Keep, ctx: &egui::Context) {
    if let Some((s, raw)) = k.damaged.take() {
        let sure = std::mem::take(&mut k.sure);
        let newer = k.aged.contains(&s.key);
        match ask_damaged(&a.sh.cat, &s, newer, sure, ctx) {
            // nobody can tell whether the file arrived: the stored copy stays as well
            Some(Answer::Download) => match crate::web_files::download(&raw_name(&s, newer), &raw) {
                Ok(()) => k.put_by(s),
                Err(e) => {
                    a.sh.toasts.push(ddc_ui::notify::Level::Error, e, None);
                    k.damaged = Some((s, raw));
                }
            },
            Some(Answer::Later) => k.put_by(s),
            Some(Answer::Delete) => k.store.forget(Some(&s.key)),
            Some(Answer::Discard) => (k.sure, k.damaged) = (true, Some((s, raw))),
            Some(Answer::Keep) => k.damaged = Some((s, raw)),
            None => (k.sure, k.damaged) = (sure, Some((s, raw))),
        }
        return;
    }
    // work that can be opened goes first
    if k.offers.is_empty() && k.reading.is_none() && !k.opening && !a.ed.model.query_only() {
        if let Some(s) = k.unseen.pop() {
            k.store.raw(&s.key);
            k.reading = Some(s);
        }
    }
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
            if k.refused.contains(&h.session) {
                // the answer is about this copy, not about the one that could not be opened
                k.store.forget(Some(&h.key()));
                k.offers.remove(0);
            } else {
                k.store.forget(Some(&own(&h)));
                k.offers.retain(|o| o.session != h.session);
            }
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
        let word = c.t("web_keep.discard");
        ui.label(c.tf("web_keep.body", &[("time", &h.when), ("discard", &word)]));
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

/// File name for the copy `s`, damaged or of a `newer` page; not the project's own, which may lie in
/// the same folder.
fn raw_name(s: &Stored, newer: bool) -> String {
    let stem = s.name.as_deref().map_or("project", |n| n.strip_suffix(".ddc").unwrap_or(n));
    format!("{stem}-{}.ddc", if newer { "newer" } else { "damaged" })
}

fn says(c: &Catalog, s: &Stored, newer: bool) -> String {
    if newer {
        c.tf("web_keep.aged", &[("time", &s.when)])
    } else {
        c.tf("web_keep.raw", &[("time", &s.when)])
    }
}

/// What the person says about a damaged copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Download,
    Later,
    /// Asks first, with [`Answer::Delete`] and [`Answer::Keep`].
    Discard,
    Delete,
    Keep,
}

/// The copy `s` is damaged, or an old one of a `newer` page: download it as it is, leave it for
/// another [`MAX_AGE_MS`], or delete it after one more question (`sure`).
pub(crate) fn ask_damaged(c: &Catalog, s: &Stored, newer: bool, sure: bool, ctx: &egui::Context) -> Option<Answer> {
    let mut out = None;
    kit::modal_dialog("web_keep_damaged", ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        kit::modal_title(ui, c.t("web_keep.damaged"));
        ui.label(if sure { c.t("web_keep.sure") } else { says(c, s, newer) });
        if !sure {
            ui.label(c.t("web_keep.limit"));
        }
        if let Some(n) = &s.name {
            ui.label(egui::RichText::new(n).strong());
        }
        kit::dialog_footer(ui, |ui| {
            if sure {
                if kit::confirm_danger_button(ui, c.t("cmd.mod.delete.tile"), true).clicked() {
                    out = Some(Answer::Delete);
                }
                if kit::secondary_button(ui, c.t("dlg.cancel")).clicked() {
                    out = Some(Answer::Keep);
                }
                return;
            }
            if kit::primary_action(ui, c.t("complib.card.download"), None) {
                out = Some(Answer::Download);
            }
            if kit::secondary_button(ui, c.t("recover.later")).clicked() {
                out = Some(Answer::Later);
            }
            if kit::danger_button(ui, c.t("web_keep.discard"), true).clicked() {
                out = Some(Answer::Discard);
            }
        });
    });
    out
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
        raw: Vec<String>,
        told: Vec<String>,
        /// How many copies were written when the next ones were parted from them.
        parted: Vec<usize>,
        left: Vec<String>,
        handed: Vec<u64>,
        events: Vec<Event>,
    }

    struct Fake(Rc<RefCell<Log>>);

    impl Store for Fake {
        fn find(&self) {}
        fn keep(&self, id: u64, _: Option<String>, bytes: &[u8]) {
            self.0.borrow_mut().kept.push((id, bytes.to_vec()));
        }
        fn open(&self, h: &Head) {
            self.0.borrow_mut().opened.push(h.key());
        }
        fn part(&self) {
            let mut l = self.0.borrow_mut();
            let n = l.kept.len();
            l.parted.push(n);
        }
        fn forget(&self, p: Option<&str>) {
            self.0.borrow_mut().forgot.push(p.map(str::to_owned));
        }
        fn raw(&self, key: &str) {
            self.0.borrow_mut().raw.push(key.to_owned());
        }
        fn told(&self, key: &str) {
            self.0.borrow_mut().told.push(key.to_owned());
        }
        fn left(&self, key: &str) {
            self.0.borrow_mut().left.push(key.to_owned());
        }
        fn handed(&self, id: u64) {
            self.0.borrow_mut().handed.push(id);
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
        let id = log.borrow().kept.last().unwrap().0;
        log.borrow_mut().events.push(Event::Kept(id, r));
    }

    fn texts(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => {}
        }
    }

    /// The person clicks the button with the text `key`.
    fn click(a: &mut EditorApp, key: &str) {
        click_in(a, key, tick);
    }

    fn click_in(a: &mut EditorApp, key: &str, show: fn(&mut EditorApp, &egui::Context)) {
        let (ctx, label) = (egui::Context::default(), a.sh.cat.t(key));
        ddc_ui::theme::install_fonts(&ctx);
        let mut go = |events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let out = ctx.run(egui::RawInput { screen_rect, events, ..Default::default() }, |c| show(a, c));
            let mut all = vec![];
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut all));
            all
        };
        for _ in 0..3 {
            go(vec![]);
        }
        let shown = go(vec![]);
        let at = shown.iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("no {label}: {shown:?}")).1.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        go(vec![egui::Event::PointerMoved(at)]);
        go(vec![press(true)]);
        go(vec![press(false)]);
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
    fn opened_work_keeps_its_file_name() {
        let (mut a, log) = app(vec![Head { name: Some("House.ddc".into()), ..head("old", 1.0) }]);
        let bytes = crate::editor::Editor::start_project().unwrap().model.to_bytes().unwrap();
        frame(&mut a, vec![]);
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(bytes)));
        frame(&mut a, vec![]);
        assert_eq!(a.ed.project_name().as_deref(), Some("House.ddc"));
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
        assert!(log.borrow().forgot.is_empty(), "a broken copy goes only when the person says so");
        click(&mut a, "web_keep.discard");
        assert!(log.borrow().forgot.is_empty(), "asked once more");
        click(&mut a, "cmd.mod.delete.tile");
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

    /// Going back to an older page, or a kept old one, must not cost the work of a newer one.
    #[test]
    fn a_copy_of_a_newer_version_is_refused_and_stays() {
        let next = ddc_model::SCHEMA_VERSION + 1;
        // the second one says this version may read it: an edit here could still empty what it holds
        for reader in [next, ddc_model::SCHEMA_VERSION] {
            newer_copy(next, reader);
        }
    }

    fn newer_copy(next: i64, reader: i64) {
        let (mut a, log) = app(vec![head("old", 2.0), head("old", 1.0)]);
        let mut ed = crate::editor::Editor::start_project().unwrap();
        let whole = ed.model.with_file_bytes(<[u8]>::to_vec).unwrap();
        let claim = format!(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', {next}), ('min_reader', {reader}), ('min_reader_for', {next})"
        );
        ed.model.sql().execute_batch(&claim).unwrap();
        let newer = ed.model.with_file_bytes(<[u8]>::to_vec).unwrap();
        if reader == next {
            assert!(matches!(ddc_model::Model::from_bytes(&newer).err(), Some(ddc_model::Error::NewerVersion { .. })));
        }
        frame(&mut a, vec![]);
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(newer)));
        frame(&mut a, vec![]);
        assert!(log.borrow().forgot.is_empty(), "nothing is deleted");
        assert_eq!(a.web_keep.as_ref().unwrap().offers, [head("old", 1.0)], "the one before is offered");
        let want = a.sh.cat.t("web_keep.newer");
        assert_eq!(a.sh.toasts.live.iter().filter(|t| t.text == want).count(), 1);
        // the one before is opened and this page gets a copy of its own: the refused one still stays
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(whole)));
        frame(&mut a, vec![]);
        now(&mut a);
        answer(&log, Ok("14:40".into()));
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().any(), "this page has its own copy");
        assert!(log.borrow().forgot.is_empty(), "the refused copy goes with nobody else's");
    }

    /// The bytes may be all that is left of the work: they are handed over before anything goes.
    #[test]
    fn a_damaged_copy_can_be_downloaded_and_stays() {
        let (mut a, log) = app(vec![Head { name: Some("House.ddc".into()), ..head("old", 2.0) }, head("old", 1.0)]);
        frame(&mut a, vec![]);
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(b"cut".to_vec())));
        crate::web_files::play(true);
        crate::web_files::downloaded();
        click(&mut a, "complib.card.download");
        let got = crate::web_files::downloaded();
        crate::web_files::play(false);
        assert_eq!(got, [("House-damaged.ddc".to_string(), b"cut".to_vec())], "byte for byte, once");
        assert!(log.borrow().forgot.is_empty(), "the stored copy stays");
        let k = a.web_keep.as_ref().unwrap();
        assert!(k.damaged.is_none(), "asked once");
        assert_eq!(k.offers, [head("old", 1.0)], "the one before is offered");
        click(&mut a, "web_keep.discard");
        assert_eq!(log.borrow().forgot, [Some(head("old", 1.0).key())], "only the one that was asked about");
    }

    #[test]
    fn a_head_of_a_newer_page_is_kept_and_said() {
        let own = serde_json::to_string(&head("mine", 1.0)).unwrap();
        let newer = r#"{"v":2,"session":"next","shape":"other"}"#;
        let l = readable([("mine/1", own.as_str()), ("next/7", newer), ("odd/1", "no json"), ("odd/2", "{}"), ("odd/3", r#"{"v":1}"#)]);
        assert_eq!(l.own, [head("mine", 1.0)]);
        assert_eq!(l.newer, ["next/7"]);
        assert_eq!(l.broken, ["odd/1", "odd/2", "odd/3"], "nobody can read these: not called newer");
        let keys = [head("mine", 1.0).key(), "next/7".to_string()];
        let mine = format!("{}/000000", keys[0]);
        let parts = [mine.as_str(), "next/7/000000", "next/7/more/000000", "cut/5/000000", "cut/5/000001", "next/70/000000"];
        assert_eq!(headless(parts, &keys), ["cut/5", "next/70"], "only what has no head at all");

        let (mut a, log) = app(vec![]);
        for _ in 0..2 {
            log.borrow_mut().events.push(Event::Newer);
            frame(&mut a, vec![]);
        }
        let want = a.sh.cat.t("web_keep.newer");
        assert_eq!(a.sh.toasts.live.iter().filter(|t| t.text == want).count(), 1, "said once");
    }

    #[test]
    fn the_version_of_a_head_is_not_raised() {
        assert_eq!(
            VERSION, 1,
            "pages of 2.1.4 and 2.1.5 delete copies whose head has another number: unsaved work would \
             be lost in an older tab or a cached page. Add an optional field to Head instead"
        );
    }

    /// The list of earlier work may come a second time, while the question is open or after it.
    #[test]
    fn a_damaged_copy_is_asked_about_once_though_the_list_comes_late() {
        let late = || Event::Found(vec![head("old", 2.0), head("other", 1.0)]);
        let (mut a, log) = app(vec![head("old", 2.0)]);
        frame(&mut a, vec![]);
        a.web_keep.as_mut().unwrap().opening = true;
        log.borrow_mut().events.push(Event::Opened(Some(b"cut".to_vec())));
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().damaged.is_some());
        log.borrow_mut().events.push(late());
        frame(&mut a, vec![]);
        assert_eq!(a.web_keep.as_ref().unwrap().offers, [head("other", 1.0)], "while it is asked about");
        click(&mut a, "recover.later");
        assert_eq!(log.borrow().told, [head("old", 2.0).key()], "the next visit does not ask again");
        a.web_keep.as_mut().unwrap().offers.clear();
        log.borrow_mut().events.push(late());
        frame(&mut a, vec![]);
        let k = a.web_keep.as_ref().unwrap();
        assert_eq!(k.offers, [head("other", 1.0)], "after the answer");
        assert!(k.damaged.is_none());
        assert_eq!(k.unreadable().len(), 1, "it stays in the list");
        assert!(log.borrow().forgot.is_empty());
    }

    #[test]
    fn an_unreadable_record_is_asked_about_once_and_stays_in_the_list() {
        let odd = |n: &str| Stored { key: format!("odd/{n}"), when: "14:32".into(), name: None };
        let (mut a, log) = app(vec![]);
        log.borrow_mut().events.insert(0, Event::Unreadable(vec![(odd("1"), false), (odd("2"), true)]));
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().raw, ["odd/1"], "only the one that was not seen");
        assert!(a.sh.toasts.live.is_empty(), "it is not called a newer version");
        log.borrow_mut().events.push(Event::Raw(Some(b"rest".to_vec())));
        crate::web_files::play(true);
        crate::web_files::downloaded();
        click(&mut a, "complib.card.download");
        let got = crate::web_files::downloaded();
        crate::web_files::play(false);
        assert_eq!(got, [("project-damaged.ddc".to_string(), b"rest".to_vec())]);
        assert_eq!(log.borrow().told, ["odd/1"]);
        log.borrow_mut().events.push(Event::Unreadable(vec![(odd("1"), true)]));
        frame(&mut a, vec![]);
        assert_eq!(a.web_keep.as_ref().unwrap().unreadable(), [odd("2"), odd("1")], "both, each once");
        assert_eq!(log.borrow().raw.len(), 1, "not asked again");
        wall(&mut a, 0.0);
        now(&mut a);
        assert_eq!(log.borrow().kept.len(), 1, "the work here is copied");

        // chosen from the list: deleted only after a question
        a.web_keep.as_mut().unwrap().review(0);
        frame(&mut a, vec![]);
        log.borrow_mut().events.push(Event::Raw(Some(b"more".to_vec())));
        click(&mut a, "web_keep.discard");
        click(&mut a, "dlg.cancel");
        assert!(log.borrow().forgot.is_empty());
        click(&mut a, "web_keep.discard");
        click(&mut a, "cmd.mod.delete.tile");
        assert_eq!(log.borrow().forgot, [Some("odd/2".to_string())]);
        assert_eq!(a.web_keep.as_ref().unwrap().unreadable(), [odd("1")]);
    }

    /// The autosave window, opened from the status bar, leads back to a copy that was put by.
    #[test]
    fn the_autosave_window_lists_a_copy_that_cannot_be_opened() {
        let (mut a, log) = app(vec![]);
        let odd = Stored { key: "odd/1".into(), when: "14:32".into(), name: None };
        log.borrow_mut().events.push(Event::Unreadable(vec![(odd, true)]));
        frame(&mut a, vec![]);
        click_in(&mut a, "recover.banner_review", crate::shell::recover_win::layout_frame);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().raw, ["odd/1"], "its question is on the way");
    }

    #[test]
    fn a_copy_told_as_newer_is_offered_by_the_page_that_can_read_it() {
        let stamps = RefCell::new(Vec::<String>::new());
        let seen = |what: &str, key: &str| stamps.borrow().contains(&format!("{what}{key}"));
        let newer = readable([("next/7", r#"{"v":2}"#)]).newer;
        assert_eq!(untold(&newer, &seen), ["next/7"]);
        stamps.borrow_mut().push(format!("{NEWER}next/7"));
        assert!(untold(&newer, &seen).is_empty(), "said once");
        assert!(opens("next/7", &seen), "the newer page offers it");
        stamps.borrow_mut().push(format!("{TOLD}odd/1"));
        assert!(!opens("odd/1", &seen), "a damaged one is only listed");
    }

    /// One session left a whole copy and an unreadable one.
    #[test]
    fn an_answer_about_the_whole_copy_leaves_the_unreadable_one() {
        let odd = Stored { key: "old/1".into(), when: "14:32".into(), name: None };
        let (mut a, log) = app(vec![head("old", 2.0)]);
        log.borrow_mut().events.insert(0, Event::Unreadable(vec![(odd, false)]));
        click(&mut a, "web_keep.discard");
        assert_eq!(log.borrow().forgot, [Some(head("old", 2.0).key())], "not the whole session");
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().raw, ["old/1"], "now this one is asked about");
    }

    /// The question can be called up from the autosave window over unsaved work.
    #[test]
    fn the_work_is_copied_while_a_damaged_copy_is_asked_about() {
        let odd = Stored { key: "odd/1".into(), when: "14:32".into(), name: None };
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        a.web_keep.as_mut().unwrap().damaged = Some((odd, b"rest".to_vec()));
        now(&mut a);
        assert_eq!(log.borrow().kept.len(), 1);
    }

    /// Save, as the page runs it; `file`: into a file the person picked, else as a download.
    fn save(a: &mut EditorApp, file: bool) -> Vec<(String, Vec<u8>)> {
        crate::web_files::play(true);
        crate::web_files::downloaded();
        crate::web_io::PICKS.with(|p| p.set(file));
        assert!(a.run("file.save"));
        crate::web_io::PICKS.with(|p| p.set(false));
        crate::web_files::play(false);
        crate::web_files::downloaded()
    }

    fn hash(bytes: &[u8]) -> u64 {
        ddc_model::Model::from_bytes(bytes).unwrap().content_hash().unwrap()
    }

    /// The page cannot learn that the person cancelled the download.
    #[test]
    fn a_download_leaves_a_fresh_copy_and_a_real_file_drops_it() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        wall(&mut a, 1.0);
        let got = save(&mut a, false);
        assert!(!a.ed.is_dirty());
        assert_eq!(log.borrow().kept.len(), 2, "taken before the download, without the quiet time");
        assert_eq!(hash(&log.borrow().kept[1].1), hash(&got[0].1), "it holds what was handed over");
        answer(&log, Ok("14:33".into()));
        for _ in 0..3 {
            frame(&mut a, vec![]);
            ago(&mut a, LONGEST);
        }
        assert!(log.borrow().forgot.is_empty(), "the copy stays");
        assert_eq!(log.borrow().kept.len(), 2, "and is not written again");
        assert!(a.web_keep.as_ref().unwrap().holds(a.ed.revision));
        assert!(!leaving(&mut a), "nothing is asked");
        save(&mut a, true);
        frame(&mut a, vec![]);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().forgot, [None], "a real file holds it now");
    }

    #[test]
    fn a_download_during_a_copy_takes_another_one() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        wall(&mut a, 1.0);
        save(&mut a, false);
        assert_eq!(log.borrow().kept.len(), 2);
        let first = log.borrow().kept[0].0;
        log.borrow_mut().events.push(Event::Kept(first, Ok("14:32".into())));
        frame(&mut a, vec![]);
        assert!(!a.web_keep.as_ref().unwrap().any(), "the one that counts is still on its way");
        answer(&log, Ok("14:33".into()));
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().holds(a.ed.revision));
        assert!(log.borrow().forgot.is_empty());
    }

    /// Save, cancel the download, New: the copies of the new project must not push the old one out.
    #[test]
    fn a_new_project_after_a_download_leaves_its_copy_alone() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        save(&mut a, false);
        crate::project_ui::request_new(&mut a);
        assert!(a.ed.walls.is_empty(), "the new project is open");
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().parted, [1], "once");
        assert!(!a.web_keep.as_ref().unwrap().any(), "the new project has no copy yet");
        wall(&mut a, 5.0);
        now(&mut a);
        assert_eq!(log.borrow().kept.len(), 2);
        assert!(log.borrow().forgot.is_empty());
    }

    /// A small copy may be complete before the large one that was started earlier.
    #[test]
    fn answers_of_two_copies_may_come_in_any_order() {
        for early in [Ok("14:31".to_string()), Err(Why::Full)] {
            let (mut a, log) = app(vec![]);
            frame(&mut a, vec![]);
            wall(&mut a, 0.0);
            now(&mut a);
            wall(&mut a, 1.0);
            save(&mut a, false);
            let first = log.borrow().kept[0].0;
            answer(&log, Ok("14:32".into()));
            frame(&mut a, vec![]);
            assert!(a.web_keep.as_ref().unwrap().holds(a.ed.revision), "the last copy is complete");
            log.borrow_mut().events.push(Event::Kept(first, early));
            frame(&mut a, vec![]);
            assert!(a.autosave_label().0.contains("14:32"), "the earlier one changes nothing");
            assert!(!leaving(&mut a));
        }
    }

    /// The copy before the failed one is still stored: it must not be offered once more.
    #[test]
    fn a_real_file_drops_the_copies_though_the_last_one_failed() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        answer(&log, Err(Why::Full));
        frame(&mut a, vec![]);
        assert!(!a.web_keep.as_ref().unwrap().any());
        save(&mut a, true);
        for _ in 0..3 {
            frame(&mut a, vec![]);
        }
        assert_eq!(log.borrow().forgot, [None], "once");
    }

    #[test]
    fn a_copy_that_lands_after_the_file_was_saved_goes_too() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        wall(&mut a, 1.0);
        save(&mut a, false);
        answer(&log, Ok("14:33".into()));
        frame(&mut a, vec![]);
        save(&mut a, true);
        frame(&mut a, vec![]);
        assert_eq!(log.borrow().forgot, [None]);
        let first = log.borrow().kept[0].0;
        log.borrow_mut().events.push(Event::Kept(first, Ok("14:32".into())));
        for _ in 0..3 {
            frame(&mut a, vec![]);
        }
        assert_eq!(log.borrow().forgot, [None, None], "the late one as well, then nothing more");
    }

    #[test]
    fn only_the_copy_that_was_downloaded_is_marked() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        now(&mut a);
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        save(&mut a, false);
        let ids: Vec<u64> = log.borrow().kept.iter().map(|k| k.0).collect();
        assert_eq!((ids.len(), &log.borrow().handed), (1, &ids), "the copy there was is the downloaded state");
        wall(&mut a, 1.0);
        now(&mut a);
        assert_eq!((log.borrow().kept.len(), log.borrow().handed.len()), (2, 1), "later work is in no download");
        save(&mut a, false);
        let on_its_way = log.borrow().kept[1].0;
        assert_eq!(log.borrow().handed, [ids[0], on_its_way]);
        wall(&mut a, 2.0);
        save(&mut a, true);
        assert_eq!(log.borrow().handed.len(), 2, "a real file is no download");
    }

    /// (`session`, `at`) of what goes, and whether the person is told.
    fn goes(heads: &[Head], need: u64, live: &[&str], stamps: &[(&str, &str)]) -> Vec<(String, f64, bool)> {
        let free = |s: &str| !live.contains(&s);
        let seen = |what: &str, key: &str| stamps.iter().any(|s| s.0 == what && s.1 == key);
        let list = room(heads, need, "me", &["opened".into()], &free, &seen);
        list.into_iter().map(|(h, told)| (h.session, h.at, told)).collect()
    }

    #[test]
    fn a_full_storage_gives_up_downloaded_work_first() {
        let sized = |s: &str, at: f64| Head { bytes: 10, ..head(s, at) };
        let heads = [
            sized("me", 90.0),
            sized("me", 80.0),
            sized("unsaved", 1.0),
            sized("unsaved", 2.0),
            sized("b", 30.0),
            sized("a", 20.0),
            sized("a", 10.0),
            sized("edited", 3.0),
            sized("edited", 4.0),
            sized("tab", 5.0),
            sized("opened", 6.0),
            sized("odd", 7.0),
        ];
        let key = |s: &str, at: f64| head(s, at).key();
        let got = [key("a", 20.0), key("b", 30.0), key("edited", 3.0), key("tab", 5.0), key("opened", 6.0), key("odd", 7.0), key("me", 90.0)];
        let mut stamps: Vec<(&str, &str)> = got.iter().map(|k| (GOT, k.as_str())).collect();
        stamps.push((TOLD, got[5].as_str()));
        let live = ["me", "tab", "opened"];
        let goes_for = |need: u64| goes(&heads, need, &live, &stamps);
        let all = [
            ("edited", 3.0, true),
            ("a", 10.0, true),
            ("a", 20.0, true),
            ("b", 30.0, true),
            ("me", 80.0, false),
            ("opened", 6.0, true),
            ("me", 90.0, true),
        ]
        .map(|(s, at, told)| (s.to_string(), at, told));
        assert_eq!(goes_for(1), all[..1], "the oldest downloaded state, and no more than is needed");
        assert_eq!(goes_for(25), all[..3]);
        assert_eq!(goes_for(70), all, "never the newest of unsaved or edited work, another tab's, a damaged one");
        assert_eq!(goes_for(71), [all[4].clone()], "nothing downloaded goes in vain");
        assert_eq!(goes(&heads, 1, &live, &[]), [all[4].clone()], "without a download only the older one of this page");
        assert!(goes(&heads[2..], 1, &live, &[]).is_empty());
    }

    #[test]
    fn the_person_is_told_which_copies_made_room() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        wall(&mut a, 0.0);
        save(&mut a, false);
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().any());
        let one = Stored { key: "a/1".into(), when: "12:00".into(), name: Some("House.ddc".into()) };
        let two = Stored { key: "b/1".into(), when: "13:00".into(), name: None };
        log.borrow_mut().events.push(Event::Gone(vec![one.clone()], false));
        frame(&mut a, vec![]);
        assert!(a.web_keep.as_ref().unwrap().any(), "this page's own copy is still there");
        log.borrow_mut().events.push(Event::Gone(vec![one, two], true));
        frame(&mut a, vec![]);
        assert!(!a.web_keep.as_ref().unwrap().any(), "now it is not");
        let said = |time: &str| {
            let want = a.sh.cat.tf("web_keep.gone", &[("time", time)]);
            a.sh.toasts.live.iter().filter(|t| t.text == want).count()
        };
        assert_eq!((said("12:00 (House.ddc)"), said("12:00 (House.ddc), 13:00")), (1, 1));
    }

    const NOW: f64 = 100.0 * 86_400_000.0;
    fn days(n: f64) -> f64 {
        NOW - n * 86_400_000.0
    }

    #[test]
    fn copies_that_cannot_be_opened_go_after_the_question_and_its_time() {
        let odd = "odd/1".to_string();
        let newer = format!("next/{:015.0}", days(31.0));
        let young = format!("next/{:015.0}", days(29.0));
        let all = Listed { own: vec![], newer: vec![newer.clone(), young.clone()], broken: vec![odd.clone()] };
        let sifted = |stamps: &[(&str, &str, f64)]| {
            let at = |w: &str, k: &str| stamps.iter().find(|s| s.0 == w && s.1 == k).map(|s| s.2);
            sift(&all, &|_| true, &at, NOW)
        };
        let bad = |s: &Sifted| s.bad.iter().map(|(b, asked)| (b.key.clone(), *asked)).collect::<Vec<_>>();
        let s = sifted(&[]);
        assert_eq!(bad(&s), [(odd.clone(), false), (newer.clone(), false)], "both are asked about");
        assert_eq!((&s.aged, &s.newer), (&vec![newer.clone()], &vec![young.clone()]), "a young one is only announced");
        assert!(s.drop.is_empty(), "nothing goes unasked, however old");
        let s = sifted(&[(TOLD, &odd, days(29.0)), (LEFT, &newer, days(29.0)), (NEWER, &young, days(1.0))]);
        assert_eq!(bad(&s), [(odd.clone(), true), (newer.clone(), true)], "listed, not asked about again");
        assert!(s.drop.is_empty() && s.newer.is_empty());
        let s = sifted(&[(TOLD, &odd, days(31.0)), (LEFT, &newer, days(31.0))]);
        assert_eq!(s.drop, [odd.clone(), newer.clone()]);
        assert!(s.bad.is_empty());
        let s = sifted(&[(NO, "odd", days(1.0))]);
        assert_eq!(bad(&s)[0], (odd.clone(), true));
        let s = sifted(&[(NO, "odd", days(31.0))]);
        assert_eq!(bad(&s)[0], (odd, false), "an answer about the session is not one about this copy");
        let none = sift(&all, &|_| false, &|_, _| Some(0.0), NOW);
        assert_eq!(none, Sifted::default(), "pages that are open");
    }

    /// Also a time nobody can read or one in the future comes to an end.
    #[test]
    fn a_newer_copy_without_a_time_counts_from_its_announcement() {
        for key in ["next/seven".to_string(), format!("next/{:015.0}", days(-400.0))] {
            let all = Listed { newer: vec![key.clone()], ..Default::default() };
            let said = |t: Option<f64>| sift(&all, &|_| true, &|w: &str, _: &str| t.filter(|_| w == NEWER), NOW);
            assert_eq!(said(None).newer, [key.clone()]);
            assert_eq!(said(Some(days(29.0))), Sifted::default());
            assert_eq!(said(Some(days(31.0))).aged, [key]);
        }
    }

    #[test]
    fn work_goes_after_thirty_days_and_a_put_by_copy_after_its_question() {
        let of = |s: &str, d: f64| head(s, days(d));
        let own = vec![of("old", 31.0), of("a", 3.0), of("b", 2.0), of("no", 5.0), of("bad", 29.0), of("late", 40.0), of("said", 50.0)];
        let all = Listed { own, ..Default::default() };
        let stamps = [
            (NO, "no".to_string(), days(1.0)),
            (TOLD, of("bad", 29.0).key(), days(1.0)),
            (TOLD, of("late", 40.0).key(), days(20.0)),
            (LEFT, of("said", 50.0).key(), days(20.0)),
        ];
        let at = |w: &str, k: &str| stamps.iter().find(|s| s.0 == w && s.1 == k).map(|s| s.2);
        let s = sift(&all, &|_| true, &at, NOW);
        assert_eq!(s.found, [of("b", 2.0), of("a", 3.0), of("said", 50.0)], "newest first; one left for a newer page is offered by it");
        assert_eq!(s.bad.iter().map(|b| b.0.key.clone()).collect::<Vec<_>>(), [of("bad", 29.0).key(), of("late", 40.0).key()]);
        assert_eq!(s.drop, [of("old", 31.0).key()]);
    }

    #[test]
    fn deleting_one_copy_leaves_its_neighbours() {
        let hit = |prefix: &str, store: usize, key: &str| {
            let (from, to) = &spans(prefix)[store];
            key >= from.as_str() && key <= to.as_str()
        };
        assert!(hit("odd/1", 0, "odd/1") && hit("odd/1", 1, "odd/1/000000"));
        assert!(!hit("odd/1", 0, "odd/12") && !hit("odd/1", 1, "odd/12/000000"));
        assert!(hit("odd/", 0, "odd/12") && hit("odd/", 1, "odd/12/000000") && !hit("odd/", 0, "odder/1"));
    }

    #[test]
    fn an_old_copy_of_a_newer_page_is_asked_about_and_can_be_left() {
        let next = Stored { key: "next/1".into(), when: "14:32".into(), name: None };
        let (mut a, log) = app(vec![]);
        log.borrow_mut().events.insert(0, Event::Unreadable(vec![(next.clone(), false)]));
        log.borrow_mut().events.insert(0, Event::Aged(vec![next.key.clone()]));
        frame(&mut a, vec![]);
        log.borrow_mut().events.push(Event::Raw(Some(b"rest".to_vec())));
        let want = a.sh.cat.tf("web_keep.aged", &[("time", "14:32")]);
        assert_eq!(a.web_keep.as_ref().unwrap().says(&a.sh.cat, &next), want, "it is not called damaged");
        crate::web_files::play(true);
        crate::web_files::downloaded();
        click(&mut a, "complib.card.download");
        let got = crate::web_files::downloaded();
        crate::web_files::play(false);
        assert_eq!(got, [("project-newer.ddc".to_string(), b"rest".to_vec())]);
        assert_eq!(log.borrow().left, ["next/1"]);
        assert!(log.borrow().told.is_empty(), "a page that can read it still offers it");
        a.web_keep.as_mut().unwrap().review(0);
        frame(&mut a, vec![]);
        log.borrow_mut().events.push(Event::Raw(Some(b"rest".to_vec())));
        click(&mut a, "web_keep.discard");
        assert!(log.borrow().forgot.is_empty(), "asked once more");
        click(&mut a, "cmd.mod.delete.tile");
        assert_eq!(log.borrow().forgot, [Some("next/1".to_string())]);
    }

    /// The texts name the time in words.
    #[test]
    fn the_limit_in_the_texts_is_the_one_in_the_code() {
        assert_eq!(MAX_AGE_MS, 30.0 * 86_400_000.0);
        let c = Catalog::new(ddc_ui::Lang::En);
        assert!(c.t("web_keep.limit").contains("30") && c.t("web_keep.aged").contains("30"));
    }

    #[test]
    fn a_note_typed_while_the_assistant_writes_stays_in_its_box() {
        let (mut a, _log) = app(vec![]);
        frame(&mut a, vec![]);
        crate::annot_text::cancel(&mut a.ed);
        crate::annot_text::arm(&mut a.ed, crate::annot_text::Kind::Text, ddc_ui::Lang::En);
        a.ed.handle(crate::wall_tool::Event::Click(v2(1.0, 1.0)));
        crate::annot_text::test_buffer("Beam over");
        crate::ai::apply_job::set_away_for_test(true);
        let asked = leaving(&mut a);
        crate::ai::apply_job::set_away_for_test(false);
        assert!(asked);
        assert!(crate::annot_text::busy(), "the box is open with its text");
        assert!(leaving(&mut a));
        let notes = a.ed.model.annos(ddc_model::AnnoView::Plan(a.ed.level)).unwrap();
        assert_eq!(notes.len(), 1, "taken in once the model is back");
    }

    /// Placed drawings do not move the model revision: the copy before them is not current.
    #[test]
    fn a_drawing_placed_after_the_copy_is_copied_and_asked_about() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        crate::drawing::store::frame(&mut a);
        wall(&mut a, 0.0);
        now(&mut a);
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        assert!(!leaving(&mut a), "the copy holds everything");
        let rev = a.ed.revision;
        let plan = ddc_io::drawing_model::fixture::sample_plan(0);
        a.plan.drawings.add(&plan, "d1", None, 1, None, crate::drawing::Origin::AsIs, v2(2.0, 3.0));
        crate::drawing::store::frame(&mut a);
        assert_eq!(a.ed.revision, rev, "no model revision moved");
        assert!(leaving(&mut a), "the copy lacks the drawing");
        assert_eq!(log.borrow().kept.len(), 2);
        let m = ddc_model::Model::from_bytes(&log.borrow().kept[1].1).unwrap();
        assert_eq!(m.underlay_totals().unwrap().0, 1, "the new copy holds it");
        answer(&log, Ok("14:33".into()));
        frame(&mut a, vec![]);
        assert!(!leaving(&mut a));
    }

    #[test]
    fn a_copy_that_could_not_take_the_drawings_still_asks() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        crate::drawing::store::frame(&mut a);
        let plan = ddc_io::drawing_model::fixture::sample_plan(0);
        a.plan.drawings.add(&plan, "d1", None, 1, None, crate::drawing::Origin::AsIs, v2(2.0, 3.0));
        crate::drawing::store::frame(&mut a);
        crate::drawing::store::FAIL_WRITE.with(|f| f.set(true));
        now(&mut a);
        crate::drawing::store::FAIL_WRITE.with(|f| f.set(false));
        answer(&log, Ok("14:32".into()));
        frame(&mut a, vec![]);
        assert!(leaving(&mut a));
    }

    #[test]
    fn a_note_still_being_typed_is_copied_and_asked_about() {
        let (mut a, log) = app(vec![]);
        frame(&mut a, vec![]);
        crate::annot_text::cancel(&mut a.ed);
        crate::annot_text::arm(&mut a.ed, crate::annot_text::Kind::Text, ddc_ui::Lang::En);
        a.ed.handle(crate::wall_tool::Event::Click(v2(1.0, 1.0)));
        crate::annot_text::test_buffer("Beam over");
        assert!(leaving(&mut a), "the note is in no complete copy yet");
        let m = ddc_model::Model::from_bytes(&log.borrow().kept.last().unwrap().1).unwrap();
        let notes = m.annos(ddc_model::AnnoView::Plan(a.ed.level)).unwrap();
        assert!(notes.iter().any(|n| matches!(&n.shape, ddc_model::AnnoShape::Text(t) if t.text == "Beam over")));
    }

    #[test]
    fn typed_values_of_an_open_window_are_asked_about() {
        use crate::project_ui::drafts;
        let (mut a, _log) = app(vec![]);
        drafts::discard_all();
        frame(&mut a, vec![]);
        assert!(!leaving(&mut a), "nothing to lose");
        crate::data_ui::seed_draft_for_test(&a.ed);
        assert!(!a.ed.is_dirty(), "the project itself is clean");
        assert!(leaving(&mut a), "no copy holds a draft");
        drafts::discard_all();
        assert!(!leaving(&mut a));
    }
}
