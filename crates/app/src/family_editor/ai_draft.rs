// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family the assistant drafted, open as a tab of the family editor: the check report of the
//! text (click a finding to see its lines), the changes against the earlier version by statement
//! with a reject button each, and a load that stays blocked while the report has errors.

use crate::fault::Said as _;
use web_time::{Duration, Instant};

use ddc_geom::cancel;
use ddc_geom::component::doc::{op_diff, FamDoc, OpChange};
use ddc_geom::component::validate::{Checking, Limits, Report, Severity};
use ddc_ui::{Catalog, Theme};
use egui::{self, RichText};

use super::{Session, State, Tab};

/// The report follows the text this long after the last edit.
const RECHECK: Duration = Duration::from_millis(300);

/// Stage of a check, done and total.
type At = (&'static str, usize, usize);

enum Msg {
    At(At),
    Done(Report),
}

/// A check under way: on its own thread; the browser has none and does steps in the frames.
struct Job {
    text: String,
    stop: cancel::Token,
    at: At,
    since: Instant,
    work: Work,
}

enum Work {
    Thread(std::sync::mpsc::Receiver<Result<Msg, String>>),
    /// The phase is painted before the first step holds the one thread.
    Steps { check: Box<Checking>, painted: bool },
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// The time the stepped checks of all drafts take of one frame, past their first step.
const FRAME: Duration = Duration::from_millis(8);

/// Lets the stepped checks of every draft go on, a different one first each frame, so one
/// that was started for a load goes on while another tab shows. True while one is under way.
pub(super) fn pump_all(docs: &mut [Session], turn: usize) -> bool {
    let until = Instant::now() + FRAME;
    let n = docs.len().max(1);
    let (mut pending, mut ran) = (false, false);
    for k in 0..docs.len() {
        let Some(m) = &mut docs[(turn + k) % n].ai else { continue };
        if !ran || Instant::now() < until {
            ran |= m.pump(until);
        }
        pending |= matches!(&m.job, Some(Job { work: Work::Steps { .. }, .. }));
    }
    pending
}

/// The steps of the check of `text`, each told to `tell`, until the report or the stop.
fn run_check(text: &str, stop: &cancel::Token, tell: impl Fn(Msg)) {
    let mut check = cancel::scope(stop, || Checking::new(text, &Limits::default()));
    while !stop.is_cancelled() {
        let (stage, done, total) = check.at();
        tell(Msg::At((stage, done, total)));
        if let Some(report) = check.step() {
            tell(Msg::Done(report));
            return;
        }
    }
}

/// A report that says the check itself failed.
fn failed(why: String) -> Report {
    use ddc_geom::component::validate::Finding;
    let f = Finding { code: "eval_timeout", severity: Severity::Error, lines: vec![], msg: why, hint: String::new() };
    Report { ok: false, findings: vec![f], stats: Default::default() }
}

pub struct Meta {
    /// The text this draft is compared with (the project family it edits; empty for a new one).
    pub base: String,
    cache: Option<(String, Report)>,
    job: Option<Job>,
    /// The text whose check the person cancelled.
    halted: Option<String>,
    changed_at: Instant,
    seen: String,
    /// Lines of the finding the person clicked.
    pub focus: Vec<usize>,
    /// Rounds of the assistant's write, check, fix loop and its estimated tokens.
    pub repair: (u32, u64),
    /// The draft's name, and the text it last came with.
    pub id: String,
    made: String,
    place: Place,
}

/// Which tab of a family the assistant reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Own,
    /// Opened beside a tab whose typed text did not read; the drafts go here until that text reads.
    Beside,
    /// The text of the person's tab reads again: this one is the assistant's no more.
    Past,
}

impl Meta {
    pub fn new(base: String) -> Self {
        Meta {
            base,
            cache: None,
            job: None,
            halted: None,
            changed_at: Instant::now(),
            seen: String::new(),
            focus: vec![],
            repair: (0, 0),
            id: String::new(),
            made: String::new(),
            place: Place::Own,
        }
    }

    fn known(&self, text: &str) -> Option<&Report> {
        self.cache.as_ref().filter(|c| c.0 == text).map(|c| &c.1)
    }

    /// Takes what the check has said, and starts one for `text` once it has rested for
    /// `RECHECK`. It never checks here: draw code calls it.
    fn advance(&mut self, text: &str) {
        if self.seen != text {
            self.seen = text.to_string();
            self.changed_at = Instant::now();
        }
        self.receive();
        if self.known(text).is_some() || self.halted.as_deref() == Some(text) {
            self.job = None;
            return;
        }
        if self.job.as_ref().is_some_and(|j| j.text == text) {
            return;
        }
        self.job = None;
        if self.cache.is_none() || self.changed_at.elapsed() >= RECHECK {
            self.start(text);
        }
    }

    fn start(&mut self, text: &str) {
        self.start_as(text, cfg!(target_arch = "wasm32"));
    }

    fn start_as(&mut self, text: &str, stepped: bool) {
        let stop = cancel::Token::new();
        let work = if stepped {
            let check = cancel::scope(&stop, || Checking::new(text, &Limits::default()));
            Work::Steps { check: Box::new(check), painted: false }
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            let (own, stop2, lost) = (text.to_string(), stop.clone(), tx.clone());
            let spawned = crate::jobs::spawn_guarded(
                "ddc-family-check",
                move || {
                    run_check(&own, &stop2, |m| {
                        let _ = tx.send(Ok(m));
                    })
                },
                move |why| {
                    let _ = lost.send(Err(why));
                },
            );
            if let Err(e) = spawned {
                self.cache = Some((text.to_string(), failed(e.in_words())));
                return;
            }
            Work::Thread(rx)
        };
        self.job = Some(Job { text: text.to_string(), stop, at: ("parse", 0, 1), since: Instant::now(), work });
    }

    fn receive(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(job) = &mut self.job else { return };
        let Work::Thread(rx) = &job.work else { return };
        let report = loop {
            match rx.try_recv() {
                Ok(Ok(Msg::At(at))) => job.at = at,
                Ok(Ok(Msg::Done(r))) => break r,
                Ok(Err(why)) => break failed(why),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break failed(crate::jobs::internal_error()),
            }
        };
        self.cache = Some((job.text.clone(), report));
        self.job = None;
    }

    /// One step of a stepped check, and more until `until`; true when it ran one.
    fn pump(&mut self, until: Instant) -> bool {
        let Some(job) = &mut self.job else { return false };
        let Work::Steps { check, painted } = &mut job.work else { return false };
        if !std::mem::replace(painted, true) {
            return false;
        }
        loop {
            if let Some(report) = check.step() {
                self.cache = Some((job.text.clone(), report));
                self.job = None;
                return true;
            }
            job.at = check.at();
            if Instant::now() >= until {
                return true;
            }
        }
    }

    /// The person stops the running check; it starts again on request or with the next edit.
    pub fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            self.halted = Some(job.text.clone());
        }
    }

    pub fn again(&mut self) {
        self.halted = None;
    }

    /// Waits for the check of `text` (tests).
    #[cfg(test)]
    pub fn settle(&mut self, text: &str) {
        self.start(text);
        while self.known(text).is_none() {
            self.receive();
            std::thread::sleep(Duration::from_millis(2));
        }
        self.seen = text.to_string();
    }

    /// Why a load must wait: the check is not done, or the first error of its report.
    pub fn blocked(&mut self, text: &str) -> Option<String> {
        self.advance(text);
        let Some(r) = self.known(text) else {
            let key = if self.halted.as_deref() == Some(text) { "ai.state.cancelled" } else { "fe.ai.checking" };
            return Some(crate::tr(key, &[]));
        };
        if r.ok {
            return None;
        }
        r.findings
            .iter()
            .find(|f| f.severity == Severity::Error)
            .map(|f| format!("{} (line {}): {}", f.code, f.lines.first().copied().unwrap_or(0), f.msg))
    }

    pub fn changes(&self, doc: &FamDoc) -> Vec<OpChange> {
        op_diff(&FamDoc::new(self.base.clone()), doc.text())
    }

    pub fn touched(&mut self) {
        self.changed_at = Instant::now();
    }
}

/// The family texts the person has open and has not loaded, for the assistant's next turn.
pub fn open_texts(ed: &crate::editor::Editor) -> Vec<crate::ai::quick_family::OpenText> {
    super::with(|st| open_texts_in(st, ed))
}

fn place(s: &Session) -> Place {
    s.ai.as_ref().map_or(Place::Own, |m| m.place)
}

/// The assistant's name of the draft in a tab; `None` for a family it did not draft.
fn draft_id(s: &Session) -> Option<&str> {
    s.ai.as_ref().map(|m| m.id.as_str()).filter(|id| !id.is_empty())
}

fn open_texts_in(st: &mut State, ed: &crate::editor::Editor) -> Vec<crate::ai::quick_family::OpenText> {
    // text typed and not yet a step counts when it reads as a family
    let reads: Vec<bool> = st.docs.iter_mut().map(|s| s.settle().is_ok()).collect();
    let mut skip = vec![false; reads.len()];
    for i in 0..st.docs.len() {
        let s = &st.docs[i];
        if place(s) != Place::Beside {
            continue;
        }
        let own = st.docs.iter().position(|o| {
            let same = draft_id(o).is_some_and(|id| draft_id(s) == Some(id)) || (o.family.is_some() && o.family == s.family);
            place(o) == Place::Own && o.edited() && same
        });
        match own {
            Some(j) if reads[j] => {
                if let Some(m) = &mut st.docs[i].ai {
                    m.place = Place::Past;
                }
            }
            Some(j) => skip[j] = true,
            None => {}
        }
    }
    let mut out = vec![];
    for (s, skip) in st.docs.iter_mut().zip(skip) {
        if skip || !s.doc.dirty || place(s) == Place::Past {
            continue;
        }
        let known = s.family.and_then(|id| {
            let name = ed.model.families().ok()?.into_iter().find(|f| f.0 == id)?.1;
            Some((name, ed.model.family_def(id).ok()?))
        });
        let drafted = draft_id(s).map(str::to_string);
        let (mut id, made) = match (&s.ai, drafted, known) {
            (Some(m), Some(id), _) => (id, m.made.clone()),
            (_, _, Some(k)) => k,
            _ => continue,
        };
        let mut was = None;
        if let Ok(f) = s.doc.family() {
            if f.name != id {
                was = Some(std::mem::replace(&mut id, f.name));
                if let Some(m) = s.ai.as_mut().filter(|m| !m.id.is_empty()) {
                    m.id = id.clone();
                }
            }
        }
        out.push(crate::ai::quick_family::OpenText { id, text: s.doc.text().to_string(), made, was });
    }
    out
}

/// After an Apply: a tab whose text the project now has holds nothing to lose, so closing it
/// asks nothing, and it is linked to the family.
pub fn mark_loaded(ed: &crate::editor::Editor) {
    super::with(|st| mark_loaded_in(st, ed));
}

fn mark_loaded_in(st: &mut State, ed: &crate::editor::Editor) {
    if !st.docs.iter().any(|s| s.doc.dirty) {
        return;
    }
    let all = ed.model.families().unwrap_or_default();
    for s in st.docs.iter_mut().filter(|s| s.doc.dirty) {
        // typed text that does not read yet is still the person's
        if s.settle().is_err() {
            continue;
        }
        let Ok(f) = s.doc.family() else { continue };
        let Some(id) = all.iter().find(|x| x.1 == f.name).map(|x| x.0) else { continue };
        if ed.model.family_def(id).is_ok_and(|d| crate::ai::quick_family::same_family(&d, s.doc.text())) {
            s.doc.dirty = false;
            s.family = Some(id);
        }
    }
}

/// Whether a draft called `name` belongs in this tab: it holds unloaded text of that family, or of
/// the project family `base` the draft edits. The name in the text counts, the person may change it.
fn takes(s: &Session, name: &str, base: Option<(&str, i64)>) -> bool {
    if !s.edited() || place(s) == Place::Past || (draft_id(s).is_none() && s.family.is_none()) {
        return false;
    }
    let edits = base.filter(|b| s.family == Some(b.1));
    match s.doc.family() {
        Ok(f) => f.name == name || edits.is_some_and(|b| b.0 == f.name),
        Err(_) => draft_id(s) == Some(name) || edits.is_some(),
    }
}

/// A draft of a family that is open with unloaded text goes into that tab as one undo step, and
/// its changes are listed against what the person had there. `Err`: it needs a tab of its own.
fn into_open_tab(st: &mut State, name: &str, text: &str, base: Option<(&str, i64)>, repair: (u32, u64)) -> Result<(), Place> {
    let tab = |p: Place| st.docs.iter().rposition(|s| place(s) == p && takes(s, name, base));
    let Some(i) = tab(Place::Beside).or_else(|| tab(Place::Own)) else {
        return Err(Place::Own);
    };
    let s = &mut st.docs[i];
    // the text the tab came from, offered again: the person's changes to it stay
    let again = s.ai.as_ref().is_some_and(|m| m.id == name && m.made == text);
    if !again {
        if s.settle().is_err() {
            return Err(Place::Beside);
        }
        // the typed text gave the family another name
        if !takes(s, name, base) {
            return Err(Place::Own);
        }
        let was = s.doc.text().to_string();
        if s.doc.set_text(text.to_string()).is_err() {
            return Err(Place::Beside);
        }
        let kept_place = place(s);
        let mut meta = Meta::new(was);
        meta.repair = repair;
        meta.id = name.to_string();
        meta.made = text.to_string();
        meta.place = kept_place;
        s.ai = Some(meta);
        s.family = s.family.or(base.map(|b| b.1));
        s.msg = None;
        s.refresh();
    }
    st.active = i;
    st.open = true;
    Ok(())
}

/// Opens the drafts as tabs; the family a draft edits is linked, so a load replaces it.
pub fn open(st: &mut State, ed: &crate::editor::Editor, drafts: Vec<(String, String, Option<String>, (u32, u64))>) {
    for (name, text, base_family, repair) in drafts {
        let fam = base_family.as_ref().and_then(|b| {
            ed.model
                .families()
                .ok()?
                .into_iter()
                .find(|f| &f.1 == b)
                .map(|f| f.0)
        });
        let Err(place) = into_open_tab(st, &name, &text, base_family.as_deref().zip(fam), repair) else {
            continue;
        };
        let base = fam.and_then(|id| ed.model.family_def(id).ok()).unwrap_or_default();
        let mut s = Session::new(FamDoc::new(text.clone()), fam);
        // made and not in the project: closing asks, as for a family made by hand
        s.doc.dirty = true;
        let mut meta = Meta::new(base);
        meta.repair = repair;
        meta.id = name;
        meta.made = text;
        meta.place = place;
        s.ai = Some(meta);
        st.docs.push(s);
        st.active = st.docs.len() - 1;
        st.open = true;
    }
}

/// The panel of an AI tab: report, then changes.
pub fn panel(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session) {
    let Some(mut meta) = s.ai.take() else {
        return;
    };
    let text = s.doc.text().to_string();
    meta.advance(&text);
    // the old report stays on screen while the new text is checked
    let report = meta.cache.as_ref().map(|c| c.1.clone());
    let fresh = meta.known(&text).is_some();
    let halted = meta.halted.as_deref() == Some(text.as_str());
    if !fresh && !halted {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(cat.t("fe.ai.badge")).strong().color(th.c("accent")));
        if halted {
            ui.label(RichText::new(cat.t("ai.state.cancelled")).color(th.c("warning")));
            if ddc_ui::widgets::Button::secondary(&cat.t("ai_result.checks.run")).show(ui, th).clicked() {
                meta.again();
            }
        } else if !fresh {
            ui.add(egui::Spinner::new());
            let mut phase = cat.t("fe.ai.checking");
            if let Some(job) = &meta.job {
                let (stage, done, total) = job.at;
                let word = match stage {
                    "types" => Some("fe.tab.types"),
                    "flex" => Some("fe.tab.params"),
                    _ => None,
                };
                if let Some(word) = word {
                    phase = format!("{phase} {} {}/{total}", cat.t(word), (done + 1).min(total));
                }
                phase = format!("{phase} · {} s", job.since.elapsed().as_secs());
            }
            ui.label(RichText::new(phase).color(th.c("text.secondary")));
            if meta.job.is_some() && ddc_ui::widgets::Button::secondary(&cat.t("ai.common.cancel")).show(ui, th).clicked() {
                meta.cancel();
            }
        } else if report.as_ref().is_some_and(|r| r.ok && r.findings.is_empty()) {
            ui.label(cat.t("fe.ai.clean"));
        }
        if meta.repair.0 > 0 {
            let (n, t) = (meta.repair.0.to_string(), meta.repair.1.to_string());
            ui.label(cat.tf("fe.ai.repair", &[("n", &n), ("tokens", &t)]));
        }
        if ddc_ui::widgets::Button::secondary(&cat.t("fe.ai.check_values")).show(ui, th).clicked() {
            s.tab = Tab::Flex;
        }
        // loaded into the project: the person may keep it for the next one
        if s.family.is_some() && fresh && report.as_ref().is_some_and(|r| r.ok) {
            let b = ddc_ui::widgets::Button::secondary(&cat.t("ai.receipt.keep")).show(ui, th);
            if b.on_hover_text(cat.t("ai.receipt.keep.tip")).clicked() {
                let dir = crate::complib::user_dir().ok_or_else(|| "no data folder".to_string());
                s.msg = Some(match dir.and_then(|d| crate::complib::keep_in_user_dir(&d, &text)) {
                    Ok(_) => (false, cat.t("ai.receipt.kept")),
                    Err(e) => (true, cat.tf("ai.receipt.keep_failed", &[("why", &e)])),
                });
            }
        }
    });
    for f in report.iter().flat_map(|r| &r.findings) {
        let tag = if f.severity == Severity::Error { "!" } else { "~" };
        let at: Vec<String> = f.lines.iter().map(|l| l.to_string()).collect();
        let head = format!("{tag} {}  {}", cat.t(&f.key()), cat.tf("fe.ai.lines", &[("n", &at.join(", "))]));
        let on = meta.focus == f.lines;
        let btn = if on { ddc_ui::widgets::Button::secondary(&head) } else { ddc_ui::widgets::Button::quiet(&head) };
        if btn.show(ui, th).on_hover_text(&f.msg).clicked() {
            meta.focus = f.lines.clone();
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    for l in &meta.focus {
        if let Some(src) = lines.get(l.wrapping_sub(1)) {
            ui.label(RichText::new(format!("{l:>4}  {src}")).monospace());
        }
    }
    let changes = meta.changes(&s.doc);
    if !changes.is_empty() {
        ui.label(RichText::new(cat.tf("fe.ai.changes", &[("n", &changes.len().to_string())])).strong());
    }
    let mut reject = None;
    for (k, c) in changes.iter().enumerate() {
        let (key, st) = match c {
            OpChange::Added(n) => ("fe.ai.added", n),
            OpChange::Removed(o) => ("fe.ai.removed", o),
            OpChange::Changed { new, .. } => ("fe.ai.changed", new),
        };
        let color = match c {
            OpChange::Added(_) => th.c("success"),
            OpChange::Removed(_) => th.c("error"),
            OpChange::Changed { .. } => th.c("warning"),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(cat.tf(key, &[("head", &st.head), ("name", &st.name)])).color(color));
            if ddc_ui::widgets::Button::quiet(&cat.t("fe.ai.reject")).small().show(ui, th).clicked() {
                reject = Some(k);
            }
        });
    }
    if let Some(k) = reject {
        match s.doc.reject_op(&changes[k]) {
            Ok(()) => {
                meta.touched();
                s.refresh();
            }
            Err(e) => s.msg = Some((true, crate::fault::family(&e))),
        }
    }
    s.ai = Some(meta);
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "family Desk\nparam Width length type 1200mm\nextrude Top rect(0, 0, Width, 600mm) z(0, 40mm)\n";

    #[test]
    fn load_blocked_while_report_has_errors() {
        let mut m = Meta::new(OLD.into());
        let bad = OLD.replace("600mm)", "Nowhere)");
        m.settle(&bad);
        let why = m.blocked(&bad).expect("blocked");
        assert!(why.starts_with("unknown_ref (line 3)"), "{why}");
        m.settle(OLD);
        assert!(m.blocked(OLD).is_none());
    }

    /// The window draws while the check runs: asking about a new text answers at once.
    #[test]
    fn the_draw_path_never_checks_in_place() {
        let mut m = Meta::new(OLD.into());
        assert_eq!(m.blocked(OLD), Some(crate::tr("fe.ai.checking", &[])));
        assert!(m.cache.is_none(), "checked on the thread that draws");
        m.cancel();
        assert_eq!(m.blocked(OLD), Some(crate::tr("ai.state.cancelled", &[])));
        m.again();
        m.settle(OLD);
        assert!(m.blocked(OLD).is_none());
    }

    /// The browser has one thread: a draft started for a load goes on while another tab shows.
    #[test]
    fn stepped_checks_of_every_draft_go_on() {
        let mut docs: Vec<Session> = [OLD.to_string(), OLD.replace("1200mm", "1400mm")]
            .map(|t| {
                let mut s = Session::new(FamDoc::new(t.clone()), None);
                let mut m = Meta::new(OLD.into());
                m.start_as(&t, true);
                s.ai = Some(m);
                s
            })
            .into();
        for turn in 0..1000 {
            if !pump_all(&mut docs, turn) {
                break;
            }
        }
        for s in &mut docs {
            let text = s.doc.text().to_string();
            assert!(s.ai.as_ref().is_some_and(|m| m.known(&text).is_some()), "{text}");
        }
    }

    /// A second draft of a family the person changed goes into the same tab as one undo step, and
    /// what it takes from the person is listed to be rejected.
    #[test]
    fn a_second_draft_keeps_the_persons_text_within_reach() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut st = State::default();
        let draft = |t: &str| vec![("Desk".to_string(), t.to_string(), None, (0, 0))];
        open(&mut st, &ed, draft(OLD));
        assert!(st.docs[0].doc.dirty, "closing an unloaded draft asks");
        let own = OLD.replace("600mm", "700mm");
        st.docs[0].doc.set_text(own.clone()).unwrap();
        // the same draft offered again changes nothing
        open(&mut st, &ed, draft(OLD));
        assert_eq!((st.docs.len(), st.docs[0].doc.text()), (1, own.as_str()));
        open(&mut st, &ed, draft(&OLD.replace("1200mm", "1400mm")));
        assert_eq!(st.docs.len(), 1);
        let s = &mut st.docs[0];
        assert_eq!(s.ai.as_ref().unwrap().changes(&s.doc).len(), 2, "the width and the lost depth");
        assert!(s.doc.undo());
        assert_eq!(s.doc.text(), own);
    }

    /// Types `text` over the document, as the Text tab does.
    fn type_in(s: &mut Session, text: &str) {
        s.f.raw_for = s.doc.text().to_string();
        s.f.raw = text.to_string();
    }

    fn told(st: &mut State, ed: &crate::editor::Editor) -> Vec<(String, String)> {
        open_texts_in(st, ed).into_iter().map(|o| (o.id, o.text)).collect()
    }

    /// A draft that comes while the typed text does not read opens beside it. Once that text
    /// reads, it is the one the assistant is told and works in.
    #[test]
    fn a_draft_beside_half_typed_text_gives_way_to_it() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut st = State::default();
        let draft = |t: &str| vec![("Desk".to_string(), t.to_string(), None, (0, 0))];
        open(&mut st, &ed, draft(OLD));
        let own = OLD.replace("600mm", "700mm");
        type_in(&mut st.docs[0], &format!("{own}extrude Leg rect(\n"));
        let wider = OLD.replace("1200mm", "1400mm");
        open(&mut st, &ed, draft(&wider));
        assert_eq!((st.docs.len(), st.docs[0].doc.text()), (2, OLD));
        assert_eq!(told(&mut st, &ed), [("Desk".to_string(), wider.clone())], "one text of a name");
        // still half typed: the next draft goes on beside it
        let wider = wider.replace("1400mm", "1500mm");
        open(&mut st, &ed, draft(&wider));
        assert_eq!((st.docs.len(), st.docs[1].doc.text()), (2, wider.as_str()));
        // mended while the assistant works: that draft was made without it
        type_in(&mut st.docs[0], &own);
        open(&mut st, &ed, draft(&wider.replace("1500mm", "1600mm")));
        assert_eq!(st.docs[0].f.raw, own);
        assert_eq!(told(&mut st, &ed), [("Desk".to_string(), own.clone())]);
        let next = own.replace("1200mm", "1700mm");
        open(&mut st, &ed, draft(&next));
        assert_eq!((st.docs.len(), st.docs[0].doc.text()), (2, next.as_str()));
        assert!(st.docs[1].doc.text().contains("1600mm"), "the other tab stays as it was");
    }

    #[test]
    fn a_draft_renamed_in_its_tab_is_told_by_its_new_name() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut st = State::default();
        let draft = |n: &str, t: &str| vec![(n.to_string(), t.to_string(), None, (0, 0))];
        open(&mut st, &ed, draft("Desk", OLD));
        let table = OLD.replace("Desk", "Table");
        type_in(&mut st.docs[0], &table);
        let first = open_texts_in(&mut st, &ed);
        assert_eq!((first[0].id.as_str(), first[0].was.as_deref()), ("Table", Some("Desk")));
        let again = open_texts_in(&mut st, &ed);
        assert_eq!((again[0].id.as_str(), again[0].was.as_deref()), ("Table", None));
        let wider = table.replace("1200mm", "1400mm");
        open(&mut st, &ed, draft("Table", &wider));
        assert_eq!((st.docs.len(), st.docs[0].doc.text()), (1, wider.as_str()));
        open(&mut st, &ed, draft("Desk", OLD));
        assert_eq!((st.docs.len(), st.docs[0].doc.text()), (2, wider.as_str()), "another family now");
    }

    /// The chat's Apply loads the family: its tab has nothing left to ask about. A tab with other
    /// text keeps asking.
    #[test]
    fn an_applied_draft_leaves_its_tab_clean() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut st = State::default();
        // without a type: the plan gives the family one when it loads it
        open(&mut st, &ed, vec![("Desk".to_string(), OLD.to_string(), None, (0, 0))]);
        let shelf = OLD.replace("Desk", "Shelf");
        open(&mut st, &ed, vec![("Shelf".to_string(), shelf.clone(), None, (0, 0))]);
        mark_loaded_in(&mut st, &ed);
        assert!(st.docs.iter().all(|s| s.doc.dirty), "nothing is loaded yet");
        let typed = ddc_ai::family_repair::apply_patch(OLD, &serde_json::json!(["type \"Default\""])).unwrap();
        ed.model.load_family_def(&typed, false).unwrap();
        ed.model.load_family_def(&shelf.replace("1200mm", "900mm"), false).unwrap();
        mark_loaded_in(&mut st, &ed);
        assert!(!st.docs[0].doc.dirty && st.docs[0].family.is_some());
        assert!(st.docs[1].doc.dirty, "its text is not the project's");
    }

    #[test]
    fn changes_follow_the_text() {
        let m = Meta::new(OLD.into());
        let doc = FamDoc::new(OLD.replace("1200mm", "1400mm"));
        assert_eq!(m.changes(&doc).len(), 1);
        assert!(m.changes(&FamDoc::new(OLD)).is_empty());
    }

    /// A draft's load is one project step, as a hand-made family's.
    #[test]
    fn load_is_one_project_undo() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let before = ed.model.journal_len().unwrap();
        let r = super::super::load_set::commit(&mut ed, vec![(OLD.to_string(), false)]);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(ed.model.journal_len().unwrap(), before + 1);
        // an edit of the loaded family is again exactly one step
        let r = super::super::load_set::commit(&mut ed, vec![(OLD.replace("1200mm", "1400mm"), false)]);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(ed.model.journal_len().unwrap(), before + 2);
    }
}
