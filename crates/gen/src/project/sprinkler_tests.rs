// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Unit tests of the sprinkler coverage measure.

use super::rules::rule;

use super::sprinkler::*;

/// An L-shaped room: the head grid of its box, the heads that stand in it cover it, and
/// taking one away leaves a measured gap.
#[test]
fn coverage_is_measured_not_assumed() {
    let l: Vec<P2> = vec![(0.0, 0.0), (9.0, 0.0), (9.0, 3.0), (3.0, 3.0), (3.0, 9.0), (0.0, 9.0)];
    let (xs, ys) = grid(&bbox(&l));
    let heads: Vec<P2> =
        xs.iter().flat_map(|x| ys.iter().map(move |y| (*x, *y))).filter(|q| placeable(&l, *q)).collect();
    let reach = (rule("fire.head_area") / 2.0).sqrt() + 1e-6;
    let step = rule("fire.head_spacing") / SAMPLES as f64;
    let (full, gap) = coverage(&l, &heads, reach, step);
    assert!(full > 0.95, "{full}");
    assert!(heads.len() > 2 && (full < 1.0 || gap.is_none()));
    let fewer: Vec<P2> = heads.iter().skip(1).copied().collect();
    let (less, hole) = coverage(&l, &fewer, reach, step);
    assert!(less < full && hole.is_some(), "{less} vs {full}");
}

/// A plate turned off the axes, chamfered or not, is laid in its own axes; an upright plate, a
/// slanted shape and a plate of mostly oblique edges are laid square to the world.
#[test]
fn a_plate_turn_is_read_from_its_edges() {
    let r = |a: f64, p: P2| spun(p, a);
    let a = 0.4;
    let box_: Vec<P2> = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)].iter().map(|p| r(a, *p)).collect();
    assert!((plate_turn(&box_) - a).abs() < 1e-9);
    assert_eq!(plate_turn(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]), 0.0);
    // the doubled twist of a chamfered plate: 1.5 m corners off a 40 x 30 m plate stay square
    let chamfered: Vec<P2> = [(1.5, 0.0), (38.5, 0.0), (40.0, 1.5), (40.0, 28.5), (38.5, 30.0), (1.5, 30.0), (0.0, 28.5), (0.0, 1.5)]
        .iter()
        .map(|p| r(-0.6, *p))
        .collect();
    assert!((plate_turn(&chamfered) + 0.6).abs() < 1e-9);
    // an octagon is mostly oblique: no turn
    let oct: Vec<P2> = (0..8).map(|i| spun((20.0, 0.0), 0.3 + i as f64 * std::f64::consts::FRAC_PI_4)).collect();
    assert_eq!(plate_turn(&oct), 0.0);
    assert_eq!(plate_turn(&[]), 0.0);
}
