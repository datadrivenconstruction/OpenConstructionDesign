// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model changes while a refresh of the worker's copy is on its way: an agent's next call
//! must not be answered from the copy before that change.

use super::*;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_model::{LayerSpec, WallSpec};

const WAIT: Duration = Duration::from_secs(60);
const ACTOR: &str = "mcp:t";

struct Rig {
    ed: Editor,
    s: UiSession,
    wall_type: i64,
    provider: Arc<ScriptedProvider>,
}

impl Rig {
    /// One wall in the model and in the worker's copy.
    fn new() -> Rig {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = LayerSpec { material: "concrete".into(), thickness: 0.2 };
        let wall_type = ed.model.add_wall_type("W", &[layer]).unwrap();
        add(&mut ed, wall_type, 1.0);
        let provider = ScriptedProvider::new(vec![vec![Script::Text("Done.".into())]]);
        let cfg = SessionCfg {
            provider: provider.clone(),
            profile: ddc_ai::fake::profile(),
            limits: ddc_ai::Limits::default(),
            session: "late-sync".into(),
            allow_snapshots: Default::default(),
            extra_generators: vec![],
            extra_rules: vec![],
            keep_text: false,
            confirm_ttl: CONFIRM_TTL,
            target: ddc_ai::catalog::Target::Main,
            auto_replan: false,
        };
        let view = crate::ai::headless::plain_view(&ed);
        let mut s = UiSession::start(&ed, cfg, view).unwrap();
        assert!(s.wait_idle(&mut ed, WAIT), "the session did not open");
        Rig { ed, s, wall_type, provider }
    }

    fn wall(&mut self, y: f64) -> i64 {
        add(&mut self.ed, self.wall_type, y)
    }

    fn walls(&self) -> usize {
        self.ed.walls.len()
    }

    /// Sent as the bridge sends it; nothing is pumped, so a refresh on its way stays on its way.
    fn ask(&mut self, name: &str, args: J) -> mpsc::Receiver<ToolOutcome> {
        let (tx, rx) = mpsc::channel();
        self.s.mcp_call(&self.ed, McpCall::new("t", name, args, tx), None);
        rx
    }

    fn until<T>(&mut self, what: &str, mut got: impl FnMut(&mut UiSession) -> Option<T>) -> T {
        let end = Instant::now() + WAIT;
        loop {
            self.s.pump_core(&mut self.ed);
            if let Some(v) = got(&mut self.s) {
                return v;
            }
            assert!(Instant::now() < end, "{what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn answer(&mut self, rx: mpsc::Receiver<ToolOutcome>) -> ToolOutcome {
        self.until("no answer", |_| rx.try_recv().ok())
    }

    fn say(&mut self) -> Result<(), AiError> {
        let view = crate::ai::headless::plain_view(&self.ed);
        self.s.send_turn(&self.ed, "How many walls are there?".into(), view, Mode::ReadOnly)
    }

    fn turn_over(&mut self) {
        self.until("the turn did not end", |s| (!s.busy).then_some(()));
    }

    fn failures(&self) -> usize {
        self.s.events.iter().filter(|e| matches!(e, UiEvent::Failed(_))).count()
    }

    fn ready(&mut self) {
        self.until("the session did not settle", |s| s.agent_ready().then_some(()));
    }
}

fn add(ed: &mut Editor, wall_type: i64, y: f64) -> i64 {
    let spec = WallSpec { a: (0.0, y), b: (5.0, y), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let id = ed.model.add_walls(&[spec]).unwrap()[0];
    ed.reload().unwrap();
    id
}

fn count() -> J {
    json!({"inside": {"box": {"min": [-1, -1, -10], "max": [6, 20, 20]}}, "cats": ["wall"]})
}

fn delete(wall: i64) -> J {
    json!({"title": "Delete", "target": {"refs": [format!("wall:{wall}")]}})
}

#[test]
fn a_change_during_a_refresh_reaches_the_agents_next_calls() {
    let mut r = Rig::new();
    r.wall(2.0);
    let before = r.ask("query_spatial", count());
    assert!(r.s.sync_out, "the first refresh is on its way");
    let late = r.wall(3.0);
    let read = r.ask("query_spatial", count());
    let write = r.ask("delete_elements", delete(late));

    let out = r.answer(before);
    assert!(!out.is_error, "{}", out.text);
    let out = r.answer(read);
    let seen: J = serde_json::from_str(&out.text).unwrap();
    assert_eq!(seen["total"], 3, "the wall drawn during the refresh is there: {seen}");
    let out = r.answer(write);
    assert!(!out.is_error, "the write finds the new wall: {}", out.text);
    r.ready();
    assert!(!r.s.agent_draft_stale(&r.ed, ACTOR), "the draft stands on the current model");

    // the model moves on once more: the person's Apply of what was shown writes nothing
    let rev = r.s.agent_draft(ACTOR).unwrap().rev;
    r.wall(4.0);
    let res = r.s.apply_agent_draft(&mut r.ed, ACTOR, rev);
    assert!(matches!(res, Err(AiError::Stale)), "{res:?}");
    assert_eq!(r.walls(), 4);
}

#[test]
fn a_failed_refresh_leaves_the_agents_call_undone_until_the_next_one() {
    let mut r = Rig::new();
    let late = r.wall(2.0);
    // the copy sent for this change cannot be read
    r.s.asked = r.ed.model.change_head();
    r.s.sync_out = true;
    let gone = ddc_model::temp_dir().join("no-such-copy.db");
    r.s.send(ToWorker::Sync { source: SourceCopy::Done(gone), head: r.s.asked, changes: None });
    let read = r.ask("query_spatial", count());
    let write = r.ask("delete_elements", delete(late));
    let status = r.ask(ddc_ai::mcp::tools::DRAFT_STATUS, json!({}));
    for rx in [read, write] {
        let out = r.answer(rx);
        let v: J = serde_json::from_str(&out.text).unwrap();
        assert!(out.is_error, "{v}");
        assert_eq!((&v["reason"], &v["code"]), (&json!("model_changed"), &json!("busy")), "{v}");
    }
    let out = r.answer(status);
    assert!(!out.is_error, "{}", out.text);
    assert!(r.s.agent_draft(ACTOR).is_none(), "nothing was drafted");

    let again = r.ask("query_spatial", count());
    let out = r.answer(again);
    let seen: J = serde_json::from_str(&out.text).unwrap();
    assert_eq!(seen["total"], 2, "the next call brings a good copy: {seen}");
}

#[test]
fn a_copy_that_cannot_be_made_leaves_the_agents_call_undone() {
    let mut r = Rig::new();
    let late = r.wall(2.0);
    // no copy of a database can be written inside a transaction
    r.ed.model.sql().execute_batch("BEGIN").unwrap();
    let read = r.ask("query_spatial", count());
    assert_eq!(r.failures(), 1, "one call tells the person once");
    let write = r.ask("delete_elements", delete(late));
    assert!(!r.s.sync_out, "no copy went out");
    r.ed.model.sql().execute_batch("ROLLBACK").unwrap();
    for rx in [read, write] {
        let out = r.answer(rx);
        let v: J = serde_json::from_str(&out.text).unwrap();
        assert!(out.is_error, "{v}");
        assert_eq!((&v["reason"], &v["code"]), (&json!("model_changed"), &json!("busy")), "{v}");
    }
    assert!(r.s.agent_draft(ACTOR).is_none(), "nothing was drafted");

    let again = r.ask("query_spatial", count());
    let out = r.answer(again);
    let seen: J = serde_json::from_str(&out.text).unwrap();
    assert_eq!(seen["total"], 2, "{seen}");
}

#[test]
fn a_second_copy_landing_after_an_apply_does_not_hold_the_session() {
    let mut r = Rig::new();
    r.wall(2.0);
    let sent = r.ed.model.change_head();
    r.s.asked = sent;
    r.s.sync_out = true;
    r.s.on_message(FromWorker::Synced { head: sent }, &mut r.ed);
    assert!(!r.s.sync_out);
    // what an Apply leaves
    r.wall(3.0);
    let applied = r.ed.model.change_head();
    r.s.head = applied;
    r.s.asked = applied;
    r.s.on_message(FromWorker::Synced { head: sent }, &mut r.ed);
    assert_eq!(r.s.head, applied);
    assert!(!r.s.sync_out, "nothing is on its way, so Apply must not wait");
}

#[test]
fn a_chat_turn_is_not_sent_when_no_copy_can_be_made() {
    let mut r = Rig::new();
    r.wall(2.0);
    r.ed.model.sql().execute_batch("BEGIN").unwrap();
    let res = r.say();
    r.ed.model.sql().execute_batch("ROLLBACK").unwrap();
    assert!(matches!(res, Err(AiError::Model(_))), "{res:?}");
    assert!(!r.s.busy, "the person can send again");
    assert_eq!(r.failures(), 0, "the caller shows the error it got");

    r.say().unwrap();
    r.turn_over();
    assert_eq!(r.provider.requests().len(), 1, "only the turn on the good copy was asked");
    assert_eq!(r.failures(), 0);
}

#[test]
fn a_chat_turn_behind_a_failed_refresh_asks_the_provider_nothing() {
    let mut r = Rig::new();
    r.wall(2.0);
    r.s.asked = r.ed.model.change_head();
    r.s.sync_out = true;
    let gone = ddc_model::temp_dir().join("no-such-copy.db");
    r.s.send(ToWorker::Sync { source: SourceCopy::Done(gone), head: r.s.asked, changes: None });
    r.say().unwrap();
    r.turn_over();
    assert!(r.provider.requests().is_empty(), "the turn did not run on the old copy");
    assert_eq!(r.failures(), 1, "the person hears why");

    r.say().unwrap();
    r.turn_over();
    assert_eq!(r.provider.requests().len(), 1, "the next turn brings a good copy");
}

#[test]
fn a_copy_that_missed_the_applys_records_does_not_answer_for_the_applied_model() {
    let mut r = Rig::new();
    let (_, work) = r.s.paths.clone().expect("the copies are open");
    // a reader of the work copy holds its log, so the copy cannot become the new base
    let reader = Model::open_copy(work.to_str().unwrap()).unwrap();
    reader.sql().execute_batch("BEGIN; SELECT count(*) FROM wall;").unwrap();
    let new = r.wall(2.0);
    // what an Apply leaves
    let head = r.ed.model.change_head();
    r.s.head = head;
    r.s.asked = head;
    let src = ddc_model::ValueSrc::new(ddc_model::SrcKind::Ai, 0);
    let stamped = Some((vec![("wall".to_string(), new, "height".to_string())], src));
    r.s.acked_send(ToWorker::Applied { head, op_seq: 0, stamped });
    let read = r.ask("query_spatial", count());
    let out = r.answer(read);
    let v: J = serde_json::from_str(&out.text).unwrap();
    assert!(out.is_error, "answered from a copy without the applied wall: {v}");
    assert_eq!((&v["reason"], &v["code"]), (&json!("model_changed"), &json!("busy")), "{v}");
    let failed = |e: &UiEvent| matches!(e, UiEvent::Failed(_));
    r.until("the failure was not reported", |s| s.events.iter().any(failed).then_some(()));
    assert!(r.s.force_sync, "whoever sees the error gets a new copy with the next message");
    assert_eq!(r.failures(), 1);

    drop(reader);
    r.until("no fresh copy came", |s| (!s.force_sync && !s.sync_out).then_some(()));
    let again = r.ask("query_spatial", count());
    let out = r.answer(again);
    let seen: J = serde_json::from_str(&out.text).unwrap();
    assert_eq!(seen["total"], 2, "{seen}");
}
