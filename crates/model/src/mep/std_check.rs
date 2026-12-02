// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Findings between runs of different systems, and between a run and a wall.

use ddc_geom::math::{v2, V2, V3};
use ddc_geom::mep::{Domain, SystemKind};

use super::std_rules::WALL_AXIS;
use super::{read_run, MepIssue, MepSystemCheck, RunSpec};
use crate::{Error, Model};

/// Runs laid side by side closer than this (over the insulation) cannot be worked on, m.
const SIDE_GAP: f64 = 0.03;
/// Side by side over at least this length, m.
const SIDE_LEN: f64 = 0.3;

/// A straight wall: axis, thickness and shift of the body to the left of the axis.
struct Wall {
    a: V2,
    b: V2,
    t: f64,
    off: f64,
    z0: f64,
    z1: f64,
}

fn level(a: V3, b: V3) -> bool {
    (b.x - a.x).hypot(b.y - a.y) > 10.0 * (b.z - a.z).abs()
}

/// Distance of the axes of two parallel legs that run side by side.
fn side_by_side(p: (V3, V3), q: (V3, V3)) -> Option<f64> {
    let d = p.1 - p.0;
    let (len, e) = (d.len(), q.1 - q.0);
    if len < SIDE_LEN || e.len() < SIDE_LEN || d.normalized().dot(e.normalized()).abs() < 0.995 {
        return None;
    }
    let u = d.normalized();
    let (s, t) = ((q.0 - p.0).dot(u), (q.1 - p.0).dot(u));
    if s.max(t).min(len) - s.min(t).max(0.0) < SIDE_LEN {
        return None;
    }
    let m = q.0 - p.0;
    Some((m - u * m.dot(u)).len())
}

/// Nearest gap between the envelopes of two runs laid side by side; crossings do not count.
pub(super) fn side_gap(a: &RunSpec, b: &RunSpec) -> Option<f64> {
    let half = |s: &RunSpec| {
        let (w, h) = s.section.envelope().wh();
        w.min(h) / 2.0
    };
    let (pa, pb, r) = (a.pts(), b.pts(), half(a) + half(b));
    let mut best: Option<f64> = None;
    for p in pa.windows(2) {
        for q in pb.windows(2) {
            if let Some(d) = side_by_side((p[0], p[1]), (q[0], q[1])) {
                best = Some(best.map_or(d - r, |o| o.min(d - r)));
            }
        }
    }
    best
}

impl Model {
    /// Adds to each report what lies too close: other systems, and walls where the country says.
    pub(super) fn add_distances(&self, all: &mut [MepSystemCheck]) -> Result<(), Error> {
        let mut runs: Vec<(i64, i64, RunSpec)> = vec![];
        for s in self.mep_systems()? {
            if s.kind != SystemKind::Power {
                for id in self.mep_runs(Some(s.id))? {
                    runs.push((s.id, id, read_run(&self.db, id)?));
                }
            }
        }
        let profile = self.mep_profile()?;
        let wall_rule = profile.claim(WALL_AXIS);
        let walls = if wall_rule.is_some() { self.straight_walls()? } else { vec![] };
        for c in all {
            for (_, id, s) in runs.iter().filter(|r| r.0 == c.system) {
                for (_, other, o) in runs.iter().filter(|r| r.0 != c.system && r.1 < *id) {
                    if let Some(gap) = side_gap(s, o).filter(|g| *g < SIDE_GAP) {
                        let (run, other) = (*id, *other);
                        c.issues.push(MepIssue::RunClose { run, other, gap: gap.max(0.0) });
                    }
                }
                let Some(rule) = wall_rule else { continue };
                let bare = s.section.domain == Domain::Pipe && s.section.insulation == 0.0;
                let Some(limit) = rule.of_run(s).filter(|_| bare) else { continue };
                let near = walls.iter().filter_map(|w| w.axis_gap(&s.pts())).fold(f64::INFINITY, f64::min);
                if near * 1000.0 + 0.5 < limit {
                    c.issues.push(MepIssue::RuleFail {
                        run: *id,
                        rule: "mep.issue.rule_wall",
                        value: near * 1000.0,
                        limit,
                        cite: rule.cite(),
                    });
                }
            }
        }
        Ok(())
    }

    fn straight_walls(&self) -> Result<Vec<Wall>, Error> {
        let mut st = self.db.prepare(
            "SELECT w.ax,w.ay,w.bx,w.by,w.base_offset+l.elevation,w.height,w.offset0, \
             (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype) \
             FROM wall w JOIN level l ON l.id=w.level WHERE w.bulge=0",
        )?;
        let rows = st.query_map([], |r| {
            let t = r.get::<_, Option<f64>>(7)?.unwrap_or(0.0);
            let z0: f64 = r.get(4)?;
            Ok(Wall {
                a: v2(r.get(0)?, r.get(1)?),
                b: v2(r.get(2)?, r.get(3)?),
                t,
                off: r.get::<_, Option<f64>>(6)?.map_or(0.0, |o| o - t / 2.0),
                z0,
                z1: z0 + r.get::<_, f64>(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

impl Wall {
    /// Distance from the wall face to the axis of a level leg laid along it, outside the body.
    fn axis_gap(&self, pts: &[V3]) -> Option<f64> {
        let d = self.b - self.a;
        let len = d.len();
        if len < 1e-6 {
            return None;
        }
        let u = d * (1.0 / len);
        let local = |p: V3| {
            let m = v2(p.x, p.y) - self.a;
            (m.dot(u), u.cross(m) - self.off)
        };
        pts.windows(2)
            .filter(|w| level(w[0], w[1]) && w[0].z > self.z0 && w[0].z < self.z1)
            .filter_map(|w| {
                let (p, q) = (local(w[0]), local(w[1]));
                let along = p.0.max(q.0).min(len) - p.0.min(q.0).max(0.0);
                let gap = p.1.abs() - self.t / 2.0;
                (along > SIDE_LEN && (p.1 - q.1).abs() < 0.01 && gap > 0.0).then_some(gap)
            })
            .min_by(f64::total_cmp)
    }
}
