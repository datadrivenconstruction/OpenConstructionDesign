// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's `match_properties` and `edit_groups`: a draft leaves the model alone, Apply
//! is one undo step, and the model ends as after the Modify tab's commands (Match properties,
//! Ungroup, Edit group with Add and Finish) or the model call behind a dialog on a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::ai::UiSession;
use ddc_app::editor::{Editor, Sel};
use ddc_app::shell::EditorApp;
use ddc_model::WallSpec;
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

fn ask(ed: &mut Editor, name: &str, args: J) -> (UiSession, String, bool) {
    let before = live_hash(&ed.model);
    let (s, provider) = run(ed, vec![tool(name, args)]);
    let (text, is_error) = tool_results(&provider).remove(0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft leaves the model alone");
    (s, text, is_error)
}

fn apply(ed: &mut Editor, name: &str, args: J) -> J {
    let (mut s, text, is_error) = ask(ed, name, args);
    assert!(!is_error, "{name}: {text}");
    apply_and_check(&mut s, ed);
    parsed(&text)
}

fn refused(ed: &mut Editor, name: &str, args: J) -> String {
    let (_s, text, is_error) = ask(ed, name, args);
    assert!(is_error, "{name} should be refused: {text}");
    text
}

fn same(a: &Editor, b: &Editor, what: &str) {
    assert_same(&dump_except(&a.model, NOT_MODEL), &dump_except(&b.model, NOT_MODEL), what);
}

/// `walls()` and a third wall 4.5 m high along y = 6; the ids of the three walls.
fn three() -> (Editor, [i64; 3]) {
    let mut ed = walls();
    let spec = WallSpec {
        a: (0.0, 6.0),
        b: (10.0, 6.0),
        level: ed.level,
        base_offset: 0.0,
        height: 4.5,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    ed.model.add_walls(&[spec]).unwrap();
    ed.reload().unwrap();
    let mut st = ed.model.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    drop(st);
    (ed, [ids[0], ids[1], ids[2]])
}

fn app(ed: Editor) -> EditorApp {
    EditorApp::new(ed, None, "test".into())
}

fn walls_ref(ids: &[i64]) -> J {
    json!({"refs": ids.iter().map(|i| format!("wall:{i}")).collect::<Vec<_>>()})
}

#[test]
fn match_from_the_assistant_is_the_match_properties_command() {
    let (mut ed, w) = three();
    apply(&mut ed, "match_properties", json!({"title": "Match", "sample": format!("wall:{}", w[2]), "target": walls_ref(&w[..2])}));
    let h: f64 = ed.model.sql().query_row("SELECT height FROM wall WHERE id=?1", [w[0]], |r| r.get(0)).unwrap();
    assert!((h - 4.5).abs() < 1e-9, "the sample's height: {h}");

    // the command: the sample first, then the targets, in one selection
    let (twin, w) = three();
    let mut a = app(twin);
    a.ed.selection = vec![Sel::Wall(w[2]), Sel::Wall(w[0]), Sel::Wall(w[1])];
    assert!(a.run("mod.match"));
    same(&ed, &a.ed, "match properties");

    let t = refused(&mut ed, "match_properties", json!({"title": "x", "sample": format!("wall:{}", w[0]), "target": walls_ref(&w[..1])}));
    assert!(t.contains("besides the sample"), "{t}");
}

/// The group's instances, oldest first, and the members of the newest.
fn insts(ed: &Editor) -> (Vec<i64>, Vec<(String, i64)>) {
    let g = ed.model.groups().unwrap()[0].id;
    let ids: Vec<i64> = ed.model.group_instances(g).unwrap().into_iter().map(|i| i.id).collect();
    let last = ed.model.group_members(*ids.last().unwrap()).unwrap();
    (ids, last)
}

#[test]
fn groups_from_the_assistant_are_the_group_commands_groups() {
    let (mut ed, w) = three();
    let level = ed.level;
    let c = apply(&mut ed, "edit_groups", json!({"title": "Group", "mode": "create", "target": walls_ref(&w[..2]), "name": "Pair"}));
    assert_eq!(c["group"]["name"], "Pair", "{c}");
    let p = apply(&mut ed, "edit_groups", json!({"title": "Copy", "mode": "place", "group": "Pair", "at": [20.0, 0.0]}));
    assert_eq!(p["group"]["instances"].as_array().map(Vec::len), Some(2), "{p}");
    assert!(p["created"].as_array().is_some_and(|l| l.len() == 2), "the placed copies: {p}");
    let (_, members) = insts(&ed);
    let member = format!("{}:{}", members[0].0, members[0].1);
    let grow = json!({"title": "Grow", "mode": "edit", "member": member.clone(), "add": walls_ref(&w[2..])});
    apply(&mut ed, "edit_groups", grow);
    // the edited instance became the definition: its members stay
    let one = json!({"refs": [member]});
    apply(&mut ed, "edit_groups", json!({"title": "Free", "mode": "ungroup", "target": one}));
    let t = refused(&mut ed, "edit_groups", json!({"title": "x", "mode": "place", "group": "Trio", "at": [0.0, 0.0]}));
    assert!(t.contains("groups: Pair"), "{t}");
    refused(&mut ed, "edit_groups", json!({"title": "x", "mode": "delete", "group": "Pair"}));

    // the twin: the name and place dialogs end in these model calls; edit and ungroup are the commands
    let (mut twin, w) = three();
    let g = twin.model.group_create("Pair", &[("wall", w[0]), ("wall", w[1])]).unwrap().0;
    twin.model.group_place(g, level, 20.0, 0.0).unwrap();
    twin.reload().unwrap();
    let mut a = app(twin);
    let (_, members) = insts(&a.ed);
    a.ed.selection = vec![Sel::Wall(members[0].1)];
    assert!(a.run("mod.group_edit"));
    a.ed.selection = vec![Sel::Wall(w[2])];
    assert!(a.run("mod.group_add"));
    assert!(a.run("mod.group_finish"));
    a.ed.selection = vec![Sel::Wall(members[0].1)];
    assert!(a.run("mod.ungroup"));
    same(&ed, &a.ed, "groups");
}
