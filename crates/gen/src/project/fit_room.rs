// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The fit-out rules for one room of any drawn building: its outline by the wall faces, its
//! openings, columns and what already stands in it. The room is measured along its longest side
//! by its largest rectangle, and the rules that furnish a generated storey furnish it.

use crate::math::Pm;
use super::anygeo::usable_rect;
use super::fit_rules::{rules_for, R};
use super::furnish::{furnish, RoomIn};
use super::{PRole, RoomKind, RoomTags, Typology};
use crate::{GFixture, GLayout, GOpening, GWall, WallRole};
use std::collections::HashSet;

type P = (f64, f64);

/// Least side of the rectangle a room is furnished in, m.
const MIN_SIDE: f64 = 0.7;
/// Farthest an opening's axis may lie behind the wall face it opens in, m.
const BEHIND: f64 = 0.7;
const ON: f64 = 0.02;

/// A door or a window: its ends on the wall axis.
#[derive(Clone, Copy, Debug)]
pub struct RoomOpening {
    pub a: P,
    pub b: P,
    pub door: bool,
}

/// A room to furnish, in plan metres.
#[derive(Clone, Debug)]
pub struct RoomSpace<'a> {
    /// The outline by the inner wall faces.
    pub ring: &'a [P],
    pub kind: RoomKind,
    pub name: &'a str,
    /// The dwelling the room belongs to; `None` in a building people do not live in.
    pub dwelling: Option<u32>,
    pub height: f64,
    /// Openings of the level; those of other rooms are passed over.
    pub openings: &'a [RoomOpening],
    /// What stands on the floor already, columns included: corners of each body in order.
    pub taken: &'a [[P; 4]],
}

/// Pieces a dwelling holds once (a washing machine), carried from room to room.
#[derive(Clone, Debug, Default)]
pub struct Dwellings(HashSet<(u32, usize)>);

/// What a room got.
#[derive(Clone, Debug, Default)]
pub struct RoomFitted {
    pub fixtures: Vec<GFixture>,
    /// The rule that furnished it; `None` when no rule knows the use of the room.
    pub rule: Option<String>,
    /// What the rule asked for and the room could not take.
    pub issues: Vec<String>,
}

fn bounds(ps: &[P]) -> R {
    ps.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

/// Furnishes one room. Wall-hung pieces come with their point on the wall face and their
/// rotation in the plan; a side of the rectangle that lies on no wall takes none.
pub fn fit_room(room: &RoomSpace<'_>, dwell: &mut Dwellings) -> Result<RoomFitted, String> {
    let rules = rules_for(None).map_err(|e| e.join("; "))?;
    let n = room.ring.len();
    let edge = |i: usize| (room.ring[i], room.ring[(i + 1) % n]);
    let len = |e: (P, P)| (e.1 .0 - e.0 .0).hypot_p(e.1 .1 - e.0 .1);
    let Some(long) = (0..n).map(edge).max_by(|a, b| len(*a).total_cmp(&len(*b))).filter(|e| len(*e) > ON) else {
        return Err("the room has no outline".into());
    };
    let l = len(long);
    let (mut c, mut s) = ((long.1 .0 - long.0 .0) / l, (long.1 .1 - long.0 .1) / l);
    // the same frame whichever way the outline runs
    if c < -1e-9 || (c.abs() <= 1e-9 && s < 0.0) {
        (c, s) = (-c, -s);
    }
    let local = |p: P| (p.0 * c + p.1 * s, p.1 * c - p.0 * s);
    let plan = |p: P| (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
    let Some(u) = usable_rect(room.ring, (c, s), MIN_SIDE) else {
        return Ok(RoomFitted { issues: vec![format!("narrower than {MIN_SIDE} m")], ..Default::default() });
    };
    let face: R = [u.lo.0, u.lo.1, u.lo.0 + u.w, u.lo.1 + u.h];
    let half = WallRole::Partition.thickness() / 2.0;
    let ring: Vec<P> = room.ring.iter().map(|p| local(*p)).collect();
    let mut out = GLayout::default();
    let mut rect = face;
    // side k: horizontal, its index in the rectangle, the way out of the room
    let sides = [(true, 1usize, -1.0), (false, 2, 1.0), (true, 3, 1.0), (false, 0, -1.0)];
    let mut walls: [Option<usize>; 4] = [None; 4];
    for (k, &(horiz, at, way)) in sides.iter().enumerate() {
        let (lo, hi) = if horiz { (face[0], face[2]) } else { (face[1], face[3]) };
        let turn = |p: P| if horiz { p } else { (p.1, p.0) };
        let on = (0..n)
            .map(|i| (turn(ring[i]), turn(ring[(i + 1) % n])))
            .filter(|(p, q)| (p.1 - face[at]).abs() < ON && (q.1 - face[at]).abs() < ON)
            .map(|(p, q)| (p.0.min(q.0).max(lo), p.0.max(q.0).min(hi)))
            .max_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0)));
        let Some((p, q)) = on.filter(|w| w.0 <= (lo + hi) / 2.0 && w.1 >= (lo + hi) / 2.0) else { continue };
        let line = face[at] + way * half;
        rect[at] = line;
        // the wall runs on past a corner of the room, so it covers the side's axis ends
        let (p, q) = (if p < lo + ON { lo - half } else { p }, if q > hi - ON { hi + half } else { q });
        walls[k] = Some(out.walls.len());
        out.walls.push(GWall { a: turn((p, line)), b: turn((q, line)), role: WallRole::Partition, bulge: 0.0, fire: None });
    }
    let mut keep: Vec<R> = vec![];
    for o in room.openings {
        let (a, b) = (local(o.a), local(o.b));
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let width = (b.0 - a.0).hypot_p(b.1 - a.1);
        let mut placed = false;
        for (k, &(horiz, at, way)) in sides.iter().enumerate() {
            let turn = |p: P| if horiz { p } else { (p.1, p.0) };
            let (p, q, m) = (turn(a), turn(b), turn(mid));
            let behind = (m.1 - face[at]) * way;
            let (lo, hi) = if horiz { (face[0], face[2]) } else { (face[1], face[3]) };
            let Some(w) = walls[k] else { continue };
            if (p.1 - q.1).abs() > ON || !(-ON..=BEHIND).contains(&behind) || p.0.max(q.0) < lo + 0.05 || p.0.min(q.0) > hi - 0.05 {
                continue;
            }
            out.openings.push(GOpening {
                wall: w,
                along: p.0.min(q.0) - turn(out.walls[w].a).0,
                door: o.door,
                width,
                height: 2.1,
                sill: if o.door { 0.0 } else { 0.9 },
                ty: None,
            });
            placed = true;
            break;
        }
        // a door of a part of the room off the rectangle still swings into it
        let near = (0..n).any(|i| seg_dist(mid, ring[i], ring[(i + 1) % n]) < BEHIND);
        if !placed && o.door && near {
            let r = width.min(1.2) + rules.door_gap;
            keep.push([mid.0 - r, mid.1 - r, mid.0 + r, mid.1 + r]);
        }
    }
    keep.extend(room.taken.iter().map(|q| bounds(&q.map(local))));
    let spot = RoomIn {
        rect,
        kind: room.kind,
        owner: room.dwelling.map_or(PRole::Public, PRole::Apartment),
        name: room.name,
        tags: RoomTags::default(),
        keep,
    };
    let typology = if room.dwelling.is_some() { Typology::ApartmentSection } else { Typology::Office };
    let (fx, fits) = furnish(&out, std::slice::from_ref(&spot), room.height, (typology, false), &rules, &mut dwell.0);
    let angle = s.atan2_p(c);
    let fit = fits.into_iter().next();
    Ok(RoomFitted {
        fixtures: fx.into_iter().map(|f| GFixture { at: plan(f.at), rotation: f.rotation + angle, wall: None, ..f }).collect(),
        rule: fit.as_ref().map(|f| f.rule.clone()),
        issues: fit.map(|f| f.issues).unwrap_or_default(),
    })
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-12 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0) };
    (p.0 - a.0 - d.0 * t).hypot_p(p.1 - a.1 - d.1 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room<'a>(ring: &'a [P], kind: RoomKind, name: &'a str, openings: &'a [RoomOpening]) -> RoomSpace<'a> {
        RoomSpace { ring, kind, name, dwelling: None, height: 3.0, openings, taken: &[] }
    }

    /// Every kind of room people use is furnished by its rule, at any angle of the building.
    #[test]
    fn every_used_kind_is_furnished_at_any_angle() {
        use RoomKind::*;
        for (kind, w, d, dwelling) in [
            (Living, 5.5, 4.5, true),
            (Bedroom, 4.0, 3.6, true),
            (Kitchen, 3.6, 3.2, true),
            (Bath, 2.6, 2.2, true),
            (Wc, 1.7, 1.4, false),
            (Office, 5.0, 4.0, false),
            (Meeting, 5.0, 4.0, false),
            (Classroom, 9.0, 7.0, false),
            (Ward, 7.0, 6.0, false),
            (Storage, 4.0, 3.0, false),
        ] {
            for deg in [0.0f64, 30.0, 90.0, 200.0] {
                let (s, c) = deg.to_radians().sin_cos_p();
                let turn = |x: f64, y: f64| (10.0 + x * c - y * s, -4.0 + x * s + y * c);
                let ring = [turn(0.0, 0.0), turn(w, 0.0), turn(w, d), turn(0.0, d)];
                let doors = [RoomOpening { a: turn(0.3, -0.1), b: turn(1.2, -0.1), door: true }];
                let mut r = room(&ring, kind, "", &doors);
                r.dwelling = dwelling.then_some(1);
                let got = fit_room(&r, &mut Dwellings::default()).unwrap();
                assert!(!got.fixtures.is_empty(), "{kind:?} at {deg}: {got:?}");
                for f in &got.fixtures {
                    let p = (f.at.0 - 10.0, f.at.1 + 4.0);
                    let q = (p.0 * c + p.1 * s, p.1 * c - p.0 * s);
                    assert!(q.0 > -0.01 && q.0 < w + 0.01 && q.1 > -0.01 && q.1 < d + 0.01, "{kind:?} at {deg}: {} at {q:?}", f.family);
                }
            }
        }
    }

    /// What stands in the room already keeps its place.
    #[test]
    fn a_taken_floor_is_left_alone() {
        let ring = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
        let mut r = room(&ring, RoomKind::Office, "Office", &[]);
        let all = [[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]];
        r.taken = &all;
        let got = fit_room(&r, &mut Dwellings::default()).unwrap();
        assert!(got.fixtures.is_empty() && !got.issues.is_empty(), "{got:?}");
    }
}
