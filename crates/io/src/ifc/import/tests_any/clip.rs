// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls cut by half spaces come in as walls with the top and the volume of the cut body, or keep
//! that body and say why.

use super::*;

const T: f64 = 0.2;

/// Upright box over x 0..`l`, y `y`..`y` + T.
fn block(b: &mut B, l: f64, y: f64, h: f64) -> u32 {
    let pr = b.rect([l / 2.0, y + T / 2.0], l, T);
    let pos = b.axis3([0.0; 3], None, None);
    b.extrude(pr, pos, h)
}

fn plane(b: &mut B, at: [f64; 3], n: [f64; 3]) -> u32 {
    let l = dot(n, n).sqrt();
    let pa = b.axis3(at, Some(mul(n, 1.0 / l)), None);
    b.add(&format!("IFCPLANE(#{pa})"))
}

/// `body` less everything past the plane on the side of `n`.
fn cut(b: &mut B, body: u32, at: [f64; 3], n: [f64; 3]) -> u32 {
    let p = plane(b, at, n);
    let h = b.add(&format!("IFCHALFSPACESOLID(#{p},.F.)"));
    b.add(&format!("IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#{body},#{h})"))
}

/// The same inside the prism of `ring`, drawn in the frame with the axes `z` and `x`.
fn cut_in(b: &mut B, body: u32, at: [f64; 3], n: [f64; 3], ring: &[&[f64]], z: [f64; 3], x: [f64; 3]) -> u32 {
    let p = plane(b, at, n);
    let mut closed = ring.to_vec();
    closed.push(ring[0]);
    let line = b.polyline(&closed);
    let pos = b.axis3([0.0; 3], Some(z), Some(x));
    let h = b.add(&format!("IFCPOLYGONALBOUNDEDHALFSPACE(#{p},.F.,#{pos},#{line})"));
    b.add(&format!("IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#{body},#{h})"))
}

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const X: [f64; 3] = [1.0, 0.0, 0.0];

/// A wall with its axis on y = 0 over x 0..`l`, and the same body beside it as a plain product.
fn wall_of(b: &mut B, l: f64, body: &[u32]) -> u32 {
    let ax = b.polyline(&[&[0.0, 0.0], &[l, 0.0]]);
    let axis = b.rep("Axis", "Curve2D", &[ax]);
    let rep = b.rep("Body", "Clipping", body);
    let pl = b.place([0.0; 3]);
    let w = b.product("IFCWALL", "cut", pl, &[axis, rep], ",$,$");
    b.body("IFCBUILDINGELEMENTPROXY", "same", [0.0, 20.0, 0.0], body, ",$,$");
    w
}

fn mesh_volume(m: &PMesh) -> f64 {
    let six: f64 = m
        .indices
        .chunks(3)
        .map(|t| dot(m.positions[t[0] as usize], cross(m.positions[t[1] as usize], m.positions[t[2] as usize])))
        .sum();
    (six / 6.0).abs()
}

fn read(src: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, src.as_bytes()).unwrap();
    m
}

fn net(m: &Model) -> f64 {
    m.sql().query_row("SELECT coalesce(sum(volume), 0) FROM wall_qty", [], |r| r.get(0)).unwrap()
}

/// Plan of the file; the wall has the volume `v` of the cut body, also in the project and after
/// an export and an import.
fn same_volume(b: &B, v: f64) -> Plan {
    let src = b.finish("IFC4");
    let p = plan_of(&src);
    assert_eq!((p.walls.len(), p.meshes.len()), (1, 1), "{:?}", p.report);
    assert!((mesh_volume(&p.meshes[0]) - v).abs() < 1e-5, "the body: {}", mesh_volume(&p.meshes[0]));
    let m = read(&src);
    assert!((net(&m) - v).abs() < 1e-3 * v, "the wall: {}, the body: {v}", net(&m));
    let back = read(&crate::ifc::export_ifc(&m).unwrap());
    assert_eq!(count(&back, "wall"), 1);
    assert!((net(&back) - v).abs() < 1e-3 * v, "after a trip: {}, the body: {v}", net(&back));
    p
}

fn top_is(p: &Plan, want: &[(f64, f64)]) {
    let got = p.walls[0].top.as_deref().expect("a top line");
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(close(g.0, w.0) && close(g.1, w.1), "{got:?}, not {want:?}");
    }
}

#[test]
fn a_gable_cut_by_two_bounded_half_spaces_is_a_wall() {
    let mut b = B::new();
    let x = block(&mut b, 8.0, 0.0, 4.0);
    // each cut reaches only its half: without its boundary the plane would cut the other one too
    let x = cut_in(&mut b, x, [0.0, 0.0, 2.0], [-0.5, 0.0, 1.0], &[&[-1.0, -1.0], &[4.0, -1.0], &[4.0, 1.0], &[-1.0, 1.0]], UP, X);
    let x = cut_in(&mut b, x, [8.0, 0.0, 2.0], [0.5, 0.0, 1.0], &[&[4.0, -1.0], &[9.0, -1.0], &[9.0, 1.0], &[4.0, 1.0]], UP, X);
    wall_of(&mut b, 8.0, &[x]);
    let p = same_volume(&b, 8.0 * 3.0 * T);
    top_is(&p, &[(0.0, 2.0), (4.0, 4.0), (8.0, 2.0)]);
    assert_eq!(p.walls[0].height, 4.0);
    assert!(p.report.approximated.is_empty(), "{:?}", p.report.approximated);
}

#[test]
fn a_bounded_cut_over_a_part_of_the_wall_is_a_step() {
    let mut b = B::new();
    let x = block(&mut b, 8.0, 0.0, 4.0);
    let x = cut_in(&mut b, x, [0.0, 0.0, 2.5], UP, &[&[3.0, -1.0], &[9.0, -1.0], &[9.0, 1.0], &[3.0, 1.0]], UP, X);
    wall_of(&mut b, 8.0, &[x]);
    let p = same_volume(&b, (3.0 * 4.0 + 5.0 * 2.5) * T);
    top_is(&p, &[(0.0, 4.0), (3.0, 4.0), (3.0, 2.5), (8.0, 2.5)]);
}

#[test]
fn a_boundary_drawn_on_the_side_of_the_wall_gives_its_top() {
    let mut b = B::new();
    let x = block(&mut b, 8.0, 0.0, 4.0);
    // the frame of the boundary: x along the wall, y up; the plane stands before the wall
    let ring: [&[f64]; 3] = [&[-2.0, 1.0], &[-2.0, 5.0], &[6.0, 5.0]];
    let x = cut_in(&mut b, x, [0.0, -1.0, 0.0], [0.0, 1.0, 0.0], &ring, [0.0, -1.0, 0.0], X);
    wall_of(&mut b, 8.0, &[x]);
    let p = same_volume(&b, (4.0 * 3.0 + 4.0 * 4.0) * T);
    top_is(&p, &[(0.0, 2.0), (4.0, 4.0), (8.0, 4.0)]);
}

#[test]
fn a_wall_of_two_cut_bodies_is_one_wall() {
    let mut b = B::new();
    let mut parts = vec![];
    for y in [0.0, T] {
        let x = block(&mut b, 5.0, y, 4.0);
        parts.push(cut(&mut b, x, [0.0, 0.0, 2.0], [-0.2, 0.0, 1.0]));
    }
    wall_of(&mut b, 5.0, &parts);
    let p = same_volume(&b, 5.0 * 2.5 * 2.0 * T);
    top_is(&p, &[(0.0, 2.0), (5.0, 3.0)]);
}

/// Two leaves with a gap: the middle of the wall lies in neither body. A wall over the gap
/// has more volume than the leaves, and the report says so.
#[test]
fn two_cut_leaves_with_a_gap_are_one_wall() {
    let mut b = B::new();
    let mut parts = vec![];
    for y in [0.0, 1.5 * T] {
        let x = block(&mut b, 5.0, y, 4.0);
        parts.push(cut(&mut b, x, [0.0, 0.0, 2.0], [-0.2, 0.0, 1.0]));
    }
    wall_of(&mut b, 5.0, &parts);
    let p = plan_of(&b.finish("IFC4"));
    assert_eq!(p.walls.len(), 1, "{:?}", p.report);
    assert!(p.report.approximated.keys().any(|k| k.contains("leave a gap")), "{:?}", p.report.approximated);
    top_is(&p, &[(0.0, 2.0), (5.0, 3.0)]);
}

#[test]
fn a_level_cut_lowers_the_wall() {
    let mut b = B::new();
    let x = block(&mut b, 5.0, 0.0, 4.0);
    let x = cut(&mut b, x, [0.0, 0.0, 2.8], UP);
    wall_of(&mut b, 5.0, &[x]);
    let p = same_volume(&b, 5.0 * 2.8 * T);
    assert_eq!((p.walls[0].top.as_ref(), p.walls[0].height), (None, 2.8));
}

/// The wall under an eave: its top slopes from face to face, and it is taken over the middle of
/// the body, not over the axis on one face.
#[test]
fn a_slope_across_the_wall_keeps_the_volume_and_is_noted() {
    // the plane cuts the whole width, then only a bevel off the 4 m high top
    for (at, v) in [(3.0, 5.0 * T * 3.1), (3.9, 5.0 * (T * 4.0 - 0.1 * 0.1 / 2.0))] {
        let mut b = B::new();
        let x = block(&mut b, 5.0, 0.0, 4.0);
        let x = cut(&mut b, x, [0.0, 0.0, at], [0.0, -1.0, 1.0]);
        wall_of(&mut b, 5.0, &[x]);
        let p = same_volume(&b, v);
        assert!(close(p.walls[0].height, v / 5.0 / T), "{:?}", p.walls[0]);
        assert_eq!(p.report.approximated.values().sum::<usize>(), 1, "{:?}", p.report.approximated);
        assert!(p.report.approximated.keys().all(|k| k.contains("slopes across")));
    }
}

#[test]
fn a_cut_well_inside_the_end_shortens_the_axis() {
    let mut b = B::new();
    let x = block(&mut b, 8.0, 0.0, 3.0);
    let x = cut(&mut b, x, [6.0, 0.0, 0.0], X);
    let x = cut(&mut b, x, [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    let x = cut(&mut b, x, [1.0, 0.0, 2.0], [-0.2, 0.0, 1.0]);
    wall_of(&mut b, 8.0, &[x]);
    let p = same_volume(&b, 5.0 * 2.5 * T);
    assert_eq!((p.walls[0].a, p.walls[0].b), ((1.0, 0.0), (6.0, 0.0)));
    top_is(&p, &[(0.0, 2.0), (5.0, 3.0)]);
}

/// Opening 1 x 1 m, sill 1 m, from x = 2.
fn window(b: &mut B, wall: u32) {
    let pr = b.rect([2.5, T / 2.0], 1.0, 1.0);
    let pos = b.axis3([0.0, 0.0, 1.0], None, None);
    let x = b.extrude(pr, pos, 1.0);
    let o = b.body("IFCOPENINGELEMENT", "hole", [0.0; 3], &[x], ",$,$");
    b.contained.pop();
    let g = b.guid();
    b.add(&format!("IFCRELVOIDSELEMENT({g},$,$,$,#{wall},#{o})"));
}

#[test]
fn a_cut_that_is_no_top_keeps_the_exact_body_with_its_opening() {
    for tilted in [false, true] {
        let mut b = B::new();
        let x = block(&mut b, 8.0, 0.0, 4.0);
        // from below, or a boundary along a leaning axis
        let x = if tilted {
            cut_in(&mut b, x, [0.0, 0.0, 3.0], UP, &[&[3.0, -1.0], &[5.0, -1.0], &[5.0, 1.0], &[3.0, 1.0]], [0.3, 0.0, 1.0], X)
        } else {
            cut(&mut b, x, [0.0, 0.0, 0.5], [0.0, 0.0, -1.0])
        };
        let w = wall_of(&mut b, 8.0, &[x]);
        window(&mut b, w);
        let src = b.finish("IFC4");
        let p = plan_of(&src);
        assert_eq!((p.walls.len(), p.meshes.len()), (0, 2), "{:?}", p.report);
        let vol = |n: &str| mesh_volume(p.meshes.iter().find(|m| m.name == n).unwrap());
        assert!((vol("same") - vol("cut") - T).abs() < 1e-6, "{} less the opening is not {}", vol("same"), vol("cut"));
        assert!(p.report.as_mesh.keys().any(|k| k.contains("exact cut body kept")), "{:?}", p.report.as_mesh);
        assert!(p.report.skipped.is_empty(), "{:?}", p.report.skipped);
        assert_eq!(count(&read(&src), "mesh"), 2);
    }
}

#[test]
fn a_damaged_cut_leaves_the_wall_and_is_noted() {
    let mut b = B::new();
    let x = block(&mut b, 5.0, 0.0, 3.0);
    let h = b.add("IFCHALFSPACESOLID(#99998,.F.)");
    let x = b.add(&format!("IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#{x},#{h})"));
    wall_of(&mut b, 5.0, &[x]);
    let p = plan_of(&b.finish("IFC4"));
    assert_eq!((p.walls.len(), p.walls[0].height), (1, 3.0));
    assert!(p.report.approximated.keys().any(|k| k.contains("not read")), "{:?}", p.report.approximated);
}

/// A shed roof of 0.2 m whose underside rises by 30 degrees from z = 3 at x = 0, over x 0..5 and
/// y -2..2, and under it a wall over x 0.5..4 cut `gap` below the roof, with a window.
fn shed(gap: f64) -> String {
    let mut b = B::new();
    let (s, c) = (0.5f64, 0.75f64.sqrt());
    let pr = b.rect([2.5 / c, 0.0], 5.0 / c, 4.0);
    let pos = b.axis3([0.0, 0.0, 3.0], Some([-s, 0.0, c]), Some([c, 0.0, s]));
    let x = b.extrude(pr, pos, 0.2);
    let pl = b.place([0.0; 3]);
    let rep = b.rep("Body", "SweptSolid", &[x]);
    b.product("IFCSLAB", "roof", pl, &[rep], ",$,.ROOF.");
    let ax = b.polyline(&[&[0.5, 0.0], &[4.0, 0.0]]);
    let axis = b.rep("Axis", "Curve2D", &[ax]);
    let pr = b.rect([2.25, 0.0], 3.5, T);
    let pos = b.axis3([0.0; 3], None, None);
    let x = b.extrude(pr, pos, 7.0);
    let x = cut(&mut b, x, [0.0, 0.0, 3.0 - gap], [-s, 0.0, c]);
    let rep = b.rep("Body", "Clipping", &[x]);
    let pl = b.place([0.0; 3]);
    let w = b.product("IFCWALL", "wall", pl, &[axis, rep], ",$,$");
    window(&mut b, w);
    b.finish("IFC4")
}

fn link(m: &Model) -> (Option<String>, i64, Option<i64>) {
    m.sql().query_row("SELECT top_profile, top_auto, top_roof FROM wall", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

#[test]
fn a_wall_cut_along_the_imported_roof_follows_it() {
    let src = shed(0.0);
    let mut m = read(&src);
    let v = (3.5 * (3.0 + 2.25 * 30f64.to_radians().tan()) - 1.0) * T;
    assert!((net(&m) - v).abs() < 1e-3 * v, "{} is not {v}", net(&m));
    let roof: i64 = m.sql().query_row("SELECT id FROM roof", [], |r| r.get(0)).unwrap();
    let was = link(&m);
    assert_eq!((was.1, was.2), (1, Some(roof)));
    // the same file again changes nothing
    let rep = import_ifc(&mut m, src.as_bytes()).unwrap();
    assert_eq!((link(&m), rep.updated, rep.conflicts), (was.clone(), 0, 0));
    // the roof goes up: the wall follows, its window stays
    let mut s = m.roof(roof).unwrap();
    s.offset += 0.5;
    m.update_roof(roof, &s).unwrap();
    assert!((net(&m) - v - 3.5 * 0.5 * T).abs() < 1e-3 * v, "{}", net(&m));
    assert_eq!(count(&m, "opening"), 1);
    m.undo().unwrap();
    assert_eq!(link(&m), was);
}

#[test]
fn a_wall_that_ends_short_of_the_roof_keeps_its_own_top() {
    let m = read(&shed(0.1));
    let (top, auto, roof) = link(&m);
    assert!(top.is_some());
    assert_eq!((auto, roof), (0, None));
    let v = (3.5 * (2.9 + 2.25 * 30f64.to_radians().tan()) - 1.0) * T;
    assert!((net(&m) - v).abs() < 1e-3 * v, "{} is not {v}", net(&m));
}
