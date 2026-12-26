// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Time of a section through many imported bodies. Red on purpose, never merge.
use ddc_geom::{mesh::Mesh, v3};
use ddc_model::{Model, SectionSpec, ViewKind};

/// A drum of `n` sides and `h` bands standing at (x, y).
fn drum(x: f64, y: f64, z: f64, n: u32, h: u32) -> Mesh {
    let mut positions = vec![];
    for k in 0..=h {
        for i in 0..n {
            let a = f64::from(i) / f64::from(n) * std::f64::consts::TAU;
            positions.push(v3(x + 0.8 * a.cos(), y + 0.8 * a.sin(), z + 2.5 * f64::from(k) / f64::from(h)));
        }
    }
    let (low, top) = (positions.len() as u32, positions.len() as u32 + 1);
    positions.push(v3(x, y, z));
    positions.push(v3(x, y, z + 2.5));
    let mut triangles = vec![];
    for i in 0..n {
        let j = (i + 1) % n;
        for k in 0..h {
            let (a, b, c, d) = (k * n + i, k * n + j, (k + 1) * n + j, (k + 1) * n + i);
            triangles.extend([[a, b, c], [a, c, d]]);
        }
        triangles.extend([[low, j, i], [top, h * n + i, h * n + j]]);
    }
    Mesh { positions, triangles, ..Default::default() }
}

#[test]
fn cost_of_a_section_through_imported_bodies() {
    let mut out = vec![];
    for cut in [50usize, 100, 200] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let mut tris = 0;
        for i in 0..cut * 4 {
            // one row stands in the section line, three behind it
            let (row, k) = (i % 4, i / 4);
            let b = drum((k % 25) as f64 * 2.0, row as f64 * 3.0 + 0.1, (k / 25) as f64 * 3.0, 24, 20);
            tris += b.triangles.len();
            m.add_mesh(Some(l), "Generic", "drum", &b).unwrap();
        }
        let s = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-3.0, 0.0), b: (60.0, 0.0), depth: 20.0, far_clip: false, steps: vec![] };
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let n = m.section_view(&s, &[]).unwrap().prims.len();
            out.push(format!("COST crossed {cut} of {} bodies, {tris} triangles | section {} ms | {n} lines and faces", cut * 4, t.elapsed().as_millis()));
        }
    }
    panic!("\n{}", out.join("\n"));
}
