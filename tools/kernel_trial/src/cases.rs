// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What is tried: hostile bodies and features with closed forms, and random part histories.

use crate::hist::*;
use crate::solid::{Pair, Screw};
use crate::vec::*;
use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

/// Volume and area by formula; `slack` is how far the area may be off where a contact within the
/// kernel's tolerance decides whether a thin wall is there.
#[derive(Clone, Copy, Debug)]
pub struct Want {
    pub vol: f64,
    pub area: Option<f64>,
    pub slack: f64,
}

#[derive(Clone, Debug)]
pub enum Feat {
    None,
    Round(Vec<Pair>, f64),
    Chamfer(Vec<Pair>, f64),
    Shell(Vec<&'static str>, f64),
    Screw(Screw, Op),
}

#[derive(Clone, Debug)]
pub struct Case {
    pub group: &'static str,
    pub name: String,
    pub hist: Hist,
    pub feat: Feat,
    pub want: Option<Want>,
}

fn exact(vol: f64, area: f64) -> Option<Want> {
    Some(Want { vol, area: Some(area), slack: 0.0 })
}
fn vol(vol: f64) -> Option<Want> {
    Some(Want { vol, area: None, slack: 0.0 })
}

fn up(x: f64, y: f64, z: f64) -> Fr {
    Fr::at([x, y, z])
}
/// Axis along +x from the point.
fn along_x(x: f64, y: f64, z: f64) -> Fr {
    Fr::new([x, y, z], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
}
fn down(x: f64, y: f64, z: f64) -> Fr {
    Fr::new([x, y, z], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0])
}

/// Area of the part of a disc beyond a chord `h` inside its rim, and half that chord.
fn cap(r: f64, h: f64) -> (f64, f64) {
    let c = (h * (2.0 * r - h)).sqrt();
    (r * r * c.atan2(r - h) - (r - h) * c, c)
}

fn hostile_bodies() -> Vec<(String, Hist, Option<Want>)> {
    let mut v: Vec<(String, Hist, Option<Want>)> = vec![];
    let ten = [10.0; 3];
    let cube = || Hist::of(block([0.0; 3], ten));
    let mut put = |n: &str, h: Hist, w: Option<Want>| v.push((n.into(), h, w));

    put("flush stack", Hist::of(block([0.0; 3], [10.0, 10.0, 5.0])).add(block([0.0, 0.0, 5.0], [10.0, 10.0, 5.0])), exact(1000.0, 600.0));
    put("faces half on each other", cube().add(block([10.0, 5.0, 0.0], ten)), exact(2000.0, 1100.0));
    put("edge to edge", cube().add(block([10.0, 10.0, 0.0], ten)), exact(2000.0, 1200.0));
    put("corner to corner", cube().add(block(ten, ten)), exact(2000.0, 1200.0));
    put("flush half cut", cube().cut(block([0.0, 0.0, 5.0], [10.0, 10.0, 5.0])), exact(500.0, 400.0));
    put("window with flush ends", cube().cut(block([2.0, 2.0, 0.0], [6.0, 6.0, 10.0])), exact(640.0, 768.0));
    put("flush pocket at a wall", cube().cut(block([0.0, 2.0, 5.0], [5.0, 6.0, 5.0])), exact(850.0, 600.0 + 2.0 * 25.0));
    put("cylinders end to end", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 5.0)).add(cyl(up(0.0, 0.0, 5.0), 4.0, 5.0)), exact(160.0 * PI, 112.0 * PI));
    put("cylinders in each other, equal radius", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 6.0)).add(cyl(up(0.0, 0.0, 4.0), 4.0, 6.0)), exact(160.0 * PI, 112.0 * PI));
    put("cylinder less its shifted self", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 6.0)).cut(cyl(up(0.0, 0.0, 4.0), 4.0, 6.0)), exact(64.0 * PI, 64.0 * PI));
    put("pipe", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 10.0)).cut(cyl(up(0.0, 0.0, 0.0), 3.0, 10.0)), exact(70.0 * PI, 154.0 * PI));
    put("cylinders side by side on a line", Hist::of(cyl(up(-3.0, 0.0, 0.0), 3.0, 10.0)).add(cyl(up(3.0, 0.0, 0.0), 3.0, 10.0)), exact(180.0 * PI, 156.0 * PI));
    put("same body cut away", cube().cut(block([0.0; 3], ten)), exact(0.0, 0.0));
    put("same body added", cube().add(block([0.0; 3], ten)), exact(1000.0, 600.0));
    put("same body kept", cube().keep(block([0.0; 3], ten)), exact(1000.0, 600.0));
    put("cut in two", Hist::of(block([0.0; 3], [30.0, 10.0, 10.0])).cut(block([10.0, -1.0, -1.0], [10.0, 12.0, 12.0])), exact(2000.0, 1200.0));
    put("room inside", cube().cut(block([3.0; 3], [4.0; 3])), exact(936.0, 696.0));
    put("room whose wall is the skin", cube().cut(block([0.0, 3.0, 3.0], [4.0; 3])), exact(936.0, 600.0 + 64.0));

    let plate = || Hist::of(block([0.0; 3], [20.0, 20.0, 10.0]));
    // a hole of radius 4 whose wall is `g` inside the side wall (outside when negative)
    for g in [1e-2f64, 1e-4, 1e-6, 1e-7, 3e-8, 0.0, -3e-8, -1e-7, -1e-6, -1e-4, -1e-2] {
        let (seg, c) = if g < 0.0 { cap(4.0, -g) } else { (0.0, 0.0) };
        let hole = PI * 16.0 - seg;
        let arc = 8.0 * PI - 2.0 * 4.0 * c.atan2(4.0 + g.min(0.0));
        let slack = if g.abs() < 5e-6 { 2.0 * 10.0 * 2.0 * (8.0f64 * 1.3e-6).sqrt() } else { 0.0 };
        put(
            &format!("hole {g:e} from a wall"),
            plate().cut(cyl(up(4.0 + g, 10.0, 0.0), 4.0, 10.0)),
            Some(Want { vol: 4000.0 - 10.0 * hole, area: Some(2.0 * (400.0 - hole) + 800.0 - 20.0 * c + 10.0 * arc), slack }),
        );
    }
    put("hole as wide as the bar", Hist::of(block([0.0; 3], [20.0, 8.0, 10.0])).cut(cyl(up(10.0, 4.0, 0.0), 4.0, 10.0)), exact(1600.0 - 160.0 * PI, 2.0 * (160.0 - 16.0 * PI) + 560.0 + 80.0 * PI));

    let lens = |r: f64, d: f64| 2.0 * cap(r, r - d / 2.0).0;
    for d in [1.0, 5.0, 7.9, 7.9999] {
        let two = |b: Tool| (Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 10.0)), b);
        let (h, b) = two(cyl(up(d, 0.0, 0.0), 4.0, 10.0));
        put(&format!("parallel cylinders {d} apart, joined"), h.clone().add(b), vol(320.0 * PI - 10.0 * lens(4.0, d)));
        put(&format!("parallel cylinders {d} apart, common"), h.keep(b), vol(10.0 * lens(4.0, d)));
    }
    let r = 4.0f64;
    let rod = || Hist::of(cyl(up(0.0, 0.0, -10.0), r, 20.0));
    let cross_rod = || cyl(along_x(-10.0, 0.0, 0.0), r, 20.0);
    let common = 16.0 * r * r * r / 3.0;
    let one = (2.0 * PI * r * 20.0 + 2.0 * PI * r * r, PI * r * r * 20.0);
    put("equal cylinders crossing, common", rod().keep(cross_rod()), exact(common, 16.0 * r * r));
    put("equal cylinders crossing, joined", rod().add(cross_rod()), exact(2.0 * one.1 - common, 2.0 * one.0 - 16.0 * r * r));
    put("equal cylinders crossing, cut", rod().cut(cross_rod()), exact(one.1 - common, one.0));
    for q in [3.999, 3.0, 0.5] {
        put(&format!("cylinder crossed by radius {q}, joined"), rod().add(cyl(along_x(-10.0, 0.0, 0.0), q, 20.0)), None);
        put(&format!("cylinder crossed by radius {q}, cut"), rod().cut(cyl(along_x(-10.0, 0.0, 0.0), q, 20.0)), None);
    }
    put("cross hole touching the wall", rod().cut(cyl(along_x(-10.0, 2.0, 0.0), 2.0, 20.0)), None);
    put("cone standing on its tip", Hist::of(block([-5.0, -5.0, 0.0], ten)).add(cone(up(0.0, 0.0, 10.0), 0.0, 3.0, 5.0)), exact(1000.0 + 15.0 * PI, 600.0 + 9.0 * PI + 3.0 * PI * 34f64.sqrt()));
    put("cone on a cylinder rim", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 5.0)).add(cone(up(0.0, 0.0, 5.0), 4.0, 0.0, 3.0)), exact(80.0 * PI + 16.0 * PI, 16.0 * PI + 40.0 * PI + 20.0 * PI));
    put("sink on a hole", Hist::of(block([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0])).cut(cyl(up(0.0, 0.0, 0.0), 3.0, 10.0)).cut(cone(down(0.0, 0.0, 10.0), 6.0, 3.0, 3.0)), exact(4000.0 - 63.0 * PI - 63.0 * PI, 1600.0 - 9.0 * PI - 36.0 * PI + 42.0 * PI + 27.0 * PI * SQRT_2));
    let ball = |x: f64, y: f64, z: f64, r: f64| Tool { f: up(x, y, z), k: Kind::Ball(r) };
    put("ball room touching a wall", Hist::of(block([0.0; 3], [20.0; 3])).cut(ball(4.0, 10.0, 10.0, 4.0)), exact(8000.0 - 256.0 / 3.0 * PI, 2400.0 + 64.0 * PI));
    put("half ball", Hist::of(ball(0.0, 0.0, 0.0, 4.0)).keep(block([-5.0, -5.0, 0.0], ten)), exact(128.0 / 3.0 * PI, 48.0 * PI));
    put("ball on a rod of its radius", Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 10.0)).add(ball(0.0, 0.0, 10.0, 4.0)), exact(160.0 * PI + 128.0 / 3.0 * PI, 16.0 * PI + 80.0 * PI + 32.0 * PI));
    for g in [1e-1, 1e-3, 1e-5, 1e-6, 2e-7, 1e-7, 1e-8] {
        put(
            &format!("sheet {g:e} thick left"),
            cube().cut(block([-1.0, -1.0, g], [12.0, 12.0, 12.0])),
            Some(Want { vol: 100.0 * g, area: (g > 5e-7).then_some(200.0 + 40.0 * g), slack: 0.0 }),
        );
        put(&format!("tops {g:e} apart"), cube().add(block([5.0, 0.0, 0.0], [10.0, 10.0, 10.0 + g])), vol(1500.0 + 100.0 * g));
        put(&format!("cylinders {g:e} off centre"), Hist::of(cyl(up(0.0, 0.0, 0.0), 4.0, 10.0)).cut(cyl(up(g, 0.0, 0.0), 4.0, 10.0)), vol(10.0 * (16.0 * PI - lens(4.0, g))));
    }
    let mut chain = Hist::of(block([0.0; 3], [50.0, 10.0, 5.0]));
    let mut grid = Hist::of(block([0.0; 3], [50.0, 50.0, 5.0]));
    for i in 0..5 {
        chain = chain.cut(cyl(up(5.0 + 10.0 * i as f64, 5.0, 0.0), 4.0, 5.0));
        for j in 0..5 {
            grid = grid.cut(cyl(up(5.0 + 10.0 * i as f64, 5.0 + 10.0 * j as f64, 0.0), 3.0, 5.0));
        }
    }
    put("row of holes", chain, exact(2500.0 - 400.0 * PI, 1000.0 + 600.0 - 160.0 * PI + 200.0 * PI));
    put("field of holes", grid, exact(12500.0 - 1125.0 * PI, 5000.0 + 1000.0 - 450.0 * PI + 750.0 * PI));
    let mut touch = Hist::of(block([0.0; 3], [50.0, 20.0, 5.0]));
    for i in 0..4 {
        touch = touch.cut(cyl(up(10.0 + 10.0 * i as f64, 10.0, 0.0), 5.0, 5.0));
    }
    put("holes touching each other", touch, exact(5000.0 - 500.0 * PI, 2000.0 + 700.0 - 200.0 * PI + 200.0 * PI));
    for k in [1e-2, 1e3] {
        put(
            &format!("window at scale {k:e}"),
            Hist::of(block([0.0; 3], [10.0 * k; 3])).cut(cyl(up(5.0 * k, 5.0 * k, 0.0), 3.0 * k, 10.0 * k)),
            exact(k * k * k * (1000.0 - 90.0 * PI), k * k * (600.0 - 18.0 * PI + 60.0 * PI)),
        );
    }
    v
}

/// The hostile bodies as drawn, turned, far from the origin, and both.
fn hostile(out: &mut Vec<Case>) {
    let turned = Fr::new([0.0; 3], [2.0 / 3.0, 2.0 / 3.0, 1.0 / 3.0], [0.6, -0.3, -0.6]);
    let places = [
        ("as drawn", Fr::WORLD),
        ("turned", turned),
        ("far", Fr::at([1.0e6, -2.0e6, 3.0e5])),
        ("turned and far", Fr { o: [1.0e5, 2.0e5, -3.0e5], ..turned }),
    ];
    for (place, m) in places {
        for (name, h, want) in hostile_bodies() {
            out.push(Case { group: "hostile", name: format!("{name}, {place}"), hist: h.moved(&m), feat: Feat::None, want });
        }
    }
}

/// Section of an edge treatment by its inset d(s) from the wall, s the depth from the face:
/// integrals of d and d² over the depth, length of the section and integral of d along it.
#[derive(Clone, Copy)]
struct Sect {
    set: f64,
    i1: f64,
    i2: f64,
    l0: f64,
    l1: f64,
}

fn sect(round: bool, r: f64) -> Sect {
    if round {
        Sect { set: r, i1: (1.0 - PI / 4.0) * r * r, i2: (5.0 / 3.0 - FRAC_PI_2) * r * r * r, l0: FRAC_PI_2 * r, l1: (FRAC_PI_2 - 1.0) * r * r }
    } else {
        Sect { set: r, i1: r * r / 2.0, i2: r * r * r / 3.0, l0: SQRT_2 * r, l1: SQRT_2 * r * r / 2.0 }
    }
}

/// Change of volume and area. Outline of perimeter `p` whose inset by d has the area
/// A - p d + k d² and the perimeter p - 2 k d (k = 4 for a rectangle, pi for a smooth outline).
impl Sect {
    /// Rim of a boss: material goes away.
    fn rim(&self, p: f64, k: f64) -> (f64, f64) {
        (-(p * self.i1 - k * self.i2), -2.0 * p * self.set + k * self.set * self.set + p * self.l0 - 2.0 * k * self.l1)
    }
    /// Rim of a smooth hole: material goes away.
    fn hole(&self, p: f64) -> (f64, f64) {
        (-(p * self.i1 + PI * self.i2), -2.0 * p * self.set - PI * self.set * self.set + p * self.l0 + 2.0 * PI * self.l1)
    }
    /// Root of a smooth boss: material is added.
    fn root(&self, p: f64) -> (f64, f64) {
        let (v, a) = self.hole(p);
        (-v, a)
    }
    /// Straight edge of length `l` between flat ends at a right angle; `out` when convex.
    fn edge(&self, l: f64, out: bool) -> (f64, f64) {
        let s = if out { -1.0 } else { 1.0 };
        (s * self.i1 * l, s * 2.0 * self.i1 - 2.0 * self.set * l + self.l0 * l)
    }
}

fn edges(out: &mut Vec<Case>, round: bool) {
    let mut put = |name: &str, hist: Hist, pairs: Vec<Pair>, r: f64, v: f64, a: f64, ch: &[(f64, f64)]| {
        let (dv, da) = ch.iter().fold((0.0, 0.0), |s, c| (s.0 + c.0, s.1 + c.1));
        out.push(Case {
            group: if round { "rounds" } else { "chamfers" },
            name: format!("{name}, {r}"),
            hist,
            feat: if round { Feat::Round(pairs, r) } else { Feat::Chamfer(pairs, r) },
            want: exact(v + dv, a + da),
        });
    };
    let sides = [("t0.v_min", "t0.u_max"), ("t0.u_max", "t0.v_max"), ("t0.v_max", "t0.u_min"), ("t0.u_min", "t0.v_min")];
    let top = [("t0.end", "t0.v_min"), ("t0.end", "t0.u_max"), ("t0.end", "t0.v_max"), ("t0.end", "t0.u_min")];
    let low = [("t0.start", "t0.v_min"), ("t0.start", "t0.u_max"), ("t0.start", "t0.v_max"), ("t0.start", "t0.u_min")];
    let slot = [("t0.end", "t1.v_min"), ("t0.end", "t1.right"), ("t0.end", "t1.v_max"), ("t0.end", "t1.left")];
    for m in [1.0, 2.4] {
        let r = if m == 1.0 { 1.5 } else { 2.0 };
        let s = sect(round, r);
        let (a, b, c) = (40.0 * m, 25.0 * m, 8.0 * m);
        let (bv, ba) = (a * b * c, 2.0 * (a * b + b * c + a * c));
        let slab = || Hist::of(block([0.0; 3], [a, b, c]));
        let e = s.edge(c, true);
        put("plate corners", slab(), sides.to_vec(), r, bv, ba, &[e, e, e, e]);
        put("plate top", slab(), top.to_vec(), r, bv, ba, &[s.rim(2.0 * (a + b), 4.0)]);
        if round {
            let all: Vec<Pair> = sides.iter().chain(&top).chain(&low).copied().collect();
            let (i, j, k) = (a - 2.0 * r, b - 2.0 * r, c - 2.0 * r);
            let v = i * j * k + 2.0 * r * (i * j + j * k + i * k) + PI * r * r * (i + j + k) + 4.0 / 3.0 * PI * r * r * r;
            let ar = 2.0 * (i * j + j * k + i * k) + 2.0 * PI * r * (i + j + k) + 4.0 * PI * r * r;
            put("block all round", slab(), all, r, v, ar, &[]);
        }
        let (q, h) = (9.0 * m, 14.0 * m);
        let (cv, ca) = (PI * q * q * h, 2.0 * PI * q * (q + h));
        let rim = s.rim(2.0 * PI * q, PI);
        let rod = || Hist::of(cyl(up(0.0, 0.0, 0.0), q, h));
        put("pin tip", rod(), vec![("t0.end", "t0.side")], r, cv, ca, &[rim]);
        put("pin both ends", rod(), vec![("t0.end", "t0.side"), ("t0.start", "t0.side")], r, cv, ca, &[rim, rim]);
        let hr = 5.0 * m;
        let hole = s.hole(2.0 * PI * hr);
        put(
            "hole both rims",
            slab().cut(cyl(up(a / 2.0, b / 2.0, -1.0), hr, c + 2.0)),
            vec![("t0.end", "t1.side"), ("t0.start", "t1.side")],
            r,
            bv - PI * hr * hr * c,
            ba - 2.0 * PI * hr * hr + 2.0 * PI * hr * c,
            &[hole, hole],
        );
        put(
            "boss root",
            slab().add(cyl(up(a / 2.0, b / 2.0, c), hr, h)),
            vec![("t0.end", "t1.side")],
            r,
            bv + PI * hr * hr * h,
            ba + 2.0 * PI * hr * h,
            &[s.root(2.0 * PI * hr)],
        );
        // angle bracket: a foot and an upright of full width
        let (w, t) = (30.0 * m, 6.0 * m);
        let angle = || Hist::of(block([0.0; 3], [a, w, t])).add(block([0.0, 0.0, t], [t, w, a - t]));
        let (av, aa) = (w * t * (2.0 * a - t), 2.0 * t * (2.0 * a - t) + w * 4.0 * a);
        put("angle inner edge", angle(), vec![("t0.end", "t1.u_max")], r, av, aa, &[s.edge(w, false)]);
        put("angle heel", angle(), vec![("t0.start", "t0.u_min")], r, av, aa, &[s.edge(w, true)]);
        let (sl, sr) = (12.0 * m, 4.0 * m);
        let (sa, sp) = (PI * sr * sr + 2.0 * sr * sl, 2.0 * PI * sr + 2.0 * sl);
        let long = |z: f64, h: f64| Tool { f: up(14.0 * m, b / 2.0, z), k: Kind::Slot { l: sl, r: sr, h } };
        put("slot rim", slab().cut(long(-1.0, c + 2.0)), slot.to_vec(), r, bv - sa * c, ba - 2.0 * sa + sp * c, &[s.hole(sp)]);
        put("long boss root", slab().add(long(c, h)), slot.to_vec(), r, bv + sa * h, ba + sp * h, &[s.root(sp)]);
        // stepped shaft: thick part below, thin part above
        let thin = 5.0 * m;
        put(
            "shaft shoulder and tip",
            rod().add(cyl(up(0.0, 0.0, h), thin, h)),
            vec![("t0.end", "t1.side"), ("t1.end", "t1.side")],
            r,
            cv + PI * thin * thin * h,
            ca + 2.0 * PI * thin * h,
            &[s.root(2.0 * PI * thin), s.rim(2.0 * PI * thin, PI)],
        );
    }
}

/// Volume and area of a prism hollowed by t: outline area s, perimeter p, inset constant k.
fn hollow(s: f64, p: f64, k: f64, h: f64, t: f64, top: bool, low: bool) -> Option<Want> {
    let (si, pi) = (s - p * t + k * t * t, p - 2.0 * k * t);
    let shut = [top, low].iter().filter(|o| !**o).count() as f64;
    let hi = h - shut * t;
    // outside, its open ends reduced to the rim, and the inside with its shut ends
    exact(s * h - si * hi, 2.0 * s + p * h - (2.0 - shut) * si + pi * hi + shut * si)
}

fn shells(out: &mut Vec<Case>) {
    let mut put = |name: &str, hist: Hist, open: Vec<&'static str>, t: f64, want: Option<Want>| {
        out.push(Case { group: "shells", name: format!("{name}, {t}"), hist, feat: Feat::Shell(open, t), want })
    };
    for m in [1.0, 2.4] {
        let t = if m == 1.0 { 1.5 } else { 2.0 };
        let (a, b, c) = (40.0 * m, 25.0 * m, 18.0 * m);
        let (s, p) = (a * b, 2.0 * (a + b));
        let bx = || Hist::of(block([0.0; 3], [a, b, c]));
        put("tray", bx(), vec!["t0.end"], t, hollow(s, p, 4.0, c, t, true, false));
        put("shut box", bx(), vec![], t, hollow(s, p, 4.0, c, t, false, false));
        put("square tube", bx(), vec!["t0.end", "t0.start"], t, hollow(s, p, 4.0, c, t, true, true));
        put("box open at top and side", bx(), vec!["t0.end", "t0.u_max"], t, vol(a * b * c - (a - t) * (b - 2.0 * t) * (c - t)));
        let (q, h) = (9.0 * m, 24.0 * m);
        let (cs, cp) = (PI * q * q, 2.0 * PI * q);
        let rod = || Hist::of(cyl(up(0.0, 0.0, 0.0), q, h));
        put("cup", rod(), vec!["t0.end"], t, hollow(cs, cp, PI, h, t, true, false));
        put("drum", rod(), vec![], t, hollow(cs, cp, PI, h, t, false, false));
        let (sl, sr) = (12.0 * m, 6.0 * m);
        let tub = Hist::of(Tool { f: up(0.0, 0.0, 0.0), k: Kind::Slot { l: sl, r: sr, h: c } });
        put("tub", tub, vec!["t0.end"], t, hollow(PI * sr * sr + 2.0 * sr * sl, 2.0 * PI * sr + 2.0 * sl, PI, c, t, true, false));
        let w = 14.0 * m;
        let angle = Hist::of(block([0.0; 3], [a, w, c])).add(block([0.0, w, 0.0], [w, b, c]));
        put("angled tray", angle, vec!["t0.end"], t, hollow(w * (a + b), 2.0 * (a + w + b), 4.0, c, t, true, false));
        // bottle: open at the foot of the thick part
        let thin = 5.0 * m;
        let bottle = rod().add(cyl(up(0.0, 0.0, h), thin, h));
        put(
            "stepped cap",
            bottle,
            vec!["t0.start"],
            t,
            vol(PI * h * (q * q + thin * thin) - PI * ((q - t) * (q - t) * (h - t) + (thin - t) * (thin - t) * h)),
        );
        let bored = bx().cut(cyl(up(a / 2.0, b / 2.0, -1.0), 4.0 * m, c + 2.0));
        let hr = 4.0 * m;
        put(
            "tray round a post hole",
            bored,
            vec!["t0.end"],
            t,
            vol(c * (s - PI * hr * hr) - (c - t) * ((a - 2.0 * t) * (b - 2.0 * t) - PI * (hr + t) * (hr + t))),
        );
    }
}

fn threads(out: &mut Vec<Case>) {
    // integral of radius times width between wall and tip, exact by Simpson's rule
    let moment = |s: &Screw| {
        let (r, w) = (0.5 * (s.wall + s.tip), s.at_wall + s.at_tip);
        (s.tip - s.wall).abs() / 6.0 * (s.wall * 2.0 * s.at_wall + 4.0 * r * w + s.tip * 2.0 * s.at_tip)
    };
    let mut put = |name: String, hist: Hist, s: Screw, op: Op, v: f64| {
        out.push(Case { group: "threads", name, hist, feat: Feat::Screw(s, op), want: vol(v) })
    };
    for (i, r) in [2.0, 3.0, 5.0, 8.0, 12.0, 15.0, 20.0, 30.0, 4.0, 10.0].into_iter().enumerate() {
        let pitch = r / [4.0, 5.0, 6.0][i % 3];
        let (depth, l) = (0.55 * pitch, 6.0 * pitch);
        let s = Screw { wall: r, tip: r - depth, at_wall: 0.4 * pitch, at_tip: 0.1 * pitch, pitch, from: -1.3 * pitch, turns: 8.6, left: i >= 8 };
        let v = PI * r * r * l - 2.0 * PI * l / pitch * moment(&s);
        put(format!("shank {r}{}", if s.left { " left" } else { "" }), Hist::of(cyl(up(0.0, 0.0, 0.0), r, l)), s, Op::Cut, v);
    }
    for r in [2.5, 4.0, 7.0, 11.0, 18.0] {
        let pitch = r / 5.0;
        let (depth, l) = (0.5 * pitch, 5.0 * pitch);
        let s = Screw { wall: r, tip: r + depth, at_wall: 0.4 * pitch, at_tip: 0.12 * pitch, pitch, from: -1.3 * pitch, turns: 7.6, left: false };
        let nut = Hist::of(block([-2.0 * r, -2.0 * r, 0.0], [4.0 * r, 4.0 * r, l])).cut(cyl(up(0.0, 0.0, 0.0), r, l));
        put(format!("nut {r}"), nut, s, Op::Cut, (16.0 - PI) * r * r * l - 2.0 * PI * l / pitch * moment(&s));
    }
    for (r, turns) in [(4.0, 3.0), (6.0, 4.25), (10.0, 5.5), (15.0, 2.75), (25.0, 6.0)] {
        let pitch = r / 2.0;
        let l = (turns + 2.0) * pitch;
        let s = Screw { wall: r, tip: 1.2 * r, at_wall: 0.2 * pitch, at_tip: 0.1 * pitch, pitch, from: pitch, turns, left: false };
        put(format!("worm {r}"), Hist::of(cyl(up(0.0, 0.0, 0.0), r, l)), s, Op::Add, PI * r * r * l + 2.0 * PI * turns * moment(&s));
    }
}

/// Random part on a half-millimetre grid, so that coplanar, coaxial, equal-radius and tangent
/// contacts are common.
pub fn random(seed: u64) -> Hist {
    let mut g = Rng::new(seed);
    let size = [g.half(10, 40), g.half(10, 40), g.half(10, 40)];
    let turned = g.chance(25);
    let base = if turned {
        cyl(Fr::at([size[0] / 2.0, size[1] / 2.0, 0.0]), 0.5 * size[0].min(size[1]), size[2])
    } else {
        block([0.0; 3], size)
    };
    let mut h = Hist::of(base);
    let mut last: Option<(Fr, f64)> = None;
    for _ in 0..3 + g.below(6) {
        // a frame on one side of the box, z into the part
        let (side, far) = (g.below(3) as usize, g.chance(50));
        let mut o = [g.half(0, size[0] as i64), g.half(0, size[1] as i64), g.half(0, size[2] as i64)];
        o[side] = if far { size[side] } else { 0.0 };
        let (mut z, mut x) = ([0.0; 3], [0.0; 3]);
        z[side] = if far { -1.0 } else { 1.0 };
        x[(side + 1) % 3] = 1.0;
        let mut f = Fr::new(o, z, x);
        if g.chance(12) {
            f = Fr::new(o, f.dir([0.0, 0.6, 0.8]), f.x);
        }
        let mut r = g.half(1, 6);
        if let (Some((lf, lr)), true) = (last, g.chance(25)) {
            f = lf;
            if g.chance(50) {
                r = lr;
            }
        }
        last = Some((f, r));
        let deep = if g.chance(40) { size[side] } else { g.half(1, 12) };
        // half of the tools start flush with the side, the rest before it
        let early = if g.chance(50) { 0.0 } else { 1.0 };
        let back = |f: &Fr| Fr { o: f.world([0.0, 0.0, -early]), ..*f };
        let what = g.below(100);
        h = if what < 30 {
            h.cut(cyl(back(&f), r, deep + early))
        } else if what < 45 {
            h.cut(Tool { f: back(&f), k: Kind::Block([g.half(1, 12), g.half(1, 12), deep + early]) })
        } else if what < 55 {
            h.cut(Tool { f: back(&f), k: Kind::Slot { l: g.half(1, 12), r, h: deep + early } })
        } else if what < 63 {
            h.cut(cone(f, r + g.half(1, 3), r, g.half(1, 4)))
        } else if what < 68 {
            h.cut(Tool { f, k: Kind::Ball(r) })
        } else if what < 82 {
            let out = Fr::new(f.o, mul(f.z, -1.0), f.x);
            h.add(cyl(out, r, g.half(1, 12)))
        } else if what < 95 {
            let out = Fr::new(f.world([0.0, 0.0, early]), mul(f.z, -1.0), f.x);
            h.add(Tool { f: out, k: Kind::Block([g.half(1, 12), g.half(1, 12), g.half(2, 12)]) })
        } else {
            let reach = g.half(12, 30);
            h.keep(cyl(Fr { o: f.world([0.0, 0.0, -20.0]), ..f }, reach, 100.0))
        };
    }
    h
}

pub const RANDOM: usize = 1000;

pub fn all() -> Vec<Case> {
    let mut v = vec![];
    hostile(&mut v);
    edges(&mut v, true);
    edges(&mut v, false);
    shells(&mut v);
    threads(&mut v);
    for seed in 0..RANDOM as u64 {
        v.push(Case { group: "random", name: format!("seed {seed}"), hist: random(seed), feat: Feat::None, want: None });
    }
    v
}
