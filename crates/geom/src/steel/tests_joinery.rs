// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Typed topology and families on steel, timber, concrete and mixed member pairs: the proposal
//! names the expected family, the detail builds with its parts and passes its spacing, edge
//! and clash rules; a deliberately bad layout gives a finding with a hint.

use super::check::{check, Rule};
use super::joinery::{propose, propose_base, Joined, Mat, Topo};
use super::tests::{bar, col, heb200, ipe300, sound};
use super::*;
use crate::math::v3;
use crate::member::Shape;

fn rect(b: f64, h: f64) -> Shape {
    Shape::Rect { b, h }
}

fn j(m: &Member, mat: Mat, column: bool, brace: bool) -> Joined<'_> {
    Joined { m, mat, column, brace }
}

/// Proposes for the pair, checks topology and family, builds in the proposed order.
fn via(a: Joined, b: Joined, topo: Topo, kind: ConnKind) -> Conn {
    let p = propose(&a, &b).expect("members meet");
    assert_eq!((p.topo, p.kind), (topo, Some(kind)), "{}", p.reason);
    let ms = [a.m, b.m];
    let ordered: Vec<Member> = p.order.iter().map(|i| ms[*i].clone()).collect();
    sound(kind, &ordered, &p.params)
}

fn count(c: &Conn, r: Role) -> usize {
    c.parts.iter().filter(|p| p.role == r).count()
}

#[test]
fn steel_beam_to_column_fin_and_end_plate() {
    let c = col(0.0, 0.0, 0.0, 4.0, heb200());
    let b = bar(v3(0.1, 0.0, 3.0), v3(4.0, 0.0, 3.0), ipe300(), false);
    let fin = via(j(&c, Mat::Steel, true, false), j(&b, Mat::Steel, false, false), Topo::EndToFace, ConnKind::Pinned);
    assert!(count(&fin, Role::Plate) >= 1 && !fin.bolts.is_empty() && count(&fin, Role::Weld) > 0);
    let p = Params::parse("variant=end_plate").unwrap();
    let ep = sound(ConnKind::Pinned, &[c, b], &p);
    assert!(count(&ep, Role::Plate) == 1 && ep.bolts.len() >= 4);
}

#[test]
fn steel_column_base_plate_with_anchors() {
    let c = col(0.0, 0.0, 0.0, 4.0, heb200());
    let p = propose_base(&j(&c, Mat::Steel, true, false));
    assert_eq!((p.topo, p.kind), (Topo::Base, Some(ConnKind::BasePlate)));
    let b = sound(ConnKind::BasePlate, &[c], &p.params);
    assert!(b.bolts.iter().filter(|x| x.1.anchor).count() >= 4);
    let rc = col(0.0, 0.0, 0.0, 4.0, rect(0.4, 0.4));
    assert_eq!(propose_base(&j(&rc, Mat::Concrete, true, false)).topo, Topo::Embedded);
}

#[test]
fn steel_bracing_gusset() {
    let c = col(0.0, 0.0, 0.0, 6.0, heb200());
    let br = bar(v3(0.0, 0.0, 3.0), v3(0.0, 6.0, 0.0), Shape::Pipe { d: 0.0889, t: 0.004 }, false);
    let g = via(j(&c, Mat::Steel, true, false), j(&br, Mat::Steel, false, true), Topo::Bracing, ConnKind::BracingGusset);
    assert!(count(&g, Role::Gusset) >= 1 && !g.bolts.is_empty());
}

#[test]
fn timber_beam_on_post_with_bracket_and_screws() {
    let post = col(0.0, 0.0, 0.0, 3.0, rect(0.16, 0.16));
    let beam = bar(v3(-2.0, 0.0, 3.006 + 0.12), v3(2.0, 0.0, 3.006 + 0.12), rect(0.12, 0.24), false);
    let c = via(j(&post, Mat::Timber, true, false), j(&beam, Mat::Timber, false, false), Topo::Bearing, ConnKind::PostCap);
    assert_eq!(count(&c, Role::Cleat), 4, "two beam flaps, two post flaps");
    assert!(count(&c, Role::Screw) >= 8 && c.pins.len() == count(&c, Role::Screw));
    assert!(c.parts.iter().filter(|p| p.role == Role::Screw).all(|p| p.material.contains("wood screw")));
}

#[test]
fn timber_rafter_to_ridge_half_lap() {
    let ridge = bar(v3(-3.0, 0.0, 5.0), v3(3.0, 0.0, 5.0), rect(0.12, 0.2), false);
    let rafter = bar(v3(0.0, -4.0, 2.6), v3(0.0, 0.4, 5.24), rect(0.08, 0.2), false);
    let c = via(j(&ridge, Mat::Timber, false, false), j(&rafter, Mat::Timber, false, false), Topo::Crossing, ConnKind::HalfLap);
    assert_eq!(c.bolts.len(), 1);
    assert!(c.notes.iter().any(|n| n.contains("halve")));
}

#[test]
fn concrete_beam_column_dowels_on_top_and_on_a_corbel() {
    let c = col(0.0, 0.0, 0.0, 3.0, rect(0.4, 0.4));
    let b = bar(v3(-3.0, 0.0, 3.01 + 0.25), v3(3.0, 0.0, 3.01 + 0.25), rect(0.3, 0.5), false);
    let top = via(j(&c, Mat::Concrete, true, false), j(&b, Mat::Concrete, false, false), Topo::Bearing, ConnKind::DowelSeat);
    assert_eq!(count(&top, Role::Dowel), 2);
    assert_eq!(count(&top, Role::Packer), 1);
    let tall = col(0.0, 0.0, 0.0, 5.0, rect(0.4, 0.4));
    let side = bar(v3(0.2, 0.0, 3.5), v3(6.0, 0.0, 3.5), rect(0.3, 0.5), false);
    let cb = via(j(&tall, Mat::Concrete, true, false), j(&side, Mat::Concrete, false, false), Topo::EndToFace, ConnKind::DowelSeat);
    assert_eq!(count(&cb, Role::Corbel), 1);
    assert!(count(&cb, Role::Dowel) >= 1);
}

#[test]
fn mixed_timber_beam_on_steel_column() {
    let c = col(0.0, 0.0, 0.0, 4.0, heb200());
    let b = bar(v3(0.1, 0.0, 3.0), v3(4.0, 0.0, 3.0), rect(0.14, 0.28), false);
    let k = via(j(&c, Mat::Steel, true, false), j(&b, Mat::Timber, false, false), Topo::EndToFace, ConnKind::BeamBracket);
    assert!(count(&k, Role::Weld) >= 2, "welded to the steel column");
    assert!(count(&k, Role::Screw) >= 8, "screwed into the timber");
}

#[test]
fn timber_bracket_on_concrete_uses_screw_anchors() {
    let c = col(0.0, 0.0, 0.0, 4.0, rect(0.4, 0.4));
    let b = bar(v3(0.2, 0.0, 3.0), v3(4.0, 0.0, 3.0), rect(0.14, 0.28), false);
    let k = via(j(&c, Mat::Concrete, true, false), j(&b, Mat::Timber, false, false), Topo::EndToFace, ConnKind::BeamBracket);
    assert!(k.parts.iter().any(|p| p.material.contains("concrete screw anchor")));
}

#[test]
fn bad_spacing_gives_a_finding_with_a_hint() {
    let post = col(0.0, 0.0, 0.0, 3.0, rect(0.16, 0.16));
    let beam = bar(v3(0.08, 0.0, 2.5), v3(3.0, 0.0, 2.5), rect(0.12, 0.24), false);
    let ok = Params::parse("mat=timber,timber").unwrap();
    sound(ConnKind::MortiseTenon, &[post.clone(), beam.clone()], &ok);
    // a 40 mm peg is too near the post face for its 2d edge distance
    let bad = Params::parse("mat=timber,timber;pin=40").unwrap();
    let c = build(ConnKind::MortiseTenon, &[post.clone(), beam], &bad).unwrap();
    let f = check(&c, &[post, bar(v3(0.08, 0.0, 2.5), v3(3.0, 0.0, 2.5), rect(0.12, 0.24), false)]);
    let hit = f.iter().find(|x| x.rule == Rule::TimberEdge).expect("edge finding");
    assert!(hit.rule.is_error() && !hit.rule.hint().is_empty(), "{f:?}");
}

#[test]
fn mat_params_round_trip_and_material_names_classify() {
    let p = Params::parse("mat=steel,timber;pin=8").unwrap();
    assert_eq!(Params::parse(&p.text()).unwrap(), p);
    assert_eq!(Mat::of_material("GL24h glulam"), Mat::Timber);
    assert_eq!(Mat::of_material("Concrete C30/37"), Mat::Concrete);
    assert_eq!(Mat::of_material("S355"), Mat::Steel);
}
