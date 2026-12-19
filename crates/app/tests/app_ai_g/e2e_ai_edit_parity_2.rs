// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every Properties panel row of a stair, railing, curtain wall and MEP run, set by the panel on
//! one copy and by update_elements on a twin: the stored element is the same, and
//! describe_category names the field. The panel writes one undo step per row; the AI item, all
//! its fields, is one undo step at Apply.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::geom_props::{self, Row};
use ddc_model::{
    CurtainSpec, GridLines, MullionSection, PipeMaterial, RailingHost, RailingSpec, RunSpec, StairShape, StairSpec,
    SystemKind,
};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::{json, Map, Value as J};
use std::collections::BTreeSet;

/// Row key, the field name update_elements takes, the panel value, the value the AI sends.
/// Listed by field name: the panel and the AI set the rows in the same order.
type Case = (&'static str, &'static str, f64, J);

fn stored(ed: &Editor, table: &str) -> Vec<String> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .find(|t| t.0 == table)
        .map(|t| t.1)
        .unwrap_or_default()
}

/// Panel on copy A, one commit per row; update_elements on copy B, one item; same element.
fn same_by_panel_and_ai(build: fn() -> (Editor, i64), table: &str, cat: &str, cases: &[Case]) {
    let rows: Vec<Row> = geom_props::rows().into_iter().filter(|r| r.kind == table).collect();
    // the post belongs to spiral stairs alone and has a test of its own
    let want: BTreeSet<&str> = rows.iter().map(|r| r.key).filter(|k| *k != "geom.spiral_post").collect();
    let have: BTreeSet<&str> = cases.iter().map(|c| c.0).collect();
    assert_eq!(have, want, "{table}: every panel row is compared");

    let (mut a, id) = build();
    for (key, _, x, _) in cases {
        let r = rows.iter().find(|r| r.key == *key).unwrap();
        let ops = journal_len(&a.model);
        geom_props::commit(&mut a, r, id, *x);
        assert_eq!(journal_len(&a.model), ops + 1, "{table} {key}: one undo step per row: {:?}", a.status);
        let now = (r.get)(&a.model, id).unwrap();
        assert!((now - x).abs() < 1e-9, "{table} {key}: panel holds {now}, set {x}");
    }

    let (mut b, twin) = build();
    assert_eq!(id, twin);
    let set: Map<String, J> = cases.iter().map(|c| (c.1.to_string(), c.3.clone())).collect();
    let (mut s, provider) = run(
        &mut b,
        vec![
            tool("describe_category", json!({"cat": cat})),
            tool(
                "update_elements",
                json!({"title": "Panel values", "target": {"refs": [format!("{cat}:{id}")]}, "set": set}),
            ),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 2, "{table}: {results:?}");
    for name in cases.iter().map(|c| c.1) {
        assert!(results[0].0.contains(name), "{table}: describe_category does not name {name}: {}", results[0].0);
    }
    assert!(!results[1].1, "{table}: {}", results[1].0);
    // one journal row for the whole item: apply_and_check asserts it
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b, table), stored(&a, table), "{table}: the AI stores what the panel stores");
}

fn stair() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let top = ed.model.add_level("Top", 3.0).unwrap();
    let mut s = StairSpec::straight(level, top, (0.0, 0.0), 0.0);
    s.shape = StairShape::L { left: true, first: None };
    s.stringer = Some((0.05, 0.3));
    let id = ed.model.add_stair(&s).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

fn railing() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let host = RailingHost::Path(vec![(0.0, 0.0, 0.0), (6.0, 0.0, 0.0), (6.0, 6.0, 0.0)]);
    let id = ed.model.add_railing(&RailingSpec::new(level, host)).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

fn curtain() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let s = CurtainSpec {
        level,
        name: "c".into(),
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.5),
        v: GridLines::Spacing(1.5),
        interior: MullionSection::Rect { w: 0.05, d: 0.1 },
        border: MullionSection::Rect { w: 0.05, d: 0.1 },
        lines: Default::default(),
        top: vec![],
    };
    let id = ed.model.add_curtain_wall(&s).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

fn mep_run() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let sys = ed.model.add_mep_system("s", SystemKind::ColdWater).unwrap();
    let mut run = RunSpec::pipe(sys, level, PipeMaterial::Steel, 50, vec![(0.0, 0.0, 2.75), (6.0, 0.0, 2.75)]).unwrap();
    run.section.insulation = 0.03125;
    ed.model.add_mep_system("s2", SystemKind::HotWater).unwrap();
    let id = ed.model.add_mep_run(&run).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

#[test]
fn a_stair_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        stair,
        "stair",
        "stair",
        &[
            ("geom.base_offset", "base_offset", 0.1, json!(0.1)),
            ("geom.landing", "landing", 1.3, json!(1.3)),
            ("geom.max_riser", "max_riser", 0.17, json!(0.17)),
            ("geom.stair_shape", "stair_shape", 2.0, json!("u")),
            ("geom.stair_turn", "stair_turn", 1.0, json!("right")),
            ("geom.stringer_h", "stringer_h", 0.25, json!(0.25)),
            ("geom.stringer_w", "stringer_w", 0.06, json!(0.06)),
            ("geom.thickness", "thickness", 0.2, json!(0.2)),
            ("geom.top_offset", "top_offset", 0.1, json!(0.1)),
            ("geom.tread", "tread", 0.28, json!(0.28)),
            ("geom.width", "width", 1.4, json!(1.4)),
        ],
    );
}

#[test]
fn the_post_of_a_spiral_stair_is_switched_by_the_panel_and_by_the_ai_alike() {
    let spiral = || {
        let (mut ed, id) = stair();
        let mut s = ed.model.stair(id).unwrap();
        s.shape = StairShape::Spiral { radius: 1.4, core: 0.1, turn: std::f64::consts::TAU };
        s.stringer = None;
        s.post = true;
        ed.model.update_stair(id, &s).unwrap();
        ed.reload().unwrap();
        (ed, id)
    };
    let row = geom_props::rows().into_iter().find(|r| r.kind == "stair" && r.key == "geom.spiral_post").unwrap();
    let (mut a, id) = spiral();
    geom_props::commit(&mut a, &row, id, 0.0);
    assert!(!a.model.stair(id).unwrap().post);
    let (mut b, twin) = spiral();
    assert_eq!(id, twin);
    let (mut s, provider) = run(
        &mut b,
        vec![tool(
            "update_elements",
            json!({"title": "No post", "target": {"refs": [format!("stair:{id}")]}, "set": {"spiral_post": false}}),
        )],
    );
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b, "stair"), stored(&a, "stair"));
}

#[test]
fn a_railing_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        railing,
        "railing",
        "railing",
        &[
            ("geom.baluster", "baluster", 0.025, json!(0.025)),
            ("geom.baluster_spacing", "baluster_spacing", 0.15, json!(0.15)),
            ("geom.height", "height", 1.1, json!(1.1)),
            ("geom.post", "post", 0.06, json!(0.06)),
            ("geom.post_spacing", "post_spacing", 1.2, json!(1.2)),
            ("geom.rail_h", "rail_h", 0.05, json!(0.05)),
            ("geom.rail_w", "rail_w", 0.06, json!(0.06)),
        ],
    );
}

#[test]
fn a_curtain_wall_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        curtain,
        "curtain_wall",
        "curtain",
        &[
            ("geom.base_offset", "base_offset", 0.25, json!(0.25)),
            ("geom.border_d", "border_d", 0.11, json!(0.11)),
            ("geom.border_w", "border_w", 0.07, json!(0.07)),
            ("geom.grid_u", "grid_u", 1.2, json!(1.2)),
            ("geom.grid_v", "grid_v", 1.0, json!(1.0)),
            ("geom.height", "height", 3.5, json!(3.5)),
            ("geom.mullion_d", "mullion_d", 0.12, json!(0.12)),
            ("geom.mullion_w", "mullion_w", 0.06, json!(0.06)),
        ],
    );
}

#[test]
fn a_mep_run_edited_by_the_panel_and_by_the_ai_is_the_same() {
    // the pipe is round: width and height are its diameter, the last one set stays
    same_by_panel_and_ai(
        mep_run,
        "mep_run",
        "mep",
        &[
            ("mep.row.angle", "angle", 30f64.to_radians(), json!(30)),
            ("mep.row.elevation", "elevation", 3.0, json!(3.0)),
            ("geom.height", "height", 0.06, json!(0.06)),
            ("geom.insulation", "insulation", 0.04, json!(0.04)),
            ("mep.row.length", "length", 5.0, json!(5.0)),
            ("mep.row.material", "material", 2.0, json!("copper")),
            ("geom.rotation", "rotation", 30f64.to_radians(), json!(30)),
            ("mep.row.slope", "slope", 1.0, json!(1)),
            ("mep.row.system", "system", 2.0, json!(2)),
            ("geom.width", "width", 0.07, json!(0.07)),
        ],
    );
}
