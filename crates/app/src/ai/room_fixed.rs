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

/// A door or window type of the library: `create_elements` items name it as `type`.
#[derive(Debug)]
pub struct OpeningType {
    pub name: &'static str,
    pub width: f64,
    pub height: f64,
    pub sill: f64,
    pub material: &'static str,
    /// Prefix of the marks its instances get on the drawings (`D1`, `W1`).
    pub prefix: &'static str,
}

const fn ot(
    name: &'static str,
    width: f64,
    height: f64,
    sill: f64,
    material: &'static str,
    prefix: &'static str,
) -> OpeningType {
    OpeningType {
        name,
        width,
        height,
        sill,
        material,
        prefix,
    }
}

/// Residential doors.
pub const DOOR_TYPES: &[OpeningType] = &[
    ot("entrance", 1.0, 2.1, 0.0, "steel, insulated", "D"),
    ot("interior", 0.8, 2.0, 0.0, "wood", "D"),
    ot("bathroom", 0.7, 2.0, 0.0, "wood, moisture resistant", "D"),
    ot("double interior", 1.2, 2.0, 0.0, "wood, glazed", "D"),
    ot("balcony", 0.8, 2.2, 0.0, "PVC, glazed", "D"),
    ot("sliding patio", 1.8, 2.2, 0.0, "aluminium, glazed", "D"),
];

/// Windows.
pub const WINDOW_TYPES: &[OpeningType] = &[
    ot("single casement", 0.6, 1.4, 0.9, "PVC, double glazed", "W"),
    ot("double casement", 1.2, 1.4, 0.9, "PVC, double glazed", "W"),
    ot("triple casement", 1.8, 1.4, 0.9, "PVC, double glazed", "W"),
    ot("bathroom", 0.6, 0.6, 1.5, "PVC, frosted", "W"),
    ot("french", 0.9, 2.1, 0.3, "wood, double glazed", "W"),
    ot("panoramic", 2.4, 2.4, 0.1, "aluminium, triple glazed", "W"),
];

/// The library type `name` (any letter case) of doors or windows.
pub fn opening_type(kind: &str, name: &str) -> Result<&'static OpeningType, String> {
    let all = if kind == "door" {
        DOOR_TYPES
    } else {
        WINDOW_TYPES
    };
    let want = name.trim().to_lowercase();
    all.iter().find(|t| t.name == want).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|t| t.name).collect();
        format!(
            "no {kind} type {:?}; the library has: {}",
            name.trim(),
            names.join(", ")
        )
    })
}

/// The library as `describe_category` lists it.
pub fn opening_types_json(kind: &str) -> serde_json::Value {
    let all = if kind == "door" {
        DOOR_TYPES
    } else {
        WINDOW_TYPES
    };
    all.iter()
        .map(|t| serde_json::json!({"name": t.name, "width": t.width, "height": t.height, "sill": t.sill, "material": t.material, "mark": format!("{}1, {}2, ...", t.prefix, t.prefix)}))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::ai::room_cmd::*;

    #[test]
    fn library_types_fill_an_opening_and_an_unknown_one_lists_the_library() {
        let t = super::opening_type("window", " Double Casement").unwrap();
        assert_eq!((t.width, t.height, t.sill, t.prefix), (1.2, 1.4, 0.9, "W"));
        assert_eq!(super::opening_type("door", "interior").unwrap().width, 0.8);
        let e = super::opening_type("door", "french").unwrap_err();
        assert!(
            e.contains("no door type \"french\"") && e.contains("entrance, interior"),
            "{e}"
        );
        assert_eq!(
            super::opening_types_json("door").as_array().unwrap().len(),
            super::DOOR_TYPES.len()
        );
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
        let l = [
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, 3.0),
            (3.0, 3.0),
            (3.0, 6.0),
            (0.0, 6.0),
        ];
        let mut cw = l.to_vec();
        cw.reverse();
        assert_eq!(edge_of_side(&l, "south", 0.0), Some(0));
        assert_eq!(edge_of_side(&l, "east", 0.0), Some(1));
        // two north edges of 3 m: the first wins
        assert_eq!(edge_of_side(&l, "north", 0.0), Some(2));
        assert_eq!(edge_of_side(&cw, "south", 0.0), Some(4));
        let q = inner_point(&l);
        assert!(q.0 > 0.0 && q.1 > 0.0 && !(q.0 > 3.0 && q.1 > 3.0), "{q:?}");
        assert!(check_polygon(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)]).is_err());
    }

    /// North counter-clockwise from plan +y, as the north arrow draws it: at 90 degrees true
    /// north is plan -x, so true south is the plan's +x edge.
    #[test]
    fn sides_follow_the_true_north_of_the_site() {
        let r = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
        let sides = |north| ["south", "east", "north", "west"].map(|w| edge_of_side(&r, w, north));
        assert_eq!(sides(0.0), [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(sides(360.0), sides(0.0));
        assert_eq!(sides(90.0), [Some(1), Some(2), Some(3), Some(0)]);
        assert_eq!(sides(180.0), [Some(2), Some(3), Some(0), Some(1)]);
        // 37 degrees: every edge is still the one nearest its side
        assert_eq!(sides(37.0), sides(0.0));
    }
}
