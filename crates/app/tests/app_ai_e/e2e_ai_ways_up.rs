// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where the layout stands what is piped along the walls: each connector finds its way up to the
//! mains past the openings of the plan, whatever the plan: narrow piers, no windows at all, rooms
//! inside the building, storeys whose windows do not stand over each other, glass all round.

use crate::e2e_ai_common::*;
use crate::e2e_ai_services::draft;
use ddc_app::editor::Editor;
use ddc_model::{Model, SystemKind};
use serde_json::{json, Value as J};
use std::collections::BTreeSet;

struct Laid {
    ed: Editor,
    reply: J,
}

fn lay(scene: J) -> Laid {
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, p) = run(&mut ed, vec![tool("author_scene", scene)]);
    let told = tool_results(&p);
    assert!(told.iter().all(|t| !t.1), "{told:?}");
    apply_and_check(&mut s, &mut ed);
    let (mut s, p) = draft(&mut ed, tool("layout_services", json!({"title": "Heating", "systems": ["heating"]})));
    let (text, bad) = tool_results(&p).remove(0);
    assert!(!bad, "{text}");
    apply_and_check(&mut s, &mut ed);
    Laid { ed, reply: serde_json::from_str(&text).unwrap() }
}

fn windows(list: &[(usize, f64, f64)], sill: f64, height: f64) -> J {
    list.iter().map(|(e, at, w)| json!({"edge": e, "offset": at, "width": w, "sill": sill, "height": height})).collect()
}

fn rect(x: f64, y: f64, w: f64, d: f64) -> J {
    json!([[x, y], [x + w, y], [x + w, y + d], [x, y + d]])
}

/// Radiators with the room each stands in.
fn radiators(m: &Model) -> Vec<(i64, String)> {
    let mut rooms = vec![];
    let mut st = m.sql().prepare("SELECT id, level, name FROM room").unwrap();
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))).unwrap();
    for (id, level, name) in rows.map(Result::unwrap) {
        let ring = m.room_quantities(id).unwrap().unwrap().rings.remove(0);
        let ring: Vec<_> = ring.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect();
        rooms.push((level, name, ring));
    }
    let place = |c: i64| {
        let q = "SELECT c.level, (q.x0+q.x1)/2, (q.y0+q.y1)/2 FROM comp c JOIN comp_qty q ON q.comp=c.id WHERE c.id=?1";
        let (l, x, y): (i64, f64, f64) = m.sql().query_row(q, [c], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        let p = ddc_geom::v2(x, y);
        let room = rooms.iter().find(|r| r.0 == l && ddc_geom::mep::route3d::seg_ring_dist(&r.2, p, p) == 0.0);
        room.map(|r| r.1.clone()).unwrap_or_else(|| panic!("radiator {c} at {x}, {y} is in no room"))
    };
    comps_of(m, &["Radiator"]).into_iter().map(|c| (c, place(c))).collect()
}

/// Every connector of every radiator is joined, and no pipe passes a door or a window: measured
/// on the runs and openings of the model, not by the rule that chose the places.
fn all_joined(l: &Laid) {
    let m = &l.ed.model;
    let links: BTreeSet<(i64, String)> =
        m.mep_port_links(None).unwrap().into_iter().filter(|l| l.system.is_some()).map(|l| (l.comp, l.connector)).collect();
    let mut loose = vec![];
    for (c, room) in radiators(m) {
        for p in m.component_ports(Some(c)).unwrap() {
            if p.system == Some(SystemKind::Heating) && !links.contains(&(c, p.name.clone())) {
                loose.push(format!("{room}: {}/{} at {:.2?}", c, p.name, p.at));
            }
        }
    }
    assert!(loose.is_empty(), "{loose:?}\n{}", l.reply);
    let q = "SELECT w.ax, w.ay, w.bx, w.by, o.along, o.width, l.elevation+w.base_offset+o.sill, o.height \
             FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level WHERE o.kind IN ('door', 'window')";
    let mut st = m.sql().prepare(q).unwrap();
    let opens: Vec<[f64; 8]> = st
        .query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?]))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for id in m.mep_runs(None).unwrap() {
        for w in m.mep_run(id).unwrap().points.windows(2) {
            for k in 0..=50 {
                let t = k as f64 / 50.0;
                let p = (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t, w[0].2 + (w[1].2 - w[0].2) * t);
                for [ax, ay, bx, by, along, width, z, h] in &opens {
                    let len = (bx - ax).hypot(by - ay);
                    let (ux, uy) = ((bx - ax) / len, (by - ay) / len);
                    let s = (p.0 - ax) * ux + (p.1 - ay) * uy;
                    let off = ((p.1 - ay) * ux - (p.0 - ax) * uy).abs();
                    let hit = off < 0.1 && s > *along && s < along + width && p.2 > *z && p.2 < z + h;
                    assert!(!hit, "run {id} passes an opening at {p:.2?}");
                }
            }
        }
    }
}

fn heated(l: &Laid) -> BTreeSet<String> {
    radiators(&l.ed.model).into_iter().map(|r| r.1).collect()
}

fn not_done(l: &Laid) -> String {
    l.reply["not_done"].to_string()
}

/// Windows on every wall with piers of 1.36 m: a radiator of 1 m and its two pipes fit between
/// them, so the room is heated.
#[test]
fn a_radiator_stands_in_a_pier_its_pipes_fit() {
    let l = lay(json!({
        "title": "Pavilion", "why": "test",
        "levels": [{"name": "Ground floor", "elevation": 0, "height": 3}],
        "rooms": [{
            "level": "Ground floor", "name": "Studio", "use": "office", "polygon": rect(0.0, 0.0, 10.0, 6.0),
            "doors": [{"edge": 3, "offset": 0.9, "width": 0.9}],
            "windows": windows(&[(0, 2.66, 3.32), (0, 7.34, 3.32), (1, 3.0, 4.0), (2, 2.66, 3.32), (2, 7.34, 3.32), (3, 3.4, 3.2)], 0.9, 1.4),
        }],
        "slabs": [{"level": "Ground floor", "polygon": rect(0.0, 0.0, 10.0, 6.0)}],
    }));
    assert!(!radiators(&l.ed.model).is_empty(), "the studio is not heated: {}", l.reply);
    all_joined(&l);
}

/// No window anywhere, and rooms with no outer wall: the same rule places radiators there.
#[test]
fn rooms_without_windows_are_heated() {
    let mut rooms = vec![];
    for (i, x) in [0.0, 4.0, 8.0].into_iter().enumerate() {
        for (j, y) in [0.0, 4.0, 8.0].into_iter().enumerate() {
            let doors = if i < 2 { json!([{"edge": 1, "offset": 2.0}]) } else { json!([{"edge": 2, "offset": 2.0}]) };
            let doors = if (i, j) == (2, 2) { json!([]) } else { doors };
            rooms.push(json!({"level": "Ground floor", "name": format!("Room {i}{j}"), "use": "office", "polygon": rect(x, y, 4.0, 4.0), "doors": doors}));
        }
    }
    let l = lay(json!({
        "title": "Block", "why": "test",
        "levels": [{"name": "Ground floor", "elevation": 0, "height": 3}],
        "rooms": rooms,
        "slabs": [{"level": "Ground floor", "polygon": rect(0.0, 0.0, 12.0, 12.0)}],
    }));
    assert_eq!(heated(&l).len(), 9, "{:?}\n{}", heated(&l), l.reply);
    all_joined(&l);
}

/// Three storeys whose windows do not stand over each other, and a room inside on each: every
/// room is heated and each riser goes up at one point through all of them.
#[test]
fn storeys_with_shifted_windows_share_straight_risers() {
    let names = ["Ground floor", "First floor", "Second floor"];
    let (mut rooms, mut slabs, mut levels) = (vec![], vec![], vec![]);
    for (k, l) in names.iter().enumerate() {
        let z = 3.0 * k as f64;
        levels.push(json!({"name": l, "elevation": z, "height": 3}));
        slabs.push(json!({"level": l, "polygon": rect(0.0, 0.0, 12.0, 9.0)}));
        let at = 2.0 + 1.5 * k as f64;
        rooms.push(json!({"level": l, "name": format!("South {k}"), "use": "office", "polygon": rect(0.0, 0.0, 12.0, 3.5),
            "doors": [{"edge": 2, "offset": 6.0}], "windows": windows(&[(0, at, 1.8), (0, at + 4.0, 1.8)], 0.9, 1.4)}));
        rooms.push(json!({"level": l, "name": format!("Core {k}"), "use": "storage", "polygon": rect(0.0, 3.5, 12.0, 2.0),
            "doors": [{"edge": 2, "offset": 6.0}]}));
        rooms.push(json!({"level": l, "name": format!("North {k}"), "use": "office", "polygon": rect(0.0, 5.5, 12.0, 3.5),
            "windows": windows(&[(2, at + 1.0, 2.4), (2, at + 5.0, 2.4)], 0.9, 1.4)}));
    }
    let l = lay(json!({"title": "Stack", "why": "test", "levels": levels, "rooms": rooms, "slabs": slabs}));
    let got = heated(&l);
    for k in 0..3 {
        assert!(got.contains(&format!("South {k}")) && got.contains(&format!("North {k}")), "{got:?}\n{}", l.reply);
    }
    all_joined(&l);
    let m = &l.ed.model;
    for name in ["Heating", "Heating return"] {
        let id = m.mep_systems().unwrap().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no {name}")).id;
        // plan points where the system passes the floors at 3 and 6 m
        let mut through: [BTreeSet<(i64, i64)>; 2] = Default::default();
        for r in m.mep_runs(Some(id)).unwrap() {
            for w in m.mep_run(r).unwrap().points.windows(2) {
                for (z, at) in [3.0, 6.0].into_iter().zip(&mut through) {
                    if w[0].2.min(w[1].2) < z - 0.1 && w[0].2.max(w[1].2) > z - 0.1 {
                        at.insert(((w[0].0 * 100.0).round() as i64, (w[0].1 * 100.0).round() as i64));
                    }
                }
            }
        }
        let asked = l.reply["risers"].as_array().unwrap().iter().find(|r| r["system"] == name).unwrap_or_else(|| panic!("{name}: {}", l.reply));
        let cm = |k: usize| (asked["at"][k].as_f64().unwrap() * 100.0).round() as i64;
        let at = (cm(0), cm(1));
        // pipes of single radiators may pass a floor too: the riser is where the reply says
        assert!(through.iter().all(|t| t.contains(&at)), "{name}: no straight riser at {at:?}: {through:?}\n{}", l.reply);
    }
}

/// Glass from the floor up all round: no pipe can rise there. The room is named, not left out
/// without a word, and nothing is hung before the glass.
#[test]
fn a_room_of_glass_is_named() {
    let l = lay(json!({
        "title": "Glass", "why": "test",
        "levels": [{"name": "Ground floor", "elevation": 0, "height": 3}],
        "rooms": [
            {"level": "Ground floor", "name": "Office", "use": "office", "polygon": rect(0.0, 0.0, 6.0, 5.0),
             "doors": [{"edge": 0, "offset": 1.0}], "windows": windows(&[(0, 4.0, 1.5)], 0.9, 1.4)},
            {"level": "Ground floor", "name": "Winter garden", "use": "living", "polygon": rect(10.0, 0.0, 6.0, 5.0),
             "windows": windows(&[(0, 3.0, 5.0), (1, 2.5, 4.0), (2, 3.0, 5.0), (3, 2.5, 4.0)], 0.0, 2.4)},
        ],
        "slabs": [{"level": "Ground floor", "polygon": rect(0.0, 0.0, 16.0, 5.0)}],
    }));
    let got = heated(&l);
    assert!(got.contains("Office") && !got.contains("Winter garden"), "{got:?}");
    assert!(not_done(&l).contains("Winter garden"), "nothing said of it: {}", l.reply);
    all_joined(&l);
}
