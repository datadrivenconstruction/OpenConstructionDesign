// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls and openings of the view level by place: what the cursor asks on every move.

use crate::editor::Wall;
use crate::snap::SnapWall;
use ddc_geom::V2;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// Never given twice, so two indexes never read alike.
static STAMP: AtomicU64 = AtomicU64::new(1);

use crate::opening_tool::Placed;

/// Cell side, m.
const CELL: f64 = 4.0;
/// A wall over more cells than this is looked at by every query.
const WIDE: i64 = 64;

#[cfg(test)]
thread_local! {
    /// Walls looked at by [`Near::slots`].
    pub(crate) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Box of a wall with its thickness: low x, low y, high x, high y.
type Bb = [f64; 4];

/// Slots are positions in the snap walls; ids name the walls in the editor list, which a view
/// with hidden elements may shorten.
#[derive(Default)]
pub struct Near {
    ids: Vec<i64>,
    boxes: Vec<Bb>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    wide: Vec<usize>,
    openings: HashMap<i64, Vec<i64>>,
    stamp: u64,
}

fn bb(w: &Wall, s: &SnapWall) -> Bb {
    let chord = (w.b - w.a).len();
    let b = w.bulge.abs();
    // an arc leaves its chord by the sagitta, and past a half turn it is wider than the chord too
    let bend = if b <= 1.0 { b * chord / 2.0 } else { chord * (1.0 + b * b) / (2.0 * b) };
    let pad = bend + s.mid.abs() + s.half;
    [w.a.x.min(w.b.x) - pad, w.a.y.min(w.b.y) - pad, w.a.x.max(w.b.x) + pad, w.a.y.max(w.b.y) + pad]
}

/// Cells of a box, `None` for more than `most`.
fn span(b: Bb, most: i64) -> Option<impl Iterator<Item = (i64, i64)>> {
    let c = |v: f64| (v / CELL).floor() as i64;
    let (x0, y0, x1, y1) = (c(b[0]), c(b[1]), c(b[2]), c(b[3]));
    let n = x1.saturating_sub(x0).saturating_add(1).saturating_mul(y1.saturating_sub(y0).saturating_add(1));
    (n <= most).then(|| (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
}

impl Near {
    pub(crate) fn build(walls: &[Wall], snaps: &[SnapWall], openings: &[Placed]) -> Near {
        let mut n = Near::default();
        for (w, s) in walls.iter().zip(snaps) {
            n.ids.push(w.id);
            n.boxes.push(bb(w, s));
            n.place(n.ids.len() - 1);
        }
        n.stamp = STAMP.fetch_add(1, Ordering::Relaxed);
        for o in openings {
            n.openings.entry(o.wall).or_default().push(o.id);
        }
        n
    }

    fn place(&mut self, slot: usize) {
        match span(self.boxes[slot], WIDE) {
            Some(cells) => cells.for_each(|c| self.cells.entry(c).or_default().push(slot)),
            None => self.wide.push(slot),
        }
    }

    /// The wall at `slot` was edited in place.
    pub(crate) fn set_wall(&mut self, slot: usize, w: &Wall, s: &SnapWall) {
        if slot >= self.ids.len() {
            return;
        }
        match span(self.boxes[slot], WIDE) {
            Some(cells) => cells.for_each(|c| {
                if let Some(v) = self.cells.get_mut(&c) {
                    v.retain(|&x| x != slot);
                }
            }),
            None => self.wide.retain(|&x| x != slot),
        }
        (self.ids[slot], self.boxes[slot]) = (w.id, bb(w, s));
        self.place(slot);
        self.stamp = STAMP.fetch_add(1, Ordering::Relaxed);
    }

    /// An opening was added, moved to another wall or removed.
    pub(crate) fn set_opening(&mut self, id: i64, was: Option<i64>, now: Option<i64>) {
        if was == now {
            return;
        }
        if let Some(v) = was.and_then(|w| self.openings.get_mut(&w)) {
            v.retain(|&x| x != id);
        }
        if let Some(w) = now {
            self.openings.entry(w).or_default().push(id);
        }
    }

    /// Changes with every edit of the walls.
    pub(crate) fn stamp(&self) -> u64 {
        self.stamp
    }

    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    pub(crate) fn id(&self, slot: usize) -> i64 {
        self.ids[slot]
    }

    pub(crate) fn openings_on(&self, wall: i64) -> &[i64] {
        self.openings.get(&wall).map_or(&[], Vec::as_slice)
    }

    /// Slots of the walls whose box comes within `r` of `p`, in list order.
    pub(crate) fn slots(&self, p: V2, r: f64) -> Vec<usize> {
        let q = [p.x - r, p.y - r, p.x + r, p.y + r];
        let hit = |&i: &usize| {
            #[cfg(test)]
            LOOKED.with(|c| c.set(c.get() + 1));
            let b = self.boxes[i];
            b[0] <= q[2] && b[2] >= q[0] && b[1] <= q[3] && b[3] >= q[1]
        };
        let most = i64::try_from(self.cells.len()).unwrap_or(i64::MAX).max(WIDE);
        // far out the query covers more cells than there are walls to look at
        let Some(cells) = span(q, most) else { return (0..self.ids.len()).filter(hit).collect() };
        let mut out: Vec<usize> = cells.filter_map(|c| self.cells.get(&c)).flatten().chain(&self.wide).copied().collect();
        out.sort_unstable();
        out.dedup();
        out.retain(hit);
        out
    }
}

#[cfg(test)]
mod tests;
