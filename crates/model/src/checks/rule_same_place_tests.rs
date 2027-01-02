// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::{rules, CheckScope, Fix};
use crate::{LayerSpec, Model, OpeningSpec, WallSpec};

struct Site {
    m: Model,
    low: i64,
    high: i64,
    wtype: i64,
}

fn site() -> Site {
    let mut m = Model::open(":memory:").unwrap();
    let low = m.add_level("L1", 0.0).unwrap();
    let high = m.add_level("L2", 3.0).unwrap();
    let layer = [LayerSpec {
        material: "Brick".into(),
        thickness: 0.2,
    }];
    let wtype = m.add_wall_type("W200", &layer).unwrap();
    Site {
        m,
        low,
        high,
        wtype,
    }
}

impl Site {
    fn spec(&self, a: (f64, f64), b: (f64, f64), level: i64, height: f64) -> WallSpec {
        WallSpec {
            a,
            b,
            level,
            base_offset: 0.0,
            height,
            wall_type: self.wtype,
            offset0: None,
        }
    }

    fn wall(&mut self, a: (f64, f64), b: (f64, f64)) -> i64 {
        let s = self.spec(a, b, self.low, 3.0);
        self.m.add_wall(&s).unwrap()
    }

    fn tall(&mut self, a: (f64, f64), b: (f64, f64), level: i64, height: f64) -> i64 {
        let s = self.spec(a, b, level, height);
        self.m.add_wall(&s).unwrap()
    }

    fn opening(&mut self, wall: i64, kind: &str, along: f64, width: f64, height: f64) -> i64 {
        let spec = OpeningSpec {
            along,
            width,
            sill: 0.0,
            height,
            kind: kind.into(),
        };
        self.m.add_opening(wall, &spec).unwrap()
    }

    /// (message, element ids) of every finding about walls in one place.
    fn found(&self) -> Vec<(&'static str, Vec<i64>)> {
        self.told_by(&["duplicates"])
    }

    fn told_by(&self, ids: &[&str]) -> Vec<(&'static str, Vec<i64>)> {
        let mut out = vec![];
        for rule in rules().iter().filter(|r| ids.contains(&r.id())) {
            rule.run(&self.m, &CheckScope::All, &mut out).unwrap();
        }
        out.iter()
            .map(|f| (f.msg_key, f.elements.iter().map(|e| e.1).collect()))
            .collect()
    }

    fn count(&self) -> usize {
        self.found().len()
    }
}

/// How many findings two walls along x give, the second one `off` to the side.
fn beside(off: f64) -> usize {
    let mut s = site();
    s.wall((0.0, 0.0), (5.0, 0.0));
    s.wall((1.0, off), (4.0, off));
    s.count()
}

#[test]
fn bodies_must_overlap_sideways_not_merely_touch() {
    assert_eq!(beside(0.15), 1);
    assert_eq!(beside(-0.18), 1);
    assert_eq!(beside(0.2), 0, "leaves touching");
    assert_eq!(beside(0.199), 0, "touching with 1 mm of rounding");
    assert_eq!(beside(0.3), 0);
}

#[test]
fn a_wall_through_two_storeys_meets_the_upper_one() {
    let mut s = site();
    s.tall((0.0, 0.0), (5.0, 0.0), s.low, 3.0);
    s.tall((0.0, 0.0), (5.0, 0.0), s.high, 3.0);
    assert_eq!(s.count(), 0, "stacked walls");
    let mut s = site();
    let through = s.tall((0.0, 0.0), (5.0, 0.0), s.low, 6.0);
    let upper = s.tall((0.0, 0.05), (5.0, 0.05), s.high, 3.0);
    assert_eq!(s.found(), [("ai.check.wall_overlap", vec![through, upper])]);
}

#[test]
fn a_wall_inside_another_can_still_be_removed() {
    let mut s = site();
    let outer = s.wall((0.0, 0.0), (5.0, 0.0));
    let inner = s.wall((2.0, 0.0), (1.0, 0.0));
    assert_eq!(s.found(), [("ai.check.wall_overlap", vec![outer, inner])]);
    let rule = rules().iter().find(|r| r.id() == "duplicates").unwrap();
    let mut out = vec![];
    rule.run(&s.m, &CheckScope::All, &mut out).unwrap();
    assert!(matches!(&out[0].fix, Fix::Delete(l) if l == &[("wall".to_string(), inner)]));
}

#[test]
fn walls_that_are_cut_or_never_there_together_are_silent() {
    let mut s = site();
    let a = s.wall((0.0, 0.0), (5.0, 0.0));
    let b = s.wall((1.0, 0.1), (4.0, 0.1));
    assert_eq!(s.count(), 1);

    s.m.join_geometry(("wall", a), ("wall", b)).unwrap();
    assert_eq!(s.count(), 0, "the shared volume is cut already");
    s.m.db.execute("DELETE FROM geom_join", []).unwrap();

    while s.m.phases().unwrap().len() < 3 {
        s.m.add_phase(&format!("P{}", s.m.phases().unwrap().len()), None)
            .unwrap();
    }
    let p: Vec<i64> = s.m.phases().unwrap().iter().map(|p| p.id).collect();
    let set = |s: &Site, id: i64, from: i64, to: Option<i64>| {
        s.m.db
            .execute(
                "INSERT OR REPLACE INTO elem_phase(kind, ref, created, demolished) \
                 VALUES ('wall', ?1, ?2, ?3)",
                rusqlite::params![id, from, to],
            )
            .unwrap();
    };
    set(&s, a, p[0], Some(p[1]));
    set(&s, b, p[1], None);
    assert_eq!(s.count(), 0, "demolished, then built anew");
    set(&s, a, p[1], Some(p[1]));
    set(&s, b, p[2], None);
    assert_eq!(s.count(), 0, "a temporary wall gone before the next one");
    set(&s, b, p[0], None);
    assert_eq!(s.count(), 1);

    let (opts, first) = s.m.add_option_set("Entrance", "A").unwrap();
    let second = s.m.add_option(opts, "B").unwrap();
    for (id, option) in [(a, first), (b, second)] {
        s.m.db
            .execute(
                "INSERT OR REPLACE INTO option_member(kind, ref, option_id) VALUES ('wall', ?1, ?2)",
                [id, option],
            )
            .unwrap();
    }
    assert_eq!(s.count(), 0, "two variants of one design");
}

#[test]
fn a_wall_within_an_opening_shares_no_volume() {
    let mut s = site();
    let host = s.wall((0.0, 0.0), (5.0, 0.0));
    s.opening(host, "void", 1.0, 2.0, 2.5);
    s.tall((1.0, 0.0), (3.0, 0.0), s.low, 2.5);
    assert_eq!(s.found(), []);
}

/// What both rules that look at walls in doors say of a wall a→b beside a wall with a door from
/// 2.0 to 2.9 along x, 2.1 high.
fn at_door(a: (f64, f64), b: (f64, f64)) -> Vec<&'static str> {
    at_door_high(a, b, 3.0)
}

fn at_door_high(a: (f64, f64), b: (f64, f64), height: f64) -> Vec<&'static str> {
    let mut s = site();
    let host = s.wall((0.0, 0.0), (5.0, 0.0));
    let door = s.opening(host, "door", 2.0, 0.9, 2.1);
    let other = s.tall(a, b, s.low, height);
    let told = s.told_by(&["duplicates", "opening_overlap"]);
    for (key, ids) in &told {
        let pair = if *key == "ai.check.wall_overlap" { [host, other] } else { [door, other] };
        assert_eq!(ids[..], pair, "{key}");
    }
    told.into_iter().map(|t| t.0).collect()
}

#[test]
fn a_wall_standing_in_a_door_is_told_once() {
    let across = ["ai.check.wall_across_opening"];
    assert_eq!(at_door((2.45, -1.0), (2.45, 1.0)), across, "across");
    assert_eq!(at_door((2.45, 0.1), (2.45, 2.0)), across, "against the face");
    assert_eq!(at_door((1.95, 0.0), (1.95, 2.0)), across, "5 cm into the width");
    assert_eq!(at_door((2.2, 0.0), (3.2, 0.05)), across, "3 degrees off the host");
    assert_eq!(at_door((2.2, 0.0), (2.7, 0.0)), ["ai.check.wall_overlap"], "along, in the host body above the head");
    assert_eq!(at_door_high((2.2, 0.0), (2.7, 0.0), 2.1), across, "along, wholly inside the door");
    let none: [&str; 0] = [];
    assert_eq!(at_door((1.9, 0.0), (1.9, 2.0)), none, "flush with the reveal");
    assert_eq!(at_door((2.45, 0.2), (2.45, 2.0)), none, "clear of the face");
    assert_eq!(at_door((2.0, 0.2), (2.9, 0.2)), none, "a second leaf");
}

#[test]
fn a_wall_of_the_storey_below_standing_in_a_door_is_told_once() {
    // a door on the upper storey, a wall across it from the lower one, ending `height` up
    let told = |height: f64| {
        let mut s = site();
        let host = s.tall((0.0, 0.0), (5.0, 0.0), s.high, 3.0);
        let door = s.opening(host, "door", 2.0, 0.9, 2.1);
        let below = s.tall((2.45, -1.0), (2.45, 1.0), s.low, height);
        (s.told_by(&["duplicates", "opening_overlap"]), vec![door, below])
    };
    let (found, pair) = told(4.0);
    assert_eq!(found, [("ai.check.wall_across_opening", pair)]);
    assert_eq!(told(3.0).0, [], "it ends under the door");
}

#[test]
fn arcs_of_one_circle_are_compared_and_leaning_walls_are_not() {
    let mut s = site();
    let spec = s.spec((0.0, 0.0), (6.0, 0.0), s.low, 3.0);
    s.m.add_arc_wall(&spec, 0.4).unwrap();
    s.m.add_arc_wall(&spec, -0.4).unwrap();
    assert_eq!(s.count(), 0, "two different circles");
    s.m.add_arc_wall(&spec, 0.4).unwrap();
    assert_eq!(s.count(), 1);
    let a = s.wall((0.0, 8.0), (5.0, 8.0));
    s.wall((0.0, 8.0), (5.0, 8.0));
    assert_eq!(s.count(), 2);
    s.m.db
        .execute("UPDATE wall SET lean=0.1 WHERE id=?1", [a])
        .unwrap();
    assert_eq!(s.count(), 1);
}

#[test]
fn leaning_or_tapered_walls_of_one_shape_stand_twice() {
    for column in ["lean=0.1", "top_scale=0.5"] {
        let mut s = site();
        let a = s.wall((0.0, 0.0), (5.0, 0.0));
        let b = s.wall((0.0, 0.0), (5.0, 0.0));
        let sql = format!("UPDATE wall SET {column} WHERE id IN (?1, ?2)");
        s.m.db.execute(&sql, [a, b]).unwrap();
        assert_eq!(
            s.found(),
            vec![("ai.check.wall_overlap", vec![a, b])],
            "{column}"
        );
    }
}

#[test]
fn a_wall_drifting_out_at_its_end_is_told_but_not_offered_for_removal() {
    let mut s = site();
    s.wall((0.0, 0.0), (8.0, 0.0));
    s.wall((1.0, -0.02), (7.0, 0.02));
    let rule = rules().iter().find(|r| r.id() == "duplicates").unwrap();
    let mut out = vec![];
    rule.run(&s.m, &CheckScope::All, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0].fix, Fix::None));
}

#[test]
fn the_same_place_on_two_walls_is_not_one_place() {
    use crate::components::CompHost;
    let mut s = site();
    let near = s.wall((0.0, 0.0), (5.0, 0.0));
    let far = s.wall((0.0, 4.0), (5.0, 4.0));
    let def = "family Peg\ncategory generic\nhost wall\nextrude Body circle(0, 0, 5mm) z(0, 20mm)\ntype \"A\"\n";
    let fam = s.m.load_family_def(def, false).unwrap().family;
    let ctype = s.m.comp_type_id(fam, "A").unwrap().unwrap();
    let mut put = |wall| {
        let mut spec = crate::CompSpec::at(s.low, ctype, 2.0, 0.1);
        spec.host = CompHost::Wall(wall);
        s.m.add_component(&spec).unwrap()
    };
    let (first, _) = (put(near), put(far));
    assert_eq!(s.count(), 0);
    let mut put = |wall| {
        let mut spec = crate::CompSpec::at(s.low, ctype, 2.0, 0.1);
        spec.host = CompHost::Wall(wall);
        s.m.add_component(&spec).unwrap()
    };
    let second = put(near);
    assert_eq!(s.found(), [("ai.check.duplicate", vec![first, second])]);
}
