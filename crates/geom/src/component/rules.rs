// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `rule`: what a family file says must hold, checked on the built bodies after a change.
//!
//! ```text
//! rule wall Cup >= 1.2mm              # thinnest wall of one body, or `wall all`
//! rule gap Pin H1 >= 0.1mm <= 0.3mm   # distance between two bodies, or a body and a bore
//! rule apart all                      # no two bodies overlap; or `apart A B`
//! rule Width - 2 * Board >= 300mm "shelf too narrow"
//! ```
//!
//! Method: the bodies are built at the fine level with the voids cut. A wall is measured by rays
//! along the inward normal from seven points of every triangle to the first face that looks
//! back (within 45 degrees); a gap is the exact distance of the two triangle sets. Both carry the
//! error of the facets: a circle of radius r is 64 chords, so up to 0.0012 r, and 0.2 % of the
//! limit (at least 2 um) is let pass.

use super::expr::{self, Expr, Op, LENGTH};
use super::ext::{NestPlace, NestVal};
use super::{Family, Lod, Resolved, Value};
use crate::csg::BoolOp;
use crate::math::{v3, V3};
use crate::mesh::Mesh;
use std::sync::Arc;
use web_time::{Duration, Instant};

/// Codes of the findings of a file's own rules (beside `validate::CODES`).
pub const CODES: [&str; 2] = ["rule_broken", "rule_unmeasured"];

/// Triangles past which a wall or a gap is not measured.
const MAX_TRIS: usize = 200_000;
/// Overlap volume taken as touching, m3.
const OVERLAP_M3: f64 = 1e-10;

#[derive(Clone, Debug, PartialEq)]
pub enum RuleKind {
    /// `body` or `all`.
    Wall { body: String, min: Expr },
    Gap { a: String, b: String, min: Option<Expr>, max: Option<Expr> },
    /// None: every pair.
    Apart(Option<(String, String)>),
    Holds(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// The statement after `rule`, spaces single.
    pub text: String,
    /// The author's words for a broken rule.
    pub why: Option<String>,
    pub kind: RuleKind,
}

/// One rule that does not hold, or could not be measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Broken {
    /// Index among the `rule` statements.
    pub rule: usize,
    pub text: String,
    pub why: Option<String>,
    pub unmeasured: bool,
    pub measured: String,
    /// Where: the bodies and a point in mm.
    pub place: String,
    /// Settable parameters the measured value follows.
    pub change: Vec<String>,
    /// The type or value it was found at; empty: the values asked.
    pub when: String,
}

impl Broken {
    pub fn code(&self) -> &'static str {
        CODES[self.unmeasured as usize]
    }

    pub fn message(&self) -> String {
        let mut s = format!("rule {}", self.text);
        if let Some(w) = &self.why {
            s += &format!(" ({w})");
        }
        if !self.when.is_empty() {
            s += &format!(" at {}", self.when);
        }
        s += &format!(": {}", self.measured);
        if !self.place.is_empty() {
            s += &format!(", {}", self.place);
        }
        if !self.change.is_empty() {
            s += &format!("; change {}", self.change.join(" or "));
        }
        s
    }
}

pub(super) fn parse(rest: &str) -> Result<Rule, String> {
    const USE: &str = "rule wall <body|all> >= d | gap <a> <b> [>= d] [<= d] | apart all|<a> <b> | <left> >= <right>";
    let mut body = rest.trim();
    let mut why = None;
    if let Some(b) = body.strip_suffix('"') {
        if let Some((head, note)) = b.rsplit_once('"') {
            why = Some(note.to_string());
            body = head.trim_end();
        }
    }
    let text = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let ex = |s: &str| super::ex(s.trim());
    let (head, tail) = super::split1(&text);
    let keyword = matches!(head, "wall" | "gap" | "apart")
        && tail.chars().next().is_some_and(super::name::starts);
    let kind = match head {
        "wall" if keyword => {
            let (name, r) = super::split1(tail);
            let min = r.strip_prefix(">=").ok_or(USE)?;
            RuleKind::Wall { body: name.into(), min: ex(min)? }
        }
        "gap" if keyword => {
            let (a, r) = super::split1(tail);
            let (b, r) = super::split1(r);
            let (min, max) = match (r.strip_prefix(">="), r.strip_prefix("<=")) {
                (Some(r), _) => match r.split_once("<=") {
                    Some((lo, hi)) => (Some(ex(lo)?), Some(ex(hi)?)),
                    None => (Some(ex(r)?), None),
                },
                (None, Some(r)) => (None, Some(ex(r)?)),
                _ => return Err(USE.into()),
            };
            RuleKind::Gap { a: a.into(), b: b.into(), min, max }
        }
        "apart" if keyword => match tail.split(' ').collect::<Vec<_>>().as_slice() {
            ["all"] => RuleKind::Apart(None),
            [a, b] => RuleKind::Apart(Some((a.to_string(), b.to_string()))),
            _ => return Err(USE.into()),
        },
        _ => match ex(&text)? {
            e @ Expr::Bin(Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Eq | Op::Ne | Op::And | Op::Or, ..) => RuleKind::Holds(e),
            _ => return Err(USE.into()),
        },
    };
    Ok(Rule { text, why, kind })
}

impl Rule {
    fn exprs(&self) -> Vec<&Expr> {
        match &self.kind {
            RuleKind::Wall { min, .. } => vec![min],
            RuleKind::Gap { min, max, .. } => min.iter().chain(max).collect(),
            RuleKind::Apart(_) => vec![],
            RuleKind::Holds(e) => vec![e],
        }
    }

    /// Every body and name the rule speaks of exists.
    pub(super) fn check_names(&self, f: &Family) -> Result<(), String> {
        let known = |n: &str| f.solids.iter().any(|s| s.name == n) || f.ext.groups.iter().any(|g| g.name == n && g.op.is_some()) || f.ext.nests.iter().any(|x| x.name == n);
        let bodies: Vec<&str> = match &self.kind {
            RuleKind::Wall { body, .. } if body != "all" => vec![body],
            RuleKind::Gap { a, b, .. } => vec![a, b],
            RuleKind::Apart(Some((a, b))) => vec![a, b],
            _ => vec![],
        };
        if let Some(n) = bodies.iter().find(|n| !known(n)) {
            return Err(format!("rule of unknown body '{n}'"));
        }
        for e in self.exprs() {
            if e.loose_lookup() {
                return Err("a rule reads a table through a parameter: give the lookup() to a parameter".into());
            }
            let mut vars = vec![];
            e.vars(&mut vars);
            if let Some(v) = vars.iter().find(|v| f.param(v.trim_start_matches('"')).is_none() && !f.refs.iter().any(|r| &r.name == *v)) {
                return Err(format!("rule uses unknown name '{v}'"));
            }
        }
        Ok(())
    }
}

/// `text` with each rule of `rules` it does not say yet added as a statement, ahead of nested
/// blocks; a rule that does not read is left out.
pub fn with_rules(text: &str, rules: &[String]) -> String {
    let Ok(f) = Family::parse(text) else { return text.to_string() };
    let mut have: Vec<String> = f.rules.iter().map(|r| r.text.clone()).collect();
    let mut add = String::new();
    for line in rules {
        let line = line.trim();
        let line = line.strip_prefix("rule ").unwrap_or(line).trim();
        if line.contains(['\n', '#']) {
            continue;
        }
        let Ok(r) = parse(line) else { continue };
        if r.check_names(&f).is_ok() && !have.contains(&r.text) {
            have.push(r.text);
            add.push_str(&format!("rule {line}\n"));
        }
    }
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        if l.split_whitespace().next() == Some("begin") {
            break;
        }
        at += l.len();
    }
    let (head, tail) = text.split_at(at);
    let gap = if add.is_empty() || head.is_empty() || head.ends_with('\n') { "" } else { "\n" };
    format!("{head}{gap}{add}{tail}")
}

type Tri = [V3; 3];

struct Node {
    lo: V3,
    hi: V3,
    a: usize,
    b: usize,
    leaf: bool,
}

/// Triangles in a box tree.
struct Tree {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
}

fn lower(a: V3, b: V3) -> V3 {
    v3(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn upper(a: V3, b: V3) -> V3 {
    v3(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

fn comp(p: V3, k: usize) -> f64 {
    [p.x, p.y, p.z][k]
}

fn normal(t: &Tri) -> Option<V3> {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let long = [(t[1] - t[0]).len(), (t[2] - t[1]).len(), (t[0] - t[2]).len()].into_iter().fold(0.0, f64::max);
    // a sliver has no direction to trust: told by its height, so long facets of slender bodies stay
    (n.len() > 1e-7 * long && n.len() > 1e-18).then(|| n.normalized())
}

impl Tree {
    fn new(tris: Vec<Tri>) -> Tree {
        let mut t = Tree { tris, nodes: vec![] };
        if !t.tris.is_empty() {
            let n = t.tris.len();
            t.node(0, n);
        }
        t
    }

    fn node(&mut self, from: usize, to: usize) -> usize {
        let (mut lo, mut hi) = (v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN));
        for p in self.tris[from..to].iter().flatten() {
            lo = lower(lo, *p);
            hi = upper(hi, *p);
        }
        let me = self.nodes.len();
        self.nodes.push(Node { lo, hi, a: from, b: to, leaf: true });
        if to - from > 6 {
            let d = hi - lo;
            let k = if d.x >= d.y && d.x >= d.z { 0 } else if d.y >= d.z { 1 } else { 2 };
            let mid = (to - from) / 2;
            self.tris[from..to].select_nth_unstable_by(mid, |a, b| {
                let c = |t: &Tri| comp(t[0], k) + comp(t[1], k) + comp(t[2], k);
                c(a).total_cmp(&c(b))
            });
            let a = self.node(from, from + mid);
            let b = self.node(from + mid, to);
            let n = &mut self.nodes[me];
            (n.a, n.b, n.leaf) = (a, b, false);
        }
        me
    }

    /// Nearest hit of the ray past `eps`: distance and the triangle's normal.
    /// Nearest hit along `d`: distance, normal and the triangle.
    fn ray(&self, o: V3, d: V3) -> Option<(f64, V3, Tri)> {
        let mut best: Option<(f64, V3, Tri)> = None;
        let mut todo = if self.nodes.is_empty() { vec![] } else { vec![0] };
        while let Some(k) = todo.pop() {
            let n = &self.nodes[k];
            let (mut t0, mut t1) = (0.0_f64, best.map_or(f64::MAX, |b| b.0));
            for i in 0..3 {
                let inv = 1.0 / comp(d, i);
                let (a, b) = ((comp(n.lo, i) - 1e-9 - comp(o, i)) * inv, (comp(n.hi, i) + 1e-9 - comp(o, i)) * inv);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
            if t0 > t1 {
                continue;
            }
            if !n.leaf {
                todo.extend([n.a, n.b]);
                continue;
            }
            for t in &self.tris[n.a..n.b] {
                if let (Some(x), Some(nt)) = (hit(o, d, t), normal(t)) {
                    if x > 1e-7 && best.is_none_or(|b| x < b.0) {
                        best = Some((x, nt, *t));
                    }
                }
            }
        }
        best
    }

    /// Smallest distance to `other` and a point of it on this side.
    fn distance(&self, other: &Tree) -> (f64, V3) {
        let mut best = (f64::MAX, v3(0.0, 0.0, 0.0));
        if self.nodes.is_empty() || other.nodes.is_empty() {
            return best;
        }
        let gap = |a: &Node, b: &Node| {
            let d = |k: usize| (comp(a.lo, k) - comp(b.hi, k)).max(comp(b.lo, k) - comp(a.hi, k)).max(0.0);
            v3(d(0), d(1), d(2)).len()
        };
        let mut todo = vec![(0, 0)];
        while let Some((i, j)) = todo.pop() {
            let (a, b) = (&self.nodes[i], &other.nodes[j]);
            if gap(a, b) >= best.0 {
                continue;
            }
            if a.leaf && b.leaf {
                for s in &self.tris[a.a..a.b] {
                    for t in &other.tris[b.a..b.b] {
                        let d = tri_distance(s, t);
                        if d.0 < best.0 {
                            best = d;
                        }
                    }
                }
                continue;
            }
            let split_a = !a.leaf && (b.leaf || (a.hi - a.lo).len() >= (b.hi - b.lo).len());
            let mut next = if split_a { [(a.a, j), (a.b, j)] } else { [(i, b.a), (i, b.b)] };
            // the nearer pair is popped first
            if gap(&self.nodes[next[0].0], &other.nodes[next[0].1]) < gap(&self.nodes[next[1].0], &other.nodes[next[1].1]) {
                next.swap(0, 1);
            }
            todo.extend(next);
        }
        best
    }
}

/// Where the ray `o + x d` crosses the triangle.
fn hit(o: V3, d: V3, t: &Tri) -> Option<f64> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-18 {
        return None;
    }
    let s = o - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9).then(|| e2.dot(q) / det)
}

fn point_triangle(p: V3, t: &Tri) -> f64 {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    if n.len() > 1e-14 {
        let n = n.normalized();
        let foot = p - n * (p - t[0]).dot(n);
        let inside = (0..3).all(|i| (t[(i + 1) % 3] - t[i]).cross(foot - t[i]).dot(n) >= 0.0);
        if inside {
            return (p - foot).len();
        }
    }
    (0..3).map(|i| point_segment(p, t[i], t[(i + 1) % 3])).fold(f64::MAX, f64::min)
}

fn point_segment(p: V3, a: V3, b: V3) -> f64 {
    let d = b - a;
    let l = d.dot(d);
    let x = if l > 0.0 { ((p - a).dot(d) / l).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + d * x)).len()
}

/// Distance of two segments and the point of the first.
fn segments(p: V3, q: V3, a: V3, b: V3) -> (f64, V3) {
    let (d1, d2, r) = (q - p, b - a, p - a);
    let (l1, l2, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let c = d1.dot(r);
    let m = d1.dot(d2);
    let den = l1 * l2 - m * m;
    let mut s = if den > 1e-18 { ((m * f - c * l2) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = if l2 > 0.0 { (m * s + f) / l2 } else { 0.0 };
    if !(0.0..=1.0).contains(&t) {
        t = t.clamp(0.0, 1.0);
        s = if l1 > 0.0 { ((m * t - c) / l1).clamp(0.0, 1.0) } else { 0.0 };
    }
    let x = p + d1 * s;
    ((x - (a + d2 * t)).len(), x)
}

fn tri_distance(s: &Tri, t: &Tri) -> (f64, V3) {
    for (a, b) in [(s, t), (t, s)] {
        for i in 0..3 {
            let (p, d) = (a[i], a[(i + 1) % 3] - a[i]);
            if let Some(x) = hit(p, d, b).filter(|x| (0.0..=1.0).contains(x)) {
                return (0.0, p + d * x);
            }
        }
    }
    let mut best = (f64::MAX, s[0]);
    let mut take = |d: f64, at: V3| {
        if d < best.0 {
            best = (d, at);
        }
    };
    for i in 0..3 {
        take(point_triangle(s[i], t), s[i]);
        take(point_triangle(t[i], s), t[i]);
        for j in 0..3 {
            let (d, at) = segments(s[i], s[(i + 1) % 3], t[j], t[(j + 1) % 3]);
            take(d, at);
        }
    }
    best
}

/// Thinnest place of the closed body `t`: thickness and point.
fn thinnest(t: &Tree) -> Option<(f64, V3)> {
    // the winding of a mirrored copy is turned by the build, so the sum tells the side
    let six: f64 = t.tris.iter().map(|t| t[0].dot(t[1].cross(t[2]))).sum();
    let out = if six < 0.0 { -1.0 } else { 1.0 };
    let mut best: Option<(f64, V3)> = None;
    for (k, tri) in t.tris.iter().enumerate() {
        if k % 512 == 0 && crate::cancel::requested() {
            break;
        }
        let Some(n) = normal(tri) else { continue };
        let inward = n * -out;
        let mid = (tri[0] + tri[1] + tri[2]) * (1.0 / 3.0);
        let pulled = |p: V3| p + (mid - p) * 0.02;
        let edges = (0..3).map(|i| pulled((tri[i] + tri[(i + 1) % 3]) * 0.5));
        for p in std::iter::once(mid).chain(tri.iter().map(|p| pulled(*p))).chain(edges) {
            if let Some((_, m, hit)) = t.ray(p, inward) {
                // the wall is as thick as the nearest point of the far face, not as long as a
                // ray that leaves a facet askew
                let d = point_triangle(p, &hit);
                if m.dot(inward) * out > 0.7 && best.is_none_or(|b| d < b.0) {
                    best = Some((d, p));
                }
            }
        }
    }
    best
}

/// Thickness of the thinnest wall of a closed mesh, m, and where.
pub fn wall_of(m: &Mesh) -> Option<(f64, V3)> {
    let tris = m.triangles.iter().map(|t| t.map(|i| m.positions[i as usize])).collect();
    thinnest(&Tree::new(tris))
}

fn welded(tris: &[Tri]) -> Mesh {
    let own = super::meshbody::MeshBody {
        pos: tris.iter().flatten().copied().collect(),
        tris: (0..tris.len() as u32).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect(),
    };
    let w = own.welded();
    let n = w.tris.len();
    Mesh { positions: w.pos, triangles: w.tris, face_of: vec![0; n] }
}

fn overlap(a: &[Tri], b: &[Tri]) -> Result<f64, String> {
    let boxed = |t: &[Tri]| {
        t.iter().flatten().fold((v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)), |(lo, hi), p| (lower(lo, *p), upper(hi, *p)))
    };
    let (x, y) = (boxed(a), boxed(b));
    if (0..3).any(|k| comp(x.0, k) >= comp(y.1, k) - 1e-7 || comp(y.0, k) >= comp(x.1, k) - 1e-7) {
        return Ok(0.0);
    }
    let r = crate::csg2::mesh_boolean(&welded(a), &welded(b), BoolOp::Intersect, crate::Tol::default()).map_err(|e| e.to_string())?;
    let six: f64 = r.mesh.triangles.iter().map(|t| {
        let [a, b, c] = t.map(|i| r.mesh.positions[i as usize]);
        a.dot(b.cross(c))
    }).sum();
    Ok((six / 6.0).abs())
}

fn mm(v: f64) -> String {
    format!("{}mm", (v * 1e6).round() / 1000.0)
}

fn said(q: expr::Q) -> String {
    if q.d == LENGTH {
        mm(q.v)
    } else {
        expr::literal(q)
    }
}

fn point(p: V3) -> String {
    format!("at ({:.1}, {:.1}, {:.1}) mm", p.x * 1000.0, p.y * 1000.0, p.z * 1000.0)
}

/// The bodies of one build, by name.
struct Shown {
    bodies: Vec<(String, Vec<Tri>)>,
    /// The same triangles, copy by copy.
    copies: Vec<(String, Vec<Vec<Tri>>)>,
    uncut: Vec<String>,
}

impl Shown {
    fn new(f: &Family, r: &Resolved) -> Result<Shown, String> {
        let b = f.build_shown(r, Lod::Fine).map_err(|e| e.to_string())?;
        let mut bodies: Vec<(String, Vec<Tri>)> = vec![];
        let mut copies: Vec<(String, Vec<Vec<Tri>>)> = vec![];
        let (mut piece, mut last) = (0, None);
        for (k, t) in b.mesh.triangles.iter().enumerate() {
            let Some(part) = b.mesh.face_of.get(k).and_then(|&i| b.parts.get(i as usize)).filter(|p| !p.void) else { continue };
            if f.solids.iter().any(|s| s.alt && s.name == part.name) {
                continue;
            }
            let tri = t.map(|i| b.mesh.positions[i as usize]);
            while b.starts.get(piece).is_some_and(|&s| s <= k) {
                piece += 1;
            }
            let fresh = last != Some((piece, part.name.as_str()));
            last = Some((piece, part.name.as_str()));
            match copies.iter_mut().find(|x| x.0 == part.name) {
                Some(x) if !fresh => x.1.last_mut().into_iter().for_each(|c| c.push(tri)),
                Some(x) => x.1.push(vec![tri]),
                None => copies.push((part.name.clone(), vec![vec![tri]])),
            }
            match bodies.iter_mut().find(|x| x.0 == part.name) {
                Some(x) => x.1.push(tri),
                None => bodies.push((part.name.clone(), vec![tri])),
            }
        }
        Ok(Shown { bodies, copies, uncut: b.uncut.clone() })
    }

    fn body(&self, name: &str) -> Result<&[Tri], String> {
        if self.uncut.iter().any(|n| n == name) {
            return Err(format!("the voids of {name} could not be cut, so it cannot be measured"));
        }
        let t = self.bodies.iter().find(|x| x.0 == name).map(|x| &x.1[..]);
        let t = t.ok_or_else(|| format!("{name} has no body in view to measure"))?;
        if t.len() > MAX_TRIS {
            return Err(format!("{name} has too many triangles to measure"));
        }
        Ok(t)
    }

    /// The copies of a body, each a closed set of its own.
    fn each(&self, name: &str) -> Result<&[Vec<Tri>], String> {
        self.body(name)?;
        Ok(self.copies.iter().find(|x| x.0 == name).map_or(&[], |x| &x.1[..]))
    }

    /// Volume two bodies share, copy against copy.
    fn shared(&self, a: &str, b: &str) -> Result<f64, String> {
        let mut all = 0.0;
        for x in self.each(a)? {
            for y in self.each(b)? {
                if crate::cancel::requested() {
                    return Err("the check was stopped".into());
                }
                all += overlap(x, y)?;
            }
        }
        Ok(all)
    }

    /// The first two copies of one body that overlap: their numbers from 1 and the volume.
    fn twice(&self, name: &str) -> Result<Option<(usize, usize, f64)>, String> {
        let c = self.each(name)?;
        for i in 0..c.len() {
            for j in i + 1..c.len() {
                if crate::cancel::requested() {
                    return Err("the check was stopped".into());
                }
                let v = overlap(&c[i], &c[j])?;
                if v > OVERLAP_M3 {
                    return Ok(Some((i + 1, j + 1, v)));
                }
            }
        }
        Ok(None)
    }

    /// Whether `other` has material in the solid around the bore of `hole`: it interferes.
    fn crosses(&self, f: &Family, hole: &str, other: &str) -> Result<bool, String> {
        let void = f.solids.iter().find(|s| s.name == hole);
        for (body, _) in &self.bodies {
            if body != other && void.is_some_and(|v| f.cut_by(v, body)) && self.shared(body, other)? > OVERLAP_M3 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The wall of the holes `name` in the bodies they cut.
    fn bore(&self, f: &Family, r: &Resolved, name: &str) -> Result<Vec<Tri>, String> {
        let holes = f.holes(r).map_err(|e| e.to_string())?;
        let void = f.solids.iter().find(|s| s.name == name);
        let mut out = vec![];
        for h in holes.iter().filter(|h| h.name == name) {
            let (at, dir) = (v3(h.at[0], h.at[1], h.at[2]), v3(h.dir[0], h.dir[1], h.dir[2]));
            let radius = h.d / 2.0;
            let slack = (radius * 2e-3).max(2e-6);
            let on = |p: &V3| {
                let along = (*p - at).dot(dir);
                let across = (*p - at - dir * along).len();
                (across - radius).abs() <= slack && along >= -1e-5 && h.depth.is_none_or(|d| along <= d + 1e-5)
            };
            for (body, tris) in &self.bodies {
                if void.is_some_and(|v| f.cut_by(v, body)) {
                    self.body(body)?;
                    out.extend(tris.iter().filter(|t| t.iter().all(|p| on(p))).copied());
                }
            }
        }
        if out.is_empty() {
            return Err(format!("{name} leaves no bore in any body"));
        }
        Ok(out)
    }
}

/// Settable parameters the expressions follow, through formulas and planes.
fn settable<'a>(f: &Family, exprs: impl IntoIterator<Item = &'a Expr>) -> Vec<String> {
    let mut todo = vec![];
    exprs.into_iter().for_each(|e| e.vars(&mut todo));
    let (mut seen, mut out) = (std::collections::BTreeSet::new(), vec![]);
    while let Some(v) = todo.pop() {
        let v = v.trim_start_matches('"').to_string();
        if !seen.insert(v.clone()) {
            continue;
        }
        if let Some(p) = f.param(&v) {
            match &p.formula {
                Some(e) => e.vars(&mut todo),
                None => out.push(v),
            }
        } else if let Some(r) = f.refs.iter().find(|r| r.name == v) {
            r.at.vars(&mut todo);
        }
    }
    out.sort();
    out
}

/// What the bodies and their cuts follow.
fn of_bodies<'a>(f: &'a Family, names: &[&str]) -> Vec<&'a Expr> {
    let mut v = vec![];
    for s in &f.solids {
        let named = names.contains(&s.name.as_str());
        if named || (s.void && names.iter().any(|n| f.cut_by(s, n))) {
            v.extend(s.exprs());
        }
    }
    v
}

/// Time one check may take; what is left then is said to be unchecked, never passed.
pub const LIMIT: Duration = Duration::from_secs(10);

/// The rules of `f` that do not hold with the values `r`.
pub fn check(f: &Family, r: &Resolved) -> Vec<Broken> {
    check_within(f, r, LIMIT)
}

/// [`check`] with its own time limit.
pub fn check_within(f: &Family, r: &Resolved, limit: Duration) -> Vec<Broken> {
    let end = Instant::now() + limit;
    let token = crate::cancel::current().map_or_else(|| crate::cancel::Token::new().within(end), |t| t.part(end));
    run(f, r, end, limit, &token)
}

fn run(f: &Family, r: &Resolved, end: Instant, limit: Duration, token: &crate::cancel::Token) -> Vec<Broken> {
    let mut out = vec![];
    let mut shown: Option<Result<Shown, String>> = None;
    for (k, rule) in f.rules.iter().enumerate() {
        let before = out.len();
        // a comparison costs nothing: it is told whatever the clock says
        let free = matches!(rule.kind, RuleKind::Holds(_));
        if free || Instant::now() < end {
            crate::cancel::scope(token, || one(f, r, k, &mut shown, &mut out));
        }
        if !free && Instant::now() >= end {
            out.truncate(before);
            out.push(unchecked(k, rule, format!("not checked: past the time limit of {} s", limit.as_secs_f64())));
        }
    }
    nested(f, r, end, limit, token, &mut out);
    out
}

/// The rules of the nested families with the values the parent gives each copy.
fn nested(f: &Family, r: &Resolved, end: Instant, limit: Duration, token: &crate::cancel::Token, out: &mut Vec<Broken>) {
    for (i, n) in f.ext.nests.iter().enumerate().filter(|(_, n)| !r.hidden.contains(&n.name)) {
        // its own numbers, past the rules of this file
        let base = f.rules.len() + 1000 * (i + 1);
        let of = |b: &mut Broken| {
            b.rule += base;
            b.text = format!("{} of nest {}", b.text, n.name);
            let bound = n.set.iter().filter_map(|x| match &x.1 {
                NestVal::Num(e) => Some(e),
                NestVal::Text(_) => None,
            });
            b.change = settable(f, bound);
        };
        // a copy that cannot be made is reported by the build
        let Ok(places) = f.ext.nest_values(n, r) else { continue };
        let mut seen: Vec<&NestPlace> = vec![];
        for p in &places {
            if seen.iter().any(|q| q.ty == p.ty && q.values == p.values && Arc::ptr_eq(&q.family, &p.family)) {
                continue;
            }
            seen.push(p);
            let Ok(cr) = p.family.resolve(&p.values, &[]) else { continue };
            for mut b in run(&p.family, &cr, end, limit, token) {
                of(&mut b);
                if !out.iter().any(|x| x.rule == b.rule) {
                    out.push(b);
                }
            }
        }
    }
}

fn unchecked(k: usize, rule: &Rule, why_not: String) -> Broken {
    Broken {
        rule: k,
        text: rule.text.clone(),
        why: rule.why.clone(),
        unmeasured: true,
        measured: why_not,
        place: String::new(),
        change: vec![],
        when: String::new(),
    }
}

/// One rule, into `out`.
fn one(f: &Family, r: &Resolved, k: usize, shown: &mut Option<Result<Shown, String>>, out: &mut Vec<Broken>) {
    let rule = &f.rules[k];
    let found = |unmeasured: bool, measured: String, place: String, change: Vec<String>| Broken {
        rule: k,
        text: rule.text.clone(),
        why: rule.why.clone(),
        unmeasured,
        measured,
        place,
        change,
        when: String::new(),
    };
    let lost = |msg: String| found(true, msg, String::new(), vec![]);
    let eval = |e: &Expr| e.eval(&|n| r.quantity(n));
    let length = |e: &Expr| match eval(e) {
        Ok(q) if q.d == LENGTH => Ok(q.v),
        Ok(q) => Err(format!("the limit {} is not a length", expr::literal(q))),
        Err(e) => Err(e),
    };
    if let RuleKind::Holds(e) = &rule.kind {
        match eval(e) {
            Err(msg) => out.push(lost(msg)),
            Ok(q) if q.v != 0.0 => {}
            Ok(_) => {
                let sides = match e {
                    Expr::Bin(op, a, b) if !matches!(op, Op::And | Op::Or) => eval(a).ok().zip(eval(b).ok()),
                    _ => None,
                };
                let m = sides.map_or("is not true".into(), |(a, b)| format!("left side {}, right side {}", said(a), said(b)));
                out.push(found(false, m, String::new(), settable(f, [e])));
            }
        }
        return;
    }
    let shown = match shown.get_or_insert_with(|| Shown::new(f, r)) {
        Ok(s) => s,
        Err(e) => {
            out.push(lost(e.clone()));
            return;
        }
    };
    match &rule.kind {
        RuleKind::Wall { body, min } => {
            let min_v = match length(min) {
                Ok(v) => v,
                Err(e) => {
                    out.push(lost(e));
                    return;
                }
            };
            let names: Vec<&str> = match body.as_str() {
                "all" => shown.bodies.iter().map(|x| x.0.as_str()).collect(),
                b => vec![b],
            };
            for n in names {
                let worst = shown.each(n).and_then(|copies| {
                    let mut worst: Option<(f64, V3)> = None;
                    for c in copies {
                        let w = thinnest(&Tree::new(c.clone())).ok_or_else(|| format!("no facet of {n} could be measured"))?;
                        if worst.is_none_or(|b| w.0 < b.0) {
                            worst = Some(w);
                        }
                    }
                    Ok(worst)
                });
                match worst {
                    Err(e) => out.push(lost(e)),
                    Ok(Some((d, p))) if d < min_v - (0.002 * min_v).max(2e-6) => {
                        let mut e = of_bodies(f, &[n]);
                        e.push(min);
                        out.push(found(false, format!("thinnest wall found {}", mm(d)), format!("{} {}", n, point(p)), settable(f, e)));
                    }
                    Ok(_) => {}
                }
            }
        }
        RuleKind::Gap { a, b, min, max } => {
            let limits = min.as_ref().map(&length).transpose().and_then(|lo| Ok((lo, max.as_ref().map(&length).transpose()?)));
            let side = |n: &str| -> Result<(Vec<Tri>, bool), String> {
                match f.holes.iter().any(|h| h.name == n) {
                    true => shown.bore(f, r, n).map(|t| (t, true)),
                    false => shown.body(n).map(|t| (t.to_vec(), false)),
                }
            };
            let (lo, hi, x, y) = match (limits, side(a), side(b)) {
                (Ok((lo, hi)), Ok(x), Ok(y)) => (lo, hi, x, y),
                (Err(e), ..) | (_, Err(e), _) | (_, _, Err(e)) => {
                    out.push(lost(e));
                    return;
                }
            };
            // interference is a negative gap, against a bore too
            let inside = match (x.1, y.1) {
                (false, false) => shown.shared(a, b).map(|v| v > OVERLAP_M3),
                (true, false) => shown.crosses(f, a, b),
                (false, true) => shown.crosses(f, b, a),
                (true, true) => Ok(false),
            };
            let inside = match inside {
                Ok(v) => v,
                Err(e) => {
                    out.push(lost(e));
                    return;
                }
            };
            let (mut d, p) = Tree::new(x.0).distance(&Tree::new(y.0));
            if inside {
                d = 0.0;
            }
            let tol = |v: f64| (0.002 * v).max(2e-6);
            if lo.is_some_and(|v| inside || d < v - tol(v)) || hi.is_some_and(|v| d > v + tol(v)) {
                let mut e = of_bodies(f, &[a.as_str(), b.as_str()]);
                e.extend(rule.exprs());
                let what = if inside { "they overlap".to_string() } else { format!("gap {}", mm(d)) };
                out.push(found(false, what, format!("{a} to {b} {}", point(p)), settable(f, e)));
            }
        }
        RuleKind::Apart(pair) => {
            let pairs: Vec<(&str, &str)> = match pair {
                Some((a, b)) => vec![(a.as_str(), b.as_str())],
                None => {
                    let n = &shown.bodies;
                    let all = (0..n.len()).flat_map(|i| (i + 1..n.len()).map(move |j| (n[i].0.as_str(), n[j].0.as_str())));
                    // a body said to lie in another does so on purpose
                    let within = |a: &str, b: &str| f.solids.iter().any(|s| s.name == a && s.inside.as_deref() == Some(b));
                    all.filter(|(a, b)| !within(a, b) && !within(b, a)).collect()
                }
            };
            for (a, b) in pairs {
                match shown.shared(a, b) {
                    Err(e) => out.push(lost(e)),
                    Ok(v) if v > OVERLAP_M3 => out.push(found(
                        false,
                        format!("they overlap by {:.1} mm3", v * 1e9),
                        format!("{a} and {b}"),
                        settable(f, of_bodies(f, &[a, b])),
                    )),
                    Ok(_) => {}
                }
            }
            // and the copies of one body with each other
            if pair.is_none() {
                for (n, _) in &shown.bodies {
                    match shown.twice(n) {
                        Err(e) => out.push(lost(e)),
                        Ok(Some((i, j, v))) => out.push(found(
                            false,
                            format!("copies overlap by {:.1} mm3", v * 1e9),
                            format!("{n} copy {i} and copy {j}"),
                            settable(f, of_bodies(f, &[n])),
                        )),
                        Ok(None) => {}
                    }
                }
            }
        }
        RuleKind::Holds(_) => {}
    }
}

/// Whether there is anything to check, here or in a nested family.
pub fn has_rules(f: &Family) -> bool {
    !f.rules.is_empty() || !f.ext.nests.is_empty()
}

/// `check` for every type and for every limit of a parameter; a rule is told once, where it
/// first fails.
pub fn check_all(f: &Family) -> Vec<Broken> {
    if !has_rules(f) {
        return vec![];
    }
    let mut cases: Vec<(String, Vec<(String, Value)>)> = f.types.iter().map(|t| (format!("type '{}'", t.name), t.values.clone())).collect();
    if cases.is_empty() {
        cases.push((String::new(), vec![]));
    }
    let first = cases[0].1.clone();
    for l in &f.limits {
        if f.param(&l.param).is_none_or(|p| p.formula.is_some()) {
            continue;
        }
        for v in [l.min, l.max].into_iter().flatten() {
            let mut vals = first.clone();
            vals.retain(|x| x.0 != l.param);
            vals.push((l.param.clone(), Value::Num(v)));
            cases.push((f.assignments_text(&vals[vals.len() - 1..]), vals));
        }
    }
    let mut out: Vec<Broken> = vec![];
    let end = Instant::now() + LIMIT * 6;
    for (when, vals) in cases {
        if crate::cancel::requested() || Instant::now() >= end {
            // what was not reached at every case is not kept either
            for (k, rule) in f.rules.iter().enumerate() {
                if !out.iter().any(|x| x.rule == k) {
                    out.push(Broken { when: when.clone(), ..unchecked(k, rule, "not checked: the time for all types and limits ran out".into()) });
                }
            }
            break;
        }
        // values that do not resolve are reported by the type and flex checks
        let Ok(r) = f.resolve(&vals, &[]) else { continue };
        for mut b in check(f, &r) {
            if !out.iter().any(|x| x.rule == b.rule) {
                b.when = when.clone();
                out.push(b);
            }
        }
    }
    out
}
