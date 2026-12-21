// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A manufacturer part as STEP (the project's own samples in tests/data/step, AGPL like the code)
//! becomes a family, and that family goes back out as glb and STEP with the same volume.

use ddc_geom::component::from_mesh::{family_text, ImportSpec};
use ddc_geom::component::{Category, Family, Lod};
use ddc_io::compimport::{read_path, Axes};
use std::path::Path;

#[test]
fn step_parts_become_families_that_keep_volume_and_size() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step");
    for file in ["box_mm.stp", "cylinder_mm.stp"] {
        let p = dir.join(file);
        let exact = {
            let (doc, _) = ddc_io::step::read_exact(&std::fs::read(&p).unwrap()).unwrap();
            doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body)).sum::<Option<f64>>()
        };
        let src = read_path(&p, Axes { unit: 1.0, y_up: false }).unwrap();
        assert!(src.warnings.is_empty(), "{file}: {:?}", src.warnings);
        closed_two_faces_per_edge(&src, file);
        no_close_vertex_pairs(&src, file);
        let mut spec = ImportSpec::new("Part", Category::Generic);
        spec.props.push(("Licence".into(), "AGPL-3.0-only (project test sample)".into()));
        let text = family_text(&src.parts, &spec).unwrap();
        let f = Family::parse(&text).unwrap();
        let r = f.resolve(&f.types[0].values, &[]).unwrap();
        let built = f.build(&r, Lod::Fine).unwrap();
        // tessellated curved faces lose a little volume; planar parts keep it exactly
        if file.starts_with("cyl") {
            // r 10 mm, h 20 mm: mesh within the chord tolerance of the true cylinder, and the volume
            // within curved area times that tolerance of the exact (analytic) volume
            let true_v = exact.expect("the exact volume of a cylinder part");
            assert!((true_v - std::f64::consts::PI * 1e-4 * 0.02).abs() <= 1e-9 * true_v, "{file}: exact {true_v}");
            let tol = chord_tolerance(0.01);
            deviation_within(&src, file, tol, &|p| ((p.x.hypot(p.y) - 0.01).abs()).min(p.z.abs()).min((p.z - 0.02).abs())).unwrap();
            let curved = 2.0 * std::f64::consts::PI * 0.01 * 0.02;
            // a singly curved part keeps its step: 48 samples a ring, two rings, no more vertices
            let verts: usize = src.parts.iter().map(|q| q.body.pos.len()).sum();
            assert!(verts <= 96, "{file}: {verts} vertices");
            let (mut mesh, mut area) = (0.0, 0.0);
            for q in &src.parts {
                for t in &q.body.tris {
                    let [a, b, c] = t.map(|i| q.body.pos[i as usize]);
                    mesh += a.dot(b.cross(c)) / 6.0;
                    area += (b - a).cross(c - a).len() / 2.0;
                }
            }
            assert!((mesh - true_v).abs() <= curved * tol * (1.0 + 1e-6), "{file}: mesh {mesh} vs {true_v}, allowed {}", curved * tol);
            // stored at ddc_geom::component::meshbody::QUANTUM, moved to the insertion point
            let tol = 2.0 * area * ddc_geom::component::meshbody::QUANTUM;
            assert!((built.volume - mesh).abs() <= tol, "{file}: family {} vs mesh {mesh}, tol {tol}", built.volume);
        } else {
            let want = exact.expect("a planar part has an exact volume");
            assert!((built.volume - want).abs() <= 1e-6 * want, "{file}: {} vs {want}", built.volume);
        }
        let glb = ddc_io::family_export::glb(&f, None).unwrap();
        assert_eq!(&glb[..4], b"glTF");
        let step = ddc_io::family_export::step(&f, None, ddc_io::step::write::Schema::Ap214, ddc_io::meshx::Units::Millimetre).unwrap();
        let (doc, _) = ddc_io::step::read_exact(step.as_bytes()).unwrap();
        let back: f64 = doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body).unwrap()).sum();
        assert!((back - built.volume).abs() <= 1e-6 * built.volume, "{file}: {back} vs {}", built.volume);
    }
}

/// Every edge of the welded mesh belongs to exactly two triangles, running in opposite directions.
fn closed_two_faces_per_edge(src: &ddc_io::compimport::Source, file: &str) {
    let (mut pos, mut tris) = (vec![], vec![]);
    for q in &src.parts {
        let base = pos.len() as u32;
        pos.extend_from_slice(&q.body.pos);
        tris.extend(q.body.tris.iter().map(|t| t.map(|i| i + base)));
    }
    let w = ddc_geom::component::meshbody::MeshBody::new(pos, tris).unwrap().welded();
    let mut e: std::collections::HashMap<(u32, u32), (u32, u32)> = Default::default();
    for t in &w.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let c = e.entry((a.min(b), a.max(b))).or_default();
            if a < b { c.0 += 1 } else { c.1 += 1 }
        }
    }
    let mut bad: Vec<_> = e.iter().filter(|(_, c)| **c != (1, 1)).collect();
    bad.sort();
    let at = |i: u32| {
        let p = w.pos[i as usize];
        format!("({:.3},{:.3},{:.3})", p.x * 1e3, p.y * 1e3, p.z * 1e3)
    };
    let shown: Vec<String> = bad.iter().take(6).map(|((a, b), c)| format!("{c:?} {} {}", at(*a), at(*b))).collect();
    assert!(
        bad.is_empty() && w.closed(),
        "{file}: {} of {} edges are not shared by two opposite faces ({} vertices, {} triangles), e.g. {shown:?}",
        bad.len(),
        e.len(),
        w.pos.len(),
        w.tris.len()
    );
}

/// After the weld no two vertices of a part are within the weld tolerance of its size.
fn no_close_vertex_pairs(src: &ddc_io::compimport::Source, file: &str) {
    for q in &src.parts {
        let tol = q.body.weld_tolerance();
        for (i, a) in q.body.pos.iter().enumerate() {
            for b in &q.body.pos[i + 1..] {
                assert!((*a - *b).len() > tol, "{file}: two vertices {} m apart, tolerance {tol}", (*a - *b).len());
            }
        }
    }
}

/// Samples of the mesh that must lie on the true surface: vertices, edge midpoints, centroids.
/// Every one is within `tol` of the true surface (`dist` is the distance to the nearest face of the
/// part), whatever step the mesher chose: a coarse mesh fails here instead of loosening a bound.
fn deviation_within(src: &ddc_io::compimport::Source, file: &str, tol: f64, dist: &dyn Fn(ddc_geom::math::V3) -> f64) -> Result<(), String> {
    let mut worst = 0.0_f64;
    for q in &src.parts {
        for t in &q.body.tris {
            let [a, b, c] = t.map(|i| q.body.pos[i as usize]);
            for p in [a, b, c, (a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5, (a + b + c) * (1.0 / 3.0)] {
                worst = worst.max(dist(p));
            }
        }
    }
    if worst > tol * (1.0 + 1e-6) {
        return Err(format!("{file}: mesh strays {worst} m from the true surface, tolerance {tol}"));
    }
    Ok(())
}

/// Chord tolerance of a part whose largest curvature radius is `size` (7.5 degree chords).
fn chord_tolerance(size: f64) -> f64 {
    size * (1.0 - (std::f64::consts::PI / 48.0).cos())
}

/// Sphere, cone frustum, cone with apex (also with the angle in degrees) and torus, own samples:
/// closed mesh, no close vertex pairs, every vertex/edge midpoint/centroid within the chord
/// tolerance of the true surface, and a volume within curved area times that tolerance of the true
/// volume (a bound from the tolerance, not from the mesh's own step).
#[test]
fn sphere_cone_and_torus_from_step_are_closed_and_hold_their_volume() {
    use std::f64::consts::PI;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step");
    let mm3 = 1e-9;
    let frustum = PI * 20.0 / 3.0 * (100.0 + 50.0 + 25.0) * mm3;
    type Dist = Box<dyn Fn(ddc_geom::math::V3) -> f64>;
    let cone = |r0: f64, k: f64, h: f64| -> Dist {
        let c = (1.0 / (1.0 + k * k)).sqrt();
        Box::new(move |p| ((p.x.hypot(p.y) - (r0 + k * p.z)).abs() * c).min(p.z.abs()).min((p.z - h).abs()))
    };
    // (file, true volume, curved area, largest radius, distance to the true faces); metres
    let cases: Vec<(&str, f64, f64, f64, Dist)> = vec![
        ("sphere_mm.stp", 4.0 / 3.0 * PI * 1000.0 * mm3, 4.0 * PI * 1e-4, 0.01, Box::new(|p| (p.len() - 0.01).abs())),
        ("cone_mm.stp", frustum, PI * (0.005 + 0.01) * (0.02_f64.hypot(0.005)), 0.01, cone(0.005, 0.25, 0.02)),
        ("cone_deg_mm.stp", frustum, PI * (0.005 + 0.01) * (0.02_f64.hypot(0.005)), 0.01, cone(0.005, 0.25, 0.02)),
        ("cone_apex_mm.stp", PI * 100.0 * 30.0 / 3.0 * mm3, PI * 0.01 * 0.03_f64.hypot(0.01), 0.01, cone(0.01, -1.0 / 3.0, 0.03)),
        ("torus_mm.stp", 2.0 * PI * PI * 15.0 * 25.0 * mm3, 4.0 * PI * PI * 0.015 * 0.005, 0.02, Box::new(|p| ((p.x.hypot(p.y) - 0.015).hypot(p.z) - 0.005).abs())),
        ("cylinder_mm.stp", PI * 100.0 * 20.0 * mm3, 2.0 * PI * 0.01 * 0.02, 0.01, Box::new(|p| ((p.x.hypot(p.y) - 0.01).abs()).min(p.z.abs()).min((p.z - 0.02).abs()))),
    ];
    // every sample is checked and every miss reported together
    let mut misses: Vec<String> = vec![];
    for (file, want, area, size, dist) in cases {
        let src = match read_path(&dir.join(file), Axes { unit: 1.0, y_up: false }) {
            Ok(s) => s,
            Err(e) => {
                let why = ddc_io::compimport::step::read(&std::fs::read(dir.join(file)).unwrap())
                    .map(|s| s.warnings)
                    .unwrap_or_default();
                misses.push(format!("{file}: {e}; reader notes {why:?}"));
                continue;
            }
        };
        if !src.warnings.is_empty() {
            misses.push(format!("{file}: warnings {:?}", src.warnings));
        }
        let r = std::panic::catch_unwind(|| {
            closed_two_faces_per_edge(&src, file);
            no_close_vertex_pairs(&src, file);
        });
        if let Err(e) = r {
            misses.push(format!("{file}: {}", e.downcast_ref::<String>().cloned().unwrap_or_default()));
        }
        let v: f64 = src
            .parts
            .iter()
            .flat_map(|q| q.body.tris.iter().map(move |t| t.map(|i| q.body.pos[i as usize])))
            .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
            .sum();
        let exact: f64 = ddc_io::step::read_exact(&std::fs::read(dir.join(file)).unwrap())
            .ok()
            .and_then(|(doc, _)| doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body)).sum::<Option<f64>>())
            .unwrap_or(f64::NAN);
        if !((exact - want).abs() <= 1e-9 * want) {
            misses.push(format!("{file}: exact volume {exact} differs from the formula {want}"));
        }
        let tol = chord_tolerance(size);
        if let Err(e) = deviation_within(&src, file, tol, &*dist) {
            misses.push(e);
        }
        // the gap between mesh and true surface is nowhere deeper than tol
        if (v - want).abs() > area * tol * (1.0 + 1e-6) {
            misses.push(format!("{file}: volume {v} differs from {want} by more than {}", area * tol));
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}
