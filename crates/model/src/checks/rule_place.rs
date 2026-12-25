// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placement rules: an element off the storey of its level, a shaft that cuts nothing, a stair
//! that runs out of the shaft it stands in.

use ddc_geom::predicates::point_in_ring;
use ddc_geom::{v2, V2};

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

/// Floor to floor assumed above the top level, m.
const STOREY: f64 = 3.0;
/// How far an element may hang below its level (a pit, a sunk tray) before it counts as off it, m.
const BELOW: f64 = 0.3;
/// Within this of the level above an element is on that level, not on its own, m.
const ABOVE: f64 = 0.01;
/// A stair corner this close to the shaft outline is inside it, m.
const EDGE: f64 = 0.02;

impl Model {
    /// Elevation of `level` and the top of its storey: the next level up, or for the top level
    /// one storey above (the storey below it, at least `STOREY`).
    pub fn storey_band(&self, level: i64) -> Result<(f64, f64), Error> {
        let list = self.level_list()?;
        let z = list
            .iter()
            .find(|l| l.0 == level)
            .map(|l| l.2)
            .ok_or_else(|| Error::Invalid(format!("no level {level}")))?;
        let up = list.iter().map(|l| l.2).filter(|e| *e > z + 1e-6).fold(f64::INFINITY, f64::min);
        if up.is_finite() {
            return Ok((z, up));
        }
        let down = list.iter().map(|l| l.2).filter(|e| *e < z - 1e-6).fold(f64::NEG_INFINITY, f64::max);
        let h = if down.is_finite() { (z - down).max(STOREY) } else { STOREY };
        Ok((z, z + h))
    }
}

fn level_name(m: &Model, level: i64) -> String {
    m.db.query_row("SELECT name FROM level WHERE id=?1", [level], |r| r.get(0)).unwrap_or_default()
}

fn metres(v: f64) -> String {
    format!("{:.3}", v)
}

pub(super) struct OffLevel;

impl OffLevel {
    #[allow(clippy::too_many_arguments)]
    fn judge(&self, m: &Model, s: &mut Sink<'_>, table: &str, id: i64, level: i64, lo: f64, hi: f64) -> Result<(), Error> {
        let (z0, top) = m.storey_band(level)?;
        let name = level_name(m, level);
        if hi >= top - ABOVE {
            s.add(
                Severity::Warning,
                vec![key(table, id)],
                None,
                "ai.check.off_level_above",
                vec![("table", table.to_string()), ("z", metres(hi)), ("level", name), ("top", metres(top))],
                Fix::None,
                Measure::new(hi, top, "m"),
            );
        } else if lo < z0 - BELOW {
            s.add(
                Severity::Warning,
                vec![key(table, id)],
                None,
                "ai.check.off_level_below",
                vec![("table", table.to_string()), ("below", metres(z0 - lo)), ("level", name)],
                Fix::None,
                Measure::new(z0 - lo, BELOW, "m"),
            );
        }
        Ok(())
    }
}

impl CheckRule for OffLevel {
    fn id(&self) -> &'static str {
        "off_level"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        // the insertion point in the world: a host's face, or the level, plus the own z
        let sql = format!(
            "SELECT c.id, c.level, c.z + CASE \
               WHEN c.host_wall IS NOT NULL THEN (SELECT l.elevation + w.base_offset FROM wall w JOIN level l ON l.id=w.level WHERE w.id=c.host_wall) \
               WHEN c.host_slab IS NOT NULL THEN (SELECT l.elevation + h.offset FROM slab h JOIN level l ON l.id=h.level WHERE h.id=c.host_slab) \
               WHEN c.host_ceiling IS NOT NULL THEN (SELECT l.elevation + h.height FROM ceiling h JOIN level l ON l.id=h.level WHERE h.id=c.host_ceiling) \
               ELSE (SELECT elevation FROM level WHERE id=c.level) END \
             FROM comp c WHERE 1=1{} ORDER BY c.id",
            w.level_sql("c.level")
        );
        let comps: Vec<(i64, i64, Option<f64>)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            v
        };
        for (id, level, z) in comps {
            if let (true, Some(z)) = (w.has("comp", id), z) {
                self.judge(m, &mut s, "comp", id, level, z, z)?;
            }
        }
        // drawn railings: the path heights are above the level
        let sql = format!(
            "SELECT r.id, r.level, MIN(v.z) + l.elevation FROM railing r \
             JOIN railing_vertex v ON v.railing=r.id JOIN level l ON l.id=r.level \
             WHERE r.stair IS NULL{} GROUP BY r.id ORDER BY r.id",
            w.level_sql("r.level")
        );
        let rails: Vec<(i64, i64, f64)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            v
        };
        // a rail may climb past the level above along a ramp: its lowest point decides
        for (id, level, lo) in rails {
            if w.has("railing", id) {
                self.judge(m, &mut s, "railing", id, level, lo, lo)?;
            }
        }
        s.done();
        Ok(())
    }
}

pub(super) struct ShaftCutsNothing;

impl CheckRule for ShaftCutsNothing {
    fn id(&self) -> &'static str {
        "shaft_cuts_nothing"
    }
    /// A shaft drawn before its slabs cuts nothing yet: only finished work is judged.
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let sql = format!("SELECT id, level FROM shaft WHERE 1=1{} ORDER BY id", w.level_sql("level"));
        let list: Vec<(i64, i64)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            v
        };
        if list.is_empty() {
            s.done();
            return Ok(());
        }
        let cut = crate::shafts::cutting(&m.db)?;
        for (id, level) in list {
            if w.has("shaft", id) && !cut.contains(&id) {
                s.add(
                    Severity::Warning,
                    vec![key("shaft", id)],
                    None,
                    "ai.check.shaft_cuts_nothing",
                    vec![("level", level_name(m, level))],
                    Fix::None,
                    Measure::flag(),
                );
            }
        }
        s.done();
        Ok(())
    }
}

/// How far `p` lies outside `ring`, m; 0 inside or on it.
fn outside_by(p: V2, ring: &[V2]) -> f64 {
    if point_in_ring(p, ring) >= 0 {
        return 0.0;
    }
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

pub(super) struct StairOutsideShaft;

impl CheckRule for StairOutsideShaft {
    fn id(&self) -> &'static str {
        "stair_outside_shaft"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        // a stair's own well is an opening over the steps that need headroom, not a case round the stair
        let wells: std::collections::BTreeSet<i64> = {
            let mut st = m.db.prepare("SELECT ref FROM prop WHERE kind='stair_well'")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        let mut shafts = crate::shafts::outlines(&m.db)?;
        shafts.retain(|x| !wells.contains(&x.0));
        if shafts.is_empty() {
            s.done();
            return Ok(());
        }
        let sql = format!(
            "SELECT t.id, a.elevation + t.base_offset, b.elevation + t.top_offset FROM stair t \
             JOIN level a ON a.id=t.level JOIN level b ON b.id=t.top_level WHERE 1=1{} ORDER BY t.id",
            w.level_sql("t.level")
        );
        let stairs: Vec<(i64, f64, f64)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            v
        };
        for (id, z0, z1) in stairs {
            if !w.has("stair", id) {
                continue;
            }
            let Ok(lay) = m.stair_layout(id) else { continue };
            let rings: Vec<Vec<V2>> = lay
                .flights
                .iter()
                .map(|f| f.ring(lay.tread))
                .chain(lay.landings.iter().chain(&lay.winders).map(|l| l.ring.clone()))
                .collect();
            let pts: Vec<V2> = rings.iter().flatten().copied().collect();
            for (sid, ring, s0, s1) in &shafts {
                // an opening through one floor is no case round the stair: a case goes up most of it
                if s1.min(z1) - s0.max(z0) <= 0.5 * (z1 - z0) {
                    continue;
                }
                let off: Vec<f64> = pts.iter().map(|p| outside_by(*p, ring)).collect();
                // the stair stands in this shaft when a corner of either lies inside the other
                let meets = off.iter().any(|d| *d <= EDGE)
                    || ring.iter().any(|q| rings.iter().any(|r| point_in_ring(*q, r) > 0));
                let worst = off.iter().copied().fold(0.0, f64::max);
                if meets && worst > EDGE {
                    let c = ring.iter().fold(v2(0.0, 0.0), |a, p| v2(a.x + p.x, a.y + p.y));
                    let k = ring.len().max(1) as f64;
                    s.add(
                        Severity::Warning,
                        vec![key("stair", id), key("shaft", *sid)],
                        Some([c.x / k, c.y / k, z0]),
                        "ai.check.stair_outside_shaft",
                        vec![("by", metres(worst)), ("shaft", format!("shaft:{sid}"))],
                        Fix::None,
                        Measure::new(worst, EDGE, "m"),
                    );
                }
            }
        }
        s.done();
        Ok(())
    }
}
