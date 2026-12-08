// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall's location line: the bar and the assistant's `elem_set` of `location` store the same
//! wall, one undo step each; the body stays where it was and only the axis moves.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::click_edit as ce;
use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_model::TypeScope;
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// One centred wall along +x from the origin.
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let w = add_wall(&mut ed, lv, (0.0, 0.0), (6.0, 0.0));
    (ed, w)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("wall")).map(|t| (t.0, t.1)).collect()
}

fn location(ed: &Editor, w: i64) -> String {
    api::own_value(&ed.model, "wall", w, "location").and_then(|r| r.value).expect("wall.location")
}

/// y of the exterior and interior faces of the wall along +x (left normal is +y).
fn faces(ed: &Editor, w: i64) -> (f64, f64) {
    let (ay, wtype, off): (f64, i64, Option<f64>) =
        ed.model.sql().query_row("SELECT ay, wtype, offset0 FROM wall WHERE id=?1", [w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    let total: f64 = ed.model.wall_type_layers_full(wtype).unwrap().iter().map(|l| l.thickness).sum();
    let o = off.unwrap_or(-total / 2.0);
    (ay + o, ay + o + total)
}

#[test]
fn a_location_set_in_the_bar_and_by_the_assistant_is_the_same_wall() {
    for value in ["exterior", "interior", "0.05"] {
        let (mut a, w) = fixture();
        let (start, body) = (stored(&a), faces(&a, w));
        assert_eq!(location(&a, w), "center");
        assert!(ce::keys("wall").contains(&"location"), "the bar edits it by hand");
        let n = a.undo_len();
        let st = ce::set_steps(&a.model, &[("wall", w)], "location", value);
        ce::run(&mut a, st).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(a.undo_len(), n + 1, "{value}: one undo step");
        let done = stored(&a);
        assert_ne!(done, start, "{value}: the bar changed nothing");
        let (e, i) = faces(&a, w);
        assert!((e - body.0).abs() < 1e-9 && (i - body.1).abs() < 1e-9, "{value}: the body moved: {body:?} -> {:?}", (e, i));
        assert_eq!(location(&a, w), value);
        a.undo();
        assert_eq!(stored(&a), start, "{value}: undo takes it back");

        let (mut b, w) = fixture();
        let (mut s, provider) = run(
            &mut b,
            vec![tool("elem_set", json!({"title": "Location", "ref": format!("wall:{w}"), "name": "location", "value": value}))],
        );
        let results = tool_results(&provider);
        assert_eq!(results.len(), 1);
        assert!(!results[0].1, "{value}: {}", results[0].0);
        apply_and_check(&mut s, &mut b);
        assert_eq!(stored(&b), done, "{value}: the assistant stores what the bar stores");
    }
}

#[test]
fn a_wrong_location_changes_nothing_and_the_same_one_writes_nothing() {
    let (mut ed, w) = fixture();
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "wall", w, "location", v, &TypeScope::Auto);
    let ops = journal_len(&ed.model);
    set(&mut ed, "center").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "center on a centred wall writes nothing");
    for bad in ["left", "", "core"] {
        assert!(set(&mut ed, bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} changed the model");
    }
    set(&mut ed, "exterior").unwrap();
    set(&mut ed, "center").unwrap();
    let (e, i) = faces(&ed, w);
    assert!((e + i).abs() < 1e-9, "back on the centre the axis is where it started: {e} {i}");
}
