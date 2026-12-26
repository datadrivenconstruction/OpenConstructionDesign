// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One request to a finished project, for eight building types (`demo_projects.json`: a house, flats,
//! a school, an office, a warehouse, a clinic, a sports hall, a mixed-use block), each in one turn: the building, its fittings and
//! services, the drawing set. Every run prints a row of what it cost (answers, calls, tokens,
//! time) and what the result lacks, so a change of the tools can be compared on all six.

use crate::e2e_ai_build_audit::audit;
use crate::e2e_ai_common::*;
use ddc_ai::convo::estimate_text_tokens;
use ddc_ai::fake::{RecordedRequest, Script, ScriptedProvider};
use ddc_ai::{Mode, Part};
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::{Model, SystemKind};
use serde_json::Value as J;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::time::Instant;

const PROJECTS: &str = include_str!("../../src/ai/ui/demo_projects.json");

/// Printed past the test's output capture: the numbers are wanted from green runs too.
fn say(line: String) {
    let _ = std::io::stderr().write_all(format!("{line}\n").as_bytes());
}

struct Run {
    ed: Editor,
    replies: Vec<(String, bool)>,
    names: Vec<String>,
    answers: usize,
    arg_tokens: u64,
    /// Tokens the model reads: new ones in full, a prefix it was already sent at a tenth.
    read_tokens: u64,
    turn_ms: u128,
    apply_ms: u128,
    /// Time per tool of the turn, in the order of the steps: (tool, ms).
    steps_ms: Vec<(String, u128)>,
}

fn tokens(r: &RecordedRequest) -> u64 {
    let part = |p: &Part| match p {
        Part::Text(t) => estimate_text_tokens(t),
        Part::ToolCall { args, .. } => estimate_text_tokens(&args.to_string()),
        Part::ToolResult { content, images, .. } => estimate_text_tokens(content) + 1500 * images.len() as u64,
        Part::Image(_) => 1500,
    };
    let tools: u64 = r.tools.iter().map(|t| estimate_text_tokens(&t.description) + estimate_text_tokens(&t.input_schema.to_string())).sum();
    tools + r.messages.iter().flat_map(|m| &m.parts).map(part).sum::<u64>()
}

fn build(name: &str) -> Run {
    let all: J = serde_json::from_str(PROJECTS).unwrap();
    let p = &all[name];
    let steps = p["steps"].as_array().unwrap_or_else(|| panic!("no project {name}"));
    let calls = || steps.iter().flat_map(|s| s.as_array().unwrap());
    let names = calls().map(|c| c[0].as_str().unwrap().to_string()).collect();
    let arg_tokens = calls().map(|c| estimate_text_tokens(&c[1].to_string())).sum();
    let mut turns: Vec<Vec<Script>> =
        steps.iter().map(|s| s.as_array().unwrap().iter().map(|c| tool(c[0].as_str().unwrap(), c[1].clone())).collect()).collect();
    turns.push(vec![Script::Text("done".into())]);
    let answers = turns.len();
    let provider = ScriptedProvider::new(turns);
    let mut ed = Editor::new_in_memory().unwrap();
    // as the chat runs: the generator tools are off
    let _off = ddc_ai::toolset::generator_tools_scope(false);
    let view = view_of(&ed);
    let mut s = UiSession::start(&ed, cfg(provider.clone()), view).unwrap();
    assert!(s.wait_idle(&mut ed, WAIT), "the session did not open");
    // the content must not depend on how far a slow runner gets in the time of one call
    s.end_layout_after(usize::MAX);
    let t = Instant::now();
    let view = view_of(&ed);
    s.send_turn(&ed, p["prompt"].as_str().unwrap().to_string(), view, Mode::Propose).unwrap();
    let t1 = Instant::now();
    while !s.wait_idle(&mut ed, WAIT) {
        assert!(t1.elapsed().as_secs() < 1500, "{name}: the turn did not finish: {}", s.idle_report());
    }
    let turn_ms = t.elapsed().as_millis();
    let times = s.tool_times();
    let mut steps_ms: Vec<(String, u128)> = vec![];
    for n in calls().map(|c| c[0].as_str().unwrap()) {
        if !steps_ms.iter().any(|x| x.0 == n) {
            steps_ms.push((n.to_string(), times.get(n).map_or(0, |t| t.total.as_millis())));
        }
    }
    let left = provider.remaining();
    if left > 0 {
        say(format!("PROJECT {name} STOPPED with {left} answers left"));
    }
    if s.plan().is_none() {
        for (i, (text, err)) in tool_results(&provider).iter().enumerate() {
            say(format!("PROJECT {name} reply {i}{}: {}", if *err { " REFUSED" } else { "" }, text.chars().take(1500).collect::<String>()));
        }
        panic!("{name}: no plan");
    }
    let t = Instant::now();
    apply_and_check(&mut s, &mut ed);
    let apply_ms = t.elapsed().as_millis();
    let mut read_tokens = 0;
    let mut before = 0;
    for r in provider.requests() {
        let n = tokens(&r);
        read_tokens += n.saturating_sub(before) + before.min(n) / 10;
        before = n;
    }
    Run { ed, replies: tool_results(&provider), names, answers, arg_tokens, read_tokens, turn_ms, apply_ms, steps_ms }
}

fn int(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get::<_, Option<i64>>(0)).unwrap_or_else(|e| panic!("{sql}: {e}")).unwrap_or(0)
}

/// Families that light, feed or ventilate a room but do not fit it out for its use.
const SERVICE: &str = "'Ceiling Light','Ceiling Panel Light','Supply Diffuser','Exhaust Grille','Socket Outlet','Distribution Board','Radiator','Sprinkler Head','Light Switch'";
/// Uses of rooms a person expects to find furnished.
const FITTED: [&str; 14] =
    ["living", "bedroom", "kitchen", "bath", "wc", "office", "meeting", "classroom", "lab", "staff", "lobby", "ward", "workshop", "storage"];

struct Done {
    rooms: usize,
    /// Rooms of a use in [`FITTED`] with nothing in them for it.
    bare: Vec<String>,
    /// Rooms without a light.
    dark: usize,
    /// Connectors asked for and joined, by system: (kind, joined, all).
    joined: Vec<(&'static str, usize, usize)>,
    /// What is not joined: system, level, family, count and the first connector's place.
    missed: Vec<String>,
    sheets: i64,
    /// (schedule, rows, elements in the model)
    schedules: Vec<(&'static str, usize, i64)>,
    /// Levels with rooms and no plan on a sheet.
    unplanned: i64,
    comps: i64,
    /// Hard clashes the model check finds in the finished model.
    clashes: usize,
    /// Clashes by the kinds of the two elements, most first.
    clash_kinds: Vec<(String, usize)>,
}

fn inside(p: (f64, f64), r: &[(f64, f64)]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            c = !c;
        }
    }
    c
}

fn done(ed: &Editor) -> Done {
    let m = &ed.model;
    let comps: Vec<(i64, String, (f64, f64))> = {
        let q = "SELECT c.level, COALESCE(f.name, ''), (q.x0+q.x1)/2, (q.y0+q.y1)/2 FROM comp c JOIN comp_type t ON t.id=c.ctype \
                 LEFT JOIN comp_family f ON f.id=t.family JOIN comp_qty q ON q.comp=c.id";
        let mut st = m.sql().prepare(q).unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, (r.get(2)?, r.get(3)?)))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let rooms: Vec<(i64, i64, String, String)> = {
        let mut st = m.sql().prepare("SELECT id, level, name, number FROM room ORDER BY id").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let (mut bare, mut dark) = (vec![], 0);
    for (id, level, name, _) in &rooms {
        let Some(ring) = m.room_quantities(*id).unwrap().and_then(|q| q.rings.into_iter().next()) else { continue };
        let here: Vec<&str> = comps.iter().filter(|c| c.0 == *level && inside(c.2, &ring)).map(|c| c.1.as_str()).collect();
        let kind = m.props("room", *id).unwrap().into_iter().find(|p| p.0 == "RoomKind").map(|p| format!("{:?}", p.1)).unwrap_or_default();
        if FITTED.iter().any(|k| kind.contains(&format!("\"{k}\""))) && here.iter().all(|f| SERVICE.contains(&format!("'{f}'"))) {
            bare.push(format!("{name} (level {level})"));
        }
        dark += usize::from(!here.iter().any(|f| f.contains("Light") && *f != "Light Switch"));
    }
    let links: BTreeSet<(i64, String)> = m.mep_port_links(None).unwrap().into_iter().filter(|l| l.system.is_some()).map(|l| (l.comp, l.connector)).collect();
    let levels: Vec<i64> = m.level_list().unwrap().into_iter().map(|l| l.0).collect();
    let (mut joined, mut missed) = (vec![], vec![]);
    for (word, kind) in [
        ("cold", SystemKind::ColdWater),
        ("hot", SystemKind::HotWater),
        ("waste", SystemKind::Sanitary),
        ("heating", SystemKind::Heating),
        ("air", SystemKind::SupplyAir),
        ("power", SystemKind::Power),
    ] {
        let all: Vec<(i64, String)> = levels.iter().flat_map(|l| m.mep_targets(*l, kind, None).unwrap()).collect();
        if !all.is_empty() {
            let mut left: BTreeMap<(i64, String), (usize, String)> = Default::default();
            for (c, n) in all.iter().filter(|t| !links.contains(*t)) {
                let q = "SELECT c.level, COALESCE(f.name, '') FROM comp c JOIN comp_type t ON t.id=c.ctype LEFT JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
                let at: (i64, String) = m.sql().query_row(q, [c], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                let p = m.component_ports(Some(*c)).unwrap().into_iter().find(|p| p.name == *n).unwrap();
                let e = left.entry(at).or_insert_with(|| (0, format!("({:.2}, {:.2}, {:.2}) to {:?}", p.at.0, p.at.1, p.at.2, p.dir)));
                e.0 += 1;
            }
            missed.extend(left.into_iter().map(|((l, f), (n, at))| format!("{word} level {l}: {n} {f} {at}")));
            joined.push((word, all.iter().filter(|t| links.contains(*t)).count(), all.len()));
        }
    }
    // the pump and the entry of the fire water feed others: they are no targets of the list above
    for p in m.component_ports(None).unwrap() {
        let q = "SELECT COALESCE(f.name, '') FROM comp c JOIN comp_type t ON t.id=c.ctype LEFT JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
        let family: String = m.sql().query_row(q, [p.comp], |r| r.get(0)).unwrap();
        if family.starts_with("Fire ") && p.system == Some(SystemKind::Sprinkler) && !links.contains(&(p.comp, p.name.clone())) {
            missed.push(format!("fire water: {family} {} {:?}", p.name, p.at));
        }
    }
    let clashes = ddc_model::checks::run_with_build(m, Some(&["clashes"][..]), &ddc_model::checks::CheckScope::All, 1000).unwrap_or_default();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for c in &clashes {
        let what = |e: &(String, i64)| match e.0.as_str() {
            "comp" => {
                let q = "SELECT COALESCE(f.name, '') FROM comp c JOIN comp_type t ON t.id=c.ctype LEFT JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
                m.sql().query_row(q, [e.1], |r| r.get::<_, String>(0)).unwrap_or_default()
            }
            "mep_run" => m.sql().query_row("SELECT domain FROM mep_run WHERE id=?1", [e.1], |r| r.get::<_, String>(0)).map_or("mep_run".into(), |d| format!("{d} run")),
            t => t.to_string(),
        };
        let mut k: Vec<String> = c.elements.iter().map(what).collect();
        k.sort();
        *kinds.entry(k.join(" x ")).or_default() += 1;
    }
    let mut clash_kinds: Vec<(String, usize)> = kinds.into_iter().collect();
    clash_kinds.sort_by(|a, b| b.1.cmp(&a.1));
    let on_sheet = |key: &str| int(m, &format!("SELECT count(*) FROM sheet_schedule WHERE schedule LIKE '{key}%'")) > 0;
    let rows = |key: &str| if on_sheet(key) { ddc_app::sheet_view::schedule_table(ed, key).map_or(0, |t| t.rows.len()) } else { 0 };
    let schedules = vec![
        ("rooms", rows("rooms"), rooms.len() as i64),
        ("doors", rows("doors"), int(m, "SELECT count(*) FROM opening WHERE lower(kind) LIKE '%door%'")),
        ("windows", rows("windows"), int(m, "SELECT count(*) FROM opening WHERE lower(kind) LIKE '%window%'")),
    ];
    Done {
        rooms: rooms.len(),
        bare,
        dark,
        joined,
        missed,
        sheets: int(m, "SELECT count(*) FROM sheet"),
        schedules,
        unplanned: int(m, "SELECT count(*) FROM (SELECT DISTINCT level FROM room WHERE level NOT IN (SELECT level FROM viewport WHERE level IS NOT NULL))"),
        comps: comps.len() as i64,
        clashes: clashes.len(),
        clash_kinds,
    }
}

/// Ids a services reply lists: "12", "149-153" (a range) or a list of them, counted.
fn ids(v: &J) -> usize {
    match v {
        J::Array(a) => a.iter().map(ids).sum(),
        J::Object(o) => o.values().map(ids).sum(),
        J::String(s) => match s.split_once('-') {
            Some((a, b)) => b.parse::<usize>().ok().zip(a.parse::<usize>().ok()).map_or(1, |(b, a)| b.saturating_sub(a) + 1),
            None => 1,
        },
        _ => 0,
    }
}

/// What the services step leaves undone, from its reply: (crossings, open ends, ends no plant feeds).
fn services_left(r: &Run) -> (usize, usize, usize) {
    let Some(i) = r.names.iter().position(|n| n == "layout_services") else { return (0, 0, 0) };
    let Ok(v) = serde_json::from_str::<J>(&r.replies[i].0) else { return (0, 0, 0) };
    let crossings = v["crossings"].as_array().map_or(0, |a| a.iter().map(|c| c["count"].as_u64().unwrap_or(1) as usize).sum());
    let open = ids(&v["not_connected"]);
    let fed = v["no_source"].as_object().map_or(0, |o| o.values().map(|s| s["ends"].as_u64().unwrap_or(0) as usize).sum());
    (crossings, open, fed)
}

/// Builds the project, prints its row and gives what a test asserts on.
/// One project at a time: the times measure the layout, not the other projects on the cores.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn report(name: &str) -> (Run, Done, usize, String) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let r = build(name);
    let refused = r.replies.iter().filter(|x| x.1).count();
    let f = audit(&r.ed, &r.replies);
    let d = done(&r.ed);
    let joined: Vec<String> = d.joined.iter().map(|j| format!("{} {}/{}", j.0, j.1, j.2)).collect();
    let sched: Vec<String> = d.schedules.iter().map(|s| format!("{} {}/{}", s.0, s.1, s.2)).collect();
    let (crossings, open, unfed) = services_left(&r);
    let defects = f.total();
    let systems: Vec<&str> = d.joined.iter().map(|j| j.0).collect();
    let loose: usize = d.joined.iter().map(|j| j.2 - j.1).sum();
    let steps: Vec<String> = r.steps_ms.iter().map(|(n, ms)| format!("{n} {ms}")).collect();
    // one machine-read row per project: the before/after page is made from these
    say(format!(
        "BENCH {}",
        serde_json::json!({
            "project": name, "answers": r.answers, "calls": r.names.len(), "refused": refused, "read_tokens": r.read_tokens,
            "turn_ms": r.turn_ms, "apply_ms": r.apply_ms, "steps_ms": r.steps_ms.iter().map(|(n, ms)| serde_json::json!([n, ms])).collect::<Vec<_>>(),
            "rooms": d.rooms, "bare": d.bare.len(), "dark": d.dark, "systems": systems, "loose": loose, "clashes": d.clashes,
            "crossings": crossings, "open_ends": open, "unfed": unfed, "defects": defects, "sheets": d.sheets,
            "schedules": d.schedules.iter().map(|s| serde_json::json!([s.0, s.1, s.2])).collect::<Vec<_>>(), "unplanned": d.unplanned,
        })
    ));
    say(format!("PROJECT {name} steps ms: {} | clashes {} | crossings {crossings} | open {open} | unfed {unfed} | defects {defects}", steps.join(", "), d.clashes));
    say(format!(
        "PROJECT {name} | answers {} | calls {} | refused {refused} | args {} tok | read {} tok | turn {} ms | apply {} ms | rooms {} | bare {} | dark {} | comps {} | joined {} | sheets {} | {} | levels without plan {}",
        r.answers, r.names.len(), r.arg_tokens, r.read_tokens, r.turn_ms, r.apply_ms, d.rooms, d.bare.len(), d.dark, d.comps,
        joined.join(", "), d.sheets, sched.join(", "), d.unplanned
    ));
    say(format!("PROJECT {name} bare: {}", d.bare.join(", ")));
    say(format!("PROJECT {name} clash kinds: {:?}", d.clash_kinds));
    if let Some(i) = r.names.iter().position(|n| n == "layout_services") {
        let v: J = serde_json::from_str(&r.replies[i].0).unwrap_or_default();
        for sys in v["systems"].as_array().into_iter().flatten().filter(|s| s.get("why").is_some() || s.get("open_why").is_some()) {
            say(format!("PROJECT {name} open {} {}: why {} | {}", sys["system"], sys["connected"], sys["why"], sys["open_why"]));
        }
    }
    say(format!("PROJECT {name} missed: {}", d.missed.join("; ")));
    say(format!("PROJECT {name} audit:\n{}", f.text()));
    for (i, (text, err)) in r.replies.iter().enumerate() {
        let most = match r.names.get(i).map(String::as_str) {
            Some("layout_services") => 6000,
            _ if *err => 700,
            _ => 1100,
        };
        let head: String = text.chars().take(most).collect();
        say(format!("PROJECT {name} reply {i} {}{}: {head}", r.names.get(i).map_or("?", |n| n), if *err { " REFUSED" } else { "" }));
    }
    let text = f.text();
    (r, d, refused, text)
}

/// The project came out whole: nothing refused or cut short, every used room fitted out and lit,
/// every room, door and window in the schedules.
fn whole(name: &str) -> Done {
    let (r, d, refused, _) = report(name);
    assert_eq!(r.replies.len(), r.names.len(), "{name}: calls left without a reply");
    assert_eq!(refused, 0, "{name}: refused calls");
    assert!(d.bare.is_empty(), "{name}: rooms without fittings: {:?}", d.bare);
    assert_eq!(d.dark, 0, "{name}: rooms without a light");
    assert!(d.sheets > 0, "{name}: no sheets");
    for (what, rows, all) in &d.schedules {
        assert_eq!(*rows as i64, *all, "{name}: {what} in the schedule");
    }
    // loads standing before the layout (appliances, fittings) are on a circuit too
    for (_, on, all) in d.joined.iter().filter(|j| j.0 == "power") {
        assert!(on * 10 >= all * 9, "{name}: power reaches {on} of {all} loads: {:?}", d.missed);
    }
    d
}

#[test]
fn project_path_house() {
    whole("project_house");
}

#[test]
fn project_path_flats() {
    whole("project_flats");
}

#[test]
fn project_path_school() {
    whole("project_school");
}

#[test]
fn project_path_office() {
    whole("project_office");
}

#[test]
fn project_path_warehouse() {
    let d = whole("project_warehouse");
    assert!(!d.missed.iter().any(|m| m.starts_with("fire water")), "pump or entry not joined: {:?}", d.missed);
}

#[test]
fn project_path_hall() {
    whole("project_hall");
}

#[test]
fn project_path_mixed() {
    whole("project_mixed");
}

#[test]
fn project_path_clinic() {
    whole("project_clinic");
}

/// Plan area and volume of every wall, and the net volume and side area its IFC states in all.
fn wall_figures(m: &ddc_model::Model) -> (std::collections::BTreeMap<i64, (f64, f64)>, f64, f64) {
    let sql = "SELECT wall, sum(plan_area), sum(volume) FROM wall_qty GROUP BY wall";
    let mut st = m.sql().prepare(sql).unwrap();
    let walls = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))).unwrap().map(Result::unwrap).collect();
    let ifc = ddc_io::ifc::export_ifc(m).unwrap();
    let sum = |name: &str| -> f64 {
        ifc.lines().filter(|l| l.contains(name)).map(|l| l.rsplit(',').nth(1).unwrap().parse::<f64>().unwrap()).sum()
    };
    (walls, sum("IFCQUANTITYVOLUME('NetVolume'"), sum("IFCQUANTITYAREA('NetSideArea'"))
}

#[test]
fn a_stair_head_stands_clear_of_the_parapet() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["examples/apartment_block", "crates/io/contract/examples/brief.de-residential"] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let brief: serde_json::Value = serde_json::from_str(&text).unwrap();
        let out = std::env::temp_dir().join(format!("head_{}_{}.ddc", name.rsplit('/').next().unwrap(), std::process::id()));
        ddc_app::link::gen::generate(&brief, &out).unwrap();
        let mut m = ddc_model::Model::open(out.to_str().unwrap()).unwrap();
        let rule = ddc_model::checks::rules().iter().find(|r| r.id() == "duplicates").unwrap();
        let mut found = vec![];
        rule.run(&m, &ddc_model::checks::CheckScope::All, &mut found).unwrap();
        let walls: Vec<_> = found.iter().filter(|f| f.msg_key.starts_with("ai.check.wall_")).map(|f| (f.msg_key, f.elements.clone())).collect();
        assert!(walls.is_empty(), "{name}: {walls:?}");

        // the stepped walls: id, length of the step and its depth
        let steps: Vec<(i64, f64, f64)> = {
            let sql = "SELECT id, top_profile, height FROM wall WHERE top_auto=0 AND top_profile IS NOT NULL";
            let mut st = m.sql().prepare(sql).unwrap();
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))).unwrap();
            rows.map(|r| {
                let (id, text, full) = r.unwrap();
                let top = ddc_model::parse_top_profile(&text).unwrap();
                let low = top.iter().fold(f64::MAX, |h, p| h.min(p.1));
                let run = top.windows(2).filter(|w| w[0].1 == low && w[1].1 == low).map(|w| w[1].0 - w[0].0).sum();
                (id, run, full - low)
            })
            .collect()
        };
        assert!(!steps.is_empty(), "{name}: no stepped wall");
        let lengths: std::collections::BTreeMap<i64, f64> = steps
            .iter()
            .map(|s| {
                let sql = "SELECT (bx-ax)*(bx-ax)+(by-ay)*(by-ay) FROM wall WHERE id=?1";
                (s.0, m.sql().query_row(sql, [s.0], |r| r.get::<_, f64>(0)).unwrap().sqrt())
            })
            .collect();

        // the same model with the parapet whole again: what the step alone changes
        let (stepped, net, side) = wall_figures(&m);
        for s in &steps {
            m.set_wall_top_profile(s.0, None).unwrap();
        }
        let (whole, net_whole, side_whole) = wall_figures(&m);
        let mut volume = 0.0;
        for (id, (plan, vol)) in &stepped {
            let (plan_whole, vol_whole) = whole[id];
            assert!((plan - plan_whole).abs() < 1e-6, "{name}: wall {id} joins differently: {plan} {plan_whole}");
            match steps.iter().find(|s| s.0 == *id) {
                Some(&(_, run, depth)) => {
                    let gone = vol_whole - vol;
                    let expect = plan_whole / lengths[id] * run * depth;
                    assert!((gone - expect).abs() < 0.15 * expect + 0.02, "{name}: wall {id} lost {gone} m3, the step is {expect}");
                    volume += gone;
                }
                None => assert!((vol - vol_whole).abs() < 1e-6, "{name}: wall {id} changed volume"),
            }
        }
        let area: f64 = steps.iter().map(|s| s.1 * s.2).sum();
        assert!(((net_whole - net) - volume).abs() < 1e-3, "{name}: IFC net volume {} model {volume}", net_whole - net);
        assert!(((side_whole - side) - area).abs() < 1e-3, "{name}: IFC side area {} step {area}", side_whole - side);
        drop(m);
        let _ = std::fs::remove_file(&out);
    }
}
