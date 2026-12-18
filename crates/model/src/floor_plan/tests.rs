// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Six briefs, each planned here and with the rectangle programme, measured by the same ruler.

use std::io::Write;

use serde_json::{json, Value as J};

use super::*;
use crate::house_program::{plan_house, HouseProgram, HouseRoom, StoreyProgram};

const NAMES: [&str; 6] = ["clinic", "office", "school", "house", "hotel", "flats"];

/// The briefs of the demo scenes `plan_*`: a bar, an L, a curve, a house in a slope, a bent wing, flats.
fn briefs() -> Vec<(&'static str, J)> {
    let all: J = serde_json::from_str(include_str!("../../../app/src/ai/ui/demo_buildings.json")).expect("the demo scenes");
    let flat = |n: &str| {
        let mut v = all[format!("plan_{n}")]["turns"][0][0][1].clone();
        let o = v.as_object_mut().and_then(|v| v.remove("options"));
        for (k, x) in o.iter().filter_map(J::as_object).flatten() {
            v[k.as_str()] = x.clone();
        }
        v
    };
    NAMES.iter().map(|n| (*n, flat(n))).collect()
}

fn brief(v: &J) -> Brief {
    serde_json::from_value(v.clone()).expect("a brief")
}

fn plans(v: &J) -> Vec<Plan> {
    propose(&brief(v), 3, &|| false).expect("plans")
}

/// The rectangle programme on the same rooms; on an outline it cannot take, a rectangle of the same area.
fn before(b: &Brief) -> Result<Numbers, String> {
    let storeys = b.expand()?;
    let ring = outline_of(&b.ring()).ring;
    let gross = gross_of(b);
    let rect = ring.len() == 4;
    let (w, d) = if rect { (dist(ring[0], ring[1]), dist(ring[1], ring[2])) } else { (gross / 13.0, 13.0) };
    let hp = HouseProgram {
        storeys: storeys
            .iter()
            .map(|rs| StoreyProgram {
                rooms: rs.iter().map(|r| HouseRoom { name: r.name.clone(), area: r.area, kind: Some(r.kind.clone()) }).collect(),
                adjacent: rs.iter().flat_map(|r| r.link.iter().chain(&r.host).map(move |o| (r.name.clone(), o.clone()))).collect(),
                ..StoreyProgram::default()
            })
            .collect(),
        width: Some(w),
        depth: Some(d),
        storey_height: b.storey_height,
        ..HouseProgram::default()
    };
    let h = plan_house(&hp).map_err(|e| e.to_string())?;
    let drawn: Vec<Storey> = h
        .storeys
        .iter()
        .zip(&storeys)
        .map(|(s, rs)| {
            let rooms: Vec<Room> = s
                .layout
                .rooms
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let q = &r.rect;
                    let poly = vec![(q.x0, q.y0), (q.x1, q.y0), (q.x1, q.y1), (q.x0, q.y1)];
                    let at = |e: usize, t: f64| {
                        let (a, b) = (poly[e], poly[(e + 1) % 4]);
                        geo::add(a, geo::unit(sub(b, a)), t)
                    };
                    let wins = s.windows[i].iter().map(|&(e, o, w)| (at(e, o - w / 2.0), at(e, o + w / 2.0))).collect();
                    let room = Room { name: r.name.clone(), kind: SPARE.into(), poly: poly.clone(), wins, ..Room::default() };
                    match rs.iter().find(|x| x.name == r.name) {
                        _ if i == 0 => Room { kind: "corridor".into(), ..room },
                        Some(x) => Room {
                            kind: x.kind.clone(),
                            ask: Some(x.area),
                            side: x.side,
                            day: x.day,
                            wet: x.wet,
                            host: x.host.clone(),
                            link: x.link.clone(),
                            ..room
                        },
                        None => room,
                    }
                })
                .collect();
            let doors = s
                .layout
                .doors
                .iter()
                .map(|d| {
                    let p = &rooms[d.rooms.0].poly;
                    let e = (0..4).find(|e| on_seg(d.at, p[*e], p[(e + 1) % 4], 1e-3)).unwrap_or(0);
                    Door { at: d.at, u: geo::unit(sub(p[(e + 1) % 4], p[e])), w: 0.9, room: d.rooms.0, other: d.rooms.1 }
                })
                .collect::<Vec<_>>();
            let entry = doors.iter().position(|d: &Door| d.other.is_none());
            Storey { rooms, doors, entry, ..Storey::default() }
        })
        .collect();
    Ok(measure(&drawn, h.width * h.depth, b.tol()))
}

fn row(name: &str, n: &Numbers) -> String {
    format!(
        "{name:<26} area error {:4.1} % mean {:4.0} % worst, off {:>2}/{:<3} unreachable {:>2}, through a room {:>2}, dark {:>2}, corridor {:4.1} %, not stacked {:>2}, narrow {:>2}, door clashes {}",
        n.err * 100.0,
        n.worst * 100.0,
        n.off,
        n.rooms,
        n.unreachable,
        n.through,
        n.dark,
        n.corridor * 100.0,
        n.unstacked,
        n.narrow,
        n.clash
    )
}

/// Past the test harness's capture, so that the run's log keeps the table.
fn log(s: &str) {
    let _ = writeln!(std::io::stderr(), "PLAN {s}");
}

fn dump(name: &str, p: &Plan) {
    let r3 = |v: f64| (v * 1e3).round() / 1e3;
    let pt = |q: &P| json!([r3(q.0), r3(q.1)]);
    let pts = |v: &[P]| v.iter().map(pt).collect::<Vec<_>>();
    let st: Vec<J> = p
        .drawn
        .storeys
        .iter()
        .map(|s| {
            json!({
                "rooms": s.rooms.iter().map(|r| json!([r.name, r.kind, r3(r.ask.unwrap_or(0.0)), pts(&r.poly), r.wins.iter().map(|w| [pt(&w.0), pt(&w.1)]).collect::<Vec<_>>()])).collect::<Vec<_>>(),
                "doors": s.doors.iter().map(|d| json!([pt(&d.at), pt(&d.u), r3(d.w), d.other.is_none()])).collect::<Vec<_>>(),
                "cols": pts(&s.columns),
            })
        })
        .collect();
    let stairs: Vec<J> = p.drawn.stairs.iter().map(|s| json!([pt(&s.foot), pt(&s.dir), s.left, s.width])).collect();
    log(&format!("DUMP {}", json!({ "name": name, "row": row(name, &p.numbers), "flaws": p.numbers.flaws, "stairs": stairs, "lift": p.drawn.lift.as_ref().map(|l| pts(l)), "storeys": st })));
}

#[test]
fn six_briefs_are_planned_soundly() {
    for (name, v) in briefs() {
        let b = brief(&v);
        match before(&b) {
            Ok(n) => log(&row(&format!("{name} before"), &n)),
            Err(e) => log(&format!("{name:<19} before refused: {e}")),
        }
        let all = plans(&v);
        for (i, p) in all.iter().enumerate() {
            log(&row(&format!("{name} {}", ['A', 'B', 'C'][i]), &p.numbers));
            dump(&format!("{name} {}", ['A', 'B', 'C'][i]), p);
        }
        let n = &all[0].numbers;
        assert_eq!((n.unreachable, n.through, n.clash), (0, 0, 0), "{name}: {:?}", n.flaws);
        assert!(n.corridor < 0.25, "{name}: corridor {:.2}", n.corridor);
        assert!(n.off * 10 <= n.rooms, "{name}: {:?}", n.flaws);
        assert!(n.dark * 20 <= n.rooms, "{name}: {:?}", n.flaws);
    }
}

#[test]
fn the_rooms_fill_the_outline_and_never_overlap() {
    for (name, v) in briefs() {
        for p in plans(&v) {
            let gross = gross_of(&p.brief);
            for (k, s) in p.drawn.storeys.iter().enumerate() {
                let sum: f64 = s.rooms.iter().map(Room::area).sum();
                assert!((sum / gross - 1.0).abs() < 0.01, "{name} storey {k}: rooms {sum:.1} m2 of {gross:.1}");
                let v2 = |r: &Room| r.poly.iter().map(|p| ddc_geom::math::v2(p.0, p.1)).collect::<Vec<_>>();
                for (i, a) in s.rooms.iter().enumerate() {
                    let n = a.poly.len();
                    assert!((0..n).all(|j| dist(a.poly[j], a.poly[(j + 1) % n]) > 0.01), "{name} storey {k}: {} has an edge under 1 cm", a.name);
                    let pieces = ddc_geom::poly::convex_pieces(&v2(a));
                    for b in &s.rooms[..i] {
                        let over = ddc_geom::poly::overlap_area(&v2(b), &pieces).abs();
                        assert!(over < 0.05, "{name} storey {k}: {} and {} overlap by {over:.2} m2", a.name, b.name);
                    }
                }
            }
            // outer walls of neighbours lie on one line, or the scene would see two walls
            let out = outline_of(&p.brief.ring());
            if out.arc.is_none() {
                for q in p.drawn.storeys.iter().flat_map(|s| &s.rooms).flat_map(|r| &r.poly) {
                    let d = (0..out.ring.len()).map(|i| geo::seg_dist(*q, out.ring[i], out.ring[(i + 1) % out.ring.len()])).fold(f64::MAX, f64::min);
                    assert!(!(1e-7..0.02).contains(&d), "{name}: a corner {d:.5} m off the outline");
                }
            }
            for (k, s) in p.drawn.storeys.iter().enumerate() {
                openings_in_one_wall(&format!("{name} storey {k}"), s);
            }
            let at: Vec<&Vec<P>> = p.drawn.storeys.iter().filter_map(|s| s.rooms.iter().find(|r| r.kind == "stair")).map(|r| &r.poly).collect();
            assert!(at.windows(2).all(|w| w[0] == w[1]), "{name}: the stair stands elsewhere upstairs");
        }
    }
}

#[test]
fn a_correction_changes_its_room_and_keeps_the_rest() {
    let (_, v) = briefs().swap_remove(0);
    let base = plans(&v).swap_remove(0);
    let mut b = base.brief.clone();
    b.change(&[json!({ "name": "Waiting and reception", "area": 47 })], &[]).expect("a change");
    assert!(base.brief.same_shell(&b));
    let r = revise(&base, &b).expect("it fits");
    let area = |p: &Plan| p.drawn.storeys[0].rooms.iter().find(|r| r.name == "Waiting and reception").map_or(0.0, Room::area);
    assert!((area(&r.plan) / 47.0 - 1.0).abs() <= 0.1, "{:.1} m2", area(&r.plan));
    assert!(area(&r.plan) > area(&base) + 1.0);
    assert!(r.moved.len() <= 4, "moved {:?}", r.moved);
    assert_eq!((r.plan.numbers.unreachable, r.plan.numbers.clash), (0, 0), "{:?}", r.plan.numbers.flaws);
    let stair = |p: &Plan| p.drawn.storeys[0].rooms[0].poly.clone();
    assert_eq!(stair(&r.plan).len(), stair(&base).len());
}

#[test]
fn what_does_not_fit_is_refused_with_its_size() {
    let (_, mut v) = briefs().swap_remove(0);
    v["rooms"][0]["area"] = json!(150);
    let e = propose(&brief(&v), 1, &|| false).expect_err("108 m2 more than before");
    assert!(e.contains("storey 0 asks") && e.contains("m2 too much"), "{e}");
    let e = propose(&brief(&json!({ "outline": [[0, 0], [30, 0], [30, 3], [0, 3]], "rooms": [{ "name": "Office", "use": "office", "area": 20 }] })), 1, &|| false)
        .expect_err("a strip 3 m deep");
    assert!(e.contains("no 1.8 m corridor"), "{e}");
}

#[test]
fn every_problem_of_a_brief_is_named_at_once() {
    let v = json!({ "corridor": 0.2, "outline": [[0, 0], [10, 0]], "rooms": [
        { "name": "A", "use": "office", "area": 0 }, { "name": "B", "use": "cellar", "area": 10 }, { "name": "C", "use": "office", "area": 10, "near": ["Z"] }] });
    let e = propose(&brief(&v), 1, &|| false).expect_err("a bad brief");
    let empty = propose(&brief(&json!({ "rooms": [{ "name": "A", "use": "office", "area": 10, "storey": [] }] })), 1, &|| false).expect_err("no storey");
    assert!(empty.contains("rooms[0].storey"), "{empty}");
    for w in ["rooms[0].area", "rooms[1].use", "\"Z\"", "corridor", "outline"] {
        assert!(e.contains(w), "{w} is missing in {e}");
    }
}

#[test]
fn without_an_outline_the_rooms_make_the_building() {
    let (_, mut v) = briefs().swap_remove(1);
    v.as_object_mut().expect("an object").remove("outline");
    let p = plans(&v).swap_remove(0);
    let need: f64 = brief(&v).expand().expect("rooms").iter().map(|s| s.iter().map(|r| r.area).sum::<f64>()).fold(0.0, f64::max);
    let gross = gross_of(&p.brief);
    assert!(gross > need && gross < need * 1.45, "{gross:.0} m2 for {need:.0} m2 of rooms");
    assert_eq!(p.numbers.unreachable, 0);
}

#[test]
fn a_numbered_room_can_be_changed_alone() {
    let mut b = brief(&json!({ "rooms": [
        { "name": "Room", "use": "bedroom", "area": 20, "count": 3 }, { "name": "Bath", "use": "bath", "area": 4, "count": 3, "in": "Room" },
        { "name": "Linen", "use": "storage", "area": 6, "near": ["Room"] }] }));
    b.change(&[json!({ "name": "Room 2", "area": 30 })], &["Bath 3".into()]).expect("a change");
    let s = b.expand().expect("rooms").swap_remove(0);
    let of = |n: &str| s.iter().find(|r| r.name == n);
    assert_eq!(of("Room 2").map(|r| r.area), Some(30.0));
    assert_eq!(of("Room 1").map(|r| r.area), Some(20.0));
    assert_eq!(of("Bath 2").and_then(|r| r.host.clone()).as_deref(), Some("Room 2"));
    assert!(of("Bath 3").is_none());
    assert_eq!(of("Linen").map(|r| r.near.clone()), Some(vec!["Room 1".to_string()]));
}

#[test]
fn a_stopped_search_says_so() {
    let (_, v) = briefs().swap_remove(1);
    assert_eq!(propose(&brief(&v), 1, &|| true).expect_err("stopped"), "stopped");
}

/// A plan found with little effort, for many shapes at once.
fn quick(b: &Brief) -> Option<Plan> {
    let storeys = b.expand().expect("rooms");
    let e = Effort { picks: 4, first: 150, last: 400, seeds: 1, keep: 1 };
    let go = || false;
    let found = with_ask(b, &storeys, |ask| best_of(configs(ask, None, &go), ask, false, &e, &go));
    found.into_iter().next().map(|c| plan_of(c, b))
}

/// Walls of a storey the way the scene unites them: lines of wall, cut where any wall ends on them.
/// Every opening has to lie in one piece of one line.
fn openings_in_one_wall(what: &str, s: &Storey) {
    let segs: Vec<(P, P)> = s.rooms.iter().flat_map(|r| (0..r.poly.len()).map(|i| (r.poly[i], r.poly[(i + 1) % r.poly.len()]))).collect();
    let mut lines: Vec<(P, f64, Vec<(f64, f64)>)> = vec![];
    for (a, b) in &segs {
        let mut u = geo::unit(sub(*b, *a));
        if u.0 < -1e-6 || (u.0.abs() <= 1e-6 && u.1 < 0.0) {
            u = (-u.0, -u.1);
        }
        let c = geo::cross(u, *a);
        let (x, y) = (dot(*a, u), dot(*b, u));
        let span = (x.min(y), x.max(y));
        match lines.iter_mut().find(|l| geo::cross(l.0, u).abs() < 1e-6 && (l.1 - c).abs() < 1e-3) {
            Some(l) => l.2.push(span),
            None => lines.push((u, c, vec![span])),
        }
    }
    for d in &s.doors {
        assert!(on_edge(&s.rooms[d.room].poly, d.at, d.w).is_some(), "{what}: the door of {} is off its wall", s.rooms[d.room].name);
    }
    let on = |l: &(P, f64, Vec<(f64, f64)>), q: P| (geo::cross(l.0, q) - l.1).abs() < 1e-3;
    let doors = s.doors.iter().map(|d| (geo::add(d.at, d.u, -d.w / 2.0), geo::add(d.at, d.u, d.w / 2.0)));
    for (a, b) in doors.chain(s.rooms.iter().flat_map(|r| r.wins.iter().copied())) {
        let l = lines.iter().find(|l| on(l, a) && on(l, b)).unwrap_or_else(|| panic!("{what}: no wall holds the opening at {a:?}"));
        let (x, y) = (dot(a, l.0).min(dot(b, l.0)), dot(a, l.0).max(dot(b, l.0)));
        assert!(l.2.iter().any(|s| s.0 <= x + 1e-6 && y <= s.1 + 1e-6), "{what}: the opening at {a:?} runs past its wall");
        let cut = segs.iter().flat_map(|s| [s.0, s.1]).filter(|q| on(l, *q)).map(|q| dot(q, l.0)).find(|t| *t > x + 1e-6 && *t < y - 1e-6);
        assert!(cut.is_none(), "{what}: a wall ends inside the opening at {a:?}");
    }
}

#[test]
fn openings_keep_to_one_wall_on_bent_and_stepped_outlines() {
    let mut shapes: Vec<(String, Vec<[f64; 2]>)> = vec![];
    for deg in [-60.0f64, -45.0, -33.0, -20.0, -11.0, -5.0, 4.0, 9.0, 17.0, 30.0, 41.0, 55.0] {
        for (d1, d2) in [(13.0, 13.0), (12.6, 14.1), (14.3, 12.0)] {
            let (u, l, m) = ((deg.to_radians().cos(), deg.to_radians().sin()), 24.3, 21.7);
            let n = (-u.1, u.0);
            // the inner lines of both wings meet here
            let x = l + (d1 - d2 * n.1) / u.1 * u.0 + d2 * n.0;
            let end = (l + u.0 * m, u.1 * m);
            let r2 = |v: f64| (v * 100.0).round() / 100.0;
            let ring = vec![[0.0, 0.0], [l, 0.0], [r2(end.0), r2(end.1)], [r2(end.0 + n.0 * d2), r2(end.1 + n.1 * d2)], [r2(x), d1], [0.0, d1]];
            shapes.push((format!("bend {deg} of {d1} and {d2} m"), ring));
        }
    }
    for s in [0.6, 1.5, 2.7, 4.0] {
        let ring = vec![[0.0, 0.0], [20.0, 0.0], [20.0, s], [41.0, s], [41.0, 13.0 + s], [20.0, 13.0 + s], [20.0, 13.0], [0.0, 13.0]];
        shapes.push((format!("step of {s} m"), ring));
    }
    let (mut made, mut all) = (0, 0);
    for (what, ring) in shapes {
        for a in [14.0, 19.0, 27.0] {
            let pts: Vec<P> = ring.iter().map(|p| (p[0], p[1])).collect();
            if ddc_geom::poly::simple_ring(&pts.iter().map(|p| ddc_geom::math::v2(p.0, p.1)).collect::<Vec<_>>(), 1e-6).is_err() {
                continue;
            }
            all += 1;
            let n = ((area(&pts).abs() * 0.72 - 30.0) / a).floor() as usize;
            let b = brief(&json!({ "outline": ring, "rooms": [
                { "name": "Office", "use": "office", "area": a, "count": n }, { "name": "WC", "use": "wc", "area": 6, "count": 2 },
                { "name": "Store", "use": "storage", "area": 8 }, { "name": "Copy", "use": "storage", "area": 10 }] }));
            let Some(p) = quick(&b) else { continue };
            made += 1;
            let what = format!("{what}, rooms of {a} m2");
            for r in &p.drawn.storeys[0].rooms {
                let n = r.poly.len();
                assert!((0..n).all(|j| dist(r.poly[j], r.poly[(j + 1) % n]) > 0.01), "{what}: {} has an edge under 1 cm", r.name);
            }
            openings_in_one_wall(&what, &p.drawn.storeys[0]);
        }
    }
    log(&format!("SHAPES {made} of {all} bent and stepped outlines planned"));
    assert!(made * 10 >= all * 6, "{made} of {all} planned");
}
