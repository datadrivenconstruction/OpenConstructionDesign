// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roof corpus: synthetic outlines of every kind (rectangles, L, T, U, H, courtyards, rotated and
//! curved-ish plans, short and near-collinear edges, mixed slopes, gables, overhangs, mansards,
//! random polygons) built through the one engine and judged by the same checks:
//! a closed surface, planes of the right slope, every plan point covered exactly once, no
//! sliver, the same roof for any start vertex / winding / position / scale, and exact reference
//! heights (convex plans: lower envelope of the planes, each on its own side of a step; axis-parallel plans with one slope: the
//! square-norm distance to the outline).

use super::*;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn pts(p: &[(f64, f64)]) -> Vec<V2> {
    p.iter().map(|&(x, y)| v2(x, y)).collect()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<V2> {
    pts(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn ngon(n: usize, cx: f64, cy: f64, a: f64, b: f64, rot_deg: f64) -> Vec<V2> {
    (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / n as f64 + rot_deg.to_radians();
            v2(cx + a * t.cos(), cy + b * t.sin())
        })
        .collect()
}

fn rotate(r: &[V2], deg: f64) -> Vec<V2> {
    let (s, c) = deg.to_radians().sin_cos();
    r.iter()
        .map(|p| v2(p.x * c - p.y * s, p.x * s + p.y * c))
        .collect()
}

fn uni(n: usize, deg: f64) -> Vec<Option<f64>> {
    vec![Some(deg); n]
}

/// Vertical edges (gable ends) carry no slope, the rest `deg`.
fn vert_gable(r: &[V2], deg: f64) -> Vec<Option<f64>> {
    (0..r.len())
        .map(|i| {
            let d = r[(i + 1) % r.len()] - r[i];
            (d.x.abs() > 1e-9).then_some(deg)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Expect {
    Ok,
    /// Any refusal, but no panic and no hang.
    Refuse,
}

#[derive(Clone)]
struct Case {
    name: String,
    ring: Vec<V2>,
    slopes: Vec<Option<f64>>,
    overhang: f64,
    eaves: Vec<Option<f64>>,
    mansard: Option<(f64, Option<f64>)>,
    expect: Expect,
}

fn case(name: &str, ring: Vec<V2>, slopes: Vec<Option<f64>>) -> Case {
    Case {
        name: name.to_string(),
        ring,
        slopes,
        overhang: 0.0,
        eaves: vec![],
        mansard: None,
        expect: Expect::Ok,
    }
}

impl Case {
    fn oh(mut self, o: f64) -> Self {
        self.overhang = o;
        self
    }
    fn eaves(mut self, e: Vec<Option<f64>>) -> Self {
        self.eaves = e;
        self
    }
    fn mansard(mut self, h: f64, upper: Option<f64>) -> Self {
        self.mansard = Some((h, upper));
        self
    }
    fn refuse(mut self) -> Self {
        self.expect = Expect::Refuse;
        self
    }
    fn footprint(&self) -> Footprint {
        Footprint {
            ring: self.ring.clone(),
            slopes: self.slopes.clone(),
            base_z: 3.0,
            overhang: self.overhang,
            mansard: self.mansard,
        }
    }
}

// ---------- the corpus ----------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Random simply connected union of grid cells without pinch points (axis-parallel outline).
fn polyomino(seed: u64) -> Option<Vec<V2>> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (w, h) = (6i32, 5i32);
    let xs: Vec<f64> = (0..=w)
        .scan(0.0, |a, _| {
            let v = *a;
            *a += 2.0 + (rng.next() * 4.0).floor() * 0.5;
            Some(v)
        })
        .collect();
    let ys: Vec<f64> = (0..=h)
        .scan(0.0, |a, _| {
            let v = *a;
            *a += 2.0 + (rng.next() * 4.0).floor() * 0.5;
            Some(v)
        })
        .collect();
    let first = (
        (rng.next() * w as f64) as i32 % w,
        (rng.next() * h as f64) as i32 % h,
    );
    let mut set: Vec<(i32, i32)> = vec![first];
    let target = 8 + (rng.next() * 10.0) as usize;
    for _ in 0..400 {
        if set.len() >= target {
            break;
        }
        let (i, j) = set[(rng.next() * set.len() as f64) as usize % set.len()];
        let (di, dj) = [(1, 0), (-1, 0), (0, 1), (0, -1)][(rng.next() * 4.0) as usize % 4];
        let c = (i + di, j + dj);
        if c.0 >= 0 && c.0 < w && c.1 >= 0 && c.1 < h && !set.contains(&c) {
            set.push(c);
        }
    }
    let has = |c: (i32, i32)| set.contains(&c);
    let mut next: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();
    let mut count = 0;
    for &(i, j) in &set {
        let mut add = |a: (i32, i32), b: (i32, i32)| {
            count += 1;
            next.insert(a, b)
        };
        let mut dup = false;
        if !has((i, j - 1)) {
            dup |= add((i, j), (i + 1, j)).is_some();
        }
        if !has((i + 1, j)) {
            dup |= add((i + 1, j), (i + 1, j + 1)).is_some();
        }
        if !has((i, j + 1)) {
            dup |= add((i + 1, j + 1), (i, j + 1)).is_some();
        }
        if !has((i - 1, j)) {
            dup |= add((i, j + 1), (i, j)).is_some();
        }
        if dup {
            return None;
        }
    }
    let start = *next.keys().next()?;
    let mut ring = vec![start];
    let mut cur = next[&start];
    while cur != start {
        ring.push(cur);
        cur = *next.get(&cur)?;
        if ring.len() > count + 1 {
            return None;
        }
    }
    if ring.len() != count {
        return None;
    }
    let m = ring.len();
    let keep: Vec<(i32, i32)> = (0..m)
        .filter(|&k| {
            let (p, q, r) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
            (q.0 - p.0) * (r.1 - q.1) - (q.1 - p.1) * (r.0 - q.0) != 0
        })
        .map(|k| ring[k])
        .collect();
    Some(
        keep.iter()
            .map(|&(i, j)| v2(xs[i as usize], ys[j as usize]))
            .collect(),
    )
}

fn corpus() -> Vec<Case> {
    let mut v: Vec<Case> = vec![];
    let r106 = rect(0.0, 0.0, 10.0, 6.0);
    // rectangles
    v.push(case("rect hip 30", r106.clone(), uni(4, 30.0)));
    v.push(case(
        "rect gable 30",
        r106.clone(),
        vec![Some(30.0), None, Some(30.0), None],
    ));
    v.push(case(
        "rect shed 20",
        r106.clone(),
        vec![Some(20.0), None, None, None],
    ));
    v.push(case(
        "square hip 35",
        rect(0.0, 0.0, 8.0, 8.0),
        uni(4, 35.0),
    ));
    v.push(case(
        "thin 40x2 hip 45",
        rect(0.0, 0.0, 40.0, 2.0),
        uni(4, 45.0),
    ));
    v.push(case(
        "rect hip 60/30 mixed",
        r106.clone(),
        vec![Some(30.0), Some(60.0), Some(30.0), Some(60.0)],
    ));
    v.push(case(
        "rect 4 slopes",
        r106.clone(),
        vec![Some(25.0), Some(35.0), Some(45.0), Some(55.0)],
    ));
    v.push(case("rect hip 5 deg", r106.clone(), uni(4, 5.0)));
    v.push(case("rect hip 80 deg", r106.clone(), uni(4, 80.0)));
    v.push(case(
        "rect cw hip 30",
        rect(0.0, 0.0, 10.0, 6.0).into_iter().rev().collect(),
        uni(4, 30.0),
    ));
    v.push(case("rect hip oh 0.5", r106.clone(), uni(4, 30.0)).oh(0.5));
    v.push(
        case(
            "rect gable oh 0.6",
            r106.clone(),
            vec![Some(30.0), None, Some(30.0), None],
        )
        .oh(0.6),
    );
    v.push(case("rect hip oh 4 (> half width)", r106.clone(), uni(4, 30.0)).oh(4.0));
    v.push(
        case(
            "rect gable own eaves",
            r106.clone(),
            vec![Some(30.0), None, Some(30.0), None],
        )
        .eaves(vec![Some(1.2), Some(0.3), Some(0.4), Some(0.3)]),
    );
    v.push(
        case("rect hip own eaves", r106.clone(), uni(4, 30.0)).eaves(vec![
            Some(0.2),
            Some(0.8),
            None,
            Some(0.5),
        ]),
    );
    // orthogonal wings
    let l = pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 6.0),
        (6.0, 6.0),
        (6.0, 12.0),
        (0.0, 12.0),
    ]);
    let t = pts(&[
        (4.0, 0.0),
        (8.0, 0.0),
        (8.0, 6.0),
        (12.0, 6.0),
        (12.0, 10.0),
        (0.0, 10.0),
        (0.0, 6.0),
        (4.0, 6.0),
    ]);
    let u = pts(&[
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 10.0),
        (8.0, 10.0),
        (8.0, 4.0),
        (4.0, 4.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ]);
    let h = pts(&[
        (0.0, 0.0),
        (4.0, 0.0),
        (4.0, 4.0),
        (8.0, 4.0),
        (8.0, 0.0),
        (12.0, 0.0),
        (12.0, 12.0),
        (8.0, 12.0),
        (8.0, 8.0),
        (4.0, 8.0),
        (4.0, 12.0),
        (0.0, 12.0),
    ]);
    let plus = pts(&[
        (4.0, 0.0),
        (8.0, 0.0),
        (8.0, 4.0),
        (12.0, 4.0),
        (12.0, 8.0),
        (8.0, 8.0),
        (8.0, 12.0),
        (4.0, 12.0),
        (4.0, 8.0),
        (0.0, 8.0),
        (0.0, 4.0),
        (4.0, 4.0),
    ]);
    let comb = pts(&[
        (0.0, 0.0),
        (14.0, 0.0),
        (14.0, 10.0),
        (11.0, 10.0),
        (11.0, 4.0),
        (8.0, 4.0),
        (8.0, 10.0),
        (5.0, 10.0),
        (5.0, 4.0),
        (3.0, 4.0),
        (3.0, 10.0),
        (0.0, 10.0),
    ]);
    let stairs = pts(&[
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 3.0),
        (9.0, 3.0),
        (9.0, 6.0),
        (6.0, 6.0),
        (6.0, 9.0),
        (3.0, 9.0),
        (3.0, 12.0),
        (0.0, 12.0),
    ]);
    let z = pts(&[
        (0.0, 0.0),
        (8.0, 0.0),
        (8.0, 4.0),
        (14.0, 4.0),
        (14.0, 10.0),
        (6.0, 10.0),
        (6.0, 6.0),
        (0.0, 6.0),
    ]);
    let slit = pts(&[
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 10.0),
        (6.4, 10.0),
        (6.4, 3.0),
        (5.6, 3.0),
        (5.6, 10.0),
        (0.0, 10.0),
    ]);
    let notch = pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 3.0),
        (7.0, 3.0),
        (7.0, 6.0),
        (0.0, 6.0),
    ]);
    for (n, r) in [
        ("L", &l),
        ("T", &t),
        ("U", &u),
        ("H", &h),
        ("plus", &plus),
        ("comb E", &comb),
        ("stairs", &stairs),
        ("Z", &z),
        ("narrow slit courtyard", &slit),
        ("corner notch", &notch),
    ] {
        let k = r.len();
        v.push(case(&format!("{n} hip 30"), r.clone(), uni(k, 30.0)));
        v.push(case(&format!("{n} hip 30 oh 0.5"), r.clone(), uni(k, 30.0)).oh(0.5));
        v.push(case(
            &format!("{n} gable ends 35"),
            r.clone(),
            vert_gable(r, 35.0),
        ));
        v.push(
            case(
                &format!("{n} gable ends 35 oh 0.4"),
                r.clone(),
                vert_gable(r, 35.0),
            )
            .oh(0.4),
        );
        let mixed: Vec<Option<f64>> = (0..k)
            .map(|i| Some([22.0, 30.0, 38.0, 45.0][i % 4]))
            .collect();
        v.push(case(&format!("{n} mixed slopes"), r.clone(), mixed));
    }
    v.push(case("U hip oh 2.5 (slit closes)", u.clone(), uni(8, 30.0)).oh(2.5));
    v.push(case("slit hip oh 0.6 (slit closes)", slit.clone(), uni(8, 30.0)).oh(0.6));
    v.push(case("L own eaves", l.clone(), uni(6, 30.0)).eaves(vec![
        Some(0.9),
        None,
        None,
        Some(0.2),
        None,
        Some(0.6),
    ]));
    // cross gables: gable end on every wing end, hips elsewhere
    let l_cross: Vec<Option<f64>> =
        vec![Some(32.0), None, Some(32.0), Some(32.0), None, Some(32.0)];
    v.push(case("L cross gable", l.clone(), l_cross));
    let t_cross: Vec<Option<f64>> = vec![
        None,
        Some(32.0),
        None,
        Some(32.0),
        None,
        Some(32.0),
        None,
        Some(32.0),
    ];
    v.push(case("T cross gable", t.clone(), t_cross));
    // mansards
    v.push(case("rect mansard 70/20", r106.clone(), uni(4, 70.0)).mansard(2.0, Some(20.0)));
    v.push(case("rect mansard 70/flat", r106.clone(), uni(4, 70.0)).mansard(2.0, None));
    v.push(case("L mansard 65/25", l.clone(), uni(6, 65.0)).mansard(1.5, Some(25.0)));
    v.push(case("L mansard 65/flat", l.clone(), uni(6, 65.0)).mansard(1.5, None));
    v.push(case("rect mansard flat above ridge", r106.clone(), uni(4, 40.0)).mansard(9.0, None));
    v.push(
        case(
            "octagon mansard 60/20",
            ngon(8, 0.0, 0.0, 6.0, 6.0, 22.5),
            uni(8, 60.0),
        )
        .mansard(2.0, Some(20.0)),
    );
    // non-orthogonal
    v.push(case(
        "triangle hip 30",
        pts(&[(0.0, 0.0), (10.0, 0.0), (4.0, 7.0)]),
        uni(3, 30.0),
    ));
    v.push(
        case(
            "triangle hip oh 0.5",
            pts(&[(0.0, 0.0), (10.0, 0.0), (4.0, 7.0)]),
            uni(3, 30.0),
        )
        .oh(0.5),
    );
    v.push(case(
        "trapezoid hip 30",
        pts(&[(0.0, 0.0), (12.0, 0.0), (9.0, 6.0), (3.0, 6.0)]),
        uni(4, 30.0),
    ));
    v.push(case(
        "parallelogram hip 30",
        pts(&[(0.0, 0.0), (10.0, 0.0), (13.0, 6.0), (3.0, 6.0)]),
        uni(4, 30.0),
    ));
    v.push(case("rect rot 37 hip", rotate(&r106, 37.0), uni(4, 30.0)));
    v.push(case(
        "rect rot 37 gable",
        rotate(&r106, 37.0),
        vec![Some(30.0), None, Some(30.0), None],
    ));
    v.push(case("L rot 25 hip", rotate(&l, 25.0), uni(6, 30.0)));
    v.push(case("L rot 25 hip oh 0.5", rotate(&l, 25.0), uni(6, 30.0)).oh(0.5));
    v.push(case("T rot 63 hip", rotate(&t, 63.0), uni(8, 30.0)));
    v.push(case(
        "pentagon house",
        pts(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (5.0, 9.0), (0.0, 6.0)]),
        uni(5, 30.0),
    ));
    v.push(case(
        "kite",
        pts(&[(0.0, 0.0), (4.0, -3.0), (10.0, 0.0), (4.0, 8.0)]),
        uni(4, 30.0),
    ));
    let wing_a = pts(&[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (5.0, 5.0)]);
    v.push(case("angled wing 135", wing_a, uni(4, 30.0)));
    let vee = pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (16.0, 6.0),
        (12.0, 9.0),
        (8.0, 4.0),
        (0.0, 4.0),
    ]);
    v.push(case("V bent wing", vee.clone(), uni(6, 30.0)));
    v.push(case("V bent wing oh 0.5", vee, uni(6, 30.0)).oh(0.5));
    let arrow = pts(&[
        (0.0, 2.0),
        (6.0, 2.0),
        (6.0, 0.0),
        (12.0, 4.0),
        (6.0, 8.0),
        (6.0, 6.0),
        (0.0, 6.0),
    ]);
    v.push(case("arrow concave", arrow, uni(7, 30.0)));
    let star: Vec<V2> = (0..10)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / 10.0;
            let r = if i % 2 == 0 { 8.0 } else { 4.0 };
            v2(r * t.cos(), r * t.sin())
        })
        .collect();
    v.push(case("star 5", star.clone(), uni(10, 30.0)));
    v.push(case("star 5 oh 0.4", star, uni(10, 30.0)).oh(0.4));
    // curved-ish
    for (n, k) in [(6, 6usize), (8, 8), (16, 16), (32, 32), (64, 64)] {
        v.push(case(
            &format!("circle {n}-gon hip 30"),
            ngon(k, 0.0, 0.0, 5.0, 5.0, 0.0),
            uni(k, 30.0),
        ));
    }
    v.push(
        case(
            "circle 32-gon oh 0.5",
            ngon(32, 0.0, 0.0, 5.0, 5.0, 0.0),
            uni(32, 30.0),
        )
        .oh(0.5),
    );
    v.push(case(
        "ellipse 48-gon 12x6",
        ngon(48, 0.0, 0.0, 6.0, 3.0, 0.0),
        uni(48, 30.0),
    ));
    v.push(
        case(
            "ellipse 48-gon 12x6 oh 0.4",
            ngon(48, 0.0, 0.0, 6.0, 3.0, 0.0),
            uni(48, 30.0),
        )
        .oh(0.4),
    );
    // rounded rectangle: corner arcs of 8 steps
    let mut rr: Vec<V2> = vec![];
    for (cx, cy, a0) in [
        (8.0, 2.0, -90.0f64),
        (8.0, 4.0, 0.0),
        (2.0, 4.0, 90.0),
        (2.0, 2.0, 180.0),
    ] {
        for s in 0..=8 {
            let a = (a0 + 90.0 * s as f64 / 8.0).to_radians();
            rr.push(v2(cx + 2.0 * a.cos(), cy + 2.0 * a.sin()));
        }
    }
    let rrn = rr.len();
    v.push(case("rounded rectangle 36", rr.clone(), uni(rrn, 30.0)));
    v.push(case("rounded rectangle 36 oh 0.5", rr, uni(rrn, 30.0)).oh(0.5));
    let half: Vec<V2> = {
        let mut p: Vec<V2> = (0..=16)
            .map(|i| {
                let a = std::f64::consts::PI * i as f64 / 16.0;
                v2(6.0 * a.cos(), 6.0 * a.sin())
            })
            .collect();
        p.dedup_by(|a, b| (*a - *b).len() < 1e-12);
        p
    };
    let hn = half.len();
    v.push(case("half circle + diameter", half, uni(hn, 30.0)));
    // short and near-collinear edges
    let jog = |d: f64| {
        pts(&[
            (0.0, 0.0),
            (5.0, 0.0),
            (5.0, d),
            (5.0 + d, d),
            (5.0 + d, 0.0),
            (10.0, 0.0),
            (10.0, 6.0),
            (0.0, 6.0),
        ])
    };
    for (n, d) in [("1 cm", 0.01), ("1 mm", 0.001), ("20 cm", 0.2)] {
        v.push(case(&format!("rect with {n} notch"), jog(d), uni(8, 30.0)));
    }
    for (n, d) in [("1e-7", 1e-7), ("1e-5", 1e-5), ("1e-3", 1e-3)] {
        let r = pts(&[(0.0, 0.0), (5.0, -d), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]);
        v.push(case(
            &format!("rect near-collinear vertex {n}"),
            r,
            uni(5, 30.0),
        ));
    }
    for (n, d) in [("5 cm", 0.05), ("2 cm", 0.02)] {
        let r = pts(&[
            (d, 0.0),
            (10.0 - d, 0.0),
            (10.0, d),
            (10.0, 6.0 - d),
            (10.0 - d, 6.0),
            (d, 6.0),
            (0.0, 6.0 - d),
            (0.0, d),
        ]);
        v.push(case(&format!("rect chamfer {n}"), r, uni(8, 30.0)));
    }
    let mut arc: Vec<V2> = vec![v2(0.0, 0.0)];
    for i in 1..20 {
        let x = 10.0 * i as f64 / 20.0;
        let sag = 0.002 * (1.0 - ((x - 5.0) / 5.0).powi(2));
        arc.push(v2(x, -sag));
    }
    arc.extend(pts(&[(10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]));
    let an = arc.len();
    v.push(case(
        "rect, one long edge 20 points sag 2 mm",
        arc,
        uni(an, 30.0),
    ));
    let mid: Vec<V2> = pts(&[
        (0.0, 0.0),
        (2.5, 0.0),
        (5.0, 0.0),
        (7.5, 0.0),
        (10.0, 0.0),
        (10.0, 3.0),
        (10.0, 6.0),
        (5.0, 6.0),
        (0.0, 6.0),
        (0.0, 3.0),
    ]);
    v.push(case("rect with mid-edge points", mid, uni(10, 30.0)));
    let dup = pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 0.0),
        (10.0, 6.0),
        (0.0, 6.0),
    ]);
    v.push(case(
        "rect with a duplicated vertex",
        dup.clone(),
        uni(5, 30.0),
    ));
    v.push(case(
        "duplicated vertex, mixed slopes",
        dup,
        vec![Some(30.0), Some(60.0), Some(45.0), Some(30.0), Some(30.0)],
    ));
    // collinear edges with different slopes
    let split = pts(&[(0.0, 0.0), (6.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]);
    v.push(case(
        "long edge split, slopes 30/45",
        split,
        vec![Some(30.0), Some(45.0), Some(30.0), Some(30.0), Some(30.0)],
    ));
    let split_g = pts(&[(0.0, 0.0), (6.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]);
    v.push(case(
        "long edge split, 30 and gable",
        split_g,
        vec![Some(30.0), None, Some(30.0), Some(30.0), Some(30.0)],
    ));
    // simultaneous events
    v.push(case(
        "two squares side by side",
        pts(&[
            (0.0, 0.0),
            (8.0, 0.0),
            (16.0, 0.0),
            (16.0, 8.0),
            (8.0, 8.0),
            (0.0, 8.0),
        ]),
        uni(6, 30.0),
    ));
    v.push(case(
        "rect 8x8 gable",
        rect(0.0, 0.0, 8.0, 8.0),
        vec![Some(30.0), None, Some(30.0), None],
    ));
    // degenerate input: refuse, never panic or hang
    v.push(
        case(
            "bow tie",
            pts(&[(0.0, 0.0), (10.0, 6.0), (10.0, 0.0), (0.0, 6.0)]),
            uni(4, 30.0),
        )
        .refuse(),
    );
    v.push(case("two points", pts(&[(0.0, 0.0), (10.0, 0.0)]), uni(2, 30.0)).refuse());
    v.push(
        case(
            "collinear points",
            pts(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)]),
            uni(3, 30.0),
        )
        .refuse(),
    );
    v.push(
        case(
            "slope 0",
            r106.clone(),
            vec![Some(0.0), Some(30.0), Some(30.0), Some(30.0)],
        )
        .refuse(),
    );
    v.push(
        case(
            "slope 90",
            r106.clone(),
            vec![Some(90.0), Some(30.0), Some(30.0), Some(30.0)],
        )
        .refuse(),
    );
    v.push(
        case(
            "slope NaN",
            r106.clone(),
            vec![Some(f64::NAN), Some(30.0), Some(30.0), Some(30.0)],
        )
        .refuse(),
    );
    v.push(case("all gables", r106.clone(), vec![None; 4]).refuse());
    v.push(
        case(
            "touching ring (figure 8 at a vertex)",
            pts(&[
                (0.0, 0.0),
                (6.0, 0.0),
                (6.0, 6.0),
                (3.0, 3.0),
                (0.0, 6.0),
                (0.0, 0.0),
                (-6.0, 0.0),
                (-6.0, -6.0),
                (0.0, -6.0),
            ]),
            uni(9, 30.0),
        )
        .refuse(),
    );
    // random star-shaped outlines
    for seed in 1..=24u64 {
        let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
        let k = 5 + (rng.next() * 9.0) as usize;
        let mut ang: Vec<f64> = (0..k)
            .map(|i| (i as f64 + 0.15 + 0.7 * rng.next()) / k as f64 * std::f64::consts::TAU)
            .collect();
        ang.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let ring: Vec<V2> = ang
            .iter()
            .map(|a| {
                let r = 3.0 + 7.0 * rng.next();
                v2(r * a.cos(), r * a.sin())
            })
            .collect();
        let sl: Vec<Option<f64>> = (0..k)
            .map(|_| Some([20.0, 30.0, 45.0][(rng.next() * 3.0) as usize % 3]))
            .collect();
        v.push(case(
            &format!("random star {seed} ({k} pts) mixed"),
            ring.clone(),
            sl,
        ));
        v.push(case(
            &format!("random star {seed} ({k} pts) 30"),
            ring,
            uni(k, 30.0),
        ));
    }
    // random outlines with gables and per-edge slopes, and far from the origin
    for seed in 1..=30u64 {
        let mut rng = Rng(seed.wrapping_mul(0xA24B_AED4_963E_E407) | 1);
        let k = 5 + (rng.next() * 16.0) as usize;
        let mut ang: Vec<f64> = (0..k)
            .map(|i| (i as f64 + 0.1 + 0.8 * rng.next()) / k as f64 * std::f64::consts::TAU)
            .collect();
        ang.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let (ox, oy) = if seed % 3 == 0 {
            (512_000.0, 5_400_000.0)
        } else {
            (0.0, 0.0)
        };
        let ring: Vec<V2> = ang
            .iter()
            .map(|a| {
                let r = 2.0 + 9.0 * rng.next();
                v2(ox + r * a.cos(), oy + r * a.sin())
            })
            .collect();
        let mut sl: Vec<Option<f64>> = (0..k)
            .map(|_| (rng.next() > 0.25).then(|| 15.0 + (rng.next() * 40.0).floor()))
            .collect();
        sl[0] = Some(30.0);
        let oh = if seed % 2 == 0 { 0.3 } else { 0.0 };
        v.push(case(&format!("random gable star {seed} ({k} pts)"), ring, sl).oh(oh));
    }
    for seed in 700..=760u64 {
        let Some(r) = polyomino(seed) else { continue };
        let k = r.len();
        if k < 8 || v.len() > 400 {
            continue;
        }
        let mut rng = Rng(seed | 1);
        let mut sl: Vec<Option<f64>> = (0..k)
            .map(|_| (rng.next() > 0.3).then(|| 20.0 + (rng.next() * 3.0).floor() * 10.0))
            .collect();
        sl[0] = Some(30.0);
        v.push(case(
            &format!("polyomino {seed} ({k} pts) random slopes and gables"),
            r,
            sl,
        ));
    }
    // thin slot between two wings, thin neck
    let slot = pts(&[
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 8.0),
        (6.001, 8.0),
        (6.001, 2.0),
        (5.999, 2.0),
        (5.999, 8.0),
        (0.0, 8.0),
    ]);
    v.push(case("2 mm slot between wings", slot, uni(8, 30.0)));
    let neck = pts(&[
        (0.0, 0.0),
        (5.0, 0.0),
        (5.0, 2.9),
        (8.0, 2.9),
        (8.0, 0.0),
        (13.0, 0.0),
        (13.0, 6.0),
        (8.0, 6.0),
        (8.0, 3.1),
        (5.0, 3.1),
        (5.0, 6.0),
        (0.0, 6.0),
    ]);
    v.push(case("20 cm neck between rooms", neck, uni(12, 30.0)));
    // random orthogonal polyominoes
    let mut made = 0;
    let mut seed = 100u64;
    while made < 30 && seed < 600 {
        seed += 1;
        let Some(r) = polyomino(seed) else { continue };
        if r.len() < 6 {
            continue;
        }
        made += 1;
        let k = r.len();
        v.push(case(
            &format!("polyomino {seed} ({k} pts) hip 30"),
            r.clone(),
            uni(k, 30.0),
        ));
        if made % 2 == 0 {
            v.push(case(
                &format!("polyomino {seed} ({k} pts) gable ends"),
                r.clone(),
                vert_gable(&r, 33.0),
            ));
        } else {
            v.push(
                case(
                    &format!("polyomino {seed} ({k} pts) hip oh 0.3"),
                    r,
                    uni(k, 30.0),
                )
                .oh(0.3),
            );
        }
    }
    v
}

// ---------- checks ----------

fn orient(ring: &[V2], slopes: &[Option<f64>]) -> (Vec<V2>, Vec<Option<f64>>) {
    let n = ring.len();
    if poly::area(ring) < 0.0 {
        (
            (0..n).map(|j| ring[n - 1 - j]).collect(),
            (0..n).map(|j| slopes[(2 * n - 2 - j) % n]).collect(),
        )
    } else {
        (ring.to_vec(), slopes.to_vec())
    }
}

fn is_convex(r: &[V2]) -> bool {
    let n = r.len();
    (0..n).all(|i| (r[(i + 1) % n] - r[i]).cross(r[(i + 2) % n] - r[(i + 1) % n]) >= -1e-12)
}

fn dist_seg(p: V2, a: V2, b: V2) -> f64 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0);
    (a + d * t - p).len()
}

fn linf_box(p: V2, a: V2, b: V2) -> f64 {
    let dx = (a.x.min(b.x) - p.x).max(p.x - a.x.max(b.x)).max(0.0);
    let dy = (a.y.min(b.y) - p.y).max(p.y - a.y.max(b.y)).max(0.0);
    dx.max(dy)
}

enum Oracle {
    None,
    Convex,
    Ortho(f64),
}

fn oracle_of(c: &Case) -> Oracle {
    if c.mansard.is_some() || c.ring.len() < 3 {
        return Oracle::None;
    }
    let (ring, sl) = orient(&c.ring, &c.slopes);
    if sl.iter().all(|s| s.is_none()) {
        return Oracle::None;
    }
    if is_convex(&ring) {
        return Oracle::Convex;
    }
    let n = ring.len();
    let axis = (0..n).all(|i| {
        let d = ring[(i + 1) % n] - ring[i];
        d.x.abs() < 1e-12 || d.y.abs() < 1e-12
    });
    if axis {
        if let Some(Some(s0)) = sl.first() {
            if sl.iter().all(|s| s.is_some_and(|x| (x - s0).abs() < 1e-12)) {
                return Oracle::Ortho(*s0);
            }
        }
    }
    Oracle::None
}

fn oracle_z(c: &Case, o: &Oracle, p: V2) -> Option<f64> {
    let (ring, sl) = orient(&c.ring, &c.slopes);
    let n = ring.len();
    match o {
        Oracle::None => None,
        Oracle::Convex => {
            // edges i and i+1 on one line with different slopes: a step stands between them, so each
            // plane ends at the perpendicular through their common point
            let step = |i: usize| {
                let j = (i + 1) % n;
                let (d, e) = (ring[j] - ring[i], ring[(j + 1) % n] - ring[j]);
                d.len().min(e.len()) > 0.0
                    && d.cross(e).abs() < 1e-12 * d.len() * e.len()
                    && sl[i] != sl[j]
            };
            let mut z = f64::MAX;
            for i in 0..n {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                if (b - a).len() == 0.0 {
                    continue;
                }
                if let Some(d) = sl[i] {
                    let dir = (b - a) * (1.0 / (b - a).len());
                    if step((i + n - 1) % n) && dir.dot(p - a) < 0.0
                        || step(i) && dir.dot(p - b) > 0.0
                    {
                        continue;
                    }
                    let dist = v2(-dir.y, dir.x).dot(p - a);
                    z = z.min(dist * d.to_radians().tan());
                }
            }
            Some(3.0 + z)
        }
        Oracle::Ortho(deg) => {
            let d = (0..n)
                .map(|i| linf_box(p, ring[i], ring[(i + 1) % n]))
                .fold(f64::MAX, f64::min);
            Some(3.0 + d * deg.to_radians().tan())
        }
    }
}

struct Vertices {
    pts: Vec<V3>,
}
impl Vertices {
    fn id(&mut self, p: V3) -> usize {
        if let Some(i) = self.pts.iter().position(|q| (*q - p).len() < 1e-6) {
            return i;
        }
        self.pts.push(p);
        self.pts.len() - 1
    }
}

/// Edge use counts after splitting every edge at the vertices that lie on it.
fn surface_check(roof: &Roof, z0: f64, plain_eave: bool, out: &mut Vec<String>) {
    let mut vs = Vertices { pts: vec![] };
    let faces: Vec<Vec<usize>> = roof
        .faces
        .iter()
        .map(|f| f.pts.iter().map(|&p| vs.id(p)).collect())
        .collect();
    let mut uses: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for f in &faces {
        for i in 0..f.len() {
            let (a, b) = (f[i], f[(i + 1) % f.len()]);
            if a == b {
                continue;
            }
            let (pa, pb) = (vs.pts[a], vs.pts[b]);
            let d = pb - pa;
            let l2 = d.dot(d);
            let mut on: Vec<(f64, usize)> = vec![(0.0, a), (1.0, b)];
            for (k, q) in vs.pts.iter().enumerate() {
                if k == a || k == b {
                    continue;
                }
                let t = (*q - pa).dot(d) / l2;
                if t > 0.0 && t < 1.0 && (pa + d * t - *q).len() < 1e-6 {
                    on.push((t, k));
                }
            }
            on.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
            for w in on.windows(2) {
                let (p, q) = (w[0].1, w[1].1);
                *uses.entry((p.min(q), p.max(q))).or_default() += 1;
            }
        }
    }
    let over: Vec<_> = uses.iter().filter(|e| *e.1 > 2).collect();
    if !over.is_empty() {
        let (e, c) = over[0];
        out.push(format!(
            "NONMANIFOLD {} edges used 3+ times, e.g. {:?}-{:?} x{c}",
            over.len(),
            vs.pts[e.0],
            vs.pts[e.1]
        ));
    }
    let mut deg: BTreeMap<usize, usize> = BTreeMap::new();
    let mut bnd = 0;
    for (e, &c) in &uses {
        if c == 1 {
            bnd += 1;
            *deg.entry(e.0).or_default() += 1;
            *deg.entry(e.1).or_default() += 1;
            if plain_eave && (vs.pts[e.0].z - z0).abs() > 1e-6 && (vs.pts[e.1].z - z0).abs() > 1e-6
            {
                out.push(format!(
                    "OPEN boundary edge above the eave plane {:?}-{:?}",
                    vs.pts[e.0], vs.pts[e.1]
                ));
                break;
            }
        }
    }
    let odd: Vec<usize> = deg.iter().filter(|e| e.1 % 2 == 1).map(|e| *e.0).collect();
    if !odd.is_empty() {
        out.push(format!(
            "OPEN {} boundary vertices of odd degree (of {bnd} boundary edges), e.g. {:?}",
            odd.len(),
            vs.pts[odd[0]]
        ));
    }
}

fn check_roof(c: &Case, roof: &Roof, out: &mut Vec<String>) {
    let (ring, _) = orient(&c.ring, &c.slopes);
    let scale = ring.iter().map(|p| p.len()).fold(1.0, f64::max);
    let mut allowed: Vec<f64> = c.slopes.iter().flatten().copied().collect();
    if let Some((_, up)) = c.mansard {
        allowed.push(up.unwrap_or(0.0));
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in &ring {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let diag = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    let smax = allowed.iter().cloned().fold(0.0, f64::max);
    // faces
    let (mut bad_plane, mut bad_slope, mut down, mut sliver, mut nonsimple, mut high) =
        (0, 0, 0, 0, 0, 0);
    let mut first_slope = String::new();
    for f in &roof.faces {
        let nn = newell(&f.pts);
        let len = nn.len();
        if len < 1e-12 {
            out.push("DEGENERATE face of zero area".into());
            continue;
        }
        let cen = f.pts.iter().fold(v3(0.0, 0.0, 0.0), |a, &p| a + p) * (1.0 / f.pts.len() as f64);
        let dev = f
            .pts
            .iter()
            .map(|&p| ((p - cen).dot(nn) / len).abs())
            .fold(0.0, f64::max);
        if dev > 1e-6 * (1.0 + scale) {
            bad_plane += 1;
        }
        if f.sloped {
            if nn.z <= 0.0 {
                down += 1;
            }
            let ang = nn.x.hypot(nn.y).atan2(nn.z.abs()).to_degrees();
            if !allowed.iter().any(|a| (a - ang).abs() < 1e-3) {
                bad_slope += 1;
                if first_slope.is_empty() {
                    first_slope = format!("{ang:.3} deg, input {allowed:?}");
                }
            }
            let pl = plan(f);
            let a = poly::area(&pl).abs();
            let per: f64 = (0..pl.len())
                .map(|i| (pl[(i + 1) % pl.len()] - pl[i]).len())
                .sum();
            if a < 1e-5 || (per > 0.0 && 4.0 * a / per < 1e-3) {
                sliver += 1;
            }
            if poly::simple_ring(&pl, 1e-9).is_err() {
                nonsimple += 1;
            }
        } else if nn.z.abs() > 1e-6 * len {
            out.push("GABLE face not vertical".into());
        }
        if f.pts
            .iter()
            .any(|p| p.z - roof.eave_z > smax.to_radians().tan() * (diag + 2.0 * c.overhang + 1.0))
        {
            high += 1;
        }
    }
    let eave_max = c.eaves.iter().flatten().cloned().fold(c.overhang, f64::max);
    let reach = (diag + 4.0 * eave_max + 1.0) * 4.0;
    if roof.faces.iter().any(|f| {
        f.pts
            .iter()
            .any(|p| p.x < x0 - reach || p.x > x1 + reach || p.y < y0 - reach || p.y > y1 + reach)
    }) {
        out.push("SPIKE vertex far outside the outline".into());
    }
    for (n, what) in [
        (bad_plane, "NONPLANAR faces"),
        (bad_slope, "WRONG-SLOPE faces"),
        (down, "faces turned DOWN"),
        (sliver, "SLIVER faces (area < 1e-5 m2 or width < 1 mm)"),
        (nonsimple, "faces whose plan SELF-TOUCHES"),
        (high, "SPIKE faces above any possible height"),
    ] {
        if n > 0 {
            let extra = if what.starts_with("WRONG") {
                format!(" ({first_slope})")
            } else {
                String::new()
            };
            out.push(format!("{n} {what}{extra}"));
        }
    }
    surface_check(
        roof,
        roof.eave_z,
        c.eaves.is_empty() && c.mansard.is_none(),
        out,
    );
    // coverage and reference heights
    let orc = oracle_of(c);
    let mut rng = Rng(0xC0FFEE);
    let (mut gaps, mut overlaps, mut outside, mut tested) = (0, 0, 0, 0);
    let (mut worst, mut worst_at) = (0.0f64, v2(0.0, 0.0));
    let mut first_gap = None;
    let plain = c.overhang == 0.0 && c.eaves.is_empty();
    let rr = &ring;
    for _ in 0..1500 {
        let p = v2(x0 + (x1 - x0) * rng.next(), y0 + (y1 - y0) * rng.next());
        let near = (0..rr.len())
            .map(|i| dist_seg(p, rr[i], rr[(i + 1) % rr.len()]))
            .fold(f64::MAX, f64::min);
        if near < 1e-4 {
            continue;
        }
        let inside = poly::contains(&[rr.clone()], p);
        let mut hit: Vec<&RoofFace> = vec![];
        let mut seam = false;
        for f in roof.faces.iter().filter(|f| f.sloped) {
            match crate::predicates::point_in_ring(p, &plan(f)) {
                1 => hit.push(f),
                0 => seam = true,
                _ => {}
            }
        }
        if seam {
            continue;
        }
        if inside {
            tested += 1;
            match hit.len() {
                0 => {
                    gaps += 1;
                    first_gap.get_or_insert(p);
                }
                1 => {
                    if let Some(want) = oracle_z(c, &orc, p) {
                        let got = plane_z(hit[0], p);
                        if (got - want).abs() > worst {
                            worst = (got - want).abs();
                            worst_at = p;
                        }
                    }
                }
                _ => overlaps += 1,
            }
        } else if plain && !hit.is_empty() {
            outside += 1;
        }
    }
    if gaps > 0 {
        out.push(format!(
            "GAP {gaps}/{tested} plan points inside the outline have no roof face, e.g. {:?}",
            first_gap.unwrap()
        ));
    }
    if overlaps > 0 {
        out.push(format!(
            "OVERLAP {overlaps}/{tested} plan points are covered by two or more faces"
        ));
    }
    if outside > 0 {
        out.push(format!(
            "OUTSIDE {outside} points outside an outline without overhang carry a roof face"
        ));
    }
    if worst > 1e-6 * (1.0 + scale) {
        out.push(format!(
            "HEIGHT differs from the exact reference by {worst:.4} m at ({:.2}, {:.2})",
            worst_at.x, worst_at.y
        ));
    }
}

/// Wall tops: the underside along chords (diagonals, outline edges, ridge and hip lines) must be
/// a continuous run, equal to the underside at interior points, and inside the height range.
fn check_walls(c: &Case, roof: &Roof, out: &mut Vec<String>) {
    let t = 0.02;
    let (ring, _) = orient(&c.ring, &c.slopes);
    let n = ring.len();
    let mut rng = Rng(0xBEEF ^ (c.name.len() as u64 * 7919));
    let mut chords: Vec<(&str, V2, V2)> = vec![];
    for _ in 0..6 {
        let (i, j) = (
            (rng.next() * n as f64) as usize % n,
            (rng.next() * n as f64) as usize % n,
        );
        if i != j {
            chords.push(("diagonal", ring[i], ring[j]));
        }
    }
    for i in 0..n {
        chords.push(("outline edge", ring[i], ring[(i + 1) % n]));
    }
    for l in roof
        .lines
        .iter()
        .filter(|l| !matches!(l.kind, LineKind::Eave | LineKind::Rake))
    {
        chords.push(("roof line", v2(l.a.x, l.a.y), v2(l.b.x, l.b.y)));
    }
    let top = roof
        .faces
        .iter()
        .flat_map(|f| f.pts.iter())
        .map(|p| p.z)
        .fold(f64::MIN, f64::max);
    let low = roof
        .faces
        .iter()
        .flat_map(|f| f.pts.iter())
        .map(|p| p.z)
        .fold(f64::MAX, f64::min);
    let smax = c
        .slopes
        .iter()
        .flatten()
        .cloned()
        .fold(0.0, f64::max)
        .max(c.mansard.and_then(|m| m.1).unwrap_or(0.0));
    let drop = t / smax.to_radians().cos().max(0.01);
    let rings: Vec<Vec<V2>> = roof.faces.iter().filter(|f| f.sloped).map(plan).collect();
    let mut seen: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    for (kind, a, b) in chords {
        let l = (b - a).len();
        if l < 0.05 {
            continue;
        }
        let runs = roof.underside_runs(a, b, t);
        let mut bad = |what: String| {
            let e = seen.entry(kind).or_insert((0, what.clone()));
            e.0 += 1;
        };
        for r in &runs {
            if r.windows(2).any(|w| w[1].0 < w[0].0 - 1e-9) {
                bad("run goes backwards".into());
            }
            if r.iter()
                .any(|p| !(p.1 <= top + 1e-6 && p.1 >= low - drop - 1e-6))
            {
                bad(format!("underside outside [{:.3}, {:.3}]", low - drop, top));
            }
        }
        if kind == "roof line" {
            let covered: f64 = runs
                .iter()
                .map(|r| r.last().unwrap().0 - r.first().unwrap().0)
                .sum();
            if covered < l - 1e-4 {
                bad(format!(
                    "a line of the roof is covered {covered:.3} of {l:.3} m"
                ));
            }
            continue;
        }
        if kind == "outline edge" {
            continue;
        }
        for k in 0..120 {
            let s = (k as f64 + 0.37) / 120.0;
            let p = a + (b - a) * s;
            let near = rings
                .iter()
                .flat_map(|r| (0..r.len()).map(move |i| dist_seg(p, r[i], r[(i + 1) % r.len()])))
                .fold(f64::MAX, f64::min);
            if near < 0.1 {
                continue;
            }
            let want = roof.underside_at(p, t);
            let u = s * l;
            let got = runs.iter().find_map(|r| {
                let (f, e) = (r.first()?, r.last()?);
                if u < f.0 - 1e-9 || u > e.0 + 1e-9 {
                    return None;
                }
                r.windows(2)
                    .find(|w| u >= w[0].0 && u <= w[1].0 && w[1].0 > w[0].0)
                    .map(|w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0))
            });
            match (want, got) {
                (Some(_), None) => bad(format!("no underside at u={u:.3} where the roof is")),
                (None, Some(_)) => bad(format!("underside at u={u:.3} outside the roof")),
                (Some(x), Some(y)) if (x - y).abs() > 1e-5 => {
                    bad(format!("underside {y:.4} vs {x:.4} at u={u:.3}"))
                }
                _ => {}
            }
        }
    }
    for (k, (cnt, what)) in seen {
        out.push(format!("WALL {k}: {cnt} problems, first: {what}"));
    }
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
}

fn same_roof(a: &Roof, b: &Roof, k: f64, tag: &str, out: &mut Vec<String>) {
    let (qa, qb) = (a.quantities(), b.quantities());
    let pairs = [
        ("plan area", qa.plan_area * k * k, qb.plan_area),
        ("area", qa.area * k * k, qb.area),
        ("volume", qa.volume_under * k * k * k, qb.volume_under),
        ("ridge", qa.ridge * k, qb.ridge),
        ("hip", qa.hip * k, qb.hip),
        ("valley", qa.valley * k, qb.valley),
    ];
    for (n, x, y) in pairs {
        if !close(x, y, 1e-6) {
            out.push(format!("{tag}: {n} {x:.6} vs {y:.6}"));
        }
    }
    if a.faces.len() != b.faces.len() {
        out.push(format!(
            "{tag}: {} faces vs {}",
            a.faces.len(),
            b.faces.len()
        ));
    }
}

fn variants(c: &Case, base: &Roof, out: &mut Vec<String>) {
    let n = c.ring.len();
    let fp = c.footprint();
    let eaves_of = |k: usize| -> Vec<Option<f64>> {
        (0..n)
            .map(|j| c.eaves.get((j + k) % n).copied().flatten())
            .collect()
    };
    let run =
        |fp: &Footprint, e: &[Option<f64>]| catch_unwind(AssertUnwindSafe(|| fp.build_eaves(e)));
    let has_eaves = !c.eaves.is_empty();
    // start vertex
    for k in [1, n / 2] {
        if k == 0 || k >= n {
            continue;
        }
        let f2 = Footprint {
            ring: (0..n).map(|j| c.ring[(j + k) % n]).collect(),
            slopes: (0..n).map(|j| c.slopes[(j + k) % n]).collect(),
            ..fp.clone()
        };
        let e = if has_eaves { eaves_of(k) } else { vec![] };
        match run(&f2, &e) {
            Ok(Ok(r)) => same_roof(base, &r, 1.0, &format!("START+{k}"), out),
            Ok(Err(er)) => out.push(format!("START+{k}: refused {er:?}")),
            Err(_) => out.push(format!("START+{k}: PANIC")),
        }
    }
    // winding
    if !has_eaves {
        let f2 = Footprint {
            ring: (0..n).map(|j| c.ring[n - 1 - j]).collect(),
            slopes: (0..n).map(|j| c.slopes[(2 * n - 2 - j) % n]).collect(),
            ..fp.clone()
        };
        match run(&f2, &[]) {
            Ok(Ok(r)) => same_roof(base, &r, 1.0, "REVERSED", out),
            Ok(Err(er)) => out.push(format!("REVERSED: refused {er:?}")),
            Err(_) => out.push("REVERSED: PANIC".into()),
        }
    }
    // position and scale
    let moved = Footprint {
        ring: c
            .ring
            .iter()
            .map(|p| v2(p.x + 3000.0, p.y - 2000.0))
            .collect(),
        ..fp.clone()
    };
    let e = c.eaves.clone();
    match run(&moved, &e) {
        Ok(Ok(r)) => same_roof(base, &r, 1.0, "MOVED 3 km", out),
        Ok(Err(er)) => out.push(format!("MOVED 3 km: refused {er:?}")),
        Err(_) => out.push("MOVED 3 km: PANIC".into()),
    }
    let big = Footprint {
        ring: c.ring.iter().map(|p| *p * 10.0).collect(),
        overhang: c.overhang * 10.0,
        base_z: fp.base_z * 10.0,
        mansard: c.mansard.map(|(h, u)| (h * 10.0, u)),
        ..fp.clone()
    };
    let e: Vec<Option<f64>> = c.eaves.iter().map(|o| o.map(|x| x * 10.0)).collect();
    match run(&big, &e) {
        Ok(Ok(r)) => same_roof(base, &r, 10.0, "SCALE x10", out),
        Ok(Err(er)) => out.push(format!("SCALE x10: refused {er:?}")),
        Err(_) => out.push("SCALE x10: PANIC".into()),
    }
}

fn json(c: &Case, roof: &Roof) -> String {
    let ring: Vec<String> = c
        .ring
        .iter()
        .map(|p| format!("[{:.4},{:.4}]", p.x, p.y))
        .collect();
    let faces: Vec<String> = roof
        .faces
        .iter()
        .map(|f| {
            let p: Vec<String> = f
                .pts
                .iter()
                .map(|p| format!("[{:.4},{:.4},{:.4}]", p.x, p.y, p.z))
                .collect();
            format!("{{\"s\":{},\"p\":[{}]}}", f.sloped, p.join(","))
        })
        .collect();
    format!(
        "{{\"ring\":[{}],\"faces\":[{}]}}",
        ring.join(","),
        faces.join(",")
    )
}

/// One case: None when clean, else the list of failures.
fn judge(c: &Case) -> Vec<String> {
    let t0 = web_time::Instant::now();
    let mut out: Vec<String> = vec![];
    let fp = c.footprint();
    let built = catch_unwind(AssertUnwindSafe(|| fp.build_eaves(&c.eaves)));
    match (built, c.expect) {
        (Err(_), _) => out.push("PANIC in build".into()),
        (Ok(Err(e)), Expect::Ok) => out.push(format!("REFUSED {e:?}")),
        (Ok(Err(_)), Expect::Refuse) => {}
        (Ok(Ok(_)), Expect::Refuse) => {
            out.push("ACCEPTED an outline that cannot carry a roof".into())
        }
        (Ok(Ok(roof)), Expect::Ok) => {
            println!("CASE {}\t{}", c.name, json(c, &roof));
            let r = catch_unwind(AssertUnwindSafe(|| {
                let mut o = vec![];
                check_roof(c, &roof, &mut o);
                check_walls(c, &roof, &mut o);
                variants(c, &roof, &mut o);
                o
            }));
            match r {
                Ok(o) => out.extend(o),
                Err(_) => out.push("PANIC in checks".into()),
            }
        }
    }
    let ms = t0.elapsed().as_millis();
    if ms > 3000 {
        out.push(format!("SLOW {ms} ms"));
    }
    out
}

#[test]
fn corpus_every_outline_gets_a_correct_roof() {
    let cases = corpus();
    let mut report = vec![];
    let mut bad = 0;
    for c in &cases {
        let f = judge(c);
        if f.is_empty() {
            println!("ROW ok\t{}", c.name);
        } else {
            bad += 1;
            for line in &f {
                println!("ROW FAIL\t{}\t{}", c.name, line);
            }
            report.push(format!("{}: {}", c.name, f.join(" | ")));
        }
    }
    println!("CORPUS {} cases, {} with failures", cases.len(), bad);
    assert!(
        report.is_empty(),
        "{} of {} corpus cases fail:\n{}",
        bad,
        cases.len(),
        report.join("\n")
    );
}

/// Axis-parallel outlines as floor plates come out of polygon offsets: stepped, L, U, events at
/// equal or almost equal heights, repeated and collinear points, very short edges.
fn plate_outlines() -> Vec<(String, Vec<V2>)> {
    let mut base: Vec<(String, Vec<V2>)> = vec![];
    for (w, d) in [(12.0, 12.0), (24.0, 12.0), (30.0, 18.6), (43.2, 16.2), (18.6, 18.6000001)] {
        base.push((format!("rect {w}x{d}"), rect(0.0, 0.0, w, d)));
        for s in [w / 2.0, w / 3.0, d / 2.0, 0.001] {
            for t in [d / 2.0, d / 3.0, 0.001] {
                base.push((
                    format!("L {w}x{d} cut {s}x{t}"),
                    pts(&[(0.0, 0.0), (w, 0.0), (w, d - t), (w - s, d - t), (w - s, d), (0.0, d)]),
                ));
                base.push((
                    format!("U {w}x{d} notch {s}x{t}"),
                    pts(&[(0.0, 0.0), (w, 0.0), (w, d), (w - (w - s) / 2.0, d), (w - (w - s) / 2.0, d - t), ((w - s) / 2.0, d - t), ((w - s) / 2.0, d), (0.0, d)]),
                ));
                base.push((
                    format!("steps {w}x{d} by {s}x{t}"),
                    pts(&[(0.0, 0.0), (w, 0.0), (w, d / 3.0), (w - s / 2.0, d / 3.0), (w - s / 2.0, d - t / 2.0), (w - s, d - t / 2.0), (w - s, d), (0.0, d)]),
                ));
            }
        }
    }
    for seed in 0..150 {
        if let Some(r) = polyomino(seed) {
            base.push((format!("cells {seed}"), r));
        }
    }
    let mut out = vec![];
    for (k, (name, r)) in base.iter().enumerate() {
        let shift = [v2(0.0, 0.0), v2(19.37, 2.6), v2(-7.45, 31.55)][k % 3];
        let at: Vec<V2> = r.iter().map(|&p| p + shift).collect();
        let mid = (at[0] + at[1]) * 0.5;
        let mut collinear = at.clone();
        collinear.insert(1, mid);
        let mut double = at.clone();
        double.insert(1, at[0] + v2(1e-10, 0.0));
        out.push((format!("{name} at {k}"), at.clone()));
        out.push((format!("{name} at {k} collinear"), collinear));
        out.push((format!("{name} at {k} doubled point"), double));
        out.push((format!("{name} at {k} turned"), rotate(&at, 27.0)));
    }
    out
}

fn ring_area(r: &[V2]) -> f64 {
    (0..r.len()).map(|i| r[i].cross(r[(i + 1) % r.len()])).sum::<f64>().abs() / 2.0
}

#[test]
fn every_plate_outline_is_solved_and_its_faces_cover_it() {
    let cases = plate_outlines();
    let mut bad = vec![];
    for (name, ring) in &cases {
        let f = Footprint { slopes: uni(ring.len(), 45.0), ring: ring.clone(), base_z: 0.0, overhang: 0.0, mansard: None };
        match catch_unwind(AssertUnwindSafe(|| f.build())) {
            Err(_) => bad.push(format!("{name}: panic ring {ring:?}")),
            Ok(Err(e)) => bad.push(format!("{name}: {e:?} ring {ring:?}")),
            Ok(Ok(roof)) => {
                let cover: f64 = roof.faces.iter().filter(|f| f.sloped).map(|f| ring_area(&plan(f))).sum();
                let area = ring_area(ring);
                if (cover - area).abs() > 1e-6 * area {
                    bad.push(format!("{name}: faces {cover} of {area} ring {ring:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of {} outlines:\n{}", bad.len(), cases.len(), bad.join("\n"));
}
