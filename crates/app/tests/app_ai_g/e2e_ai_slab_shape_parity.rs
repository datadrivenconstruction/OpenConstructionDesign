// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The slab shape editor (vertex and point elevations, a split line, a drain, the thickness mode)
//! and the assistant's `elem_set` of a slab's `shape` store the same shape, each as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::shape_edit::{self, ShapeTool};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::{LayerSpec, SlabSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// An editor with a 10x6 slab, 0.2 m thick, with a 1x0.8 hole clear of the drain lines from (5,3).
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed
        .model
        .add_slab_type("Screed", &[LayerSpec { material: "Screed".into(), thickness: 0.2 }])
        .unwrap();
    let slab = ed
        .model
        .add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
            holes: vec![vec![(1.0, 2.6), (2.0, 2.6), (2.0, 3.4), (1.0, 3.4)]],
        })
        .unwrap();
    ed.reload().unwrap();
    (ed, slab)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0 == "slab_shape").map(|t| (t.0, t.1)).collect()
}

fn shape_rows(ed: &Editor) -> usize {
    stored(ed).first().map_or(0, |t| t.1.len())
}

fn pick(ed: &mut Editor, t: ShapeTool, dz: f64) {
    let s = ed.shape.as_mut().expect("shape editing is on");
    s.tool = t;
    s.dz = dz;
    s.radius = 0.3;
}

fn press(ed: &mut Editor, e: Event) {
    assert!(shape_edit::handle(ed, e), "the shape editor takes the event");
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    press(ed, Event::Click(v2(x, y)));
}

/// The editor on copy A (Enter commits one undo step, undone exactly), the assistant on copy B
/// (one item, one Apply); the stored shape is the same.
fn same(case: &str, value: impl FnOnce(&Editor, i64) -> serde_json::Value, by_hand: impl FnOnce(&mut Editor)) {
    let (mut a, slab) = fixture();
    let (n, ops) = (a.undo_len(), journal_len(&a.model));
    shape_edit::begin(&mut a, slab).unwrap();
    by_hand(&mut a);
    press(&mut a, Event::Key(Key::Enter));
    assert!(a.shape.is_none(), "{case}: Enter commits: {:?}", a.status);
    assert_eq!(a.undo_len(), n + 1, "{case}: one undo step");
    assert_eq!(journal_len(&a.model), ops + 1);
    assert_eq!(shape_rows(&a), 1, "{case}: the editor stored no shape");
    let done = stored(&a);
    a.undo();
    assert_eq!(shape_rows(&a), 0, "{case}: undo takes the shape back");

    let (mut b, slab) = fixture();
    let value = value(&b, slab).to_string();
    let (mut s, provider) = run(
        &mut b,
        vec![tool(
            "elem_set",
            json!({"title": "Shape", "ref": format!("floor:{slab}"), "name": "shape", "value": value}),
        )],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{case}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b), done, "{case}: the assistant stores what the editor stores");
}

#[test]
fn a_drain_by_the_editor_and_by_the_assistant_is_the_same() {
    same("drain", |_, _| json!({"drain": [5, 3, 0.04]}), |ed| {
        pick(ed, ShapeTool::Drain, 0.04);
        click(ed, 5.0, 3.0);
    });
}

#[test]
fn vertex_point_and_line_elevations_by_the_editor_and_by_the_assistant_are_the_same() {
    // vertex indexes as the model keeps the rings
    let value = |ed: &Editor, slab: i64| {
        let rings = ed.model.slab_rings(slab).unwrap();
        let at = |r: usize, p: (f64, f64)| rings[r].iter().position(|q| *q == p).expect("a vertex of the fixture");
        json!({
            "mode": "constant",
            "vertices": [[0, at(0, (0.0, 0.0)), -0.05], [1, at(1, (2.0, 3.4)), -0.01]],
            "points": [[3, 4, -0.03]],
            "lines": [[1, 1, 6, 3, -0.02, -0.02]],
        })
    };
    same("elevations", value, |ed| {
        pick(ed, ShapeTool::SplitLine, 0.0);
        click(ed, 1.0, 1.0);
        click(ed, 6.0, 3.0);
        pick(ed, ShapeTool::Modify, -0.02);
        click(ed, 1.0, 1.0);
        click(ed, 6.0, 3.0);
        pick(ed, ShapeTool::Modify, -0.05);
        click(ed, 0.0, 0.0);
        pick(ed, ShapeTool::Modify, -0.01);
        click(ed, 2.0, 3.4);
        pick(ed, ShapeTool::AddPoint, -0.03);
        click(ed, 3.0, 4.0);
        press(ed, Event::Key(Key::Tab));
    });
}

#[test]
fn a_shape_reads_back_clears_and_a_bad_one_changes_nothing() {
    let (mut ed, slab) = fixture();
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "slab", slab, "shape", v, &TypeScope::Auto);
    let own = |ed: &Editor| api::own_value(&ed.model, "slab", slab, "shape").and_then(|r| r.value).unwrap();
    assert_eq!(own(&ed), "none");
    let ops = journal_len(&ed.model);
    set(&mut ed, "none").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "none on a flat slab writes nothing");
    set(&mut ed, r#"{"points":[[3,4,-0.03]]}"#).unwrap();
    let text = own(&ed);
    let read: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(read, json!({"lines": [], "mode": "varying", "points": [[3.0, 4.0, -0.03]], "vertices": []}));
    set(&mut ed, &text).unwrap();
    assert_eq!(own(&ed), text, "the read text sets the same shape");
    let ops = journal_len(&ed.model);
    for bad in [
        r#"{"points":[[30,4,-0.03]]}"#,
        r#"{"vertices":[[0,4,-0.03]]}"#,
        r#"{"vertices":[[2,0,-0.03]]}"#,
        r#"{"points":[[3,4]]}"#,
        r#"{"drain":[5,3,0.04],"points":[]}"#,
        r#"{"mode":"wavy"}"#,
        r#"{"bumps":[]}"#,
        "[1,2]",
    ] {
        assert!(set(&mut ed, bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} changed the model");
    }
    set(&mut ed, "none").unwrap();
    assert_eq!(own(&ed), "none");
    assert_eq!(shape_rows(&ed), 0);
}
