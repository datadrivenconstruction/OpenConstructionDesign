// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A building step is looked at without a window: the next model request carries what the step
//! built (box, counts, findings) and, for a model without images, why there is no picture.

use crate::e2e_ai_common::*;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::mcp::McpCall;
use ddc_ai::{Mode, Part};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn the_turn_after_a_build_step_carries_its_look() {
    let mut ed = walls();
    let args = json!({"title": "Two walls", "cat": "wall",
        "items": [{"a": [50, 50], "b": [56, 50]}, {"a": [56, 50], "b": [56, 54]}]});
    let (_s, p) = run(&mut ed, vec![tool("create_elements", args)]);
    let results = tool_results(&p);
    let (text, is_error) = results.first().expect("the step's result went back to the model");
    assert!(!is_error, "{text}");
    let v = parsed(text);
    let seen = &v["seen"];
    assert_eq!(seen["added"]["wall"], 2, "{text}");
    let size = &seen["box_m"]["size"];
    assert!((size[0].as_f64().unwrap() - 6.0).abs() < 0.5 && (size[1].as_f64().unwrap() - 4.0).abs() < 0.5, "{size}");
    assert!(seen["findings_by_rule"].is_object(), "{text}");
    assert!(seen["picture"].as_str().is_some_and(|w| w.starts_with("none: ")), "{text}");
}

/// A wall drawn with images on: the pictures that left and what the look says about them, once
/// for the chat's provider and once for an external agent.
fn pictures(consent: bool) -> [(usize, String); 2] {
    let args = json!({"title": "Wall", "cat": "wall", "items": [{"a": [50, 50], "b": [56, 50]}]});
    let said = |v: &serde_json::Value| v["seen"]["picture"].as_str().unwrap_or_default().to_string();

    let mut ed = walls();
    let p = ScriptedProvider::new(script(vec![tool("create_elements", args.clone())]));
    let mut c = cfg(p.clone());
    c.profile.images = true;
    c.allow_snapshots.store(consent, Ordering::Relaxed);
    let mut s = start(&mut ed, c);
    turn(&mut s, &mut ed, "go", Mode::Propose);
    let requests = p.requests();
    let sent = requests.iter().flat_map(|r| r.messages.iter()).flat_map(|m| m.parts.iter());
    let chat = sent
        .filter_map(|x| match x {
            Part::ToolResult { content, images, .. } => Some((images.len(), said(&parsed(content)))),
            _ => None,
        })
        .next()
        .expect("the step's result went back to the model");
    drop(s);

    let mut ed = walls();
    // an agent goes by the project's saved answer, never by the chat's switch
    ed.model.set_ai_policy("egress.snapshots", if consent { "1" } else { "0" }).unwrap();
    let c = cfg(ScriptedProvider::new(script(vec![])));
    c.allow_snapshots.store(!consent, Ordering::Relaxed);
    let mut s = start(&mut ed, c);
    let (tx, rx) = mpsc::channel();
    s.mcp(&ed, McpCall::new("agent", "create_elements", args, tx));
    let until = Instant::now() + WAIT;
    let out = loop {
        s.pump_core(&mut ed);
        if let Ok(o) = rx.try_recv() {
            break o;
        }
        assert!(Instant::now() < until, "no answer from the worker");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(!out.is_error, "{}", out.text);
    let result = parsed(&out.text)["result"].as_str().expect("the tool's own reply").to_string();
    [chat, (out.images.len(), said(&parsed(&result)))]
}

#[test]
fn no_picture_leaves_without_the_persons_consent() {
    for (n, said) in pictures(false) {
        assert_eq!(n, 0, "{said}");
        // the reason is the consent, not a missing graphics adapter: the gate came first
        assert!(said.starts_with("none: ") && said.contains("egress.snapshots"), "{said}");
    }
}

#[test]
fn with_consent_a_build_step_sends_one_picture() {
    for (n, said) in pictures(true) {
        if said.starts_with("none: no offscreen render") {
            assert_eq!(n, 0, "{said}");
            eprintln!("no graphics adapter: {said}");
        } else {
            assert!(said.starts_with("attached: "), "{said}");
            assert_eq!(n, 1, "{said}");
        }
    }
}

/// Two building steps of one answer: each says what it built, only the last one is looked at.
#[test]
fn one_look_per_batch() {
    let wall = |y: f64| json!({"title": "Wall", "cat": "wall", "items": [{"a": [50, y], "b": [56, y]}]});
    let mut ed = walls();
    let batch = vec![tool("create_elements", wall(50.0)), tool("create_elements", wall(60.0))];
    let p = ScriptedProvider::new(vec![batch, vec![Script::Text("done".into())]]);
    let mut c = cfg(p.clone());
    c.profile.images = true;
    c.allow_snapshots.store(true, Ordering::Relaxed);
    let mut s = start(&mut ed, c);
    turn(&mut s, &mut ed, "go", Mode::Propose);
    let results = tool_results(&p);
    let said: Vec<String> = results.iter().take(2).map(|r| parsed(&r.0)["seen"]["picture"].as_str().unwrap_or_default().to_string()).collect();
    assert!(said[0].contains("one picture per batch"), "{said:?}");
    assert!(!said[1].contains("one picture per batch"), "{said:?}");
}

/// An agent's pictures follow the answer for that agent, not the chat's.
#[test]
fn an_agent_without_its_own_consent_gets_no_picture() {
    let args = json!({"title": "Wall", "cat": "wall", "items": [{"a": [50, 50], "b": [56, 50]}]});
    let mut ed = walls();
    ed.model.set_ai_policy("egress.snapshots", "1").unwrap();
    let c = cfg(ScriptedProvider::new(script(vec![])));
    c.allow_snapshots.store(true, Ordering::Relaxed);
    let mut s = start(&mut ed, c);
    s.set_agent_pictures(Default::default());
    let (tx, rx) = mpsc::channel();
    s.mcp(&ed, McpCall::new("agent", "create_elements", args, tx));
    let until = Instant::now() + WAIT;
    let out = loop {
        s.pump_core(&mut ed);
        if let Ok(o) = rx.try_recv() {
            break o;
        }
        assert!(Instant::now() < until, "no answer from the worker");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(!out.is_error, "{}", out.text);
    assert!(out.images.is_empty() && out.text.contains("egress.snapshots"), "{}", out.text);
}
