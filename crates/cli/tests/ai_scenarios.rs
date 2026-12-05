// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Scripted assistant conversations through `ddc tool`, no model: typical requests (a house of N
//! rooms, a floor, a roof, a moved wall, windows, furniture, ducts, retyping, errors) as chains of
//! catalog calls. Each scenario prints one JSON line `SCEN {...}` with its tool calls, failures,
//! slowest call and a model check and quantity read-back; `DDC_SCEN_OUT=<file>` also appends it.
#![cfg(feature = "ai")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{json, Value};

struct Step {
    tool: &'static str,
    args: Value,
    /// The step is meant to be refused (an error-recovery probe).
    refuse: bool,
}

fn ok(tool: &'static str, args: Value) -> Step {
    Step { tool, args, refuse: false }
}
fn bad(tool: &'static str, args: Value) -> Step {
    Step { tool, args, refuse: true }
}

fn ddc(args: &[&str]) -> (Value, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).args(["--json", "--quiet"]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let v = out
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())
        .unwrap_or_else(|| json!({"error": true, "result": format!("{out}{}", String::from_utf8_lossy(&o.stderr))}));
    (v, o.status.code().unwrap_or(-1))
}

fn text(v: &Value) -> String {
    match &v["result"] {
        Value::String(s) => s.clone(),
        r => r.to_string(),
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A room outline of w x d metres at (x, y).
fn rect(x: f64, y: f64, w: f64, d: f64) -> Value {
    json!([[x, y], [x + w, y], [x + w, y + d], [x, y + d]])
}

/// `n` rooms of 4 x 4 m in a row of three, each with a door on its south edge and a window north.
fn rooms(n: usize, level: &str) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let (cx, cy) = ((i % 3) as f64 * 4.0, (i / 3) as f64 * 4.0);
            json!({"level": level, "name": format!("Room {}", i + 1), "use": if i == 0 { "living" } else { "bedroom" },
                "polygon": rect(cx, cy, 4.0, 4.0), "doors": [{"edge": 0, "width": 0.9, "height": 2.1}],
                "windows": [{"edge": 2, "offset": 0.8, "width": 1.2, "height": 1.2, "sill": 0.9}]})
        })
        .collect()
}

fn house(n: usize) -> Step {
    ok(
        "author_scene",
        json!({"title": format!("House of {n} rooms"), "levels": [{"name": "Ground", "elevation": 0.0, "height": 3.0}],
            "rooms": rooms(n, "Ground"),
            "slabs": [{"level": "Ground", "polygon": rect(0.0, 0.0, 12.0_f64.min(4.0 * n as f64), 4.0 * ((n + 2) / 3) as f64)}]}),
    )
}

fn scenarios() -> Vec<(&'static str, Vec<Step>)> {
    let roof = json!({"title": "Roof", "levels": [{"name": "Ground", "elevation": 0.0}],
        "roofs": [{"level": "Ground", "polygon": rect(0.0, 0.0, 12.0, 4.0), "kind": "gable", "slope": 30.0, "overhang": 0.4, "offset": 3.0}]});
    let roof_low = json!({"title": "Roof", "roofs": [{"level": "Ground", "polygon": rect(0.0, 0.0, 12.0, 4.0)}]});
    vec![
        ("house_3_rooms", vec![house(3)]),
        ("house_6_rooms", vec![house(6)]),
        ("house_10_rooms", vec![house(10)]),
        (
            "add_floor",
            vec![
                house(3),
                ok("author_scene", json!({"title": "First floor", "levels": [{"name": "First", "elevation": 3.0, "height": 3.0}],
                    "rooms": rooms(3, "First")})),
                ok("create_level", json!({"title": "Attic", "name": "Attic", "elevation": 6.0})),
                ok("copy_elements", json!({"title": "Copy up", "target": {"filter": "category=wall level=Ground"}, "offsets": [[0, 0, 6]]})),
            ],
        ),
        (
            "change_roof",
            vec![
                house(3),
                ok("author_scene", roof_low),
                ok("author_scene", roof),
                ok("describe_category", json!({"cat": "roof"})),
                ok("update_elements", json!({"title": "Slope 20", "target": {"filter": "category=roof"}, "set": {"slope": 20}})),
                ok("update_elements", json!({"title": "Flat", "target": {"filter": "category=roof"}, "set": {"slope": 5}})),
            ],
        ),
        (
            "move_wall",
            vec![
                house(3),
                ok("query_elements", json!({"filter": "category=wall", "limit": 3})),
                ok("move_elements", json!({"title": "Move", "target": {"filter": "category=wall level=Ground"}, "by": [0.5, 0]})),
                ok("move_elements", json!({"title": "Move one", "target": {"refs": ["wall:1"]}, "by": [0, 0.25]})),
            ],
        ),
        (
            "add_windows",
            vec![
                house(3),
                ok("describe_category", json!({"cat": "window"})),
                ok("list_types", json!({"cat": "window"})),
                ok("create_elements", json!({"title": "Window", "cat": "window", "items": [{"wall": "wall:1", "along": 1.0, "width": 1.0, "height": 1.2, "sill": 0.9}]})),
                ok("update_elements", json!({"title": "Wider", "target": {"filter": "category=window"}, "set": {"width": 1.5}})),
            ],
        ),
        (
            "furnish",
            vec![
                house(3),
                ok("place_fixtures", json!({"title": "Sink", "items": [{"family": "Sink", "type": "600x450", "at": [1.0, 1.0]}]})),
                ok("place_fixtures", json!({"title": "WC", "items": [{"family": "WC", "type": "Floor 650", "at": [5.0, 1.0]}]})),
                bad("author_scene", json!({"title": "Chairs", "families": [{"family": "Chair", "level": "Ground", "at": [9.0, 2.0]}]})),
            ],
        ),
        (
            "mep_ducts",
            vec![
                house(3),
                ok("place_fixtures", json!({"title": "AHU and diffusers", "items": [
                    {"family": "Air Handling Unit", "type": "2000x1000", "at": [1.5, 1.0, 0.0]},
                    {"family": "Supply Diffuser", "type": "300x300", "at": [2.0, 2.0, 2.7]},
                    {"family": "Supply Diffuser", "type": "300x300", "at": [6.0, 2.0, 2.7]}]})),
                ok("route_mep", json!({"title": "Supply", "kind": "supply_air", "from": {"riser": [0.5, 0.5]}})),
                bad("route_mep", json!({"title": "No source", "kind": "supply_air", "from": {"port": "comp:999/Main"}})),
            ],
        ),
        (
            "rename_retype",
            vec![
                house(3),
                ok("list_types", json!({"cat": "wall"})),
                ok("create_type", json!({"title": "W300", "cat": "wall", "name": "Brick 300", "layers": [{"material": "Brick", "thickness": 0.3}]})),
                bad("create_type", json!({"title": "Dup", "cat": "wall", "name": "Brick 300", "layers": [{"material": "Brick", "thickness": 0.3}]})),
                ok("replace_type", json!({"title": "Retype", "target": {"filter": "category=wall"}, "to": "Brick 300"})),
                ok("edit_level", json!({"title": "Rename", "level": "Ground", "name": "Erdgeschoss"})),
                ok("update_elements", json!({"title": "Rename room", "target": {"filter": "category=room"}, "set": {"name": "Kitchen"}})),
            ],
        ),
        (
            "undo_and_dry_run",
            vec![
                house(3),
                ok("get_plan", json!({})),
                bad("drop_item", json!({"item": 1})),
                ok("delete_elements", json!({"title": "Delete doors", "target": {"filter": "category=door"}})),
                ok("query_elements", json!({"filter": "category=door", "limit": 5})),
            ],
        ),
        (
            "errors_bad_args",
            vec![
                house(3),
                bad("move_elements", json!({"title": "No offset", "target": {"filter": "category=wall"}})),
                bad("move_elements", json!({"title": "Text offset", "target": {"filter": "category=wall"}, "by": "left a bit"})),
                bad("create_elements", json!({"title": "Unknown cat", "cat": "spaceship", "items": [{}]})),
                bad("create_elements", json!({"title": "Wall no points", "cat": "wall", "items": [{"a": [0, 0]}]})),
                bad("create_elements", json!({"title": "Zero-length wall", "cat": "wall", "items": [{"a": [0, 0], "b": [0, 0]}]})),
                bad("create_elements", json!({"title": "Wall NaN", "cat": "wall", "items": [{"a": [0, 0], "b": ["x", 1]}]})),
                bad("update_elements", json!({"title": "Unknown field", "target": {"filter": "category=wall"}, "set": {"colour_of_mood": "blue"}})),
                bad("query_elements", json!({"filter": "category=wall AND ((", "limit": 5})),
                bad("nonexistent_tool", json!({})),
                bad("author_scene", json!({"title": "Bad ring", "rooms": [{"polygon": [[0, 0], [1, 1]]}]})),
                bad("create_level", json!({"title": "Bad elevation", "name": "X", "elevation": "high"})),
            ],
        ),
        (
            "errors_missing_element",
            vec![
                house(3),
                bad("delete_elements", json!({"title": "Ghost", "target": {"refs": ["wall:99999"]}})),
                bad("move_elements", json!({"title": "Ghost", "target": {"refs": ["wall:99999"]}, "by": [1, 0]})),
                bad("get_element", json!({"ref": "wall:99999"})),
                bad("update_elements", json!({"title": "Nothing", "target": {"filter": "category=roof"}, "set": {"slope": 10}})),
                bad("update_elements", json!({"title": "Bad set", "target": {"set": "s999"}, "set": {"height": 3}})),
                bad("edit_level", json!({"title": "No level", "level": "Basement", "name": "X"})),
                bad("replace_type", json!({"title": "No type", "target": {"filter": "category=wall"}, "to": "Does Not Exist"})),
                bad("author_scene", json!({"title": "Room on missing level", "rooms": [{"level": "Nowhere", "polygon": rect(0.0, 0.0, 3.0, 3.0)}]})),
            ],
        ),
        (
            "errors_name_taken",
            vec![
                house(1),
                bad("create_level", json!({"title": "L", "name": "Ground", "elevation": 3.0})),
                ok("create_level", json!({"title": "Level at same height", "name": "Twin", "elevation": 0.0})),
                bad("edit_level", json!({"title": "Rename to taken", "level": "Ground", "name": "Ground"})),
                ok("create_type", json!({"title": "T1", "cat": "wall", "name": "Dup Wall", "layers": [{"material": "Brick", "thickness": 0.2}]})),
                bad("create_type", json!({"title": "T2", "cat": "wall", "name": "Dup Wall", "layers": [{"material": "Brick", "thickness": 0.2}]})),
                bad("delete_level", json!({"title": "Last level", "level": "Ground"})),
            ],
        ),
        (
            "structure_grid",
            vec![
                house(3),
                ok("create_grids", json!({"title": "Grid", "x": {"count": 4, "spacing": 4}, "y": {"count": 2, "spacing": 4}})),
                ok("author_scene", json!({"title": "Frame", "levels": [{"name": "Ground", "elevation": 0.0}],
                    "structure": {"columns": [{"level": "Ground", "at": [0, 0]}, {"level": "Ground", "at": [12, 0]}],
                        "beams": [{"level": "Ground", "a": [0, 0], "b": [12, 0], "z": 3.0}]}})),
            ],
        ),
        (
            "large_batch_wall_array",
            vec![
                ok("create_elements", json!({"title": "Walls", "cat": "wall", "items": (0..120).map(|i| json!({"a": [i as f64, 0.0], "b": [i as f64, 4.0]})).collect::<Vec<_>>()})),
                ok("quantities", json!({"target": "wall"})),
                ok("array_elements", json!({"title": "Array", "target": {"filter": "category=wall"}, "mode": "linear", "count": 2, "step": [0, 10]})),
            ],
        ),
    ]
}

fn run_one(dir: &Path, name: &str, steps: &[Step]) -> Value {
    let mut cur: Option<PathBuf> = None;
    let (mut calls, mut fails, mut slow_ms, mut total_ms) = (0, 0, 0u128, 0u128);
    let mut notes = vec![];
    for (i, st) in steps.iter().enumerate() {
        let next = dir.join(format!("{name}_{i}.ddc"));
        let args = st.args.to_string();
        let mut a: Vec<&str> = vec!["tool", st.tool, &args];
        let cs = cur.as_ref().map(|p| p.to_string_lossy().into_owned());
        if let Some(c) = &cs {
            a.extend(["--project", c]);
        }
        let ns = next.to_string_lossy().into_owned();
        a.extend(["--out", &ns]);
        let t = Instant::now();
        let (v, code) = ddc(&a);
        let ms = t.elapsed().as_millis();
        calls += 1;
        total_ms += ms;
        slow_ms = slow_ms.max(ms);
        let refused = code != 0 || v["error"] == json!(true);
        if refused != st.refuse {
            fails += 1;
        }
        if refused || i + 1 == steps.len() || st.tool == "describe_category" {
            notes.push(json!({"i": i, "tool": st.tool, "expect_refusal": st.refuse, "refused": refused, "ms": ms,
                "saved": v["saved"], "text": cut(&text(&v), if st.tool == "describe_category" { 700 } else { 380 })}));
        }
        if !refused && next.is_file() {
            cur = Some(next);
        }
    }
    let (mut checks, mut qty, mut summary) = (Value::Null, Value::Null, Value::Null);
    if let Some(c) = &cur {
        let c = c.to_string_lossy().into_owned();
        let (v, _) = ddc(&["tool", "run_checks", "{}", "--project", &c]);
        checks = json!(cut(&text(&v), 500));
        let (v, _) = ddc(&["tool", "quantities", r#"{"group_by":"category"}"#, "--project", &c]);
        qty = json!(cut(&text(&v), 900));
        let (v, _) = ddc(&["tool", "model_summary", "{}", "--project", &c]);
        summary = json!(cut(&text(&v), 500));
    }
    json!({"scenario": name, "calls": calls, "unexpected": fails, "max_ms": slow_ms, "total_ms": total_ms,
        "checks": checks, "quantities": qty, "summary": summary, "notes": notes})
}

#[test]
fn scripted_scenarios_report() {
    let dir = std::env::temp_dir().join(format!("ddc-scen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut sink = std::env::var("DDC_SCEN_OUT")
        .ok()
        .map(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap());
    let mut n = 0;
    let mut all = String::new();
    let mut off = vec![];
    for (name, steps) in scenarios() {
        let line = run_one(&dir, name, &steps).to_string();
        println!("SCEN {line}");
        if let Some(f) = sink.as_mut() {
            writeln!(f, "{line}").unwrap();
        }
        all.push_str(&line);
        all.push_str("\n");
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["unexpected"] != json!(0) {
            off.push(name);
        }
        n += 1;
    }
    assert!(n >= 10);
    assert!(off.is_empty(), "scenarios with a call that did not end as scripted: {off:?} {all}");
}

/// `ddc tool` on a project: the parsed answer and the saved copy when it was applied.
fn call(dir: &Path, name: &str, tool: &str, args: Value, project: Option<&Path>) -> (Value, Option<PathBuf>) {
    let out = dir.join(format!("{name}.ddc"));
    let (a, o) = (args.to_string(), out.to_string_lossy().into_owned());
    let mut cmd = vec!["tool", tool, &a, "--out", &o];
    let p = project.map(|p| p.to_string_lossy().into_owned());
    if let Some(p) = &p {
        cmd.extend(["--project", p]);
    }
    let (v, _) = ddc(&cmd);
    let saved = out.is_file().then_some(out);
    (v, saved)
}

fn fresh(name: &str) -> (PathBuf, PathBuf) {
    let d = std::env::temp_dir().join(format!("ddc-scen-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let Step { tool, args, .. } = house(3);
    let (v, saved) = call(&d, "house", tool, args, None);
    (d, saved.unwrap_or_else(|| panic!("the house is not built: {v}")))
}

fn code(v: &Value) -> String {
    v["result"]["code"].as_str().unwrap_or_default().to_string()
}

fn wall_volume(project: &Path) -> f64 {
    let p = project.to_string_lossy().into_owned();
    let (v, _) = ddc(&["tool", "quantities", r#"{"group_by":"category","target":"wall"}"#, "--project", &p]);
    let g = &v["result"]["groups"];
    g.as_array().unwrap().iter().find(|x| x["key"] == "wall").map(|x| x["volume"].as_f64().unwrap()).unwrap_or(-1.0)
}

#[test]
fn a_roof_without_an_offset_on_a_walled_level_sits_on_top_of_the_walls_by_either_tool() {
    let (d, house) = fresh("roof");
    let before = wall_volume(&house);
    assert!(before > 5.0, "{before}");
    let scene = json!({"title": "Roof", "roofs": [{"level": "Ground", "polygon": rect(0.0, 0.0, 12.0, 4.0)}]});
    let (v, saved) = call(&d, "scene", "author_scene", scene, Some(&house));
    let saved = saved.unwrap_or_else(|| panic!("{v}"));
    assert!((wall_volume(&saved) - before).abs() < 1e-6, "the roof cut the walls");
    let one = json!({"title": "Roof", "cat": "roof", "level": "Ground", "items": [{"ring": rect(0.0, 0.0, 12.0, 4.0), "slope": 30}]});
    let (v, saved) = call(&d, "one", "create_elements", one, Some(&house));
    let saved = saved.unwrap_or_else(|| panic!("{v}"));
    assert!((wall_volume(&saved) - before).abs() < 1e-6, "the roof cut the walls");
    let low = json!({"title": "Roof", "cat": "roof", "level": "Ground", "items": [{"ring": rect(0.0, 0.0, 12.0, 4.0), "slope": 30, "offset": 0}]});
    let (_, saved) = call(&d, "low", "create_elements", low, Some(&house));
    assert!(wall_volume(&saved.unwrap()) < before - 1.0, "an offset given is kept");
}

#[test]
fn the_first_scene_of_a_fresh_project_reuses_its_empty_level() {
    let (_d, house) = fresh("levels");
    let p = house.to_string_lossy().into_owned();
    let (v, _) = ddc(&["tool", "model_summary", "{}", "--project", &p]);
    let names: Vec<&str> =
        v["result"]["levels"].as_array().unwrap().iter().map(|l| l[1].as_str().unwrap()).collect();
    assert_eq!(names, ["Ground"], "{v}");
}

#[test]
fn replace_type_takes_the_name_of_a_type_and_a_wrong_name_lists_the_ways_out() {
    let (d, house) = fresh("retype");
    let ty = json!({"title": "T", "cat": "wall", "name": "Brick 300", "layers": [{"material": "Brick", "thickness": 0.3}]});
    let (v, typed) = call(&d, "typed", "create_type", ty, Some(&house));
    let typed = typed.unwrap_or_else(|| panic!("{v}"));
    let by_name = json!({"title": "Retype", "target": {"filter": "category=wall"}, "to": "Brick 300"});
    let (v, saved) = call(&d, "named", "replace_type", by_name, Some(&typed));
    assert!(saved.is_some(), "a type is found by its name: {v}");
    let wrong = json!({"title": "Retype", "target": {"filter": "category=wall"}, "to": "No Such Type"});
    let (v, saved) = call(&d, "wrong", "replace_type", wrong, Some(&typed));
    assert!(saved.is_none() && code(&v) == "invalid_args", "{v}");
    assert!(text(&v).contains("wall_type:") && text(&v).contains("list_types"), "{v}");
}

#[test]
fn a_refusal_the_model_can_act_on_is_not_an_internal_failure() {
    let (d, house) = fresh("codes");
    let zero = json!({"title": "W", "cat": "wall", "items": [{"a": [1, 1], "b": [1, 1]}]});
    let (v, _) = call(&d, "zero", "create_elements", zero, Some(&house));
    assert_eq!(code(&v), "invalid_args", "{v}");
    assert!(text(&v).contains("two different points"), "{v}");
    let (v, _) = call(&d, "q", "query_elements", json!({"filter": "category=wall AND (("}), Some(&house));
    assert_eq!(code(&v), "invalid_args", "{v}");
    let ghost = json!({"title": "U", "target": {"set": "s999"}, "set": {"height": 3}});
    let (v, _) = call(&d, "set", "update_elements", ghost, Some(&house));
    assert_eq!(code(&v), "not_found", "{v}");
    let (v, _) = call(&d, "lv", "delete_level", json!({"title": "D", "level": "Ground"}), Some(&house));
    assert_eq!(code(&v), "invalid_args", "{v}");
    assert!(v["result"]["hint"].as_str().unwrap_or_default().contains("Delete or move"), "{v}");
    let bad_filter = json!({"title": "M", "target": {"filter": "category=wall AND (("}, "by": [1, 0]});
    let (v, _) = call(&d, "mv", "move_elements", bad_filter, Some(&house));
    assert_eq!(code(&v), "invalid_args", "{v}");
}

#[test]
fn a_scene_family_that_is_missing_points_to_a_tool_that_exists() {
    let (d, house) = fresh("family");
    let chair = json!({"title": "C", "families": [{"family": "Chair", "level": "Ground", "at": [9.0, 2.0]}]});
    let (v, _) = call(&d, "chair", "author_scene", chair, Some(&house));
    let t = text(&v);
    assert!(t.contains("family_find") && !t.contains("find_families"), "{v}");
}

#[test]
fn towers_of_3_30_and_100_storeys_are_one_call_each_from_a_typical_floor_series() {
    let d = std::env::temp_dir().join(format!("ddc-scen-{}-tower", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for (n, budget) in [(3_i64, 20.0), (30, 40.0), (100, 120.0)] {
        let typical: Vec<Value> = (0..4)
            .map(|i| json!({"level": "Level {n}", "use": "living", "polygon": rect(f64::from(i) * 5.0, 0.0, 5.0, 8.0),
                "doors": [{"edge": 0}], "windows": [{"edge": 2}]}))
            .collect();
        let args = json!({"title": "Tower", "levels": [{"name": "Ground", "elevation": 0, "height": 4.2},
                {"name": "Level {n}", "elevation": 4.2, "height": 3.6, "count": n - 1}],
            "rooms": typical, "slabs": [{"level": "Level {n}", "polygon": rect(0.0, 0.0, 20.0, 8.0)}]});
        let t = Instant::now();
        let (v, saved) = call(&d, &format!("tower{n}"), "author_scene", args, None);
        let took = t.elapsed().as_secs_f64();
        let saved = saved.unwrap_or_else(|| panic!("{n}: {v}"));
        let levels = ddc_model::Model::open(&saved.to_string_lossy()).unwrap().level_list().unwrap().len() as i64;
        let p = saved.to_string_lossy().into_owned();
        let (s, _) = ddc(&["tool", "model_summary", "{}", "--project", &p]);
        let r = &s["result"];
        let shown = r["levels"].as_array().map_or(0, Vec::len) as i64;
        let more = r["levels_more"].as_i64().unwrap_or(0);
        eprintln!("TOWER n={n} levels={levels} summary={shown}+{more} of {} took={took:.2}s", r["level_count"]);
        assert_eq!(levels, n, "levels in the file");
        // the summary may list fewer within its budget, but says how many there are and how many it left out
        assert_eq!((r["level_count"].as_i64(), shown + more), (Some(n), n), "{s}");
        assert!(took < budget, "{n} storeys took {took:.2} s");
    }
}
