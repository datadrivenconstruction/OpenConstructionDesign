// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One fall for a whole branch: everything upstream of a run's outlet rises from it at the given
//! slope. The outlet stays where it is, shared points stay shared, risers keep their height.

use std::collections::{HashMap, VecDeque};

use ddc_geom::math::{v3, V3};

use super::{invalid, RunSpec, PORT_TOL, TOL};
use crate::{Error, Model};

/// What the fall changes, not yet written.
#[derive(Clone, Debug)]
pub struct MepFall {
    pub runs: Vec<(i64, RunSpec)>,
    /// The end everything falls to: it does not move.
    pub outlet: (f64, f64, f64),
    /// Legs ending on a connector with no riser there: the connector does not move, so the leg
    /// keeps another slope.
    pub odd: usize,
}

impl Model {
    /// The fall of `pct` percent for the branch run `from` belongs to: towards its lower end, or
    /// its last point when both are level; `reverse` takes the other end.
    pub fn mep_fall_plan(&self, from: i64, pct: f64, reverse: bool) -> Result<MepFall, Error> {
        if !(pct.is_finite() && pct > 0.0) {
            return invalid("slope must be positive");
        }
        let seed = self.mep_run(from)?;
        let mut runs = vec![];
        for id in self.mep_runs(Some(seed.system))? {
            let s = self.mep_run(id)?;
            if s.section.domain == seed.section.domain {
                let pts = s.pts();
                runs.push((id, s, pts));
            }
        }
        // one vertex per place
        let mut at: Vec<V3> = vec![];
        let vertex = |at: &mut Vec<V3>, p: V3| {
            at.iter().position(|q| (*q - p).len() < TOL).unwrap_or_else(|| {
                at.push(p);
                at.len() - 1
            })
        };
        let ids: Vec<Vec<usize>> = runs.iter().map(|r| r.2.iter().map(|&p| vertex(&mut at, p)).collect()).collect();
        // segments, cut where another run taps into them: (a, b, the segment they are part of)
        let mut edges: Vec<(usize, usize, (usize, usize))> = vec![];
        for (r, v) in ids.iter().enumerate() {
            for (k, w) in v.windows(2).enumerate() {
                let (a, b) = (at[w[0]], at[w[1]]);
                let d = b - a;
                if d.len() < TOL {
                    continue;
                }
                let mut on: Vec<(f64, usize)> = ids
                    .iter()
                    .flat_map(|o| [o[0], o[o.len() - 1]])
                    .filter(|&n| n != w[0] && n != w[1])
                    .filter_map(|n| {
                        let t = (at[n] - a).dot(d) / d.dot(d);
                        (t > 0.0 && t < 1.0 && (a + d * t - at[n]).len() < TOL).then_some((t, n))
                    })
                    .collect();
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                on.dedup_by_key(|x| x.1);
                let chain: Vec<usize> = std::iter::once(w[0]).chain(on.iter().map(|x| x.1)).chain([w[1]]).collect();
                edges.extend(chain.windows(2).map(|c| (c[0], c[1], (r, k))));
            }
        }
        let Some(r0) = runs.iter().position(|r| r.0 == from) else { return invalid(format!("no such run {from}")) };
        let (first, last) = (ids[r0][0], ids[r0][ids[r0].len() - 1]);
        let low = if at[first].z < at[last].z - TOL { first } else { last };
        let outlet = if reverse { first + last - low } else { low };
        let mut touching: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, e) in edges.iter().enumerate() {
            touching.entry(e.0).or_default().push(i);
            touching.entry(e.1).or_default().push(i);
        }
        let ports = self.component_ports(None)?;
        let on_port = |p: V3| ports.iter().any(|q| (v3(q.at.0, q.at.1, q.at.2) - p).len() < PORT_TOL);
        let mut z: Vec<Option<f64>> = vec![None; at.len()];
        z[outlet] = Some(at[outlet].z);
        let mut used = vec![false; edges.len()];
        let mut odd = 0;
        // from the outlet only along the run itself: what lies beyond the outlet stays
        let mut todo: VecDeque<usize> = VecDeque::from([outlet]);
        let mut start = true;
        while let Some(u) = todo.pop_front() {
            for &i in touching.get(&u).into_iter().flatten() {
                let (a, b, (r, k)) = edges[i];
                if used[i] || (start && r != r0) {
                    continue;
                }
                used[i] = true;
                let v = if a == u { b } else { a };
                if z[v].is_some() {
                    return invalid("mep.err.fall_loop");
                }
                // a segment tapped into is entered at one of its ends, or it would bend
                let whole = (ids[r][k], ids[r][k + 1]);
                let inside = u != whole.0 && u != whole.1;
                if inside && !edges.iter().enumerate().any(|(j, e)| used[j] && j != i && e.2 == (r, k)) {
                    return invalid("mep.err.fall_tap");
                }
                let plan = (at[v].x - at[u].x).hypot(at[v].y - at[u].y);
                let up = z[u].unwrap_or(at[u].z);
                let mut new = if plan < TOL { up + at[v].z - at[u].z } else { up + plan * pct / 100.0 };
                let leaf = touching[&v].len() == 1;
                if leaf && on_port(at[v]) {
                    if plan >= TOL && (new - at[v].z).abs() > 1e-3 {
                        odd += 1;
                    }
                    new = at[v].z;
                }
                z[v] = Some(new);
                todo.push_back(v);
            }
            start = false;
        }
        let mut out = vec![];
        for ((id, s, pts), v) in runs.iter().zip(&ids) {
            let points: Vec<(f64, f64, f64)> =
                pts.iter().zip(v).map(|(p, &n)| (p.x, p.y, z[n].unwrap_or(p.z))).collect();
            if points.iter().zip(pts).any(|(a, b)| (a.2 - b.z).abs() > 1e-6) {
                let mut s = s.clone();
                (s.points, s.slope) = (points, 0.0);
                out.push((*id, s));
            }
        }
        let o = at[outlet];
        Ok(MepFall { runs: out, outlet: (o.x, o.y, o.z), odd })
    }

    /// Writes the fall in one undo step; nothing changes when the network has no room for it.
    pub fn mep_apply_fall(&mut self, fall: &MepFall) -> Result<usize, Error> {
        let Some(system) = fall.runs.first().map(|r| r.1.system) else { return Ok(0) };
        let was_ok = self.net_builds(system);
        self.mep_group("mep_run_edit", |m| {
            for (id, s) in &fall.runs {
                m.update_mep_run(*id, s)?;
            }
            m.mep_valid(system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))
        })?;
        Ok(fall.runs.len())
    }
}

#[cfg(test)]
mod tests {
    use ddc_geom::mep::{PipeMaterial, SystemKind};

    use crate::{Model, RunSpec};

    #[test]
    fn a_branch_falls_to_its_outlet_and_stays_joined_in_one_step() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let sys = m.add_mep_system("SAN", SystemKind::Sanitary).unwrap();
        let mut pipe = |a: (f64, f64, f64), b: (f64, f64, f64)| {
            let s = RunSpec::pipe(sys, level, PipeMaterial::Steel, 100, vec![a, b]).unwrap();
            m.add_mep_run(&s).unwrap()
        };
        let main = pipe((10.0, 0.0, 2.0), (0.0, 0.0, 2.0));
        let tap = pipe((4.0, 3.0, 2.0), (4.0, 0.0, 2.0));
        let fall = m.mep_fall_plan(main, 2.0, false).unwrap();
        assert_eq!((fall.outlet, fall.odd), ((0.0, 0.0, 2.0), 0));
        assert_eq!(m.mep_apply_fall(&fall).unwrap(), 2);
        let z = |m: &Model, id: i64, k: usize| m.mep_run(id).unwrap().points[k].2;
        assert!((z(&m, main, 0) - 2.2).abs() < 1e-9 && (z(&m, main, 1) - 2.0).abs() < 1e-9);
        assert!((z(&m, tap, 1) - 2.08).abs() < 1e-9, "on the main where it taps in");
        assert!((z(&m, tap, 0) - 2.14).abs() < 1e-9);
        assert!(m.mep_network(Some(sys)).unwrap().open_ends.len() == 3);
        m.undo().unwrap();
        assert_eq!((z(&m, main, 0), z(&m, tap, 0)), (2.0, 2.0), "one step");
    }
}
