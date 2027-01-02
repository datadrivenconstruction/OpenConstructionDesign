// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The roof join and unjoin tools and the assistant's `elem_set` of a roof's `join` store the same
//! join, each as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::roof_edge_tools::{begin_join, handle, unjoin};
use ddc_app::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::{LayerSpec, RoofKind, RoofSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// A 20x10 gable roof (ridge along x) and, south of it, a gabled wing extruded 1 m; the wing is
/// selected, so the tools take it. `joined`: the wing already runs into the main roof.
fn fixture(joined: bool) -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed
        .model
        .add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }])
        .unwrap();
    let deg = 0.5f64.atan().to_degrees();
    let main = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)],
                slopes: vec![Some(deg), None, Some(deg), None],
                mansard: None,
            },
        })
        .unwrap();
    let wing = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Extrusion {
                a: (8.0, -4.0),
                b: (12.0, -4.0),
                profile: vec![(0.0, 0.0), (2.0, 2.0), (4.0, 0.0)],
                depth: 1.0,
            },
        })
        .unwrap();
    if joined {
        ed.model.join_roof(wing, main).unwrap();
    }
    ed.reload().unwrap();
    ed.selection = vec![ddc_app::editor::Sel::Ext(ddc_app::editor::structx::ROOF_CODE, wing)];
    (ed, main, wing)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("roof")).map(|t| (t.0, t.1)).collect()
}

fn join(ed: &Editor, roof: i64) -> String {
    api::own_value(&ed.model, "roof", roof, "join").and_then(|r| r.value).expect("roof.join")
}

/// The tool on copy A (one undo step, undone exactly), the assistant on copy B (one item, one
/// Apply); the stored roofs are the same and both read back the join.
fn same(case: &str, joined: bool, value: impl Fn(i64) -> String, ui: impl FnOnce(&mut Editor, i64)) {
    let (mut a, main, wing) = fixture(joined);
    let start = stored(&a);
    let (n, ops) = (a.undo_len(), journal_len(&a.model));
    ui(&mut a, main);
    assert_eq!(a.undo_len(), n + 1, "{case}: one undo step");
    assert_eq!(journal_len(&a.model), ops + 1);
    let done = stored(&a);
    assert_ne!(done, start, "{case}: the tool changed nothing");
    let read = join(&a, wing);
    assert_eq!(read, value(main), "{case}: the tool's join reads back as the assistant writes it");
    a.undo();
    assert_eq!(stored(&a), start, "{case}: undo takes it back");

    let (mut b, main, wing) = fixture(joined);
    let (mut s, provider) = run(
        &mut b,
        vec![tool("elem_set", json!({"title": "Join", "ref": format!("roof:{wing}"), "name": "join", "value": value(main)}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{case}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b), done, "{case}: the assistant stores what the tool stores");
    assert_eq!(join(&b, wing), read);
}

#[test]
fn a_join_by_the_tool_and_by_the_assistant_is_the_same() {
    same("join", false, |main| format!("roof {main}"), |ed, _| {
        assert!(begin_join(ed), "the join tool takes the wing");
        assert!(handle(ed, Event::Click(v2(10.0, 5.0))), "a click on the main roof");
    });
}

#[test]
fn an_unjoin_by_the_tool_and_by_the_assistant_is_the_same() {
    same("unjoin", true, |_| "none".into(), |ed, _| {
        assert!(unjoin(ed), "the unjoin tool takes the wing");
    });
}

#[test]
fn a_join_reads_back_and_a_wrong_one_changes_nothing() {
    let (mut ed, main, wing) = fixture(false);
    let set = |ed: &mut Editor, roof: i64, v: &str| api::set(&mut ed.model, "roof", roof, "join", v, &TypeScope::Auto);
    assert_eq!(join(&ed, wing), "none");
    let ops = journal_len(&ed.model);
    set(&mut ed, wing, "none").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "none on an unjoined roof writes nothing");
    for bad in [format!("roof {wing}"), "roof 9999".into(), "wall 1".into(), "roof".into()] {
        assert!(set(&mut ed, wing, &bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} changed the model");
    }
    assert!(set(&mut ed, main, &format!("roof {wing}")).is_err(), "a footprint roof has no join");
    set(&mut ed, wing, &format!("roof:{main}")).unwrap();
    assert_eq!(join(&ed, wing), format!("roof {main}"));
    let ops = journal_len(&ed.model);
    set(&mut ed, wing, &format!("roof {main}")).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the same join writes nothing");
    set(&mut ed, wing, "none").unwrap();
    assert_eq!(join(&ed, wing), "none");
}
