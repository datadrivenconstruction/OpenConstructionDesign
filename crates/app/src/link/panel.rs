// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The connection part of the ERP page (`erp_panel`) and the sending of a revision. Nothing is
//! contacted until the user said yes to the server address shown (`ask`), or presses Send while
//! connected. A connection keeps the project lock alive until it is closed. Network work runs on a
//! worker thread; the window polls it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_link::{ErpUrl, LinkError, LinkFile, OsKeyring, RevisionView, TokenStore};
use ddc_ui::notify::Level;

use super::erp::{self, Fail, LockView, Opened, Session};
use crate::jobs::{self, Poll, Progress};
use crate::shell::EditorApp;

/// The link file's extension (contract §7).
pub const EXT: &str = "ddclink";

enum Done {
    Opened(Result<Opened, Fail>),
    Resumed(Result<Session, Fail>),
    /// The second field: Cancel was pressed, but the ERP had accepted the package by then.
    Published(Result<RevisionView, Fail>, bool),
    /// The context read again and the newest revision it names.
    Status(Result<(ddc_link::Context, Option<RevisionView>), Fail>),
}

type Job = jobs::Job<Done>;

/// Stages of an ERP job in the task card (title: `erp.busy`).
pub const STAGES: &[&str] = &["erp.step.connect", "erp.step.tip", "erp.step.build", "erp.step.upload", "erp.step.reply", "erp.step.download"];

/// The running ERP job for the status bar and the task card.
pub fn view(a: &EditorApp) -> Option<jobs::JobView> {
    a.erp.job.as_ref().map(|j| reply_state(j.view(STAGES, None)))
}

/// Waiting for the ERP's reply the revision is out and cannot be called back: the card offers
/// no Cancel and does not say "cancelling" for a press that changes nothing.
fn reply_state(mut v: jobs::JobView) -> jobs::JobView {
    if v.stage == "erp.step.reply" {
        v.cancellable = false;
        v.cancelling = false;
    }
    v
}

/// Cancel: the worker stops at its next check, closes what it opened and keeps nothing.
pub fn cancel(a: &mut EditorApp) {
    if let Some(j) = &a.erp.job {
        j.cancel();
    }
}

fn is_cancel(d: &Done) -> bool {
    matches!(
        d,
        Done::Opened(Err(Fail::Cancelled)) | Done::Resumed(Err(Fail::Cancelled)) | Done::Published(Err(Fail::Cancelled), _) | Done::Status(Err(Fail::Cancelled))
    )
}

/// Where access keys are kept: the key store of the system.
#[derive(Clone)]
pub(super) struct Tokens(pub(super) Arc<dyn TokenStore>);

impl Default for Tokens {
    fn default() -> Self {
        Tokens(Arc::new(OsKeyring))
    }
}

/// A session whose model has not replaced the open one yet.
struct Waiting {
    session: Session,
    /// The file to be opened; `None`: a new project.
    file: Option<PathBuf>,
    /// The project open before the question.
    before: u64,
}

/// The project a link was made for.
#[derive(Clone, PartialEq, Eq)]
struct Bond {
    /// The model in the editor: every replacement gets another number.
    model: u64,
    uid: i64,
    /// Its file; `None` until the first save.
    path: Option<PathBuf>,
}

impl Bond {
    fn now(a: &EditorApp) -> Option<Bond> {
        let uid = erp::project_uid(a.ed.model.sql())?;
        Some(Bond { model: a.ed.project_id(), uid, path: a.ed.project.path().map(Path::to_path_buf) })
    }
}

/// Whether the open project is the linked one. A file saved under another name is a copy.
fn ours(a: &EditorApp) -> bool {
    let Some(b) = &a.erp.bond else { return false };
    b.model == a.ed.project_id() && (b.path.is_none() || b.path.as_deref() == a.ed.project.path())
}

#[derive(Default)]
pub struct State {
    pub(super) session: Option<Session>,
    bond: Option<Bond>,
    /// The project open when a reconnection was asked for.
    resuming: Option<Bond>,
    /// Connected, while the unsaved work of another project keeps its model from opening.
    waiting: Option<Box<Waiting>>,
    job: Option<Job>,
    /// The open question before a connection.
    pub(super) ask: Option<super::ask::Ask>,
    pub(super) tokens: Tokens,
    message: String,
    status: Option<(Level, String)>,
    /// A link under the status line: (label, address) of the ERP page that fixes it.
    action: Option<(String, String)>,
    /// Address of the ERP the last link file or work folder named; known before a session exists.
    erp_base: Option<String>,
    /// Work folder of the open model when it came from an ERP project and is not connected.
    offer: Option<PathBuf>,
    seen: Option<PathBuf>,
    /// `.ddclink` registration was requested for the current on-state of the link.
    assoc_done: bool,
    /// When a throttled request may be repeated; the status line counts down to it.
    retry_at: Option<web_time::Instant>,
}

impl State {
    pub fn linked(&self) -> bool {
        self.session.is_some()
    }
}

fn base_dir() -> Option<PathBuf> {
    crate::gfx::data_dir()
}

/// The ERP page that issues links for the active project and offers the editor download.
fn editor_page(base: &str) -> String {
    format!("{}/design/editor", base.trim_end_matches('/'))
}

/// Says it on the ERP page, which opens so that the answer is never hidden.
fn say(a: &mut EditorApp, level: Level, text: String) {
    crate::erp_panel::show(a);
    a.erp.status = Some((level, text));
    a.erp.action = None;
    a.erp.retry_at = None;
}

fn clear_status(a: &mut EditorApp) {
    a.erp.status = None;
    a.erp.action = None;
    a.erp.retry_at = None;
}

/// Shows a failure with the ERP page that resolves it, when there is one.
fn fail(a: &mut EditorApp, f: &Fail) {
    crate::erp_panel::show(a);
    let text = fail_text(&a.sh.cat, a.erp.erp_base.as_deref(), f);
    let action = fail_action(&a.sh.cat, a.erp.erp_base.as_deref(), f);
    a.erp.status = Some((Level::Error, text));
    a.erp.action = action;
    a.erp.retry_at = match f {
        Fail::Link(LinkError::Throttled { retry_after: Some(s) }) => Some(web_time::Instant::now() + std::time::Duration::from_secs(*s)),
        _ => None,
    };
}

fn fail_action(cat: &ddc_ui::i18n::Catalog, base: Option<&str>, f: &Fail) -> Option<(String, String)> {
    let base = base?;
    let key = match f {
        Fail::Link(LinkError::Unsupported { .. }) => "erp.action.download",
        Fail::Link(LinkError::CodeGone) | Fail::Link(LinkError::Unauthorized) | Fail::Link(LinkError::NoToken) => {
            "erp.action.new_link"
        }
        _ => return None,
    };
    Some((cat.t(key), editor_page(base)))
}

fn is_link(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXT))
}

/// Takes the `.ddclink` files out of what the open door received; the rest is returned.
pub fn take_links(a: &mut EditorApp, inputs: Vec<PathBuf>) -> Vec<PathBuf> {
    let (links, rest): (Vec<PathBuf>, Vec<PathBuf>) = inputs.into_iter().partition(|p| is_link(p));
    if let Some(first) = links.into_iter().next() {
        ask_open(a, first);
    }
    rest
}

fn spawn(a: &mut EditorApp, work: impl FnOnce(&Arc<Progress>) -> Done + Send + 'static) {
    a.erp.job = Some(Job::spawn("erp.busy", move |c| {
        let d = work(c);
        if is_cancel(&d) {
            Err(jobs::CANCELLED.to_string())
        } else {
            Ok(d)
        }
    }));
    clear_status(a);
}

/// Reads a link file and asks; its code is not used before the yes.
fn ask_open(a: &mut EditorApp, file: PathBuf) {
    let link = match LinkFile::read(&file) {
        Ok(l) => l,
        Err(e) => return fail(a, &Fail::Link(e)),
    };
    let base = link.erp.base.clone();
    let then = move |a: &mut EditorApp| {
        if LinkFile::read(&file).ok().as_ref() != Some(&link) {
            changed(a);
            return ask_open(a, file);
        }
        if !a.prefs.erp_link {
            a.prefs.erp_link = true;
            a.prefs.save();
        }
        start_open(a, file, link);
    };
    let said = base.clone();
    let no = move |a: &mut EditorApp| {
        if a.prefs.erp_link {
            let t = a.sh.cat.t("erp_ask.no");
            return say(a, Level::Info, t);
        }
        // the link stays unused: say how to connect later
        let t = a.sh.cat.tf("erp.consent.later", &[("setting", &a.sh.cat.t("erp.settings"))]);
        say(a, Level::Info, t);
        a.erp.action = Some((a.sh.cat.t("erp.action.new_link"), editor_page(&said)));
    };
    if super::ask::put(a, &base, "erp.consent.body", true, Box::new(then), Box::new(no)) {
        a.erp.erp_base = Some(base);
    }
}

/// What the user saw is no longer what the file says: it is asked again.
fn changed(a: &mut EditorApp) {
    let t = a.sh.cat.t("erp_ask.changed");
    a.sh.toasts.push(Level::Warning, t, None);
}

/// Asks before the project of a work folder is connected again.
pub(super) fn ask_resume(a: &mut EditorApp, work: PathBuf) {
    let at = match erp::work_link(&work) {
        Ok(x) => x,
        Err(e) => return fail(a, &e),
    };
    let base = at.0.base.clone();
    let open = Bond::now(a);
    // another model lying in the folder is not the project it was linked for
    if open.is_none() || open.as_ref().map(|b| b.uid) != erp::work_uid(&work) {
        let t = a.sh.cat.t("erp_ask.unknown");
        return say(a, Level::Error, t);
    }
    let then = move |a: &mut EditorApp| {
        if open.is_none() || Bond::now(a) != open {
            return super::ask::say_no(a);
        }
        if erp::work_link(&work).ok().as_ref() != Some(&at) {
            changed(a);
            return ask_resume(a, work);
        }
        start_resume(a, at.0, at.1, open);
    };
    super::ask::put(a, &base, "erp_ask.resume", true, Box::new(then), Box::new(super::ask::say_no));
}

fn start_open(a: &mut EditorApp, file: PathBuf, link: LinkFile) {
    if busy(a) {
        a.sh.toasts.push(Level::Info, a.sh.cat.t("erp.busy"), None);
        return;
    }
    let Some(base) = base_dir() else {
        let t = a.sh.cat.t("erp.err.no_data_dir");
        say(a, Level::Error, t);
        return;
    };
    // before the new lock is taken: the old release must not free it
    disconnect(a);
    a.erp.erp_base = Some(link.erp.base.clone());
    let tokens = a.erp.tokens.clone();
    spawn(a, move |c| Done::Opened(erp::open_read_with(&file, &link, &*tokens.0, &base, c)));
}

fn start_resume(a: &mut EditorApp, at: ErpUrl, project: String, open: Option<Bond>) {
    if busy(a) {
        a.sh.toasts.push(Level::Info, a.sh.cat.t("erp.busy"), None);
        return;
    }
    let Some(base) = base_dir() else { return };
    disconnect(a);
    a.erp.resuming = open;
    a.erp.erp_base = Some(at.base.clone());
    let tokens = a.erp.tokens.clone();
    spawn(a, move |c| Done::Resumed(erp::resume_at_with(&at, &project, &*tokens.0, &base, c)));
}

/// "Publish to ERP": saves the model (into the work folder when it has no file yet), then
/// builds and uploads the revision on the worker.
fn start_publish(a: &mut EditorApp) {
    if !ours(a) {
        return fail(a, &Fail::WrongProject);
    }
    let Some(uid) = a.erp.bond.as_ref().map(|b| b.uid) else { return };
    let Some(s) = &a.erp.session else { return };
    let file = match a.ed.project.path() {
        Some(p) if !a.ed.project.read_only() => p.to_path_buf(),
        _ => s.work.join("model.ddc"),
    };
    let saved = if a.ed.project.path() != Some(file.as_path()) {
        a.ed.save_project_as(&file)
    } else if a.ed.is_dirty() {
        a.ed.save_project()
    } else {
        Ok(())
    };
    if let Err(e) = saved {
        let t = a.sh.cat.tf("erp.err.save", &[("detail", &e.to_string())]);
        say(a, Level::Error, t);
        return;
    }
    // a new or read-only project got its file in the work folder: still the linked one
    if let Some(b) = a.erp.bond.as_mut() {
        b.path = Some(file.clone());
    }
    let msg = Some(a.erp.message.trim().to_string()).filter(|m| !m.is_empty());
    let job = match s.publish_job(&file, msg) {
        Ok(j) => j.only(uid),
        Err(e) => {
            fail(a, &e);
            return;
        }
    };
    spawn(a, move |c| {
        let r = job.run_with(c, &mut |_| {});
        let late = r.is_ok() && c.is_cancelled();
        Done::Published(r, late)
    });
}

/// "Check status": reads the context and the newest revision again. Nothing is sent, no lock is taken.
pub(crate) fn check_status(a: &mut EditorApp) {
    if busy(a) || !ours(a) {
        return;
    }
    let Some(s) = &a.erp.session else { return };
    let (client, project) = (s.linked.client.clone(), s.linked.project_id.clone());
    spawn(a, move |c| {
        c.phase("erp.step.tip", 0.0, 1.0);
        let read = || -> Result<_, Fail> {
            let ctx = client.context(&project)?;
            let rev = match &ctx.latest_revision {
                Some(l) => Some(client.revision(&l.revision_id)?),
                None => None,
            };
            Ok((ctx, rev))
        };
        let r = if c.is_cancelled() { Err(Fail::Cancelled) } else { read() };
        c.finish();
        Done::Status(r)
    });
}

/// The last package as the page shows it: the fullest view this session has.
pub(crate) fn last_of(s: &Session) -> Option<super::last::Last> {
    let newest = s.ctx.latest_revision.as_ref();
    match &s.revision {
        // a newer one sent from elsewhere wins over the one this editor knows in full
        Some(r) if newest.is_none_or(|l| l.number <= r.number) => Some(super::last::Last::of(r)),
        _ => newest.map(super::last::Last::latest),
    }
}

/// What the user reads for a failure: the link errors that ask for an action have their own text.
fn fail_text(c: &ddc_ui::i18n::Catalog, base: Option<&str>, f: &Fail) -> String {
    match f {
        Fail::Link(LinkError::Unsupported { supported }) => {
            let list = supported.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
            let t = c.tf("erp.err.unsupported", &[("list", if list.is_empty() { "?" } else { list.as_str() })]);
            match base {
                Some(b) => format!("{t}. {}", c.tf("erp.err.unsupported.page", &[("url", &editor_page(b))])),
                None => format!("{t}. {}", c.t("erp.err.unsupported.admin")),
            }
        }
        Fail::Link(LinkError::CodeGone) => c.t("erp.err.code_gone"),
        Fail::Link(LinkError::Unauthorized) | Fail::Link(LinkError::NoToken) => c.t("erp.err.unauthorized"),
        Fail::Link(LinkError::LockLost) => c.t("erp.err.lock_lost"),
        Fail::Link(LinkError::LockHeld { held_by, .. }) => c.tf("erp.lock.held", &[("name", held_by)]),
        Fail::Link(LinkError::ParentMoved { .. }) => c.t("erp.err.parent_moved"),
        Fail::Link(LinkError::Throttled { retry_after: Some(s) }) => c.tf("erp.err.throttled_in", &[("s", &s.to_string())]),
        Fail::Link(LinkError::Throttled { retry_after: None }) => c.t("erp.err.throttled"),
        Fail::WrongProject => c.t("erp_ask.other"),
        Fail::Imported(n) => c.tf("erp.err.imported", &[("n", &n.to_string())]),
        Fail::Queued(_) => c.t("erp.err.queued"),
        Fail::QueueConflict(_) => c.t("erp.err.queue_conflict"),
        Fail::Link(LinkError::Network(d)) => c.tf("erp.err.network", &[("detail", d)]),
        other => c.tf("erp.err.other", &[("detail", &other.to_string())]),
    }
}

/// The throttle line for `left` seconds still to wait.
fn throttle_line(c: &ddc_ui::i18n::Catalog, left: u64) -> String {
    if left == 0 {
        c.t("erp.err.throttled_ready")
    } else {
        c.tf("erp.err.throttled_in", &[("s", &left.to_string())])
    }
}

/// Whole seconds from `now` to `at`, rounded up.
fn secs_left(at: web_time::Instant, now: web_time::Instant) -> u64 {
    let d = at.saturating_duration_since(now);
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}

/// Ticks the throttle countdown; the status turns to "try again" when it ends.
fn tick_retry(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(at) = a.erp.retry_at else { return };
    let left = secs_left(at, web_time::Instant::now());
    let line = throttle_line(&a.sh.cat, left);
    if left == 0 {
        a.erp.retry_at = None;
        a.erp.status = Some((Level::Info, line));
    } else {
        a.erp.status = Some((Level::Error, line));
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn poll(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(job) = a.erp.job.as_mut() else { return };
    // a revision the ERP already accepted counts even when Cancel came too late
    let done = match job.poll_finished() {
        Poll::Running => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Poll::Done(d) => d,
        Poll::Cancelled => {
            a.erp.job = None;
            a.sh.toasts.push(Level::Info, a.sh.cat.t("job.cancelled"), None);
            clear_status(a);
            return;
        }
        Poll::Failed(e) => {
            a.erp.job = None;
            let t = a.sh.cat.tf("erp.err.other", &[("detail", &e)]);
            say(a, Level::Error, t);
            return;
        }
    };
    a.erp.job = None;
    match done {
        Done::Opened(Ok(o)) => {
            crate::erp_panel::show(a);
            a.erp.erp_base = Some(o.session.linked.erp.base.clone());
            a.erp.offer = None;
            let before = a.ed.project_id();
            let w = Waiting { session: o.session, file: o.model, before };
            match w.file.clone() {
                Some(p) => {
                    crate::shell::project_seam::open_project(a, p);
                    a.erp.waiting = Some(Box::new(w));
                }
                None if crate::shell::project_seam::new_project(a, None) => adopt(a, w.session),
                // refused without a question: another project stays open
                None if !a.project_ui.modal() => stay(a, w),
                None => a.erp.waiting = Some(Box::new(w)),
            }
        }
        Done::Resumed(Ok(_)) if !a.erp.resuming.as_ref().is_some_and(|b| Bond::now(a).as_ref() == Some(b)) => {
            a.erp.resuming = None;
            let t = a.sh.cat.t("erp_ask.left");
            say(a, Level::Info, t);
        }
        Done::Resumed(Ok(s)) => {
            a.erp.bond = a.erp.resuming.take();
            a.erp.erp_base = Some(s.linked.erp.base.clone());
            a.erp.session = Some(s);
            a.erp.offer = None;
        }
        Done::Opened(Err(e)) | Done::Resumed(Err(e)) => fail(a, &e),
        Done::Published(r, late) => {
            if let Some(s) = a.erp.session.as_mut() {
                s.published(&r);
            }
            match r {
                Ok(v) => {
                    a.erp.message.clear();
                    let t = sent_text(&a.sh.cat, &v, late);
                    a.sh.toasts.push(Level::Success, t.clone(), None);
                    say(a, Level::Success, t);
                }
                Err(e) => fail(a, &e),
            }
        }
        Done::Status(Ok((ctx, rev))) => {
            if let Some(s) = a.erp.session.as_mut().filter(|s| s.linked.project_id == ctx.project.id) {
                s.ctx = ctx;
                if rev.is_some() {
                    s.revision = rev;
                }
            }
        }
        Done::Status(Err(e)) => fail(a, &e),
    }
}

/// What the person reads after a send: the revision number, and that the ERP does not take the
/// quantities yet when they were left out.
fn sent_text(c: &ddc_ui::i18n::Catalog, v: &RevisionView, late: bool) -> String {
    let t = c.tf(if late { "erp.published_late" } else { "erp.published" }, &[("n", &v.number.to_string())]);
    if v.has_role("qto") {
        return t;
    }
    format!("{t}. {}", c.t("erp.no_qto"))
}

fn adopt(a: &mut EditorApp, session: Session) {
    let name = session.ctx.project.name.clone();
    a.erp.seen = a.ed.project.path().map(Path::to_path_buf);
    a.erp.offer = None;
    a.erp.bond = Bond::now(a);
    let bound = a.erp.bond.as_ref().map(|b| erp::bind_work(&session.work, b.uid));
    if let Some(Err(e)) = bound {
        fail(a, &e);
    }
    a.erp.session = Some(session);
    a.sh.toasts.push(Level::Info, a.sh.cat.tf("erp.connected", &[("name", &name)]), None);
}

/// The session starts once its model is the open one. When another project stays open, the
/// session is dropped (which releases the lock): its Send would carry the wrong model.
fn settle(a: &mut EditorApp) {
    let Some(w) = &a.erp.waiting else { return };
    let here = match &w.file {
        Some(p) => a.ed.project.path() == Some(p.as_path()),
        None => a.ed.project_id() != w.before && a.ed.project.path().is_none() && !a.ed.is_dirty(),
    };
    if !here && a.project_ui.undecided() {
        return;
    }
    let Some(w) = a.erp.waiting.take() else { return };
    if here {
        adopt(a, w.session);
    } else {
        stay(a, *w);
    }
}

fn stay(a: &mut EditorApp, w: Waiting) {
    drop(w);
    let t = a.sh.cat.t("erp_ask.kept");
    say(a, Level::Info, t);
}

/// Ends the link and gives the lock back.
fn disconnect(a: &mut EditorApp) {
    a.erp.bond = None;
    if let Some(mut s) = a.erp.session.take() {
        let _ = s.close();
    }
}

/// Leaving the linked project ends its link; a running upload of it finishes first.
fn leave(a: &mut EditorApp) {
    if a.erp.session.is_none() || busy(a) {
        return;
    }
    if !ours(a) {
        let same = a.erp.bond.as_ref().is_some_and(|b| b.model == a.ed.project_id());
        disconnect(a);
        let t = a.sh.cat.t(if same { "erp_ask.copy" } else { "erp_ask.left" });
        return say(a, Level::Info, t);
    }
    // the first save gives the new project its file
    if let Some(p) = a.ed.project.path().map(Path::to_path_buf) {
        if let Some(b) = a.erp.bond.as_mut().filter(|b| b.path.is_none()) {
            b.path = Some(p);
        }
    }
}

/// The open model changed: offer to reconnect when it belongs to an ERP project.
fn watch_model(a: &mut EditorApp) {
    let now = a.ed.project.path().map(Path::to_path_buf);
    if now == a.erp.seen {
        return;
    }
    a.erp.seen = now.clone();
    if a.erp.session.is_some() {
        return;
    }
    a.erp.offer = now.as_deref().and_then(erp::work_of).filter(|_| a.prefs.erp_link);
    if a.erp.offer.is_some() {
        crate::erp_panel::show(a);
    }
}

fn lock_line(a: &EditorApp, s: &Session) -> (Level, String) {
    let c = &a.sh.cat;
    match s.lock() {
        LockView::Mine => (Level::Success, c.t("erp.lock.mine")),
        LockView::HeldBy(n) => (Level::Warning, c.tf("erp.lock.held", &[("name", &n)])),
        LockView::Lost => (Level::Error, c.t("erp.err.lock_lost")),
        LockView::ReadOnly => (Level::Info, c.t("erp.lock.read_only")),
        LockView::Stopped(v) => (Level::Error, fail_text(c, a.erp.erp_base.as_deref(), &Fail::Link(LinkError::Unsupported { supported: v }))),
        LockView::Unauthorized => (Level::Error, c.t("erp.err.unauthorized")),
        LockView::Released => (Level::Info, c.t("erp.lock.none")),
    }
}

fn level_color(th: &ddc_ui::Theme, l: Level) -> egui::Color32 {
    th.c(match l {
        Level::Error => "error",
        Level::Warning => "warning",
        Level::Success => "success",
        _ => "text.secondary",
    })
}

#[derive(Default)]
struct Clicks {
    relock: bool,
    status: bool,
    close: bool,
    connect: bool,
    cancel: bool,
}

pub(crate) fn linked(a: &EditorApp) -> bool {
    a.erp.session.is_some()
}

pub(crate) fn busy(a: &EditorApp) -> bool {
    a.erp.job.is_some() || a.erp.waiting.is_some()
}

/// What the user writes about the revision.
pub(crate) fn message(a: &mut EditorApp) -> &mut String {
    &mut a.erp.message
}

/// Why the session cannot send now; `None`: it can.
pub(crate) fn blocked(a: &EditorApp) -> Option<String> {
    let c = &a.sh.cat;
    let Some(s) = &a.erp.session else { return Some(c.t("erp_panel.send.no_link")) };
    if !ours(a) {
        Some(c.t("erp_ask.other"))
    } else if busy(a) {
        Some(c.t("erp.busy"))
    } else if !s.ctx.permissions.can_publish {
        Some(c.t("erp.lock.read_only"))
    } else if !s.can_publish() {
        Some(c.t("erp.publish.needs_lock"))
    } else {
        None
    }
}

/// Saves the model, builds the revision and sends it: only from the second press of the page.
pub(crate) fn send(a: &mut EditorApp) {
    if crate::project_ui::requant::asks_first(a, crate::project_ui::requant::Again::Call(send)) {
        return;
    }
    if blocked(a).is_none() {
        start_publish(a);
    }
}

/// The last package this computer sent or fetched for the open project, when it is still kept.
pub(crate) fn kept_package(a: &EditorApp) -> Option<PathBuf> {
    let work = match &a.erp.session {
        Some(s) => s.work.clone(),
        None => erp::work_of(a.ed.project.path()?)?,
    };
    let sent = |p: &PathBuf| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        n.ends_with(".ddcrev") && !n.ends_with(".parent.ddcrev")
    };
    std::fs::read_dir(work.join("revs"))
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(sent)
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

/// «Sending the revision · 3 of 12 MB · 0:07»: phase, count or bytes, time since the start.
fn running_line(c: &ddc_ui::i18n::Catalog, v: &jobs::JobView) -> String {
    format!("{} · {}", crate::shell::tasks_ui::run_info(c, v), jobs::clock(v.elapsed))
}

/// The connection: project, newest revision, who edits, what is running and what went wrong.
pub(crate) fn section(a: &mut EditorApp, ui: &mut egui::Ui) {
    let step = view(a);
    let th = ddc_ui::theme::of(ui.ctx());
    let mut k = Clicks::default();
    let c = &a.sh.cat;
    if let Some(s) = &a.erp.session {
        let last = last_of(s);
        let name = &s.ctx.project.name;
        let r = ui.add(egui::Label::new(th.rich(ddc_ui::theme::Role::BodyStrong, name)).truncate());
        crate::ui_kit::user_text_tip(r, name, name.as_str());
        match &last {
            Some(l) => {
                let col = level_color(&th, super::last::level(&l.status));
                for (i, t) in super::last::lines(c, l).iter().enumerate() {
                    let (role, col) = if i == 0 { (ddc_ui::theme::Role::Body, Some(col)) } else { (ddc_ui::theme::Role::Caption, Some(th.c("text.secondary"))) };
                    crate::erp_panel::page::say(ui, &th, role, t, col);
                }
            }
            None => crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Body, &c.t("erp.revision.none"), None),
        }
        let (lv, lt) = lock_line(a, s);
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Body, &lt, Some(level_color(&th, lv)));
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Caption, &s.linked.erp.base, Some(th.c("text.secondary")));
        let t = c.t("erp_ask.rule");
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Caption, &t, Some(th.c("text.secondary")));
        if s.lock() == LockView::Mine {
            let t = c.t("erp_ask.beat");
            crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Caption, &t, Some(th.c("text.secondary")));
        }
        ui.horizontal_wrapped(|ui| {
            if s.lock() == LockView::Lost && step.is_none() {
                k.relock = crate::ui_kit::secondary_button(ui, c.t("erp.lock.retake")).clicked();
            }
            let (label, tip, busy) = (c.t("erp.last.check"), c.t("erp.last.check_tip"), c.t("erp.busy"));
            let r = ui.add_enabled_ui(step.is_none(), |ui| ddc_ui::widgets::Button::secondary(&label).tooltip(&tip, "").show(ui, &th)).inner;
            k.status = r.on_disabled_hover_text(busy).clicked();
            k.close = step.is_none() && crate::ui_kit::secondary_button(ui, c.t("erp.disconnect")).clicked();
        });
    } else if let Some(w) = &a.erp.offer {
        let name = w.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Body, &c.tf("erp.offer", &[("name", &name)]), None);
        let why = step.is_some().then(|| c.t("erp.busy"));
        k.connect = crate::ui_kit::primary_click(ui, c.t("erp.connect"), why.as_deref());
    } else if step.is_none() {
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Body, &c.t("erp_panel.link.none"), Some(th.c("text.secondary")));
    }
    if let Some(v) = &step {
        ui.horizontal(|ui| {
            ddc_ui::widgets::surface::spinner(ui, &th);
            ui.label(th.rich(ddc_ui::theme::Role::Body, &running_line(c, v)));
        });
        crate::shell::tasks_ui::run_bar(ui, &th, v);
        k.cancel = crate::ui_kit::secondary_button(ui, c.t("job.cancel")).clicked();
    }
    if let Some((l, t)) = &a.erp.status {
        crate::erp_panel::page::say(ui, &th, ddc_ui::theme::Role::Body, t, Some(level_color(&th, *l)));
    }
    if let Some((label, url)) = &a.erp.action {
        crate::ui_kit::hyperlink_to(ui, ddc_ui::rtl::display(label).into_owned(), url);
    }
    if k.relock && ours(a) {
        if let Some(s) = a.erp.session.as_mut() {
            let r = s.take_lock();
            if let Err(e) = r {
                fail(a, &e);
            } else {
                clear_status(a);
            }
        }
    }
    if k.status {
        check_status(a);
    }
    if k.connect {
        if let Some(w) = a.erp.offer.clone() {
            ask_resume(a, w);
        }
    }
    if k.cancel {
        cancel(a);
    }
    if k.close {
        disconnect(a);
        clear_status(a);
    }
}

/// True once per switch-on of the link (and once per launch while it is on, which also
/// refreshes the registered exe path); never while the link is off.
fn assoc_due(done: &mut bool, link_on: bool) -> bool {
    let go = link_on && !*done;
    *done = link_on;
    go
}

/// The consent card for one waiting model, drawn alone for the layout contract.
#[cfg(test)]
pub(crate) fn consent_layout_probe(a: &mut EditorApp) -> crate::layout_contract::Probe {
    super::ask::put(a, "https://erp.example.org:8443/design", "erp.consent.body", true, Box::new(|_| {}), Box::new(|_| {}));
    crate::layout_contract::probe_id(egui::Id::new(("ddc.modal", "erp.consent")), |ctx| super::ask::window(a, ctx))
}

pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    // only with a settings file: screenshots and tests never touch the OS registration
    if a.prefs.path.is_some() && !crate::open::assoc_busy(a) && assoc_due(&mut a.erp.assoc_done, a.prefs.erp_link)
        // a launch with the link on rewrites the registry only when it points elsewhere
        && !crate::os_assoc::link_current()
    {
        let req = crate::os_assoc::Req { register: true, default_models: false };
        a.open.assoc_quiet = true;
        crate::open::assoc_start(a, req);
    }
    frame_work(a, ctx);
    super::ask::window(a, ctx);
}

/// What a frame does besides drawing.
pub(super) fn frame_work(a: &mut EditorApp, ctx: &egui::Context) {
    poll(a, ctx);
    settle(a);
    leave(a);
    watch_model(a);
    tick_retry(a, ctx);
}

#[cfg(test)]
mod assoc_tests {
    use super::assoc_due;

    #[test]
    fn registers_once_when_the_link_turns_on_never_while_off() {
        let mut done = false;
        assert!(!assoc_due(&mut done, false));
        assert!(assoc_due(&mut done, true));
        assert!(!assoc_due(&mut done, true));
        assert!(!assoc_due(&mut done, false));
        assert!(assoc_due(&mut done, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::i18n::{Catalog, Lang};

    #[test]
    fn a_send_without_quantities_says_so() {
        let c = Catalog::new(Lang::En);
        let view = |files: serde_json::Value| -> RevisionView {
            serde_json::from_value(serde_json::json!({
                "revision_id": "r", "project_id": "p", "number": 4, "parent_revision_id": null, "status": "shared",
                "source_kind": "editor", "brief_version": null, "depth_level": "D3", "message": "", "bim_model_id": null,
                "package_sha256": "a", "package_bytes": 1, "created_at": "2026-12-10T08:05:00Z", "manifest": {"files": files},
            }))
            .unwrap()
        };
        let old = view(serde_json::json!([{"role": "elements", "path": "elements.parquet"}]));
        let new = view(serde_json::json!([{"role": "elements", "path": "elements.parquet"}, {"role": "qto", "path": "qto.json"}]));
        for late in [false, true] {
            let (o, n) = (sent_text(&c, &old, late), sent_text(&c, &new, late));
            assert!(o.starts_with(&n) && n.contains('4') && !n.contains("uantities"), "{n}");
            assert!(o.contains("Quantities were not sent"), "{o}");
        }
    }

    #[test]
    fn cancel_while_waiting_for_the_reply_is_not_offered() {
        let c = jobs::Progress::new();
        let replied = std::cell::Cell::new(false);
        c.phase("erp.step.upload", 0.5, 1.0);
        assert!(super::super::erp::upload_tick(&c, &replied, 10, 100));
        assert!(!replied.get());
        // the last byte goes out before any Cancel: the reply phase begins
        assert!(super::super::erp::upload_tick(&c, &replied, 100, 100));
        assert!(replied.get());
        c.cancel();
        let w = jobs::Watch::new("erp.busy", c);
        let v = reply_state(w.view(STAGES, None));
        assert_eq!(v.stage, "erp.step.reply");
        assert!(!v.cancellable && !v.cancelling);
    }

    #[test]
    fn cancel_during_the_upload_is_still_a_cancel() {
        let c = jobs::Progress::new();
        c.phase("erp.step.upload", 0.5, 1.0);
        c.cancel();
        assert!(!super::super::erp::upload_tick(&c, &std::cell::Cell::new(false), 10, 100));
        let v = reply_state(jobs::Watch::new("erp.busy", c).view(STAGES, None));
        assert!(v.cancellable && v.cancelling);
    }

    use web_time::{Duration, Instant};

    const BASE: &str = "https://erp.example/";

    fn each(f: impl Fn(&Catalog, Lang)) {
        for l in [Lang::En, Lang::Ru] {
            f(&Catalog::new(l), l);
        }
    }

    #[test]
    fn unsupported_text_shows_update_address() {
        each(|c, _| {
            let f = Fail::Link(LinkError::Unsupported { supported: vec![1, 2] });
            let t = fail_text(c, Some(BASE), &f);
            assert!(t.contains("https://erp.example/design/editor"), "{t}");
            assert!(t.contains("1, 2"), "{t}");
            let (label, url) = fail_action(c, Some(BASE), &f).expect("download button");
            assert_eq!(url, "https://erp.example/design/editor");
            assert_eq!(label, c.t("erp.action.download"));
            // no address known: the text sends to the admin, no button
            assert_eq!(fail_text(c, None, &f).contains("http"), false);
            assert!(fail_action(c, None, &f).is_none());
        });
    }

    #[test]
    fn code_gone_has_reopen_button() {
        each(|c, _| {
            let f = Fail::Link(LinkError::CodeGone);
            let (label, url) = fail_action(c, Some(BASE), &f).expect("button");
            assert_eq!(url, "https://erp.example/design/editor");
            assert_eq!(label, c.t("erp.action.new_link"));
            assert_ne!(label, "erp.action.new_link");
            assert!(fail_action(c, None, &f).is_none());
        });
    }

    #[test]
    fn throttle_counts_down_and_ends() {
        each(|c, _| {
            let f = Fail::Link(LinkError::Throttled { retry_after: Some(30) });
            assert!(fail_text(c, None, &f).contains("30"));
            assert!(throttle_line(c, 7).contains('7'));
            assert!(!throttle_line(c, 7).contains("{s}"));
            let ready = throttle_line(c, 0);
            assert_ne!(ready, "erp.err.throttled_ready");
            assert_ne!(ready, throttle_line(c, 1));
        });
        let now = Instant::now();
        let at = now + Duration::from_millis(2300);
        assert_eq!(secs_left(at, now), 3);
        assert_eq!(secs_left(at, now + Duration::from_millis(1400)), 1);
        assert_eq!(secs_left(at, at), 0);
        assert_eq!(secs_left(at, at + Duration::from_secs(5)), 0);
    }

    #[test]
    fn consent_later_names_the_setting() {
        each(|c, _| {
            let setting = c.t("erp.settings");
            let t = c.tf("erp.consent.later", &[("setting", &setting)]);
            assert!(t.contains(&setting), "{t}");
            assert!(!t.contains('{'), "{t}");
        });
    }
}
