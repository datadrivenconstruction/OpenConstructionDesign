// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the tool schemas cost a chat request, in estimated tokens (four characters each). The caps
//! only go down: a change that makes a request dearer must pay for it elsewhere.

use ddc_ai::toolset::{self, chat_schemas, tokens_est};
use ddc_ai::Mode;
use serde_json::Value as J;
use std::collections::BTreeSet;

/// Every group loaded, generator tools on (estimated 40.2k before sharing repeated sub-schemas).
const MAX_ALL_ON: u64 = 39_400;
/// The core alone, generator tools on (7.76k before).
const MAX_CORE_ON: u64 = 7_270;
/// Every group loaded, generator tools off, the default (30.6k before).
const MAX_ALL_OFF: u64 = 29_600;
/// What loading the delivery group adds on top of the core (3.6k before).
const MAX_DELIVERY: u64 = 3_620;

/// Every group the chat can load whole; an on-demand group loads tool by tool and is capped
/// per tool below.
fn all_groups() -> BTreeSet<String> {
    toolset::bulk_groups().iter().map(|g| g.name.clone()).collect()
}

/// The dearest single on-demand tool, as it lands on top of every loaded group.
const MAX_ON_DEMAND_ONE: u64 = 1_200;

/// What passed a cap and which tools weigh most, so that the reader knows where to cut; `None`
/// within it.
fn over_cap(what: &str, tools: &[ddc_ai::ToolSchema], cap: u64) -> Option<String> {
    let got = tokens_est(tools);
    let top: Vec<String> = toolset::biggest(tools, 10).iter().map(|(n, t)| format!("{n} {t}")).collect();
    (got > cap).then(|| {
        format!("{what}: {got} > {cap}; the biggest: {}. A rare tool belongs in an on_demand group of data/tool_groups.json", top.join(", "))
    })
}

#[test]
fn a_passed_cap_names_the_biggest_tools() {
    let _off = toolset::generator_tools_scope(false);
    let tools = chat_schemas(Mode::Propose, true, &all_groups());
    let all = tokens_est(&tools);
    assert_eq!(over_cap("all groups", &tools, all), None);
    let said = over_cap("all groups", &tools, all - 1).expect("one token over is over");
    let cost = |t: &ddc_ai::ToolSchema| tokens_est(std::slice::from_ref(t));
    let dearest = tools.iter().max_by_key(|t| cost(t)).unwrap();
    assert!(said.contains(&format!("{} {}", dearest.name, cost(dearest))) && said.contains("> "), "{said}");
    let named = tools.iter().filter(|t| said.contains(&format!("{} {}", t.name, cost(t)))).count();
    assert!(named >= 10, "{named} named: {said}");
}

/// What a plain request costs with its subject loaded: that one group, not all about editing.
#[test]
fn a_plain_edit_starts_far_below_the_caps() {
    let _off = toolset::generator_tools_scope(false);
    let cost = |text: &str| {
        let loaded = toolset::intent_groups(text).iter().map(|s| s.to_string()).collect();
        tokens_est(&chat_schemas(Mode::Propose, true, &loaded))
    };
    let mut over = Vec::new();
    for (text, cap) in [
        ("Make the north wall 300 mm thick", 4_300),
        ("Move the door one metre to the left", 6_300),
        ("Add a new level at 9 m", 6_900),
        ("Change the wall type of the north wall", 5_900),
        ("Build a two-storey house with three bedrooms", 5_900),
        ("Route a supply duct to every room", 6_700),
        ("Make a terrain from these points", 5_100),
    ] {
        let got = cost(text);
        eprintln!("tokens with the subject loaded: {got} ({text})");
        if got > cap {
            over.push(format!("{text}: {got} > {cap}"));
        }
    }
    assert!(over.is_empty(), "{over:?}");
}

#[test]
fn the_chat_schemas_stay_within_their_token_caps() {
    let on = toolset::generator_tools_scope(true);
    let core_on = tokens_est(&chat_schemas(Mode::Propose, true, &BTreeSet::new()));
    let all_on = tokens_est(&chat_schemas(Mode::Propose, true, &all_groups()));
    let delivery: BTreeSet<String> = ["delivery".to_string()].into();
    let delivery_cost = tokens_est(&chat_schemas(Mode::Propose, true, &delivery)).saturating_sub(core_on);
    let said_on = over_cap("all groups, generators on", &chat_schemas(Mode::Propose, true, &all_groups()), MAX_ALL_ON);
    let said_core = over_cap("core, generators on", &chat_schemas(Mode::Propose, true, &BTreeSet::new()), MAX_CORE_ON);
    drop(on);
    let off = toolset::generator_tools_scope(false);
    let core_off = tokens_est(&chat_schemas(Mode::Propose, true, &BTreeSet::new()));
    let all_off = tokens_est(&chat_schemas(Mode::Propose, true, &all_groups()));
    let said_off = over_cap("all groups, generators off", &chat_schemas(Mode::Propose, true, &all_groups()), MAX_ALL_OFF);
    drop(off);
    eprintln!("free: all groups on {}, off {}", MAX_ALL_ON.saturating_sub(all_on), MAX_ALL_OFF.saturating_sub(all_off));
    eprintln!(
        "schema tokens: all groups on {all_on}, core on {core_on}, delivery adds {delivery_cost}; \
         all groups off {all_off}, core off {core_off}"
    );
    let mut over = Vec::new();
    for (what, got, cap) in [
        ("all groups, generators on", all_on, MAX_ALL_ON),
        ("core, generators on", core_on, MAX_CORE_ON),
        ("all groups, generators off", all_off, MAX_ALL_OFF),
        ("delivery group on top of the core", delivery_cost, MAX_DELIVERY),
    ] {
        if got > cap {
            over.push(format!("{what}: {got} > {cap}"));
        }
    }
    let said: Vec<String> = [said_on, said_core, said_off].into_iter().flatten().collect();
    assert!(over.is_empty(), "over the cap: {over:?}\n{}", said.join("\n"));
}

/// The node a pointer such as `update_elements.target` or `create_drawing_set.drawings#1.pen_set`
/// names: `.field`, `[]` for list items, `#n` for the n-th alternative.
fn resolve<'a>(tools: &'a [ddc_ai::ToolSchema], at: &str) -> Option<&'a J> {
    let (name, mut rest) = at.split_once('.')?;
    let mut node = &tools.iter().find(|t| t.name == name)?.input_schema["properties"];
    let mut first = true;
    loop {
        if rest.is_empty() {
            return Some(node);
        }
        if let Some(r) = rest.strip_prefix("[]") {
            node = node.get("items")?;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('#') {
            let end = r.find(['.', '[', '#']).unwrap_or(r.len());
            node = node.get("oneOf")?.get(r[..end].parse::<usize>().ok()?)?;
            rest = &r[end..];
        } else {
            let r = rest.strip_prefix('.').unwrap_or(rest);
            let end = r.find(['.', '[', '#']).unwrap_or(r.len());
            let key = &r[..end];
            node = if first { node.get(key)? } else { node.get("properties")?.get(key)? };
            rest = &r[end..];
        }
        first = false;
    }
}

fn placeholders<'a>(n: &'a J, out: &mut Vec<&'a str>) {
    match n {
        J::Object(m) => {
            if let Some(d) = m.get("description").and_then(J::as_str).and_then(|d| d.strip_prefix("Same as ")) {
                if !m.contains_key("properties") && !m.contains_key("items") && !m.contains_key("oneOf") {
                    out.push(d);
                }
            }
            m.values().for_each(|v| placeholders(v, out));
        }
        J::Array(a) => a.iter().for_each(|v| placeholders(v, out)),
        _ => {}
    }
}

#[test]
fn a_repeated_sub_schema_points_to_a_whole_one_in_an_earlier_tool() {
    let _on = toolset::generator_tools_scope(true);
    let tools = chat_schemas(Mode::Propose, true, &all_groups());
    let mut found = 0;
    let mut bad = Vec::new();
    for (i, t) in tools.iter().enumerate() {
        let mut ph = Vec::new();
        placeholders(&t.input_schema, &mut ph);
        for at in ph {
            found += 1;
            let tool = at.split('.').next().unwrap_or("");
            let before = tools[..i].iter().any(|x| x.name == tool) || tool == t.name;
            let mut own = Vec::new();
            let whole = resolve(&tools, at).is_some_and(|n| {
                placeholders(n, &mut own);
                own.is_empty() && (n.get("properties").is_some() || n.get("items").is_some() || n.get("oneOf").is_some())
            });
            if !before || !whole {
                bad.push(format!("{}: Same as {at} (earlier {before}, whole {whole})", t.name));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    assert!(found >= 20, "only {found} shared sub-schemas");
    // the `target` selector of twenty tools is whole in a few and a pointer in the rest
    let (mut whole, mut pointer) = (0, 0);
    for t in &tools {
        let Some(n) = t.input_schema["properties"].get("target") else { continue };
        if n.get("oneOf").is_some() {
            whole += 1;
        } else if n["description"].as_str().is_some_and(|d| d.starts_with("Same as ")) {
            pointer += 1;
        }
    }
    assert!(whole <= 3 && pointer >= 15, "target: {whole} whole, {pointer} pointers");
}

#[test]
fn a_group_loaded_later_only_appends_and_the_core_prefix_stays() {
    let _on = toolset::generator_tools_scope(true);
    let core = chat_schemas(Mode::Propose, true, &BTreeSet::new());
    let more: BTreeSet<String> = ["modify".to_string(), "delivery".to_string()].into();
    let with = chat_schemas(Mode::Propose, true, &more);
    assert!(with.len() > core.len());
    for (a, b) in core.iter().zip(&with) {
        assert_eq!((&a.name, a.input_schema.to_string()), (&b.name, b.input_schema.to_string()));
    }
}

/// Whatever the order of loading, a request repeats the one before it and adds at the end: the
/// provider reads the old list from its cache. A cache point is looked for at most 20 blocks back.
#[test]
fn what_is_loaded_later_is_appended_whatever_its_place_in_the_file() {
    let _on = toolset::generator_tools_scope(true);
    let (mut order, mut loaded) = (Vec::new(), BTreeSet::new());
    let mut before = toolset::chat_schemas_in(Mode::Propose, true, &order);
    for name in ["mep", "edit_mass", "modify", "outlines", "data"] {
        loaded.insert(name.to_string());
        toolset::load_order(&mut order, &loaded);
        let now = toolset::chat_schemas_in(Mode::Propose, true, &order);
        assert!(now.len() > before.len(), "{name} adds nothing");
        for (a, b) in before.iter().zip(&now) {
            assert_eq!((&a.name, &a.description, a.input_schema.to_string()), (&b.name, &b.description, b.input_schema.to_string()), "{name}");
        }
        let names: BTreeSet<&str> = now.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names.len(), now.len(), "{name}: a tool is sent twice");
        before = now;
    }
    let long: Vec<_> = toolset::groups().iter().filter(|g| g.tools.len() >= 20).map(|g| &g.name).collect();
    assert!(long.is_empty(), "groups longer than the cache look-back: {long:?}");
}

#[test]
fn a_read_question_is_not_offered_what_only_a_build_can_use() {
    let _on = toolset::generator_tools_scope(false);
    let none = BTreeSet::new();
    let load = |m| chat_schemas(m, true, &none).into_iter().find(|t| t.name == "load_tools").unwrap();
    let help = |m| chat_schemas(m, true, &none).into_iter().find(|t| t.name == "help").unwrap();
    let (rl, pl) = (load(Mode::ReadOnly), load(Mode::Propose));
    let listed = |t: &ddc_ai::ToolSchema| t.input_schema["properties"]["groups"]["items"]["enum"].as_array().unwrap().len();
    assert!(listed(&rl) < listed(&pl), "{} vs {} groups", listed(&rl), listed(&pl));
    assert!(rl.description.len() < pl.description.len());
    let (rh, ph) = (help(Mode::ReadOnly), help(Mode::Propose));
    assert!(!rh.description.contains("worked scripts") && ph.description.contains("worked scripts"));
    assert!(rh.description.contains("\"all\""), "the index stays reachable");
}

#[test]
fn an_on_demand_tool_loads_alone_and_never_with_its_whole_group() {
    let _off = toolset::generator_tools_scope(false);
    let od: Vec<_> = toolset::active_groups().into_iter().filter(|g| g.on_demand).collect();
    assert!(!od.is_empty(), "no on-demand group");
    let base = all_groups();
    let all = tokens_est(&chat_schemas(Mode::Propose, true, &base));
    let mut over = Vec::new();
    for g in &od {
        assert!(!all_groups().contains(&g.name));
        let mut loaded = BTreeSet::new();
        let r = toolset::meta_call(toolset::LOAD_TOOLS, Some(&serde_json::json!({"groups": [g.name]})), Mode::Propose, true, &mut loaded);
        assert!(r.is_error && r.text.contains("tool by tool") && loaded.is_empty(), "{}: {}", g.name, r.text);
        assert!(toolset::intent_groups(&format!("{} {}", g.name, g.about)).iter().all(|x| *x != g.name));
        for t in &g.tools {
            assert_eq!(toolset::loads_with(t), Some(t.as_str()));
            let mut loaded = base.clone();
            let r = toolset::meta_call(toolset::LOAD_TOOLS, Some(&serde_json::json!({"tools": [t]})), Mode::Propose, true, &mut loaded);
            assert!(!r.is_error, "{t}: {}", r.text);
            let sent = chat_schemas(Mode::Propose, true, &loaded);
            assert!(sent.iter().any(|x| &x.name == t), "{t} not sent after load_tools");
            let cost = tokens_est(&sent).saturating_sub(all);
            if cost > MAX_ON_DEMAND_ONE {
                over.push(format!("{t}: {cost}"));
            }
            let help = toolset::meta_call(toolset::HELP, Some(&serde_json::json!({"topic": g.name})), Mode::Propose, true, &mut BTreeSet::new());
            assert!(help.text.contains(t.as_str()), "help {} lacks {t}", g.name);
        }
    }
    assert!(over.is_empty(), "on-demand tools over {MAX_ON_DEMAND_ONE}: {over:?}");
    let load = chat_schemas(Mode::Propose, true, &BTreeSet::new()).into_iter().find(|t| t.name == "load_tools").unwrap();
    for g in &od {
        assert!(load.description.contains(&g.name), "load_tools does not name {}", g.name);
    }
}
