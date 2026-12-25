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
    let x = Extras { accept_family: true, accept_unasked: false, ..Extras::default() };
    let r = run_with(&mut ed, &req("make a desk", turns()).0, x);
    assert_eq!(r.failed, None, "{r:?}");
    assert!(!r.drafts.is_empty(), "no draft: {r:?}; validator now: {:?}", ddc_ai::family_draft::draft(&json!({"text": DESK}), &|_| None).err());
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
    let x = Extras { accept_family: true, accept_unasked: false, ..Extras::default() };
    let r = run_with(&mut ed, &req(ask, turns()).0, x);
    assert_eq!(r.drafts[0].unasked.len(), 1, "{r:?}");
    assert!(r.drafts[0].unasked[0].contains("type Large"), "{r:?}");
    assert!(r.failed.is_some() && !r.changed(), "{r:?}");
    assert_eq!(project_def(&ed.model, "Desk"), before);
    let x = Extras { accept_family: true, accept_unasked: true, ..Extras::default() };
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
    assert!(r.answer.contains("left out:"), "{}", r.answer);
}

#[test]
fn a_run_that_goes_on_and_finishes_names_nothing_left_out() {
    let used = Usage { input_tokens: 900, output_tokens: 100, ..Usage::default() };
    let wall = draw().remove(0);
    let (mut q, _) = req("draw a wall", vec![]);
    q.provider = ScriptedProvider::with_usage(vec![wall.clone(), wall, say("done")], used);
    q.max_tokens = Some(2500);
    q.auto_continue = 1;
    let r = run_with(&mut editor(), &q, Extras::default());
    assert_eq!(r.limit, None, "{r:?}");
    assert!(!r.answer.contains("left out:"), "{}", r.answer);
}

#[test]
fn a_draft_let_go_is_named_with_the_way_to_read_it_again() {
    let turns: Vec<Vec<Script>> = (0..33)
        .map(|i| call("family_draft", json!({"text": DESK.replace("family Desk", &format!("family Desk{:02}", 32 - i))})))
        .chain([say("done")])
        .collect();
    let (mut q, p) = req("draw thirty three desks", turns);
    q.unlimited = true;
    let r = run_with(&mut editor(), &q, Extras::default());
    assert!(r.failed.is_none(), "{r:?}");
    let last = format!("{:?}", p.requests().last().unwrap().messages.last().unwrap());
    // the oldest goes (Desk32 here), not the first by name
    assert!(last.contains("forgotten_drafts") && last.contains("Desk32") && last.contains("family_read"), "{last}");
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

/// Characters / 4 of one request: tool lists, texts, calls and results, the same for every wire.
fn counted(tools: &[J], texts: &[String]) -> usize {
    let t: usize = texts.iter().map(|t| t.chars().count()).sum();
    (json!(tools).to_string().chars().count() + t) / 4
}

fn now_tokens(r: &ddc_ai::fake::RecordedRequest) -> usize {
    let tools: Vec<J> = r.tools.iter().map(|t| json!([t.name, t.description, t.input_schema])).collect();
    let text = |p: &ddc_ai::Part| match p {
        ddc_ai::Part::Text(t) => t.clone(),
        ddc_ai::Part::ToolCall { name, args, .. } => format!("{name}{args}"),
        ddc_ai::Part::ToolResult { content, .. } => content.clone(),
        ddc_ai::Part::Image(_) => String::new(),
    };
    let texts: Vec<String> = r.messages.iter().flat_map(|m| &m.parts).map(text).collect();
    counted(&tools, &texts)
}

/// What v1.6.0-preview.2 sent for the same scripted tasks, recorded from its requests.
fn preview2_tokens() -> Vec<usize> {
    let d: J = serde_json::from_str(include_str!("replay_preview2.json")).unwrap();
    let s = |v: &J| v.as_str().unwrap_or_default().to_string();
    let content = |v: &J| match v.as_array() {
        Some(l) => l.iter().map(|b| s(&b["text"])).collect::<String>(),
        None => s(v),
    };
    let text = |p: &J| match p["type"].as_str().unwrap() {
        "text" => s(&p["text"]),
        "tool_use" => format!("{}{}", s(&p["name"]), p["input"]),
        "tool_result" => content(&p["content"]),
        other => panic!("{other}"),
    };
    let one = |t: &J, r: &J| {
        let n = |i: usize| r[i].as_u64().unwrap() as usize;
        let list = d["tools"][n(0)].as_array().unwrap();
        let tools: Vec<J> = list.iter().map(|t| json!([t["name"], t["description"], t["input_schema"]])).collect();
        let mut texts = vec![content(&d["system"][n(1)])];
        for m in &t["messages"].as_array().unwrap()[..n(2)] {
            match m["content"].as_array() {
                Some(l) => texts.extend(l.iter().map(text)),
                None => texts.push(s(&m["content"])),
            }
        }
        counted(&tools, &texts)
    };
    let task = |t: &J| t["requests"].as_array().unwrap().iter().map(|r| one(t, r)).sum();
    d["tasks"].as_array().unwrap().iter().map(task).collect()
}

/// The fourteen tasks with the step counts of the logged runs, generator tools off.
fn replay() -> Vec<usize> {
    let _off = ddc_ai::toolset::generator_tools_scope(false);
    let tasks: Vec<J> = serde_json::from_str(include_str!("replay_tasks.json")).unwrap();
    let one = |t: &J| {
        let steps = t["steps"].as_array().unwrap();
        let mut turns: Vec<_> = steps.iter().map(|s| call(s[0].as_str().unwrap(), s[1].clone())).collect();
        turns.push(say("done"));
        let (q, p) = req("go", turns);
        let r = run_with(&mut editor(), &q, Extras::default());
        assert_eq!((r.limit, r.failed.as_deref()), (None, None), "{}", t["id"]);
        assert_eq!(p.requests().len(), steps.len() + 1, "{}", t["id"]);
        p.requests().iter().map(now_tokens).sum()
    };
    tasks.iter().map(one).collect()
}

#[test]
fn replay_of_the_live_tasks_sends_fewer_tokens() {
    let (now, old) = (replay(), preview2_tokens());
    assert_eq!((now.len(), old.len()), (14, 14));
    for (i, (n, o)) in now.iter().zip(&old).enumerate() {
        println!("replay t{} preview2 {o} now {n}", i + 1);
    }
    let total: usize = now.iter().sum();
    println!("replay total preview2 {} now {total}", old.iter().sum::<usize>());
    assert!(total < 900_000, "{total}");
}

/// The replay in a process of its own counts what it counts among the other tests.
#[test]
fn the_replay_counts_the_same_alone() {
    let path = module_path!();
    let name = format!("{}::replay_of_the_live_tasks_sends_fewer_tokens", path.split_once("::").unwrap().1);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name.as_str(), "--nocapture"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().find(|l| l.contains("replay total")).unwrap_or("no total");
    println!("alone: {line}");
    let want = format!("now {}", replay().iter().sum::<usize>());
    assert!(line.ends_with(&want), "{want}: {text}");
}

/// The override of the thread that opens a session reaches the session's worker.
#[test]
fn a_session_takes_the_generator_setting_of_its_thread() {
    let offered = |on: bool| {
        let _on = ddc_ai::toolset::generator_tools_scope(on);
        let load = call("load_tools", json!({ "tools": ["generate_project"] }));
        let (q, p) = req("go", vec![load, say("done")]);
        run_with(&mut editor(), &q, Extras::default());
        let r = p.requests();
        r.last().unwrap().tools.iter().any(|t| t.name == "generate_project")
    };
    assert!(offered(true));
    assert!(!offered(false));
}

/// Two doors on the first level, one on a second level.
fn two_levels() -> Editor {
    let mut ed = editor();
    wall(&mut ed);
    let up = ed.model.add_level("Upper", 3.0).unwrap();
    let spec = WallSpec {
        a: (0.0, 0.0),
        b: (4.0, 0.0),
        level: up,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    let w = ed.model.add_wall(&spec).unwrap();
    let o = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    ed.model.add_opening(w, &o).unwrap();
    ed.reload().unwrap();
    ed
}

/// A question typed while proposing is a read: read tools only (no plan, no question back) and
/// the counts per level in the note, so one request answers it. The request is counted as
/// `now_tokens` counts the replay.
#[test]
fn a_read_question_gets_read_tools_and_the_counts_in_one_small_request() {
    let mut out = vec![];
    for q in ["How many doors are on each level?", "Wie viele Türen und Fenster hat das Modell je Geschoss?"] {
        let mut ed = two_levels();
        let (r, p) = req(q, vec![say("Level 1: 2 doors; Upper: 1 door.")]);
        let rep = run_with(&mut ed, &r, Extras::default());
        assert_eq!(rep.failed, None, "{rep:?}");
        let sent = p.requests();
        assert_eq!(sent.len(), 1, "{q}");
        let n = now_tokens(&sent[0]);
        println!("read question tokens: {n} ({q})");
        out.push(n);
        let names: Vec<&str> = sent[0].tools.iter().map(|t| t.name.as_str()).collect();
        for w in ["create_elements", "update_elements", "delete_elements", "replan_items"] {
            assert!(!names.contains(&w), "{q}: {w} offered to a read question");
        }
        let text = format!("{:?}", sent[0].messages);
        assert!(text.contains("counts (exact, by level)"), "{q}: {text}");
        assert!(text.contains(": door 2") || text.contains(", door 2"), "{q}: {text}");
        assert!(text.contains("Upper (level_id=") && text.contains("door 1"), "{q}: {text}");
        assert!(rep.items.is_empty() && rep.applied.is_none(), "{rep:?}");
    }
    // the same words without the question mark go the old way: what the question cost before
    let (r, p) = req("How many doors are on each level", vec![say("ok")]);
    run_with(&mut two_levels(), &r, Extras::default());
    let before = now_tokens(&p.requests()[0]);
    println!("M5 tokens per request: before {before}, after {}", out[0]);
    assert!(out[0] * 5 <= before * 4, "{} vs {before}", out[0]);
    // a change request keeps the change tools and sends more than a read question
    let (r, p) = req("Add a door to the upper wall", vec![say("ok")]);
    run_with(&mut two_levels(), &r, Extras::default());
    let change = &p.requests()[0];
    assert!(change.tools.iter().any(|t| t.name == "create_elements"));
    let full = now_tokens(change);
    println!("change request tokens: {full}");
    assert!(out.iter().all(|n| *n < full), "{out:?} vs {full}");
}

/// The scripted replies with the usage a server reports: each request as `now_tokens` counts it,
/// plus what a thinking model writes in a step.
struct Metered(Arc<ScriptedProvider>);

const STEP_OUT: u64 = 1500;

impl ddc_ai::Provider for Metered {
    fn stream(
        &self,
        req: &ddc_ai::ChatRequest<'_>,
        sink: &mut dyn FnMut(ddc_ai::StreamEvent) -> ddc_ai::Flow,
    ) -> Result<(), ddc_ai::ProviderError> {
        let p = &self.0;
        p.stream(req, &mut |e| match e {
            ddc_ai::StreamEvent::Usage(_) => {
                let sent = now_tokens(p.requests().last().unwrap()) as u64;
                sink(ddc_ai::StreamEvent::Usage(Usage { input_tokens: sent, output_tokens: STEP_OUT, ..Usage::default() }))
            }
            e => sink(e),
        })
    }

    fn list_models(&self) -> Result<Vec<String>, ddc_ai::ProviderError> {
        self.0.list_models()
    }
}

/// A 7 x 10 m house of one storey: outer walls and two inner ones.
fn small_house() -> Editor {
    let mut ed = editor();
    let runs = [((0.0, 0.0), (7.0, 0.0)), ((7.0, 0.0), (7.0, 10.0)), ((7.0, 10.0), (0.0, 10.0)), ((0.0, 10.0), (0.0, 0.0)), ((0.0, 5.0), (7.0, 5.0)), ((3.5, 5.0), (3.5, 10.0))];
    for (a, b) in runs {
        let spec = WallSpec { a, b, level: ed.level, base_offset: 0.0, height: 3.0, wall_type: ed.types[0].id, offset0: None };
        ed.model.add_wall(&spec).unwrap();
    }
    ed.model.load_family(DESK).unwrap();
    ed.reload().unwrap();
    ed
}

/// AA2: furnishing the small house the way a live model did it (reads, then one piece a step)
/// fits the default turn limits: no stop, every piece applied in the one turn.
#[test]
fn furnishing_a_small_house_runs_in_one_turn_without_a_stop() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // the person's default
    let mut ed = small_house();
    let fam = ed.model.family_id("Desk").unwrap().unwrap();
    let ty = ed.model.comp_types(fam).unwrap()[0].0;
    let mut turns = vec![
        call("get_context", json!({})),
        call("query_elements", json!({"filter": "room"})),
        call("describe_category", json!({"category": "comp"})),
    ];
    let spots: Vec<(f64, f64)> = (0..16).map(|i| (0.8 + 1.4 * f64::from(i % 4), 1.0 + 2.4 * f64::from(i / 4))).collect();
    for (i, (x, y)) in spots.iter().enumerate() {
        let item = json!({"title": format!("Piece {}", i + 1), "cat": "comp", "items": [{"type": format!("comp_type:{ty}"), "at": [x, y, 0]}]});
        turns.push(call("create_elements", item));
    }
    turns.push(say("The 16 pieces are planned."));
    let script = ScriptedProvider::new(turns);
    let (mut q, _) = req("Furnish the house: living room, kitchen and two bedrooms", vec![]);
    q.provider = Arc::new(Metered(script.clone()));
    let before = ed.model.components(None).unwrap().len();
    let r = run_with(&mut ed, &q, Extras::default());
    let used: u64 = script.requests().iter().map(|s| now_tokens(s) as u64 + STEP_OUT).sum();
    println!("furnishing: {} requests, {used} tokens", script.requests().len());
    assert_eq!((r.limit, r.failed.as_deref(), r.held_partial), (None, None, false), "{used} tokens: {}", r.answer);
    assert_eq!(script.remaining(), 0, "the turn ran to its answer");
    assert!(r.applied.is_some(), "{}", r.answer);
    assert_eq!(ed.model.components(None).unwrap().len(), before + 16);
    panic!("measure only: furnishing {used} tokens, {} requests", script.requests().len());
}

/// A house drawn by hand is not sent the whole-building tools until they are loaded; an empty
/// project is, as before.
#[test]
fn whole_building_tools_wait_for_load_tools_once_walls_are_drawn_by_hand() {
    let _on = ddc_ai::toolset::generator_tools_scope(true);
    let offered = |q: &ddc_ai::fake::RecordedRequest| {
        ddc_ai::toolset::BUILD_LATE.map(|n| q.tools.iter().any(|t| t.name == n))
    };
    let ask = |ed: &mut Editor, turns| {
        let (q, p) = req("What is here?", turns);
        run_with(ed, &q, Extras::default());
        p.requests()
    };
    let load = call("load_tools", json!({"tools": ["generate_project"]}));
    let sent = ask(&mut small_house(), vec![load, say("Loaded.")]);
    assert_eq!(offered(&sent[0]), [false; 2]);
    assert_eq!(offered(&sent[1]), [true; 2], "loaded by name, both");
    assert!(sent[0].tools.iter().any(|t| t.name == "replan_items"), "drafting stays in the core");
    let _off = ddc_ai::toolset::generator_tools_scope(false);
    let sent = ask(&mut small_house(), vec![say("Generator off.")]);
    assert!(sent[0].tools.iter().all(|t| !t.description.contains("whole building, load")));
    let _on = ddc_ai::toolset::generator_tools_scope(true);
    let sent = ask(&mut editor(), vec![say("Nothing yet.")]);
    assert_eq!(offered(&sent[0]), [true; 2]);
}

/// T7.4: a clear request keeps its own language; a short or mixed one gets the interface language.
#[test]
fn answer_language_is_the_request_or_for_short_and_mixed_ones_the_interface() {
    let ui = "de";
    let named = answer_language_for("Delete all the walls on level 2", ui);
    assert_eq!(named, "English", "a clear request keeps its language");
    let short = answer_language_for("H\u{f6}he 11", ui);
    assert!(short.contains("(de)"), "a short request follows the interface: {short}");
    let mixed = answer_language_for("\u{443}\u{434}\u{430}\u{43b}\u{438} the walls", ui);
    assert!(mixed.contains("(de)"), "a mixed request follows the interface: {mixed}");
    let long_russian = answer_language_for("\u{443}\u{434}\u{430}\u{43b}\u{438} \u{432}\u{441}\u{435} \u{441}\u{442}\u{435}\u{43d}\u{44b} \u{43d}\u{430} \u{43f}\u{435}\u{440}\u{432}\u{43e}\u{43c} \u{44d}\u{442}\u{430}\u{436}\u{435}", ui);
    assert!(long_russian.contains("Cyrillic"), "{long_russian}");
    let japanese = answer_language_for("\u{58c1}\u{3092}\u{524a}\u{9664}", ui);
    assert_eq!(japanese, "Japanese", "a short request in its own script is clear");
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> J {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// `n` storeys named L0, L1, ... of one room and one slab each, a stair from every storey but the top.
fn storeys(n: usize) -> J {
    let levels: Vec<J> = (0..n)
        .map(|i| {
            let mut l = json!({"name": format!("L{i}"), "elevation": 3.0 * i as f64, "height": 3.0});
            if i + 1 < n {
                l["stair"] = json!([1.5, 0.4, 1.5, 4.0]);
            }
            l
        })
        .collect();
    let rooms: Vec<J> = (0..n)
        .map(|i| {
            json!({"level": format!("L{i}"), "name": format!("Room {i}"), "use": "living",
                   "polygon": rect(0.0, 0.0, 8.0, 6.0), "doors": [{"edge": 0}], "windows": [{"edge": 2}]})
        })
        .collect();
    let slabs: Vec<J> = (0..n).map(|i| json!({"level": format!("L{i}"), "polygon": rect(0.0, 0.0, 8.0, 6.0)})).collect();
    json!({"title": "Building", "levels": levels, "rooms": rooms, "slabs": slabs})
}

fn walls_in(ed: &Editor) -> i64 {
    ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

/// Recorded-shape write replays: the steps a model takes to build a house, an office, a tower and
/// an extension (reads, load the scene group, one author_scene, the answer) run through the loop,
/// apply in one undo step, and no request grows past a budget. Only read steps were replayed before.
#[test]
fn write_replays_of_a_house_an_office_a_tower_and_an_extension_apply_in_one_step() {
    let _off = ddc_ai::toolset::generator_tools_scope(false);
    let mut reno = editor();
    wall(&mut reno);
    let name = reno.level_name();
    let extension = json!({"title": "Study", "rooms": [{"level": name, "name": "Study", "use": "living",
        "polygon": rect(0.0, 2.0, 5.0, 7.0), "doors": [{"edge": 0}], "windows": [{"edge": 2}]}]});
    let tasks = [("house", editor(), storeys(2)), ("office", editor(), storeys(3)), ("tower", editor(), storeys(12)), ("extension", reno, extension)];
    for (task, mut ed, scene) in tasks {
        let before = walls_in(&ed);
        let turns = vec![
            call("get_context", json!({})),
            call("load_tools", json!({"groups": ["scene"]})),
            call("author_scene", scene),
            say("The plan is ready."),
        ];
        let (q, p) = req(&format!("build the {task}"), turns);
        let r = run_with(&mut ed, &q, Extras::default());
        let sizes: Vec<usize> = p.requests().iter().map(now_tokens).collect();
        println!("write replay {task}: request tokens {sizes:?}");
        assert_eq!((r.limit, r.failed.as_deref(), r.held_partial), (None, None, false), "{task}: {}", r.answer);
        assert_eq!(p.remaining(), 0, "{task}: the turn ran to its answer");
        assert!(r.applied.is_some(), "{task}: {}", r.answer);
        assert!(walls_in(&ed) > before, "{task}: the walls are in");
        assert!(sizes.iter().all(|n| *n < 25_000), "{task}: a request grew past 25000 tokens: {sizes:?}");
        ed.undo();
        assert_eq!(walls_in(&ed), before, "{task}: one undo takes it all back");
    }
}

/// #64: the provider breaks a turn off after a tool step (HTTP 400 "usage limits"): the turn
/// fails with that reason, and the log keeps it beside the failed turn.
#[test]
fn a_provider_error_mid_turn_keeps_its_reason_in_the_log() {
    let mut ed = editor();
    let why = "You have reached your specified API usage limits";
    let stop = vec![Script::Err(ddc_ai::ProviderError::Http { status: 400, body: why.into() })];
    let r = go(&mut ed, "connect the beams", vec![call("get_context", json!({})), stop]);
    assert!(r.failed.as_deref().is_some_and(|f| f.contains(why)), "{r:?}");
    let log = ed.model.audit_list(0, 1000).unwrap();
    let turn = log.iter().rposition(|(_, _, e)| e.event == "turn").expect("the turn is logged");
    assert_eq!(log[turn].2.status, "failed");
    let reason = log.iter().find(|(_, _, e)| e.event == "turn_error").map(|(_, _, e)| e);
    let reason = reason.unwrap_or_else(|| panic!("no reason in the log: {log:?}"));
    assert_eq!(reason.status, "failed");
    assert!(reason.text.as_deref().is_some_and(|t| t.contains("400") && t.contains(why)), "{reason:?}");
}

/// #73: a read call with a wrong argument (run_checks rule "room") is refused as invalid_args;
/// the model reads why, goes on with other calls and answers; the turn neither fails nor stops.
#[test]
fn a_wrong_rule_in_run_checks_is_answered_and_the_turn_goes_on() {
    let mut ed = editor();
    let (q, p) = req(
        "check the rooms, then draw the sheets",
        vec![
            call("run_checks", json!({"rules": ["room"]})),
            call("get_context", json!({})),
            say("Checked; the rule is called otherwise."),
        ],
    );
    let r = run_with(&mut ed, &q, Extras::default());
    assert_eq!((r.failed.as_deref(), r.limit), (None, None), "{r:?}");
    assert_eq!(p.remaining(), 0, "every scripted step was asked for");
    let sent = format!("{:?}", p.requests()[1].messages);
    assert!(sent.contains("invalid_args") && sent.contains("room"), "{sent}");
    assert!(r.answer.contains("Checked"), "{}", r.answer);
    let log = ed.model.audit_list(0, 1000).unwrap();
    assert!(log.iter().any(|(_, _, e)| e.event == "turn" && e.status == "ok"), "{log:?}");
}

/// The browser's loop: nothing may check in place there, so a draft that arrives was checked a
/// step a frame before the call ran.
#[test]
fn a_family_draft_in_the_browser_waits_for_the_stepped_check() {
    let turns = vec![call("family_draft", json!({"text": DESK})), say("drafted")];
    let mut ed = editor();
    let cfg = crate::ai::session::SessionCfg {
        provider: ScriptedProvider::new(turns),
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "stepped-draft".into(),
        allow_snapshots: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let wait = Duration::from_secs(120);
    let view = crate::ai::headless::plain_view(&ed);
    let mut s = crate::ai::session::UiSession::start_stepped(&ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut ed, wait));
    let mut drafts = 0;
    let done = crate::ai::headless::drive_turn(&mut s, &mut ed, "make a desk".into(), view, wait, &mut |e| {
        drafts += usize::from(matches!(e, crate::ai::session::UiEvent::FamilyDraft { .. }));
        true
    });
    assert!(done.is_ok() && drafts == 1, "{drafts}");
}

/// The browser still lists `family_quick`; it answers as before without a request of its own, so
/// no text of its model is ever checked in place.
#[test]
fn family_quick_is_listed_in_the_browser_and_checks_nothing_there() {
    let turns = vec![
        call("load_tools", json!({"groups": ["families"]})),
        call("family_quick", json!({"brief": "a desk"})),
        say("written by hand"),
    ];
    let p = ScriptedProvider::new(turns);
    let mut ed = editor();
    let cfg = crate::ai::session::SessionCfg {
        provider: p.clone(),
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "stepped-quick".into(),
        allow_snapshots: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let wait = Duration::from_secs(120);
    let view = crate::ai::headless::plain_view(&ed);
    let mut s = crate::ai::session::UiSession::start_stepped(&ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut ed, wait));
    let done = crate::ai::headless::drive_turn(&mut s, &mut ed, "make a desk".into(), view, wait, &mut |_| true);
    assert!(done.is_ok());
    let asked = p.requests();
    assert_eq!((asked.len(), p.remaining()), (3, 0), "no request of the quick family's own");
    assert!(asked[1].tools.iter().any(|t| t.name == "family_quick"));
    let sent = format!("{:?}", asked[2].messages);
    assert!(sent.contains("not available in the browser"), "{sent}");
}

#[test]
fn an_out_that_appeared_during_the_run_is_kept() {
    let d = std::env::temp_dir().join(format!("ddc-ai-out-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let out = d.join("out.ddc");
    std::fs::write(&out, "somebody's").unwrap();
    let wall = json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]});
    let (q, _) = req("draw a wall", vec![call("create_elements", wall), say("done")]);
    let extras = Extras { keep_existing: true, ..Extras::default() };
    let r = crate::ai::headless::run_project_with(None, Some(&out), &q, extras);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "somebody's");
    let why = r.failed.unwrap_or_default();
    assert!(why.contains("appeared during the run"), "{why}");
    let saved = std::path::PathBuf::from(why.rsplit("saved in ").next().unwrap());
    assert_eq!(r.saved_to.as_deref(), Some(saved.as_path()));
    assert!(saved.is_file(), "{why}");
    let _ = std::fs::remove_dir_all(&d);
}
