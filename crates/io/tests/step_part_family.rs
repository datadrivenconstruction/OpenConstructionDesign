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
            // r 10 mm, h 20 mm. Every mesh vertex lies on the cylinder and no triangle spans more
            // than 15 degrees (tess.rs cylinder_face), so the mesh holds between the 24-chord prism
            // and the true cylinder (the exact volume is still None for curved faces)
            let tau = std::f64::consts::TAU;
            let (true_v, n) = (std::f64::consts::PI * 1e-4 * 0.02, 24.0_f64);
            let low = true_v * (n / tau) * (tau / n).sin();
            // Delaunay caps need no refinement fans: two rings of 48 samples are enough (96 vertices);
            // the count is informational, closedness and volume below are the checks
            let verts: usize = src.parts.iter().map(|q| q.body.pos.len()).sum();
            assert!((96..6500).contains(&verts), "{file}: {verts} vertices");
            let (mut mesh, mut area) = (0.0, 0.0);
            for q in &src.parts {
                for t in &q.body.tris {
                    let [a, b, c] = t.map(|i| q.body.pos[i as usize]);
                    mesh += a.dot(b.cross(c)) / 6.0;
                    area += (b - a).cross(c - a).len() / 2.0;
                }
            }
            assert!(mesh >= low && mesh <= true_v, "{file}: mesh {mesh} outside {low}..{true_v}");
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

/// Largest angular step of any mesh edge round the axis and (sphere: latitude, torus: round the
/// tube); edges that touch the axis have no angle round it and are left out.
fn max_steps(src: &ddc_io::compimport::Source, kind: Kind) -> (f64, f64) {
    use std::f64::consts::PI;
    let wrap = |d: f64| (d - std::f64::consts::TAU * (d / std::f64::consts::TAU).round()).abs().min(PI);
    let angles = |p: ddc_geom::math::V3| {
        let h = p.x.hypot(p.y);
        let u = p.y.atan2(p.x);
        let v = match kind {
            Kind::Sphere => p.z.atan2(h),
            Kind::Torus => p.z.atan2(h - 0.015),
            Kind::Axial => 0.0,
        };
        (h > 1e-9).then_some((u, v))
    };
    let (mut du, mut dv) = (0.0_f64, 0.0_f64);
    for q in &src.parts {
        for t in &q.body.tris {
            for k in 0..3 {
                let (Some(a), Some(b)) = (angles(q.body.pos[t[k] as usize]), angles(q.body.pos[t[(k + 1) % 3] as usize])) else { continue };
                du = du.max(wrap(a.0 - b.0));
                dv = dv.max(wrap(a.1 - b.1));
            }
        }
    }
    (du, dv)
}

#[derive(Clone, Copy)]
enum Kind {
    Axial,
    Sphere,
    Torus,
}

/// Sphere, cone frustum, cone with apex (also with the angle in degrees) and torus, own samples:
/// closed mesh, no close vertex pairs, and a volume that follows from the largest angular step the
/// mesh actually has: a polygon with steps `t` keeps sin(t)/t of its circle, once per direction.
#[test]
fn sphere_cone_and_torus_from_step_are_closed_and_hold_their_volume() {
    use std::f64::consts::PI;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step");
    let mm3 = 1e-9;
    let frustum = PI * 20.0 / 3.0 * (100.0 + 50.0 + 25.0) * mm3;
    let cases = [
        ("sphere_mm.stp", Kind::Sphere, 4.0 / 3.0 * PI * 1000.0 * mm3),
        ("cone_mm.stp", Kind::Axial, frustum),
        ("cone_deg_mm.stp", Kind::Axial, frustum),
        ("cone_apex_mm.stp", Kind::Axial, PI * 100.0 * 30.0 / 3.0 * mm3),
        ("torus_mm.stp", Kind::Torus, 2.0 * PI * PI * 15.0 * 25.0 * mm3),
        ("cylinder_mm.stp", Kind::Axial, PI * 100.0 * 20.0 * mm3),
    ];
    let sinc = |t: f64| if t > 0.0 { t.sin() / t } else { 1.0 };
    // every sample is checked and every miss reported together
    let mut misses: Vec<String> = vec![];
    for (file, kind, want) in cases {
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
        let (du, dv) = max_steps(&src, kind);
        let low = if matches!(kind, Kind::Sphere) {
            // lat-lon polyhedron with the coarsest steps: frustum bands times the n-gon factor
            let bands = (PI / dv).ceil() as usize;
            let step = PI / bands as f64;
            let rev: f64 = (0..bands)
                .map(|k| {
                    let p1 = -PI / 2.0 + k as f64 * step;
                    let p2 = p1 + step;
                    let (r1, r2) = (p1.cos(), p2.cos());
                    PI * (p2.sin() - p1.sin()) * (r1 * r1 + r1 * r2 + r2 * r2) / 3.0
                })
                .sum();
            let tau = std::f64::consts::TAU;
            let n = (tau / du).ceil();
            want * rev / (4.0 / 3.0 * PI) * (n / tau * (tau / n).sin())
        } else {
            want * sinc(du) * sinc(dv)
        };
        let high = if matches!(kind, Kind::Torus) { want * (1.0 + (1.0 - sinc(du) * sinc(dv))) } else { want * (1.0 + 1e-9) };
        if !(v >= low * (1.0 - 1e-9) && v <= high) {
            misses.push(format!("{file}: volume {v} outside {low}..{high} (steps {du:.4} {dv:.4} rad, true {want})"));
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}
