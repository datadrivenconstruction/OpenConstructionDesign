// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls attached from the roof side: the assistant's one `elem_set` of a roof's `walls` stores
//! what attaching or detaching each wall's top by hand stores, as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_model::{LayerSpec, RoofKind, RoofSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// A 10x6 gable roof 4 m up over two 3 m walls under it and one wall beside it; `attached`: both
/// walls under it already follow it. (editor, roof, walls under it, wall beside it)
fn fixture(attached: bool) -> (Editor, i64, [i64; 2], i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let w1 = add_wall(&mut ed, lv, (1.0, 1.0), (9.0, 1.0));
    let w2 = add_wall(&mut ed, lv, (1.0, 5.0), (9.0, 5.0));
    let w3 = add_wall(&mut ed, lv, (12.0, 0.0), (15.0, 0.0));
    let st = ed.model.add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
    let deg = 30.0;
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level: lv,
            slab_type: st,
            offset: 4.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                slopes: vec![Some(deg), None, Some(deg), None],
                mansard: None,
            },
        })
        .unwrap();
    if attached {
        for w in [w1, w2] {
            ed.model.attach_wall_top(w, roof).unwrap();
        }
    }
    ed.reload().unwrap();
    (ed, roof, [w1, w2], w3)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("wall")).map(|t| (t.0, t.1)).collect()
}

fn walls(ed: &Editor, roof: i64) -> String {
    api::own_value(&ed.model, "roof", roof, "walls").and_then(|r| r.value).expect("roof.walls")
}

fn top(ed: &mut Editor, wall: i64, v: &str) {
    api::set(&mut ed.model, "wall", wall, "top", v, &TypeScope::Auto).unwrap();
}

/// By hand on copy A (each wall's top in the bar), by the assistant on copy B (one item, one
/// Apply, one undo step); the stored walls are the same and both read back `value`.
fn same(case: &str, attached: bool, value: impl Fn(i64, [i64; 2]) -> String, hand: impl FnOnce(&mut Editor, i64, [i64; 2])) {
    let (mut a, roof, ws, _) = fixture(attached);
    let start = stored(&a);
    hand(&mut a, roof, ws);
    let done = stored(&a);
    assert_ne!(done, start, "{case}: the hand edit changed nothing");
    let read = walls(&a, roof);
    assert_eq!(read, value(roof, ws), "{case}: the hand result reads back as the assistant writes it");

    let (mut b, roof, ws, _) = fixture(attached);
    let n = b.undo_len();
    let (mut s, provider) = run(
        &mut b,
        vec![tool("elem_set", json!({"title": "Walls", "ref": format!("roof:{roof}"), "name": "walls", "value": value(roof, ws)}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{case}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(b.undo_len(), n + 1, "{case}: one undo step");
    assert_eq!(stored(&b), done, "{case}: the assistant stores what the hand edits store");
    assert_eq!(walls(&b, roof), read);
    b.undo();
    assert_eq!(stored(&b), start, "{case}: one undo takes every wall back");
}

#[test]
fn walls_attached_from_the_roof_are_the_walls_attached_one_by_one() {
    same("attach", false, |_, [w1, w2]| format!("wall {w1}, wall {w2}"), |ed, roof, ws| {
        for w in ws {
            top(ed, w, &format!("roof {roof}"));
        }
    });
}

#[test]
fn walls_left_out_detach_as_each_wall_detached_by_hand() {
    same("detach", true, |_, _| "none".into(), |ed, _, ws| {
        for w in ws {
            top(ed, w, "none");
        }
    });
    same("keep one", true, |_, [w1, _]| format!("wall {w1}"), |ed, _, [_, w2]| top(ed, w2, "none"));
}

#[test]
fn a_wrong_list_changes_nothing_and_the_same_one_writes_nothing() {
    let (mut ed, roof, [w1, w2], _) = fixture(true);
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "roof", roof, "walls", v, &TypeScope::Auto);
    assert_eq!(walls(&ed, roof), format!("wall {w1}, wall {w2}"));
    let (ops, start) = (journal_len(&ed.model), stored(&ed));
    set(&mut ed, &format!("wall:{w2} wall:{w1}")).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the walls it has write nothing");
    for bad in [format!("wall {w1}, wall 9999"), "walls".into(), "".into(), "roof 1".into()] {
        assert!(set(&mut ed, &bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} left an operation");
        assert_eq!(stored(&ed), start, "{bad} changed the walls");
    }
}
