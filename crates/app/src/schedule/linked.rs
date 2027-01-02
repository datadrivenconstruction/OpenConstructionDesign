// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rows of linked models in a project schedule. A loaded link is a project file in the link
//! cache; its category tables are built by the same functions as the host's, from a copy in
//! memory: the cache file is never written. A file is read once and again only when its name,
//! size or date changes; one that cannot be read is not tried again before that either.
//!
//! On screen ([`live`]) a thread reads and the last read rows stay, marked. Everywhere else
//! (print, PDF, DWG, files) the caller gets complete rows: it asks [`Ready`] first or waits.

use super::{build_scope, col, tl, Cat, Edit, Kind, Scope, Table, Val};
use crate::editor::Editor;
use crate::jobs::{JobView, Progress, Watch};
use crate::units::{precision, Look, Units};
use ddc_model::Model;
use ddc_ui::i18n::Lang;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use web_time::{Instant, SystemTime};

/// Key of the column that names the linked model; empty for the project's own elements.
pub const KEY: &str = "link";

/// Above this many tables those of other projects are dropped.
const KEEP: usize = 64;
/// How often the screen looks at the dates of the files.
const LOOK_EVERY: Duration = Duration::from_secs(1);

const TITLE: &str = "links.title";
const STAGES: &[&str] = &["job.stage.read", "job.stage.plan"];

/// Size and date of a file.
type Stamp = (u64, Option<SystemTime>);

/// The file a table was read from, as it was then.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    file: PathBuf,
    stamp: Stamp,
}

/// One table of one link; the file behind it may change.
#[derive(Clone, Debug, PartialEq)]
struct Slot {
    dir: PathBuf,
    link: i64,
    cat: Cat,
    lang: Lang,
    units: Units,
    precision: (usize, usize),
}

enum State {
    Ready,
    /// By the thread with this reporter.
    Reading(Arc<Progress>),
    Stopped,
    Bad,
    /// Asked for again after a stop.
    Again,
}

struct Entry {
    slot: Slot,
    source: Source,
    state: State,
    /// The last table read, maybe from an older `source`.
    good: Option<Arc<Table>>,
}

/// One file for the reading thread.
#[derive(Clone)]
struct Task {
    source: Source,
    name: String,
    slots: Vec<Slot>,
}

struct Load {
    watch: Watch,
    queue: VecDeque<Task>,
    /// The link being read.
    now: String,
    /// Tables done and asked for since the thread began.
    done: u64,
    total: u64,
}

struct Shared {
    entries: Vec<Entry>,
    load: Option<Load>,
    /// Grows with every change a schedule can show.
    turn: u64,
    #[cfg(test)]
    reads: Vec<PathBuf>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    entries: Vec::new(),
    load: None,
    turn: 0,
    #[cfg(test)]
    reads: Vec::new(),
});

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn entry(&mut self, slot: &Slot) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.slot == *slot)
    }

    fn set(&mut self, slot: &Slot, source: &Source, state: State) {
        match self.entry(slot) {
            Some(e) => (e.source, e.state) = (source.clone(), state),
            None => self.entries.push(Entry { slot: slot.clone(), source: source.clone(), state, good: None }),
        }
    }

    /// Ends every table `ctl` still owes with what `state` makes.
    fn end(&mut self, ctl: &Arc<Progress>, state: fn() -> State) {
        if self.load.as_ref().is_some_and(|l| Arc::ptr_eq(&l.watch.ctl, ctl)) {
            self.load = None;
        }
        for e in &mut self.entries {
            if matches!(&e.state, State::Reading(c) if Arc::ptr_eq(c, ctl)) {
                e.state = state();
            }
        }
        self.turn += 1;
    }

    /// All tables of one file at once: a schedule never mixes two states of a model.
    fn put(&mut self, task: &Task, got: Option<Vec<Table>>, by: Option<&Arc<Progress>>) {
        let mut got = got.map(Vec::into_iter);
        for slot in &task.slots {
            let table = got.as_mut().and_then(Iterator::next);
            if let Some(ctl) = by {
                // stopped, or the file changed meanwhile: this result is not wanted any more
                let mine = self.entry(slot).is_some_and(|e| {
                    e.source == task.source && matches!(&e.state, State::Reading(c) if Arc::ptr_eq(c, ctl))
                });
                if !mine {
                    continue;
                }
            }
            self.set(slot, &task.source, if table.is_some() { State::Ready } else { State::Bad });
            if let Some(e) = self.entry(slot) {
                e.good = table.map(Arc::new);
            }
        }
        self.turn += 1;
    }
}

/// A linked model's table of one category.
pub struct Part {
    pub link: i64,
    pub table: Table,
}

/// Names of links by what became of them; all but `stale` ones have no rows in `parts`.
#[derive(Default)]
pub struct Linked {
    pub parts: Vec<Part>,
    /// Not loaded in the project.
    pub missing: Vec<String>,
    /// The file is there but could not be read.
    pub unread: Vec<String>,
    /// The person stopped the reading; rows of the last reading may stand.
    pub stopped: Vec<String>,
    /// Read for the first time.
    pub reading: Vec<String>,
    /// Read again; the rows are of the last reading.
    pub stale: Vec<String>,
}

/// Whether paper can be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    Yes,
    Reading,
    Stopped,
}

impl Linked {
    pub fn ready(&self) -> Ready {
        match (self.reading.is_empty() && self.stale.is_empty(), self.stopped.is_empty()) {
            (false, _) => Ready::Reading,
            (true, false) => Ready::Stopped,
            (true, true) => Ready::Yes,
        }
    }
}

thread_local! {
    /// Inside [`live`]: whether a schedule asked for linked models.
    static LIVE: Cell<Option<bool>> = const { Cell::new(None) };
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Schedules built in `f` do not wait for linked models; the flag: `f` asked for some.
pub fn live<R>(f: impl FnOnce() -> R) -> (R, bool) {
    struct Back(Option<bool>);
    impl Drop for Back {
        fn drop(&mut self) {
            LIVE.with(|l| l.set(self.0));
        }
    }
    let back = Back(LIVE.with(|l| l.replace(Some(false))));
    let r = f();
    let asked = LIVE.with(Cell::get).unwrap_or(false);
    drop(back);
    (r, asked)
}

fn is_live() -> bool {
    LIVE.with(|l| {
        let on = l.get().is_some();
        if on {
            l.set(Some(true));
        }
        on
    })
}

/// What a picture with linked rows was made from; another value: make it again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    turn: u64,
    files: Vec<(i64, String, String, Option<Stamp>)>,
}

/// Makes a [`Mark`] every frame; the disk is asked once in [`LOOK_EVERY`].
#[derive(Default)]
pub struct Seen {
    at: Option<Instant>,
    files: Vec<(i64, String, String, Option<Stamp>)>,
}

impl Seen {
    pub fn mark(&mut self, ed: &Editor) -> Mark {
        let links = ed.model.links().unwrap_or_default();
        let same = links.len() == self.files.len()
            && links.iter().zip(&self.files).all(|(l, f)| (l.id, &l.name, &l.cache) == (f.0, &f.1, &f.2));
        if !same || self.at.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
            let dir = home(ed);
            let stamp = |cache: &str| source(dir.as_deref(), cache).map(|s| s.stamp);
            let files = links.into_iter().map(|l| {
                let at = stamp(&l.cache);
                (l.id, l.name, l.cache, at)
            });
            self.files = files.collect();
            self.at = Some(Instant::now());
        }
        Mark { turn: shared().turn, files: self.files.clone() }
    }
}

/// Counts what changed in the read tables: a caller that waits asks again only then.
pub fn turn() -> u64 {
    shared().turn
}

/// Until the guard goes, a project without a path (a copy for a worker) reads the links of
/// `file`; the outer of two guards counts.
pub fn home_of(file: Option<&Path>) -> HomeGuard {
    let old = HOME.with(|h| h.borrow().clone());
    let new = old.clone().or_else(|| file.map(Path::to_path_buf));
    HOME.with(|h| h.replace(new));
    HomeGuard(old)
}

#[must_use]
pub struct HomeGuard(Option<PathBuf>);

impl Drop for HomeGuard {
    fn drop(&mut self) {
        HOME.with(|h| h.replace(self.0.take()));
    }
}

/// The folder of the read links.
fn home(ed: &Editor) -> Option<PathBuf> {
    let file = ed.project.path().map(Path::to_path_buf).or_else(|| HOME.with(|h| h.borrow().clone()));
    file.map(|f| crate::links_ui::cache::dir_for(&f))
}

fn source(dir: Option<&Path>, cache: &str) -> Option<Source> {
    // the name comes from the project file: nothing outside the cache folder is read
    if cache.is_empty() || Path::new(cache).file_name().is_none_or(|n| n != cache) {
        return None;
    }
    let file = dir?.join(cache);
    let m = std::fs::metadata(&file).ok().filter(std::fs::Metadata::is_file)?;
    Some(Source { stamp: (m.len(), ddc_model::wtime::modified(&m).ok()), file })
}

/// The tables of `cats` from every link of `ed`'s model, whole building. Inside [`live`] a
/// thread reads what is new; elsewhere this waits for it.
pub fn tables(ed: &Editor, cats: &[Cat], lang: Lang) -> Linked {
    let wait = !is_live();
    let mut out = Linked::default();
    let links = ed.model.links().unwrap_or_default();
    if links.is_empty() {
        return out;
    }
    let dir = home(ed);
    if let Some(d) = &dir {
        let mut s = shared();
        if s.entries.len() > KEEP {
            s.entries.retain(|e| e.slot.dir == *d || matches!(e.state, State::Reading(_)));
        }
    }
    for l in links {
        let Some((dir, source)) = dir.as_ref().and_then(|d| Some((d, source(Some(d), &l.cache)?))) else {
            out.missing.push(l.name);
            continue;
        };
        let slot = |&cat: &Cat| Slot { dir: dir.clone(), link: l.id, cat, lang, units: ed.tool.units, precision: precision() };
        let task = Task { source, name: l.name.clone(), slots: cats.iter().map(slot).collect() };
        settle(&task, wait);
        collect(&task, l.id, lang, wait, &mut out);
    }
    out
}

/// Starts or does what `task` still lacks.
fn settle(task: &Task, wait: bool) {
    loop {
        let (mut need, mut busy) = (vec![], false);
        {
            let mut s = shared();
            // one table failed on this file: the others would too
            let bad = s.entries.iter().any(|e| e.source == task.source && matches!(e.state, State::Bad));
            for slot in &task.slots {
                match s.entry(slot).filter(|e| e.source == task.source).map(|e| &e.state) {
                    Some(State::Reading(_)) => busy = true,
                    Some(State::Ready | State::Bad) => {}
                    _ if bad => s.set(slot, &task.source, State::Bad),
                    Some(State::Stopped) if !wait => {}
                    _ => need.push(slot.clone()),
                }
            }
        }
        let want = !need.is_empty();
        let part = Task { slots: need, ..task.clone() };
        if !wait {
            if want {
                start(part);
            }
            return;
        }
        if want {
            let got = read(&part, None);
            // a cancelled kernel leaves half a table: the caller is stopping, nothing is kept
            if ddc_geom::cancel::current().is_some_and(|t| t.is_cancelled()) {
                return;
            }
            shared().put(&part, got, None);
        } else if busy {
            // in the page no other thread reads it, so waiting would never end
            #[cfg(target_arch = "wasm32")]
            return;
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::sleep(Duration::from_millis(5));
        } else {
            return;
        }
    }
}

fn collect(task: &Task, link: i64, lang: Lang, wait: bool, out: &mut Linked) {
    let (mut reading, mut stopped, mut bad) = (false, false, false);
    let mut good = vec![];
    {
        let mut s = shared();
        for slot in &task.slots {
            let Some(e) = s.entry(slot) else {
                stopped = true;
                continue;
            };
            match e.state {
                State::Ready if e.source == task.source => {}
                State::Bad if e.source == task.source => bad = true,
                State::Reading(_) => reading = true,
                _ => stopped = true,
            }
            good.extend(e.good.clone());
        }
    }
    // all categories or none: half a model in a sum would look like a whole one
    let old = good.len() == task.slots.len();
    let name = task.name.clone();
    let rows = match (bad, reading, stopped) {
        (true, ..) => {
            out.unread.push(name);
            false
        }
        (_, true, _) => {
            let list = if old { &mut out.stale } else { &mut out.reading };
            list.push(name);
            old && !wait
        }
        (_, _, true) => {
            out.stopped.push(name);
            old && !wait
        }
        _ => old,
    };
    if rows {
        out.parts.extend(good.iter().map(|t| Part { link, table: named(t, &task.name, lang) }));
    }
}

/// Hands `task` to the reading thread, which starts when none runs.
fn start(task: Task) {
    let (ctl, new) = {
        let mut s = shared();
        let new = s.load.is_none();
        let load = s.load.get_or_insert_with(|| Load {
            watch: Watch::new(TITLE, Progress::new()),
            queue: VecDeque::new(),
            now: task.name.clone(),
            done: 0,
            total: 0,
        });
        let ctl = load.watch.ctl.clone();
        if new {
            ctl.phase(STAGES[0], 0.0, 1.0);
        }
        load.total += task.slots.len() as u64;
        ctl.set_total(load.total);
        load.queue.push_back(task.clone());
        for slot in &task.slots {
            s.set(slot, &task.source, State::Reading(ctl.clone()));
        }
        (ctl, new)
    };
    if !new {
        return;
    }
    let (look, mine, lost) = (Look::now(), ctl.clone(), ctl.clone());
    let made = crate::jobs::spawn_guarded(
        "link-schedule",
        move || {
            let _look = look.enter();
            ddc_geom::cancel::scope(&mine.token(), || work(&mine));
        },
        move |_| {
            let mut s = shared();
            // the file that broke the thread is not tried again; those behind it can be
            let left = s.load.as_mut().filter(|l| Arc::ptr_eq(&l.watch.ctl, &lost)).map(|l| std::mem::take(&mut l.queue));
            for t in left.unwrap_or_default() {
                for slot in &t.slots {
                    s.set(slot, &t.source, State::Stopped);
                }
            }
            s.end(&lost, || State::Bad);
        },
    );
    if made.is_err() {
        shared().end(&ctl, || State::Stopped);
    }
}

/// The reading thread: file after file until the queue is empty or stopped.
fn work(ctl: &Arc<Progress>) {
    loop {
        let task = {
            let mut s = shared();
            let Some(l) = s.load.as_mut().filter(|l| Arc::ptr_eq(&l.watch.ctl, ctl)) else { return };
            match l.queue.pop_front() {
                Some(t) => {
                    l.now.clone_from(&t.name);
                    t
                }
                None => {
                    s.load = None;
                    return;
                }
            }
        };
        let got = read(&task, Some(ctl));
        if ctl.is_cancelled() {
            return;
        }
        shared().put(&task, got, Some(ctl));
    }
}

/// The stage and the tables done of all.
fn tell(ctl: &Arc<Progress>, stage: &'static str, name: &str, done: u64) {
    let counts = {
        let mut s = shared();
        s.load.as_mut().filter(|l| Arc::ptr_eq(&l.watch.ctl, ctl)).map(|l| {
            l.done += done;
            (l.done, l.total)
        })
    };
    let Some((done, total)) = counts else { return };
    if ctl.stage() != stage {
        ctl.phase(stage, 0.0, 1.0);
    }
    ctl.set_detail(name);
    ctl.set_total(total);
    ctl.set(done);
}

/// Tests: the reading thread stands still while set.
#[cfg(test)]
pub(crate) static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Every table of `task`; `None`: the file cannot be read.
fn read(task: &Task, ctl: Option<&Arc<Progress>>) -> Option<Vec<Table>> {
    #[cfg(test)]
    shared().reads.push(task.source.file.clone());
    let say = |stage, done| {
        if let Some(c) = ctl {
            tell(c, stage, &task.name, done);
        }
    };
    say(STAGES[0], 0);
    #[cfg(test)]
    while HOLD.load(std::sync::atomic::Ordering::SeqCst) && ctl.is_some_and(|c| !c.is_cancelled()) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let ed = open(&task.source.file, task.slots.first()?.units).ok()?;
    let mut out = vec![];
    say(STAGES[1], 0);
    for s in &task.slots {
        if ctl.is_some_and(|c| c.is_cancelled()) {
            return None;
        }
        out.push(build_scope(&ed, s.cat, s.lang, &Scope::Building));
        say(STAGES[1], 1);
    }
    Some(out)
}

/// The reading thread for the list of tasks.
pub fn view() -> Option<JobView> {
    let s = shared();
    let l = s.load.as_ref()?;
    Some(l.watch.view(STAGES, None))
}

/// One line for a window that waits: the link, tables done of all, the time.
pub fn view_line(ru: bool) -> Option<String> {
    let (v, name) = {
        let s = shared();
        let l = s.load.as_ref()?;
        (l.watch.view(STAGES, None), l.now.clone())
    };
    let text = crate::tr_lang(ru, "schm.links.reading", &[("n", &name)]);
    Some(format!("{text} \u{b7} {}/{} \u{b7} {}", v.counts.0, v.counts.1, crate::jobs::clock(v.elapsed)))
}

/// Cancel: what is not read yet stays out until [`again`] or a change of the file.
pub fn stop() {
    let mut s = shared();
    let Some(ctl) = s.load.as_ref().map(|l| l.watch.ctl.clone()) else { return };
    ctl.cancel();
    s.end(&ctl, || State::Stopped);
}

/// Stopped readings are wanted again.
pub fn again() {
    let mut s = shared();
    let mut any = false;
    for e in s.entries.iter_mut().filter(|e| matches!(e.state, State::Stopped)) {
        e.state = State::Again;
        any = true;
    }
    s.turn += u64::from(any);
}

/// The file is read into memory: nothing can write it, and nothing is left behind.
fn open(file: &Path, units: Units) -> Result<Editor, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
    ed.model = Model::project_from_bytes(&bytes).map_err(|e| e.to_string())?;
    ed.tool.units = units;
    ed.reload().map_err(|e| e.to_string())?;
    if let Some(l) = ed.levels().first() {
        ed.level = l.0;
        ed.reload().map_err(|e| e.to_string())?;
    }
    Ok(ed)
}

/// `t` with the column that names its model.
pub fn named(t: &Table, name: &str, lang: Lang) -> Table {
    let mut t = t.clone();
    t.cols.push(col(KEY, tl(lang, "schm.links.col"), Kind::Text, Edit::No));
    t.rows.iter_mut().for_each(|r| r.vals.push(Val::T(name.to_string())));
    t
}

/// Parameter numbers are the model's own: a parameter of the link stands in the host's column of
/// the same name and kind; one the host does not have loses its key, so no column shows it.
pub fn match_params(t: &mut Table, host: &Table) {
    let own = |k: &str| k.starts_with("p:");
    let mut taken: Vec<&str> = vec![];
    for c in t.cols.iter_mut().filter(|c| own(&c.key)) {
        let same = host
            .cols
            .iter()
            .find(|h| own(&h.key) && h.title == c.title && h.kind == c.kind && !taken.contains(&h.key.as_str()));
        c.key = match same {
            Some(h) => {
                taken.push(&h.key);
                h.key.clone()
            }
            None => Default::default(),
        };
    }
}

#[cfg(test)]
#[path = "linked_tests.rs"]
pub(crate) mod tests;
