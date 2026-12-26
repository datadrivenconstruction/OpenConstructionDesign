// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! No picture the editor adds on its own (self-check, family views, sheet picture) leaves without
//! the person's yes to pictures of the model; in the chat and for a connected agent.

use crate::e2e_ai_common::*;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::mcp::McpCall;
use ddc_ai::{Mode, Part, ToolOutcome};
use ddc_app::ai::{UiEvent, UiSession};
use ddc_app::editor::Editor;
use serde_json::{json, Value as J};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn shelf() -> J {
    json!({"title": "Shelf", "family": {"name": "ConsentShelf", "category": "equipment", "host": "wall", "unit": "mm",
        "params": [{"name": "W", "type": "length", "default": 800}],
        "forms": [{"name": "Board", "extrude": {"rect": [0, "0mm", "W", "300mm"]}, "z": [1000, 1030]}],
        "sizes": {"params": ["W"], "rows": {"Small": [600], "Large": [1200]}}}})
}

fn pictures(p: &ScriptedProvider) -> usize {
    let of = |x: &Part| match x {
        Part::Image(_) => 1,
        Part::ToolResult { images, .. } => images.len(),
        _ => 0,
    };
    p.requests()
        .iter()
        .flat_map(|r| &r.messages)
        .flat_map(|m| &m.parts)
        .map(of)
        .sum()
}

/// One turn that calls `name`; the pictures the provider got, and why the self-check drew none.
fn chat(ed: &mut Editor, name: &str, args: J, allowed: bool) -> (usize, Vec<String>) {
    let ok = || vec![Script::Text("done".to_string())];
    let p = ScriptedProvider::new(vec![vec![tool(name, args)], ok(), ok(), ok()]);
    let mut c = cfg(p.clone());
    c.profile.images = true;
    // a headless session has the self-check off unless asked for
    c.limits.self_checks = 1;
    c.limits.self_checks_build = 1;
    c.allow_snapshots.store(allowed, Ordering::Relaxed);
    let mut s = start(ed, c);
    turn(&mut s, ed, "go", Mode::Propose);
    let why = s
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            UiEvent::Tool { name, err, .. } if name == ddc_ai::self_check::TOOL => {
                err.map(|e| format!("{e:?}"))
            }
            _ => None,
        })
        .collect();
    (pictures(&p), why)
}

fn agent(s: &mut UiSession, ed: &mut Editor, name: &str, args: J) -> ToolOutcome {
    let (tx, rx) = mpsc::channel();
    s.mcp(ed, McpCall::new("agent", name, args, tx));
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

#[test]
fn snap_consent_stops_the_self_check_and_the_family_views() {
    let (with, _) = chat(&mut walls(), "define_family", shelf(), true);
    assert!(
        with >= 2,
        "with a yes the family views and the self-check pictures go: {with}"
    );
    let (without, why) = chat(&mut walls(), "define_family", shelf(), false);
    assert_eq!(without, 0, "no picture without a yes");
    assert_eq!(
        why.len(),
        1,
        "the person is told the check had no pictures: {why:?}"
    );
}

#[test]
fn snap_consent_stops_the_sheet_picture() {
    let set = json!({"title": "Drawings", "language": "en"});
    let drawn = || {
        let mut ed = Editor::new_in_memory().unwrap();
        ddc_io::sheets::dset_fixture::build_into(&mut ed.model, 2).unwrap();
        ed.reload().unwrap();
        ed
    };
    let (with, _) = chat(&mut drawn(), "create_drawing_set", set.clone(), true);
    assert!(with >= 1, "with a yes the sheet is shown");
    let (without, _) = chat(&mut drawn(), "create_drawing_set", set, false);
    assert_eq!(without, 0, "no picture without a yes");
}

#[test]
fn snap_consent_of_the_chat_is_not_a_connected_agents() {
    let mut ed = walls();
    // a chat is open with its own yes, on a provider of this machine
    let c = cfg(ScriptedProvider::new(vec![]));
    c.allow_snapshots.store(true, Ordering::Relaxed);
    let mut s = start(&mut ed, c);
    let asks = || {
        [
            ("define_family", shelf()),
            ("render_3d", json!({})),
            (
                "view_snapshot",
                json!({"pose": {"top": true}, "max_px": 256}),
            ),
        ]
    };
    for (name, args) in asks() {
        let o = agent(&mut s, &mut ed, name, args);
        assert!(
            o.images.is_empty(),
            "{name}: no saved yes, no picture: {}",
            o.text
        );
    }
    ed.model.set_ai_policy("egress.snapshots", "1").unwrap();
    for (name, args) in asks() {
        let o = agent(&mut s, &mut ed, name, args);
        assert!(!o.images.is_empty(), "{name}: {}", o.text);
    }
}

/// What the card says of the box in the chat: screenshots need it, asked-for renders do not.
#[test]
fn snap_consent_of_the_chat_holds_screenshots_not_asked_renders() {
    let shot = || json!({"pose": {"top": true}, "max_px": 256});
    let mut drawn = Editor::new_in_memory().unwrap();
    ddc_io::sheets::dset_fixture::build_into(&mut drawn.model, 2).unwrap();
    drawn.reload().unwrap();
    let set = json!({"title": "Drawings", "language": "en"});
    let (mut s, _) = run(&mut drawn, vec![tool("create_drawing_set", set)]);
    apply_and_check(&mut s, &mut drawn);
    drop(s);
    let sheet = drawn.model.sheets().unwrap()[0].0;
    for allowed in [false, true] {
        let (n, _) = chat(&mut walls(), "view_snapshot", shot(), allowed);
        assert_eq!(n > 0, allowed, "view_snapshot with the box {allowed}: {n}");
        for name in ["render_plan", "render_3d"] {
            let (n, _) = chat(&mut walls(), name, json!({}), allowed);
            assert!(n > 0, "{name} with the box {allowed}: {n}");
        }
        let (n, _) = chat(&mut drawn, "render_sheet", json!({"sheet": sheet}), allowed);
        assert!(n > 0, "render_sheet with the box {allowed}: {n}");
    }
}
