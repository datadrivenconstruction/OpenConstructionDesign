// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The person's Apply on a worker: the model goes to the worker for the write and its check, and
//! comes back for the rest (the undo step, the reload, the receipt). Meanwhile the window draws
//! only the progress of the write ([`frame`], first thing in the frame), so nothing reads or writes
//! the model while it is away, and a close waits for the Apply. One undo step, as inline.
//! The panel only asks ([`request`]): the model is handed over at the top of the next frame, never
//! in the middle of one. The browser has no threads: there the Apply runs inline ([`start`]).

use super::apply_verify::{Write, Written};
use super::exec::Part;
use super::session::ApplyJob;
use crate::editor::{Editor, OpBefore, OpFn};
use ddc_model::Model;
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

enum Msg {
    Part(Part),
    Done(Box<(Model, Write<'static>, Written)>),
}

type Slot = Arc<Mutex<Option<(Model, Write<'static>)>>>;

/// A write running on its own thread with the model it took from the editor.
pub struct Handle {
    rx: Receiver<Msg>,
    slot: Slot,
    /// Parts heard so far, in order.
    pub parts: Vec<Part>,
    /// Rows written of the rows the card counted, as the task card shows them; its cancel stops
    /// the write between steps, and the one journal entry takes back what was written.
    pub watch: crate::jobs::Watch,
}

/// The stage list of an Apply in the task card.
pub const STAGES: &[&str] = &["job.stage.commit"];

/// The UI thread's stack is not the worker's default: nested geometry needs room.
const STACK: usize = 64 << 20;

/// Runs `w` on a worker with the editor's model; the editor holds an empty model meanwhile and
/// must not be used until [`Handle::poll`] hands the model back. When no worker can start, the
/// editor keeps its model and the write comes back.
pub fn spawn(ed: &mut Editor, w: Write<'static>) -> Result<Handle, Write<'static>> {
    spawn_counted(ed, w, 0)
}

/// [`spawn`] of a card that counted `rows` changes: the bar goes by rows written of those.
pub fn spawn_counted(
    ed: &mut Editor,
    w: Write<'static>,
    rows: usize,
) -> Result<Handle, Write<'static>> {
    spawn_with(ed, w, rows, false)
}

/// With `ticks` the bar goes by the count the model's own long loops tell.
fn spawn_with(
    ed: &mut Editor,
    w: Write<'static>,
    rows: usize,
    ticks: bool,
) -> Result<Handle, Write<'static>> {
    let Ok(away) = Model::open(":memory:") else {
        return Err(w);
    };
    // a write that slipped past the guards fails instead of being lost with the stand-in
    if away.set_query_only(true).is_err() {
        return Err(w);
    }
    let m = std::mem::replace(&mut ed.model, away);
    AWAY.with(|a| a.set(true));
    let (tx, rx) = channel();
    let ctl = crate::jobs::Progress::new();
    ctl.phase("job.stage.commit", 0.0, 1.0);
    ctl.set_total(rows as u64);
    let c = ctl.clone();
    let slot: Slot = Arc::new(Mutex::new(Some((m, w))));
    let taken = slot.clone();
    // numbers read on the worker as the UI thread reads them
    let (units, mark) = (
        crate::units::active_units(),
        crate::units::ui_decimal_mark(),
    );
    #[cfg(test)]
    let hold = HOLD.with(|h| h.borrow_mut().take());
    let work = move || {
        #[cfg(test)]
        if let Some(h) = hold {
            let _ = h.recv();
        }
        crate::units::set_active_units(units);
        crate::units::set_ui_decimal_mark(mark);
        let Some((mut m, w)) = taken.lock().ok().and_then(|mut g| g.take()) else {
            return;
        };
        let parts = tx.clone();
        let bar = c.clone();
        let sink = Box::new(move |p: Part| {
            // more rows than the card counted (derived rows): the total grows, the bar holds
            let (_, t) = bar.counts();
            bar.set_total(t.max(p.rows as u64 + u64::from(!p.last)));
            bar.set(p.rows as u64);
            let _ = parts.send(Msg::Part(p));
        });
        let tok = c.token();
        let count = c.clone();
        let tick: ddc_model::TickFn = Arc::new(move |_, done, total| {
            count.set_total(total);
            count.set(done);
        });
        let run = || {
            if ticks {
                ddc_model::with_ticks(tick.clone(), || w.run(&mut m))
            } else {
                super::exec::with_progress(sink, || w.run(&mut m))
            }
        };
        // the model comes back whatever happens to the write
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ddc_geom::cancel::scope(&tok, run)
        }))
        .unwrap_or_else(|_| Written::failed(STOPPED));
        let _ = tx.send(Msg::Done(Box::new((m, w, done))));
    };
    if crate::jobs::spawn_guarded_sized("ai-apply", Some(STACK), work, |_| {}).is_err() {
        if let Some((m, w)) = slot.lock().ok().and_then(|mut g| g.take()) {
            put_back(ed, m);
            return Err(w);
        }
    }
    Ok(Handle {
        rx,
        slot,
        parts: vec![],
        watch: crate::jobs::Watch::new("ai.apply.starting", ctl),
    })
}

fn put_back(ed: &mut Editor, m: Model) {
    ed.model = m;
    AWAY.with(|a| a.set(false));
}

/// Whether the editor of this thread holds the stand-in: edits, undo, saves and snapshots refuse.
pub fn away() -> bool {
    AWAY.with(Cell::get)
}

#[cfg(test)]
thread_local! {
    /// Test-only: the next worker of this thread waits for a message before it writes.
    pub static HOLD: RefCell<Option<Receiver<()>>> = const { RefCell::new(None) };
}

const STOPPED: &str = "the Apply stopped on an internal error";

impl Handle {
    /// The parts heard since the last poll go to `parts`; once the write is done the model is
    /// back in `ed` and the write and its outcome are returned.
    pub fn poll(&mut self, ed: &mut Editor) -> Option<(Write<'static>, Written)> {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Part(p)) => self.parts.push(p),
                Ok(Msg::Done(b)) => {
                    let (m, w, done) = *b;
                    put_back(ed, m);
                    return Some((w, done));
                }
                Err(TryRecvError::Empty) => return None,
                // a worker that ended before it took the model left it here
                Err(TryRecvError::Disconnected) => {
                    let (m, w) = self.slot.lock().ok().and_then(|mut g| g.take())?;
                    put_back(ed, m);
                    return Some((w, Written::failed(STOPPED)));
                }
            }
        }
    }

    /// The last part heard: rows written so far, in which step.
    pub fn last(&self) -> Option<Part> {
        self.parts.last().copied()
    }
}

/// An Apply of the panel on its way: the session's half and the worker's.
struct Running {
    job: ApplyJob,
    handle: Handle,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    static OP: RefCell<Option<RunningOp>> = const { RefCell::new(None) };
    /// The card revision an Apply was asked for, until the next frame starts it.
    static ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    static AWAY: Cell<bool> = const { Cell::new(false) };
    /// The window was asked to close meanwhile: it is closed once the model is back.
    static CLOSE: Cell<bool> = const { Cell::new(false) };
    static CTX: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

/// Asks for the Apply of card revision `rev`: it starts at the top of the next frame.
pub fn request(rev: u64) {
    ASKED.with(|a| a.set(Some(rev)));
    let ctx = CTX.with(|c| c.borrow().clone());
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

/// Whether an Apply is asked for or running.
pub fn busy() -> bool {
    running() || ASKED.with(Cell::get).is_some()
}

/// Whether an Apply has the model on a worker now.
pub fn running() -> bool {
    RUNNING.with(|r| r.borrow().is_some()) || OP.with(|r| r.borrow().is_some())
}

/// An Apply whose write is over: the session's half, the write's outcome, its parts.
pub type Finished = (ApplyJob, Option<Written>, Vec<Part>);

/// Starts the panel's Apply on a worker, finished by [`frame`] (`None`). Without `away`, without a write
/// to run,
/// without threads (the browser) or when no worker can start, the Apply runs here (`Some`).
pub fn start(ed: &mut Editor, mut job: ApplyJob, away: bool) -> Option<Finished> {
    let Some(mut w) = job.take_write() else {
        return Some((job, None, vec![]));
    };
    if away && cfg!(not(target_arch = "wasm32")) {
        match spawn_counted(ed, w, job.rows()) {
            Ok(handle) => {
                RUNNING.with(|r| *r.borrow_mut() = Some(Running { job, handle }));
                return None;
            }
            Err(back) => w = back,
        }
    }
    let (done, parts) = super::session::run_here(ed, &w);
    job.put_write(w);
    Some((job, Some(done), parts))
}

/// What to do with the editor once a plain operation is over.
pub type Then = Box<dyn FnOnce(&mut Editor, Result<(), ddc_model::Error>)>;

/// A long operation of the app's own on the worker.
struct RunningOp {
    before: OpBefore,
    op: OpFn,
    handle: Handle,
    then: Then,
}

/// Runs `op` on a worker behind the task card titled `title`, with the count the model tells and
/// Cancel; one undo step. Without threads or when no worker can start it runs here.
pub fn start_op(ed: &mut Editor, title: &'static str, op: OpFn, then: Then) {
    if away() {
        then(
            ed,
            Err(ddc_model::Error::Invalid(crate::tr("ai.apply.busy", &[]))),
        );
        return;
    }
    if cfg!(not(target_arch = "wasm32")) {
        let before = ed.op_before();
        if let Ok(mut handle) = spawn_with(ed, Write::plain(op.clone()), 0, true) {
            handle.watch.title = title;
            OP.with(|r| {
                *r.borrow_mut() = Some(RunningOp {
                    before,
                    op,
                    handle,
                    then,
                })
            });
            return;
        }
    }
    let done = ed.run_op(op);
    then(ed, done);
}

/// Hears a running plain operation and finishes it once its write is over.
fn step_op(app: &mut crate::shell::EditorApp) {
    let done = OP.with(|r| {
        let mut g = r.borrow_mut();
        let (_, written) = g.as_mut()?.handle.poll(&mut app.ed)?;
        Some((g.take()?, written))
    });
    if let Some((
        RunningOp {
            before, op, then, ..
        },
        written,
    )) = done
    {
        let r = app.ed.op_done(before, op, written.into_op());
        then(&mut app.ed, r);
    }
}

/// Starts an Apply asked for, hears a running one, finishes one whose write is over.
/// `Some`: the model is away, with the last part heard.
pub fn step(app: &mut crate::shell::EditorApp) -> Option<Option<Part>> {
    if let Some(rev) = ASKED.with(Cell::take) {
        super::ui::apply_asked(app, rev);
    }
    step_op(app);
    if OP.with(|r| r.borrow().is_some()) {
        return Some(None);
    }
    let done = RUNNING.with(|r| {
        let mut g = r.borrow_mut();
        let (w, written) = g.as_mut()?.handle.poll(&mut app.ed)?;
        let Running { mut job, handle } = g.take()?;
        job.put_write(w);
        Some((job, written, handle.parts))
    });
    if let Some((job, written, parts)) = done {
        super::ui::applied(app, job, Some(written), parts);
    }
    RUNNING.with(|r| r.borrow().as_ref().map(|x| x.handle.last()))
}

/// Stops a running Apply at its next step; the write is taken back as one, the model comes back
/// as it was and no undo step is added.
pub fn cancel() {
    RUNNING.with(|r| {
        if let Some(x) = r.borrow().as_ref() {
            x.handle.watch.ctl.cancel();
        }
    });
    OP.with(|r| {
        if let Some(x) = r.borrow().as_ref() {
            x.handle.watch.ctl.cancel();
        }
    });
}

/// The running Apply as the task card shows it.
pub fn view() -> Option<crate::jobs::JobView> {
    OP.with(|r| {
        r.borrow()
            .as_ref()
            .map(|x| x.handle.watch.view(STAGES, None))
    })
    .or_else(|| {
        RUNNING.with(|r| {
            r.borrow()
                .as_ref()
                .map(|x| x.handle.watch.view(STAGES, None))
        })
    })
}

/// Before the app ends outside a frame (a crash, a lost graphics device): waits for a running
/// Apply and finishes it, so what is saved is the model and not its stand-in.
pub fn settle(app: &mut crate::shell::EditorApp) {
    while running() {
        step(app);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// First thing in a frame: while an Apply writes, the window shows its progress and nothing else
/// (true: the frame is drawn). The frame the Apply ends in finishes it and draws as usual.
pub fn frame(app: &mut crate::shell::EditorApp, ctx: &egui::Context) -> bool {
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    if step(app).is_none() {
        if CLOSE.with(|c| c.replace(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        return false;
    }
    // the Apply holds the model: the window waits for it to come back before it closes
    if ctx.input(|i| i.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        CLOSE.with(|c| c.set(true));
    }
    if let Some(v) = view() {
        if crate::shell::tasks_ui::modal(app, ctx, &v) {
            cancel();
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    true
}
