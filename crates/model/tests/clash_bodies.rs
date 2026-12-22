// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The clash check on every category that has a body: a brace through a beam is found, one that
//! ends on the beam is joined and is not, a column through a footing is found.

use ddc_geom::math::{v2, v3, V3};
use ddc_geom::member::Shape;
use ddc_geom::mep::clash::Body as Solid;
use ddc_geom::mep::{Domain, Section, Shape as MepShape, SystemKind};
use ddc_model::links::{clash_deep, Body};
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, ClashParams, ClashSide, ColumnSpec, CompSpec, Error, FootingSpec, FootingStep, LayerSpec, Model, RoofKind,
    RoofSpec, RunSpec, SlabSpec, StripFootingSpec, WallSpec, CLASH_CATS,
};

fn pair(a: &str, b: &str) -> ClashParams {
    ClashParams { a: ClashSide::cats(&[a]), b: ClashSide::cats(&[b]), tolerance: 0.0, clearance: false }
}

#[test]
fn a_brace_through_a_beam_is_a_clash_and_one_that_ends_on_it_is_a_joint() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("IPE 200", &Shape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355").unwrap();
    let beam = m
        .add_beams(&[BeamSpec {
            top_level: None,
            level: l0,
            member_type: t,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
        }])
        .unwrap()[0];
    let brace = |a: (f64, f64, f64), b: (f64, f64, f64)| BraceSpec { level: l0, member_type: t, a, b, start: None, end: None, rotation: 0.0 };
    // one runs through the beam at mid span, one ends on its axis
    let ids = m.add_braces(&[brace((3.0, -1.5, 1.0), (3.0, 1.5, 5.0)), brace((4.0, 0.0, 3.0), (4.0, 2.0, 1.0))]).unwrap();
    let hits = m.clash_find(&pair("brace", "beam")).unwrap();
    let found: Vec<_> = hits.iter().map(|h| (h.a.clone(), h.b.clone())).collect();
    assert_eq!(found, vec![(("beam".to_string(), beam), ("brace".to_string(), ids[0]))], "{hits:?}");
    // the same hit from the other side, and by the name of the category the person picks
    assert_eq!(m.clash_find(&pair("beam", "brace")).unwrap().len(), 1);
}

#[test]
fn a_column_through_a_footing_is_a_clash() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("HEA 200", &Shape::I { h: 0.19, b: 0.2, tw: 0.0065, tf: 0.01 }, "S355").unwrap();
    let col = m
        .add_columns(&[ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }])
        .unwrap()[0];
    let pad = m
        .add_footing(&FootingSpec {
            level: l0,
            column: None,
            at: (0.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
            top_offset: 1.0,
            material: "concrete".into(),
        })
        .unwrap();
    let hits = m.clash_find(&pair("footing", "column")).unwrap();
    let found: Vec<_> = hits.iter().map(|h| (h.a.clone(), h.b.clone())).collect();
    assert_eq!(found, vec![(("column".to_string(), col), ("footing".to_string(), pad))], "{hits:?}");
}

fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
    let pos = (0..8)
        .map(|k| [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }])
        .collect();
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let tri = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    Body { pos, tri }
}

/// Bodies that only touch face to face (a column on its footing, a stair or a family on a slab, a
/// roof on a wall top, a railing on a stair) are no clash; ones that go into each other are.
#[test]
fn touching_bodies_are_no_clash_and_penetrating_ones_are() {
    let slab = cuboid([0.0, 0.0, -0.2], [4.0, 4.0, 0.0]);
    // standing on it, flush; with a tolerance gap; a corner column inside the footprint
    for lo in [0.0, 0.0005, -0.0005] {
        let on = cuboid([1.0, 1.0, lo], [1.3, 1.3, 3.0]);
        assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&on), 0.001, 1).is_empty(), "lo {lo}");
    }
    // side by side sharing a face (a roof slab on the wall top is the same contact turned)
    let wall = cuboid([4.0, 0.0, 0.0], [4.2, 4.0, 3.0]);
    assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&wall), 0.001, 1).is_empty());
    // a body that is rotated 45 degrees, resting on the slab with an edge on its plane
    let k = std::f64::consts::FRAC_1_SQRT_2 * 0.5;
    let tilt = Body {
        pos: vec![[2.0, 2.0 - k, 0.0], [2.0 + k, 2.0, 0.0], [2.0, 2.0 + k, 0.0], [2.0 - k, 2.0, 0.0], [2.0, 2.0, 1.0]],
        tri: vec![[0, 2, 1], [0, 3, 2], [0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
    };
    assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&tilt), 0.001, 1).is_empty());
    // a real penetration of 5 cm and one through it
    for lo in [-0.05, -1.0] {
        let into = cuboid([1.0, 1.0, lo], [1.3, 1.3, 3.0]);
        assert_eq!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&into), 0.001, 1).len(), 1, "lo {lo}");
    }
    // one body wholly inside another
    let inner = cuboid([1.0, 1.0, -0.15], [1.3, 1.3, -0.05]);
    assert_eq!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&inner), 0.001, 1).len(), 1);
}

fn pad(level: i64, at: (f64, f64), rotation: f64, top_offset: f64) -> FootingSpec {
    FootingSpec {
        level,
        column: None,
        at,
        rotation,
        round: false,
        steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
        top_offset,
        material: "concrete".into(),
    }
}

/// Standing on the footing, or half a millimetre into it, is contact; 5 mm is a clash. Beside a
/// footing turned 45 degrees the column is free, though the box of the footing holds it.
#[test]
fn a_column_standing_on_its_footing_is_no_clash() {
    for (at, rotation, top, want) in
        [((0.0, 0.0), 0.0, 0.0, 0), ((0.0, 0.0), 0.0, 0.0005, 0), ((0.0, 0.0), 0.0, 0.005, 1), ((0.55, 0.55), std::f64::consts::FRAC_PI_4, 0.3, 0)]
    {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let t = m.add_member_type("HEA 200", &Shape::I { h: 0.19, b: 0.2, tw: 0.0065, tf: 0.01 }, "S355").unwrap();
        m.add_columns(&[ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }]).unwrap();
        m.add_footing(&pad(l0, at, rotation, top)).unwrap();
        let hits = m.clash_find(&pair("footing", "column")).unwrap();
        assert_eq!(hits.len(), want, "footing at {at:?}, top {top}: {hits:?}");
    }
}

/// A beam at 45 degrees in plan fills a corner of its box only: a brace in the free corner is no
/// clash, one through the beam is.
#[test]
fn a_brace_beside_a_diagonal_beam_is_no_clash() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("IPE 200", &Shape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355").unwrap();
    let beam = BeamSpec {
        top_level: None,
        level: l0,
        member_type: t,
        a: (0.0, 0.0, 3.0),
        b: (4.0, 4.0, 3.0),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    m.add_beams(&[beam]).unwrap();
    let brace = |a: (f64, f64, f64), b: (f64, f64, f64)| BraceSpec { level: l0, member_type: t, a, b, start: None, end: None, rotation: 0.0 };
    m.add_braces(&[brace((3.3, 0.5, 2.0), (3.6, 0.5, 4.0))]).unwrap();
    assert!(m.clash_find(&pair("brace", "beam")).unwrap().is_empty());
    let through = m.add_braces(&[brace((1.0, 3.0, 1.0), (3.0, 1.0, 5.0))]).unwrap()[0];
    let hits = m.clash_find(&pair("brace", "beam")).unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].b, ("brace".to_string(), through));
}

/// Walls under their own roof follow it: no clash, though across the slope one face of an eave
/// wall stands above the underside. A wall that goes up into the roof stays a clash.
#[test]
fn walls_under_their_roof_are_no_clash_and_one_that_goes_into_it_is() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.3)]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let walls: Vec<i64> = (0..4)
        .map(|i| {
            m.add_wall(&WallSpec { a: ring[i], b: ring[(i + 1) % 4], level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
        })
        .collect();
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    for &w in &walls {
        assert_eq!(m.wall_top_roof(w).unwrap(), Some(roof), "wall {w} follows the roof");
    }
    let hits = m.clash_find(&pair("wall", "roof")).unwrap();
    assert!(hits.is_empty(), "{hits:?}");
    // still attached, but 40 cm too high
    let top = m.wall_top_profile(walls[0]).unwrap().unwrap()[0].1 + 0.4;
    m.sql().execute("UPDATE wall SET top_profile=?2 WHERE id=?1", (walls[0], format!("0 {top};10 {top}"))).unwrap();
    let hits = m.clash_find(&pair("wall", "roof")).unwrap();
    let found: Vec<_> = hits.iter().map(|h| h.b.clone()).collect();
    assert_eq!(found, vec![("wall".to_string(), walls[0])], "{hits:?}");
}

/// Between the legs of a table is empty space: a body there is not in the table, whatever the
/// middle of its vertices says. A body in the table top is, and so is a table in a block.
#[test]
fn a_body_in_the_hollow_of_another_is_no_clash() {
    let mut table = cuboid([0.0, 0.0, 0.7], [2.0, 1.0, 0.75]);
    for (x, y) in [(0.0, 0.0), (1.9, 0.0), (0.0, 0.9), (1.9, 0.9)] {
        let leg = cuboid([x, y, 0.0], [x + 0.1, y + 0.1, 0.69]);
        let n = table.pos.len() as u32;
        table.pos.extend(leg.pos);
        table.tri.extend(leg.tri.iter().map(|t| t.map(|i| i + n)));
    }
    let deep = |a: &Body, b: &Body| clash_deep(std::slice::from_ref(a), std::slice::from_ref(b), 0.001, 1).len();
    let between = cuboid([0.9, 0.4, 0.2], [1.1, 0.6, 0.6]);
    assert_eq!((deep(&table, &between), deep(&between, &table)), (0, 0));
    let within = cuboid([0.9, 0.4, 0.71], [1.1, 0.6, 0.74]);
    assert_eq!((deep(&table, &within), deep(&within, &table)), (1, 1));
    let block = cuboid([-1.0, -1.0, -1.0], [3.0, 2.0, 2.0]);
    assert_eq!((deep(&table, &block), deep(&block, &table)), (1, 1));
    // the same body twice
    assert_eq!(deep(&block, &block.clone()), 1);
}

/// A part of a body that lies wholly in another is found though the other parts stick out of it;
/// a part in its hollow is free.
#[test]
fn a_part_inside_another_body_is_a_clash_though_the_rest_sticks_out() {
    let with = |mut a: Body, b: Body| {
        let n = a.pos.len() as u32;
        a.pos.extend(b.pos);
        a.tri.extend(b.tri.iter().map(|t| t.map(|i| i + n)));
        a
    };
    let one = std::slice::from_ref;
    let deep = |a: &Body, b: &Body| {
        let there = clash_deep(one(a), one(b), 0.001, 9);
        assert_eq!(there.len(), clash_deep(one(b), one(a), 0.001, 9).len(), "from the other side");
        there.first().map(|h| (h.min, h.max))
    };
    let block = cuboid([0.0; 3], [1.0; 3]);
    let anchor = cuboid([0.4, 0.4, 0.4], [0.6, 0.6, 0.6]);
    // the head stands above the block and reaches past its side
    let head = cuboid([0.4, 0.4, 1.5], [3.0, 0.6, 1.7]);
    assert_eq!(deep(&with(head.clone(), anchor.clone()), &block), Some(([0.4; 3], [0.6; 3])));
    assert_eq!(deep(&with(anchor.clone(), head.clone()), &block), Some(([0.4; 3], [0.6; 3])));
    // each corner of each triangle on its own, as a drawn mesh has them
    let loose = |b: &Body| Body {
        pos: b.tri.iter().flatten().map(|&i| b.pos[i as usize]).collect(),
        tri: (0..b.tri.len() as u32).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect(),
    };
    assert!(deep(&loose(&with(head.clone(), anchor.clone())), &block).is_some());
    // a block with a cavity: free in it, not in its wall
    let mut cavity = cuboid([0.2; 3], [0.8; 3]);
    cavity.tri.iter_mut().for_each(|t| t.swap(1, 2));
    let hollow = with(block.clone(), cavity);
    assert_eq!(deep(&with(head.clone(), anchor), &hollow), None);
    assert!(deep(&with(head, cuboid([0.05, 0.4, 0.4], [0.15, 0.6, 0.6])), &hollow).is_some());
}

/// Equal bodies shifted along each other have all their long faces flush, so no edge goes through
/// a face; the shared part is a clash all the same. End to end they only touch.
#[test]
fn flush_bodies_that_overlap_are_a_clash() {
    let bar = |from: f64, to: f64| cuboid([from, 0.0, 0.0], [to, 0.3, 0.3]);
    let turned = |mut b: Body| {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        b.pos.iter_mut().for_each(|p| *p = [k * (p[0] - p[1]), k * (p[0] + p[1]), p[2]]);
        b
    };
    let count = |a: &Body, b: &Body| clash_deep(std::slice::from_ref(a), std::slice::from_ref(b), 0.001, 9).len();
    for (from, want) in [(4.0, 1), (5.9, 1), (6.0, 0), (5.9995, 0)] {
        let (a, b) = (bar(0.0, 6.0), bar(from, 10.0));
        assert_eq!(count(&a, &b), want, "from {from}");
        assert_eq!(count(&turned(a), &turned(b)), want, "turned, from {from}");
    }
    // half a millimetre narrower one way and wider the other: every edge misses every face
    let snug = |from: f64| cuboid([from, 0.0005, -0.0005], [10.0, 0.2995, 0.3005]);
    for (from, want) in [(4.0, 1), (6.0, 0)] {
        assert_eq!(count(&bar(0.0, 6.0), &snug(from)), want, "snug, from {from}");
        assert_eq!(count(&turned(bar(0.0, 6.0)), &turned(snug(from))), want, "snug and turned, from {from}");
    }
    // side by side, half a millimetre into each other
    let beside = cuboid([0.0, 0.2995, 0.0], [6.0, 0.6, 0.3]);
    assert_eq!(count(&turned(bar(0.0, 6.0)), &turned(beside)), 0);
}

/// Strips of equal depth on one level are joined in plan; laid along each other they stay a
/// clash, also where the joint trims them apart. Real nodes are none.
#[test]
fn equal_strips_along_each_other_are_a_clash() {
    for (name, a, b, want) in [
        ("same", (0.0, 0.0), (6.0, 0.0), 1),
        ("reversed", (6.0, 0.0), (0.0, 0.0), 1),
        ("aside", (1.0, 0.1), (5.0, 0.1), 1),
        ("half over", (4.0, 0.0), (10.0, 0.0), 1),
        ("within", (1.0, 0.0), (5.0, 0.0), 1),
        ("nearly parallel", (1.0, -0.1), (5.0, 0.1), 1),
        ("from one node", (0.0, 0.0), (6.0, 0.8), 1),
        ("from the axis", (1.0, 0.0), (5.0, 0.5), 1),
        ("beside", (0.0, 0.6), (6.0, 0.6), 0),
        ("continued", (6.0, 0.0), (10.0, 0.0), 0),
        ("L", (6.0, 0.0), (6.0, 4.0), 0),
        ("T", (3.0, 0.0), (3.0, 4.0), 0),
        ("X", (3.0, -2.0), (3.0, 2.0), 0),
    ] {
        for angle in [0.0f64, 0.6] {
            let at = |p: (f64, f64)| (p.0 * angle.cos() - p.1 * angle.sin(), p.0 * angle.sin() + p.1 * angle.cos());
            let mut m = Model::open(":memory:").unwrap();
            let l0 = m.add_level("L0", 1.5).unwrap();
            let base = StripFootingSpec { a: at((0.0, 0.0)), b: at((6.0, 0.0)), ..strip(l0) };
            m.add_strip_footings(&[base.clone(), StripFootingSpec { a: at(a), b: at(b), ..base }]).unwrap();
            let hits = m.clash_find(&pair("footing", "footing")).unwrap();
            assert_eq!(hits.len(), want, "{name} at {angle}: {hits:?}");
            for h in hits {
                assert!(h.lo[2] > 1.09 && h.hi[2] < 1.51, "{name} at {angle}: {h:?}");
            }
        }
    }
}

fn i_beam(m: &mut Model, level: i64, a: (f64, f64, f64), b: (f64, f64, f64), bulge: f64) -> i64 {
    let t = m.add_member_type(&format!("IPE 200 {a:?} {b:?}"), &Shape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355").unwrap();
    let beam = BeamSpec {
        top_level: None,
        level,
        member_type: t,
        a,
        b,
        bulge,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    m.add_beams(&[beam]).unwrap()[0]
}

/// A 100 mm pipe between two points.
fn pipe_at(m: &mut Model, level: i64, a: (f64, f64, f64), b: (f64, f64, f64)) -> i64 {
    let sys = m.add_mep_system(&format!("CW {a:?}"), SystemKind::ColdWater).unwrap();
    let s = Section::new(Domain::Pipe, MepShape::Round { d: 0.1 });
    m.add_mep_run(&RunSpec::new(sys, level, s, vec![a, b])).unwrap()
}

/// Beside a beam at 45 degrees in plan a pipe, a wall, a slab and a column are free, though all
/// are in its box; in its way each one is a clash.
#[test]
fn what_stands_beside_a_diagonal_beam_is_no_clash() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    i_beam(&mut m, l0, (0.0, 0.0, 3.0), (4.0, 4.0, 3.0), 0.0);
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let st = m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.4 }]).unwrap();
    let ct = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    // the middle of each element along the line across the beam: 0 is the beam itself
    let mut place = |d: f64| {
        let (x, y) = (2.0 + d, 2.0 - d);
        pipe_at(&mut m, l0, (x, y, 2.0), (x, y, 4.0));
        m.add_wall(&WallSpec { a: (x - 0.3, y - 0.3), b: (x + 0.3, y + 0.3), level: l0, base_offset: 0.0, height: 4.0, wall_type: wt, offset0: None }).unwrap();
        let ring = vec![(x - 0.2, y - 0.2), (x + 0.2, y - 0.2), (x + 0.2, y + 0.2), (x - 0.2, y + 0.2)];
        m.add_slab(&SlabSpec { level: l0, slab_type: st, offset: 3.1, outer: ring, holes: vec![] }).unwrap();
        m.add_columns(&[ColumnSpec { level: l0, top_level: None, member_type: ct, structural: true, at: (x, y), base_offset: 0.0, top_offset: 4.0, rotation: 0.3, top_at: None }]).unwrap();
        ["pipe", "wall", "slab", "column"].map(|k| m.clash_find(&pair(k, "beam")).unwrap().len())
    };
    assert_eq!(place(1.2), [0; 4]);
    assert_eq!(place(-1.2), [0; 4]);
    assert_eq!(place(0.0), [1; 4]);
}

/// Two diagonal beams side by side are free, two that cross are not; under the high end of a
/// raking beam and between an arc and its chord there is room.
#[test]
fn beams_are_compared_by_their_shape() {
    let new = || {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        (m, l0)
    };
    let count = |m: &Model, a: &str| m.clash_find(&pair(a, "beam")).unwrap().len();
    let (mut m, l0) = new();
    i_beam(&mut m, l0, (0.0, 0.0, 3.0), (4.0, 4.0, 3.0), 0.0);
    i_beam(&mut m, l0, (1.0, 0.0, 3.0), (5.0, 4.0, 3.0), 0.0);
    assert_eq!(count(&m, "beam"), 0);
    i_beam(&mut m, l0, (1.6, 0.9, 3.0), (0.9, 1.6, 3.0), 0.0);
    assert_eq!(count(&m, "beam"), 1);

    let (mut m, l0) = new();
    i_beam(&mut m, l0, (0.0, 0.0, 1.0), (4.0, 3.0, 4.0), 0.0);
    let across = |m: &mut Model, s: f64, z: f64| {
        let (x, y) = (4.0 * s, 3.0 * s);
        pipe_at(m, l0, (x - 0.6, y + 0.8, z), (x + 0.6, y - 0.8, z))
    };
    across(&mut m, 0.8, 1.5);
    across(&mut m, 0.2, 3.5);
    assert_eq!(count(&m, "pipe"), 0);
    // 5 cm under the axis: inside the beam wherever its section hangs on it
    for s in [0.1, 0.35, 0.6, 0.9] {
        across(&mut m, s, 1.0 + 3.0 * s - 0.05);
    }
    assert_eq!(count(&m, "pipe"), 4);

    let (mut m, l0) = new();
    i_beam(&mut m, l0, (0.0, 0.0, 3.0), (6.0, 0.0, 3.0), 0.5);
    let upright = |m: &mut Model, y: f64| pipe_at(m, l0, (3.0, y, 2.0), (3.0, y, 4.0));
    for y in [-0.6, 0.6] {
        upright(&mut m, y);
    }
    assert_eq!(count(&m, "pipe"), 0);
    // the arc rises half its half-chord to one side
    for y in [-1.5, 1.5] {
        upright(&mut m, y);
    }
    assert_eq!(count(&m, "pipe"), 1);
}

/// Strips that meet or cross are one body in concrete, whatever their depths; one laid along
/// another is a clash.
#[test]
fn strips_that_meet_or_cross_are_no_clash() {
    for (name, a, b, want) in [
        ("L", (6.0, 0.0), (6.0, 4.0), 0),
        ("T", (3.0, 0.0), (3.0, 4.0), 0),
        ("X", (3.0, -2.0), (3.0, 2.0), 0),
        ("along", (1.0, 0.1), (5.0, 0.1), 1),
    ] {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        m.add_strip_footings(&[strip(l0), StripFootingSpec { a, b, depth: 0.8, ..strip(l0) }]).unwrap();
        let hits = m.clash_find(&pair("footing", "footing")).unwrap();
        assert_eq!(hits.len(), want, "{name}: {hits:?}");
    }
}

fn brace_rows(m: &mut Model, level: i64, n: usize) {
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let all: Vec<BraceSpec> = (0..n)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 2.0, 5.0 + (i / 100) as f64 * 3.0);
            BraceSpec { level, member_type: t, a: (x, y, 0.0), b: (x, y + 2.0, 2.0), start: None, end: None, rotation: 0.0 }
        })
        .collect();
    m.add_braces(&all).unwrap();
}

/// One footing against many braces counts the braces, and a stop is heard among the pairs of one
/// element, not only between two elements.
#[test]
fn a_check_counts_its_larger_side_and_stops_within_an_element() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    brace_rows(&mut m, l0, 300);
    for p in [pair("footing", "brace"), pair("brace", "footing")] {
        let totals = std::cell::RefCell::new(std::collections::BTreeSet::new());
        m.clash_input(&p).unwrap().run(&|_, n| {
            totals.borrow_mut().insert(n);
            true
        });
        assert_eq!(totals.into_inner().into_iter().collect::<Vec<_>>(), [300]);
    }

    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    for k in 0..100 {
        m.add_footing(&pad(l0, (k as f64 * 0.005, 0.0), 0.0, 0.0)).unwrap();
    }
    let at = std::cell::RefCell::new(vec![]);
    m.clash_input(&pair("footing", "footing")).unwrap().run(&|i, _| {
        at.borrow_mut().push(i);
        at.borrow().len() < 2
    });
    assert_eq!(at.into_inner()[..2], [0, 0], "asked again before the second element");
}

/// Building the bodies tells how far it is and ends at the stop of its thread.
#[test]
fn building_the_bodies_is_told_and_can_be_stopped() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    brace_rows(&mut m, l0, 20);
    let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let tok = ddc_geom::cancel::Token::new();
    let (log, stop) = (told.clone(), tok.clone());
    let f: ddc_model::TickFn = std::sync::Arc::new(move |kind, done, total| {
        log.lock().unwrap().push((kind, done, total));
        if done == 5 {
            stop.cancel();
        }
    });
    let r = ddc_model::with_ticks(f, || ddc_geom::cancel::scope(&tok, || m.clash_input(&pair("brace", "brace"))));
    assert!(matches!(r, Err(Error::Cancelled)));
    let told = told.lock().unwrap().clone();
    assert_eq!((told.first(), told.last()), (Some(&("clash", 0, 20)), Some(&("clash", 5, 20))));
}

/// A family is tested by its real body: a column under a table top, between its legs, is no clash
/// (the box of the table holds it); one that goes up through the top is.
#[test]
fn a_family_is_tested_by_its_body_not_by_its_box() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let fam = m.load_library_family("Table").unwrap();
    let ty = m.comp_type_id(fam, "1600x800").unwrap().unwrap();
    m.add_component(&CompSpec::at(l0, ty, 0.0, 0.0)).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let col = |top: f64| ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: top, rotation: 0.0, top_at: None };
    let c = m.add_columns(&[col(0.5)]).unwrap()[0];
    assert!(m.clash_find(&pair("comp", "column")).unwrap().is_empty());
    m.delete_column(c).unwrap();
    m.add_columns(&[col(1.2)]).unwrap();
    assert_eq!(m.clash_find(&pair("comp", "column")).unwrap().len(), 1);
}

fn strip(level: i64) -> StripFootingSpec {
    StripFootingSpec {
        level,
        wall: None,
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.4,
        ecc: 0.0,
        top_offset: 0.0,
        material: "concrete".into(),
    }
}

/// A pipe across the strip at depth `z`, 100 mm.
fn pipe(m: &mut Model, level: i64, z: f64) -> i64 {
    let sys = m.add_mep_system(&format!("CW {z}"), SystemKind::ColdWater).unwrap();
    let s = Section::new(Domain::Pipe, MepShape::Round { d: 0.1 });
    m.add_mep_run(&RunSpec::new(sys, level, s, vec![(3.0, -2.0, z), (3.0, 2.0, z)])).unwrap()
}

/// A surface that goes through an opening does not touch the body; beside the opening it does.
#[test]
fn a_surface_through_an_opening_is_no_clash() {
    let sq = |a: f64, b: f64| vec![v2(a, a), v2(b, a), v2(b, b), v2(a, b)];
    let slab = Solid::prism_with_holes(&sq(0.0, 4.0), &[sq(1.0, 3.0)], -0.2, 0.0);
    let tris = |b: &Body| -> Vec<[V3; 3]> {
        b.tri.iter().map(|t| t.map(|i| v3(b.pos[i as usize][0], b.pos[i as usize][1], b.pos[i as usize][2]))).collect()
    };
    // free in the opening, and flush with all four sides of it
    for (a, b) in [(1.5, 2.5), (1.0, 3.0)] {
        let through = cuboid([a, a, -1.0], [b, b, 1.0]);
        assert_eq!(slab.surface_inside(&tris(&through), 0.001), None, "{a}..{b}");
    }
    // 10 cm into the edge of the opening
    let hit = slab.surface_inside(&tris(&cuboid([0.9, 1.5, -1.0], [2.0, 2.5, 1.0])), 0.001).expect("a clash");
    assert!((hit.min.x - 0.9).abs() < 1e-6 && (hit.max.x - 1.0).abs() < 0.002, "{hit:?}");
    // a slab thinner than the tolerance is still gone through
    let plain = Solid::prism_with_holes(&sq(0.0, 4.0), &[], -0.2, 0.0);
    assert!(plain.surface_inside(&tris(&cuboid([1.5, 1.5, -1.0], [2.5, 2.5, 1.0])), 0.5).is_some());
}

/// The clearance is in the section of the run already: a gap below it is found, one above is not.
#[test]
fn a_clearance_is_kept_from_a_footing() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    // the underside of the strip is at -0.4: the pipe is 30 mm below it
    let p = pipe(&mut m, l0, -0.48);
    let find = |m: &Model, tolerance: f64| {
        m.clash_find(&ClashParams { tolerance, clearance: true, ..pair("pipe", "footing") }).unwrap()
    };
    assert!(m.clash_find(&pair("pipe", "footing")).unwrap().is_empty());
    let hits = find(&m, 0.05);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].a == ("pipe".to_string(), p) || hits[0].b == ("pipe".to_string(), p));
    assert!(find(&m, 0.02).is_empty());
}

#[test]
fn a_level_filter_and_the_group_of_a_strip_footing_find_the_same_pair() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    pipe(&mut m, l0, -0.2);
    let on = |level: i64| {
        let mut p = pair("pipe", "footing");
        p.b.level = Some(level);
        p
    };
    let hits = m.clash_find(&on(l0)).unwrap();
    assert_eq!(hits.len(), 1);
    // the box is the crossing itself: 0.6 m along the pipe, its diameter across
    let d = [0, 1, 2].map(|k| hits[0].hi[k] - hits[0].lo[k]);
    assert!((d[1] - 0.6).abs() < 0.01 && d[0] < 0.12 && d[0] > 0.08 && d[2] > 0.08, "{d:?}");
    assert!(m.clash_find(&on(l1)).unwrap().is_empty());
    let key = m.clash_group_key(&hits[0].a, &hits[0].b).unwrap();
    assert_eq!(m.clash_group_hits(&key).unwrap().len(), 1);
}

/// The status of a pair goes with its brace and comes back with undo.
#[test]
fn deleting_a_brace_takes_its_pairs_and_undo_brings_them_back() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let b = m
        .add_braces(&[BraceSpec { level: l0, member_type: t, a: (2.0, -2.0, -1.2), b: (2.0, 2.0, 0.8), start: None, end: None, rotation: 0.0 }])
        .unwrap()[0];
    let p = pair("brace", "footing");
    let hits = m.clash_find(&p).unwrap();
    assert_eq!(hits.len(), 1);
    m.clash_merge(&p.test_key(), &hits).unwrap();
    m.delete_struct("brace", b).unwrap();
    assert!(m.clash_items().unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.clash_items().unwrap().len(), 1);
}

/// Extents of a footing by its kind and by its table; an empty model has no pairs.
#[test]
fn bounds_of_footings_and_an_empty_model() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    assert!(m.clash_find(&ClashParams { a: ClashSide::cats(&CLASH_CATS), b: ClashSide::cats(&CLASH_CATS), ..Default::default() }).unwrap().is_empty());
    let id = m.add_strip_footings(&[strip(l0)]).unwrap()[0];
    let b = m.clash_element_bounds(&[("strip_footing".to_string(), id), ("strip_footing".to_string(), id + 1)]).unwrap();
    let have = b[0].expect("a body");
    assert!((have.min.z + 0.4).abs() < 1e-6 && have.max.z.abs() < 1e-6, "{have:?}");
    assert_eq!(b[1], None);
}

/// Ten thousand braces side by side: every one is checked, none touches another, and the check
/// stops when it is told to.
#[test]
fn ten_thousand_braces_are_checked_and_can_be_cancelled() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let all: Vec<BraceSpec> = (0..10_000)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 2.0, 5.0 + (i / 100) as f64 * 3.0);
            BraceSpec { level: l0, member_type: t, a: (x, y, 0.0), b: (x, y + 2.0, 2.0), start: None, end: None, rotation: 0.0 }
        })
        .collect();
    m.add_braces(&all).unwrap();
    let input = m.clash_input(&pair("brace", "brace")).unwrap();
    assert_eq!(input.len(), 10_000);
    assert!(input.run(&|_, _| true).is_empty());
    let asked = std::cell::Cell::new(0);
    input.run(&|_, _| {
        asked.set(asked.get() + 1);
        asked.get() < 5
    });
    assert!(asked.get() <= 6, "{}", asked.get());
}
