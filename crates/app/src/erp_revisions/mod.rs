// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revisions of the linked project and what changed in each: a part of the ERP page. Read from
//! the ERP only after the person agreed to its address; no model is sent, no lock is taken.

pub mod fetch;
#[cfg(test)]
mod tests;
mod win;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use crate::ai::rows::{self, key_of};
use crate::ai::sets::Key;
use crate::ai::view_state;
use crate::ai::view_tools::{Bucket, Legend, LegendRow, ViewCmd, EMPTY_RGB};
use crate::editor::Editor;
use crate::query::Row;
use crate::shell::EditorApp;
use fetch::Revision;

enum Msg {
    Revisions(Result<Vec<Revision>, String>),
    Revision(Result<Revision, String>),
}

struct Job {
    /// Model the work was started for.
    model: u64,
    rx: Receiver<Msg>,
}

/// Added, changed, removed: sign, word, colour. The colours stay apart with the common kinds
/// of colour blindness.
const CLASSES: [(&str, &str, u32); 3] = [
    ("+", "erp_revs.added", 0x009e73),          // design-lint: data
    ("~", "erp_revs.changed", 0xe69f00),        // design-lint: data
    ("\u{2212}", "erp_revs.removed", 0xd55e00), // design-lint: data
];

/// One element of the picked revision.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    class: usize,
    key: String,
}

/// `None`: the differences are not known.
type Lines = Option<Vec<Line>>;

#[derive(Default)]
struct Shown {
    of: u64,
    lines: Option<Rc<Lines>>,
    visible: Vec<usize>,
    counts: [usize; 3],
}

type Present = Rc<HashMap<String, Vec<Key>>>;

#[derive(Default)]
pub struct State {
    model: u64,
    path: Option<PathBuf>,
    /// A session starts by writing the number of its project into the folder.
    session: bool,
    /// ERP address of the folder the model lies in.
    base: Option<String>,
    /// Its project there.
    project: Option<String>,
    /// Keys of a test; the key store of the system when there is none.
    keys: Option<Arc<dyn ddc_link::TokenStore>>,
    failed: Option<String>,
    job: Option<Job>,
    /// The ERP was asked and answered.
    read: bool,
    revisions: Vec<Revision>,
    /// Ids the ERP was asked for and keeps no differences of.
    without: Vec<String>,
    /// Id of the picked revision.
    revision: Option<String>,
    off: [bool; 3],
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

fn lines_of(rev: Option<&Revision>) -> Lines {
    let r = rev?;
    if r.added.is_none() && r.changed.is_none() && r.removed.is_none() {
        return None;
    }
    let mut out = vec![];
    for (class, list) in [&r.added, &r.changed, &r.removed].into_iter().enumerate() {
        let line = |key: &String| Line {
            class,
            key: key.clone(),
        };
        out.extend(list.iter().flatten().map(line));
    }
    Some(out)
}

fn class_text(i: usize, c: &ddc_ui::Catalog) -> String {
    format!("{} {}", CLASSES[i].0, c.t(CLASSES[i].1))
}

/// One row per kind of change in use, then the elements the revision does not name.
fn legend(
    lines: &[Line],
    off: &[bool; 3],
    present: &HashMap<String, Vec<Key>>,
    c: &ddc_ui::Catalog,
) -> Legend {
    let of: HashMap<&str, usize> = lines
        .iter()
        .filter(|l| !off[l.class])
        .map(|l| (l.key.as_str(), l.class))
        .collect();
    let mut keys: [Vec<Key>; 3] = Default::default();
    let mut rest: Vec<Key> = vec![];
    for (k, els) in present {
        match of.get(k.as_str()) {
            Some(&i) => keys[i].extend(els),
            None => rest.extend(els),
        }
    }
    let mut rows = vec![];
    for (i, mut k) in keys.into_iter().enumerate().filter(|(_, k)| !k.is_empty()) {
        k.sort();
        rows.push(LegendRow {
            value: class_text(i, c),
            bucket: Bucket::Value,
            rgb: CLASSES[i].2,
            keys: Arc::new(k),
        });
    }
    if !rest.is_empty() {
        rest.sort();
        rows.push(LegendRow {
            value: String::new(),
            bucket: Bucket::Empty,
            rgb: EMPTY_RGB,
            keys: Arc::new(rest),
        });
    }
    Legend {
        by: c.t("erp_revs.title"),
        rows,
        folded: 0,
    }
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

    /// Revisions read from the ERP take the place of the listed ones; known differences stay.
    fn take_revisions(&mut self, new: Vec<Revision>) {
        let old = std::mem::take(&mut self.revisions);
        self.revisions = new
            .into_iter()
            .map(|mut r| {
                if let Some(o) = old.iter().find(|o| o.revision_id == r.revision_id) {
                    (r.added, r.changed, r.removed) =
                        (o.added.clone(), o.changed.clone(), o.removed.clone());
                }
                r
            })
            .collect();
        if self.revision().is_none() {
            self.revision = self.revisions.first().map(|r| r.revision_id.clone());
        }
        self.without.clear();
        self.read = true;
        self.touch();
    }

    /// Recomputes the list when the revision or the filter moved.
    fn refresh(&mut self) {
        if self.shown.lines.is_some() && self.shown.of == self.stamp {
            return;
        }
        let lines = lines_of(self.revision());
        let all = lines.as_deref().unwrap_or_default();
        let mut counts = [0; 3];
        for l in all {
            counts[l.class] += 1;
        }
        let visible = (0..all.len())
            .filter(|&i| !self.off[all[i].class])
            .collect();
        self.shown = Shown {
            of: self.stamp,
            lines: Some(Rc::new(lines)),
            visible,
            counts,
        };
    }

    fn lines(&self) -> Rc<Lines> {
        self.shown.lines.clone().unwrap_or_default()
    }

    fn picked(&self) -> Option<Line> {
        let i = *self.shown.visible.get(self.pick?)?;
        self.lines().as_deref()?.get(i).cloned()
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

    /// Runs `work` on its own thread; one at a time.
    fn start(&mut self, work: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let run = move || {
            let _ = tx.send(work());
        };
        match crate::jobs::spawn_guarded("erp-revisions", run, |_| ()) {
            Ok(_) => {
                self.job = Some(Job {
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

/// The colours and the isolation as the switches ask for them now.
fn retint(a: &mut EditorApp, s: &mut State) {
    s.refresh();
    let was = s.mine.take().is_some();
    let present = s.present(&a.ed);
    let lines = s.lines();
    let all = lines.as_deref().unwrap_or_default();
    let mut keys: Vec<Key> = vec![];
    if s.only {
        let on = all.iter().filter(|l| !s.off[l.class]);
        keys.extend(on.filter_map(|l| present.get(&l.key)).flatten());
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
    let lg = Arc::new(legend(all, &s.off, &present, &a.sh.cat));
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

/// Whether the folder of the model was linked for this project, not for another one saved there.
fn its_own(a: &EditorApp, path: &Path) -> bool {
    use crate::link::erp;
    let uid = erp::project_uid(a.ed.model.sql());
    uid.is_some() && uid == path.parent().and_then(erp::work_uid)
}

/// Another model, or the same one under another name.
fn watch_model(a: &mut EditorApp, s: &mut State) {
    let model = a.ed.project_id();
    let path = a.ed.project.path().map(Path::to_path_buf);
    let session = crate::link::panel::linked(a);
    if model == s.model && path == s.path && session == s.session {
        return;
    }
    let ours = path.as_deref().filter(|p| its_own(a, p));
    let base = ours.and_then(fetch::linked_base);
    let project = ours.and_then(fetch::linked_project);
    if model == s.model && base == s.base && project == s.project {
        (s.path, s.session) = (path, session);
        return;
    }
    // what was read belongs to the project of that address
    (s.tint, s.only) = (false, false);
    if model == s.model {
        retint(a, s);
    }
    *s = State {
        model,
        path,
        session,
        base,
        project,
        keys: s.keys.take(),
        stamp: s.stamp + 1,
        ..State::default()
    };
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
    match msg {
        _ if !ours => {}
        Msg::Revisions(Ok(v)) => s.take_revisions(v),
        Msg::Revision(Ok(r)) => {
            if r.added.is_none() {
                s.without.push(r.revision_id.clone());
            }
            let mut all = s.revisions.iter_mut();
            if let Some(x) = all.find(|x| x.revision_id == r.revision_id) {
                *x = r;
            }
            s.touch();
        }
        Msg::Revisions(Err(e)) | Msg::Revision(Err(e)) => s.failed = Some(e),
    }
}

/// Shows the address and asks; only a yes reads revisions, or one revision's differences.
fn ask_erp(a: &mut EditorApp, s: &State, of: Option<Revision>) {
    let Some(base) = s.base.clone().filter(|_| s.job.is_none()) else {
        return;
    };
    let what = match of {
        None => "erp_revs.sure.list",
        Some(_) => "erp_revs.sure.diff",
    };
    let (model, project, shown) = (s.model, s.project.clone(), base.clone());
    // refused, with a note of its own, while another question is open
    let _ = crate::link::ask::before_connect(a, &shown, what, move |a| {
        let mut s = std::mem::take(&mut a.erp_revs);
        if s.model == model && s.base.as_ref() == Some(&base) && s.project == project {
            connect(a, &mut s, base, of);
        }
        a.erp_revs = s;
    });
}

/// The person agreed to `base`.
fn connect(a: &EditorApp, s: &mut State, base: String, of: Option<Revision>) {
    if s.job.is_some() || !linked(a, s) {
        return;
    }
    let Some(project) = s.project.clone() else {
        return;
    };
    let no_key = a.sh.cat.t("erp_revs.no_key");
    let keys = s
        .keys
        .clone()
        .unwrap_or_else(|| Arc::new(ddc_link::OsKeyring));
    s.failed = None;
    s.start(move || {
        let erp = fetch::Erp::open(&base, &project, &*keys).and_then(|e| e.ok_or(no_key));
        match of {
            None => Msg::Revisions(erp.and_then(|e| fetch::list(&e))),
            Some(r) => Msg::Revision(erp.and_then(|e| fetch::with_diff(&e, r))),
        }
    });
}

/// The person allowed the link and the model came from an ERP.
fn linked(a: &EditorApp, s: &State) -> bool {
    a.prefs.erp_link && s.base.is_some() && s.project.is_some()
}

pub fn register(a: &mut EditorApp) {
    let part = crate::erp_panel::Section {
        id: "revisions",
        draw: win::section,
    };
    crate::erp_panel::add_section(a, part);
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut s = std::mem::take(&mut a.erp_revs);
    watch_model(a, &mut s);
    let stamp = s.stamp;
    poll(&mut s, ctx);
    demo(a, &mut s);
    follow_view(&mut s);
    // what arrived takes the place of what the views show
    if s.stamp != stamp && (s.tint || s.only) {
        retint(a, &mut s);
    }
    a.erp_revs = s;
}

fn demo(a: &mut EditorApp, s: &mut State) {
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    let d = std::env::var("DDC_ERP_DEMO").unwrap_or_default();
    if d.is_empty() {
        return;
    }
    if d == "walls" {
        if !DONE.replace(true) {
            let v = ddc_geom::v2;
            a.ed.commit_walls(vec![(v(0.0, 0.0), (v(6.0, 0.0))), (v(6.0, 0.0), v(6.0, 4.0))]);
        }
        return;
    }
    a.prefs.erp_link = true;
    a.prefs.erp_hello_closed = true;
    if s.base.is_none() || DONE.get() || !a.erp_page.shown {
        return;
    }
    DONE.set(true);
    let has = |w: &str| d.split(',').any(|x| x == w);
    let keys = |v: &[&str]| Some(v.iter().map(|k| k.to_string()).collect::<Vec<_>>());
    let rev = |n: u32, status, text: &str| Revision {
        revision_id: format!("r{n}"),
        number: n,
        status,
        created_at: format!("2026-11-{:02}T08:00:00Z", 10 + n),
        message: Some(text.to_string()).filter(|t| !t.is_empty()),
        added: None,
        changed: None,
        removed: None,
    };
    use fetch::RevStatus as St;
    let mut three = rev(3, St::Shared, "Wider hall, as asked by the site office");
    three.added = keys(&["wall/ext#1", "door/d#2"]);
    three.changed = keys(&["wall/ext#2"]);
    three.removed = keys(&["window/w#9"]);
    if has("long") {
        three.message =
            Some("A long message a person wrote, with much to say about it. ".repeat(6));
        three.added = Some(
            (0..400)
                .map(|i| format!("wall/with a very long key of an element#{i}"))
                .collect(),
        );
    }
    if has("none") {
        three.added = Some(vec![]);
        three.changed = Some(vec![]);
        three.removed = Some(vec![]);
    }
    if has("untold") || has("without") {
        (three.added, three.changed, three.removed) = (None, None, None);
    }
    if has("list") {
        s.take_revisions(vec![
            three,
            rev(2, St::Published, ""),
            rev(1, St::Rejected, "First"),
        ]);
    }
    if has("empty") {
        s.take_revisions(vec![]);
    }
    if has("without") {
        s.without.push("r3".into());
    }
    if has("failed") {
        s.failed = Some("the ERP did not answer in 30 seconds".into());
    }
    if has("hide") {
        s.off = [true; 3];
        s.touch();
    }
    s.tint = has("tint");
    s.only = has("only");
    retint(a, s);
    if has("pick") {
        s.refresh();
        s.pick = Some(0);
    }
    if has("end") {
        s.refresh();
        s.pick = s.shown.visible.len().checked_sub(1);
        s.reveal = true;
    }
    if has("gone") {
        s.refresh();
        s.pick = Some(1);
    }
    if has("busy") {
        let (tx, rx) = mpsc::channel();
        std::mem::forget(tx);
        s.job = Some(Job { model: s.model, rx });
    }
    if has("ask") {
        ask_erp(a, s, None);
    }
    if has("askdiff") {
        let r = s.revision().cloned();
        ask_erp(a, s, r);
    }
}
