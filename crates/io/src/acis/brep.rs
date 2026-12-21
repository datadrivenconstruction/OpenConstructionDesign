// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modeler records to the exchange entities the STEP mesher reads: faces with their surfaces,
//! loops, edges and curves. Every surface and curve is checked against the points it carries,
//! so a field read wrongly refuses the body instead of bending it.

use ddc_geom::pm::Pm;
use std::collections::{HashMap, HashSet};
use std::f64::consts::FRAC_1_SQRT_2;

use super::token::{Rec, Tok};
use crate::step::curve::{self, Curve};
use crate::step::math::*;
use crate::step::p21::{Store, P};
use crate::step::surf::Surf;

/// Faces and edges one file may hold.
const MAX_FACES: usize = 100_000;
const MAX_EDGES: usize = 1_000_000;
/// Places tried for the axis or direction of a swept surface, and the largest net built for one.
const MAX_GUESS: usize = 16;
const MAX_NET: usize = 1_000_000;
/// How far points may lie off their curves and surfaces, as a share of the size of the body.
const FIT: f64 = 5e-4;

type Res<T> = Result<T, String>;

/// Fields after the entity header: attribute pointer, and from version 7 on a history number
/// and one more pointer.
pub fn fields(r: &Rec) -> &[Tok] {
    let t = match r.toks.as_slice() {
        [Tok::Ptr(_), rest @ ..] => rest,
        t => t,
    };
    match t {
        [Tok::Int(_), Tok::Ptr(_), rest @ ..] => rest,
        _ => t,
    }
}

/// Pointer number `n` of the fields, -1 when there is none.
fn ptr(t: &[Tok], n: usize) -> i64 {
    t.iter()
        .filter_map(|x| if let Tok::Ptr(p) = x { Some(*p) } else { None })
        .nth(n)
        .unwrap_or(-1)
}

fn flags(t: &[Tok]) -> impl Iterator<Item = bool> + '_ {
    t.iter().filter_map(|x| if let Tok::Flag(f) = x { Some(*f) } else { None })
}

fn first_flag(t: &[Tok]) -> Res<bool> {
    flags(t).next().ok_or_else(|| "modeler record without a direction flag".into())
}

/// Direction of an edge or its use; the first versions write it as 0 or 1.
fn direction(t: &[Tok]) -> Res<bool> {
    let mut ints = t.iter().filter(|x| matches!(x, Tok::Int(_)));
    match (flags(t).next(), ints.next(), ints.next()) {
        (None, Some(Tok::Int(v @ (0 | 1))), None) => Ok(*v == 1),
        _ => first_flag(t),
    }
}

pub struct Cur<'a> {
    t: &'a [Tok],
    i: usize,
}

impl<'a> Cur<'a> {
    pub fn new(t: &'a [Tok]) -> Self {
        Cur { t, i: 0 }
    }
    fn peek(&self) -> Option<&'a Tok> {
        self.t.get(self.i)
    }
    fn num(&mut self) -> Res<f64> {
        let v = match self.peek() {
            Some(Tok::Num(v)) => *v,
            Some(Tok::Int(v)) => *v as f64,
            _ => return Err("modeler record misses a number".into()),
        };
        self.i += 1;
        Ok(v)
    }
    pub fn v3(&mut self) -> Res<V> {
        Ok([self.num()?, self.num()?, self.num()?])
    }
    fn int(&mut self) -> Res<i64> {
        let Some(Tok::Int(v)) = self.peek() else {
            return Err("modeler record misses a count".into());
        };
        self.i += 1;
        Ok(*v)
    }
    /// Closure, singularity and rational-type fields: a small number or a word.
    fn small(&mut self) -> Res<()> {
        match self.peek() {
            Some(Tok::Int(0..=8) | Tok::Word(_)) => {
                self.i += 1;
                Ok(())
            }
            _ => Err("modeler record misses a shape flag".into()),
        }
    }
    /// One end of a parameter range: unbounded, or bounded with its value.
    fn range_end(&mut self) -> Res<()> {
        if let Some(Tok::Flag(bounded)) = self.peek() {
            self.i += 1;
            if *bounded {
                self.num()?;
            }
        }
        Ok(())
    }
}

/// Contents of every `{ type … }` of the file in order of appearance: `{ ref n }` names them.
fn subtypes(recs: &[Rec]) -> Vec<&[Tok]> {
    let mut out: Vec<&[Tok]> = vec![];
    for r in recs {
        let mut open: Vec<(usize, Option<usize>)> = vec![];
        for (i, t) in r.toks.iter().enumerate() {
            match t {
                Tok::Open => {
                    let is_ref = matches!(r.toks.get(i + 1), Some(Tok::Word(w)) if w == "ref");
                    let slot = (!is_ref).then(|| {
                        out.push(&[]);
                        out.len() - 1
                    });
                    open.push((i, slot));
                }
                Tok::Close => {
                    if let Some((a, Some(slot))) = open.pop() {
                        out[slot] = &r.toks[a + 1..i];
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Knots of one spline direction as stored: distinct values with multiplicities.
#[derive(Clone, PartialEq)]
struct Knots {
    deg: usize,
    knots: Vec<f64>,
    mults: Vec<f64>,
}

impl Knots {
    fn read(c: &mut Cur, deg: i64, n: i64) -> Res<Knots> {
        let room = c.t.len() / 2;
        let n = usize::try_from(n).ok().filter(|n| (2..=room).contains(n));
        let n = n.ok_or("spline with a bad knot count")?;
        let deg = usize::try_from(deg).ok().filter(|d| (1..=25).contains(d));
        let deg = deg.ok_or("spline with a bad degree")?;
        let (mut knots, mut mults) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for _ in 0..n {
            knots.push(c.num()?);
            let m = c.int()?;
            if !(1..=deg as i64 + 1).contains(&m) {
                return Err("spline with a bad knot multiplicity".into());
            }
            mults.push(m as f64);
        }
        // the stored end knots leave out one repetition
        for k in [0, n - 1] {
            if mults[k] == deg as f64 {
                mults[k] += 1.0;
            } else if mults[k] != deg as f64 + 1.0 {
                return Err("spline with unclamped ends".into());
            }
        }
        Ok(Knots { deg, knots, mults })
    }

    /// Control points these knots call for.
    fn points(&self) -> usize {
        self.mults.iter().sum::<f64>() as usize - self.deg - 1
    }
}

/// Control points and, for a rational spline, their weights.
type Net = (Vec<V>, Option<Vec<f64>>);

fn net(c: &mut Cur, n: usize, rational: bool) -> Res<Net> {
    if n < 2 || n > c.t.len().saturating_sub(c.i) / 3 {
        return Err("spline with missing control points".into());
    }
    let (mut p, mut w) = (Vec::with_capacity(n), vec![]);
    for _ in 0..n {
        p.push(c.v3()?);
        if rational {
            w.push(c.num()?);
        }
    }
    Ok((p, rational.then_some(w)))
}

/// A curve that sweeps out a surface.
#[derive(Clone)]
struct Profile {
    k: Knots,
    p: Vec<V>,
    w: Option<Vec<f64>>,
}

impl Profile {
    /// The spline whose numbers start at `at` of the subtype `t`.
    fn spline(t: &[Tok], (at, rational): (usize, bool)) -> Res<Profile> {
        let mut c = Cur { t, i: at };
        let deg = c.int()?;
        c.small()?;
        let n = c.int()?;
        let k = Knots::read(&mut c, deg, n)?;
        let (p, w) = net(&mut c, k.points(), rational)?;
        Ok(Profile { k, p, w })
    }

    /// Whole ellipse around `o` from `x` over `y`.
    fn ellipse(o: V, y: V, x: V) -> Profile {
        let at = |(a, b): (f64, f64)| add(o, add(mul(x, a), mul(y, b)));
        Profile { k: ring_knots(), p: RING.map(at).to_vec(), w: Some(ring_weights()) }
    }

    fn weight(&self, i: usize) -> f64 {
        self.w.as_ref().map_or(1.0, |w| w[i])
    }

    /// Turned once around the axis through `o` along `d`.
    fn turned(&self, o: V, d: V) -> Option<(Knots, Knots, Net)> {
        let w = ring_weights();
        let (mut p, mut ws) = (vec![], vec![]);
        for (k, (a, b)) in RING.into_iter().enumerate() {
            for (i, q) in self.p.iter().enumerate() {
                let c = add(o, mul(d, dot(sub(*q, o), d)));
                let r = sub(*q, c);
                p.push(add(c, add(mul(r, a), mul(cross(d, r), b))));
                ws.push(w[k] * self.weight(i));
            }
        }
        Some((ring_knots(), self.k.clone(), (p, Some(ws))))
    }

    /// Moved along `d` as far as `pts` need.
    fn moved(&self, d: V, pts: &[V]) -> Option<(Knots, Knots, Net)> {
        let d = unit(d)?;
        let span = |v: &[V]| v.iter().map(|p| dot(*p, d)).fold((f64::MAX, f64::MIN), |r, x| (r.0.min(x), r.1.max(x)));
        let (own, all) = (span(&self.p), span(pts));
        let (lo, hi) = (all.0 - own.1, all.1 - own.0);
        let line = Profile {
            k: Knots { deg: 1, knots: vec![0.0, 1.0], mults: vec![2.0, 2.0] },
            p: vec![mul(d, lo), mul(d, hi)],
            w: None,
        };
        (hi > lo).then(|| self.summed(&line, [0.0; 3]))?
    }

    /// Every point of one curve carried along the other: a(u) + b(v) - o.
    fn summed(&self, b: &Profile, o: V) -> Option<(Knots, Knots, Net)> {
        (self.p.len().checked_mul(b.p.len())? <= MAX_NET).then_some(())?;
        let (mut p, mut w) = (vec![], vec![]);
        for (i, x) in self.p.iter().enumerate() {
            for (j, y) in b.p.iter().enumerate() {
                p.push(sub(add(*x, *y), o));
                w.push(self.weight(i) * b.weight(j));
            }
        }
        let w = (self.w.is_some() || b.w.is_some()).then_some(w);
        Some((self.k.clone(), b.k.clone(), (p, w)))
    }

    /// Straight lines between two curves of one parametrization.
    fn ruled(&self, b: &Profile) -> Option<(Knots, Knots, Net)> {
        if self.k != b.k || self.p.len() != b.p.len() {
            return None;
        }
        let k = Knots { deg: 1, knots: vec![0.0, 1.0], mults: vec![2.0, 2.0] };
        let p = self.p.iter().zip(&b.p).flat_map(|(a, b)| [*a, *b]).collect();
        let ws = || (0..self.p.len()).flat_map(|i| [self.weight(i), b.weight(i)]).collect();
        Some((self.k.clone(), k, (p, (self.w.is_some() || b.w.is_some()).then(ws))))
    }
}

/// Control points of a whole circle as four quarters, on its axes.
const RING: [(f64, f64); 9] = [
    (1.0, 0.0),
    (1.0, 1.0),
    (0.0, 1.0),
    (-1.0, 1.0),
    (-1.0, 0.0),
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
    (1.0, 0.0),
];

fn ring_knots() -> Knots {
    Knots { deg: 2, knots: vec![0.0, 1.0, 2.0, 3.0, 4.0], mults: vec![3.0, 2.0, 2.0, 2.0, 3.0] }
}

fn ring_weights() -> Vec<f64> {
    (0..9).map(|k| if k % 2 == 0 { 1.0 } else { FRAC_1_SQRT_2 }).collect()
}

/// Position of the bracket that closes the first one opened in `t`.
fn closing(t: &[Tok]) -> Option<usize> {
    let mut depth = 0;
    for (i, x) in t.iter().enumerate() {
        match x {
            Tok::Open => depth += 1,
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Positions right after a spline keyword that belongs to the subtype itself, not to a nested
/// one, each with the flag "rational".
fn splines(t: &[Tok]) -> Vec<(usize, bool)> {
    let mut depth = 0i32;
    let mut out = vec![];
    for (i, x) in t.iter().enumerate() {
        match x {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Word(w) if depth == 0 && (w == "nubs" || w == "nurbs") => out.push((i + 1, w == "nurbs")),
            _ => {}
        }
    }
    out
}

fn subtype_name(t: &[Tok]) -> String {
    match t.first() {
        Some(Tok::Word(w)) => w.chars().take(40).collect(),
        _ => "unnamed".into(),
    }
}

fn nums(v: &[f64]) -> P {
    P::List(v.iter().map(|x| P::Real(*x)).collect())
}

fn flag(b: bool) -> P {
    P::Enum(if b { "T" } else { "F" }.into())
}

/// The empty name every exchange entity starts with.
fn no_name() -> P {
    P::Str(String::new())
}

/// One body for the mesher.
pub struct Solid {
    pub id: u64,
    pub place: Xf,
    /// Every face is two-sided (a region or sheet), so the faces need not close.
    pub sheet: bool,
}

pub struct Conv<'a> {
    recs: &'a [Rec],
    pub st: Store,
    subs: Vec<&'a [Tok]>,
    /// Edge record to its instance, or None for an edge without length.
    edges: HashMap<i64, Option<u64>>,
    verts: HashMap<i64, (u64, V)>,
    pub tol: f64,
    pub size: f64,
}

impl<'a> Conv<'a> {
    pub fn new(recs: &'a [Rec]) -> Res<Self> {
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        let mut round: f64 = 0.0;
        for r in recs {
            let mut c = Cur::new(fields(r));
            let radius = match r.name.as_str() {
                "point" => {
                    let p = c.v3()?;
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                    0.0
                }
                "sphere-surface" => {
                    c.v3()?;
                    c.num()?.abs()
                }
                "torus-surface" => {
                    c.v3()?;
                    c.v3()?;
                    c.num()?.abs() + c.num()?.abs()
                }
                "ellipse-curve" => {
                    c.v3()?;
                    c.v3()?;
                    len(c.v3()?)
                }
                _ => 0.0,
            };
            round = round.max(2.0 * radius);
        }
        let size = round.max(if lo[0] <= hi[0] { dist(lo, hi) } else { 0.0 });
        if !(size > 1e-9 && size < 1e12) {
            return Err("body without size".into());
        }
        Ok(Conv {
            recs,
            st: Store::default(),
            subs: subtypes(recs),
            edges: HashMap::new(),
            verts: HashMap::new(),
            tol: size * FIT,
            size,
        })
    }

    fn rec(&self, i: i64, base: &str) -> Res<&'a Rec> {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.recs.get(i))
            .filter(|r| r.base() == base)
            .ok_or_else(|| format!("broken reference to a {base}"))
    }

    /// Records of a linked list that starts at `first`; pointer 0 of each names the next one.
    fn chain(&self, first: i64, base: &str, out: &mut Vec<i64>, seen: &mut HashSet<i64>) -> Res<()> {
        let mut i = first;
        while i >= 0 {
            if !seen.insert(i) {
                return Err(format!("{base} list runs in a circle"));
            }
            out.push(i);
            i = ptr(fields(self.rec(i, base)?), 0);
        }
        Ok(())
    }

    /// Faces of one body, through its lumps, shells and subshells.
    fn faces(&self, body: &Rec, seen: &mut HashSet<i64>) -> Res<Vec<i64>> {
        let mut faces = vec![];
        let mut lumps = vec![];
        self.chain(ptr(fields(body), 0), "lump", &mut lumps, seen)?;
        for l in lumps {
            let mut shells = vec![];
            self.chain(ptr(fields(self.rec(l, "lump")?), 1), "shell", &mut shells, seen)?;
            for s in shells {
                let f = fields(self.rec(s, "shell")?);
                self.chain(ptr(f, 2), "face", &mut faces, seen)?;
                // subshell: parent, next, child, first face
                let mut todo = vec![ptr(f, 1)];
                while let Some(k) = todo.pop() {
                    if k < 0 {
                        continue;
                    }
                    if !seen.insert(k) {
                        return Err("subshell list runs in a circle".into());
                    }
                    let t = fields(self.rec(k, "subshell")?);
                    todo.extend([ptr(t, 1), ptr(t, 2)]);
                    self.chain(ptr(t, 3), "face", &mut faces, seen)?;
                }
            }
        }
        Ok(faces)
    }

    pub fn bodies(&mut self) -> Res<Vec<Solid>> {
        let mut seen = HashSet::new();
        let mut out = vec![];
        let mut count = 0;
        for body in self.recs.iter().filter(|r| r.name == "body") {
            let faces = self.faces(body, &mut seen)?;
            count += faces.len();
            if count > MAX_FACES {
                return Err("too many faces".into());
            }
            if faces.is_empty() {
                continue;
            }
            let mut sheet = true;
            let mut ids = vec![];
            for f in faces {
                // direction, then sides
                sheet &= flags(fields(self.rec(f, "face")?)).nth(1) == Some(true);
                ids.push(P::Ref(self.face(f)?));
            }
            let place = self.placement(body)?;
            let shell = self.st.add(vec![("CLOSED_SHELL", vec![no_name(), P::List(ids)])]);
            let id = self.st.add(vec![("MANIFOLD_SOLID_BREP", vec![no_name(), P::Ref(shell)])]);
            out.push(Solid { id, place, sheet });
        }
        if out.is_empty() {
            return Err("body without faces".into());
        }
        Ok(out)
    }

    /// The body transform: nine numbers of the rotation, the shift, the scale.
    fn placement(&self, body: &Rec) -> Res<Xf> {
        let t = ptr(fields(body), 2);
        if t < 0 {
            return Ok(Xf::ID);
        }
        let mut v: Vec<f64> = vec![];
        for x in &self.rec(t, "transform")?.toks {
            match x {
                Tok::Int(i) => v.push(*i as f64),
                Tok::Num(n) => v.push(*n),
                // some writers keep the whole transform as one text
                Tok::Str(s) => v.extend(s.split_whitespace().filter_map(ddc_model::parse_invariant)),
                _ => {}
            }
        }
        // the first versions end with three numbers where later ones have words
        if v.len() == 16 && v[13..].iter().all(|x| *x == 0.0 || *x == 1.0) {
            v.truncate(13);
        }
        let a = v.len().checked_sub(13).map(|k| &v[k..]).ok_or("body placement is cut off")?;
        let row = |k: usize| [a[k], a[k + 1], a[k + 2]];
        let (x, y, z, s) = (row(0), row(3), row(6), a[12]);
        let ortho = [x, y, z].iter().all(|r| (len(*r) - 1.0).abs() < 1e-6)
            && [dot(x, y), dot(y, z), dot(x, z)].iter().all(|d| d.abs() < 1e-6);
        if !ortho || !(s > 0.0 && s < 1e12) || a.iter().any(|v| !v.is_finite()) {
            return Err("body placement with shear".into());
        }
        // points are rows: p' = p R s + t
        let m = [0, 1, 2].map(|c| [x[c] * s, y[c] * s, z[c] * s]);
        Ok(Xf { m, t: row(9) })
    }

    fn point(&mut self, p: V) -> u64 {
        self.st.add(vec![("CARTESIAN_POINT", vec![no_name(), nums(&p)])])
    }

    fn axes(&mut self, o: V, z: V, x: V) -> P {
        let o = self.point(o);
        let z = self.st.add(vec![("DIRECTION", vec![no_name(), nums(&z)])]);
        let x = self.st.add(vec![("DIRECTION", vec![no_name(), nums(&x)])]);
        let args = vec![no_name(), P::Ref(o), P::Ref(z), P::Ref(x)];
        P::Ref(self.st.add(vec![("AXIS2_PLACEMENT_3D", args)]))
    }

    fn vertex(&mut self, i: i64) -> Res<(u64, V)> {
        if let Some(v) = self.verts.get(&i) {
            return Ok(*v);
        }
        // the point is the second pointer, after the edge
        let p = ptr(fields(self.rec(i, "vertex")?), 1);
        let at = Cur::new(fields(self.rec(p, "point")?)).v3()?;
        let id = self.point(at);
        let v = (self.st.add(vec![("VERTEX_POINT", vec![no_name(), P::Ref(id)])]), at);
        self.verts.insert(i, v);
        Ok(v)
    }

    fn edge(&mut self, i: i64) -> Res<Option<u64>> {
        if let Some(e) = self.edges.get(&i) {
            return Ok(*e);
        }
        if self.edges.len() >= MAX_EDGES {
            return Err("too many edges".into());
        }
        let t = fields(self.rec(i, "edge")?);
        let (start, end, c) = (ptr(t, 0), ptr(t, 1), ptr(t, 3));
        let sense = direction(t)?;
        let ((va, a), (vb, b)) = (self.vertex(start)?, self.vertex(end)?);
        let e = if c < 0 {
            if start != end {
                return Err("edge without a curve".into());
            }
            None
        } else {
            let (curve, back) = self.curve(c, a, b)?;
            let args = vec![no_name(), P::Ref(va), P::Ref(vb), P::Ref(curve), flag(sense == back)];
            Some(self.st.add(vec![("EDGE_CURVE", args)]))
        };
        self.edges.insert(i, e);
        Ok(e)
    }

    /// The curve instance and whether it runs against its record; `a` and `b` must lie on it.
    fn curve(&mut self, i: i64, a: V, b: V) -> Res<(u64, bool)> {
        let r = self.rec(i, "curve")?;
        let mut c = Cur::new(fields(r));
        let off = || "edge ends leave their curve".to_string();
        let near = self.tol;
        match r.name.as_str() {
            "straight-curve" => {
                let o = c.v3()?;
                let d = unit(c.v3()?).ok_or("line without a direction")?;
                let on = |p: V| len(cross(sub(p, o), d)) <= near;
                if !(on(a) && on(b)) {
                    return Err(off());
                }
                Ok((self.st.add(vec![("LINE", vec![no_name()])]), false))
            }
            "ellipse-curve" => {
                let (o, n, x, k) = (c.v3()?, c.v3()?, c.v3()?, c.num()?);
                let (n, ra) = (unit(n).ok_or("ellipse without a plane")?, len(x));
                if !(ra > 0.0 && k > 0.0 && k.is_finite()) || dot(n, x).abs() > 1e-6 * ra {
                    return Err("ellipse with bad axes".into());
                }
                let ax = Ax::new(o, Some(n), Some(x));
                let on = |p: V| {
                    let l = ax.local(p);
                    let t = (l[1] / (ra * k)).atan2_p(l[0] / ra);
                    dist(p, ax.at(ra * t.cos_p(), ra * k * t.sin_p(), 0.0)) <= near
                };
                if !(on(a) && on(b)) {
                    return Err(off());
                }
                let pl = self.axes(o, n, x);
                let id = if (k - 1.0).abs() < 1e-9 {
                    self.st.add(vec![("CIRCLE", vec![no_name(), pl, P::Real(ra)])])
                } else {
                    self.st.add(vec![("ELLIPSE", vec![no_name(), pl, P::Real(ra), P::Real(ra * k)])])
                };
                Ok((id, false))
            }
            "intcurve-curve" => {
                let back = first_flag(c.t)?;
                let t = self.subtype(c.t)?;
                let found = splines(t).first().copied();
                let found = found.ok_or_else(|| format!("curve {}", subtype_name(t)))?;
                let Profile { k, p, w } = Profile::spline(t, found)?;
                let ids = p.into_iter().map(|p| P::Ref(self.point(p))).collect();
                let mut parts = vec![
                    ("B_SPLINE_CURVE", vec![P::Real(k.deg as f64), P::List(ids)]),
                    ("B_SPLINE_CURVE_WITH_KNOTS", vec![nums(&k.mults), nums(&k.knots)]),
                ];
                if let Some(w) = w {
                    parts.push(("RATIONAL_B_SPLINE_CURVE", vec![nums(&w)]));
                }
                let id = self.st.add(parts);
                let Curve::Spline(s) = curve::read(&self.st, id, 0)? else {
                    return Err("spline curve not read".into());
                };
                let on = |p: V| dist(s.at(s.invert(p)), p) <= near;
                if !(on(a) && on(b)) {
                    return Err(off());
                }
                Ok((id, back))
            }
            n => Err(format!("curve {}", n.trim_end_matches("-curve"))),
        }
    }

    /// Contents of the first `{ … }`, looked up when it is a reference.
    fn subtype(&self, t: &'a [Tok]) -> Res<&'a [Tok]> {
        let a = t.iter().position(|x| *x == Tok::Open).ok_or("spline without data")?;
        if let (Some(Tok::Word(w)), Some(Tok::Int(n))) = (t.get(a + 1), t.get(a + 2)) {
            if w == "ref" {
                return usize::try_from(*n)
                    .ok()
                    .and_then(|n| self.subs.get(n).copied())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "broken reference to spline data".into());
            }
        }
        let mut depth = 0;
        for (i, x) in t.iter().enumerate().skip(a) {
            match x {
                Tok::Open => depth += 1,
                Tok::Close => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Ok(&t[a + 1..i]);
            }
        }
        Err("spline data is not closed".into())
    }

    fn face(&mut self, i: i64) -> Res<u64> {
        let t = fields(self.rec(i, "face")?);
        let (first, surface, sense) = (ptr(t, 1), ptr(t, 4), first_flag(t)?);
        let mut loops = vec![];
        let mut seen = HashSet::new();
        self.chain(first, "loop", &mut loops, &mut seen)?;
        let mut bounds = vec![];
        let mut pts: Vec<V> = vec![];
        for l in loops {
            let start = ptr(fields(self.rec(l, "loop")?), 1);
            let (mut k, mut oes) = (start, vec![]);
            loop {
                if k < 0 || !seen.insert(k) {
                    return Err("face loop is not closed".into());
                }
                let t = fields(self.rec(k, "coedge")?);
                let back = direction(t)?;
                if let Some(e) = self.edge(ptr(t, 3))? {
                    pts.extend(self.sampled(e)?);
                    let args = vec![no_name(), P::Derived, P::Derived, P::Ref(e), flag(!back)];
                    oes.push(P::Ref(self.st.add(vec![("ORIENTED_EDGE", args)])));
                }
                k = ptr(t, 0);
                if k == start {
                    break;
                }
            }
            // a lone vertex (the tip of a cone) bounds nothing
            if !oes.is_empty() {
                let l = self.st.add(vec![("EDGE_LOOP", vec![no_name(), P::List(oes)])]);
                let b = self.st.add(vec![("FACE_BOUND", vec![no_name(), P::Ref(l), flag(true)])]);
                bounds.push(P::Ref(b));
            }
        }
        let (s, turned) = self.surface(surface, &pts)?;
        let args = vec![no_name(), P::List(bounds), P::Ref(s), flag(sense == turned)];
        Ok(self.st.add(vec![("ADVANCED_FACE", args)]))
    }

    fn sampled(&self, edge: u64) -> Res<Vec<V>> {
        let a = self.st.rec(edge, "EDGE_CURVE").unwrap_or(&[]);
        let at = |k: usize| {
            let v = a.get(k).and_then(P::id).and_then(|v| self.st.rec(v, "VERTEX_POINT"));
            curve::point(&self.st, v.and_then(|v| v.get(1)).and_then(P::id).unwrap_or(0))
        };
        let c = curve::read(&self.st, a.get(3).and_then(P::id).unwrap_or(0), 0)?;
        let same = a.get(4).and_then(P::flag).unwrap_or(true);
        Ok(curve::sample(&c, at(1)?, at(2)?, same, self.tol))
    }

    /// The surface instance and whether its normal is turned against the record's.
    /// `pts`: points of the edges around the face.
    fn surface(&mut self, i: i64, pts: &[V]) -> Res<(u64, bool)> {
        let r = self.rec(i, "surface")?;
        let mut c = Cur::new(fields(r));
        match r.name.as_str() {
            "plane-surface" => {
                let (o, n) = (c.v3()?, c.v3()?);
                let x = c.v3().unwrap_or([0.0; 3]);
                let n = unit(n).ok_or("plane without a normal")?;
                let pl = self.axes(o, n, side(n, x));
                Ok((self.st.add(vec![("PLANE", vec![no_name(), pl])]), false))
            }
            "cone-surface" => {
                let (o, n, x, k) = (c.v3()?, c.v3()?, c.v3()?, c.num()?);
                c.range_end()?;
                c.range_end()?;
                let (sin, cos) = (c.num()?, c.num()?);
                let n = unit(n).ok_or("cone without an axis")?;
                let ra = len(x);
                let bad = !(ra > 0.0 && k > 0.0)
                    || dot(n, x).abs() > 1e-6 * ra
                    || (sin * sin + cos * cos - 1.0).abs() > 1e-6
                    || cos.abs() < 1e-9;
                if bad {
                    return Err("surface cone with bad axes".into());
                }
                let t = sin / cos;
                // a negative cosine turns the normal towards the axis
                let turned = cos < 0.0;
                if (k - 1.0).abs() > 1e-9 {
                    let id = self.elliptic(Ax::new(o, Some(n), Some(x)), ra, ra * k, t, pts)?;
                    return Ok((id, turned));
                }
                let pl = self.axes(o, n, x);
                let id = if t.abs() < 1e-12 {
                    self.st.add(vec![("CYLINDRICAL_SURFACE", vec![no_name(), pl, P::Real(ra)])])
                } else {
                    let args = vec![no_name(), pl, P::Real(ra), P::Real(t.atan_p())];
                    self.st.add(vec![("CONICAL_SURFACE", args)])
                };
                Ok((id, turned))
            }
            "sphere-surface" => {
                let (o, r) = (c.v3()?, c.num()?);
                if r == 0.0 {
                    return Err("surface sphere without a radius".into());
                }
                let z = free_axis(o, pts);
                let pl = self.axes(o, z, side(z, [0.0; 3]));
                let id = self.st.add(vec![("SPHERICAL_SURFACE", vec![no_name(), pl, P::Real(r.abs())])]);
                Ok((id, r < 0.0))
            }
            "torus-surface" => {
                let (o, n, big, small) = (c.v3()?, c.v3()?, c.num()?, c.num()?);
                let x = c.v3().unwrap_or([0.0; 3]);
                if !(big > small.abs() && small != 0.0) {
                    return Err("surface torus (crossing itself)".into());
                }
                let n = unit(n).ok_or("torus without an axis")?;
                let pl = self.axes(o, n, side(n, x));
                let args = vec![no_name(), pl, P::Real(big), P::Real(small.abs())];
                Ok((self.st.add(vec![("TOROIDAL_SURFACE", args)]), small < 0.0))
            }
            "spline-surface" => {
                let back = first_flag(c.t)?;
                let t = self.subtype(c.t)?;
                for (at, rational) in splines(t) {
                    for by_v in [true, false] {
                        let Ok(id) = self.spline(t, at, rational, by_v) else { continue };
                        if Surf::read(&self.st, id, 1.0, self.tol).is_ok_and(|s| fits(&s, pts, self.tol)) {
                            return Ok((id, back));
                        }
                    }
                }
                for (ku, kv, (p, w)) in self.swept(t, pts) {
                    let id = self.grid(&ku, &kv, p, w, false);
                    if Surf::read(&self.st, id, 1.0, self.tol).is_ok_and(|s| fits(&s, pts, self.tol)) {
                        return Ok((id, back));
                    }
                }
                Err(format!("surface spline {}", subtype_name(t)))
            }
            n => Err(format!("surface {}", n.trim_end_matches("-surface"))),
        }
    }

    /// `by_v`: the stored points run along u, one row per v.
    fn spline(&mut self, t: &[Tok], at: usize, rational: bool, by_v: bool) -> Res<u64> {
        let mut c = Cur { t, i: at };
        let (du, dv) = (c.int()?, c.int()?);
        for _ in 0..if rational { 5 } else { 4 } {
            c.small()?;
        }
        let (nu, nv) = (c.int()?, c.int()?);
        let ku = Knots::read(&mut c, du, nu)?;
        let kv = Knots::read(&mut c, dv, nv)?;
        let (nu, nv) = (ku.points(), kv.points());
        let (p, w) = net(&mut c, nu.checked_mul(nv).ok_or("spline too large")?, rational)?;
        Ok(self.grid(&ku, &kv, p, w, by_v))
    }

    /// Candidates for a surface stored as curves and a motion: a curve turned about an axis or
    /// moved along a line or a second curve, or lines between two curves. The order of the
    /// fields differs between versions, so each is only taken when the edges of the face lie on it.
    fn swept(&self, t: &'a [Tok], pts: &[V]) -> Vec<(Knots, Knots, Net)> {
        let Some((curves, nums)) = self.parts(t) else { return vec![] };
        let name = subtype_name(t);
        let at = |i: usize| [nums[i], nums[i + 1], nums[i + 2]];
        let full = |v: V| v.iter().any(|x| *x != 0.0) && v.iter().all(|x| x.is_finite());
        let mut out = vec![];
        match (name.as_str(), curves.as_slice()) {
            ("rotsur" | "rot_spl_sur", [c]) => {
                for i in 0..(nums.len() + 1).saturating_sub(6).min(MAX_GUESS) {
                    if (len(at(i + 3)) - 1.0).abs() < 1e-6 {
                        out.extend(c.turned(at(i), at(i + 3)));
                    }
                }
            }
            ("cylsur" | "cyl_spl_sur" | "extsur" | "ext_spl_sur", [c]) => {
                for i in 0..(nums.len() + 1).saturating_sub(3).min(MAX_GUESS) {
                    if full(at(i)) {
                        out.extend(c.moved(at(i), pts));
                    }
                }
            }
            ("sumsur" | "sum_spl_sur", [a, b]) => {
                for i in 0..(nums.len() + 1).saturating_sub(3).min(MAX_GUESS) {
                    out.extend(a.summed(b, at(i)));
                }
            }
            ("ruledsur" | "rule_sur", [a, b]) => out.extend(a.ruled(b)),
            _ => {}
        }
        out
    }

    /// The curves stored directly inside a surface, and the other numbers beside them.
    fn parts(&self, t: &'a [Tok]) -> Option<(Vec<Profile>, Vec<f64>)> {
        let (mut curves, mut nums) = (vec![], vec![]);
        let mut i = 1;
        while i < t.len() {
            match &t[i] {
                Tok::Word(w) if w == "intcurve" => {
                    let rest = &t[i..];
                    let s = self.subtype(rest).ok()?;
                    curves.push(Profile::spline(s, *splines(s).first()?).ok()?);
                    i += closing(rest)?;
                }
                Tok::Word(w) if w == "ellipse" => {
                    let mut c = Cur { t, i: i + 1 };
                    let (o, n, x, k) = (c.v3().ok()?, c.v3().ok()?, c.v3().ok()?, c.num().ok()?);
                    curves.push(Profile::ellipse(o, mul(cross(unit(n)?, x), k), x));
                    i = c.i - 1;
                }
                // a straight line is only wanted as the second curve of a sum
                Tok::Word(w) if w == "straight" => {
                    let mut c = Cur { t, i: i + 1 };
                    let (o, d) = (c.v3().ok()?, unit(c.v3().ok()?)?);
                    let far = mul(d, 4.0 * self.size);
                    let k = Knots { deg: 1, knots: vec![-1.0, 1.0], mults: vec![2.0, 2.0] };
                    curves.push(Profile { k, p: vec![sub(o, far), add(o, far)], w: None });
                    i = c.i - 1;
                }
                // the ends of a range belong to the curve before them
                Tok::Flag(true) if matches!(t.get(i + 1), Some(Tok::Num(_) | Tok::Int(_))) => i += 1,
                Tok::Open => i += closing(&t[i..])?,
                Tok::Num(v) => nums.push(*v),
                Tok::Int(v) => nums.push(*v as f64),
                _ => {}
            }
            i += 1;
        }
        Some((curves, nums))
    }

    /// Surface over a net of points; `by_v`: they run along u, one row per v.
    fn grid(&mut self, ku: &Knots, kv: &Knots, p: Vec<V>, w: Option<Vec<f64>>, by_v: bool) -> u64 {
        let (nu, nv) = (ku.points(), kv.points());
        let at = |u: usize, v: usize| if by_v { v * nu + u } else { u * nv + v };
        let ids: Vec<u64> = p.into_iter().map(|p| self.point(p)).collect();
        let grid = |f: &dyn Fn(usize) -> P| {
            P::List((0..nu).map(|u| P::List((0..nv).map(|v| f(at(u, v))).collect())).collect())
        };
        let rows = grid(&|k| P::Ref(ids[k]));
        let w = w.map(|w| grid(&|k| P::Real(w[k])));
        self.patch(ku, kv, rows, w)
    }

    fn patch(&mut self, ku: &Knots, kv: &Knots, rows: P, w: Option<P>) -> u64 {
        let knots = vec![nums(&ku.mults), nums(&kv.mults), nums(&ku.knots), nums(&kv.knots)];
        let mut parts = vec![
            ("B_SPLINE_SURFACE", vec![P::Real(ku.deg as f64), P::Real(kv.deg as f64), rows]),
            ("B_SPLINE_SURFACE_WITH_KNOTS", knots),
        ];
        if let Some(w) = w {
            parts.push(("RATIONAL_B_SPLINE_SURFACE", vec![w]));
        }
        self.st.add(parts)
    }

    /// Cylinder or cone over an ellipse as an exact rational patch that covers `pts`.
    fn elliptic(&mut self, ax: Ax, ra: f64, rb: f64, t: f64, pts: &[V]) -> Res<u64> {
        let h = pts.iter().map(|p| ax.local(*p)[2]);
        let (lo, hi) = h.fold((f64::MAX, f64::MIN), |a, z| (a.0.min(z), a.1.max(z)));
        if lo > hi {
            return Err("surface elliptic cylinder without edges".into());
        }
        let m = ((hi - lo) * 0.01).max(self.tol);
        let (mut lo, mut hi) = (lo - m, hi + m);
        if t != 0.0 {
            // the patch must not run past the tip
            let tip = -ra / t;
            if tip > (lo + hi) / 2.0 {
                hi = hi.min(tip);
            } else {
                lo = lo.max(tip);
            }
        }
        if hi <= lo {
            return Err("surface elliptic cone without height".into());
        }
        let (mut rows, mut ws) = (vec![], vec![]);
        for (k, (cx, cy)) in RING.into_iter().enumerate() {
            let mut row = vec![];
            for z in [lo, hi] {
                let s = 1.0 + z * t / ra;
                row.push(P::Ref(self.point(ax.at(ra * s * cx, rb * s * cy, z))));
            }
            rows.push(P::List(row));
            let w = if k % 2 == 0 { 1.0 } else { FRAC_1_SQRT_2 };
            ws.push(nums(&[w, w]));
        }
        let ku = ring_knots();
        let kv = Knots { deg: 1, knots: vec![lo, hi], mults: vec![2.0, 2.0] };
        Ok(self.patch(&ku, &kv, P::List(rows), Some(P::List(ws))))
    }
}

/// `x` made usable as a direction across `z`.
fn side(z: V, x: V) -> V {
    let across = |x: V| {
        let d = sub(x, mul(z, dot(x, z)));
        unit(d).filter(|_| len(d) > 1e-9)
    };
    let least = (0..3).min_by(|a, b| z[*a].abs().total_cmp(&z[*b].abs())).unwrap_or(0);
    let mut e = [0.0; 3];
    e[least] = 1.0;
    across(x).or_else(|| across(e)).unwrap_or([1.0, 0.0, 0.0])
}

/// Sphere axis that keeps the poles of its parameters away from the edges of the face.
fn free_axis(o: V, pts: &[V]) -> V {
    const DIRS: [V; 9] = [
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 1.0],
        [1.0, -1.0, 1.0],
        [-1.0, 1.0, 1.0],
        [-1.0, -1.0, 1.0],
        [0.9, 0.3, 0.2],
        [0.2, -0.4, 0.9],
    ];
    let step = (pts.len() / 2000).max(1);
    let mut best = (-1.0, DIRS[0]);
    for d in DIRS {
        let d = unit(d).unwrap_or(d);
        let near = pts
            .iter()
            .step_by(step)
            .filter_map(|p| unit(sub(*p, o)))
            .map(|p| len(cross(p, d)))
            .fold(1.0, f64::min);
        // the first axis that is clear enough keeps simple bodies simple
        if near > 0.3 {
            return d;
        }
        if near > best.0 {
            best = (near, d);
        }
    }
    best.1
}

fn fits(s: &Surf, pts: &[V], tol: f64) -> bool {
    let step = (pts.len() / 200).max(1);
    !pts.is_empty()
        && pts.iter().step_by(step).all(|p| {
            let (q, _) = s.project(*p, None);
            dist(s.eval(q), *p) <= tol
        })
}
