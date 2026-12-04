// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cut timber joints as connections: a rafter's birdsmouth on its plate and a beam's notch over a
//! post give the member the cut body and a net volume, follow the supporting member when it
//! moves, and leave with the connection (one undo step each).

use ddc_geom::member::Shape;
use ddc_geom::steel::{ConnKind, Params};
use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, Model, SteelConnSpec};

fn near(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-7, "{what}: {a} vs {b}");
}

fn beam(level: i64, t: i64, a: (f64, f64, f64), b: (f64, f64, f64)) -> BeamSpec {
    BeamSpec {
        level,
        member_type: t,
        a,
        b,
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    }
}

fn conn(level: i64, kind: ConnKind, members: [(&str, i64); 2]) -> SteelConnSpec {
    SteelConnSpec {
        level,
        kind,
        members: members.iter().map(|(k, i)| (k.to_string(), *i)).collect(),
        params: Params::default(),
    }
}

/// Plate along x with its top at z 3.0; a rafter rising with y that dips 30 mm below the plate
/// top at the plate's outer face.
fn roof() -> (Model, i64, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let pt = m.add_member_type("plate 100x140", &Shape::Rect { b: 0.1, h: 0.14 }, "C24 timber").unwrap();
    let rt = m.add_member_type("rafter 60x160", &Shape::Rect { b: 0.06, h: 0.16 }, "C24 timber").unwrap();
    let plate = m.add_beam(&beam(l0, pt, (-3.0, 0.0, 2.93), (3.0, 0.0, 2.93))).unwrap();
    let on_face = 3.0 - 0.03 + 0.08 * 1.25f64.sqrt();
    let z = on_face - 0.5 * 0.95;
    let rafter = m.add_beam(&beam(l0, rt, (0.0, -1.0, z), (0.0, 3.0, z + 2.0))).unwrap();
    (m, l0, plate, rafter, pt)
}

#[test]
fn birdsmouth_cuts_the_rafter_follows_the_plate_and_goes_with_undo() {
    let (mut m, l0, plate, rafter, pt) = roof();
    let gross = 0.06 * 0.16 * 20.0f64.sqrt();
    let q = m.beam_quantities(rafter).unwrap();
    near(q.volume, gross, "uncut volume");
    near(q.cut, 0.0, "uncut");

    let id = m.add_steel_conn(&conn(l0, ConnKind::Birdsmouth, [("beam", rafter), ("beam", plate)])).unwrap();
    assert!(m.steel_conn_parts(id).unwrap().is_empty(), "a cut has no parts");
    // seat and heel: a triangle 60 mm along the plate's width and 30 mm high, across the 60 mm rafter
    let cut = 0.5 * 0.06 * 0.03 * 0.06;
    let q = m.beam_quantities(rafter).unwrap();
    near(q.cut, cut, "cut");
    near(q.volume, gross - cut, "net volume");
    near(m.member_mesh("beam", rafter).unwrap().volume(), gross - cut, "the body is cut");
    near(m.beam_quantities(plate).unwrap().cut, 0.0, "the plate keeps its body");

    // the plate sinks 20 mm: the seat gets shallower, the cut follows
    let mut p = m.beam(plate).unwrap();
    p.a.2 -= 0.02;
    p.b.2 -= 0.02;
    m.update_beam(plate, &p).unwrap();
    let less = 0.5 * 0.02 * 0.01 * 0.06;
    near(m.beam_quantities(rafter).unwrap().cut, less, "cut after the move");
    near(m.member_mesh("beam", rafter).unwrap().volume(), gross - less, "body after the move");

    // far below the rafter nothing is left to cut: the connection says so and the member is whole
    p.a.2 -= 0.2;
    p.b.2 -= 0.2;
    m.update_beam(plate, &p).unwrap();
    near(m.beam_quantities(rafter).unwrap().cut, 0.0, "no overlap");
    near(m.member_mesh("beam", rafter).unwrap().volume(), gross, "whole body");
    let r = m.steel_conn_report(id).unwrap();
    assert!(r.error.as_deref().is_some_and(|e| e.contains("nothing to cut")), "{:?}", r.error);
    m.undo().unwrap();
    near(m.beam_quantities(rafter).unwrap().cut, less, "undo of the move");

    // deleting the connection gives the rafter its body back, undo cuts it again
    m.delete_steel_conn(id).unwrap();
    near(m.beam_quantities(rafter).unwrap().cut, 0.0, "deleted");
    near(m.member_mesh("beam", rafter).unwrap().volume(), gross, "deleted body");
    m.undo().unwrap();
    near(m.beam_quantities(rafter).unwrap().cut, less, "undo of the delete");

    // a section edit of the rafter changes the cut too: a 20 mm deeper section lowers its underside
    let deeper = m.add_member_type("rafter 60x180", &Shape::Rect { b: 0.06, h: 0.18 }, "C24 timber").unwrap();
    let mut r = m.beam(rafter).unwrap();
    r.member_type = deeper;
    m.update_beam(rafter, &r).unwrap();
    assert!(m.beam_quantities(rafter).unwrap().cut > less, "deeper rafter, deeper seat");
    let _ = pt;
}

#[test]
fn beam_notch_takes_the_post_head_out_of_the_beam() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let post_t = m.add_member_type("post 140", &Shape::Rect { b: 0.14, h: 0.14 }, "C24 timber").unwrap();
    let beam_t = m.add_member_type("beam 160x240", &Shape::Rect { b: 0.16, h: 0.24 }, "C24 timber").unwrap();
    let post = m
        .add_column(&ColumnSpec {
            level: l0,
            top_level: None,
            member_type: post_t,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset: 2.95,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    let b = m.add_beam(&beam(l0, beam_t, (-2.0, 0.0, 3.0), (2.0, 0.0, 3.0))).unwrap();
    let id = m.add_steel_conn(&conn(l0, ConnKind::BeamNotch, [("beam", b), ("column", post)])).unwrap();
    // the post head stands 70 mm into the beam over its own 140 x 140 section
    let cut = 0.14 * 0.14 * 0.07;
    let q = m.beam_quantities(b).unwrap();
    near(q.cut, cut, "notch");
    near(q.volume, 0.16 * 0.24 * 4.0 - cut, "net volume");
    near(m.column_quantities(post).unwrap().cut, 0.0, "the post is whole");
    m.undo().unwrap();
    near(m.beam_quantities(b).unwrap().cut, 0.0, "undone");
    assert!(m.steel_conns().unwrap().iter().all(|(i, _)| *i != id));
}
