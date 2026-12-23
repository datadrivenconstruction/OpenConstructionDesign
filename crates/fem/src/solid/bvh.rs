// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Box tree over the triangles of a body: nearest point, ray hits, inside test.

use super::v3::*;

struct Node {
    lo: P3,
    hi: P3,
    range: (usize, usize),
    kids: Option<(usize, usize)>,
}

pub struct Bvh {
    order: Vec<usize>,
    nodes: Vec<Node>,
}

/// Nearest point on the body surface.
#[derive(Clone, Copy, Debug)]
pub struct Near {
    pub d2: f64,
    pub tri: usize,
    /// Barycentric coordinates on the triangle.
    pub bc: P3,
}

struct Hit {
    t: f64,
    /// Least barycentric coordinate: how close the ray passes to an edge.
    edge: f64,
}

impl Bvh {
    pub fn new(p: &[P3], t: &[[usize; 3]]) -> Bvh {
        let cen: Vec<P3> = t.iter().map(|t| mix(t.map(|v| p[v]), [1.0 / 3.0; 3])).collect();
        let mut b = Bvh { order: (0..t.len()).collect(), nodes: vec![] };
        b.build(p, t, &cen, 0, t.len());
        b
    }

    fn build(&mut self, p: &[P3], t: &[[usize; 3]], cen: &[P3], l: usize, h: usize) -> usize {
        let id = self.nodes.len();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &i in &self.order[l..h] {
            let (a, b) = bounds(&t[i].map(|v| p[v]));
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        self.nodes.push(Node { lo, hi, range: (l, h), kids: None });
        if h - l > 4 {
            let k = longest(sub(hi, lo));
            self.order[l..h].sort_by(|&a, &b| cen[a][k].total_cmp(&cen[b][k]).then(a.cmp(&b)));
            let m = (l + h) / 2;
            let left = self.build(p, t, cen, l, m);
            let right = self.build(p, t, cen, m, h);
            self.nodes[id].kids = Some((left, right));
        }
        id
    }

    fn box2(&self, n: usize, p: P3) -> f64 {
        let n = &self.nodes[n];
        (0..3).map(|k| (n.lo[k] - p[k]).max(p[k] - n.hi[k]).max(0.0).powi(2)).sum()
    }

    /// Nearest point among the triangles that `ok` accepts.
    pub fn closest(
        &self,
        p: &[P3],
        t: &[[usize; 3]],
        x: P3,
        ok: impl Fn(usize) -> bool,
    ) -> Option<Near> {
        let mut best: Option<Near> = None;
        let mut st = vec![0];
        while let Some(n) = st.pop() {
            if best.is_some_and(|b| self.box2(n, x) > b.d2) {
                continue;
            }
            match self.nodes[n].kids {
                Some((a, b)) => {
                    if self.box2(a, x) < self.box2(b, x) {
                        st.extend([b, a]);
                    } else {
                        st.extend([a, b]);
                    }
                }
                None => {
                    let (l, h) = self.nodes[n].range;
                    for &tri in self.order[l..h].iter().filter(|&&i| ok(i)) {
                        let c = t[tri].map(|v| p[v]);
                        let bc = nearest(c, x);
                        let d = sub(mix(c, bc), x);
                        let d2 = dot(d, d);
                        if best.is_none_or(|b| d2 < b.d2 || (d2 == b.d2 && tri < b.tri)) {
                            best = Some(Near { d2, tri, bc });
                        }
                    }
                }
            }
        }
        best
    }

    fn hits(&self, p: &[P3], t: &[[usize; 3]], o: P3, d: P3) -> Vec<Hit> {
        let mut out = vec![];
        let mut st = vec![0];
        while let Some(n) = st.pop() {
            let n = &self.nodes[n];
            let (mut a, mut b) = (0.0f64, f64::INFINITY);
            for k in 0..3 {
                if d[k] == 0.0 {
                    if o[k] < n.lo[k] || o[k] > n.hi[k] {
                        b = -1.0;
                    }
                    continue;
                }
                let (x, y) = ((n.lo[k] - o[k]) / d[k], (n.hi[k] - o[k]) / d[k]);
                a = a.max(x.min(y));
                b = b.min(x.max(y));
            }
            if a > b + 1e-12 * a.abs() {
                continue;
            }
            if let Some((x, y)) = n.kids {
                st.extend([x, y]);
                continue;
            }
            for &i in &self.order[n.range.0..n.range.1] {
                let c = t[i].map(|v| p[v]);
                let (e1, e2) = (sub(c[1], c[0]), sub(c[2], c[0]));
                let pv = cross(d, e2);
                let det = dot(e1, pv);
                if det == 0.0 {
                    continue;
                }
                let tv = sub(o, c[0]);
                let u = dot(tv, pv) / det;
                let qv = cross(tv, e1);
                let v = dot(d, qv) / det;
                let s = dot(e2, qv) / det;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && s > 0.0 {
                    out.push(Hit { t: s, edge: u.min(v).min(1.0 - u - v) });
                }
            }
        }
        out
    }

    /// Distance to the first hit along `d`.
    pub fn first_hit(&self, p: &[P3], t: &[[usize; 3]], o: P3, d: P3) -> Option<f64> {
        self.hits(p, t, o, d).iter().map(|h| h.t).min_by(f64::total_cmp)
    }

    /// Parity of the hits of a skew ray; a ray that grazes an edge is replaced by the next one.
    pub fn inside(&self, p: &[P3], t: &[[usize; 3]], x: P3) -> bool {
        const DIR: [P3; 5] = [
            [0.5773, 0.6123, 0.5402],
            [-0.3119, 0.8011, 0.5107],
            [0.7741, -0.2213, 0.5932],
            [0.1931, 0.4437, -0.8751],
            [-0.6131, -0.5519, 0.5653],
        ];
        let mut odd = false;
        for d in DIR {
            let h = self.hits(p, t, x, d);
            odd = h.len() % 2 == 1;
            if h.iter().all(|h| h.edge > 1e-9) {
                break;
            }
        }
        odd
    }
}

/// Index of the longest side of a box.
pub fn longest(e: P3) -> usize {
    let mut k = 0;
    for i in 1..3 {
        if e[i] > e[k] {
            k = i;
        }
    }
    k
}

/// Barycentric coordinates of the point of a triangle nearest to `p`, region by region.
fn nearest([a, b, c]: [P3; 3], p: P3) -> P3 {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let s = 1.0 / (va + vb + vc);
    [1.0 - (vb + vc) * s, vb * s, vc * s]
}
