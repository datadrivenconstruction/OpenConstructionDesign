// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `author_scene` tells the model about design faults of the built draft (a dark or narrow
//! bedroom) in its `lacks` notes, and stays quiet on a sound house.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use serde_json::{json, Value as J};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> J {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// A bungalow: living room, hall with the front door, bedroom from `bed_x1` back to the hall.
fn bungalow(bed_x1: f64, bed_windows: J) -> J {
    let two = json!([{"edge": 0, "offset": 1.0, "width": 1.5, "height": 1.4, "sill": 0.5},
                     {"edge": 0, "offset": 3.0, "width": 1.5, "height": 1.4, "sill": 0.5}]);
    json!({"title": "Bungalow", "levels": [{"name": "L0", "elevation": 0.0, "height": 3.0}],
        "rooms": [
            {"level": "L0", "name": "Living", "use": "living", "polygon": rect(0.0, 0.0, 4.0, 6.0),
             "doors": [{"edge": 1, "offset": 3.0, "height": 2.1}], "windows": two},
            {"level": "L0", "name": "Hall", "use": "corridor", "polygon": rect(4.0, 0.0, 6.0, 6.0),
             "doors": [{"edge": 0, "offset": 1.0, "height": 2.1}]},
            {"level": "L0", "name": "Bedroom", "use": "bedroom", "polygon": rect(6.0, 0.0, bed_x1, 6.0),
             "doors": [{"edge": 3, "offset": 3.0, "height": 2.1}], "windows": bed_windows}],
        "slabs": [{"level": "L0", "polygon": rect(0.0, 0.0, bed_x1, 6.0)}]})
}

fn lacks_of(scene: J) -> Vec<String> {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, provider) = run(&mut ed, vec![tool("author_scene", scene)]);
    let (text, err) = tool_results(&provider)[0].clone();
    assert!(!err, "{text}");
    let reply: J = serde_json::from_str(&text).unwrap_or(J::Null);
    reply["lacks"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

#[test]
fn author_scene_names_a_dark_narrow_bedroom() {
    let small = json!([{"edge": 0, "width": 0.6, "height": 0.6, "sill": 0.9}]);
    let lacks = lacks_of(bungalow(8.0, small));
    let design: Vec<&String> = lacks.iter().filter(|l| l.starts_with("design")).collect();
    assert!(design.iter().any(|l| l.contains(".day")), "daylight of the bedroom: {lacks:#?}");
    assert!(design.iter().any(|l| l.contains(".bed.w")), "bedroom 2 m wide: {lacks:#?}");
}

#[test]
fn author_scene_has_no_design_notes_on_a_sound_bungalow() {
    let two = json!([{"edge": 0, "offset": 1.0, "width": 1.5, "height": 1.4, "sill": 0.5},
                     {"edge": 0, "offset": 3.0, "width": 1.5, "height": 1.4, "sill": 0.5}]);
    let lacks = lacks_of(bungalow(10.0, two));
    assert!(!lacks.iter().any(|l| l.starts_with("design")), "{lacks:#?}");
}

#[test]
fn author_scene_names_a_room_too_large_for_a_house() {
    let two = json!([{"edge": 0, "offset": 1.0, "width": 1.5, "height": 1.4, "sill": 0.5},
                     {"edge": 0, "offset": 3.0, "width": 1.5, "height": 1.4, "sill": 0.5}]);
    let lacks = lacks_of(bungalow(30.0, two));
    let big: Vec<&String> = lacks.iter().filter(|l| l.starts_with("design [house.room.area_max")).collect();
    assert_eq!(big.len(), 1, "a 144 m2 bedroom: {lacks:#?}");
    assert!(big[0].contains("(Bedroom)"), "{}", big[0]);
}
