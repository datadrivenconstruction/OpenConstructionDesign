// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Six briefs, each planned here and with the rectangle programme, measured by the same ruler.

use std::io::Write;

use serde_json::{json, Value as J};

use super::finish::{Room, Storey};
use super::*;
use crate::house_program::{plan_house, HouseProgram, HouseRoom, StoreyProgram};

fn bend(r: f64, a: f64) -> f64 {
    r * (1.0 - (a / 2.0).cos())
}

/// A ring sector between radii `r0` and `r1`, from `a0` to `a1` degrees.
fn sector(r0: f64, r1: f64, a0: f64, a1: f64) -> J {
    let (a0, a1) = (a0.to_radians(), a1.to_radians());
    let p = |r: f64, a: f64| (r * a.cos(), r * a.sin());
    let (a, b, c, d) = (p(r1, a0), p(r1, a1), p(r0, a1), p(r0, a0));
    json!([[a.0, a.1, bend(r1, a1 - a0)], [b.0, b.1], [c.0, c.1, -bend(r0, a1 - a0)], [d.0, d.1]])
}

fn briefs() -> Vec<(&'static str, J)> {
    vec![
        (
            "clinic, bar",
            json!({ "storeys": 1, "outline": [[0, 0], [21, 0], [21, 12.6], [0, 12.6]], "corridor": 1.8, "rooms": [
                { "name": "Waiting and reception", "use": "lobby", "area": 42 },
                { "name": "Consulting room", "use": "office", "area": 16, "count": 4 },
                { "name": "Treatment room", "use": "ward", "area": 18, "near": ["Consulting room 1"] },
                { "name": "Nurses", "use": "staff", "area": 14 },
                { "name": "Laboratory", "use": "lab", "area": 14 },
                { "name": "Patient WC", "use": "wc", "area": 4, "near": ["Waiting and reception"] },
                { "name": "Accessible WC", "use": "wc", "area": 5, "near": ["Waiting and reception"] },
                { "name": "Staff room", "use": "staff", "area": 15 },
                { "name": "Staff WC", "use": "wc", "area": 4, "near": ["Staff room"] },
                { "name": "Clean store", "use": "storage", "area": 8, "near": ["Treatment room"] },
                { "name": "Dirty utility", "use": "technical", "area": 7 },
                { "name": "Records", "use": "storage", "area": 8 },
                { "name": "Plant room", "use": "technical", "area": 9 }] }),
        ),
        (
            "office, L",
            json!({ "storeys": 3, "storey_height": 3.4, "outline": [[0, 0], [36, 0], [36, 13.5], [14, 13.5], [14, 30], [0, 30]], "rooms": [
                { "name": "Lobby", "use": "lobby", "area": 60, "storey": 0 },
                { "name": "Cafe", "use": "dining", "area": 70, "storey": 0, "near": ["Lobby"] },
                { "name": "Meeting room", "use": "meeting", "area": 30, "count": 3, "storey": 0 },
                { "name": "Office", "use": "office", "area": 25, "count": 8, "storey": 0 },
                { "name": "Bike store", "use": "storage", "area": 20, "storey": 0 },
                { "name": "Open office", "use": "office", "area": 95, "count": 2, "storey": [1, 2] },
                { "name": "Team office", "use": "office", "area": 22, "count": 8, "storey": [1, 2] },
                { "name": "Meeting", "use": "meeting", "area": 28, "count": 2, "storey": [1, 2] },
                { "name": "Print and copy", "use": "storage", "area": 10, "storey": [1, 2] },
                { "name": "Tea kitchen", "use": "kitchen", "area": 14, "storey": "each" },
                { "name": "WC women", "use": "wc", "area": 14, "storey": "each" },
                { "name": "WC men", "use": "wc", "area": 14, "storey": "each" },
                { "name": "Accessible WC", "use": "wc", "area": 5, "storey": "each" },
                { "name": "Cleaner", "use": "storage", "area": 5, "storey": "each" },
                { "name": "Server and riser", "use": "technical", "area": 10, "storey": "each" }] }),
        ),
        (
            "school, curved",
            json!({ "storeys": 2, "storey_height": 3.5, "corridor": 2.4, "outline": sector(30.0, 44.0, 35.0, 145.0), "rooms": [
                { "name": "Gym", "use": "gym", "area": 270, "storey": 0 },
                { "name": "Entrance hall", "use": "lobby", "area": 80, "storey": 0 },
                { "name": "Canteen", "use": "dining", "area": 110, "storey": 0 },
                { "name": "Kitchen", "use": "kitchen", "area": 40, "storey": 0, "link": ["Canteen"] },
                { "name": "Head office", "use": "office", "area": 20, "storey": 0 },
                { "name": "Secretary", "use": "office", "area": 18, "storey": 0 },
                { "name": "Staff room", "use": "staff", "area": 45, "storey": 0 },
                { "name": "Classroom", "use": "classroom", "area": 60, "count": 8 },
                { "name": "Art room", "use": "classroom", "area": 75, "storey": 1 },
                { "name": "Library", "use": "office", "area": 90, "storey": 1 },
                { "name": "Group room", "use": "meeting", "area": 28, "count": 2, "storey": 1 },
                { "name": "WC girls", "use": "wc", "area": 22, "storey": "each" },
                { "name": "WC boys", "use": "wc", "area": 22, "storey": "each" },
                { "name": "Accessible WC", "use": "wc", "area": 5, "storey": "each" },
                { "name": "Store", "use": "storage", "area": 15, "storey": "each" },
                { "name": "Plant", "use": "technical", "area": 25, "storey": 0 }] }),
        ),
        (
            "house in a slope",
            json!({ "storeys": 2, "storey_height": 2.9, "outline": [[0, 0], [11.5, 0], [11.5, 8.4], [0, 8.4]], "blind": [{ "edge": 2, "storeys": [0] }], "rooms": [
                { "name": "Living room", "use": "living", "area": 32, "storey": 0 },
                { "name": "Kitchen", "use": "kitchen", "area": 13, "storey": 0, "link": ["Living room"] },
                { "name": "Guest WC", "use": "wc", "area": 3, "storey": 0 },
                { "name": "Utility", "use": "technical", "area": 8, "storey": 0, "wet": true },
                { "name": "Store", "use": "storage", "area": 5, "storey": 0 },
                { "name": "Study", "use": "office", "area": 11, "storey": 0 },
                { "name": "Main bedroom", "use": "bedroom", "area": 17, "storey": 1 },
                { "name": "Bedroom", "use": "bedroom", "area": 13, "count": 2, "storey": 1 },
                { "name": "Bathroom", "use": "bath", "area": 8, "storey": 1 },
                { "name": "Shower", "use": "bath", "area": 4.5, "storey": 1, "in": "Main bedroom" },
                { "name": "Wardrobe", "use": "storage", "area": 5, "storey": 1 },
                { "name": "Work corner", "use": "office", "area": 10, "storey": 1 }] }),
        ),
        (
            "hotel, bent wing",
            json!({ "storeys": 3, "storey_height": 3.2, "outline": [[0, 0], [26, 0], [44.19, 10.5], [37.19, 22.62], [22.25, 14], [0, 14]], "rooms": [
                { "name": "Lobby", "use": "lobby", "area": 70, "storey": 0 },
                { "name": "Breakfast room", "use": "dining", "area": 80, "storey": 0, "near": ["Lobby"] },
                { "name": "Kitchen", "use": "kitchen", "area": 30, "storey": 0, "link": ["Breakfast room"] },
                { "name": "Office", "use": "office", "area": 16, "count": 2, "storey": 0 },
                { "name": "Luggage", "use": "storage", "area": 10, "storey": 0 },
                { "name": "Laundry", "use": "technical", "area": 25, "storey": 0 },
                { "name": "Staff room", "use": "staff", "area": 18, "storey": 0 },
                { "name": "WC women", "use": "wc", "area": 12, "storey": 0 },
                { "name": "WC men", "use": "wc", "area": 12, "storey": 0 },
                { "name": "Guest room", "use": "bedroom", "area": 20, "count": 3, "storey": 0 },
                { "name": "Room", "use": "bedroom", "area": 20, "count": 20, "storey": [1, 2] },
                { "name": "Bath", "use": "bath", "area": 4.5, "count": 20, "storey": [1, 2], "in": "Room" },
                { "name": "Linen", "use": "storage", "area": 8, "storey": [1, 2] }] }),
        ),
        (
            "flats, one stair",
            json!({ "storeys": 4, "storey_height": 2.9, "corridor": 1.6, "lift": true, "stairs": 1, "outline": [[0, 0], [25, 0], [25, 15], [0, 15]], "rooms": [
                { "name": "Flat A", "use": "flat", "area": 62, "count": 2, "storey": "each", "rooms": [
                    { "name": "Living and kitchen", "use": "living", "area": 26 },
                    { "name": "Bedroom", "use": "bedroom", "area": 14 },
                    { "name": "Bath", "use": "bath", "area": 5.5 },
                    { "name": "Store", "use": "storage", "area": 3 }] },
                { "name": "Flat B", "use": "flat", "area": 85, "count": 2, "storey": "each", "rooms": [
                    { "name": "Living and kitchen", "use": "living", "area": 30 },
                    { "name": "Main bedroom", "use": "bedroom", "area": 15 },
                    { "name": "Bedroom", "use": "bedroom", "area": 12 },
                    { "name": "Bath", "use": "bath", "area": 6 },
                    { "name": "WC", "use": "wc", "area": 2.5 },
                    { "name": "Store", "use": "storage", "area": 3 }] },
                { "name": "Store rooms", "use": "storage", "area": 14, "storey": "each" }] }),
        ),
    ]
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
                adjacent: rs.iter().flat_map(|r| r.link.iter().chain(&r.host).map(|o| (r.name.clone(), o.clone()))).collect(),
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
                    let pieces = ddc_geom::poly::convex_pieces(&v2(a));
                    for b in &s.rooms[..i] {
                        let over = ddc_geom::poly::overlap_area(&v2(b), &pieces).abs();
                        assert!(over < 0.05, "{name} storey {k}: {} and {} overlap by {over:.2} m2", a.name, b.name);
                    }
                }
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
