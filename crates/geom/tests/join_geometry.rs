// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall joins checked by areas worked out by hand: partitions near the end of a wall.

use ddc_geom::layered::{join, join_with, layer_footprints, JoinError, Layer, Strip};
use ddc_geom::wall_edit::{EndPrefs, JoinKind};
use ddc_geom::profile::signed_area;
use ddc_geom::{v2, Tol, V2};

/// Finish / core / finish (priorities 5 / 1 / 5), centred on the axis.
fn layered(a: V2, b: V2, t: [f64; 3], height: f64) -> Strip {
    Strip {
        a,
        b,
        layers: [5, 1, 5].iter().zip(t).map(|(&p, t)| Layer::with_priority(t, p)).collect(),
        offset0: -t.iter().sum::<f64>() / 2.0,
        base: 0.0,
        height,
    }
}

fn core(a: V2, b: V2, t: f64) -> Strip {
    Strip {
        a,
        b,
        layers: vec![Layer::new(t)],
        offset0: -t / 2.0,
        base: 0.0,
        height: 3.0,
    }
}

const T: [f64; 3] = [0.02, 0.2, 0.02];

/// (plan area, volume) of all layer pieces and node fillers; a filler counts for its owner.
fn measure(walls: &[Strip]) -> (f64, f64) {
    let tol = Tol::default();
    let j = join(walls, tol).unwrap();
    let (mut area, mut volume) = (0.0, 0.0);
    for (i, w) in walls.iter().enumerate() {
        let fp = layer_footprints(w, &j.pieces[i], i, tol).unwrap_or_else(|e| panic!("wall {i}: {e:?}"));
        for p in fp.iter().flatten() {
            assert!(p.area() > 0.0);
            area += p.area();
            volume += p.area() * w.height;
        }
    }
    for (f, &(w, _)) in j.fillers.iter().zip(&j.filler_owners) {
        area += signed_area(f).abs();
        volume += signed_area(f).abs() * walls[w].height;
    }
    (area, volume)
}

#[test]
fn partition_flush_with_or_past_a_wall_end() {
    // Host 10 m of 0.24; the 0.2 partition runs 3.9 m from y = 0.10 through the near finish.
    for x in [0.1, 0.05, 9.9, 9.95] {
        let walls = [layered(v2(0., 0.), v2(10., 0.), T, 3.0), core(v2(x, 4.), v2(x, 0.), 0.2)];
        // the finish loses the part of the cut that lies on the host
        let cut = if x < 5.0 { x + 0.1 } else { 10.0 - x + 0.1 };
        let want = 10.0 * 0.24 - cut * 0.02 + 0.2 * 3.9;
        let got = measure(&walls).0;
        assert!((got - want).abs() < 1e-9, "x {x}: {got} vs {want}");
    }
}

#[test]
fn partition_flush_with_the_side_wall_of_a_corner() {
    // x = 4.78 puts the partition face on the inner face of the second wall (x = 4.88).
    for x in [4.6, 4.78] {
        let walls = [
            layered(v2(0., 0.), v2(5., 0.), T, 3.0),
            layered(v2(5., 0.), v2(5., 4.), T, 3.0),
            core(v2(x, 4.), v2(x, 0.), 0.2),
        ];
        let want = 0.24 * 9.0 - 0.2 * 0.02 + 0.2 * 3.9;
        let got = measure(&walls).0;
        assert!((got - want).abs() < 1e-9, "x {x}: {got} vs {want}");
    }
}

/// A stub from the axis of a 0.3 wall to its face, its far end not joining: nothing is left of
/// it, which stays an error and is not a silent zero.
#[test]
fn a_swallowed_stub_is_still_an_error() {
    let tol = Tol::default();
    let walls = [core(v2(0., 0.), v2(10., 0.), 0.3), core(v2(5., 0.), v2(5., 0.15), 0.2)];
    let free = EndPrefs {
        kind: JoinKind::Butt,
        allowed: false,
    };
    let j = join_with(&walls, &[[None, None], [None, Some(free)]], tol).unwrap();
    let got = layer_footprints(&walls[1], &j.pieces[1], 1, tol);
    assert!(matches!(got, Err(JoinError::Degenerate { .. })), "{got:?}");
}
