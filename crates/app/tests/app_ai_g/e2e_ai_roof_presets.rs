// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_roof` against the roof commands: every preset button, the join click and the unjoin
//! button. Each call is a draft, its Apply one undo step, and the model ends where the ribbon's
//! own function leaves a twin; a call that cannot apply comes back coded, the model untouched.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_app::roof_edge_tools as ribbon;
use ddc_geom::roof_shape::Preset;
use ddc_model::{LayerSpec, RoofKind, RoofSpec};
use serde_json::{json, Value as J};

/// A 20 x 10 m outline roof at 45 degrees on every edge (no preset gives that) and an extruded
/// gable wing in front of it whose far end can follow the main roof: (editor, main, wing).
fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let st = m.add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(45.0); 4], mansard: None };
    let main = m.add_roof(&RoofSpec { level, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    let kind = RoofKind::Extrusion {
        a: (8.0, -4.0),
        b: (12.0, -4.0),
        profile: vec![(0.0, 0.0), (2.0, 2.0), (4.0, 0.0)],
        depth: 1.0,
    };
    let wing = m.add_roof(&RoofSpec { level, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    ed.reload().unwrap();
    (ed, main, wing)
}

fn call(roof: i64, extra: J) -> J {
    let mut a = json!({"title": "Roof", "roof": format!("roof:{roof}")});
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

/// The call on `roof` (main or wing) is a draft, its Apply one undo step, and the model ends
/// where `hand` leaves a twin.
fn same_as_hand(name: &str, wing: bool, extra: J, hand: impl Fn(&mut Editor, i64, i64)) {
    same_from(name, wing, extra, |_, _, _| {}, hand);
}

fn same_from(
    name: &str,
    wing: bool,
    extra: J,
    setup: impl Fn(&mut Editor, i64, i64),
    hand: impl Fn(&mut Editor, i64, i64),
) {
    let (mut ed, main, w) = fixture();
    setup(&mut ed, main, w);
    let before = live_hash(&ed.model);
    let undo = ed.undo_len();
    let (mut s, provider) = run(&mut ed, vec![tool("edit_roof", call(if wing { w } else { main }, extra))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.undo_len(), undo + 1, "{name}: Apply is one undo step");
    let (mut twin, tmain, tw) = fixture();
    assert_eq!((main, w), (tmain, tw));
    setup(&mut twin, tmain, tw);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tmain, tw);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
    ed.undo();
    assert_eq!(live_hash(&ed.model), before, "{name}: one undo takes it back");
}

#[test]
fn every_preset_matches_its_button() {
    for p in Preset::ALL {
        same_as_hand(p.name(), false, json!({"action": "preset", "preset": p.name()}), |ed, main, _| {
            assert!(ribbon::apply_preset(ed, main, p), "{}", p.name());
        });
    }
}

/// Slopes and a break given by the call reach the same model call the buttons make.
#[test]
fn a_preset_with_own_slopes_is_the_preset_call_with_them() {
    let extra = json!({"action": "preset", "preset": "mansard", "slope": 60.0, "upper_slope": 20.0, "break_height": 1.2});
    same_as_hand("mansard 60/20", false, extra, |ed, main, _| {
        ed.model.apply_roof_preset(main, Preset::Mansard, 60.0, Some(20.0), 1.2).unwrap();
    });
    same_as_hand("shed 15", false, json!({"action": "preset", "preset": "shed", "slope": 15}), |ed, main, _| {
        ed.model.apply_roof_preset(main, Preset::Shed, 15.0, None, 0.0).unwrap();
    });
}

#[test]
fn join_matches_the_join_click() {
    let (_, main, _) = fixture();
    same_as_hand("join", true, json!({"action": "join", "target": format!("roof:{main}")}), |ed, main, wing| {
        assert!(ribbon::join(ed, wing, main));
    });
}

#[test]
fn unjoin_matches_the_unjoin_button() {
    let joined = |ed: &mut Editor, main: i64, wing: i64| ed.model.join_roof(wing, main).unwrap();
    same_from("unjoin", true, json!({"action": "unjoin"}), joined, |ed, _, wing| {
        assert!(ribbon::unjoin(ed, wing));
    });
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

fn path_of(text: &str) -> Option<String> {
    registry::error_of(&ToolOutcome::error(text)).and_then(|e| e.path)
}

/// A call that cannot apply: coded, the argument named where one is at fault, no item, the
/// model untouched.
#[test]
fn calls_that_cannot_apply_are_coded_and_leave_the_model_alone() {
    let (_, m0, w0) = fixture();
    let (main_ref, wing_ref) = (format!("roof:{m0}"), format!("roof:{w0}"));
    let wing = |extra: J| (true, extra);
    let main = |extra: J| (false, extra);
    let cases: Vec<((bool, J), ErrorCode, Option<&str>)> = vec![
        (main(json!({"action": "preset", "preset": "dome"})), ErrorCode::InvalidArgs, Some("args.preset")),
        (main(json!({"action": "preset", "preset": "gable", "slope": 90.0})), ErrorCode::InvalidArgs, Some("args.slope")),
        (main(json!({"action": "preset", "preset": "gable", "upper_slope": 20.0})), ErrorCode::InvalidArgs, Some("args.upper_slope")),
        (main(json!({"action": "preset", "preset": "hip", "slope": 45.0})), ErrorCode::NoEffect, None),
        (wing(json!({"action": "preset", "preset": "gable"})), ErrorCode::InvalidArgs, Some("args.roof")),
        (main(json!({"action": "join", "target": wing_ref})), ErrorCode::InvalidArgs, Some("args.roof")),
        (wing(json!({"action": "join"})), ErrorCode::InvalidArgs, Some("args.target")),
        (wing(json!({"action": "join", "target": wing_ref})), ErrorCode::InvalidArgs, Some("args.target")),
        (wing(json!({"action": "join", "target": "roof:9999"})), ErrorCode::NotFound, None),
        (main(json!({"action": "preset", "preset": "gable", "target": main_ref})), ErrorCode::InvalidArgs, Some("args.target")),
        (wing(json!({"action": "unjoin"})), ErrorCode::NoEffect, None),
        (main(json!({"action": "rebuild"})), ErrorCode::InvalidArgs, Some("args.action")),
    ];
    for ((on_wing, extra), code, path) in cases {
        let (mut ed, m, w) = fixture();
        assert_eq!((m, w), (m0, w0), "the cases name the fixture's roofs");
        let before = live_hash(&ed.model);
        let args = call(if on_wing { w } else { m }, extra);
        let (s, provider) = run(&mut ed, vec![tool("edit_roof", args.clone())]);
        let results = tool_results(&provider);
        assert_eq!(results.len(), 1, "{args}: {results:?}");
        assert!(results[0].1, "{args}: {results:?}");
        assert_eq!(code_of(&results[0].0), code, "{args}: {}", results[0].0);
        if path.is_some() {
            assert_eq!(path_of(&results[0].0).as_deref(), path, "{args}: {}", results[0].0);
        }
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{args}: no item stays");
        assert_eq!(live_hash(&ed.model), before, "{args}");
    }
    // an unknown roof
    let (mut ed, _, _) = fixture();
    let (_, provider) = run(&mut ed, vec![tool("edit_roof", call(9999, json!({"action": "unjoin"})))]);
    let results = tool_results(&provider);
    assert_eq!(code_of(&results[0].0), ErrorCode::NotFound, "{}", results[0].0);
}
