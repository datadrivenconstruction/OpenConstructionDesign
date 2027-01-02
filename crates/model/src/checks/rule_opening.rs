// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Openings and components with a host: the host exists, the opening is inside the wall, openings do not overlap,
//! and no other wall stands in them.

use std::collections::BTreeMap;

use ddc_geom::math::{v2, V2};

use super::util::{ids, key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::walls::wall_offset0_or_centred;
use crate::{Edit, Error, Model, OpeningSpec};

pub(super) struct NoHost;

impl CheckRule for NoHost {
    fn id(&self) -> &'static str {
        "no_host"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        for id in ids(m, "SELECT o.id FROM opening o LEFT JOIN wall w ON w.id=o.wall WHERE w.id IS NULL ORDER BY o.id")? {
            if w.has("opening", id) {
                let k = key("opening", id);
                s.add(
                    Severity::Error,
                    vec![k.clone()],
                    None,
                    "ai.check.opening_no_host",
                    vec![],
                    Fix::Delete(vec![k]),
                    Measure::flag(),
                );
            }
        }
        let sql = format!(
            "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             LEFT JOIN wall h ON h.id=c.host_wall WHERE f.host='wall' AND h.id IS NULL{} ORDER BY c.id",
            w.level_sql("c.level")
        );
        for id in ids(m, &sql)? {
            if w.has("comp", id) {
                let k = key("comp", id);
                s.add(
                    Severity::Error,
                    vec![k.clone()],
                    None,
                    "ai.check.comp_no_host",
                    vec![],
                    Fix::Delete(vec![k]),
                    Measure::flag(),
                );
            }
        }
        s.done();
        Ok(())
    }
}

pub(super) struct OutsideWall;

struct Row {
    id: i64,
    wall: i64,
    spec: OpeningSpec,
}

/// Shift into the wall if the opening fits in it; otherwise the only option is to remove it.
fn outside_fix(m: &Model, r: &Row) -> Fix {
    let Ok(len) = m.wall_length(r.wall) else {
        return Fix::Delete(vec![key("opening", r.id)]);
    };
    let mut spec = r.spec.clone();
    let margin = m.opening_margin(r.wall, spec.width).unwrap_or(0.0);
    spec.along = spec.along.min(len - spec.width - margin).max(margin);
    spec.sill = spec.sill.max(0.0);
    if m.opening_fits(r.wall, &spec).is_ok() {
        Fix::Edits(vec![Edit::Opening {
            id: r.id,
            wall: r.wall,
            spec,
        }])
    } else {
        Fix::Delete(vec![key("opening", r.id)])
    }
}

/// How far the opening sticks out of its wall, m: along the axis, below the foot or above the top.
fn overshoot(m: &Model, r: &Row) -> f64 {
    let len = m.wall_length(r.wall).unwrap_or(f64::INFINITY);
    let top: f64 = m
        .db
        .query_row("SELECT height FROM wall WHERE id=?1", [r.wall], |x| x.get(0))
        .unwrap_or(f64::INFINITY);
    let s = &r.spec;
    let e = m.opening_margin(r.wall, s.width).unwrap_or(0.0);
    [e - s.along, s.along + s.width + e - len, -s.sill, s.sill + s.height - top]
        .into_iter()
        .fold(0.0, f64::max)
}

impl CheckRule for OutsideWall {
    fn id(&self) -> &'static str {
        "opening_outside"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        // set-based selection for straight walls; arcs and the exact answer come from the model itself
        let sql = format!(
            "SELECT o.id, o.wall, o.along, o.width, o.sill, o.height, o.kind FROM opening o JOIN wall w ON w.id=o.wall \
             WHERE (o.along<-1e-6 OR o.sill<-1e-6 OR o.sill+o.height>w.height+1e-6 OR w.bulge<>0 \
             OR (o.along+o.width)*(o.along+o.width) > (w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay)+1e-6){} ORDER BY o.id",
            w.level_sql("w.level")
        );
        let rows: Vec<Row> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st
                .query_map([], |r| {
                    Ok(Row {
                        id: r.get(0)?,
                        wall: r.get(1)?,
                        spec: OpeningSpec {
                            along: r.get(2)?,
                            width: r.get(3)?,
                            sill: r.get(4)?,
                            height: r.get(5)?,
                            kind: r.get(6)?,
                        },
                    })
                })?
                .collect::<Result<Vec<Row>, _>>()?;
            v
        };
        let mut s = Sink::new(out, self.id());
        for r in rows {
            if !w.has("opening", r.id) || m.opening_fits(r.wall, &r.spec).is_ok() {
                continue;
            }
            let fix = outside_fix(m, &r);
            let over = overshoot(m, &r);
            let measure = if over > 0.0 && over.is_finite() {
                Measure::new(over, 0.0, "m")
            } else {
                Measure::flag()
            };
            s.add(
                Severity::Error,
                vec![key("opening", r.id)],
                None,
                "ai.check.opening_outside",
                vec![("kind", r.spec.kind.clone())],
                fix,
                measure,
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct OffType;

impl CheckRule for OffType {
    fn id(&self) -> &'static str {
        "opening_off_type"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let mm = |o: &OpeningSpec| format!("{:.0} x {:.0}", o.width * 1000.0, o.height * 1000.0);
        for r in m.openings_off_type(None)? {
            if !w.has("opening", r.opening) {
                continue;
            }
            let args = vec![("0", mm(&r.own)), ("1", mm(&r.typed))];
            let off = (r.own.width - r.typed.width).abs().max((r.own.height - r.typed.height).abs());
            // one click must not move a sill the person set
            let keeps_sill = (r.typed.sill - r.own.sill).abs() <= 0.005;
            let under = crate::opening_gaps::above_top(&m.db, r.wall, &r.typed)? <= crate::TOP_EPS;
            let fix = if keeps_sill && under && m.opening_fits(r.wall, &r.typed).is_ok() {
                Fix::Edits(vec![Edit::Opening { id: r.opening, wall: r.wall, spec: r.typed }])
            } else {
                Fix::None
            };
            s.add(
                Severity::Warning,
                vec![key("opening", r.opening)],
                None,
                "ai.check.opening_off_type",
                args,
                fix,
                Measure::new(off, 0.0, "m"),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct OpeningOverlap;

impl CheckRule for OpeningOverlap {
    fn id(&self) -> &'static str {
        "opening_overlap"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let sql = format!(
            "SELECT o.id, o.wall, o.along, o.along+o.width, o.sill, o.sill+o.height FROM opening o JOIN wall w ON w.id=o.wall \
             WHERE 1{} ORDER BY o.wall, o.along, o.id",
            w.level_sql("w.level")
        );
        let mut st = m.db.prepare(&sql)?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
            ))
        })?;
        let mut s = Sink::new(out, self.id());
        // (wall, the opening with the farthest end and that end, bottom, top)
        let mut last: Option<(i64, i64, f64, f64, f64)> = None;
        for row in rows {
            let (id, wall, a, b, z0, z1) = row?;
            match last {
                Some((lw, lid, end, lz0, lz1)) if lw == wall => {
                    if a < end - 1e-6
                        && z0 < lz1 - 1e-6
                        && lz0 < z1 - 1e-6
                        && (w.has("opening", id) || w.has("opening", lid))
                    {
                        let pair = vec![key("opening", lid), key("opening", id)];
                        s.add(
                            Severity::Error,
                            pair,
                            None,
                            "ai.check.opening_overlap",
                            vec![],
                            Fix::Delete(vec![key("opening", id)]),
                            Measure::new(end - a, 0.0, "m"),
                        );
                    }
                    if b > end {
                        last = Some((wall, id, b, z0, z1));
                    }
                }
                _ => last = Some((wall, id, b, z0, z1)),
            }
        }
        walls_in_openings(m, &w, &mut s)?;
        s.done();
        Ok(())
    }
}

/// How deep a wall must reach into an opening to count, m.
const IN_OPENING: f64 = 0.02;
/// A wall ending at a face of the host still stands before the opening, m.
const BEFORE_FACE: f64 = 0.05;

/// A straight wall in plan and height.
struct Body {
    id: i64,
    level: i64,
    a: V2,
    u: V2,
    len: f64,
    /// Faces left and right of the axis, along its left normal; `offset0` is the right one.
    left: f64,
    right: f64,
    z0: f64,
    z1: f64,
}

impl Body {
    fn corners(&self, s: (f64, f64), v: (f64, f64)) -> [V2; 4] {
        let n = v2(-self.u.y, self.u.x);
        [(s.0, v.0), (s.1, v.0), (s.1, v.1), (s.0, v.1)].map(|(s, v)| self.a + self.u * s + n * v)
    }
}

/// How deep two rectangles reach into each other: the least overlap over their four directions.
fn depth(a: &[V2; 4], b: &[V2; 4]) -> f64 {
    let span = |p: &[V2; 4], d: V2| p.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(q.dot(d)), s.1.max(q.dot(d))));
    [a[1] - a[0], a[3] - a[0], b[1] - b[0], b[3] - b[0]]
        .into_iter()
        .map(|d| {
            let d = d * (1.0 / d.len().max(1e-12));
            let (p, q) = (span(a, d), span(b, d));
            p.1.min(q.1) - p.0.max(q.0)
        })
        .fold(f64::MAX, f64::min)
}

/// Do the plan boxes of two rectangles touch? Cheap, before `depth`.
fn near(a: &[V2; 4], b: &[V2; 4]) -> bool {
    let (x, y) = (|p: V2| p.x, |p: V2| p.y);
    [x as fn(V2) -> f64, y].into_iter().all(|f| {
        let span = |r: &[V2; 4]| r.iter().fold((f64::MAX, f64::MIN), |s, &p| (s.0.min(f(p)), s.1.max(f(p))));
        let (p, q) = (span(a), span(b));
        p.0 <= q.1 && q.0 <= p.1
    })
}

/// Does a wall of direction `u` cross a host of direction `host` rather than run along it: more
/// than 6 degrees apart. What does not, and walls of other storeys, `rule_same_place` judges.
pub(super) fn judged_across(host: V2, u: V2) -> bool {
    host.cross(u).abs() >= 0.1
}

/// Walls that cross a door or window of another wall on its storey.
fn walls_in_openings(m: &Model, w: &Within, s: &mut Sink<'_>) -> Result<(), Error> {
    let sql = format!(
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.offset0, \
         (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer l WHERE l.wtype=w.wtype), w.base_offset, w.height \
         FROM wall w WHERE w.bulge=0{} ORDER BY w.id",
        w.level_sql("w.level")
    );
    let mut st = m.db.prepare(&sql)?;
    let walls: BTreeMap<i64, Body> = st
        .query_map([], |r| {
            let (a, b) = (v2(r.get(2)?, r.get(3)?), v2(r.get(4)?, r.get(5)?));
            let t: f64 = r.get(7)?;
            let right = wall_offset0_or_centred(r.get(6)?, t);
            let len = (b - a).len();
            let (base, height): (f64, f64) = (r.get(8)?, r.get(9)?);
            let u = (b - a) * (1.0 / len.max(1e-12));
            let id = r.get(0)?;
            Ok((id, Body { id, level: r.get(1)?, a, u, len, left: right + t, right, z0: base, z1: base + height }))
        })?
        .collect::<Result<_, _>>()?;
    let mut levels: BTreeMap<i64, Vec<&Body>> = BTreeMap::new();
    for b in walls.values() {
        levels.entry(b.level).or_default().push(b);
    }
    let mut st = m.db.prepare("SELECT id, wall, along, width, sill, height FROM opening ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (id, wall): (i64, i64) = (r.get(0)?, r.get(1)?);
        let (along, width, sill, height): (f64, f64, f64, f64) = (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
        let Some(host) = walls.get(&wall) else { continue };
        let hole = host.corners((along, along + width), (host.right - BEFORE_FACE, host.left + BEFORE_FACE));
        let (z0, z1) = (host.z0 + sill, host.z0 + sill + height);
        for o in levels.get(&host.level).into_iter().flatten() {
            if o.id == host.id || !judged_across(host.u, o.u) || o.z0 >= z1 - 1e-6 || o.z1 <= z0 + 1e-6 {
                continue;
            }
            let body = o.corners((0.0, o.len), (o.right, o.left));
            if !near(&hole, &body) {
                continue;
            }
            let deep = depth(&hole, &body);
            if deep > IN_OPENING && (w.has("opening", id) || w.has("wall", o.id)) {
                s.add(
                    Severity::Warning,
                    vec![key("opening", id), key("wall", o.id)],
                    None,
                    "ai.check.wall_across_opening",
                    vec![],
                    Fix::None,
                    Measure::new(deep, IN_OPENING, "m"),
                );
            }
        }
    }
    Ok(())
}
