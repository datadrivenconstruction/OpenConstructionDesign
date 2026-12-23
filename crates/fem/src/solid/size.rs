// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element size over the body: the asked size, smaller near tight curves and thin walls, growing
//! by a fixed share of the distance from there.

use std::collections::HashMap;

use super::v3::*;

pub struct Size {
    h: f64,
    grade: f64,
    src: Vec<(P3, f64)>,
    grid: HashMap<[i32; 3], Vec<u32>>,
}

impl Size {
    /// `src` are points with a wanted size; only those that matter are kept.
    pub fn new(h: f64, grade: f64, mut src: Vec<(P3, f64)>) -> Size {
        src.retain(|s| s.1 < h);
        src.sort_by(|a, b| {
            let c = a.1.total_cmp(&b.1);
            (0..3).fold(c, |c, k| c.then(a.0[k].total_cmp(&b.0[k])))
        });
        let mut s = Size { h, grade, src: vec![], grid: HashMap::new() };
        for (p, w) in src {
            if s.at(p) <= 1.05 * w {
                continue;
            }
            let r = (h - w) / grade;
            let lo = s.cell(p.map(|x| x - r));
            let hi = s.cell(p.map(|x| x + r));
            let id = s.src.len() as u32;
            s.src.push((p, w));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        s.grid.entry([x, y, z]).or_default().push(id);
                    }
                }
            }
        }
        s
    }

    fn cell(&self, p: P3) -> [i32; 3] {
        p.map(|x| (x / self.h).floor() as i32)
    }

    pub fn at(&self, p: P3) -> f64 {
        let mut m = self.h;
        for &i in self.grid.get(&self.cell(p)).into_iter().flatten() {
            let (q, w) = self.src[i as usize];
            if w >= m {
                break;
            }
            m = m.min(w + self.grade * dist(p, q));
        }
        m
    }
}
