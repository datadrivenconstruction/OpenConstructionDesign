// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Compass sides by the project's true north.
//!
//! `site_info.north_deg` is the angle of true north counter-clockwise from the plan's +y: the
//! north arrow of the plan, the compass of the cube, IfcTrueNorth and the sun loads all read it
//! so. "Survey" axes are x east, y true north; plan axes are the drawing's x, y.

use ddc_geom::pm::Pm;
use crate::Model;

type V = (f64, f64);

fn angle(north_deg: f64) -> f64 {
    if north_deg.is_finite() { north_deg.to_radians() } else { 0.0 }
}

/// A plan direction in survey axes (true north is +y there).
pub fn survey_dir(north_deg: f64, plan: V) -> V {
    let (s, c) = angle(north_deg).sin_cos_p();
    (c * plan.0 + s * plan.1, -s * plan.0 + c * plan.1)
}

/// A survey direction in plan axes: the inverse of [`survey_dir`].
pub fn plan_dir(north_deg: f64, survey: V) -> V {
    let (s, c) = angle(north_deg).sin_cos_p();
    (c * survey.0 - s * survey.1, s * survey.0 + c * survey.1)
}

/// The side a survey direction looks to: north, south, east or west.
pub fn side_of(survey: V) -> &'static str {
    if survey.0.abs() > survey.1.abs() {
        if survey.0 > 0.0 { "east" } else { "west" }
    } else if survey.1 > 0.0 {
        "north"
    } else {
        "south"
    }
}

/// The survey direction of a compass word (any letter case, or n, s, e, w).
pub fn side_dir(word: &str) -> Option<V> {
    Some(match word.trim().to_lowercase().as_str() {
        "north" | "n" => (0.0, 1.0),
        "south" | "s" => (0.0, -1.0),
        "east" | "e" => (1.0, 0.0),
        "west" | "w" => (-1.0, 0.0),
        _ => return None,
    })
}

impl Model {
    /// The project's true-north angle, degrees counter-clockwise from plan +y (0 when unset).
    pub fn true_north_deg(&self) -> f64 {
        self.site().map_or(0.0, |s| s.north_deg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: V, b: V) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    /// The convention is the north arrow's: its tip points to plan (-sin a, cos a), the
    /// direction IfcTrueNorth is written with; that direction is survey north.
    #[test]
    fn plan_direction_of_true_north_is_the_arrows() {
        for a in [0.0f64, 37.0, 90.0, 180.0, -20.0] {
            let arrow = (-a.to_radians().sin_p(), a.to_radians().cos_p());
            assert!(near(survey_dir(a, arrow), (0.0, 1.0)), "{a}");
            assert!(near(plan_dir(a, (0.0, 1.0)), arrow), "{a}");
            assert!(near(plan_dir(a, survey_dir(a, (0.3, -0.7))), (0.3, -0.7)), "{a}");
        }
        assert_eq!(side_of(survey_dir(90.0, (1.0, 0.0))), "south");
        assert_eq!(side_of(survey_dir(0.0, (1.0, 0.0))), "east");
        assert_eq!(side_dir(" South "), Some((0.0, -1.0)));
        assert_eq!(side_dir("up"), None);
        assert!(near(survey_dir(f64::NAN, (0.0, 1.0)), (0.0, 1.0)));
    }
}
