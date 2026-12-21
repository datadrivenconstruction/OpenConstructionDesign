// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction of a run end leg and stretching an end by a distance, and cable pieces that stay on
//! the connectors they start at. The length itself is `edit::with_length`. Model methods write
//! through `mep_edit_run`, so connected runs follow and one edit is one undo step.

use ddc_geom::pm::Pm;
use super::*;

fn refuse<T>(key: &str) -> Result<T, Error> {
    Err(Error::Invalid(key.into()))
}

/// The axis as V3, the wanted end last: edits then always work on the last leg.
fn oriented(s: &RunSpec, at_start: bool) -> Vec<V3> {
    let mut p: Vec<V3> = s.points.iter().map(|&(x, y, z)| v3(x, y, z)).collect();
    if at_start {
        p.reverse();
    }
    p
}

/// Heading of the end leg in plan, radians counter-clockwise from +x, seen from the run into the
/// end; None when the leg is vertical or the run has no leg.
pub fn end_heading(s: &RunSpec, at_start: bool) -> Option<f64> {
    let q = oriented(s, at_start);
    let n = q.len();
    if n < 2 {
        return None;
    }
    let d = q[n - 1] - q[n - 2];
    (d.x.hypot_p(d.y) > TOL).then(|| d.y.atan2_p(d.x))
}

/// The run with its end leg turned in plan to heading `rad`; the leg keeps its plan length and
/// its rise, so the fall stays.
pub fn with_end_heading(s: &RunSpec, rad: f64, at_start: bool) -> Result<RunSpec, Error> {
    if !rad.is_finite() {
        return refuse("mep.err.angle_bad");
    }
    let mut q = oriented(s, at_start);
    let n = q.len();
    if n < 2 {
        return refuse("mep.err.angle_bad");
    }
    let d = q[n - 1] - q[n - 2];
    let plan = d.x.hypot_p(d.y);
    if plan <= TOL {
        return refuse("mep.err.angle_vertical");
    }
    q[n - 1] = v3(q[n - 2].x + plan * rad.cos_p(), q[n - 2].y + plan * rad.sin_p(), q[n - 1].z);
    if at_start {
        q.reverse();
    }
    let mut r = s.clone();
    r.points = q.into_iter().map(p3).collect();
    Ok(r)
}

impl Model {
    /// Turns the last leg of run `id` to plan heading `rad`; runs joined to its end follow, an end
    /// on a device connector refuses.
    pub fn mep_set_heading(&mut self, id: i64, rad: f64) -> Result<(), Error> {
        let s = self.mep_run(id)?;
        self.mep_edit_run(id, &with_end_heading(&s, rad, false)?)
    }

    /// Stretches (`delta` > 0) or shortens one end of run `id` along its end leg: the grip drag.
    pub fn mep_stretch_end(&mut self, id: i64, at_start: bool, delta: f64) -> Result<(), Error> {
        let len = run_axis_length(&self.mep_run(id)?);
        self.mep_set_length(id, if at_start { 0 } else { 1 }, len + delta)
    }

    /// Cable pieces that start or end where a device connector was follow it to the new place,
    /// in the caller's journal record. Nothing is written when no piece touches an old place.
    pub(super) fn follow_traces(&mut self, moves: &[(V3, V3)]) -> Result<(), Error> {
        if moves.is_empty() {
            return Ok(());
        }
        let rows: Vec<(i64, i64, String)> = {
            let mut st = self.db.prepare("SELECT id,circuit,points FROM elec_cable")?;
            let r = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
            r.collect::<Result<_, _>>()?
        };
        let mut changed: Vec<(i64, i64, String)> = vec![];
        for (id, circuit, text) in rows {
            let Some(mut pts) = parse_points(&text) else { continue };
            let mut hit = false;
            for p in pts.iter_mut() {
                if let Some((_, to)) = moves.iter().find(|(from, _)| (v3(p.0, p.1, p.2) - *from).len() < PORT_TOL) {
                    *p = p3(*to);
                    hit = true;
                }
            }
            if hit {
                changed.push((id, circuit, points_text(&pts)));
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let first = changed[0].1;
        self.op("trace_follow", |db| {
            let mut inv = Inv::default();
            let mut seen: Vec<i64> = vec![];
            for (id, circuit, text) in &changed {
                if !seen.contains(circuit) {
                    seen.push(*circuit);
                    inv = Inv::default().restore(db, "elec_cable", "circuit", *circuit)?.then(inv);
                }
                db.execute("UPDATE elec_cable SET points=?1 WHERE id=?2", params![text, id])?;
            }
            Ok(((), first, inv))
        })
    }
}
