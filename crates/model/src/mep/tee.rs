// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tees on hand-drawn runs. A run end that lies on the middle of another run of the same
//! system cuts that run into two at the point: the three runs then end at one node and the
//! network puts a tee there (sized by the main, branch size in its label). Drawing, routing,
//! AI creation and end edits all go through here, in the caller's journal record. Only pipes
//! and ducts get tees; a tap that cannot be cut (no room for the fitting) stays a plain
//! geometric tap, as before.

use ddc_geom::math::V3;
use ddc_geom::mep::{apply_slope, Domain};
use rusqlite::OptionalExtension;

use super::follow::move_end;
use super::{invalid, nearest_on, p3, read_run, RunSpec, TOL};
use crate::{Error, Model};

/// How far a picked end may lie from the axis it names and still be moved onto it, m.
const REACH: f64 = 1.0;

fn tees(d: Domain) -> bool {
    matches!(d, Domain::Pipe | Domain::Duct)
}

/// One part of a run cut at the point `q` (on link `k`): its stored points carry the fall, and
/// the slope value stays only where it reproduces them.
fn part(s: &RunSpec, pts: Vec<V3>, caps: (bool, bool)) -> RunSpec {
    let keep = s.slope != 0.0
        && apply_slope(&pts, s.slope)
            .iter()
            .zip(&pts)
            .all(|(a, b)| (*a - *b).len() < 1e-6);
    RunSpec {
        points: pts.into_iter().map(p3).collect(),
        slope: if keep { s.slope } else { 0.0 },
        caps,
        ..s.clone()
    }
}

/// Both parts of `s` cut at `q` on link `k`; a cut on a vertex needs no new point.
fn cut(s: &RunSpec, k: usize, q: V3) -> (RunSpec, RunSpec) {
    let pts = s.pts();
    let (a, b) = if (q - pts[k]).len() < TOL {
        (pts[..=k].to_vec(), pts[k..].to_vec())
    } else if (q - pts[k + 1]).len() < TOL {
        (pts[..=k + 1].to_vec(), pts[k + 1..].to_vec())
    } else {
        let mut a = pts[..=k].to_vec();
        a.push(q);
        let mut b = vec![q];
        b.extend_from_slice(&pts[k + 1..]);
        (a, b)
    };
    (part(s, a, (s.caps.0, false)), part(s, b, (false, s.caps.1)))
}

impl Model {
    /// A run that is a device's connection route belongs to that device's port.
    fn is_device_route(&self, run: i64) -> Result<bool, Error> {
        Ok(self
            .db
            .query_row("SELECT id FROM mep_port WHERE stub=?1 LIMIT 1", [run], |r| r.get::<_, i64>(0))
            .optional()?
            .is_some())
    }

    /// The run of the same system and kind whose middle the point `e` lies on: (run, link,
    /// point). An end of that run (or a point near it) is a plain join, not a tap.
    fn tap_of(
        &self,
        run: i64,
        s: &RunSpec,
        e: V3,
        only: Option<i64>,
    ) -> Result<Option<(i64, usize, V3)>, Error> {
        let mut best: Option<(f64, (i64, usize, V3))> = None;
        for oid in self.mep_runs(Some(s.system))? {
            if oid == run || only.is_some_and(|t| t != oid) {
                continue;
            }
            let o = read_run(&self.db, oid)?;
            if o.section.domain != s.section.domain || o.points.len() < 2 {
                continue;
            }
            let op = o.pts();
            let (q, k, d) = nearest_on(&op, e);
            let near_end = (q - op[0]).len() < TOL || (q - op[op.len() - 1]).len() < TOL;
            if d < TOL && !near_end && best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((d, (oid, k, q)));
            }
        }
        match best {
            Some((_, hit)) if !self.is_device_route(hit.0)? => Ok(Some(hit)),
            _ => Ok(None),
        }
    }

    /// Cuts run `id` at `q` (link `k`): the first part keeps the id, the second is returned.
    fn cut_run(&mut self, id: i64, k: usize, q: V3) -> Result<i64, Error> {
        let (a, b) = cut(&read_run(&self.db, id)?, k, q);
        self.update_mep_run(id, &a)?;
        self.add_mep_run(&b)
    }

    /// Tees for the chosen ends of `run`: each end on the middle of another run of the system
    /// cuts that run there. Returns the second parts made. A cut the network has no room for
    /// is left out (the end stays a plain tap).
    pub(super) fn mep_tee_ends(&mut self, run: i64, ends: [bool; 2]) -> Result<Vec<i64>, Error> {
        let mut made = vec![];
        for (end, on) in ends.into_iter().enumerate() {
            let s = read_run(&self.db, run)?;
            if !on || !tees(s.section.domain) {
                continue;
            }
            let pts = s.pts();
            let e = if end == 0 { pts[0] } else { pts[pts.len() - 1] };
            let Some((oid, k, q)) = self.tap_of(run, &s, e, None)? else {
                continue;
            };
            let made_one = self.mep_group("mep_tee", |m| {
                let was_ok = m.net_builds(s.system);
                let id = m.cut_run(oid, k, q)?;
                m.mep_valid(s.system, was_ok)
                    .map_err(|_| Error::Invalid("mep.err.no_room".into()))?;
                Ok(id)
            });
            made.extend(made_one);
        }
        Ok(made)
    }

    /// Adds a run; its ends that lie on the middle of another run of the system make tees. One
    /// journal record. The AI creates runs through this too.
    pub fn mep_add_run(&mut self, s: &RunSpec) -> Result<i64, Error> {
        self.mep_group("mep_run_add", |m| {
            let id = m.add_mep_run(s)?;
            m.mep_tee_ends(id, [true, true])?;
            Ok(id)
        })
    }

    /// Joins end `end` of `run` to the middle of run `target` with a tee: the end moves onto
    /// the target's axis (within 1 m), the target is cut there. Refused for another system or
    /// kind, a device route, a cut at an end of the target and when the network has no room
    /// for the fitting. Returns the second part of the target. One undo step.
    pub fn mep_tee(&mut self, run: i64, end: u8, target: i64) -> Result<i64, Error> {
        if end > 1 || run == target {
            return invalid("mep.err.tee_self");
        }
        let s = read_run(&self.db, run)?;
        let o = read_run(&self.db, target)?;
        if o.system != s.system {
            return invalid("mep.err.tee_system");
        }
        if o.section.domain != s.section.domain || !tees(s.section.domain) {
            return invalid("mep.err.tee_domain");
        }
        if self.is_device_route(target)? {
            return invalid("mep.err.cut_device");
        }
        let pts = s.pts();
        let e = if end == 0 { pts[0] } else { pts[pts.len() - 1] };
        let (q, _, d) = nearest_on(&o.pts(), e);
        let op = o.pts();
        if (q - op[0]).len() < TOL || (q - op[op.len() - 1]).len() < TOL {
            return invalid("mep.err.cut_ends");
        }
        if d > REACH {
            return invalid("mep.err.tee_far");
        }
        self.mep_group("mep_tee", |m| {
            let was_ok = m.net_builds(s.system);
            if d >= TOL {
                let mut path = pts.clone();
                if end == 1 {
                    path.reverse();
                }
                let mut np = move_end(&path, q, true)?;
                if end == 1 {
                    np.reverse();
                }
                // the end sits at the target's height: a fall of its own is in the points now
                let moved = RunSpec { points: np.into_iter().map(p3).collect(), slope: 0.0, ..s.clone() };
                m.edit_run(run, &moved, false)?;
            }
            let s2 = read_run(&m.db, run)?;
            let p2 = s2.pts();
            let e2 = if end == 0 { p2[0] } else { p2[p2.len() - 1] };
            let (oid, k, q) = m
                .tap_of(run, &s2, e2, Some(target))?
                .ok_or_else(|| Error::Invalid("mep.err.cut_ends".into()))?;
            let id = m.cut_run(oid, k, q)?;
            m.mep_valid(s.system, was_ok)
                .map_err(|_| Error::Invalid("mep.err.no_room".into()))?;
            Ok(id)
        })
    }
}
