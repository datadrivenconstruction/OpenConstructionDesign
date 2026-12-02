// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ask_user`: the question card round trip, Skip, the project switch and the stored norm choice.

use crate::e2e_ai_common;

use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use ddc_app::ai::ask_tool::{ask_on, standards, AskAnswer, POLICY_ASK, POLICY_STANDARDS};
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::Model;
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn ask_args() -> J {
    json!({"question": "Which country?", "options": ["de", "ru"], "save_as": "norms.pack"})
}

/// Starts a turn that calls `ask_user` and waits for its card.
fn asked(ed: &mut Editor, args: J) -> (UiSession, Arc<ScriptedProvider>) {
    let provider = ScriptedProvider::new(script(vec![tool("ask_user", args)]));
    let mut s = start(ed, cfg(provider.clone()));
    let view = view_of(ed);
    s.send_turn(ed, "build".to_string(), view, Mode::Propose).unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    while s.pending_question().is_none() {
        s.pump_core(ed);
        assert!(Instant::now() < until, "no question card: {}", s.idle_report());
        std::thread::sleep(Duration::from_millis(2));
    }
    (s, provider)
}

fn answer_of(p: &ScriptedProvider) -> J {
    let r = tool_results(p);
    assert_eq!(r.len(), 1, "{r:?}");
    assert!(!r[0].1, "{r:?}");
    parsed(&r[0].0)
}

#[test]
fn the_answer_reaches_the_model_and_a_pack_answer_is_stored_in_the_project() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, p) = asked(&mut ed, ask_args());
    let q = s.pending_question().unwrap();
    assert_eq!((q.question.as_str(), q.options.clone(), q.allow_skip), ("Which country?", vec!["de".to_string(), "ru".into()], true));
    s.answer_question(&mut ed, AskAnswer::Text("de".into()));
    assert!(s.wait_idle(&mut ed, WAIT), "{}", s.idle_report());
    let a = answer_of(&p);
    assert_eq!((a["answer"].clone(), a["skipped"].clone()), (json!("de"), json!(false)));
    assert_eq!(ed.model.norm_locale().unwrap().pack, "de");
}

#[test]
fn skip_gives_the_default_and_stores_nothing() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut args = ask_args();
    args["default"] = json!("ru");
    let (mut s, p) = asked(&mut ed, args);
    s.answer_question(&mut ed, AskAnswer::Skip);
    assert!(s.wait_idle(&mut ed, WAIT));
    let a = answer_of(&p);
    assert_eq!((a["answer"].clone(), a["skipped"].clone(), a["reason"].clone()), (json!("ru"), json!(true), json!("skipped")));
    assert_eq!(ed.model.norm_locale().unwrap().pack, "", "a skip leaves the pack following the language");
}

#[test]
fn with_questions_off_nothing_is_asked_and_the_default_comes_back() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model.set_ai_policy(POLICY_ASK, "0").unwrap();
    assert!(!ask_on(&ed.model));
    let (s, p) = run(&mut ed, vec![tool("ask_user", ask_args())]);
    assert!(s.pending_question().is_none());
    let a = answer_of(&p);
    assert_eq!((a["answer"].clone(), a["skipped"].clone(), a["reason"].clone()), (json!("de"), json!(true), json!("questions_off")));
}

#[test]
fn context_tells_the_assistant_whether_the_country_was_chosen() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, p) = run(&mut ed, vec![tool("get_context", json!({}))]);
    let n = answer_of(&p)["norms"].clone();
    assert_eq!((n["pack_set"].clone(), n["ask"].clone()), (json!(false), json!(true)), "{n}");
    assert!(n["pack"].as_str().is_some_and(|p| !p.is_empty()), "{n}");
}

#[test]
fn country_standards_and_the_switch_persist_in_the_project_file() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut l = ed.model.norm_locale().unwrap();
    l.pack = "de".into();
    ed.model.set_norm_locale(&l).unwrap();
    ed.model.set_ai_policy(POLICY_STANDARDS, "Eurocode, DIN").unwrap();
    ed.model.set_ai_policy(POLICY_ASK, "0").unwrap();
    let path = crate::e2e_common::temp_file("ask_norms.ddc");
    ed.model.snapshot_to(&path).unwrap();
    let m = Model::open_copy(&path.to_string_lossy()).unwrap();
    assert_eq!(m.norm_locale().unwrap().pack, "de");
    assert_eq!(standards(&m), "Eurocode, DIN");
    assert!(!ask_on(&m));
}
