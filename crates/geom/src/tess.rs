// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One rule for faceting every curved primitive: the chord stays within a sag tolerance and a
//! facet never turns the surface by more than a size-relative angle, so curved bodies read round
//! once smooth normals ([`CREASE_DEG`]) blend the facets; the count per turn is capped.

use std::f64::consts::{PI, TAU};

/// Largest turn of one facet on ordinary and large radii (7.5 degrees).
pub const MAX_STEP: f64 = PI / 24.0;
/// Largest turn on small radii (pipes, rods): 11.25 degrees.
pub const MID_STEP: f64 = PI / 16.0;
/// Largest turn on tiny radii (bolts, rebar, thin conduits): 15 degrees.
pub const SMALL_STEP: f64 = PI / 12.0;
/// Facets per full turn at most.
pub const MAX_TURN_SEGS: usize = 192;
/// Faces meeting at less than this angle are shaded as one smooth surface; it stays well above
/// every facet step, so a round body is never shaded faceted.
pub const CREASE_DEG: f64 = 30.0;

/// Cosine of [`CREASE_DEG`].
pub fn crease_cos() -> f64 {
    CREASE_DEG.to_radians().cos()
}

/// Largest facet turn for radius `r`, m.
pub fn max_step(r: f64) -> f64 {
    if r >= 0.25 {
        MAX_STEP
    } else if r >= 0.025 {
        MID_STEP
    } else {
        SMALL_STEP
    }
}

/// Facet turn on radius `r` with chord sag at most `sag` and turn at most [`max_step`].
pub fn arc_step(r: f64, sag: f64) -> f64 {
    arc_step_capped(r, sag, max_step(r))
}

/// As [`arc_step`] with the largest turn `cap` (a coarse level of detail passes [`SMALL_STEP`]).
pub fn arc_step_capped(r: f64, sag: f64, cap: f64) -> f64 {
    if r.is_nan() || r <= sag || !sag.is_finite() || sag <= 0.0 {
        return cap;
    }
    (2.0 * (1.0 - sag / r).acos()).min(cap)
}

/// Facets for an arc of radius `r` turning by `sweep`, under [`arc_step`], at most
/// [`MAX_TURN_SEGS`] per full turn.
pub fn arc_segments(r: f64, sweep: f64, sag: f64) -> usize {
    let sweep = sweep.abs();
    if !sweep.is_finite() || sweep == 0.0 {
        return 1;
    }
    let cap = ((MAX_TURN_SEGS as f64 * sweep / TAU).ceil() as usize).max(1);
    ((sweep / arc_step(r, sag)).ceil().max(1.0) as usize).min(cap)
}

/// Facets per full turn, a multiple of 4 (quarter turns stay exact), at least `floor`.
pub fn turn_segments(r: f64, sag: f64, floor: usize) -> usize {
    turn_segments_capped(r, sag, floor, max_step(r))
}

/// As [`turn_segments`] with the largest facet turn `cap`.
pub fn turn_segments_capped(r: f64, sag: f64, floor: usize, cap: f64) -> usize {
    let n = ((TAU / arc_step_capped(r, sag, cap)).ceil() as usize).max(floor).max(8);
    (n.div_ceil(4) * 4).min(MAX_TURN_SEGS.max(floor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_facet_stays_within_sag_and_angle() {
        for r in [0.004, 0.02, 0.05, 0.15, 0.3, 1.0, 5.0, 20.0] {
            for sag in [5e-4, 2e-3] {
                let n = turn_segments(r, sag, 0);
                let step = TAU / n as f64;
                assert!(step <= max_step(r) + 1e-12, "r {r}: {n}");
                assert!(step < crease_cos().acos(), "smooth shading blends the facets");
                if n < MAX_TURN_SEGS {
                    assert!(r * (1.0 - (step / 2.0).cos()) <= sag + 1e-12, "r {r} sag {sag}: {n}");
                }
                assert!(n % 4 == 0 && n <= MAX_TURN_SEGS);
            }
        }
    }

    #[test]
    fn a_large_tank_is_fine_and_a_bolt_is_cheap() {
        // 5 m radius at 2 mm sag: the old 32 facets left 24 mm
        let n = turn_segments(5.0, 2e-3, 32);
        assert!(n >= 100, "{n}");
        assert_eq!(turn_segments(0.006, 2e-3, 0), 24);
        assert_eq!(arc_segments(1.0, 0.0, 1e-3), 1);
    }
}
