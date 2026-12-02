// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One measurement of an element body for every kind of element: the volume of a closed shell.
//! Used where the model holds no quantity of its own; a measured model value always wins.

use std::collections::HashMap;

/// State of the body of an element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shell {
    /// Closed and consistently oriented: the volume is the enclosed volume, m3.
    Closed(f64),
    /// Triangles that do not enclose a volume.
    Open,
    /// No triangles.
    Absent,
}

/// Measurements by (model table, element id).
pub type MeasureMap = HashMap<(String, i64), Shell>;

/// Shell and volume of a triangle body (metres). Vertices at the same place count as one, so
/// bodies with duplicated vertices per face are measured like indexed ones.
pub fn measure_body(positions: &[[f32; 3]], tris: &[[u32; 3]]) -> Shell {
    if tris.is_empty() {
        return Shell::Absent;
    }
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut weld: Vec<u32> = Vec::with_capacity(positions.len());
    for p in positions {
        let q = [0, 1, 2].map(|k| (f64::from(p[k]) * 1e5).round() as i64);
        let n = ids.len() as u32;
        weld.push(*ids.entry(q).or_insert(n));
    }
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    let mut vol = 0.0f64;
    for t in tris {
        let Some(c) = t.iter().map(|&i| positions.get(i as usize).copied()).collect::<Option<Vec<_>>>() else {
            return Shell::Open;
        };
        let w = t.map(|i| weld[i as usize]);
        if w[0] == w[1] || w[1] == w[2] || w[0] == w[2] {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (w[k], w[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
        let [a, b, d] = [c[0], c[1], c[2]].map(|p| p.map(f64::from));
        vol += a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0]) + a[2] * (b[0] * d[1] - b[1] * d[0]);
    }
    let v = (vol / 6.0).abs();
    if edges.is_empty() || edges.values().any(|&n| n != 0) || !v.is_finite() || v < 1e-9 {
        Shell::Open
    } else {
        Shell::Closed(v)
    }
}
