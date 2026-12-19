// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::validate::{validate, Limits, Severity};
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

/// Watertight and the same volume at every level.
fn volume(body: &str) -> f64 {
    let v: Vec<f64> = [Lod::Coarse, Lod::Medium, Lod::Fine]
        .into_iter()
        .map(|lod| {
            let b = built(body, lod);
            assert!(b.mesh.is_watertight(), "{body} at {lod:?}");
            b.volume
        })
        .collect();
    assert!(v.iter().all(|x| (x - v[0]).abs() < 1e-12), "{v:?}");
    v[0]
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a / b - 1.0).abs() < tol, "{a} vs {b}");
}

#[test]
fn a_box_with_every_edge_rounded_has_the_analytic_volume() {
    let (a, b, c, r) = (0.4, 0.3, 0.2, 0.02);
    let (x, y, z) = (a - 2.0 * r, b - 2.0 * r, c - 2.0 * r);
    // core, six slabs, twelve quarter cylinders, eight sphere octants
    let want = x * y * z + 2.0 * r * (x * y + y * z + x * z) + PI * r * r * (x + y + z) + 4.0 / 3.0 * PI * r * r * r;
    let got = volume("extrude T rect(0, 0, 400mm, 300mm) z(0, 200mm) edges(round, 20mm)");
    close(got, want, 1e-3);
    assert!(built("extrude T rect(0, 0, 400mm, 300mm) z(0, 200mm) edges(round, 20mm)", Lod::Fine).notes.is_empty());
}

#[test]
fn chamfers_take_exact_prisms_off() {
    // the four side edges: four right triangles of 20 mm along 1 m
    let side = volume("extrude C rect(0, 0, 400mm, 300mm) z(0, 1m) edges(chamfer, 20mm, side)");
    close(side, (0.12 - 4.0 * 0.5 * 0.02 * 0.02) * 1.0, 1e-9);
    // uneven bevel round the top: 30 mm across the face, 10 mm down the side
    let (a, b, h, d, k) = (0.4, 0.3, 0.2, 0.01, 3.0);
    let zone = a * b * d - (a + b) * k * d * d + 4.0 * k * k * d * d * d / 3.0;
    let top = volume("extrude C rect(0, 0, 400mm, 300mm) z(0, 200mm) edges(chamfer, 30mm, 10mm, top)");
    close(top, a * b * (h - d) + zone, 1e-9);
}

#[test]
fn a_swept_handle_has_rounded_edges_along_its_path() {
    let r = 0.005;
    let v = volume("sweep H rect(-15mm, -10mm, 15mm, 10mm) path(0, 0, 0, 0, 0, 1m) edges(round, 5mm)");
    close(v, 0.03 * 0.02 - (4.0 - PI) * r * r, 1e-9);
    let bent = "sweep H rect(-15mm, -10mm, 15mm, 10mm) path(0, 0, 0, 0, 0, 100mm, 120mm, 0, 100mm, 120mm, 0, 0) round(25mm) edges(round, 5mm)";
    let sharp = bent.replace(" edges(round, 5mm)", "");
    let (b, s) = (built(bent, Lod::Fine), built(&sharp, Lod::Fine));
    assert!(b.mesh.is_watertight() && b.volume < s.volume && b.volume > 0.9 * s.volume);
}

#[test]
fn rules_pick_convex_axis_and_long_edges() {
    // L outline: five convex corners, one concave
    let l = "poly(0, 0, 600mm, 0, 600mm, 200mm, 200mm, 200mm, 200mm, 500mm, 0, 500mm)";
    let (area, r) = (0.6 * 0.2 + 0.2 * 0.3, 0.02);
    let corner = (1.0 - PI / 4.0) * r * r;
    close(volume(&format!("extrude L {l} z(0, 1m) edges(round, 20mm, side, convex)")), area - 5.0 * corner, 1e-4);
    close(volume(&format!("extrude L {l} z(0, 1m) edges(round, 20mm, side)")), area - 4.0 * corner, 1e-4);
    // only the 1 m side edges are longer than 500 mm; the end edges stay sharp
    close(volume("extrude C rect(0, 0, 400mm, 300mm) z(0, 1m) edges(chamfer, 5mm, longer(500mm))"), 0.12 - 4.0 * 0.5 * 25e-6, 1e-9);
    // along x: only the four 400 mm end edges, each a quarter-round prism; the rest stay sharp.
    // The volume is that of the fixed 96-step mesh: a quarter arc of 24 equal chords
    let corner = 0.01 * 0.01 * (1.0 - 12.0 * (PI / 48.0).sin());
    for t in ["edges(round, 10mm, along(x))", "edges(round, 10mm, top, bottom, longer(350mm))"] {
        let b = built(&format!("extrude C rect(0, 0, 400mm, 300mm) z(0, 1m) {t}"), Lod::Fine);
        assert!(b.mesh.is_watertight() && b.notes.is_empty(), "{t}: {:?}", b.notes);
        close(0.12 - volume(&format!("extrude C rect(0, 0, 400mm, 300mm) z(0, 1m) {t}")), 4.0 * 0.4 * corner, 1e-6);
    }
    // one end only: two quarter-round prisms on top
    let v = volume("extrude C rect(0, 0, 400mm, 300mm) z(0, 1m) edges(round, 10mm, top, along(x))");
    close(0.12 - v, 2.0 * 0.4 * corner, 1e-6);
}

#[test]
fn frames_and_rings_round_inside_and_out() {
    // frame 400 x 300, wall 50: the top bevel runs round the outside and round the opening
    let (a, b, ah, bh, d) = (0.4, 0.3, 0.3, 0.2, 0.01);
    let outer = a * b * d - (a + b) * d * d + 4.0 * d * d * d / 3.0;
    let hole = ah * bh * d + (ah + bh) * d * d + 4.0 * d * d * d / 3.0;
    let full = (a * b - ah * bh) * 0.1;
    let v = volume("extrude F frame(0, 0, 400mm, 300mm, 50mm) z(0, 100mm) edges(chamfer, 10mm, top)");
    close(v, full - (a * b * d - outer) - (hole - ah * bh * d), 1e-9);
    // convex only: the four outer corners round, the opening keeps its sharp corners
    let r = 0.02;
    let v = volume("extrude F frame(0, 0, 400mm, 300mm, 50mm) z(0, 100mm) edges(round, 20mm, side, convex)");
    close(v, full - 4.0 * (1.0 - PI / 4.0) * r * r * 0.1, 1e-4);
    // all sides: the opening's corners fill in by the same amount
    let v = volume("extrude F frame(0, 0, 400mm, 300mm, 50mm) z(0, 100mm) edges(round, 20mm, side)");
    close(v, full, 1e-4);
    // a ring rounded on both ends at every edge: a torus quarter per edge (Pappus)
    let (ro, ri, h, r) = (0.1, 0.06, 0.1, 0.01);
    let removed = (1.0 - PI / 4.0) * r * r;
    let arm = r * (1.0 / 6.0) / (1.0 - PI / 4.0);
    let cut = 2.0 * removed * 2.0 * PI * ((ro - r + arm) + (ri + r - arm));
    let v = volume("extrude R ring(0, 0, 100mm, 60mm) z(0, 100mm) edges(round, 10mm)");
    // the volume comes from a 96-sided mesh: compare like with like
    let k = 96.0 / (2.0 * PI) * (2.0 * PI / 96.0).sin();
    close(k * PI * (ro * ro - ri * ri) * h - v, k * cut, 5e-3);
}

#[test]
fn a_size_too_big_is_cut_to_fit_and_reported() {
    let b = built("extrude P rect(0, 0, 20mm, 20mm) z(0, 1m) edges(round, 15mm, side)", Lod::Fine);
    assert!(b.mesh.is_watertight());
    close(b.volume, PI * 0.01 * 0.01, 2e-3);
    assert!(b.notes.iter().any(|(s, m)| s == "P" && m.contains("15 mm cut to")), "{:?}", b.notes);
    let b = built("extrude T rect(0, 0, 1m, 1m) z(0, 10mm) edges(chamfer, 20mm, top)", Lod::Fine);
    assert!(b.mesh.is_watertight() && b.volume > 0.0 && b.volume < 0.01);
    assert!(b.notes.iter().any(|(_, m)| m.contains("cut to")), "{:?}", b.notes);
    let r = validate("family X\ncategory furniture\nextrude P rect(0, 0, 20mm, 20mm) z(0, 1m) edges(round, 15mm)\n", &Limits::default());
    let w = r.findings.iter().find(|f| f.code == "too_large").expect("a warning");
    assert_eq!(w.severity, Severity::Warn);
    assert!(w.msg.contains("'P'") && w.lines.contains(&3), "{w:?}");
    assert!(r.ok, "{:?}", r.findings);
}

#[test]
fn wrong_edges_say_the_right_form() {
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(5mm)").contains("round or chamfer"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(round, 5mm, 3mm)").contains("one radius"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(round, 5mm, wobble)").contains("unknown edge rule 'wobble'"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(round, 5mm, along(w))").contains("x, y or z"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(round)").contains("give the size"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) edges(round, 0)").contains("above 0"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) round(5mm) edges(round, 5mm)").contains("replaces round"));
    assert!(refused("sweep A rect(0, 0, 1m, 1m) path(0, 0, 0, 0, 0, 1m) edges(round, 5mm, top)").contains("along its path"));
    assert!(refused("revolve A circle(1m, 0, 10mm) edges(round, 1mm)").contains("unknown clause"));
}

/// The families of the edge shots (`tests/shots/edges`) build closed, without notes, and the
/// rounded or cut copy on the right weighs less than the sharp one on the left.
#[test]
fn the_edge_showcase_builds_clean() {
    for (text, pairs) in [
        (include_str!("../../../../tests/shots/edges/fam/table_top.ddcf"), [("SharpTop", "RoundTop"), ("SharpLeg", "RoundLeg")]),
        (include_str!("../../../../tests/shots/edges/fam/column.ddcf"), [("SharpShaft", "CutShaft"), ("SharpBase", "CutBase")]),
        (include_str!("../../../../tests/shots/edges/fam/handle.ddcf"), [("SharpGrip", "RoundGrip"), ("SharpGrip", "RoundGrip")]),
        (include_str!("../../../../tests/shots/edges/fam/frame_ring.ddcf"), [("SharpFrame", "RoundFrame"), ("RoundFrame", "RoundFrame")]),
    ] {
        let f = Family::parse(text).unwrap();
        let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
        assert!(b.mesh.is_watertight() && b.notes.is_empty(), "{}: {:?}", f.name, b.notes);
        let vol = |n: &str| b.parts.iter().filter(|p| p.name == n).map(|p| p.volume).sum::<f64>();
        for (sharp, soft) in pairs {
            assert!((sharp == soft || vol(soft) < vol(sharp)) && vol(soft) > 0.9 * vol(sharp), "{}: {sharp} {soft}", f.name);
        }
    }
}
