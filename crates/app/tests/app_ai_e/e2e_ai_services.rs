// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Building services of four different buildings, scored the same way for the tools that lay one
//! network at a time and for the one call that lays out all of them: loose connectors, open
//! ends, clashes, rooms each service reaches and the number of calls.

use crate::e2e_ai_common::*;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Mode;
use ddc_app::editor::Editor;
use ddc_model::{Model, SystemKind};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const SCENES: &str = include_str!("../../src/ai/ui/demo_buildings.json");
const PLANT: [&str; 8] =
    ["Air Handling Unit", "Heat Generator", "Chiller", "Fire Pump", "Fire Water Entry", "Water Entry", "Water Heater", "Distribution Board"];

fn build(name: &str) -> Editor {
    let all: J = serde_json::from_str(SCENES).unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    let turns = all[name]["turns"].as_array().unwrap_or_else(|| panic!("no scene {name}")).clone();
    for t in &turns {
        let calls = t.as_array().unwrap().iter().map(|c| tool(c[0].as_str().unwrap(), c[1].clone())).collect();
        let (mut s, _) = run_whole(&mut ed, calls);
        apply_and_check(&mut s, &mut ed);
    }
    ed
}

#[derive(Debug, Default)]
struct Score {
    calls: usize,
    refused: usize,
    seconds: f64,
    devices: usize,
    /// Service connectors nothing is joined to, of all.
    loose: usize,
    ports: usize,
    open_ends: usize,
    clash_services: usize,
    clash_structure: usize,
    /// Crossings by pair of systems.
    crossed: BTreeMap<String, usize>,
    /// The longest replay of the draft, and how often the layout was computed for it.
    replay_s: f64,
    /// Runs of cable tray, pieces with cables, and the fullest of them, part of its inside.
    trays: usize,
    cabled: usize,
    /// Cables of every panel's circuits: loads a source still serves.
    cables: usize,
    fullest: f64,
    /// Loose connectors, and what the replies say of them.
    loose_ports: BTreeSet<(i64, String)>,
    replies: Vec<J>,
    apply_s: f64,
    /// Rooms each kind of network reaches.
    rooms: BTreeMap<&'static str, usize>,
    /// Kinds whose network starts at a plant.
    fed: BTreeSet<&'static str>,
    first: Vec<String>,
    /// Every loose connector and crossing with its place.
    places: Vec<String>,
    /// Every system with its connected parts no plant stands on: empty where it is fed.
    sources: BTreeMap<String, Vec<String>>,
}

fn score(m: &Model, s: &mut Score) {
    let net = m.mep_network(None).unwrap();
    // a run that ends in the connector, not a system or a flow set on it
    let joined: BTreeSet<(i64, String)> =
        net.nodes.iter().filter(|n| !n.arms.is_empty()).filter_map(|n| n.port.clone()).collect();
    let ports = m.component_ports(None).unwrap();
    let mut family: BTreeMap<i64, String> = BTreeMap::new();
    let mut st = m
        .sql()
        .prepare("SELECT c.id, f.name FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family")
        .unwrap();
    for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).unwrap() {
        let (id, f) = r.unwrap();
        family.insert(id, f);
    }
    s.devices = ports.iter().map(|p| p.comp).collect::<BTreeSet<_>>().len();
    s.ports = ports.len();
    let mut rooms: BTreeMap<&'static str, BTreeSet<i64>> = BTreeMap::new();
    let levels = m.level_list().unwrap();
    let mut outline: Vec<(i64, f64, Vec<(f64, f64)>)> = vec![];
    for (level, _, z) in &levels {
        let mut st = m.sql().prepare("SELECT id FROM room WHERE level=?1").unwrap();
        let ids: Vec<i64> = st.query_map([level], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        for id in ids {
            if let Some(q) = m.room_quantities(id).unwrap() {
                outline.push((id, *z, q.rings[0].clone()));
            }
        }
    }
    for p in &ports {
        let kind = match p.system {
            Some(k) => k.name(),
            None if family[&p.comp].contains("Diffuser") => SystemKind::SupplyAir.name(),
            None => SystemKind::ReturnAir.name(),
        };
        if !joined.contains(&(p.comp, p.name.clone())) {
            s.loose += 1;
            s.loose_ports.insert((p.comp, p.name.clone()));
            s.places.push(format!("loose {}/{} comp:{} {:.2?} {:.1?}", family[&p.comp], p.name, p.comp, p.at, p.dir));
            if s.first.len() < 8 {
                s.first.push(format!("loose {} comp:{}/{} {:?}", family[&p.comp], p.comp, p.name, p.at));
            }
            continue;
        }
        if PLANT.contains(&family[&p.comp].as_str()) {
            s.fed.insert(kind);
            continue;
        }
        let at = ddc_geom::v2(p.at.0, p.at.1);
        // a wall connector lies in the wall: the nearest outline of its storey
        let near = outline
            .iter()
            .filter(|r| (-0.5..if levels.len() > 1 { 3.4 } else { 9.0 }).contains(&(p.at.2 - r.1)))
            .map(|r| {
                let ring: Vec<_> = r.2.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect();
                (r.0, ddc_geom::mep::route3d::seg_ring_dist(&ring, at, at))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = near.filter(|n| n.1 < 0.5) {
            rooms.entry(kind).or_default().insert(id);
        }
    }
    s.rooms = rooms.into_iter().map(|(k, v)| (k, v.len())).collect();
    s.sources = sources(m, &net, &family);
    s.open_ends = net.open_ends.len();
    s.first.extend(net.open_ends.iter().take(4).map(|e| format!("open end run {} {:?}", e.0, e.1)));
    let systems: BTreeMap<i64, String> = m.mep_systems().unwrap().into_iter().map(|s| (s.id, s.name)).collect();
    let name = |k: &(String, i64)| match k.0.as_str() {
        "beam" | "column" | "wall" | "slab" => k.0.clone(),
        _ => systems[&m.mep_run(k.1).unwrap().system].clone(),
    };
    for h in m.mep_crossings().unwrap() {
        let structure = [&h.a.0, &h.b.0].iter().any(|k| matches!(k.as_str(), "column" | "beam" | "wall" | "slab"));
        if structure {
            s.clash_structure += 1;
        } else {
            s.clash_services += 1;
        }
        let mut two = [name(&h.a), name(&h.b)];
        two.sort();
        *s.crossed.entry(two.join(" / ")).or_default() += 1;
        s.places.push(format!("crossing {two:?} {:?} {:?} {:.2?} {:.2?}", h.a, h.b, h.lo, h.hi));
        for k in [&h.a, &h.b].into_iter().filter(|k| k.0 == "slab") {
            s.places.push(format!("slab {} outline and holes {:.2?}", k.1, m.slab_rings(k.1).ok()));
        }
        if s.first.len() < 20 {
            s.first.push(format!("crossing {two:?} {:?} {:?} {:.5} m3 level {:?} {:.2?} {:.2?}", h.a, h.b, h.volume, h.level, h.lo, h.hi));
        }
    }
}

/// The parts of each system that hang together without a plant; drains run to the ground.
fn sources(m: &Model, net: &ddc_model::MepNetwork, family: &BTreeMap<i64, String>) -> BTreeMap<String, Vec<String>> {
    let system: BTreeMap<i64, i64> = net.edges.iter().map(|e| (e.0, m.mep_run(e.0).unwrap().system)).collect();
    let mut part: Vec<usize> = (0..net.nodes.len()).collect();
    fn root(part: &mut [usize], mut i: usize) -> usize {
        while part[i] != i {
            part[i] = part[part[i]];
            i = part[i];
        }
        i
    }
    for (_, a, b) in &net.edges {
        let (a, b) = (root(&mut part, *a), root(&mut part, *b));
        part[a] = b;
    }
    let mut out = BTreeMap::new();
    for sys in m.mep_systems().unwrap().into_iter().filter(|s| s.kind != SystemKind::Sanitary) {
        // part: its ends at terminals, whether a plant is on it, a point of it
        let mut parts: BTreeMap<usize, (usize, bool, (f64, f64, f64))> = BTreeMap::new();
        // the boards of the storeys share one feeder
        let mut feeders: BTreeSet<usize> = BTreeSet::new();
        for (_, a, b) in net.edges.iter().filter(|e| system[&e.0] == sys.id) {
            for n in [*a, *b] {
                let r = root(&mut part, n);
                let p = parts.entry(r).or_insert((0, false, net.nodes[n].at));
                if let Some((comp, port)) = &net.nodes[n].port {
                    if port == "Main" {
                        feeders.insert(r);
                    }
                    // a water heater feeds hot water only; cold water and power come to it
                    let plant = PLANT.contains(&family[comp].as_str()) && (family[comp] != "Water Heater" || port == "Hot") && (family[comp] != "Fire Pump" || port == "Outlet");
                    p.0 += usize::from(!plant);
                    p.1 |= plant;
                }
            }
        }
        let none = parts.is_empty().then(|| "nothing of it is laid".to_string());
        let cut = parts.values().filter(|p| !p.1).map(|p| format!("{} ends at {:.1?} without a plant", p.0, p.2));
        let split = (feeders.len() > 1).then(|| format!("boards on {} separate feeders", feeders.len()));
        out.insert(sys.name, none.into_iter().chain(cut).chain(split).collect());
    }
    out
}

/// Prints where the ducts run, what they serve and the beams over them.
fn ducts(m: &Model, name: &str) {
    for s in m.mep_systems().unwrap() {
        for id in m.mep_runs(Some(s.id)).unwrap() {
            let r = m.mep_run(id).unwrap();
            if r.section.domain == ddc_geom::mep::Domain::Duct {
                println!("MEP-DUCT {name} {} run {id} {:?} {:.2?}", s.name, r.section.shape, r.points);
            }
        }
    }
    for p in m.component_ports(None).unwrap().into_iter().filter(|p| p.domain == ddc_geom::mep::Domain::Duct) {
        println!("MEP-GRILLE {name} comp:{}/{} {:.2?} {:.1?} {:.2} {:?}", p.comp, p.name, p.at, p.dir, p.size, p.height);
    }
    for (level, _, z) in m.level_list().unwrap() {
        println!("MEP-BEAMS {name} level {level} z {z:.2} under {:.2?} {:.2?}", m.mep_underside(level), m.mep_beams_at(level).unwrap()[1]);
    }
}

/// Drains that lie level: each piece of 0.5 m and more must fall.
fn level_drains(m: &Model) -> Vec<String> {
    let systems = m.mep_systems().unwrap();
    let mut out = vec![];
    for s in systems.iter().filter(|s| s.kind == SystemKind::Sanitary) {
        for id in m.mep_runs(Some(s.id)).unwrap() {
            for w in m.mep_run(id).unwrap().points.windows(2) {
                let run = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
                if run >= 0.5 && (w[1].2 - w[0].2).abs() < 0.01 * run {
                    out.push(format!("run {id} {:?} {:?}", w[0], w[1]));
                }
            }
        }
    }
    out
}

fn score_cables(m: &Model, s: &mut Score) {
    let fill = m.mep_cable_fill().unwrap().runs;
    s.cabled = fill.len();
    s.trays = fill.iter().filter(|f| f.domain.name() == "cable_tray").count();
    s.fullest = fill.iter().map(|f| f.fill).fold(0.0, f64::max);
    for f in fill.iter().filter(|f| f.fill > ddc_model::cable_fill_limit() + 1e-6) {
        println!("MEP-OVERFULL {f:?} {:?}", m.mep_run(f.run).unwrap().section);
    }
    // circuits, cables and route metres per panel: a check that fewer pieces lose no service
    let mut panels: Vec<i64> = m.circuits(None).unwrap().iter().map(|c| c.spec.panel).collect();
    panels.dedup();
    for p in panels {
        let rows = m.cable_log(p, "tray").unwrap_or_default();
        let len: f64 = rows.iter().map(|r| r.route).sum();
        let unrouted = rows.iter().filter(|r| !(r.route > 0.0)).count();
        s.cables += rows.len();
        eprintln!("MEP-CABLES panel {p} cables {} unrouted {unrouted} route {len:.1} m", rows.len());
    }
}

/// The ends a reply names as not connected.
fn named(reply: &J) -> BTreeSet<(i64, String)> {
    let mut out = BTreeSet::new();
    for by in reply["not_connected"].as_object().into_iter().flat_map(|o| o.values()) {
        for (port, ids) in by.as_object().into_iter().flatten() {
            for r in ids.as_array().into_iter().flatten().filter_map(J::as_str) {
                let (a, b) = r.split_once('-').unwrap_or((r, r));
                out.extend((a.parse::<i64>().unwrap()..=b.parse().unwrap()).map(|c| (c, port.clone())));
            }
        }
    }
    out
}

/// One call in a turn of its own, given as long as a whole building takes in a debug build.
pub fn draft(ed: &mut Editor, call: Script) -> (ddc_app::ai::UiSession, std::sync::Arc<ddc_ai::fake::ScriptedProvider>) {
    std::env::set_var("DDC_LAYOUT_TRACE", "1");
    let provider = ddc_ai::fake::ScriptedProvider::new(script(vec![call]));
    let mut s = start(ed, cfg(provider.clone()));
    s.end_layout_after(usize::MAX);
    whole_turn(&mut s, ed);
    (s, provider)
}

/// A turn that lays services: a slow runner needs more than the usual wait.
fn whole_turn(s: &mut ddc_app::ai::UiSession, ed: &mut Editor) {
    let view = view_of(ed);
    s.send_turn(ed, "go".to_string(), view, Mode::Propose).unwrap();
    let t = Instant::now();
    while !s.wait_idle(ed, WAIT) {
        assert!(t.elapsed().as_secs() < 900, "the turn did not finish: {}", s.idle_report());
    }
}

/// What the longest phases since the last call took: seconds and calls.
fn split(what: &str) {
    let mut p = ddc_model::perf::take();
    p.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    let spans: Vec<String> = p.iter().take(25).map(|p| format!("{} {:.2}/{}", p.name, p.ms / 1e3, p.calls)).collect();
    println!("MEP-SPLIT {what}: {}", spans.join(", "));
}

/// The calls in one turn; a layout among them ends when it is done, not by the clock.
fn run_whole(ed: &mut Editor, calls: Vec<Script>) -> (ddc_app::ai::UiSession, std::sync::Arc<ScriptedProvider>) {
    let provider = ScriptedProvider::new(script(calls));
    let mut s = start(ed, cfg(provider.clone()));
    s.end_layout_after(usize::MAX);
    whole_turn(&mut s, ed);
    (s, provider)
}

/// Drafts the calls in one turn each and applies what they planned.
fn go(ed: &mut Editor, s: &mut Score, calls: Vec<(&str, J)>) {
    for (name, args) in calls {
        s.calls += 1;
        let t = Instant::now();
        let (mut ses, p) = draft(ed, tool(name, args));
        s.seconds += t.elapsed().as_secs_f64();
        split("rest of the draft");
        for (text, bad) in tool_results(&p) {
            s.refused += bad as usize;
            s.replies.extend(serde_json::from_str::<J>(&text).ok());
            if name == "layout_services" || bad {
                println!("MEP-REPLY {name} {text}");
            }
        }
        if ses.plan().is_some_and(|p| !p.items.is_empty()) {
            let blocked = ses.plan().is_some_and(|p| {
                p.issues.iter().any(|i| i.level == ddc_app::ai::validate::IssueLevel::Block && !matches!(i.text_key, "ai.issue.too_large" | "ai.issue.delete_large"))
            });
            if blocked {
                s.refused += 1;
                println!("MEP-BLOCKED {name} {:?}", ses.plan().map(|p| p.issues.iter().take(3).cloned().collect::<Vec<_>>()));
                continue;
            }
            if name == "layout_services" {
                let t = Instant::now();
                ses.set_checked(vec![]);
                while !ses.wait_idle(ed, WAIT) {
                    assert!(t.elapsed().as_secs() < 600, "the draft was not replayed: {}", ses.idle_report());
                }
                s.replay_s = t.elapsed().as_secs_f64();
                split("replay");
                assert_eq!(state_of(&ses), (1, None), "a replay computed the layout again");
            }
            let t = Instant::now();
            apply_and_check(&mut ses, ed);
            s.apply_s += t.elapsed().as_secs_f64();
            split("apply");
        }
    }
}

/// How often the drafted layout was computed, and its conflict.
fn state_of(s: &ddc_app::ai::UiSession) -> (usize, Option<String>) {
    let p = s.plan().expect("a plan");
    let it = p.items.iter().find_map(|i| ddc_app::ai::services::layout_of(&i.op).map(|l| (l.times(), i.conflict.clone())));
    it.expect("a layout in the plan")
}

fn comps(m: &Model, level: i64, family: &str) -> Vec<String> {
    let q = "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             WHERE c.level=?1 AND f.name=?2 ORDER BY c.id";
    let mut st = m.sql().prepare(q).unwrap();
    let v = st.query_map(rusqlite::params![level, family], |r| r.get::<_, i64>(0)).unwrap();
    v.map(|r| format!("comp:{}", r.unwrap())).collect()
}

/// The way there is without the layout: storey by storey, a grid of terminals, a riser at one
/// point and a route per system.
fn one_by_one(ed: &mut Editor, s: &mut Score, at: (f64, f64), sprinklers: bool) {
    let (x, y) = at;
    for (level, _, _) in ed.model.level_list().unwrap() {
        let fill = |f: &str, t: &str, a: f64| json!({"title": f, "level": level, "fill": {"family": f, "type": t, "max_area_m2": a}});
        go(ed, s, vec![
            ("place_fixtures", fill("Supply Diffuser", "600x600", 40.0)),
            ("place_fixtures", fill("Exhaust Grille", "400x400", 60.0)),
            ("place_fixtures", fill("Ceiling Panel Light", "600x1200", 14.0)),
            ("route_mep", json!({"title": "Supply", "kind": "supply_air", "level": level, "from": {"riser": [x, y]}})),
            ("route_mep", json!({"title": "Extract", "kind": "return_air", "level": level, "from": {"riser": [x + 1.0, y]}})),
            ("supply_fixtures", json!({"title": "Water", "level": level, "riser": [x, y + 1.5]})),
            ("place_fixtures", json!({"title": "Board", "level": level, "items": [{"family": "Distribution Board", "type": "400x600", "at": [x, y, 1.2]}]})),
        ]);
        if sprinklers {
            go(ed, s, vec![
                ("place_fixtures", fill("Sprinkler Head", "Pendent", 12.0)),
                ("route_mep", json!({"title": "Sprinkler", "kind": "sprinkler", "level": level, "from": {"riser": [x - 1.0, y]}})),
            ]);
        }
        if let Some(b) = comps(&ed.model, level, "Distribution Board").first() {
            go(ed, s, vec![("power_devices", json!({"title": "Power", "level": level, "panel": b}))]);
        }
    }
}

fn line(name: &str, how: &str, s: &Score) -> String {
    format!(
        "MEP-SERVICES {name} {how}: calls {} (refused {}), {} {:.1} s in the calls, {:.1} s to replay the draft, {:.1} s to apply and check, devices {}, loose connectors {} of {}, open ends {}, clashes services {} structure {} {:?}, cabled pieces {} ({} tray) fullest {:.0} %, rooms {:?}, fed {:?}\n  {}",
        s.calls, s.refused, if cfg!(debug_assertions) { "debug" } else { "release" }, s.seconds, s.replay_s, s.apply_s, s.devices, s.loose, s.ports, s.open_ends, s.clash_services, s.clash_structure, s.crossed, s.cabled, s.trays, s.fullest * 100.0, s.rooms, s.fed,
        s.first.join("\n  ")
    )
}

/// The building laid out by one call, scored.
fn after(name: &str) -> Score {
    let mut ed = build(name);
    let mut s = Score::default();
    go(&mut ed, &mut s, vec![("layout_services", json!({"title": "Building services"}))]);
    score(&ed.model, &mut s);
    score_cables(&ed.model, &mut s);
    let l = line(name, "after", &s);
    println!("{l}");
    for p in &s.places {
        println!("MEP-AT {name} {p}");
    }
    for (sys, cut) in &s.sources {
        println!("MEP-FED {name} {sys}: {}", if cut.is_empty() { "yes".to_string() } else { format!("no, {}", cut.join("; ")) });
    }
    ducts(&ed.model, name);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for id in ed.model.mep_runs(None).unwrap() {
        std::hash::Hash::hash(&format!("{id} {:?}", ed.model.mep_run(id).unwrap()), &mut h);
    }
    println!("MEP-HASH {name} {:016x}", std::hash::Hasher::finish(&h));
    println!("MEP-REPLY-WHY {name} assumed {} not_done {}", s.replies[0]["assumptions"], s.replies[0]["not_done"]);
    let cut: BTreeSet<&String> = s.sources.iter().filter(|(_, cut)| !cut.is_empty()).map(|(n, _)| n).collect();
    let told: BTreeSet<&String> = s.replies[0]["no_source"].as_object().into_iter().flat_map(|o| o.keys()).collect();
    assert_eq!(told, cut, "parts without a source the reply hides or invents\n{l}");
    let unfed: Vec<_> = s.sources.iter().filter(|(_, cut)| !cut.is_empty()).collect();
    assert!(!s.sources.is_empty() && unfed.is_empty(), "without a source: {unfed:?}\n{l}");
    assert_eq!(s.refused, 0, "{l}");
    assert_eq!(s.open_ends, 0, "{l}");
    assert_eq!(s.clash_structure, 0, "{l}");
    assert_eq!(s.clash_services, 0, "{l}");
    // whatever water or drains there are, the points the site is joined at are told with their size
    let site: BTreeMap<&str, &J> =
        s.replies[0]["site_connections"].as_array().unwrap().iter().map(|p| (p["system"].as_str().unwrap(), p)).collect();
    println!("MEP-SITE {name} {}", s.replies[0]["site_connections"]);
    assert!(site["Power"]["flow"].as_str().unwrap().ends_with("kW connected"), "{site:?}");
    for (system, kind) in [("Cold water", SystemKind::ColdWater), ("Fire water", SystemKind::Sprinkler), ("Waste", SystemKind::Sanitary)] {
        let laid = s.rooms.contains_key(kind.name());
        assert_eq!(site.contains_key(system), laid, "{system}: {site:?}\n{l}");
        assert!(!laid || site[system]["size"].as_str().is_some_and(|z| !z.is_empty()), "{site:?}");
    }
    let told: u64 = s.replies[0]["crossings"].as_array().unwrap().iter().map(|c| c["count"].as_u64().unwrap()).sum();
    assert_eq!(told as usize, s.clash_services + s.clash_structure, "crossings the reply hides\n{l}");
    // what the app itself checks after an Apply finds no run in the structure that this count misses
    let found = ddc_model::checks::run_all(&ed.model, Some(&["clashes"]), &ddc_model::checks::CheckScope::All, 500).unwrap();
    let hit = found.iter().filter(|f| f.measure.as_ref().is_some_and(|v| v.unit == "m3" && v.value > 1e-6) && f.elements.iter().any(|e| e.0 == "mep_run"));
    let hit: Vec<_> = hit.map(|f| (&f.elements, f.at)).collect();
    for h in &hit {
        println!("MEP-CHECK {name} {h:?}");
    }
    assert_eq!(hit.len(), s.clash_structure, "{hit:?}\n{l}");
    assert!(s.cabled > 0 && s.fullest <= ddc_model::cable_fill_limit() + 1e-6, "{l}");
    assert_eq!(level_drains(&ed.model), Vec::<String>::new(), "{l}");
    let told = named(&s.replies[0]);
    let silent: Vec<_> = s.loose_ports.difference(&told).collect();
    assert!(silent.is_empty(), "not named in the reply: {silent:?}\n{l}");
    s
}

/// The time of one layout in release: a house within 3 s, a school within 12 s, an office of five
/// storeys within 20 s. Runner speeds differ, so it is a timing test (tests/timing.txt).
#[test]
fn layouts_of_a_house_a_school_and_an_office_keep_their_time() {
    if cfg!(debug_assertions) {
        return;
    }
    let over: Vec<String> = [("house_garage", 3.0), ("school", 12.0), ("office5", 20.0)]
        .into_iter()
        .map(|(name, budget)| (name, budget, after(name).seconds))
        .filter(|t| t.2 >= t.1)
        .map(|(name, budget, s)| format!("{name} {s:.1} s of {budget} s"))
        .collect();
    assert!(over.is_empty(), "{over:?}");
}

fn before(name: &str, at: (f64, f64), sprinklers: bool) {
    let mut ed = build(name);
    let mut s = Score::default();
    one_by_one(&mut ed, &mut s, at, sprinklers);
    score(&ed.model, &mut s);
    score_cables(&ed.model, &mut s);
    println!("{}", line(name, "before", &s));
    assert!(s.calls > 1);
}

#[test]
fn services_of_a_house_come_from_one_call() {
    let s = after("house_garage");
    // loads served, pinned at the last layout known good: loose connectors alone miss a cut-off storey
    assert!(s.cables >= 41, "cables {} of 41: {s:?}", s.cables);
    for k in [SystemKind::SupplyAir, SystemKind::ReturnAir, SystemKind::Heating, SystemKind::ColdWater, SystemKind::HotWater, SystemKind::Power] {
        assert!(s.fed.contains(k.name()), "{} has no plant: {s:?}", k.name());
    }
    assert!(s.rooms[SystemKind::Sanitary.name()] >= 2, "{s:?}");
}

#[test]
fn services_of_an_office_come_from_one_call() {
    let s = after("office5");
    // loads served, pinned at the last layout known good: loose connectors alone miss a cut-off storey
    assert!(s.cables >= 560, "cables {} of 560: {s:?}", s.cables);
    for k in [SystemKind::SupplyAir, SystemKind::ReturnAir, SystemKind::Sprinkler, SystemKind::Heating, SystemKind::Power] {
        assert!(s.fed.contains(k.name()), "{} has no plant: {s:?}", k.name());
    }
    assert!(s.rooms[SystemKind::SupplyAir.name()] >= 10, "{s:?}");
}

#[test]
fn services_of_a_school_come_from_one_call() {
    let s = after("school");
    // loads served, pinned at the last layout known good: loose connectors alone miss a cut-off storey
    assert!(s.cables >= 269, "cables {} of 269: {s:?}", s.cables);
    assert!(s.rooms[SystemKind::SupplyAir.name()] >= 12, "{s:?}");
    assert!(s.rooms[SystemKind::Heating.name()] >= 12, "{s:?}");
}

#[test]
fn services_of_a_hall_come_from_one_call() {
    let s = after("warehouse");
    // loads served, pinned at the last layout known good: loose connectors alone miss a cut-off storey
    assert!(s.cables >= 133, "cables {} of 133: {s:?}", s.cables);
    assert!(s.fed.contains(SystemKind::SupplyAir.name()) && s.fed.contains(SystemKind::Sprinkler.name()), "{s:?}");
}

#[test]
fn services_one_network_at_a_time_scored_the_same_way() {
    before("house_garage", (1.5, 5.0), false);
    before("school", (15.0, 9.0), false);
}

#[test]
fn services_of_an_office_one_network_at_a_time() {
    before("office5", (20.0, 10.0), true);
}

#[test]
fn services_of_a_hall_one_network_at_a_time() {
    before("warehouse", (3.0, 3.0), true);
}

/// The card names the system and counts its ends while the call runs, and a stop ends it there
/// with nothing in the draft.
#[test]
fn a_running_layout_counts_and_stops() {
    let mut ed = build("office5");
    let provider = ddc_ai::fake::ScriptedProvider::new(script(vec![tool("layout_services", json!({"title": "S"}))]));
    let mut s = start(&mut ed, cfg(provider));
    let view = view_of(&ed);
    s.send_turn(&ed, "go".to_string(), view, ddc_ai::Mode::Propose).unwrap();
    let t = Instant::now();
    let seen = loop {
        let idle = s.wait_idle(&mut ed, std::time::Duration::from_millis(5));
        assert!(!idle, "the call ended before a count was shown");
        if let Some(v) = s.tool_now().filter(|v| v.counts.1 > 0 && v.counts.0 > 0) {
            break v;
        }
        assert!(t.elapsed().as_secs() < 600, "no count was shown");
    };
    assert!(seen.counts.0 <= seen.counts.1 && seen.detail.contains(": "), "{:?} {}", seen.counts, seen.detail);
    let t = Instant::now();
    s.cancel_tool();
    assert!(s.wait_idle(&mut ed, WAIT), "{}", s.idle_report());
    println!("MEP-CANCEL after {:.1} s", t.elapsed().as_secs_f64());
    assert!(t.elapsed().as_secs() < 30, "the stop took {:?}", t.elapsed());
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "a stopped layout left something in the draft");
}

/// A changed building makes the drafted layout out of date and computes nothing; the person asks
/// for it again, sees it run, and may stop it.
#[test]
fn a_changed_building_dates_the_layout_until_it_is_asked_for_again() {
    let mut ed = build("house_garage");
    let (mut s, _) = draft(&mut ed, tool("layout_services", json!({"title": "S", "systems": ["water"]})));
    assert_eq!(state_of(&s), (1, None));
    let level = ed.model.level_list().unwrap()[0].0;
    let wt = ed.model.sql().query_row("SELECT wtype FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
    let mut x = 60.0;
    let mut change = |ed: &mut Editor, s: &mut ddc_app::ai::UiSession, times: usize| {
        x += 5.0;
        ed.model
            .add_wall(&ddc_model::WallSpec {
                a: (x, 60.0),
                b: (x, 64.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        let t = Instant::now();
        while !state_of(s).1.is_some_and(|c| ddc_app::ai::services::is_out_of_date(&c)) {
            s.wait_idle(ed, std::time::Duration::from_millis(200));
            assert!(t.elapsed().as_secs() < 60, "not out of date: {:?}", state_of(s));
        }
        assert_eq!(state_of(s).0, times, "the change computed the layout");
    };
    let item = |s: &ddc_app::ai::UiSession| s.plan().unwrap().items[0].id;
    change(&mut ed, &mut s, 1);
    let id = item(&s);
    s.lay_again(id);
    assert!(s.wait_idle(&mut ed, WAIT), "{}", s.idle_report());
    assert_eq!(state_of(&s), (2, None));
    assert!(s.plan().unwrap().items[0].checked);
    // stopped: still out of date, and the draft stays
    change(&mut ed, &mut s, 2);
    s.lay_again(id);
    while s.tool_now().is_none() {
        assert!(!s.wait_idle(&mut ed, std::time::Duration::from_millis(1)), "it ended before it was shown");
    }
    s.cancel_tool();
    assert!(s.wait_idle(&mut ed, WAIT), "{}", s.idle_report());
    let (times, why) = state_of(&s);
    assert!(times == 2 && why.is_some_and(|c| ddc_app::ai::services::is_out_of_date(&c)));
}

/// A second layout of the same systems would lie in the first: it is refused at once and names
/// the item; after a drop the same call works again, and other systems are laid beside it.
#[test]
fn a_layout_over_a_drafted_one_is_refused_at_once() {
    let mut ed = build("house_garage");
    let lay = |systems: J| tool("layout_services", json!({"title": "S", "systems": systems}));
    let water = || lay(json!(["water"]));
    let whole = tool("layout_services", json!({"title": "S"}));
    let calls = vec![water(), water(), whole, tool("drop_item", json!({"item": 1})), water(), lay(json!(["power"]))];
    let t = Instant::now();
    let (s, p) = run_whole(&mut ed, calls);
    let got = tool_results(&p);
    println!("MEP-TWICE {:.1} s {got:?}", t.elapsed().as_secs_f64());
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [false, true, true, false, false, false], "{got:?}");
    for (text, _) in &got[1..3] {
        assert!(text.contains("item 1 ") && text.contains("water") && text.contains("drop_item"), "{text}");
    }
    let spent = s.tool_times()["layout_services"].clone();
    assert!(spent.refused.as_secs_f64() < 1.0, "{spent:?}");
    assert_eq!(s.plan().unwrap().items.len(), 2);
}

/// A layout whose time is over keeps the systems it laid, names those it did not come to and has
/// nothing of them in the draft; the call it asks for lays them.
#[test]
fn a_layout_out_of_time_names_what_is_left_and_the_next_call_lays_it() {
    let mut ed = build("house_garage");
    let asked = ["heating", "water", "power"];
    let lay = |systems: J| tool("layout_services", json!({"title": "S", "systems": systems}));
    let calls = vec![lay(json!(asked)), lay(json!(asked)), lay(json!(["water", "power"]))];
    let provider = ScriptedProvider::new(script(calls));
    let mut s = start(&mut ed, cfg(provider.clone()));
    // heating and its return are planned, the water is not
    s.end_layout_after(2);
    whole_turn(&mut s, &mut ed);
    let got = tool_results(&provider);
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [false, true, false], "{got:?}");
    let first: J = serde_json::from_str(&got[0].0).unwrap();
    println!("MEP-LATE {first}");
    let names = |r: &J| -> Vec<String> {
        r["systems"].as_array().unwrap().iter().map(|s| s["system"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(first["systems_left"]["systems"], json!(["power", "water"]), "{first}");
    assert!(names(&first).iter().all(|n| n.starts_with("Heating")) && first["unfinished"].is_string(), "{first}");
    assert!(first["plant"].as_array().unwrap().iter().all(|p| p["unit"] == "Heat Generator"), "{first}");
    assert!(got[1].0.contains("heating") && got[1].0.contains("power, water it left"), "{}", got[1].0);
    let next: J = serde_json::from_str(&got[2].0).unwrap();
    assert!(next.get("systems_left").is_none(), "{next}");
    let laid = names(&next);
    assert!(laid.contains(&"Cold water".to_string()) && laid.contains(&"Power".to_string()), "{next}");
    assert_eq!(s.plan().unwrap().items.len(), 2);
    apply_and_check(&mut s, &mut ed);
}

/// A school on a slow computer: the time ends after the drains. The answer and the card name the
/// water and the power, and the call the answer asks for joins them to the site, on the fixtures
/// that are there.
#[test]
fn a_school_cut_after_its_drains_gets_water_and_power_from_the_next_call() {
    use ddc_app::ai::services::layout_of;
    let lay = |systems: J| tool("layout_services", json!({"title": "S", "systems": systems}));
    for plans in 1..=6 {
        let mut ed = build("school");
        let provider = ScriptedProvider::new(script(vec![lay(json!(["drainage", "water", "power"])), lay(json!(["water", "power"]))]));
        let mut s = start(&mut ed, cfg(provider.clone()));
        s.end_layout_after(plans);
        whole_turn(&mut s, &mut ed);
        let got = tool_results(&provider);
        let Ok(first) = serde_json::from_str::<J>(&got[0].0) else { continue };
        if first["systems_left"]["systems"] != json!(["power", "water"]) {
            continue;
        }
        println!("MEP-SLOW after {plans} plans: {first}");
        assert!(!got[1].1, "{}", got[1].0);
        let kinds = layout_of(&s.plan().unwrap().items[0].op).unwrap().report.lock().unwrap().left_kinds();
        assert!(kinds.contains(&SystemKind::ColdWater) && kinds.contains(&SystemKind::Power), "{kinds:?}");
        let next: J = serde_json::from_str(&got[1].0).unwrap();
        assert!(next.get("systems_left").is_none(), "{next}");
        assert!(!next["assumptions"].to_string().contains("fixtures placed"), "fixtures placed twice: {next}");
        let site: Vec<&str> = next["site_connections"].as_array().unwrap().iter().map(|p| p["system"].as_str().unwrap()).collect();
        assert!(site.contains(&"Cold water") && site.contains(&"Power"), "{next}");
        apply_and_check(&mut s, &mut ed);
        return;
    }
    panic!("no end of the time leaves the drains laid and water and power out");
}

/// A call whose time is over before its first system says so and leaves the draft as it was.
#[test]
fn a_layout_with_no_time_leaves_the_draft_as_it_was() {
    let mut ed = build("house_garage");
    let call = || tool("layout_services", json!({"title": "S", "systems": ["heating", "power"]}));
    let provider = ScriptedProvider::new(script(vec![call(), call()]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.end_layout_after(0);
    whole_turn(&mut s, &mut ed);
    let got = tool_results(&provider);
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [true, false], "{got:?}");
    assert!(got[0].0.contains("before a system was laid"), "{}", got[0].0);
    assert_eq!(s.plan().unwrap().items.len(), 1);
    apply_and_check(&mut s, &mut ed);
}

/// Systems a layout found nothing for are not taken: once the hall has a sink, its water is laid.
#[test]
fn a_system_without_ends_may_be_asked_for_again() {
    let mut ed = build("warehouse");
    let level = ed.model.level_list().unwrap()[0].0;
    let lay = |systems: J| tool("layout_services", json!({"title": "S", "systems": systems}));
    let sink = json!({"title": "Sink", "level": level, "items": [{"family": "Sink", "type": "800x500", "at": [5.0, 5.0, 0.0]}]});
    let (_, p) = run_whole(&mut ed, vec![lay(json!(["water", "power"])), tool("place_fixtures", sink), lay(json!(["water"])), lay(json!(["power"]))]);
    let got = tool_results(&p);
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [false, false, false, true], "{got:?}");
    assert!(!got[0].0.contains("Cold water") && got[2].0.contains("Cold water"), "{got:?}");
}

/// Views the set of `ed` composes to be measured, and the steps it counts.
fn set_work(ed: &Editor) -> (u64, usize) {
    let (o, lang) = ddc_app::ai::dset_tool::options_for(&ed.model, &json!({}), "en").unwrap();
    let steps = std::rc::Rc::new(std::cell::Cell::new(0));
    let to = steps.clone();
    let before = ddc_io::sheets::views_measured();
    ddc_io::sheets::counting(std::rc::Rc::new(move |_, total| to.set(total)), || {
        ddc_app::sheet_view::plan_drawing_set_in(ed, &o, lang).unwrap()
    });
    (ddc_io::sheets::views_measured() - before, steps.get())
}

/// Drawings asked for right after a layout: the service plans are new work, and no view is
/// composed more often than there are scales to try (1:50 to 1:500).
#[test]
fn a_drawing_set_after_a_layout_measures_a_view_once_per_scale() {
    let mut ed = build("house_garage");
    let (bare, _) = set_work(&ed);
    let calls = vec![tool("layout_services", json!({"title": "S"})), tool("create_drawing_set", json!({"title": "D"}))];
    let (mut s, p) = run_whole(&mut ed, calls);
    let got = tool_results(&p);
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [false, false], "{got:?}");
    apply_and_check(&mut s, &mut ed);
    let plans: usize = ed
        .model
        .sql()
        .query_row("SELECT count(*) FROM (SELECT DISTINCT level, domain FROM mep_run)", [], |r| r.get::<_, i64>(0))
        .unwrap() as usize;
    let (full, steps) = set_work(&ed);
    println!("MEP-SET {plans} service plans, {bare} views measured before, {full} after, {steps} steps");
    assert!(plans > 0 && steps > plans, "{plans} service plans, {steps} steps");
    assert!(full <= 5 * (bare + plans as u64), "{full} views measured, {bare} without the {plans} service plans");
}

/// A set tells every step it does; a stop asked for at any of them is heard before the next.
#[test]
fn a_drawing_set_counts_its_views_and_stops_at_any_of_them() {
    use std::{cell::RefCell, rc::Rc};
    let ed = build("house_garage");
    let (o, lang) = ddc_app::ai::dset_tool::options_for(&ed.model, &json!({}), "en").unwrap();
    // the counts told, and whether the set was made; the stop comes from the count itself
    let plan = |stop_at: usize| {
        let tok = ddc_geom::cancel::Token::new();
        let told: Rc<RefCell<Vec<(usize, usize)>>> = Rc::default();
        let (t, to) = (tok.clone(), told.clone());
        let tell = Rc::new(move |done: usize, total: usize| {
            to.borrow_mut().push((done, total));
            if done == stop_at {
                t.cancel();
            }
        });
        let made = ddc_geom::cancel::scope(&tok, || {
            ddc_io::sheets::counting(tell, || ddc_app::sheet_view::plan_drawing_set_in(&ed, &o, lang)).is_ok()
        });
        let told = told.borrow().clone();
        (told, made)
    };
    let (all, made) = plan(usize::MAX);
    let last = *all.last().unwrap();
    println!("SET-COUNT {all:?}");
    assert!(made && last.0 > 3, "{all:?}");
    assert!(all.windows(2).all(|w| w[1].0 == w[0].0 + 1 || w[1].0 == w[0].0) && all.iter().all(|c| c.0 <= c.1), "{all:?}");
    for k in [1, last.0 / 2, last.0 - 1] {
        let (told, made) = plan(k);
        assert!(!made, "stopped at {k} of {}", last.1);
        assert_eq!(told.iter().map(|c| c.0).max(), Some(k), "a step after the stop at {k}");
    }
}

/// The regional setting gates the layout as it gates every automatic service.
#[test]
fn the_layout_is_refused_where_automatic_services_are_off() {
    let mut ed = build("house_garage");
    ed.model.set_ai_policy(ddc_app::ai::mep_gate::POLICY_MEP_AUTO, "0").unwrap();
    let calls: Vec<Script> = vec![tool("layout_services", json!({"title": "S", "systems": ["water"]}))];
    let (_, p) = run_whole(&mut ed, calls);
    let (text, bad) = tool_results(&p).remove(0);
    assert!(bad && text.contains("gen.mep_auto"), "{text}");
}

/// Every air terminal of the office is joined, and each storey takes out what it blows in.
#[test]
fn every_air_terminal_of_the_office_is_joined() {
    let mut ed = build("office5");
    let mut s = Score::default();
    go(&mut ed, &mut s, vec![("layout_services", json!({"title": "Building services"}))]);
    score(&ed.model, &mut s);
    let cut: Vec<&String> = s.places.iter().filter(|p| p.contains("Exhaust Grille") || p.contains("Diffuser")).collect();
    assert!(cut.is_empty(), "{cut:#?}");
    let (mut grilles, levels) = (0, ed.model.level_list().unwrap());
    for (level, name, _) in &levels {
        let flow = |family: &str| -> (usize, f64) {
            let ids = comps(&ed.model, *level, family);
            let of = |c: &String| ed.model.mep_port_flow(c[5..].parse().unwrap(), "Air").unwrap();
            (ids.len(), ids.iter().map(of).sum())
        };
        let (out, supply) = (flow("Exhaust Grille"), flow("Supply Diffuser"));
        grilles += out.0;
        assert!(supply.1 > 0.0 && (supply.1 - out.1).abs() <= 0.05 * supply.1, "{name}: {supply:?} in, {out:?} out");
    }
    assert!(grilles >= 60, "{grilles} grilles");
}

/// Probe: the same layouts with the sizing as it was and as it is, in turns on one machine. It
/// always ends red, so that its numbers are kept.
#[test]
fn zz_probe_sizing_time_before_and_after() {
    let mut out = vec![];
    for (name, turns) in [("office5", 2), ("school", 1)] {
        for turn in 0..turns {
            // the second turn runs the other way round, so neither side always comes first
            for four in [turn == 0, turn != 0] {
                let mut ed = build(name);
                if four {
                    std::env::set_var("DDC_PROBE_FOUR", "1");
                }
                let t = Instant::now();
                let (_ses, _p) = draft(&mut ed, tool("layout_services", json!({"title": "Building services"})));
                let took = t.elapsed().as_secs_f64();
                std::env::remove_var("DDC_PROBE_FOUR");
                out.push(format!("{name} {} {took:.1} s", if four { "before" } else { "after" }));
                println!("SIZING-TIME {}", out.last().unwrap());
            }
        }
    }
    panic!("SIZING-TIME {out:?}");
}
