// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `uq`, the universal quality bench: fixed scripted tool calls over every element kind and edit
//! kind, each scored by the same generic oracles. It reports a score and never fails on a low
//! one; it fails only when the bench itself cannot run. One jsonl line per scenario and a total
//! go to the ledger (`UQ_LEDGER`, else `handoff_save/ledger/uq.jsonl` above the repo, else the
//! test temp dir).

use crate::e2e_ai_common::*;
use crate::e2e_common::{count, dump_except, hash_of, temp_file};
use crate::fixtures;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Mode;
use ddc_app::ai::eval::oracle::blocking_findings;
use ddc_app::ai::plan::{fingerprint, group_diff};
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

type Vars = BTreeMap<&'static str, String>;
type Intent = fn(&Model, &Vars) -> Result<(), String>;

struct Case {
    id: &'static str,
    area: &'static str,
    base: &'static str,
    calls: &'static str,
    /// Table whose rows must survive an IFC export and import, when the kind has an IFC class.
    ifc: Option<&'static str>,
    intent: Intent,
}

const ORACLES: [&str; 5] = ["calls", "apply", "intent", "checks", "ifc"];

fn q(m: &Model, sql: &str) -> Result<f64, String> {
    m.sql()
        .query_row(sql, [], |r| r.get::<_, Option<f64>>(0))
        .map(|v| v.unwrap_or(f64::NAN))
        .map_err(|e| format!("{sql}: {e}"))
}

fn want(ok: bool, what: String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(what)
    }
}

fn near(m: &Model, sql: &str, v: f64) -> Result<(), String> {
    let got = q(m, sql)?;
    want((got - v).abs() < 1e-6, format!("{sql} = {got}, want {v}"))
}

fn at_least(m: &Model, sql: &str, v: f64) -> Result<(), String> {
    let got = q(m, sql)?;
    want(got >= v, format!("{sql} = {got}, want >= {v}"))
}

/// Every opening lies on an existing wall, inside its length.
fn hosted(m: &Model) -> Result<(), String> {
    let bad = q(
        m,
        "SELECT count(*) FROM opening o LEFT JOIN wall w ON w.id=o.wall WHERE w.id IS NULL \
         OR o.along < 0 OR o.along + o.width > sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay)) + 1e-6",
    )?;
    want(bad == 0.0, format!("{bad} openings off their wall"))
}

const CASES: &[Case] = &[
    Case {
        id: "wall_create",
        area: "create",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Wall","cat":"wall","items":[{"a":[0,8],"b":[5,8]}]}]]"#,
        ifc: Some("wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM wall WHERE ay=8 AND by=8", 1.0),
    },
    Case {
        id: "door_in_new_wall",
        area: "host",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Wall","cat":"wall","items":[{"a":[0,8],"b":[5,8]}]}],
                  ["create_elements",{"title":"Door","cat":"door","items":[{"wall":"wall:n1","along":1.0}]}]]"#,
        ifc: Some("opening"),
        intent: |m, _| {
            near(m, "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=8", 1.0)?;
            hosted(m)
        },
    },
    Case {
        id: "window_in_wall",
        area: "host",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Window","cat":"window","items":[{"wall":"wall:{wall1}","along":3.0,"width":1.2,"height":1.4,"sill":0.9}]}]]"#,
        ifc: Some("opening"),
        intent: |m, _| {
            near(m, "SELECT count(*) FROM opening WHERE kind='window' AND abs(sill-0.9)<1e-6", 1.0)?;
            hosted(m)
        },
    },
    Case {
        id: "floor_slab",
        area: "create",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Floor","cat":"floor","items":[{"outer":[[0,0],[10,0],[10,6],[0,6]]}]}]]"#,
        ifc: Some("slab"),
        intent: |m, _| near(m, "SELECT count(*) FROM slab_vertex", 4.0),
    },
    Case {
        id: "columns_on_grid",
        area: "create",
        base: "walls",
        calls: r#"[["create_grids",{"title":"Grid","x":{"count":3,"spacing":6.0},"y":{"count":2,"spacing":5.0}}],
                  ["create_elements",{"title":"Columns","cat":"column","items":[{"at":[0,0],"structural":true},{"at":[6,0],"structural":true},{"at":[12,0],"structural":true},{"at":[0,5],"structural":true},{"at":[6,5],"structural":true},{"at":[12,5],"structural":true}]}]]"#,
        ifc: Some("col"),
        intent: |m, _| {
            near(m, "SELECT count(*) FROM grid", 5.0)?;
            near(m, "SELECT count(*) FROM col", 6.0)
        },
    },
    Case {
        id: "beam_on_columns",
        area: "create",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Columns","cat":"column","items":[{"at":[0,10],"structural":true},{"at":[6,10],"structural":true}]}],
                  ["create_elements",{"title":"Beam","cat":"beam","items":[{"a":[0,10,3],"b":[6,10,3]}]}]]"#,
        ifc: Some("beam"),
        intent: |m, _| near(m, "SELECT count(*) FROM beam WHERE abs(az-3)<1e-6 AND abs(bz-3)<1e-6", 1.0),
    },
    Case {
        id: "rooms_in_house",
        area: "create",
        base: "house",
        calls: r#"[["place_rooms",{"title":"Rooms","level":"level:{ground}"}]]"#,
        ifc: Some("room"),
        intent: |m, _| at_least(m, "SELECT count(*) FROM room", 1.0),
    },
    Case {
        id: "fixture_place",
        area: "create",
        base: "walls",
        calls: r#"[["place_fixtures",{"title":"Sink","items":[{"family":"Sink","type":"600x450","at":[3,3]}]}]]"#,
        ifc: Some("comp"),
        intent: |m, _| near(m, "SELECT count(*) FROM comp", 1.0),
    },
    Case {
        id: "curtain_wall",
        area: "create",
        base: "walls",
        calls: r#"[["create_elements",{"title":"Glazing","cat":"curtain","items":[{"a":[0,12],"b":[6,12],"height":3.0,"spacing":[1.5,1.5]}]}]]"#,
        ifc: Some("curtain_wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM curtain_wall", 1.0),
    },
    Case {
        id: "param_set",
        area: "param",
        base: "walls",
        calls: r#"[["add_param",{"title":"Param","name":"Rating","ptype":"text","cats":["wall"]}],
                  ["update_elements",{"title":"Set","target":{"filter":"wall"},"set":{"Rating":"A"}}]]"#,
        ifc: Some("wall"),
        intent: |m, _| {
            let walls = q(m, "SELECT count(*) FROM wall")?;
            at_least(m, "SELECT count(*) FROM pparam_val WHERE value='A'", walls)
        },
    },
    Case {
        id: "wall_height",
        area: "param",
        base: "walls",
        calls: r#"[["update_elements",{"title":"Taller","target":{"refs":["wall:{wall1}"]},"set":{"height":4.0}}]]"#,
        ifc: Some("wall"),
        intent: |m, v| near(m, &format!("SELECT height FROM wall WHERE id={}", v["wall1"]), 4.0),
    },
    Case {
        id: "retype_wall",
        area: "type",
        base: "walls",
        calls: r#"[["create_type",{"title":"Type","cat":"wall","name":"W300","fields":{"layers":[{"material":"Concrete","thickness":0.3}]}}],
                  ["replace_type",{"title":"Retype","target":{"refs":["wall:{wall1}"]},"to":"wall_type:n1"}]]"#,
        ifc: Some("wall"),
        intent: |m, v| {
            near(
                m,
                &format!("SELECT count(*) FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE w.id={} AND t.name='W300'", v["wall1"]),
                1.0,
            )
        },
    },
    Case {
        id: "wall_type_layer",
        area: "type",
        base: "walls",
        calls: r#"[["edit_wall_type",{"title":"Thicker","type":"wall_type:{wtype}","action":"resize","layer":1,"thickness":0.25}]]"#,
        ifc: Some("wall"),
        intent: |m, v| at_least(m, &format!("SELECT count(*) FROM wall_type_layer WHERE wtype={} AND abs(thickness-0.25)<1e-6", v["wtype"]), 1.0),
    },
    Case {
        id: "move_wall_with_door",
        area: "geom",
        base: "house",
        calls: r#"[["move_elements",{"title":"Move","target":{"refs":["wall:{wall1}"]},"by":[0.0,-1.0]}]]"#,
        ifc: Some("opening"),
        intent: |m, v| {
            near(m, &format!("SELECT ay FROM wall WHERE id={}", v["wall1"]), -1.0)?;
            near(m, "SELECT count(*) FROM opening", 1.0)?;
            hosted(m)
        },
    },
    Case {
        id: "split_wall_with_door",
        area: "geom",
        base: "house",
        calls: r#"[["split_wall",{"title":"Split","target":{"refs":["wall:{wall1}"]},"at":[5.0,0.0]}]]"#,
        ifc: Some("wall"),
        intent: |m, _| {
            near(m, "SELECT count(*) FROM wall", 5.0)?;
            near(m, "SELECT count(*) FROM opening", 1.0)?;
            hosted(m)
        },
    },
    Case {
        id: "array_walls",
        area: "geom",
        base: "walls",
        calls: r#"[["array_elements",{"title":"Array","target":{"refs":["wall:{wall1}"]},"mode":"linear","count":3,"step":[0.0,2.0]}]]"#,
        ifc: Some("wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM wall", 4.0),
    },
    Case {
        id: "delete_host_wall",
        area: "host",
        base: "house",
        calls: r#"[["delete_elements",{"title":"Delete","target":{"refs":["wall:{wall1}"]}}]]"#,
        ifc: Some("wall"),
        intent: |m, _| {
            near(m, "SELECT count(*) FROM wall", 3.0)?;
            hosted(m)
        },
    },
    Case {
        id: "storey_walls_floor",
        area: "storey",
        base: "house",
        calls: r#"[["create_elements",{"title":"Upper walls","cat":"wall","items":[{"a":[0,0],"b":[8,0],"level":"level:{upper}"},{"a":[8,0],"b":[8,6],"level":"level:{upper}"}]}],
                  ["create_elements",{"title":"Upper floor","cat":"floor","items":[{"outer":[[0,0],[8,0],[8,6],[0,6]],"level":"level:{upper}"}]}]]"#,
        ifc: Some("wall"),
        intent: |m, v| {
            near(m, &format!("SELECT count(*) FROM wall WHERE level={}", v["upper"]), 2.0)?;
            near(m, &format!("SELECT count(*) FROM slab WHERE level={}", v["upper"]), 1.0)
        },
    },
    Case {
        id: "stair_between_storeys",
        area: "storey",
        base: "house",
        calls: r#"[["create_elements",{"title":"Stair","cat":"stair","items":[{"origin":[1,1],"angle":0,"shape":"straight","level":"level:{ground}","top_level":"level:{upper}"}]}]]"#,
        ifc: Some("stair"),
        intent: |m, v| near(m, &format!("SELECT count(*) FROM stair WHERE top_level={}", v["upper"]), 1.0),
    },
    Case {
        id: "roof_on_upper",
        area: "storey",
        base: "house",
        calls: r#"[["create_elements",{"title":"Roof","cat":"roof","items":[{"ring":[[0,0],[8,0],[8,6],[0,6]],"slope":30,"overhang":0.5,"level":"level:{upper}"}]}]]"#,
        ifc: Some("roof"),
        intent: |m, v| near(m, &format!("SELECT count(*) FROM roof WHERE level={}", v["upper"]), 1.0),
    },
    Case {
        id: "level_elevation",
        area: "storey",
        base: "house",
        calls: r#"[["edit_level",{"title":"Raise","level":"level:{upper}","elevation":3.5}]]"#,
        ifc: None,
        intent: |m, v| near(m, &format!("SELECT elevation FROM level WHERE id={}", v["upper"]), 3.5),
    },
    Case {
        id: "water_supply",
        area: "mep",
        base: "mep",
        calls: r#"[["supply_fixtures",{"title":"Water","riser":[8.0,4.0]}]]"#,
        ifc: Some("mep_run"),
        intent: |m, _| services(m, true),
    },
    Case {
        id: "power_circuits",
        area: "mep",
        base: "mep",
        calls: r#"[["power_devices",{"title":"Power","panel":"comp:{panel}"}]]"#,
        ifc: Some("mep_run"),
        intent: |m, _| {
            at_least(m, "SELECT count(*) FROM elec_circuit", 1.0)?;
            services(m, false)
        },
    },
];

/// `assert_services` as a verdict.
fn services(m: &Model, water: bool) -> Result<(), String> {
    let m = AssertUnwindSafe(m);
    catch_unwind(|| {
        assert_services(&m, water);
    })
    .map_err(|e| panic_text(&e))
}

fn panic_text(e: &Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>()
        .cloned()
        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "panic".into())
        .chars()
        .take(300)
        .collect()
}

fn calls_of(c: &Case, v: &Vars) -> Vec<Script> {
    let mut text = c.calls.to_string();
    for (k, x) in v {
        text = text.replace(&format!("{{{k}}}"), x);
    }
    let list: Vec<(String, J)> = serde_json::from_str(&text).expect("case calls parse");
    list.into_iter().map(|(n, a)| tool(&n, a)).collect()
}

/// Apply as the card offers it: one journal row, the preview is what landed, one undo restores
/// the exact state and redo brings it back.
fn apply(s: &mut UiSession, ed: &mut Editor) -> Result<(), String> {
    let Some(plan) = s.plan().cloned() else {
        return Err("no plan".into());
    };
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        s.wait_idle(ed, WAIT);
    }
    if !s.can_apply() {
        s.allow_large(true);
        s.wait_idle(ed, WAIT);
    }
    let plan = s.plan().cloned().ok_or("plan gone")?;
    if !s.can_apply() {
        let why: Vec<_> = plan.issues.iter().map(|i| i.text_key).collect();
        return Err(format!("cannot apply: {why:?}"));
    }
    let before = dump_except(&ed.model, NOT_MODEL);
    let head = ed.model.change_head();
    let ops = count(&ed.model, "op");
    let snap = temp_file("uq_before.db");
    ed.model.snapshot_to(&snap).map_err(|e| e.to_string())?;
    s.apply(ed).map_err(|e| format!("apply: {e:?}"))?;
    if count(&ed.model, "op") != ops + 1 {
        return Err("Apply is not one journal row".into());
    }
    let touched = ed.model.changes_since(head);
    let diff = ed.model.diff_from(&snap, &touched, 200_000).map_err(|e| e.to_string())?;
    if fingerprint(&plan.diff) != fingerprint(&group_diff(&diff)) {
        return Err("preview differs from what was applied".into());
    }
    s.wait_idle(ed, WAIT);
    let applied = live_hash(&ed.model);
    ed.undo();
    if hash_of(&dump_except(&ed.model, NOT_MODEL)) != hash_of(&before) {
        return Err("one undo does not restore the state".into());
    }
    ed.redo();
    if live_hash(&ed.model) != applied {
        return Err("redo differs".into());
    }
    Ok(())
}

/// Export, schema-check, import into an empty project: the kind's rows come back.
fn ifc_round_trip(m: &Model, table: &str) -> Result<(), String> {
    let text = ddc_io::ifc::export_ifc(m)?;
    let rep = ddc_io::ifc::validate_ifc(text.as_bytes());
    if !rep.is_clean() {
        let first: Vec<_> = rep.errors.iter().take(3).map(|e| format!("{e:?}")).collect();
        return Err(format!("{} schema errors: {first:?}", rep.errors.len()));
    }
    let mut back = Model::open(":memory:").map_err(|e| e.to_string())?;
    ddc_io::ifc::import_ifc(&mut back, text.as_bytes()).map_err(|e| format!("import: {e:?}"))?;
    let (had, got) = (count(m, table), count(&back, table));
    want(got >= had, format!("{table}: {had} exported, {got} imported"))
}

struct Score {
    pass: BTreeMap<&'static str, bool>,
    why: Vec<String>,
    ms: u128,
}

fn run_case(c: &Case) -> Score {
    let t = Instant::now();
    let mut pass: BTreeMap<&'static str, bool> = ORACLES.iter().map(|o| (*o, false)).collect();
    let mut why = vec![];
    let (mut ed, v) = fixtures::open(c.base);
    let errors_before = blocking_findings(&ed.model).unwrap_or(usize::MAX);
    let run_it = catch_unwind(AssertUnwindSafe(|| run(&mut ed, calls_of(c, &v))));
    let (mut s, provider) = match run_it {
        Ok(x) => x,
        Err(e) => {
            why.push(format!("session: {}", panic_text(&e)));
            return Score { pass, why, ms: t.elapsed().as_millis() };
        }
    };
    let refused: Vec<String> = tool_results(&provider)
        .into_iter()
        .filter(|r| r.1)
        .map(|r| r.0.chars().take(200).collect())
        .collect();
    pass.insert("calls", refused.is_empty());
    if !refused.is_empty() {
        why.push(format!("calls: {refused:?}"));
    }
    match catch_unwind(AssertUnwindSafe(|| apply(&mut s, &mut ed))) {
        Ok(Ok(())) => {
            pass.insert("apply", true);
        }
        Ok(Err(e)) => why.push(format!("apply: {e}")),
        Err(e) => why.push(format!("apply: {}", panic_text(&e))),
    }
    let applied = pass["apply"];
    // the remaining oracles judge the model the session built; without an Apply there is none
    if applied {
        match (c.intent)(&ed.model, &v) {
            Ok(()) => {
                pass.insert("intent", true);
            }
            Err(e) => why.push(format!("intent: {e}")),
        }
        match blocking_findings(&ed.model) {
            Ok(n) if n <= errors_before => {
                pass.insert("checks", true);
            }
            Ok(n) => why.push(format!("checks: {} new blocking findings", n - errors_before)),
            Err(e) => why.push(format!("checks: {e}")),
        }
        let ifc = match c.ifc {
            Some(t) => catch_unwind(AssertUnwindSafe(|| ifc_round_trip(&ed.model, t)))
                .unwrap_or_else(|e| Err(panic_text(&e))),
            None => ddc_io::ifc::export_ifc(&ed.model).map(|_| ()),
        };
        match ifc {
            Ok(()) => {
                pass.insert("ifc", true);
            }
            Err(e) => why.push(format!("ifc: {e}")),
        }
    }
    drop(s);
    Score { pass, why, ms: t.elapsed().as_millis() }
}

fn ledger() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("UQ_LEDGER") {
        return p.into();
    }
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in here.ancestors() {
        let hs = dir.join("handoff_save");
        if hs.is_dir() {
            return hs.join("ledger").join("uq.jsonl");
        }
    }
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("uq.jsonl")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[test]
fn uq_bench() {
    let rev = std::env::var("GITHUB_SHA").unwrap_or_else(|_| {
        std::process::Command::new("git")
            .args(["rev-parse", "--short=9", "HEAD"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    });
    let at = now_secs();
    let mut lines = vec![];
    let mut areas: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let (mut got, mut max) = (0usize, 0usize);
    let t = Instant::now();
    for c in CASES {
        let sc = run_case(c);
        let n = sc.pass.values().filter(|p| **p).count();
        got += n;
        max += ORACLES.len();
        let a = areas.entry(c.area).or_default();
        a.0 += n;
        a.1 += ORACLES.len();
        let failed: Vec<&str> = sc.pass.iter().filter(|p| !*p.1).map(|p| *p.0).collect();
        println!("UQ {:<24} {:<7} {n}/{} {:>6} ms fail {failed:?} {:?}", c.id, c.area, ORACLES.len(), sc.ms, sc.why);
        lines.push(json!({"at": at, "rev": rev, "scenario": c.id, "area": c.area, "score": n,
            "max": ORACLES.len(), "fail": failed, "why": sc.why, "ms": sc.ms}));
    }
    let by_area: BTreeMap<&str, String> = areas.iter().map(|(k, v)| (*k, format!("{}/{}", v.0, v.1))).collect();
    println!("UQ TOTAL {got}/{max} {by_area:?} in {:?}", t.elapsed());
    lines.push(json!({"at": at, "rev": rev, "scenario": "TOTAL", "score": got, "max": max,
        "areas": by_area, "ms": t.elapsed().as_millis()}));
    let path = ledger();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("open the uq ledger");
    for l in lines {
        writeln!(f, "{l}").expect("write the uq ledger");
    }
    // the bench measures; it only proves it measured every scenario
    assert_eq!(max, CASES.len() * ORACLES.len());
    assert!(CASES.len() >= 20, "the bench covers every element and edit kind");
}
