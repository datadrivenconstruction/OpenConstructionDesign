// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `render_3d` on one component: the part alone, as the facts a model without vision reads and,
//! with vision and a graphics device, one contact sheet. Planned (`comp:n1`) and applied
//! (`comp:<id>`), free-standing and on a wall.
mod e2e_ai_common;
mod e2e_common;

use ddc_ai::fake::ScriptedProvider;
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::{CompHost, CompSpec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

const SHELVING: &str = "family Shelving
category furniture
param Width length type 1200mm
param Depth length type 400mm
param Height length type 1800mm
param Board length type 25mm
param Wood material type \"Oak\"
type \"1200\" Width=1200mm
extrude SideL rect(0, 0, Board, Depth) z(0, Height) mat(Wood)
extrude SideR rect(Width - Board, 0, Width, Depth) z(0, Height) mat(Wood)
extrude Bottom rect(Board, 0, Width - Board, Depth) z(0, Board) mat(Wood)
extrude Top rect(Board, 0, Width - Board, Depth) z(Height - Board, Height) mat(Wood)
extrude Floater rect(Board, 0, Width - Board, Depth) z(Height + 500mm, Height + 550mm) mat(Wood)
";

fn session(
    ed: &mut Editor,
    tools: Vec<ddc_ai::fake::Script>,
    vision: bool,
) -> (UiSession, std::sync::Arc<ScriptedProvider>) {
    let provider = ScriptedProvider::new(script(tools));
    let mut c = cfg(provider.clone());
    c.profile.images = vision;
    let mut s = start(ed, c);
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    s.wait_idle(ed, WAIT);
    (s, provider)
}

fn look(ed: &mut Editor, target: &str, vision: bool) -> J {
    let args = json!({"target": {"refs": [target]}});
    let (_s, p) = session(ed, vec![tool("render_3d", args)], vision);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    parsed(&r[0].0)
}

fn names(r: &J) -> Vec<String> {
    r["part"]["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

fn library(ed: &mut Editor, family: &str, ty: &str, wall: bool) -> i64 {
    let m = &mut ed.model;
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = CompSpec::at(ed.level, ct, 2.0, 1.0);
    if wall {
        let w: i64 = m.sql().query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0)).unwrap();
        s.host = CompHost::Wall(w);
        s.at = (2.0, 0.1, 0.8);
    }
    m.add_component(&s).unwrap()
}

#[test]
fn an_applied_free_standing_part_reads_as_facts_without_vision() {
    let mut ed = walls();
    let id = library(&mut ed, "WC", "Floor 650", false);
    let r = look(&mut ed, &format!("comp:{id}"), false);
    assert_eq!(r["part"]["ref"], json!(format!("comp:{id}")));
    assert_eq!(r["part"]["host"], json!([]));
    assert_eq!(r["part"]["host_shown"], json!(false));
    assert!(r["picture"].as_str().unwrap().contains("does not read images"), "{r}");
    assert!(r["part"]["parts_count"].as_u64().unwrap() >= 2, "{r}");
    let size = r["part"]["world_box_mm"]["size"].as_array().unwrap();
    assert!(size.iter().all(|v| v.as_f64().unwrap() > 50.0), "{size:?}");
}

#[test]
fn an_applied_part_on_a_wall_names_its_host_and_leaves_it_out() {
    let mut ed = walls();
    let id = library(&mut ed, "Washbasin", "500", true);
    let r = look(&mut ed, &format!("comp:{id}"), false);
    let host = r["part"]["host"].as_array().unwrap();
    assert_eq!(host.len(), 1, "{r}");
    assert!(host[0].as_str().unwrap().starts_with("wall:"), "{r}");
    assert_eq!(r["part"]["host_shown"], json!(false));
}

#[test]
fn with_vision_the_picture_comes_or_the_reason_it_did_not() {
    let mut ed = walls();
    let id = library(&mut ed, "WC", "Floor 650", false);
    let r = look(&mut ed, &format!("comp:{id}"), true);
    // a build or machine without a graphics device says so and still gives the facts
    assert!(r["sheet"].is_string() || r["picture"].is_string(), "{r}");
    assert!(r["part"]["parts"].is_array(), "{r}");
}

#[test]
fn a_planned_part_is_looked_at_before_apply() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let place = json!({"title": "Shelving", "why": "asked for", "def": SHELVING, "place": {"at": [4.0, 2.0]}});
    let (_s, p) = session(
        &mut ed,
        vec![tool("load_family", place), tool("render_3d", json!({"target": {"refs": ["comp:n1"]}}))],
        false,
    );
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(!r[1].1, "{}", r[1].0);
    let r = parsed(&r[1].0);
    assert_eq!(r["part"]["family"], json!("Shelving"), "{r}");
    assert_eq!(live_hash(&ed.model), before, "a look writes nothing to the live model");
    let n = names(&r);
    for want in ["SideL", "SideR", "Bottom", "Top", "Floater"] {
        assert!(n.contains(&want.to_string()), "{n:?}");
    }
    // 1200 x 400 wide and deep, 1800 + 550 high with the part that hangs above
    let size = &r["part"]["world_box_mm"]["size"];
    assert_eq!(size, &json!([1200.0, 400.0, 2350.0]), "{r}");
    let floating = r["part"]["floating"].as_array().unwrap();
    assert_eq!(floating, &vec![json!("Floater")], "{r}");
}

#[test]
fn a_planned_part_on_a_wall_host_is_looked_at_too() {
    let mut ed = walls();
    let f = ed.model.load_library_family("Washbasin").unwrap();
    let ty = ed.model.comp_types(f).unwrap()[0].0;
    let wall: i64 = ed.model.sql().query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0)).unwrap();
    let put = json!({"title": "Basin", "cat": "comp",
        "items": [{"type": format!("comp_type:{ty}"), "host": format!("wall:{wall}"), "at": [2.0, 0.1, 0.8]}]});
    let (_s, p) = session(
        &mut ed,
        vec![tool("create_elements", put), tool("render_3d", json!({"target": {"refs": ["comp:n1"]}}))],
        false,
    );
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(!r[1].1, "{}", r[1].0);
    let r = parsed(&r[1].0);
    assert_eq!(r["part"]["host"], json!([format!("wall:{wall}")]), "{r}");
    assert!(r["part"]["parts_count"].as_u64().unwrap() >= 1, "{r}");
}

#[test]
fn an_unknown_plan_slot_is_refused_and_a_camera_keeps_the_single_view() {
    let mut ed = walls();
    let (_s, p) = session(&mut ed, vec![tool("render_3d", json!({"target": {"refs": ["comp:n9"]}}))], false);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("no new element n9"), "{}", r[0].0);
    let id = library(&mut ed, "WC", "Floor 650", false);
    let args = json!({"target": {"refs": [format!("comp:{id}")]}, "camera": {"preset": "front"}});
    let (_s, p) = session(&mut ed, vec![tool("render_3d", args)], false);
    let r = parsed(&tool_results(&p)[0].0);
    assert!(r["part"].is_null(), "an explicit camera is the plain single view: {r}");
}

#[test]
fn the_sheet_shows_the_part_alone_whatever_stands_around_it() {
    let mut ed = walls();
    let id = library(&mut ed, "Washbasin", "500", true);
    let units = ed.tool.units;
    let one = match ddc_app::ai::render_off::part_sheet(&ed, units, id, 400) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("skipped: no graphics device: {e}");
            return;
        }
    };
    let facts = ddc_app::ai::verify_view::metrics(&one.bytes).unwrap();
    assert_eq!(facts["blank"], json!(false), "{facts}");
    assert_eq!((one.width, one.height), (400, 300), "2 x 2 tiles of 200 x 150");
    let level = ed.level;
    add_wall(&mut ed, level, (1.0, -0.6), (3.5, -0.6));
    add_wall(&mut ed, level, (1.5, 0.6), (1.5, 2.0));
    let two = ddc_app::ai::render_off::part_sheet(&ed, units, id, 400).unwrap();
    assert_eq!(one.bytes, two.bytes, "the host and neighbouring walls are not in the picture");
}
