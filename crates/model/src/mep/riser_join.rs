// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A new riser meets the risers of its system already there: one storey's riser stands on the
//! one below (end to end, on its axis) instead of overlapping it, and a riser that already passes
//! the level is tapped instead of doubled. Without this every storey after the first, and every
//! level of a building whose generator already laid the risers, was refused as blocked.

use ddc_geom::math::{v2, v3, V2, V3};

const EPS: f64 = 1e-6;

/// A vertical piece of a run that crosses a level: a riser of its system.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stack {
    pub system: String,
    pub at: V2,
    pub z0: f64,
    pub z1: f64,
}

/// The riser `a..b` as a stack when it is vertical and crosses one of the level elevations
/// (drops to fixtures stay inside a storey and are no risers).
pub(super) fn stack_of(system: &str, a: V3, b: V3, levels: &[f64]) -> Option<Stack> {
    upright(system, a, b).filter(|s| crosses(s, levels))
}

fn crosses(s: &Stack, levels: &[f64]) -> bool {
    levels.iter().any(|&z| s.z0 < z - EPS && s.z1 > z + EPS)
}

/// A vertical piece inside one storey: a drop to a fixture, or the foot of a layout's riser.
pub(super) fn foot_of(system: &str, a: V3, b: V3, levels: &[f64]) -> Option<Stack> {
    upright(system, a, b).filter(|s| !crosses(s, levels))
}

fn upright(system: &str, a: V3, b: V3) -> Option<Stack> {
    let (z0, z1) = (a.z.min(b.z), a.z.max(b.z));
    (v2(a.x - b.x, a.y - b.y).len() < EPS && z1 - z0 > EPS).then(|| Stack {
        system: system.to_string(),
        at: v2(a.x, a.y),
        z0,
        z1,
    })
}

/// The stacks with the foot the riser of a layout asked at `at` stands on: the riser of the
/// lowest storey served crosses no level. Only where no stack of the system is there yet, and
/// only the piece nearest to the point and under `layer`: the others are drops.
pub(super) fn with_foot(stacks: &[Stack], feet: &[Stack], system: &str, at: V2, reach: f64, layer: f64) -> Vec<Stack> {
    let near = |s: &&Stack| s.system == system && (s.at - at).len() <= reach + EPS;
    let mut out = stacks.to_vec();
    if !stacks.iter().any(|s| near(&s)) {
        let d = |s: &Stack| (s.at - at).len();
        let under = feet.iter().filter(near).filter(|s| s.z1 < layer - EPS);
        out.extend(under.min_by(|a, b| d(a).total_cmp(&d(b)).then(b.z1.total_cmp(&a.z1))).cloned());
    }
    out
}

/// How far in plan a riser may stand from the point asked: `free_riser_spot` moves it that far.
const SHIFT_M: f64 = 1.5;

/// The riser of the lowest storey that reaches `layer` near `at`. It crosses no level, and a
/// later part of that storey has to branch off it, not stand a second one beside it.
pub(super) fn standing_riser(risers: &[Stack], system: &str, at: V2, layer: f64) -> Option<Stack> {
    let d = |s: &Stack| (s.at - at).len();
    let near = |s: &&Stack| s.system == system && d(s) <= SHIFT_M + EPS && s.z0 <= layer + EPS && s.z1 >= layer - EPS;
    risers.iter().filter(near).min_by(|a, b| d(a).total_cmp(&d(b))).cloned()
}

/// The vertical pieces that stand alone: one that ends on a connector is a drop, not a riser.
pub(super) fn stand_alone(mut risers: Vec<Stack>, ports: &[V3]) -> Vec<Stack> {
    risers.retain(|s| {
        !ports.iter().any(|p| (v2(p.x, p.y) - s.at).len() < 1e-3 && ((p.z - s.z0).abs() < 1e-3 || (p.z - s.z1).abs() < 1e-3))
    });
    risers
}

/// How the riser asked at a plan point meets the stacks of its system.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Join {
    /// A stack already passes the layer the branches leave at: they tee into it.
    Through(V3, V3),
    /// A new riser `a..b` (a below), ending on the stacks below and above at these joints.
    New {
        a: V3,
        b: V3,
        below: Option<V3>,
        above: Option<V3>,
    },
}

/// The riser of `system` asked at `at` over `z0..z1`, its branches leaving at `layer`. Stacks of
/// the system within `reach` in plan count as the same column (nearest first).
pub(super) fn join_riser(
    stacks: &[Stack],
    system: &str,
    at: V2,
    reach: f64,
    (z0, z1): (f64, f64),
    layer: f64,
) -> Join {
    let mut near: Vec<&Stack> = stacks
        .iter()
        .filter(|s| s.system == system && (s.at - at).len() <= reach + EPS)
        .collect();
    near.sort_by(|a, b| (a.at - at).len().total_cmp(&(b.at - at).len()));
    if let Some(s) = near.iter().find(|s| s.z0 <= layer + EPS && s.z1 >= layer - EPS) {
        return Join::Through(v3(s.at.x, s.at.y, s.z0), v3(s.at.x, s.at.y, s.z1));
    }
    // a stack ending inside the span sets the axis: the new riser continues it
    let ends_in = |s: &Stack| (s.z1 >= z0 - EPS && s.z1 <= z1) || (s.z0 >= z0 && s.z0 <= z1 + EPS);
    let p = near.iter().find(|s| ends_in(s)).map_or(at, |s| s.at);
    let (mut lo, mut hi) = (z0, z1);
    let (mut below, mut above) = (None, None);
    for s in near.iter().filter(|s| (s.at - p).len() < EPS) {
        if s.z0 < lo && s.z1 >= lo - EPS && s.z1 < hi {
            lo = s.z1;
            below = Some(v3(p.x, p.y, lo));
        }
        if s.z1 > hi && s.z0 <= hi + EPS && s.z0 > lo {
            hi = s.z0;
            above = Some(v3(p.x, p.y, hi));
        }
    }
    Join::New {
        a: v3(p.x, p.y, lo),
        b: v3(p.x, p.y, hi),
        below,
        above,
    }
}

/// The span of a new riser, drawn out to the stack of its system that ends short of it: down to
/// `limits.0` and up to `limits.1` at most. A stack already met on that side leaves it as it is.
pub(super) fn reach_span(
    stacks: &[Stack],
    system: &str,
    at: V2,
    reach: f64,
    (z0, z1): (f64, f64),
    limits: (Option<f64>, Option<f64>),
) -> (f64, f64) {
    let near = || stacks.iter().filter(|s| s.system == system && (s.at - at).len() <= reach + EPS);
    let met = |z: f64| near().any(|s| s.z0 <= z + EPS && s.z1 >= z - EPS);
    let below = |floor: f64| {
        near().map(|s| s.z1).filter(|z| *z < z0 && *z >= floor - EPS).reduce(f64::max)
    };
    let above = |roof: f64| {
        near().map(|s| s.z0).filter(|z| *z > z1 && *z <= roof + EPS).reduce(f64::min)
    };
    let lo = limits.0.filter(|_| !met(z0)).and_then(below).unwrap_or(z0);
    let hi = limits.1.filter(|_| !met(z1)).and_then(above).unwrap_or(z1);
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_part_takes_the_riser_that_was_moved_and_no_drop() {
        let up = |x: f64, z0: f64| Stack { system: "Power".into(), at: v2(x, 0.0), z0, z1: 2.7 };
        let at = v2(0.0, 0.0);
        assert_eq!(standing_riser(&[up(1.2, 2.1)], "Power", at, 2.7), Some(up(1.2, 2.1)));
        assert_eq!(standing_riser(&[up(1.2, 2.1), up(0.3, 2.1)], "Power", at, 2.7), Some(up(0.3, 2.1)));
        assert_eq!(standing_riser(&[up(2.0, 2.1)], "Power", at, 2.7), None);
        assert_eq!(standing_riser(&[up(0.0, 2.1)], "Cold", at, 2.7), None);
        // the drop to a socket at the asked point ends on its connector
        let alone = stand_alone(vec![up(0.0, 0.3), up(1.2, 2.1)], &[v3(0.0, 0.0, 0.3)]);
        assert_eq!(alone, vec![up(1.2, 2.1)]);
    }

    fn st(x: f64, z0: f64, z1: f64) -> Stack {
        Stack {
            system: "Cold".into(),
            at: v2(x, 0.0),
            z0,
            z1,
        }
    }

    #[test]
    fn a_layouts_riser_stands_on_the_foot_below_and_not_on_a_drop() {
        let (foot, drop) = (st(1.0, 1.9, 2.5), st(1.3, 0.6, 2.5));
        let all = with_foot(&[], &[drop.clone(), foot.clone()], "Cold", v2(1.0, 0.0), 0.5, 6.0);
        assert_eq!(all, vec![foot.clone()]);
        let j = join_riser(&all, "Cold", v2(1.0, 0.0), 0.5, (2.2, 6.0), 6.0);
        let Join::New { a, below, .. } = j else { panic!("{j:?}") };
        assert!((a.z - 2.5).abs() < 1e-9 && below.is_some());
        // a stack already there is the one to join; another system's foot never is
        let up = st(1.0, 2.5, 6.0);
        assert_eq!(with_foot(&[up.clone()], &[foot.clone()], "Cold", v2(1.0, 0.0), 0.5, 9.0), vec![up]);
        assert_eq!(with_foot(&[], &[foot], "Hot", v2(1.0, 0.0), 0.5, 6.0), vec![]);
    }

    #[test]
    fn a_riser_stands_on_the_one_below_instead_of_overlapping_it() {
        // the storey below ends 0.13 m above where this one starts
        let below = st(1.0, -0.4, 2.93);
        let j = join_riser(&[below], "Cold", v2(1.0, 0.0), 0.5, (2.8, 6.0), 6.0);
        let Join::New { a, b, below, above } = j else { panic!("{j:?}") };
        assert!((a.z - 2.93).abs() < 1e-9 && (b.z - 6.0).abs() < 1e-9);
        assert_eq!(below, Some(v3(1.0, 0.0, 2.93)));
        assert_eq!(above, None);
    }

    #[test]
    fn a_riser_through_the_layer_is_tapped_and_others_are_ignored() {
        let s = [st(1.2, -1.0, 20.0)];
        let j = join_riser(&s, "Cold", v2(1.0, 0.0), 0.5, (2.8, 6.0), 5.7);
        assert_eq!(j, Join::Through(v3(1.2, 0.0, -1.0), v3(1.2, 0.0, 20.0)));
        // another system, or out of reach: a new riser where asked
        for (sys, at) in [("Hot", v2(1.0, 0.0)), ("Cold", v2(2.0, 0.0))] {
            let j = join_riser(&s, sys, at, 0.5, (2.8, 6.0), 5.7);
            assert_eq!(
                j,
                Join::New { a: v3(at.x, 0.0, 2.8), b: v3(at.x, 0.0, 6.0), below: None, above: None }
            );
        }
    }

    #[test]
    fn a_riser_under_one_above_snaps_to_its_axis_and_stops_at_it() {
        let s = [st(1.1, 5.9, 9.0)];
        let j = join_riser(&s, "Cold", v2(1.0, 0.0), 0.5, (2.8, 6.0), 5.7);
        let Join::New { a, b, below, above } = j else { panic!("{j:?}") };
        assert_eq!((a, b), (v3(1.1, 0.0, 2.8), v3(1.1, 0.0, 5.9)));
        assert_eq!((below, above), (None, Some(v3(1.1, 0.0, 5.9))));
    }

    #[test]
    fn only_vertical_pieces_across_a_level_are_risers() {
        let lv = [0.0, 3.2];
        assert!(stack_of("C", v3(0.0, 0.0, -0.4), v3(0.0, 0.0, 2.9), &lv).is_some());
        // a drop to a fixture inside a storey, and a sloped piece
        assert!(stack_of("C", v3(0.0, 0.0, 2.9), v3(0.0, 0.0, 0.6), &lv).is_none());
        assert!(stack_of("C", v3(0.0, 0.0, -0.4), v3(0.5, 0.0, 2.9), &lv).is_none());
    }

    #[test]
    fn a_riser_reaches_a_stack_that_ends_short_of_it_within_the_limits() {
        let s = [st(1.0, -0.4, 2.3), st(1.0, 5.7, 8.0)];
        let span = |sys: &str, x: f64, lim| reach_span(&s, sys, v2(x, 0.0), 0.5, (2.6, 5.3), lim);
        let storey = (Some(0.0), Some(6.0));
        assert_eq!(span("Cold", 1.0, storey), (2.3, 5.7));
        assert_eq!(span("Cold", 1.0, (Some(2.5), Some(5.5))), (2.6, 5.3));
        assert_eq!(span("Cold", 1.0, (None, None)), (2.6, 5.3));
        assert_eq!(span("Hot", 1.0, storey), (2.6, 5.3));
        assert_eq!(span("Cold", 4.0, storey), (2.6, 5.3));
        assert_eq!(reach_span(&[], "Cold", v2(1.0, 0.0), 0.5, (2.6, 5.3), storey), (2.6, 5.3));
    }
}
