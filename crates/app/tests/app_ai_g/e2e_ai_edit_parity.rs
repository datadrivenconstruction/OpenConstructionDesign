// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every Properties panel row of a column, beam, roof and ceiling, set by the panel on one copy
//! and by update_elements on a twin: the stored element is the same. The panel writes one undo
//! step per row; the AI item, all its fields, is one undo step at Apply.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::geom_props::{self, Row, Unit};
use ddc_model::{BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, Just, LayerSpec, RoofKind, RoofSpec};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeSet, HashMap};

/// A panel value: a number as the row holds it, or a type by name.
#[derive(Clone, Copy)]
enum V {
    Num(f64),
    Type(&'static str),
}

/// Row key, the field name update_elements takes, the panel value, the value the AI sends.
type Case = (&'static str, &'static str, V, J);

fn model() -> (Editor, HashMap<&'static str, i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let layer = |t: f64| [LayerSpec { material: "Concrete".into(), thickness: t }];
    let mt = m.add_catalog_member_type("R 400x400").unwrap();
    m.add_catalog_member_type("IPE 200").unwrap();
    let st = m.add_slab_type("Deck", &layer(0.2)).unwrap();
    m.add_slab_type("Deck alt", &layer(0.3)).unwrap();
    let ring = |x: f64| vec![(x, 0.0), (x + 6.0, 0.0), (x + 6.0, 6.0), (x, 6.0)];
    let mut ids = HashMap::new();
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
    ids.insert("col", m.add_column(&col).unwrap());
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
    ids.insert("beam", m.add_beam(&beam).unwrap());
    let roof = RoofSpec {
        level,
        slab_type: st,
        offset: 0.0,
        overhang: 0.25,
        fascia: 0.2,
        kind: RoofKind::Footprint { ring: ring(20.0), slopes: vec![Some(30.0); 4], mansard: None },
    };
    ids.insert("roof", m.add_roof(&roof).unwrap());
    let ceiling = CeilingSpec { level, slab_type: st, height: 2.7, outer: ring(30.0), holes: vec![] };
    ids.insert("ceiling", m.add_ceiling(&ceiling).unwrap());
    ed.reload().unwrap();
    (ed, ids)
}

/// The rows the panel shows for `table`: the element's own panel and the selection rows.
fn panel_rows(table: &str) -> Vec<Row> {
    let mut v = geom_props::multi_rows(table);
    for r in geom_props::rows().into_iter().filter(|r| r.kind == table) {
        if !v.iter().any(|x| x.key == r.key) {
            v.push(r);
        }
    }
    v
}

fn value(ed: &Editor, r: &Row, v: V) -> f64 {
    match (v, r.unit) {
        (V::Num(x), _) => x,
        (V::Type(name), Unit::Type(tt)) => geom_props::type_options(&ed.model, tt)
            .into_iter()
            .find(|o| o.1 == name)
            .unwrap_or_else(|| panic!("no type {name} in {tt}"))
            .0 as f64,
        (V::Type(name), _) => panic!("{}: {name} given to a row that is not a type pick", r.key),
    }
}

/// The stored rows of `table`.
fn stored(ed: &Editor, table: &str) -> Vec<String> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .find(|t| t.0 == table)
        .map(|t| t.1)
        .unwrap_or_default()
}

/// Panel on copy A, one commit per row; update_elements on copy B, one item; same element.
fn same_by_panel_and_ai(table: &str, cat: &str, cases: &[Case]) {
    let rows = panel_rows(table);
    let want: BTreeSet<&str> = rows.iter().map(|r| r.key).collect();
    let have: BTreeSet<&str> = cases.iter().map(|c| c.0).collect();
    assert_eq!(have, want, "{table}: every panel row is compared");

    let (mut a, ids) = model();
    let id = ids[table];
    for (key, _, v, _) in cases {
        let r = rows.iter().find(|r| r.key == *key).unwrap();
        let x = value(&a, r, *v);
        let ops = journal_len(&a.model);
        geom_props::commit(&mut a, r, id, x);
        assert_eq!(journal_len(&a.model), ops + 1, "{table} {key}: one undo step per row: {:?}", a.status);
        let now = (r.get)(&a.model, id).unwrap();
        assert!((now - x).abs() < 1e-9, "{table} {key}: panel holds {now}, set {x}");
    }

    let (mut b, twin) = model();
    assert_eq!(ids, twin);
    let set: Map<String, J> = cases.iter().map(|c| (c.1.to_string(), c.3.clone())).collect();
    let (mut s, provider) = run(
        &mut b,
        vec![tool(
            "update_elements",
            json!({"title": "Panel values", "target": {"refs": [format!("{cat}:{id}")]}, "set": set}),
        )],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{table}: {results:?}");
    assert!(!results[0].1, "{table}: {}", results[0].0);
    // one journal row for the whole item: apply_and_check asserts it
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b, table), stored(&a, table), "{table}: the AI stores what the panel stores");
}

#[test]
fn a_column_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        "col",
        "column",
        &[
            ("geom.base_offset", "base_offset", V::Num(0.4), json!(0.4)),
            ("geom.top_offset", "top_offset", V::Num(2.6), json!(2.6)),
            ("geom.rotation", "rotation", V::Num(30f64.to_radians()), json!(30)),
            ("geom.x", "x", V::Num(1.5), json!(1.5)),
            ("geom.y", "y", V::Num(-2.25), json!(-2.25)),
            ("geom.type", "type", V::Type("IPE 200"), json!("IPE 200")),
        ],
    );
}

#[test]
fn a_beam_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        "beam",
        "beam",
        &[
            ("geom.z_start", "z_start", V::Num(3.1), json!(3.1)),
            ("geom.z_end", "z_end", V::Num(2.9), json!(2.9)),
            ("geom.rotation", "rotation", V::Num(15f64.to_radians()), json!(15)),
            ("geom.start_ext", "start_ext", V::Num(0.2), json!(0.2)),
            ("geom.end_ext", "end_ext", V::Num(0.3), json!(0.3)),
            ("geom.yjust", "yjust", V::Num(2.0), json!("side_b")),
            ("geom.zjust", "zjust", V::Num(0.0), json!("bottom")),
            ("geom.type", "type", V::Type("IPE 200"), json!("IPE 200")),
        ],
    );
}

#[test]
fn a_roof_edited_by_the_panel_and_by_the_ai_is_the_same() {
    // the panel's slope row sets every sloped edge; the AI names it slope
    same_by_panel_and_ai(
        "roof",
        "roof",
        &[
            ("geom.offset", "offset", V::Num(0.3), json!(0.3)),
            ("geom.overhang", "overhang", V::Num(0.5), json!(0.5)),
            ("geom.type", "type", V::Type("Deck alt"), json!("Deck alt")),
            ("geom_props.roof_slope", "slope", V::Num(40f64.to_radians()), json!(40)),
        ],
    );
}

#[test]
fn a_ceiling_edited_by_the_panel_and_by_the_ai_is_the_same() {
    same_by_panel_and_ai(
        "ceiling",
        "ceiling",
        &[
            ("geom.height", "height", V::Num(2.6), json!(2.6)),
            ("geom.type", "type", V::Type("Deck alt"), json!("Deck alt")),
        ],
    );
}
