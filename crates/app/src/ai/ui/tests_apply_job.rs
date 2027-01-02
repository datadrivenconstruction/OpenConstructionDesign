// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The panel's Apply on a worker, driven as a person drives it: click, frames, commands, close.
use super::*;
use crate::ai::apply_job;
use crate::editor::{Editor, OpFn};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(60);

fn walls(a: &EditorApp) -> i64 {
    a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

/// An app whose model holds one undo step, and a card that adds one wall; Apply is clicked.
fn asked() -> EditorApp {
    let mut a = waiting(|_| ());
    with(|st| {
        st.apply_away_from = Some(1);
        st.run(&mut a, Action::Apply);
    });
    a
}

/// The app of [`asked`] with the card waiting; `before` runs on the model first.
fn waiting(before: fn(&mut EditorApp)) -> EditorApp {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.run_op(OpFn(Arc::new(|m: &mut Model| m.add_level("kept", 30.0).map(|_| ())))).unwrap();
    before(&mut a);
    use ddc_ai::fake::Script;
    let wall = serde_json::json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
    let provider = ddc_ai::fake::ScriptedProvider::new(vec![
        vec![Script::Tool { name: "create_elements".into(), args: wall }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = crate::ai::SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: format!("apply-job-{:?}", std::thread::current().id()),
        allow_snapshots: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::ViewCtx {
        view: "plan".to_string(),
        level: a.ed.level,
        units: a.ed.tool.units,
        ..Default::default()
    };
    let mut s = crate::ai::UiSession::start(&a.ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    s.send_turn(&a.ed, "a wall".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    let rev = s.plan_rev();
    s.review(Some(rev));
    assert!(s.wait_idle(&mut a.ed, WAIT));
    assert!(s.can_apply(), "{:?}", s.plan().map(|p| &p.issues));
    let rev = s.plan_rev();
    with_session(|x| *x = Some(s));
    with(|st| st.shown_rev = rev);
    a
}

fn end_session() -> Option<AiError> {
    let ended = with_session(|x| x.take());
    drop(ended);
    with(|st| st.error.clone())
}

/// Frames until the model is back.
fn frames(a: &mut EditorApp) {
    let t = Instant::now();
    while apply_job::step(a).is_some() {
        assert!(t.elapsed() < WAIT, "the Apply did not come back");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Apply is clicked and the next frame started its worker, which waits for the sender.
fn held() -> (EditorApp, std::sync::mpsc::Sender<()>) {
    let mut a = asked();
    let (go, wait) = std::sync::mpsc::channel();
    apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
    assert!(apply_job::step(&mut a).is_some(), "the next frame hands the model to the worker");
    (a, go)
}

/// Whatever runs in the rest of the asking frame still sees the model.
#[test]
fn a_big_apply_leaves_the_model_in_the_frame_it_was_asked_in() {
    let mut a = asked();
    assert!(apply_job::busy(), "asked for, not yet started");
    assert!(!apply_job::running());
    let top = a.ed.model.op_top().unwrap();
    assert!(top > 0, "the model, not its stand-in");
    // a cache row: a `meta` or element write would make the plan stale and refuse the Apply
    let mark = "INSERT INTO comp_thumb(family, size, hash, rgba) VALUES(-7, 1, 't.frame', x'00')";
    a.ed.model.sql().execute(mark, []).unwrap();
    assert!(apply_job::step(&mut a).is_some());
    frames(&mut a);
    assert_eq!(end_session(), None);
    assert!(!apply_job::busy());
    assert_eq!(walls(&a), 1);
    assert_eq!(a.ed.model.op_top().unwrap(), top + 1, "one undo step");
    let kept: i64 =
        a.ed.model.sql().query_row("SELECT count(*) FROM comp_thumb WHERE hash = 't.frame'", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 1, "a write of the asking frame is not lost");
    a.ed.undo();
    assert_eq!(walls(&a), 0);
}

/// Edits, undo, redo, commands, saves and autosaves refuse while the worker has the model, and
/// nothing of the history or of the model is lost by the attempts.
#[test]
fn nothing_runs_against_the_stand_in_while_the_worker_has_the_model() {
    let (mut a, go) = held();
    let dir = std::env::temp_dir().join(format!("ddc_apply_away_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let steps = a.ed.undo_len();
    // every way past the guards is listed, not only the first
    let mut past: Vec<&str> = vec![];
    if a.ed.model.add_level("lost", 60.0).is_ok() {
        past.push("a write of the stand-in");
    }
    if a.ed.run_op(OpFn(Arc::new(|_: &mut Model| Ok(())))).is_ok() {
        past.push("an edit");
    }
    let mut ran = false;
    a.run_as("edit.undo", |_| {
        ran = true;
        true
    });
    if ran {
        past.push("a command");
    }
    a.ed.undo();
    if a.ed.undo_len() != steps {
        past.push("undo");
    }
    a.ed.status = None;
    a.ed.redo();
    let busy = crate::tr("ai.apply.busy", &[]);
    if !a.ed.status.as_ref().is_some_and(|x| x.contains(&busy)) {
        past.push("redo");
    }
    if a.ed.save_project_as(&dir.join("x.ddc")).is_ok() {
        past.push("a save");
    }
    a.prefs.autosave = true;
    a.prefs.autosave_dir = dir.join("auto").display().to_string();
    let at = a.autosave_started();
    a.write_autosave_now();
    if a.autosave_started() != at {
        past.push("an autosave");
    }
    // a frame of the window draws the progress only: it would take up the full screen otherwise
    a.chrome.full = !a.chrome.full_sent;
    let sent = a.chrome.full_sent;
    let ctx = egui::Context::default();
    let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = ctx.run(egui::RawInput::default(), |c| a.ui(c, None));
    }));
    if drawn.is_err() || a.chrome.full_sent != sent {
        past.push("a frame");
    }
    a.chrome.full = a.chrome.full_sent;
    let held = apply_job::running();
    go.send(()).unwrap();
    frames(&mut a);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(end_session(), None);
    assert!(held);
    assert!(past.is_empty(), "ran against the stand-in: {past:?}");
    let names: Vec<String> = a.ed.levels().iter().map(|l| l.1.clone()).collect();
    assert!(names.iter().any(|n| n == "kept") && !names.iter().any(|n| n == "lost"), "{names:?}");
    assert_eq!((walls(&a), a.ed.undo_len()), (1, steps + 1));
    a.ed.undo();
    assert_eq!((walls(&a), a.ed.undo_len()), (0, steps), "everything works again");
}

fn close_frame(a: &mut EditorApp, ask: bool) -> Vec<egui::ViewportCommand> {
    let mut raw = egui::RawInput::default();
    if ask {
        let v = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
        v.events.push(egui::ViewportEvent::Close);
    }
    let ctx = egui::Context::default();
    let out = ctx.run(raw, |c| {
        apply_job::frame(a, c);
    });
    out.viewport_output[&egui::ViewportId::ROOT].commands.clone()
}

/// A close while the worker writes is put off, and asked again once the model is back.
#[test]
fn a_close_during_an_apply_waits_for_it() {
    let (mut a, go) = held();
    let first = close_frame(&mut a, true);
    let still = close_frame(&mut a, false);
    go.send(()).unwrap();
    let t = Instant::now();
    let mut last = vec![];
    while apply_job::running() && t.elapsed() < WAIT {
        last = close_frame(&mut a, false);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(end_session(), None);
    assert!(first.contains(&egui::ViewportCommand::CancelClose), "{first:?}");
    assert!(!first.contains(&egui::ViewportCommand::Close) && !still.contains(&egui::ViewportCommand::Close));
    assert_eq!(walls(&a), 1, "closed after the write, not instead of it");
    assert!(last.contains(&egui::ViewportCommand::Close), "{last:?}");
    assert!(!close_frame(&mut a, false).contains(&egui::ViewportCommand::Close), "asked once");
}

/// A crash or lost graphics device mid-Apply: the flush waits for the model and its Apply.
#[test]
fn a_crash_flush_during_an_apply_waits_for_the_model() {
    let (mut a, go) = held();
    let later = move || {
        std::thread::sleep(Duration::from_millis(100));
        let _ = go.send(());
    };
    let t = crate::jobs::spawn_guarded("test-go", later, |_| {}).unwrap();
    let dir = std::env::temp_dir().join(format!("ddc_apply_crash_{}", std::process::id()));
    a.prefs.autosave_dir = dir.display().to_string();
    a.crash_flush();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = t.join();
    assert_eq!(end_session(), None);
    assert!(!apply_job::away());
    assert_eq!(walls(&a), 1);
}

/// Cancel while the worker writes: the write rolls back as a whole, no undo step is left, the
/// model is what it was before the click, and the panel says it was cancelled, not failed.
#[test]
fn a_cancelled_apply_leaves_the_model_as_it_was_and_no_undo_step() {
    let mut a = asked();
    let before = a.ed.model.content_hash().unwrap();
    let (top, steps) = (a.ed.model.op_top().unwrap(), a.ed.undo_len());
    let (go, wait) = std::sync::mpsc::channel();
    apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
    assert!(apply_job::step(&mut a).is_some(), "the next frame hands the model to the worker");
    // the worker is held until `go`: a write done on the UI thread would already have left an undo step
    assert!(apply_job::away(), "the model is with the worker");
    assert_eq!(a.ed.undo_len(), steps, "the UI thread wrote the Apply");
    let v = apply_job::view().expect("the card shows the Apply");
    assert!(v.cancellable && apply_job::STAGES.contains(&v.stage), "{:?}", v.stage);
    apply_job::cancel();
    go.send(()).unwrap();
    frames(&mut a);
    assert_eq!(end_session(), None, "a cancel is not an error");
    assert_eq!(walls(&a), 0);
    assert_eq!((a.ed.model.op_top().unwrap(), a.ed.undo_len()), (top, steps));
    assert_eq!(a.ed.model.content_hash().unwrap(), before);
    assert_eq!(a.ed.status.as_deref(), Some(crate::tr("job.cancelled", &[]).as_str()));
}

/// An Apply by the ask level goes on with the project's list of tool runs, inline and on a
/// worker; the person's own Apply ends it.
#[test]
fn an_apply_by_the_ask_level_is_listed_with_the_tool_runs() {
    use ddc_model::tool_steps::{ToolSteps, ToolWork};
    let listed = |a: &mut EditorApp| {
        let work = ToolWork::begin(&a.ed.model).unwrap();
        a.ed.run_op(OpFn(Arc::new(|m: &mut Model| m.add_level("tool", 33.0).map(|_| ())))).unwrap();
        work.end(&a.ed.model, true).unwrap();
        assert!(!ToolSteps::of(&a.ed.model).unwrap().is_empty());
    };
    for (pressed, away) in [(false, None), (false, Some(1)), (true, None), (true, Some(1))] {
        let mut a = waiting(listed);
        with(|st| {
            st.apply_away_from = away;
            if pressed {
                st.run(&mut a, Action::Apply);
            } else {
                st.ask_user = crate::ai::ask_level::AskLevel::JustDo;
                let rev = st.shown_rev;
                st.auto_apply(&mut a, rev + 1, rev);
            }
        });
        frames(&mut a);
        assert_eq!(end_session(), None);
        assert_eq!(walls(&a), 1, "pressed {pressed}, away {away:?}");
        let steps = ToolSteps::of(&a.ed.model).unwrap();
        let made = steps.counts().get("wall").copied();
        assert_eq!((steps.is_empty(), made), (pressed, (!pressed).then_some((0, 1))), "away {away:?}");
    }
}
