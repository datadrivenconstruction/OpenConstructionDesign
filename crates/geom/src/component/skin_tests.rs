// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use std::f64::consts::PI;

fn built(body: &str, lod: Lod) -> Built {
    let f = Family::parse(&format!("family X\n{body}\n")).unwrap();
    f.build(&f.resolve(&[], &[]).unwrap(), lod).unwrap()
}

fn refused(body: &str) -> String {
    match Family::parse(&format!("family X\n{body}\n")) {
        Err(e) => e.to_string(),
        Ok(f) => f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap_err().to_string(),
    }
}

/// Watertight and outward at every level, one volume for all levels, within 0.1 % of `want`;
/// the drawn mesh holds that volume within `drawn` (relative).
fn exact(body: &str, want: f64, drawn: f64) -> [Built; 3] {
    let bs = [Lod::Coarse, Lod::Medium, Lod::Fine].map(|lod| built(body, lod));
    for (b, lod) in bs.iter().zip(["coarse", "medium", "fine"]) {
        assert!(b.mesh.is_watertight(), "{body} at {lod}");
        let signed = b.mesh.volume();
        assert!(signed > 0.0, "{body} at {lod} faces inwards");
        assert!((b.volume / want - 1.0).abs() <= 1e-3, "{body} at {lod}: volume {} vs {want}", b.volume);
        assert!((signed / want - 1.0).abs() <= drawn, "{body} at {lod}: drawn {signed} vs {want}");
    }
    assert_eq!(bs[0].volume, bs[2].volume, "the volume does not depend on the level");
    bs
}

#[test]
fn a_loft_of_a_square_into_a_circle_is_closed_and_finer_at_finer_levels() {
    let body = "loft Basin rect(-200mm, -200mm, 200mm, 200mm) circle(0, 0, 150mm) circle(0, 0, 220mm) z(0, 250mm, 400mm) smooth(3)";
    let bs = [Lod::Coarse, Lod::Medium, Lod::Fine].map(|lod| built(body, lod));
    for b in &bs {
        assert!(b.mesh.is_watertight() && b.mesh.volume() > 0.0);
        assert!((b.mesh.volume() / b.volume - 1.0).abs() < 0.05, "{} vs {}", b.mesh.volume(), b.volume);
    }
    assert!(bs[0].mesh.triangles.len() < bs[1].mesh.triangles.len() && bs[1].mesh.triangles.len() < bs[2].mesh.triangles.len());
    // the square stays square at the bottom: its corner is a vertex
    assert!(bs[2].mesh.positions.iter().any(|p| (p.x - 0.2).abs() < 1e-9 && (p.y - 0.2).abs() < 1e-9 && p.z.abs() < 1e-9));
}

#[test]
fn a_straight_loft_of_two_circles_has_the_frustum_volume() {
    let (r0, r1, h) = (0.3, 0.12, 0.8);
    let want = PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    exact("loft Vase circle(0, 0, 300mm) circle(0, 0, 120mm) z(0, 800mm) smooth(1)", want, 0.05);
}

#[test]
fn a_loft_follows_its_guide() {
    let b = built("loft Horn circle(0, 0, 100mm) circle(0, 0, 60mm) circle(0, 0, 30mm) path(0,0,0, 200mm,0,400mm, 500mm,0,700mm)", Lod::Medium);
    assert!(b.mesh.is_watertight());
    let top = b.mesh.positions.iter().filter(|p| (p.z - 0.7).abs() < 1e-9).map(|p| p.x).fold(0.0f64, f64::max);
    assert!((top - 0.53).abs() < 1e-6, "the last outline sits on the last guide point: {top}");
}

#[test]
fn a_partial_revolve_about_a_tilted_axis_keeps_its_radius() {
    let (r0, r1, h, th) = (0.1, 0.2, 0.3, PI / 2.0);
    let want = th * (r1 - r0) * h * (r0 + r1) / 2.0;
    let bs = exact("revolve Arm rect(100mm, 0, 200mm, 300mm) axis(0, 0, 0, 1, 0, 1) angle(90deg)", want, 0.05);
    let d = crate::math::v3(1.0, 0.0, 1.0).normalized();
    for p in &bs[2].mesh.positions {
        let radial = (*p - d * p.dot(d)).len();
        assert!((0.1 - 1e-6..=0.2 + 1e-6).contains(&radial), "{radial}");
    }
}

#[test]
fn a_torus_about_a_horizontal_axis_has_the_pappus_volume() {
    let want = 2.0 * PI * PI * 0.5 * 0.05 * 0.05;
    exact("revolve Ring circle(500mm, 0, 50mm) axis(0, 0, 1m, 0, 1, 0)", want, 0.08);
}

#[test]
fn a_thick_tube_offsets_in_out_or_both_ways() {
    let (r, h, t) = (1.0, 2.0, 0.05);
    let tube = "loft Tank circle(0, 0, 1m) circle(0, 0, 1m) z(0, 2m) thick(50mm)";
    exact(&format!("{tube} side(in)"), PI * (r * r - (r - t) * (r - t)) * h, 0.05);
    exact(&format!("{tube} side(out)"), PI * ((r + t) * (r + t) - r * r) * h, 0.05);
    exact(&format!("{tube} side(both)"), PI * ((r + t / 2.0).powi(2) - (r - t / 2.0).powi(2)) * h, 0.05);
    exact(tube, PI * ((r + t) * (r + t) - r * r) * h, 0.05);
}

#[test]
fn a_thick_curved_canopy_is_a_closed_sheet() {
    let (r, t, h, th) = (2.0, 0.1, 3.0, PI / 2.0);
    let want = th / 2.0 * ((r + t) * (r + t) - r * r) * h;
    exact("revolve Canopy poly(2m, 0, 2m, 3m) open axis(0, 0) angle(90deg) thick(100mm)", want, 0.05);
}

#[test]
fn a_thick_vase_with_a_bottom_keeps_the_thickness_in_the_floor() {
    let (r, t, h) = (0.1, 0.01, 0.3);
    let want = PI * (r * r - (r - t) * (r - t)) * h + PI * (r - t) * (r - t) * t;
    exact("loft Pot circle(0, 0, 100mm) circle(0, 0, 100mm) z(0, 300mm) thick(10mm) side(in) cap(first)", want, 0.05);
}

#[test]
fn skins_refuse_with_the_form_to_use() {
    for (body, says) in [
        ("loft S poly(0,0, 1m,0, 1m,1m) poly(0,0, 1m,0, 1m,1m) z(0, 1m) open", "thick(t)"),
        ("loft S circle(0,0,1m) circle(0,0,2m) z(0, 1m) smooth(1) cap(first)", "thick(t)"),
        ("loft S circle(0,0,1m) circle(0,0,2m) z(0, 1m) thick(5mm) side(up)", "side(out)"),
        ("loft S circle(0,0,1m) circle(0,0,2m) z(0, 1m) smooth(5)", "smooth(n)"),
        ("loft S circle(0,0,1m) circle(0,0,2m) path(0,0,0, 0,0,1m, 0,0,2m)", "one point per outline"),
        ("revolve S rect(1m,0,2m,1m) axis(0,0,0, 0,0,0)", "must not be zero"),
        ("revolve S rect(-1m,0,2m,1m) axis(0,0,0, 1,0,0)", "crosses the axis"),
        ("loft S rect(0,0,1m,1m) circle(0,0,2m) z(0, 1m) thick(5mm) round(9mm)", "thick(t) makes a sheet"),
        ("loft S circle(0,0,1m) circle(0,0,2m) z(0, 1m) open thick(5mm)", "poly(...)"),
        ("revolve S rect(1m,0,2m,1m) thick(0)", "positive length"),
    ] {
        let e = refused(body);
        assert!(e.contains(says), "{body}: {e}");
    }
}

#[test]
fn the_skin_picture_families_build_closed_at_every_level() {
    for text in [
        include_str!("../../../../tests/shots/skins/fam/vase.ddcf"),
        include_str!("../../../../tests/shots/skins/fam/basin.ddcf"),
        include_str!("../../../../tests/shots/skins/fam/baluster.ddcf"),
        include_str!("../../../../tests/shots/skins/fam/canopy.ddcf"),
        include_str!("../../../../tests/shots/skins/fam/ring.ddcf"),
    ] {
        let f = Family::parse(text).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
            let b = f.build(&r, lod).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert!(b.mesh.is_watertight() && b.mesh.volume() > 0.0 && b.volume > 0.0, "{text} at {lod:?}");
        }
    }
    let f = Family::parse(include_str!("../../../../tests/shots/skins/fam/ring.ddcf")).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
    assert!(b.mesh.triangles.len() > 40_000, "the big ring is a big mesh: {}", b.mesh.triangles.len());
}
