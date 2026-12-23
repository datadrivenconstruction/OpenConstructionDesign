// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Better shapes for the worst tetrahedra: edges and sides are swapped and points moved, always
//! so that the worst cell of the changed group gets better. Points stay on their edge or face.

use std::collections::{BTreeSet, HashMap};

use super::body::{key, Body};
use super::delaunay::SIDE;
use super::mesher::{lies_on, shared_face, At};
use super::v3::*;
use super::{Ctl, Phase, SolidError};

/// Cells below this quality are worked on.
const WANTED: f64 = 0.3;
/// A new cell is never made worse than this.
const FLOOR: f64 = 0.01;
/// Quality given to "no cell left" when a flat cell on a face is taken off.
const PEELED: f64 = 0.15;

/// Volume over mean edge length: 1 for the regular cell, 0 for a flat one, negative inside out.
pub fn quality([a, b, c, d]: [P3; 4]) -> f64 {
    let s: f64 = [(a, b), (a, c), (a, d), (b, c), (b, d), (c, d)]
        .iter()
        .map(|&(p, q)| {
            let e = sub(p, q);
            dot(e, e)
        })
        .sum();
    std::f64::consts::SQRT_2 * vol6(a, b, c, d) / (s / 6.0).powf(1.5)
}

pub struct Cells {
    pub x: Vec<P3>,
    pub at: Vec<At>,
    pub t: Vec<Option<[usize; 4]>>,
    of: Vec<Vec<usize>>,
}

/// Cells round an edge a-b are (a, b, r[i], r[i + 1]); an open ring ends at the surface.
struct Ring {
    r: Vec<usize>,
    closed: bool,
    cells: Vec<usize>,
}

impl Cells {
    pub fn new(x: Vec<P3>, at: Vec<At>, t: Vec<[usize; 4]>) -> Cells {
        let mut c = Cells { of: vec![vec![]; x.len()], x, at, t: vec![] };
        for t in t {
            c.put(t);
        }
        c
    }
    fn put(&mut self, t: [usize; 4]) {
        for v in t {
            self.of[v].push(self.t.len());
        }
        self.t.push(Some(t));
    }
    fn take(&mut self, i: usize) {
        if let Some(t) = self.t[i].take() {
            for v in t {
                self.of[v].retain(|&j| j != i);
            }
        }
    }
    fn q(&self, t: [usize; 4]) -> f64 {
        quality(t.map(|v| self.x[v]))
    }
    fn cell(&self, i: usize) -> [usize; 4] {
        self.t[i].unwrap_or([0; 4])
    }
    fn worst(&self, cells: &[usize]) -> f64 {
        cells.iter().map(|&i| self.q(self.cell(i))).fold(f64::INFINITY, f64::min)
    }
    fn joined(&self, a: usize, b: usize) -> impl Iterator<Item = usize> + '_ {
        self.of[a].iter().copied().filter(move |&i| self.cell(i).contains(&b))
    }

    fn ring(&self, a: usize, b: usize) -> Option<Ring> {
        let cells: Vec<usize> = self.joined(a, b).collect();
        let mut next: Vec<(usize, usize)> = vec![];
        for &i in &cells {
            let t = self.cell(i);
            let mut o = t.into_iter().filter(|&v| v != a && v != b);
            let (mut x, mut y) = (o.next()?, o.next()?);
            if !even(t, [a, b, x, y]) {
                std::mem::swap(&mut x, &mut y);
            }
            if next.iter().any(|n| n.0 == x || n.1 == y) {
                return None;
            }
            next.push((x, y));
        }
        next.sort_unstable();
        let first = next.iter().find(|n| next.iter().all(|m| m.1 != n.0));
        let (start, closed) = (first.or(next.first())?.0, first.is_none());
        let mut r = vec![start];
        while let Some(n) = next.iter().find(|n| n.0 == r[r.len() - 1]) {
            if n.1 == start {
                break;
            }
            r.push(n.1);
        }
        let covers = if closed { r.len() } else { r.len() - 1 };
        (covers == cells.len()).then_some(Ring { r, closed, cells })
    }
}

/// `u` is an even reordering of `t`.
fn even(t: [usize; 4], u: [usize; 4]) -> bool {
    let p = u.map(|v| t.iter().position(|&w| w == v).unwrap_or(0));
    let mut swaps = 0;
    for i in 0..4 {
        for j in i + 1..4 {
            swaps += usize::from(p[i] > p[j]);
        }
    }
    swaps % 2 == 0
}

type Lines = HashMap<(usize, usize), usize>;

/// Takes the edge a-b out and fills the ring round it in the best way.
fn swap_edge(b: &Body, c: &mut Cells, lines: &Lines, v: usize, w: usize) -> bool {
    if lines.contains_key(&key(v, w)) {
        return false;
    }
    let Some(Ring { r, closed, cells }) = c.ring(v, w) else { return false };
    let n = r.len();
    if n > 8 || (closed && n < 3) {
        return false;
    }
    if !closed && !may_turn(b, c, lines, [v, w], &r, &cells) {
        return false;
    }
    // best[i][j]: triangulation of the ring points i..=j with the best worst cell
    let mut best = [[(f64::INFINITY, 0usize); 8]; 8];
    for d in 2..n {
        for i in 0..n - d {
            let j = i + d;
            let mut top = (f64::NEG_INFINITY, 0);
            for k in i + 1..j {
                let up = c.q([r[i], r[k], r[j], w]);
                let down = c.q([r[i], r[j], r[k], v]);
                let q = best[i][k].0.min(best[k][j].0).min(up).min(down);
                if q > top.0 {
                    top = (q, k);
                }
            }
            best[i][j] = top;
        }
    }
    let new = if n == 2 { PEELED } else { best[0][n - 1].0 };
    let old = c.worst(&cells);
    if new <= old * 1.02 || new <= old || new < FLOOR {
        return false;
    }
    for i in cells {
        c.take(i);
    }
    let mut st = vec![(0, n - 1)];
    while let Some((i, j)) = st.pop() {
        if j - i < 2 {
            continue;
        }
        let k = best[i][j].1;
        c.put([r[i], r[k], r[j], w]);
        c.put([r[i], r[j], r[k], v]);
        st.extend([(i, k), (k, j)]);
    }
    true
}

/// An edge on the surface may turn when both sides belong to one face and hardly bend.
fn may_turn(b: &Body, c: &Cells, lines: &Lines, e: [usize; 2], r: &[usize], own: &[usize]) -> bool {
    let (v, w, s, t) = (e[0], e[1], r[0], r[r.len() - 1]);
    let Some(p) = shared_face(b, &c.x, &c.at, [v, w, s]) else { return false };
    if shared_face(b, &c.x, &c.at, [v, w, t]) != Some(p)
        || !lies_on(b, c.at[s], p)
        || !lies_on(b, c.at[t], p)
        || (r.len() > 2 && lines.contains_key(&key(s, t)))
        || c.joined(s, t).any(|i| !own.contains(&i))
    {
        return false;
    }
    let n = |f: [usize; 3]| {
        let q = f.map(|v| c.x[v]);
        unit(cross(sub(q[1], q[0]), sub(q[2], q[0])))
    };
    let (old, new) = ([n([v, s, w]), n([v, w, t])], [n([v, s, t]), n([w, t, s])]);
    old.iter().all(|&o| new.iter().all(|&m| dot(o, m) > 0.8))
}

/// Two cells with a common side become three round the edge between their far corners.
fn swap_side(c: &mut Cells, i: usize, k: usize) -> bool {
    let t = c.cell(i);
    let (f, d) = (SIDE[k].map(|z| t[z]), t[k]);
    let Some(o) = c.joined(f[0], f[1]).find(|&j| j != i && c.cell(j).contains(&f[2])) else {
        return false;
    };
    let Some(e) = c.cell(o).into_iter().find(|v| !f.contains(v)) else { return false };
    if c.joined(d, e).next().is_some() {
        return false;
    }
    let old = c.worst(&[i, o]);
    let new = [0, 1, 2].map(|k| [f[(k + 1) % 3], f[k], e, d]);
    let q = new.iter().map(|&t| c.q(t)).fold(f64::INFINITY, f64::min);
    if q <= old * 1.02 || q <= old || q < FLOOR {
        return false;
    }
    c.take(i);
    c.take(o);
    new.into_iter().for_each(|t| c.put(t));
    true
}

/// Moves a point step by step to where its worst cell is best.
fn shift(b: &Body, c: &mut Cells, v: usize) -> bool {
    let cells = c.of[v].clone();
    if matches!(c.at[v], At::Corner(_)) || cells.is_empty() {
        return false;
    }
    let before = c.worst(&cells);
    if before > WANTED {
        return false;
    }
    let x = c.x[v];
    let mean: f64 = cells
        .iter()
        .map(|&i| c.cell(i).iter().map(|&w| dist(c.x[w], x)).sum::<f64>() / 3.0)
        .sum::<f64>()
        / cells.len() as f64;
    let mut step = 0.25 * mean;
    let mut q = before;
    for _ in 0..14 {
        if step < 0.0125 * mean {
            break;
        }
        let (old, old_at) = (c.x[v], c.at[v]);
        let mut best = None;
        for (p, at) in moves(b, old, old_at, step) {
            c.x[v] = p;
            let n = c.worst(&cells);
            if n > q + 3e-3 {
                q = n;
                best = Some((p, at));
            }
        }
        (c.x[v], c.at[v]) = best.unwrap_or((old, old_at));
        if best.is_none() {
            step /= 2.0;
        }
    }
    q > before
}

fn moves(b: &Body, x: P3, at: At, step: f64) -> Vec<(P3, At)> {
    match at {
        At::Corner(_) => vec![],
        At::Edge(c, u) => {
            let (l, closed) = (b.curves[c].length(), b.curves[c].closed);
            let ends = [u + step, u - step].map(|u| if closed { u.rem_euclid(l) } else { u });
            let ok = ends.into_iter().filter(|&u| u > 0.0 && u < l);
            ok.map(|u| (b.curve_point(c, u), At::Edge(c, u))).collect()
        }
        At::Face(f) => {
            let Some((_, n)) = b.project(x, f) else { return vec![] };
            let e = if n[0].abs() < 0.6 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
            let s = unit(cross(n, e));
            let t = cross(n, s);
            (0..8)
                .filter_map(|i| {
                    let (sin, cos) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
                    let to = add(x, add(mul(s, step * cos), mul(t, step * sin)));
                    let (p, _) = b.project(to, f)?;
                    // over the rim of the face the nearest point would fold the mesh
                    (0.2 * step..2.0 * step).contains(&dist(p, x)).then_some((p, at))
                })
                .collect()
        }
        At::Inner => (0..27i32)
            .map(|i| [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1])
            .filter(|d| d.iter().filter(|&&k| k != 0).count() % 2 == 1)
            .map(|d| (add(x, mul(unit(d.map(f64::from)), step)), at))
            .collect(),
    }
}

const PAIRS: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];

pub fn improve(b: &Body, c: &mut Cells, lines: &Lines, ctl: &mut Ctl) -> Result<(), SolidError> {
    const ROUNDS: usize = 8;
    for round in 0..ROUNDS {
        let mut bad: Vec<(f64, usize)> = vec![];
        for (i, t) in c.t.iter().enumerate() {
            let q = t.map_or(1.0, |t| c.q(t));
            if q < WANTED {
                bad.push((q, i));
            }
        }
        bad.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut near = BTreeSet::new();
        let mut changed = false;
        for (k, &(_, i)) in bad.iter().enumerate() {
            if k % 256 == 0 {
                ctl.step(Phase::Shapes, round * bad.len() + k, ROUNDS * bad.len())?;
            }
            let Some(t) = c.t[i] else { continue };
            near.extend(t);
            changed |= PAIRS.iter().any(|&(x, y)| {
                let (v, w) = key(t[x], t[y]);
                swap_edge(b, c, lines, v, w)
            }) || (0..4).any(|k| swap_side(c, i, k));
        }
        for v in near {
            changed |= shift(b, c, v);
        }
        if !changed {
            break;
        }
    }
    Ok(())
}
