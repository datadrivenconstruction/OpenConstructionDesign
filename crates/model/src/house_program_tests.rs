// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn use_of(n: &str) -> Option<String> {
    [("Bedroom", "bedroom"), ("Living", "living"), ("Bath", "bath")].iter().find(|(p, _)| n.starts_with(p)).map(|(_, u)| u.to_string())
}

fn storey(rooms: &[(&str, f64)], adj: &[(&str, &str)]) -> StoreyProgram {
    StoreyProgram {
        name: None,
        rooms: rooms.iter().map(|&(n, a)| HouseRoom { name: n.into(), area: a, kind: use_of(n) }).collect(),
        adjacent: adj.iter().map(|&(a, b)| (a.into(), b.into())).collect(),
    }
}

/// "3-storey family house 160 m², 4 bedrooms, open kitchen".
fn family(variant: u32) -> HouseProgram {
    HouseProgram {
        storeys: vec![
            storey(&[("Living-kitchen", 32.0), ("WC", 3.0), ("Study", 10.0)], &[("Living-kitchen", "Study")]),
            storey(&[("Bedroom 1", 16.0), ("Bath 1", 6.0), ("Bedroom 2", 13.0)], &[("Bedroom 1", "Bath 1")]),
            storey(&[("Bedroom 3", 13.0), ("Bedroom 4", 12.0), ("Bath 2", 5.0)], &[]),
        ],
        variant: Some(variant),
        ..Default::default()
    }
}

fn reached(l: &Layout) -> Vec<bool> {
    let mut seen = vec![false; l.rooms.len()];
    seen[0] = true;
    for _ in 0..l.rooms.len() {
        for d in &l.doors {
            if let Some(b) = d.rooms.1 {
                if seen[d.rooms.0] || seen[b] {
                    seen[d.rooms.0] = true;
                    seen[b] = true;
                }
            }
        }
    }
    seen
}

fn inside(r: &Rect, p: (f64, f64)) -> bool {
    p.0 > r.x0 + 0.1 && p.0 < r.x1 - 0.1 && p.1 > r.y0 + 0.1 && p.1 < r.y1 - 0.1
}

#[test]
fn every_variant_stacks_its_hall_and_stair_and_reaches_every_room() {
    for v in 0..VARIANTS {
        let h = plan_house(&family(v)).unwrap();
        assert!(h.warnings.iter().all(|w| !w.contains("no door")), "v{v}: {:?}", h.warnings);
        let hall = h.storeys[0].layout.rooms[0].rect;
        for s in &h.storeys {
            let l = &s.layout;
            assert_eq!(l.rooms[0].name, HALL_NAME);
            assert_eq!(l.rooms[0].rect, hall, "v{v}: the hall moves between storeys");
            assert!(reached(l).iter().all(|&x| x), "v{v} {}: a room without a door", s.name);
            let sum: f64 = l.rooms.iter().map(|r| r.rect.area()).sum();
            assert!((sum - h.width * h.depth).abs() < 1e-6, "v{v}: rooms do not tile the footprint");
        }
        assert!(inside(&hall, h.stair.0) && inside(&hall, h.stair.1), "v{v}: stair {:?} not in hall {hall:?}", h.stair);
        let climb = (h.stair.1 .0 - h.stair.0 .0, h.stair.1 .1 - h.stair.0 .1);
        let room_ahead = if climb.0.abs() > 0.5 { hall.w() } else { hall.h() };
        assert!(room_ahead >= 2.0 * LANDING + flight_run(h.storey_height) - 1e-6, "v{v}: the flight does not fit the hall");
        let entries = h.storeys[0].layout.doors.iter().filter(|d| d.rooms == (0, None)).count();
        assert_eq!(entries, 1, "v{v}: one entrance, into the hall");
        assert!(h.storeys[1..].iter().all(|s| s.layout.doors.iter().all(|d| d.rooms.1.is_some())));
    }
}

#[test]
fn the_same_program_gives_the_same_house_and_variants_differ() {
    assert_eq!(plan_house(&family(3)).unwrap(), plan_house(&family(3)).unwrap());
    let rects = |v| -> Vec<Rect> { plan_house(&family(v)).unwrap().storeys[0].layout.rooms.iter().map(|r| r.rect).collect() };
    for a in 0..VARIANTS {
        for b in a + 1..VARIANTS {
            assert_ne!(rects(a), rects(b), "variants {a} and {b} are the same plan");
        }
    }
}

#[test]
fn rooms_on_the_outline_get_windows_and_the_hall_none() {
    let h = plan_house(&family(0)).unwrap();
    for s in &h.storeys {
        assert!(s.windows[0].is_empty());
        for (i, r) in s.layout.rooms.iter().enumerate().skip(1) {
            let outer = r.rect.x0.abs() < 1e-6
                || r.rect.y0.abs() < 1e-6
                || (r.rect.x1 - h.width).abs() < 1e-6
                || (r.rect.y1 - h.depth).abs() < 1e-6;
            if outer {
                assert!(!s.windows[i].is_empty(), "{} has an outer wall and no window", r.name);
            }
            for &(_, _, w) in &s.windows[i] {
                assert!(w <= if r.rect.area() < 6.0 { 0.6 } else { 1.5 });
            }
        }
    }
}

#[test]
fn a_given_outline_is_kept_and_a_too_shallow_one_refused() {
    let mut p = family(0);
    (p.width, p.depth) = (Some(12.0), Some(8.0));
    let h = plan_house(&p).unwrap();
    assert_eq!((h.width, h.depth), (12.0, 8.0));
    p.variant = Some(2);
    let h = plan_house(&p).unwrap();
    assert_eq!((h.width, h.depth), (12.0, 8.0), "a turned variant keeps the given outline");
    p.depth = Some(5.0);
    let e = plan_house(&p).unwrap_err().to_string();
    assert!(e.contains("stair climbs along"), "{e}");
    p.depth = None;
    assert!(plan_house(&p).is_err());
}

#[test]
fn a_bad_program_says_what_is_wrong() {
    let cases: Vec<(HouseProgram, &str)> = vec![
        (HouseProgram::default(), "storeys"),
        (HouseProgram { storeys: vec![storey(&[], &[])], ..Default::default() }, "no rooms"),
        (HouseProgram { storeys: vec![storey(&[("Hall", 9.0)], &[])], ..Default::default() }, "leave"),
        (HouseProgram { roof: Some("dome".into()), ..family(0) }, "gable, hip or flat"),
        (HouseProgram { variant: Some(VARIANTS), ..family(0) }, "variant"),
        (HouseProgram { storey_height: Some(9.0), ..family(0) }, "storey_height"),
        (HouseProgram { storeys: vec![storey(&[("A", 9.0)], &[("A", "B")])], ..Default::default() }, "unknown room"),
    ];
    for (p, want) in cases {
        let e = plan_house(&p).unwrap_err().to_string();
        assert!(e.contains(want), "{want:?} not in {e}");
    }
}

#[test]
fn a_one_room_storey_falls_back_to_a_side_hall() {
    let p = HouseProgram {
        storeys: vec![storey(&[("Living", 30.0), ("Kitchen", 10.0)], &[]), storey(&[("Loft", 25.0)], &[])],
        variant: Some(1),
        ..Default::default()
    };
    let h = plan_house(&p).unwrap();
    assert!(h.storeys[0].layout.rooms[0].rect.x0.abs() < 1e-6);
    assert!(reached(&h.storeys[1].layout).iter().all(|&x| x));
}

#[test]
fn scene_args_reuse_a_level_at_the_same_height_and_name_the_rest_freely() {
    let h = plan_house(&family(0)).unwrap();
    let existing = vec![("Level 0".to_string(), 0.0), ("Floor 1".to_string(), 7.5)];
    let a = scene_args(&h, &existing, 0.0);
    let lv = a["levels"].as_array().unwrap();
    assert_eq!(lv.len(), 3);
    assert_eq!(lv[0]["name"], "Level 0");
    assert!(lv[0].get("elevation").is_none());
    assert_eq!(lv[1]["name"], "Floor 1 (2)");
    assert_eq!(lv[1]["elevation"], 3.0);
    assert_eq!(lv[2]["name"], "Floor 2");
    assert!(lv[0]["stair"].is_array() && lv[1]["stair"].is_array() && lv[2].get("stair").is_none());
    assert_eq!(a["slabs"].as_array().unwrap().len(), 3);
    assert_eq!(a["roofs"][0]["level"], "Floor 2");
    assert_eq!(a["roofs"][0]["kind"], "gable");
    let rooms = a["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), h.storeys.iter().map(|s| s.layout.rooms.len()).sum::<usize>());
    assert!(rooms.len() >= 3 + 9);
    assert!(rooms.iter().all(|r| r["polygon"].as_array().unwrap().len() == 4));
    let moved = scene_args(&h, &[], 20.0);
    assert_eq!(moved["slabs"][0]["polygon"][0][0], 20.0);
    assert_eq!(moved["levels"][0]["stair"][0].as_f64().unwrap(), lv[0]["stair"][0].as_f64().unwrap() + 20.0);
}

#[test]
fn the_summary_names_the_variant_and_its_size() {
    let h = plan_house(&family(4)).unwrap();
    let s = summary(&h);
    assert!(s.starts_with("variant 4: ") && s.contains("3 storeys"), "{s}");
}

#[test]
fn a_series_lists_each_variant_and_picks_the_lowest_score() {
    let (plans, best) = plan_series(&family(0), 4).unwrap();
    assert_eq!(plans.iter().map(|h| h.variant).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    assert!(plans.iter().all(|h| score(&plans[best]) <= score(h)));
    assert_eq!(plan_series(&family(5), 4).unwrap().1, best, "the asked variant does not bias the pick");
    for n in [0, VARIANTS + 1] {
        assert!(plan_series(&family(0), n).unwrap_err().to_string().contains("variants"));
    }
}

#[test]
fn a_room_far_off_its_area_scores_worse() {
    let h = plan_house(&family(0)).unwrap();
    let mut worse = h.clone();
    let r = &mut worse.storeys[0].layout.rooms[1];
    r.target *= 2.0;
    assert!(score(&worse) > score(&h));
}

#[test]
fn scene_rooms_carry_their_use_and_the_hall_is_a_corridor() {
    let a = scene_args(&plan_house(&family(0)).unwrap(), &[], 0.0);
    let rooms = a["rooms"].as_array().unwrap();
    for r in rooms {
        let name = r["name"].as_str().unwrap();
        let want = if name == HALL_NAME { J::from(HALL_USE) } else { use_of(name).map_or(J::Null, J::from) };
        assert_eq!(r.get("use").cloned().unwrap_or(J::Null), want, "{name}");
    }
}

#[test]
fn every_variant_keeps_rooms_wide_enough_for_their_use_and_near_their_area() {
    let mut miss = vec![];
    for v in 0..VARIANTS {
        let h = plan_house(&family(v)).unwrap();
        for s in &h.storeys {
            for (i, r) in s.layout.rooms.iter().enumerate().skip(1) {
                let side = r.rect.w().min(r.rect.h());
                let need = min_side(s.kinds.get(i - 1).and_then(|k| k.as_deref()));
                if side < need - 1e-6 {
                    miss.push(format!("v{v} {}: {} is {side:.2} m wide, needs {need}", s.name, r.name));
                }
                let off = r.rect.area() / r.target - 1.0;
                if off.abs() > 0.15 + 1e-6 {
                    miss.push(format!("v{v} {}: {} is {:.1} m² for {:.1}", s.name, r.name, r.rect.area(), r.target));
                }
            }
        }
    }
    assert!(miss.is_empty(), "{miss:#?}");
}

#[test]
fn a_smaller_upper_storey_gets_its_spare_floor_as_an_open_space() {
    let h = plan_house(&family(0)).unwrap();
    let top = &h.storeys[2];
    assert!(top.layout.rooms.iter().any(|r| r.name.starts_with(FREE_NAME)), "{:?}", top.layout.rooms.iter().map(|r| &r.name).collect::<Vec<_>>());
    assert!(h.storeys[0].layout.rooms.iter().all(|r| !r.name.starts_with(FREE_NAME)), "the largest storey sets the footprint");
}

#[test]
fn a_centre_hall_needs_room_on_both_sides() {
    let balanced = HouseProgram { storeys: vec![storey(&[("Living", 30.0), ("Kitchen", 30.0)], &[])], variant: Some(1), ..Default::default() };
    let hall = plan_house(&balanced).unwrap().storeys[0].layout.rooms[0].rect;
    assert!(hall.x0 > 3.0 - 1e-6, "balanced sides keep the hall in the middle: {hall:?}");
    let lopsided = HouseProgram { storeys: vec![storey(&[("Living", 40.0), ("WC", 3.0)], &[])], variant: Some(1), ..Default::default() };
    let hall = plan_house(&lopsided).unwrap().storeys[0].layout.rooms[0].rect;
    assert!(hall.x0.abs() < 1e-6, "a 3 m² side would be a sliver: the hall goes to the side {hall:?}");
}

#[test]
fn a_fixed_width_and_depth_still_gives_every_variant_its_own_plan() {
    for (w, d) in [(8.0, 8.5), (9.5, 8.5), (9.0, 8.5)] {
        let plans: Vec<HousePlan> = (0..VARIANTS).map(|v| plan_house(&HouseProgram { width: Some(w), depth: Some(d), ..family(v) }).unwrap()).collect();
        let key = |h: &HousePlan| {
            let s = &h.storeys[0].layout;
            format!("{:?} {:?} {:?}", s.rooms.iter().map(|r| r.rect).collect::<Vec<_>>(), h.stair, s.doors.iter().find(|x| x.rooms.1.is_none()).map(|x| x.at))
        };
        let mut miss = vec![];
        for (a, pa) in plans.iter().enumerate() {
            for (b, pb) in plans.iter().enumerate().skip(a + 1) {
                if key(pa) == key(pb) {
                    miss.push(format!("{w}x{d}: variants {a} and {b} are the same plan"));
                }
            }
            for s in &pa.storeys {
                for (i, r) in s.layout.rooms.iter().enumerate().skip(1) {
                    let side = r.rect.w().min(r.rect.h());
                    let need = min_side(s.kinds.get(i - 1).and_then(|k| k.as_deref()));
                    if side < need - 1e-6 {
                        miss.push(format!("{w}x{d} v{a} {}: {} is {side:.2} m wide, needs {need}", s.name, r.name));
                    }
                    let off = r.rect.area() / r.target - 1.0;
                    if off.abs() > 0.15 + 1e-6 {
                        miss.push(format!("{w}x{d} v{a} {}: {} is {:.1} m2 for {:.1}", s.name, r.name, r.rect.area(), r.target));
                    }
                }
            }
        }
        assert!(miss.is_empty(), "{miss:#?}");
    }
}
