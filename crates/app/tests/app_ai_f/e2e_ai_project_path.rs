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
    build_of(name, &all[name])
}

fn build_of(name: &str, p: &J) -> Run {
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

/// Where the plant stands: family and plan middle, for the row of a project.
fn plant_at(m: &Model) -> Vec<(String, (f64, f64))> {
    let q = "SELECT f.name, (q.x0+q.x1)/2, (q.y0+q.y1)/2 FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             JOIN comp_qty q ON q.comp=c.id WHERE f.name IN ('Heat Generator', 'Air Handling Unit', 'Distribution Board', 'Water Heater') ORDER BY c.id";
    let mut st = m.sql().prepare(q).unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))).unwrap();
    rows.map(Result::unwrap).collect()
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
fn report(name: &str) -> (Run, Done, usize, String) {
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
    say(format!("PROJECT {name} plant: {:?}", plant_at(&r.ed.model)));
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
    whole("project_warehouse");
}

#[test]
fn project_path_hall() {
    std::env::set_var("DDC_LAYOUT_TRACE", "1");
    whole("project_hall");
}

#[test]
fn project_path_mixed() {
    whole("project_mixed");
}

#[test]
fn project_path_clinic() {
    std::env::set_var("DDC_LAYOUT_TRACE", "1");
    let d = whole("project_clinic");
    // one storey: its heating main starts at the plant's own connection
    for (_, on, all) in d.joined.iter().filter(|j| j.0 == "heating") {
        assert!(on * 10 >= all * 9, "clinic: heating reaches {on} of {all} radiators: {:?}", d.missed);
    }
}

/// A single storey heated from a plant in its store: the main starts at the plant's own connection,
/// not at a riser. The plant stands clear of the store's window, whose padding would close in the
/// way up from its connections, and the radiators are reached.
#[test]
fn project_path_one_storey_heating_from_its_plant() {
    one_storey(Some(&["heating"]));
}

/// The same with every system the building needs: the store is shared with air handling.
#[test]
fn project_path_one_storey_all_services() {
    one_storey(None);
}

fn one_storey(systems: Option<&[&str]>) {
    let scene = serde_json::json!({
        "title": "One storey", "levels": [{"name": "Ground floor", "elevation": 0, "height": 3.5}],
        "rooms": [
            {"level": "Ground floor", "name": "Laboratory", "use": "lab", "polygon": [[26, 10], [31, 10], [31, 17], [26, 17]],
             "doors": [{"edge": 0, "offset": 2.5}], "windows": [{"edge": 2, "offset": 2.5, "width": 1.6}]},
            {"level": "Ground floor", "name": "Store", "use": "storage", "polygon": [[31, 10], [36, 10], [36, 17], [31, 17]],
             "doors": [{"edge": 0, "offset": 2.5}], "windows": [{"edge": 2, "offset": 2.5, "width": 1.6}]},
            {"level": "Ground floor", "name": "Corridor", "use": "corridor", "polygon": [[26, 7], [36, 7], [36, 10], [26, 10]],
             "doors": [{"edge": 1, "offset": 1.5, "width": 1.2}], "windows": [{"edge": 3, "offset": 1.5}]}
        ],
        "slabs": [{"level": "Ground floor", "polygon": [[26, 7], [36, 7], [36, 17], [26, 17]]}],
        "roofs": [{"level": "Ground floor", "kind": "flat", "polygon": [[26, 7], [36, 7], [36, 17], [26, 17]]}]
    });
    let mut lay = serde_json::json!({"title": "Building services"});
    if let Some(s) = systems {
        lay["systems"] = serde_json::json!(s);
    }
    let p = serde_json::json!({
        "prompt": "A one-storey laboratory with a store, heated",
        "steps": [[["load_tools", {"groups": ["scene", "mep"]}], ["author_scene", scene]], [["layout_services", lay]]]
    });
    let r = build_of("one_storey", &p);
    let d = done(&r.ed);
    if let Some(i) = r.names.iter().position(|n| n == "layout_services") {
        say(format!("PROJECT one_storey services: {}", r.replies[i].0.chars().take(3000).collect::<String>()));
    }
    say(format!("PROJECT one_storey joined {:?} missed {:?}", d.joined, d.missed));
    let m = &r.ed.model;
    let plant: Vec<(f64, f64)> = {
        let q = "SELECT (q.x0+q.x1)/2, (q.y0+q.y1)/2 FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
                 JOIN comp_qty q ON q.comp=c.id WHERE f.name='Heat Generator'";
        let mut st = m.sql().prepare(q).unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let windows: Vec<((f64, f64), f64)> = {
        let q = "SELECT w.ax, w.ay, w.bx, w.by, o.along + o.width / 2, o.width / 2 FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='window'";
        let mut st = m.sql().prepare(q).unwrap();
        let rows = st
            .query_map([], |r| {
                let (a, b): ((f64, f64), (f64, f64)) = ((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?));
                let t = r.get::<_, f64>(4)? / (b.0 - a.0).hypot(b.1 - a.1);
                Ok(((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), r.get::<_, f64>(5)?))
            })
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(plant.len(), 1, "one heat generator");
    for (c, half) in &windows {
        let far = (plant[0].0 - c.0).hypot(plant[0].1 - c.1);
        assert!(far > half + 0.4 + 0.3, "the heat generator at {:?} stands in front of the window at {c:?} ({far:.2} m)", plant[0]);
    }
    let (_, on, all) = *d.joined.iter().find(|j| j.0 == "heating").expect("radiators placed");
    assert!(all > 0 && on * 10 >= all * 9, "heating reaches {on} of {all} radiators: {:?}", d.missed);
}

/// Scenes made from a fixed seed: one storey of rooms in two rows along a corridor, windows and
/// doors at random places, the services laid out. Every connector of what was placed has a way
/// out where it stands, by the same obstacles the router keeps clear of.
#[test]
fn every_placed_connector_has_a_way_out_in_random_rooms() {
    let mut seed: u64 = 0x5eed_2091;
    let mut next = move |lo: f64, hi: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + (hi - lo) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
    };
    const USES: [&str; 6] = ["office", "lab", "staff", "wc", "kitchen", "meeting"];
    for scene_no in 0..4 {
        let mut rooms = vec![];
        for row in 0..2 {
            let (y0, y1) = if row == 0 { (0.0, 6.0) } else { (9.0, 15.0) };
            let mut x = 0.0;
            for k in 0..4 {
                let w = (next(3.5, 6.5) * 2.0).round() / 2.0;
                let outer = if row == 0 { 0 } else { 2 };
                let inner = if row == 0 { 2 } else { 0 };
                let use_ = if row == 1 && k == 3 { "storage" } else { USES[(next(0.0, 5.99)) as usize] };
                let win = next(0.9, 1.8);
                rooms.push(serde_json::json!({
                    "level": "Ground floor", "name": format!("Room {row}{k}"), "use": use_,
                    "polygon": [[x, y0], [x + w, y0], [x + w, y1], [x, y1]],
                    "doors": [{"edge": inner, "offset": next(0.8, w - 0.8)}],
                    "windows": [{"edge": outer, "offset": next(win / 2.0 + 0.2, w - win / 2.0 - 0.2), "width": win}]
                }));
                x += w;
            }
            if row == 0 {
                rooms.push(serde_json::json!({
                    "level": "Ground floor", "name": "Corridor", "use": "corridor",
                    "polygon": [[0, 6], [x, 6], [x, 9], [0, 9]], "doors": [{"edge": 1, "offset": 1.5, "width": 1.2}]
                }));
            }
        }
        let hi = rooms.iter().flat_map(|r| r["polygon"].as_array().unwrap().iter().map(|p| p[0].as_f64().unwrap())).fold(0.0f64, f64::max);
        let outline = serde_json::json!([[0, 0], [hi, 0], [hi, 15], [0, 15]]);
        let scene = serde_json::json!({
            "title": format!("Random {scene_no}"), "levels": [{"name": "Ground floor", "elevation": 0, "height": 3.5}],
            "rooms": rooms,
            "slabs": [{"level": "Ground floor", "polygon": outline}],
            "roofs": [{"level": "Ground floor", "kind": "flat", "polygon": outline}]
        });
        let p = serde_json::json!({
            "prompt": "A one-storey building with services",
            "steps": [[["load_tools", {"groups": ["scene", "mep"]}], ["author_scene", scene]], [["layout_services", {"title": "Building services"}]]]
        });
        let name = format!("random_{scene_no}");
        let r = build_of(&name, &p);
        let m = &r.ed.model;
        let comps: Vec<i64> = {
            let mut st = m.sql().prepare("SELECT id FROM comp ORDER BY id").unwrap();
            let rows = st.query_map([], |r| r.get(0)).unwrap();
            rows.map(Result::unwrap).collect()
        };
        let shut = m.mep_ways_out(&comps).unwrap();
        let d = done(&r.ed);
        say(format!("PROJECT {name} comps {} joined {:?} plant {:?} shut {shut:?}", comps.len(), d.joined, plant_at(m)));
        assert!(shut.is_empty(), "{name}: connectors without a way out (comp, connector, barred by): {shut:?}");
    }
}
