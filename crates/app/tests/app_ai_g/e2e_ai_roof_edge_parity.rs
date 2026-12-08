// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The roof edge tools (fascia, gutter, soffit, skylight, insulation wedge with a drain) and the
//! assistant's `elem_set` of a roof's `edges` and a slab's `tapers` write the same elements, each
//! as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use ddc_app::roof_edge_tools::{exec, handle, params, Cmd};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::{LayerSpec, RoofKind, RoofSpec, SlabSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

const TABLES: [&str; 5] = ["sweep", "soffit", "skylight", "roof_taper", "roof_drain"];

/// An editor with a hip roof over 10x6 and a 10x8 slab on the same level.
fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed
        .model
        .add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }])
        .unwrap();
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                slopes: vec![Some(30.0); 4],
                mansard: None,
            },
        })
        .unwrap();
    let slab = ed
        .model
        .add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer: vec![(20.0, 0.0), (30.0, 0.0), (30.0, 8.0), (20.0, 8.0)],
            holes: vec![],
        })
        .unwrap();
    ed.reload().unwrap();
    (ed, roof, slab)
}

/// The stored rows of the edge tables.
fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .filter(|t| TABLES.contains(&t.0.as_str()))
        .map(|t| (t.0, t.1))
        .collect()
}

fn rows(ed: &Editor, table: &str) -> usize {
    stored(ed).into_iter().find(|t| t.0 == table).map_or(0, |t| t.1.len())
}

/// The tool on copy A (each call one undo step, undone exactly), the assistant on copy B (one
/// item, one Apply); the stored elements are the same.
fn same(table: &str, kind: &str, field: &str, value: &str, tool_calls: usize, ui: impl FnOnce(&mut Editor, i64, i64)) {
    let (mut a, roof, slab) = fixture();
    let start = stored(&a);
    let (n, ops) = (a.undo_len(), journal_len(&a.model));
    ui(&mut a, roof, slab);
    assert_eq!(a.undo_len(), n + tool_calls, "{field}: the tool's undo steps");
    assert_eq!(journal_len(&a.model), ops + tool_calls as i64);
    assert!(rows(&a, table) > 0, "{field}: the tool wrote nothing");
    let done = stored(&a);
    for _ in 0..tool_calls {
        a.undo();
    }
    assert_eq!(stored(&a), start, "{field}: undo takes the tool's element back");

    let (mut b, roof, slab) = fixture();
    let id = if kind == "roof" { roof } else { slab };
    let (mut s, provider) = run(
        &mut b,
        vec![tool("elem_set", json!({"title": "Edge", "ref": format!("{kind}:{id}"), "name": field, "value": value}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{field}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b), done, "{field}: the assistant stores what the tool stores");
}

#[test]
fn a_fascia_by_the_tool_and_by_the_assistant_is_the_same() {
    same("sweep", "roof", "edges", r#"[["fascia","fascia_200",0,true,0,0]]"#, 1, |ed, _, _| {
        assert!(exec(ed, Cmd::Fascia, &params()));
    });
}

#[test]
fn a_gutter_by_the_tool_and_by_the_assistant_is_the_same() {
    same("sweep", "roof", "edges", r#"[["gutter","gutter_half_round_150",0,false,0,0]]"#, 1, |ed, _, _| {
        assert!(exec(ed, Cmd::Gutter, &params()));
    });
}

#[test]
fn a_soffit_by_the_tool_and_by_the_assistant_is_the_same() {
    same("soffit", "roof", "edges", r#"[["soffit",0,0.02]]"#, 1, |ed, _, _| {
        assert!(exec(ed, Cmd::Soffit, &params()));
    });
}

#[test]
fn a_skylight_by_the_tool_and_by_the_assistant_is_the_same() {
    same("skylight", "roof", "edges", r#"[["skylight",5,1,0.78,1.18,0.15]]"#, 1, |ed, _, _| {
        assert!(exec(ed, Cmd::Skylight, &params()));
        assert!(handle(ed, Event::Click(v2(5.0, 1.0))));
        assert!(handle(ed, Event::Key(Key::Escape)));
    });
}

#[test]
fn a_slab_edge_by_the_tool_and_by_the_assistant_is_the_same() {
    same("sweep", "floor", "edges", r#"[["slab_edge_200x450",0,0,0]]"#, 1, |ed, _, slab| {
        ed.selection = vec![Sel::Slab(slab)];
        assert!(exec(ed, Cmd::SlabEdge, &params()));
    });
}

/// A slab's edges read back, the same list writes nothing, a left-out row is deleted, and a
/// wrong list changes nothing.
#[test]
fn slab_edges_read_back_and_a_wrong_list_changes_nothing() {
    let (mut ed, _, slab) = fixture();
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "slab", slab, "edges", v, &TypeScope::Auto);
    let get = |ed: &Editor| api::own_value(&ed.model, "slab", slab, "edges").and_then(|r| r.value).expect("slab.edges");
    assert_eq!(get(&ed), "[]");
    let two = r#"[["slab_edge_200x450",0,0,0],["slab_edge_200x450",-0.1,0.05,0]]"#;
    set(&mut ed, two).unwrap();
    assert_eq!(get(&ed), two);
    assert_eq!(rows(&ed, "sweep"), 2);
    let ops = journal_len(&ed.model);
    set(&mut ed, two).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the same edges write nothing");
    set(&mut ed, r#"[["slab_edge_200x450"]]"#).unwrap();
    assert_eq!(get(&ed), r#"[["slab_edge_200x450",0,0,0]]"#, "a left-out row is deleted, a short row takes zeros");
    let ops = journal_len(&ed.model);
    for bad in [r#"[[]]"#, r#"[["slab_edge_200x450","x"]]"#, r#"[["slab_edge_200x450",0,0,0,0]]"#, "edge"] {
        assert!(set(&mut ed, bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} changed the model");
    }
}

#[test]
fn a_wedge_with_a_drain_by_the_tool_and_by_the_assistant_is_the_same() {
    same("roof_taper", "floor", "tapers", r#"[[0.02,0.05,[[25,4]]]]"#, 2, |ed, _, slab| {
        ed.selection = vec![Sel::Slab(slab)];
        assert!(exec(ed, Cmd::Taper, &params()));
        assert!(handle(ed, Event::Click(v2(25.0, 4.0))));
        assert!(handle(ed, Event::Key(Key::Escape)));
    });
}

#[test]
fn edges_read_back_and_a_row_left_out_is_deleted_in_one_step() {
    let (mut ed, roof, slab) = fixture();
    let all = r#"[["fascia","fascia_200",0,true,0,0],["soffit",0,0.02],["skylight",5,1,0.78,1.18,0.15]]"#;
    let set = |ed: &mut Editor, table: &str, id: i64, name: &str, v: &str| {
        let n = ed.undo_len();
        api::set(&mut ed.model, table, id, name, v, &TypeScope::Auto).unwrap_or_else(|e| panic!("{name}: {e}"));
        n
    };
    set(&mut ed, "roof", roof, "edges", all);
    let own = |ed: &Editor, t: &str, id: i64, n: &str| api::own_value(&ed.model, t, id, n).and_then(|r| r.value).unwrap();
    assert_eq!(own(&ed, "roof", roof, "edges"), all);
    let ops = journal_len(&ed.model);
    set(&mut ed, "roof", roof, "edges", r#"[["soffit",0,0.02]]"#);
    assert_eq!(journal_len(&ed.model), ops + 1, "one step for the deletions");
    assert_eq!((rows(&ed, "sweep"), rows(&ed, "soffit"), rows(&ed, "skylight")), (0, 1, 0), "the soffit stayed");
    set(&mut ed, "slab", slab, "tapers", "[[0.02,0.05,[[25,4]]]]");
    assert_eq!((rows(&ed, "roof_taper"), rows(&ed, "roof_drain")), (1, 1));
    set(&mut ed, "slab", slab, "tapers", "[]");
    assert_eq!((rows(&ed, "roof_taper"), rows(&ed, "roof_drain")), (0, 0));
    let bad = api::set(&mut ed.model, "roof", roof, "edges", r#"[["cornice","x"]]"#, &TypeScope::Auto);
    assert!(bad.is_err(), "a row of no known kind is refused");
}
