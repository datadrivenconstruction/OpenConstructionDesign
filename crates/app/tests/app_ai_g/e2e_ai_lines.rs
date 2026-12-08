// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `offset_wall` and `split_wall` on line elements that are not walls: the model ends where the
//! same `Model` call leaves a twin, one Apply is one undo step, refusals change nothing.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_model::{
    parse_section, AlignEdge, BeamJoin, BeamSpec, BraceSpec, CurtainSpec, GridLines, GridSpec, Just,
    LineAt, MemberShape, Model, PipeMaterial, RailingHost, RailingSpec, RampSpec, RunSpec, SepSpec,
    StripFootingSpec, SystemKind, Target, LINE_KINDS,
};
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

/// The word the assistant uses for the table.
fn word(table: &str) -> &str {
    match table {
        "mep_run" => "mep",
        "curtain_wall" => "curtain",
        t => t,
    }
}

/// An editor with one element of the kind from (0, 0) to (8, 0); a ramp is 6 m long.
fn fixture(kind: &str) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let (a, b) = ((0.0, 0.0), (8.0, 0.0));
    let m = &mut ed.model;
    let shape = MemberShape::Rect { b: 0.3, h: 0.5 };
    let id = match kind {
        "beam" => {
            let member_type = m.add_member_type("R test", &shape, "Concrete").unwrap();
            m.add_beam(&BeamSpec {
                top_level: None,
                level,
                member_type,
                a: (a.0, a.1, 3.0),
                b: (b.0, b.1, 3.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap()
        }
        "brace" => {
            let member_type = m.add_member_type("R test", &shape, "Concrete").unwrap();
            m.add_brace(&BraceSpec {
                level,
                member_type,
                a: (a.0, a.1, 0.0),
                b: (b.0, b.1, 3.0),
                start: None,
                end: None,
                rotation: 0.0,
            })
            .unwrap()
        }
        "mep_run" => {
            let sys = m.add_mep_system("SAN test", SystemKind::Sanitary).unwrap();
            let pts = vec![(a.0, a.1, 2.5), (b.0, b.1, 2.5)];
            let s = RunSpec::pipe(sys, level, PipeMaterial::Pvc, 100, pts).unwrap();
            m.add_mep_run(&s).unwrap()
        }
        "railing" => {
            let path = vec![(a.0, a.1, 0.0), (b.0, b.1, 0.0)];
            m.add_railing(&RailingSpec::new(level, RailingHost::Path(path))).unwrap()
        }
        "strip_footing" => {
            let s = StripFootingSpec {
                level,
                wall: None,
                a,
                b,
                bulge: 0.0,
                width: 0.6,
                depth: 0.3,
                ecc: 0.0,
                top_offset: 0.0,
                material: "Concrete".into(),
            };
            m.add_strip_footings(&[s]).unwrap()[0]
        }
        "curtain_wall" => {
            let sec = parse_section("r 0.05 0.1").unwrap();
            m.add_curtain_wall(&CurtainSpec {
                level,
                name: "CW".into(),
                a,
                b,
                bulge: 0.0,
                base_offset: 0.0,
                height: 3.0,
                u: GridLines::Spacing(1.0),
                v: GridLines::Spacing(1.5),
                interior: sec,
                border: sec,
                lines: Default::default(),
                top: vec![],
            })
            .unwrap()
        }
        "room_sep" => m.add_room_sep(&SepSpec { level, a, b }).unwrap(),
        "grid" => m.add_grid(&GridSpec::line("A", a, b)).unwrap(),
        "ref_plane" => m.add_ref_plane("P", a, b).unwrap(),
        "ramp" => {
            let mut s = RampSpec::new(level, None, vec![a, b]);
            s.top_offset = 0.5;
            m.add_ramp(&s).unwrap()
        }
        _ => unreachable!("{kind}"),
    };
    ed.reload().unwrap();
    (ed, id)
}

fn created(reply: &J) -> Vec<String> {
    let list = reply["created"].as_array().cloned().unwrap_or_default();
    list.iter().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// Runs the call on every kind and checks it against `ui`, which answers the new ids.
fn on_every_kind(name: &str, extra: J, ui: impl Fn(&mut Model, &str, i64) -> Vec<i64>) {
    for kind in LINE_KINDS {
        let (mut ed, id) = fixture(kind);
        let before = live_hash(&ed.model);
        let mut args = json!({"title": kind, "target": {"refs": [format!("{}:{id}", word(kind))]}});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
        let results = tool_results(&provider);
        assert!(!results[0].1, "{name} {kind}: {}", results[0].0);
        assert_eq!(live_hash(&ed.model), before, "{name} {kind}: a draft leaves the model alone");
        apply_and_check(&mut s, &mut ed);
        let (mut twin, twin_id) = fixture(kind);
        assert_eq!(id, twin_id);
        let made = ui(&mut twin.model, kind, twin_id);
        let want: Vec<String> = made.iter().map(|i| format!("{}:{i}", word(kind))).collect();
        assert_eq!(created(&parsed(&results[0].0)), want, "{name} {kind}");
        assert_same(
            &dump_except(&ed.model, NOT_MODEL),
            &dump_except(&twin.model, NOT_MODEL),
            &format!("{name} {kind}"),
        );
    }
}

#[test]
fn split_wall_splits_every_line_kind() {
    on_every_kind("split_wall", json!({"at": [3.0, 0.2]}), |m, kind, id| {
        vec![m.split_line(kind, id, (3.0, 0.2)).unwrap()]
    });
}

#[test]
fn split_wall_divides_every_line_kind() {
    on_every_kind("split_wall", json!({"parts": 3}), |m, kind, id| {
        m.divide_line(kind, id, 3).unwrap()[1..].to_vec()
    });
}

#[test]
fn offset_wall_copies_every_line_kind() {
    on_every_kind("offset_wall", json!({"distance": 1.5, "side": "left"}), |m, kind, id| {
        vec![m.offset_line(kind, id, 1.5, true).unwrap()]
    });
}

#[test]
fn line_calls_that_cannot_run_change_nothing_and_say_why() {
    let cases = [
        ("brace:999", json!([3.0, 0.0]), "gone"),
        ("ramp:999", json!([3.0, 0.0]), "gone"),
        ("beam", json!([0.0, 0.0]), "at an end"),
    ];
    for (target, at, why) in cases {
        let (mut ed, id) = fixture("beam");
        let before = live_hash(&ed.model);
        let r = if target == "beam" { format!("beam:{id}") } else { target.to_string() };
        let args = json!({"title": "Bad", "target": {"refs": [r]}, "at": at});
        let (_s, provider) = run(&mut ed, vec![tool("split_wall", args)]);
        let results = tool_results(&provider);
        assert!(results[0].1, "{target}: {}", results[0].0);
        assert!(results[0].0.contains(why), "{target}: {}", results[0].0);
        assert_eq!(live_hash(&ed.model), before, "{target}");
    }
}

fn target(kind: &str, id: i64) -> Target {
    match kind {
        "beam" => Target::Beam(id),
        "brace" => Target::Brace(id),
        "mep_run" => Target::MepRun(id),
        "railing" => Target::Railing(id),
        "strip_footing" => Target::StripFooting(id),
        "curtain_wall" => Target::Curtain(id),
        "room_sep" => Target::RoomSep(id),
        "grid" => Target::Grid(id),
        "ref_plane" => Target::RefPlane(id),
        "ramp" => Target::Ramp(id),
        _ => unreachable!("{kind}"),
    }
}

/// Runs the call on every kind beside a wall from `a` to `b`: a draft leaves the model alone,
/// Apply is one undo step (`apply_and_check`) and the model ends as after `ui` on a twin.
fn beside_a_wall(
    name: &str,
    (a, b): ((f64, f64), (f64, f64)),
    args: impl Fn(String, String) -> J,
    ui: impl Fn(&mut Model, Target, i64),
) {
    for kind in LINE_KINDS {
        let make = || {
            let (mut ed, id) = fixture(kind);
            let level = ed.level;
            let wall = add_wall(&mut ed, level, a, b);
            (ed, id, wall)
        };
        let (mut ed, id, wall) = make();
        let before = live_hash(&ed.model);
        let call = args(format!("{}:{id}", word(kind)), format!("wall:{wall}"));
        let (mut s, provider) = run(&mut ed, vec![tool(name, call)]);
        let results = tool_results(&provider);
        assert!(!results[0].1, "{name} {kind}: {}", results[0].0);
        assert_eq!(live_hash(&ed.model), before, "{name} {kind}: a draft leaves the model alone");
        apply_and_check(&mut s, &mut ed);
        assert_ne!(live_hash(&ed.model), before, "{name} {kind}: Apply changes it");
        let (mut twin, id, wall) = make();
        ui(&mut twin.model, target(kind, id), wall);
        assert_same(
            &dump_except(&ed.model, NOT_MODEL),
            &dump_except(&twin.model, NOT_MODEL),
            &format!("{name} {kind}"),
        );
    }
}

#[test]
fn trim_lines_is_one_undo_step_for_every_line_kind() {
    beside_a_wall(
        "trim_lines",
        ((8.5, -2.0), (8.5, 6.0)),
        |l, w| json!({"title": "Trim", "a": l, "a_at": [1.0, 0.0], "b": w, "b_at": [8.5, 5.0]}),
        |m, of, w| {
            let b = LineAt { of: Target::Wall(w), at: (8.5, 5.0) };
            m.trim_line(LineAt { of, at: (1.0, 0.0) }, b).unwrap();
        },
    );
}

#[test]
fn extend_line_is_one_undo_step_for_every_line_kind() {
    beside_a_wall(
        "extend_line",
        ((8.5, -2.0), (8.5, 6.0)),
        |l, w| json!({"title": "Extend", "line": l, "line_at": [1.0, 0.0], "to": w}),
        |m, of, w| {
            let to = LineAt { of: Target::Wall(w), at: (1.0, 0.0) };
            m.extend_line(LineAt { of, at: (1.0, 0.0) }, to).unwrap();
        },
    );
}

#[test]
fn align_line_is_one_undo_step_for_every_line_kind() {
    beside_a_wall(
        "align_line",
        ((0.0, 2.0), (8.0, 2.0)),
        |l, w| json!({"title": "Align", "line": l, "line_at": [1.0, 0.0], "to": w}),
        |m, of, _| m.align(AlignEdge::LineAxis(of, (1.0, 0.0)), (0.0, 2.0), (8.0, 2.0)).unwrap(),
    );
}

#[test]
fn two_line_calls_that_cannot_run_change_nothing_and_say_why() {
    let (mut ed, id) = fixture("beam");
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 2.0), (8.0, 2.0));
    let before = live_hash(&ed.model);
    let (l, w) = (format!("beam:{id}"), format!("wall:{wall}"));
    let calls = [
        tool("trim_lines", json!({"title": "x", "a": l, "a_at": [1.0, 0.0], "b": w, "b_at": [1.0, 2.0]})),
        tool("extend_line", json!({"title": "x", "line": l, "line_at": [1.0, 0.0], "to": l})),
        tool("align_line", json!({"title": "x", "line": l, "line_at": [1.0, 0.0], "to": "room:1"})),
    ];
    let (_s, provider) = run(&mut ed, calls.into());
    for (text, is_error) in tool_results(&provider) {
        assert!(is_error, "{text}");
    }
    assert_eq!(live_hash(&ed.model), before);
}
