// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Trim, extend, split, align and offset clicked on line elements that are not walls.
use super::*;
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, CurtainSpec, GridLines, GridSpec, LayerSpec, MemberShape,
    PipeMaterial, RailingHost, RailingSpec, RampSpec, RunSpec, SepSpec, SlabSpec, StripFootingSpec,
    SystemKind, WallSpec, LINE_KINDS,
};

type P = (f64, f64);

fn editor() -> Editor {
    Editor::new_in_memory().unwrap()
}

/// Adds an element of the kind from (0, 0) to (8, 0); a ramp is 6 m long.
fn make(ed: &mut Editor, kind: &'static str) -> i64 {
    add(ed, kind, (0.0, 0.0), (8.0, 0.0), None)
}

fn add(ed: &mut Editor, kind: &'static str, a: P, b: P, wall: Option<i64>) -> i64 {
    let level = ed.level;
    let f = move |m: &mut Model| -> Result<(), ddc_model::Error> {
        let shape = MemberShape::Rect { b: 0.3, h: 0.5 };
        match kind {
            "beam" => {
                let member_type = m.add_member_type("R test", &shape, "Concrete")?;
                m.add_beam(&BeamSpec {
                    top_level: None,
                    level,
                    member_type,
                    a: (a.0, a.1, 3.0),
                    b: (b.0, b.1, 3.0),
                    bulge: 0.0,
                    yjust: ddc_model::Just::Center,
                    zjust: ddc_model::Just::Center,
                    rotation: 0.0,
                    start_ext: 0.0,
                    end_ext: 0.0,
                    join_start: BeamJoin::Auto,
                    join_end: BeamJoin::Auto,
                })?;
            }
            "brace" => {
                let member_type = m.add_member_type("R brace", &shape, "Concrete")?;
                m.add_brace(&BraceSpec {
                    level,
                    member_type,
                    a: (a.0, a.1, 0.0),
                    b: (b.0, b.1, 3.0),
                    start: None,
                    end: None,
                    rotation: 0.0,
                })?;
            }
            "mep_run" => {
                let sys = m.add_mep_system("SAN test", SystemKind::Sanitary)?;
                let pts = vec![(a.0, a.1, 2.5), (b.0, b.1, 2.5)];
                m.add_mep_run(&RunSpec::pipe(sys, level, PipeMaterial::Pvc, 100, pts)?)?;
            }
            "railing" => {
                let path = vec![(a.0, a.1, 0.0), (b.0, b.1, 0.0)];
                m.add_railing(&RailingSpec::new(level, RailingHost::Path(path)))?;
            }
            "strip_footing" => {
                m.add_strip_footings(&[StripFootingSpec {
                    level,
                    wall,
                    a,
                    b,
                    bulge: 0.0,
                    width: 0.6,
                    depth: 0.3,
                    ecc: 0.0,
                    top_offset: 0.0,
                    material: "Concrete".into(),
                }])?;
            }
            "curtain_wall" => {
                let sec = ddc_model::parse_section("r 0.05 0.1")?;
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
                })?;
            }
            "room_sep" => {
                m.add_room_sep(&SepSpec { level, a, b })?;
            }
            "grid" => {
                m.add_grid(&GridSpec::line("A", a, b))?;
            }
            "ref_plane" => {
                m.add_ref_plane(&format!("P {} {}", a.0, a.1), a, b)?;
            }
            "ramp" => {
                let mut s = RampSpec::new(level, None, vec![a, b]);
                s.top_offset = 0.5;
                m.add_ramp(&s)?;
            }
            "wall" => {
                let layer = LayerSpec {
                    material: "C".into(),
                    thickness: 0.2,
                };
                let wall_type = m.add_wall_type("W test", &[layer])?;
                m.add_wall(&WallSpec {
                    a,
                    b,
                    level,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type,
                    offset0: None,
                })?;
            }
            _ => unreachable!("{kind}"),
        }
        Ok(())
    };
    ed.run_op(op_fn(f)).unwrap_or_else(|e| panic!("{kind}: {e}"));
    let table = kind;
    ed.model
        .sql()
        .query_row(&format!("SELECT max(id) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn count(ed: &Editor, kind: &str) -> i64 {
    ed.model
        .sql()
        .query_row(&format!("SELECT count(*) FROM {kind}"), [], |r| r.get(0))
        .unwrap()
}

#[track_caller]
fn spans(ed: &Editor, kind: &str, id: i64, x0: f64, x1: f64) {
    let l = ed.model.line_of(kind, id).unwrap();
    let (a, b) = (l.pts[0].0, l.pts[l.pts.len() - 1].0);
    assert!((a - x0).abs() < 1e-6 && (b - x1).abs() < 1e-6, "{kind}: {a}..{b} is not {x0}..{x1}");
}

fn full(kind: &str) -> f64 {
    if kind == "ramp" {
        6.0
    } else {
        8.0
    }
}

fn tool(op: Op) -> ModTool {
    ModTool::new(op, &[])
}

#[test]
fn split_click_cuts_every_kind_in_one_step() {
    for kind in LINE_KINDS {
        let mut ed = editor();
        let id = make(&mut ed, kind);
        let steps = ed.undo_len();
        let mut t = tool(Op::Split);
        assert_eq!(t.click(&mut ed, v2(2.5, 0.0)), Out::Done, "{kind}");
        assert_eq!(ed.undo_len(), steps + 1, "{kind}");
        spans(&ed, kind, id, 0.0, 2.5);
        assert_eq!(count(&ed, kind), 2, "{kind}");
        ed.undo();
        spans(&ed, kind, id, 0.0, full(kind));
        assert_eq!(count(&ed, kind), 1, "{kind}");
        ed.redo();
        spans(&ed, kind, id, 0.0, 2.5);
        assert_eq!(count(&ed, kind), 2, "{kind}");
    }
}

#[test]
fn split_takes_a_distance_and_a_count() {
    let mut ed = editor();
    let id = make(&mut ed, "beam");
    let mut t = tool(Op::Split);
    "1000".chars().for_each(|c| t.char(c));
    assert_eq!(t.click(&mut ed, v2(7.0, 0.0)), Out::Done);
    spans(&ed, "beam", id, 0.0, 7.0);
    ed.undo();
    let mut t = tool(Op::Split);
    t.opts.parts = 4;
    assert_eq!(t.click(&mut ed, v2(3.0, 0.0)), Out::Done);
    assert_eq!(count(&ed, "beam"), 4);
    ed.undo();
    assert_eq!(count(&ed, "beam"), 1);
}

#[test]
fn offset_click_copies_every_kind_to_the_clicked_side() {
    for kind in LINE_KINDS {
        let mut ed = editor();
        let id = make(&mut ed, kind);
        let mut t = tool(Op::Offset);
        t.opts.dist = 2.0;
        assert_eq!(t.click(&mut ed, v2(3.0, 0.01)), Out::Done, "{kind}");
        assert_eq!(count(&ed, kind), 2, "{kind}");
        spans(&ed, kind, id, 0.0, full(kind));
        let new: i64 = ed
            .model
            .sql()
            .query_row(&format!("SELECT max(id) FROM {kind}"), [], |r| r.get(0))
            .unwrap();
        let y = ed.model.line_of(kind, new).unwrap().pts[0].1;
        assert!((y - 2.0).abs() < 1e-6, "{kind}: {y}");
    }
}

#[test]
fn extend_and_trim_work_between_kinds() {
    for kind in LINE_KINDS {
        let mut ed = editor();
        let id = make(&mut ed, kind);
        let cut = if kind == "ref_plane" { "grid" } else { "ref_plane" };
        add(&mut ed, cut, (4.0, -2.0), (4.0, 2.0), None);
        let mut t = tool(Op::Extend);
        assert_eq!(t.step(), "boundary");
        assert_eq!(t.click(&mut ed, v2(4.0, 1.5)), Out::Nothing, "{kind}");
        assert_eq!(t.step(), "target", "{kind}");
        assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Done, "{kind}");
        spans(&ed, kind, id, 0.0, 4.0);
    }
}

/// The picture before the click is the line the click makes; a refused click shows none.
#[test]
fn extend_shows_every_kind_before_the_click() {
    for kind in LINE_KINDS {
        let mut ed = editor();
        let id = make(&mut ed, kind);
        let cut = if kind == "ref_plane" { "grid" } else { "ref_plane" };
        add(&mut ed, cut, (4.0, -2.0), (4.0, 2.0), None);
        let mut t = tool(Op::Extend);
        t.cursor = v2(1.0, 0.0);
        assert!(t.guides(&ed).is_empty(), "{kind}: nothing picked yet");
        t.click(&mut ed, v2(4.0, 1.5));
        t.cursor = v2(1.0, 0.0);
        let seen = t.guides(&ed);
        let (Some(a), Some(b)) = (seen.first(), seen.last()) else {
            panic!("{kind}: no picture");
        };
        assert!((a.0 - v2(0.0, 0.0)).len() < 1e-6 && (b.1 - v2(4.0, 0.0)).len() < 1e-6, "{kind}: {seen:?}");
        assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Done, "{kind}");
        spans(&ed, kind, id, 0.0, 4.0);
        assert!(t.guides(&ed).is_empty(), "{kind}: it ends on the boundary already");
    }
}

#[test]
fn trim_shows_a_beam_and_a_wall_and_nothing_when_one_is_pinned() {
    let mut ed = editor();
    make(&mut ed, "beam");
    let w = add(&mut ed, "wall", (5.0, 1.0), (5.0, 6.0), None);
    for pinned in [false, true] {
        if pinned {
            ed.run_op(op_fn(move |m| m.pin(&[("wall", w)]).map(|_| ()))).unwrap();
        }
        let mut t = tool(Op::Trim);
        t.click(&mut ed, v2(5.0, 4.0));
        t.cursor = v2(1.0, 0.0);
        let seen = t.guides(&ed);
        assert_eq!(seen.len(), if pinned { 0 } else { 2 }, "{seen:?}");
        if let [wall, beam] = seen.as_slice() {
            let c = v2(5.0, 0.0);
            assert!((wall.0 - c).len() < 1e-6 && (beam.1 - c).len() < 1e-6, "{seen:?}");
        }
    }
}

#[test]
fn a_wall_and_a_beam_meet_at_their_corner() {
    let mut ed = editor();
    let b = make(&mut ed, "beam");
    let w = add(&mut ed, "wall", (5.0, 1.0), (5.0, 6.0), None);
    let steps = ed.undo_len();
    let mut t = tool(Op::Trim);
    assert_eq!(t.click(&mut ed, v2(5.0, 4.0)), Out::Nothing);
    assert_eq!(t.step(), "second");
    assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Done);
    spans(&ed, "beam", b, 0.0, 5.0);
    let (p, _) = axis(&ed, w).unwrap();
    assert!((p - v2(5.0, 0.0)).len() < 1e-6, "{p:?}");
    assert_eq!(ed.undo_len(), steps + 1);
    assert_eq!(t.step(), "first");
}

#[test]
fn align_click_moves_a_line_onto_another() {
    for kind in LINE_KINDS {
        let mut ed = editor();
        let cut = if kind == "ref_plane" { "grid" } else { "ref_plane" };
        add(&mut ed, cut, (0.0, 3.0), (8.0, 3.0), None);
        let id = make(&mut ed, kind);
        let mut t = tool(Op::Align);
        assert_eq!(t.click(&mut ed, v2(2.0, 3.0)), Out::Nothing, "{kind}");
        assert_eq!(t.click(&mut ed, v2(2.0, 0.0)), Out::Done, "{kind}");
        let y = ed.model.line_of(kind, id).unwrap().pts[0].1;
        assert!((y - 3.0).abs() < 1e-6, "{kind}: {y}");
    }
}

#[test]
fn a_click_on_nothing_says_why() {
    let mut ed = editor();
    make(&mut ed, "beam");
    let steps = ed.undo_len();
    for op in [Op::Offset, Op::Trim, Op::Extend, Op::Split, Op::Align] {
        let mut t = tool(op);
        let Out::Refused(why) = t.click(&mut ed, v2(50.0, 50.0)) else {
            panic!("{op:?} is silent");
        };
        assert!(!why.is_empty() && !why.contains("modify_ops."), "{why}");
    }
    assert_eq!(ed.undo_len(), steps);
}

#[test]
fn a_refused_cut_names_the_host_and_changes_nothing() {
    let mut ed = editor();
    let w = add(&mut ed, "wall", (0.0, 0.0), (8.0, 0.0), None);
    let s = add(&mut ed, "strip_footing", (0.0, 0.0), (8.0, 0.0), Some(w));
    let steps = ed.undo_len();
    // a wall wins under the cursor, a selected footing wins over the wall
    ed.selection = vec![crate::editor::structx::sel("strip_footing", s).unwrap()];
    let mut t = tool(Op::Split);
    let Out::Error(why) = t.click(&mut ed, v2(3.0, 0.0)) else {
        panic!("not refused");
    };
    assert!(why.contains(&format!("{w}")) && !why.contains("modify_ops."), "{why}");
    assert_eq!(ed.undo_len(), steps);
    ed.selection.clear();
    assert_eq!(t.click(&mut ed, v2(3.0, 0.0)), Out::Done);
    assert_eq!(count(&ed, "wall"), 2);
}

#[test]
fn every_reason_has_its_text() {
    let keys = [
        "not_line", "hosted", "steel", "load", "rebar", "brace_curved", "brace_out", "curtain_edit",
        "curtain_panel", "rule", "ramp_landing", "vertical", "curved", "already", "no_cross", "at_end",
        "bend", "mep_joined", "mep_tap",
    ];
    for k in keys {
        for ru in [true, false] {
            let key = format!("modify_ops.line.{k}");
            assert_ne!(crate::tr_lang(ru, &key, &[]), key);
        }
    }
}

#[test]
fn a_slab_is_offset_to_the_side_of_the_click() {
    let mut ed = editor();
    let level = ed.level;
    ed.run_op(op_fn(move |m| {
        let layer = LayerSpec {
            material: "C".into(),
            thickness: 0.2,
        };
        let slab_type = m.add_slab_type("S test", &[layer])?;
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        m.add_slab(&SlabSpec {
            level,
            slab_type,
            offset: 0.0,
            outer,
            holes: vec![],
        })
        .map(|_| ())
    }))
    .unwrap();
    let width = |ed: &Editor| {
        let o = selection::outlines(ed, Sel::Slab(ed.slabs[0].id)).remove(0);
        let x = o.iter().map(|p| p.x);
        x.clone().fold(f64::MIN, f64::max) - x.fold(f64::MAX, f64::min)
    };
    let mut t = tool(Op::Offset);
    t.opts.dist = 0.5;
    let steps = ed.undo_len();
    assert_eq!(t.click(&mut ed, v2(3.0, -0.05)), Out::Done);
    assert!((width(&ed) - 7.0).abs() < 1e-6, "{}", width(&ed));
    ed.undo();
    assert_eq!(t.click(&mut ed, v2(3.0, 2.0)), Out::Done);
    assert!((width(&ed) - 5.0).abs() < 1e-6, "{}", width(&ed));
    assert_eq!(ed.undo_len(), steps + 1);
}

/// The preview holds the lines that are no walls too.
#[test]
fn a_trim_of_a_beam_is_shown_before_the_click() {
    let mut ed = editor();
    let b = make(&mut ed, "beam");
    add(&mut ed, "wall", (5.0, 1.0), (5.0, 6.0), None);
    let mut t = tool(Op::Trim);
    t.trial.slack = 60.0;
    t.click(&mut ed, v2(5.0, 4.0));
    t.hover(&ed, v2(1.0, 0.0));
    t.pulse(&mut ed, 0.0, 1);
    t.pulse(&mut ed, 0.3, 2);
    let shown = t.trial.ghost(ed.model.serial(), 2).expect("a preview").to_vec();
    assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Done);
    spans(&ed, "beam", b, 0.0, 5.0);
    let beam = |l: &Vec<V2>| l.len() == 2 && (l[0] - v2(0.0, 0.0)).len() < 1e-6 && (l[1] - v2(5.0, 0.0)).len() < 1e-6;
    assert!(shown.len() == 2 && shown.iter().any(beam), "{shown:?}");
}
