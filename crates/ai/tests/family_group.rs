// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family tools load as their own group, and the grammar of `define_family` comes with the
//! tool: in the reply of `load_tools`, or once in the context note when the group is offered first.

use ddc_ai::fake::{self, RecordedRequest, Script, ScriptedProvider};
use ddc_ai::toolset::{self, FAMILY_COMPOSE_HELP, LOAD_TOOLS};
use ddc_ai::{CallCx, CancelToken, Conversation, Limits, Mode, Part, ToolHost, ToolOutcome};
use serde_json::{json, Value as J};
use std::collections::BTreeSet;

struct Host;
impl ToolHost for Host {
    fn call(&mut self, _name: &str, _args: &J, _cx: &CallCx<'_>) -> ToolOutcome {
        ToolOutcome::ok("{}")
    }
}

fn load(args: J, loaded: &mut BTreeSet<String>) -> J {
    let r = toolset::meta_call(LOAD_TOOLS, Some(&args), Mode::Propose, true, loaded);
    assert!(!r.is_error, "{}", r.text);
    serde_json::from_str(&r.text).unwrap()
}

#[test]
fn loading_define_family_answers_with_its_parts_and_grammar() {
    for args in [json!({"tools": ["define_family"]}), json!({"groups": ["families"]})] {
        let mut loaded = BTreeSet::new();
        let r = load(args.clone(), &mut loaded);
        assert_eq!(r["parts"], json!(ddc_model::family_parts::index()), "{args}");
        assert_eq!(r["compose"], json!(FAMILY_COMPOSE_HELP), "{args}");
        let again = load(args.clone(), &mut loaded);
        assert!(again["compose"].is_null(), "loaded before, said before: {args}");
    }
    let other = load(json!({"tools": ["family_find"]}), &mut BTreeSet::new());
    assert!(other["compose"].is_null(), "only the tool it belongs to brings it");
}

#[test]
fn a_family_request_loads_the_family_tools_and_no_scripts() {
    let _off = toolset::generator_tools_scope(false);
    let label = |k: &str| if k == "type_dialog.typedial.family" { vec!["Family".to_string()] } else { vec![] };
    for text in ["Make a parametric window family in three sizes", "a family of a pump and a family for its base"] {
        let got = toolset::preselect(text, &label, &[]);
        assert_eq!(got.iter().copied().collect::<Vec<_>>(), ["families"], "{text}");
        let loaded = got.into_iter().map(str::to_string).collect();
        let sent = toolset::chat_schemas(Mode::Propose, true, &loaded);
        let has = |n: &str| sent.iter().any(|t| t.name == n);
        assert!(has("define_family") && has("family_find") && !has("run_script"), "{text}");
    }
    for text in ["Design a two-storey family house", "a flat with a family room", "a house for a family with two children"] {
        assert!(toolset::preselect(text, &label, &[]).is_empty(), "{text}: people, no component");
    }
}

fn grammars(r: &RecordedRequest) -> usize {
    let quoted = json!(FAMILY_COMPOSE_HELP).to_string();
    r.messages
        .iter()
        .flat_map(|m| &m.parts)
        .map(|p| match p {
            Part::Text(t) => t.matches(FAMILY_COMPOSE_HELP).count(),
            Part::ToolResult { content, .. } => content.matches(quoted.as_str()).count(),
            _ => 0,
        })
        .sum()
}

/// Offered before the first step the grammar stands in the message of that turn: no step repeats
/// it, a later `load_tools` does not either, and each request starts with the one before it.
#[test]
fn a_preloaded_family_group_brings_the_grammar_once_in_a_chat() {
    let read = || vec![Script::Tool { name: "get_context".into(), args: json!({}) }];
    let again = vec![Script::Tool { name: LOAD_TOOLS.into(), args: json!({"groups": ["families"]}) }];
    let done = || vec![Script::Text("done".into())];
    let p = ScriptedProvider::new(vec![read(), read(), again, done(), done()]);
    let mut c = Conversation::new(p.clone(), fake::profile(), Limits::default(), CancelToken::new());
    c.preload(["families"]);
    for (text, note) in [("make a window family", "level: L1"), ("and a second size", "level: L2")] {
        c.run_turn(text.into(), note.into(), Mode::Propose, &mut Host, &mut |_| {}).unwrap();
        c.preload(["families"]);
    }
    let reqs = p.requests();
    assert_eq!(reqs.len(), 5);
    assert!(reqs[0].tools.iter().any(|t| t.name == "define_family"));
    assert_eq!(reqs.iter().map(grammars).collect::<Vec<_>>(), [1; 5]);
    for w in reqs[..4].windows(2) {
        assert_eq!(w[0].messages[..], w[1].messages[..w[0].messages.len()], "the cached prefix stays");
    }
    let first = reqs[0].messages.iter().flat_map(|m| &m.parts).find_map(|p| match p {
        Part::Text(t) if t.contains("level: L1") => Some(t),
        _ => None,
    });
    assert!(first.is_some_and(|t| t.contains(FAMILY_COMPOSE_HELP) && t.contains("[/context ")), "inside the context block");
}

/// The usual cap of a tool result is shorter than the grammar and its parts; it cuts neither.
#[test]
fn the_grammar_reaches_the_model_whole() {
    for (tool, args) in [(LOAD_TOOLS, json!({"tools": ["define_family"]})), (toolset::HELP, json!({"topic": "define_family"}))] {
        let p = ScriptedProvider::new(vec![vec![Script::Tool { name: tool.into(), args }], vec![Script::Text("done".into())]]);
        let limits = Limits { max_result_chars: 6000, ..Limits::default() };
        let mut c = Conversation::new(p.clone(), fake::profile(), limits, CancelToken::new());
        c.run_turn("a pump".into(), String::new(), Mode::Propose, &mut Host, &mut |_| {}).unwrap();
        let last = p.requests().pop().unwrap();
        let reply = last.messages.iter().flat_map(|m| &m.parts).find_map(|p| match p {
            Part::ToolResult { content, .. } => serde_json::from_str::<J>(content).ok(),
            _ => None,
        });
        let reply = reply.unwrap_or_else(|| panic!("{tool}: the reply was cut"));
        assert_eq!(reply["parts"], json!(ddc_model::family_parts::index()), "{tool}");
        assert_eq!(reply["compose"], json!(FAMILY_COMPOSE_HELP), "{tool}");
    }
}

/// A chat about anything else carries no word of it.
#[test]
fn a_chat_without_families_carries_no_grammar() {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool { name: LOAD_TOOLS.into(), args: json!({"groups": ["modify", "scripts"]}) }],
        vec![Script::Text("done".into())],
    ]);
    let mut c = Conversation::new(p.clone(), fake::profile(), Limits::default(), CancelToken::new());
    c.run_turn("move the wall".into(), String::new(), Mode::Propose, &mut Host, &mut |_| {}).unwrap();
    let last = p.requests().pop().unwrap();
    assert_eq!(grammars(&last), 0);
    assert!(last.tools.iter().any(|t| t.name == "run_script") && !last.tools.iter().any(|t| t.name == "define_family"));
}
