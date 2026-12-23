// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The scripted builds of the G cases. Each one takes its numbers from the case brief (storeys,
//! spans, rises, spacings) and creates the model's own elements with the helpers of `gbuild`.

use super::gbuild::{
    arc, chain_members, column, loop_members, member, mm, plate, rect, Build, Steps,
};
use serde_json::{json, Value as J};
use std::f64::consts::{PI, TAU};

fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// `per_side` points along every edge of a closed ring, each edge from its start.
fn along_ring(ring: &[[f64; 2]], per_side: usize) -> Vec<[f64; 2]> {
    let n = ring.len();
    (0..n)
        .flat_map(|i| (0..per_side).map(move |k| (i, k)))
        .map(|(i, k)| lerp(ring[i], ring[(i + 1) % n], k as f64 / per_side as f64))
        .collect()
}

fn ring_json(r: &[[f64; 2]]) -> J {
    json!(r.iter().map(|p| [mm(p[0]), mm(p[1])]).collect::<Vec<_>>())
}

fn lv(name: &str) -> J {
    json!({"by": "name", "cat": "level", "name": name})
}

fn p3(x: f64, y: f64, z: f64) -> [f64; 3] {
    [mm(x), mm(y), mm(z)]
}

/// G05: a 40-storey tower on a 36 m square, every plate turned 1.5 degrees from the one below,
/// 12 m core, glazed facade.
pub fn twisted_tower() -> Steps {
    const FLOORS: usize = 40;
    const STOREY: f64 = 4.0;
    const TWIST: f64 = 1.5;
    const SIDE: f64 = 36.0;
    const CORE: f64 = 12.0;
    const COLUMNS_PER_SIDE: usize = 3;
    let mut b = Build::new();
    b.storeys(FLOORS, 0.0, STOREY);
    let name = |i: usize| format!("L{}", i + 1);
    let outer = |i: usize| rect([0.0, 0.0], SIDE, SIDE, TWIST * i as f64);
    let core = |i: usize| rect([0.0, 0.0], CORE, CORE, TWIST * i as f64);
    let slabs = (0..FLOORS).map(|i| json!({"level": name(i), "outer": ring_json(&outer(i)), "holes": [ring_json(&core(i))]})).collect();
    b.elements("Floor plates", "floor", slabs);
    // a column line leans from its foot on one plate to its place on the next
    let cols = (0..FLOORS)
        .flat_map(|i| {
            let (foot, head) = (
                along_ring(&outer(i), COLUMNS_PER_SIDE),
                along_ring(&outer(i + 1), COLUMNS_PER_SIDE),
            );
            let n = name(i);
            foot.into_iter().zip(head).map(move |(f, h)| {
                let mut c = column(&n, f, STOREY);
                c["top_at"] = json!([mm(h[0]), mm(h[1])]);
                c
            })
        })
        .collect();
    b.elements("Facade columns", "column", cols);
    let walls = (0..FLOORS)
        .flat_map(|i| {
            let (r, n) = (core(i), name(i));
            (0..4)
                .map(move |k| json!({"level": n, "a": r[k], "b": r[(k + 1) % 4], "height": STOREY}))
        })
        .collect();
    b.elements("Core walls", "wall", walls);
    let glass = (0..FLOORS)
        .flat_map(|i| {
            let (r, n) = (outer(i), name(i));
            (0..4).map(move |k| json!({"level": n, "name": "Glazing", "a": r[k], "b": r[(k + 1) % 4], "height": STOREY}))
        })
        .collect();
    b.elements("Glazed facade", "curtain", glass);
    b.steps()
}

/// G16: a six-storey 30 x 18 m block; vertical fins every 600 mm on all four faces, their depth
/// running 0.2..0.9 m along the face as a sine, glazing behind.
pub fn fin_block() -> Steps {
    const STOREYS: usize = 6;
    const STOREY: f64 = 3.6;
    const LEN: f64 = 30.0;
    const WID: f64 = 18.0;
    const SPACING: f64 = 0.6;
    const DEPTH: (f64, f64) = (0.2, 0.9);
    const BAY: f64 = 6.0;
    let mut b = Build::new();
    b.storeys(STOREYS, 0.0, STOREY)
        .level("Roof", STOREYS as f64 * STOREY);
    let name = |i: usize| format!("L{}", i + 1);
    let plan = rect([LEN / 2.0, WID / 2.0], LEN, WID, 0.0);
    let slabs = (0..STOREYS)
        .map(|i| json!({"level": name(i), "outer": ring_json(&plan)}))
        .chain([json!({"level": "Roof", "outer": ring_json(&plan)})])
        .collect();
    b.elements("Floors", "floor", slabs);
    let (nx, ny) = ((LEN / BAY) as usize, (WID / (BAY * 1.5)) as usize);
    let cols = (0..STOREYS)
        .flat_map(|i| (0..=nx).flat_map(move |x| (0..=ny).map(move |y| (i, x, y))))
        .map(|(i, x, y)| {
            column(
                &name(i),
                [x as f64 * LEN / nx as f64, y as f64 * WID / ny as f64],
                STOREY,
            )
        })
        .collect();
    b.elements("Columns", "column", cols);
    let glass = (0..STOREYS)
        .flat_map(|i| (0..4).map(move |k| (i, k)))
        .map(|(i, k)| json!({"level": name(i), "name": "Glazing", "a": plan[k], "b": plan[(k + 1) % 4], "height": STOREY}))
        .collect();
    b.elements("Glazing", "curtain", glass);
    // a fin stands on the face, out along the face normal, as deep as the sine says at its place
    let mut fins = vec![];
    for k in 0..4 {
        let (a, e) = (plan[k], plan[(k + 1) % 4]);
        let len = (e[0] - a[0]).hypot(e[1] - a[1]);
        let (tx, ty) = ((e[0] - a[0]) / len, (e[1] - a[1]) / len);
        let n = (len / SPACING).round() as usize;
        for j in 0..=n {
            let s = j as f64 * len / n as f64;
            let d = DEPTH.0 + (DEPTH.1 - DEPTH.0) * (0.5 - 0.5 * (TAU * s / len).cos());
            let foot = [a[0] + tx * s, a[1] + ty * s];
            // outward normal of a counter-clockwise ring is the tangent turned right
            let tip = [foot[0] + ty * d, foot[1] - tx * d];
            fins.push(json!({"level": "L1", "a": [mm(foot[0]), mm(foot[1])], "b": [mm(tip[0]), mm(tip[1])], "height": STOREYS as f64 * STOREY}));
        }
    }
    b.elements("Facade fins", "wall", fins);
    b.steps()
}

/// G40: seven terraces on a 60 m base, each 4 m high and set back 4 m on every side, a central
/// stair up one face and a small temple on the top platform.
pub fn stepped_pyramid() -> Steps {
    const TERRACES: usize = 7;
    const RISE: f64 = 4.0;
    const BASE: f64 = 60.0;
    const SETBACK: f64 = 4.0;
    let mut b = Build::new();
    b.storeys(TERRACES, 0.0, RISE)
        .level("Summit", TERRACES as f64 * RISE);
    let name = |i: usize| format!("L{}", i + 1);
    let side = |i: usize| BASE - 2.0 * SETBACK * i as f64;
    let slabs = (0..TERRACES).map(|i| json!({"level": name(i), "outer": ring_json(&rect([0.0, 0.0], side(i), side(i), 0.0))})).collect();
    b.elements("Terraces", "floor", slabs);
    // the stair climbs the south face: one flight per terrace, from the edge of one to the next
    let flights = (0..TERRACES)
        .map(|i| {
            let top = if i + 1 < TERRACES { name(i + 1) } else { "Summit".to_string() };
            json!({"level": name(i), "top_level": top, "origin": [0.0, mm(-side(i) / 2.0)], "angle": 90.0})
        })
        .collect();
    b.elements("Central stair", "stair", flights);
    // the temple: four walls and a roof on the top platform
    let top = side(TERRACES - 1);
    let hall = rect([0.0, 0.0], top / 2.0, top / 2.0, 0.0);
    let walls = (0..4)
        .map(|k| json!({"level": "Summit", "a": hall[k], "b": hall[(k + 1) % 4], "height": 3.5}))
        .collect();
    b.elements("Temple walls", "wall", walls);
    b.elements(
        "Temple roof",
        "roof",
        vec![json!({"level": "Summit", "ring": ring_json(&hall), "offset": 3.5})],
    );
    b.steps()
}

/// G29: a six-level car park on 40 x 40 m, columns on an 8 m grid, a round void in the centre
/// holding two interleaved helical ramps at 5 %, one climbing and one descending.
pub fn car_park() -> Steps {
    const LEVELS: usize = 6;
    const STOREY: f64 = 3.0;
    const PLAN: f64 = 40.0;
    const GRID: f64 = 8.0;
    const SLOPE: f64 = 0.05;
    const R_IN: f64 = 5.0;
    const R_OUT: f64 = 8.0;
    let mut b = Build::new();
    b.storeys(LEVELS, 0.0, STOREY);
    let name = |i: usize| format!("L{}", i + 1);
    let void = arc([0.0, 0.0], R_OUT + 0.5, R_OUT + 0.5, 0.0, TAU, 32, true);
    let slabs = (0..LEVELS).map(|i| json!({"level": name(i), "outer": ring_json(&rect([0.0, 0.0], PLAN, PLAN, 0.0)), "holes": [ring_json(&void)]})).collect();
    b.elements("Decks", "floor", slabs);
    let n = (PLAN / GRID) as i32;
    let spots: Vec<[f64; 2]> = (0..n)
        .flat_map(|x| {
            (0..n).map(move |y| {
                [
                    (x as f64 + 0.5 - n as f64 / 2.0) * GRID,
                    (y as f64 + 0.5 - n as f64 / 2.0) * GRID,
                ]
            })
        })
        .filter(|p| p[0].hypot(p[1]) > R_OUT + 2.0)
        .collect();
    let cols = (0..LEVELS)
        .flat_map(|i| spots.iter().map(move |p| (i, *p)))
        .map(|(i, p)| column(&name(i), p, STOREY))
        .collect();
    b.elements("Columns", "column", cols);
    // each ramp is a strip between two radii that climbs the whole height at 5 %
    let rise = (LEVELS - 1) as f64 * STOREY;
    let length = rise / SLOPE;
    let r_mid = (R_IN + R_OUT) / 2.0;
    let turns = length / (TAU * r_mid);
    let rows = 96;
    for (k, (a0, up)) in [(0.0, true), (PI, false)].into_iter().enumerate() {
        let net: Vec<J> = (0..=rows)
            .map(|i| {
                let t = i as f64 / rows as f64;
                let a = a0 + turns * TAU * t * if up { 1.0 } else { -1.0 };
                let z = if up { rise * t } else { rise * (1.0 - t) };
                json!([
                    [mm(R_IN * a.cos()), mm(R_IN * a.sin()), mm(z)],
                    [mm(R_OUT * a.cos()), mm(R_OUT * a.sin()), mm(z)]
                ])
            })
            .collect();
        b.geometry_set(
            if k == 0 { "Up ramp" } else { "Down ramp" },
            "L1",
            vec![json!({"action": "freeform", "unit": "m", "level": lv("L1"), "name": if k == 0 { "Up ramp" } else { "Down ramp" },
                        "surface": {"by": "points", "rows": net, "degree_u": 2, "degree_v": 1}, "thickness": 0.25})],
        );
    }
    b.steps()
}

/// G03: a timber gridshell canopy, diagonal grid at about 1 m, on six slender columns.
pub fn gridshell_canopy() -> Steps {
    const RADIUS: f64 = 12.5;
    const HIGH: f64 = 8.0;
    const SPRING: f64 = 3.0;
    const SPACING: f64 = 1.0;
    const COLUMNS: usize = 6;
    let mut b = Build::new();
    b.level("Site", 0.0);
    // a closed diagrid needs an even number of divisions around
    let cu = (TAU * RADIUS / SPACING / 2.0).round() as u32 * 2;
    let cv = (PI * RADIUS * 0.6 / SPACING).round() as u32;
    b.geometry_set(
        "Gridshell",
        "Site",
        vec![json!({"action": "gridshell", "unit": "m", "level": lv("Site"), "host": {"shape": "dome", "center": [0.0, 0.0, SPRING], "radius": RADIUS, "rise": HIGH - SPRING},
                    "kind": "diagrid", "count_u": cu, "count_v": cv, "member": "CHS 88.9x5", "edge": "CHS 114.3x6"})],
    );
    let cols = arc([0.0, 0.0], RADIUS, RADIUS, 0.0, TAU, COLUMNS, true)
        .iter()
        .map(|p| column("Site", *p, SPRING))
        .collect();
    b.elements("Columns", "column", cols);
    b.steps()
}

/// G04: a 20 x 20 m hypar shell between four corner columns joined by edge beams; the high
/// corners stand 5 m above the low ones.
pub fn hypar_roof() -> Steps {
    const SIZE: f64 = 20.0;
    const DROP: f64 = 5.0;
    const MID: f64 = 6.0;
    const GRID: usize = 7;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let h = SIZE / 2.0;
    let z = |x: f64, y: f64| MID + DROP / 2.0 * (x * y) / (h * h);
    let net: Vec<J> = (0..GRID)
        .map(|i| {
            let x = -h + SIZE * i as f64 / (GRID - 1) as f64;
            json!((0..GRID)
                .map(|j| {
                    let y = -h + SIZE * j as f64 / (GRID - 1) as f64;
                    p3(x, y, z(x, y))
                })
                .collect::<Vec<_>>())
        })
        .collect();
    b.geometry_set(
        "Hypar shell",
        "Site",
        vec![json!({"action": "freeform", "unit": "m", "level": lv("Site"), "name": "Hypar shell", "surface": {"by": "points", "rows": net, "degree_u": 2, "degree_v": 2}, "thickness": 0.08})],
    );
    let corners = [[-h, -h], [h, -h], [h, h], [-h, h]];
    let tops: Vec<[f64; 3]> = corners
        .iter()
        .map(|c| p3(c[0], c[1], z(c[0], c[1])))
        .collect();
    b.geometry("Edge beams", "Site", loop_members(&tops, "IPE 300", "beam"));
    let cols = corners
        .iter()
        .map(|c| column("Site", *c, z(c[0], c[1])))
        .collect();
    b.elements("Corner columns", "column", cols);
    b.steps()
}

/// G38: a four-point saddle sail on a 15 x 15 m square: masts of 8 m at two opposite corners,
/// anchor posts of 3 m at the others, edge cables between the tops.
pub fn tensile_sail() -> Steps {
    const SIZE: f64 = 15.0;
    const MAST: f64 = 8.0;
    const POST: f64 = 3.0;
    const GRID: usize = 7;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let tops = [
        (0.0, 0.0, POST),
        (SIZE, 0.0, MAST),
        (SIZE, SIZE, POST),
        (0.0, SIZE, MAST),
    ];
    let z = |x: f64, y: f64| {
        let (u, v) = (x / SIZE, y / SIZE);
        tops[0].2 * (1.0 - u) * (1.0 - v)
            + tops[1].2 * u * (1.0 - v)
            + tops[2].2 * u * v
            + tops[3].2 * (1.0 - u) * v
    };
    let net: Vec<J> = (0..GRID)
        .map(|i| {
            let x = SIZE * i as f64 / (GRID - 1) as f64;
            json!((0..GRID)
                .map(|j| {
                    let y = SIZE * j as f64 / (GRID - 1) as f64;
                    p3(x, y, z(x, y))
                })
                .collect::<Vec<_>>())
        })
        .collect();
    b.geometry_set(
        "Membrane",
        "Site",
        vec![json!({"action": "freeform", "unit": "m", "level": lv("Site"), "name": "Membrane", "surface": {"by": "points", "rows": net, "degree_u": 2, "degree_v": 2}, "thickness": 0.002})],
    );
    let pts: Vec<[f64; 3]> = tops.iter().map(|t| p3(t.0, t.1, t.2)).collect();
    b.geometry(
        "Edge cables",
        "Site",
        loop_members(&pts, "CHS 48.3x4", "brace"),
    );
    let cols = tops
        .iter()
        .map(|t| column("Site", [t.0, t.1], t.2))
        .collect();
    b.elements("Masts and posts", "column", cols);
    b.steps()
}

/// Struts of a geodesic sphere of `freq`: the icosahedron's faces cut into `freq` x `freq`
/// triangles and pushed out to the unit sphere; each strut once.
fn geodesic(freq: usize) -> Vec<([f64; 3], [f64; 3])> {
    let t = (1.0 + 5f64.sqrt()) / 2.0;
    let v: Vec<[f64; 3]> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .to_vec();
    let faces = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut nodes: Vec<[f64; 3]> = vec![];
    let mut at = |p: [f64; 3]| -> usize {
        let n = p[0].hypot(p[1]).hypot(p[2]);
        let q = [p[0] / n, p[1] / n, p[2] / n];
        match nodes
            .iter()
            .position(|o| (o[0] - q[0]).abs() + (o[1] - q[1]).abs() + (o[2] - q[2]).abs() < 1e-9)
        {
            Some(i) => i,
            None => {
                nodes.push(q);
                nodes.len() - 1
            }
        }
    };
    let mut edges = std::collections::BTreeSet::new();
    for f in faces {
        let (a, b, c) = (v[f[0]], v[f[1]], v[f[2]]);
        let pt = |i: usize, j: usize| {
            let (u, w) = (i as f64 / freq as f64, j as f64 / freq as f64);
            [
                a[0] + (b[0] - a[0]) * u + (c[0] - a[0]) * w,
                a[1] + (b[1] - a[1]) * u + (c[1] - a[1]) * w,
                a[2] + (b[2] - a[2]) * u + (c[2] - a[2]) * w,
            ]
        };
        for i in 0..=freq {
            for j in 0..=(freq - i) {
                let here = at(pt(i, j));
                for (di, dj) in [(1, 0), (0, 1), (-1, 1)] {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni >= 0 && nj >= 0 && (ni + nj) as usize <= freq {
                        let there = at(pt(ni as usize, nj as usize));
                        edges.insert((here.min(there), here.max(there)));
                    }
                }
            }
        }
    }
    edges
        .into_iter()
        .map(|(i, j)| (nodes[i], nodes[j]))
        .collect()
}

/// G23: a geodesic sphere of 30 m diameter, frequency 4, struts between nodes, standing on the
/// ground.
pub fn geodesic_sphere() -> Steps {
    const RADIUS: f64 = 15.0;
    const FREQUENCY: usize = 4;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let at = |p: [f64; 3]| p3(p[0] * RADIUS, p[1] * RADIUS, RADIUS + p[2] * RADIUS);
    let struts = geodesic(FREQUENCY)
        .into_iter()
        .map(|(a, c)| member(at(a), at(c), "CHS 114.3x6", "brace"))
        .collect();
    b.geometry("Geodesic struts", "Site", struts);
    b.steps()
}

/// G24: a Moebius ribbon 3 m wide on an 18 m loop, 6 m at the peak, one half twist, steel ribs
/// every metre under a continuous surface.
pub fn moebius_pavilion() -> Steps {
    const WIDTH: f64 = 3.0;
    const LOOP: f64 = 18.0;
    const MID: f64 = 4.5;
    let ribs = (PI * LOOP / 1.0).round() as usize;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let band = |u: f64, v: f64| {
        let (th, s) = (TAU * u, (v - 0.5) * WIDTH);
        let r = LOOP / 2.0 + s * (th / 2.0).cos();
        p3(r * th.cos(), r * th.sin(), MID + s * (th / 2.0).sin())
    };
    let net: Vec<J> = (0..=ribs)
        .map(|i| {
            json!([
                band(i as f64 / ribs as f64, 0.0),
                band(i as f64 / ribs as f64, 0.5),
                band(i as f64 / ribs as f64, 1.0)
            ])
        })
        .collect();
    b.geometry_set(
        "Ribbon surface",
        "Site",
        vec![json!({"action": "freeform", "unit": "m", "level": lv("Site"), "name": "Ribbon", "surface": {"by": "points", "rows": net, "degree_u": 3, "degree_v": 1}, "thickness": 0.01})],
    );
    // a steel rib across the ribbon at every step, joined by an edge member along each side
    let across: Vec<J> = (0..ribs)
        .map(|i| {
            member(
                band(i as f64 / ribs as f64, 0.0),
                band(i as f64 / ribs as f64, 1.0),
                "SHS 100x100x6",
                "beam",
            )
        })
        .collect();
    b.geometry("Ribs", "Site", across);
    for v in [0.0, 1.0] {
        let edge: Vec<[f64; 3]> = (0..=ribs)
            .map(|i| band(i as f64 / ribs as f64, v))
            .collect();
        b.geometry(
            "Ribbon edge",
            "Site",
            chain_members(&edge, "SHS 100x100x6", "beam"),
        );
    }
    b.steps()
}

/// G08: a steel through-arch road bridge, 80 m span, 14 m rise, 12 hangers a side, deck beams,
/// a deck of two lanes and a footpath, abutment supports at both ends.
pub fn arch_bridge() -> Steps {
    const SPAN: f64 = 80.0;
    const RISE: f64 = 14.0;
    const HANGERS: usize = 12;
    const WIDTH: f64 = 11.0;
    const DECK: f64 = 6.0;
    const SEGMENTS: usize = 24;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let rib = |t: f64| DECK + 4.0 * RISE * t * (1.0 - t);
    let mut ops = vec![];
    for side in [-WIDTH / 2.0, WIDTH / 2.0] {
        let arch: Vec<[f64; 3]> = (0..=SEGMENTS)
            .map(|i| {
                let t = i as f64 / SEGMENTS as f64;
                p3(SPAN * t, side, rib(t))
            })
            .collect();
        ops.extend(chain_members(&arch, "CHS 323.9x12.5", "beam"));
        for i in 1..=HANGERS {
            let t = i as f64 / (HANGERS + 1) as f64;
            ops.push(member(
                p3(SPAN * t, side, rib(t)),
                p3(SPAN * t, side, DECK),
                "CHS 114.3x6",
                "brace",
            ));
        }
        let girder: Vec<[f64; 3]> = (0..=HANGERS + 1)
            .map(|i| p3(SPAN * i as f64 / (HANGERS + 1) as f64, side, DECK))
            .collect();
        ops.extend(chain_members(&girder, "IPE 500", "beam"));
    }
    for i in 0..=HANGERS + 1 {
        let x = SPAN * i as f64 / (HANGERS + 1) as f64;
        ops.push(member(
            p3(x, -WIDTH / 2.0, DECK),
            p3(x, WIDTH / 2.0, DECK),
            "IPE 400",
            "beam",
        ));
    }
    b.geometry("Arches, hangers and deck beams", "Site", ops);
    let deck = rect([SPAN / 2.0, 0.0], SPAN, WIDTH, 0.0);
    b.geometry_set("Deck", "Site", vec![plate(&deck, DECK, 0.25, &[])]);
    let abut = [0.0, SPAN]
        .iter()
        .flat_map(|x| [-WIDTH / 2.0, WIDTH / 2.0].map(|y| column("Site", [*x, y], DECK)))
        .collect();
    b.elements("Abutment supports", "column", abut);
    b.steps()
}

/// G07: a 30 x 12 m rib-vaulted hall of six bays, nave 14 m high, columns and pointed arches,
/// clerestory windows in the walls above the arcade.
pub fn vaulted_hall() -> Steps {
    const LEN: f64 = 30.0;
    const SPAN: f64 = 12.0;
    const BAYS: usize = 6;
    const NAVE: f64 = 14.0;
    const SPRING: f64 = 6.0;
    const SEG: usize = 8;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let bay = LEN / BAYS as f64;
    let xs: Vec<f64> = (0..=BAYS).map(|i| i as f64 * bay).collect();
    let cols = xs
        .iter()
        .flat_map(|x| [-SPAN / 2.0, SPAN / 2.0].map(|y| column("Site", [*x, y], SPRING)))
        .collect();
    b.elements("Piers", "column", cols);
    // pointed arch: two arcs of radius r meeting at the crown, centres on the spring line
    let rise = NAVE - SPRING;
    let s = SPAN / 2.0;
    let r = (rise * rise + s * s) / (2.0 * s);
    let theta = (rise / r).asin();
    let arch = |x: f64| -> Vec<[f64; 3]> {
        let left: Vec<[f64; 3]> = (0..=SEG)
            .map(|k| {
                let a = theta * k as f64 / SEG as f64;
                p3(x, -s + r * (1.0 - a.cos()), SPRING + r * a.sin())
            })
            .collect();
        let right = left.iter().rev().skip(1).map(|p| [p[0], -p[1], p[2]]);
        left.iter().copied().chain(right).collect()
    };
    let mut ops = vec![];
    for x in &xs {
        ops.extend(chain_members(&arch(*x), "IPE 300", "beam"));
    }
    // diagonal ribs of each bay cross at the crown
    for w in xs.windows(2) {
        for (y0, y1) in [(-SPAN / 2.0, SPAN / 2.0), (SPAN / 2.0, -SPAN / 2.0)] {
            let rib: Vec<[f64; 3]> = (0..=SEG)
                .map(|k| {
                    let t = k as f64 / SEG as f64;
                    p3(
                        w[0] + (w[1] - w[0]) * t,
                        y0 + (y1 - y0) * t,
                        SPRING + rise * (PI * t).sin(),
                    )
                })
                .collect();
            ops.extend(chain_members(&rib, "IPE 200", "beam"));
        }
    }
    b.geometry("Ribs and arches", "Site", ops);
    // clerestory: a wall above the arcade on both sides, a window in every bay
    let walls: Vec<J> = [-SPAN / 2.0, SPAN / 2.0]
        .iter()
        .flat_map(|y| xs.windows(2).map(move |w| json!({"level": "Site", "a": [w[0], y], "b": [w[1], y], "base_offset": SPRING, "height": rise})))
        .collect();
    let first = b.elements("Clerestory walls", "wall", walls);
    let wins = (0..2 * BAYS)
        .map(|i| json!({"wall": format!("wall:n{}", first + i as u32), "along": bay / 2.0, "width": 1.6, "height": 4.0, "sill": 2.5}))
        .collect();
    b.elements("Clerestory windows", "window", wins);
    b.steps()
}

/// G17: a freestanding 12 x 4 m screen of about 150 irregular openings, framed, on two posts.
pub fn voronoi_screen() -> Steps {
    const LEN: f64 = 12.0;
    const HIGH: f64 = 4.0;
    const PANELS: usize = 6;
    const CELLS: (usize, usize) = (30, 5);
    let mut b = Build::new();
    b.level("Site", 0.0);
    let panel = LEN / PANELS as f64;
    let walls = (0..PANELS).map(|i| json!({"level": "Site", "a": [i as f64 * panel, 0.0], "b": [(i + 1) as f64 * panel, 0.0], "height": HIGH})).collect();
    let first = b.elements("Screen panels", "wall", walls);
    // one site per cell of a jittered grid; every opening is a rectangle inside its cell's reach
    let mut seed = 7u64;
    let mut rnd = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
    };
    let (cw, ch) = (LEN / CELLS.0 as f64, HIGH / CELLS.1 as f64);
    let sites: Vec<[f64; 2]> = (0..CELLS.0)
        .flat_map(|i| (0..CELLS.1).map(move |j| (i, j)))
        .map(|(i, j)| [(i as f64 + 0.5) * cw, (j as f64 + 0.5) * ch])
        .collect::<Vec<_>>()
        .into_iter()
        .map(|s| [s[0] + rnd() * cw * 0.5, s[1] + rnd() * ch * 0.5])
        .collect();
    let mut wins = vec![];
    for (i, s) in sites.iter().enumerate() {
        let near = sites
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, t)| (s[0] - t[0]).hypot(s[1] - t[1]))
            .fold(f64::MAX, f64::min);
        let half = 0.35 * near / 2f64.sqrt();
        let p = ((s[0] / panel) as usize).min(PANELS - 1);
        let local = s[0] - p as f64 * panel;
        let (hw, hh) = (
            half.min(local - 0.05).min(panel - local - 0.05),
            half.min(s[1] - 0.05).min(HIGH - s[1] - 0.05),
        );
        if hw < 0.03 || hh < 0.03 {
            continue;
        }
        wins.push(json!({"wall": format!("wall:n{}", first + p as u32), "along": mm(local - hw), "width": mm(2.0 * hw), "height": mm(2.0 * hh), "sill": mm(s[1] - hh)}));
    }
    b.elements("Perforations", "window", wins);
    let mut frame = vec![];
    for i in 0..PANELS {
        let (x0, x1) = (i as f64 * panel, (i + 1) as f64 * panel);
        frame.push(member(
            p3(x0, 0.0, HIGH),
            p3(x1, 0.0, HIGH),
            "SHS 100x100x6",
            "beam",
        ));
        frame.push(member(
            p3(x0, 0.0, 0.0),
            p3(x1, 0.0, 0.0),
            "SHS 100x100x6",
            "beam",
        ));
    }
    b.geometry("Frame", "Site", frame);
    let posts = [0.0, LEN].map(|x| column("Site", [x, 0.0], HIGH)).to_vec();
    b.elements("Posts", "column", posts);
    b.steps()
}

/// G19: a stadium bowl round a 105 x 68 m pitch, two tiers of 20 rows, stairs through the
/// tiers, and a roof ring on 32 masts.
pub fn stadium_bowl() -> Steps {
    const PITCH: (f64, f64) = (105.0, 68.0);
    const ROWS: usize = 20;
    const TIERS: usize = 2;
    const DEPTH: f64 = 0.8;
    const RAISE: [f64; TIERS] = [0.4, 0.5];
    const MARGIN: f64 = 6.0;
    const CONCOURSE: f64 = 4.0;
    const MASTS: usize = 32;
    const MAST: f64 = 32.0;
    const OVERHANG: f64 = 22.0;
    const ENTRANCES: usize = 8;
    let mut b = Build::new();
    b.level("Site", 0.0);
    let mut rim = 0.0;
    let mut z = 0.0;
    let mut rows = vec![];
    let mut k = 0.0;
    for (t, raise) in RAISE.iter().enumerate() {
        if t > 0 {
            k += CONCOURSE / DEPTH;
            z += 2.0;
        }
        for _ in 0..ROWS {
            let (a0, a1) = (
                PITCH.0 / 2.0 + MARGIN + k * DEPTH,
                PITCH.0 / 2.0 + MARGIN + (k + 1.0) * DEPTH,
            );
            let q = PITCH.1 / PITCH.0;
            let outer = arc([0.0, 0.0], a1, a1 * q, 0.0, TAU, 64, true);
            let inner = arc([0.0, 0.0], a0, a0 * q, 0.0, TAU, 64, true);
            rows.push(json!({"level": "Site", "outer": ring_json(&outer), "holes": [ring_json(&inner)], "offset": mm(z)}));
            z += raise;
            k += 1.0;
            rim = a1;
        }
    }
    let top = z;
    b.level("Upper", mm(top));
    b.elements("Seating rows", "floor", rows);
    b.elements("Pitch", "floor", vec![json!({"level": "Site", "outer": ring_json(&arc([0.0, 0.0], PITCH.0 / 2.0, PITCH.1 / 2.0, 0.0, TAU, 64, true))})]);
    let entrances = (0..ENTRANCES)
        .map(|i| {
            let a = TAU * (i as f64 + 0.5) / ENTRANCES as f64;
            let r0 = PITCH.0 / 2.0 + MARGIN;
            json!({"level": "Site", "top_level": "Upper", "origin": [mm(r0 * a.cos()), mm(r0 * PITCH.1 / PITCH.0 * a.sin())], "angle": mm(a.to_degrees())})
        })
        .collect();
    b.elements("Entrance stairs", "stair", entrances);
    let (ra, rb) = (rim + 4.0, (rim + 4.0) * PITCH.1 / PITCH.0);
    let feet = arc([0.0, 0.0], ra, rb, 0.0, TAU, MASTS, true);
    b.elements(
        "Roof masts",
        "column",
        feet.iter().map(|p| column("Site", *p, MAST)).collect(),
    );
    let mut ops = vec![];
    let inner: Vec<[f64; 3]> = arc(
        [0.0, 0.0],
        ra - OVERHANG,
        rb - OVERHANG * rb / ra,
        0.0,
        TAU,
        MASTS,
        true,
    )
    .iter()
    .map(|p| p3(p[0], p[1], MAST - 3.0))
    .collect();
    let back: Vec<[f64; 3]> = arc(
        [0.0, 0.0],
        ra + 14.0,
        rb + 14.0 * rb / ra,
        0.0,
        TAU,
        MASTS,
        true,
    )
    .iter()
    .map(|p| p3(p[0], p[1], 0.0))
    .collect();
    for i in 0..MASTS {
        let top = p3(feet[i][0], feet[i][1], MAST);
        ops.push(member(top, inner[i], "IPE 500", "beam"));
        ops.push(member(top, back[i], "CHS 168.3x8", "brace"));
    }
    ops.extend(loop_members(&inner, "CHS 323.9x12.5", "beam"));
    b.geometry("Roof ring", "Site", ops);
    b.steps()
}

/// G20: a half-circle open-air theatre of 30 m radius, 20 stepped seat rows, radial stairs,
/// a stage with a roof on four columns.
pub fn amphitheatre() -> Steps {
    const RADIUS: f64 = 30.0;
    const ROWS: usize = 20;
    const RISER: f64 = 0.45;
    const STAIRS: usize = 3;
    let mut b = Build::new();
    let depth = (RADIUS - 10.0) / ROWS as f64;
    b.level("Site", 0.0)
        .level("Rim", ROWS as f64 * RISER)
        .level("Stage roof", 6.0);
    let rows = (0..ROWS)
        .map(|i| {
            let (r0, r1) = (10.0 + i as f64 * depth, 10.0 + (i + 1) as f64 * depth);
            let mut ring = arc([0.0, 0.0], r1, r1, 0.0, PI, 24, false);
            ring.extend(arc([0.0, 0.0], r0, r0, PI, 0.0, 24, false));
            json!({"level": "Site", "outer": ring_json(&ring), "offset": mm(i as f64 * RISER)})
        })
        .collect();
    b.elements("Seat rows", "floor", rows);
    let stairs = (0..STAIRS)
        .map(|i| {
            let a = PI * (i as f64 + 0.5) / STAIRS as f64;
            json!({"level": "Site", "top_level": "Rim", "origin": [mm(10.0 * a.cos()), mm(10.0 * a.sin())], "angle": mm(a.to_degrees())})
        })
        .collect();
    b.elements("Radial stairs", "stair", stairs);
    let stage = rect([0.0, -5.0], 12.0, 6.0, 0.0);
    b.elements(
        "Stage",
        "floor",
        vec![json!({"level": "Site", "outer": ring_json(&stage)})],
    );
    b.elements(
        "Stage columns",
        "column",
        stage.iter().map(|p| column("Site", *p, 6.0)).collect(),
    );
    b.elements(
        "Stage roof",
        "roof",
        vec![json!({"level": "Stage roof", "ring": ring_json(&stage)})],
    );
    b.steps()
}
