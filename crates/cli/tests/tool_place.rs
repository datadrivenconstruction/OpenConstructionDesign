// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool` on a three-storey project: elements land on the level they are given, and a
//! misplaced one is named in the reply.
#![cfg(feature = "ai")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{Model, ShaftSpec};
use serde_json::{json, Value};

struct Project {
    dir: PathBuf,
    levels: [i64; 3],
}

impl Project {
    /// Levels at 0, 3 and 6 m; `shaft` adds one from the first to the second level.
    fn new(tag: &str, shaft: Option<Vec<(f64, f64)>>) -> Self {
        let dir = std::env::temp_dir().join(format!("ddc-place-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = Model::open(":memory:").unwrap();
        let levels = [0.0, 3.0, 6.0].map(|z| m.add_level(&format!("L{}", z as i64 / 3 + 1), z).unwrap());
        if let Some(ring) = shaft {
            let s = ShaftSpec { level: levels[0], top_level: levels[1], base_offset: 0.0, top_offset: 0.5, ring };
            m.add_shaft(&s).unwrap();
        }
        m.save_project_to(&dir.join("p0.ddc"), &mut |_, _| Ok(())).unwrap();
        Project { dir, levels }
    }

    fn file(&self, n: usize) -> PathBuf {
        self.dir.join(format!("p{n}.ddc"))
    }

    /// Runs a tool on step `from`; with `to`, applies it and saves that step.
    fn tool(&self, from: usize, to: Option<usize>, name: &str, args: Value) -> String {
        let mut a = vec!["tool".to_string(), name.to_string(), args.to_string(), "--project".into(), s(&self.file(from))];
        if let Some(t) = to {
            a.extend(["--out".to_string(), s(&self.file(t))]);
        }
        let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(&a).arg("--quiet").output().unwrap();
        let t = text_of(&o);
        assert_eq!(o.status.code(), Some(0), "{name}: {t}");
        t
    }

    fn reals(&self, n: usize, sql: &str) -> Vec<f64> {
        let m = Model::open(&s(&self.file(n))).unwrap();
        let mut st = m.sql().prepare(sql).unwrap();
        let v = st.query_map([], |r| r.get::<_, f64>(0)).unwrap().map(|x| x.unwrap()).collect();
        v
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

fn text_of(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn sinks(level: i64, z: Option<f64>) -> Value {
    let at = |x: f64| match z {
        Some(z) => json!([x, 1.0, z]),
        None => json!([x, 1.0]),
    };
    json!({"title": "Sinks", "level": level, "items": [
        {"family": "Sink", "type": "600x450", "at": at(1.0)},
        {"family": "Sink", "type": "600x450", "at": at(3.0)},
    ]})
}

#[test]
fn a_fixture_without_z_stands_on_its_level_not_one_storey_up() {
    let p = Project::new("fix", None);
    let r = p.tool(0, Some(1), "place_fixtures", sinks(p.levels[1], None));
    assert!(!r.contains("warnings"), "{r}");
    // z is kept above the level: 0, not the level's 3 m once more
    assert_eq!(p.reals(1, "SELECT z FROM comp ORDER BY id"), vec![0.0, 0.0]);
}

#[test]
fn a_fixture_too_high_is_named_and_a_route_to_it_says_it_climbs_past_the_level() {
    let p = Project::new("high", None);
    let r = p.tool(0, Some(1), "place_fixtures", sinks(p.levels[1], Some(3.0)));
    assert!(r.contains("warnings") && r.contains("[off_level]"), "{r}");
    let route = json!({"title": "Cold", "kind": "cold", "from": {"riser": [2.0, 3.0]}, "level": p.levels[1], "system": "CW"});
    let r = p.tool(1, None, "route_mep", route.clone());
    assert!(r.contains("past the level above"), "{r}");
    let low = p.tool(0, Some(2), "place_fixtures", sinks(p.levels[1], Some(0.0)));
    assert!(!low.contains("warnings"), "{low}");
    let r = p.tool(2, None, "route_mep", route);
    assert!(!r.contains("past the level above"), "{r}");
}

#[test]
fn a_railing_takes_the_level_of_the_call() {
    let p = Project::new("rail", None);
    let args = json!({"title": "Balcony", "cat": "railing", "level": p.levels[1],
        "items": [{"path": [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0]]}]});
    p.tool(0, Some(1), "create_elements", args);
    assert_eq!(p.reals(1, "SELECT CAST(level AS REAL) FROM railing"), vec![p.levels[1] as f64]);
}

#[test]
fn a_shaft_keeps_its_base_offset() {
    let p = Project::new("shaft", None);
    let args = json!({"title": "Shaft", "cat": "shaft", "items": [{"ring": [[1, 1], [3, 1], [3, 3], [1, 3]],
        "level": p.levels[0], "top_level": p.levels[2], "base_offset": 0.05, "top_offset": 0.5}]});
    p.tool(0, Some(1), "create_elements", args);
    assert_eq!(p.reals(1, "SELECT base_offset FROM shaft"), vec![0.05]);
    assert_eq!(p.reals(1, "SELECT top_offset FROM shaft"), vec![0.5]);
}

#[test]
fn a_stair_out_of_its_shaft_is_named_in_the_reply() {
    let ring = vec![(0.5, 0.5), (8.0, 0.5), (8.0, 2.5), (0.5, 2.5)];
    let p = Project::new("stair", Some(ring));
    let stair = |x: f64| {
        json!({"title": "Stair", "cat": "stair", "items": [{"origin": [x, 1.5], "angle": 0, "shape": "straight",
            "level": p.levels[0], "top_level": p.levels[1]}]})
    };
    let inside = p.tool(0, Some(1), "create_elements", stair(1.0));
    assert!(!inside.contains("warnings"), "{inside}");
    let out = p.tool(0, Some(2), "create_elements", stair(6.0));
    assert!(out.contains("[stair_outside_shaft]"), "{out}");
}

/// `edit_sheets` is the one way the chat, `ddc tool` and MCP place a schedule.
#[test]
fn a_schedule_placed_by_the_sheet_tool_names_its_levels() {
    let p = Project::new("sheet-keys", None);
    p.tool(0, Some(1), "edit_sheets", json!({"title": "Schedules", "sheet": "A-900", "views": ["walls", "components", "columns"]}));
    let m = Model::open(&s(&p.file(1))).unwrap();
    let mut st = m.sql().prepare("SELECT schedule FROM sheet_schedule ORDER BY schedule").unwrap();
    let keys: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
    assert_eq!(keys, ["columns~all", "components~all", "walls~all"]);
}
