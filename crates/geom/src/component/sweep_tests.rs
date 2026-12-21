// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use crate::pm::Pm;
use super::*;
use std::f64::consts::PI;

fn at(text: &str, lod: Lod) -> Result<Built, FamilyError> {
    let f = Family::parse(&format!("family T\n{text}\n"))?;
    f.build(&f.resolve(&[], &[])?, lod)
}

/// Builds at every level: closed, facing out, one stated volume; returns the fine one.
#[track_caller]
fn built(text: &str, want: f64, tol: f64) -> Built {
    let mut fine = None;
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        let b = at(text, lod).unwrap_or_else(|e| panic!("{text}: {e}"));
        let mut e = std::collections::HashMap::new();
        for t in &b.mesh.triangles {
            (0..3).for_each(|k| *e.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1);
        }
        assert!(e.iter().all(|((a, c), n)| *n == 1 && e.get(&(*c, *a)) == Some(&1)), "{text}: open edges at {lod:?}");
        assert!((b.volume / want - 1.0).abs() < tol, "{text}: {} for {want}", b.volume);
        let p = |i: u32| b.mesh.positions[i as usize];
        let v: f64 = b.mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
        assert!((v / b.volume - 1.0).abs() < 0.12, "{text}: mesh {v}, stated {} at {lod:?}", b.volume);
        fine = Some(b);
    }
    fine.unwrap()
}

#[test]
fn an_outline_tapers_along_any_path() {
    // a cone along a slope
    let len = 3f64.sqrt();
    let cone = PI * len / 3.0 * (0.04 + 0.02 + 0.01);
    built("sweep A circle(0, 0, 0.2m) circle(0, 0, 0.1m) path(0, 0, 0, 1m, 1m, 1m)", cone, 1e-3);
    built("sweep A circle(0, 0, 0.2m) scale(0.5) path(0, 0, 0, 1m, 1m, 1m)", cone, 1e-3);
    // pyramid frustum, exact
    built("sweep A rect(-0.2m, -0.2m, 0.2m, 0.2m) rect(-0.1m, -0.1m, 0.1m, 0.1m) path(0, 0, 0, 0, 0, 3m)", 0.16 + 0.08 + 0.04, 1e-9);
    // three sections: widest where `at` puts the middle one
    let b = built("sweep A circle(0, 0, 10mm) circle(0, 0, 50mm) circle(0, 0, 10mm) at(0, 0.25, 1) path(0, 0, 0, 0, 0, 1m)", 0.004006, 0.02);
    let wide = b.mesh.positions.iter().filter(|p| p.x.hypot_p(p.y) > 0.0499).map(|p| p.z).fold(0.0, f64::max);
    assert!((wide - 0.25).abs() < 1e-6, "{wide}");
}

#[test]
fn a_twist_turns_the_end_and_keeps_the_volume() {
    let b = built("sweep A rect(-50mm, -10mm, 50mm, 10mm) path(0, 0, 0, 0, 0, 1m) twist(90deg)", 0.1 * 0.02, 2e-3);
    let top: Vec<_> = b.mesh.positions.iter().filter(|p| p.z > 1.0 - 1e-9).collect();
    let bottom: Vec<_> = b.mesh.positions.iter().filter(|p| p.z < 1e-9).collect();
    let wide = |v: &[&crate::math::V3]| v.iter().map(|p| p.x.abs()).fold(0.0, f64::max);
    assert!((wide(&top) + wide(&bottom) - 0.06).abs() < 1e-9 && (wide(&top) - wide(&bottom)).abs() > 0.03);
}

#[test]
fn different_outlines_join() {
    // a square of the circle: between the two areas
    let between = |b: &Built, lo: f64, hi: f64| assert!(b.volume > lo && b.volume < hi, "{} in {lo}..{hi}", b.volume);
    let b = built("loft A rect(-0.1m, -0.1m, 0.1m, 0.1m) circle(0, 0, 0.1m) z(0, 1m)", 0.0357, 0.02);
    between(&b, PI * 0.01, 0.04);
    let has = |x: f64, y: f64| b.mesh.positions.iter().any(|p| p.z < 1e-9 && (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9);
    assert!(has(0.1, 0.1) && has(-0.1, 0.1) && has(-0.1, -0.1) && has(0.1, -0.1), "corners kept");
    // the same kind with other point counts
    built("loft A poly(0, 0, 1m, 0, 1m, 1m) poly(0, 0, 1m, 0, 1m, 1m, 0, 1m) z(0, 1m) dir(x)", 0.75, 0.05);
    // an outline that is not seen whole from its centre
    built("loft A poly(0, 0, 1m, 0, 1m, 0.1m, 0.1m, 0.1m, 0.1m, 1m, 0, 1m) rect(0, 0, 1m, 1m) z(0, 1m)", 0.55, 0.25);
    // square to round, open at both ends: 2 mm sheet
    let d = built("sweep A frame(-0.2m, -0.15m, 0.2m, 0.15m, 2mm) ring(0, 0, 0.125m, 0.123m) path(0, 0, 0, 0.3m, 0, 0)", 0.00065, 0.12);
    assert!(d.mesh.positions.iter().all(|p| p.y.hypot_p(p.z) > 0.12), "the passage is free");
    let m = at("sweep A rect(0, 0, 1m, 1m) ring(0, 0, 1m, 0.5m) path(0, 0, 0, 0, 0, 1m)", Lod::Fine).map(|b| b.volume).unwrap_err().to_string();
    assert!(m.contains("solid outlines or hollow ones"), "{m}");
}

#[test]
fn an_upright_outline_stays_plumb() {
    // a string of a winding stair: 50 x 300 mm standing on a helix
    let b = built("sweep S rect(-25mm, 0, 25mm, 0.3m) path(1m, 0, 0, arc(180deg, 0, 0, 1.5m)) upright", PI * 0.05 * 0.3, 2e-3);
    for p in &b.mesh.positions {
        let r = p.x.hypot_p(p.y);
        // middle points of warped faces stand between the two sides
        assert!(r > 0.97 && r < 1.03, "{r}");
    }
    assert!((b.bbox[1].z - 1.8).abs() < 1e-9 && b.bbox[0].z.abs() < 1e-9);
    let m = at("sweep S rect(0, 0, 1m, 1m) path(0, 0, 0, 0, 0, 1m) upright", Lod::Fine).map(|b| b.volume).unwrap_err().to_string();
    assert!(m.contains("vertical"), "{m}");
}

#[test]
fn a_sweep_of_one_outline_is_read_as_before() {
    let f = Family::parse("family T\nsweep A circle(0, 0, 10mm) path(0, 0, 0, 1m, 0, 0) round(5mm)").unwrap();
    assert!(matches!(&f.solids[0].shape, Shape::Sweep { vary, .. } if vary.is_empty()));
    let refused = |t: &str| at(t, Lod::Fine).map(|b| b.volume).unwrap_err().to_string();
    assert!(refused("sweep A circle(0, 0, 1m) circle(0, 0, 2m) at(0) path(0, 0, 0, 1m, 0, 0)").contains("2 outlines, 1 places"));
    assert!(refused("sweep A circle(0, 0, 1m) circle(0, 0, 2m) at(0, 0.5) path(0, 0, 0, 1m, 0, 0)").contains("1 at its end"));
    assert!(refused("sweep A circle(0, 0, 1m) scale(0) path(0, 0, 0, 1m, 0, 0)").contains("0.001 to 1000"));
}
