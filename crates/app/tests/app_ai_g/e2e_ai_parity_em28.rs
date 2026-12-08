// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A brace, a truss and a beam system moved, deleted or edited by the assistant end where the
//! move tool, delete on the selection and the structure panel leave a twin; a flat truss made
//! by the assistant matches the truss tool.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::tools::{structx, Kind};
use ddc_app::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::{BeamLayout, BeamSystemSpec, BraceSpec, Just, TrussChord, TrussSpec, TrussWeb};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

const KINDS: [&str; 3] = ["brace", "truss", "beam_system"];

fn empty() -> Editor {
    Editor::new_in_memory().unwrap()
}

/// Brace 1, truss 1 and beam system 1, away from the origin.
fn fixture() -> Editor {
    let mut ed = empty();
    let level = ed.level;
    let m = &mut ed.model;
    let t = m.add_catalog_member_type("IPE 200").unwrap();
    let brace = BraceSpec {
        level,
        member_type: t,
        a: (20.0, 10.0, 0.0),
        b: (24.0, 10.0, 3.0),
        start: None,
        end: None,
        rotation: 0.0,
    };
    m.add_brace(&brace).unwrap();
    let truss = TrussSpec {
        level,
        web: TrussWeb::Pratt,
        chord: TrussChord::Flat,
        a: (20.0, 20.0, 3.0),
        b: (32.0, 20.0, 3.0),
        height: 1.5,
        heel: 0.0,
        panels: 6,
        chord_type: t,
        web_type: t,
    };
    m.add_truss(&truss).unwrap();
    let system = BeamSystemSpec {
        level,
        member_type: t,
        ring: vec![(20.0, 30.0), (26.0, 30.0), (26.0, 34.0), (20.0, 34.0)],
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: 0.0,
        spacing: 1.0,
        layout: BeamLayout::FixedStart,
        end_gap: 0.0,
        zjust: Just::Pos,
    };
    m.add_beam_system(&system).unwrap();
    ed.reload().unwrap();
    ed
}

fn refs(kinds: &[&str]) -> J {
    json!({"refs": kinds.iter().map(|k| format!("{k}:1")).collect::<Vec<_>>()})
}

fn select(ed: &mut Editor, kinds: &[&str]) {
    ed.selection = kinds
        .iter()
        .map(|k| ddc_app::elem::by_table(k).and_then(|f| f.sel(1)).expect("selectable"))
        .collect();
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(fixture: fn() -> Editor, name: &str, args: J, hand: impl Fn(&mut Editor)) {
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
}

#[test]
fn moving_framing_matches_the_move_tool() {
    let args = json!({"title": "Move", "target": refs(&KINDS), "by": [0.0, 8.0]});
    same_as_hand(fixture, "move_elements", args, |ed| {
        select(ed, &KINDS);
        assert!(ddc_app::interact::script::arm(ed, "MV"));
        ed.handle(Event::Click(v2(1.0, 1.0)));
        ed.handle(Event::Click(v2(1.0, 9.0)));
    });
}

#[test]
fn deleting_framing_matches_delete_on_the_selection() {
    let args = json!({"title": "Delete", "target": refs(&KINDS)});
    same_as_hand(fixture, "delete_elements", args, |ed| {
        select(ed, &KINDS);
        assert!(ddc_app::elem::delete_selection(ed));
    });
}

/// update_elements sets `field` of `kind` 1; the panel writes value `i` of its row as `v`.
fn same_as_panel(kind: &str, field: &str, i: usize, v: f64) {
    let args = json!({"title": "Set", "target": refs(&[kind]), "set": {field: v}});
    same_as_hand(fixture, "update_elements", args, |ed| {
        let mut vals = ddc_app::struct_props::values(&ed.model, kind, 1).unwrap();
        vals[i] = v;
        ddc_app::struct_props::apply(&mut ed.model, kind, 1, &vals).unwrap();
    });
}

#[test]
fn a_brace_turned_by_the_ai_matches_the_panel() {
    same_as_panel("brace", "rotation", 0, 30.0);
}

#[test]
fn a_truss_height_set_by_the_ai_matches_the_panel() {
    same_as_panel("truss", "height", 0, 2.0);
}

#[test]
fn a_beam_system_spacing_set_by_the_ai_matches_the_panel() {
    same_as_panel("beam_system", "spacing", 0, 0.8);
}

#[test]
fn a_flat_truss_made_by_the_ai_matches_the_truss_tool() {
    let args = json!({"title": "Truss", "cat": "truss", "items": [{"a": [0.0, 10.0, 3.0], "b": [12.0, 10.0, 3.0],
        "type": "SHS 200x200x10", "web_type": "L 100x100x10", "height": 1.5, "panels": 6,
        "web": "howe", "chord": "flat"}]});
    same_as_hand(empty, "create_elements", args, |ed| {
        let mut a = ddc_app::tools::Active::new(Kind::Truss, ed, Lang::En);
        a.opts.ty = a.types.iter().position(|t| t == "SHS 200x200x10 / L 100x100x10").expect("truss type");
        (a.opts.z, a.opts.height, a.opts.panels, a.opts.web, a.opts.pitched) = (3.0, 1.5, 6, 1, false);
        let rec = structx::truss(&a, v2(0.0, 10.0), v2(12.0, 10.0)).unwrap();
        ed.apply_ext(rec).unwrap();
    });
}
