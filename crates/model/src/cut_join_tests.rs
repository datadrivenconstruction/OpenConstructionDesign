// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::LineClass;

fn cut(table: &'static str, element: i64, material: &str, b: [f64; 4]) -> ViewPrim {
    let rings = vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])];
    ViewPrim::SectionCut { table, element, material: material.into(), rings, holes: vec![] }
}

fn edge(table: &'static str, element: i64, a: P, b: P) -> ViewPrim {
    ViewPrim::Edge { table, element, class: LineClass::Projection, a, b }
}

fn regions(j: &Joined) -> Vec<Region> {
    read(&j.prims)
}

/// Area of element `e` of `table`, and of all of its `material`.
fn face(j: &Joined, table: &str, e: i64, material: &str) -> f64 {
    regions(j).iter().filter(|r| r.table == table && r.element == e && r.material == material).map(|r| size(&r.rings)).sum()
}

/// No point of the drawing belongs to two parts: sampled on a fine grid.
fn shared(j: &Joined, b: [f64; 4]) -> usize {
    let rs = regions(j);
    let n = 200;
    let at = |k: usize, lo: f64, hi: f64| lo + (hi - lo) * (k as f64 + 0.37) / n as f64;
    (0..n * n)
        .filter(|k| {
            let p = v2(at(k % n, b[0], b[2]), at(k / n, b[1], b[3]));
            rs.iter().filter(|r| r.holds(p)).count() > 1
        })
        .count()
}

fn length(j: &Joined, kind: CutEdge) -> f64 {
    let lines = j.lines.iter().flatten().filter(|l| l.kind == kind);
    lines
        .map(|l| {
            let n = l.pts.len();
            let m = if l.closed { n } else { n - 1 };
            (0..m).map(|i| (l.pts[(i + 1) % n].0 - l.pts[i].0).hypot(l.pts[(i + 1) % n].1 - l.pts[i].1)).sum::<f64>()
        })
        .sum()
}

/// Length of the lines of `j` that run over another line of `j`.
fn doubled(j: &Joined) -> f64 {
    let segs: Vec<(P, P)> = j
        .lines
        .iter()
        .flatten()
        .flat_map(|l| {
            let n = l.pts.len();
            (0..if l.closed { n } else { n - 1 }).map(move |i| (l.pts[i], l.pts[(i + 1) % n]))
        })
        .collect();
    let mut sum = 0.0;
    for (i, a) in segs.iter().enumerate() {
        for b in &segs[..i] {
            let (p, d) = (v2(a.0 .0, a.0 .1), v2(a.1 .0 - a.0 .0, a.1 .1 - a.0 .1));
            let at = |q: P| ((v2(q.0, q.1) - p).dot(d) / d.dot(d), d.cross(v2(q.0, q.1) - p).abs() / d.len());
            let (s, e) = (at(b.0), at(b.1));
            if s.1 < 1e-6 && e.1 < 1e-6 {
                sum += (s.0.max(e.0).min(1.0) - s.0.min(e.0).max(0.0)).max(0.0) * d.len();
            }
        }
    }
    sum
}

/// A floor of concrete with a screed, let into a brick wall with plaster on both sides.
fn floor_in_wall() -> Vec<ViewPrim> {
    vec![
        cut("wall", 1, "plaster", [-0.02, 0.0, 0.0, 6.0]),
        cut("wall", 1, "brick", [0.0, 0.0, 0.24, 6.0]),
        cut("wall", 1, "plaster", [0.24, 0.0, 0.26, 6.0]),
        cut("slab", 2, "concrete", [0.12, 2.74, 5.0, 2.94]),
        cut("slab", 2, "screed", [0.12, 2.94, 5.0, 3.0]),
    ]
}

#[test]
fn where_a_floor_meets_a_wall_the_stronger_layer_runs_through() {
    let j = join(&floor_in_wall());
    assert_eq!(shared(&j, [-0.1, 2.6, 0.5, 3.1]), 0, "a point drawn twice");
    assert!((face(&j, "slab", 2, "concrete") - 4.88 * 0.2).abs() < 1e-9, "concrete keeps its bearing");
    assert!((face(&j, "wall", 1, "brick") - (0.24 * 6.0 - 0.12 * 0.2)).abs() < 1e-9);
    assert!((face(&j, "slab", 2, "screed") - (5.0 - 0.24) * 0.06).abs() < 1e-9, "the screed stops at the brick");
    assert!((face(&j, "wall", 1, "plaster") - (0.02 * 6.0 + 0.02 * 5.74)).abs() < 1e-9);
    assert!(doubled(&j) < 1e-6, "{} m of double lines", doubled(&j));
    // the heavy line is the contour of the whole: outer wall face, both rooms, the cut ends
    let round = 6.0 + 2.0 * 0.28 + (2.74 + 3.0) + 2.0 * (5.0 - 0.26) + 0.26;
    assert!((length(&j, CutEdge::Outer) - round).abs() < 1e-6, "{} of {round}", length(&j, CutEdge::Outer));
}

#[test]
fn one_material_is_one_body_and_members_stay_apart() {
    let cross = |m: &str, a: &'static str, b: &'static str| join(&[cut(a, 1, m, [0.0, 0.0, 0.3, 3.0]), cut(b, 2, m, [0.0, 3.0, 4.0, 3.2])]);
    let j = cross("concrete", "wall", "slab");
    assert_eq!(length(&j, CutEdge::Joint), 0.0, "no line inside the concrete");
    assert!((length(&j, CutEdge::Outer) - (2.0 * 3.0 + 0.3 + 4.0 + 3.7 + 0.4)).abs() < 1e-6);
    let j = cross("Steel S355", "col", "beam");
    assert!((length(&j, CutEdge::Joint) - 0.3).abs() < 1e-6, "two steel members keep the line between them");
    assert!(doubled(&j) < 1e-6);
}

#[test]
fn a_partition_ends_under_the_floor_it_reaches_through() {
    // built up to the next level, the partition pokes through the slab to its top
    let p = [
        cut("wall", 1, "brick", [2.0, 0.0, 2.1, 3.0]),
        cut("slab", 2, "concrete", [0.0, 2.74, 5.0, 2.94]),
        cut("slab", 2, "screed", [0.0, 2.94, 5.0, 3.0]),
    ];
    let j = join(&p);
    assert!((face(&j, "wall", 1, "brick") - 0.1 * 2.74).abs() < 1e-9, "no stub in the screed");
    assert!((face(&j, "slab", 2, "screed") - 5.0 * 0.06).abs() < 1e-9, "the screed is whole");
    // a wall that goes on above the floor is no stub
    let mut q = p.to_vec();
    q[0] = cut("wall", 1, "brick", [2.0, 0.0, 2.1, 6.0]);
    let j = join(&q);
    assert!((face(&j, "wall", 1, "brick") - 0.1 * 5.8).abs() < 1e-9);
    assert!((face(&j, "slab", 2, "screed") - 4.9 * 0.06).abs() < 1e-9);
}

/// The layers of a floor run to the wall over a footing as high as they are: each keeps the
/// area the model gives it beside the wall, and the footing takes the rest.
#[test]
fn a_footing_is_cast_up_to_the_layers_of_the_floor() {
    let j = join(&[
        cut("wall", 1, "insulation", [0.0, 0.0, 0.16, 3.0]),
        cut("wall", 1, "brick", [0.16, 0.0, 0.34, 3.0]),
        cut("strip_footing", 3, "concrete", [-0.13, -0.5, 0.47, 0.0]),
        cut("slab", 2, "screed", [0.16, -0.06, 5.0, 0.0]),
        cut("slab", 2, "insulation", [0.16, -0.1, 5.0, -0.06]),
        cut("slab", 2, "concrete", [0.16, -0.29, 5.0, -0.1]),
    ]);
    assert_eq!(shared(&j, [-0.2, -0.6, 1.0, 0.2]), 0, "a point drawn twice");
    let free = 5.0 - 0.34;
    assert!((face(&j, "slab", 2, "screed") - free * 0.06).abs() < 1e-9, "{}", face(&j, "slab", 2, "screed"));
    assert!((face(&j, "slab", 2, "insulation") - free * 0.04).abs() < 1e-9);
    let all: f64 = face(&j, "slab", 2, "concrete") + face(&j, "strip_footing", 3, "concrete");
    assert!((all - (0.6 * 0.5 + (5.0 - 0.47) * 0.19 - (0.47 - 0.34) * 0.1)).abs() < 1e-9, "{all}");
    assert!(doubled(&j) < 1e-6);
    // the contour of the concrete is one with that of a wall layer that carries
    assert!(j.lines.iter().flatten().filter(|l| l.kind == CutEdge::Joint && l.pts.iter().any(|p| p.1 < -1e-6)).all(|l| l.core));
}

#[test]
fn nothing_behind_shows_through_a_cut_face() {
    let mut p = floor_in_wall();
    p.push(edge("roof", 9, (-1.0, 2.84), (6.0, 2.84)));
    p.push(edge("mep_run", 8, (3.0, 0.0), (3.0, 5.0)));
    // over the outline of the cut: that line is there already
    p.push(edge("slab", 2, (1.0, 2.74), (4.0, 2.74)));
    let j = join(&p);
    let seen: Vec<(P, P)> = j.prims.iter().filter_map(|p| if let ViewPrim::Edge { a, b, .. } = p { Some((*a, *b)) } else { None }).collect();
    let near = |a: P, b: P| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
    let want = [((-1.0, 2.84), (-0.02, 2.84)), ((5.0, 2.84), (6.0, 2.84)), ((3.0, 0.0), (3.0, 2.74)), ((3.0, 3.0), (3.0, 5.0))];
    assert_eq!(seen.len(), want.len(), "{seen:?}");
    for (s, w) in seen.iter().zip(want) {
        assert!(near(s.0, w.0) && near(s.1, w.1), "{s:?} for {w:?}");
    }
}

#[test]
fn a_part_with_a_hole_keeps_what_stands_in_the_hole() {
    let ring = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b)];
    let shell = ViewPrim::SectionCut { table: "slab", element: 1, material: "concrete".into(), rings: ring(0.0, 4.0), holes: vec![ring(1.0, 3.0)] };
    let j = join(&[shell, cut("wall", 2, "brick", [-1.0, 1.5, 5.0, 2.0])]);
    assert!((face(&j, "wall", 2, "brick") - 0.5 * (1.0 + 2.0 + 1.0)).abs() < 1e-9, "{}", face(&j, "wall", 2, "brick"));
    assert_eq!(shared(&j, [-1.0, 0.0, 5.0, 4.0]), 0);
}

#[test]
fn an_uncut_view_is_left_as_it_is() {
    let p = vec![edge("wall", 1, (0.0, 0.0), (1.0, 0.0)), edge("wall", 1, (0.0, 0.0), (1.0, 0.0))];
    assert_eq!(join(&p).prims, p);
    assert!(join(&[]).prims.is_empty());
}

#[test]
fn a_tall_frame_joins_in_time_that_follows_its_size() {
    let frame = |floors: usize| -> Vec<ViewPrim> {
        let mut v = vec![];
        for f in 0..floors {
            let z = f as f64 * 3.0;
            v.push(cut("slab", f as i64, "concrete", [0.0, z + 2.8, 60.0, z + 3.0]));
            v.extend((0..20).map(|c| cut("wall", (f * 20 + c) as i64, "brick", [c as f64 * 3.0, z, c as f64 * 3.0 + 0.2, z + 3.0])));
            v.extend((0..200).map(|c| edge("comp", c, (c as f64 * 0.3, z), (c as f64 * 0.3, z + 3.0))));
        }
        v
    };
    let j = join(&frame(100));
    assert_eq!(j.prims.len(), j.lines.len());
    let walls: f64 = regions(&j).iter().filter(|r| r.table == "wall").map(|r| size(&r.rings)).sum();
    assert!((walls - 100.0 * 20.0 * 0.2 * 2.8).abs() < 1e-6, "{walls}");
}
