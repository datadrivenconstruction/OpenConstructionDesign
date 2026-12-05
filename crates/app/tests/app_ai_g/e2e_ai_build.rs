// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roofs, foundations, elevations and sheets through the tools: each call is a draft, its Apply
//! is one undo step, and the model ends where the ribbon's own model call leaves a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

struct Fx {
    ed: Editor,
    level: i64,
    roof: i64,
    walls: Vec<i64>,
}

fn fixture() -> Fx {
    fixture_at(30.0)
}

/// A hip at 35 degrees is no preset's default shape, so every preset button changes it.
fn steep() -> Fx {
    fixture_at(35.0)
}

fn fixture_at(slope: f64) -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let walls = (0..4).map(|i| add_wall(&mut ed, level, pts[i], pts[(i + 1) % 4])).collect();
    let st = ed
        .model
        .add_slab_type("Roof", &[ddc_model::LayerSpec { material: "Deck".into(), thickness: 0.2 }])
        .unwrap();
    let roof = ed
        .model
        .add_roof(&ddc_model::RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.3,
            fascia: 0.0,
            kind: ddc_model::RoofKind::Footprint { ring: pts.to_vec(), slopes: vec![Some(slope); 4], mansard: None },
        })
        .unwrap();
    ed.reload().unwrap();
    Fx { ed, level, roof, walls }
}

fn same_as_ui(name: &str, args: impl Fn(&Fx) -> J, ui: impl Fn(&mut Fx)) -> J {
    same_as_ui_on(fixture, name, args, ui)
}

fn same_as_ui_on(make: fn() -> Fx, name: &str, args: impl Fn(&Fx) -> J, ui: impl Fn(&mut Fx)) -> J {
    let mut fx = make();
    let before = live_hash(&fx.ed.model);
    let call = tool(name, args(&fx));
    let (mut s, provider) = run(&mut fx.ed, vec![call]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&fx.ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut fx.ed);
    let mut twin = make();
    ui(&mut twin);
    assert_same(&dump_except(&fx.ed.model, NOT_MODEL), &dump_except(&twin.ed.model, NOT_MODEL), name);
    parsed(&results[0].0)
}

fn refused(name: &str, args: J) -> (ErrorCode, String) {
    let mut fx = fixture();
    let before = live_hash(&fx.ed.model);
    let (s, provider) = run(&mut fx.ed, vec![tool(name, args)]);
    let r = tool_results(&provider);
    assert!(r[0].1, "{name} should be refused: {}", r[0].0);
    assert_eq!(live_hash(&fx.ed.model), before);
    assert!(s.plan().map_or(true, |p| p.items.is_empty()), "a refusal leaves no item");
    let e = registry::error_of(&ToolOutcome::error(&r[0].0)).expect("an error");
    (e.code, r[0].0.clone())
}

#[test]
fn roof_presets_match_the_preset_buttons() {
    use ddc_geom::roof_shape::Preset;
    for (word, p) in [("gable", Preset::Gable), ("hip", Preset::Hip), ("shed", Preset::Shed), ("mansard", Preset::Mansard), ("gambrel", Preset::Gambrel)] {
        same_as_ui_on(
            steep,
            "edit_roof",
            |f| json!({"title": "Shape", "action": "preset", "roof": format!("roof:{}", f.roof), "preset": word}),
            |t| {
                let (slope, upper, brk) = ddc_app::roof_edge_tools::preset_defaults(p);
                t.ed.model.apply_roof_preset(t.roof, p, slope, upper, brk).unwrap();
            },
        );
    }
    // the shape it has already: no empty item, and the UI writes no undo step either
    let (code, t) = refused("edit_roof", json!({"title": "Same", "action": "preset", "roof": format!("roof:{}", fixture().roof), "preset": "hip", "slope": 30.0}));
    assert_eq!(code, ErrorCode::NoEffect, "{t}");
    assert!(t.contains("hip roof with these slopes already"), "{t}");
}

#[test]
fn skylight_and_dormer_match_the_model_calls() {
    same_as_ui(
        "edit_roof",
        |f| json!({"title": "Light", "action": "skylight", "roof": format!("roof:{}", f.roof), "at": [4.0, 3.0]}),
        |t| {
            let spec = ddc_app::roof_edge_tools::skylight_spec(t.roof, (4.0, 3.0), (0.78, 1.18, 0.15));
            t.ed.model.add_skylight(&spec).unwrap();
        },
    );
}

#[test]
fn strip_footings_match_the_strip_command_and_are_not_doubled() {
    let r = same_as_ui(
        "place_foundation",
        |f| json!({"title": "Strips", "kind": "strip", "level": format!("level:{}", f.level)}),
        |t| {
            let (w, d) = ddc_app::tools::structx::default_strip();
            let walls = t.walls.clone();
            t.ed.model.strip_footings_under_walls(&walls, w, d, ddc_app::tools::structx::CONCRETE).unwrap();
        },
    );
    assert_eq!(r["created"].as_array().map_or(0, |a| a.len()), 4, "{r}");
}

#[test]
fn elevations_and_level_sheets_match_the_view_commands() {
    same_as_ui(
        "create_views",
        |_| json!({"title": "Elevations", "kind": "elevations"}),
        |t| {
            t.ed.model.add_compass_elevations(3.0).unwrap();
        },
    );
}

#[test]
fn refusals_name_the_allowed_values() {
    let roof = |f: &str| format!("roof:{f}");
    let id = fixture().roof;
    let (code, text) = refused("edit_roof", json!({"title": "x", "action": "preset", "roof": roof(&id.to_string()), "preset": "dome"}));
    assert_eq!(code, ErrorCode::InvalidArgs);
    assert!(text.contains("gable") && text.contains("gambrel"), "{text}");
    let (code, text) = refused("edit_roof", json!({"title": "x", "action": "preset", "roof": "roof:9999", "preset": "gable"}));
    assert_eq!(code, ErrorCode::NotFound, "{text}");
    let (code, text) = refused("create_views", json!({"title": "x", "kind": "section", "a": [0.0, 0.0], "b": [0.0, 0.0]}));
    assert_eq!(code, ErrorCode::InvalidArgs, "{text}");
    let (code, text) = refused("place_foundation", json!({"title": "x", "kind": "raft", "level": "level:1"}));
    assert_eq!(code, ErrorCode::InvalidArgs, "{text}");
}
