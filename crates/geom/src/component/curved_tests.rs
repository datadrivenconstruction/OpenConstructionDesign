// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Curved sweeps: arcs, bulges, splines, helices, twist, scale, end outlines and closed paths.
use super::build::curved::chord_segments;
use super::*;
use std::f64::consts::PI;

fn built(body: &str, lod: Lod) -> Result<Built, String> {
    let f = Family::parse(&format!("family S\n{body}\n")).map_err(|e| e.to_string())?;
    let r = f.resolve(&[], &[]).map_err(|e| e.to_string())?;
    f.build(&r, lod).map_err(|e| e.to_string())
}

/// Reported volume and the volume of the mesh itself.
fn vols(body: &str, lod: Lod) -> (f64, f64) {
    let b = built(body, lod).unwrap_or_else(|e| panic!("{body}: {e}"));
    let p = &b.mesh.positions;
    let mesh = b.mesh.triangles.iter().map(|t| {
        let [a, b, c] = t.map(|i| p[i as usize]);
        a.dot(b.cross(c))
    });
    (b.volume, mesh.sum::<f64>() / 6.0)
}

fn rel(a: f64, b: f64, tol: f64) {
    assert!(
        (a - b).abs() <= tol * b.abs(),
        "{a} vs {b} (off {:.5} %)",
        100.0 * (a - b) / b
    );
}

fn err(body: &str) -> String {
    match built(body, Lod::Medium) {
        Ok(_) => panic!("{body} built"),
        Err(e) => e,
    }
}

#[test]
fn a_bent_pipe_on_an_arc_has_pappus_volume_at_every_level() {
    // a quarter arc of radius 300 mm about (300, 0, 0) in the xz plane, through its middle
    let (c, s) = (300.0 - 300.0 * (PI / 4.0).cos(), 300.0 * (PI / 4.0).sin());
    let path = format!("path(0,0,0, {c}mm,0,{s}mm, 300mm,0,300mm) curve(arc)");
    let (a, sweep_r) = (PI * 0.02f64.powi(2), 0.3);
    for (lod, chords) in [(Lod::Coarse, 0.01), (Lod::Medium, 2e-3), (Lod::Fine, 5e-4)] {
        let (v, _) = vols(&format!("sweep P circle(0, 0, 20mm) {path}"), lod);
        rel(v, a * sweep_r * PI / 2.0, 1e-6);
        // an outline off the path: the centroid travels the shorter arc (u points to the centre);
        // the mesh of a straight-sided outline only differs by its chords
        let (v, mesh) = vols(&format!("sweep P rect(5mm, -10mm, 25mm, 10mm) {path}"), lod);
        rel(v, 0.02 * 0.02 * (sweep_r - 0.015) * PI / 2.0, 1e-6);
        rel(mesh, v, chords);
    }
}

#[test]
fn a_helix_spring_is_smooth_closed_and_measured() {
    let b = built(
        "sweep Spring circle(0, 0, 5mm) coil(40mm, 20mm, 5)",
        Lod::Medium,
    )
    .unwrap();
    assert!(b.mesh.is_watertight());
    let len = 5.0 * ((2.0 * PI * 0.04f64).powi(2) + 0.02f64.powi(2)).sqrt();
    rel(b.volume, PI * 0.005f64.powi(2) * len, 1e-6);
    let [lo, hi] = b.bbox;
    rel(hi.z - lo.z, 0.1 + 0.01, 0.01);
    rel(hi.x - lo.x, 0.09, 0.01);
    // left hand and a moved axis
    let (v, mesh) = vols(
        "sweep S rect(-4mm, -4mm, 4mm, 4mm) coil(40mm, 20mm, -2.5, 1m, 0, 0)",
        Lod::Fine,
    );
    rel(v, 64e-6 * len / 2.0, 1e-6);
    rel(mesh, v, 2e-3);
    assert!(err("sweep S circle(0, 0, 5mm) coil(40mm, 8mm, 5)").contains("coils would overlap"));
    assert!(err("sweep S circle(0, 0, 5mm) coil(0mm, 20mm, 5)").contains("radius must be above 0"));
    assert!(err("sweep S circle(0, 0, 5mm) coil(40mm, 20mm, 0)").contains("turns"));
}

#[test]
fn a_spline_handle_is_smooth_and_its_volume_matches_the_fine_mesh() {
    // over the top: the tangent passes vertical and horizontal, the section must not flip
    let h = "sweep Handle circle(0, 0, 8mm) path(-92mm,0,40mm, -125mm,0,60mm, -140mm,0,100mm, -125mm,0,145mm, -92mm,0,165mm) curve(spline)";
    let b = built(h, Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight());
    let h = h.replace(
        "circle(0, 0, 8mm)",
        "poly(-6mm,-6mm, 6mm,-6mm, 6mm,6mm, -6mm,6mm)",
    );
    let (v, mesh) = vols(&h, Lod::Fine);
    rel(mesh, v, 2e-3);
    // a handle in 3D whose path climbs straight up and turns twice
    let h = "sweep H rect(-10mm, -4mm, 10mm, 4mm) path(0,0,0, 0,0,200mm, 100mm,0,300mm, 100mm,150mm,300mm, 0,150mm,450mm) curve(spline)";
    let (v, mesh) = vols(h, Lod::Fine);
    rel(mesh, v, 2e-3);
}

#[test]
fn coarse_paths_stay_under_the_smooth_shading_angle() {
    for (r, th, tol) in [
        (0.3, PI / 2.0, 0.002),
        (5.0, PI, 0.0005),
        (0.01, 2.0 * PI, 0.0001),
        (1.0, 0.1, 0.002),
    ] {
        let n = chord_segments(r, th, tol);
        let step = th / n as f64;
        assert!(step <= 20f64.to_radians() + 1e-12, "{r} {th}: {n}");
        assert!(
            r * (1.0 - (step / 2.0).cos()) <= tol + 1e-12,
            "{r} {th}: sag"
        );
    }
    assert_eq!(chord_segments(0.0, 1.0, 0.001), 1);
    assert_eq!(chord_segments(f64::NAN, 1.0, 0.001), 1);
}

#[test]
fn a_tapered_twisted_or_blended_section_has_its_exact_volume() {
    // straight: prismatoid volumes, independent of the level of detail
    let a = 0.04 * 0.02;
    let (v, mesh) = vols(
        "sweep T rect(-20mm, -10mm, 20mm, 10mm) path(0,0,0, 1m,0,0) scale(0.5)",
        Lod::Coarse,
    );
    rel(v, a * (1.0 + 0.5 + 0.25) / 3.0, 1e-9);
    rel(mesh, v, 1e-9);
    let (v, _) = vols(
        "sweep T rect(-20mm, -10mm, 20mm, 10mm) rect(-10mm, -10mm, 10mm, 10mm) path(0,0,0, 1m,0,0)",
        Lod::Coarse,
    );
    rel(v, (a + 4.0 * 0.03 * 0.02 + 0.02 * 0.02) / 6.0, 1e-9);
    let (v, _) = vols(
        "sweep T rect(-20mm, -10mm, 20mm, 10mm) path(0,0,0, 1m,0,0) twist(90deg)",
        Lod::Medium,
    );
    rel(v, a, 1e-9);
    // a tapered curved arm: a quarter bend with the section shrinking to 60 %
    let arm = "sweep Arm rrect(-15mm, -25mm, 15mm, 25mm, 5mm) path(0,0,0, 0,0,300mm, 200mm,0,500mm) bulge(0, -0.41421356) up(0, 1, 0) scale(0.6)";
    let b = built(arm, Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight());
    let (v, mesh) = vols(arm, Lod::Fine);
    rel(mesh, v, 3e-3);
    // a round outline blended into a square one: matched point by point along their bearings
    let blend = "sweep T circle(0, 0, 10mm) rect(-10mm, -10mm, 10mm, 10mm) path(0,0,0, 1m,0,0)";
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        assert!(built(blend, lod).unwrap().mesh.is_watertight(), "{lod:?}");
    }
    let (v, mesh) = vols(blend, Lod::Fine);
    assert!(v > PI * 1e-4 && v < 4e-4, "{v} between the circle and the square prisms");
    // exact: the radius at bearing t runs linearly from the circle's to the square's
    let n = 36_000;
    let area = |u: f64| {
        (0..n)
            .map(|k| {
                let t = (k as f64 + 0.5) / n as f64 * 2.0 * PI;
                let d = 0.01 / t.cos().abs().max(t.sin().abs());
                let rho = (1.0 - u) * 0.01 + u * d;
                0.5 * rho * rho * 2.0 * PI / n as f64
            })
            .sum::<f64>()
    };
    // A(u) is quadratic in u: Simpson is exact
    let exact = (area(0.0) + 4.0 * area(0.5) + area(1.0)) / 6.0;
    rel(v, exact, 5e-3);
    rel(mesh, exact, 5e-3);
    // a solid outline does not blend into a hollow one
    let e = err("sweep T circle(0, 0, 10mm) ring(0, 0, 10mm, 5mm) path(0,0,0, 1m,0,0)");
    assert!(e.contains("one kind") && e.contains("solid outlines or hollow ones"), "{e}");
}

#[test]
fn bulges_follow_the_dxf_sign_and_closed_paths_have_no_caps() {
    // +1: a half circle counter-clockwise seen from above, so it swings to the right (y < 0)
    let b = built(
        "sweep B circle(0, 0, 10mm) path(0,0,0, 1m,0,0) bulge(1)",
        Lod::Medium,
    )
    .unwrap();
    rel(b.volume, PI * 1e-4 * PI * 0.5, 1e-6);
    assert!(
        (b.bbox[0].y + 0.51).abs() < 1e-3 && b.bbox[1].y < 0.011,
        "{:?}",
        b.bbox
    );
    // a torus from two arcs: Pappus 2 pi^2 R r^2
    let t = "sweep Ring circle(0, 0, 20mm) path(200mm,0,0, 0,200mm,0, -200mm,0,0, 0,-200mm,0, 200mm,0,0) curve(arc) closed";
    let b = built(t, Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight());
    rel(b.volume, 2.0 * PI * PI * 0.2 * 0.02f64.powi(2), 1e-6);
    // a mitred square loop with the outline off the path: the corner wedges are exact
    let sq = "sweep F rect(0, 0, 30mm, 20mm) path(0,0,0, 1m,0,0, 1m,1m,0, 0,1m,0) closed";
    let (v, mesh) = vols(sq, Lod::Medium);
    rel(v, mesh, 1e-9);
    let b = built(sq, Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight());
    // a spline loop with a whole twist closes too
    let b = built("sweep L rect(-5mm, -2mm, 5mm, 2mm) path(0,0,0, 1m,0,0, 1m,1m,0.5m, 0,1m,0) curve(spline) twist(360deg) closed", Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight());
}

#[test]
fn wrong_sweeps_are_refused_with_a_reason() {
    let cases = [
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0, 2m,1m,0) curve(arc)",
            "3, 5, 7",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 2m,0,0) curve(arc)",
            "one line",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0) bulge(0.5)",
            "one value per path leg",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) scale(0)",
            "above 0",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0) scale(2) closed",
            "one section all round",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0) twist(90deg) closed",
            "whole turns",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) up(0, 0, 0)",
            "not zero",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) up(1, 0, 0)",
            "across it",
        ),
        (
            "sweep S circle(0, 0, 50mm) path(0,0,0, 20mm,20mm,0, 40mm,0,0) curve(arc)",
            "would fold",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) curve(spline) twist(1m)",
            "expected",
        ),
    ];
    for (body, want) in cases {
        let e = err(body);
        assert!(e.contains(want), "{body}: {e}");
    }
    let parse = |b: &str| {
        Family::parse(&format!("family S\n{b}\n"))
            .map(|_| ())
            .unwrap_err()
            .to_string()
    };
    for (body, want) in [
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) coil(1m, 1m, 1)",
            "not both",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0) curve(spline) round(10mm)",
            "round(r)",
        ),
        (
            "sweep S circle(0, 0, 5mm) path(0,0,0, 1m,0,0) curve(zigzag)",
            "curve(spline)",
        ),
        (
            "sweep S circle(0, 0, 5mm) coil(1m, 1m)",
            "coil(radius, pitch, turns",
        ),
        (
            "sweep S circle(0, 0, 5mm) coil(40mm, 20mm, 5) closed",
            "not closed",
        ),
        ("sweep S circle(0, 0, 5mm)", "coil(radius"),
    ] {
        let e = parse(body);
        assert!(e.contains(want), "{body}: {e}");
    }
}

#[test]
fn a_plain_polyline_sweep_builds_as_before() {
    // no new clause: the polyline sweep and its volume are untouched
    let t = "sweep Bar circle(0, 0, 5mm) path(0, 0, 0, 1m, 0, 0, 1m, 1m, 0) round(0.2m)";
    let f = Family::parse(&format!("family S\n{t}\n")).unwrap();
    assert!(matches!(
        &f.solids[0].shape,
        Shape::Sweep { more: None, .. }
    ));
    // the same bend through a twist(0deg) takes the new path with exact arcs: a bit less than the chords
    let (old, _) = vols(t, Lod::Medium);
    let (new, _) = vols(&format!("{t} twist(0deg)"), Lod::Medium);
    rel(new, PI * 25e-6 * (2.0 - 2.0 * 0.2 + 0.2 * PI / 2.0), 1e-6);
    rel(old, new, 2e-3);
}

#[test]
fn the_picture_families_build_closed_at_every_level() {
    let set = [
        include_str!("../../../../tests/shots/sweep-look/fam/curved_handle.ddcf"),
        include_str!("../../../../tests/shots/sweep-look/fam/bent_pipe.ddcf"),
        include_str!("../../../../tests/shots/sweep-look/fam/helix_spring.ddcf"),
        include_str!("../../../../tests/shots/sweep-look/fam/tapered_arm.ddcf"),
    ];
    for text in set {
        let f = Family::parse(text).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
            let b = f.build(&r, lod).unwrap_or_else(|e| panic!("{}: {e}", f.name));
            assert!(b.volume > 0.0 && b.parts.iter().all(|p| p.volume > 0.0), "{}", f.name);
        }
    }
}

#[test]
fn bends_round_every_corner_of_a_loop_and_radius_zero_keeps_the_corners() {
    let a = PI * 0.01f64.powi(2);
    // a 300 mm square loop: four straight parts of 200 mm and a full turn of 50 mm
    let ring = "sweep R circle(0, 0, 10mm) path(0,0,0, 300mm,0,0, 300mm,300mm,0, 0,300mm,0) round(50mm) closed";
    let b = built(ring, Lod::Fine).unwrap();
    assert!(b.mesh.is_watertight());
    rel(b.volume, a * (4.0 * 0.2 + 2.0 * PI * 0.05), 1e-6);
    // no bend at all is the mitred path, not a short cut from end to end
    let (v, _) = vols("sweep R circle(0, 0, 10mm) path(0,0,0, 1m,0,0, 1m,1m,0) round(0)", Lod::Medium);
    rel(v, a * 2.0, 1e-6);
    assert!(err("sweep R circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 500mm,0,0) round(50mm)").contains("folds back"));
}

#[test]
fn a_long_helix_keeps_its_round_turns_or_is_refused() {
    let turns = 300.0 * 2.0 * PI;
    let n = chord_segments(0.04, turns, 0.0001);
    assert!(turns / n as f64 <= 20f64.to_radians() + 1e-12, "{n}");
    let e = built("sweep S circle(0, 0, 9mm) coil(400mm, 20mm, 1000)", Lod::Fine).map(|b| b.volume).unwrap_err();
    assert!(e.contains("is the limit") && e.contains("fewer turns"), "{e}");
}

#[test]
fn longer_measures_the_whole_path() {
    // the loop is 1.2 m long, its three given legs 0.9 m
    let v = |rule: &str| {
        let t = format!("sweep F rect(-10mm, -10mm, 10mm, 10mm) path(0,0,0, 300mm,0,0, 300mm,300mm,0, 0,300mm,0) closed edges(round, 2mm, {rule})");
        vols(&t, Lod::Medium).0
    };
    rel(v("longer(1m)"), (4e-4 - (4.0 - PI) * 4e-6) * 1.2, 1e-5);
    rel(v("longer(1300mm)"), 4e-4 * 1.2, 1e-6);
}

/// Only a plain path has an exact form for exchange; the others go out as their mesh.
#[test]
fn a_curved_closed_or_rounded_sweep_is_not_exported_as_a_straight_one() {
    let exact = |body: &str| {
        let f = Family::parse(&format!("family S\n{body}\n")).unwrap();
        f.exact_bodies(&f.resolve(&[], &[]).unwrap(), Lod::Fine).is_some()
    };
    let bar = "rect(-10mm, -10mm, 10mm, 10mm) path(0,0,0, 1m,0,0, 1m,1m,0) round(200mm)";
    assert!(exact(&format!("sweep B {bar}")));
    assert!(!exact(&format!("sweep B {bar} edges(round, 2mm)")));
    assert!(!exact(&format!("sweep B {bar} closed")));
    assert!(!exact("sweep B circle(0, 0, 5mm) coil(40mm, 20mm, 5)"));
    assert!(!exact("sweep B circle(0, 0, 5mm) path(0,0,0, 1m,0,0, 1m,1m,0) curve(spline)"));
}

#[test]
fn a_round_bend_tighter_than_its_section_still_builds_and_says_so() {
    // 40 mm legs leave a bend of 20 mm under a section that reaches 25 mm
    let path = "path(0,0,0, 40mm,0,0, 40mm,40mm,0)";
    let b = built(&format!("sweep P circle(0, 0, 25mm) {path} round(25mm)"), Lod::Fine).unwrap();
    assert!(b.mesh.is_watertight());
    rel(b.volume, PI * 0.025f64.powi(2) * (0.04 + PI * 0.02 / 2.0), 1e-6);
    assert!(b.notes.iter().any(|(s, m)| s == "P" && m.contains("bend folds")), "{:?}", b.notes);
    // the curve clauses refuse it
    let e = err("sweep P circle(0, 0, 25mm) path(0,0,0, 40mm,0,0) bulge(1)");
    assert!(e.contains("bends tighter"), "{e}");
}

#[test]
fn a_bend_that_does_not_fit_is_cut_and_names_the_largest_radius() {
    let bar = "sweep P circle(0, 0, 5mm)";
    let elbow = "path(0,0,0, 100mm,0,0, 100mm,100mm,0)";
    let said = |b: &Built| assert!(b.notes.iter().any(|(s, m)| s == "P" && m.contains("largest possible is 50mm")), "{:?}", b.notes);
    said(&built(&format!("{bar} {elbow} round(500mm)"), Lod::Fine).unwrap());
    let b = built(&format!("{bar} {elbow} round(50mm)"), Lod::Fine).unwrap();
    assert!(b.notes.is_empty(), "{:?}", b.notes);
}

/// A saved family whose radius is over half of its end legs keeps the shape it was saved with:
/// half of each leg straight, and a quarter turn of that radius.
#[test]
fn a_saved_bend_over_half_of_the_end_leg_keeps_its_volume() {
    let b = built("sweep P circle(0, 0, 5mm) path(0,0,0, 100mm,0,0, 100mm,100mm,0) round(80mm)", Lod::Fine).unwrap();
    rel(b.volume, PI * 0.005f64.powi(2) * (0.1 + PI * 0.05 / 2.0), 1e-6);
}

#[test]
fn a_bend_asked_to_take_the_whole_end_leg_takes_it() {
    let elbow = "sweep P circle(0, 0, 5mm) path(0,0,0, 100mm,0,0, 100mm,100mm,0)";
    let cut = built(&format!("{elbow} round(80mm)"), Lod::Fine).unwrap();
    assert!(cut.notes.iter().any(|(_, m)| m.contains("round(80mm, whole)")), "{:?}", cut.notes);
    let b = built(&format!("{elbow} round(80mm, whole)"), Lod::Fine).unwrap();
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    rel(b.volume, PI * 0.005f64.powi(2) * (0.04 + PI * 0.08 / 2.0), 1e-6);
}

#[test]
fn a_coil_is_refused_by_its_height_along_the_axis_not_by_its_reach() {
    // a flat strip 20 mm wide and 2 mm high clears a 5 mm pitch; stood on edge it does not
    let flat = "sweep S rect(-10mm, -1mm, 10mm, 1mm) coil(40mm, 5mm, 3) upright";
    let b = built(flat, Lod::Medium).unwrap();
    assert!(b.mesh.is_watertight() && b.volume > 0.0);
    let e = err("sweep S rect(-1mm, -10mm, 1mm, 10mm) coil(40mm, 5mm, 3) upright");
    assert!(e.contains("coils would overlap"), "{e}");
    // a round wire leans with the coil: it needs a little more than its own diameter
    let e = err("sweep S circle(0, 0, 5mm) coil(10mm, 10mm, 3)");
    assert!(e.contains("coils would overlap"), "{e}");
}

#[test]
fn a_round_sweep_with_many_wide_bends_stays_under_the_point_limit() {
    // 20 bends of 5 m: cut to 0.1 mm they are far past the limit, cut by the level they are not
    let step = |k: usize| format!("{}m, {}m, 0m", 40 * k.div_ceil(2), 40 * (k / 2));
    let path: Vec<String> = (0..22).map(step).collect();
    let b = built(&format!("sweep P circle(0, 0, 50mm) path({}) round(5m)", path.join(", ")), Lod::Fine).unwrap();
    assert!(b.mesh.is_watertight());
}

#[test]
fn a_bend_over_the_cap_takes_only_the_facets_it_needs() {
    let text = "family S\nsweep S rect(-2mm, -2mm, 2mm, 2mm) path(0,0,0, 200mm,0,0, 200mm,200mm,0) round(10mm)\n";
    let f = Family::parse(text).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let tris = |sag| f.build(&Resolved { sag, ..r.clone() }, Lod::Fine).unwrap().mesh.triangles.len();
    let (full, fewer) = (tris(None), tris(Some(0.002)));
    assert!(fewer < full, "{fewer} of {full}");
}
