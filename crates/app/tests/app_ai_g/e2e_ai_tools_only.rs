// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant builds only through the editor tools: with `ai.generator_tools` off, no AI
//! request (chat or agent over MCP) reaches a generator. A spy generator counts its builds. The
//! person's own rules window is no AI request and still runs the generator.

use crate::e2e_ai_common;

use ddc_ai::fake::ScriptedProvider;
use ddc_ai::mcp::McpCall;
use ddc_ai::toolset::{self, GENERATOR_TOOLS};
use ddc_ai::{Mode, ToolOutcome};
use ddc_app::ai::{SessionCfg, UiSession};
use ddc_app::editor::Editor;
use ddc_gen::{GLayout, GWall, GenError, GenOut, Generator, ParamDef, WallRole};
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SPY_ID: &str = "test.spy";
static BUILDS: AtomicUsize = AtomicUsize::new(0);

struct Spy;

impl Generator for Spy {
    fn id(&self) -> &'static str {
        SPY_ID
    }
    fn params(&self) -> &'static [ParamDef] {
        &[]
    }
    fn build(&self, _: &J, _: u64) -> Result<GenOut, GenError> {
        BUILDS.fetch_add(1, Ordering::SeqCst);
        let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        Ok(GenOut::Layout(GLayout {
            walls: (0..4).map(|i| GWall::line(c[i], c[(i + 1) % 4], WallRole::Exterior)).collect(),
            slab: c.to_vec(),
            ..GLayout::default()
        }))
    }
}

static SPY: Spy = Spy;

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model.add_slab_type("S200", &concrete(0.2)).unwrap();
    ed.reload().unwrap();
    ed
}

/// A session as a person has it by default: the generator tools are off.
fn start_off(ed: &mut Editor, c: SessionCfg) -> UiSession {
    let _off = toolset::generator_tools_scope(false);
    let view = view_of(ed);
    let mut s = UiSession::start(ed, c, view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    s
}

fn call(s: &mut UiSession, ed: &mut Editor, c: McpCall, rx: mpsc::Receiver<ToolOutcome>) -> ToolOutcome {
    s.mcp(ed, c);
    let until = Instant::now() + WAIT;
    loop {
        s.pump_core(ed);
        if let Ok(o) = rx.try_recv() {
            return o;
        }
        assert!(Instant::now() < until, "no answer from the worker");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn args_for_the_generator() -> J {
    json!({
        "id": SPY_ID, "generator": SPY_ID, "params": {}, "variants": 1, "spec": {},
        "request": {"generator": SPY_ID}, "n": 2, "title": "t", "why": "w",
    })
}

#[test]
fn an_ai_request_never_reaches_the_generator() {
    let before = BUILDS.load(Ordering::SeqCst);

    // an agent over MCP: every generator tool is an unknown tool, nothing is drafted
    let mut ed = editor();
    let hash = live_hash(&ed.model);
    let provider = ScriptedProvider::new(script(vec![tool("run_generator", args_for_the_generator())]));
    let mut s = start_off(&mut ed, with_generators(cfg(provider.clone()), vec![&SPY]));
    for name in GENERATOR_TOOLS {
        let (tx, rx) = mpsc::channel();
        let out = call(&mut s, &mut ed, McpCall::new("agent", name, args_for_the_generator(), tx), rx);
        assert!(out.is_error && out.text.contains("unknown tool"), "{name} ran for an agent: {}", out.text);
    }
    assert!(s.agent_draft("mcp:agent").is_none(), "an agent drafted through the generator");
    assert_eq!(BUILDS.load(Ordering::SeqCst), before, "an agent reached the generator");

    // the chat: the model's call of a generator tool is refused the same way
    turn(&mut s, &mut ed, "a room 6 m wide", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results.is_empty() && results.iter().all(|r| r.1), "a generator call was answered: {results:?}");
    assert_eq!(BUILDS.load(Ordering::SeqCst), before, "the chat reached the generator");
    assert_eq!(live_hash(&ed.model), hash, "the model moved");

    // the person's rules window is no AI request: it still runs the generator, into a draft
    let (tx, rx) = mpsc::channel();
    let out = call(
        &mut s,
        &mut ed,
        McpCall::by_person("rules", "run_generator", json!({"id": SPY_ID, "params": {}, "variants": 1}), tx),
        rx,
    );
    assert!(!out.is_error, "{}", out.text);
    assert!(BUILDS.load(Ordering::SeqCst) > before, "the person's call did not reach the generator");
    assert_eq!(live_hash(&ed.model), hash, "a draft is not the model");
}
