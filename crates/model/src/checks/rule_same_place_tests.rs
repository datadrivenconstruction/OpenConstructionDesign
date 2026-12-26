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
        let rule = rules().iter().find(|r| r.id() == "duplicates").unwrap();
        let mut out = vec![];
        rule.run(&self.m, &CheckScope::All, &mut out).unwrap();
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

/// Findings for a wall a→b beside a wall with a door from 2.0 to 2.9 along x.
fn at_door(a: (f64, f64), b: (f64, f64)) -> Vec<(&'static str, usize)> {
    let mut s = site();
    let host = s.wall((0.0, 0.0), (5.0, 0.0));
    let door = s.opening(host, "door", 2.0, 0.9, 2.1);
    let other = s.wall(a, b);
    s.found()
        .into_iter()
        .map(|(key, ids)| {
            if key == "ai.check.wall_in_door" {
                assert_eq!(ids, [other, door]);
            }
            (key, ids.len())
        })
        .collect()
}

#[test]
fn a_wall_standing_in_a_door_is_told() {
    let told = [("ai.check.wall_in_door", 2)];
    assert_eq!(at_door((2.45, -1.0), (2.45, 1.0)), told, "across");
    assert_eq!(at_door((2.45, 0.1), (2.45, 2.0)), told, "against the face");
    assert_eq!(
        at_door((1.92, 0.0), (1.92, 2.0)),
        told,
        "2 cm into the width"
    );
    assert_eq!(at_door((1.9, 0.0), (1.9, 2.0)), [], "flush with the reveal");
    assert_eq!(at_door((2.45, 0.2), (2.45, 2.0)), [], "clear of the face");
    assert_eq!(at_door((2.0, 0.2), (2.9, 0.2)), [], "a second leaf");
    // along, in the opening: its part above the head is in the host body too
    let both = [("ai.check.wall_overlap", 2), ("ai.check.wall_in_door", 2)];
    assert_eq!(at_door((2.2, 0.0), (2.7, 0.0)), both);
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
fn probe_cost_of_many_walls() {
    use std::io::Write as _;
    let mut s = site();
    let types = s.wtype;
    s.m.db.execute_batch("BEGIN").unwrap();
    let mut id = 1000i64;
    for l in 0..40i64 {
        let level = 100 + l;
        s.m.db
            .execute("INSERT INTO level(id,name,elevation) VALUES (?1,?2,?3)", rusqlite::params![level, format!("S{l}"), l as f64 * 3.0])
            .unwrap();
        for x in 0..36 {
            for y in 0..35 {
                for (a, b) in [((x, y), (x + 1, y)), ((x, y), (x, y + 1))] {
                    id += 1;
                    s.m.db
                        .execute(
                            "INSERT INTO wall(id,level,wtype,ax,ay,bx,by,base_offset,height) VALUES (?1,?2,?3,?4,?5,?6,?7,0,3)",
                            rusqlite::params![id, level, types, a.0 as f64 * 4.0, a.1 as f64 * 4.0, b.0 as f64 * 4.0, b.1 as f64 * 4.0],
                        )
                        .unwrap();
                    if id % 4 == 0 {
                        s.m.db
                            .execute("INSERT INTO opening(id,wall,along,width,sill,height,kind) VALUES (?1,?1,1.5,0.9,0,2.1,'door')", [id])
                            .unwrap();
                    }
                }
            }
        }
    }
    s.m.db.execute_batch("COMMIT").unwrap();
    let t = std::time::Instant::now();
    let n = s.count();
    let _ = writeln!(std::io::stderr(), "WALLCOST walls {} findings {n} ms {}", id - 1000, t.elapsed().as_millis());
}
