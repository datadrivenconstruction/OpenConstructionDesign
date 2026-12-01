// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The answer, the audit line and the receipts name the elements a cascade takes.

use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::mcp::McpCall;
use ddc_ai::{Limits, Mode, Part};
use ddc_model::{CompHost, CompSpec, LayerSpec, WallSpec};
use serde_json::{json, Value as J};

use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);

/// One wall with a washbasin on it.
fn model() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let level = ed.model.add_level("Cascade", 50.0).unwrap();
    let layer = LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = ed.model.add_wall_type("Cascade wall", &[layer]).unwrap();
    let spec =
        WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_walls(&[spec]).unwrap()[0];
    let family = ed.model.load_library_family("Washbasin").unwrap();
    let ty = ed.model.comp_types(family).unwrap()[0].0;
    let mut c = CompSpec::at(level, ty, 2.0, 0.1);
    c.host = CompHost::Wall(wall);
    ed.model.add_component(&c).unwrap();
    ed.reload().unwrap();
    (ed, wall)
}

fn cfg(provider: Arc<ScriptedProvider>) -> SessionCfg {
    SessionCfg {
        provider,
        profile: fake::profile(),
        limits: Limits::default(),
        session: "cascade".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    }
}

struct Seen {
    /// Deletions each tool answered.
    answers: Vec<i64>,
    audit: Vec<String>,
    /// Changes the receipt of the chat counts.
    receipt: usize,
}

/// The calls in one turn of the chat; the plan stays on the card.
fn turn(ed: &mut Editor, calls: &[(&str, J)]) -> Seen {
    let mut script: Vec<Vec<Script>> =
        calls.iter().map(|(t, a)| vec![Script::Tool { name: t.to_string(), args: a.clone() }]).collect();
    script.push(vec![Script::Text("done".into())]);
    let provider = ScriptedProvider::new(script);
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg(provider.clone()), view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: the session did not open");
    let view = crate::ai::headless::plain_view(ed);
    s.send_turn(ed, "go".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: {}", s.idle_report());
    let plan = s.plan().unwrap_or_else(|| panic!("setup: no plan")).clone();
    let mut answers = vec![];
    for r in provider.requests().last() {
        for p in r.messages.iter().flat_map(|m| m.parts.iter()) {
            if let Part::ToolResult { content, .. } = p {
                let v: J = serde_json::from_str(content).unwrap_or(J::Null);
                answers.push(v["changes"]["deleted"].as_i64().unwrap_or_else(|| panic!("setup: {content}")));
            }
        }
    }
    assert_eq!((answers.len(), plan.items.len()), (calls.len(), calls.len()), "setup: the calls");
    s.end();
    let checked: Vec<u32> = plan.items.iter().filter(|i| i.checked).map(|i| i.id).collect();
    let receipt = crate::ai::ui::receipt::Receipt::summarize(1, &plan.diff, &checked).map_or(0, |r| r.n);
    let q = "SELECT plan FROM ai_audit WHERE event='tool_write' AND status='ok' AND plan LIKE '%: +%' ORDER BY seq";
    let mut st = ed.model.sql().prepare(q).unwrap();
    let audit = st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect();
    Seen { answers, audit, receipt }
}

fn delete(wall: i64) -> (&'static str, J) {
    ("delete_elements", json!({"title": "Delete", "target": {"refs": [format!("wall:{wall}")]}}))
}

#[test]
fn a_cascade_is_in_the_receipt_of_the_chat() {
    let (mut ed, wall) = model();
    let s = turn(&mut ed, &[delete(wall)]);
    assert_eq!(s.answers, [2], "setup: the answer names the wall and the washbasin");
    assert!(s.audit.len() == 1 && s.audit[0].ends_with(" -2"), "setup: the audit: {:?}", s.audit);
    assert_eq!(s.receipt, 2, "the receipt");
}

#[test]
fn a_cascade_is_in_the_receipt_of_the_agent() {
    let (mut ed, wall) = model();
    let view = crate::ai::headless::plain_view(&ed);
    let mut s = UiSession::start(&ed, cfg(ScriptedProvider::new(vec![])), view).unwrap();
    assert!(s.wait_idle(&mut ed, WAIT), "setup: the session did not open");
    let mut call = |ed: &mut Editor, name: &str, args: J| -> J {
        let (tx, rx) = mpsc::channel();
        s.mcp(ed, McpCall::new("agent", name, args, tx));
        let until = Instant::now() + WAIT;
        loop {
            s.pump_core(ed);
            if let Ok(o) = rx.try_recv() {
                assert!(!o.is_error, "setup: {name}: {}", o.text);
                return serde_json::from_str(&o.text).unwrap_or_else(|e| panic!("setup: {name}: {e}: {}", o.text));
            }
            assert!(Instant::now() < until, "setup: {name}: no answer from the worker");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let group = call(&mut ed, "changeset_begin", json!({"title": "Group"}))["changeset"].clone();
    let (name, mut args) = delete(wall);
    args["changeset"] = group.clone();
    let o = call(&mut ed, name, args);
    let o: J = serde_json::from_str(o["result"].as_str().unwrap_or_default()).unwrap_or(o);
    assert_eq!(o["changes"]["deleted"], json!(2), "setup: the answer: {o}");
    let done = call(&mut ed, "changeset_commit", json!({"changeset": group}));
    s.end();
    assert_eq!(done["receipt"]["counts"]["deleted"], json!(2), "the receipt: {done}");
}

#[test]
fn an_unnamed_element_of_an_earlier_item_is_in_the_answer() {
    let (mut ed, wall) = model();
    let copy = json!({"title": "Copy", "target": {"refs": [format!("wall:{wall}")]}, "offsets": [[0.0, 100.0]]});
    // the copied wall takes the next id; its washbasin is in no step
    let s = turn(&mut ed, &[("copy_elements", copy), delete(wall + 1)]);
    assert_eq!(s.answers, [0, 2], "the answers");
    assert!(s.audit.len() == 2 && s.audit[1].ends_with(" -2"), "the audit: {:?}", s.audit);
    assert_eq!(s.receipt, 0, "setup: the base loses nothing");
}
