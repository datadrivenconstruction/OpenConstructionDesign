// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The arrangement against its plain form (`plain.rs`): the same bits on seeded random plans,
//! degenerate ones included. `arrangement_time` prints the time of both.

use super::*;
use crate::layered::{join, layer_footprints, Layer, Strip};

type Plan = (Vec<Vec<V2>>, Vec<(V2, V2)>);

/// SplitMix64: the same plans on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn span(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

fn bits(a: &Arrangement) -> Vec<Vec<u64>> {
    let ring = |r: &[V2]| r.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]).collect::<Vec<_>>();
    let mut out = vec![];
    for r in &a.rooms {
        out.push(vec![r.area.to_bits(), r.perimeter.to_bits(), r.holes.len() as u64]);
        out.push(ring(&r.outer));
        out.extend(r.holes.iter().map(|h| ring(h)));
    }
    out.push(vec![a.rooms.len() as u64, a.outlines.len() as u64]);
    out.extend(a.outlines.iter().map(|r| ring(r)));
    out
}

/// Offsets around the tolerance: coinciding, merged, just apart.
const NUDGE: [f64; 9] = [0.0, 0.0, 0.0, 0.3, -0.3, 0.99, -1.01, 2.1, 1e-7];

/// Points on a coarse lattice, nudged by about the tolerance.
fn lattice(r: &mut Rng, n: usize, t: f64) -> V2 {
    let c = |r: &mut Rng| r.below(n) as f64 * 0.5 + r.pick(&NUDGE) * t;
    v2(c(r), c(r))
}

fn boxes(r: &mut Rng, t: f64) -> Plan {
    let n = 3 + r.below(14);
    let walls = (0..2 + r.below(30))
        .map(|_| {
            let (a, d) = (lattice(r, n, t), lattice(r, 6, t));
            let (w, h) = (d.x.abs().max(0.1), d.y.abs().max(0.1));
            let mut q = vec![a, v2(a.x + w, a.y), v2(a.x + w, a.y + h), v2(a.x, a.y + h)];
            if r.below(3) == 0 {
                q.reverse();
            }
            q
        })
        .collect();
    let lines = (0..r.below(8)).map(|_| (lattice(r, n, t), lattice(r, n, t))).collect();
    (walls, lines)
}

/// Rings of any shape, crossing themselves and each other.
fn scribbles(r: &mut Rng, t: f64) -> Plan {
    let n = 4 + r.below(12);
    let free = r.below(2) == 0;
    let p = |r: &mut Rng| if free { v2(r.span(-3.0, 3.0), r.span(-3.0, 3.0)) } else { lattice(r, n, t) };
    let walls = (0..1 + r.below(8)).map(|_| (0..r.below(9)).map(|_| p(r)).collect()).collect();
    let lines = (0..r.below(12)).map(|_| (p(r), p(r))).collect();
    (walls, lines)
}

/// Long thin strips at almost the same angle, crossing at grazing angles or one along the other.
fn slivers(r: &mut Rng, t: f64) -> Plan {
    let strip = |r: &mut Rng| {
        let (x, y) = (r.span(0.0, 4.0), r.below(4) as f64 * r.pick(&[0.0, t, 0.1, 1.0]));
        let (l, rise) = (r.span(1.0, 9.0), r.pick(&[0.0, 1e-12, 1e-9, 0.5 * t, t, 3.0 * t, 0.02]));
        let w = r.pick(&[0.5 * t, 1.5 * t, 0.1, 0.2]);
        vec![v2(x, y), v2(x + l, y + rise), v2(x + l, y + rise + w), v2(x, y + w)]
    };
    let mut walls: Vec<Vec<V2>> = (0..2 + r.below(12)).map(|_| strip(r)).collect();
    walls.extend((0..r.below(6)).map(|k| {
        let x = k as f64 * 2.0;
        vec![v2(x, -1.0), v2(x + 0.1, -1.0), v2(x + 0.1, 5.0), v2(x, 5.0)]
    }));
    let lines = (0..r.below(6)).map(|_| strip(r)).map(|s| (s[0], s[1])).collect();
    (walls, lines)
}

/// Joined walls of a storey, three layers each; some walls missing, some free-standing blocks.
fn storey(r: &mut Rng, nx: usize, ny: usize, keep: usize) -> Plan {
    let at = |i: usize, j: usize| v2(i as f64 * 6.0, j as f64 * 5.0);
    let mut axes = vec![];
    for j in 0..=ny {
        axes.extend((0..nx).map(|i| (at(i, j), at(i + 1, j))));
    }
    for i in 0..=nx {
        axes.extend((0..ny).map(|j| (at(i, j), at(i, j + 1))));
    }
    axes.retain(|_| r.below(100) < keep);
    let layers = || [0.0125, 0.15, 0.0125].map(Layer::new).to_vec();
    let strips: Vec<Strip> = axes
        .iter()
        .map(|&(a, b)| Strip { a, b, layers: layers(), offset0: -0.0875, base: 0.0, height: 3.0 })
        .collect();
    let tol = Tol::default();
    let j = join(&strips, tol).unwrap();
    let mut walls = vec![];
    for (i, s) in strips.iter().enumerate() {
        for l in layer_footprints(s, &j.pieces[i], i, tol).unwrap() {
            walls.extend(l.into_iter().map(|p| p.outer));
        }
    }
    walls.extend(j.fillers);
    if keep < 100 {
        for _ in 0..nx * ny / 4 {
            let c = at(r.below(nx), r.below(ny)) + v2(r.span(1.0, 4.0), r.span(1.0, 3.0));
            walls.push(vec![c, c + v2(0.4, 0.0), c + v2(0.4, 0.4), c + v2(0.0, 0.4)]);
        }
    }
    let lines = (0..if keep < 100 { nx } else { 0 })
        .map(|_| {
            let c = at(r.below(nx), r.below(ny));
            (c + v2(3.0, 0.0), c + v2(3.0, 5.0))
        })
        .collect();
    (walls, lines)
}

/// Turns, moves far from the origin, repeats rings and mixes the order.
fn disturb(r: &mut Rng, (mut walls, mut lines): Plan) -> Plan {
    let any = r.span(0.0, std::f64::consts::TAU).sin_cos();
    let (c, s) = r.pick(&[(1.0, 0.0), (1.0, 0.0), (0.6, 0.8), (0.0, -1.0), (any.1, any.0), (any.1, any.0)]);
    let o = r.pick(&[v2(0.0, 0.0), v2(0.0, 0.0), v2(-7.3, 11.1), v2(4.5e5, 5.4e6)]);
    let f = |p: V2| v2(p.x * c - p.y * s + o.x, p.x * s + p.y * c + o.y);
    walls.iter_mut().flatten().for_each(|p| *p = f(*p));
    lines.iter_mut().for_each(|l| *l = (f(l.0), f(l.1)));
    if !walls.is_empty() {
        for _ in 0..r.below(3) {
            let mut w = walls[r.below(walls.len())].clone();
            if r.below(2) == 0 {
                w.reverse();
            }
            let k = r.below(walls.len());
            walls.insert(k, w);
        }
    }
    if r.below(10) == 0 {
        walls.push(vec![v2(f64::NAN, 0.0), v2(1.0, 0.0), v2(1.0, 1.0)]);
        lines.push((v2(0.0, f64::INFINITY), v2(1.0, 1.0)));
    }
    (walls, lines)
}

#[test]
fn seeded_plans_give_the_bits_of_the_plain_arrangement() {
    let (mut rooms, mut holes, mut outlines) = ([0usize; 4], 0, 0);
    let mut wrong = vec![];
    for seed in 0..6_000u64 {
        let r = &mut Rng(seed);
        let tol = Tol { length: r.pick(&[Tol::default().length, 1e-3, 0.02]), ..Tol::default() };
        let kind = if seed % 40 == 0 { 3 } else { seed as usize % 3 };
        let plan = match kind {
            0 => boxes(r, tol.length),
            1 => scribbles(r, tol.length),
            2 => slivers(r, tol.length),
            _ => {
                let (nx, ny) = (2 + r.below(5), 2 + r.below(5));
                storey(r, nx, ny, 85)
            }
        };
        let (walls, lines) = disturb(r, plan);
        let want = plain::arrange_with_lines(&walls, &lines, tol);
        rooms[kind] += want.rooms.len();
        holes += want.rooms.iter().map(|g| g.holes.len()).sum::<usize>();
        outlines += want.outlines.len();
        if bits(&arrange_with_lines(&walls, &lines, tol)) != bits(&want) {
            wrong.push(seed);
        }
    }
    eprintln!("ARRANGE-SAME rooms by kind {rooms:?}, holes {holes}, outlines {outlines}");
    assert!(wrong.is_empty(), "{} plans differ, seeds {:?}", wrong.len(), &wrong[..wrong.len().min(20)]);
    // the plans are not trivial: every kind closes rooms, some rooms have holes
    assert!(rooms.iter().all(|n| *n > 100) && holes > 100 && outlines > 1_000);
}

/// Joined walls meet end to end: almost no pair of their edges needs the exact predicates.
#[test]
fn few_edge_pairs_of_a_storey_reach_the_exact_predicates() {
    let (walls, lines) = storey(&mut Rng(1), 12, 10, 100);
    let edges: usize = walls.iter().map(Vec::len).sum();
    TESTED.with(|n| n.set(0));
    assert_eq!(arrange_with_lines(&walls, &lines, Tol::default()).rooms.len(), 120);
    let tested = TESTED.with(|n| n.get());
    eprintln!("ARRANGE-PAIRS {edges} edges, {tested} pairs tested");
    assert!(tested <= edges, "{tested} pairs tested for {edges} edges");
}

#[test]
#[ignore = "heavy, release: perf job"]
fn arrangement_time() {
    let r = &mut Rng(1);
    let plans = [(1, 1, 2_000), (3, 2, 500), (8, 6, 60), (50, 45, 5)];
    for (turn, (nx, ny, rounds)) in [0.0f64, 27.3].into_iter().flat_map(|t| plans.map(|p| (t, p))) {
        let (mut walls, lines) = storey(r, nx, ny, 100);
        let (s, c) = turn.to_radians().sin_cos();
        walls.iter_mut().flatten().for_each(|p| *p = v2(p.x * c - p.y * s, p.x * s + p.y * c));
        let (mut old, mut new) = (f64::INFINITY, f64::INFINITY);
        for _ in 0..rounds {
            let t = web_time::Instant::now();
            let a = plain::arrange_with_lines(&walls, &lines, Tol::default());
            old = old.min(t.elapsed().as_secs_f64());
            let t = web_time::Instant::now();
            let b = arrange_with_lines(&walls, &lines, Tol::default());
            new = new.min(t.elapsed().as_secs_f64());
            assert_eq!(bits(&a), bits(&b));
        }
        eprintln!(
            "ARRANGE-TIME {nx}x{ny} rooms turned {turn}, {} rings: plain {:.3} ms, now {:.3} ms, x{:.2}",
            walls.len(),
            old * 1e3,
            new * 1e3,
            old / new
        );
    }
}
