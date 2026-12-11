// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::LayerSpec;

fn prog(rooms: &[(&str, f64)], adj: &[(&str, &str)], entry: Option<&str>) -> RoomProgram {
    RoomProgram {
        rooms: rooms.iter().map(|&(n, a)| ProgramRoom { name: n.into(), area: a, min_side: None }).collect(),
        adjacent: adj.iter().map(|&(a, b)| (a.into(), b.into())).collect(),
        entry: entry.map(Into::into),
        width: None,
        depth: None,
    }
}

fn flat() -> RoomProgram {
    prog(
        &[("Living", 24.0), ("Kitchen", 12.0), ("Bedroom", 14.0), ("Bath", 6.0), ("Hall", 8.0)],
        &[("Hall", "Living"), ("Hall", "Bath"), ("Hall", "Bedroom"), ("Living", "Kitchen")],
        Some("Hall"),
    )
}

/// Nine rooms: above the exhaustive limit, so the swap search runs.
fn house() -> RoomProgram {
    prog(
        &[
            ("Living", 28.0),
            ("Kitchen", 12.0),
            ("Hall", 10.0),
            ("Bed 1", 14.0),
            ("Bed 2", 12.0),
            ("Bed 3", 10.0),
            ("Bath", 7.0),
            ("WC", 4.0),
            ("Store", 5.0),
        ],
        &[("Hall", "Living"), ("Hall", "Bed 1"), ("Hall", "Bath"), ("Living", "Kitchen"), ("Bed 1", "Bed 2")],
        Some("Hall"),
    )
}

fn overlap(a: &Rect, b: &Rect) -> f64 {
    let w = a.x1.min(b.x1) - a.x0.max(b.x0);
    let h = a.y1.min(b.y1) - a.y0.max(b.y0);
    w.max(0.0) * h.max(0.0)
}

/// Areas within ±10 %, no overlaps, the rooms fill the footprint, every required pair shares a
/// wall long enough for a door and the door sits on that common wall.
fn assert_sound(p: &RoomProgram, l: &Layout) {
    assert!(l.unmet.is_empty(), "unmet: {:?}", l.unmet);
    for r in &l.rooms {
        let e = r.rect.area() / r.target - 1.0;
        assert!(e.abs() <= 0.10, "{}: area {} vs {}", r.name, r.rect.area(), r.target);
        assert!(r.rect.x0 >= -EPS && r.rect.y0 >= -EPS);
        assert!(r.rect.x1 <= l.width + EPS && r.rect.y1 <= l.depth + EPS);
    }
    for (i, a) in l.rooms.iter().enumerate() {
        for b in &l.rooms[i + 1..] {
            assert!(overlap(&a.rect, &b.rect) < 1e-9, "{} overlaps {}", a.name, b.name);
        }
    }
    let sum: f64 = l.rooms.iter().map(|r| r.rect.area()).sum();
    assert!((sum - l.width * l.depth).abs() < 1e-6, "gaps: {sum} of {}", l.width * l.depth);
    let idx = |n: &str| l.rooms.iter().position(|r| r.name == n).unwrap();
    for (a, b) in &p.adjacent {
        let (i, j) = (idx(a), idx(b));
        let (ax, c, lo, hi) = shared_wall(&l.rooms[i].rect, &l.rooms[j].rect)
            .unwrap_or_else(|| panic!("{a} and {b} share no wall"));
        assert!(hi - lo >= MIN_SHARED - EPS, "{a}/{b}: common wall {}", hi - lo);
        let d = l
            .doors
            .iter()
            .find(|d| d.rooms == (i.min(j), Some(i.max(j))))
            .unwrap_or_else(|| panic!("no door {a}/{b}"));
        let (m, k) = if ax { d.at } else { (d.at.1, d.at.0) };
        assert_eq!(d.along_x, ax);
        assert!((k - c).abs() < EPS && m - DOOR_WIDTH / 2.0 >= lo - EPS && m + DOOR_WIDTH / 2.0 <= hi + EPS);
    }
    if let Some(e) = &p.entry {
        assert!(l.doors.iter().any(|d| d.rooms == (idx(e), None)), "no entrance");
    }
}

#[test]
fn a_small_flat_meets_its_areas_and_adjacencies() {
    let p = flat();
    assert_sound(&p, &layout_program(&p).unwrap());
}

#[test]
fn nine_rooms_meet_their_areas_and_adjacencies() {
    let p = house();
    assert_sound(&p, &layout_program(&p).unwrap());
}

#[test]
fn the_same_program_gives_the_same_layout() {
    let p = house();
    assert_eq!(layout_program(&p).unwrap(), layout_program(&p).unwrap());
}

#[test]
fn a_given_outline_is_tiled_exactly() {
    let mut p = flat();
    (p.width, p.depth) = (Some(9.0), Some(7.0));
    let l = layout_program(&p).unwrap();
    assert_eq!((l.width, l.depth), (9.0, 7.0));
    let sum: f64 = l.rooms.iter().map(|r| r.rect.area()).sum();
    assert!((sum - 63.0).abs() < 1e-6);
}

#[test]
fn a_program_reads_from_json() {
    let p = program_from_json(
        r#"{"rooms":[{"name":"Living","area":24},{"name":"Kitchen","area":12}],
            "adjacent":[["Living","Kitchen"]],"entry":"Living"}"#,
    )
    .unwrap();
    assert_eq!(p.rooms.len(), 2);
    assert_sound(&p, &layout_program(&p).unwrap());
    assert!(program_from_json(r#"{"rooms":[],"extra":1}"#).is_err());
}

#[test]
fn bad_programs_are_refused_with_a_reason() {
    let ok = flat();
    let cases: Vec<(RoomProgram, &str)> = vec![
        (prog(&[], &[], None), "no rooms"),
        (prog(&[("A", 10.0), ("A", 5.0)], &[], None), "twice"),
        (prog(&[("A", 0.0)], &[], None), "area"),
        (prog(&[("A", f64::NAN)], &[], None), "area"),
        (prog(&[(" ", 5.0)], &[], None), "no name"),
        (prog(&[("A", 5.0)], &[("A", "B")], None), "unknown"),
        (prog(&[("A", 5.0)], &[("A", "A")], None), "itself"),
        (prog(&[("A", 5.0)], &[], Some("Z")), "unknown"),
        (RoomProgram { width: Some(5.0), ..ok.clone() }, "both"),
        (RoomProgram { width: Some(-5.0), depth: Some(4.0), ..ok }, "both"),
    ];
    for (p, why) in cases {
        let e = layout_program(&p).unwrap_err().to_string();
        assert!(e.contains(why), "{e:?} should name {why:?}");
    }
}

#[test]
fn a_single_room_fills_the_footprint() {
    let p = prog(&[("Studio", 30.0)], &[], Some("Studio"));
    let l = layout_program(&p).unwrap();
    assert_sound(&p, &l);
    assert_eq!(wall_axes(&l).len(), 4);
}

#[test]
fn walls_follow_the_room_boundaries_without_duplicates() {
    let l = layout_program(&house()).unwrap();
    let axes = wall_axes(&l);
    for (i, a) in axes.iter().enumerate() {
        for b in &axes[i + 1..] {
            let same_line = (a.0 .1 == a.1 .1) == (b.0 .1 == b.1 .1)
                && if a.0 .1 == a.1 .1 { near(a.0 .1, b.0 .1) } else { near(a.0 .0, b.0 .0) };
            let (alo, ahi, blo, bhi) = if a.0 .1 == a.1 .1 {
                (a.0 .0, a.1 .0, b.0 .0, b.1 .0)
            } else {
                (a.0 .1, a.1 .1, b.0 .1, b.1 .1)
            };
            assert!(!(same_line && alo < bhi - EPS && blo < ahi - EPS), "overlapping walls {a:?} {b:?}");
        }
    }
    // Every room edge lies on some wall.
    let on = |p: (f64, f64), q: (f64, f64)| {
        axes.iter().any(|&(a, b)| {
            if near(p.1, q.1) {
                near(a.1, p.1) && near(b.1, p.1) && a.0 <= p.0 + EPS && q.0 <= b.0 + EPS
            } else {
                near(a.0, p.0) && near(b.0, p.0) && a.1 <= p.1 + EPS && q.1 <= b.1 + EPS
            }
        })
    };
    for r in l.rooms.iter().map(|r| r.rect) {
        assert!(on((r.x0, r.y0), (r.x1, r.y0)) && on((r.x0, r.y1), (r.x1, r.y1)));
        assert!(on((r.x0, r.y0), (r.x0, r.y1)) && on((r.x1, r.y0), (r.x1, r.y1)));
    }
}

#[test]
fn the_model_gets_walls_doors_and_enclosed_rooms_in_one_undo() {
    let p = flat();
    let l = layout_program(&p).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.1 }])
        .unwrap();
    let b = m.build_room_layout(lv, t, 3.0, &l).unwrap();
    let axes = wall_axes(&l);
    assert_eq!(b.walls.len(), axes.len());
    assert_eq!(b.doors.len(), l.doors.len());
    assert_eq!(b.doors.len(), p.adjacent.len() + 1);
    assert_eq!(b.rooms.len(), p.rooms.len());
    for (d, id) in l.doors.iter().zip(&b.doors) {
        let (w, _) = door_host(&axes, d).unwrap();
        let (host, kind): (i64, String) = m
            .db
            .query_row("SELECT wall, kind FROM opening WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((host, kind.as_str()), (b.walls[w], "door"));
    }
    for (r, id) in l.rooms.iter().zip(&b.rooms) {
        let q = m.room_quantities(*id).unwrap().unwrap_or_else(|| panic!("{} not enclosed", r.name));
        assert!((q.area / r.target - 1.0).abs() <= 0.10, "{}: {} vs {}", r.name, q.area, r.target);
    }
    m.undo().unwrap();
    let n: i64 = m.db.query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "one undo removes the whole layout");
}

#[test]
fn a_door_without_a_wall_is_refused_before_anything_is_written() {
    let mut l = layout_program(&flat()).unwrap();
    l.doors[0].at.0 += 100.0;
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.1 }])
        .unwrap();
    assert!(m.build_room_layout(lv, t, 3.0, &l).is_err());
    let n: i64 = m.db.query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn an_outline_far_from_the_room_total_is_reported() {
    let mut p = flat(); // 64 m²
    (p.width, p.depth) = (Some(10.0), Some(8.0)); // 80 m²: +25 %
    let l = layout_program(&p).unwrap();
    assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
    assert!(l.warnings[0].contains("+25%") && l.warnings[0].contains("64.0"), "{}", l.warnings[0]);
    (p.width, p.depth) = (Some(8.0), Some(8.4)); // 67.2 m²: +5 %
    assert!(layout_program(&p).unwrap().warnings.is_empty());
    assert!(layout_program(&flat()).unwrap().warnings.is_empty());
}

#[test]
fn outlines_carry_each_door_once_on_the_right_edge() {
    let l = layout_program(&house()).unwrap();
    let rooms = outline_rooms(&l);
    assert_eq!(rooms.iter().map(|r| r.doors.len()).sum::<usize>(), l.doors.len());
    for r in &rooms {
        let p = &r.polygon;
        let area: f64 = (0..4).map(|i| p[i].0 * p[(i + 1) % 4].1 - p[(i + 1) % 4].0 * p[i].1).sum::<f64>() / 2.0;
        assert!(area > 0.0, "{} is not counter-clockwise", r.name);
        for &(e, off) in &r.doors {
            let (a, b) = (p[e], p[(e + 1) % 4]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let t = off / len;
            let at = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            assert!(off - DOOR_WIDTH / 2.0 >= -EPS && off + DOOR_WIDTH / 2.0 <= len + EPS, "{}: {off} of {len}", r.name);
            assert!(l.doors.iter().any(|d| near(d.at.0, at.0) && near(d.at.1, at.1)), "{}: no door at {at:?}", r.name);
        }
    }
}
