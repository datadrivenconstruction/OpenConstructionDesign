// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pieces of two underlays that are the same: the ground of the exchange with hand edits kept
//! and of the comparison of two versions.

use std::collections::HashMap;
use std::f64::consts::TAU;

use ddc_io::drawing_model::{Pick, Underlay};

pub(super) type P = (f64, f64);

/// The same point of two versions lies this close (m).
pub(super) const NEAR: f64 = 1e-4;
/// Search cell (m), well above [`NEAR`].
const CELL: f64 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Line,
    Arc,
    Text,
    Ring,
    Fill,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Line, Kind::Arc, Kind::Text, Kind::Ring, Kind::Fill];
}

pub(super) fn count(u: &Underlay, k: Kind) -> usize {
    match k {
        Kind::Line => u.lines.len(),
        Kind::Arc => u.arcs.len(),
        Kind::Text => u.texts.len(),
        Kind::Ring => u.closed.len(),
        Kind::Fill => u.fills.len(),
    }
}

pub(super) fn layer(u: &Underlay, k: Kind, i: usize) -> &str {
    match k {
        Kind::Line => &u.lines[i].layer,
        Kind::Arc => &u.arcs[i].layer,
        Kind::Text => &u.texts[i].layer,
        Kind::Ring => &u.closed[i].layer,
        Kind::Fill => &u.fills[i].layer,
    }
}

/// Every piece of `u`.
pub(super) fn whole(u: &Underlay) -> Pick {
    Pick {
        lines: (0..u.lines.len()).collect(),
        arcs: (0..u.arcs.len()).collect(),
        texts: (0..u.texts.len()).collect(),
        closed: (0..u.closed.len()).collect(),
        fills: (0..u.fills.len()).collect(),
    }
}

pub(super) fn add_to(pk: &mut Pick, k: Kind, i: usize) {
    match k {
        Kind::Line => pk.lines.push(i),
        Kind::Arc => pk.arcs.push(i),
        Kind::Text => pk.texts.push(i),
        Kind::Ring => pk.closed.push(i),
        Kind::Fill => pk.fills.push(i),
    }
}

fn middle(pts: &[P]) -> P {
    let n = pts.len().max(1) as f64;
    let s = pts.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    (s.0 / n, s.1 / n)
}

/// The point a piece is found by.
pub(super) fn at(u: &Underlay, k: Kind, i: usize) -> P {
    match k {
        Kind::Line => middle(&[u.lines[i].a, u.lines[i].b]),
        Kind::Arc => u.arcs[i].c,
        Kind::Text => u.texts[i].pos,
        Kind::Ring => middle(&u.closed[i].pts),
        Kind::Fill => u.fills[i].loops.first().map_or((0.0, 0.0), |l| middle(l)),
    }
}

pub(super) fn near(a: P, b: P) -> bool {
    (a.0 - b.0).abs() <= NEAR && (a.1 - b.1).abs() <= NEAR
}

fn near_all(a: &[P], b: &[P]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| near(*p, *q))
}

pub(super) fn same_turn(a: f64, b: f64) -> bool {
    let d = (a - b).rem_euclid(TAU);
    d.min(TAU - d) <= 1e-4
}

/// The same geometry and text; the layer is not asked.
pub(super) fn same_shape(u: &Underlay, k: Kind, i: usize, v: &Underlay, j: usize) -> bool {
    match k {
        Kind::Line => {
            let (a, b) = (&u.lines[i], &v.lines[j]);
            near(a.a, b.a) && near(a.b, b.b) || near(a.a, b.b) && near(a.b, b.a)
        }
        Kind::Arc => {
            let (a, b) = (&u.arcs[i], &v.arcs[j]);
            let (s, t) = (a.a1 - a.a0, b.a1 - b.a0);
            near(a.c, b.c)
                && (a.r - b.r).abs() <= NEAR
                && (s - t).abs() <= 1e-4
                && (s >= TAU - 1e-4 || same_turn(a.a0, b.a0))
        }
        Kind::Text => {
            let (a, b) = (&u.texts[i], &v.texts[j]);
            near(a.pos, b.pos)
                && a.text == b.text
                && (a.height - b.height).abs() <= NEAR
                && same_turn(a.rotation, b.rotation)
        }
        Kind::Ring => near_all(&u.closed[i].pts, &v.closed[j].pts),
        Kind::Fill => {
            let (a, b) = (&u.fills[i], &v.fills[j]);
            a.solid == b.solid
                && a.pattern == b.pattern
                && a.loops.len() == b.loops.len()
                && a.loops.iter().zip(&b.loops).all(|(p, q)| near_all(p, q))
        }
    }
}

/// Pieces by a point of theirs; a piece taken is not found again.
pub(super) struct Index(HashMap<(Kind, i64, i64), Vec<u32>>);

fn cell(v: f64) -> i64 {
    (v / CELL).floor() as i64
}

impl Index {
    pub fn new(u: &Underlay) -> Index {
        let mut ix = Index(HashMap::new());
        for k in Kind::ALL {
            for i in 0..count(u, k) {
                ix.put(k, at(u, k, i), i);
            }
        }
        ix
    }

    pub fn empty() -> Index {
        Index(HashMap::new())
    }

    pub fn put(&mut self, k: Kind, p: P, i: usize) {
        self.0.entry((k, cell(p.0), cell(p.1))).or_default().push(i as u32);
    }

    fn find(&self, k: Kind, p: P, rank: impl Fn(usize) -> Option<f64>) -> Option<((Kind, i64, i64), usize)> {
        /// Pieces of one cell looked at: alike ones in thousands are as good as each other.
        const MOST: usize = 4096;
        let mut best: Option<(f64, (Kind, i64, i64), usize)> = None;
        for x in cell(p.0 - NEAR)..=cell(p.0 + NEAR) {
            for y in cell(p.1 - NEAR)..=cell(p.1 + NEAR) {
                let key = (k, x, y);
                let Some(v) = self.0.get(&key) else { continue };
                for (n, &i) in v.iter().enumerate().take(MOST) {
                    let Some(r) = rank(i as usize) else { continue };
                    if best.as_ref().is_none_or(|b| r < b.0) {
                        best = Some((r, key, n));
                    }
                }
            }
        }
        best.map(|(_, key, n)| (key, n))
    }

    /// The piece near `p` with the least `rank`; `None` of it refuses one.
    pub fn take(&mut self, k: Kind, p: P, rank: impl Fn(usize) -> Option<f64>) -> Option<usize> {
        let (key, n) = self.find(k, p, rank)?;
        self.0.get_mut(&key).map(|v| v.remove(n) as usize)
    }

    /// Whether `v` (the indexed underlay) has the shape of piece `i` of `u`.
    pub fn has(&self, v: &Underlay, k: Kind, u: &Underlay, i: usize) -> bool {
        self.find(k, at(u, k, i), |j| same_shape(u, k, i, v, j).then_some(0.0)).is_some()
    }

    /// The piece of `v` (the indexed underlay) that is piece `i` of `u`, one of its layer first.
    pub fn take_same(&mut self, v: &Underlay, k: Kind, u: &Underlay, i: usize, same_layer: bool) -> Option<usize> {
        self.take(k, at(u, k, i), |j| {
            let same = layer(u, k, i) == layer(v, k, j);
            ((same || !same_layer) && same_shape(u, k, i, v, j)).then_some(if same { 0.0 } else { 1.0 })
        })
    }

    /// What was not taken, in order.
    pub fn rest(self) -> Vec<(Kind, usize)> {
        let mut v: Vec<(Kind, usize)> =
            self.0.into_iter().flat_map(|((k, _, _), v)| v.into_iter().map(move |i| (k, i as usize))).collect();
        v.sort_unstable_by_key(|(k, i)| (*k as u8, *i));
        v
    }
}
