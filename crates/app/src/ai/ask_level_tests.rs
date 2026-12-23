// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ask level in code: the confirm gate of each level, the project override, the prompt's
//! directive and the one "decide" retry of "Just do it", with a scripted model and no network.

use super::*;
use crate::ai::headless::{self, Extras, Request};
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::{Part, Provider, Role};
use serde_json::json;
use std::sync::Arc;
use web_time::Duration;

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn req(provider: Arc<dyn Provider>) -> Request {
    Request {
        prompt: "draw a wall".into(),
        provider,
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: false,
        allow_large: false,
        turn_timeout: Duration::from_secs(120),
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    }
}

const QUESTION: &str = "How tall should the wall be, and on which level?";

fn wall_steps() -> Vec<Vec<Script>> {
    vec![
        vec![Script::Tool {
            name: "create_elements".into(),
            args: json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}),
        }],
        vec![Script::Text(
            "Built a wall. Assumed: height 3 m, level 1.".into(),
        )],
    ]
}

/// The person's words of every turn the model was sent, in order.
fn user_turns(p: &ScriptedProvider) -> Vec<String> {
    let mut seen: Vec<String> = vec![];
    for r in p.requests() {
        for m in r.messages.iter().filter(|m| m.role == Role::User) {
            for part in &m.parts {
                if let Part::Text(t) = part {
                    if (t.contains("draw a wall") || t.contains(DECIDE_TEXT)) && !seen.contains(t) {
                        seen.push(t.clone());
                    }
                }
            }
        }
    }
    seen
}

fn run(level: AskLevel, script: Vec<Vec<Script>>) -> (headless::Report, Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(script);
    let mut ed = editor();
    let r = headless::run_with(
        &mut ed,
        &req(p.clone()),
        Extras {
            ask_level: Some(level),
            ..Extras::default()
        },
    );
    (r, p)
}

#[test]
fn the_gate_of_each_level() {
    let made = PlanSize {
        touched: 3,
        deleted: 0,
        created: 3,
    };
    let deletes = PlanSize {
        touched: 2,
        deleted: 1,
        created: 0,
    };
    let big = PlanSize {
        touched: 900,
        deleted: 0,
        created: 0,
    };
    let cases = [
        (AskLevel::JustDo, [false, false, true]),
        (AskLevel::Balanced, [false, true, true]),
        (AskLevel::AskMore, [true, true, true]),
    ];
    for (l, want) in cases {
        let got = [
            l.waits(Confirm::Apply, made),
            l.waits(Confirm::Apply, deletes),
            l.waits(Confirm::AllowLarge, big),
        ];
        assert_eq!(got, want, "{l:?}: new / deleting / large");
        assert!(
            !l.waits(Confirm::QuickApply, made) || l == AskLevel::AskMore,
            "{l:?}"
        );
    }
}

#[test]
fn a_plan_that_names_files_waits_for_the_persons_apply() {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool {
            name: "create_drawing_set".into(),
            args: json!({"title": "Set", "outputs": ["ifc"]}),
        }],
        vec![Script::Text("Drafted the set.".into())],
    ]);
    let mut ed = editor();
    let provider: Arc<dyn Provider> = p;
    let cfg = crate::ai::SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "ask-files-test".into(),
        allow_snapshots: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: true,
    };
    let wait = Duration::from_secs(120);
    let mut s = UiSession::start(&ed, cfg, headless::plain_view(&ed)).unwrap();
    assert!(s.wait_idle(&mut ed, wait));
    let view = headless::plain_view(&ed);
    headless::drive_turn(
        &mut s,
        &mut ed,
        "make the drawings and the IFC".into(),
        view,
        wait,
        &mut |_| true,
    )
    .unwrap();
    assert!(
        s.plan().is_some_and(|p| p.deliver.is_some()),
        "the card names the files"
    );
    assert!(
        s.can_apply() && plan_waits(&s, &ed, AskLevel::JustDo) == Some(false),
        "nothing else holds it back"
    );
    assert!(!auto_apply_ok(&s, &ed, AskLevel::JustDo));
    // the drawing set unticked takes its files with it
    let set = s
        .plan()
        .and_then(|p| p.items.first().map(|i| i.id))
        .unwrap();
    s.set_checked(vec![(set, false)]);
    assert!(s.wait_idle(&mut ed, wait));
    assert!(
        s.plan().is_some_and(|p| p.deliver.is_none_or(|o| !o.any())),
        "its files are unticked"
    );
}

#[test]
fn levels_parse_and_the_project_overrides_the_person() {
    for l in AskLevel::ALL {
        assert_eq!(AskLevel::parse(l.key()), Some(l));
        assert!(!l.directive().is_empty());
    }
    assert_eq!(AskLevel::parse(" Just-Do "), Some(AskLevel::JustDo));
    assert_eq!(AskLevel::parse("often"), None);
    let ed = editor();
    assert_eq!(
        resolve(AskLevel::JustDo, &ed.model),
        AskLevel::JustDo,
        "no override: the person's"
    );
    set_project(&ed.model, Some(AskLevel::AskMore)).unwrap();
    assert_eq!(of_project(&ed.model), Some(AskLevel::AskMore));
    assert_eq!(resolve(AskLevel::JustDo, &ed.model), AskLevel::AskMore);
    set_project(&ed.model, None).unwrap();
    assert_eq!(
        resolve(AskLevel::JustDo, &ed.model),
        AskLevel::JustDo,
        "cleared"
    );
}

#[test]
fn a_reply_that_only_asks_is_told_apart() {
    for t in [
        QUESTION,
        "Welche H\u{f6}he?",
        "\u{645}\u{627} \u{627}\u{644}\u{627}\u{631}\u{62a}\u{641}\u{627}\u{639}\u{61f}",
        "\u{9ad8}\u{3055}\u{306f}\u{ff1f}",
        "**Which one?**",
        "Open:\n```choices\n? height\n- 3 m | usual\n```",
    ] {
        assert!(only_asks(t), "{t}");
    }
    for t in ["Built a wall.", "", "Done (3 m)."] {
        assert!(!only_asks(t), "{t}");
    }
    assert!(retry_after(AskLevel::JustDo, false, false, true, QUESTION));
    assert!(
        !retry_after(AskLevel::JustDo, true, false, true, QUESTION),
        "only once"
    );
    assert!(
        !retry_after(AskLevel::JustDo, false, true, true, QUESTION),
        "it built something"
    );
    assert!(
        !retry_after(AskLevel::JustDo, false, false, false, QUESTION),
        "a cut or failed turn"
    );
    assert!(!retry_after(
        AskLevel::Balanced,
        false,
        false,
        true,
        QUESTION
    ));
    assert!(!retry_after(
        AskLevel::AskMore,
        false,
        false,
        true,
        QUESTION
    ));
}

/// "Just do it": the question is answered by one more turn that decides, and its plan is one
/// that applies without a confirm step.
#[test]
fn just_do_it_retries_a_question_once_and_its_plan_does_not_wait() {
    let mut script = vec![vec![Script::Text(QUESTION.into())]];
    script.extend(wall_steps());
    let (r, p) = run(AskLevel::JustDo, script);
    assert_eq!(r.failed, None, "{r:?}");
    let turns = user_turns(&p);
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert!(turns[1].contains(DECIDE_TEXT), "{turns:?}");
    assert_eq!(r.items.len(), 1, "the decided turn built the wall: {r:?}");
    assert_eq!((r.ask_level, r.waits), (AskLevel::JustDo, Some(false)));
    let sys = &p.requests()[0].messages[0];
    let Part::Text(s) = &sys.parts[0] else {
        panic!("no system text")
    };
    assert!(
        s.contains(AskLevel::JustDo.directive()),
        "the directive is in the system prompt"
    );
}

#[test]
fn just_do_it_retries_only_once() {
    let script = vec![
        vec![Script::Text(QUESTION.into())],
        vec![Script::Text("Which level?".into())],
        vec![Script::Text("third".into())],
    ];
    let (r, p) = run(AskLevel::JustDo, script);
    assert_eq!(user_turns(&p).len(), 2, "{r:?}");
    assert!(r.items.is_empty() && r.waits.is_none());
}

/// Balanced and "Ask me" let a question stand; "Ask me" keeps every plan for the person.
#[test]
fn the_other_levels_let_a_question_stand_and_gate_the_plan() {
    for l in [AskLevel::Balanced, AskLevel::AskMore] {
        let mut script = vec![vec![Script::Text(QUESTION.into())]];
        script.extend(wall_steps());
        let (r, p) = run(l, script);
        assert_eq!(user_turns(&p).len(), 1, "{l:?}: no retry");
        assert!(r.items.is_empty(), "{l:?}: {r:?}");
        let Part::Text(s) = &p.requests()[0].messages[0].parts[0] else {
            panic!("no system text")
        };
        assert!(s.contains(l.directive()), "{l:?}");
        let (r, _) = run(l, wall_steps());
        assert_eq!(r.items.len(), 1, "{l:?}");
        assert_eq!(
            r.waits,
            Some(l == AskLevel::AskMore),
            "{l:?}: a new wall waits only in Ask me"
        );
    }
}

/// Without `--ask-level` the project's own level holds.
#[test]
fn a_run_takes_the_project_level() {
    let p = ScriptedProvider::new(wall_steps());
    let mut ed = editor();
    set_project(&ed.model, Some(AskLevel::AskMore)).unwrap();
    let r = headless::run_with(&mut ed, &req(p), Extras::default());
    assert_eq!((r.ask_level, r.waits), (AskLevel::AskMore, Some(true)));
}
