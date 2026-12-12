// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Opening presets of `create_room` and the tests that fix its behaviour.

/// Preset: name, width, height, sill (metres).
pub type Preset = (&'static str, f64, f64, f64);

pub const DOOR_PRESETS: &[Preset] = &[
    ("single", 0.9, 2.1, 0.0),
    ("narrow", 0.8, 2.1, 0.0),
    ("entry", 1.0, 2.2, 0.0),
    ("double", 1.6, 2.1, 0.0),
    ("sliding", 1.8, 2.1, 0.0),
];

pub const WINDOW_PRESETS: &[Preset] = &[
    ("standard", 1.2, 1.4, 0.9),
    ("wide", 1.8, 1.4, 0.9),
    ("tall", 0.9, 2.1, 0.3),
    ("small", 0.6, 0.6, 1.5),
    ("ribbon", 2.4, 0.6, 1.5),
];

pub const SIDES: &[&str] = &["north", "south", "east", "west"];

#[cfg(test)]
mod tests {
    use crate::ai::room_cmd::*;

    #[test]
    fn library_types_fill_an_opening_and_an_unknown_one_lists_the_library() {
        let t = super::opening_type("window", " Double Casement").unwrap();
        assert_eq!((t.width, t.height, t.sill, t.prefix), (1.2, 1.4, 0.9, "W"));
        assert_eq!(super::opening_type("door", "interior").unwrap().width, 0.8);
        let e = super::opening_type("door", "french").unwrap_err();
        assert!(e.contains("no door type \"french\"") && e.contains("entrance, interior"), "{e}");
        assert_eq!(super::opening_types_json("door").as_array().unwrap().len(), super::DOOR_TYPES.len());
    }

    #[test]
    fn a_centred_door_keeps_off_the_corners() {
        assert!((clamp_centre(4.0, 0.9, None).unwrap() - 2.0).abs() < 1e-9);
        let c = clamp_centre(4.0, 0.9, Some(0.0)).unwrap();
        assert!((c - (CORNER_CLEARANCE + 0.45)).abs() < 1e-9, "{c}");
        let c = clamp_centre(4.0, 0.9, Some(9.0)).unwrap();
        assert!((c - (4.0 - CORNER_CLEARANCE - 0.45)).abs() < 1e-9, "{c}");
        assert!(clamp_centre(1.0, 0.9, None).is_err());
    }

    #[test]
    fn sides_and_inner_points_follow_either_winding() {
        let l = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (3.0, 3.0), (3.0, 6.0), (0.0, 6.0)];
        let mut cw = l.to_vec();
        cw.reverse();
        assert_eq!(edge_of_side(&l, "south"), Some(0));
        assert_eq!(edge_of_side(&l, "east"), Some(1));
        // two north edges of 3 m: the first wins
        assert_eq!(edge_of_side(&l, "north"), Some(2));
        assert_eq!(edge_of_side(&cw, "south"), Some(4));
        let q = inner_point(&l);
        assert!(q.0 > 0.0 && q.1 > 0.0 && !(q.0 > 3.0 && q.1 > 3.0), "{q:?}");
        assert!(check_polygon(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)]).is_err());
    }
}
