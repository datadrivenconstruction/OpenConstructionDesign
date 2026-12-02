// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ai::fam_tools::project_def;
use crate::ai::headless::{run_with, Extras, Report, Request};
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Usage;
use ddc_model::{OpeningSpec, WallSpec};
use serde_json::{json, Value as J};
use web_time::Duration;

const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
param Depth length type 600mm
type \"Small\" Width=1200mm
type \"Large\" Width=1600mm
extrude Board rect(0, 0, Width, Depth) z(0, 40mm)
";

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn call(name: &str, args: J) -> Vec<Script> {
    vec![Script::Tool { name: name.into(), args }]
}

fn say(t: &str) -> Vec<Script> {
    vec![Script::Text(t.into())]
}

fn req(prompt: &str, turns: Vec<Vec<Script>>) -> (Request, Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(turns);
    let r = Request {
        prompt: prompt.into(),
        provider: p.clone(),
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: Duration::from_secs(120),
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    (r, p)
}

fn go(ed: &mut Editor, prompt: &str, turns: Vec<Vec<Script>>) -> Report {
    run_with(ed, &req(prompt, turns).0, Extras::default())
}

fn wall(ed: &mut Editor) -> i64 {
    let spec = WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    let w = ed.model.add_wall(&spec).unwrap();
    for along in [1.0, 3.0] {
        let o = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(w, &o).unwrap();
    }
    ed.reload().unwrap();
    w
}

fn draw() -> Vec<Vec<Script>> {
    vec![
        call("create_elements", json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 20], "b": [5, 20]}]})),
        say("The plan is ready, it is not applied, your decision."),
    ]
}

#[test]
fn the_answer_starts_with_the_real_result() {
    let mut ed = editor();
    let r = go(&mut ed, "draw a wall", draw());
    assert_eq!(r.failed, None, "{r:?}");
    assert!(r.answer.starts_with("Applied, 1 item(s): Wall"), "{}", r.answer);
    let at = r.answer.find("written before that").expect("the words are marked");
    assert!(at < r.answer.find("not applied").unwrap(), "{}", r.answer);
    let (mut q, _) = req("draw a wall", draw());
    q.apply = false;
    let r = run_with(&mut ed, &q, Extras::default());
    assert!(r.answer.starts_with("Not applied (only planned), 1 item(s): Wall"), "{}", r.answer);
}

#[test]
fn a_delete_names_and_counts_the_hosted_elements_before_and_after() {
    let mut ed = editor();
    let w = wall(&mut ed);
    let (q, p) = req(
        "delete the wall",
        vec![
            call("delete_elements", json!({"title": "Delete", "target": {"refs": [format!("wall:{w}")]}})),
            say("done"),
        ],
    );
    let r = run_with(&mut ed, &q, Extras::default());
    assert_eq!(r.failed, None, "{r:?}");
    let sent = format!("{:?}", p.requests()[1].messages);
    assert!(sent.contains("also_deleted") && sent.contains("opening:"), "{sent}");
    assert!(r.answer.contains("opening: 2 before, 0 after"), "{}", r.answer);
    assert!(r.answer.contains("wall: 1 before, 0 after"), "{}", r.answer);
    assert!(r.answer.contains(&format!("(wall:{w})")), "{}", r.answer);
}

#[test]
fn undo_takes_back_only_the_assistants_own_last_change() {
    let mut ed = editor();
    let none = go(&mut ed, "undo", vec![call("undo_last", json!({})), say("nothing")]);
    assert!(none.undone.is_empty(), "{none:?}");
    assert!(go(&mut ed, "draw a wall", draw()).applied.is_some());
    assert_eq!(rows(&ed.model, "wall"), Some(1));
    let r = go(&mut ed, "undo it", vec![call("undo_last", json!({})), say("undone")]);
    assert_eq!(r.failed, None, "{r:?}");
    assert_eq!(rows(&ed.model, "wall"), Some(0));
    assert!(r.undone.iter().any(|l| l == "wall: 1 before, 0 now"), "{:?}", r.undone);
    assert!(r.undone.iter().any(|l| l.starts_with("removed: wall:")), "{:?}", r.undone);
    // a later change by the person is never undone
    assert!(go(&mut ed, "draw a wall", draw()).applied.is_some());
    ed.model.add_level("Roof", 9.0).unwrap();
    ed.reload().unwrap();
    let r = go(&mut ed, "undo it", vec![call("undo_last", json!({})), say("no")]);
    assert!(r.undone.is_empty(), "{r:?}");
    assert_eq!(rows(&ed.model, "wall"), Some(1));
}

#[test]
fn undo_without_apply_changes_nothing() {
    let mut ed = editor();
    assert!(go(&mut ed, "draw a wall", draw()).applied.is_some());
    let (mut q, _) = req("undo it", vec![call("undo_last", json!({})), say("undone")]);
    q.apply = false;
    let r = run_with(&mut ed, &q, Extras::default());
    assert!(r.undone.is_empty() && r.answer.contains("Nothing was undone"), "{r:?}");
    assert_eq!(rows(&ed.model, "wall"), Some(1));
}

#[test]
fn a_family_draft_is_loaded_only_when_accepted() {
    let turns = || vec![call("family_draft", json!({"text": DESK})), say("drafted")];
    let mut ed = editor();
    let r = go(&mut ed, "make a desk", turns());
    assert!(!r.drafts[0].accepted && r.answer.contains("--accept-family"), "{r:?}");
    assert!(project_def(&ed.model, "Desk").is_none());
    let x = Extras { accept_family: true, accept_unasked: false };
    let r = run_with(&mut ed, &req("make a desk", turns()).0, x);
    assert_eq!(r.failed, None, "{r:?}");
    assert!(r.drafts[0].accepted && r.changed());
    assert!(project_def(&ed.model, "Desk").is_some());
}

#[test]
fn a_draft_that_changes_a_type_nobody_asked_for_is_refused_and_named() {
    let mut ed = editor();
    ed.model.load_family_def(DESK, true).unwrap();
    ed.reload().unwrap();
    let new = DESK.replace("Small\" Width=1200mm", "Small\" Width=1000mm").replace("=1600mm", "=1800mm");
    let turns = || vec![call("family_draft", json!({"text": new, "base_family": "Desk"})), say("drafted")];
    let before = project_def(&ed.model, "Desk");
    let ask = "set the width of Small to 1000";
    let x = Extras { accept_family: true, accept_unasked: false };
    let r = run_with(&mut ed, &req(ask, turns()).0, x);
    assert_eq!(r.drafts[0].unasked.len(), 1, "{r:?}");
    assert!(r.drafts[0].unasked[0].contains("type Large"), "{r:?}");
    assert!(r.failed.is_some() && !r.changed(), "{r:?}");
    assert_eq!(project_def(&ed.model, "Desk"), before);
    let x = Extras { accept_family: true, accept_unasked: true };
    let r = run_with(&mut ed, &req(ask, turns()).0, x);
    assert!(r.failed.is_none() && r.drafts[0].accepted, "{r:?}");
}

#[test]
fn a_run_cut_by_a_limit_says_what_is_planned_and_how_to_go_on() {
    let used = Usage { input_tokens: 900, output_tokens: 100, ..Usage::default() };
    let wall = draw().remove(0);
    let (mut q, _) = req("draw a wall", vec![]);
    q.provider = ScriptedProvider::with_usage(vec![wall.clone(), wall.clone(), wall], used);
    q.max_tokens = Some(2000);
    let r = run_with(&mut editor(), &q, Extras::default());
    assert_eq!(r.limit, Some("tokens"), "{r:?}");
    assert!(r.answer.contains("Not applied") && r.answer.contains("--auto-continue"), "{}", r.answer);
}

#[test]
fn the_answer_language_follows_the_request_and_the_version_is_readable() {
    assert_eq!(answer_language("delete the wall on Erdgeschoss"), "English");
    let russian = "\u{443}\u{434}\u{430}\u{43b}\u{438} \u{441}\u{442}\u{435}\u{43d}\u{443} EG";
    assert!(answer_language(russian).contains("Cyrillic"));
    assert_ne!(answer_language("L\u{f6}sche die Wand"), "English");
    let (q, p) = req("what version is this", vec![call("get_context", json!({})), say("x")]);
    run_with(&mut editor(), &q, Extras::default());
    let sent = format!("{:?}", p.requests()[1].messages);
    assert!(sent.contains("answer_language=English"), "{sent}");
    assert!(sent.contains(env!("CARGO_PKG_VERSION")), "{sent}");
}

/// Fourteen scripted tasks with the step counts of the logged runs. v1.6.0-preview.2 sends
/// 1 192 094 tokens on the same file (wire JSON / 4), most of it tool lists repeated per step.
#[test]
fn replay_of_the_live_tasks_sends_fewer_tokens() {
    let size = |r: &ddc_ai::fake::RecordedRequest| {
        let tools: Vec<J> = r.tools.iter().map(|t| json!([t.name, t.description, t.input_schema])).collect();
        let text: usize = r.messages.iter().map(|m| format!("{:?}", m.parts).len()).sum();
        (json!(tools).to_string().len() + text) / 4
    };
    let tasks: Vec<J> = serde_json::from_str(include_str!("replay_tasks.json")).unwrap();
    assert_eq!(tasks.len(), 14);
    let mut total = 0;
    for t in &tasks {
        let steps = t["steps"].as_array().unwrap();
        let mut turns: Vec<_> = steps.iter().map(|s| call(s[0].as_str().unwrap(), s[1].clone())).collect();
        turns.push(say("done"));
        let (q, p) = req("go", turns);
        let r = run_with(&mut editor(), &q, Extras::default());
        assert_eq!((r.limit, r.failed.as_deref()), (None, None), "{}", t["id"]);
        let sent: usize = p.requests().iter().map(size).sum();
        println!("replay {} steps {} tokens {sent}", t["id"], p.requests().len());
        total += sent;
    }
    println!("replay total {total}");
    assert!(total < 900_000, "{total}");
}
