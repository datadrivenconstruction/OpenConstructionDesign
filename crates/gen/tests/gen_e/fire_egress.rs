// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Fire safety and egress: a long office floor takes more stairs, a crowded hall takes exit
//! width, a plate over the compartment limit takes fire walls, corridor ends stay within the
//! dead-end limit, and stair enclosures are rated.

use ddc_gen::project::{build_project, check_project, fire, nav, parse_spec, GProject, PRole, PStorey, ProjectSpec, RoomKind};
use ddc_gen::{FireSep, WallRole};
use serde_json::{json, Value as J};

fn built(v: J) -> (ProjectSpec, GProject) {
    let s = parse_spec(&v).unwrap_or_else(|e| panic!("{e}"));
    let p = build_project(&s).unwrap_or_else(|e| panic!("{e}"));
    let g = check_project(&s, &p);
    assert!(g.passed(), "{:?}", g.failures);
    (s, p)
}

fn long_office(extra: J) -> J {
    let mut v = json!({
        "typology": "office",
        "floors": 3,
        "rooms": [{"kind": "office", "area": 30, "count": 26}, {"kind": "wc", "area": 4, "count": 2}],
        "ground_rooms": [{"kind": "lobby", "area": 40}, {"kind": "office", "area": 30, "count": 24}]
    });
    if let J::Object(m) = extra {
        for (k, x) in m {
            v[k] = x;
        }
    }
    v
}

fn rules_broken(s: &ProjectSpec, p: &GProject) -> Vec<&'static str> {
    nav::check(s, p).iter().map(|f| f.rule).collect()
}

/// Stair rooms of a storey.
fn shafts(p: &GProject, k: usize) -> usize {
    p.storeys[k].rooms.iter().filter(|r| r.kind == RoomKind::Stair).count()
}

#[test]
fn every_wing_has_a_stair_and_every_stair_shaft_its_flights() {
    let block: J = serde_json::from_str(include_str!("../data/apartment_block.json")).unwrap();
    for (name, brief) in [
        ("office_l", json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}})),
        ("office_court", json!({"typology": "office", "floors": 3, "design": {"massing": "courtyard"}})),
        ("apartment_block", block),
    ] {
        let (s, p) = built(brief);
        let wings = p.copies as usize;
        assert!(wings >= 2, "{name}: {wings} wing(s)");
        // the top storey's stair ends there
        for k in 0..p.storeys.len() - 1 {
            let st = &p.storeys[k].layout.stairs;
            assert_eq!(shafts(&p, k), st.len(), "{name}, storey {k}: a stair room without flights");
            assert!(st.len() >= wings && st.len() % wings == 0, "{name}, storey {k}: {} stair(s) in {wings} wings", st.len());
        }
        assert_eq!(fire::exits_missing(&s, &p), Vec::<String>::new(), "{name}");
        // the wings share their stairs: two each serve these floors
        assert!(p.storeys[0].layout.stairs.len() <= 2 * wings, "{name}: {} stairs", p.storeys[0].layout.stairs.len());
    }
}

/// Our own assumption, not a value of any standard: stairs whose centres are closer than this
/// can be lost to one fire or one blocked landing, so they count as one way out.
const ONE_WAY_OUT_WITHIN: f64 = 10.0;

fn middle(poly: &[(f64, f64)]) -> (f64, f64) {
    let n = poly.len() as f64;
    (poly.iter().map(|q| q.0).sum::<f64>() / n, poly.iter().map(|q| q.1).sum::<f64>() / n)
}

/// The stair rooms of a storey, those standing together as one group.
fn stair_groups(st: &PStorey) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = vec![];
    for i in (0..st.rooms.len()).filter(|&i| st.rooms[i].kind == RoomKind::Stair) {
        let c = middle(&st.layout.rooms[i].polygon);
        let near = |g: &Vec<usize>| {
            g.iter().any(|&j| {
                let o = middle(&st.layout.rooms[j].polygon);
                (c.0 - o.0).hypot(c.1 - o.1) < ONE_WAY_OUT_WITHIN
            })
        };
        match groups.iter().position(near) {
            Some(g) => groups[g].push(i),
            None => groups.push(vec![i]),
        }
    }
    groups
}

/// Rooms of the storey (stairs and lifts apart) without a way out.
fn shut_in(st: &PStorey, k: usize) -> Vec<String> {
    nav::exit_distances(st, k)
        .iter()
        .zip(&st.rooms)
        .filter(|(d, m)| d.is_none() && !matches!(m.kind, RoomKind::Stair | RoomKind::Lift))
        .map(|(_, m)| m.number.clone())
        .collect()
}

#[test]
fn every_wing_keeps_a_way_out_when_stairs_standing_together_are_lost() {
    let data = |s: &str| -> J { serde_json::from_str(s).unwrap() };
    let form = |t: &str, floors: u32, massing: &str| json!({"typology": t, "floors": floors, "design": {"massing": massing}});
    let cases = [
        ("office_l", json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}})),
        ("office_u", form("office", 4, "u")),
        ("office_court", form("office", 3, "courtyard")),
        ("data_school", data(include_str!("../data/school.json"))),
        ("school_l", form("school", 3, "l")),
        ("school_u", form("school", 3, "u")),
        ("data_block", data(include_str!("../data/apartment_block.json"))),
        ("data_hotel", data(include_str!("../data/hotel.json"))),
        ("hotel_l", form("hotel", 5, "l")),
    ];
    for (name, brief) in cases {
        let (s, p) = built(brief);
        assert!(p.copies >= 2, "{name}: {} wing(s)", p.copies);
        let dead = fire::measure(&s, &p)[0].dead_end;
        assert!(dead <= s.rules.get("egress.dead_end") + 1e-6, "{name}: dead end of {dead:.1} m on the ground");
        let limit = s.rules.get("egress.max_travel");
        for (k, f) in fire::measure(&s, &p).iter().enumerate() {
            assert!(f.dead_end <= s.rules.get("egress.dead_end") + 1e-6, "{name}, storey {k}: dead end of {:.1} m", f.dead_end);
        }
        for (k, st) in p.storeys.iter().enumerate() {
            assert_eq!(shut_in(st, k), Vec::<String>::new(), "{name}, storey {k}: no way out");
            let far = nav::exit_distances(st, k).iter().flatten().fold(0.0_f64, |a, &b| a.max(b));
            assert!(far <= limit, "{name}, storey {k}: {far:.1} m");
            if k == 0 {
                continue;
            }
            let groups = stair_groups(st);
            assert!(groups.len() >= 2, "{name}, storey {k}: {} way(s) out", groups.len());
            for g in groups {
                let mut lost = st.clone();
                for &i in &g {
                    lost.rooms[i].kind = RoomKind::Technical;
                }
                let way = nav::exit_distances(&lost, k);
                let cut: Vec<&str> = way
                    .iter()
                    .enumerate()
                    .filter(|(r, d)| d.is_none() && !matches!(st.rooms[*r].kind, RoomKind::Stair | RoomKind::Lift))
                    .map(|(r, _)| st.rooms[r].number.as_str())
                    .collect();
                assert!(cut.is_empty(), "{name}, storey {k}: without the stairs of {g:?}, shut in: {cut:?}");
                let far = way.iter().flatten().fold(0.0_f64, |a, &b| a.max(b));
                assert!(far <= limit, "{name}, storey {k}: {far:.1} m without {g:?}");
            }
        }
    }
    // a single bar had the same rooms shut behind the lift
    let (_, p) = built(json!({"typology": "office", "floors": 9, "lift": true}));
    for (k, st) in p.storeys.iter().enumerate() {
        assert_eq!(shut_in(st, k), Vec::<String>::new(), "office_9, storey {k}: no way out");
    }
}

#[test]
fn a_stepped_office_names_the_floors_short_of_a_stair() {
    let (s, p) = built(serde_json::from_str(include_str!("../data/office.json")).unwrap());
    let m = fire::measure(&s, &p);
    let short: Vec<usize> = (0..m.len()).filter(|&k| m[k].exits < m[k].need).collect();
    assert!(!short.is_empty(), "{m:?}");
    let said = fire::exits_missing(&s, &p).join("; ");
    let warned = check_project(&s, &p).warnings.join("; ");
    for k in short {
        assert!(said.contains(&(k + 1).to_string()) && said.contains(&format!("{} people", m[k].people)), "floor {}: {said}", k + 1);
    }
    assert!(said.contains("1 missing") && warned.contains("1 missing"), "{said} | {warned}");
    let report = ddc_gen::project::brief::check(&s, &p).report;
    assert!(report["service_gaps"].to_string().contains("exits: floor(s)"), "{report}");
}

/// A stair room whose flights are gone is no exit.
#[test]
fn a_stair_room_without_flights_is_no_exit() {
    let (s, mut p) = built(long_office(json!({})));
    let had = fire::measure(&s, &p)[1].exits;
    p.storeys[0].layout.stairs.pop();
    assert_eq!(fire::measure(&s, &p)[1].exits, had - 1);
}

/// A stair that breaks off on the way down is no exit for any storey above the break, and
/// stays one for the storeys below it.
#[test]
fn a_stair_broken_off_on_the_way_is_no_exit_above_the_break() {
    let (s, mut p) = built(long_office(json!({"floors": 5})));
    let had: Vec<usize> = fire::measure(&s, &p).iter().map(|f| f.exits).collect();
    p.storeys[1].layout.stairs.pop();
    let now: Vec<usize> = fire::measure(&s, &p).iter().map(|f| f.exits).collect();
    assert_eq!(now[..2], had[..2]);
    for k in 2..5 {
        assert_eq!(now[k], had[k] - 1, "storey {k}: {now:?} after {had:?}");
    }
}

/// The same below ground: the stair of the upper basement gone, the lower one loses it too.
#[test]
fn a_basement_stair_counts_only_when_it_goes_on_to_the_ground() {
    let (s, mut p) = built(json!({"typology": "office", "floors": 3, "basements": 2}));
    let had: Vec<usize> = fire::measure_basements(&s, &p).iter().map(|f| f.exits).collect();
    assert!(had.len() == 2 && had.iter().all(|n| *n >= 1), "{had:?}");
    p.basements[0].layout.stairs.pop();
    let now: Vec<usize> = fire::measure_basements(&s, &p).iter().map(|f| f.exits).collect();
    assert_eq!(now, vec![had[0] - 1, had[1] - 1]);
}

#[test]
fn a_long_office_floor_gets_a_second_stair() {
    let (s, p) = built(long_office(json!({})));
    let m = fire::measure(&s, &p);
    assert!(m[1].need >= 2, "{} occupants need {} exit(s)", m[1].people, m[1].need);
    let stairs = p.storeys[0].layout.stairs.len();
    assert!(stairs >= 2, "{stairs} stair(s)");
    for (k, f) in m.iter().enumerate() {
        assert!(f.exits >= f.need, "floor {k}: {} exits for {} occupants", f.exits, f.people);
        let w = f64::from(f.people) * s.rules.get("egress.door_per_person");
        assert!(f.exit_width >= w - 1e-9, "floor {k}: exits {:.2} m for {w:.2} m", f.exit_width);
    }
    let broken = rules_broken(&s, &p);
    for r in ["egress.single_exit_people", "egress.stair_per_person", "egress.max_travel", "egress.exit_separation"] {
        assert!(!broken.contains(&r), "{r}: {:?}", nav::check(&s, &p));
    }
    // one stair is enough for a floor of few people
    let (s, small) = built(json!({
        "typology": "office",
        "floors": 3,
        "rooms": [{"kind": "office", "area": 20, "count": 6}, {"kind": "wc", "area": 4, "count": 2}],
        "ground_rooms": [{"kind": "lobby", "area": 30}, {"kind": "office", "area": 20, "count": 4}]
    }));
    assert!(fire::measure(&s, &small).iter().all(|f| f.need == 1), "{:?}", fire::measure(&s, &small));
    assert_eq!(small.storeys[0].layout.stairs.len(), 1);
}

#[test]
fn a_default_office_gets_the_stairs_its_occupants_need() {
    for floors in 2..=6 {
        let (s, p) = built(json!({"typology": "office", "floors": floors}));
        for (k, f) in fire::measure(&s, &p).iter().enumerate() {
            assert!(f.exits >= f.need, "{floors} storeys, floor {k}: {} exits for {} occupants", f.exits, f.people);
        }
        let broken = rules_broken(&s, &p);
        assert!(!broken.contains(&"egress.single_exit_people"), "{floors} storeys: {:?}", nav::check(&s, &p));
    }
}

#[test]
fn rooms_count_their_people_by_use() {
    let s = parse_spec(&json!({"typology": "office", "floors": 1})).unwrap();
    let n = |kind, a| fire::room_people(&s, kind, PRole::Public, a);
    assert_eq!(n(RoomKind::Office, 300.0), 30);
    assert_eq!(n(RoomKind::Staff, 20.0), n(RoomKind::Meeting, 20.0));
    assert_eq!(n(RoomKind::Parking, 300.0), 20);
}

#[test]
fn dead_ends_stay_within_the_limit() {
    let (s, p) = built(long_office(json!({})));
    let limit = s.rules.get("egress.dead_end");
    for (k, f) in fire::measure(&s, &p).iter().enumerate() {
        assert!(f.dead_end <= limit + 1e-6, "floor {k}: dead end {:.1} m > {limit} m", f.dead_end);
    }
    assert!(!rules_broken(&s, &p).contains(&"egress.dead_end"));
    // a stricter country limit is met too: the generator adds the stairs and doors it needs
    let cite = "xx egress.dead_end_max: Test code, art. 1";
    let (s, p) = built(long_office(json!({"norms": {"egress.dead_end": {"value": 6.0, "cite": cite}}})));
    for (k, f) in fire::measure(&s, &p).iter().enumerate() {
        assert!(f.dead_end <= 6.0 + 1e-6, "floor {k}: dead end {:.1} m", f.dead_end);
    }
}

#[test]
fn a_400_person_hall_gets_enough_exit_width() {
    let (s, p) = built(json!({
        "typology": "office",
        "floors": 1,
        "footprint": {"width": 30, "depth": 30},
        "rooms": [{"kind": "dining", "area": 560}, {"kind": "office", "area": 20, "count": 2}, {"kind": "lobby", "area": 30}]
    }));
    let st = &p.storeys[0];
    let people = fire::people_of(&s, st);
    let hall = (0..st.rooms.len()).find(|&r| st.rooms[r].kind == RoomKind::Dining).expect("a dining hall");
    assert!(people[hall] >= 400, "{} occupants", people[hall]);
    let f = &fire::measure(&s, &p)[0];
    assert!(f.crowded.is_empty(), "{:?}", f.crowded);
    let pp = s.rules.get("egress.door_per_person");
    assert!(f.exits >= 2 && f.exit_width >= f64::from(f.people) * pp - 1e-9, "{f:?}");
    assert!(!rules_broken(&s, &p).contains(&"egress.door_per_person"), "{:?}", nav::check(&s, &p));
    // the hall has two doors or more, the added ones at least the least exit width
    let l = &st.layout;
    let on_hall = |o: &&ddc_gen::GOpening| {
        let w = &l.walls[o.wall];
        let len = ((w.b.0 - w.a.0).powi(2) + (w.b.1 - w.a.1).powi(2)).sqrt();
        let t = (o.along + o.width / 2.0) / len;
        let c = (w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t);
        let poly = &l.rooms[hall].polygon;
        (0..poly.len()).any(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let u = (((c.0 - a.0) * dx + (c.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (c.0 - a.0 - u * dx).hypot(c.1 - a.1 - u * dy) < 1e-6
        })
    };
    let doors: Vec<_> = l.openings.iter().filter(|o| o.door).filter(on_hall).collect();
    assert!(doors.len() >= 2, "{} door(s) of the hall", doors.len());
    let min = s.rules.get("egress.exit_door_min");
    assert!(doors.iter().all(|o| o.width >= min - 1e-9), "{doors:?}");
}

#[test]
fn a_compartment_over_the_limit_gets_a_fire_wall() {
    let cite = "xx fire.compartment_area_max: Test code, art. 2";
    let (s, p) = built(long_office(json!({"norms": {"fire.compartment_area": {"value": 500, "cite": cite}}})));
    let rating = s.rules.get("fire.wall_rating").round() as u32;
    for st in &p.storeys {
        let l = &st.layout;
        let walls: Vec<_> = l.walls.iter().filter(|w| w.fire.is_some_and(|f| f.sep == FireSep::Compartment)).collect();
        assert!(!walls.is_empty(), "{}: no fire wall", st.name);
        assert!(walls.iter().all(|w| w.role != WallRole::Exterior && w.fire.unwrap().minutes >= rating));
        let comp = fire::compartments_of(l);
        let mut ids = comp.clone();
        ids.sort_unstable();
        ids.dedup();
        assert!(ids.len() >= 2, "{}: one compartment", st.name);
    }
    let found = nav::check(&s, &p);
    assert!(found.iter().all(|f| f.rule != "fire.compartment_area"), "{found:?}");
    // without the limit the bar keeps one compartment
    let (_, plain) = built(long_office(json!({})));
    assert!(plain.storeys.iter().flat_map(|s| &s.layout.walls).all(|w| w.fire.is_none_or(|f| f.sep != FireSep::Compartment)));
}

#[test]
fn stair_enclosures_are_rated_and_findings_cite_the_norm() {
    let cite = "xx fire.stair_enclosure_rating: Test code, art. 4";
    let (s, p) = built(json!({"typology": "office", "floors": 3,
        "norms": {"fire.stair_rating": {"value": 90, "cite": cite}}}));
    for st in &p.storeys {
        let n = st.layout.walls.iter().filter(|w| w.fire.is_some_and(|f| f.sep == FireSep::Stair && f.minutes == 90)).count();
        assert!(n >= 2, "{}: {n} rated stair wall(s)", st.name);
    }
    assert_eq!(s.rules.cite("fire.stair_rating"), Some(cite));
    // a storey short of exits names the rule and its clause
    let cite = "xx egress.single_exit_occupants_max: Test code, art. 5";
    let (s, p) = built(long_office(json!({"norms": {"egress.single_exit_people": {"value": 1, "cite": cite}},
        "rules": {"egress.stairs_max": 1}})));
    let f = nav::check(&s, &p).into_iter().find(|f| f.rule == "egress.single_exit_people").expect("a finding");
    assert_eq!(f.cite.as_deref(), Some(cite));
    assert!(f.line().contains(cite));
}

#[test]
fn smokeproof_stairs_get_a_two_door_lobby_above_and_below_grade() {
    let (s, p) = built(json!({"typology": "office", "floors": 4, "basements": 1,
        "rules": {"egress.protected_stairs": "smokeproof"}}));
    let lobbies = fire::smoke_lobbies(&p);
    let levels: Vec<&ddc_gen::project::PStorey> = p.storeys.iter().chain(&p.basements).collect();
    assert!(!p.basements.is_empty());
    for (k, st) in levels.iter().enumerate() {
        let stairs = st.rooms.iter().filter(|r| r.kind == RoomKind::Stair).count();
        let mine: Vec<usize> = lobbies.iter().filter(|l| l.0 == k).map(|l| l.1).collect();
        assert_eq!(mine.len(), stairs, "{}: a lobby per stair room", st.name);
        for &r in &mine {
            let poly = &st.layout.rooms[r].polygon;
            let on = |q: (f64, f64)| {
                (0..poly.len()).any(|i| {
                    let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                    let l2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
                    let t = (((q.0 - a.0) * (b.0 - a.0) + (q.1 - a.1) * (b.1 - a.1)) / l2).clamp(0.0, 1.0);
                    (q.0 - a.0 - t * (b.0 - a.0)).hypot(q.1 - a.1 - t * (b.1 - a.1)) < 1e-4
                })
            };
            let doors = st
                .layout
                .openings
                .iter()
                .filter(|o| o.door)
                .filter(|o| {
                    let w = &st.layout.walls[o.wall];
                    let t = (o.along + o.width / 2.0) / w.length();
                    on((w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t))
                })
                .count();
            assert!(doors >= 2, "{}: lobby {r} has {doors} door(s)", st.name);
            let a: f64 = poly.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>()
                + poly[poly.len() - 1].0 * poly[0].1
                - poly[0].0 * poly[poly.len() - 1].1;
            assert!(a.abs() / 2.0 >= s.rules.get("egress.smoke_lobby_area") - 1e-6, "{}: lobby area", st.name);
        }
        let rated = st.layout.walls.iter().filter(|w| w.fire.is_some_and(|f| f.sep == FireSep::Stair)).count();
        assert!(rated >= 3, "{}: {rated} rated stair wall(s)", st.name);
    }
    assert!(rules_broken(&s, &p).iter().all(|r| *r != "egress.protected_stairs"), "{:?}", nav::check(&s, &p));
    // the enclosed level cuts no lobby, none leaves the stairs open
    let (_, q) = built(json!({"typology": "office", "floors": 4, "basements": 1}));
    assert!(fire::smoke_lobbies(&q).is_empty());
    let (_, n) = built(json!({"typology": "office", "floors": 4, "rules": {"egress.protected_stairs": "none"}}));
    assert!(n.storeys.iter().flat_map(|s| &s.layout.walls).all(|w| w.fire.is_none_or(|f| f.sep != FireSep::Stair)));
}

#[test]
fn basements_are_measured_and_checked_for_compartments_like_the_storeys() {
    let (s, p) = built(json!({"typology": "office", "floors": 3, "basements": 2}));
    let m = fire::measure_basements(&s, &p);
    assert_eq!(m.len(), 2);
    for (b, f) in m.iter().enumerate() {
        // the way out of a basement is a stair door
        assert!(f.exits >= 1 && f.exits >= f.need, "basement {b}: {} exit(s) for {} occupants", f.exits, f.people);
        let l = &p.basements[b].layout;
        assert_eq!(fire::compartments_of(l).len(), l.rooms.len());
    }
    // the storeys are cut into compartments within the limit, a basement left in one piece is
    // found, and its level index follows the storeys
    let cite = "xx fire.compartment_area_max: Test code, art. 2";
    let (s, mut p) = built(long_office(json!({"basements": 1, "norms": {"fire.compartment_area": {"value": 500, "cite": cite}}})));
    for w in &mut p.basements[0].layout.walls {
        if w.fire.is_some_and(|f| f.sep == FireSep::Compartment) {
            w.fire = None;
        }
    }
    let found = nav::check(&s, &p);
    let f = found.iter().find(|f| f.rule == "fire.compartment_area").unwrap_or_else(|| panic!("{found:?}"));
    assert_eq!(f.storey, Some(p.storeys.len()), "{found:?}");
}
