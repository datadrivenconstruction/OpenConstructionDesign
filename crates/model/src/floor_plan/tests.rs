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

/// A drawn plan the last check refused, with the rooms it names, for the run's log.
pub(super) fn rejected(p: &Plan, bad: &[String]) {
    let pts = |v: &[P]| v.iter().map(|q| format!("({:.3},{:.3})", q.0, q.1)).collect::<String>();
    log(&format!("REJECT outline {:?}: {}", p.brief.outline, bad.join("; ")));
    for (k, s) in p.drawn.storeys.iter().enumerate() {
        s.rooms.iter().for_each(|r| log(&format!("REJECT   {k} {}: {}", r.name, pts(&r.poly))));
    }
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
                let gross = outline_of(&p.brief.ring()).arc.is_none().then_some(gross);
                assert!(flaws_of(s, gross).is_empty(), "{name} storey {k}: {:?}", flaws_of(s, gross));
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
    assert!((area(&r.plan) / 47.0 - 1.0).abs() <= 0.03, "{:.1} m2", area(&r.plan));
    assert!(area(&r.plan) > area(&base) + 1.0);
    assert!(r.moved.len() <= 4, "moved {:?}", r.moved);
    assert_eq!((r.plan.numbers.unreachable, r.plan.numbers.clash), (0, 0), "{:?}", r.plan.numbers.flaws);
    let stair = |p: &Plan| p.drawn.storeys[0].rooms[0].poly.clone();
    assert_eq!(stair(&r.plan).len(), stair(&base).len());
}

#[test]
fn a_size_asked_for_is_met_or_the_answer_says_why() {
    let mut bad = vec![];
    for (name, v) in briefs().into_iter().filter(|b| ["clinic", "office", "school"].contains(&b.0)) {
        let base = plans(&v).swap_remove(0);
        let rooms: Vec<(String, f64)> =
            base.drawn.storeys[0].rooms.iter().filter(|r| r.host.is_none() && r.unit.is_none()).filter_map(|r| Some((r.name.clone(), r.ask?))).take(6).collect();
        for (room, was) in rooms {
            for by in [0.88, 1.12, 1.25] {
                let ask = (was * by * 10.0).round() / 10.0;
                let mut b = base.brief.clone();
                if b.change(&[json!({ "name": room, "area": ask })], &[]).is_err() {
                    continue;
                }
                let what = format!("{name}: {room} from {was} to {ask} m2");
                match revise(&base, &b) {
                    Err(e) => log(&format!("SIZE {what}: {e}")),
                    Ok(r) => {
                        let got = r.plan.drawn.storeys[0].rooms.iter().find(|x| x.name == room).map_or(0.0, Room::area);
                        log(&format!("SIZE {what}: {got:.1}, {:?}", r.missed));
                        let told = r.missed.iter().any(|m| m.starts_with(&room) && m.contains(&format!("{got:.1} m2")));
                        if (got / ask - 1.0).abs() > 0.03 && !told {
                            bad.push(format!("{what}: {got:.1} and not a word"));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_faulty_plan_is_not_handed_over() {
    let (_, v) = briefs().swap_remove(0);
    let good = plans(&v).swap_remove(0);
    let spoil = |f: &dyn Fn(&mut Storey)| {
        let mut p = good.clone();
        f(&mut p.drawn.storeys[0]);
        sound(p).err().unwrap_or_default()
    };
    assert!(sound(good.clone()).is_ok());
    let wider = spoil(&|s| s.rooms[1].poly[0].0 -= 0.5);
    assert!(wider.contains("rings"), "{wider}");
    let gap = spoil(&|s| s.rooms.last_mut().expect("rooms").poly.clear());
    assert!(gap.contains("rings"), "{gap}");
    let off = spoil(&|s| s.doors[0].at = geo::add(s.doors[0].at, s.doors[0].u, 40.0));
    assert!(off.contains("not in one piece of wall"), "{off}");
}

#[test]
fn what_does_not_fit_is_refused_with_its_size() {
    let (_, mut v) = briefs().swap_remove(0);
    v["rooms"][0]["area"] = json!(150);
    let e = propose(&brief(&v), 1, &|| false).expect_err("108 m2 more than before");
    assert!(e.contains("storey 0 asks") && e.contains("m2 too much"), "{e}");
    let e = propose(&brief(&json!({ "outline": [[0, 0], [30, 0], [30, 3], [0, 3]], "rooms": [{ "name": "Office", "use": "office", "area": 20 }] })), 1, &|| false)
        .expect_err("a strip 3 m deep");
    assert!(e.contains("no 1.8 m corridor") && e.contains("outline of 90 m2"), "{e}");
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
    let e = Effort { picks: 4, first: 150, last: 400, seeds: 1, keep: 4 };
    let go = || false;
    let found = with_ask(b, &storeys, |ask| best_of(configs(ask, None, &go), ask, false, &e, &go));
    found.into_iter().find_map(|c| sound(plan_of(c, b)).ok())
}

/// What is wrong with the walls of a storey: short edges, gaps, overlaps, and openings that do not
/// lie in one piece of wall, with walls united the way the scene does it (lines of wall, cut where
/// any wall ends on them).
fn flaws_of(s: &Storey, gross: Option<f64>) -> Vec<String> {
    let mut bad = vec![];
    for r in &s.rooms {
        let n = r.poly.len();
        let least = (0..n).map(|j| dist(r.poly[j], r.poly[(j + 1) % n])).fold(f64::MAX, f64::min);
        if n < 3 || least < geo::SAME - 1e-6 {
            bad.push(format!("{}: {n} corners, shortest edge {least:.4} m", r.name));
        }
    }
    let sum: f64 = s.rooms.iter().map(Room::area).sum();
    if let Some(g) = gross.filter(|g| (sum - g).abs() > 0.01) {
        bad.push(format!("rooms cover {sum:.3} m2 of {g:.3}"));
    }
    let v2 = |r: &Room| r.poly.iter().map(|p| ddc_geom::math::v2(p.0, p.1)).collect::<Vec<_>>();
    for (i, a) in s.rooms.iter().enumerate() {
        let pieces = ddc_geom::poly::convex_pieces(&v2(a));
        for b in &s.rooms[..i] {
            let over = ddc_geom::poly::overlap_area(&v2(b), &pieces).abs();
            if over > 0.002 && b.holes.is_empty() {
                bad.push(format!("{} and {} overlap by {over:.4} m2", a.name, b.name));
            }
        }
    }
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
    let on = |l: &(P, f64, Vec<(f64, f64)>), q: P| (geo::cross(l.0, q) - l.1).abs() < 1e-3;
    let mut open: Vec<(String, P, P)> = vec![];
    for d in &s.doors {
        let name = format!("door of {}", s.rooms[d.room].name);
        if on_edge(&s.rooms[d.room].poly, d.at, d.w).is_none() {
            bad.push(format!("{name}: off its wall"));
        }
        open.push((name, geo::add(d.at, d.u, -d.w / 2.0), geo::add(d.at, d.u, d.w / 2.0)));
    }
    for r in &s.rooms {
        for w in &r.wins {
            if on_edge(&r.poly, mid(w.0, w.1), dist(w.0, w.1)).is_none() {
                bad.push(format!("window of {}: off its wall", r.name));
            }
            open.push((format!("window of {}", r.name), w.0, w.1));
        }
    }
    for (name, a, b) in open {
        let ends = |u: P| (dot(a, u).min(dot(b, u)), dot(a, u).max(dot(b, u)));
        let near: Vec<_> = lines.iter().filter(|l| on(l, a) && on(l, b)).collect();
        let holds = |l: &&&(P, f64, Vec<(f64, f64)>)| l.2.iter().any(|s| s.0 <= ends(l.0).0 + 1e-6 && ends(l.0).1 <= s.1 + 1e-6);
        let Some(l) = near.iter().find(holds) else {
            bad.push(format!("{name}: {:?}..{:?} runs past its wall, {near:?}", a, b));
            continue;
        };
        let (x, y) = ends(l.0);
        if segs.iter().flat_map(|s| [s.0, s.1]).filter(|q| on(l, *q)).map(|q| dot(q, l.0)).any(|t| t > x + 1e-6 && t < y - 1e-6) {
            bad.push(format!("{name}: a wall ends inside it"));
        }
    }
    bad
}

/// Outlines of every kind with their name: rectangles, L, T and U, also turned and with a small step,
/// bends from -60 to 60 degrees with wings of different length and depth, steps, bays, notches,
/// ring sectors, bars with one bulging side.
fn outlines() -> Vec<(String, Vec<Vec<f64>>)> {
    let mut out = vec![];
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let plain: [(&str, &[(f64, f64)]); 12] = [
        ("rectangle 18 x 12", &[(0.0, 0.0), (18.0, 0.0), (18.0, 12.0), (0.0, 12.0)]),
        ("rectangle 30 x 9.5", &[(0.0, 0.0), (30.0, 0.0), (30.0, 9.5), (0.0, 9.5)]),
        ("rectangle 52 x 14", &[(0.0, 0.0), (52.0, 0.0), (52.0, 14.0), (0.0, 14.0)]),
        ("rectangle 26 x 24", &[(0.0, 0.0), (26.0, 0.0), (26.0, 24.0), (0.0, 24.0)]),
        ("L 30 x 28", &[(0.0, 0.0), (30.0, 0.0), (30.0, 12.5), (13.0, 12.5), (13.0, 28.0), (0.0, 28.0)]),
        ("L 22 x 40", &[(0.0, 0.0), (22.0, 0.0), (22.0, 14.0), (12.0, 14.0), (12.0, 40.0), (0.0, 40.0)]),
        ("T", &[(0.0, 0.0), (44.0, 0.0), (44.0, 13.0), (28.5, 13.0), (28.5, 29.0), (15.5, 29.0), (15.5, 13.0), (0.0, 13.0)]),
        ("T to one side", &[(0.0, 0.0), (38.0, 0.0), (38.0, 12.0), (33.0, 12.0), (33.0, 24.0), (19.0, 24.0), (19.0, 12.0), (0.0, 12.0)]),
        ("U", &[(0.0, 0.0), (44.0, 0.0), (44.0, 28.0), (31.5, 28.0), (31.5, 13.0), (12.5, 13.0), (12.5, 28.0), (0.0, 28.0)]),
        ("U with unequal arms", &[(0.0, 0.0), (48.0, 0.0), (48.0, 22.0), (34.0, 22.0), (34.0, 12.0), (12.0, 12.0), (12.0, 32.0), (0.0, 32.0)]),
        ("L with a step", &[(0.0, 0.0), (20.0, 0.0), (20.0, 0.2), (34.0, 0.2), (34.0, 12.7), (13.0, 12.7), (13.0, 28.0), (0.0, 28.0)]),
        ("T with a notch", &[(0.0, 0.0), (8.0, 0.0), (8.0, 1.0), (13.0, 1.0), (13.0, 0.0), (44.0, 0.0), (44.0, 13.0), (28.5, 13.0), (28.5, 27.0), (15.5, 27.0), (15.5, 13.0), (0.0, 13.0)]),
    ];
    for (name, ring) in plain {
        for deg in [0.0f64, 17.0, 45.0] {
            let (s, c) = deg.to_radians().sin_cos();
            let ring = ring.iter().map(|p| vec![r2(p.0 * c - p.1 * s), r2(p.0 * s + p.1 * c)]).collect();
            out.push((format!("{name} turned by {deg}"), ring));
        }
    }
    for deg in [-60.0f64, -52.0, -45.0, -37.0, -30.0, -24.0, -20.0, -15.0, -11.0, -7.0, -4.0, 3.0, 5.0, 9.0, 13.0, 18.0, 22.0, 27.0, 33.0, 41.0, 48.0, 60.0] {
        for (d1, d2) in [(13.0, 13.0), (12.6, 14.1), (14.3, 12.0)] {
            for (l, m) in [(24.3, 21.7), (17.2, 33.0)] {
                let u = (deg.to_radians().cos(), deg.to_radians().sin());
                let n = (-u.1, u.0);
                // the inner lines of both wings meet here
                let x = l + (d1 - d2 * n.1) / u.1 * u.0 + d2 * n.0;
                let end = (l + u.0 * m, u.1 * m);
                let ring = vec![vec![0.0, 0.0], vec![l, 0.0], vec![r2(end.0), r2(end.1)], vec![r2(end.0 + n.0 * d2), r2(end.1 + n.1 * d2)], vec![r2(x), d1], vec![0.0, d1]];
                // unequal wings at a slight bend would meet beyond their ends
                if x > 4.0 && dist((x, d1), (ring[3][0], ring[3][1])) > 4.0 && x < l + m * 0.6 {
                    out.push((format!("bend {deg}, wings {l} x {d1} and {m} x {d2}"), ring));
                }
            }
        }
    }
    for s in [0.07, 0.3, 0.6, 1.1, 1.5, 2.1, 2.7, 4.0] {
        for x in [17.0, 22.5] {
            let ring = [[0.0, 0.0], [x, 0.0], [x, s], [41.0, s], [41.0, 13.0 + s], [x, 13.0 + s], [x, 13.0], [0.0, 13.0]];
            out.push((format!("step {s} at {x}"), ring.iter().map(|p| p.to_vec()).collect()));
        }
    }
    // a bay or a notch in the long side
    for (w, h) in [(4.0, 1.2), (6.0, 0.4), (5.0, 2.4), (8.0, -0.5), (5.0, -1.5)] {
        let ring = [[0.0, 0.0], [36.0, 0.0], [36.0, 13.0], [14.0 + w, 13.0], [14.0 + w, 13.0 + h], [14.0, 13.0 + h], [14.0, 13.0], [0.0, 13.0]];
        out.push((format!("bay {w} x {h}"), ring.iter().map(|p| p.to_vec()).collect()));
    }
    for r in [14.0f64, 24.0, 38.0] {
        for span in [45.0f64, 80.0, 120.0, 160.0] {
            let (r0, r1, a) = (r, r + 13.2, span.to_radians());
            let p = |r: f64, a: f64| (r * a.cos(), r * a.sin());
            let h = |r: f64| r * (1.0 - (a / 2.0).cos());
            let (q0, q1, q2, q3) = (p(r1, 0.2), p(r1, 0.2 + a), p(r0, 0.2 + a), p(r0, 0.2));
            let ring = vec![vec![q0.0, q0.1, h(r1)], vec![q1.0, q1.1], vec![q2.0, q2.1, -h(r0)], vec![q3.0, q3.1]];
            if a * r > 14.0 {
                out.push((format!("curve of {span} degrees, inner radius {r}"), ring));
            }
        }
    }
    for h in [0.8, 1.9, 3.1] {
        out.push((format!("bulge of {h}"), vec![vec![0.0, 0.0, h], vec![34.0, 0.0], vec![34.0, 12.4], vec![0.0, 12.4]]));
    }
    out
}

#[test]
fn walls_and_openings_are_clean_on_every_outline() {
    let mut jobs: Vec<(String, J)> = vec![];
    for (what, ring) in outlines() {
        let o = outline_of(&ring.iter().map(|p| [p[0], p[1], p.get(2).copied().unwrap_or(0.0)]).collect::<Vec<_>>());
        for a in [14.0, 19.0, 27.0] {
            let n = ((area(&o.ring).abs() * 0.72 - 30.0) / a).floor().min(55.0) as usize;
            let v = json!({ "outline": ring, "rooms": [
                { "name": "Office", "use": "office", "area": a, "count": n }, { "name": "WC", "use": "wc", "area": 6, "count": 2 },
                { "name": "Store", "use": "storage", "area": 8 }, { "name": "Copy", "use": "storage", "area": 10 }] });
            jobs.push((format!("{what}, rooms of {a} m2"), v));
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    // (job, its problems, or why there is no plan)
    let done: std::sync::Mutex<Vec<(usize, Result<Vec<String>, String>)>> = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, v)) = jobs.get(i) else { break };
                let r = std::panic::catch_unwind(|| {
                    let b = brief(v);
                    let Some(p) = quick(&b) else {
                        return Err(propose(&b, 1, &|| false).err().unwrap_or_default());
                    };
                    let straight = p.brief.outline.iter().all(|q| q.len() < 3);
                    Ok(flaws_of(&p.drawn.storeys[0], straight.then(|| gross_of(&p.brief))))
                });
                let r = r.unwrap_or_else(|_| Ok(vec!["the planner panicked".into()]));
                done.lock().expect("results").push((i, r));
            });
        }
    });
    let mut done = done.into_inner().expect("results");
    done.sort_by_key(|d| d.0);
    let none: Vec<String> = done.iter().filter_map(|d| d.1.as_ref().err().map(|e| format!("{}: {e}", jobs[d.0].0))).collect();
    let bad: Vec<String> = done.iter().filter_map(|d| d.1.as_ref().ok().filter(|b| !b.is_empty()).map(|b| format!("{}: {}", jobs[d.0].0, b.join("; ")))).collect();
    log(&format!("SHAPES {} outlines, {} without a plan, {} with flaws", jobs.len(), none.len(), bad.len()));
    none.iter().for_each(|n| log(&format!("SHAPES no plan: {n}")));
    bad.iter().for_each(|b| log(&format!("SHAPES bad: {b}")));
    assert!(bad.is_empty(), "{} of {} outlines:\n{}", bad.len(), jobs.len(), bad.join("\n"));
    assert!(none.is_empty(), "{} of {} without a plan:\n{}", none.len(), jobs.len(), none.join("\n"));
}

/// The same outline in other places: turned, far from the origin, mirrored, begun at another corner.
/// `round`: coordinates given to the millimetre.
fn moved(ring: &[[f64; 3]], deg: f64, away: P, mirror: bool, start: usize, round: bool) -> Vec<Vec<f64>> {
    let (s, c) = deg.to_radians().sin_cos();
    let r3 = |v: f64| if round { (v * 1000.0).round() / 1000.0 } else { v };
    let n = ring.len();
    // a mirrored outline runs the other way round, its edges keep their bend
    (0..n)
        .map(|i| {
            let p = ring[(i + start) % n];
            let x = if mirror { -p[0] } else { p[0] };
            vec![r3(x * c - p[1] * s + away.0), r3(x * s + p[1] * c + away.1), p[2]]
        })
        .collect()
}

/// Outlines that stand somewhere else in the tests of the plan's own frame.
fn standing() -> [(&'static str, Vec<[f64; 3]>); 6] {
    let flat = |v: &[(f64, f64)]| v.iter().map(|p| [p.0, p.1, 0.0]).collect::<Vec<_>>();
    [
        ("rectangle", flat(&[(0.0, 0.0), (32.0, 0.0), (32.0, 12.5), (0.0, 12.5)])),
        ("L", flat(&[(0.0, 0.0), (22.0, 0.0), (22.0, 14.0), (12.0, 14.0), (12.0, 40.0), (0.0, 40.0)])),
        (
            "T with a notch",
            flat(&[(0.0, 0.0), (8.0, 0.0), (8.0, 1.0), (13.0, 1.0), (13.0, 0.0), (44.0, 0.0), (44.0, 13.0), (28.5, 13.0), (28.5, 27.0), (15.5, 27.0), (15.5, 13.0), (0.0, 13.0)]),
        ),
        ("U", flat(&[(0.0, 0.0), (48.0, 0.0), (48.0, 22.0), (34.0, 22.0), (34.0, 12.0), (12.0, 12.0), (12.0, 32.0), (0.0, 32.0)])),
        ("bend", flat(&[(0.0, 0.0), (24.0, 0.0), (42.8, 10.85), (36.4, 21.93), (20.78, 12.91), (0.0, 12.91)])),
        ("curve", vec![[37.2, 0.0, 10.896], [0.0, 37.2, 0.0], [0.0, 24.0, -7.029], [24.0, 0.0, 0.0]]),
    ]
}

/// From every corner, at every angle, either way round: one normal form.
#[test]
fn an_outline_has_one_normal_form() {
    let mut bad = vec![];
    for (name, ring) in &standing() {
        let curved = ring.iter().any(|p| p[2] != 0.0);
        let form = |v: Vec<Vec<f64>>| shape::framed(&v.iter().map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>(), &|_| 0.0).ring;
        let first = form(moved(ring, 0.0, (0.0, 0.0), false, 0, !curved));
        for deg in (0..360).step_by(3) {
            for mirror in [false, true] {
                for start in 0..ring.len() {
                    let got = form(moved(ring, f64::from(deg), (812.3, -77.7), mirror, start, !curved));
                    let off = got.iter().zip(&first).map(|(a, b)| dist(*a, *b)).fold(0.0, f64::max);
                    if got.len() != first.len() || off > 1e-9 {
                        bad.push(format!("{name} at {deg}, mirrored {mirror}, from corner {start}: {off:.4} m off"));
                    }
                }
            }
        }
    }
    bad.iter().take(40).for_each(|b| log(&format!("FORM bad: {b}")));
    assert!(bad.is_empty(), "{} differ, first {:?}", bad.len(), bad.first());
}

/// Two copies of a corner on either side of a rounding step are one corner.
#[test]
fn outlines_are_joined_by_their_corners_at_any_place() {
    for k in 0..400 {
        let a = f64::from(k) * 0.9f64.to_radians();
        let at = |x: f64, y: f64, e: f64| (x * a.cos() - y * a.sin() + 0.000_05 + e, x * a.sin() + y * a.cos() + 0.000_05 - e);
        let one = vec![at(0.0, 0.0, 0.0), at(9.0, 0.0, 0.0), at(9.0, 5.0, 0.0), at(0.0, 5.0, 0.0)];
        let two = vec![at(0.0, 5.0, 1e-12), at(4.0, 5.0, 1e-12), at(4.0, 11.0, 0.0), at(0.0, 11.0, 0.0)];
        let three = vec![at(4.0, 5.0, -1e-12), at(9.0, 5.0, 1e-12), at(9.0, 11.0, 0.0), at(4.0, 11.0, -1e-12)];
        let r = geo::weld(&[one, two, three], false);
        assert!(r.len() == 1 && (area(&r[0]) - 99.0).abs() < 1e-6, "step {k}: {} rings", r.len());
    }
}

#[test]
fn the_plan_does_not_depend_on_where_the_outline_stands() {
    let shapes = standing();
    let mut bad = vec![];
    for (name, ring) in &shapes {
        let curved = ring.iter().any(|p| p[2] != 0.0);
        let total = area(&outline_of(ring).ring).abs();
        let n = ((total * 0.72 - 30.0) / 19.0).floor() as usize;
        // sorted areas of the rooms, number of doors and windows, flaws
        let look = |ring: Vec<Vec<f64>>, start: usize| -> Option<(Vec<f64>, usize, usize, Vec<String>)> {
            let v = json!({ "outline": ring, "front": (ring.len() - start) % ring.len(), "rooms": [
                { "name": "Office", "use": "office", "area": 19, "count": n }, { "name": "WC", "use": "wc", "area": 6, "count": 2 }, { "name": "Store", "use": "storage", "area": 8 }] });
            let p = quick(&brief(&v))?;
            let s = &p.drawn.storeys[0];
            let mut a: Vec<f64> = s.rooms.iter().map(Room::area).collect();
            a.sort_by(f64::total_cmp);
            let wrong = flaws_of(s, (!curved).then(|| gross_of(&p.brief)));
            Some((a, s.doors.len(), s.rooms.iter().map(|r| r.wins.len()).sum(), wrong))
        };
        let Some(first) = look(moved(ring, 0.0, (0.0, 0.0), false, 0, !curved), 0) else {
            bad.push(format!("{name}: no plan"));
            continue;
        };
        for deg in [0.0, 7.0, 17.0, 33.0, 45.0, 71.0, 90.0] {
            let all = (0..if deg == 45.0 { ring.len() } else { 0 }).map(|s| ((0.0, 0.0), false, s));
            for (away, mirror, start) in all.chain([((0.0, 0.0), false, 0), ((1234.5, -987.3), false, 0), ((0.0, 0.0), true, 0), ((-310.0, 55.5), true, 3), ((0.0, 0.0), false, 2)]) {
                let what = format!("{name} turned by {deg}, moved by {away:?}, mirrored {mirror}, from corner {start}");
                match look(moved(ring, deg, away, mirror, start, !curved), start) {
                    None => bad.push(format!("{what}: no plan")),
                    Some(x) => {
                        bad.extend(x.3.iter().map(|w| format!("{what}: {w}")));
                        let off = x.0.iter().zip(&first.0).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
                        if x.0.len() != first.0.len() || off > 0.1 || x.1 != first.1 || x.2 != first.2 {
                            bad.push(format!("{what}: {} rooms, {} doors, {} windows, an area {off:.2} m2 off; unturned {} rooms, {} doors, {} windows", x.0.len(), x.1, x.2, first.0.len(), first.1, first.2));
                        }
                    }
                }
            }
        }
    }
    bad.iter().for_each(|b| log(&format!("FRAME bad: {b}")));
    assert!(bad.is_empty(), "{} differ:\n{}", bad.len(), bad.join("\n"));
}

/// The facades of the U and of its mirror image, room by room, for the run's log.
#[test]
fn facades_of_the_u_and_its_mirror() {
    let ring = &standing()[3].1;
    let n = ((area(&outline_of(ring).ring).abs() * 0.72 - 30.0) / 19.0).floor() as usize;
    for mirror in [false, true] {
        let v = json!({ "outline": moved(ring, 0.0, (0.0, 0.0), mirror, 0, true), "front": 0, "rooms": [
            { "name": "Office", "use": "office", "area": 19, "count": n }, { "name": "WC", "use": "wc", "area": 6, "count": 2 }, { "name": "Store", "use": "storage", "area": 8 }] });
        let p = quick(&brief(&v)).expect("a plan");
        let s = &p.drawn.storeys[0];
        let mut lines = vec![];
        for r in &s.rooms {
            let real = p.cfg.sh.placed();
            let mut eds: Vec<String> = real
                .lit_edges(&r.poly, 0)
                .iter()
                .map(|e| {
                    let (a, l, u) = (e.0, dist(e.0, e.1), geo::unit(sub(e.1, e.0)));
                    let f = finish::free_of(s, e.0, e.1);
                    let mut why: Vec<String> = vec![];
                    for (ri, q) in s.rooms.iter().enumerate().flat_map(|(ri, r)| r.poly.iter().chain(r.holes.iter().flatten()).map(move |q| (ri, q))) {
                        let (x, y) = (dot(u, sub(*q, a)), geo::cross(u, sub(*q, a)));
                        if y.abs() < 0.01 && x > -0.01 && x < l + 0.01 {
                            why.push(format!("p{}@{x:.4}/{y:.1e}", s.rooms[ri].kind));
                        }
                    }
                    for q in &s.columns {
                        let (x, y) = (dot(u, sub(*q, a)), geo::cross(u, sub(*q, a)));
                        if y.abs() < 0.3 && x > -0.3 && x < l + 0.3 {
                            why.push(format!("c@{x:.4}/{y:.3}"));
                        }
                    }
                    for d in &s.doors {
                        let (x, y) = (dot(u, sub(d.at, a)), geo::cross(u, sub(d.at, a)));
                        if y.abs() < 0.1 && x > -0.5 && x < l + 0.5 {
                            why.push(format!("d{:?}@{x:.4}/{y:.1e}w{}", d.other, d.w));
                        }
                    }
                    why.sort();
                    format!("{l:.4}:{}{{{}}}", f.iter().map(|(x, y)| format!("[{x:.4},{y:.4}|{:.4},{:.4}]", l - y, l - x)).collect::<String>(), why.join(" "))
                })
                .collect();
            eds.sort();
            let mut w: Vec<String> = r.wins.iter().map(|w| format!("{:.2}", dist(w.0, w.1))).collect();
            w.sort();
            lines.push(format!("{} {:.3} edges {} wins {}", r.kind, r.area(), eds.join(" "), w.join(",")));
        }
        lines.sort();
        log(&format!("U mirror {mirror}: {} windows, {} doors", s.rooms.iter().map(|r| r.wins.len()).sum::<usize>(), s.doors.len()));
        lines.iter().for_each(|l| log(&format!("U mirror {mirror}: {l}")));
    }
}
