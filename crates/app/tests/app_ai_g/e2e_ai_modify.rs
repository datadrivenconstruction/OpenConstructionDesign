// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The modify commands end to end: each call is a draft, its Apply is one undo step, the model
//! ends exactly where the ribbon tool's own `Model` call leaves a twin of the fixture, and bad
//! arguments come back as coded `invalid_args` naming the argument.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_model::{Model, Spacing, Target};
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

/// Two joined walls and one free wall; the ids are the same in every fixture.
fn fixture() -> (Editor, [i64; 3]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let a = add_wall(&mut ed, level, (0.0, 0.0), (10.0, 0.0));
    let b = add_wall(&mut ed, level, (10.0, 0.0), (10.0, 6.0));
    let c = add_wall(&mut ed, level, (0.0, 10.0), (4.0, 10.0));
    (ed, [a, b, c])
}

fn r(id: i64) -> String {
    format!("wall:{id}")
}

fn target(ids: &[i64]) -> J {
    json!({"refs": ids.iter().map(|i| r(*i)).collect::<Vec<_>>()})
}

/// Runs one call, applies it (one undo step, preview equal to the result) and checks the model
/// against a twin changed by `ui`, the call the interactive tool makes. Answers the reply.
fn same_as_ui(name: &str, args: J, ui: impl Fn(&mut Model, [i64; 3])) -> J {
    let (mut ed, ids) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, twin_ids) = fixture();
    assert_eq!(ids, twin_ids);
    ui(&mut twin.model, twin_ids);
    assert_same(
        &dump_except(&ed.model, NOT_MODEL),
        &dump_except(&twin.model, NOT_MODEL),
        name,
    );
    parsed(&results[0].0)
}

fn created(reply: &J) -> Vec<String> {
    reply["created"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[test]
fn move_matches_the_move_tool() {
    let args = json!({"title": "Move", "target": target(&[3]), "by": [0.0, 2.0]});
    let args = with_ids(args);
    same_as_ui("move_elements", args, |m, [_, _, c]| {
        m.move_elements(&[Target::Wall(c)], (0.0, 2.0)).unwrap()
    });
}

/// Fixture ids are the rowids 1, 2, 3; the scenarios name the third wall by them.
fn with_ids(args: J) -> J {
    let (_, ids) = fixture();
    assert_eq!(ids, [1, 2, 3], "fixture ids moved: update the scenarios");
    args
}

#[test]
fn copy_matches_the_copy_tool_and_names_the_copies() {
    let args = with_ids(json!({"title": "Copy", "target": target(&[3]),
        "offsets": [[0.0, 3.0], [0.0, 6.0]]}));
    let reply = same_as_ui("copy_elements", args, |m, [_, _, c]| {
        m.copy_elements(&[Target::Wall(c)], &[(0.0, 3.0), (0.0, 6.0)]).unwrap();
    });
    let made = created(&reply);
    assert_eq!(made.len(), 2, "{reply}");
    assert!(made.iter().all(|x| x.starts_with("wall:")), "{reply}");
}

#[test]
fn rotate_copy_matches_the_rotate_tool() {
    let args = with_ids(json!({"title": "Turn", "target": target(&[3]),
        "center": [0.0, 10.0], "angle": 90.0, "copy": true}));
    let reply = same_as_ui("rotate_elements", args, |m, [_, _, c]| {
        let a = 90f64.to_radians();
        m.rotate_elements(&[Target::Wall(c)], (0.0, 10.0), a, true).unwrap();
    });
    assert_eq!(created(&reply).len(), 1, "{reply}");
}

#[test]
fn mirror_matches_the_mirror_tool() {
    let args = with_ids(json!({"title": "Mirror", "target": target(&[1, 2]),
        "a": [0.0, -5.0], "b": [10.0, -5.0], "copy": true}));
    same_as_ui("mirror_elements", args, |m, [a, b, _]| {
        let ts = [Target::Wall(a), Target::Wall(b)];
        m.mirror_elements(&ts, (0.0, -5.0), (10.0, -5.0), true).unwrap();
    });
}

#[test]
fn scale_matches_the_scale_tool() {
    let args = with_ids(json!({"title": "Scale", "target": target(&[3]),
        "center": [0.0, 10.0], "factor": 0.5}));
    same_as_ui("scale_elements", args, |m, [_, _, c]| {
        m.scale_elements(&[Target::Wall(c)], (0.0, 10.0), 0.5, false).unwrap();
    });
}

#[test]
fn linear_and_radial_arrays_match_the_array_tool() {
    let args = with_ids(json!({"title": "Row", "target": target(&[3]),
        "mode": "linear", "count": 3, "step": [0.0, 2.0]}));
    let reply = same_as_ui("array_elements", args, |m, [_, _, c]| {
        m.array_linear(&[Target::Wall(c)], 3, Spacing::Step((0.0, 2.0))).unwrap();
    });
    assert_eq!(created(&reply).len(), 2, "{reply}");
    let args = with_ids(json!({"title": "Fit", "target": target(&[3]),
        "mode": "linear", "count": 3, "step": [0.0, 4.0], "fit": true}));
    same_as_ui("array_elements", args, |m, [_, _, c]| {
        m.array_linear(&[Target::Wall(c)], 3, Spacing::Fit((0.0, 4.0))).unwrap();
    });
    let args = with_ids(json!({"title": "Ring", "target": target(&[3]),
        "mode": "radial", "count": 4, "center": [0.0, 10.0], "angle": 360.0}));
    let reply = same_as_ui("array_elements", args, |m, [_, _, c]| {
        let full = std::f64::consts::TAU;
        m.array_radial(&[Target::Wall(c)], 4, (0.0, 10.0), full).unwrap();
    });
    assert_eq!(created(&reply).len(), 3, "{reply}");
}

#[test]
fn offset_and_split_match_their_tools() {
    let args = with_ids(json!({"title": "Offset", "target": target(&[3]),
        "distance": 1.5, "side": "left"}));
    let reply = same_as_ui("offset_wall", args, |m, [_, _, c]| {
        m.offset_wall(c, 1.5, true).unwrap();
    });
    assert_eq!(created(&reply).len(), 1, "{reply}");
    let args = with_ids(json!({"title": "Split", "target": target(&[3]), "at": [1.0, 10.2]}));
    let reply = same_as_ui("split_wall", args, |m, [_, _, c]| {
        m.split_wall_at(c, (1.0, 10.2)).unwrap();
    });
    assert_eq!(created(&reply).len(), 1, "{reply}");
}

#[test]
fn divide_matches_its_tool() {
    let args = with_ids(json!({"title": "Divide", "target": target(&[3]), "parts": 3}));
    let reply = same_as_ui("split_wall", args, |m, [_, _, c]| {
        m.divide_wall(c, 3).unwrap();
    });
    assert_eq!(created(&reply).len(), 2, "{reply}");
}

#[test]
fn pin_matches_the_pin_tool_and_a_second_pin_has_no_effect() {
    let args = with_ids(json!({"title": "Pin", "target": target(&[1, 3]), "pinned": true}));
    same_as_ui("pin_elements", args, |m, [a, _, c]| {
        m.pin(&[("wall", a), ("wall", c)]).unwrap();
    });
    let (mut ed, _) = fixture();
    let before = live_hash(&ed.model);
    let pin = || {
        let a = json!({"title": "Pin", "target": target(&[3]), "pinned": true});
        tool("pin_elements", a)
    };
    let a = json!({"title": "Free", "target": target(&[1]), "pinned": false});
    let unpin = tool("pin_elements", a);
    let (_s, provider) = run(&mut ed, vec![pin(), pin(), unpin]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(code_of(&results[1].0), ErrorCode::NoEffect, "{}", results[1].0);
    assert_eq!(code_of(&results[2].0), ErrorCode::NoEffect, "{}", results[2].0);
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn join_matches_the_join_tool_and_switch_and_unjoin_follow_it() {
    let args = with_ids(json!({"title": "Join", "target": target(&[1, 2]), "action": "join"}));
    same_as_ui("join_elements", args, |m, [a, b, _]| {
        assert!(m.join_selected(&[("wall", a), ("wall", b)]).unwrap() > 0);
    });
    let (mut ed, _) = fixture();
    let call = |action: &str| {
        tool("join_elements", json!({"title": action, "target": target(&[1, 2]), "action": action}))
    };
    let (mut s, provider) = run(&mut ed, vec![call("join"), call("switch")]);
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    apply_and_check(&mut s, &mut ed);
    assert!(!ed.model.joins().unwrap().is_empty(), "joined and switched");
    let (mut s, provider) = run(&mut ed, vec![call("unjoin")]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.joins().unwrap().is_empty(), "unjoined: none left");
    let (mut ed, _) = fixture();
    let before = live_hash(&ed.model);
    let (_s, provider) = run(&mut ed, vec![call("unjoin")]);
    let results = tool_results(&provider);
    assert!(results[0].1, "nothing joined: refused, {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn one_wall_makes_the_pieces_of_a_divided_wall_one() {
    let (mut ed, [a, _, c]) = fixture();
    ed.model.split_wall_at(c, (1.0, 10.0)).unwrap();
    let pieces: Vec<i64> = {
        let mut q = ed.model.sql().prepare("SELECT id FROM wall WHERE ay=10 AND by=10 ORDER BY ax").unwrap();
        let ids = q.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        ids
    };
    assert_eq!(pieces.len(), 2);
    let call = |ids: &[i64]| {
        tool("join_elements", json!({"title": "One", "target": target(ids), "action": "one_wall"}))
    };
    let (_s, provider) = run(&mut ed, vec![call(&[a, pieces[1]])]);
    let results = tool_results(&provider);
    assert!(results[0].1, "walls of two lines: {}", results[0].0);
    let (mut s, provider) = run(&mut ed, vec![call(&pieces)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    let ends: Vec<[f64; 2]> = {
        let mut q = ed.model.sql().prepare("SELECT ax, bx FROM wall WHERE ay=10 AND by=10").unwrap();
        let rows = q.query_map([], |r| Ok([r.get(0)?, r.get(1)?])).unwrap().map(|x| x.unwrap()).collect();
        rows
    };
    assert_eq!(ends, [[0.0, 4.0]]);
}

fn code_of(text: &str) -> ErrorCode {
    assert!(text.starts_with("{\"untrusted\":\"data\""), "{text}");
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

fn path_of(text: &str) -> Option<String> {
    registry::error_of(&ToolOutcome::error(text)).and_then(|e| e.path)
}

/// Every command with arguments the schema lets through but the handler refuses: a coded
/// `invalid_args` naming the argument, no item, the model untouched.
#[test]
fn bad_arguments_are_coded_and_name_the_argument() {
    let t = target(&[3]);
    let two = target(&[1, 3]);
    let cases: Vec<(&str, J, &str)> = vec![
        ("move_elements", json!({"by": [1.0]}), "args.by"),
        ("move_elements", json!({"by": [0.0, 0.0]}), "args.by"),
        ("copy_elements", json!({"offsets": []}), "args.offsets"),
        ("copy_elements", json!({"offsets": [[1.0, 0.0], [0.0]]}), "args.offsets[1]"),
        ("rotate_elements", json!({"center": [0.0, 0.0], "angle": 360.0}), "args.angle"),
        ("rotate_elements", json!({"center": [0.0], "angle": 30.0}), "args.center"),
        ("mirror_elements", json!({"a": [1.0, 1.0], "b": [1.0, 1.0]}), "args.b"),
        ("scale_elements", json!({"center": [0.0, 0.0], "factor": 0.0}), "args.factor"),
        ("array_elements", json!({"mode": "linear", "count": 3, "step": [0.0, 0.0]}), "args.step"),
        ("array_elements", json!({"mode": "radial", "count": 3, "angle": 30.0}), "args.center"),
        ("array_elements", json!({"mode": "linear", "count": 1, "step": [1.0, 0.0]}), "args.count"),
        ("offset_wall", json!({"distance": -1.0, "side": "left"}), "args.distance"),
        ("split_wall", json!({"at": [1.0, 10.0]}), "args.target"),
        ("split_wall", json!({"at": [1.0, 10.0], "parts": 2}), "args.parts"),
        ("join_elements", json!({"action": "join"}), "args.target"),
    ];
    for (name, extra, path) in cases {
        let (mut ed, _) = fixture();
        let before = live_hash(&ed.model);
        let mut args = json!({"title": "Bad", "target": t.clone()});
        if name == "split_wall" {
            args["target"] = two.clone();
        }
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let (s, provider) = run(&mut ed, vec![tool(name, args.clone())]);
        let results = tool_results(&provider);
        assert!(results[0].1, "{name} {args}: {results:?}");
        assert_eq!(code_of(&results[0].0), ErrorCode::InvalidArgs, "{name}: {}", results[0].0);
        assert_eq!(path_of(&results[0].0).as_deref(), Some(path), "{name}: {}", results[0].0);
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{name}: no item stays");
        assert_eq!(live_hash(&ed.model), before, "{name}");
    }
}

/// A wrong argument type never reaches the handler: the gate codes it.
#[test]
fn schema_violations_are_refused_by_the_gate() {
    for (name, args) in [
        ("move_elements", json!({"title": "x", "target": target(&[3]), "by": "north"})),
        ("pin_elements", json!({"title": "x", "target": target(&[3])})),
        ("array_elements", json!({"title": "x", "target": target(&[3]), "mode": "spiral",
            "count": 3})),
    ] {
        let (mut ed, _) = fixture();
        let (_s, provider) = run(&mut ed, vec![tool(name, args)]);
        let results = tool_results(&provider);
        assert_eq!(code_of(&results[0].0), ErrorCode::InvalidArgs, "{name}: {}", results[0].0);
    }
}

#[test]
fn pin_all_walls_pins_exactly_the_walls_once_each() {
    let pin = |target: J| tool("pin_elements", json!({"title": "Pin", "target": target, "pinned": true}));
    // a filter, and the same wall named twice: either way one pin per wall, none for the doors
    let calls = [
        pin(json!({"filter": "walls"})),
        pin(json!({"refs": ["wall:1", "wall:1", "wall:2", "wall:3"]})),
    ];
    for call in calls {
        let (mut ed, [a, ..]) = fixture();
        add_door(&mut ed, a, 2.0);
        add_door(&mut ed, a, 6.0);
        let (mut s, provider) = run(&mut ed, vec![call]);
        assert!(!tool_results(&provider)[0].1);
        apply_and_check(&mut s, &mut ed);
        let pins = ed.model.pinned().unwrap();
        assert_eq!(pins.len(), 3, "{pins:?}");
        assert!(pins.iter().all(|p| p.0 == "wall"), "{pins:?}");
    }
}

#[test]
fn a_level_is_locked_through_pin_elements_and_keeps_its_elevation() {
    let (mut ed, _) = fixture();
    let lv = ed.level;
    let refs = json!({"refs": [format!("level:{lv}")]});
    let call = tool("pin_elements", json!({"title": "Lock", "target": refs, "pinned": true}));
    let (mut s, provider) = run(&mut ed, vec![call]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.is_pinned("level", lv).unwrap());
    let (name, elev) = {
        let l = ed.model.level_list().unwrap();
        (l[0].1.clone(), l[0].2)
    };
    assert!(ed.model.update_level(lv, &name, elev + 1.0).is_err());
    assert!(ed.model.update_level(lv, "Renamed", elev).is_ok());
}

/// A main duct and a diffuser joined to it: (editor, device, its stub).
fn fed_diffuser() -> (Editor, i64, i64) {
    use ddc_model::{MepDomain, MepSection, MepShape, RunSpec, SystemKind};
    let mut ed = Editor::new_in_memory().unwrap();
    let (m, l) = (&mut ed.model, ed.level);
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let sec = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 });
    m.add_mep_run(&RunSpec::new(sa, l, sec, vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)])).unwrap();
    let mut place = ddc_model::CompSpec::at(l, 0, 3.0, 2.0);
    place.at.2 = 2.7;
    let d = ddc_model::DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "600x600".into(),
        place,
        system: Some(sa),
        flow: None,
    };
    let p = m.mep_place(&d).unwrap();
    (ed, p.comp, p.runs[0])
}

fn joined(m: &Model, comp: i64, run: i64) -> bool {
    let p = m.component_ports(Some(comp)).unwrap()[0].at;
    let e = m.mep_run(run).unwrap().points[0];
    (e.0 - p.0).abs() + (e.1 - p.1).abs() + (e.2 - p.2).abs() < 5e-3
}

#[test]
fn a_device_moved_by_the_assistant_takes_its_duct_along_in_one_undo_step() {
    let (mut ed, comp, stub) = fed_diffuser();
    assert!(joined(&ed.model, comp, stub));
    let args = json!({"title": "Move", "target": {"refs": [format!("comp:{comp}")]}, "by": [1.0, 0.0]});
    let (mut s, provider) = run(&mut ed, vec![tool("move_elements", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert!(parsed(&results[0].0)["item"].is_u64(), "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.model.component(comp).unwrap().at.0, 4.0);
    assert!(joined(&ed.model, comp, stub));
}

/// The card's warning for the open run, checked as the person reads it.
fn names_the_open_run(plan: &ddc_app::ai::plan::PlanView, run: i64, level: &str, device: &str) {
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let warn: Vec<_> = plan.issues.iter().filter(|i| i.text_key == "ai.issue.torn_blocked").collect();
    assert_eq!(warn.len(), 1, "{:?}", plan.issues);
    assert!(!ddc_app::ai::ui::logic::folds(warn[0]), "folded behind the notes line");
    let text = ddc_app::ai::ui::logic::issue_text(&cat, warn[0]);
    for part in [format!("Run {run} "), format!("({level})"), device.to_string()] {
        assert!(text.contains(&part), "{part:?} not in {text:?}");
    }
    assert!(!text.contains("mep.err."), "{text}");
}

/// Moves the device of `fed_diffuser` where its duct cannot follow; answers the session, the
/// storey and the device as they are named.
fn move_off_the_duct(ed: &mut Editor, comp: i64, stub: i64) -> (ddc_app::ai::UiSession, String, String) {
    let before = live_hash(&ed.model);
    let level = ed.model.level_list().unwrap().into_iter().find(|l| l.0 == ed.level).unwrap().1;
    let args = json!({"title": "Move", "target": {"refs": [format!("comp:{comp}")]}, "by": [0.0, -2.0]});
    let (s, provider) = run(ed, vec![tool("move_elements", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert!(!results[0].0.contains("mep.err."), "{}", results[0].0);
    let open = parsed(&results[0].0)["not_connected"].clone();
    assert_eq!(open.as_array().map(Vec::len), Some(1), "{}", results[0].0);
    assert_eq!(open[0]["run"], stub, "{open}");
    assert_eq!(open[0]["level"], level, "{open}");
    assert_eq!(open[0]["why"], "it cannot follow the device", "{open}");
    let device = open[0]["device"].as_str().unwrap().to_string();
    assert!(device.ends_with(&format!(" #{comp}")), "{device}");
    assert_eq!(live_hash(&ed.model), before, "a proposal never touches the model");
    assert!(joined(&ed.model, comp, stub));
    (s, level, device)
}

fn blocks(plan: &ddc_app::ai::plan::PlanView) -> Vec<&'static str> {
    let block = ddc_app::ai::validate::IssueLevel::Block;
    plan.issues.iter().chain(&plan.main_issues).filter(|i| i.level == block).map(|i| i.text_key).collect()
}

#[test]
fn a_move_the_duct_cannot_follow_is_proposed_naming_the_run_and_waits_for_the_person() {
    let (mut ed, comp, stub) = fed_diffuser();
    let before = live_hash(&ed.model);
    let (mut s, level, device) = move_off_the_duct(&mut ed, comp, stub);
    let plan = plan_of(&s);
    names_the_open_run(&plan, stub, &level, &device);
    // one run of two
    assert_eq!(blocks(&plan), ["ai.issue.torn_many"]);
    assert!(!s.can_apply(), "not confirmed yet");
    s.allow_large(true);
    assert!(s.wait_idle(&mut ed, WAIT));
    names_the_open_run(&plan_of(&s), stub, &level, &device);
    apply_and_check(&mut s, &mut ed);
    assert!(!joined(&ed.model, comp, stub));
    ed.model.undo().unwrap();
    assert_eq!(live_hash(&ed.model), before, "one undo step takes all of it back");
    assert!(joined(&ed.model, comp, stub));
}

#[test]
fn one_open_run_of_many_is_named_on_the_card_and_needs_no_confirm() {
    use ddc_model::{MepDomain, MepSection, MepShape, RunSpec};
    let (mut ed, comp, stub) = fed_diffuser();
    let sa = ed.model.mep_run(stub).unwrap().system;
    let sec = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.2 });
    for i in 0..8 {
        let y = 20.0 + f64::from(i);
        ed.model.add_mep_run(&RunSpec::new(sa, ed.level, sec, vec![(0.0, y, 2.9), (4.0, y, 2.9)])).unwrap();
    }
    let before = live_hash(&ed.model);
    let (mut s, level, device) = move_off_the_duct(&mut ed, comp, stub);
    let plan = plan_of(&s);
    names_the_open_run(&plan, stub, &level, &device);
    assert!(blocks(&plan).is_empty(), "{:?}", blocks(&plan));
    apply_and_check(&mut s, &mut ed);
    assert!(!joined(&ed.model, comp, stub), "applied as proposed");
    ed.model.undo().unwrap();
    assert_eq!(live_hash(&ed.model), before, "one undo step takes all of it back");
}

/// The fixture with one section, "Cut A", as the browser lists it.
fn with_section() -> (Editor, i64) {
    let (mut ed, _) = fixture();
    let spec = ddc_model::SectionSpec {
        kind: ddc_model::ViewKind::Section,
        name: "Cut A".into(),
        a: (0.0, -1.0),
        b: (10.0, -1.0),
        depth: 5.0,
        far_clip: false,
        steps: vec![],
    };
    let id = ed.model.add_view_def(&spec).unwrap();
    (ed, id)
}

#[test]
fn cover_rename_view_matches_the_browser_rename() {
    let (mut ed, id) = with_section();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Rename", "view": format!("section:{id}"), "name": " Cut B "});
    let (mut s, provider) = run(&mut ed, vec![tool("rename_view", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tid) = with_section();
    let mut spec = twin.model.view_def(tid).unwrap();
    spec.name = "Cut B".into();
    twin.model.update_view_def(tid, &spec).unwrap();
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "rename_view");
    assert_eq!(ed.model.view_def(id).unwrap().name, "Cut B");
    let mut refused = |view: &str, name: &str| {
        let call = tool("rename_view", json!({"title": "Rename", "view": view, "name": name}));
        let (_s, provider) = run(&mut ed, vec![call]);
        let r = tool_results(&provider);
        assert!(r[0].1, "{}", r[0].0);
        code_of(&r[0].0)
    };
    assert_eq!(refused(&format!("section:{id}"), "Cut B"), ErrorCode::NoEffect);
    assert_eq!(refused("section:999", "Cut C"), ErrorCode::NotFound);
    assert_eq!(refused("3d", "Cut C"), ErrorCode::InvalidArgs);
}

/// A 6 x 0.2 x 3 m box in the "Walls" category: the recognizer reads it as a wall.
fn with_wall_mesh() -> (Editor, i64) {
    use ddc_geom::mesh::Mesh;
    use ddc_geom::v3;
    let (mut ed, _) = fixture();
    let mut positions = vec![];
    for z in [0.0, 3.0] {
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 0.2), (0.0, 0.2)] {
            positions.push(v3(x, y, z));
        }
    }
    let triangles = vec![
        [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
        [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
    ];
    let mesh = Mesh { face_of: vec![0; triangles.len()], positions, triangles };
    let id = ed.model.add_mesh(Some(ed.level), "Walls", "W", &mesh).unwrap();
    (ed, id)
}

/// What the conversion window does with its default ticks.
fn convert_like_the_window(m: &mut Model, id: i64, keep: bool) {
    let best = m
        .recognize_mesh(id, None)
        .unwrap()
        .into_iter()
        .filter(|c| c.consistent && c.confidence >= 0.6)
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
        .expect("the box reads as a wall");
    m.convert_meshes(&[(id, best.fit)], keep).unwrap();
}

#[test]
fn cover_convert_meshes_matches_the_conversion_window() {
    for keep in [true, false] {
        let (mut ed, id) = with_wall_mesh();
        let walls = |m: &Model| -> i64 { m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap() };
        let walls_before = walls(&ed.model);
        let before = live_hash(&ed.model);
        let args = json!({"title": "Convert", "meshes": [format!("mesh:{id}")], "keep_source": keep});
        let (mut s, provider) = run(&mut ed, vec![tool("convert_meshes", args)]);
        let results = tool_results(&provider);
        assert!(!results[0].1, "{}", results[0].0);
        assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
        apply_and_check(&mut s, &mut ed);
        let (mut twin, tid) = with_wall_mesh();
        convert_like_the_window(&mut twin.model, tid, keep);
        assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "convert_meshes");
        assert_eq!(walls(&ed.model), walls_before + 1);
        assert_eq!(ed.model.mesh_info(id).is_ok(), keep, "the source stays only when asked");
    }
    // a mesh with no fit stays a mesh and the reply counts it
    let (mut ed, id) = with_wall_mesh();
    let flat = ddc_geom::mesh::Mesh {
        face_of: vec![0],
        positions: vec![ddc_geom::v3(0.0, 0.0, 0.0), ddc_geom::v3(1.0, 0.0, 0.0), ddc_geom::v3(0.0, 1.0, 0.0)],
        triangles: vec![[0, 1, 2]],
    };
    let flat_id = ed.model.add_mesh(Some(ed.level), "Walls", "Flat", &flat).unwrap();
    let args = json!({"title": "Convert", "meshes": [id, flat_id]});
    let (_s, provider) = run(&mut ed, vec![tool("convert_meshes", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    let reply = parsed(&results[0].0);
    assert!(reply["warnings"].as_str().is_some_and(|w| w.starts_with("1 of 2 meshes")), "{reply}");
    // no list: every mesh of the model
    let (mut ed, _) = with_wall_mesh();
    let (mut s, provider) = run(&mut ed, vec![tool("convert_meshes", json!({"title": "Convert all"}))]);
    assert!(!tool_results(&provider)[0].1);
    apply_and_check(&mut s, &mut ed);
    // refusals in words: a mesh that is not there, a sureness that nothing reaches, no mesh at all
    let refused = |ed: &mut Editor, args: J| {
        let (_s, provider) = run(ed, vec![tool("convert_meshes", args)]);
        let r = tool_results(&provider);
        assert!(r[0].1, "{}", r[0].0);
        code_of(&r[0].0)
    };
    let (mut ed, id) = with_wall_mesh();
    assert_eq!(refused(&mut ed, json!({"title": "c", "meshes": [id + 50]})), ErrorCode::NotFound);
    assert_eq!(refused(&mut ed, json!({"title": "c", "min_confidence": 0.1})), ErrorCode::InvalidArgs);
    let (mut none, _) = fixture();
    assert_eq!(refused(&mut none, json!({"title": "c"})), ErrorCode::NoEffect);
}

#[test]
fn cover_join_geometry_matches_the_model_join_unjoin_and_cut() {
    let call = |action: &str| with_ids(json!({"title": action, "action": action, "first": "wall:1", "second": "wall:3"}));
    same_as_ui("join_geometry", call("join"), |m, [a, _, c]| m.join_geometry(("wall", a), ("wall", c)).unwrap());
    same_as_ui("join_geometry", call("cut"), |m, [a, _, c]| m.cut_geometry(("wall", a), ("wall", c)).unwrap());
    // an unjoin takes a joined pair apart
    let joined = || {
        let (mut ed, ids) = fixture();
        ed.model.join_geometry(("wall", ids[0]), ("wall", ids[2])).unwrap();
        (ed, ids)
    };
    let (mut ed, ids) = joined();
    let joins = ed.model.joins().unwrap().len();
    assert!(joins > 0);
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool("join_geometry", call("unjoin"))]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, _) = joined();
    twin.model.unjoin_geometry(("wall", ids[0]), ("wall", ids[2])).unwrap();
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "unjoin");
    assert_eq!(ed.model.joins().unwrap().len(), joins - 1, "the pair is no longer joined");
    // refusals leave the model alone: not joined, the same element twice, a new element
    let (mut ed, _) = fixture();
    let before = live_hash(&ed.model);
    for args in [
        call("unjoin"),
        json!({"title": "j", "action": "join", "first": "wall:1", "second": "wall:1"}),
        json!({"title": "j", "action": "join", "first": "wall:1", "second": "wall:n1"}),
        json!({"title": "j", "action": "join", "first": "wall:1", "second": "nothing:3"}),
    ] {
        let (_s, provider) = run(&mut ed, vec![tool("join_geometry", args.clone())]);
        let r = tool_results(&provider);
        assert!(r[0].1, "{args}: {}", r[0].0);
    }
    assert_eq!(live_hash(&ed.model), before);
}

/// A floor saved before spikes were refused: its outline is written past the check.
fn spiked_floor() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let t = ed
        .model
        .add_slab_type("floor", &[ddc_model::LayerSpec { material: "concrete".into(), thickness: 0.2 }])
        .unwrap();
    let outer = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let spec = ddc_model::SlabSpec { level: ed.level, slab_type: t, offset: 0.0, outer, holes: vec![] };
    let s = ed.model.add_slab(&spec).unwrap();
    let k = std::f64::consts::FRAC_1_SQRT_2;
    let (cx, cy) = (4.0 - k * 1.5, 4.0 - k * 1.5);
    let spiked = [(1.0, 1.0), (4.0, 4.0), (cx, cy + 1e-15), (0.0, 3.0)];
    let db = ed.model.sql();
    db.execute("DELETE FROM slab_vertex WHERE slab=?1", [s]).unwrap();
    for (i, p) in spiked.iter().enumerate() {
        db.execute("INSERT INTO slab_vertex VALUES (?1,0,?2,?3,?4)", rusqlite::params![s, i as i64, p.0, p.1])
            .unwrap();
    }
    // quantities as an undo recomputes them from the saved outline, so the hash round-trips
    let n = spiked.len();
    let twice: f64 = (0..n).map(|i| spiked[i].0 * spiked[(i + 1) % n].1 - spiked[(i + 1) % n].0 * spiked[i].1).sum();
    let area = twice.abs() / 2.0;
    db.execute("UPDATE slab_qty SET area=?2, volume=?2*0.2 WHERE slab=?1", rusqlite::params![s, area]).unwrap();
    (ed, s)
}

#[test]
fn cover_clean_outline_matches_the_context_menu_cleanup() {
    let (mut ed, s) = spiked_floor();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Clean", "element": format!("slab:{s}")});
    let (mut sess, provider) = run(&mut ed, vec![tool("clean_outline", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut sess, &mut ed);
    let (mut twin, ts) = spiked_floor();
    assert_eq!(s, ts);
    assert_eq!(twin.model.clean_slab_outline(ts).unwrap(), 1);
    assert_eq!(ed.model.slab_rings(s).unwrap(), twin.model.slab_rings(ts).unwrap());
    assert_eq!(ed.model.slab_rings(s).unwrap()[0].len(), 3, "the spike is gone");
    // nothing to clean, a wall and a new slab are refused and leave the model alone
    let before = live_hash(&ed.model);
    for el in [format!("slab:{s}"), "wall:1".to_string(), "slab:n1".to_string()] {
        let (_s, provider) = run(&mut ed, vec![tool("clean_outline", json!({"title": "c", "element": el}))]);
        let results = tool_results(&provider);
        assert!(results[0].1, "{el}: {}", results[0].0);
    }
    assert_eq!(live_hash(&ed.model), before);
}

fn repeat_args(count: u32) -> J {
    json!({"title": "Repeat", "target": target(&[1, 2, 3]), "count": count, "step": 3.2, "name": "Storey {n}"})
}

#[test]
fn repeat_storey_matches_paste_to_levels_and_builds_n_storeys() {
    // the panel's way: a level per storey, the storey copied from its level, pasted onto them
    same_as_ui("repeat_storey", repeat_args(4), |m, [a, b, c]| {
        let (base, _, z) = m.level_list().unwrap()[0].clone();
        let made: Vec<i64> = (1..=4)
            .map(|k| m.add_level(&format!("Storey {}", k + 1), z + 3.2 * k as f64).unwrap())
            .collect();
        let clip = m.clip_copy_at(&[("wall", a), ("wall", b), ("wall", c)], base).unwrap();
        m.clip_paste_levels(&clip, &made).unwrap();
    });
}

#[test]
fn repeat_storey_one_call_makes_thirty_storeys_in_one_undo_step() {
    let (mut ed, _) = fixture();
    let (mut s, provider) = run(&mut ed, vec![tool("repeat_storey", repeat_args(29))]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    // apply_and_check also takes the one step back and compares the whole model
    apply_and_check(&mut s, &mut ed);
    let count = |t: &str| -> i64 {
        ed.model.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap()
    };
    assert_eq!(count("level"), 30);
    assert_eq!(count("wall"), 90);
    let top: f64 = ed.model.sql().query_row("SELECT max(elevation) FROM level", [], |r| r.get(0)).unwrap();
    assert!((top - 29.0 * 3.2).abs() < 1e-9, "{top}");
}

#[test]
fn repeat_storey_refuses_what_the_panel_could_not_do() {
    let (mut ed, _) = fixture();
    let before = live_hash(&ed.model);
    let mut bad = |args: J| {
        let shown = args.to_string();
        let (_s, provider) = run(&mut ed, vec![tool("repeat_storey", args)]);
        assert!(tool_results(&provider)[0].1, "{shown} must be refused");
    };
    bad(repeat_args(0));
    bad(repeat_args(201));
    bad(json!({"title": "R", "target": target(&[1]), "count": 2, "step": 3.2, "name": "Storey"}));
    bad(json!({"title": "R", "target": target(&[1]), "count": 2, "step": 0.0}));
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn grp_match_only_a_group_definition_hides_its_model_name() {
    let def = r#"{"project":"mem-1-1","base":1}"#;
    let other = r#"{"project":"mem-1-2","base":1}"#;
    let masked = |t: &str, c: &str, v: &str| ddc_model::unname_cell(t, c, v).into_owned();
    assert_eq!(masked("el_group", "def", def), masked("el_group", "def", other));
    // the same text in another column or table stays a difference
    for (t, c) in [("el_group", "name"), ("wall", "def"), ("note", "text")] {
        assert_ne!(masked(t, c, def), masked(t, c, other), "{t}.{c}");
    }
}

/// The reply counts what repeat_storey made as created: the copies and the new levels, nothing
/// as changed.
#[test]
fn repeat_storey_reports_its_copies_as_created() {
    let (mut ed, _) = fixture();
    let (_s, provider) = run(&mut ed, vec![tool("repeat_storey", repeat_args(5))]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    let r = parsed(&results[0].0);
    let created = r["changes"]["created"].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert!(created >= 15, "5 storeys of 3 walls: {r}");
    assert_eq!(r["changes"]["changed"], json!(0), "{r}");
    let refs = r["created"].as_array().map_or(0, Vec::len);
    assert!(refs > 0, "the reply names what was made: {r}");
}

fn grid_y(ed: &Editor, name: &str) -> (f64, f64) {
    let sql = "SELECT ay, by FROM grid WHERE name=?1";
    ed.model.sql().query_row(sql, [name], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// The whole building mirrored takes its grids along; a part of it names the grids it stood on.
#[test]
fn a_mirrored_building_takes_its_grids_and_a_part_names_them() {
    let build = || {
        let (mut ed, ids) = fixture();
        ed.model.add_grid_row("A", (0.0, 0.0), (10.0, 0.0), (0.0, 1.0), 1).unwrap();
        (ed, ids)
    };
    for (target, moved) in [(json!({"all": true}), true), (target(&[1]), false)] {
        let (mut ed, _) = build();
        let level: i64 = ed.model.sql().query_row("SELECT level FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
        let sheet = ed.model.add_drafting("Detail", 20.0).unwrap();
        let line = ddc_model::AnnoShape::Line { pts: vec![(0.0, 0.0), (1.0, 0.0)], closed: false };
        let note = ed.model.add_anno(ddc_model::AnnoView::Plan(level), &line, None, None).unwrap();
        let detail = ed.model.add_anno(ddc_model::AnnoView::Drafting(sheet), &line, None, None).unwrap();
        let data = |ed: &ddc_app::editor::Editor, id: i64| -> String {
            ed.model.sql().query_row("SELECT data FROM anno WHERE id=?1", [id], |r| r.get(0)).unwrap()
        };
        let (plan_was, detail_was) = (data(&ed, note), data(&ed, detail));
        let args = json!({"title": "Mirror", "target": target, "a": [0.0, 20.0], "b": [10.0, 20.0]});
        let (mut s, provider) = run(&mut ed, vec![tool("mirror_elements", args)]);
        let results = tool_results(&provider);
        assert!(!results[0].1, "{}", results[0].0);
        apply_and_check(&mut s, &mut ed);
        assert_eq!(data(&ed, detail), detail_was, "a detail's note stays on its sheet");
        assert_eq!(data(&ed, note) != plan_was, moved, "only a whole mirror takes the plan note");
        let y = grid_y(&ed, "A");
        if moved {
            assert!((y.0 - 40.0).abs() < 1e-6 && (y.1 - 40.0).abs() < 1e-6, "{y:?} {}", results[0].0);
        } else {
            assert!(y == (0.0, 0.0) && results[0].0.contains("grid stayed"), "{y:?} {}", results[0].0);
        }
    }
}

/// `along` is the nearer jamb; `centre` names the middle of the opening.
#[test]
fn a_door_given_by_its_centre_has_its_jamb_half_a_width_before_it() {
    let (mut ed, ids) = fixture();
    let items = json!([{"wall": r(ids[0]), "centre": 5.0, "width": 0.9}, {"wall": r(ids[0]), "along": 1.0, "width": 0.9}]);
    let args = json!({"title": "Doors", "cat": "door", "items": items});
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1 && !results[0].0.contains("ignored_fields"), "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    let mut st = ed.model.sql().prepare("SELECT along FROM opening ORDER BY along").unwrap();
    let along: Vec<f64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(along.len(), 2);
    assert!((along[0] - 1.0).abs() < 1e-9 && (along[1] - 4.55).abs() < 1e-9, "{along:?}");
}
