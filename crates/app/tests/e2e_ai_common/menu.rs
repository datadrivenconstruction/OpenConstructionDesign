// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generator commands as the app's own windows send them, with no model in between. Editor tools
//! of the same scenario join the same draft the way an outside agent's calls do.

use super::*;
use ddc_ai::mcp::McpCall;
use ddc_ai::{toolset, Mode};
use ddc_app::ai::session::MenuCall;
use std::collections::BTreeSet;
use std::sync::mpsc::channel;
use std::sync::Mutex;

/// Long scenarios (a 300 m tower, 40 storeys) take minutes in a debug build.
const LONG: Duration = Duration::from_secs(1800);
const WINDOW: &str = "gen-test";
const ACTOR: &str = "mcp:gen-test";

/// Scenario steps; a step list without a call ends the user's turn, as in `ScriptedProvider`.
#[derive(Default)]
pub struct GenScript {
    steps: Mutex<std::collections::VecDeque<Vec<Script>>>,
    results: Mutex<Vec<(String, bool)>>,
    /// Tool groups loaded so far, as the chat keeps them.
    loaded: Mutex<BTreeSet<String>>,
}

impl GenScript {
    pub fn new(steps: Vec<Vec<Script>>) -> Arc<GenScript> {
        Arc::new(GenScript { steps: Mutex::new(steps.into()), ..Default::default() })
    }
}

pub struct GenSession {
    s: UiSession,
    script: Arc<GenScript>,
}

impl std::ops::Deref for GenSession {
    type Target = UiSession;
    fn deref(&self) -> &UiSession {
        &self.s
    }
}

impl std::ops::DerefMut for GenSession {
    fn deref_mut(&mut self) -> &mut UiSession {
        &mut self.s
    }
}

pub fn start_gen(ed: &mut Editor, script: Arc<GenScript>) -> GenSession {
    start_gen_with(ed, cfg(ScriptedProvider::new(vec![])), script)
}

pub fn start_gen_with(ed: &mut Editor, c: SessionCfg, script: Arc<GenScript>) -> GenSession {
    GenSession { s: start(ed, c), script }
}

fn call(s: &mut UiSession, ed: &mut Editor, name: &str, args: J) -> (String, bool) {
    let (reply, answer) = channel();
    let menu = ddc_ai::catalog::find_menu(name).is_some();
    if menu {
        s.menu_call(ed, MenuCall { window: WINDOW, name: name.to_string(), args, reply });
    } else {
        s.mcp(ed, McpCall::new(WINDOW, name, args, reply));
    }
    let until = Instant::now() + LONG;
    let out = loop {
        s.pump_core(ed);
        if let Ok(o) = answer.try_recv() {
            break o;
        }
        assert!(Instant::now() < until, "{name} gave no answer");
        std::thread::sleep(Duration::from_millis(2));
    };
    // a drafted write answers with its draft; the command's own words are inside
    let text = match serde_json::from_str::<J>(&out.text) {
        Ok(v) if v["queued"] == true => v["result"].as_str().unwrap_or(&out.text).to_string(),
        _ => out.text,
    };
    (text, out.is_error)
}

pub fn turn_gen(s: &mut GenSession, ed: &mut Editor) {
    loop {
        let step = s.script.steps.lock().unwrap().pop_front().unwrap_or_default();
        let mut called = false;
        for x in step {
            if let Script::Tool { name, args } = x {
                called = true;
                // `help` and `load_tools` are answered by the chat's own handler
                let r = if name == toolset::HELP || name == toolset::LOAD_TOOLS {
                    let o = toolset::meta_call(&name, Some(&args), Mode::Propose, true, &mut s.script.loaded.lock().unwrap());
                    (o.text, o.is_error)
                } else {
                    call(&mut s.s, ed, &name, args)
                };
                s.script.results.lock().unwrap().push(r);
            }
        }
        if !called {
            break;
        }
    }
    assert!(s.s.wait_idle(ed, LONG), "the commands did not finish: {}", s.s.idle_report());
}

pub fn run_gen(ed: &mut Editor, tools: Vec<Script>) -> (GenSession, Arc<GenScript>) {
    let g = GenScript::new(script(tools));
    let mut s = start_gen(ed, g.clone());
    turn_gen(&mut s, ed);
    (s, g)
}

pub fn gen_results(g: &GenScript) -> Vec<(String, bool)> {
    g.results.lock().unwrap().clone()
}

pub fn gen_plan(s: &GenSession) -> Arc<PlanView> {
    s.s.agent_draft(ACTOR).expect("a draft").plan.clone()
}

/// [`apply_agent_and_check`], and the worker's copy is the live model afterwards.
pub fn apply_gen(s: &mut GenSession, ed: &mut Editor) -> i64 {
    // a plan over the size cap is applied the way the card offers it: after "Allow large"
    let plan = gen_plan(s);
    let mut blocks = plan.issues.iter().filter(|i| i.level == ddc_app::ai::validate::IssueLevel::Block).peekable();
    let size_only = blocks.peek().is_some() && blocks.all(|i| matches!(i.text_key, "ai.issue.too_large" | "ai.issue.delete_large"));
    if size_only {
        gen_allow_large(s, ed);
    }
    let before = dump_except(&ed.model, NOT_MODEL);
    let seq = apply_agent_and_check(&mut s.s, ed, ACTOR);
    assert!(s.s.wait_idle(ed, WAIT));
    ed.undo();
    assert_same(&dump_except(&ed.model, NOT_MODEL), &before, "one undo must restore the exact state");
    ed.redo();
    seq
}

/// The person picks another variant on the draft card.
pub fn gen_variant(s: &mut GenSession, ed: &mut Editor, id: u32) {
    s.s.set_agent_variant(ACTOR, id);
    assert!(s.s.wait_idle(ed, WAIT));
}

/// The person's "Allow large" on the draft card; whether the card took it.
pub fn gen_allow_large(s: &mut GenSession, ed: &mut Editor) -> bool {
    s.s.allow_agent_large(ACTOR, true);
    assert!(s.s.wait_idle(ed, WAIT));
    gen_plan(s).allow_large
}

/// Whether the person's Apply on the draft card is on.
pub fn gen_can_apply(s: &GenSession) -> bool {
    s.s.agent_draft(ACTOR).is_some_and(|d| !d.blocked())
}

/// The bare Apply of the card, without the checks of [`apply_gen`].
pub fn gen_apply(s: &mut GenSession, ed: &mut Editor) -> i64 {
    let rev = s.s.agent_draft(ACTOR).expect("a draft").rev;
    s.s.apply_agent_draft(ed, ACTOR, rev).unwrap()
}

/// The draft of the scenario, if one was made: a refused command must leave none.
pub fn gen_draft(s: &GenSession) -> Option<Arc<PlanView>> {
    s.s.agent_draft(ACTOR).map(|d| d.plan.clone())
}
