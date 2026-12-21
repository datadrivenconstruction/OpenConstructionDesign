// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lines of points, arcs and curves: the outline of a `poly`, the `path` of a sweep, the points
//! of a `poly` or `loop` symbol. Between plain coordinates may stand:
//!
//! ```text
//! arc(angle, c1, c2)          from the last point round the centre, as `turn`; in a path also
//!                             arc(angle, c1, c2[, x|y|z][, rise]), so a helix is one arc
//! via(mx, my, x, y)           an arc through one point to another
//! smooth(x, y, ...)           a curve through the last point and these
//! corner(x, y, r)             a corner rounded with its own radius
//! each(i, N, ...)             the items repeated with i = 0 .. N - 1
//! ```

use crate::pm::Pm;
use super::build::{gerr, num, Tf};
use super::expr::{self, Expr, ANGLE, LENGTH, NUMBER};
use super::{axis, ex, look, split_top, Axis, FamilyError, Resolved};
use crate::math::{v2, v3, V2, V3};
use std::f64::consts::{PI, TAU};

/// Most points one outline or path may have.
pub const MAX_POINTS: usize = 2000;

const WORDS: [&str; 5] = ["arc", "via", "smooth", "corner", "each"];

#[derive(Clone, Debug, PartialEq)]
pub enum Item<const N: usize> {
    At([Expr; N]),
    /// Angle and centre, axis (z for an outline), rise along it.
    Arc([Expr; 3], Axis, Option<Expr>),
    Via([Expr; N], [Expr; N]),
    Smooth(Vec<[Expr; N]>),
    Corner([Expr; N], Expr),
    Each(String, Expr, Vec<Item<N>>),
}

fn usage<const N: usize>(w: &str) -> String {
    let p = if N == 2 { "x, y" } else { "x, y, z" };
    match w {
        "arc" if N == 2 => "arc(angle, cx, cy): from the last point round the centre".into(),
        "arc" => "arc(angle, c1, c2[, x|y|z][, rise]): from the last point round the axis through the centre, rising along it".into(),
        "via" => format!("via({}, {p}): an arc through the first point to the second", p.replace('x', "mx").replace('y', "my").replace('z', "mz")),
        "smooth" => format!("smooth({p}, {p}, ...): a curve through these points"),
        "corner" => format!("corner({p}, r): the corner rounded with radius r"),
        _ => format!("each(i, N, {p}, ...): the points repeated for i = 0 to N - 1"),
    }
}

/// Reads the arguments of `poly`, `loop` or `path`.
pub(super) fn parse<const N: usize>(what: &str, args: &[String]) -> Result<Vec<Item<N>>, String> {
    let (mut out, mut open): (Vec<Item<N>>, Vec<Expr>) = (vec![], vec![]);
    let groups = || format!("{what}() needs groups of {N} values between its arcs and curves");
    for a in args {
        let call = a.split_once('(').filter(|(w, rest)| WORDS.contains(&w.trim()) && rest.ends_with(')'));
        let Some((w, rest)) = call else {
            open.push(ex(a)?);
            if open.len() == N {
                out.push(Item::At(std::mem::take(&mut open).try_into().map_err(|_| groups())?));
            }
            continue;
        };
        if !open.is_empty() {
            return Err(groups());
        }
        let (w, v) = (w.trim(), split_top(&rest[..rest.len() - 1]));
        let bad = || usage::<N>(w);
        let points = |v: &[String]| -> Result<Vec<[Expr; N]>, String> {
            if v.is_empty() || v.len() % N != 0 {
                return Err(bad());
            }
            let e: Vec<Expr> = v.iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
            e.chunks(N).map(|c| c.to_vec().try_into().map_err(|_| bad())).collect()
        };
        out.push(match w {
            "arc" => {
                if v.len() < 3 || v.len() > if N == 2 { 3 } else { 5 } {
                    return Err(bad());
                }
                let (mut ax, mut rise) = (Axis::Z, None);
                for s in &v[3..] {
                    match axis(s) {
                        Ok(x) => ax = x,
                        Err(_) if rise.is_none() => rise = Some(ex(s)?),
                        Err(_) => return Err(bad()),
                    }
                }
                Item::Arc([ex(&v[0])?, ex(&v[1])?, ex(&v[2])?], ax, rise)
            }
            "via" => match points(&v)?.as_slice() {
                [m, e] => Item::Via(m.clone(), e.clone()),
                _ => return Err(bad()),
            },
            "smooth" => Item::Smooth(points(&v)?),
            "corner" => {
                let Some((r, p)) = v.split_last() else { return Err(bad()) };
                match points(p)?.as_slice() {
                    [p] => Item::Corner(p.clone(), ex(r)?),
                    _ => return Err(bad()),
                }
            }
            _ => {
                if v.len() < 3 || !v[0].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || !v[0].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return Err(bad());
                }
                Item::Each(v[0].clone(), ex(&v[1])?, parse::<N>(what, &v[2..])?)
            }
        });
    }
    if !open.is_empty() {
        return Err(groups());
    }
    if let Some(Item::Arc(..) | Item::Via(..)) = out.first() {
        return Err(format!("{what}() starts with a point: an arc goes on from the last one"));
    }
    Ok(out)
}

/// The points when there is nothing else.
pub(super) fn plain<const N: usize>(items: &[Item<N>]) -> Option<Vec<[Expr; N]>> {
    items.iter().map(|i| if let Item::At(p) = i { Some(p.clone()) } else { None }).collect()
}

/// Every formula, and the copy numbers that only they know.
pub(super) fn exprs<'a, const N: usize>(items: &'a [Item<N>], out: &mut Vec<&'a Expr>) {
    for i in items {
        match i {
            Item::At(p) => out.extend(p),
            Item::Arc(a, _, rise) => out.extend(a.iter().chain(rise)),
            Item::Via(a, b) => out.extend(a.iter().chain(b)),
            Item::Smooth(p) => out.extend(p.iter().flatten()),
            Item::Corner(p, r) => out.extend(p.iter().chain([r])),
            Item::Each(_, n, v) => {
                out.push(n);
                exprs(v, out);
            }
        }
    }
}

pub(super) fn counters<const N: usize>(items: &[Item<N>], out: &mut Vec<String>) {
    for i in items {
        if let Item::Each(n, _, v) = i {
            out.push(n.clone());
            counters(v, out);
        }
    }
}

struct Node {
    p: V3,
    /// Radius of the rounded corner, 0 for a sharp one.
    rad: f64,
    smooth: bool,
}

/// A line worked out: its points and, for an outline, what the arcs hold beyond their chords.
#[derive(Default)]
pub(super) struct Track {
    pub pts: Vec<V3>,
    pub beyond: f64,
    pub moment: V2,
}

impl Track {
    /// Area between an arc of `n` chords and the chords, signed with the turn.
    fn bulge(&mut self, c: V3, a: V3, b: V3) {
        let (u, v) = (v2(a.x - c.x, a.y - c.y), v2(b.x - c.x, b.y - c.y));
        let (r, d) = (u.len(), u.cross(v).atan2_p(u.dot(v)));
        let e = r * r / 2.0 * (d - d.sin_p());
        let t = d.abs();
        let far = if t < 1e-2 { r } else { 4.0 * r * (t / 2.0).sin_p().powi(3) / (3.0 * (t - t.sin_p())) };
        let w = u + v;
        let mid = w * (1.0 / w.len().max(1e-12));
        self.beyond += e;
        self.moment = self.moment + (v2(c.x, c.y) + mid * far) * e;
    }
}

struct Walk<'a> {
    n: usize,
    what: &'a str,
    nodes: Vec<Node>,
    track: Track,
}

impl Walk<'_> {
    fn err(&self, m: impl Into<String>) -> FamilyError {
        gerr(self.what, m)
    }

    fn point<const N: usize>(&self, p: &[Expr; N], r: &Resolved) -> Result<V3, FamilyError> {
        let l = |k: usize| p.get(k).map_or(Ok(0.0), |e| num(e, r, LENGTH, self.what));
        Ok(v3(l(0)?, l(1)?, l(2)?))
    }

    fn put(&mut self, p: V3, rad: f64, smooth: bool) -> Result<(), FamilyError> {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(self.err("a point of the line is not finite"));
        }
        self.nodes.push(Node { p, rad, smooth });
        if self.nodes.len() > MAX_POINTS {
            return Err(self.err(format!("the line has more than {MAX_POINTS} points; make fewer repeats")));
        }
        Ok(())
    }

    fn steps(&self, rad: f64, angle: f64) -> usize {
        let seg = look::scale_segments(self.n, rad) as f64;
        ((seg * angle.abs() / TAU).ceil() as usize).max((angle.abs() / (PI / 4.0)).ceil() as usize).max(1)
    }

    fn items<const N: usize>(&mut self, items: &[Item<N>], r: &Resolved) -> Result<(), FamilyError> {
        for it in items {
            let last = self.nodes.last().map(|n| n.p);
            match it {
                Item::At(p) => self.put(self.point(p, r)?, 0.0, false)?,
                Item::Corner(p, rad) => {
                    let rad = num(rad, r, LENGTH, self.what)?;
                    if rad.is_nan() || rad < 0.0 {
                        return Err(self.err(format!("corner radius must be 0 or more, got {rad}")));
                    }
                    self.put(self.point(p, r)?, rad, false)?
                }
                Item::Smooth(v) => {
                    for p in v {
                        self.put(self.point(p, r)?, 0.0, true)?;
                    }
                }
                Item::Arc([a, c1, c2], ax, rise) => {
                    let Some(p) = last else { return Err(self.err("an arc needs a point before it")) };
                    let a = num(a, r, ANGLE, self.what)?;
                    let (c1, c2) = (num(c1, r, LENGTH, self.what)?, num(c2, r, LENGTH, self.what)?);
                    let rise = rise.as_ref().map_or(Ok(0.0), |e| num(e, r, LENGTH, self.what))?;
                    let (c, dir) = match ax {
                        Axis::Z => (v3(c1, c2, p.z), v3(0.0, 0.0, 1.0)),
                        Axis::X => (v3(p.x, c1, c2), v3(1.0, 0.0, 0.0)),
                        Axis::Y => (v3(c1, p.y, c2), v3(0.0, 1.0, 0.0)),
                    };
                    let rad = (p - c).len();
                    if rad < 1e-9 {
                        return Err(self.err("an arc starts on its own centre: arc(angle, c1, c2) turns the last point round (c1, c2)"));
                    }
                    if N == 2 && a.abs() > TAU + 1e-9 {
                        return Err(self.err("an arc of an outline turns at most 360deg"));
                    }
                    if a.abs() < 1e-9 && rise.abs() < 1e-9 {
                        continue;
                    }
                    let n = self.steps(rad, a);
                    if self.nodes.len() + n > MAX_POINTS {
                        return Err(self.err(format!("the line has more than {MAX_POINTS} points; make fewer turns")));
                    }
                    let mut from = p;
                    for k in 1..=n {
                        let f = k as f64 / n as f64;
                        let q = Tf::turned(*ax, a * f, c).p3(p) + dir * (rise * f);
                        self.track.bulge(c, from, q);
                        self.put(q, 0.0, false)?;
                        from = q;
                    }
                }
                Item::Via(m, e) => {
                    let Some(p) = last else { return Err(self.err("via needs a point before it")) };
                    let (m, e) = (self.point(m, r)?, self.point(e, r)?);
                    let (u, v) = (m - p, e - p);
                    let w = u.cross(v);
                    // in one line: straight
                    if w.len() < 1e-9 * u.len() * v.len().max(1e-9) || w.len() < 1e-14 {
                        self.put(e, 0.0, false)?;
                        continue;
                    }
                    let c = p + (w.cross(u) * v.dot(v) + v.cross(w) * u.dot(u)) * (0.5 / w.dot(w));
                    let k = w.normalized();
                    let (x, rad) = ((p - c).normalized(), (p - c).len());
                    let y = k.cross(x);
                    let at = |q: V3| (q - c).dot(y).atan2_p((q - c).dot(x)).rem_euclid(TAU);
                    let a = at(e);
                    let n = self.steps(rad, a);
                    let mut from = p;
                    for j in 1..=n {
                        let t = a * j as f64 / n as f64;
                        let q = if j == n { e } else { c + x * (rad * t.cos_p()) + y * (rad * t.sin_p()) };
                        self.track.bulge(c, from, q);
                        self.put(q, 0.0, false)?;
                        from = q;
                    }
                }
                Item::Each(i, n, v) => {
                    let q = num(n, r, NUMBER, self.what)?;
                    if !q.is_finite() || q < -1e-6 || (q - q.round()).abs() > 1e-6 || q > MAX_POINTS as f64 {
                        return Err(self.err(format!("each({i}, N): N must be a whole number from 0 to {MAX_POINTS}, got {q}")));
                    }
                    let mut env = r.clone();
                    for k in 0..q.round() as usize {
                        env.nums.insert(i.clone(), expr::q(k as f64, NUMBER));
                        self.items(v, &env)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Curves through the smooth points, then the rounded corners.
    fn finish(mut self, closed: bool) -> Result<Track, FamilyError> {
        let nodes = std::mem::take(&mut self.nodes);
        let per = (self.n / 4).clamp(3, 16);
        let mut line: Vec<(V3, f64)> = vec![];
        let ring = closed && nodes.len() > 2 && nodes.iter().all(|n| n.smooth);
        let mut k = 0;
        while k < nodes.len() {
            if !nodes[k].smooth {
                line.push((nodes[k].p, nodes[k].rad));
                k += 1;
                continue;
            }
            let end = (k..nodes.len()).find(|&j| !nodes[j].smooth).unwrap_or(nodes.len());
            let mut run: Vec<V3> = line.last().map(|l| l.0).into_iter().collect();
            run.extend(nodes[k..end].iter().map(|n| n.p));
            run.dedup_by(|a, b| (*a - *b).len() < 1e-9);
            let curve = spline(&run, ring, per);
            line.extend(curve.into_iter().skip(usize::from(!line.is_empty())).map(|p| (p, 0.0)));
            k = end;
        }
        line.dedup_by(|a, b| {
            let same = (a.0 - b.0).len() < 1e-9;
            if same {
                b.1 = b.1.max(a.1);
            }
            same
        });
        if closed && line.len() > 2 && (line[0].0 - line[line.len() - 1].0).len() < 1e-9 {
            line.pop();
        }
        let m = line.len();
        // length each rounded corner takes from both its legs
        let mut takes = vec![0.0; m];
        for k in 0..m {
            let (p, rad) = line[k];
            if rad <= 0.0 || (!closed && (k == 0 || k + 1 == m)) || m < 3 {
                continue;
            }
            let (a, b) = (line[(k + m - 1) % m].0, line[(k + 1) % m].0);
            let (u, v) = ((a - p).normalized(), (b - p).normalized());
            let half = u.dot(v).clamp(-1.0, 1.0).acos_p() / 2.0;
            if half < PI / 2.0 - 1e-6 {
                takes[k] = rad / half.tan_p().max(1e-9);
            }
        }
        for k in 0..m {
            let j = (k + 1) % m;
            let leg = (line[j].0 - line[k].0).len();
            if (closed || j > 0) && takes[k] + takes[j] > leg * (1.0 + 1e-9) {
                let i = if takes[k] >= takes[j] { k } else { j };
                let (p, fit) = (line[i].0, line[i].1 * leg / (takes[k] + takes[j]));
                return Err(self.err(format!(
                    "corner at ({:.1}, {:.1}) mm: radius {:.1} mm does not fit its sides, {:.1} mm would",
                    p.x * 1e3, p.y * 1e3, line[i].1 * 1e3, fit * 1e3
                )));
            }
        }
        for k in 0..m {
            let (p, rad) = line[k];
            if takes[k] <= 0.0 {
                self.track.pts.push(p);
                continue;
            }
            let (u, v) = ((line[(k + m - 1) % m].0 - p).normalized(), (line[(k + 1) % m].0 - p).normalized());
            let (a, b) = (p + u * takes[k], p + v * takes[k]);
            let half = u.dot(v).clamp(-1.0, 1.0).acos_p() / 2.0;
            let c = p + (u + v).normalized() * (rad / half.sin_p());
            let (x, sweep) = ((a - c).normalized(), PI - 2.0 * half);
            let y = (b - c - x * (b - c).dot(x)).normalized();
            let n = self.steps(rad, sweep);
            let mut from = a;
            self.track.pts.push(a);
            for j in 1..=n {
                let t = sweep * j as f64 / n as f64;
                let q = if j == n { b } else { c + x * (rad * t.cos_p()) + y * (rad * t.sin_p()) };
                self.track.bulge(c, from, q);
                self.track.pts.push(q);
                from = q;
            }
        }
        self.track.pts.dedup_by(|a, b| (*a - *b).len() < 1e-9);
        if self.track.pts.len() > 4 * MAX_POINTS {
            return Err(self.err(format!("the line has more than {} points", 4 * MAX_POINTS)));
        }
        Ok(self.track)
    }
}

/// Centripetal Catmull-Rom curve through the points, `per` pieces between two of them; `ring`
/// closes it without repeating the first point.
fn spline(p: &[V3], ring: bool, per: usize) -> Vec<V3> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let at = |k: isize| -> V3 {
        if ring {
            return p[k.rem_euclid(n as isize) as usize];
        }
        match k {
            // the ends run out in the direction of a parabola through the next points
            -1 => p[0] * 3.0 - p[1] * 3.0 + p[2],
            k if k == n as isize => p[n - 1] * 3.0 - p[n - 2] * 3.0 + p[n - 3],
            k => p[k as usize],
        }
    };
    let mut out = vec![];
    for k in 0..if ring { n } else { n - 1 } {
        let k = k as isize;
        let q = [at(k - 1), at(k), at(k + 1), at(k + 2)];
        let mut t = [0.0f64; 4];
        for j in 1..4 {
            t[j] = t[j - 1] + (q[j] - q[j - 1]).len().sqrt().max(1e-6);
        }
        for s in 0..per {
            let x = t[1] + (t[2] - t[1]) * s as f64 / per as f64;
            let mix = |a: V3, b: V3, ta: f64, tb: f64| a * ((tb - x) / (tb - ta)) + b * ((x - ta) / (tb - ta));
            let (a1, a2, a3) = (mix(q[0], q[1], t[0], t[1]), mix(q[1], q[2], t[1], t[2]), mix(q[2], q[3], t[2], t[3]));
            let (b1, b2) = (mix(a1, a2, t[0], t[2]), mix(a2, a3, t[1], t[3]));
            out.push(if s == 0 { q[1] } else { mix(b1, b2, t[1], t[2]) });
        }
    }
    if !ring {
        out.push(p[n - 1]);
    }
    out
}

/// Points of the line at `n` segments per turn; `closed` for an outline.
pub(super) fn track<const N: usize>(items: &[Item<N>], r: &Resolved, n: usize, closed: bool, what: &str) -> Result<Track, FamilyError> {
    let mut w = Walk { n, what, nodes: vec![], track: Track::default() };
    w.items(items, r)?;
    w.finish(closed)
}
