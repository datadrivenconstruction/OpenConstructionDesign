// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::math::{v3, V3};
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
        include_str!("../../../../tests/shots/skins/fam/horn.ddcf"),
        include_str!("../../../../tests/shots/skins/fam/hood.ddcf"),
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

#[test]
fn a_sheet_thicker_than_its_bend_radius_on_that_side_is_refused() {
    let tube = |t: &str, side: &str| format!("loft Tube circle(0, 0, 50mm) circle(0, 0, 50mm) z(0, 1m) smooth(1) thick({t}) side({side})");
    let e = refused(&tube("60mm", "in"));
    assert!(e.contains("bend radius 50.0 mm") && e.contains("cut itself"), "{e}");
    // within the radius, or away from the bend, the tube is exact
    exact(&tube("40mm", "in"), PI * (0.05f64.powi(2) - 0.01f64.powi(2)), 0.03);
    exact(&tube("60mm", "out"), PI * (0.11f64.powi(2) - 0.05f64.powi(2)), 0.03);
}

#[test]
fn follow_turns_the_outlines_square_to_a_straight_guide() {
    // a right cylinder 300 mm x sqrt 2 long at 45 degrees; without follow the outlines stay
    // level and the body is a sheared cylinder of the vertical height
    let body = "loft Lean circle(0, 0, 50mm) circle(0, 0, 50mm) path(0,0,0, 300mm,0,300mm) smooth(1) follow";
    exact(body, PI * 0.05f64.powi(2) * 0.3 * 2f64.sqrt(), 0.03);
    let level = built(&body.replace(" follow", ""), Lod::Fine);
    assert!((level.volume / (PI * 0.05f64.powi(2) * 0.3) - 1.0).abs() < 1e-3, "{}", level.volume);
    assert!(refused("loft L circle(0,0,50mm) circle(0,0,50mm) z(0, 1m) follow").contains("path"));
}

#[test]
fn follow_keeps_each_outline_square_to_a_bent_guide() {
    let (o, t) = (v3(0.3, 0.0, 0.7), v3(1.0, 0.0, 1.0).normalized());
    let b = built("loft Bent circle(0, 0, 50mm) circle(0, 0, 50mm) circle(0, 0, 50mm) path(0,0,0, 0,0,400mm, 300mm,0,700mm) smooth(1) follow", Lod::Fine);
    assert!(b.mesh.is_watertight() && b.mesh.volume() > 0.0);
    let rim: Vec<_> = b.mesh.positions.iter().filter(|p| ((**p - o).len() - 0.05).abs() < 1e-6).collect();
    assert!(rim.len() >= 16, "{} rim points", rim.len());
    for p in rim {
        assert!((*p - o).dot(t).abs() < 1e-6, "the last outline is square to the last leg: {p:?}");
    }
}

fn mesh_text(name: &str, pos: Vec<V3>, tris: Vec<[u32; 3]>, clauses: &str) -> String {
    let d = super::meshbody::MeshBody::new(pos, tris).unwrap().encode();
    format!("mesh {name} data({d}) {clauses}")
}

/// Half a cylinder about x, radius `r`, length 1 m, faces outward.
fn trough(r: f64, n: u32) -> (Vec<V3>, Vec<[u32; 3]>) {
    let mut pos = vec![];
    for i in 0..=n {
        let a = PI + PI * f64::from(i) / f64::from(n);
        for x in [0.0, 1.0] {
            pos.push(v3(x, r * a.cos(), r * a.sin()));
        }
    }
    let tris = (0..n).flat_map(|i| [[2 * i, 2 * i + 3, 2 * i + 1], [2 * i, 2 * i + 2, 2 * i + 3]]).collect();
    (pos, tris)
}

#[test]
fn a_thick_mesh_sheet_is_a_closed_plate_of_the_right_volume() {
    let plate = || (vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(1.0, 1.0, 0.0), v3(0.0, 1.0, 0.0)], vec![[0, 1, 2], [0, 2, 3]]);
    let (p, t) = plate();
    exact(&mesh_text("Plate", p, t, "thick(10mm)"), 0.01, 1e-9);
    let (p, t) = plate();
    let b = built(&mesh_text("Plate", p, t, "thick(10mm) side(both)"), Lod::Fine);
    let z = b.mesh.positions.iter().map(|p| p.z);
    assert_eq!((z.clone().fold(f64::MAX, f64::min), z.fold(f64::MIN, f64::max)), (-0.005, 0.005));
    // a curved sheet: within the facet error of 64 sides
    let (p, t) = trough(0.2, 64);
    let want = PI / 2.0 * (0.21f64.powi(2) - 0.2f64.powi(2));
    let b = built(&mesh_text("Trough", p, t, "thick(10mm)"), Lod::Fine);
    assert!(b.mesh.is_watertight() && (b.volume / want - 1.0).abs() < 0.01, "{} vs {want}", b.volume);
}

#[test]
fn a_thick_mesh_refuses_a_fold_and_a_non_manifold_edge() {
    let (p, t) = trough(0.2, 64);
    let e = refused(&mesh_text("Trough", p, t, "thick(250mm) side(in)"));
    assert!(e.contains("bend radius"), "{e}");
    let pos = vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.5, 1.0, 0.0), v3(0.5, -1.0, 0.0), v3(0.5, 0.0, 1.0)];
    let e = refused(&mesh_text("Fin", pos, vec![[0, 1, 2], [1, 0, 3], [0, 1, 4]], "thick(5mm)"));
    assert!(e.contains("manifold"), "{e}");
    // a side without a thickness would change nothing
    let (p, t) = trough(0.2, 8);
    let e = refused(&mesh_text("Trough", p, t, "side(in)"));
    assert!(e.contains("give thick(t)"), "{e}");
}
