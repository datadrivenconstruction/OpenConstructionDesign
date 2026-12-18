// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Services routed from a chat request end on the family connectors: every target reached, the
//! last piece at the connector's size and along its direction, clear of structure, and the reply
//! names what was not connected. Ten requests over one small office floor, scored together.

use crate::e2e_ai_common::*;
use ddc_ai::fake::Script;
use ddc_app::editor::Editor;
use ddc_model::{MepIssue, Model};
use serde_json::{json, Value as J};

/// Ground floor 22 x 8 m under a level at 3.5 m: offices 2.01 (x 0-6) and 2.02 (6-12), wet
/// room 2.03 (12-16), plant room 2.04 (16-22), doors from the south, a riser shaft in the wet
/// room's north-east corner. The editor, the shaft and the walls (south, east, north, west, then
/// x=6, x=12 and x=16 drawn north to south).
fn floor() -> (Editor, i64, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let upper = add_level(&mut ed, "Level 2", 3.5);
    let p = [(0.0, 0.0), (22.0, 0.0), (22.0, 8.0), (0.0, 8.0)];
    let mut walls: Vec<i64> = (0..4).map(|i| add_wall(&mut ed, ground, p[i], p[(i + 1) % 4])).collect();
    walls.push(add_wall(&mut ed, ground, (6.0, 8.0), (6.0, 0.0)));
    walls.push(add_wall(&mut ed, ground, (12.0, 8.0), (12.0, 0.0)));
    walls.push(add_wall(&mut ed, ground, (16.0, 8.0), (16.0, 0.0)));
    for along in [2.0, 8.0, 13.0, 18.0] {
        add_door(&mut ed, walls[0], along);
    }
    let rooms = [("Office", "2.01", 3.0), ("Office", "2.02", 9.0), ("WC", "2.03", 14.0), ("Plant", "2.04", 19.0)];
    for (name, number, x) in rooms {
        let r = ddc_model::RoomSpec { level: ground, name: name.into(), number: number.into(), point: (x, 4.0), height: 2.8 };
        ed.model.add_room(&r).unwrap();
    }
    let ring = vec![(14.8, 6.8), (15.6, 6.8), (15.6, 7.6), (14.8, 7.6)];
    let shaft = ed
        .model
        .add_shaft(&ddc_model::ShaftSpec { level: ground, top_level: upper, base_offset: 0.0, top_offset: 0.0, ring })
        .unwrap();
    ed.reload().unwrap();
    (ed, shaft, walls)
}

/// A library instance free-standing at (x, y, z above the level), or on `wall` at (along, z).
fn put(ed: &mut Editor, family: &str, ty: &str, at: (f64, f64, f64), wall: Option<i64>) -> i64 {
    let m = &mut ed.model;
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap_or_else(|| panic!("{family}: no type {ty}"));
    let mut s = ddc_model::CompSpec::at(ed.level, ct, at.0, at.1);
    s.at.2 = at.2;
    if let Some(w) = wall {
        s.host = ddc_model::CompHost::Wall(w);
        s.at = (at.0, 0.1, at.2);
    }
    let id = m.add_component(&s).unwrap_or_else(|e| panic!("{family}: {e}"));
    ed.reload().unwrap();
    id
}

fn columns(ed: &mut Editor, at: &[(f64, f64)]) {
    let ct = ed.model.add_catalog_member_type("R 400x400").unwrap();
    for p in at {
        let spec = ddc_model::ColumnSpec {
            level: ed.level,
            top_level: None,
            member_type: ct,
            structural: true,
            at: *p,
            base_offset: 0.0,
            top_offset: 3.5,
            rotation: 0.0,
            top_at: None,
        };
        ed.model.add_column(&spec).unwrap();
    }
    ed.reload().unwrap();
}

/// One request: the editor, the AI's calls, and the connectors that must end up connected
/// (family, connector).
struct Setup {
    ed: Editor,
    calls: Vec<Script>,
    want: Vec<(&'static str, &'static str)>,
}

/// A request by name, the least number of connectors it serves, and how it is set up.
type Case = (&'static str, usize, Box<dyn Fn() -> Setup>);

fn case(name: &'static str, least: usize, f: impl Fn() -> Setup + 'static) -> Case {
    (name, least, Box::new(f))
}

#[derive(Debug, Default, Clone, Copy)]
struct Score {
    total: usize,
    reached: usize,
    sized: usize,
    aimed: usize,
    clashes: usize,
    /// Networks whose fittings do not fit.
    broken: usize,
    /// Targets missed with no word of them in the reply.
    silent: usize,
}

fn nominal_mm(s: &ddc_model::RunSpec) -> f64 {
    match s.dn {
        Some(dn) => dn as f64,
        None => {
            let (w, h) = s.section.shape.wh();
            w.min(h) * 1000.0
        }
    }
}

fn targets(m: &Model, want: &[(&str, &str)]) -> Vec<(i64, String)> {
    let mut out = vec![];
    for (family, conn) in want {
        for c in comps_of(m, &[family]) {
            out.push((c, conn.to_string()));
        }
    }
    out
}

fn score(ed: &Editor, want: &[(&str, &str)], replies: &[(String, bool)]) -> (Score, Vec<String>) {
    let m = &ed.model;
    let ports = m.component_ports(None).unwrap();
    let net = m.mep_network(None).unwrap();
    let checks = m.mep_check_all().unwrap();
    let linked = m.mep_port_links(None).unwrap();
    let routed: Vec<&(String, bool)> = replies.iter().filter(|r| r.0.contains("\"variants\"") || r.1).collect();
    let mut sc = Score::default();
    let mut notes = vec![];
    for (comp, conn) in targets(m, want) {
        sc.total += 1;
        let label = format!("comp:{comp}/{conn}");
        let port = ports.iter().find(|p| p.comp == comp && p.name == conn);
        let node = net.nodes.iter().find(|n| n.port.as_ref().is_some_and(|p| p.0 == comp && p.1 == conn));
        let on = linked.iter().any(|l| l.comp == comp && l.connector == conn && l.system.is_some());
        let (Some(port), Some(node), true) = (port, node, on) else {
            let said = routed.iter().any(|r| r.1 || r.0.contains(&label));
            if !said {
                sc.silent += 1;
            }
            notes.push(format!("{label}: not reached (port {}, said {said})", port.is_some()));
            continue;
        };
        sc.reached += 1;
        let arm = node.arms.iter().find(|a| a.1 < 2).or(node.arms.first());
        match arm.map(|a| m.mep_run(a.0).unwrap()) {
            Some(r) if (nominal_mm(&r) - port.size * 1000.0).abs() <= 1.0 => sc.sized += 1,
            Some(r) => notes.push(format!("{label}: run {} mm at a {} mm connector", nominal_mm(&r), port.size * 1000.0)),
            None => notes.push(format!("{label}: no run at the node")),
        }
        let skew = checks.iter().flat_map(|c| &c.issues).any(|i| {
            matches!(i, MepIssue::PortApproach { comp: c, connector: n, .. } if *c == comp && *n == conn)
        });
        if skew {
            notes.push(format!("{label}: run reaches it off the connector axis"));
        } else {
            sc.aimed += 1;
        }
    }
    for c in &checks {
        for i in c.issues.iter().filter(|i| matches!(i, MepIssue::Network { .. })) {
            sc.broken += 1;
            notes.push(format!("{}: {i:?}", c.name));
        }
    }
    for (text, _) in replies.iter().filter(|r| !r.1) {
        let o = parsed(text);
        if let (Some(v), Some(k)) = (o["variants"].as_array(), o["chosen"].as_u64()) {
            sc.clashes += v.get(k as usize).and_then(|x| x["clashes"].as_u64()).unwrap_or(0) as usize;
        }
    }
    (sc, notes)
}

fn route(args: J) -> Script {
    tool("route_mep", args)
}

fn cases() -> Vec<Case> {
    fn diffusers() -> Script {
        tool(
            "place_fixtures",
            json!({"title": "Diffusers", "fill": {"family": "Supply Diffuser", "type": "300x300", "rooms": ["2.01", "2.02"], "max_area_m2": 12}}),
        )
    }
    fn fan_coils(port: &'static str) -> Setup {
        let (mut ed, _, _) = floor();
        let chiller = put(&mut ed, "Chiller", "Chiller 500 kW", (19.0, 4.5, 0.0), None);
        for (x, y) in [(2.0, 3.0), (4.5, 5.0), (8.0, 3.0), (10.0, 5.0)] {
            put(&mut ed, "Fan Coil Unit", "FC-04", (x, y, 2.5), None);
        }
        let calls = vec![route(json!({"title": "Chilled water", "kind": "chilled_water", "from": {"port": format!("comp:{chiller}/{port}")}}))];
        Setup { ed, calls, want: vec![("Fan Coil Unit", port)] }
    }
    fn wet(kind: &'static str, conn: &'static str) -> Setup {
        let (mut ed, shaft, walls) = floor();
        for along in [9.1, 8.1] {
            put(&mut ed, "WC", "Floor 650", (along, 0.0, 0.0), Some(walls[2]));
        }
        put(&mut ed, "Washbasin", "500", (3.0, 0.0, 0.8), Some(walls[5]));
        let calls = vec![route(json!({"title": "Wet room", "kind": kind, "from": {"shaft": format!("shaft:{shaft}")}, "room": "2.03"}))];
        Setup { ed, calls, want: vec![("WC", conn), ("Washbasin", conn)] }
    }
    vec![
        // "route supply air to every diffuser in the offices"
        case("supply air to diffusers", 8, || {
            let (ed, shaft, _) = floor();
            let route = route(json!({"title": "Supply air", "kind": "supply_air", "from": {"shaft": format!("shaft:{shaft}")}, "room": "2.01, 2.02"}));
            Setup { ed, calls: vec![diffusers(), route], want: vec![("Supply Diffuser", "Air")] }
        }),
        // the same with rectangular mains in the ceiling void
        case("rect supply in the plenum", 8, || {
            let (ed, shaft, _) = floor();
            let route = route(json!({"title": "Supply air", "kind": "supply_air", "from": {"shaft": format!("shaft:{shaft}")}, "room": "2.01, 2.02", "shape": "rect", "plenum": [2.8, 3.4]}));
            Setup { ed, calls: vec![diffusers(), route], want: vec![("Supply Diffuser", "Air")] }
        }),
        // "connect the return grilles to the air handling unit"
        case("return grilles to the AHU", 6, || {
            let (mut ed, _, _) = floor();
            let ahu = put(&mut ed, "Air Handling Unit", "2000x1000", (2.0, 6.5, 0.0), None);
            let grilles = tool(
                "place_fixtures",
                json!({"title": "Grilles", "fill": {"family": "Exhaust Grille", "type": "200x200", "rooms": ["2.01", "2.02"], "max_area_m2": 16}}),
            );
            let route = route(json!({"title": "Return air", "kind": "return_air", "from": {"port": format!("comp:{ahu}/Return")}, "room": "2.01, 2.02"}));
            Setup { ed, calls: vec![grilles, route], want: vec![("Exhaust Grille", "Air")] }
        }),
        // "connect the fan coils to the chilled water", flow and return from the chiller
        case("fan coils, chilled water flow", 4, || fan_coils("CHWS")),
        case("fan coils, chilled water return", 4, || fan_coils("CHWR")),
        // chilled water to two room units with columns on the straight line
        case("room units past columns", 2, || {
            let (mut ed, _, _) = floor();
            let chiller = put(&mut ed, "Chiller", "Chiller 500 kW", (19.0, 4.5, 0.0), None);
            for x in [3.0, 9.0] {
                put(&mut ed, "CRAH Unit", "CRAH 100 kW", (x, 6.5, 0.0), None);
            }
            columns(&mut ed, &[(9.0, 2.0), (3.0, 2.0)]);
            let calls = vec![route(json!({"title": "CHW", "kind": "chilled_water", "from": {"port": format!("comp:{chiller}/CHWS")}}))];
            Setup { ed, calls, want: vec![("CRAH Unit", "CHWS")] }
        }),
        // "connect the WCs and the basin to the drain stack", and to cold water
        case("WCs to the drain stack", 3, || wet("waste", "Waste")),
        case("WCs to cold water", 3, || wet("cold", "Cold")),
        // "extract the cooker hood into the shaft"
        case("cooker hood to the shaft", 1, || {
            let (mut ed, shaft, _) = floor();
            put(&mut ed, "Cooker Hood", "600", (13.0, 2.0, 0.0), None);
            let calls = vec![route(json!({"title": "Extract", "kind": "exhaust_air", "from": {"shaft": format!("shaft:{shaft}")}}))];
            Setup { ed, calls, want: vec![("Cooker Hood", "Exhaust")] }
        }),
        // "wire the sockets of office 2.01 to the board"
        case("sockets to the board", 3, || {
            let (mut ed, _, walls) = floor();
            let board = put(&mut ed, "Distribution Board", "400x600", (21.0, 0.0, 1.2), Some(walls[2]));
            for along in [20.0, 18.5, 17.0] {
                put(&mut ed, "Socket Outlet", "Single", (along, 0.0, 0.3), Some(walls[2]));
            }
            let calls = vec![route(json!({"title": "Power", "kind": "power", "from": {"port": format!("comp:{board}/Main")}}))];
            Setup { ed, calls, want: vec![("Socket Outlet", "Power")] }
        }),
    ]
}

/// One request run and scored; a request that panics scores nothing of its least count.
fn one(least: usize, build: &dyn Fn() -> Setup) -> (Score, Vec<String>) {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Setup { mut ed, calls, want } = build();
        let (mut s, p) = run(&mut ed, calls);
        let replies = tool_results(&p);
        if !plan_of(&s).items.is_empty() {
            apply_and_check(&mut s, &mut ed);
        }
        let (sc, mut notes) = score(&ed, &want, &replies);
        for (r, err) in &replies {
            if *err {
                notes.push(format!("refused: {}", r.chars().take(300).collect::<String>()));
            }
        }
        (sc, notes)
    }));
    r.unwrap_or_else(|e| {
        let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
        let sc = Score { total: least, silent: least, ..Score::default() };
        (sc, vec![format!("failed: {}", why.unwrap_or_default().chars().take(300).collect::<String>())])
    })
}

#[test]
fn chat_routes_end_on_family_connectors() {
    let mut sum = Score::default();
    let mut table = vec![];
    let mut all_notes = vec![];
    for (name, least, build) in cases() {
        let (sc, notes) = one(least, &*build);
        table.push(format!(
            "{name:<34} {}/{} reached, {} sized, {} aimed, {} clashes, {} broken, {} silent",
            sc.reached, sc.total, sc.sized, sc.aimed, sc.clashes, sc.broken, sc.silent
        ));
        all_notes.extend(notes.into_iter().map(|n| format!("{name}: {n}")));
        sum.total += sc.total;
        sum.reached += sc.reached;
        sum.sized += sc.sized;
        sum.aimed += sc.aimed;
        sum.clashes += sc.clashes;
        sum.broken += sc.broken;
        sum.silent += sc.silent;
    }
    let report = format!(
        "MEP-CONNECT {}/{} reached, {} sized, {} aimed, {} clashes, {} broken, {} silent\n{}\n{}",
        sum.reached,
        sum.total,
        sum.sized,
        sum.aimed,
        sum.clashes,
        sum.broken,
        sum.silent,
        table.join("\n"),
        all_notes.join("\n")
    );
    println!("{report}");
    assert!(sum.total >= 20, "{report}");
    assert_eq!(sum.silent, 0, "{report}");
    assert_eq!(sum.reached, sum.total, "{report}");
    assert_eq!(sum.sized, sum.total, "{report}");
    assert_eq!(sum.aimed, sum.total, "{report}");
    assert_eq!(sum.clashes, 0, "{report}");
    assert_eq!(sum.broken, 0, "{report}");
}
