// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placement on the demo projects (house, office, school as generate_project makes them): the
//! largest room of the busiest level gets a table at its centre, seats around it, sockets along
//! its longest wall, a wardrobe against that wall and a ceiling light; then a bed on the table
//! and a second socket on the first are refused. Rooms, walls and furniture are read from the
//! model, nothing about the projects is assumed. Each case prints a `PLACE_DEMO` line; the
//! office also times one call of 200 items (`PLACE_TIME`).

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::{json, Value as J};
use web_time::Instant;

type P = (f64, f64);

fn project(typology: &str) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let spec = json!({"typology": typology, "floors": 2, "lang": "en"});
    let (mut s, p) = run(&mut ed, vec![tool("generate_project", json!({"spec": spec}))]);
    let r = tool_results(&p);
    assert!(r.iter().all(|x| !x.1), "{typology}: {r:?}");
    apply_and_check(&mut s, &mut ed);
    ed
}

fn in_ring(p: P, r: &[P]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) {
            c = !c;
        }
    }
    c
}

fn centroid(r: &[P]) -> P {
    let (mut a, mut x, mut y) = (0.0, 0.0, 0.0);
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let c = p.0 * q.1 - q.0 * p.1;
        a += c;
        x += (p.0 + q.0) * c;
        y += (p.1 + q.1) * c;
    }
    (x / (3.0 * a), y / (3.0 * a))
}

/// The largest room with a convex-enough centre on the level with the most rooms: level name,
/// level id, outer ring.
fn big_room(m: &Model) -> (String, i64, Vec<P>) {
    let rows: Vec<(i64, i64, String)> = {
        let mut st = m.sql().prepare("SELECT r.id, r.level, l.name FROM room r JOIN level l ON l.id=r.level").unwrap();
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        v.map(Result::unwrap).collect()
    };
    let mut per: std::collections::BTreeMap<i64, usize> = Default::default();
    for r in &rows {
        *per.entry(r.1).or_default() += 1;
    }
    let level = *per.iter().max_by_key(|x| *x.1).expect("rooms").0;
    let mut best: Option<(f64, String, Vec<P>)> = None;
    for (id, l, name) in rows.iter().filter(|r| r.1 == level) {
        let _ = l;
        let Some(q) = m.room_quantities(*id).unwrap() else { continue };
        let ring = q.rings[0].clone();
        if in_ring(centroid(&ring), &ring) && best.as_ref().is_none_or(|b| q.area > b.0) {
            best = Some((q.area, name.clone(), ring));
        }
    }
    let (_, name, ring) = best.expect("a room");
    (name, level, ring)
}

#[derive(Debug, Clone)]
struct Got {
    id: i64,
    fam: String,
    c: P,
    lo: P,
    hi: P,
    z: (f64, f64),
    wall: Option<i64>,
    ceiling: Option<i64>,
}

fn comps(m: &Model) -> Vec<Got> {
    let q = "SELECT c.id, f.name, q.wx, q.wy, q.x0, q.y0, q.x1, q.y1, q.z0, q.z1, c.host_wall, c.host_ceiling \
             FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family JOIN comp_qty q ON q.comp=c.id ORDER BY c.id";
    let mut st = m.sql().prepare(q).unwrap();
    let v = st
        .query_map([], |r| {
            Ok(Got {
                id: r.get(0)?,
                fam: r.get(1)?,
                c: (r.get(2)?, r.get(3)?),
                lo: (r.get(4)?, r.get(5)?),
                hi: (r.get(6)?, r.get(7)?),
                z: (r.get(8)?, r.get(9)?),
                wall: r.get(10)?,
                ceiling: r.get(11)?,
            })
        })
        .unwrap();
    v.map(Result::unwrap).collect()
}

fn clash(a: &Got, b: &Got) -> bool {
    let t = 0.03;
    a.lo.0 + t < b.hi.0 && b.lo.0 + t < a.hi.0 && a.lo.1 + t < b.hi.1 && b.lo.1 + t < a.hi.1 && a.z.0 + t < b.z.1 && b.z.0 + t < a.z.1
}

fn spot_in(text: &str) -> Option<P> {
    let k = "free spot is at [";
    let i = text.find(k)? + k.len();
    let rest = &text[i..];
    let mut it = rest[..rest.find(']')?].split(',').map(|s| s.trim().parse::<f64>().ok());
    Some((it.next()??, it.next()??))
}

/// One call of `items`; refused for a clash with a free spot, the same items once more there.
/// The reply, refused or not, and the comps it made.
fn place(ed: &mut Editor, level: &str, items: J) -> (String, bool, Vec<Got>) {
    let before = comps(&ed.model).len();
    let call = |v: &J| tool("place_fixtures", json!({"title": "Place", "level": level, "items": v}));
    let (mut s, p) = run(ed, vec![call(&items)]);
    let mut r = tool_results(&p).remove(0);
    if !r.1 {
        apply_and_check(&mut s, ed);
    } else if let Some(sp) = spot_in(&r.0).filter(|_| items.as_array().is_some_and(|a| a.len() == 1)) {
        let mut moved = items.clone();
        moved[0]["at"] = json!([sp.0, sp.1]);
        if let Some(o) = moved[0].as_object_mut() {
            o.remove("snap");
        }
        let (mut s, p) = run(ed, vec![call(&moved)]);
        r = tool_results(&p).remove(0);
        if !r.1 {
            apply_and_check(&mut s, ed);
        }
    }
    let made = comps(&ed.model).split_off(before);
    (r.0, r.1, made)
}

fn check(c: bool, why: impl Into<String>) -> Result<(), String> {
    if c {
        Ok(())
    } else {
        Err(why.into())
    }
}

/// The longest edge of the ring: its middle, a point 0.6 m inside, and the wall nearest that middle.
fn long_side(m: &Model, level: i64, ring: &[P]) -> (P, P, i64) {
    let (i, _) = (0..ring.len())
        .map(|i| (i, (ring[(i + 1) % ring.len()].0 - ring[i].0).hypot(ring[(i + 1) % ring.len()].1 - ring[i].1)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
    let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let l = (b.0 - a.0).hypot(b.1 - a.1);
    let n = (-(b.1 - a.1) / l, (b.0 - a.0) / l);
    let inner = [1.0, -1.0].map(|s| (mid.0 + n.0 * 0.6 * s, mid.1 + n.1 * 0.6 * s)).into_iter().find(|p| in_ring(*p, ring)).unwrap();
    let walls: Vec<(i64, P, P)> = {
        let mut st = m.sql().prepare("SELECT id, ax, ay, bx, by FROM wall WHERE level=?1 AND COALESCE(bulge, 0)=0").unwrap();
        let v = st.query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?)))).unwrap();
        v.map(Result::unwrap).collect()
    };
    let dist = |p: P, a: P, b: P| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
        (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
    };
    let w = walls.iter().min_by(|x, y| dist(mid, x.1, x.2).total_cmp(&dist(mid, y.1, y.2))).unwrap().0;
    (mid, inner, w)
}

fn bench(typology: &str) -> Vec<(String, Result<(), String>)> {
    let mut ed = project(typology);
    let (lname, level, ring) = big_room(&ed.model);
    let c = centroid(&ring);
    let (_, inner, wall) = long_side(&ed.model, level, &ring);
    let mut out: Vec<(String, Result<(), String>)> = vec![];
    let mut table: Option<Got> = None;
    let first_new = comps(&ed.model).iter().map(|g| g.id).max().unwrap_or(0) + 1;

    let (r, refused, made) = place(&mut ed, &lname, json!([{"family": "Table", "type": "1600x800", "at": [c.0 + 0.3, c.1 + 0.2], "snap": "room_center"}]));
    out.push(("table_at_the_room_centre".into(), (|| {
        check(!refused, &r)?;
        let t = made.first().ok_or("no table")?.clone();
        check(in_ring(t.c, &ring), format!("table {:?} outside the room", t.c))?;
        table = Some(t);
        Ok(())
    })()));

    if let Some(t) = table.clone() {
        let (r, refused, made) = place(&mut ed, &lname, json!([{"family": "Chair", "type": "450x500", "around": format!("comp:{}", t.id), "count": 4}]));
        out.push(("four_seats_around_it".into(), (|| {
            if refused {
                return check(r.contains("fit at most") || r.contains("overlaps"), &r);
            }
            check(made.len() == 4, format!("{} chairs", made.len()))?;
            check(made.iter().all(|a| !clash(a, &t)), "a chair overlaps the table")
        })()));
        let bed = json!({"title": "Bed", "level": lname, "items": [{"family": "Bed", "type": "Double 1600x2000", "at": [t.c.0, t.c.1]}]});
        let (_, p) = run(&mut ed, vec![tool("place_fixtures", bed)]);
        let r = tool_results(&p).remove(0);
        out.push(("a_bed_on_the_table_is_refused_with_a_free_spot".into(), check(r.1 && r.0.contains("overlaps comp:") && (spot_in(&r.0).is_some() || r.0.contains("no free spot")), &r.0)));
    }

    let (r, refused, made) = place(&mut ed, &lname, json!([{"family": "Socket Outlet", "type": "Single", "along": format!("wall:{wall}"), "count": 3, "at": [inner.0, inner.1, 0.3]}]));
    out.push(("three_sockets_along_the_longest_wall".into(), (|| {
        check(!refused, &r)?;
        check(made.len() == 3, format!("{} sockets", made.len()))?;
        check(made.iter().all(|g| g.wall == Some(wall)), format!("hosts {:?}", made.iter().map(|g| g.wall).collect::<Vec<_>>()))
    })()));
    let first = made.first().cloned();

    if let Some(s) = first {
        // the first answer: place() would follow the free spot it names
        let call = json!({"title": "Socket", "level": lname, "items": [{"family": "Socket Outlet", "type": "Single", "at": [s.c.0, s.c.1, 0.3], "host": format!("wall:{wall}")}]});
        let (_, p) = run(&mut ed, vec![tool("place_fixtures", call)]);
        let r = tool_results(&p).remove(0);
        out.push(("a_socket_on_a_socket_is_refused_with_a_spot_on_the_wall".into(), check(r.1 && r.0.contains(&format!("comp:{}", s.id)) && spot_in(&r.0).is_some(), &r.0)));
    }

    let (r, refused, made) = place(&mut ed, &lname, json!([{"family": "Wardrobe", "type": "1000x600x2100", "at": [inner.0, inner.1], "snap": "wall"}]));
    out.push(("a_wardrobe_against_that_wall".into(), (|| {
        // the generated room may have furniture on that wall: then a clear refusal is the answer
        if refused {
            return check(r.contains("overlaps comp:") && (spot_in(&r).is_some() || r.contains("no free spot")), &r);
        }
        let g = made.first().ok_or("no wardrobe")?;
        let others: Vec<Got> = comps(&ed.model).into_iter().filter(|o| o.id != g.id && o.wall.is_none()).collect();
        check(others.iter().all(|o| !clash(g, o)), "it overlaps an element")
    })()));

    let (r, refused, made) = place(&mut ed, &lname, json!([{"family": "Ceiling Light", "type": "Round 600", "at": [c.0 + 0.9, c.1 + 0.9]}]));
    out.push(("a_ceiling_light".into(), (|| {
        check(!refused, &r)?;
        let g = made.first().ok_or("no light")?;
        check(g.ceiling.is_some() || g.z.1 > comps(&ed.model).iter().map(|o| o.z.0).fold(f64::INFINITY, f64::min) + 2.0, format!("hangs low: {:?}", g.z))
    })()));

    for (k, v) in &out {
        let on_level: Vec<i64> = {
            let mut st = ed.model.sql().prepare("SELECT id FROM comp WHERE level=?1").unwrap();
            st.query_map([level], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let boxes: Vec<J> = comps(&ed.model)
            .iter()
            .filter(|g| on_level.contains(&g.id))
            .map(|g| json!([g.fam, g.lo.0, g.lo.1, g.hi.0, g.hi.1, g.id >= first_new]))
            .collect();
        println!("PLACE_DEMO {}", json!({"project": typology, "case": k, "ok": v.is_ok(), "why": v.as_ref().err(), "room": ring, "boxes": boxes}));
    }
    out
}

#[test]
fn placement_on_the_demo_projects() {
    let mut failed = vec![];
    let mut n = 0;
    for t in ["house", "office", "school"] {
        for (k, v) in bench(t) {
            n += 1;
            if let Err(e) = v {
                failed.push(format!("{t} {k}: {e}"));
            }
        }
    }
    println!("PLACE_DEMO_SUM {} of {n} pass", n - failed.len());
    assert!(failed.is_empty(), "{} of {n} fail:\n{}", failed.len(), failed.join("\n"));
}

/// 200 chairs in one call on the office: free grid points of its rooms, the time of the call.
#[test]
fn two_hundred_items_in_one_call_on_the_office() {
    let mut ed = project("office");
    let (lname, _, _) = big_room(&ed.model);
    let rooms: Vec<(i64, Vec<P>)> = {
        let mut st = ed.model.sql().prepare("SELECT id, level FROM room ORDER BY level, id").unwrap();
        let ids: Vec<(i64, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        ids.iter().filter_map(|(i, l)| ed.model.room_quantities(*i).unwrap().map(|q| (*l, q.rings[0].clone()))).collect()
    };
    let busy = comps(&ed.model);
    let edge = |p: P, r: &[P]| {
        r.iter().enumerate().all(|(i, a)| {
            let b = r[(i + 1) % r.len()];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
            (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t) > 0.5
        })
    };
    let free = |p: P| busy.iter().all(|g| p.0 < g.lo.0 - 0.35 || p.0 > g.hi.0 + 0.35 || p.1 < g.lo.1 - 0.35 || p.1 > g.hi.1 + 0.35);
    let mut pts = vec![];
    for (level, ring) in &rooms {
        let (lo, hi) = ring.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(l, h), p| ((l.0.min(p.0), l.1.min(p.1)), (h.0.max(p.0), h.1.max(p.1))));
        let mut y = lo.1 + 0.6;
        while y < hi.1 && pts.len() < 200 {
            let mut x = lo.0 + 0.6;
            while x < hi.0 && pts.len() < 200 {
                if in_ring((x, y), ring) && edge((x, y), ring) && free((x, y)) {
                    pts.push(json!({"family": "Chair", "type": "450x500", "at": [x, y], "level": level}));
                }
                x += 0.6;
            }
            y += 0.7;
        }
    }
    assert_eq!(pts.len(), 200, "the office has room for 200 chairs");
    // what any call costs (session, draft, preview), measured with one chair
    let one = json!({"title": "Chair", "level": lname, "items": [pts[0].clone()]});
    let t0 = Instant::now();
    let (_, p1) = run(&mut ed, vec![tool("place_fixtures", one)]);
    let base = t0.elapsed().as_secs_f64();
    assert!(!tool_results(&p1)[0].1);
    let t0 = Instant::now();
    let (mut s, p) = run(&mut ed, vec![tool("place_fixtures", json!({"title": "Chairs", "level": lname, "items": pts}))]);
    let call = t0.elapsed().as_secs_f64();
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    let t1 = Instant::now();
    apply_and_check(&mut s, &mut ed);
    let apply = t1.elapsed().as_secs_f64();
    println!("PLACE_TIME {}", json!({"items": 200, "call_s": call, "one_item_call_s": base, "apply_s": apply, "debug": cfg!(debug_assertions)}));
    assert_eq!(comps(&ed.model).len(), busy.len() + 200);
}
