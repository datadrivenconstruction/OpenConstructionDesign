// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modeler data built from scratch for the tests: shapes with known volumes, written in both
//! storage forms.

use ddc_geom::pm::Pm;
use std::f64::consts::FRAC_1_SQRT_2;

use super::token::Tok::{self, Close, Flag, Int, Num, Open, Ptr, Word};
use crate::step::math::{add, cross, sub, unit, V};

/// Type name and fields of a curve or surface.
pub(crate) type Geo = (&'static str, Vec<Tok>);

#[derive(Clone, Default)]
pub(crate) struct Shape {
    pub verts: Vec<V>,
    /// Start, end, curve; no curve for an edge without length.
    pub edges: Vec<(usize, usize, Option<Geo>)>,
    /// Surface, reversed, loops of (edge, reversed).
    pub faces: Vec<(Geo, bool, Vec<Vec<(usize, bool)>>)>,
    pub double: bool,
    /// Rotation rows, shift, scale.
    pub place: Option<[f64; 13]>,
}

fn v3(v: V) -> [Tok; 3] {
    v.map(Num)
}

pub(crate) fn plane(o: V, n: V) -> Geo {
    let mut t = v3(o).to_vec();
    t.extend(v3(n));
    ("plane-surface", t)
}

fn line(a: V, b: V) -> Geo {
    let mut t = v3(a).to_vec();
    t.extend(v3(unit(sub(b, a)).unwrap()));
    ("straight-curve", t)
}

fn ellipse(o: V, n: V, major: V, ratio: f64) -> Geo {
    let t = [v3(o), v3(n), v3(major)].concat();
    ("ellipse-curve", [t, vec![Num(ratio)]].concat())
}

fn cone(o: V, n: V, major: V, ratio: f64, sin: f64, cos: f64) -> Geo {
    let t = [v3(o), v3(n), v3(major)].concat();
    let free = Flag(false);
    ("cone-surface", [t, vec![Num(ratio), free.clone(), free, Num(sin), Num(cos)]].concat())
}

/// Planar faces given as rings of vertex numbers, counter-clockwise from outside; the first
/// ring of a face is its outline.
pub(crate) fn polyhedron(verts: &[V], faces: &[Vec<Vec<usize>>]) -> Shape {
    let mut s = Shape { verts: verts.to_vec(), ..Shape::default() };
    for f in faces {
        let [a, b, c] = [f[0][0], f[0][1], f[0][2]].map(|i| verts[i]);
        let mut loops = vec![];
        for ring in f {
            let mut l = vec![];
            for k in 0..ring.len() {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                let known = s.edges.iter().position(|e| (e.0, e.1) == (a, b) || (e.0, e.1) == (b, a));
                let e = known.unwrap_or_else(|| {
                    s.edges.push((a, b, Some(line(verts[a], verts[b]))));
                    s.edges.len() - 1
                });
                l.push((e, s.edges[e].0 != a));
            }
            loops.push(l);
        }
        s.faces.push((plane(a, unit(cross(sub(b, a), sub(c, a))).unwrap()), false, loops));
    }
    s
}

pub(crate) fn cuboid(a: f64, b: f64, c: f64) -> Shape {
    let v = [
        [0.0, 0.0, 0.0],
        [a, 0.0, 0.0],
        [a, b, 0.0],
        [0.0, b, 0.0],
        [0.0, 0.0, c],
        [a, 0.0, c],
        [a, b, c],
        [0.0, b, c],
    ];
    let f = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    polyhedron(&v, &f.map(|r| vec![r.to_vec()]))
}

/// Upright cylinder over an ellipse with half axes `r` and `r * ratio`, with a straight round
/// hole of radius `hole` when that is above zero.
pub(crate) fn cylinder(r: f64, ratio: f64, h: f64, hole: f64) -> Shape {
    let up = [0.0, 0.0, 1.0];
    let (lo, hi) = ([0.0; 3], [0.0, 0.0, h]);
    let mut s = Shape::default();
    let mut bottom = vec![];
    let mut top = vec![];
    for (r, ratio, out) in [(r, ratio, true), (hole, 1.0, false)] {
        if r <= 0.0 {
            continue;
        }
        let (v, e) = (s.verts.len(), s.edges.len());
        let x = [r, 0.0, 0.0];
        s.verts.extend([add(lo, x), add(hi, x)]);
        s.edges.push((v, v, Some(ellipse(lo, up, x, ratio))));
        s.edges.push((v + 1, v + 1, Some(ellipse(hi, up, x, ratio))));
        // the wall of a hole is the same surface seen from inside
        let wall = vec![vec![(e, !out)], vec![(e + 1, out)]];
        s.faces.push((cone(lo, up, x, ratio, 0.0, 1.0), !out, wall));
        bottom.push(vec![(e, out)]);
        top.push(vec![(e + 1, !out)]);
    }
    s.faces.push((plane(lo, [0.0, 0.0, -1.0]), false, bottom));
    s.faces.push((plane(hi, up), false, top));
    s
}

/// Upright cone with its tip at the top.
pub(crate) fn tip(r: f64, h: f64) -> Shape {
    let up = [0.0, 0.0, 1.0];
    let x = [r, 0.0, 0.0];
    let side = r.hypot_p(h);
    Shape {
        verts: vec![x, [0.0, 0.0, h]],
        edges: vec![(0, 0, Some(ellipse([0.0; 3], up, x, 1.0))), (1, 1, None)],
        faces: vec![
            (cone([0.0; 3], up, x, 1.0, -r / side, h / side), false, vec![vec![(0, false)], vec![(1, false)]]),
            (plane([0.0; 3], [0.0, 0.0, -1.0]), false, vec![vec![(0, true)]]),
        ],
        ..Shape::default()
    }
}

/// Ball cut flat at distance `at` from its centre along `n`; the side of the centre stays when
/// `at` is above zero. Whole without a cut.
pub(crate) fn ball(r: f64, cut: Option<(V, f64)>) -> Shape {
    let o = [1.0, 2.0, 3.0];
    let mut f = v3(o).to_vec();
    f.extend([Num(r), Num(1.0), Num(0.0), Num(0.0), Num(0.0), Num(0.0), Num(1.0)]);
    let surf: Geo = ("sphere-surface", f);
    let Some((n, at)) = cut else {
        return Shape { faces: vec![(surf, false, vec![])], ..Shape::default() };
    };
    let c = add(o, n.map(|x| x * at));
    let rho = (r * r - at * at).sqrt();
    let x = unit(cross(n, if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] })).unwrap();
    let x = x.map(|k| k * rho);
    Shape {
        verts: vec![add(c, x)],
        edges: vec![(0, 0, Some(ellipse(c, n, x, 1.0)))],
        faces: vec![(surf, false, vec![vec![(0, true)]]), (plane(c, n), false, vec![vec![(0, false)]])],
        ..Shape::default()
    }
}

/// Ring of radius `big` and thickness `small`, whole or a quarter of it.
pub(crate) fn ring(big: f64, small: f64, quarter: bool) -> Shape {
    let mut f = [v3([0.0; 3]), v3([0.0, 0.0, 1.0])].concat();
    f.extend([Num(big), Num(small), Num(1.0), Num(0.0), Num(0.0)]);
    let surf: Geo = ("torus-surface", f);
    if !quarter {
        return Shape { faces: vec![(surf, false, vec![])], ..Shape::default() };
    }
    let (a, b) = ([big, 0.0, 0.0], [0.0, big, 0.0]);
    let (xa, xb) = ([small, 0.0, 0.0], [0.0, small, 0.0]);
    let (na, nb) = ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
    Shape {
        verts: vec![add(a, xa), add(b, xb)],
        edges: vec![(0, 0, Some(ellipse(a, na, xa, 1.0))), (1, 1, Some(ellipse(b, nb, xb, 1.0)))],
        faces: vec![
            (surf, false, vec![vec![(0, false)], vec![(1, true)]]),
            (plane(a, [0.0, -1.0, 0.0]), false, vec![vec![(0, true)]]),
            (plane(b, nb), false, vec![vec![(1, false)]]),
        ],
        ..Shape::default()
    }
}

/// Quarter of a cylinder whose round face and arcs are rational splines.
pub(crate) fn quarter_spline(r: f64, h: f64) -> Shape {
    let w = |v: V, w: f64| [v3(v).to_vec(), vec![Num(w)]].concat();
    let at = |z: f64| [([r, 0.0, z], 1.0), ([r, r, z], FRAC_1_SQRT_2), ([0.0, r, z], 1.0)];
    let net = |z: f64| at(z).into_iter().flat_map(|(p, k)| w(p, k)).collect::<Vec<Tok>>();
    let word = |s: &str| Word(s.into());
    let arc = |z: f64| -> Geo {
        let head = vec![Flag(false), Open, word("exactcur"), word("nurbs"), Int(2), Int(0), Int(2)];
        let knots = vec![Num(0.0), Int(2), Num(1.5), Int(2)];
        ("intcurve-curve", [head, knots, net(z), vec![Num(0.0), Close, Flag(false), Flag(false)]].concat())
    };
    let v = [
        [0.0, 0.0, 0.0],
        [r, 0.0, 0.0],
        [0.0, r, 0.0],
        [0.0, 0.0, h],
        [r, 0.0, h],
        [0.0, r, h],
    ];
    let mut s = polyhedron(&v, &[vec![vec![0, 1, 4, 3]], vec![vec![2, 0, 3, 5]]]);
    let find = |s: &Shape, a: usize, b: usize| {
        let e = s.edges.iter().position(|e| (e.0, e.1) == (a, b) || (e.0, e.1) == (b, a)).unwrap();
        (e, s.edges[e].0 != a)
    };
    let e = s.edges.len();
    s.edges.push((1, 2, Some(arc(0.0))));
    s.edges.push((4, 5, Some(arc(h))));
    let bottom = vec![(e, true), find(&s, 1, 0), find(&s, 0, 2)];
    let top = vec![(e + 1, false), find(&s, 5, 3), find(&s, 3, 4)];
    let round = vec![(e, false), find(&s, 2, 5), (e + 1, true), find(&s, 4, 1)];
    let head = vec![Flag(false), Open, word("exactsur"), word("nurbs"), Int(2), Int(1), word("both")];
    let kind = vec![Int(0), Int(0), word("none"), word("none"), Int(2), Int(2)];
    let knots = vec![Num(0.0), Int(2), Num(1.5), Int(2), Num(0.0), Int(1), Num(h), Int(1)];
    let surf = [head, kind, knots, net(0.0), net(h), vec![Num(0.0), Close]].concat();
    s.faces.push((plane(v[0], [0.0, 0.0, -1.0]), false, vec![bottom]));
    s.faces.push((plane(v[3], [0.0, 0.0, 1.0]), false, vec![top]));
    s.faces.push((("spline-surface", surf), false, vec![round]));
    s
}

/// The quarter cylinder of [`quarter_spline`] with its round face stored as a curve and its
/// motion, in the form `kind`.
pub(crate) fn quarter_swept(kind: &str, r: f64, h: f64) -> Shape {
    let mut s = quarter_spline(r, h);
    let word = |s: &str| Word(s.into());
    let arc = |k: usize| {
        let (_, f) = s.edges[k].2.clone().unwrap();
        [vec![word("intcurve")], f].concat()
    };
    let n = s.edges.len();
    let (low, high) = (arc(n - 2), arc(n - 1));
    let rest = match kind {
        "cylsur" => [low, v3([0.0, 0.0, h]).to_vec()].concat(),
        "sumsur" => {
            let up = [vec![word("straight")], v3([5.0, 0.0, 0.0]).to_vec(), v3([0.0, 0.0, 1.0]).to_vec()].concat();
            [low, up, vec![Flag(true), Num(0.0), Flag(true), Num(h)], v3([5.0, 0.0, 0.0]).to_vec()].concat()
        }
        _ => [low, high].concat(),
    };
    let last = s.faces.len() - 1;
    s.faces[last].0 .1 = [vec![Flag(false), Open, word(kind)], rest, vec![Close]].concat();
    s
}

/// Barrel: a parabola from (2, 0) over (3, h/2) to (2, h) turned about the z axis.
pub(crate) fn barrel(h: f64) -> Shape {
    let word = |s: &str| Word(s.into());
    let mut s = cylinder(2.0, 1.0, h, 0.0);
    let head = vec![Flag(false), Open, word("rotsur"), word("intcurve"), Flag(false), Open, word("exactcur")];
    let knots = vec![word("nubs"), Int(2), Int(0), Int(2), Num(0.0), Int(2), Num(1.5), Int(2)];
    let net = [[2.0, 0.0, 0.0], [3.0, 0.0, h / 2.0], [2.0, 0.0, h]].map(v3).concat();
    let axis = [v3([0.0; 3]), v3([0.0, 0.0, 1.0])].concat();
    s.faces[0].0 = ("spline-surface", [head, knots, net, vec![Num(0.0), Close], axis, vec![Close]].concat());
    s
}

/// Flat two-sided face with a square hole.
pub(crate) fn region() -> Shape {
    let sq = |a: f64, b: f64| [[a, a, 0.0], [b, a, 0.0], [b, b, 0.0], [a, b, 0.0]];
    let v = [sq(0.0, 4.0), sq(1.0, 2.0)].concat();
    let mut s = polyhedron(&v, &[vec![vec![0, 1, 2, 3], vec![7, 6, 5, 4]]]);
    s.double = true;
    s
}

type Rec = (String, Vec<Tok>);

/// Records of the shape, each with the common header fields of current versions.
pub(crate) fn records(s: &Shape) -> Vec<Rec> {
    let mut out: Vec<Rec> = vec![];
    let n_loops: usize = s.faces.iter().map(|f| f.2.len()).sum();
    let n_co: usize = s.faces.iter().flat_map(|f| &f.2).map(Vec::len).sum();
    let face0 = 4;
    let loop0 = face0 + s.faces.len();
    let co0 = loop0 + n_loops;
    let edge0 = co0 + n_co;
    let vert0 = edge0 + s.edges.len();
    let point0 = vert0 + s.verts.len();
    let curve0 = point0 + s.verts.len();
    let curves: Vec<Geo> = s.edges.iter().filter_map(|e| e.2.clone()).collect();
    let surf0 = curve0 + curves.len();
    let p = |i: usize| Ptr(i as i64);
    let no = || Ptr(-1);
    let mut add = |name: &str, f: Vec<Tok>| {
        // text has no negative zero
        let f = f.into_iter().map(|t| if let Num(v) = t { Num(v + 0.0) } else { t });
        out.push((name.into(), [no(), Int(-1), no()].into_iter().chain(f).collect()));
    };
    add("body", vec![p(1), no(), if s.place.is_some() { p(3) } else { no() }]);
    add("lump", vec![no(), p(2), p(0)]);
    add("shell", vec![no(), no(), p(face0), no(), p(1)]);
    let place = s.place.unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let words = ["no_rotate", "no_reflect", "no_shear"].map(|w| Word(w.into()));
    add("transform", place.into_iter().map(Num).chain(words).collect());
    let mut l = loop0;
    for (k, (_, rev, loops)) in s.faces.iter().enumerate() {
        let next = if k + 1 < s.faces.len() { p(face0 + k + 1) } else { no() };
        let first = if loops.is_empty() { no() } else { p(l) };
        l += loops.len();
        add("face", vec![next, first, p(2), no(), p(surf0 + k), Flag(*rev), Flag(s.double)]);
    }
    let (mut l, mut c) = (loop0, co0);
    for (k, (_, _, loops)) in s.faces.iter().enumerate() {
        for (j, ring) in loops.iter().enumerate() {
            let next = if j + 1 < loops.len() { p(l + 1) } else { no() };
            add("loop", vec![next, p(c), p(face0 + k)]);
            l += 1;
            c += ring.len();
        }
    }
    let (mut l, mut c) = (loop0, co0);
    for ring in s.faces.iter().flat_map(|f| &f.2) {
        let n = ring.len();
        for (j, (e, rev)) in ring.iter().enumerate() {
            let at = |k: usize| p(c + k % n);
            add("coedge", vec![at(j + 1), at(j + n - 1), no(), p(edge0 + e), Flag(*rev), p(l), no()]);
        }
        l += 1;
        c += n;
    }
    let mut c = curve0;
    for (a, b, curve) in &s.edges {
        let g = if curve.is_some() { p(c) } else { no() };
        c += usize::from(curve.is_some());
        let word = Word("unknown".into());
        add("edge", vec![p(vert0 + a), Num(0.0), p(vert0 + b), Num(1.0), no(), g, Flag(false), word]);
    }
    for k in 0..s.verts.len() {
        add("vertex", vec![no(), p(point0 + k)]);
    }
    for v in &s.verts {
        add("point", v3(*v).to_vec());
    }
    for (name, f) in curves.into_iter().chain(s.faces.iter().map(|f| f.0.clone())) {
        add(name, f);
    }
    out
}

fn word_of(t: &Tok) -> String {
    match t {
        Int(i) => i.to_string(),
        Num(v) => v.to_string(),
        Ptr(p) => format!("${p}"),
        Word(w) => w.clone(),
        Tok::Str(s) => format!("@{} {s}", s.len()),
        Flag(false) => "forward".into(),
        Flag(true) => "reversed".into(),
        Open => "{".into(),
        Close => "}".into(),
    }
}

pub(crate) fn sat(s: &Shape) -> String {
    let mut o = "700 0 1 0\n@8 our test @9 ACIS 7.0 A @3 now\n1 1e-06 1e-10\n".to_string();
    for (name, f) in records(s) {
        let f: Vec<String> = f.iter().map(word_of).collect();
        o += &format!("{name} {} #\n", f.join(" "));
    }
    o + "End-of-ACIS-data\n"
}

pub(crate) fn sab(s: &Shape) -> Vec<u8> {
    let mut o = b"ACIS BinaryFile".to_vec();
    for v in [700i32, 0, 1, 0] {
        o.extend(v.to_le_bytes());
    }
    let text = |o: &mut Vec<u8>, tag: u8, s: &str| {
        o.extend([tag, s.len() as u8]);
        o.extend(s.as_bytes());
    };
    let name = |o: &mut Vec<u8>, n: &str| {
        let parts: Vec<&str> = n.split('-').collect();
        for (k, p) in parts.iter().enumerate() {
            text(o, if k + 1 < parts.len() { 14 } else { 13 }, p);
        }
    };
    text(&mut o, 7, "our test");
    o.push(6);
    o.extend(1f64.to_le_bytes());
    for (n, f) in records(s) {
        name(&mut o, &n);
        for t in f {
            match t {
                Int(i) => {
                    o.push(4);
                    o.extend((i as i32).to_le_bytes());
                }
                Num(v) => {
                    o.push(6);
                    o.extend(v.to_le_bytes());
                }
                Ptr(p) => {
                    o.push(12);
                    o.extend((p as i32).to_le_bytes());
                }
                Word(w) => text(&mut o, 13, &w),
                Tok::Str(s) => text(&mut o, 7, &s),
                Flag(f) => o.push(if f { 10 } else { 11 }),
                Open => o.push(15),
                Close => o.push(16),
            }
        }
        o.push(17);
    }
    name(&mut o, "End-of-ACIS-data");
    o
}

/// The shape as a DXF record of type `kind`, with the text form.
pub(crate) fn dxf_record(kind: &str, layer: &str, s: &Shape) -> Vec<crate::dxf::Pair> {
    use crate::dxf::Pair;
    let mut r = vec![Pair::new(0, kind), Pair::new(5, "2A"), Pair::new(8, layer)];
    r.extend([Pair::new(100, "AcDbModelerGeometry"), Pair::new(70, "1")]);
    for l in sat(s).lines() {
        let l = crate::dxf::annot::sat_crypt(l).replace('^', "^ ");
        for (k, part) in l.as_bytes().chunks(255).enumerate() {
            r.push(Pair::new(if k == 0 { 1 } else { 3 }, String::from_utf8_lossy(part)));
        }
    }
    r
}
