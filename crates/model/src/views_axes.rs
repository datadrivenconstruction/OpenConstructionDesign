// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Axis chain of a plan's implicit dimensions: axis to axis along each side of the extent, set
//! between the opening chain and the overall size, which moves out one tier. With three or more
//! axes the first-to-last axis size stands outside the bays, the overall size outside that.

use std::borrow::Cow;

use crate::views::{Side, ViewPrim, WallRow};
use std::f64::consts::FRAC_PI_2;

type P = (f64, f64);

/// The angle to the nearest of the two plan directions, within an eighth of a turn, radians.
pub(crate) fn apart(a: f64) -> f64 {
    a - (a / FRAC_PI_2).round() * FRAC_PI_2
}

/// How far a building stands turned from the plan's own directions, radians within an eighth of
/// a turn: the direction most of the length of `walls` (ends of the straight ones) runs in. Walls
/// that stand upright win over a wing not clearly longer than they are.
pub fn building_turn(walls: impl IntoIterator<Item = (P, P)>) -> f64 {
    /// Walls this far apart in direction still run together, radians.
    const NEAR: f64 = 0.0175;
    // each direction once, in the order drawn, with the length that runs in it
    let mut runs: Vec<(f64, f64)> = vec![];
    let mut at = std::collections::HashMap::new();
    for (a, b) in walls {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (t, l) = (apart(dy.atan2(dx)), dx.hypot(dy));
        if l.is_nan() || l <= 1e-9 {
            continue;
        }
        let k = *at.entry((t * 1e5).round() as i64).or_insert_with(|| {
            runs.push((t, 0.0));
            runs.len() - 1
        });
        runs[k].1 += l;
    }
    let share = |a: f64| -> f64 { runs.iter().filter(|r| apart(r.0 - a).abs() < NEAR).map(|r| r.1).sum() };
    // equal shares: the first wall drawn
    match runs.iter().rev().max_by(|a, b| share(a.0).total_cmp(&share(b.0))) {
        Some(r) if r.0.abs() >= NEAR && share(r.0) > 1.5 * share(0.0) => r.0,
        _ => 0.0,
    }
}

/// `p` turned by `t` radians about the origin.
pub fn turned(p: P, t: f64) -> P {
    if t == 0.0 {
        return p;
    }
    let (s, c) = t.sin_cos();
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

/// `p` turned by `-t`, exactly along x or y where it runs so within a millimetre.
pub(crate) fn straightened(a: P, b: P, t: f64) -> (P, P) {
    const FLAT: f64 = 1e-3;
    let (mut a, mut b) = (turned(a, -t), turned(b, -t));
    if t != 0.0 && (a.1 - b.1).abs() < FLAT {
        a.1 = (a.1 + b.1) / 2.0;
        b.1 = a.1;
    } else if t != 0.0 && (a.0 - b.0).abs() < FLAT {
        a.0 = (a.0 + b.0) / 2.0;
        b.0 = a.0;
    }
    (a, b)
}

/// A plan's walls as they stand along the sides of the building, and its axes there.
pub(crate) struct Square<'a> {
    pub turn: f64,
    /// Borrowed where the building stands straight.
    pub walls: Cow<'a, [WallRow]>,
    /// The extent of the cut walls along the building.
    pub bbox: [f64; 4],
}

impl<'a> Square<'a> {
    pub fn of(walls: &'a [WallRow], cuts: &[ViewPrim], bbox: [f64; 4]) -> Square<'a> {
        let turn = building_turn(walls.iter().filter(|w| w.arc.is_none()).map(|w| (w.a, w.b)));
        if turn == 0.0 {
            return Square { turn, walls: Cow::Borrowed(walls), bbox };
        }
        let mut walls = walls.to_vec();
        for w in walls.iter_mut() {
            match &mut w.arc {
                None => (w.a, w.b) = straightened(w.a, w.b, turn),
                Some(x) => {
                    let own = |v: ddc_geom::V2| {
                        let q = turned((v.x, v.y), -turn);
                        ddc_geom::v2(q.0, q.1)
                    };
                    (x.a, x.b, x.center, x.start) = (own(x.a), own(x.b), own(x.center), x.start - turn);
                    (w.a, w.b) = (turned(w.a, -turn), turned(w.b, -turn));
                }
            }
        }
        let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in cuts {
            let ViewPrim::Cut { ring, .. } = p else { continue };
            for q in ring.iter().map(|q| turned(*q, -turn)) {
                bb = [bb[0].min(q.0), bb[1].min(q.1), bb[2].max(q.0), bb[3].max(q.1)];
            }
        }
        Square { turn, walls: Cow::Owned(walls), bbox: bb }
    }

    /// The axis chains of the plan `prims` added to its implicit chains, both along the building.
    pub fn grid_chains(&self, prims: &mut Vec<ViewPrim>) {
        if self.turn == 0.0 {
            return grid_chains(prims, self.bbox);
        }
        let (mut own, rest): (Vec<_>, Vec<_>) = std::mem::take(prims).into_iter().partition(|p| matches!(p, ViewPrim::Dim { .. }));
        *prims = rest;
        for p in own.iter_mut() {
            if let ViewPrim::Dim { a, b, .. } = p {
                (*a, *b) = (turned(*a, -self.turn), turned(*b, -self.turn));
            }
        }
        own.extend(prims.iter().filter_map(|p| match p {
            ViewPrim::Grid { label, a, b, bubbles } => {
                let (a, b) = straightened(*a, *b, self.turn);
                Some(ViewPrim::Grid { label: label.clone(), a, b, bubbles: *bubbles })
            }
            _ => None,
        }));
        grid_chains(&mut own, self.bbox);
        own.retain(|p| matches!(p, ViewPrim::Dim { .. }));
        self.back(&mut own);
        prims.extend(own);
    }

    /// Turns dimensions measured along the building to where they stand on the plan.
    pub fn back(&self, dims: &mut [ViewPrim]) {
        for p in dims {
            if let ViewPrim::Dim { a, b, .. } = p {
                (*a, *b) = (turned(*a, self.turn), turned(*b, self.turn));
            }
        }
    }
}

/// The axis chains of a level without cut walls (a frame): they span the grid itself, along the
/// direction it stands in.
pub(crate) fn frame_chains(prims: &mut Vec<ViewPrim>) {
    let ends: Vec<(P, P)> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Grid { a, b, .. } => Some((*a, *b)),
            _ => None,
        })
        .collect();
    let turn = building_turn(ends.iter().copied());
    let mut bbox = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for q in ends.iter().flat_map(|e| [e.0, e.1]).map(|q| turned(q, -turn)) {
        bbox = [bbox[0].min(q.0), bbox[1].min(q.1), bbox[2].max(q.0), bbox[3].max(q.1)];
    }
    if bbox[0].is_finite() {
        Square { turn, walls: Cow::Borrowed(&[]), bbox }.grid_chains(prims);
    }
}

/// Positions of the axes square to one side, inside the extent `[lo, hi]`, sorted, once each.
fn axes(prims: &[ViewPrim], vertical: bool, lo: f64, hi: f64) -> Vec<f64> {
    let mut v: Vec<f64> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Grid { a, b, .. } => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = dx.hypot(dy);
                if l < 1e-9 {
                    None
                } else if vertical && (dx / l).abs() < 1e-6 {
                    Some(a.0)
                } else if !vertical && (dy / l).abs() < 1e-6 {
                    Some(a.1)
                } else {
                    None
                }
            }
            _ => None,
        })
        .filter(|t| *t >= lo - 1e-6 && *t <= hi + 1e-6)
        .collect();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    v
}

/// Adds the axis chains (tier 1) to the implicit chains of `prims`; the overall size of a side
/// with an axis chain goes to tier 2. Sides with fewer than two axes keep their two tiers.
pub(crate) fn grid_chains(prims: &mut Vec<ViewPrim>, bb: [f64; 4]) {
    let xs = axes(prims, true, bb[0], bb[2]);
    let ys = axes(prims, false, bb[1], bb[3]);
    let mut add = vec![];
    for side in [Side::South, Side::North, Side::West, Side::East] {
        let horiz = matches!(side, Side::South | Side::North);
        let pts = if horiz { &xs } else { &ys };
        if pts.len() < 2 {
            continue;
        }
        let c = match side {
            Side::South => bb[1],
            Side::North => bb[3],
            Side::West => bb[0],
            Side::East => bb[2],
        };
        let pt = |t: f64| if horiz { (t, c) } else { (c, t) };
        let span = pts.len() >= 3;
        for p in prims.iter_mut() {
            if let ViewPrim::Dim { side: s, chain, .. } = p {
                if *s == side && *chain == 1 {
                    *chain = if span { 3 } else { 2 };
                }
            }
        }
        if span {
            let (lo, hi) = (pts[0], pts[pts.len() - 1]);
            add.push(ViewPrim::Dim { side, chain: 2, a: pt(lo), b: pt(hi), value: hi - lo });
        }
        for w in pts.windows(2) {
            add.push(ViewPrim::Dim {
                side,
                chain: 1,
                a: pt(w[0]),
                b: pt(w[1]),
                value: w[1] - w[0],
            });
        }
    }
    prims.extend(add);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(x0: f64, y0: f64, x1: f64, y1: f64) -> ViewPrim {
        ViewPrim::Grid {
            label: String::new(),
            a: (x0, y0),
            b: (x1, y1),
            bubbles: (true, true),
        }
    }

    #[test]
    fn axis_chain_sits_between_openings_and_overall() {
        let bb = [0.0, 0.0, 12.0, 6.0];
        let mut p = vec![
            ViewPrim::Dim {
                side: Side::South,
                chain: 1,
                a: (0.0, 0.0),
                b: (12.0, 0.0),
                value: 12.0,
            },
            grid(0.2, -2.0, 0.2, 8.0),
            grid(6.0, -2.0, 6.0, 8.0),
            grid(11.8, -2.0, 11.8, 8.0),
            grid(-2.0, 3.0, 14.0, 3.0),
        ];
        grid_chains(&mut p, bb);
        let tier = |s: Side, c: u8| {
            p.iter()
                .filter(|q| {
                    matches!(q, ViewPrim::Dim { side, chain, .. } if *side == s && *chain == c)
                })
                .count()
        };
        assert_eq!(tier(Side::South, 2), 1, "first to last axis");
        assert_eq!(tier(Side::South, 3), 1, "overall moved out twice");
        // the fixture has no North overall size to move out, only the axis span
        assert_eq!(tier(Side::North, 2), 1);
        assert_eq!(tier(Side::North, 3), 0);
        assert_eq!(tier(Side::West, 2), 0, "one axis: no span");
        assert_eq!(tier(Side::South, 1), 2, "two bays");
        assert_eq!(tier(Side::North, 1), 2);
        assert_eq!(tier(Side::West, 1), 0, "one axis: no chain");
        let total: f64 = p
            .iter()
            .filter_map(|q| match q {
                ViewPrim::Dim { side: Side::South, chain: 1, value, .. } => Some(*value),
                _ => None,
            })
            .sum();
        assert!((total - 11.6).abs() < 1e-9);
    }
}
