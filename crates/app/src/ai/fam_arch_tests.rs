// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An arched window opening and an arched entrance beam, built through the AI tools only.

use crate::ai::headless::{self, Request};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_model::WallSpec;
use serde_json::{json, Value as J};
use web_time::Duration;

fn tool(name: &str, args: J) -> Vec<Script> {
    vec![Script::Tool { name: name.into(), args }]
}

fn define(family: J) -> Vec<Script> {
    tool("define_family", json!({"title": "Family", "why": "asked for", "family": family}))
}

fn place(cat: &str, item: J) -> Vec<Script> {
    tool("create_elements", json!({"title": "Place", "why": "asked for", "cat": cat, "items": [item]}))
}

fn run(ed: &mut Editor, mut steps: Vec<Vec<Script>>) {
    steps.push(vec![Script::Text("done".into())]);
    let req = Request {
        prompt: "an arched window and an arched entrance beam".into(),
        provider: ScriptedProvider::new(steps),
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: Duration::from_secs(120),
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    let r = headless::run(ed, &req);
    assert!(r.failed.is_none() && r.applied.is_some(), "{r:?}");
}

fn volume(ed: &Editor, table: &str, id: i64) -> f64 {
    let sql = format!("SELECT sum(volume) FROM {table}_qty WHERE {table}={id}");
    crate::ai::rows::sql_rows(&ed.model, &sql, |r| r.get::<_, f64>(0))[0]
}

/// The example of the guide, exactly as written there.
fn guide_example() -> J {
    let text = ddc_ai::toolset::FAMILY_COMPOSE_HELP.split_once("lengths in mm: ").expect("the guide keeps its example").1;
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<J>();
    values.next().expect("a value").expect("json")
}

/// Area of wall face the guide's window takes out, with its width set to `width` mm.
fn hole_of_the_guide_window(width: Option<u32>) -> f64 {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let wall = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_wall(&wall).unwrap();
    ed.reload().unwrap();
    let solid = volume(&ed, "wall", wall);
    let mut family = guide_example();
    if let Some(w) = width {
        family["params"][0]["default"] = json!(w);
    }
    run(&mut ed, vec![define(family), place("window", json!({"wall": wall, "along": 2.5, "type": "Arched Window/Std"}))]);
    let thickness = solid / (5.0 * 3.0);
    (solid - volume(&ed, "wall", wall)) / thickness
}

/// The guide's arched window: the outline of its void is the hole in the wall, and it follows
/// the sizes of the family.
#[test]
fn an_arched_window_cuts_an_arched_hole() {
    let pi = std::f64::consts::PI;
    // a rectangle up to the springing line plus a half disc
    for (width, area) in [(None, 1.0 + pi * 0.125), (Some(1200), 1.2 * 0.9 + pi * 0.18)] {
        let cut = hole_of_the_guide_window(width);
        assert!((cut - area).abs() < 0.02, "width {width:?}: cut face area {cut} of {area}");
    }
}

/// Wider than the arch can spring above the sill, the example is refused, not built crossed.
#[test]
fn the_guide_window_too_wide_for_its_height_is_refused() {
    let ed = Editor::new_in_memory().unwrap();
    let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_arch");
    let mut family = guide_example();
    family["params"][0]["default"] = json!(3000);
    let o = run.call("define_family", &json!({"title": "Too wide", "family": family}));
    assert!(o.is_error && o.text.contains("Width / 2"), "{}", o.text);
}

/// An arched beam over a porch is a family too: a side outline with two arcs, extruded across.
#[test]
fn an_arched_entrance_beam_is_a_family() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let family = json!({"name": "Arched Beam", "category": "structural", "unit": "mm",
        "forms": [{"name": "Beam", "dir": "y", "z": [-100, 100], "mat": "Wood",
            "extrude": {"poly": [[-1500, 0], {"via": [0, 500, 1500, 0]}, [1500, 250], {"via": [0, 750, -1500, 250]}]}}],
        "types": [{"name": "Std", "values": {}}]});
    run(&mut ed, vec![define(family), place("comp", json!({"type": "Arched Beam/Std", "at": [2.0, 0.0, 2.2]}))]);
    let beam = ed.model.components(None).unwrap()[0];
    // two equal arcs 250 apart over a span of 3 m, 200 deep
    let v = volume(&ed, "comp", beam);
    assert!((v - 0.15).abs() < 0.003, "{v} m3");
    // straight edges would be 0.25 high: the rise of the arc adds 0.5
    let sql = format!("SELECT z1 - z0 FROM comp_qty WHERE comp={beam}");
    let height = crate::ai::rows::sql_rows(&ed.model, &sql, |r| r.get::<_, f64>(0))[0];
    assert!((height - 0.75).abs() < 0.01, "{height} m high");
}
