// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A floor follows the walls its edges were drawn along; walls standing on it follow its height.

use crate::{Edit, LayerSpec, Model, OpeningSpec, SlabSpec, WallSide, WallSpec};

const RECT: [(f64, f64); 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];

struct Room {
    m: Model,
    lv: i64,
    wt: i64,
    st: i64,
    walls: Vec<i64>,
}

fn room() -> Room {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = |t| LayerSpec { material: "c".into(), thickness: t };
    let wt = m.add_wall_type("w", &[layer(0.2)]).unwrap();
    let st = m.add_slab_type("f", &[layer(0.2)]).unwrap();
    let mut r = Room { m, lv, wt, st, walls: vec![] };
    r.walls = (0..4).map(|k| r.wall(RECT[k], RECT[(k + 1) % 4])).collect();
    r
}

impl Room {
    fn wall(&mut self, a: (f64, f64), b: (f64, f64)) -> i64 {
        let s = WallSpec { a, b, level: self.lv, base_offset: 0.0, height: 3.0, wall_type: self.wt, offset0: None };
        self.m.add_wall(&s).unwrap()
    }
    fn slab(&mut self, outer: &[(f64, f64)]) -> i64 {
        let s = SlabSpec { level: self.lv, slab_type: self.st, offset: 0.0, outer: outer.to_vec(), holes: vec![] };
        self.m.add_slab(&s).unwrap()
    }
    fn offset(&mut self, slab: i64, offset: f64) {
        let e = Edit::Slab { id: slab, level: self.lv, slab_type: self.st, offset };
        self.m.apply_edits(&[e]).unwrap();
    }
    /// (base offset, height) of a wall.
    fn z(&self, wall: i64) -> (f64, f64) {
        let q = "SELECT base_offset, height FROM wall WHERE id=?1";
        self.m.sql().query_row(q, [wall], |r| Ok((round(r.get(0)?), round(r.get(1)?)))).unwrap()
    }
    fn sill(&self, opening: i64) -> f64 {
        let q = "SELECT sill FROM opening WHERE id=?1";
        self.m.sql().query_row(q, [opening], |r| Ok(round(r.get(0)?))).unwrap()
    }
    fn open(&mut self, wall: i64, kind: &str, sill: f64, height: f64) -> i64 {
        let o = OpeningSpec { along: 1.0, width: 0.9, sill, height, kind: kind.into() };
        self.m.add_opening(wall, &o).unwrap()
    }
    fn links(&self, slab: i64) -> usize {
        self.m.boundary_links(crate::SketchHost::Slab(slab)).unwrap().len()
    }
}

fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

#[test]
fn a_floor_drawn_along_walls_follows_them() {
    let mut r = room();
    let slab = r.slab(&RECT);
    assert_eq!(r.links(slab), 4);
    let before = r.m.slab_rings(slab).unwrap();
    r.m.set_wall_axis(r.walls[1], (7.0, 0.0), (7.0, 4.0)).unwrap();
    let after = r.m.slab_rings(slab).unwrap();
    assert!(after[0].iter().filter(|p| (p.0 - 7.0).abs() < 1e-9).count() == 2, "{after:?}");
    r.m.undo().unwrap();
    assert_eq!(r.m.slab_rings(slab).unwrap(), before);
}

#[test]
fn an_edge_off_the_wall_or_between_two_walls_is_not_linked() {
    let mut r = room();
    let inset = r.slab(&[(0.5, 0.5), (5.5, 0.5), (5.5, 3.5), (0.5, 3.5)]);
    assert_eq!(r.links(inset), 0);
    r.wall((0.0, 0.0), (6.0, 0.0));
    let twice = r.slab(&RECT);
    assert_eq!(r.links(twice), 3, "the doubled wall is ambiguous");
}

#[test]
fn walls_on_a_floor_follow_its_height() {
    let mut r = room();
    let slab = r.slab(&RECT);
    let door = r.open(r.walls[0], "door", 0.0, 2.1);
    let window = r.open(r.walls[2], "window", 0.9, 1.2);
    r.offset(slab, -0.5);
    for &w in &r.walls {
        assert_eq!(r.z(w), (-0.5, 3.5));
    }
    assert_eq!((r.sill(door), r.sill(window)), (0.0, 1.4));
    r.m.undo().unwrap();
    assert_eq!((r.z(r.walls[0]), r.sill(window)), ((0.0, 3.0), 0.9));
    // a redo repeats the edit
    r.offset(slab, -0.5);
    assert_eq!((r.z(r.walls[0]), r.sill(window)), ((-0.5, 3.5), 1.4));
}

#[test]
fn a_wall_whose_opening_would_not_fit_stays() {
    let mut r = room();
    let slab = r.slab(&RECT);
    r.open(r.walls[0], "door", 0.0, 2.8);
    r.open(r.walls[2], "window", 0.3, 1.2);
    r.offset(slab, 0.5);
    assert_eq!(r.z(r.walls[0]), (0.0, 3.0), "the door would be taller than the wall");
    assert_eq!(r.z(r.walls[2]), (0.0, 3.0), "the sill would be below the floor");
    assert_eq!(r.z(r.walls[1]), (0.5, 2.5));
}

#[test]
fn attached_and_partly_standing_walls_are_left_to_themselves() {
    let mut r = room();
    let slab = r.slab(&RECT);
    let out = r.wall((3.0, 2.0), (9.0, 2.0));
    r.m.attach_wall_to_slab(r.walls[0], WallSide::Base, slab).unwrap();
    r.offset(slab, -0.5);
    assert_eq!(r.z(r.walls[0]), (0.0, 3.0));
    assert_eq!(r.z(out), (0.0, 3.0));
    assert_eq!(r.z(r.walls[1]), (-0.5, 3.5));
}

#[test]
fn an_older_floor_is_linked_on_request_in_one_step() {
    let mut r = room();
    let slab = r.slab(&RECT);
    r.m.unlink_boundary_edges(crate::SketchHost::Slab(slab), &[]).unwrap();
    assert_eq!(r.m.slab_edges_on_walls(slab).unwrap().len(), 4);
    assert_eq!(r.m.link_slab_to_walls(slab).unwrap(), 4);
    assert_eq!(r.links(slab), 4);
    assert!(r.m.link_slab_to_walls(slab).is_err(), "nothing left to link");
    r.m.undo().unwrap();
    assert_eq!(r.links(slab), 0);
}

#[test]
fn a_deleted_wall_leaves_the_edge_and_takes_its_link() {
    let mut r = room();
    let slab = r.slab(&RECT);
    let before = r.m.slab_rings(slab).unwrap();
    r.m.delete_wall(r.walls[1]).unwrap();
    assert_eq!((r.links(slab), r.m.slab_rings(slab).unwrap()), (3, before));
    assert!(r.m.boundary_warnings(r.lv).unwrap().is_empty());
    r.m.undo().unwrap();
    assert_eq!(r.links(slab), 4);
}

#[test]
fn an_outline_that_would_cross_itself_is_refused_and_named() {
    let mut r = room();
    let slab = r.slab(&RECT);
    let before = r.m.slab_rings(slab).unwrap();
    r.m.take_floor_follow();
    r.m.set_wall_axis(r.walls[1], (-1.0, 0.0), (-1.0, 4.0)).unwrap();
    assert_eq!(r.m.slab_rings(slab).unwrap(), before);
    assert!(r.m.take_floor_follow().blocked.contains(&(slab, r.walls[1])));
}

#[test]
fn an_outline_moved_off_its_walls_lets_go_of_them() {
    let mut r = room();
    let slab = r.slab(&RECT);
    let far: Vec<(f64, f64)> = RECT.iter().map(|p| (p.0 + 20.0, p.1)).collect();
    r.m.set_slab_boundary(slab, &far, &[]).unwrap();
    assert_eq!(r.links(slab), 0);
    r.m.set_wall_axis(r.walls[1], (7.0, 0.0), (7.0, 4.0)).unwrap();
    assert_eq!(r.m.slab_rings(slab).unwrap()[0].len(), 4);
    assert!(r.m.slab_rings(slab).unwrap()[0].iter().all(|p| p.0 >= 20.0));
    r.m.undo().unwrap();
    r.m.undo().unwrap();
    assert_eq!(r.links(slab), 4);
}
