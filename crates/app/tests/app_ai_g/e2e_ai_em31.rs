// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The first adjustment of an analytical axis, made by create_elements on one twin and by the
//! axis panel of the member on the other: the same model.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::elem::rebar::commit_axis;
use ddc_model::{AnRelease, AnalyticalAdj, BeamJoin, BeamSpec, ColumnSpec, Just};
use serde_json::{json, Value as J};

/// A column and a beam; their ids.
fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let mt = m.add_catalog_member_type("R 400x400").unwrap();
    let col = ColumnSpec {
        level,
        top_level: None,
        member_type: mt,
        structural: true,
        at: (0.0, 0.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let col = m.add_column(&col).unwrap();
    let beam = BeamSpec {
        top_level: None,
        level,
        member_type: mt,
        a: (5.0, 0.0, 2.75),
        b: (11.0, 0.0, 2.75),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Center,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    };
    let beam = m.add_beam(&beam).unwrap();
    ed.reload().unwrap();
    (ed, col, beam)
}

/// create_elements is a draft, its Apply one undo step, and the model ends where the axis panel
/// of `kind` leaves a twin.
fn same_as_panel(kind: &'static str, member: impl Fn(i64, i64) -> (String, i64), item: J, adj: AnalyticalAdj) {
    let (mut ed, col, beam) = fixture();
    let (r, id) = member(col, beam);
    let mut item = item;
    item["member"] = json!(r);
    let before = live_hash(&ed.model);
    let args = json!({"title": "Axis", "cat": "analytical_adj", "items": [item]});
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{kind}: {results:?}");
    assert!(!results[0].1, "{kind}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{kind}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, ..) = fixture();
    assert_eq!(twin.model.analytical_adj(kind, id).unwrap(), None);
    commit_axis(&mut twin, kind, id, adj);
    assert_eq!(twin.model.analytical_adj(kind, id).unwrap(), Some(adj), "{kind}: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), kind);
}

#[test]
fn the_first_axis_adjustment_of_a_beam_made_by_the_ai_matches_the_axis_panel() {
    let adj = AnalyticalAdj {
        start: (0.0, 0.0, 0.1),
        end: (0.0, 0.05, 0.0),
        release_start: None,
        release_end: Some(AnRelease::Pinned),
    };
    let item = json!({"start": [0.0, 0.0, 0.1], "end": [0.0, 0.05, 0.0], "release_end": "pinned"});
    same_as_panel("beam", |_, b| (format!("beam:{b}"), b), item, adj);
}

#[test]
fn the_first_axis_adjustment_of_a_column_made_by_the_ai_matches_the_axis_panel() {
    let adj = AnalyticalAdj { start: (0.02, 0.0, 0.0), release_start: Some(AnRelease::Pinned), ..Default::default() };
    let item = json!({"start": [0.02, 0.0, 0.0], "release_start": "pinned"});
    same_as_panel("column", |c, _| (format!("col:{c}"), c), item, adj);
}
