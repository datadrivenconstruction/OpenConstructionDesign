// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which family bodies leave as analytic faces, and that the rest say they do not.

use super::*;
use crate::exact::{volume, Curve, FaceKind};
use std::f64::consts::PI;

fn export(body: &str) -> (Doc, Vec<String>, String) {
    let text = format!("family Part\ncategory generic\n{body}\n");
    let f = Family::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let (step, notes) = step_with_notes(&f, None, Schema::Ap242, Units::Millimetre).unwrap();
    let (doc, warns) = crate::step::read_exact(step.as_bytes()).unwrap();
    assert!(warns.is_empty(), "{warns:?}");
    (doc, notes, step)
}

fn count(doc: &Doc, k: FaceKind) -> usize {
    doc.parts[0].body.histogram().get(&k).copied().unwrap_or(0)
}

/// One analytic body of the volume `want` (m3) with exactly these faces, closed.
fn analytic(body: &str, want: f64, faces: [usize; 4]) -> Doc {
    let (doc, notes, _) = export(body);
    assert!(notes.is_empty(), "{body}: {notes:?}");
    assert_eq!(doc.parts.len(), 1, "{body}");
    let b = &doc.parts[0].body;
    b.check().unwrap();
    assert!(b.closed, "{body}");
    let got = [FaceKind::Plane, FaceKind::Cylinder, FaceKind::Cone, FaceKind::Torus].map(|k| count(&doc, k));
    assert_eq!(got, faces, "{body}: {:?}", b.histogram());
    let v = volume(b).unwrap();
    assert!((v - want).abs() <= 1e-8 * want, "{body}: {v} vs {want}");
    doc
}

const BOX: &str = "extrude Box rect(0, 0, 100mm, 60mm) z(0, 20mm)";
const V: f64 = 0.1 * 0.06 * 0.02;

#[test]
fn drilled_holes_leave_as_cylinders_with_true_circles() {
    // through: two half cylinders, their edges circles of the drill radius
    let through = format!("{BOX}\nextrude Hole circle(30mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box)");
    let doc = analytic(&through, V - PI * 0.005 * 0.005 * 0.02, [6, 2, 0, 0]);
    let circles = doc.parts[0].body.edges.iter().filter(|e| matches!(e.curve, Curve::Circle { r, .. } if (r - 0.005).abs() < 1e-12)).count();
    assert_eq!(circles, 4);
    // blind: a floor face more
    let blind = format!("{BOX}\nextrude Hole circle(30mm, 30mm, 5mm) z(8mm, 21mm) void cuts(Box)");
    analytic(&blind, V - PI * 0.005 * 0.005 * 0.012, [7, 2, 0, 0]);
    // across the body, into a side face
    let cross = format!("{BOX}\nextrude Hole circle(30mm, 10mm, 4mm) x(-1mm, 101mm) void cuts(Box)");
    analytic(&cross, V - PI * 0.004 * 0.004 * 0.1, [6, 2, 0, 0]);
    let along_y = format!("{BOX}\nextrude Hole circle(30mm, 10mm, 4mm) y(-1mm, 61mm) void cuts(Box)");
    analytic(&along_y, V - PI * 0.004 * 0.004 * 0.06, [6, 2, 0, 0]);
    // a pattern of them
    let two = format!("{BOX}\nextrude Hole circle(20mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box) array(3, 30mm, 0, 0)");
    analytic(&two, V - 3.0 * PI * 0.005 * 0.005 * 0.02, [6, 6, 0, 0]);
}

#[test]
fn countersinks_and_counterbores_leave_as_cones_and_stacked_cylinders() {
    let through = "extrude Hole circle(30mm, 30mm, 3mm) z(-1mm, 21mm) void cuts(Box)";
    let r = 0.003;
    // 3 mm bore with a countersink from 6 mm down to it over 3 mm
    let sink = format!("{BOX}\n{through}\nblend Sink circle(30mm, 30mm, 3mm) circle(30mm, 30mm, 6mm) z(17mm, 20mm) void cuts(Box)");
    let frustum = PI * 0.003 / 3.0 * (0.006 * 0.006 + 0.006 * r + r * r);
    analytic(&sink, V - PI * r * r * 0.017 - frustum, [6, 2, 2, 0]);
    let bore = format!("{BOX}\n{through}\nextrude Seat circle(30mm, 30mm, 6mm) z(15mm, 20mm) void cuts(Box)");
    analytic(&bore, V - PI * r * r * 0.015 - PI * 0.006 * 0.006 * 0.005, [7, 4, 0, 0]);
}

#[test]
fn pockets_round_bodies_and_arcs_are_analytic() {
    let pocket = format!("{BOX}\nextrude Pocket rect(10mm, 10mm, 40mm, 30mm) z(12mm, 20mm) void cuts(Box)");
    analytic(&pocket, V - 0.03 * 0.02 * 0.008, [11, 0, 0, 0]);
    let slot = format!("{BOX}\nextrude Slot poly(20mm, 20mm, 60mm, 20mm, arc(180deg, 60mm, 25mm), 20mm, 30mm, arc(180deg, 20mm, 25mm)) z(-1mm, 21mm) void cuts(Box)");
    analytic(&slot, V - (0.04 * 0.01 + PI * 0.005 * 0.005) * 0.02, [8, 2, 0, 0]);
    let disc = "extrude Disc circle(0, 0, 40mm) z(0, 10mm)\nextrude Bolt circle(30mm, 0, 4mm) z(-1mm, 11mm) void cuts(Disc) polar(4, 0, 0, 360deg)";
    analytic(disc, PI * (0.04 * 0.04 - 4.0 * 0.004 * 0.004) * 0.01, [2, 10, 0, 0]);
    let turned = "revolve Bush rect(5mm, 0, 20mm, 30mm) axis(0, 0) angle(360deg) z";
    let (doc, notes, step) = export(turned);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(count(&doc, FaceKind::Cylinder) >= 2 && step.contains("CYLINDRICAL_SURFACE"));
    let v = volume(&doc.parts[0].body).unwrap();
    assert!((v - PI * (0.02 * 0.02 - 0.005 * 0.005) * 0.03).abs() < 1e-12, "{v}");
}

#[test]
fn what_has_no_exact_form_is_faceted_and_says_so() {
    // open at a side, overlapping each other, breaking a wall, and a rounded body
    for body in [
        format!("{BOX}\nextrude Notch rect(-5mm, 20mm, 10mm, 40mm) z(-1mm, 21mm) void cuts(Box)"),
        format!("{BOX}\nextrude A circle(30mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box)\nextrude B circle(36mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box)"),
        format!("{BOX}\nextrude A circle(3mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box)"),
        format!("{BOX}\nextrude A circle(30mm, 30mm, 5mm) z(-1mm, 21mm) void cuts(Box)\nextrude B circle(30mm, 10mm, 4mm) x(-1mm, 101mm) void cuts(Box)"),
        "extrude Soft rect(0, 0, 100mm, 60mm) z(0, 20mm) round(3mm)".to_string(),
    ] {
        let (doc, notes, step) = export(&body);
        assert_eq!(notes.len(), 1, "{body}: {notes:?}");
        assert!(notes[0].contains("faceted"), "{notes:?}");
        assert!(!step.contains("CYLINDRICAL_SURFACE"), "{body}");
        assert!(count(&doc, FaceKind::Cylinder) == 0, "{body}");
    }
}

#[test]
fn an_exact_body_that_lost_a_cut_is_refused() {
    // the hole is 1.6 cm3 of a 20 litre plate
    let def = "family Part\ncategory generic\nextrude Box rect(0, 0, 1m, 1m) z(0, 20mm)\n\
        extrude Hole circle(0.5m, 0.5m, 5mm) z(0, 20mm) void\n";
    let f = Family::parse(def).unwrap();
    let (_, values) = values_of(&f, None).unwrap();
    let mesh = &bodies(&f, &values).unwrap()[0].mesh;
    let r = f.resolve(&values, &[]).unwrap();
    let mut d = f.brep_forms(&r, Lod::Fine).unwrap().remove(0).form.unwrap();
    verified(&drill::drilled(&d).unwrap(), mesh).unwrap();
    d.cuts.clear();
    let e = verified(&drill::drilled(&d).unwrap(), mesh).unwrap_err();
    assert!(e.contains("volume"), "{e}");
}
