// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use crate::pm::Pm;
use super::*;
use std::f64::consts::PI;

fn at(text: &str, lod: Lod) -> Result<Built, FamilyError> {
    let f = Family::parse(&format!("family T\nparam N number type 5\n{text}\n"))?;
    f.build(&f.resolve(&[], &[])?, lod)
}

fn built(text: &str) -> Built {
    at(text, Lod::Fine).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn refused(text: &str) -> String {
    at(text, Lod::Fine).map(|b| b.volume).unwrap_err().to_string()
}

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} vs {b}");
}

/// Every edge is used once in each direction, and the mesh holds about the stated volume.
#[track_caller]
fn closed(b: &Built) {
    let mut e = std::collections::HashMap::new();
    for t in &b.mesh.triangles {
        for k in 0..3 {
            *e.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    assert!(e.iter().all(|((a, c), n)| *n == 1 && e.get(&(*c, *a)) == Some(&1)), "open edges");
    let p = |i: u32| b.mesh.positions[i as usize];
    let v: f64 = b.mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
    assert!((v / b.volume - 1.0).abs() < 0.02, "mesh {v}, stated {}", b.volume);
}

#[test]
fn arcs_hold_their_exact_area() {
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        let half = at("extrude D poly(0.5m, 0, arc(180deg, 0, 0)) z(0, 2m)", lod).unwrap();
        near(half.volume, PI * 0.25);
        // the same arc through its top
        near(at("extrude D poly(0.5m, 0, via(0, 0.5m, -0.5m, 0)) z(0, 2m)", lod).unwrap().volume, PI * 0.25);
        // clockwise outlines read the same
        near(at("extrude D poly(-0.5m, 0, arc(-180deg, 0, 0)) z(0, 2m)", lod).unwrap().volume, PI * 0.25);
        // half a disc round its axis is a ball
        let ball = at("revolve B poly(0, -0.3m, arc(180deg, 0, 0))", lod).unwrap();
        near(ball.volume, 4.0 / 3.0 * PI * 0.027);
    }
    closed(&built("extrude D poly(0.5m, 0, arc(180deg, 0, 0)) z(0, 2m)"));
    closed(&built("revolve B poly(0, -0.3m, arc(180deg, 0, 0))"));
}

#[test]
fn a_rounded_corner_takes_its_own_radius() {
    // an angle section: root rounded 12 mm, one toe 6 mm
    let b = built("extrude L poly(0, 0, 90mm, 0, corner(90mm, 9mm, 6mm), corner(9mm, 9mm, 12mm), 9mm, 90mm, 0, 90mm) z(0, 1m)");
    let sharp = 0.09 * 0.009 + 0.081 * 0.009;
    near(b.volume, sharp - (1.0 - PI / 4.0) * 0.006f64.powi(2) + (1.0 - PI / 4.0) * 0.012f64.powi(2));
    closed(&b);
    // a radius of 0 is the sharp corner
    near(built("extrude L poly(0, 0, 90mm, 0, corner(90mm, 90mm, 0mm), 0, 90mm) z(0, 1m)").volume, 0.0081);
    let m = refused("extrude L poly(0, 0, 90mm, 0, corner(90mm, 9mm, 20mm), 0, 9mm) z(0, 1m)");
    assert!(m.contains("radius 20.0 mm does not fit its sides, 9.0 mm would"), "{m}");
}

#[test]
fn repeated_points_make_one_outline() {
    // a flight of N steps as one body
    let b = built("extrude Flight poly(0, 0, each(i, N, i * 0.3m, (i + 1) * 0.18m, (i + 1) * 0.3m, (i + 1) * 0.18m), N * 0.3m, 0) z(0, 1.2m) dir(y)");
    near(b.volume, 1.2 * 0.3 * 0.18 * 15.0);
    closed(&b);
    // teeth: arcs repeat too
    let w = built("extrude Wave poly(0, 0, each(i, N, i * 0.1m, 20mm, via(i * 0.1m + 50mm, 70mm, i * 0.1m + 0.1m, 20mm)), N * 0.1m, 0) z(0, 1m)");
    near(w.volume, 5.0 * (0.1 * 0.02 + PI * 0.0025 / 2.0));
    closed(&w);
}

#[test]
fn a_curve_passes_its_points() {
    let b = built("extrude S poly(each(k, 12, smooth(0.5m * cos(k * 30deg), 0.5m * sin(k * 30deg)))) z(0, 1m)");
    assert!((b.volume / (PI * 0.25) - 1.0).abs() < 0.005, "{}", b.volume);
    closed(&b);
    let has = |x: f64, y: f64| b.mesh.positions.iter().any(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9);
    assert!(has(0.5, 0.0) && has(0.0, 0.5) && has(-0.5, 0.0));
    // between straight sides the curve starts at the last corner
    closed(&built("extrude S poly(0, 0, 1m, 0, smooth(0.8m, 0.3m, 0.4m, 0.2m, 0, 0.5m)) z(0, 0.1m)"));
}

#[test]
fn a_path_takes_arcs_curves_and_a_helix() {
    // two turns rising 0.4 m: length of the helix times the section
    let b = built("sweep Coil circle(0, 0, 10mm) path(0.2m, 0, 0, arc(720deg, 0, 0, 0.4m))");
    let len = ((0.2 * 4.0 * PI).powi(2) + 0.16f64).sqrt();
    assert!((b.volume / (PI * 1e-4 * len) - 1.0).abs() < 0.01, "{}", b.volume);
    assert!((b.bbox[1].z - 0.41).abs() < 0.002, "{:?}", b.bbox);
    closed(&b);
    // round the x axis: from +y to +z
    let c = built("sweep Bow circle(0, 0, 10mm) path(0, 0.3m, 0, arc(90deg, 0, 0, x), 0, 0, 0.3m, 0, -0.2m, 0.3m)");
    assert!(c.bbox[1].z > 0.3 && c.bbox[0].y < -0.19, "{:?}", c.bbox);
    closed(&c);
    closed(&built("sweep Hose circle(0, 0, 10mm) path(0, 0, 0, smooth(0.2m, 0, 0.1m, 0.4m, 0.1m, 0, 0.6m, 0, 0.2m))"));
    closed(&built("sweep Rail circle(0, 0, 10mm) path(0, 0, 0, corner(0, 0, 1m, 0.1m), corner(1m, 0, 1m, 0.2m), 1m, 1m, 1m)"));
}

#[test]
fn a_regular_polygon_by_its_flats() {
    let b = built("extrude Nut ngon(0, 0, 24mm, 6) z(0, 10mm)");
    near(b.volume, 3f64.sqrt() / 2.0 * 0.024 * 0.024 * 0.01);
    near(b.bbox[0].y, -0.012);
    near(b.bbox[1].x, 0.012 / (PI / 6.0).cos_p());
    let sq = built("extrude Post ngon(0, 0, 0.1m, 4) z(0, 1m) round(5mm)");
    near(sq.bbox[1].x, 0.05);
    near(sq.bbox[1].y, 0.05);
    assert!(refused("extrude Nut ngon(0, 0, 24mm, 2) z(0, 10mm)").contains("3 to 200 sides"));
}

#[test]
fn symbols_draw_the_same_lines() {
    let b = built("extrude P rect(0, 0, 1m, 1m) z(0, 1m)\nsymbol loop(each(k, 16, smooth(0.4m * cos(k * 22.5deg), 0.2m * sin(k * 22.5deg))))");
    let r: Vec<f64> = b.plan.iter().skip(4).map(|(a, _)| (a.x / 0.4).hypot_p(a.y / 0.2)).collect();
    assert!(r.len() > 60 && r.iter().all(|r| (r - 1.0).abs() < 0.01), "{r:?}");
}

#[test]
fn plain_outlines_are_read_as_before() {
    let f = Family::parse("family T\nextrude A poly(0, 0, 1m, 0, 1m, 1m) z(0, 1m)\nsymbol poly(0, 0, 1m, 0)").unwrap();
    assert!(matches!(&f.solids[0].shape, Shape::Extrude { profile: Profile::Poly(p), .. } if p.len() == 3));
    assert!(matches!(&f.symbols[0].shape, SymShape::Poly(p, false) if p.len() == 2));
}

#[test]
fn refusals_say_how_the_word_goes() {
    let is = |t: &str, want: &str| {
        let m = refused(t);
        assert!(m.contains(want), "{t}: {m}");
    };
    is("extrude A poly(arc(90deg, 0, 0), 1m, 0) z(0, 1m)", "starts with a point");
    is("extrude A poly(0, 0, 1m, arc(90deg, 0, 0)) z(0, 1m)", "groups of 2 values");
    is("extrude A poly(0, 0, arc(90deg, 0)) z(0, 1m)", "arc(angle, cx, cy)");
    is("extrude A poly(0, 0, 1m, 0, arc(90deg, 1m, 0)) z(0, 1m)", "starts on its own centre");
    is("extrude A poly(0, 0, 1m, 0, via(1m, 1m)) z(0, 1m)", "via(mx, my, x, y)");
    is("extrude A poly(0, 0, each(i, N, i * 1m)) z(0, 1m)", "groups of 2 values");
    is("extrude A poly(0, 0, each(i, 0.5, i * 1m, 0)) z(0, 1m)", "whole number");
    is("extrude A poly(0, 0, each(N, 3, N * 1m, 0)) z(0, 1m)", "name N is taken");
    is("extrude A poly(0, 0, each(i, 1900, i * 1mm, 0), each(j, 900, j * 1mm, 1m)) z(0, 1m)", "more than 2000 points");
    is("sweep A circle(0, 0, 1mm) path(1m, 0, 0, arc(360deg * 400, 0, 0, 1m))", "more than 2000 points");
}

#[test]
fn any_outline_is_a_plan_symbol_and_repeats() {
    let plan = |t: &str| {
        let f = Family::parse(&format!("family S\nextrude A rect(0, 0, 1m, 1m) z(0, 1m) show(3d, coarse, medium, fine)\n{t}\n")).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap().plan
    };
    let none = plan("").len();
    let hex = plan("symbol ngon(0, 0, 200mm, 6)");
    assert_eq!(hex.len() - none, 6);
    assert_eq!(plan("symbol frame(0, 0, 1m, 1m, 50mm)").len() - none, 8);
    assert_eq!(plan("symbol ngon(0, 0, 200mm, 6) array(3, 1m, 0, 0)").len() - none, 18);
    // an ellipse keeps its two widths
    let wide = plan("symbol ellipse(5m, 5m, 1m, 0.5m)").iter().map(|l| l.0.x).fold(0.0, f64::max);
    assert!((wide - 6.0).abs() < 1e-6, "{wide}");
    let m = Family::parse("family S\nsymbol blob(0, 0)\n").map(|_| ()).unwrap_err().to_string();
    assert!(m.contains("unknown symbol blob()") && m.contains("ellipse"), "{m}");
}
