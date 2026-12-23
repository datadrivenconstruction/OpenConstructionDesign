// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stepped sections: a section whose plane jogs sideways, so one drawing shows rooms and openings
//! that lie on no common line. Every leg is the section by its own plane, all along one direction;
//! the legs meet without a line, and what a jog cuts in two on paper is joined again.

use ddc_geom::{poly, v2, V2};
use rusqlite::Connection;
use serde_json::json;

use crate::ops::Inv;
use crate::views::{GridAxis, PlanView, ViewPrim};
use crate::{Error, SectionSpec, ViewKind};

type P = (f64, f64);

/// Most jogs of one section.
pub const MOST_STEPS: usize = 16;

/// A leg: from and to along the line, and how far its plane stands to the left of it, m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub from: f64,
    pub to: f64,
    pub off: f64,
}

fn frame(s: &SectionSpec) -> (V2, V2, V2, f64) {
    let (a, b) = (v2(s.a.0, s.a.1), v2(s.b.0, s.b.1));
    let l = (b - a).len();
    let u = (b - a) * (1.0 / l.max(1e-12));
    (a, u, v2(-u.y, u.x), l)
}

impl SectionSpec {
    /// The line with its first end moved to `p`; the planes of the cut and the places of the
    /// jogs stay. A jog the end passes is dropped and the line moves onto its plane. None when a
    /// stepped line would turn back on itself.
    pub fn with_start(&self, p: P) -> Option<SectionSpec> {
        let mut s = self.clone();
        s.a = p;
        if self.steps.is_empty() {
            return Some(s);
        }
        let (a, u, ..) = frame(self);
        let (from, to, n, _) = frame(&s);
        if !(to.dot(u) > 1e-6) {
            return None;
        }
        let mut base = 0.0;
        s.steps.clear();
        for &(at, off) in &self.steps {
            let at = (a + u * at - from).dot(to);
            if at > 1e-6 {
                s.steps.push((at, off - base));
            } else {
                base = off;
            }
        }
        (s.a, s.b) = (((from + n * base).x, (from + n * base).y), (s.b.0 + n.x * base, s.b.1 + n.y * base));
        Some(s)
    }
}

/// The legs of a section, one for a straight one. A jog off the line's length is left out: the
/// line may have been shortened since.
pub fn legs(s: &SectionSpec) -> Vec<Leg> {
    let (.., l) = frame(s);
    let mut out = vec![Leg { from: 0.0, to: l, off: 0.0 }];
    for &(at, off) in s.steps.iter().filter(|t| t.0 > 1e-6 && t.0 < l - 1e-6) {
        let last = out.len() - 1;
        if (out[last].off - off).abs() < 1e-9 {
            continue;
        }
        out[last].to = at;
        out.push(Leg { from: at, to: l, off });
    }
    out
}

/// The line of the section on a plan, its jogs included.
pub fn path(s: &SectionSpec) -> Vec<P> {
    if s.steps.is_empty() {
        return vec![s.a, s.b];
    }
    let (a, u, n, _) = frame(s);
    legs(s)
        .iter()
        .flat_map(|g| [g.from, g.to].map(|t| a + u * t + n * g.off))
        .map(|p| (p.x, p.y))
        .collect()
}

/// A section line through `pts`: the first two give its direction, and at every point but the
/// last it jogs to the line through the next one. Returns the ends and the steps of the
/// [`SectionSpec`]; None when the points do not run forward along the line.
pub fn through(pts: &[P]) -> Option<(P, P, Vec<P>)> {
    let (&a, &c) = (pts.first()?, pts.get(1)?);
    let (o, d) = (v2(a.0, a.1), v2(c.0 - a.0, c.1 - a.1));
    if !(d.len() > 1e-3) || pts.len() > MOST_STEPS + 2 {
        return None;
    }
    let u = d * (1.0 / d.len());
    let n = v2(-u.y, u.x);
    let mut steps = vec![];
    let (mut at, mut off) = (d.len(), 0.0);
    for p in &pts[2..] {
        let q = v2(p.0, p.1) - o;
        let (s, d) = (q.dot(u), q.dot(n));
        if !(s > at + 1e-3) || !d.is_finite() {
            return None;
        }
        if (d - off).abs() > 1e-3 {
            steps.push((at, d));
            off = d;
        }
        at = s;
    }
    let b = o + u * at;
    Some((a, (b.x, b.y), steps))
}

/// The same section seen from its other side: the last leg gives the line, the jogs run back.
pub(crate) fn flip(s: &mut SectionSpec) {
    let (a, u, n, l) = frame(s);
    let g = legs(s);
    let last = g[g.len() - 1].off;
    s.steps = g.windows(2).rev().map(|w| (l - w[1].from, last - w[0].off)).collect();
    let (p, q) = (a + n * last, a + u * l + n * last);
    (s.a, s.b) = ((q.x, q.y), (p.x, p.y));
}

pub(crate) fn check(s: &SectionSpec) -> Result<(), Error> {
    if s.steps.is_empty() {
        return Ok(());
    }
    let sorted = s.steps.windows(2).all(|w| w[0].0 < w[1].0);
    let finite = s.steps.iter().all(|t| t.0.is_finite() && t.1.is_finite());
    if s.kind != ViewKind::Section || !sorted || !finite || s.steps.len() > MOST_STEPS {
        return Err(Error::Invalid(format!("the steps of a section run forward along its line, {MOST_STEPS} at most")));
    }
    Ok(())
}

/// The first of `steps` that makes no jog on a line `len` m long, and why, for who wrote them.
pub fn fault(steps: &[P], len: f64) -> Option<(usize, String)> {
    let mut last = (0.0, 0.0);
    for (i, &(at, off)) in steps.iter().enumerate() {
        let why = if i >= MOST_STEPS {
            format!("a section has {MOST_STEPS} jogs at most")
        } else if !(at.is_finite() && off.is_finite()) {
            "needs two finite numbers".to_string()
        } else if !(at > 1e-3 && at < len - 1e-3) {
            format!("jogs at {at} m, which is not between the ends of the line, 0 and {len:.3} m")
        } else if at < last.0 + 1e-3 {
            format!("jogs at {at} m, not after the jog before it at {} m", last.0)
        } else if (off - last.1).abs() < 1e-3 {
            format!("stays {off} m off the line, where the cut already runs")
        } else {
            last = (at, off);
            continue;
        };
        return Some((i, why));
    }
    None
}

fn key(id: i64) -> String {
    format!("steps:section:{id}")
}

pub(crate) fn read(db: &Connection, id: i64) -> Vec<P> {
    // a model without a jog may have no table for them yet
    let j = crate::drawq::stored(db, &key(id)).unwrap_or_default();
    let pair = |v: &serde_json::Value| Some((v.get(0)?.as_f64()?, v.get(1)?.as_f64()?));
    j.as_array().map(|a| a.iter().filter_map(pair).collect()).unwrap_or_default()
}

/// Stores the steps of view `id`; nothing is written where there are none to change.
pub(crate) fn write(db: &Connection, id: i64, steps: &[P]) -> Result<Inv, Error> {
    if steps == read(db, id).as_slice() {
        return Ok(Inv::default());
    }
    let j = json!(steps.iter().map(|t| [t.0, t.1]).collect::<Vec<_>>());
    crate::drawq::store(db, &key(id), (!steps.is_empty()).then_some(&j))
}

/// The parts of region `rings` ([outer, holes...]) between `x0` and `x1`.
fn strip(rings: &[Vec<P>], x0: f64, x1: f64) -> Vec<Vec<Vec<P>>> {
    let Some(outer) = rings.first().filter(|r| r.len() >= 3) else {
        return vec![];
    };
    let ends = |k: usize| outer.iter().map(|p| [p.0, p.1][k]).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
    let ((lo, hi), (bot, top)) = (ends(0), ends(1));
    if lo >= x0 - 1e-9 && hi <= x1 + 1e-9 {
        return vec![rings.to_vec()];
    }
    if hi <= x0 + 1e-9 || lo >= x1 - 1e-9 {
        return vec![];
    }
    let to = |r: &Vec<P>| r.iter().map(|p| v2(p.0, p.1)).collect::<Vec<V2>>();
    let host: Vec<Vec<V2>> = rings.iter().map(to).collect();
    let (y0, y1) = (bot - 1.0, top + 1.0);
    let side = |a: f64, b: f64| vec![v2(a, y0), v2(b, y0), v2(b, y1), v2(a, y1)];
    let mut off = vec![];
    if lo < x0 {
        off.push(side(lo - 1.0, x0));
    }
    if hi > x1 {
        off.push(side(x1, hi + 1.0));
    }
    let back = |r: Vec<V2>| r.into_iter().map(|p| (p.x, p.y)).collect::<Vec<P>>();
    match poly::subtract(&host, &off) {
        Some(ps) => ps.into_iter().map(|(o, hs)| std::iter::once(o).chain(hs).map(back).collect()).collect(),
        // a degenerate outline is cut as a whole
        None => {
            let cut = |r: &Vec<V2>| poly::clip_half(&poly::clip_half(r, v2(-1.0, 0.0), -x0), v2(1.0, 0.0), x1);
            vec![host.iter().map(|r| back(cut(r))).filter(|r| r.len() >= 3).collect::<Vec<_>>()].into_iter().filter(|r| !r.is_empty()).collect()
        }
    }
}

/// Section `spec` drawn leg by leg; `draw` gives the straight section by one plane.
pub(crate) fn view(spec: &SectionSpec, grids: &[GridAxis], draw: impl Fn(&SectionSpec, &[GridAxis]) -> Result<PlanView, Error>) -> Result<PlanView, Error> {
    let (a, u, n, l) = frame(spec);
    let legs = legs(spec);
    let mut out = PlanView { prims: vec![], bbox: [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY] };
    let mut levels: Vec<(String, f64, P, P)> = vec![];
    let (mut dims, mut heights) = (vec![], None);
    let mut rooms: Vec<(ViewPrim, i64, f64)> = vec![];
    let mut axes: Vec<(String, P, P, (bool, bool))> = vec![];
    for (k, g) in legs.iter().enumerate() {
        let at = |t: f64| a + u * t + n * g.off;
        let (p, q) = (at(0.0), at(l));
        let one = SectionSpec { a: (p.x, p.y), b: (q.x, q.y), steps: vec![], ..spec.clone() };
        let v = draw(&one, grids)?;
        // the outer legs show what lies beyond the ends of the line, as a straight section does
        let x0 = if k == 0 { f64::NEG_INFINITY } else { g.from };
        let x1 = if k + 1 == legs.len() { f64::INFINITY } else { g.to };
        let b = v.bbox;
        if b[2] > b[0] {
            let c = [b[0].max(x0), b[1], b[2].min(x1), b[3]];
            if c[2] > c[0] {
                let o = out.bbox;
                out.bbox = [o[0].min(c[0]), o[1].min(c[1]), o[2].max(c[2]), o[3].max(c[3])];
            }
        }
        for q in v.prims {
            match q {
                ViewPrim::SectionCut { table, element, material, rings, holes } => {
                    let all: Vec<Vec<P>> = std::iter::once(rings).chain(holes).collect();
                    for mut r in strip(&all, x0.max(-1e9), x1.min(1e9)) {
                        let outer = r.remove(0);
                        out.prims.push(ViewPrim::SectionCut { table, element, material: material.clone(), rings: outer, holes: r });
                    }
                }
                ViewPrim::Edge { table, element, class, a, b } => {
                    let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
                    // an edge that stands on the jog belongs to the leg after it
                    if hi < x0 || lo > x1 || (hi - lo < 1e-9 && hi >= x1) || (hi - lo >= 1e-9 && (hi <= x0 + 1e-9 || lo >= x1 - 1e-9)) {
                        continue;
                    }
                    let to = |v: f64| match hi - lo < 1e-9 {
                        true => a,
                        false => {
                            let t = (v - a.0) / (b.0 - a.0);
                            (v, a.1 + (b.1 - a.1) * t)
                        }
                    };
                    let end = |p: P| if p.0 < x0 { to(x0) } else if p.0 > x1 { to(x1) } else { p };
                    out.prims.push(ViewPrim::Edge { table, element, class, a: end(a), b: end(b) });
                }
                ViewPrim::RoomTag { room, pos, name, number, area, finish, cut } => {
                    let w = cut.map_or(0.0, |c| c.0);
                    let (lo, hi) = ((pos.0 - w / 2.0).max(x0), (pos.0 + w / 2.0).min(x1));
                    if hi < lo {
                        continue;
                    }
                    let tag = ViewPrim::RoomTag { room, pos: ((lo + hi) / 2.0, pos.1), name, number, area, finish, cut: cut.map(|c| (hi - lo, c.1)) };
                    // a room two legs pass is named once, where it is widest
                    match rooms.iter_mut().find(|r| r.1 == room) {
                        Some(r) if r.2 < hi - lo => *r = (tag, room, hi - lo),
                        Some(_) => {}
                        None => rooms.push((tag, room, hi - lo)),
                    }
                }
                ViewPrim::Grid { label, a, b, bubbles } => {
                    if a.0 < x0 || a.0 >= x1 {
                        continue;
                    }
                    axes.push((label, a, b, bubbles));
                }
                ViewPrim::Level { name, elevation, a, b } => match levels.iter_mut().find(|e| e.0 == name && (e.1 - elevation).abs() < 1e-9) {
                    Some(e) => (e.2 .0, e.3 .0) = (e.2 .0.min(a.0), e.3 .0.max(b.0)),
                    None => levels.push((name, elevation, a, b)),
                },
                // the storey heights are the same on every leg
                ViewPrim::Dim { .. } => {
                    if *heights.get_or_insert(k) == k {
                        dims.push(q);
                    }
                }
                q => out.prims.push(q),
            }
        }
    }
    if !out.bbox[0].is_finite() {
        out.bbox = [0.0; 4];
    }
    out.prims.extend(rooms.into_iter().map(|r| r.0));
    // the marks of every leg end at one line
    let (left, right) = (out.bbox[0], out.bbox[2]);
    for q in &mut dims {
        if let ViewPrim::Dim { a, b, .. } = q {
            (a.0, b.0) = (left, left);
        }
    }
    let (low, top) = axes.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x.1 .1), h.max(x.2 .1)));
    out.prims.extend(levels.into_iter().map(|(name, elevation, a, b)| ViewPrim::Level {
        name,
        elevation,
        a: (a.0.max(left - 1.0), a.1),
        b: (b.0.min(right + 1.0), b.1),
    }));
    out.prims.extend(dims);
    out.prims.extend(axes.into_iter().map(|(label, a, b, bubbles)| ViewPrim::Grid { label, a: (a.0, low), b: (b.0, top), bubbles }));
    Ok(out)
}

#[cfg(test)]
#[path = "section_steps_tests.rs"]
mod tests;
