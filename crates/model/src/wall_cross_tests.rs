// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls that run through each other: together they measure what their union does, in
//! quantities and in bodies, and walls that only meet keep their figures.

use ddc_geom::poly::{area, clip_convex};
use ddc_geom::wall_edit::EndPrefs;
use ddc_geom::{v2, V2};

use crate::{ColumnSpec, LayerSpec, Model, OpeningSpec, RoofKind, RoofSpec, SlabSpec, WallSide, WallSpec};

const T: f64 = 0.2;

/// Axis, base and height of a wall.
type W = ((f64, f64), (f64, f64), f64, f64);

struct Fx {
    m: Model,
    level: i64,
    kind: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let kind = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: T }]).unwrap();
    Fx { m, level, kind }
}

impl Fx {
    fn wall(&mut self, w: W) -> i64 {
        self.typed(w, self.kind)
    }

    fn typed(&mut self, (a, b, base_offset, height): W, wall_type: i64) -> i64 {
        self.m.add_wall(&WallSpec { a, b, level: self.level, base_offset, height, wall_type, offset0: None }).unwrap()
    }

    fn volume(&self, wall: i64) -> f64 {
        self.m.db.query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [wall], |r| r.get(0)).unwrap()
    }

    fn foot(&self, wall: i64) -> f64 {
        self.m.db.query_row("SELECT SUM(plan_area) FROM wall_qty WHERE wall=?1", [wall], |r| r.get(0)).unwrap()
    }

    fn body(&self, wall: i64) -> f64 {
        self.m.joined_parts("wall", wall).unwrap().iter().map(|p| p.1.volume()).sum()
    }

    fn rows(&self) -> Vec<(i64, i64, f64, f64)> {
        let mut st = self.m.db.prepare("SELECT wall,pos,plan_area,volume FROM wall_qty ORDER BY wall,pos").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    /// The figures after a partial recompute are those of a full one.
    fn same_in_full(&self) {
        let part = self.rows();
        crate::regen::full(&self.m.db).unwrap();
        let full = self.rows();
        assert_eq!(part.len(), full.len());
        for (p, f) in part.iter().zip(&full) {
            assert_eq!((p.0, p.1), (f.0, f.1));
            near(p.2, f.2, 1e-9, "plan area, partial and full");
            near(p.3, f.3, 1e-9, "volume, partial and full");
        }
    }

    /// Quantities and bodies of `walls` add up to `want`.
    fn adds_up(&self, walls: &[i64], want: f64) {
        near(walls.iter().map(|&w| self.volume(w)).sum(), want, 1e-7, "quantities");
        near(walls.iter().map(|&w| self.body(w)).sum(), want, 1e-6, "bodies");
        self.m.assert_integrity();
        self.same_in_full();
    }
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() < tol, "{what}: {a} is not {b}");
}

fn ring((a, b, ..): W, t: f64) -> Vec<V2> {
    let (a, b) = (v2(a.0, a.1), v2(b.0, b.1));
    let d = (b - a) * (1.0 / (b - a).len());
    let n = v2(-d.y, d.x) * (t / 2.0);
    vec![a - n, b - n, b + n, a + n]
}

/// Volume of the union of walls with free ends, by inclusion and exclusion.
fn union(walls: &[W]) -> f64 {
    let mut sum = 0.0;
    for set in 1..1usize << walls.len() {
        let mut on = (0..walls.len()).filter(|i| set >> i & 1 == 1).map(|i| walls[i]);
        let first = on.next().unwrap();
        let (mut r, mut z) = (ring(first, T), (first.2, first.2 + first.3));
        for w in on {
            r = clip_convex(&r, &ring(w, T));
            z = (z.0.max(w.2), z.1.min(w.2 + w.3));
        }
        if r.len() >= 3 && z.1 > z.0 {
            let sign = if set.count_ones() % 2 == 1 { 1.0 } else { -1.0 };
            sum += sign * area(&r).abs() * (z.1 - z.0);
        }
    }
    sum
}

const RUN: W = ((0.0, 0.0), (8.0, 0.0), 0.0, 3.0);
const ACROSS: W = ((4.0, -5.0), (4.0, 5.0), 0.0, 3.0);

fn check(walls: &[W]) {
    let mut f = fx();
    let ids: Vec<i64> = walls.iter().map(|&w| f.wall(w)).collect();
    f.adds_up(&ids, union(walls));
}

#[test]
fn a_plain_cross_counts_the_shared_square_once() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    near(f.volume(a), 8.0 * T * 3.0, 1e-9, "the wall drawn first stays whole");
    near(f.foot(b), 10.0 * T - T * T, 1e-9, "plan area of the other");
    f.adds_up(&[a, b], 10.68);
}

#[test]
fn walls_of_different_height_share_the_lower_one() {
    check(&[RUN, ((4.0, -5.0), (4.0, 5.0), 0.0, 2.0)]);
    let mut f = fx();
    let (low, high) = (f.wall(((0.0, 0.0), (8.0, 0.0), 0.0, 2.0)), f.wall(ACROSS));
    near(f.volume(high), 10.0 * T * 3.0, 1e-9, "the higher wall stays whole");
    near(f.volume(low), (8.0 * T - T * T) * 2.0, 1e-9, "the lower wall gives way");
}

#[test]
fn walls_on_different_bases_share_what_both_have() {
    check(&[RUN, ((4.0, -5.0), (4.0, 5.0), 1.0, 3.0)]);
    check(&[RUN, ((4.0, -5.0), (4.0, 5.0), 0.8, 1.2)]);
}

#[test]
fn an_oblique_cross_counts_once() {
    check(&[RUN, ((2.0, -3.0), (6.5, 4.0), 0.0, 3.0)]);
    check(&[RUN, ((0.5, -1.0), (7.5, 1.0), 0.0, 2.5)]);
}

#[test]
fn three_walls_through_one_point_count_once() {
    let slant = ((1.0, -3.0), (7.0, 3.0), 0.0, 3.0);
    check(&[RUN, ACROSS, slant]);
    check(&[RUN, ((4.0, -5.0), (4.0, 5.0), 0.0, 2.0), ((1.0, -3.0), (7.0, 3.0), 0.5, 2.0)]);
}

#[test]
fn the_layer_of_higher_priority_stays() {
    let mut f = fx();
    let layer = |m: &str, t| LayerSpec { material: m.into(), thickness: t };
    let strong = f.m.add_wall_type("Strong", &[layer("Concrete", T)]).unwrap();
    f.m.set_wall_layer_flags(strong, 0, true, Some(1)).unwrap();
    f.m.set_wall_layer_flags(f.kind, 0, true, Some(4)).unwrap();
    // drawn later, lower, and still the one that stays: the other keeps what is above it
    let low = ((4.0, -5.0), (4.0, 5.0), 0.0, 2.0);
    let (a, b) = (f.wall(RUN), f.typed(low, strong));
    near(f.volume(b), 10.0 * T * 2.0, 1e-9, "the stronger wall stays whole");
    near(f.volume(a), 8.0 * T * 3.0 - T * T * 2.0, 1e-9, "the weaker wall gives way");
    f.adds_up(&[a, b], union(&[RUN, low]));
}

#[test]
fn layers_share_every_point_once() {
    let mut f = fx();
    let layer = |m: &str, t| LayerSpec { material: m.into(), thickness: t };
    let t = f.m.add_wall_type("Layers", &[layer("Plaster", 0.02), layer("Brick", 0.15), layer("Plaster", 0.03)]).unwrap();
    for (pos, core, p) in [(0, false, 5), (1, true, 1), (2, false, 5)] {
        f.m.set_wall_layer_flags(t, pos, core, Some(p)).unwrap();
    }
    let (a, b) = (f.typed(RUN, t), f.typed(ACROSS, t));
    f.adds_up(&[a, b], union(&[RUN, ACROSS]));
    let core = |w: i64| -> f64 {
        f.m.db.query_row("SELECT volume FROM wall_qty WHERE wall=?1 AND pos=1", [w], |r| r.get(0)).unwrap()
    };
    near(core(a), 8.0 * 0.15 * 3.0, 1e-9, "the brick of the first wall runs through");
    near(core(b), (10.0 - 0.15) * 0.15 * 3.0, 1e-9, "the brick of the second stops at the brick only");
}

fn hole(along: f64, width: f64, sill: f64, height: f64) -> OpeningSpec {
    OpeningSpec { along, width, sill, height, kind: "void".into() }
}

#[test]
fn an_opening_close_by_or_in_the_crossing_is_taken_once() {
    let whole = union(&[RUN, ACROSS]);
    // beside the crossing, in either wall
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    f.m.add_opening(a, &hole(4.15, 1.0, 0.0, 2.1)).unwrap();
    f.m.add_opening(b, &hole(3.8, 1.0, 0.9, 1.2)).unwrap();
    f.adds_up(&[a, b], whole - T * (1.0 * 2.1 + 1.0 * 1.2));
    // in the wall that stays, across the crossing: open through both
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    f.m.add_opening(a, &hole(3.5, 1.0, 0.0, 2.1)).unwrap();
    f.adds_up(&[a, b], whole - T * 1.0 * 2.1);
    // in the wall that gives way: taken only where it still stands
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    f.m.add_opening(b, &hole(4.5, 1.0, 0.5, 2.0)).unwrap();
    f.adds_up(&[a, b], whole - T * (1.0 - T) * 2.0);
}

/// Two walls crossing under a gable roof, `only` one of them when given.
fn under_roof(only: Option<usize>) -> (Fx, Vec<i64>) {
    let mut f = fx();
    let slab_type = f.m.add_slab_type("Roof", &[LayerSpec { material: "Rafters".into(), thickness: 0.2 }]).unwrap();
    let kind = RoofKind::Footprint {
        ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
        slopes: vec![Some(35.0), None, Some(35.0), None],
        mansard: None,
    };
    let roof = f.m.add_roof(&RoofSpec { level: f.level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    // one along the slope through the ridge, the other oblique
    let walls = [((5.0, 1.0), (5.0, 7.0), 0.0, 3.0), ((2.0, 1.5), (8.0, 4.5), 0.0, 3.0)];
    let mut ids = vec![];
    for (i, w) in walls.into_iter().enumerate() {
        if only.is_none_or(|o| o == i) {
            let id = f.wall(w);
            f.m.attach_wall_top(id, roof).unwrap();
            ids.push(id);
        }
    }
    (f, ids)
}

/// Volume two walls share: the lower of both tops over the overlap of their plans.
fn shared(f: &Fx, walls: [(i64, W); 2]) -> f64 {
    let r = clip_convex(&ring(walls[0].1, T), &ring(walls[1].1, T));
    let tops = walls.map(|w| f.m.wall_top_profile(w.0).unwrap().unwrap());
    let top = |k: usize, p: V2| {
        let (a, b) = (walls[k].1.0, walls[k].1.1);
        let (a, b) = (v2(a.0, a.1), v2(b.0, b.1));
        ddc_geom::top::height_at(&tops[k], (p - a).dot((b - a) * (1.0 / (b - a).len())))
    };
    // fan of triangles, each split into n² equal ones
    let n = 200;
    let mut sum = 0.0;
    for i in 1..r.len() - 1 {
        let (o, u, v) = (r[0], r[i] - r[0], r[i + 1] - r[0]);
        let da = u.cross(v).abs() / 2.0 / (n * n) as f64;
        for j in 0..n {
            for k in 0..n - j {
                let at = |x: f64, y: f64| o + u * (x / n as f64) + v * (y / n as f64);
                let (x, y) = (j as f64, k as f64);
                let p = at(x + 1.0 / 3.0, y + 1.0 / 3.0);
                sum += da * top(0, p).min(top(1, p));
                if j + k + 1 < n {
                    let p = at(x + 2.0 / 3.0, y + 2.0 / 3.0);
                    sum += da * top(0, p).min(top(1, p));
                }
            }
        }
    }
    sum
}

#[test]
fn a_cross_under_a_sloping_roof_counts_once() {
    let (f, ids) = under_roof(None);
    let walls = [(ids[0], ((5.0, 1.0), (5.0, 7.0), 0.0, 3.0)), (ids[1], ((2.0, 1.5), (8.0, 4.5), 0.0, 3.0))];
    let (g, h) = (under_roof(Some(0)), under_roof(Some(1)));
    let alone = g.0.volume(g.1[0]) + h.0.volume(h.1[0]);
    let both = shared(&f, walls);
    assert!(both > 0.1, "{both}");
    let sum = f.volume(ids[0]) + f.volume(ids[1]);
    near(sum, alone - both, 1e-5, "quantities");
    near(f.body(ids[0]) + f.body(ids[1]), sum, 1e-6, "bodies");
    f.same_in_full();
}

#[test]
fn a_curved_wall_crossing_a_straight_one_counts_once() {
    let mut f = fx();
    let (a, b) = (f.wall(ACROSS), f.wall(RUN));
    f.m.set_wall_bulge(b, 0.2).unwrap();
    let mut alone = fx();
    let c = alone.wall(RUN);
    alone.m.set_wall_bulge(c, 0.2).unwrap();
    // the arc crosses the straight wall at its middle, nearly square to it
    let lost = alone.volume(c) + 10.0 * T * 3.0 - f.volume(a) - f.volume(b);
    near(lost, T * T * 3.0, 2e-3, "shared once");
    near(f.volume(b), f.body(b), 5e-3, "body of the arc wall");
    f.same_in_full();
}

fn column(f: &mut Fx, at: (f64, f64)) -> i64 {
    column_up_to(f, at, 3.0)
}

fn column_up_to(f: &mut Fx, at: (f64, f64), top_offset: f64) -> i64 {
    let known = f.m.member_types().unwrap().into_iter().find(|t| t.1 == "R 400x400").map(|t| t.0);
    let member_type = known.unwrap_or_else(|| f.m.add_catalog_member_type("R 400x400").unwrap());
    f.m.add_column(&ColumnSpec {
        level: f.level,
        top_level: None,
        member_type,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap()
}

#[test]
fn a_column_in_the_crossing_is_taken_once() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    column(&mut f, (4.0, 0.0));
    // the walls inside the 0.4 m square: a cross of two strips
    let inside = 2.0 * 0.4 * T - T * T;
    near(f.volume(a) + f.volume(b), union(&[RUN, ACROSS]) - inside * 3.0, 1e-7, "quantities");
    f.m.assert_integrity();
    f.same_in_full();
}

/// Gable walls with a column in the one that gives way, joined to it or not.
fn gables(cross: bool, joined: bool) -> (Fx, i64, i64) {
    let mut f = fx();
    let a = f.wall(if cross { RUN } else { ((0.0, 20.0), (8.0, 20.0), 0.0, 3.0) });
    let b = f.wall(ACROSS);
    f.m.set_wall_top_profile(a, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    f.m.set_wall_top_profile(b, Some(&[(0.0, 3.0), (5.0, 4.5), (10.0, 3.0)])).unwrap();
    let c = column(&mut f, (4.0, 2.5));
    if joined {
        f.m.join_geometry(("wall", b), ("col", c)).unwrap();
    }
    (f, a, b)
}

#[test]
fn a_column_in_a_crossing_gable_wall_is_taken_once() {
    // the top of the wall that gives way over the square: 4.5 - 0.3 |y|
    let square = T * T * (4.5 - 0.3 * T / 4.0);
    for joined in [false, true] {
        let ((f, a, b), (g, x, y)) = (gables(true, joined), gables(false, joined));
        near(f.volume(a), g.volume(x), 1e-7, "the higher gable stays whole");
        near(g.volume(y) - f.volume(b), square, 1e-7, "the other loses the square only");
        near(g.body(y) - f.body(b), square, 1e-6, "and so does its body");
        f.m.assert_integrity();
        f.same_in_full();
    }
}

/// A column in the shared square comes off the wall that gives way only outside the square, and
/// up to the gable, not to the height the wall was drawn with.
#[test]
fn a_column_in_the_square_under_a_gable_is_taken_once() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    f.m.set_wall_top_profile(a, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    f.m.set_wall_top_profile(b, Some(&[(0.0, 3.0), (5.0, 4.5), (10.0, 3.0)])).unwrap();
    column_up_to(&mut f, (4.0, 0.1), 6.0);
    // the column covers y from -0.1 to 0.3, the square ends at 0.1
    let (square, beside) = (T * T * (4.5 - 0.3 * T / 4.0), T * T * (4.5 - 0.3 * 0.2));
    near(f.volume(b), 10.0 * T * 3.75 - square - beside, 1e-7, "square and column once");
    f.m.assert_integrity();
    f.same_in_full();
}

#[test]
fn a_new_priority_measures_a_joined_wall_anew() {
    let run = |priority: Option<u8>| {
        let mut f = fx();
        f.m.set_wall_layer_flags(f.kind, 0, true, Some(3)).unwrap();
        let strong = f.m.add_wall_type("Other", &[LayerSpec { material: "Brick".into(), thickness: T }]).unwrap();
        f.m.set_wall_layer_flags(strong, 0, true, Some(4)).unwrap();
        let (a, b) = (f.wall(RUN), f.typed(ACROSS, strong));
        let c = column(&mut f, (4.0, 2.5));
        f.m.join_geometry(("wall", b), ("col", c)).unwrap();
        let before = (f.volume(a), f.volume(b));
        if let Some(p) = priority {
            f.m.set_wall_layer_flags(strong, 0, true, Some(p)).unwrap();
        }
        (before, (f.volume(a), f.volume(b)), f.body(b))
    };
    let (before, after, _) = run(Some(1));
    near(before.0 - after.0, T * T * 3.0, 1e-7, "the first wall gives way now");
    let mut alone = fx();
    let b = alone.wall(ACROSS);
    let c = column(&mut alone, (4.0, 2.5));
    alone.m.join_geometry(("wall", b), ("col", c)).unwrap();
    near(after.1, alone.volume(b), 1e-7, "the other is whole, less its column");
    near(run(None).1 .1, before.1, 1e-12, "nothing changed");
}

/// The wall that runs through stands on a slab: a slope of the slab changes no wall row, but what
/// the joined wall keeps.
#[test]
fn a_sloped_slab_under_the_other_wall_measures_a_joined_wall_anew() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    let slab_type = f.m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 1.0), (-1.0, 1.0)];
    let slab = f.m.add_slab(&SlabSpec { level: f.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    f.m.attach_wall_to_slab(a, WallSide::Base, slab).unwrap();
    let c = column(&mut f, (4.0, 2.5));
    f.m.join_geometry(("wall", b), ("col", c)).unwrap();
    // 10 m of wall less the column and the height both walls have at the crossing
    let kept = |shared: f64| 10.0 * T * 3.0 - 0.4 * T * 3.0 - T * T * shared;
    near(f.volume(b), kept(3.0), 1e-7, "flat slab");
    f.m.set_slab_slope(slab, Some(ddc_geom::slope::Plane { p0: v2(0.0, 0.0), gx: 0.1, gy: 0.0 })).unwrap();
    let stored = f.volume(b);
    f.m.db.execute("DELETE FROM join_cache", []).unwrap();
    crate::regen::full(&f.m.db).unwrap();
    near(stored, f.volume(b), 1e-9, "stored and measured in full");
    near(stored, kept(2.6), 1e-7, "sloped slab");
}

/// Which layer of the other wall is its core follows from the conductivity of its materials, and
/// the core ends higher under a roof than the finish.
#[test]
fn another_core_of_the_other_wall_measures_a_joined_wall_anew() {
    let mut f = fx();
    f.m.set_wall_layer_flags(f.kind, 0, true, Some(3)).unwrap();
    let layer = |name: &str, thickness: f64| LayerSpec { material: name.into(), thickness };
    let lined = f.m.add_wall_type("Lined", &[layer("Fill", 0.2), layer("Block", 0.1)]).unwrap();
    let (a, b) = (f.typed(RUN, lined), f.wall(ACROSS));
    let gable = |low: f64| [(0.0, low), (4.0, low + 0.5), (8.0, low)];
    f.m.set_wall_top_profile(a, Some(&gable(2.4))).unwrap();
    let core: String = f.m.db.query_row("SELECT top_profile FROM wall WHERE id=?1", [a], |r| r.get(0)).unwrap();
    f.m.set_wall_top_profile(a, Some(&gable(1.9))).unwrap();
    f.m.db.execute("UPDATE wall SET top_core=?1 WHERE id=?2", rusqlite::params![core, a]).unwrap();
    let c = column(&mut f, (4.0, 2.5));
    f.m.join_geometry(("wall", b), ("col", c)).unwrap();
    crate::regen::full(&f.m.db).unwrap();
    let was = f.volume(b);
    f.m.db.execute("INSERT OR IGNORE INTO material(name) VALUES ('Fill')", []).unwrap();
    f.m.db.execute("UPDATE material SET conductivity=0.03 WHERE name='Fill'", []).unwrap();
    crate::regen::full(&f.m.db).unwrap();
    let kept = f.volume(b);
    f.m.db.execute("DELETE FROM join_cache", []).unwrap();
    crate::regen::full(&f.m.db).unwrap();
    // 0.1 m less of the other wall reaches 0.5 m higher
    near(f.volume(b) - was, 0.1 * T * 0.5, 1e-7, "the thinner layer is the core now");
    near(kept, f.volume(b), 1e-9, "stored and measured in full");
}

/// The piece between three walls follows the bottom of the wall that owns it, in both figures.
#[test]
fn the_piece_between_three_walls_goes_down_with_its_wall() {
    let mut wrong = vec![];
    for low in [-0.5, 0.0, 0.5] {
        let mut f = fx();
        let ends = [(5.0, 0.0), (-3.0, 3.0), (-3.0, -3.0)];
        let walls = ends.map(|e| f.wall(((0.0, 0.0), e, 0.0, 3.0)));
        if low != 0.0 {
            for w in walls {
                let len = f.m.wall_length(w).unwrap();
                let outer = vec![(0.0, low), (len, low), (len, 3.0), (0.0, 3.0)];
                f.m.set_wall_profile(w, Some(&ddc_geom::sketch::ElevationProfile { outer, holes: vec![] })).unwrap();
            }
        }
        for w in walls {
            let want = f.foot(w) * (3.0 - low);
            if (f.volume(w) - want).abs() > 1e-7 || (f.body(w) - want).abs() > 1e-6 {
                wrong.push(format!("bottom {low}, wall {w}: {} and {}, not {want}", f.volume(w), f.body(w)));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn editing_one_wall_measures_the_others_anew() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    let far = f.wall(((20.0, 0.0), (28.0, 0.0), 0.0, 3.0));
    let before = f.rows();
    let c = f.wall(((1.0, -3.0), (7.0, 3.0), 0.0, 3.0));
    f.adds_up(&[a, b, c], union(&[RUN, ACROSS, ((1.0, -3.0), (7.0, 3.0), 0.0, 3.0)]));
    f.m.undo().unwrap();
    assert_eq!(f.rows(), before);
    near(f.volume(far), 8.0 * T * 3.0, 1e-12, "a wall far away");
    f.adds_up(&[a, b], 10.68);
}

#[test]
fn a_wall_taken_out_of_the_joints_is_not_cut() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    for end in [0, 1] {
        f.m.set_wall_join(b, end, EndPrefs { allowed: false, ..EndPrefs::default() }).unwrap();
    }
    f.adds_up(&[a, b], (8.0 + 10.0) * T * 3.0);
}

#[test]
fn stacked_walls_and_walls_that_only_meet_keep_their_figures() {
    let mut f = fx();
    let (a, b) = (f.wall(RUN), f.wall(ACROSS));
    let kind = f.kind;
    let stack = f.m.add_stack_type("S", &[(kind, Some(1.0), 0.0), (kind, None, 0.0)]).unwrap();
    f.m.set_wall_stack(b, Some(stack)).unwrap();
    near(f.volume(a), 8.0 * T * 3.0, 1e-9, "beside a stacked wall");
    // a T, a corner and one wall over another
    let mut f = fx();
    let a = f.wall(RUN);
    let tee = f.wall(((4.0, 0.0), (4.0, 5.0), 0.0, 3.0));
    let over = f.wall(((2.0, -2.0), (2.0, 2.0), 3.0, 3.0));
    near(f.volume(a), 8.0 * T * 3.0, 1e-9, "the wall of the T");
    near(f.volume(tee), (5.0 - T / 2.0) * T * 3.0, 1e-9, "the stem of the T");
    near(f.volume(over), 4.0 * T * 3.0, 1e-9, "the wall above");
}

/// Three walls from one point, angles over 90°: together they cover what the plain strips do.
const NODE: [W; 3] =
    [((0.0, 0.0), (5.0, 0.0), 0.0, 3.0), ((0.0, 0.0), (-3.0, 3.0), 0.0, 3.0), ((0.0, 0.0), (-3.0, -3.0), 0.0, 3.0)];

fn layered(f: &mut Fx) -> i64 {
    let layer = |m: &str, t| LayerSpec { material: m.into(), thickness: t };
    let t = f.m.add_wall_type("Layers", &[layer("Plaster", 0.02), layer("Brick", 0.15), layer("Plaster", 0.03)]).unwrap();
    for (pos, core, p) in [(0, false, 5), (1, true, 1), (2, false, 5)] {
        f.m.set_wall_layer_flags(t, pos, core, Some(p)).unwrap();
    }
    t
}

/// Every wall measures what its body does, all of them `want`.
fn each_as_its_body(f: &Fx, walls: &[i64], want: f64, what: &str) -> Vec<String> {
    let mut wrong = vec![];
    let sum: f64 = walls.iter().map(|&w| f.volume(w)).sum();
    if (sum - want).abs() > 1e-7 {
        wrong.push(format!("{what}: together {sum}, not {want}"));
    }
    for &w in walls {
        let (q, b) = (f.volume(w), f.body(w));
        if (q - b).abs() > 1e-6 {
            wrong.push(format!("{what}: wall {w} measures {q}, its body {b}"));
        }
    }
    wrong
}

#[test]
fn a_door_in_the_piece_between_three_walls_is_taken_from_the_wall_that_owns_it() {
    let acute: [W; 3] =
        [((0.0, 0.0), (5.0, 0.0), 0.0, 3.0), ((0.0, 0.0), (3.0, 3.0), 0.0, 3.0), ((0.0, 0.0), (0.0, 5.0), 0.0, 3.0)];
    let (c30, s30) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let mut sharp = acute;
    (sharp[1].1, sharp[2].1) = ((5.0 * c30, 5.0 * s30), (5.0 * s30, 5.0 * c30));
    let mut uneven = NODE;
    uneven[1].3 = 3.6;
    let mut wrong = vec![];
    for (name, node) in [("node", NODE), ("acute", acute), ("sharp", sharp), ("uneven", uneven)] {
        for layers in [false, true] {
            for host in 0..3 {
                for along in [0.0, 0.04] {
                    let mut f = fx();
                    let kind = if layers { layered(&mut f) } else { f.kind };
                    let ids = node.map(|w| f.typed(w, kind));
                    let before = f.rows();
                    let whole: f64 = ids.iter().map(|&w| f.volume(w)).sum();
                    if name == "node" && !layers {
                        near(whole, union(&node), 1e-7, "without a door");
                    }
                    f.m.add_opening(ids[host], &hole(along, 0.9, 0.0, 2.1)).unwrap();
                    let what = format!("{name}, layers {layers}, door in {host} at {along}");
                    wrong.extend(each_as_its_body(&f, &ids, whole - 0.9 * 2.1 * T, &what));
                    f.m.assert_integrity();
                    f.same_in_full();
                    f.m.undo().unwrap();
                    assert_eq!(f.rows(), before, "{what}: undone");
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn doors_of_two_walls_in_the_piece_between_three_are_taken_once() {
    let mut f = fx();
    let ids = NODE.map(|w| f.wall(w));
    f.m.add_opening(ids[1], &hole(0.0, 0.9, 0.0, 2.1)).unwrap();
    f.m.add_opening(ids[2], &hole(0.0, 0.8, 0.5, 2.0)).unwrap();
    let cut = |w: W, width: f64| {
        let d = v2(w.1 .0, w.1 .1) * (width / v2(w.1 .0, w.1 .1).len());
        ring(((0.0, 0.0), (d.x, d.y), 0.0, 0.0), T)
    };
    let both = area(&clip_convex(&cut(NODE[1], 0.9), &cut(NODE[2], 0.8))).abs() * (2.1 - 0.5);
    assert!(both > 1e-3);
    let want = union(&NODE) - T * (0.9 * 2.1 + 0.8 * 2.0) + both;
    let wrong = each_as_its_body(&f, &ids, want, "two doors");
    assert!(wrong.is_empty(), "{wrong:#?}");
    f.same_in_full();
}

#[test]
fn a_door_in_the_piece_between_three_walls_follows_their_tops() {
    let mut wrong = vec![];
    for host in 0..3 {
        let mut f = fx();
        let kind = layered(&mut f);
        let ids = NODE.map(|w| f.typed(w, kind));
        for (k, &w) in ids.iter().enumerate() {
            let len = f.m.wall_length(w).unwrap();
            f.m.set_wall_top_profile(w, Some(&[(0.0, 2.6 + 0.1 * k as f64), (len, 3.4)])).unwrap();
        }
        let whole: f64 = ids.iter().map(|&w| f.volume(w)).sum();
        f.m.add_opening(ids[host], &hole(0.0, 0.9, 0.0, 2.1)).unwrap();
        wrong.extend(each_as_its_body(&f, &ids, whole - 0.9 * 2.1 * T, &format!("door in {host}")));
        f.same_in_full();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_column_in_the_piece_between_three_walls_is_taken_out() {
    let square = vec![v2(-0.2, -0.2), v2(0.2, -0.2), v2(0.2, 0.2), v2(-0.2, 0.2)];
    let mut inside = 0.0;
    for set in 1..8usize {
        let on = (0..3).filter(|i| set >> i & 1 == 1);
        let r = on.fold(square.clone(), |r, i| clip_convex(&r, &ring(NODE[i], T)));
        if r.len() >= 3 {
            inside += area(&r).abs() * if set.count_ones() % 2 == 1 { 1.0 } else { -1.0 };
        }
    }
    let mut wrong = vec![];
    for layers in [false, true] {
        let mut f = fx();
        let kind = if layers { layered(&mut f) } else { f.kind };
        let ids = NODE.map(|w| f.typed(w, kind));
        let before = f.rows();
        column(&mut f, (0.0, 0.0));
        let sum: f64 = ids.iter().map(|&w| f.volume(w)).sum();
        let want = union(&NODE) - inside * 3.0;
        if (sum - want).abs() > 1e-7 {
            wrong.push(format!("layers {layers}: {sum}, not {want}"));
        }
        f.m.assert_integrity();
        f.same_in_full();
        f.m.undo().unwrap();
        assert_eq!(f.rows(), before);
        // a column and a door of another wall that share the piece
        f.m.add_opening(ids[1], &hole(0.0, 0.9, 0.0, 2.1)).unwrap();
        let open: f64 = ids.iter().map(|&w| f.volume(w)).sum();
        column_up_to(&mut f, (0.0, 0.0), 3.0);
        let less = open - ids.iter().map(|&w| f.volume(w)).sum::<f64>();
        if !(less > 0.0 && less < inside * 3.0 + 1e-9) {
            wrong.push(format!("layers {layers}: the column takes {less} beside a door"));
        }
        f.same_in_full();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
