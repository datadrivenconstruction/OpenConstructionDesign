// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an ERP gives back about the model: read strictly (`doc`), kept beside the model
//! (`store`), shown as a list and as colours in the views (`state`, `win`). The model itself
//! is never changed and nothing is sent.

pub mod doc;
pub mod fetch;
pub mod state;
pub mod store;
#[cfg(test)]
pub(crate) mod tests;
mod win;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use crate::ai::rows::{self, key_of};
use crate::ai::sets::Key;
use crate::ai::view_state;
use crate::ai::view_tools::{Legend, ViewCmd};
use crate::editor::Editor;
use crate::query::Row;
use crate::shell::EditorApp;
use doc::{Refusal, Revision};
use state::{Line, Lines, View};
use store::Kept;

pub use win::section;

/// What a worker brings back.
enum Msg {
    /// An answer, and what went wrong with keeping it beside the model.
    Taken(Kept, Option<String>),
    /// File name and reason.
    Refused(String, Refusal),
    Kept(Option<String>),
    Revisions(Result<Vec<Revision>, String>),
    Revision(Result<Revision, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    File,
    Erp,
}

struct Job {
    what: Busy,
    /// Model the work was started for.
    model: u64,
    rx: Receiver<Msg>,
}

/// The lines of the view on screen and which of them the filter lets through.
#[derive(Default)]
struct Shown {
    of: (u64, View, Option<String>, String),
    lines: Option<Rc<Lines>>,
    visible: Vec<usize>,
    counts: Vec<usize>,
}

type Present = Rc<HashMap<String, Vec<Key>>>;

#[derive(Default)]
pub struct State {
    open: bool,
    model: u64,
    path: Option<PathBuf>,
    /// ERP address of the folder the model lies in.
    base: Option<String>,
    /// Keys of a test; the key store of the system when there is none.
    #[cfg(feature = "link")]
    keys: Option<Arc<dyn ddc_link::TokenStore>>,
    kept: Option<Kept>,
    /// What the answer says about each element it names ([`badge`]).
    marks: HashMap<String, (View, usize)>,
    /// The kept answer could not be written beside the model.
    unsaved: Option<String>,
    refused: Option<(String, Refusal)>,
    failed: Option<String>,
    job: Option<Job>,
    /// A save that came while a job ran.
    write_due: bool,
    revisions: Vec<Revision>,
    /// Picked revision of the view of changes.
    revision: Option<String>,
    view: View,
    on: Vec<bool>,
    tint: bool,
    only: bool,
    mine: Option<Arc<Legend>>,
    /// The views show only the listed elements now.
    isolated: bool,
    /// The views carry our colours now.
    coloured: bool,
    pick: Option<usize>,
    /// The picked line was moved by a key or a button: bring it into view.
    reveal: bool,
    /// Moves with every change of what is shown.
    stamp: u64,
    shown: Shown,
    present: Option<(Rc<Vec<Row>>, Present)>,
}

/// Mark of one element, for the properties of the selected one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub sign: &'static str,
    pub text: String,
    pub rgb: [u8; 3],
}

/// What the answer says about one element; the ERP's own verdict before the state of the work.
pub fn badge(app: &EditorApp, el: &ddc_model::ElKey) -> Option<Badge> {
    if app.erp_exchange.marks.is_empty() {
        return None;
    }
    let key = match app.ed.model.element_key(&el.0, el.1).ok()? {
        Some((k, _)) => k,
        None => ddc_model::minted_key(&el.0, el.1),
    };
    let (v, i) = *app.erp_exchange.marks.get(&key)?;
    let (c, cl) = (&app.sh.cat, &v.classes()[i]);
    let [_, r, g, b] = cl.rgb.to_be_bytes();
    Some(Badge {
        sign: cl.sign,
        text: format!("{}: {}", c.t(v.name()), c.t(cl.word)),
        rgb: [r, g, b],
    })
}

/// Every element of the model by the key the ERP knows it under.
pub(crate) fn present(ed: &Editor, all: &[Row]) -> HashMap<String, Vec<Key>> {
    let named = ed.model.element_keys().unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut out: HashMap<String, Vec<Key>> = HashMap::new();
    for k in all.iter().map(key_of) {
        if !seen.insert((k.table(), k.id)) {
            continue;
        }
        let name = match named.get(&(k.table().to_string(), k.id)) {
            Some(n) => n.clone(),
            None => ddc_model::minted_key(k.table(), k.id),
        };
        out.entry(name).or_default().push(k);
    }
    out
}

impl State {
    fn revision(&self) -> Option<&Revision> {
        let id = self.revision.as_deref()?;
        self.revisions.iter().find(|r| r.revision_id == id)
    }

    fn touch(&mut self) {
        self.stamp += 1;
        self.pick = None;
    }

    fn set_view(&mut self, v: View) {
        self.view = v;
        self.on = vec![true; v.classes().len()];
        self.touch();
    }

    /// Puts an answer in, with the revisions it lists.
    fn take(&mut self, k: Kept) {
        self.revisions = k.answer.history.clone().unwrap_or_default();
        self.revisions.sort_by(|a, b| b.number.cmp(&a.number));
        self.revision = self.revisions.first().map(|r| r.revision_id.clone());
        self.marks = state::marks(&k.answer);
        self.kept = Some(k);
        self.refused = None;
        self.touch();
    }

    fn drop_answer(&mut self) {
        self.kept = None;
        self.marks.clear();
        self.unsaved = None;
        (self.tint, self.only) = (false, false);
        self.revisions.clear();
        self.revision = None;
        self.touch();
    }

    /// Revisions read from the ERP take the place of the listed ones; known differences stay.
    fn take_revisions(&mut self, new: Vec<Revision>) {
        let old = std::mem::take(&mut self.revisions);
        self.revisions = new
            .into_iter()
            .map(|mut r| {
                if let Some(o) = old.iter().find(|o| o.revision_id == r.revision_id) {
                    (r.added, r.changed, r.removed) =
                        (o.added.clone(), o.changed.clone(), o.removed.clone());
                    r.comment = r.comment.or_else(|| o.comment.clone());
                }
                r
            })
            .collect();
        if self.revision().is_none() {
            self.revision = self.revisions.first().map(|r| r.revision_id.clone());
        }
        self.touch();
    }

    /// Recomputes the list when the answer, the view, the filter or the language moved.
    fn refresh(&mut self, c: &ddc_ui::Catalog) {
        if self.on.len() != self.view.classes().len() {
            self.on = vec![true; self.view.classes().len()];
        }
        let of = (
            self.stamp,
            self.view,
            self.revision.clone(),
            c.t(self.view.name()),
        );
        if self.shown.lines.is_some() && self.shown.of == of {
            return;
        }
        let lines = match &self.kept {
            Some(k) => state::lines(&k.answer, self.view, self.revision(), c),
            // revisions read from the ERP need no answer
            None => state::changes_of(self.view, self.revision()),
        };
        let mut counts = vec![0; self.on.len()];
        for l in lines.all() {
            counts[l.class] += 1;
        }
        let mut visible: Vec<usize> = (0..lines.all().len())
            .filter(|&i| self.on[lines.all()[i].class])
            .collect();
        visible.sort_by_key(|&i| lines.all()[i].class);
        self.shown = Shown {
            of,
            lines: Some(Rc::new(lines)),
            visible,
            counts,
        };
    }

    fn lines(&self) -> Rc<Lines> {
        self.shown
            .lines
            .clone()
            .unwrap_or_else(|| Rc::new(Lines::Untold))
    }

    fn picked(&self) -> Option<Line> {
        let i = *self.shown.visible.get(self.pick?)?;
        self.lines().all().get(i).cloned()
    }

    fn present(&mut self, ed: &Editor) -> Present {
        let all = rows::rows(ed);
        if let Some((of, p)) = &self.present {
            if Rc::ptr_eq(of, &all) {
                return p.clone();
            }
        }
        let p = Rc::new(present(ed, &all));
        self.present = Some((all, p.clone()));
        p
    }

    fn busy(&self) -> Option<Busy> {
        self.job.as_ref().map(|j| j.what)
    }

    /// Runs `work` on its own thread; one at a time.
    fn start(&mut self, what: Busy, work: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let run = move || {
            let _ = tx.send(work());
        };
        match crate::jobs::spawn_guarded("erp-answer", run, |_| ()) {
            Ok(_) => {
                self.job = Some(Job {
                    what,
                    model: self.model,
                    rx,
                })
            }
            Err(e) => self.failed = Some(e.to_string()),
        }
    }
}

/// Elements of `keys` that are in the model.
fn here(present: &HashMap<String, Vec<Key>>, keys: &[String]) -> Vec<Key> {
    let mut out: Vec<Key> = keys
        .iter()
        .filter_map(|k| present.get(k))
        .flatten()
        .copied()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The colours and the isolation as the window asks for them now.
fn retint(a: &mut EditorApp, s: &mut State) {
    s.refresh(&a.sh.cat);
    let was = s.mine.take().is_some();
    let present = s.present(&a.ed);
    let lines = s.lines();
    let mut keys: Vec<Key> = vec![];
    if s.only {
        let of = state::by_key(lines.all(), &s.on);
        keys.extend(of.keys().filter_map(|k| present.get(*k)).flatten());
        keys.sort();
        keys.dedup();
    }
    // nothing to show alone: everything stays, not an empty view
    let alone = !keys.is_empty();
    // Reset also brings the camera back, so a change of the filter alone goes without it
    if was && (s.isolated && !alone || s.coloured && !s.tint) && view_state::active() {
        view_state::apply(a, &ViewCmd::Reset);
    }
    (s.isolated, s.coloured) = (alone, s.tint);
    if !s.tint && !s.only {
        return;
    }
    let lg = Arc::new(state::legend(
        s.view,
        lines.all(),
        &s.on,
        &present,
        &a.sh.cat,
    ));
    if alone {
        view_state::apply(
            a,
            &ViewCmd::Isolate {
                keys: Arc::new(keys),
                hide: false,
            },
        );
    }
    if s.tint {
        view_state::apply(a, &ViewCmd::Color(lg.clone()));
    }
    s.mine = Some(lg);
}

/// Reset view or another colouring took ours away: the switches say so.
fn follow_view(s: &mut State) {
    let Some(mine) = &s.mine else { return };
    let ours = view_state::legend().is_some_and(|l| Arc::ptr_eq(&l, mine));
    if s.tint && !ours {
        s.tint = false;
        s.only = s.only && view_state::active();
    }
    if s.only && !view_state::active() {
        s.only = false;
    }
    if !s.tint && !s.only {
        s.mine = None;
        (s.isolated, s.coloured) = (false, false);
    }
}

/// Selects the elements of a line and brings them into view.
fn show(a: &mut EditorApp, s: &mut State, keys: &[String]) {
    let keys = here(&s.present(&a.ed), keys);
    if keys.is_empty() {
        return;
    }
    let mut n: HashMap<i64, usize> = HashMap::new();
    let all = rows::rows(&a.ed);
    for r in all
        .iter()
        .filter(|r| keys.binary_search(&key_of(r)).is_ok())
    {
        *n.entry(r.level).or_default() += 1;
    }
    let level = n
        .into_iter()
        .max_by_key(|&(l, n)| (n, std::cmp::Reverse(l)))
        .map(|(l, _)| l);
    let level = level.filter(|l| a.ed.levels().iter().any(|x| x.0 == *l));
    view_state::apply(
        a,
        &ViewCmd::Show {
            keys: Arc::new(keys),
            level,
        },
    );
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Reads the file a person picked; a good answer is written beside the model at once.
fn read_file(s: &mut State, from: PathBuf) {
    if s.job.is_some() {
        return;
    }
    s.refused = None;
    s.failed = None;
    let (old, model) = (s.kept.clone(), s.path.clone());
    s.start(Busy::File, move || {
        let project = model.as_deref().and_then(store::linked_project);
        let taken = store::read(&from).and_then(|k| {
            store::may_replace(old.as_ref(), &k, project.as_deref())?;
            Ok(k)
        });
        match taken {
            Ok(k) => {
                let bad = model
                    .and_then(|m| store::write(&m, &k).err())
                    .map(|e| e.to_string());
                Msg::Taken(k, bad)
            }
            Err(r) => Msg::Refused(name_of(&from), r),
        }
    });
}

/// Reads the answer kept beside the model that was just opened.
fn read_kept(s: &mut State, model: &Path) {
    let (from, model) = (store::sidecar(model), model.to_path_buf());
    s.start(Busy::File, move || {
        let project = store::linked_project(&model);
        let taken = store::read(&from).and_then(|k| {
            store::may_replace(None, &k, project.as_deref())?;
            Ok(k)
        });
        match taken {
            Ok(k) => Msg::Taken(k, None),
            Err(r) => Msg::Refused(name_of(&from), r),
        }
    });
}

fn write_kept(s: &mut State) {
    if s.job.is_some() {
        s.write_due = true;
        return;
    }
    let (Some(k), Some(m)) = (s.kept.clone(), s.path.clone()) else {
        return;
    };
    s.start(Busy::File, move || {
        Msg::Kept(store::write(&m, &k).err().map(|e| e.to_string()))
    });
}

/// Another model, or the same one under another name.
fn watch_model(a: &EditorApp, s: &mut State) {
    let (model, path) = (
        a.ed.project_id(),
        a.ed.project.path().map(Path::to_path_buf),
    );
    if model == s.model && path == s.path {
        return;
    }
    let same = model == s.model;
    s.model = model;
    s.path = path;
    s.base = s.path.as_deref().and_then(store::linked_base);
    if same {
        write_kept(s);
        return;
    }
    s.job = None;
    s.write_due = false;
    s.drop_answer();
    (s.refused, s.failed, s.mine, s.present) = (None, None, None, None);
    (s.isolated, s.coloured) = (false, false);
    if let Some(m) = s.path.clone().filter(|m| store::sidecar(m).is_file()) {
        read_kept(s, &m);
    }
}

fn poll(s: &mut State, ctx: &egui::Context) {
    let Some(job) = &s.job else { return };
    let msg = match job.rx.try_recv() {
        Ok(m) => m,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => {
            s.failed = Some(crate::jobs::internal_error());
            s.job = None;
            return;
        }
    };
    let ours = job.model == s.model;
    s.job = None;
    if ours {
        arrived(s, msg);
    }
    if std::mem::take(&mut s.write_due) {
        write_kept(s);
    }
}

fn arrived(s: &mut State, msg: Msg) {
    match msg {
        Msg::Taken(k, bad) => {
            s.take(k);
            s.unsaved = bad;
        }
        Msg::Refused(file, r) => s.refused = Some((file, r)),
        Msg::Kept(bad) => s.unsaved = bad,
        Msg::Revisions(Ok(v)) => {
            s.set_view(View::Changes);
            s.take_revisions(v);
        }
        Msg::Revision(Ok(r)) => {
            if let Some(x) = s
                .revisions
                .iter_mut()
                .find(|x| x.revision_id == r.revision_id)
            {
                *x = r;
            }
            s.touch();
        }
        Msg::Revisions(Err(e)) | Msg::Revision(Err(e)) => s.failed = Some(e),
    }
}

/// Shows the address and asks; only a yes reads revisions, or one revision's differences.
#[cfg(feature = "link")]
fn ask_erp(a: &mut EditorApp, s: &mut State, of: Option<Revision>) {
    let Some(base) = s.base.clone().filter(|_| s.job.is_none()) else {
        return;
    };
    let url = match ddc_link::ErpUrl::parse(&base) {
        Ok(u) => u.base,
        Err(e) => {
            s.failed = Some(e.to_string());
            return;
        }
    };
    let what = match of {
        None => "erp_back.sure.list",
        Some(_) => "erp_back.sure.diff",
    };
    let (model, shown) = (s.model, url.clone());
    // refused, with a note of its own, while another question is open
    let _ = crate::link::ask::before_connect(a, &shown, what, move |a| {
        let mut s = std::mem::take(&mut a.erp_exchange);
        if s.model == model && s.base.as_ref() == Some(&base) {
            connect(a, &mut s, url, of);
        }
        a.erp_exchange = s;
    });
}

/// The person agreed to `base`.
#[cfg(feature = "link")]
fn connect(a: &EditorApp, s: &mut State, base: String, of: Option<Revision>) {
    if s.job.is_some() || !can_ask(a, s) {
        return;
    }
    let Some(project) = s.path.as_deref().and_then(store::linked_project) else {
        return;
    };
    let no_key = a.sh.cat.t("erp_back.fetch.no_key");
    let keys = s
        .keys
        .clone()
        .unwrap_or_else(|| Arc::new(ddc_link::OsKeyring));
    s.failed = None;
    s.start(Busy::Erp, move || {
        let erp = fetch::Erp::open(&base, &project, &*keys).and_then(|e| e.ok_or(no_key));
        match of {
            None => Msg::Revisions(erp.and_then(|e| fetch::list(&e))),
            Some(r) => Msg::Revision(erp.and_then(|e| fetch::with_diff(&e, r))),
        }
    });
}

#[cfg(not(feature = "link"))]
fn ask_erp(_: &mut EditorApp, _: &mut State, _: Option<Revision>) {}

/// This build can talk to an ERP, the person allowed it and the model came from one.
fn can_ask(a: &EditorApp, s: &State) -> bool {
    cfg!(feature = "link") && a.prefs.erp_link && s.base.is_some()
}

fn open(a: &mut EditorApp) {
    a.erp_exchange.open = true;
}

pub fn register(a: &mut EditorApp) {
    a.register_command("erp.answer", open);
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut s = std::mem::take(&mut a.erp_exchange);
    watch_model(a, &mut s);
    let stamp = s.stamp;
    poll(&mut s, ctx);
    follow_view(&mut s);
    // what arrived takes the place of what the views show
    if s.stamp != stamp && (s.tint || s.only) {
        retint(a, &mut s);
    }
    win::window(a, &mut s, ctx);
    a.erp_exchange = s;
}
