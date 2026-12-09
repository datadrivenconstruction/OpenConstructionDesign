// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A route that starts at a run stays in the system of that run.

use crate::e2e_ai_common;

use ddc_ai::fake::Script;
use ddc_app::editor::Editor;
use ddc_model::{CompSpec, DeviceSpec, SystemKind};
use e2e_ai_common::*;
use serde_json::json;

/// A supply duct of the system "North" under the slab over, and one diffuser beside it.
fn duct() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let m = &mut ed.model;
    m.add_level("Slab over", 3.6).unwrap();
    let mut place = CompSpec::at(l, 0, 5.0, 3.0);
    place.at.2 = 2.4;
    let spec = DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "300x300".into(),
        place,
        system: None,
        flow: None,
    };
    let c = m.mep_place(&spec).unwrap().comp;
    let north = m.add_mep_system("North", SystemKind::SupplyAir).unwrap();
    let round = ddc_geom::mep::Section::new(
        ddc_geom::mep::Domain::Duct,
        ddc_geom::mep::Shape::Round { d: 0.25 },
    );
    let pts = vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)];
    let run = m.add_mep_run(&ddc_model::RunSpec::new(north, l, round, pts)).unwrap();
    ed.reload().unwrap();
    (ed, run, c)
}

fn branch(ed: &Editor, run_id: i64, c: i64, system: Option<&str>) -> Script {
    let mut a = json!({"title": "Branch", "kind": "supply_air", "level": ed.level,
        "from": {"run": format!("mep:{run_id}")}, "to": [format!("comp:{c}/Air")]});
    if let Some(s) = system {
        a["system"] = json!(s);
    }
    tool("route_mep", a)
}

#[test]
fn another_system_is_refused_and_both_are_named() {
    let (mut ed, run_id, c) = duct();
    let call = branch(&ed, run_id, c, Some("South"));
    let (_s, provider) = run(&mut ed, vec![call]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(err && text.contains("North") && text.contains("South"), "{text}");
}

#[test]
fn without_a_name_the_route_joins_the_system_it_starts_at() {
    let (mut ed, run_id, c) = duct();
    let call = branch(&ed, run_id, c, None);
    let (mut s, provider) = run(&mut ed, vec![call]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(!err, "{text}");
    apply_and_check(&mut s, &mut ed);
    let all = ed.model.mep_systems().unwrap();
    assert_eq!(all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["North"]);
    assert!(ed.model.mep_runs(Some(all[0].id)).unwrap().len() > 1);
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> serde_json::Value {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// Two storeys with a stair in the ground floor room, 50 m east of the duct so no wall is in its way.
fn scene_with_stair() -> serde_json::Value {
    json!({
        "title": "House",
        "levels": [
            {"name": "Ground", "elevation": 0, "height": 3, "stair": [51.5, 0.4, 51.5, 4.0]},
            {"name": "First", "elevation": 3, "height": 3}
        ],
        "rooms": [
            {"level": "Ground", "name": "Living", "use": "living", "polygon": rect(50.0, 0.0, 56.0, 5.0),
             "doors": [{"edge": 0}], "windows": [{"edge": 3}]},
            {"level": "First", "name": "Bedroom", "use": "bedroom", "polygon": rect(50.0, 0.0, 56.0, 5.0),
             "doors": [{"edge": 1, "offset": 1.5}], "windows": [{"edge": 2}]}
        ],
        "slabs": [
            {"level": "Ground", "polygon": rect(50.0, 0.0, 56.0, 5.0)},
            {"level": "First", "polygon": rect(50.0, 0.0, 56.0, 5.0)}
        ]
    })
}

fn stairs(ed: &Editor) -> i64 {
    ed.model.sql().query_row("SELECT count(*) FROM stair", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_scene_with_a_stair_and_a_duct_branch_in_one_session_are_one_undo_step() {
    let (mut ed, run_id, c) = duct();
    let call = branch(&ed, run_id, c, None);
    let (mut s, provider) = run(&mut ed, vec![tool("author_scene", scene_with_stair()), call]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    // the journal row, the preview and the exact undo are checked for the whole session
    apply_and_check(&mut s, &mut ed);
    assert_eq!(stairs(&ed), 1, "the scene's stair is in");
    let system = ed.model.mep_systems().unwrap()[0].id;
    assert!(ed.model.mep_runs(Some(system)).unwrap().len() > 1, "the branch is in");
    ed.undo();
    assert_eq!(stairs(&ed), 0, "one undo takes the stair back");
    assert_eq!(ed.model.mep_runs(Some(system)).unwrap().len(), 1, "and the branch with it");
}
