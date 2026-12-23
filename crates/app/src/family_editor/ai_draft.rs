// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family the assistant drafted, open as a tab of the family editor: the check report of the
//! text (click a finding to see its lines), the changes against the earlier version by statement
//! with a reject button each, and a load that stays blocked while the report has errors.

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
                self.cache = Some((text.to_string(), failed(e.to_string())));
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

/// Opens the drafts as tabs; the family a draft edits is linked, so a load replaces it.
pub fn open(st: &mut State, ed: &crate::editor::Editor, drafts: Vec<(String, String, Option<String>, (u32, u64))>) {
    for (_name, text, base_family, repair) in drafts {
        let fam = base_family.as_ref().and_then(|b| {
            ed.model
                .families()
                .ok()?
                .into_iter()
                .find(|f| &f.1 == b)
                .map(|f| f.0)
        });
        let base = fam.and_then(|id| ed.model.family_def(id).ok()).unwrap_or_default();
        let mut s = Session::new(FamDoc::new(text), fam);
        let mut meta = Meta::new(base);
        meta.repair = repair;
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
            Err(e) => s.msg = Some((true, e.to_string())),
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
