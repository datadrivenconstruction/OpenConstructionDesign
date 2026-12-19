// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bracing that stays clear of the members it passes. A brace that would run through a beam
//! between its ends (a purlin under a roof diagonal) is moved into a plane of its own below or
//! above the beam, as far as the member it ends on is deep enough to hold it there, or else split
//! at the beam: the pieces end on its axis. Ends that meet a member are no crossing.

use super::member_fit::P;
use super::struct_load::{Kind, TakeDown, Unit};
use ddc_model::segment_nearest;

/// Free air between two bodies, m.
const GAP: f64 = 0.01;

/// Where one brace goes: the pieces it comes to, and what was done to it.
pub(super) struct Cleared {
    pub pieces: Vec<(P, P)>,
    /// Moved parallel to itself by this much (m, up positive).
    pub moved: Option<f64>,
    /// Pieces it was cut into at beams.
    pub split: usize,
    /// Bent below or above a beam by this much at most (m, up positive): the ends stay where
    /// they were, the pieces meet in a node clear of the beam.
    pub bent: Option<f64>,
}

struct Hit {
    /// Share along the brace.
    s: f64,
    /// The point of the beam axis it passes.
    on: P,
    /// Vertical room needed to pass under or over the beam from where the brace is.
    down: f64,
    up: f64,
}

fn arr(p: P) -> [f64; 3] {
    [p.0, p.1, p.2]
}

fn reach(u: &Unit) -> f64 {
    u.b.hypot(u.h) / 2.0 + 0.03
}

/// Nearest approach of a point to the axis of a unit.
fn near(u: &Unit, p: P) -> f64 {
    u.pts.windows(2).map(|w| segment_nearest(arr(p), arr(p), arr(w[0]), arr(w[1])).0).fold(f64::INFINITY, f64::min)
}

/// The beams a brace from `a` to `b` of section depth `bh` runs through between its ends.
fn hits(td: &TakeDown, a: P, b: P, bh: f64) -> Vec<Hit> {
    let mut out = vec![];
    for u in td.units.iter().filter(|u| u.kind == Kind::Beam) {
        if near(u, a) <= reach(u) || near(u, b) <= reach(u) {
            continue;
        }
        let mut best: Option<Hit> = None;
        for w in u.pts.windows(2) {
            let (d, s, t) = segment_nearest(arr(a), arr(b), arr(w[0]), arr(w[1]));
            let at = |p: P, q: P, k: f64| (p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k, p.2 + (q.2 - p.2) * k);
            let (pb, pc) = (at(a, b, s), at(w[0], w[1], t));
            let v = (pb.0 - pc.0, pb.1 - pc.1, pb.2 - pc.2);
            let n = if d < 1e-9 { (0.0, 0.0, 1.0) } else { (v.0 / d, v.1 / d, v.2 / d) };
            let ext = n.2.abs() * u.h / 2.0 + n.0.hypot(n.1) * u.b / 2.0;
            if d < bh / 2.0 + ext - 0.001 && best.as_ref().is_none_or(|h| (h.s - 0.5).abs() > (s - 0.5).abs()) {
                let room = (bh + u.h) / 2.0 + GAP;
                best = Some(Hit { s, on: pc, down: -v.2 - room, up: -v.2 + room });
            }
        }
        out.extend(best);
    }
    out.sort_by(|x, y| x.s.total_cmp(&y.s));
    out
}

/// How far a brace end can move up or down and still lie on the member it ends on (its gusset
/// needs the end inside the member's depth).
fn held(td: &TakeDown, p: P, bh: f64) -> f64 {
    let on = td.units.iter().filter(|u| matches!(u.kind, Kind::Beam | Kind::Column) && near(u, p) <= reach(u));
    on.map(|u| (u.b.max(u.h) / 2.0 - bh / 2.0 - 0.005).max(0.0)).fold(0.0, f64::max)
}

/// A brace from `a` to `b` (world metres) with a section `bh` deep, clear of the beams between its
/// ends. `plane`: the brace may move up or down instead of being cut (roof bracing).
pub(super) fn clear(td: &TakeDown, a: P, b: P, bh: f64, plane: bool) -> Cleared {
    let found = hits(td, a, b, bh);
    if found.is_empty() {
        return Cleared { pieces: vec![(a, b)], moved: None, split: 0, bent: None };
    }
    if plane {
        // a whole move keeps the ends inside their gussets only for a few millimetres
        let room = held(td, a, bh).min(held(td, b, bh)).min(0.02);
        let down = found.iter().map(|h| h.down).fold(f64::INFINITY, f64::min);
        let up = found.iter().map(|h| h.up).fold(f64::NEG_INFINITY, f64::max);
        let mut options: Vec<f64> = [down, up].into_iter().filter(|d| d.abs() <= room).collect();
        options.sort_by(|x, y| x.abs().total_cmp(&y.abs()));
        for dz in options {
            let dz = (dz.abs() * 1000.0).ceil().copysign(dz) / 1000.0;
            if dz.abs() > room {
                continue;
            }
            let (a2, b2) = ((a.0, a.1, a.2 + dz), (b.0, b.1, b.2 + dz));
            if hits(td, a2, b2, bh).is_empty() {
                return Cleared { pieces: vec![(a2, b2)], moved: Some(dz), split: 0, bent: None };
            }
        }
    }
    if plane {
        // the ends stay on their members; the brace bends under (or over) each beam it passes
        let lower = found.iter().map(|h| h.down).fold(f64::INFINITY, f64::min);
        let upper = found.iter().map(|h| h.up).fold(f64::NEG_INFINITY, f64::max);
        for dz in if lower.abs() <= upper.abs() { [lower, upper] } else { [upper, lower] } {
            let dz = (dz.abs() * 1000.0).ceil().copysign(dz) / 1000.0;
            let mut pts = vec![a];
            pts.extend(found.iter().map(|h| (h.on.0, h.on.1, h.on.2 + dz)));
            pts.push(b);
            let pieces: Vec<(P, P)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
            let ok = pieces.iter().all(|(p, q)| hits(td, *p, *q, bh).is_empty());
            let long = pieces.iter().all(|(p, q)| (q.0 - p.0).hypot(q.1 - p.1).hypot(q.2 - p.2) > 0.25);
            if ok && long {
                return Cleared { pieces, moved: None, split: 0, bent: Some(dz) };
            }
        }
    }
    let mut pts = vec![a];
    for h in &found {
        let last = pts[pts.len() - 1];
        let far = (h.on.0 - last.0).hypot(h.on.1 - last.1).hypot(h.on.2 - last.2);
        let to_end = (h.on.0 - b.0).hypot(h.on.1 - b.1).hypot(h.on.2 - b.2);
        if far > 0.25 && to_end > 0.25 {
            pts.push(h.on);
        }
    }
    pts.push(b);
    let pieces: Vec<(P, P)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
    let split = pieces.len() - 1;
    Cleared { pieces, moved: None, split, bent: None }
}
