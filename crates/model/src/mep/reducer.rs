// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The change of size where a run meets a connector. The check names it; on request a short run
//! of the connector's size is put in, which the network joins to the run with a transition.

use ddc_geom::math::{v3, V3};
use ddc_geom::mep::{self, Domain, Shape};

use super::manual::same_net;
use super::{invalid, RunSpec, WorldPort, PORT_TOL};
use crate::{Error, Model};

/// Sizes closer than this are one size.
const SAME: f64 = 1e-3;

/// The run at the size of the connector; None: the sizes agree or cannot be compared.
fn at_port(s: &RunSpec, p: &WorldPort) -> Option<RunSpec> {
    let mut q = s.clone();
    if !(p.size > 0.0) {
        return None;
    }
    let eq = |x: f64, y: f64| (x - y).abs() < SAME;
    match s.section.domain {
        Domain::Duct => {
            q.section.shape = match p.height {
                Some(h) => Shape::Rect { w: p.size, h },
                None => Shape::Round { d: p.size },
            };
            let round = |x: Shape| matches!(x, Shape::Round { .. });
            let ((a, b), (c, d)) = (s.section.shape.wh(), q.section.shape.wh());
            // a rectangle turned a quarter is the same size
            let fits = eq(a, c) && eq(b, d) || eq(a, d) && eq(b, c);
            (!(round(s.section.shape) == round(q.section.shape) && fits)).then_some(q)
        }
        Domain::Pipe => {
            let mm = (p.size * 1000.0).round() as u32;
            let size = s.material?.sizes().into_iter().find(|x| x.dn >= mm)?;
            if eq(s.section.shape.wh().0, size.od) {
                return None;
            }
            q.section.shape = Shape::Round { d: size.od };
            q.section.wall = size.wall;
            q.dn = Some(size.dn);
            Some(q)
        }
        // a tray or conduit takes the size of a connector of its own kind only
        Domain::CableTray => {
            let (w, h) = (p.size, p.height?);
            let (a, b) = s.section.shape.wh();
            q.section.shape = Shape::Rect { w, h };
            (p.domain == Domain::CableTray && !(eq(a, w) && eq(b, h))).then_some(q)
        }
        Domain::Conduit => {
            q.section.shape = Shape::Round { d: p.size };
            let own = p.domain == Domain::Conduit && p.height.is_none();
            (own && !eq(s.section.shape.wh().0, p.size)).then_some(q)
        }
    }
}

/// Whether run `id` is the short piece a reducer put between a connector and the rest of the
/// run: it is the connector's size, and sizing it by flow would bring the change of size back.
pub(super) fn connector_piece(id: i64, s: &RunSpec, ports: &[WorldPort], runs: &[(i64, RunSpec)]) -> bool {
    let pts = s.pts();
    if pts.len() != 2 {
        return false;
    }
    let near = |a: V3, b: V3| (a - b).len() < PORT_TOL;
    (0..2).any(|end| {
        let (p, joint) = (pts[end], pts[1 - end]);
        let port = ports.iter().find(|q| near(v3(q.at.0, q.at.1, q.at.2), p) && same_net(q.domain, s.section.domain));
        port.is_some_and(|q| at_port(s, q).is_none())
            && runs.iter().filter(|o| o.0 != id).any(|o| {
                let ends = o.1.pts();
                let touches = [ends.first(), ends.last()].into_iter().flatten().any(|e| near(*e, joint));
                let l = mep::transition_length(&s.section, &o.1.section);
                touches && o.1.section.shape != s.section.shape && (joint - p).len() <= l + SAME
            })
    })
}

impl Model {
    /// None: the sizes agree at end `end` of run `id`, or it meets no connector. Some(None): they
    /// differ and the last leg is too short for a reducer. Else the connector-sized piece and the
    /// shortened run.
    #[allow(clippy::type_complexity)]
    pub(super) fn mep_reducer_due(
        &self,
        ports: &[WorldPort],
        id: i64,
        end: u8,
    ) -> Result<Option<Option<(RunSpec, RunSpec)>>, Error> {
        let s = self.mep_run(id)?;
        let mut pts: Vec<V3> = s.pts();
        let n = pts.len();
        if n < 2 || end > 1 {
            return Ok(None);
        }
        let (at, next) = if end == 0 { (0, 1) } else { (n - 1, n - 2) };
        let p = pts[at];
        let port = ports.iter().find(|q| {
            (v3(q.at.0, q.at.1, q.at.2) - p).len() < PORT_TOL && same_net(q.domain, s.section.domain)
        });
        let Some(q) = port.and_then(|port| at_port(&s, port)) else { return Ok(None) };
        let l = mep::transition_length(&q.section, &s.section);
        let leg = (pts[next] - p).len();
        if leg < 2.0 * l {
            return Ok(Some(None));
        }
        let joint = p + (pts[next] - p) * (l / leg);
        pts[at] = joint;
        let point = |v: V3| (v.x, v.y, v.z);
        let mut piece = q;
        piece.points = vec![point(p), point(joint)];
        let mut rest = s.clone();
        rest.points = pts.into_iter().map(point).collect();
        (piece.slope, rest.slope, piece.caps) = (0.0, 0.0, (false, false));
        Ok(Some(Some((piece, rest))))
    }

    /// Puts the reducer in at that end of the run, in one undo step. The piece is an ordinary run
    /// with the properties of the run it was cut off.
    pub fn mep_add_reducer(&mut self, id: i64, end: u8) -> Result<(), Error> {
        let ports = self.component_ports(None)?;
        let Some(Some((piece, rest))) = self.mep_reducer_due(&ports, id, end)? else {
            return invalid("mep.err.no_room");
        };
        let was_ok = self.net_builds(rest.system);
        self.mep_group("mep_run_edit", |m| {
            m.update_mep_run(id, &rest)?;
            let new = m.add_mep_run(&piece)?;
            m.mep_share_cut(id, new, end == 0)?;
            m.mep_valid(rest.system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))
        })
    }
}

#[cfg(test)]
#[path = "reducer_tests.rs"]
mod tests;
