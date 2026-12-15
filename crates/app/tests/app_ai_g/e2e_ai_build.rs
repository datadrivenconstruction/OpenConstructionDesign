// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Strip footings and rafts through `place_foundation`: each call is a draft, its Apply is one
//! undo step, and the model ends where the ribbon's own model call leaves a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_app::tools::structx;
use ddc_geom::v2;
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
use serde_json::{json, Value as J};

struct Fx {
    ed: Editor,
    level: i64,
    walls: Vec<i64>,
}

const PTS: [(f64, f64); 4] = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];

fn fixture() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let walls = (0..4).map(|i| add_wall(&mut ed, level, PTS[i], PTS[(i + 1) % 4])).collect();
    ed.reload().unwrap();
    Fx { ed, level, walls }
}

fn same_as_ui(name: &str, args: impl Fn(&Fx) -> J, ui: impl Fn(&mut Fx)) -> (Fx, J) {
    let mut fx = fixture();
    let before = live_hash(&fx.ed.model);
    let call = tool(name, args(&fx));
    let (mut s, provider) = run(&mut fx.ed, vec![call]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&fx.ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut fx.ed);
    let mut twin = fixture();
    ui(&mut twin);
    assert_same(&dump_except(&fx.ed.model, NOT_MODEL), &dump_except(&twin.ed.model, NOT_MODEL), name);
    let reply = parsed(&results[0].0);
    (fx, reply)
}

fn refused_on(fx: &mut Fx, args: J) -> (ErrorCode, String) {
    let before = live_hash(&fx.ed.model);
    let (s, provider) = run(&mut fx.ed, vec![tool("place_foundation", args)]);
    let r = tool_results(&provider);
    assert!(r[0].1, "place_foundation should be refused: {}", r[0].0);
    assert_eq!(live_hash(&fx.ed.model), before);
    assert!(s.plan().map_or(true, |p| p.items.is_empty()), "a refusal leaves no item");
    let e = registry::error_of(&ToolOutcome::error(&r[0].0)).expect("an error");
    (e.code, r[0].0.clone())
}

#[test]
fn strip_footings_match_the_strip_command_and_are_not_doubled() {
    let (mut fx, r) = same_as_ui(
        "place_foundation",
        |f| json!({"title": "Strips", "kind": "strip", "level": format!("level:{}", f.level)}),
        |t| {
            let (w, d) = structx::default_strip();
            let walls = t.walls.clone();
            t.ed.model.strip_footings_under_walls(&walls, w, d, structx::CONCRETE).unwrap();
        },
    );
    assert_eq!(r["created"].as_array().map_or(0, |a| a.len()), 4, "{r}");
    let level = fx.level;
    let (code, text) = refused_on(&mut fx, json!({"title": "Again", "kind": "strip", "level": format!("level:{level}")}));
    assert_eq!(code, ErrorCode::NoEffect, "{text}");
    assert!(text.contains("strip footing already"), "{text}");
}

#[test]
fn a_raft_matches_the_raft_command() {
    let ring: Vec<[f64; 2]> = PTS.iter().map(|p| [p.0, p.1]).collect();
    let (_, r) = same_as_ui(
        "place_foundation",
        |f| json!({"title": "Raft", "kind": "raft", "level": format!("level:{}", f.level), "ring": ring, "thickness": 0.4}),
        |t| {
            let pts: Vec<_> = PTS.iter().map(|p| v2(p.0, p.1)).collect();
            let spec = structx::raft_spec(t.level, &pts, 0.4, (0.0, 0.0), 0.0);
            t.ed.model.add_raft(&spec).unwrap();
        },
    );
    assert_eq!(r["created"].as_array().map_or(0, |a| a.len()), 1, "{r}");
}

#[test]
fn refusals_name_the_allowed_values() {
    let mut fx = fixture();
    let level = format!("level:{}", fx.level);
    let (code, text) = refused_on(&mut fx, json!({"title": "x", "kind": "pile", "level": level}));
    assert_eq!(code, ErrorCode::InvalidArgs, "{text}");
    assert!(text.contains("strip") && text.contains("raft"), "{text}");
    let (code, text) = refused_on(&mut fx, json!({"title": "x", "kind": "raft", "level": level}));
    assert_eq!(code, ErrorCode::InvalidArgs, "{text}");
    // no wall carries WallRole exterior in the fixture: nothing to place, and it says why
    let (code, text) = refused_on(&mut fx, json!({"title": "x", "kind": "strip", "level": level, "walls": "exterior"}));
    assert_eq!(code, ErrorCode::NoEffect, "{text}");
    assert!(text.contains("WallRole"), "{text}");
}
