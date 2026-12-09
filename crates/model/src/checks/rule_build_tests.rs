// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The rules that judge a finished build, and the check after an Apply.

use super::*;
use crate::{LayerSpec, OpeningSpec, RoomSpec, SheetDef, StairSpec, ViewRef, ViewportDef, WallSpec};

struct B {
    m: Model,
    level: i64,
    wt: i64,
}

fn base() -> B {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    B { m, level, wt }
}

impl B {
    fn wall(&mut self, a: (f64, f64), b: (f64, f64)) -> i64 {
        let spec = WallSpec { a, b, level: self.level, base_offset: 0.0, height: 3.0, wall_type: self.wt, offset0: None };
        self.m.add_wall(&spec).unwrap()
    }
    fn closed(&mut self) -> Vec<i64> {
        let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        (0..4).map(|i| self.wall(p[i], p[(i + 1) % 4])).collect()
    }
    fn door(&mut self, wall: i64, along: f64) -> i64 {
        let spec = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        self.m.add_opening(wall, &spec).unwrap()
    }
    fn room(&mut self, at: (f64, f64)) -> i64 {
        let spec = RoomSpec { level: self.level, name: "Office".into(), number: "1".into(), point: at, height: 3.0 };
        self.m.add_room(&spec).unwrap()
    }
    fn rule(&self, id: &str, scope: &CheckScope) -> Vec<Finding> {
        let r = build_rules().iter().find(|r| r.id() == id).unwrap();
        let mut out = vec![];
        r.run(&self.m, scope, &mut out).unwrap();
        out
    }
}

fn walls_of(f: &[Finding]) -> Vec<i64> {
    f.iter().flat_map(|f| f.elements.iter().filter(|k| k.0 == "wall").map(|k| k.1)).collect()
}

#[test]
fn a_closed_ring_has_no_free_end_and_a_loose_wall_has_two() {
    let mut b = base();
    b.closed();
    assert!(b.rule("wall_free_end", &CheckScope::All).is_empty(), "corners meet");
    // a partition from the middle of one wall to the middle of the other: joined at both ends
    let inner = b.wall((5.0, 0.0), (5.0, 8.0));
    // a stub that starts on a wall and ends in the room
    let stub = b.wall((0.0, 4.0), (3.0, 4.0));
    let loose = b.wall((20.0, 0.0), (25.0, 0.0));
    let f = b.rule("wall_free_end", &CheckScope::All);
    assert_eq!(walls_of(&f), vec![stub, loose], "{f:?}");
    assert_eq!(f[0].measure.unwrap().value, 1.0, "one end of the stub");
    assert_eq!(f[1].measure.unwrap().value, 2.0, "both ends of the loose wall");
    let at = f[0].at.unwrap();
    assert!((at[0] - 3.0).abs() < 1e-9 && (at[1] - 4.0).abs() < 1e-9, "the point is the free end: {at:?}");
    assert!(!walls_of(&f).contains(&inner));
    // only what the scope names
    let only = b.rule("wall_free_end", &CheckScope::Elements(vec![("wall".into(), loose)]));
    assert_eq!(walls_of(&only), vec![loose]);
}

#[test]
fn an_end_a_little_off_its_neighbour_is_free_and_one_inside_its_width_is_not() {
    let mut b = base();
    b.wall((0.0, 0.0), (10.0, 0.0));
    let inside = b.wall((4.0, 0.12), (4.0, 5.0));
    let off = b.wall((8.0, 0.4), (8.0, 5.0));
    let f = b.rule("wall_free_end", &CheckScope::All);
    let ends = |id: i64| f.iter().find(|x| x.elements[0].1 == id).map(|x| x.measure.unwrap().value);
    assert_eq!(ends(inside), Some(1.0), "0.12 m from the axis is inside the 0.2 m wall: joined");
    assert_eq!(ends(off), Some(2.0), "0.4 m from the wall is not joined");
}

#[test]
fn a_room_without_a_door_is_named_and_a_door_clears_it() {
    let mut b = base();
    let walls = b.closed();
    let room = b.room((5.0, 4.0));
    let f = b.rule("room_no_door", &CheckScope::All);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].elements, vec![("room".to_string(), room)]);
    assert_eq!(f[0].args, vec![("room", "Office".to_string())]);
    b.door(walls[0], 2.0);
    assert!(b.rule("room_no_door", &CheckScope::All).is_empty());
}

#[test]
fn rooms_out_of_scope_and_models_without_rooms_say_nothing() {
    let mut b = base();
    b.closed();
    assert!(b.rule("room_no_door", &CheckScope::All).is_empty(), "no room");
    b.room((5.0, 4.0));
    let wall_only = CheckScope::Elements(vec![("wall".into(), 1)]);
    assert!(b.rule("room_no_door", &wall_only).is_empty());
}

#[test]
fn a_wall_hosted_component_off_its_wall_is_measured() {
    let mut b = base();
    let w = b.wall((0.0, 0.0), (10.0, 0.0));
    let put = |m: &Model, x: f64, y: f64| -> i64 {
        m.sql()
            .execute(
                "INSERT INTO comp(level,ctype,x,y,z,rotation,mirror,host_wall,vals) VALUES(?1,1,?2,?3,0.8,0,0,?4,'')",
                rusqlite::params![b.level, x, y, w],
            )
            .unwrap();
        m.sql().last_insert_rowid()
    };
    let on = put(&b.m, 3.0, 0.1 + 0.25);
    let beyond = put(&b.m, 11.5, 0.0);
    let far = put(&b.m, 5.0, -2.0);
    let f = b.rule("comp_off_host", &CheckScope::All);
    let ids: Vec<i64> = f.iter().map(|x| x.elements[0].1).collect();
    assert_eq!(ids, vec![beyond, far], "{f:?}");
    assert!(!ids.contains(&on), "at the face plus a basin's depth is on the wall");
    assert!((f[0].measure.unwrap().value - 1.5).abs() < 1e-9);
    assert!((f[1].measure.unwrap().value - (2.0 - 0.1 - 0.3)).abs() < 1e-9);
    assert_eq!(f[1].elements[1], ("wall".to_string(), w), "the host goes with it");
}

#[test]
fn a_plan_sheet_without_dimensions_is_info_until_the_level_has_some() {
    let mut b = base();
    b.closed();
    let sheet = b.m.add_sheet(&SheetDef::new("A-101", "Ground floor")).unwrap();
    b.m.add_viewport(&ViewportDef {
        sheet,
        view: ViewRef::Plan { level: b.level, cut: 1.2 },
        scale: 100.0,
        center: (200.0, 150.0),
        crop: None,
        title: "Plan".into(),
    })
    .unwrap();
    let f = b.rule("sheet_no_dims", &CheckScope::All);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].severity, f[0].elements[0].clone()), (Severity::Info, ("sheet".to_string(), sheet)));
    assert_eq!(f[0].args, vec![("sheet", "A-101".to_string())]);
    assert!(b.rule("sheet_no_dims", &CheckScope::Elements(vec![("wall".into(), 1)])).is_empty());
    assert!(!b.m.auto_dimension(b.level).unwrap().is_empty());
    assert!(b.rule("sheet_no_dims", &CheckScope::All).is_empty());
}

#[test]
fn the_after_build_set_runs_its_rules_on_the_scope_only() {
    let mut b = base();
    let walls = b.closed();
    let room = b.room((5.0, 4.0));
    let loose = b.wall((20.0, 0.0), (25.0, 0.0));
    let scope = CheckScope::Elements(vec![("room".into(), room), ("wall".into(), loose)]);
    let f = after_build(&b.m, &scope, 100).unwrap();
    let rules: Vec<&str> = f.iter().map(|f| f.rule).collect();
    assert_eq!(rules, ["wall_free_end", "room_no_door"], "{f:?}");
    assert!(AFTER_BUILD.iter().all(|id| rules_ids().contains(id)), "every id is a rule");
    b.door(walls[0], 2.0);
    let f = after_build(&b.m, &CheckScope::Elements(vec![("wall".into(), walls[0])]), 100).unwrap();
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn the_build_rules_stay_out_of_the_plan_step_set() {
    let ids: Vec<&str> = rules().iter().map(|r| r.id()).collect();
    for r in build_rules() {
        assert!(!ids.contains(&r.id()), "{} would run on every plan step", r.id());
        assert!(!r.heavy());
    }
}

fn rules_ids() -> Vec<&'static str> {
    rules().iter().chain(build_rules()).map(|r| r.id()).collect()
}

#[test]
fn two_rooms_in_one_space_overlap_and_rooms_apart_do_not() {
    let mut b = base();
    let ring = b.closed();
    b.door(ring[0], 1.0);
    let a = b.room((2.0, 2.0));
    let c = b.room((8.0, 6.0));
    let f = b.rule("rooms_overlap", &CheckScope::All);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].elements, vec![("room".to_string(), a), ("room".to_string(), c)]);
    assert!(f[0].measure.unwrap().value > 50.0, "the whole room is shared: {f:?}");
    let mut apart = base();
    apart.closed();
    apart.wall((5.0, 0.0), (5.0, 8.0));
    apart.room((2.0, 2.0));
    apart.room((8.0, 6.0));
    assert!(apart.rule("rooms_overlap", &CheckScope::All).is_empty());
}

#[test]
fn an_upper_storey_with_rooms_needs_a_stair() {
    let mut b = base();
    let ground = b.level;
    b.closed();
    b.room((5.0, 4.0));
    assert!(b.rule("storey_no_stair", &CheckScope::All).is_empty(), "the ground storey needs none");
    let up = b.m.add_level("L2", 3.0).unwrap();
    b.level = up;
    b.closed();
    let r = b.room((5.0, 4.0));
    let f = b.rule("storey_no_stair", &CheckScope::All);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].elements, vec![("room".to_string(), r)]);
    b.m.add_stair(&StairSpec::straight(ground, up, (2.0, 2.0), 0.0)).unwrap();
    assert!(b.rule("storey_no_stair", &CheckScope::All).is_empty());
}
