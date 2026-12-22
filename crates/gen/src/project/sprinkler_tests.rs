// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Unit tests of the sprinkler coverage measure.

use super::fire_check::{coverage_sq, Hazard};
use super::rules::rule;
use super::{build_project, parse_spec, GProject, RoomKind};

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

/// A square room of side `s` that loses the corner beyond `n` on both axes.
fn notched(s: f64, n: f64) -> Vec<P2> {
    vec![(0.0, 0.0), (s, 0.0), (s, n), (n, n), (n, s), (0.0, s)]
}

fn office() -> GProject {
    let brief = serde_json::json!({"typology": "office", "floors": 3, "sprinklers": false});
    build_project(&parse_spec(&brief).unwrap()).unwrap()
}

/// Denser lines close the spot a notch opens, but never stand closer than the least pitch.
#[test]
fn a_denser_grid_keeps_the_least_pitch() {
    let hz = Hazard::class(0);
    let room = notched(8.0, 5.5);
    let (_, _, plain) = head_grid(&room, &hz, &[], 0);
    assert!(coverage_sq(&room, &plain, &hz).1.is_some());
    let (xs, ys, heads) = head_grid(&room, &hz, &[], DENSER);
    assert!(coverage_sq(&room, &heads, &hz).1.is_none(), "{heads:?}");
    assert!(xs.windows(2).chain(ys.windows(2)).all(|w| w[1] - w[0] >= HEAD_PITCH_MIN - 1e-9), "{xs:?} {ys:?}");
    // one more line an axis would stand 1.93 m apart here: the plain grid stays, its spot open
    let small = notched(5.8, 4.2);
    let (_, _, plain) = head_grid(&small, &hz, &[], 0);
    assert!(coverage_sq(&small, &plain, &hz).1.is_some());
    assert_eq!(head_grid(&small, &hz, &[], DENSER).2, plain);
}

/// More heads need a reason: a clear gain or no spot left open.
#[test]
fn a_denser_grid_needs_a_real_gain() {
    assert!(gains(None, 0.1, false));
    assert!(!gains(Some(0.990), 0.994, false));
    assert!(gains(Some(0.990), 0.996, false));
    assert!(gains(Some(0.999), 1.0, true));
}

/// A storey whose fixtures cannot hold the denser grids gets the plain ones, not a dry floor.
#[test]
fn a_full_storey_falls_back_to_the_plain_grids() {
    let mut p = office();
    let st = &mut p.storeys[0];
    st.layout.columns.clear();
    st.layout.rooms[0].polygon = notched(8.0, 5.5);
    st.rooms[0].kind = RoomKind::Office;
    let count = |left: usize| storey_cells(st, left).iter().map(|c| c.heads.len()).sum::<usize>();
    let (dense, plain) = (count(usize::MAX), count(0));
    assert!(plain > 0 && dense > plain, "{dense} {plain}");
    assert_eq!((count(dense), count(dense - 1)), (dense, plain));
}

/// A riser row longer than the building keeps the risers that find a clear place.
#[test]
fn a_riser_row_too_long_keeps_what_fits() {
    let p = office();
    let b = bbox(&p.storeys[0].layout.slab);
    let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let xs: Vec<f64> = (0..60).map(|i| mid.0 + rule("fire.head_spacing") * f64::from(i)).collect();
    let row = riser_row(&p, mid, &xs).expect("one riser fits");
    assert!(!row.is_empty() && row.len() < xs.len(), "{}", row.len());
    let gap = rule("fire.riser_clear");
    for s in &p.storeys {
        let slab = &s.layout.slab;
        assert!(row.iter().all(|r| inside(slab, *r) && edge_dist(slab, *r) >= gap - 1e-9), "{row:?}");
    }
}
