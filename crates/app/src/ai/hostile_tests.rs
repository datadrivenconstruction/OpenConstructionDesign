// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hostile arguments against every tool of the registry, run by the real executors on a small
//! model: no panic, a refusal reads as text, a refused call leaves the plan and the model alone.

use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use ddc_ai::registry;
use serde_json::{json, Map, Value as J};

fn small_model() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let pts = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    for i in 0..4 {
        let spec = ddc_model::WallSpec {
            a: pts[i],
            b: pts[(i + 1) % 4],
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: ed.types[0].id,
            offset0: None,
        };
        ed.model.add_walls(&[spec]).unwrap();
    }
    ed.reload().unwrap();
    ed
}

fn values() -> Vec<J> {
    vec![
        json!(null),
        json!(-1),
        json!(-1.5),
        json!(0),
        json!(1e308),
        json!(-1e308),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(""),
        json!(" "),
        json!("\u{0}\u{202e}\n"),
        json!("x".repeat(70_000)),
        json!(true),
        json!([]),
        json!({}),
        json!([[], [[]], {}]),
        json!({"a": {"b": {"c": 1}}}),
        json!("NaN"),
        json!([1e308, -1e308]),
        json!([[0, 0], [1e308, 1e308]]),
    ]
}

/// Keys the per-category item parsers read, hostile one at a time inside `items`.
const ITEM_KEYS: &[&str] = &[
    "a", "b", "at", "top_at", "wall", "along", "width", "height", "sill", "outer", "holes", "ring", "points",
    "point", "origin", "angle", "type", "level", "top_level", "name", "number", "offset", "base_offset",
    "top_offset", "rotation", "host", "system", "shape", "radius", "slope", "overhang", "spacing", "mullion",
    "lean", "top_scale", "dn", "diameter", "domain", "fields", "layers", "thickness", "members", "params",
];
/// Parallel tests the sweep is dealt over.
const SHARDS: usize = 8;
const CATS: &[&str] = &[
    "wall", "door", "window", "floor", "room", "column", "beam", "comp", "ceiling", "roof", "stair", "mep",
    "curtain", "shaft", "grid", "steel_conn", "railing", "wall_type", "slab_type", "member_type", "comp_type",
];

fn one(k: &str, v: J) -> J {
    let mut m = Map::new();
    m.insert(k.to_string(), v);
    J::Object(m)
}

/// The cases of one shard: tools and categories dealt out by position.
fn cases(shard: usize) -> Vec<(String, J)> {
    let mut out = vec![];
    let vals = values();
    for (n, c) in registry::commands().iter().enumerate() {
        if n % SHARDS != shard {
            continue;
        }
        let id = c.id();
        let schema = c.input_schema();
        let props: Vec<String> = schema["properties"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default();
        out.push((id.to_string(), json!({})));
        out.push((id.to_string(), one("zzz_extra_key", json!(1))));
        for v in &vals {
            out.push((id.to_string(), v.clone()));
            for p in &props {
                out.push((id.to_string(), one(p, v.clone())));
            }
        }
    }
    for (n, cat) in CATS.iter().enumerate() {
        if n % SHARDS != shard {
            continue;
        }
        for v in vals.iter() {
            for k in ITEM_KEYS {
                out.push((
                    "create_elements".to_string(),
                    json!({"title": "t", "why": "w", "cat": cat, "items": [one(k, v.clone())]}),
                ));
            }
        }
        out.push(("create_elements".to_string(), json!({"title": "t", "why": "w", "cat": cat, "items": [{"a": [0, 0], "b": [1e308, 1e308], "width": -1, "height": 1e308}]})));
        out.push(("create_elements".to_string(), json!({"title": "t", "why": "w", "cat": cat, "items": [{"zzz_extra_key": 1}]})));
    }
    out
}


fn sweep(shard: usize) {
    let ed = small_model();
    let tag = format!("hostile{shard}");
    let mut run = PureRun::of_editor(&ed, &tag);
    // every run starts from this state, so one deep reading serves every case
    let (base_fast, base_deep) = (run.fast(), run.deep());
    let all = cases(shard);
    let (mut bad, mut refused) = (vec![], 0usize);
    for (tool, args) in &all {
        if let Ok(p) = std::env::var("DDC_HOSTILE_TRACE") {
            let _ = std::fs::write(format!("{p}.{shard}"), format!("{tool} {}", args.to_string().chars().take(300).collect::<String>()));
        }
        // what call_tool lets through to a handler: only these can touch state, so only these
        // are read in full, before and after (a gate refusal never reaches a handler)
        let reaches = ddc_ai::catalog::find(tool).is_some_and(|sp| {
            ddc_ai::catalog::allowed(sp, ddc_ai::Mode::Propose, false) && ddc_ai::catalog::validate(sp, args).is_ok()
        });
        let (fast0, deep0) = (run.fast(), reaches.then(|| run.deep()));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.call(tool, args)));
        let short: String = args.to_string().chars().take(120).collect();
        let Ok(out) = r else {
            bad.push(format!("{tool} PANIC {short}"));
            run = PureRun::of_editor(&ed, &tag);
            continue;
        };
        if out.is_error {
            refused += 1;
            if out.text.trim().is_empty() {
                bad.push(format!("{tool} empty refusal {short}"));
            }
            if run.fast().0 != fast0.0 {
                bad.push(format!("{tool} refusal left plan items {short}"));
            }
        }
        let mut moved = run.fast() != base_fast;
        if let Some(d0) = deep0 {
            let d1 = run.deep();
            if out.is_error && d1.0 != d0.0 {
                bad.push(format!("{tool} refusal changed the model {short}"));
            }
            if d1.1 > d0.1 {
                bad.push(format!("{tool} integrity broken {short}"));
            }
            moved |= d1 != base_deep;
        }
        if moved {
            run = PureRun::of_editor(&ed, &tag);
        }
    }
    let line = format!("hostile shard {shard}: {} cases, {refused} refused", all.len());
    println!("{line}");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("ddc_hostile_cases.txt")) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
    assert!(all.len() > 100 && refused > all.len() / 4, "{line}");
    bad.dedup();
    assert!(bad.is_empty(), "{} problems:
{}", bad.len(), bad.iter().take(60).cloned().collect::<Vec<_>>().join("
"));
}

macro_rules! shards {
    ($($name:ident = $n:expr),*) => { $( #[test] fn $name() { sweep($n) } )* };
}
shards!(sweep_0 = 0, sweep_1 = 1, sweep_2 = 2, sweep_3 = 3, sweep_4 = 4, sweep_5 = 5, sweep_6 = 6, sweep_7 = 7);

#[test]
fn curtain_cells_are_counted_before_they_are_allocated() {
    let ed = small_model();
    // inside any plausible bound, yet 1e10+ cells; and the overflowing extreme
    let items = [
        json!({"a": [0, 0], "b": [1e6, 0], "height": 1e6, "spacing": [1.5, 1.5]}),
        json!({"a": [0, 0], "b": [1e3, 0], "height": 1e3, "spacing": [0.002, 0.002]}),
        json!({"a": [0, 0], "b": [1e308, 1e308], "height": 1e308, "width": -1}),
    ];
    for item in items {
        let mut run = PureRun::of_editor(&ed, "cells");
        let before = (run.fast(), run.deep());
        let o = run.call("create_elements", &json!({"title": "t", "why": "w", "cat": "curtain", "items": [item]}));
        assert!(o.is_error, "{}", o.text);
        assert!(o.text.contains("cells") && o.text.contains("100000"), "{}", o.text);
        assert_eq!((run.fast(), run.deep()), before);
    }
}

#[test]
fn a_failed_call_keeps_the_items_planned_before_it() {
    let ed = small_model();
    let mut run = PureRun::of_editor(&ed, "keep");
    let wall = json!({"title": "t", "why": "w", "cat": "wall", "items": [{"a": [0, 10], "b": [5, 10]}]});
    let o = run.call("create_elements", &wall);
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(run.fast().0, 1);
    // plans some items, then fails
    let o = run.call("plan_station", &json!({}));
    assert!(o.is_error, "{}", o.text);
    assert_eq!(run.fast().0, 1, "the older item stays, the failed call's items go");
}
