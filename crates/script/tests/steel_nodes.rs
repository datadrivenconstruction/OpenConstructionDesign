// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Steel connection nodes: end plate, fin plate and gusset built from the two members.

use ddc_ops::{Cat, Form, GeoOp, Op, Profile, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox, ScriptRun};
use serde_json::json;

type V = [f64; 3];

fn run(src: &str) -> Result<ScriptRun, String> {
    let o = RunOpts::new(Ref::name(Cat::Level, "Level 1"), json!({}));
    Sandbox.run(src, &o).map_err(|e| e.to_string())
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

struct Plate {
    corners: Vec<V>,
    thick: f64,
}
struct Bolt {
    at: V,
    dir: V,
    len: f64,
}

/// Plates (corner points on the mid plane) and bolts (centre of the bar, axis, length).
fn parts(r: &ScriptRun) -> (Vec<Plate>, Vec<Bolt>) {
    let (mut plates, mut bolts) = (vec![], vec![]);
    for op in &r.env.groups[0].ops {
        let Op::Geometry(GeoOp::Solid {
            form:
                Form::Extrude {
                    profile,
                    frame,
                    start,
                    end,
                },
            ..
        }) = op
        else {
            continue;
        };
        let (o, z) = (frame.origin.to_m(), [frame.z.x, frame.z.y, frame.z.z]);
        let x = [frame.x.x, frame.x.y, frame.x.z];
        let y = cross(z, x);
        let (s, e) = (start.to_m(), end.to_m());
        let at =
            |t: f64, px: f64, py: f64| [0, 1, 2].map(|i| o[i] + z[i] * t + x[i] * px + y[i] * py);
        match profile {
            Profile::Polygon { pts } => {
                let corners = pts
                    .iter()
                    .map(|p| p.to_m())
                    .map(|[px, py]| at((s + e) / 2.0, px, py))
                    .collect();
                plates.push(Plate {
                    corners,
                    thick: e - s,
                });
            }
            Profile::Circle { .. } => bolts.push(Bolt {
                at: at((s + e) / 2.0, 0.0, 0.0),
                dir: z,
                len: e - s,
            }),
            _ => {}
        }
    }
    (plates, bolts)
}

/// Distance in the plane of `p` (dropping axis `skip`) to the nearest edge of the polygon.
fn edge(p: V, poly: &[V], skip: usize) -> f64 {
    let d2 = |v: V| -> [f64; 2] {
        let k: Vec<f64> = (0..3).filter(|i| *i != skip).map(|i| v[i]).collect();
        [k[0], k[1]]
    };
    let (p, mut best) = (d2(p), f64::MAX);
    for i in 0..poly.len() {
        let (a, b) = (d2(poly[i]), d2(poly[(i + 1) % poly.len()]));
        let ab = [b[0] - a[0], b[1] - a[1]];
        let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1]))
            .clamp(0.0, 1.0);
        best = best.min((p[0] - a[0] - ab[0] * t).hypot(p[1] - a[1] - ab[1] * t));
    }
    best
}

const COLUMN: &str = r#"column = {from = vec3(0, 0, 0), to = vec3(0, 0, 4), profile = "HEA 300"}"#;
const BEAM: &str = r#"beam = {from = vec3(0, 0.145, 3), to = vec3(0, 6, 3), profile = "IPE 300"}"#;

#[test]
fn an_end_plate_sits_on_the_flange_with_bolts_clear_of_the_edges() {
    let r = run(&format!("end_plate_connection{{{BEAM}, {COLUMN}}}")).unwrap();
    let (plates, bolts) = parts(&r);
    assert_eq!((plates.len(), bolts.len()), (1, 8));
    let p = &plates[0];
    // HEA 300: 290 mm deep, 300 mm wide; the plate rests on the flange face y = 0.145
    let (ymin, ymax) = p
        .corners
        .iter()
        .fold((9.0f64, -9.0f64), |a, c| (a.0.min(c[1]), a.1.max(c[1])));
    assert!(
        (ymin - (0.145 + p.thick / 2.0)).abs() < 1e-6 && (ymax - ymin).abs() < 1e-6,
        "{ymin} {ymax}"
    );
    assert!(
        p.corners
            .iter()
            .all(|c| c[0].abs() <= 0.15 + 1e-9 && c[2] >= 0.0 && c[2] <= 4.0),
        "plate inside the flange"
    );
    for b in &bolts {
        assert!(b.dir[1].abs() > 0.999, "bolts go through the flange");
        let d = edge(b.at, &p.corners, 1);
        assert!(d >= 1.2 * 0.022 - 1e-9, "edge distance {d}");
        assert!(
            b.len > p.thick + 0.014,
            "bolt reaches through plate and flange"
        );
    }
}

#[test]
fn end_plate_sizes_can_be_set_and_a_plate_wider_than_the_flange_is_refused() {
    let r = run(&format!("end_plate_connection{{{BEAM}, {COLUMN}, rows = 6, plate_thickness = \"20 mm\", bolt_diameter = \"24 mm\", edge = \"0.05 m\", pitch = \"0.08 m\", plate_height = 0.5}}")).unwrap();
    let (plates, bolts) = parts(&r);
    assert_eq!((plates.len(), bolts.len()), (1, 12));
    assert!((plates[0].thick - 0.02).abs() < 1e-9);
    let e = run(&format!(
        "end_plate_connection{{{BEAM}, {COLUMN}, plate_width = 0.4}}"
    ))
    .err()
    .expect("too wide");
    assert!(e.contains("column flange"), "{e}");
}

#[test]
fn a_fin_plate_starts_on_the_flange_and_holds_a_line_of_bolts() {
    let r = run(&format!("fin_plate_connection{{{BEAM}, {COLUMN}}}")).unwrap();
    let (plates, bolts) = parts(&r);
    assert_eq!((plates.len(), bolts.len()), (1, 3));
    let p = &plates[0];
    let y0 = p.corners.iter().map(|c| c[1]).fold(9.0f64, f64::min);
    assert!(
        (y0 - 0.145).abs() < 1e-6,
        "fin starts on the flange face: {y0}"
    );
    assert!(
        p.corners.iter().all(|c| c[0].abs() <= 0.15),
        "fin within the flange width"
    );
    for b in &bolts {
        assert!(
            b.dir[0].abs() > 0.999,
            "bolts pass through the web, across the fin"
        );
        let d = edge(b.at, &p.corners, 0);
        assert!(d >= 1.2 * 0.022 - 1e-9, "edge distance {d}");
    }
    let e = run(&format!(
        "fin_plate_connection{{{BEAM}, {COLUMN}, bolts = 6}}"
    ))
    .err()
    .expect("fin taller than the web");
    assert!(e.contains("taller"), "{e}");
}

#[test]
fn a_gusset_takes_the_brace_bolts_through_two_angles() {
    let src = r#"gusset_connection{
        brace = {from = vec3(0.5, 0, 1), to = vec3(3.5, 0, 4), profile = "2L 80x80x8"},
        support = {from = vec3(0, 0, 0), to = vec3(0, 0, 4), profile = "HEA 200"}}"#;
    let r = run(src).unwrap();
    let (plates, bolts) = parts(&r);
    assert_eq!((plates.len(), bolts.len()), (1, 3));
    let g = &plates[0];
    assert!((g.thick - 0.012).abs() < 1e-9);
    for b in &bolts {
        assert!(b.dir[1].abs() > 0.999, "bolts are across the plate");
        assert!(
            (b.len - (0.012 + 2.0 * 0.008 + 0.020)).abs() < 1e-6,
            "grip plus head and nut: {}",
            b.len
        );
        let d = edge(b.at, &g.corners, 1);
        assert!(d >= 1.2 * 0.022 - 1e-9, "edge distance {d}");
    }
    // the plate reaches the support edge (x = 0.1) and the last bolt is one edge distance from the tip
    let xmin = g.corners.iter().map(|c| c[0]).fold(9.0f64, f64::min);
    assert!((xmin - 0.1).abs() < 1e-6, "{xmin}");
    let along = |b: &Bolt| {
        dot(
            sub(b.at, [0.5, 0.0, 1.0]),
            [
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
                std::f64::consts::FRAC_1_SQRT_2,
            ],
        )
    };
    let last = bolts.iter().map(along).fold(0.0f64, f64::max);
    assert!((last - (0.04 + 2.0 * 0.07)).abs() < 1e-6, "{last}");
    let e = run(&format!("{}, edge = \"0.02 m\"}}", &src[..src.len() - 1]))
        .err()
        .expect("edge too small");
    assert!(e.contains("edge"), "{e}");
}
