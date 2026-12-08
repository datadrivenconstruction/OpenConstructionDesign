// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The panel and update_elements reach the same model for the rows the assistant already sets:
//! a wall's top, sweeps and end joins (the bar's element-set steps), an instance parameter of a
//! component, and a wall's height, offset, lean, scale and type (the Properties rows), edges
//! included. Each panel change is one undo step; the AI item is one undo step at Apply.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::click_edit as ce;
use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::geom_props::{self, Row};
use ddc_model::{CompSpec, LayerSpec, OpeningSpec, PVal, ParamSpec, ParamType};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::{json, Map, Value as J};

/// update_elements on one element, applied: the tool takes it and Apply is one undo step.
fn ai_set(ed: &mut Editor, cat: &str, id: i64, set: Map<String, J>) {
    let (mut s, provider) = run(
        ed,
        vec![tool(
            "update_elements",
            json!({"title": "Panel values", "target": {"refs": [format!("{cat}:{id}")]}, "set": set.clone()}),
        )],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{cat}:{id} {set:?}: {}", results[0].0);
    apply_and_check(&mut s, ed);
}

/// update_elements the assistant refuses: the tool errors or the draft cannot be applied.
fn ai_refused(ed: &mut Editor, cat: &str, id: i64, set: Map<String, J>) -> bool {
    let (s, provider) = run(
        ed,
        vec![tool(
            "update_elements",
            json!({"title": "Panel values", "target": {"refs": [format!("{cat}:{id}")]}, "set": set}),
        )],
    );
    tool_results(&provider).iter().any(|r| r.1) || !s.can_apply()
}

fn one(name: &str, v: J) -> Map<String, J> {
    let mut m = Map::new();
    m.insert(name.to_string(), v);
    m
}

fn stored(ed: &Editor, table: &str) -> Vec<String> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .find(|t| t.0 == table)
        .map(|t| t.1)
        .unwrap_or_default()
}

// EM35: a wall's top, sweeps and joins

const WALL_NAMES: [&str; 5] = ["top", "top_offset", "join_a", "join_b", "sweeps"];

fn own(ed: &Editor, id: i64, name: &str) -> Option<String> {
    api::own_value(&ed.model, "wall", id, name).and_then(|r| r.value)
}

fn wall_state(ed: &Editor, id: i64) -> Vec<Option<String>> {
    WALL_NAMES.iter().map(|n| own(ed, id, n)).collect()
}

/// Two like walls and a level above: the bar edits the first, the assistant the second.
fn wall_pair() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let a = add_wall(&mut ed, level, (0.0, 0.0), (8.0, 0.0));
    let b = add_wall(&mut ed, level, (0.0, 4.0), (8.0, 4.0));
    add_level(&mut ed, "Level 2", 3.2);
    (ed, a, b)
}

/// Each step on wall a as the bar writes it (one undo step) and on wall b as the assistant
/// does (one Apply): the walls end alike after every step.
fn same_by_bar_and_ai(steps: &[(&str, &str)]) {
    let (mut ed, a, b) = wall_pair();
    for (name, value) in steps {
        let before = wall_state(&ed, a);
        let items = [("wall", a)];
        let n = ed.undo_len();
        let st = ce::set_steps(&ed.model, &items, name, value);
        ce::run(&mut ed, st).unwrap_or_else(|e| panic!("{name} {value}: {e}"));
        assert_eq!(ed.undo_len(), n + 1, "{name} {value}: one undo step");
        assert_ne!(wall_state(&ed, a), before, "{name} {value}: the bar changed nothing");

        ai_set(&mut ed, "wall", b, one(name, json!(value)));
        assert_eq!(wall_state(&ed, b), wall_state(&ed, a), "{name} {value}: the assistant's wall is the bar's wall");
    }
}

#[test]
fn a_wall_top_attached_by_the_bar_and_by_the_ai_is_the_same() {
    same_by_bar_and_ai(&[("top", "level Level 2"), ("top", "none"), ("top", "auto")]);
}

#[test]
fn a_wall_sweep_set_by_the_bar_and_by_the_ai_is_the_same() {
    same_by_bar_and_ai(&[
        ("sweeps", r#"[["sweep","base_100x20","left",0]]"#),
        ("sweeps", r#"[["sweep","base_100x20","left",0.5]]"#),
        ("sweeps", "[]"),
    ]);
}

#[test]
fn a_wall_end_join_set_by_the_bar_and_by_the_ai_is_the_same() {
    same_by_bar_and_ai(&[("join_a", "none"), ("join_b", "miter"), ("join_b", "none")]);
}

// EM39: an instance parameter value of a component

fn text_param(ed: &mut Editor, name: &str) -> ddc_model::ParamDef {
    ed.model
        .add_param(&ParamSpec {
            name: name.into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["comp".into()],
        })
        .unwrap();
    ed.model.param_by_name(name).unwrap().unwrap()
}

#[test]
fn a_component_instance_parameter_set_by_the_row_and_by_the_ai_is_the_same() {
    let mut ed = Editor::new_in_memory().unwrap();
    let fam = ed.model.load_library_family("Table").unwrap();
    let ct = ed.model.comp_types(fam).unwrap()[0].0;
    let level = ed.level;
    let a = ed.model.add_component(&CompSpec::at(level, ct, 1.0, 1.0)).unwrap();
    let b = ed.model.add_component(&CompSpec::at(level, ct, 3.0, 1.0)).unwrap();
    let d = text_param(&mut ed, "Fire rating");
    ed.reload().unwrap();
    let read = |ed: &Editor, id: i64| ed.model.param_value_of(&d, "comp", id).unwrap();
    assert_eq!(read(&ed, a), None);

    for text in ["EI60", "EI90"] {
        let n = ed.undo_len();
        let ops = journal_len(&ed.model);
        let st = ce::set_steps(&ed.model, &[("comp", a)], "Fire rating", text);
        ce::run(&mut ed, st).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!((ed.undo_len(), journal_len(&ed.model)), (n + 1, ops + 1), "{text}: one undo step");
        assert_eq!(read(&ed, a), Some(PVal::Text(text.into())));

        ai_set(&mut ed, "comp", b, one("Fire rating", json!(text)));
        assert_eq!(read(&ed, b), read(&ed, a), "{text}: the assistant stores what the row stores");
    }
}

// EM40: a wall's height, offset, lean, scale and type

fn wall_fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let layer = [LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    ed.model.add_wall_type("Alt", &layer).unwrap();
    let w = add_wall(&mut ed, level, (0.0, 0.0), (8.0, 0.0));
    let door = OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    ed.model.add_opening(w, &door).unwrap();
    ed.reload().unwrap();
    (ed, w)
}

fn wall_row(key: &str) -> Row {
    geom_props::rows().into_iter().find(|r| r.kind == "wall" && r.key == key).unwrap()
}

fn walls_stored(ed: &Editor) -> (Vec<String>, Vec<String>) {
    (stored(ed, "wall"), stored(ed, "opening"))
}

#[test]
fn a_wall_edited_by_the_rows_and_by_the_ai_is_the_same() {
    let (mut a, w) = wall_fixture();
    let alt: i64 = a.model.sql().query_row("SELECT id FROM wall_type WHERE name='Alt'", [], |r| r.get(0)).unwrap();
    // row key, field name, the row's value, the value the assistant sends
    let cases: [(&str, &str, f64, J); 5] = [
        ("geom.height", "height", 2.5, json!(2.5)),
        ("geom.base_offset", "offset", 0.2, json!(0.2)),
        ("geom.wall_lean", "lean", 5f64.to_radians(), json!(5)),
        ("geom.wall_top_scale", "top_scale", 120.0, json!(1.2)),
        ("geom.type", "type", alt as f64, json!("Alt")),
    ];
    let rows: std::collections::BTreeSet<&str> =
        geom_props::rows().iter().filter(|r| r.kind == "wall").map(|r| r.key).collect();
    let have: std::collections::BTreeSet<&str> = cases.iter().map(|c| c.0).collect();
    assert_eq!(have, rows, "every wall row is compared");

    for (key, _, x, _) in &cases {
        let ops = journal_len(&a.model);
        geom_props::commit(&mut a, &wall_row(key), w, *x);
        assert_eq!(journal_len(&a.model), ops + 1, "{key}: one undo step: {:?}", a.status);
    }

    let (mut b, twin) = wall_fixture();
    assert_eq!(w, twin);
    let set: Map<String, J> = cases.iter().map(|c| (c.1.to_string(), c.3.clone())).collect();
    ai_set(&mut b, "wall", twin, set);
    assert_eq!(walls_stored(&b), walls_stored(&a), "the assistant stores what the rows store");
}

#[test]
fn a_height_the_door_no_longer_fits_is_refused_by_the_row_and_by_the_ai() {
    let (mut a, w) = wall_fixture();
    let (mut b, _) = wall_fixture();
    let start = walls_stored(&a);

    let ops = journal_len(&a.model);
    geom_props::commit(&mut a, &wall_row("geom.height"), w, 1.5);
    assert_eq!(journal_len(&a.model), ops, "the row wrote a wall lower than its door: {:?}", a.status);
    assert_eq!(walls_stored(&a), start, "the refused row left the wall as it was");

    assert!(ai_refused(&mut b, "wall", w, one("height", json!(1.5))), "the assistant took a wall lower than its door");
    assert_eq!(walls_stored(&b), start);
}

#[test]
fn a_zero_or_negative_wall_height_is_refused_by_the_row_and_by_the_ai() {
    let (mut a, w) = wall_fixture();
    let (mut b, _) = wall_fixture();
    let start = walls_stored(&a);
    let r = wall_row("geom.height");
    for v in [0.0, -1.0] {
        let why = geom_props::refusal(&a.model, &r, &[w], v, a.tool.units);
        assert!(why.is_some(), "height {v}: the row takes it");
        assert_eq!(geom_props::commit_many(&mut a, &r, &[w], v), 0, "height {v}");
        assert!(ai_refused(&mut b, "wall", w, one("height", json!(v))), "height {v}: the assistant takes it");
    }
    assert_eq!(walls_stored(&a), start);
    assert_eq!(walls_stored(&b), start);
}
