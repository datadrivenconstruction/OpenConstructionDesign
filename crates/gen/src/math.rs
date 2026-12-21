// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The generator's transcendental functions: the portable ones of the kernel (`ddc_geom::pm`).

pub(crate) use ddc_geom::pm::Pm;

/// Lengths (m) and areas (m2) this close are one value to a choice between candidates.
const SAME: f64 = 1e-6;

/// Order of measured values for picking the longest, nearest or largest candidate.
///
/// Equal facets of a circle or a regular plan differ in the last bits; ordered by those bits, a
/// change of 1e-12 m picks another facet and builds another plan. Here such values are equal, so
/// the candidates' own order decides. Values are put on a grid, which keeps the order transitive.
pub(crate) trait Near {
    fn near_cmp(&self, o: &f64) -> std::cmp::Ordering;
}

impl Near for f64 {
    fn near_cmp(&self, o: &f64) -> std::cmp::Ordering {
        let grid = |x: f64| (x / SAME).round() + 0.0;
        grid(*self).total_cmp(&grid(*o))
    }
}

#[cfg(test)]
mod tests {
    use super::Near;
    use std::cmp::Ordering::{Equal, Greater, Less};

    #[test]
    fn values_a_rounding_apart_are_equal_and_real_differences_are_not() {
        assert_eq!(3.0f64.near_cmp(&(3.0 + 1e-12)), Equal);
        assert_eq!((-1e-12f64).near_cmp(&0.0), Equal);
        assert_eq!(3.0f64.near_cmp(&3.00001), Less);
        assert_eq!(f64::INFINITY.near_cmp(&3.0), Greater);
        let facets = [3.0, 3.0 + 4e-16 * 3.0, 3.0 - 1e-13, 2.0];
        let mut order: Vec<usize> = (0..4).collect();
        order.sort_by(|&a, &b| facets[b].near_cmp(&facets[a]));
        assert_eq!(order, [0, 1, 2, 3]);
    }
}
