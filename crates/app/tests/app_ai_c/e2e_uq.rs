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
use ddc_ai::provider::{ChatRequest, Flow, Message, Part, ProviderError, StreamEvent};
use ddc_ai::{Mode, Profile, Provider};
use ddc_app::ai::eval::oracle::{blocking_findings, blocking_list};
use ddc_app::ai::plan::{fingerprint, group_diff};
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod fam_bench;

type Vars = BTreeMap<&'static str, String>;
type Intent = fn(&Model, &Vars) -> Result<(), String>;

struct Case {
    id: &'static str,
    area: &'static str,
    base: &'static str,
    /// What a person would type for the live run.
    prompt: &'static str,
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
        prompt: "Add a wall from (0, 8) to (5, 8).",
        calls: r#"[["create_elements",{"title":"Wall","cat":"wall","items":[{"a":[0,8],"b":[5,8]}]}]]"#,
        ifc: Some("wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM wall WHERE ay=8 AND by=8", 1.0),
    },
    Case {
        id: "door_in_new_wall",
        area: "host",
        base: "walls",
        prompt: "Add a wall from (0, 8) to (5, 8) and put a door into it 1 m from its start.",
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
        prompt: "Put a window 1.2 m wide and 1.4 m high with a 0.9 m sill into the wall along y = 0, 3 m from its start.",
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
        prompt: "Add a floor slab over the rectangle from (0, 0) to (10, 6).",
        calls: r#"[["create_elements",{"title":"Floor","cat":"floor","items":[{"outer":[[0,0],[10,0],[10,6],[0,6]]}]}]]"#,
        ifc: Some("slab"),
        intent: |m, _| near(m, "SELECT count(*) FROM slab_vertex", 4.0),
    },
    Case {
        id: "columns_on_grid",
        area: "create",
        base: "walls",
        prompt: "Create a grid with 3 lines across x at 6 m spacing and 2 lines across y at 5 m spacing from (0, 0), and put a structural column on each of its 6 intersections.",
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
        prompt: "Place structural columns at (0, 10) and (6, 10) and a beam between them at 3 m height.",
        calls: r#"[["create_elements",{"title":"Columns","cat":"column","items":[{"at":[0,10],"structural":true},{"at":[6,10],"structural":true}]}],
                  ["create_elements",{"title":"Beam","cat":"beam","items":[{"a":[0,10,3],"b":[6,10,3]}]}]]"#,
        ifc: Some("beam"),
        intent: |m, _| near(m, "SELECT count(*) FROM beam WHERE abs(az-3)<1e-6 AND abs(bz-3)<1e-6", 1.0),
    },
    Case {
        id: "rooms_in_house",
        area: "create",
        base: "house",
        prompt: "Create rooms in the enclosed spaces of the ground level.",
        calls: r#"[["place_rooms",{"title":"Rooms","level":"level:{ground}"}]]"#,
        ifc: Some("room"),
        intent: |m, _| at_least(m, "SELECT count(*) FROM room", 1.0),
    },
    Case {
        id: "fixture_place",
        area: "create",
        base: "walls",
        prompt: "Place a Sink of type 600x450 at (3, 3).",
        calls: r#"[["place_fixtures",{"title":"Sink","items":[{"family":"Sink","type":"600x450","at":[3,3]}]}]]"#,
        ifc: Some("comp"),
        intent: |m, _| near(m, "SELECT count(*) FROM comp", 1.0),
    },
    Case {
        id: "curtain_wall",
        area: "create",
        base: "walls",
        prompt: "Add a 3 m high curtain wall from (0, 12) to (6, 12) with 1.5 m panels.",
        calls: r#"[["create_elements",{"title":"Glazing","cat":"curtain","items":[{"a":[0,12],"b":[6,12],"height":3.0,"spacing":[1.5,1.5]}]}]]"#,
        ifc: Some("curtain_wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM curtain_wall", 1.0),
    },
    Case {
        id: "param_set",
        area: "param",
        base: "walls",
        prompt: "Add a text parameter Rating for walls and set it to A on every wall.",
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
        prompt: "Make the wall from (0, 0) to (10, 0) 4 m high.",
        calls: r#"[["update_elements",{"title":"Taller","target":{"refs":["wall:{wall1}"]},"set":{"height":4.0}}]]"#,
        ifc: Some("wall"),
        intent: |m, v| near(m, &format!("SELECT height FROM wall WHERE id={}", v["wall1"]), 4.0),
    },
    Case {
        id: "retype_wall",
        area: "type",
        base: "walls",
        prompt: "Create a wall type W300 with one 300 mm concrete layer and give it to the wall from (0, 0) to (10, 0).",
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
        prompt: "Make the first layer of the wall type of the wall from (0, 0) to (10, 0) 250 mm thick.",
        calls: r#"[["edit_wall_type",{"title":"Thicker","type":"wall_type:{wtype}","action":"resize","layer":1,"thickness":0.25}]]"#,
        ifc: Some("wall"),
        intent: |m, v| at_least(m, &format!("SELECT count(*) FROM wall_type_layer WHERE wtype={} AND abs(thickness-0.25)<1e-6", v["wtype"]), 1.0),
    },
    Case {
        id: "move_wall_with_door",
        area: "geom",
        base: "house",
        prompt: "Move the south wall with the door, from (0, 0) to (8, 0), 1 m in the -y direction.",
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
        prompt: "Split the south wall from (0, 0) to (8, 0) at x = 5.",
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
        prompt: "Array the wall from (0, 0) to (10, 0): 3 in total counting the original, 2 m apart in +y.",
        calls: r#"[["array_elements",{"title":"Array","target":{"refs":["wall:{wall1}"]},"mode":"linear","count":3,"step":[0.0,2.0]}]]"#,
        ifc: Some("wall"),
        intent: |m, _| near(m, "SELECT count(*) FROM wall", 4.0),
    },
    Case {
        id: "delete_host_wall",
        area: "host",
        base: "house",
        prompt: "Delete the south wall from (0, 0) to (8, 0), the one with the door.",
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
        prompt: "On the Upper level add walls from (0, 0) to (8, 0) and from (8, 0) to (8, 6), and a floor over the rectangle from (0, 0) to (8, 6).",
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
        prompt: "Add a straight stair at (1, 1) from the ground level up to the Upper level.",
        calls: r#"[["create_elements",{"title":"Stair","cat":"stair","items":[{"origin":[1,1],"angle":0,"shape":"straight","level":"level:{ground}","top_level":"level:{upper}"}]}]]"#,
        ifc: Some("stair"),
        intent: |m, v| near(m, &format!("SELECT count(*) FROM stair WHERE top_level={}", v["upper"]), 1.0),
    },
    Case {
        id: "roof_on_upper",
        area: "storey",
        base: "house",
        prompt: "Put a 30 degree roof with a 0.5 m overhang over the outline from (0, 0) to (8, 6) on the Upper level.",
        calls: r#"[["create_elements",{"title":"Roof","cat":"roof","items":[{"ring":[[0,0],[8,0],[8,6],[0,6]],"slope":30,"overhang":0.5,"level":"level:{upper}"}]}]]"#,
        ifc: Some("roof"),
        intent: |m, v| near(m, &format!("SELECT count(*) FROM roof WHERE level={}", v["upper"]), 1.0),
    },
    Case {
        id: "level_elevation",
        area: "storey",
        base: "house",
        prompt: "Raise the Upper level to an elevation of 3.5 m.",
        calls: r#"[["edit_level",{"title":"Raise","level":"level:{upper}","elevation":3.5}]]"#,
        ifc: None,
        intent: |m, v| near(m, &format!("SELECT elevation FROM level WHERE id={}", v["upper"]), 3.5),
    },
    Case {
        id: "water_supply",
        area: "mep",
        base: "mep",
        prompt: "Connect every plumbing fixture to the water supply from a riser at (8, 4).",
        calls: r#"[["supply_fixtures",{"title":"Water","riser":[8.0,4.0]}]]"#,
        ifc: Some("mep_run"),
        intent: |m, _| services(m, true),
    },
    Case {
        id: "power_circuits",
        area: "mep",
        base: "mep",
        prompt: "Wire every socket to the distribution board as power circuits.",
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
    tokens: Tokens,
}

/// Input (all of it), cache reads, cache writes, output, requests.
#[derive(Clone, Copy, Default, Debug)]
struct Tokens {
    calls: Option<&'static [[u64; 4]]>,
    /// Tool name, calls, argument bytes and failed calls: where the output went.
    args: Option<&'static [(String, u64, u64, u64)]>,
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    requests: u64,
    /// The last request got no answer (what kind, the error): such a task is not measured.
    unanswered: Option<(&'static str, &'static str)>,
}

/// The live run, when `UQ_URL`, `UQ_MODEL` and `UQ_KEY` are set; the key stays in the provider
/// and is never printed. `UQ_HEADER` names the key header, `UQ_HEADERS` is "name: value; ...",
/// `UQ_PROTOCOL=chat` picks chat completions, `UQ_PRICES` is "input,output,cache read share" in dollars per million tokens.
struct Live {
    profile: Profile,
    key: String,
    prices: Option<[f64; 3]>,
    /// Stands in for the provider of the profile, in tests of the bench itself.
    fake: Option<Arc<dyn Provider>>,
    /// Dollars the run may spend; no request starts that could pass it.
    cap: f64,
    /// Dollars spent by every call of this run, in millionths.
    spent: Arc<AtomicU64>,
    /// Calls that ended without a usage report and were counted at an upper estimate.
    estimated: Arc<AtomicU64>,
}

impl Live {
    fn fake(provider: Arc<dyn Provider>, prices: Option<[f64; 3]>, cap: f64) -> Live {
        let profile = ddc_ai::fake::profile();
        Live { profile, key: String::new(), prices, fake: Some(provider), cap, spent: Default::default(), estimated: Default::default() }
    }

    fn spent(&self) -> f64 {
        self.spent.load(Relaxed) as f64 / 1e6
    }

    /// The whole bill, aborted tasks included.
    fn total(&self) -> Option<f64> {
        self.prices.map(|_| self.spent())
    }

    /// One line of the run; a bench testing itself keeps quiet, CI reads these lines.
    fn say(&self, line: String) {
        if self.speaks() {
            println!("{line}");
        }
    }

    fn speaks(&self) -> bool {
        self.fake.is_none()
    }

    fn from_env() -> Option<Live> {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let (url, model, key) = (var("UQ_URL")?, var("UQ_MODEL")?, var("UQ_KEY")?);
        let mut p = ddc_ai::fake::profile();
        p.base_url = url;
        p.model = model;
        // `UQ_PROTOCOL=chat`: chat completions with a bearer key (gateways and the like)
        if var("UQ_PROTOCOL").as_deref() == Some("chat") {
            p.protocol = ddc_ai::Protocol::ChatCompletions;
            p.auth = match var("UQ_HEADER") {
                Some(name) => ddc_ai::AuthKind::Header { name },
                None => ddc_ai::AuthKind::Bearer,
            };
        } else {
            p.protocol = ddc_ai::Protocol::ContentBlocks;
            p.auth = ddc_ai::AuthKind::Header { name: var("UQ_HEADER").unwrap_or_else(|| "x-api-key".into()) };
        }
        p.extra_headers = var("UQ_HEADERS").unwrap_or_default().split(';')
            .filter_map(|h| h.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
            .collect();
        p.tool_calling = ddc_ai::ToolCalling::Native;
        p.images = true;
        p.context_tokens = 1_000_000;
        p.max_output_tokens = 32_000;
        let prices = var("UQ_PRICES").map(|v| {
            let n: Vec<f64> = v.split(',').map(|x| x.trim().parse().expect("UQ_PRICES")).collect();
            [n[0], n[1], n[2]]
        });
        assert!(cap_has_prices(prices, var("UQ_CAP").is_some()), "UQ_CAP needs UQ_PRICES with a price above zero");
        let cap = var("UQ_CAP").and_then(|v| v.parse().ok()).unwrap_or(f64::INFINITY);
        Some(Live { profile: p, key, prices, fake: None, cap, spent: Default::default(), estimated: Default::default() })
    }

    /// Dollars: cache writes at 1.25 times the input price, reads at their own share of it.
    fn cost(&self, input: u64, cache_read: u64, cache_write: u64, output: u64) -> Option<f64> {
        self.prices?;
        Some(call_cost(self.prices, [input, cache_read, cache_write, output]))
    }

    fn provider(&self) -> Arc<Recorder> {
        let host = ddc_ai::consent_key(&self.profile.base_url).ok();
        let guard = ddc_ai::EgressGuard { local_only: false, consented_host: host };
        let inner = self.fake.clone().unwrap_or_else(|| {
            ddc_ai::build_provider(&self.profile, Some(ddc_ai::Secret::new(self.key.clone())), guard)
                .unwrap_or_else(|e| panic!("the live provider: {e:?}"))
        });
        Arc::new(Recorder {
            inner,
            seen: Mutex::new(vec![]),
            tokens: Mutex::new(Tokens::default()),
            calls: Mutex::new(vec![]),
            last: Mutex::new(Default::default()),
            prices: self.prices,
            cap: self.cap,
            speaks: self.speaks(),
            spent: self.spent.clone(),
            estimated: self.estimated.clone(),
        })
    }
}

/// A live provider that keeps what was sent and counts the tokens.
struct Recorder {
    inner: Arc<dyn Provider>,
    seen: Mutex<Vec<Vec<Message>>>,
    tokens: Mutex<Tokens>,
    /// Per call: input, cache read, cache write, output.
    calls: Mutex<Vec<[u64; 4]>>,
    /// Text and finish reason of the last reply, for UQ_TRACE.
    last: Mutex<(String, String)>,
    prices: Option<[f64; 3]>,
    cap: f64,
    speaks: bool,
    spent: Arc<AtomicU64>,
    estimated: Arc<AtomicU64>,
}

/// The reason a request gets when the money cap does not let it start.
const AT_CAP: &str = "UQ_CAP reached";

fn stopped_at_cap(done: usize, planned: usize) -> String {
    format!("stopped at cap, {done} of {planned} tasks done")
}

/// Input tokens of a request, taken high: three bytes to a token, a flat figure per image.
fn input_upper(req: &ChatRequest<'_>) -> u64 {
    let (mut bytes, mut images) = (0usize, 0u64);
    for p in req.messages.iter().flat_map(|m| m.parts.iter()) {
        match p {
            Part::Text(s) => bytes += s.len(),
            Part::Image(_) => images += 1,
            Part::ToolCall { name, args, .. } => bytes += name.len() + args.to_string().len(),
            Part::ToolResult { content, images: i, .. } => {
                bytes += content.len();
                images += i.len() as u64;
            }
        }
    }
    bytes += req.tools.iter().map(|t| t.name.len() + t.description.len() + t.input_schema.to_string().len()).sum::<usize>();
    bytes as u64 / 3 + images * 2000
}

/// The dearest a request can cost: every input token written to the cache, and a full answer.
fn reserve(prices: Option<[f64; 3]>, input: u64, output: u64) -> f64 {
    call_cost(prices, [input, 0, input, output])
}

/// Whether the provider may have billed an answer that ended in `e`, its request having left.
fn may_be_billed(e: &ProviderError) -> bool {
    match e {
        ProviderError::Cancelled | ProviderError::Network(_) | ProviderError::Protocol(_) => true,
        ProviderError::Http { status, .. } => *status >= 500,
        _ => false,
    }
}

/// A cap on money only works when the prices are there and not all zero (cost would stay 0).
fn cap_has_prices(prices: Option<[f64; 3]>, cap_set: bool) -> bool {
    !cap_set || prices.is_some_and(|p| p[0] > 0.0 || p[1] > 0.0)
}

/// `u` is input, cache read, cache write, output. The providers here count cached tokens inside
/// the input; one that reports them apart (cached more than the input) is billed as it is.
fn call_cost(prices: Option<[f64; 3]>, u: [u64; 4]) -> f64 {
    let Some([pi, po, read]) = prices else { return 0.0 };
    let cached = u[1] + u[2];
    let plain = (if cached > u[0] { u[0] } else { u[0] - cached }) as f64;
    ((plain + u[1] as f64 * read + u[2] as f64 * 1.25) * pi + u[3] as f64 * po) / 1e6
}

impl Recorder {
    /// Adds one call's tokens (input, cache read, cache write, output) to the task and the bill.
    fn book(&self, one: [u64; 4]) {
        let mut t = self.tokens.lock().unwrap();
        t.input += one[0];
        t.cache_read += one[1];
        t.cache_write += one[2];
        t.output += one[3];
        self.calls.lock().unwrap().push(one);
        self.spent.fetch_add((call_cost(self.prices, one) * 1e6) as u64, Relaxed);
    }
}

impl Provider for Recorder {
    fn stream(&self, req: &ChatRequest<'_>, sink: &mut dyn FnMut(StreamEvent) -> Flow) -> Result<(), ProviderError> {
        // the dearest this call can get: all of its input and a full answer
        let (sent, longest) = (input_upper(req), u64::from(req.max_output_tokens));
        let worst = reserve(self.prices, sent, longest);
        if self.spent.load(Relaxed) as f64 / 1e6 + worst > self.cap {
            self.tokens.lock().unwrap().unanswered = Some(("cap", AT_CAP));
            return Err(ProviderError::Blocked(AT_CAP.into()));
        }
        self.seen.lock().unwrap().push(req.messages.to_vec());
        self.tokens.lock().unwrap().requests += 1;
        *self.last.lock().unwrap() = Default::default();
        let mut used = [0u64; 4];
        // set once the connection stands and the body leaves: before that nothing is billed
        let mut left = false;
        let r = self.inner.stream(req, &mut |e| {
            match &e {
                StreamEvent::TextDelta(t) => self.last.lock().unwrap().0.push_str(t),
                StreamEvent::Finish(f) => self.last.lock().unwrap().1 = format!("{f:?}"),
                _ => {}
            }
            left |= matches!(e, StreamEvent::Sent(_));
            if let StreamEvent::Usage(u) = &e {
                let one = [u.input_tokens, u.cache_read_tokens, u.cache_write_tokens, u.output_tokens];
                used = std::array::from_fn(|i| used[i] + one[i]);
                self.book(one);
            }
            sink(e)
        });
        if left && r.as_ref().err().is_some_and(may_be_billed) {
            // no full usage came: the whole request and a full answer are counted
            let rest = sent.saturating_sub(used[0]);
            self.book([rest, 0, rest, longest.saturating_sub(used[3])]);
            self.estimated.fetch_add(1, Relaxed);
        }
        // a retry that is answered clears an earlier failure; our own stop of an answer
        // (time, size, cancel) is the task's failure, not a request without an answer
        self.tokens.lock().unwrap().unanswered = r.as_ref().err().filter(|e| !matches!(e, ProviderError::Cancelled)).map(|e| {
            if self.speaks {
                eprintln!("UQ provider error: {e}");
            }
            let account = matches!(e, ProviderError::Auth | ProviderError::NoCredit(_) | ProviderError::KeyLimit(_));
            let what = if account { "the account was refused" } else { "a request failed" };
            (what, &*Box::leak(e.to_string().into_boxed_str()))
        });
        r
    }

    fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        self.inner.list_models()
    }
}

/// Every tool result once, in order, from the requests sent.
fn results_in(reqs: &[Vec<Message>]) -> Vec<(String, bool)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolResult { id, content, is_error, .. } = x {
            if seen.insert(id.clone()) {
                out.push((content.clone(), *is_error));
            }
        }
    }
    out
}

/// Per tool: calls, argument bytes, failed calls; each call once, from the requests sent.
fn args_by_tool(reqs: &[Vec<Message>]) -> Vec<(String, u64, u64, u64)> {
    let mut failed = std::collections::HashSet::new();
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolResult { id, is_error: true, .. } = x {
            failed.insert(id.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut by: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolCall { id, name, args } = x {
            if seen.insert(id.clone()) {
                let e = by.entry(name.clone()).or_default();
                e.0 += 1;
                e.1 += args.to_string().len() as u64;
                e.2 += u64::from(failed.contains(id));
            }
        }
    }
    by.into_iter().map(|(k, v)| (k, v.0, v.1, v.2)).collect()
}

/// With `UQ_REFUSED=<file>`: every refused call with its arguments and answer, one per line.
fn save_refused(case: &str, reqs: &[Vec<Message>]) {
    use std::io::Write;
    let Ok(path) = std::env::var("UQ_REFUSED") else { return };
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return };
    let mut refused: BTreeMap<String, String> = BTreeMap::new();
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolResult { id, content, is_error: true, .. } = x {
            refused.insert(id.clone(), content.clone());
        }
    }
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolCall { id, name, args } = x {
            if let Some(answer) = refused.remove(id) {
                let _ = writeln!(f, "{}", json!({"case": case, "tool": name, "args": args, "answer": answer}));
            }
        }
    }
}

/// With `UQ_TRACE=<file>`: every call of the turn with its arguments and answer, one per line.
fn save_trace(case: &str, reqs: &[Vec<Message>]) {
    use std::io::Write;
    let Ok(path) = std::env::var("UQ_TRACE") else { return };
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return };
    let mut answers: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolResult { id, content, is_error, .. } = x {
            answers.insert(id.clone(), (content.chars().take(600).collect(), *is_error));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for x in reqs.iter().flatten().flat_map(|m| m.parts.iter()) {
        if let Part::ToolCall { id, name, args } = x {
            if seen.insert(id.clone()) {
                let (answer, err) = answers.get(id).cloned().unwrap_or_default();
                let _ = writeln!(f, "{}", json!({"case": case, "tool": name, "args": args, "err": err, "answer": answer}));
            }
        }
    }
}

/// How long a live turn may run: `UQ_WAIT` seconds, else ten minutes.
fn live_wait() -> Duration {
    Duration::from_secs(std::env::var("UQ_WAIT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(600))
}

/// One live turn on `c.prompt`; the tool results and the tokens it took.
fn run_live(ed: &mut Editor, c: &Case, live: &Live) -> (UiSession, Vec<(String, bool)>, Tokens) {
    let rec = live.provider();
    let mut sc = cfg(ScriptedProvider::new(vec![]));
    sc.provider = rec.clone();
    sc.profile = live.profile.clone();
    // a live run offers only the universal editor tools, as the chat does by default
    ddc_ai::toolset::set_generator_tools(false);
    let mut s = UiSession::start(ed, sc, view_of(ed)).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    let view = view_of(ed);
    s.send_turn(ed, c.prompt.to_string(), view, Mode::Propose).unwrap();
    let idle = s.wait_idle(ed, live_wait());
    let results = results_in(&rec.seen.lock().unwrap());
    let mut tokens = *rec.tokens.lock().unwrap();
    tokens.args = Some(Box::leak(args_by_tool(&rec.seen.lock().unwrap()).into_boxed_slice()));
    save_refused(c.id, &rec.seen.lock().unwrap());
    save_trace(c.id, &rec.seen.lock().unwrap());
    if let Ok(path) = std::env::var("UQ_TRACE") {
        use std::io::Write;
        let (text, finish) = rec.last.lock().unwrap().clone();
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = writeln!(f, "{}", json!({"case": c.id, "tool": "_end", "finish": finish, "answer": text.chars().take(1500).collect::<String>()}));
        }
    }
    tokens.calls = Some(Box::leak(rec.calls.lock().unwrap().clone().into_boxed_slice()));
    assert!(idle, "the live turn did not finish: {}", s.idle_report());
    (s, results, tokens)
}

fn run_case(c: &Case, live: Option<&Live>) -> Score {
    let t = Instant::now();
    let mut pass: BTreeMap<&'static str, bool> = ORACLES.iter().map(|o| (*o, false)).collect();
    let mut why = vec![];
    let (mut ed, v) = fixtures::open(c.base);
    let errors_before = blocking_findings(&ed.model).unwrap_or(usize::MAX);
    let run_it = catch_unwind(AssertUnwindSafe(|| match live {
        Some(l) => run_live(&mut ed, c, l),
        None => {
            let (s, p) = run(&mut ed, calls_of(c, &v));
            (s, tool_results(&p), Tokens::default())
        }
    }));
    let (mut s, results, tokens) = match run_it {
        Ok(x) => x,
        Err(e) => {
            why.push(format!("session: {}", panic_text(&e)));
            return Score { pass, why, ms: t.elapsed().as_millis(), tokens: Tokens::default() };
        }
    };
    let refused: Vec<String> = results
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
    Score { pass, why, ms: t.elapsed().as_millis(), tokens }
}

/// The live ledger: `UQ_LEDGER`, else `bench/uq_ledger.jsonl` at the repo root.
fn live_ledger() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("UQ_LEDGER") {
        return p.into();
    }
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = here.ancestors().find(|d| d.join("Cargo.lock").is_file()).unwrap_or(here);
    root.join("bench").join("uq_ledger.jsonl")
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

/// A real task a person would give, scored live: each check is a SQL value that must fall in
/// `[lo, hi]` on the applied model. Only the editor's universal tools are offered.
struct Real {
    id: &'static str,
    area: &'static str,
    base: &'static str,
    prompt: &'static str,
    checks: &'static [(&'static str, &'static str, f64, f64)],
}

const BIG: f64 = 1e9;
/// Beams whose both ends sit within 0.3 m (plan) of a column, as a share of all beams.
const BEAMS_ON_COLS: &str = "SELECT CAST(count(*) AS REAL) / max(1, (SELECT count(*) FROM beam)) FROM beam b \
    WHERE EXISTS (SELECT 1 FROM col c WHERE abs(c.x-b.ax)<0.3 AND abs(c.y-b.ay)<0.3) \
    AND EXISTS (SELECT 1 FROM col c WHERE abs(c.x-b.bx)<0.3 AND abs(c.y-b.by)<0.3)";

/// Portal rafters meet at the ridge: a beam counts when one end sits on a column and the
/// other on a column or another beam's end.
const RAFTERS_ON_COLS: &str = "SELECT CAST(count(*) AS REAL) / max(1, (SELECT count(*) FROM beam)) FROM beam b     WHERE (EXISTS (SELECT 1 FROM col c WHERE abs(c.x-b.ax)<0.3 AND abs(c.y-b.ay)<0.3)        AND EXISTS (SELECT 1 FROM col c WHERE abs(c.x-b.bx)<0.3 AND abs(c.y-b.by)<0.3))     OR (EXISTS (SELECT 1 FROM col c WHERE (abs(c.x-b.ax)<0.3 AND abs(c.y-b.ay)<0.3) OR (abs(c.x-b.bx)<0.3 AND abs(c.y-b.by)<0.3))        AND EXISTS (SELECT 1 FROM beam o WHERE o.id<>b.id AND ((abs(o.ax-b.bx)<0.3 AND abs(o.ay-b.by)<0.3) OR (abs(o.bx-b.bx)<0.3 AND abs(o.by-b.by)<0.3)            OR (abs(o.ax-b.ax)<0.3 AND abs(o.ay-b.ay)<0.3) OR (abs(o.bx-b.ax)<0.3 AND abs(o.by-b.ay)<0.3))))";

const REAL_CASES: &[Real] = &[
    Real { id: "flat_70", area: "arch", base: "empty",
        prompt: "Design a 3-room flat of about 70 m2 with a kitchen and a bathroom: exterior and interior walls, doors between the rooms, an entrance door, windows, a floor slab, and named rooms.",
        checks: &[("rooms", "SELECT count(*) FROM room", 5.0, 9.0),
            ("area", "SELECT coalesce(sum(area),0) FROM room_qty", 55.0, 90.0),
            ("walls", "SELECT count(*) FROM wall", 6.0, BIG),
            ("doors", "SELECT count(*) FROM opening WHERE kind='door'", 4.0, BIG),
            ("windows", "SELECT count(*) FROM opening WHERE kind='window'", 3.0, BIG),
            ("floor", "SELECT count(*) FROM slab", 1.0, BIG),
            ("kitchen_bath", "SELECT count(*) FROM room WHERE lower(name) LIKE '%kitchen%' OR lower(name) LIKE '%bath%' OR name LIKE '%ухн%' OR name LIKE '%анузел%' OR name LIKE '%анная%'", 2.0, BIG)] },
    Real { id: "second_storey", area: "arch", base: "house",
        prompt: "Add a second storey on the Upper level that copies the ground floor plan: the same walls, the door and a floor slab under it.",
        checks: &[("upper_walls", "SELECT count(*) FROM wall w JOIN level l ON l.id=w.level WHERE l.name='Upper'", 4.0, 4.0),
            ("upper_openings", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level WHERE l.name='Upper'", 1.0, BIG),
            ("upper_slab", "SELECT count(*) FROM slab s JOIN level l ON l.id=s.level WHERE l.name='Upper'", 1.0, BIG),
            ("ground_kept", "SELECT count(*) FROM wall w JOIN level l ON l.id=w.level WHERE l.name<>'Upper'", 4.0, 4.0)] },
    Real { id: "doors_90", area: "edit", base: "flat",
        prompt: "Change all interior doors to 90 cm wide; leave the entrance door as it is.",
        checks: &[("interior_90", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='door' AND w.ay=w.by AND w.ay=3 AND abs(o.width-0.9)<1e-6", 2.0, 2.0),
            ("entrance_kept", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='door' AND w.ay=0 AND w.by=0 AND abs(o.width-1.0)<1e-6", 1.0, 1.0)] },
    Real { id: "sprinklers", area: "mep", base: "office",
        prompt: "Add ceiling sprinklers to the office floor, one per at most 12 m2, evenly spaced, at least 1 m from the walls.",
        checks: &[("count", "SELECT count(*) FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE lower(f.name||f.category) LIKE '%sprink%'", 20.0, 60.0),
            ("inside", "SELECT count(*) FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE lower(f.name||f.category) LIKE '%sprink%' AND (c.x<0.9 OR c.x>19.1 OR c.y<0.9 OR c.y>11.1)", 0.0, 0.0)] },
    Real { id: "washbasin_family", area: "family", base: "walls",
        prompt: "Make a washbasin family with three sizes: 500, 600 and 800 mm wide, and place the 600 one at (3, 1).",
        checks: &[("types", "SELECT max(n) FROM (SELECT count(*) n FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE lower(f.name) LIKE '%basin%' GROUP BY f.id)", 3.0, BIG),
            ("placed", "SELECT count(*) FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE lower(f.name) LIKE '%basin%'", 1.0, BIG)] },
    Real { id: "stair_opening", area: "arch", base: "house",
        prompt: "Add a floor slab on the Upper level over the whole house, a straight stair from the ground level up to Upper at (1, 1), and cut the opening in that slab above the stair.",
        checks: &[("stair", "SELECT count(*) FROM stair", 1.0, 1.0),
            ("slab", "SELECT count(*) FROM slab s JOIN level l ON l.id=s.level WHERE l.name='Upper'", 1.0, BIG),
            ("opening", "SELECT (SELECT count(*) FROM shaft) + (SELECT count(DISTINCT slab||'/'||ring) FROM slab_vertex WHERE ring>0)", 1.0, BIG)] },
    Real { id: "door_clearance", area: "check", base: "clear",
        prompt: "Check the door clearances and fix every door that is closer than 10 cm to the end of its wall.",
        checks: &[("clear", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.along<0.1-1e-6 OR o.along+o.width > sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay))-0.1+1e-6", 0.0, 0.0),
            ("kept", "SELECT count(*) FROM opening WHERE kind='door'", 2.0, 2.0)] },
    Real { id: "wall_schedule", area: "doc", base: "house",
        prompt: "Make a schedule of the walls grouped by type, with length and area.",
        checks: &[] },
    Real { id: "ceilings", area: "arch", base: "house",
        prompt: "Add rooms and a suspended ceiling at 2.7 m in every room of the ground floor.",
        checks: &[("ceilings", "SELECT count(*) FROM ceiling", 1.0, BIG), ("rooms", "SELECT count(*) FROM room", 1.0, BIG)] },
    Real { id: "gable_roof", area: "arch", base: "house",
        prompt: "Put a gable roof with a 35 degree slope and 0.4 m overhang over the house, on the Upper level.",
        checks: &[("roof", "SELECT count(*) FROM roof", 1.0, 2.0)] },
    Real { id: "window_each_side", area: "edit", base: "house",
        prompt: "Put one 1.2 m wide window with a 0.9 m sill into each exterior wall of the house.",
        checks: &[("windows", "SELECT count(*) FROM opening WHERE kind='window' AND abs(width-1.2)<1e-6", 4.0, 4.0),
            ("walls", "SELECT count(DISTINCT wall) FROM opening WHERE kind='window'", 4.0, 4.0)] },
    Real { id: "wall_heights", area: "edit", base: "house",
        prompt: "Set every wall of the house to 3.2 m high.",
        checks: &[("h", "SELECT count(*) FROM wall WHERE abs(height-3.2)>1e-6", 0.0, 0.0)] },
    Real { id: "partition", area: "arch", base: "house",
        prompt: "Split the house into two rooms with a partition wall at x = 4 and a door in it, and create the two rooms.",
        checks: &[("walls", "SELECT count(*) FROM wall", 5.0, 7.0), ("doors", "SELECT count(*) FROM opening WHERE kind='door'", 2.0, BIG),
            ("rooms", "SELECT count(*) FROM room", 2.0, 2.0)] },
    Real { id: "kitchen", area: "furnish", base: "house",
        prompt: "Furnish a kitchen along the north wall of the house: a sink, a fridge and a cooker.",
        checks: &[("items", "SELECT count(*) FROM comp", 3.0, BIG), ("north", "SELECT count(*) FROM comp WHERE y>4.5", 3.0, BIG)] },
    Real { id: "water", area: "mep", base: "mep",
        prompt: "Connect every plumbing fixture to the cold water supply from a riser at (8, 4).",
        checks: &[("runs", "SELECT count(*) FROM mep_run", 1.0, BIG)] },
    Real { id: "power", area: "mep", base: "mep",
        prompt: "Wire every socket to the distribution board.",
        checks: &[("circuits", "SELECT count(*) FROM elec_circuit", 1.0, BIG)] },
    Real { id: "terrace", area: "arch", base: "house",
        prompt: "Add a 3 m deep terrace slab along the whole south side of the house.",
        checks: &[("slab", "SELECT count(*) FROM slab", 1.0, BIG), ("south", "SELECT min(y) FROM slab_vertex", -3.1, -2.9)] },
    Real { id: "brick_walls", area: "type", base: "house",
        prompt: "Change all exterior walls to a 300 mm brick wall type.",
        checks: &[("typed", "SELECT count(*) FROM wall w WHERE (SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype=w.wtype) BETWEEN 0.29 AND 0.31", 4.0, 4.0),
            ("brick", "SELECT count(*) FROM wall w WHERE EXISTS (SELECT 1 FROM wall_type_layer l WHERE l.wtype=w.wtype AND lower(l.material) LIKE '%brick%')", 4.0, 4.0)] },
    Real { id: "third_level", area: "arch", base: "house",
        prompt: "Add a third level 3 m above Upper, named Roof, and raise the walls' height so the house reaches it.",
        checks: &[("levels", "SELECT count(*) FROM level", 3.0, 3.0), ("roof_level", "SELECT count(*) FROM level WHERE abs(elevation-6.0)<1e-6", 1.0, 1.0)] },
    Real { id: "steel_portal_hall", area: "struct", base: "empty",
        prompt: "Build a steel portal-frame hall 24 x 48 m: frames every 6 m with columns and rafters, eave height 6 m, wall and roof bracing in the end bays, and connections at the joints.",
        checks: &[("cols", "SELECT count(*) FROM col", 18.0, 40.0), ("rafters", "SELECT count(*) FROM beam", 9.0, BIG),
            ("braces", "SELECT count(*) FROM brace", 4.0, BIG), ("conns", "SELECT count(*) FROM steel_conn", 1.0, BIG),
            ("span", "SELECT max(max(x),0)-min(x) FROM col", 23.5, 48.5), ("on_cols", RAFTERS_ON_COLS, 0.5, 1.0)] },
    Real { id: "steel_office", area: "struct", base: "empty",
        prompt: "Build a 3-storey steel frame office, 3.6 m storeys, on a 7.5 x 6 m grid of 4 x 3 bays: grid, columns, primary beams on every level and floor slabs.",
        checks: &[("levels", "SELECT count(*) FROM level", 3.0, BIG), ("grids", "SELECT count(*) FROM grid", 7.0, BIG),
            ("cols", "SELECT count(*) FROM col", 20.0, BIG), ("beams", "SELECT count(*) FROM beam", 30.0, BIG),
            ("slabs", "SELECT count(*) FROM slab", 2.0, BIG), ("on_cols", BEAMS_ON_COLS, 0.7, 1.0)] },
    Real { id: "timber_house", area: "struct", base: "empty",
        prompt: "Frame a 8 x 6 m one-storey timber house: wall studs at 600 mm, floor joists at 400 mm and roof rafters at 600 mm, all in timber sections.",
        checks: &[("members", "SELECT (SELECT count(*) FROM col) + (SELECT count(*) FROM beam)", 40.0, BIG),
            ("timber", "SELECT count(*) FROM member_type WHERE lower(material) LIKE '%timber%' OR lower(material) LIKE '%wood%' OR lower(material) LIKE '%softwood%'", 1.0, BIG)] },
    Real { id: "clt_building", area: "struct", base: "empty",
        prompt: "Build a 4-storey CLT building 12 x 18 m: 3 m storeys, CLT walls (120 mm) around each floor and CLT floor slabs (200 mm).",
        checks: &[("levels", "SELECT count(*) FROM level", 4.0, BIG), ("walls", "SELECT count(*) FROM wall", 16.0, BIG),
            ("slabs", "SELECT count(*) FROM slab", 3.0, BIG),
            ("clt", "SELECT count(*) FROM wall_type_layer WHERE lower(material) LIKE '%clt%' OR lower(material) LIKE '%timber%'", 1.0, BIG)] },
    Real { id: "roof_trusses", area: "struct", base: "walls",
        prompt: "Make a roof truss for a 10 m span and place it every 1.2 m along the hall from y = 0 to y = 6, on top of the walls at 3 m.",
        checks: &[("trusses", "SELECT (SELECT count(*) FROM truss) + (SELECT count(*) FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE lower(f.name||f.category) LIKE '%truss%')", 5.0, 7.0)] },
    Real { id: "conn_end_plates", area: "conn", base: "empty",
        prompt: "In a steel frame of 4 columns at (0, 0), (6, 0), (6, 5) and (0, 5), 4 m high, with beams between the column tops, connect every beam to its columns with bolted end plates.",
        checks: &[("cols", "SELECT count(*) FROM col", 4.0, 4.0), ("beams", "SELECT count(*) FROM beam", 4.0, BIG),
            ("conns", "SELECT count(*) FROM steel_conn", 8.0, BIG), ("parts", "SELECT count(*) FROM steel_conn_part", 8.0, BIG)] },
    Real { id: "conn_timber_deck", area: "conn", base: "empty",
        prompt: "Build a timber deck 4 x 3 m: posts at the corners and at mid-length, beams on the posts, and connect each beam to its posts with steel brackets and screws.",
        checks: &[("posts", "SELECT count(*) FROM col", 6.0, BIG), ("beams", "SELECT count(*) FROM beam", 2.0, BIG),
            ("conns", "SELECT count(*) FROM steel_conn", 4.0, BIG), ("on_cols", BEAMS_ON_COLS, 0.7, 1.0)] },
    Real { id: "conn_foot_plates", area: "conn", base: "empty",
        prompt: "Place 6 steel columns on a 6 x 5 m grid (3 x 2), 5 m high, each on a foot plate with four anchor bolts, on pad footings.",
        checks: &[("cols", "SELECT count(*) FROM col", 6.0, 6.0),
            ("bases", "SELECT count(*) FROM steel_conn WHERE lower(kind) LIKE '%base%'", 6.0, BIG),
            ("footings", "SELECT count(*) FROM iso_footing", 6.0, BIG)] },
    Real { id: "conn_concrete_dowels", area: "conn", base: "empty",
        prompt: "Make a concrete frame of 4 columns 400 x 400 mm at (0, 0), (6, 0), (6, 5), (0, 5), 3.5 m high, with 300 x 500 mm beams on top, and reinforce each beam-column joint with dowel bars.",
        checks: &[("cols", "SELECT count(*) FROM col", 4.0, 4.0), ("beams", "SELECT count(*) FROM beam", 4.0, BIG),
            ("dowel_seats", "SELECT count(*) FROM steel_conn WHERE lower(kind) LIKE '%dowel%'", 4.0, BIG),
            ("on_cols", BEAMS_ON_COLS, 0.7, 1.0)] },
    // edits of an existing model; each has a reference solution in SOLUTIONS that CI proves
    Real { id: "move_partition", area: "edit", base: "flat",
        prompt: "Move the wall between the rooms 0.5 m north, keeping both of its doors.",
        checks: &[("moved", "SELECT count(*) FROM wall WHERE abs(ay-3.5)<1e-6 AND abs(by-3.5)<1e-6", 1.0, 1.0),
            ("doors_kept", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE abs(w.ay-3.5)<1e-6 AND o.kind='door'", 2.0, 2.0),
            ("walls", "SELECT count(*) FROM wall", 5.0, 5.0)] },
    Real { id: "drop_right_door", area: "edit", base: "flat",
        prompt: "Remove the right-hand door of the wall between the rooms; keep the other doors.",
        checks: &[("left_kept", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=3 AND abs(o.along-1.0)<1e-6", 1.0, 1.0),
            ("right_gone", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=3 AND abs(o.along-5.0)<1e-6", 0.0, 0.0),
            ("entrance_kept", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=0 AND w.by=0", 1.0, 1.0)] },
    Real { id: "slide_door", area: "edit", base: "flat",
        prompt: "Slide the left door of the wall between the rooms 1 m to the east.",
        checks: &[("slid", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=3 AND abs(o.along-2.0)<1e-6", 1.0, 1.0),
            ("other_kept", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=3 AND abs(o.along-5.0)<1e-6", 1.0, 1.0)] },
    Real { id: "wider_entrance", area: "edit", base: "flat",
        prompt: "Make the entrance door 1.2 m wide, keeping its centre where it is.",
        checks: &[("width", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=0 AND w.by=0 AND abs(o.width-1.2)<1e-6", 1.0, 1.0),
            ("centre", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=0 AND w.by=0 AND abs(o.along+o.width/2-2.5)<1e-6", 1.0, 1.0),
            ("inner_kept", "SELECT count(*) FROM opening WHERE abs(width-0.8)<1e-6", 2.0, 2.0)] },
    Real { id: "open_plan", area: "edit", base: "flat",
        prompt: "Take out the wall between the rooms together with its doors, to make one open space.",
        checks: &[("walls", "SELECT count(*) FROM wall", 4.0, 4.0), ("doors", "SELECT count(*) FROM opening", 1.0, 1.0),
            ("outer_kept", "SELECT count(*) FROM wall WHERE NOT (ay=3 AND by=3)", 4.0, 4.0)] },
    Real { id: "partition_type", area: "edit", base: "flat",
        prompt: "Give the wall between the rooms a new 100 mm gypsum partition type; leave the outer walls as they are.",
        checks: &[("thin", "SELECT count(*) FROM wall w WHERE w.ay=3 AND w.by=3 AND (SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype=w.wtype) BETWEEN 0.099 AND 0.101", 1.0, 1.0),
            ("outer_kept", "SELECT count(*) FROM wall w WHERE NOT (w.ay=3 AND w.by=3) AND w.wtype=(SELECT min(wtype) FROM wall)", 4.0, 4.0)] },
    // renovation of the flat: demolition phase, new openings in an outer wall, a room split
    Real { id: "renov_demolish", area: "edit", base: "flat",
        prompt: "This is a renovation: the wall between the rooms is torn out in the New construction phase: mark it demolished there, but keep it in the model.",
        checks: &[("kept", "SELECT count(*) FROM wall", 5.0, 5.0),
            ("demolished", "SELECT count(*) FROM elem_phase p JOIN wall w ON p.ref=w.id WHERE p.kind='wall' AND w.ay=3 AND w.by=3 AND p.demolished=(SELECT id FROM phase WHERE name='New construction')", 1.0, 1.0),
            ("outer_kept", "SELECT count(*) FROM elem_phase p JOIN wall w ON p.ref=w.id WHERE p.kind='wall' AND NOT (w.ay=3 AND w.by=3) AND p.demolished IS NOT NULL", 0.0, 0.0)] },
    Real { id: "renov_north_windows", area: "edit", base: "flat",
        prompt: "Cut two new 1.2 m wide windows with a 0.9 m sill into the north outer wall (y = 6), centred 2 m and 6 m from its west end.",
        checks: &[("windows", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=6 AND w.by=6 AND o.kind='window' AND abs(o.width-1.2)<1e-6", 2.0, 2.0),
            ("centres", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=6 AND w.by=6 AND (abs(abs(o.along+o.width/2-w.ax)-2)<0.05 OR abs(abs(o.along+o.width/2-w.ax)-6)<0.05 OR abs(o.along+o.width/2-2)<0.05 OR abs(o.along+o.width/2-6)<0.05)", 2.0, 2.0),
            ("doors_kept", "SELECT count(*) FROM opening WHERE kind='door'", 3.0, 3.0)] },
    Real { id: "renov_split_room", area: "edit", base: "flat",
        prompt: "Split the north room into two: a new wall at x = 4 from the wall between the rooms up to the north wall, with a 0.8 m door in it.",
        checks: &[("walls", "SELECT count(*) FROM wall", 6.0, 6.0),
            ("new_wall", "SELECT count(*) FROM wall WHERE abs(ax-4)<0.05 AND abs(bx-4)<0.05 AND min(ay,by) BETWEEN 2.8 AND 3.2 AND max(ay,by) BETWEEN 5.8 AND 6.2", 1.0, 1.0),
            ("door", "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE abs(w.ax-4)<0.05 AND abs(w.bx-4)<0.05 AND abs(o.width-0.8)<1e-6", 1.0, 1.0)] },
    Real { id: "second_partition", area: "edit", base: "flat",
        prompt: "Add a second wall parallel to the wall between the rooms, 1.5 m south of it.",
        checks: &[("added", "SELECT count(*) FROM wall WHERE abs(ay-1.5)<1e-6 AND abs(by-1.5)<1e-6", 1.0, 1.0),
            ("walls", "SELECT count(*) FROM wall", 6.0, 6.0)] },
    Real { id: "turn_flat", area: "edit", base: "flat",
        prompt: "Rotate the whole flat 90 degrees counter-clockwise about the point (0, 0).",
        checks: &[("west", "SELECT count(*) FROM wall WHERE max(ax,bx) > 1e-6", 0.0, 0.0),
            ("north", "SELECT count(*) FROM wall WHERE min(ay,by) < -1e-6", 0.0, 0.0),
            ("kept", "SELECT (SELECT count(*) FROM wall) * 10 + (SELECT count(*) FROM opening)", 53.0, 53.0)] },
    Real { id: "twin_flat", area: "edit", base: "flat",
        prompt: "Make a mirrored twin of the flat to the east, mirrored about the line x = 9.",
        checks: &[("walls", "SELECT count(*) FROM wall", 10.0, 10.0), ("openings", "SELECT count(*) FROM opening", 6.0, 6.0),
            ("east", "SELECT count(*) FROM wall WHERE min(ax,bx) > 10-1e-6", 5.0, 5.0)] },
    Real { id: "raise_upper", area: "edit", base: "house",
        prompt: "Raise the Upper level to 3.3 m.",
        checks: &[("raised", "SELECT count(*) FROM level WHERE name='Upper' AND abs(elevation-3.3)<1e-6", 1.0, 1.0)] },
    Real { id: "rename_upper", area: "edit", base: "house",
        prompt: "Rename the Upper level to First floor.",
        checks: &[("renamed", "SELECT count(*) FROM level WHERE name='First floor'", 1.0, 1.0),
            ("old_gone", "SELECT count(*) FROM level WHERE name='Upper'", 0.0, 0.0)] },
    // construction realism: storeys with stairs, MEP runs, quantities for an ERP estimate
    Real { id: "resi_4storey", area: "arch", base: "empty",
        prompt: "Build a 4-storey residential block 18 x 12 m with 3 m storeys: exterior walls on every storey, a floor slab on each level above the ground, and a straight stair from each level to the next in a stair core at (14, 2), with an opening in every slab above a stair.",
        checks: &[("levels", "SELECT count(*) FROM level", 4.0, BIG), ("walls", "SELECT count(*) FROM wall", 16.0, BIG),
            ("stairs", "SELECT count(*) FROM stair", 3.0, BIG), ("slabs", "SELECT count(*) FROM slab", 3.0, BIG),
            ("stacked", "SELECT count(DISTINCT level) FROM stair", 3.0, BIG),
            ("openings", "SELECT (SELECT count(*) FROM shaft) + (SELECT count(DISTINCT slab||'/'||ring) FROM slab_vertex WHERE ring>0)", 3.0, BIG)] },
    Real { id: "duct_main", area: "mep", base: "empty",
        prompt: "Add a supply air system: a 500 x 300 mm main duct at 2.8 m from (0, 5) to (24, 5), and four 250 x 200 mm branch ducts from the main at x = 4, 10, 16 and 22 running to y = 10.",
        checks: &[("runs", "SELECT count(*) FROM mep_run", 5.0, BIG), ("rect", "SELECT count(*) FROM mep_run WHERE w > 0 AND h > 0", 5.0, BIG)] },
    Real { id: "drain_slope", area: "mep", base: "mep",
        prompt: "Drain every plumbing fixture to a 110 mm soil stack at (8, 4), with the drain pipes falling 2 % toward the stack.",
        checks: &[("runs", "SELECT count(*) FROM mep_run", 2.0, BIG), ("sloped", "SELECT count(*) FROM mep_run WHERE slope > 0 OR points LIKE '% -%'", 1.0, BIG)] },
    Real { id: "qty_export", area: "doc", base: "house",
        prompt: "Export the wall quantities for our ERP cost estimate as an XLSX file: type, count, length, area and volume, grouped by type.",
        checks: &[] },
];

/// Reference solutions of the edit tasks, as calls; `{q:SQL}` is the first value the query gives
/// on the task's base, `INNER` the query of the flat's wall between the rooms. They prove each edit task can be done with the offered tools.
const SOLUTIONS: &[(&str, &str)] = &[
    ("doors_90", r#"[["update_elements",{"title":"90 cm","target":{"refs":["door:{q:SELECT id FROM opening WHERE wall=(INNER) ORDER BY along LIMIT 1}","door:{q:SELECT id FROM opening WHERE wall=(INNER) ORDER BY along DESC LIMIT 1}"]},"set":{"width":0.9}}]]"#),
    ("window_each_side", r#"[["create_elements",{"title":"Windows","cat":"window","items":[
        {"wall":"wall:{q:SELECT id FROM wall ORDER BY id LIMIT 1}","along":5.0,"width":1.2,"sill":0.9},
        {"wall":"wall:{q:SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 1}","along":2.0,"width":1.2,"sill":0.9},
        {"wall":"wall:{q:SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 2}","along":2.0,"width":1.2,"sill":0.9},
        {"wall":"wall:{q:SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 3}","along":2.0,"width":1.2,"sill":0.9}]}]]"#),
    ("wall_heights", r#"[["update_elements",{"title":"3.2 m","target":{"filter":"category=wall"},"set":{"height":3.2}}]]"#),
    ("move_partition", r#"[["move_elements",{"title":"North","target":{"refs":["wall:{q:INNER}"]},"by":[0.0,0.5]}]]"#),
    ("drop_right_door", r#"[["delete_elements",{"title":"Door","target":{"refs":["door:{q:SELECT id FROM opening WHERE wall=(INNER) ORDER BY along DESC LIMIT 1}"]}}]]"#),
    ("slide_door", r#"[["move_elements",{"title":"East","target":{"refs":["door:{q:SELECT id FROM opening WHERE wall=(INNER) ORDER BY along LIMIT 1}"]},"by":[1.0,0.0]}]]"#),
    ("wider_entrance", r#"[["update_elements",{"title":"1.2 m","target":{"refs":["door:{q:SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=0 AND w.by=0}"]},"set":{"width":1.2}}],
        ["move_elements",{"title":"Centre","target":{"refs":["door:{q:SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.ay=0 AND w.by=0}"]},"by":[-0.1,0.0]}]]"#),
    ("open_plan", r#"[["delete_elements",{"title":"Open","target":{"refs":["wall:{q:INNER}"]}}]]"#),
    ("partition_type", r#"[["create_type",{"title":"Type","cat":"wall","name":"Gypsum partition 100 mm","fields":{"layers":[{"material":"Gypsum","thickness":0.1}]}}],
        ["replace_type",{"title":"Retype","target":{"refs":["wall:{q:INNER}"]},"to":"wall_type:n1"}]]"#),
    ("renov_demolish", r#"[["demolish_elements",{"title":"Demolish","target":{"refs":["wall:{q:INNER}"]},"phase":"New construction"}]]"#),
    ("renov_north_windows", r#"[["create_elements",{"title":"Windows","cat":"window","items":[
        {"wall":"wall:{q:SELECT id FROM wall WHERE ay=6 AND by=6}","along":1.4,"width":1.2,"sill":0.9},
        {"wall":"wall:{q:SELECT id FROM wall WHERE ay=6 AND by=6}","along":5.4,"width":1.2,"sill":0.9}]}]]"#),
    ("renov_split_room", r#"[["create_elements",{"title":"Wall","cat":"wall","items":[{"a":[4.0,3.0],"b":[4.0,6.0]}]}],
        ["create_elements",{"title":"Door","cat":"door","items":[{"wall":"wall:n1","along":1.0,"width":0.8}]}]]"#),
    ("second_partition", r#"[["offset_wall",{"title":"Offset","target":{"refs":["wall:{q:INNER}"]},"distance":1.5,"side":"right"}]]"#),
    ("turn_flat", r#"[["rotate_elements",{"title":"Turn","target":{"all":true},"center":[0.0,0.0],"angle":90.0}]]"#),
    ("twin_flat", r#"[["mirror_elements",{"title":"Twin","target":{"all":true},"a":[9.0,0.0],"b":[9.0,6.0],"copy":true}]]"#),
    ("raise_upper", r#"[["edit_level",{"title":"Raise","level":"level:{q:SELECT id FROM level WHERE name='Upper'}","elevation":3.3}]]"#),
    ("rename_upper", r#"[["edit_level",{"title":"Rename","level":"level:{q:SELECT id FROM level WHERE name='Upper'}","name":"First floor"}]]"#),
];

/// The calls of a reference solution with each `{q:SQL}` replaced by its value on `m`.
fn fill(text: &str, m: &Model) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text.replace("INNER", "SELECT id FROM wall WHERE ay=3 AND by=3");
    while let Some(i) = rest.find("{q:") {
        let j = rest[i..].find('}').ok_or("unclosed {q:")? + i;
        let v: i64 = m.sql().query_row(&rest[i + 3..j], [], |r| r.get(0)).map_err(|e| format!("{}: {e}", &rest[i + 3..j]))?;
        out.push_str(&rest[..i]);
        out.push_str(&v.to_string());
        rest = rest[j + 1..].to_string();
    }
    out.push_str(&rest);
    Ok(out)
}

/// Runs a reference solution on the task's base as the chat would: every call taken, Apply
/// clean and undoable, no new blocking finding, every check in range.
fn solve(c: &Real, calls: &str) -> Result<(), String> {
    let (mut ed, _) = real_base(c.base);
    let errors_before = blocking_findings(&ed.model).unwrap_or(usize::MAX);
    let text = fill(calls, &ed.model)?;
    let list: Vec<(String, J)> = serde_json::from_str(&text).map_err(|e| format!("calls: {e}"))?;
    let (mut s, p) = run(&mut ed, list.into_iter().map(|(n, a)| tool(&n, a)).collect());
    let refused: Vec<String> = tool_results(&p).into_iter().filter(|r| r.1).map(|r| r.0.chars().take(200).collect()).collect();
    if !refused.is_empty() {
        return Err(format!("refused: {refused:?}"));
    }
    apply(&mut s, &mut ed)?;
    match blocking_findings(&ed.model) {
        Ok(n) if n <= errors_before => {}
        Ok(n) => return Err(format!("{} new blocking findings", n - errors_before)),
        Err(e) => return Err(e),
    }
    let mut bad = vec![];
    for (name, sql, lo, hi) in c.checks {
        match q(&ed.model, sql) {
            Ok(v) if v >= *lo - 1e-9 && v <= *hi + 1e-9 => {}
            Ok(v) => bad.push(format!("{name} = {v}, want {lo}..{hi}")),
            Err(e) => bad.push(format!("{name}: {e}")),
        }
    }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
}

/// Extra fixtures of the real tasks; the rest come from `fixtures::open`.
fn real_base(base: &str) -> (Editor, Vars) {
    let mut ed;
    match base {
        "empty" => ed = Editor::new_in_memory().unwrap(),
        "flat" | "clear" => {
            let (e, _) = fixtures::open("house");
            ed = e;
            let lv = ed.level;
            let walls: Vec<i64> = {
                let m = &ed.model;
                let mut st = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
                st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
            };
            if base == "flat" {
                let door = |along, width| ddc_model::OpeningSpec { along, width, sill: 0.0, height: 2.1, kind: "door".into() };
                let mut e = Editor::new_in_memory().unwrap();
                let lv = e.level;
                let p = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
                let outer: Vec<i64> = (0..4).map(|i| add_wall(&mut e, lv, p[i], p[(i + 1) % 4])).collect();
                e.model.add_opening(outer[0], &door(2.0, 1.0)).unwrap();
                let inner = add_wall(&mut e, lv, (0.0, 3.0), (8.0, 3.0));
                for along in [1.0, 5.0] {
                    e.model.add_opening(inner, &door(along, 0.8)).unwrap();
                }
                ed = e;
                ed.reload().unwrap();
            } else {
                add_door(&mut ed, walls[1], 0.02);
            }
        }
        "office" => {
            ed = Editor::new_in_memory().unwrap();
            let lv = ed.level;
            let p = [(0.0, 0.0), (20.0, 0.0), (20.0, 12.0), (0.0, 12.0)];
            for i in 0..4 {
                add_wall(&mut ed, lv, p[i], p[(i + 1) % 4]);
            }
        }
        b => return fixtures::open(b),
    }
    (ed, Vars::new())
}

fn run_real(c: &Real, live: &Live) -> Score {
    let t = Instant::now();
    let mut pass: BTreeMap<&'static str, bool> = BTreeMap::new();
    let mut why = vec![];
    let (mut ed, _) = real_base(c.base);
    let errors_before = blocking_findings(&ed.model).unwrap_or(usize::MAX);
    let fake = Case { id: c.id, area: c.area, base: c.base, prompt: c.prompt, calls: "[]", ifc: None, intent: |_, _| Ok(()) };
    let (mut s, results, tokens) = match catch_unwind(AssertUnwindSafe(|| run_live(&mut ed, &fake, live))) {
        Ok(x) => x,
        Err(e) => {
            why.push(format!("session: {}", panic_text(&e)));
            for k in ["calls", "apply", "checks"] {
                pass.insert(k, false);
            }
            for ch in c.checks {
                pass.insert(ch.0, false);
            }
            return Score { pass, why, ms: t.elapsed().as_millis(), tokens: Tokens::default() };
        }
    };
    let refused: Vec<String> = results.into_iter().filter(|r| r.1).map(|r| r.0.chars().take(200).collect()).collect();
    pass.insert("calls", refused.is_empty());
    if !refused.is_empty() {
        why.push(format!("calls: {refused:?}"));
    }
    // a schedule opens as a table: it changes no model, so there is no plan to apply
    if c.id == "wall_schedule" {
        let made = s.drain_events().into_iter().rev().find_map(|e| match e {
            ddc_app::ai::UiEvent::ScheduleMade(m) => Some(m),
            _ => None,
        });
        let walls = count(&ed.model, "wall") as usize;
        // no chosen columns means all of them
        let has = |k: &str| made.as_ref().map_or(false, |m| m.preset.columns.is_empty() || m.preset.columns.iter().any(|x| x == k));
        let walls_listed = made.as_ref().map_or(false, |m| m.preset.cat == ddc_app::schedule::Cat::Walls);
        pass.insert("walls_listed", walls_listed);
        pass.insert("columns", has("type") && has("len") && (has("side") || has("plan")));
        pass.insert("grouped", made.as_ref().map_or(false, |m| m.preset.group.iter().any(|g| g == "type")));
        pass.insert("row_count", walls_listed && made.as_ref().map_or(false, |m| m.rows == walls));
        why.push(format!("schedule: {made:?}").chars().take(240).collect());
        return Score { pass, why, ms: t.elapsed().as_millis(), tokens };
    }
    // an export is offered as a card: it changes no model
    if c.id == "qty_export" {
        let offer = s.drain_events().into_iter().rev().find_map(|e| match e {
            ddc_app::ai::UiEvent::ExportOffer { cat, columns, group, opts, .. } => Some((cat, columns, group, format!("{opts:?}"))),
            _ => None,
        });
        let has = |k: &str| offer.as_ref().map_or(false, |o| o.1.iter().any(|x| x.contains(k)));
        pass.insert("offered", offer.is_some());
        pass.insert("walls", offer.as_ref().map_or(false, |o| o.0.to_lowercase().contains("wall")));
        pass.insert("area_volume", (has("area") || has("side")) && has("vol"));
        // grouped by type as the card's group or the preset's group_by
        pass.insert("grouped", offer.as_ref().map_or(false, |o| o.2.as_deref() == Some("type") || o.3.contains("group: [\"type\"")));
        why.push(format!("export: {offer:?}").chars().take(240).collect());
        return Score { pass, why, ms: t.elapsed().as_millis(), tokens };
    }
    let applied = match catch_unwind(AssertUnwindSafe(|| apply(&mut s, &mut ed))) {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            why.push(format!("apply: {e}"));
            false
        }
        Err(e) => {
            why.push(format!("apply: {}", panic_text(&e)));
            false
        }
    };
    pass.insert("apply", applied);
    let clean = applied && matches!(blocking_findings(&ed.model), Ok(n) if n <= errors_before);
    pass.insert("checks", clean);
    for (name, sql, lo, hi) in c.checks {
        let ok = applied
            && match q(&ed.model, sql) {
                Ok(v) if v >= *lo - 1e-9 && v <= *hi + 1e-9 => true,
                Ok(v) => {
                    why.push(format!("{name} = {v}, want {lo}..{hi}"));
                    false
                }
                Err(e) => {
                    why.push(format!("{name}: {e}"));
                    false
                }
            };
        pass.insert(name, ok);
    }
    if applied {
        if let Ok(dir) = std::env::var("UQ_MODELS") {
            let _ = std::fs::create_dir_all(&dir);
            let _ = ed.model.snapshot_to(std::path::Path::new(&format!("{dir}/{}.db", c.id)));
        }
        shots(&ed, c.id);
    }
    drop(s);
    Score { pass, why, ms: t.elapsed().as_millis(), tokens }
}

/// With `UQ_SHOTS=<dir>`: `<id>_<label>_plan.png` and `<id>_<label>_3d.png` of the applied model.
fn shots(ed: &Editor, id: &str) {
    use ddc_app::ai::{render_off, render_req};
    let Ok(dir) = std::env::var("UQ_SHOTS") else { return };
    let label = std::env::var("UQ_LABEL").unwrap_or_else(|_| "run".into());
    let _ = std::fs::create_dir_all(&dir);
    let save = |kind: &str, img: Result<ddc_ai::ImageData, String>| match img {
        Ok(i) => {
            let _ = std::fs::write(format!("{dir}/{id}_{label}_{kind}.png"), i.bytes.as_slice());
        }
        Err(e) => println!("UQ shot {id} {kind}: {e}"),
    };
    let units = ed.tool.units;
    let plan = render_req::PlanReq { level: ed.level, region: None, scale: 100.0 };
    save("plan", render_off::plan(ed, units, &plan).map(|o| o.out.image));
    let v = render_req::Render3d { target: render_req::Target::All, yaw: Some(35.0), pitch: Some(30.0), ortho: false, max_px: 900, picture: None };
    save("3d", render_off::view3d(ed, units, &v).map(|o| o.out.image));
}

/// The live bench over the real tasks: one ledger line per run.
fn real_bench(live: &Live, at: u64, rev: &str, only: &[String], path: std::path::PathBuf) {
    let t = Instant::now();
    let (mut got, mut max, mut errors, mut steps) = (0usize, 0usize, 0usize, 0u64);
    let mut sum = Tokens::default();
    let mut areas: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    // tasks with every check passed, per area: the success rate the bench publishes
    let mut solved: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut runs = vec![];
    let picked: Vec<&Real> = REAL_CASES.iter().filter(|c| only.is_empty() || only.iter().any(|o| o == c.id)).collect();
    let (mut capped, mut refused) = (None, None);
    for c in &picked {
        if live.spent() >= live.cap {
            capped = Some(stopped_at_cap(runs.len(), picked.len()));
            break;
        }
        let sc = run_real(c, live);
        let tk = sc.tokens;
        if let Some((what, e)) = tk.unanswered {
            sum.input += tk.input;
            sum.cache_read += tk.cache_read;
            sum.cache_write += tk.cache_write;
            sum.output += tk.output;
            if e == AT_CAP {
                capped = Some(stopped_at_cap(runs.len(), picked.len()));
            } else {
                refused = Some(format!("{what} at {}: {e}", c.id));
            }
            break;
        }
        let n = sc.pass.values().filter(|p| **p).count();
        got += n;
        max += sc.pass.len();
        let a = areas.entry(c.area).or_default();
        a.0 += n;
        a.1 += sc.pass.len();
        let t = solved.entry(c.area).or_default();
        t.0 += usize::from(n == sc.pass.len());
        t.1 += 1;
        errors += usize::from(!sc.pass["calls"]);
        steps += tk.requests;
        sum.input += tk.input;
        sum.cache_read += tk.cache_read;
        sum.cache_write += tk.cache_write;
        sum.output += tk.output;
        sum.requests += tk.requests;
        let cost = live.cost(tk.input, tk.cache_read, tk.cache_write, tk.output);
        let failed: Vec<&str> = sc.pass.iter().filter(|p| !*p.1).map(|p| *p.0).collect();
        live.say(format!("UQ {:<20} {:<7} {n}/{} steps {} out {} ${:.3} {:>6} ms fail {failed:?} {:?}", c.id, c.area, sc.pass.len(), tk.requests, tk.output, cost.unwrap_or(0.0), sc.ms, sc.why));
        let why: Vec<String> = sc.why.iter().map(|w| w.chars().take(240).collect()).collect();
        runs.push(json!({"id": c.id, "area": c.area, "score": n, "max": sc.pass.len(), "fail": failed, "why": why,
            "ms": sc.ms, "steps": tk.requests, "in": tk.input, "cache_read": tk.cache_read,
            "cache_write": tk.cache_write, "out": tk.output, "cost": cost, "calls": tk.calls.unwrap_or(&[]), "args": tk.args.unwrap_or(&[])}));
    }
    let (cost, estimated) = (live.total(), live.estimated.load(Relaxed));
    let by_area: BTreeMap<&str, String> = areas.iter().map(|(k, v)| (*k, format!("{}/{}", v.0, v.1))).collect();
    let solved: BTreeMap<&str, String> = solved.iter().map(|(k, v)| (*k, format!("{}/{}", v.0, v.1))).collect();
    let end = capped.clone().or_else(|| refused.clone());
    live.say(format!(
        "UQ LIVE {} {got}/{max} {by_area:?} solved {solved:?} tool-error cases {errors} steps {steps} in {} cache_read {} out {} cost ${:.3} ({estimated} calls estimated) {}",
        live.profile.model, sum.input, sum.cache_read, sum.output, cost.unwrap_or(0.0), end.as_deref().unwrap_or_default()
    ));
    let runs_is_empty = runs.is_empty();
    let line = json!({"at": at, "rev": rev, "set": "real", "provider": "live", "model": live.profile.model,
        "label": std::env::var("UQ_LABEL").unwrap_or_default(), "score": got, "max": max, "areas": by_area, "solved": solved,
        "stopped": end, "estimated_calls": estimated, "tool_error_cases": errors, "steps": steps, "in": sum.input, "cache_read": sum.cache_read,
        "cache_write": sum.cache_write, "out": sum.output, "cost": cost, "ms": t.elapsed().as_millis(), "scenarios": runs});
    // no task answered: there is no score to record, not a score of zero
    if !runs_is_empty {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("open the live ledger");
        writeln!(f, "{line}").expect("write the live ledger");
    }
    assert!(refused.is_none(), "UQ: {}", refused.unwrap_or_default());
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
    let live = Live::from_env();
    // UQ_ONLY=id,id runs a subset (live runs cost money)
    let only: Vec<String> = std::env::var("UQ_ONLY")
        .unwrap_or_default()
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if let Some(l) = live.as_ref().filter(|_| std::env::var("UQ_SET").as_deref() != Ok("atomic")) {
        real_bench(l, at, &rev, &only, live_ledger());
        return;
    }
    let mut runs = vec![];
    let mut sum = Tokens::default();
    let (mut capped, mut refused, mut done) = (None, None, 0usize);
    let picked: Vec<&Case> = CASES.iter().filter(|c| only.is_empty() || only.iter().any(|o| o == c.id)).collect();
    for c in &picked {
        if live.as_ref().is_some_and(|l| l.spent() >= l.cap) {
            capped = Some(stopped_at_cap(done, picked.len()));
            break;
        }
        let sc = run_case(c, live.as_ref());
        let tk = sc.tokens;
        if let Some((what, e)) = tk.unanswered {
            sum.input += tk.input;
            sum.cache_read += tk.cache_read;
            sum.cache_write += tk.cache_write;
            sum.output += tk.output;
            if e == AT_CAP {
                capped = Some(stopped_at_cap(done, picked.len()));
            } else {
                refused = Some(format!("{what} at {}: {e}", c.id));
            }
            break;
        }
        done += 1;
        sum.input += tk.input;
        sum.cache_read += tk.cache_read;
        sum.cache_write += tk.cache_write;
        sum.output += tk.output;
        sum.requests += tk.requests;
        let n = sc.pass.values().filter(|p| **p).count();
        got += n;
        max += ORACLES.len();
        let a = areas.entry(c.area).or_default();
        a.0 += n;
        a.1 += ORACLES.len();
        let failed: Vec<&str> = sc.pass.iter().filter(|p| !*p.1).map(|p| *p.0).collect();
        println!("UQ {:<24} {:<7} {n}/{} {:>6} ms fail {failed:?} {:?}", c.id, c.area, ORACLES.len(), sc.ms, sc.why);
        if let Some(l) = &live {
            let cost = l.cost(tk.input, tk.cache_read, tk.cache_write, tk.output);
            let why: Vec<String> = sc.why.iter().map(|w| w.chars().take(240).collect()).collect();
            runs.push(json!({"id": c.id, "area": c.area, "score": n, "fail": failed, "why": why, "ms": sc.ms,
                "in": tk.input, "cache_read": tk.cache_read, "cache_write": tk.cache_write, "out": tk.output,
                "requests": tk.requests, "cost": cost}));
        }
        lines.push(json!({"at": at, "rev": rev, "scenario": c.id, "area": c.area, "score": n,
            "max": ORACLES.len(), "fail": failed, "why": sc.why, "ms": sc.ms}));
    }
    let by_area: BTreeMap<&str, String> = areas.iter().map(|(k, v)| (*k, format!("{}/{}", v.0, v.1))).collect();
    println!("UQ TOTAL {got}/{max} {by_area:?} in {:?}", t.elapsed());
    lines.push(json!({"at": at, "rev": rev, "scenario": "TOTAL", "score": got, "max": max,
        "areas": by_area, "ms": t.elapsed().as_millis()}));
    if let Some(l) = &live {
        let (cost, estimated) = (l.total(), l.estimated.load(Relaxed));
        let end = capped.clone().or_else(|| refused.clone());
        l.say(format!(
            "UQ LIVE {} {got}/{max} in {} cache_read {} cache_write {} out {} cost ${:.3} ({estimated} calls estimated) {}",
            l.profile.model, sum.input, sum.cache_read, sum.cache_write, sum.output, cost.unwrap_or(0.0), end.as_deref().unwrap_or_default()
        ));
        let none = runs.is_empty();
        let line = json!({"at": at, "rev": rev, "stopped": end, "estimated_calls": estimated, "provider": "live", "model": l.profile.model,
            "label": std::env::var("UQ_LABEL").unwrap_or_default(), "score": got, "max": max, "areas": by_area,
            "in": sum.input, "cache_read": sum.cache_read, "cache_write": sum.cache_write, "out": sum.output,
            "requests": sum.requests, "cost": cost, "ms": t.elapsed().as_millis(), "scenarios": runs});
        if !none {
            let path = live_ledger();
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("open the live ledger");
            writeln!(f, "{line}").expect("write the live ledger");
        }
        assert!(refused.is_none(), "UQ: {}", refused.unwrap_or_default());
        return;
    }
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

#[test]
fn uq_bench_stops_at_a_refused_account_and_does_not_score_it() {
    let refusing = |turns| Live::fake(ScriptedProvider::new(turns), None, f64::INFINITY);
    let no_credit = || vec![Script::Err(ProviderError::NoCredit("balance".into()))];
    // the real tasks: one answered, the next one refused, a third must not run
    let only: Vec<String> = REAL_CASES.iter().take(3).map(|c| c.id.to_string()).collect();
    let live = refusing(vec![vec![Script::Text("ok".into())], no_credit()]);
    let path = temp_file("uq_refused.jsonl");
    let _ = std::fs::remove_file(&path);
    let end = catch_unwind(AssertUnwindSafe(|| real_bench(&live, 0, "test", &only, path.clone())));
    let why = panic_text(&end.expect_err("a refused account ends the run red"));
    assert!(why.contains(REAL_CASES[1].id), "{why}");
    let line: J = serde_json::from_str(std::fs::read_to_string(&path).unwrap().trim()).unwrap();
    assert_eq!(line["scenarios"].as_array().unwrap().len(), 1, "{line}");
    assert_eq!(line["max"], line["scenarios"][0]["max"], "{line}");
    assert!(line["stopped"].as_str().is_some_and(|w| w.contains("refused")), "{line}");
    // refused at once: nothing is recorded
    let _ = std::fs::remove_file(&path);
    let live = refusing(vec![no_credit()]);
    assert!(catch_unwind(AssertUnwindSafe(|| real_bench(&live, 0, "test", &only, path.clone()))).is_err());
    assert!(!std::path::Path::new(&path).exists());
    // the scripted cases run live tell the same
    let sc = run_case(&CASES[0], Some(&refusing(vec![no_credit()])));
    assert!(sc.tokens.unanswered.is_some());
}

/// The `doors_90` start is built through the journal, so one undo restores it.
/// The live edit track is fair: every edit task has a reference solution, and it passes.
#[test]
fn edit_tasks_have_reference_solutions_that_pass() {
    let edits: Vec<&Real> = REAL_CASES.iter().filter(|c| c.area == "edit").collect();
    assert!(edits.len() >= 14, "edit tasks: {}", edits.len());
    let mut bad = vec![];
    for c in &edits {
        assert!(!c.checks.is_empty(), "{}: an edit task needs checks", c.id);
        match SOLUTIONS.iter().find(|s| s.0 == c.id) {
            None => bad.push(format!("{}: no reference solution", c.id)),
            Some((_, calls)) => match catch_unwind(AssertUnwindSafe(|| solve(c, calls))) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => bad.push(format!("{}: {e}", c.id)),
                Err(e) => bad.push(format!("{}: {}", c.id, panic_text(&e))),
            },
        }
    }
    for (id, _) in SOLUTIONS {
        assert!(edits.iter().any(|c| c.id == *id), "{id}: a solution with no edit task");
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Reference solutions of the furnishing and building services tasks the live bench scored 0:
/// one call each, the way the chat now offers it.
const SERVICE_SOLUTIONS: &[(&str, &str)] = &[
    ("sprinklers", r#"[["place_fixtures",{"title":"Sprinklers","fill":{"family":"Sprinkler Head","max_area_m2":12,"wall_clear_m":1.0}}]]"#),
    ("kitchen", r#"[["place_fixtures",{"title":"Kitchen","furnish":{"wall":"north","families":["Sink","Refrigerator","Cooker"]}}]]"#),
];

#[test]
fn furnish_and_mep_tasks_have_reference_solutions_that_pass() {
    let mut bad = vec![];
    for (id, calls) in SERVICE_SOLUTIONS {
        let c = REAL_CASES.iter().find(|c| c.id == *id).unwrap_or_else(|| panic!("{id}: no such task"));
        assert!(matches!(c.area, "mep" | "furnish"), "{id}");
        match catch_unwind(AssertUnwindSafe(|| solve(c, calls))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => bad.push(format!("{id}: {e}")),
            Err(e) => bad.push(format!("{id}: {}", panic_text(&e))),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn doors_fixture_survives_apply_undo_redo() {
    let (mut ed, _) = real_base("flat");
    let ids: Vec<i64> = {
        let m = &ed.model;
        let mut st = m.sql().prepare("SELECT id FROM opening WHERE abs(width-0.8)<1e-6").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        v
    };
    assert_eq!(ids.len(), 2);
    let refs: Vec<String> = ids.iter().map(|i| format!("opening:{i}")).collect();
    let (mut s, p) = run(&mut ed, vec![tool("update_elements", json!({"title": "Doors", "target": {"refs": refs}, "set": {"width": 0.9}}))]);
    assert!(tool_results(&p).iter().all(|r| !r.1), "{:?}", tool_results(&p));
    assert_eq!(apply(&mut s, &mut ed), Ok(()));
}

/// A dowel seat makes a connection with a bearing pad and dowel bars (`steel_conn`, `steel_conn_part`),
/// not reinforcement cages, so the dowels task is scored on the seats: its own replay must score full.
#[test]
fn dowels_task_replay_scores_every_check() {
    let all: BTreeMap<String, Vec<(String, J)>> = serde_json::from_str(include_str!("uq_conn_replays.json")).unwrap();
    let c = REAL_CASES.iter().find(|c| c.id == "conn_concrete_dowels").unwrap();
    let (mut ed, _) = real_base(c.base);
    let calls = &all[c.id];
    let (mut s, p) = run(&mut ed, calls.iter().map(|(n, a)| tool(n, a.clone())).collect());
    assert!(tool_results(&p).iter().all(|r| !r.1), "{:?}", tool_results(&p));
    assert_eq!(apply(&mut s, &mut ed), Ok(()));
    let mut bad = vec![];
    for (name, sql, lo, hi) in c.checks {
        match q(&ed.model, sql) {
            Ok(v) if v >= *lo - 1e-9 && v <= *hi + 1e-9 => {}
            Ok(v) => bad.push(format!("{name} = {v}, want {lo}..{hi}")),
            Err(e) => bad.push(format!("{name}: {e}")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("; "));
    let parts = q(&ed.model, "SELECT count(*) FROM steel_conn_part").unwrap();
    assert!(parts >= 8.0, "each seat has a pad and dowel bars: {parts}");
}

/// The calls a live run of each connection task made (refused and read calls left out),
/// replayed offline: prints the blocking findings Apply leaves, so a CI log names them.
#[test]
fn conn_task_replays_leave_no_blocking_findings() {
    let all: BTreeMap<String, Vec<(String, J)>> = serde_json::from_str(include_str!("uq_conn_replays.json")).unwrap();
    let mut bad = vec![];
    for (id, calls) in &all {
        let c = REAL_CASES.iter().find(|c| c.id == id).unwrap();
        let (mut ed, _) = real_base(c.base);
        let before = blocking_list(&ed.model).unwrap();
        let (mut s, p) = run(&mut ed, calls.iter().map(|(n, a)| tool(n, a.clone())).collect());
        let refused: Vec<String> = tool_results(&p).into_iter().filter(|r| r.1).map(|r| r.0.chars().take(200).collect()).collect();
        println!("REPLAY {id}: {} calls, refused {refused:?}", calls.len());
        if let Err(e) = apply(&mut s, &mut ed) {
            bad.push(format!("{id}: apply: {e}"));
            continue;
        }
        for f in blocking_list(&ed.model).unwrap().iter().filter(|f| !before.contains(f)) {
            bad.push(format!("{id}: finding {f}"));
        }
    }
    // a failure lists them all, so the CI log names every finding without --nocapture
    assert!(bad.is_empty(), "{}", bad.join("
"));
}

#[test]
fn call_cost_counts_cached_tokens_whether_or_not_the_input_includes_them() {
    let p = Some([3.0, 15.0, 0.1]);
    // input 1000 holds 800 read and 100 written: 100 plain
    let inside = call_cost(p, [1000, 800, 100, 0]);
    assert!((inside - (100.0 + 80.0 + 125.0) * 3.0 / 1e6).abs() < 1e-12, "{inside}");
    // reported apart: input 10 plain, 800 read, 100 written
    let apart = call_cost(p, [10, 800, 100, 0]);
    assert!((apart - (10.0 + 80.0 + 125.0) * 3.0 / 1e6).abs() < 1e-12, "{apart}");
    assert_eq!(call_cost(None, [1, 2, 3, 4]), 0.0);
}

#[test]
fn a_cap_needs_prices_above_zero() {
    assert!(cap_has_prices(None, false) && cap_has_prices(Some([0.0; 3]), false), "no cap, no check");
    assert!(!cap_has_prices(None, true) && !cap_has_prices(Some([0.0, 0.0, 0.1]), true));
    assert!(cap_has_prices(Some([3.0, 15.0, 0.1]), true));
}

/// Output only, a dollar per million tokens: a call that is estimated costs what a full
/// answer can.
const TEST_PRICES: Option<[f64; 3]> = Some([0.0, 1.0, 0.0]);

fn first_ids(n: usize) -> Vec<String> {
    REAL_CASES.iter().take(n).map(|c| c.id.to_string()).collect()
}

fn last_line(path: &std::path::Path) -> J {
    let text = std::fs::read_to_string(path).expect("a ledger");
    serde_json::from_str(text.lines().last().expect("a line")).expect("json")
}

#[test]
fn uq_bench_scores_our_own_stop_as_a_failed_task_and_goes_on() {
    let fake = ScriptedProvider::new(vec![vec![Script::Err(ProviderError::Cancelled)], vec![Script::Text("ok".into())]]);
    let live = Live::fake(fake.clone(), None, f64::INFINITY);
    let path = temp_file("uq_cancelled.jsonl");
    let _ = std::fs::remove_file(&path);
    real_bench(&live, 0, "test", &first_ids(2), path.clone());
    assert_eq!(fake.requests().len(), 2);
    let line = last_line(&path);
    assert_eq!(line["scenarios"].as_array().map(Vec::len), Some(2), "{line}");
    assert!(line["stopped"].is_null(), "{line}");
}

#[test]
fn uq_bench_counts_the_cost_of_an_aborted_answer() {
    let fake = ScriptedProvider::new(vec![vec![Script::Err(ProviderError::Cancelled)]]);
    let live = Live::fake(fake, TEST_PRICES, f64::INFINITY);
    let path = temp_file("uq_aborted.jsonl");
    let _ = std::fs::remove_file(&path);
    real_bench(&live, 0, "test", &first_ids(1), path.clone());
    // no usage came with the answer: a full one is counted, far above a real short reply
    assert!(live.spent() >= 0.001, "spent {}", live.spent());
    let line = last_line(&path);
    assert_eq!(line["estimated_calls"], 1, "{line}");
    assert_eq!(line["cost"].as_f64(), live.total(), "{line}");
}

#[test]
fn uq_bench_stops_cleanly_at_the_cap_in_the_middle_of_a_task() {
    // the first request spends the money; the answer to its tool call may not be sent
    let tool = Script::Tool { name: "no_such_tool".into(), args: json!({}) };
    let usage = ddc_ai::provider::Usage { output_tokens: 100_000, ..Default::default() };
    let fake = ScriptedProvider::with_usage(vec![vec![tool], vec![Script::Text("ok".into())]], usage);
    // under the turn's own token limit, so that the cap is what stops the second request
    let live = Live::fake(fake.clone(), Some([0.0, 10.0, 0.0]), 0.9);
    let path = temp_file("uq_capped.jsonl");
    let _ = std::fs::remove_file(&path);
    real_bench(&live, 0, "test", &first_ids(3), path.clone());
    assert_eq!(fake.requests().len(), 1, "nothing is sent past the cap");
    assert!(!path.exists(), "no task done, no score");
    assert_eq!(stopped_at_cap(0, 3), "stopped at cap, 0 of 3 tasks done");
}

#[test]
fn uq_bench_testing_itself_keeps_out_of_the_ci_summary() {
    let live = Live::fake(ScriptedProvider::new(vec![]), None, f64::INFINITY);
    assert!(!live.speaks());
}

/// A machine with no way to the provider: the request never leaves.
struct Offline;

impl Provider for Offline {
    fn stream(&self, _: &ChatRequest<'_>, _: &mut dyn FnMut(StreamEvent) -> Flow) -> Result<(), ProviderError> {
        Err(ProviderError::Network("dns lookup failed".into()))
    }

    fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        Ok(vec![])
    }
}

#[test]
fn uq_bench_books_nothing_for_a_request_that_never_left() {
    let live = Live::fake(Arc::new(Offline), TEST_PRICES, f64::INFINITY);
    let path = temp_file("uq_offline.jsonl");
    let _ = std::fs::remove_file(&path);
    let end = catch_unwind(AssertUnwindSafe(|| real_bench(&live, 0, "test", &first_ids(1), path.clone())));
    assert!(end.is_err(), "no answer is a red run");
    assert_eq!((live.spent(), live.estimated.load(Relaxed)), (0.0, 0));
}

#[test]
fn uq_bench_reserves_the_cache_write_surcharge() {
    assert_eq!(reserve(Some([4.0, 0.0, 0.1]), 1_000_000, 0), 5.0);
}
