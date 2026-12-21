// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! New heights of a drain and of the drains that join it: from the outlet upward, plan and outlet
//! untouched. Upright legs take up the height, so the upper end stays where it is when they can.

use ddc_geom::pm::Pm;
use std::collections::{HashMap, HashSet};

use ddc_geom::math::V3;

use super::manual::same_net;
use super::{nearest_on, p3, MepNetwork, RunSpec, PORT_TOL, TOL};

pub(super) const UNSAFE: &str = "mep.err.repair";
pub(super) const NO_HEIGHT: &str = "mep.err.repair_height";
pub(super) const CLIMBS: &str = "mep.err.repair_climb";

/// An end this close to a connector belongs to it, even when it stops just short of it, m.
const NEAR_PORT: f64 = 0.1;
/// A leg steeper than this is meant to be steep: its drop is kept.
const MEANT_STEEP: f64 = 0.1;
/// Shortest upright piece between two points of a run, m.
const MIN_UPRIGHT: f64 = 0.01;

/// One way to lay the heights.
#[derive(Clone, Copy)]
pub(super) struct Way {
    /// The upper end may rise; only of the run to repair.
    lift: bool,
    /// A stretch between uprights keeps its top, else its low point.
    keep_top: bool,
    /// Every level leg gets the same fall, else a leg that falls more keeps its own.
    even: bool,
}

pub(super) const WAYS: [Way; 5] = [
    Way { lift: false, keep_top: false, even: false },
    Way { lift: false, keep_top: true, even: false },
    Way { lift: false, keep_top: false, even: true },
    Way { lift: false, keep_top: true, even: true },
    Way { lift: true, keep_top: false, even: false },
];

/// Legs between two uprights: they move up and down together.
struct Stretch {
    low: f64,
    top: f64,
    rise: f64,
    points: usize,
}

/// Path `p` (outlet first) with at least `pct` of fall, its outlet at height `z0`. `elbow` is the
/// length one elbow takes off an upright.
fn resloped(p: &[V3], z0: f64, pct: f64, elbow: f64, way: Way) -> Result<Vec<V3>, &'static str> {
    let mut st = vec![Stretch { low: p[0].z, top: p[0].z, rise: 0.0, points: 1 }];
    let mut at = vec![(0usize, 0.0)];
    for w in p.windows(2) {
        let (plan, dz) = ((w[1].x - w[0].x).hypot_p(w[1].y - w[0].y), w[1].z - w[0].z);
        if plan < TOL {
            if dz < 0.0 {
                return Err(CLIMBS);
            }
            st.push(Stretch { low: w[1].z, top: w[1].z, rise: 0.0, points: 1 });
            at.push((st.len() - 1, 0.0));
            continue;
        }
        let least = plan * pct / 100.0;
        let up = match dz / plan {
            t if t < -MEANT_STEEP => return Err(CLIMBS),
            t if t > MEANT_STEEP => dz,
            _ if way.even => least,
            _ => dz.max(least),
        };
        let k = st.len() - 1;
        st[k].rise += up;
        st[k].top = w[1].z;
        st[k].points += 1;
        at.push((k, st[k].rise));
    }
    let n = st.len();
    let end = p[p.len() - 1].z;
    let gap: Vec<f64> = (0..n - 1)
        .map(|k| {
            let bends = [k, k + 1].iter().filter(|&&i| st[i].points > 1).count();
            (bends as f64 * elbow).max(MIN_UPRIGHT).min((st[k + 1].low - st[k].top).max(0.0))
        })
        .collect();
    let mut high = vec![f64::INFINITY; n];
    if !way.lift {
        high[n - 1] = end - st[n - 1].rise;
    }
    for k in (0..n - 1).rev() {
        high[k] = high[k + 1] - gap[k] - st[k].rise;
    }
    if z0 > high[0] + 1e-9 {
        return Err(NO_HEIGHT);
    }
    if n == 1 && !way.lift && high[0] - z0 > 1e-6 {
        // both ends fixed and height to spare: the legs share it
        let (mut a, mut b) = (pct, 100.0);
        for _ in 0..50 {
            let m = (a + b) / 2.0;
            match resloped(p, z0, m, elbow, Way { lift: true, ..way }) {
                Ok(q) if q[q.len() - 1].z <= end => a = m,
                _ => b = m,
            }
        }
        let mut q = resloped(p, z0, a, elbow, Way { lift: true, ..way })?;
        let last = q.len() - 1;
        if end - q[last].z > TOL {
            return Err(UNSAFE);
        }
        q[last].z = end;
        return Ok(q);
    }
    let mut base = vec![z0];
    for k in 1..n {
        let lo = base[k - 1] + st[k - 1].rise + gap[k - 1];
        let want = if way.keep_top { st[k].top - st[k].rise } else { st[k].low };
        let fixed = k == n - 1 && !way.lift;
        base.push(if fixed { high[k] } else { want.min(high[k]).max(lo) });
    }
    let mut out = p.to_vec();
    for (q, (k, h)) in out.iter_mut().zip(at) {
        q.z = base[k] + h;
    }
    if !way.lift {
        out[p.len() - 1].z = end;
    }
    Ok(out)
}

/// The end (0 first, 1 last) each run drains to: the one on the way to the lowest point of its
/// part of the network. `None`: the water leaves the run between its ends.
pub(super) fn outlets(net: &MepNetwork, area: &dyn Fn(i64) -> f64) -> HashMap<i64, Option<u8>> {
    let n = net.nodes.len();
    let mut adj: Vec<Vec<(i64, usize)>> = vec![vec![]; n];
    for &(r, a, b) in &net.edges {
        adj[a].push((r, b));
        adj[b].push((r, a));
    }
    let mm = |k: usize| (net.nodes[k].at.2 * 1000.0).round();
    let wide = |k: usize| net.nodes[k].arms.iter().map(|a| area(a.0)).fold(0.0, f64::max);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        mm(a).total_cmp(&mm(b)).then(wide(b).total_cmp(&wide(a))).then(b.cmp(&a))
    });
    let (mut seen, mut out) = (vec![false; n], HashMap::new());
    for root in order {
        if std::mem::replace(&mut seen[root], true) {
            continue;
        }
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(u) = queue.pop_front() {
            for &(r, w) in &adj[u] {
                out.entry(r).or_insert_with(|| {
                    let arm = net.nodes[u].arms.iter().find(|a| a.0 == r && a.1 < 2);
                    arm.map(|a| a.1)
                });
                if !std::mem::replace(&mut seen[w], true) {
                    queue.push_back(w);
                }
            }
        }
    }
    out
}

/// What the new heights of a drain are found from.
pub(super) struct Drains<'a> {
    /// Every run of the model.
    pub runs: Vec<(i64, RunSpec)>,
    pub outlet: HashMap<i64, Option<u8>>,
    /// Connectors of the model.
    pub ports: Vec<V3>,
    /// Least fall of a run, percent.
    pub pct: &'a dyn Fn(&RunSpec) -> f64,
}

impl Drains<'_> {
    /// `run` and the drains that must follow it. `z0` is the new height of its outlet.
    pub(super) fn lay(
        &self,
        run: i64,
        z0: Option<f64>,
        way: Way,
        seen: &mut HashSet<i64>,
        out: &mut Vec<(i64, RunSpec)>,
    ) -> Result<(), &'static str> {
        let Some(s) = self.runs.iter().find(|r| r.0 == run).map(|r| &r.1) else {
            return Err(UNSAFE);
        };
        let Some(&Some(end)) = self.outlet.get(&run) else { return Err(UNSAFE) };
        if !seen.insert(run) {
            return Err(UNSAFE);
        }
        let mut old = s.pts();
        if end == 1 {
            old.reverse();
        }
        let top = old[old.len() - 1];
        if way.lift && self.ports.iter().any(|q| (*q - top).len() < NEAR_PORT) {
            return Err(NO_HEIGHT);
        }
        let z0 = z0.unwrap_or(old[0].z);
        let new = resloped(&old, z0, (self.pct)(s), s.radius(false), way)?;
        self.upstream(run, s, &old, &new, seen, out)?;
        let mut t = RunSpec { slope: 0.0, ..s.clone() };
        t.points = new.into_iter().map(p3).collect();
        if end == 1 {
            t.points.reverse();
        }
        out.push((run, t));
        Ok(())
    }

    /// The runs whose ends lie on the path `old` follow it to `new`.
    fn upstream(
        &self,
        run: i64,
        s: &RunSpec,
        old: &[V3],
        new: &[V3],
        seen: &mut HashSet<i64>,
        out: &mut Vec<(i64, RunSpec)>,
    ) -> Result<(), &'static str> {
        let last = old.len() - 1;
        for (o, os) in self.runs.iter().filter(|r| r.0 != run) {
            if !same_net(os.section.domain, s.section.domain) {
                continue;
            }
            let op = os.pts();
            let ends = [op[0], op[op.len() - 1]];
            for (e, q) in ends.into_iter().enumerate() {
                let (_, k, d) = nearest_on(old, q);
                // what meets the outlet was moved with it already
                if d >= PORT_TOL || (q - old[0]).len() < PORT_TOL {
                    continue;
                }
                let (a, b) = (old[k], old[k + 1]);
                let up = if (b.x - a.x).hypot_p(b.y - a.y) < TOL && q.z > a.z + TOL && q.z < b.z - TOL {
                    // on an upright: it stays while the upright still passes it
                    if q.z < new[k].z || q.z > new[k + 1].z {
                        return Err(UNSAFE);
                    }
                    0.0
                } else {
                    let leg = b - a;
                    let t = ((q - a).dot(leg) / leg.dot(leg)).clamp(0.0, 1.0);
                    let (was, now) = (a + leg * t, new[k] + (new[k + 1] - new[k]) * t);
                    now.z - was.z
                };
                if up.abs() < 1e-4 {
                    continue;
                }
                let drains_here = os.system == s.system && self.outlet.get(o) == Some(&Some(e as u8));
                if !drains_here {
                    return Err(UNSAFE);
                }
                self.follow(*o, q.z + up, seen, out)?;
            }
            // the upper end on the middle of another run cannot leave it
            let inside = nearest_on(&op, old[last]).2 < PORT_TOL
                && ends.iter().all(|q| (*q - old[last]).len() >= PORT_TOL);
            if inside && (new[last] - old[last]).len() > 1e-4 {
                return Err(UNSAFE);
            }
        }
        Ok(())
    }

    /// A drain whose outlet moves to height `z`: the first way that has the height. Nobody asked to
    /// repair it, so its upper end stays, free or not.
    fn follow(
        &self,
        run: i64,
        z: f64,
        seen: &mut HashSet<i64>,
        out: &mut Vec<(i64, RunSpec)>,
    ) -> Result<(), &'static str> {
        let mut why = UNSAFE;
        for way in WAYS.into_iter().filter(|w| !w.lift) {
            let (mut s, mut o) = (seen.clone(), out.clone());
            match self.lay(run, Some(z), way, &mut s, &mut o) {
                Ok(()) => {
                    (*seen, *out) = (s, o);
                    return Ok(());
                }
                Err(e) => why = e,
            }
        }
        Err(why)
    }
}
