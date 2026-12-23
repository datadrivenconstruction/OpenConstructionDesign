// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The receipt of `create_geometry` names and counts everything its ops made.
use super::*;
use serde_json::json;

fn run() -> PureRun {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.model
        .add_member_type(
            "CHS 88.9x5",
            &ddc_geom::member::Shape::Pipe {
                d: 0.0889,
                t: 0.005,
            },
            "S355",
        )
        .unwrap();
    ed.model.add_level("L1", 0.0).unwrap();
    ed.reload().unwrap();
    PureRun::of_editor(&ed, "geo_receipt")
}

fn reply(o: &ddc_ai::ToolOutcome) -> J {
    assert!(!o.is_error, "{}", o.text);
    serde_json::from_str(o.text.lines().next().unwrap()).expect("a json receipt")
}

#[test]
fn a_gridshell_receipt_counts_nodes_and_members_and_lists_it() {
    let mut run = run();
    let m = |v: f64| json!({"v": v, "unit": "m"});
    let dome = json!({"action": "gridshell", "level": {"by": "name", "cat": "level", "name": "L1"},
        "host": {"shape": "dome", "center": {"x": 0.0, "y": 0.0, "z": 0.0, "unit": "m"},
                 "radius": m(12.0), "rise": m(5.0)},
        "kind": "diagrid", "count_u": 16, "count_v": 4, "member": "CHS 88.9x5"});
    let o = run.call("create_geometry", &json!({"title": "Dome", "level": json!({"by": "name", "cat": "level", "name": "L1"}), "ops": [dome]}));
    let r = reply(&o);
    // closed diagrid: 8 columns x 5 rows of nodes; 16 x 4 grid bars and a ring of 8 at both edges
    assert_eq!(r["changes"]["created"], 8 * 5 + 16 * 4 + 2 * 8, "{r}");
    assert_eq!(
        r["created"][0].as_str().unwrap().split(':').next(),
        Some("gridshell"),
        "{r}"
    );
}

#[test]
fn a_solid_is_counted_and_every_made_row_is_listed() {
    let mut run = run();
    let rod = json!({"action": "solid", "unit": "m", "name": "rod", "form": {
        "profile": {"shape": "circle", "r": "50 mm"},
        "frame": {"origin": "0,0,3", "x": [1, 0, 0], "z": [0, 0, 1]},
        "start": 0, "end": "4 m"}});
    let o = run.call("create_geometry", &json!({"title": "Rod", "level": json!({"by": "name", "cat": "level", "name": "L1"}), "ops": [rod]}));
    let r = reply(&o);
    assert_eq!(r["changes"]["created"], 1, "{r}");
    assert_eq!(
        r["created"][0].as_str().unwrap().split(':').next(),
        Some("solid"),
        "{r}"
    );
}
