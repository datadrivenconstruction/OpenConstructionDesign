// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall-hosted fixture finds its wall, or says which wall to give.

use super::*;
use crate::editor::Editor;
use ddc_model::{LayerSpec, WallSpec};
use serde_json::json;

/// Two 0.2 m walls meeting at the origin: one along +x, one along +y.
fn corner() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let m = &mut ed.model;
    let wt = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let mut add = |a, b| {
        m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
    };
    let x = add((0.0, 0.0), (6.0, 0.0));
    let y = add((0.0, 0.0), (0.0, 6.0));
    (ed, x, y)
}

fn spec(ed: &Editor, x: f64, y: f64) -> CompSpec {
    CompSpec::at(ed.level, 0, x, y)
}

#[test]
fn a_wall_hosted_fixture_stands_on_the_nearest_wall_face_on_its_side() {
    let (ed, wx, _) = corner();
    let mut s = spec(&ed, 3.0, 0.4);
    settle(&ed.model, "WC", Hosting::Wall, &J::Null, &mut s, 0.0).unwrap();
    assert_eq!(s.host, CompHost::Wall(wx));
    assert!((s.at.0 - 3.0).abs() < 1e-9 && (s.at.1 - 0.1).abs() < 1e-9 && s.at.2 == 0.0, "{:?}", s.at);
    assert_eq!(s.rotation, 0.0);
    // the other side of the same wall: the right face, turned to face away
    let mut s = spec(&ed, 3.0, -0.3);
    settle(&ed.model, "WC", Hosting::Wall, &json!("auto"), &mut s, 1.1).unwrap();
    assert!((s.at.1 + 0.1).abs() < 1e-9 && (s.at.2 - 1.1).abs() < 1e-9, "{:?}", s.at);
    assert!((s.rotation - std::f64::consts::PI).abs() < 1e-9);
}

#[test]
fn equally_near_walls_or_none_near_are_named_and_a_given_host_wins() {
    let (ed, wx, wy) = corner();
    let mut s = spec(&ed, 0.5, 0.5);
    let e = settle(&ed.model, "Washbasin", Hosting::Wall, &J::Null, &mut s, 0.0).unwrap_err();
    assert!(e.contains(&format!("wall:{wx}")) && e.contains(&format!("wall:{wy}")) && e.contains("give host"), "{e}");
    let mut s = spec(&ed, 4.0, 4.0);
    let e = settle(&ed.model, "Radiator", Hosting::Wall, &J::Null, &mut s, 0.0).unwrap_err();
    assert!(e.contains("no wall") && e.contains("host wall:ID"), "{e}");
    let mut s = spec(&ed, 0.5, 0.5);
    settle(&ed.model, "Washbasin", Hosting::Wall, &json!(format!("wall:{wy}")), &mut s, 0.0).unwrap();
    assert_eq!(s.host, CompHost::Wall(wy));
    let e = settle(&ed.model, "Washbasin", Hosting::Wall, &json!("wall:999"), &mut spec(&ed, 0.5, 0.5), 0.0).unwrap_err();
    assert!(e.contains("wall:999"), "{e}");
    let e = settle(&ed.model, "Sink", Hosting::Floor, &json!(format!("wall:{wx}")), &mut spec(&ed, 1.0, 1.0), 0.0).unwrap_err();
    assert!(e.contains("floor-hosted"), "{e}");
    let mut s = spec(&ed, 1.0, 1.0);
    settle(&ed.model, "Sink", Hosting::Floor, &J::Null, &mut s, 0.0).unwrap();
    assert_eq!(s.host, CompHost::None);
}

#[test]
fn a_wc_placed_by_the_tool_is_hosted_on_its_wall() {
    let (ed, wx, _) = corner();
    let mut r = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fixture_host");
    let o = r.call(
        "place_fixtures",
        &json!({"title": "t", "items": [{"family": "WC", "type": "Wall-hung 540", "at": [2.0, 0.3]}, {"family": "Socket Outlet", "type": "Single", "at": [4.0, 0.1], "host": format!("wall:{wx}")}]}),
    );
    assert!(!o.is_error, "{}", o.text);
    let m = &r.core_mut().ed.model;
    let hosts: Vec<CompHost> = m.components(None).unwrap().into_iter().map(|c| m.component(c).unwrap().host).collect();
    assert_eq!(hosts, vec![CompHost::Wall(wx), CompHost::Wall(wx)]);
}
