// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An edit limited to a selection: the tool layer refuses the rest, whatever the model calls.

use crate::ai::session::{SessionCfg, UiSession, CONFIRM_TTL};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Part;
use ddc_model::{ElKey, LayerSpec, OpeningSpec, WallSpec};
use serde_json::{json, Value as J};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

/// Two walls apart from each other, a door in each: (editor, walls, doors).
fn house() -> (Editor, [i64; 2], [i64; 2]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let m = &mut ed.model;
    let lv = m.add_level("L0", 0.0).unwrap();
    let ty = m.add_wall_type("W", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let mut walls = [0; 2];
    let mut doors = [0; 2];
    for i in 0..2 {
        let y = i as f64 * 8.0;
        let w = WallSpec { a: (0.0, y), b: (6.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
        walls[i] = m.add_wall(&w).unwrap();
        doors[i] = m.add_opening(walls[i], &OpeningSpec { along: 1.5, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
    }
    ed.reload().unwrap();
    (ed, walls, doors)
}

/// One call by the scripted model under `scope`: (plan items, the tool's answer is an error, text).
fn run(ed: &mut Editor, scope: Option<Vec<ElKey>>, name: &str, args: J) -> (usize, bool, String) {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool { name: name.into(), args }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = SessionCfg {
        provider: p.clone(),
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "edit-scope".into(),
        allow_snapshots: Default::default(),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    s.set_scope(scope);
    s.send_turn(ed, "open into the corridor".into(), view, ddc_ai::Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, WAIT));
    let items = s.plan().map_or(0, |p| p.items.len());
    s.end();
    let answer = p
        .requests()
        .iter()
        .flat_map(|r| &r.messages)
        .flat_map(|m| &m.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, is_error, .. } => Some((*is_error, content.clone())),
            _ => None,
        })
        .last()
        .expect("the tool answered");
    (items, answer.0, answer.1)
}

fn widen(wall: i64) -> J {
    json!({"title": "Higher", "target": {"refs": [format!("wall:{wall}")]}, "set": {"height": 3.4}})
}

fn window(wall: i64) -> J {
    json!({"title": "Window", "cat": "window", "items": [{"wall": format!("wall:{wall}"), "along": 4.0, "width": 1.0, "height": 1.2, "sill": 0.9}]})
}

#[test]
fn the_selected_element_and_what_it_hosts_may_change() {
    let (mut ed, walls, _) = house();
    let scope = Some(vec![("wall".to_string(), walls[0])]);
    for (name, args) in [("update_elements", widen(walls[0])), ("create_elements", window(walls[0]))] {
        let (items, error, text) = run(&mut ed, scope.clone(), name, args);
        assert!(!error && items == 1, "{name}: {text}");
    }
}

#[test]
fn a_change_to_anything_else_is_refused_and_leaves_no_item() {
    let (mut ed, walls, doors) = house();
    let scope = Some(vec![("wall".to_string(), walls[0])]);
    let other_door = json!({"title": "Delete", "target": {"refs": [format!("door:{}", doors[1])]}});
    let by_filter = json!({"title": "All", "target": {"filter": "wall"}, "set": {"height": 3.4}});
    let loose = json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 20], "b": [5, 20]}]});
    for (name, args) in [
        ("update_elements", widen(walls[1])),
        ("update_elements", by_filter),
        ("delete_elements", other_door),
        ("create_elements", window(walls[1])),
        ("create_elements", loose),
    ] {
        let (items, error, text) = run(&mut ed, scope.clone(), name, args.clone());
        assert!(error && items == 0 && text.contains("limited to"), "{name} {args}: {items} {text}");
    }
}

#[test]
fn without_a_limit_the_same_call_drafts() {
    let (mut ed, walls, _) = house();
    let (items, error, text) = run(&mut ed, None, "update_elements", widen(walls[1]));
    assert!(!error && items == 1, "{text}");
}
