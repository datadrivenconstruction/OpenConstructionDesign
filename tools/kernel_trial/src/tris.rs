// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What is asked of a triangle mesh, counted here and not by the makers of the mesh.

use crate::hist::Hist;
use crate::solid::Tris;
use crate::vec::*;
use std::collections::BTreeMap;

impl Tris {
    fn at(&self, t: &[u32; 3]) -> [P; 3] {
        [self.p[t[0] as usize], self.p[t[1] as usize], self.p[t[2] as usize]]
    }

    /// Every edge run as often one way as the other. Points are matched by their bits.
    pub fn closed(&self) -> bool {
        let mut id = BTreeMap::new();
        let bits = |p: &P| p.map(|c| (c + 0.0).to_bits());
        let of: Vec<usize> = self
            .p
            .iter()
            .map(|p| {
                let n = id.len();
                *id.entry(bits(p)).or_insert(n)
            })
            .collect();
        let mut e: BTreeMap<(usize, usize), i32> = BTreeMap::new();
        for t in &self.t {
            for k in 0..3 {
                let (a, b) = (of[t[k] as usize], of[t[(k + 1) % 3] as usize]);
                if a != b {
                    *e.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                }
            }
        }
        e.values().all(|n| *n == 0)
    }

    pub fn volume(&self) -> f64 {
        let o = self.p.first().copied().unwrap_or_default();
        self.t
            .iter()
            .map(|t| {
                let [a, b, c] = self.at(t).map(|p| sub(p, o));
                dot(a, cross(b, c)) / 6.0
            })
            .sum()
    }

    pub fn area(&self) -> f64 {
        self.t
            .iter()
            .map(|t| {
                let [a, b, c] = self.at(t);
                0.5 * len(cross(sub(b, a), sub(c, a)))
            })
            .sum()
    }

    /// How often the skin winds about `p`: 1 inside, 0 outside, anything else is a broken skin.
    fn winds(&self, p: P, d: P) -> i32 {
        let mut n = 0;
        for t in &self.t {
            let [a, b, c] = self.at(t);
            let (e, f) = (sub(b, a), sub(c, a));
            let h = cross(d, f);
            let det = dot(e, h);
            if det == 0.0 {
                continue;
            }
            let s = sub(p, a);
            let u = dot(s, h) / det;
            let q = cross(s, e);
            let v = dot(d, q) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && dot(f, q) / det > 0.0 {
                n += if det < 0.0 { 1 } else { -1 };
            }
        }
        n
    }

    /// Sample points on the wrong side of the skin, and how many were asked. Points nearer than
    /// `near` to any tool surface are left out: there the facets decide.
    pub fn misses(&self, h: &Hist, near: f64) -> (usize, usize) {
        let mut g = Rng::new(self.t.len() as u64 ^ 0xa5a5);
        let (tools, size) = (h.tools().collect::<Vec<_>>(), h.size());
        let dirs = [[0.5377, 0.2311, 0.8112], [-0.3713, 0.8519, 0.3691], [0.6173, -0.5519, 0.5607]];
        let (mut bad, mut asked, mut tries) = (0, 0, 0);
        while asked < 300 && tries < 3000 {
            tries += 1;
            let t = tools[g.below(tools.len() as u64) as usize];
            let reach = if tries % 4 == 0 { 0.5 } else { 0.03 };
            let off = [g.unit() - 0.5, g.unit() - 0.5, g.unit() - 0.5];
            let p = add(t.skin(&mut g), mul(off, reach * size));
            if h.margin(p) < near {
                continue;
            }
            asked += 1;
            let want = i32::from(h.holds(p));
            // a ray through an edge may miscount: two other rays then decide
            if self.winds(p, dirs[0]) != want && dirs[1..].iter().all(|d| self.winds(p, *d) != want) {
                bad += 1;
            }
        }
        (bad, asked)
    }
}
