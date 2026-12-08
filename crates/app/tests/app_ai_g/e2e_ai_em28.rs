// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A brace and a truss made or edited by the assistant end where the brace tool, the truss tool
//! and the truss panel leave a twin: brace ends on columns hold on to them, a pitched truss
//! keeps an even panel count.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::tools::{structx, Active, Kind};
use ddc_geom::member::Shape;
use ddc_geom::v2;
use ddc_model::{ColumnSpec, TrussChord, TrussSpec, TrussWeb};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

fn empty() -> Editor {
    Editor::new_in_memory().unwrap()
}

/// Two pipe columns 6 m apart, 3.2 m high.
fn columns() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let t = m.add_member_type("CHS 168x8", &Shape::Pipe { d: 0.1683, t: 0.008 }, "S355").unwrap();
    let col = |at| ColumnSpec {
        level,
        top_level: None,
        member_type: t,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 3.2,
        rotation: 0.0,
        top_at: None,
    };
    m.add_columns(&[col((0.0, 0.0)), col((6.0, 0.0))]).unwrap();
    ed.reload().unwrap();
    ed
}

/// A pitched truss of 6 panels, id 1.
fn pitched_truss() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let t = ed.model.add_catalog_member_type("IPE 200").unwrap();
    let spec = TrussSpec {
        level,
        web: TrussWeb::Pratt,
        chord: TrussChord::Pitched,
        a: (0.0, 0.0, 3.0),
        b: (12.0, 0.0, 3.0),
        height: 1.5,
        heel: 0.0,
        panels: 6,
        chord_type: t,
        web_type: t,
    };
    ed.model.add_truss(&spec).unwrap();
    ed.reload().unwrap();
    ed
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(fixture: fn() -> Editor, name: &str, args: J, hand: impl Fn(&mut Editor)) -> Editor {
    let mut ed = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let mut twin = fixture();
    let untouched = live_hash(&twin.model);
    hand(&mut twin);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
    twin
}

fn armed(ed: &Editor, kind: Kind) -> Active {
    Active::new(kind, ed, Lang::En)
}

#[test]
fn a_brace_made_by_the_ai_holds_its_columns_like_the_brace_tool() {
    let args = json!({"title": "Brace", "cat": "brace",
        "items": [{"a": [0.0, 0.0, 0.0], "b": [6.0, 0.0, 3.0], "type": "CHS 168.3x8"}]});
    let twin = same_as_hand(columns, "create_elements", args, |ed| {
        let mut a = armed(ed, Kind::Brace);
        a.opts.ty = a.types.iter().position(|t| t == "CHS 168.3x8").expect("brace type");
        (a.opts.z, a.opts.height) = (0.0, 3.0);
        let rec = structx::brace(ed, &a, v2(0.0, 0.0), v2(6.0, 0.0)).unwrap();
        ed.apply_ext(rec).unwrap();
    });
    let s = twin.model.brace(1).expect("the tool made brace 1");
    assert!(s.start.is_some() && s.end.is_some(), "the brace tool anchors both ends: {s:?}");
}

#[test]
fn a_pitched_truss_made_by_the_ai_has_the_panels_of_the_truss_tool() {
    let args = json!({"title": "Truss", "cat": "truss", "items": [{"a": [0.0, 10.0, 3.0], "b": [12.0, 10.0, 3.0],
        "type": "SHS 200x200x10", "web_type": "L 100x100x10", "height": 1.5, "panels": 7,
        "web": "pratt", "chord": "pitched"}]});
    let twin = same_as_hand(empty, "create_elements", args, |ed| {
        let mut a = armed(ed, Kind::Truss);
        a.opts.ty = a.types.iter().position(|t| t == "SHS 200x200x10 / L 100x100x10").expect("truss type");
        (a.opts.z, a.opts.height, a.opts.panels, a.opts.web, a.opts.pitched) = (3.0, 1.5, 7, 0, true);
        let rec = structx::truss(&a, v2(0.0, 10.0), v2(12.0, 10.0)).unwrap();
        ed.apply_ext(rec).unwrap();
    });
    assert_eq!(twin.model.truss(1).expect("the tool made truss 1").panels, 8, "a pitched truss has a ridge node");
}

#[test]
fn truss_panels_set_by_the_ai_match_the_truss_panel() {
    let args = json!({"title": "Panels", "target": {"refs": ["truss:1"]}, "set": {"panels": 7}});
    let twin = same_as_hand(pitched_truss, "update_elements", args, |ed| {
        let mut v = ddc_app::struct_props::values(&ed.model, "truss", 1).unwrap();
        v[2] = 7.0;
        ddc_app::struct_props::apply(&mut ed.model, "truss", 1, &v).unwrap();
    });
    assert_eq!(twin.model.truss(1).unwrap().panels, 8, "the panel keeps a pitched truss even");
}

#[test]
fn a_truss_made_pitched_by_the_ai_matches_the_truss_panel() {
    let flat = || {
        let mut ed = pitched_truss();
        let mut s = ed.model.truss(1).unwrap();
        (s.chord, s.panels) = (TrussChord::Flat, 5);
        ed.model.update_truss(1, &s).unwrap();
        ed
    };
    let mut ed = flat();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Pitch", "target": {"refs": ["truss:1"]}, "set": {"chord": "pitched"}});
    let (mut s, provider) = run(&mut ed, vec![tool("update_elements", args)]);
    let results = tool_results(&provider);
    assert!(results.len() == 1 && !results[0].1, "{results:?}");
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let mut twin = flat();
    let mut v = ddc_app::struct_props::values(&twin.model, "truss", 1).unwrap();
    v[4] = 1.0;
    ddc_app::struct_props::apply(&mut twin.model, "truss", 1, &v).unwrap();
    assert_eq!(twin.model.truss(1).unwrap().panels, 6, "the panel keeps a pitched truss even");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "chord");
}
