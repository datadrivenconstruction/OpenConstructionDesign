// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An edit limited to a selection: the tool layer refuses the rest, whatever the model calls.

use crate::ai::session::{SessionCfg, UiSession, CONFIRM_TTL};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Part;
use ddc_model::{ConstraintKind, ConstraintSpec, ElKey, LayerSpec, OpeningSpec, TagHost, WallSpec};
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

fn cfg(provider: Arc<ScriptedProvider>) -> SessionCfg {
    SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: format!("edit-scope-{:?}", std::thread::current().id()),
        allow_snapshots: Default::default(),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    }
}

/// One call by the scripted model under `scope`: (plan items, the tool's answer is an error, text).
fn run(ed: &mut Editor, scope: Option<Vec<ElKey>>, name: &str, args: J) -> (usize, bool, String) {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool { name: name.into(), args }],
        vec![Script::Text("done".into())],
    ]);
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg(p.clone()), view.clone()).unwrap();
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
fn a_door_hand_request_goes_through_under_a_limit() {
    let (mut ed, walls, doors) = house();
    let door = |i: usize| format!("door:{}", doors[i]);
    let flip = json!({"title": "Hinge", "target": {"refs": [door(0)]}, "hinge": "end"});
    let (items, error, text) = run(&mut ed, Some(vec![("opening".to_string(), doors[0])]), "flip_openings", flip);
    assert!(!error && items == 1, "{text}");

    let new = json!({"title": "Door", "cat": "door", "items": [{"wall": format!("wall:{}", walls[0]), "along": 4.0, "width": 0.9, "height": 2.1, "sill": 0.0, "hinge": "end"}]});
    let (items, error, text) = run(&mut ed, Some(vec![("wall".to_string(), walls[0])]), "create_elements", new);
    assert!(!error && items >= 1, "{text}");

    let both = json!({"title": "Hinges", "each": [{"ref": door(0), "hinge": "end"}, {"ref": door(1), "hinge": "end"}]});
    let (items, error, text) = run(&mut ed, Some(vec![("opening".to_string(), doors[0])]), "flip_openings", both);
    assert!(error && items == 0 && text.contains("limited to"), "{items} {text}");
}

/// Tags and wall rules of the selected element go with it.
#[test]
fn a_tagged_element_may_be_deleted_under_its_limit() {
    let (mut ed, walls, doors) = house();
    let lv = ed.model.sql().query_row("SELECT level FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
    ed.model.tag_element(lv, TagHost::Opening(doors[0]), false).unwrap();
    ed.model.tag_element(lv, TagHost::Wall(walls[0]), false).unwrap();
    let rule = ConstraintSpec { kind: ConstraintKind::Parallel, walls: walls.to_vec(), value: None };
    ed.model.add_constraint(&rule).unwrap();
    ed.reload().unwrap();
    for (table, id, name) in [("opening", doors[0], "door"), ("wall", walls[0], "wall")] {
        let del = json!({"title": "Delete", "target": {"refs": [format!("{name}:{id}")]}});
        let (items, error, text) = run(&mut ed, Some(vec![(table.to_string(), id)]), "delete_elements", del);
        assert!(!error && items == 1, "{name}: {text}");
    }
}

#[test]
fn a_follow_up_keeps_what_the_geometry_call_made() {
    let wall = ("wall".to_string(), 1);
    let made = ("solid".to_string(), 2);
    let sent = Some(vec![wall.clone()]);
    let (mut scope, mut base) = (None, None);
    super::edit_scope::relimit(&mut scope, &mut base, sent.clone());
    scope.as_mut().unwrap().push(made.clone());
    super::edit_scope::relimit(&mut scope, &mut base, sent.clone());
    assert_eq!(scope, Some(vec![wall, made]));
    super::edit_scope::relimit(&mut scope, &mut base, None);
    assert_eq!(scope, None);
    super::edit_scope::relimit(&mut scope, &mut base, sent.clone());
    assert_eq!(scope, sent);
}

fn form(w: f64) -> J {
    json!({"kind": "extrude",
           "profile": {"shape": "rect", "w": {"v": w, "unit": "m"}, "h": {"v": 1.0, "unit": "m"}},
           "frame": {"origin": {"x": 0, "y": 20, "z": 0, "unit": "m"}, "x": {"x": 1, "y": 0, "z": 0}, "z": {"x": 0, "y": 0, "z": 1}},
           "start": {"v": 0.0, "unit": "m"}, "end": {"v": 2.0, "unit": "m"}})
}

fn geometry(ops: J) -> J {
    json!({"title": "Shape", "level": {"by": "name", "cat": "level", "name": "L0"}, "ops": ops})
}

/// A solid drafted by the same call the model uses, then applied: its key.
fn with_solid(ed: &mut Editor) -> ElKey {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool { name: "create_geometry".into(), args: geometry(json!([{"action": "solid", "form": form(2.0)}])) }],
        vec![Script::Text("done".into())],
    ]);
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg(p), view.clone()).unwrap();
    assert!(s.wait_idle(ed, WAIT));
    s.send_turn(ed, "a block".into(), view, ddc_ai::Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, WAIT));
    s.review(Some(s.plan_rev()));
    assert!(s.wait_idle(ed, WAIT));
    s.apply(ed).unwrap();
    s.end();
    let id = ed.model.sql().query_row("SELECT id FROM solid", [], |r| r.get(0)).unwrap();
    ("solid".to_string(), id)
}

/// "Make it wider": a geometry operation on the selected element drafts.
#[test]
fn a_geometry_operation_on_the_selection_drafts() {
    let (mut ed, ..) = house();
    let solid = with_solid(&mut ed);
    let op = json!([{"action": "reshape", "target": format!("solid:{}", solid.1), "form": form(2.2)}]);
    let (items, error, text) = run(&mut ed, Some(vec![solid]), "create_geometry", geometry(op));
    assert!(!error && items == 1, "{text}");
}

#[test]
fn a_geometry_call_that_writes_elsewhere_or_builds_loose_is_refused_whole() {
    let (mut ed, walls, _) = house();
    let solid = with_solid(&mut ed);
    let reshape = json!({"action": "reshape", "target": format!("solid:{}", solid.1), "form": form(2.2)});
    let loose = json!({"action": "solid", "form": form(1.0)});
    let wall_scope = Some(vec![("wall".to_string(), walls[0])]);
    for (scope, ops) in [(wall_scope, json!([reshape.clone()])), (Some(vec![solid.clone()]), json!([reshape, loose]))] {
        let (items, error, text) = run(&mut ed, scope, "create_geometry", geometry(ops.clone()));
        assert!(error && items == 0 && text.contains("limited to"), "{ops}: {items} {text}");
    }
}

#[test]
fn a_script_is_refused_under_a_limit() {
    let (mut ed, walls, _) = house();
    let scope = Some(vec![("wall".to_string(), walls[0])]);
    let script = json!({"title": "S", "script": "part(\"p\", extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1)), \"concrete\")"});
    let (items, error, text) = run(&mut ed, scope, "run_script", script);
    assert!(error && items == 0, "{text}");
}

#[test]
fn without_a_limit_the_same_call_drafts() {
    let (mut ed, walls, _) = house();
    let (items, error, text) = run(&mut ed, None, "update_elements", widen(walls[1]));
    assert!(!error && items == 1, "{text}");
}
