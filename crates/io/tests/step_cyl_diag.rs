// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnosis: why the reader's cylinder mesh is not closed.
use ddc_io::compimport::{read_path, Axes};
use std::collections::HashMap;

#[test]
fn cylinder_open_edges() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step/cylinder_mm.stp");
    let s = read_path(&p, Axes { unit: 1.0, y_up: false }).unwrap();
    let mut out = format!("parts {} warnings {:?}\n", s.parts.len(), s.warnings);
    for q in &s.parts {
        let w = q.body.welded();
        out += &format!("raw pos {} tris {}; welded pos {} tris {} closed {}\n", q.body.pos.len(), q.body.tris.len(), w.pos.len(), w.tris.len(), w.closed());
        let vol = |b: &ddc_geom::component::meshbody::MeshBody| -> f64 {
            b.tris.iter().map(|t| { let [a, b2, c] = t.map(|i| b.pos[i as usize]); a.dot(b2.cross(c)) / 6.0 }).sum()
        };
        let tau = std::f64::consts::TAU;
        let prism = |n: f64| std::f64::consts::PI * 1e-4 * 0.02 * (n / tau) * (tau / n).sin();
        let rt = ddc_geom::component::meshbody::MeshBody::decode(&q.body.encode()).unwrap();
        out += &format!("vol raw {:e} welded {:e} roundtrip {:e}; sizes v1 {} v2 {} bytes; prism48 {:e} prism49 {:e} true {:e}\n", vol(&q.body), vol(&w), vol(&rt), q.body.encode_v1().len(), q.body.encode().len(), prism(48.0), prism(49.0), std::f64::consts::PI * 1e-4 * 0.02);
        let mut e: HashMap<(u32, u32), (i32, i32)> = HashMap::new();
        for t in &w.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let en = e.entry((a.min(b), a.max(b))).or_default();
                if a < b { en.0 += 1 } else { en.1 += 1 }
            }
        }
        let mut bad: Vec<_> = e.iter().filter(|(_, c)| c.0 != c.1).collect();
        bad.sort();
        out += &format!("bad edges {} of {}\n", bad.len(), e.len());
        for ((a, b), c) in bad.iter().take(12) {
            let (pa, pb) = (w.pos[*a as usize], w.pos[*b as usize]);
            out += &format!("  {c:?} ({:.4},{:.4},{:.4}) - ({:.4},{:.4},{:.4})\n", pa.x * 1e3, pa.y * 1e3, pa.z * 1e3, pb.x * 1e3, pb.y * 1e3, pb.z * 1e3);
        }
    }
    panic!("DIAG\n{out}");
}
