// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family drafted from the chat: the handler of `family_draft` checks the text, hands it to the
//! family editor as an event and leaves the project untouched; a refused text comes back as a
//! report with excerpts, and the accepted retry reports the rounds it took.

use crate::e2e_ai_common;

use ddc_app::ai::session::UiEvent;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::json;

const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
type \"Desk\" Width=1200mm
extrude Board rect(0, 0, Width, 600mm) z(0, 40mm)
";

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

#[test]
fn a_refused_draft_is_repaired_and_reaches_the_editor_untouched_project() {
    let mut ed = editor();
    let hash = live_hash(&ed.model);
    let ops = ed.model.journal_len().unwrap();
    let bad = DESK.replace("z(0, 40mm)", "z(0, Thick)");
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool("family_draft", json!({ "text": bad })),
            tool("family_draft", json!({ "text": DESK })),
        ],
    );
    let r = tool_results(&provider);
    assert_eq!(r.len(), 2, "{r:?}");
    let (code, detail) = ddc_ai::fake::refusal_of(&r[0].0).expect("a typed refusal");
    assert!(r[0].1 && code == "draft_invalid", "{}", r[0].0);
    assert_eq!(detail["findings"][0]["code"], "unknown_ref");
    assert!(detail["findings"][0]["excerpt"].as_array().is_some_and(|e| !e.is_empty()), "{detail}");
    assert!(!r[1].1, "{}", r[1].0);
    assert!(r[1].0.contains("\"rounds_used\":1"), "{}", r[1].0);
    let drafts: Vec<_> = s
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            UiEvent::FamilyDraft { name, repair, .. } => Some((name, repair)),
            _ => None,
        })
        .collect();
    assert_eq!(drafts.len(), 1, "{drafts:?}");
    assert_eq!(drafts[0].0, "Desk");
    assert_eq!(drafts[0].1 .0, 1, "one refused round before it passed");
    assert_eq!(live_hash(&ed.model), hash, "a draft never touches the model");
    assert_eq!(ed.model.journal_len().unwrap(), ops);
    assert!(ed.model.fam_docs().unwrap().is_empty());
}

/// The draft goes through the handler of the chat: the journal and the model stay as they were.
#[test]
fn draft_writes_no_journal() {
    let mut ed = editor();
    let hash = live_hash(&ed.model);
    let ops = ed.model.journal_len().unwrap();
    let (mut s, provider) = run(&mut ed, vec![tool("family_draft", json!({ "text": DESK }))]);
    let r = tool_results(&provider);
    assert!(!r[0].1 && r[0].0.contains("\"status\":\"draft\""), "{}", r[0].0);
    let queued: Vec<bool> = s
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            UiEvent::FamilyDraft { queued, .. } => Some(queued),
            _ => None,
        })
        .collect();
    assert_eq!(queued, [false], "the person's own request opens at once");
    assert_eq!(live_hash(&ed.model), hash);
    assert_eq!(ed.model.journal_len().unwrap(), ops);
}

const OAK_DESK: &str = "family Desk
category furniture
param Width length type 1200mm
type \"Desk\" Width=1200mm
extrude Board rect(0, 0, Width, 600mm) z(0, 40mm) mat(\"Oak\")
";

fn priced(provider: std::sync::Arc<ddc_ai::fake::ScriptedProvider>) -> ddc_app::ai::SessionCfg {
    let mut c = cfg(provider);
    c.profile.price_in_per_mtok = Some(1.0);
    c.profile.price_out_per_mtok = Some(5.0);
    c
}

fn say(t: &str) -> Vec<ddc_ai::fake::Script> {
    vec![ddc_ai::fake::Script::Text(t.to_string())]
}

fn families(ed: &Editor) -> Vec<String> {
    ed.model.families().unwrap().into_iter().map(|f| f.1).collect()
}

/// (text shown, journal steps) of the turn.
fn shown(s: &mut ddc_app::ai::UiSession) -> (String, usize) {
    let (mut text, mut steps) = (String::new(), 0);
    for e in s.drain_events() {
        match e {
            UiEvent::Text(t) => text.push_str(&t),
            UiEvent::Step(_) => steps += 1,
            _ => {}
        }
    }
    (text, steps)
}

/// The chat model hands the brief over and loads the checked draft by its id.
#[test]
fn the_chat_delegates_a_quick_family_and_loads_it_by_id() {
    let mut ed = editor();
    let p = ddc_ai::fake::ScriptedProvider::new(vec![
        vec![tool("family_quick", json!({ "brief": "a desk" }))],
        say(OAK_DESK),
        vec![tool("load_family", json!({ "title": "Desk", "draft": "Desk" }))],
        say("done"),
    ]);
    let mut s = start(&mut ed, priced(p.clone()));
    turn(&mut s, &mut ed, "a desk", ddc_ai::Mode::Propose);
    let r = tool_results(&p);
    assert!(r.len() == 2 && r.iter().all(|x| !x.1), "{r:?}");
    let req = &p.requests()[1];
    assert!(req.tools.is_empty() && req.messages.len() == 2, "a bare request: {req:?}");
    assert_eq!(shown(&mut s).1, 4, "the quick request is in the journal");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(families(&ed), ["Desk"]);
}

/// The button: one request, a card, Apply as one undo step.
#[test]
fn the_button_makes_a_family_with_one_request() {
    let mut ed = editor();
    let p = ddc_ai::fake::ScriptedProvider::new(vec![say(OAK_DESK)]);
    let mut s = start(&mut ed, priced(p.clone()));
    s.set_quick(None, true);
    turn(&mut s, &mut ed, "a desk", ddc_ai::Mode::Propose);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(shown(&mut s).1, 1);
    assert!(families(&ed).is_empty(), "nothing before Apply");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(families(&ed), ["Desk"]);
}

/// The cheaper connection answers the quick request; the chat's own is not asked.
#[test]
fn the_button_uses_the_chosen_cheap_connection() {
    let mut ed = editor();
    let own = ddc_ai::fake::ScriptedProvider::new(vec![]);
    let cheap = ddc_ai::fake::ScriptedProvider::new(vec![say(OAK_DESK)]);
    let mut s = start(&mut ed, cfg(own.clone()));
    let link = ddc_ai::family_quick::Link { provider: cheap.clone(), profile: ddc_ai::fake::profile() };
    s.set_quick(Some(link), true);
    turn(&mut s, &mut ed, "a desk", ddc_ai::Mode::Propose);
    assert_eq!((own.requests().len(), cheap.requests().len()), (0, 1));
}

/// Two bad answers: the reason is said and the normal chat goes on with both requests counted.
#[test]
fn a_failed_quick_family_goes_on_in_the_chat_and_says_why() {
    let mut ed = editor();
    let p = ddc_ai::fake::ScriptedProvider::new(vec![
        say(&OAK_DESK.replace("40mm)", "Thick)")),
        say("sorry"),
        say("the chat answers"),
    ]);
    let mut s = start(&mut ed, priced(p.clone()));
    s.set_quick(None, true);
    turn(&mut s, &mut ed, "a desk", ddc_ai::Mode::Propose);
    assert_eq!(p.requests().len(), 3);
    assert!(!p.requests()[2].tools.is_empty(), "the normal chat has its tools");
    let (text, steps) = shown(&mut s);
    let why = ddc_ui::Catalog::new(ddc_ui::i18n::current()).t("ai.quick.why.invalid");
    assert!(text.contains(&why) && text.contains("the chat answers"), "{text}");
    assert_eq!(steps, 3);
}

/// A body without a look is refused by the check and repaired once.
#[test]
fn a_body_without_a_look_is_repaired() {
    let mut ed = editor();
    let edit = "<<<<\nextrude Board rect(0, 0, Width, 600mm) z(0, 40mm) mat(\"Qqzx\")\n====\nextrude Board rect(0, 0, Width, 600mm) z(0, 40mm) mat(\"Oak\")\n>>>>";
    let p = ddc_ai::fake::ScriptedProvider::new(vec![say(&OAK_DESK.replace("Oak", "Qqzx")), say(edit)]);
    let mut s = start(&mut ed, cfg(p.clone()));
    s.set_quick(None, true);
    turn(&mut s, &mut ed, "a desk", ddc_ai::Mode::Propose);
    assert_eq!(p.requests().len(), 2);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(families(&ed), ["Desk"]);
}
