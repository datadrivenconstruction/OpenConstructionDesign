// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The services and the fire protection of a project without some of its devices: what served
//! those alone is left out, back to where a run still leads to another device; the rest stays
//! as designed.

use std::collections::{BTreeSet, HashMap};

use ddc_geom::math::{v3, V3};

use super::svc::{self, PORT_TOL, TOL};
use super::{GFireLink, GFireRun, GProject, GRun, SvcSys};

/// A device by storey and fixture index.
pub type DeviceAt = (usize, usize);

pub struct WithoutDevices {
    pub project: GProject,
    /// Circuits left out, by way and name, each with the device it went with: its board, or the
    /// first of its devices when none is left.
    pub circuits: Vec<(DeviceAt, String)>,
    /// Systems where a run could not be cut back: it keeps its length and ends capped.
    pub capped: Vec<SvcSys>,
}

/// `p` without the devices `gone`; its storeys and their fixtures stay, so indices hold.
pub fn without_devices(p: &GProject, gone: &BTreeSet<DeviceAt>) -> WithoutDevices {
    let mut q = p.clone();
    let mut capped = vec![];
    let at = |l: DeviceAt, c: &str| svc::port_world(p, l.0, l.1, c).map(|c| v3(c.at.0, c.at.1, c.at.2));
    for sys in [SvcSys::Cold, SvcSys::Hot, SvcSys::Sanitary, SvcSys::Power] {
        let (mut lost, mut live) = (vec![], vec![]);
        for l in p.services.links.iter().filter(|l| l.sys == sys) {
            let d = (l.storey, l.fixture);
            let ports = if gone.contains(&d) { &mut lost } else { &mut live };
            ports.extend(at(d, l.connector));
        }
        let runs = if sys == SvcSys::Power { &mut q.services.elec } else { &mut q.services.water };
        if cut_back(runs, |r| r, |_, r| r, sys, &lost, &live) {
            capped.push(sys);
        }
    }
    let mut fire = |runs: &mut Vec<GFireRun>, links: &mut Vec<GFireLink>| {
        let (mut lost, mut live) = (vec![], vec![]);
        for l in links.iter() {
            let d = (l.storey, l.fixture);
            let ports = if gone.contains(&d) { &mut lost } else { &mut live };
            ports.extend(at(d, l.connector));
        }
        if cut_back(runs, |r| &r.run, |r, run| GFireRun { run, ..r.clone() }, SvcSys::Fire, &lost, &live) {
            capped.push(SvcSys::Fire);
        }
        links.retain(|l| !gone.contains(&(l.storey, l.fixture)));
    };
    fire(&mut q.fire.runs, &mut q.fire.links);
    for s in &mut q.fire.standpipes {
        fire(&mut s.runs, &mut s.links);
    }
    let sv = &mut q.services;
    sv.links.retain(|l| !gone.contains(&(l.storey, l.fixture)));
    let mut circuits = vec![];
    let mut now: HashMap<usize, usize> = HashMap::new();
    for (i, mut c) in std::mem::take(&mut sv.circuits).into_iter().enumerate() {
        let first = c.devices.first().map(|d| (d.0, d.1));
        c.devices.retain(|d| !gone.contains(&(d.0, d.1)));
        let with = if gone.contains(&c.board) { Some(c.board) } else { first.filter(|_| c.devices.is_empty()) };
        match with {
            Some(d) => circuits.push((d, format!("{} {}", c.number, c.name))),
            None => {
                now.insert(i, sv.circuits.len());
                sv.circuits.push(c);
            }
        }
    }
    let renumbered = |i: &mut usize| now.get(i).map(|n| *i = *n).is_some();
    sv.wires.retain_mut(|w| renumbered(&mut w.circuit));
    if !std::mem::take(&mut sv.traces).is_empty() {
        super::circuits::retrace(&mut q);
    }
    WithoutDevices { project: q, circuits, capped }
}

/// Cuts the runs of `sys` in `all` back from the connectors `lost` to where they serve `live` ones.
/// `true`: the fittings would not take the cut, so all runs stay and end capped there.
fn cut_back<T: Clone>(
    all: &mut Vec<T>,
    run: impl Fn(&T) -> &GRun,
    with: impl Fn(&T, GRun) -> T,
    sys: SvcSys,
    lost: &[V3],
    live: &[V3],
) -> bool {
    let (mine, rest): (Vec<T>, Vec<T>) = all.iter().cloned().partition(|t| run(t).sys == sys);
    if lost.is_empty() || mine.is_empty() {
        return false;
    }
    let runs: Vec<&GRun> = mine.iter().map(&run).collect();
    let cut = pruned(&runs, lost, live);
    let as_designed = svc::net_faults(&runs, &[lost, live].concat()).len();
    let now: Vec<&GRun> = cut.iter().map(|c| &c.1).collect();
    let held = now.is_empty() || svc::net_faults(&now, live).len() <= as_designed;
    let of: Vec<T> = if held {
        cut.into_iter().map(|(i, r)| with(&mine[i], r)).collect()
    } else {
        let near = |q: &(f64, f64, f64)| lost.iter().any(|l| (*l - v3(q.0, q.1, q.2)).len() < PORT_TOL);
        let end = |t: &T| {
            let mut r = run(t).clone();
            r.caps.0 |= r.points.first().is_some_and(near);
            r.caps.1 |= r.points.last().is_some_and(near);
            with(t, r)
        };
        mine.iter().map(end).collect()
    };
    *all = rest;
    all.extend(of);
    !held
}

/// The runs that are left, each with the index of the run it is or was part of.
fn pruned(runs: &[&GRun], lost: &[V3], live: &[V3]) -> Vec<(usize, GRun)> {
    let net = svc::network(runs);
    let at = |ports: &[V3]| -> Vec<bool> {
        net.nodes.iter().map(|n| ports.iter().any(|q| (*q - *n).len() < PORT_TOL)).collect()
    };
    let (dead, live) = (at(lost), at(live));
    let mut on = vec![true; net.edges.len()];
    let start: Vec<usize> = (0..dead.len()).filter(|&n| dead[n]).collect();
    // a part of the network with no device left goes whole
    let mut seen = vec![false; net.nodes.len()];
    for &n in &start {
        if std::mem::replace(&mut seen[n], true) {
            continue;
        }
        let (mut part, mut i) = (vec![n], 0);
        while i < part.len() {
            for &(e, end) in &net.arms[part[i]] {
                let far = net.edges[e].2[1 - end];
                if !std::mem::replace(&mut seen[far], true) {
                    part.push(far);
                }
            }
            i += 1;
        }
        if !part.iter().any(|&n| live[n]) {
            for &(e, _) in part.iter().flat_map(|&n| &net.arms[n]) {
                on[e] = false;
            }
        }
    }
    // else back from each connector to the next joint that still leads on
    let mut todo = start;
    while let Some(n) = todo.pop() {
        let mut arms = net.arms[n].iter().filter(|a| on[a.0]);
        if let (false, Some(&(e, end)), None) = (live[n], arms.next(), arms.next()) {
            on[e] = false;
            todo.push(net.edges[e].2[1 - end]);
        }
    }
    let mut out = vec![];
    for (i, r) in runs.iter().enumerate() {
        let of: Vec<usize> = (0..net.edges.len()).filter(|&e| net.edges[e].0 == i).collect();
        if of.iter().all(|&e| on[e]) {
            out.push((i, (*r).clone()));
            continue;
        }
        for part in of.chunk_by(|a, b| on[*a] && on[*b]).filter(|p| on[p[0]]) {
            let mut points: Vec<V3> = vec![];
            for (k, &e) in part.iter().enumerate() {
                // the joints between the pieces that stay are no points of the run
                let axis = &net.edges[e].1;
                let to = axis.len() - usize::from(k + 1 < part.len());
                points.extend(&axis[usize::from(k > 0)..to]);
            }
            points.dedup_by(|a, b| (*a - *b).len() < TOL);
            if points.len() < 2 {
                continue;
            }
            let (first, last) = (net.edges[part[0]].3[0], net.edges[part[part.len() - 1]].3[1]);
            let points = points.iter().map(|q| (q.x, q.y, q.z)).collect();
            out.push((i, GRun { points, caps: (first == 0 && r.caps.0, last == 1 && r.caps.1), ..(*r).clone() }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{build_project, parse_spec};
    use super::*;
    use ddc_geom::mep::PipeMaterial;

    fn pipe(pts: &[(f64, f64, f64)]) -> GRun {
        svc::pipe_run(SvcSys::Cold, 0, PipeMaterial::Copper, 20, pts.iter().map(|q| v3(q.0, q.1, q.2)).collect())
    }

    fn mm(x: f64) -> f64 {
        (x * 1000.0).round() / 1000.0
    }

    fn lines(runs: &[GRun], lost: &[V3], live: &[V3]) -> Vec<Vec<(f64, f64, f64)>> {
        pruned(&runs.iter().collect::<Vec<_>>(), lost, live).into_iter().map(|r| r.1.points.iter().map(|q| (mm(q.0), mm(q.1), mm(q.2))).collect()).collect()
    }

    /// A main with two branches tapped along it and a device at its end.
    #[test]
    fn a_main_is_cut_back_to_the_last_branch_that_serves() {
        let main = pipe(&[(0.0, 0.0, 0.0), (9.0, 0.0, 0.0)]);
        let (a, b) = (pipe(&[(3.0, 0.0, 0.0), (3.0, 2.0, 0.0)]), pipe(&[(6.0, 0.0, 0.0), (6.0, 2.0, 0.0)]));
        let runs = [main.clone(), a.clone(), b.clone()];
        let (pa, pb, end) = (v3(3.0, 2.0, 0.0), v3(6.0, 2.0, 0.0), v3(9.0, 0.0, 0.0));
        assert_eq!(lines(&runs, &[pa], &[pb, end]), vec![main.points.clone(), b.points.clone()]);
        let short = |x: f64| vec![(0.0, 0.0, 0.0), (x, 0.0, 0.0)];
        assert_eq!(lines(&runs, &[end], &[pa, pb]), vec![short(6.0), a.points.clone(), b.points.clone()]);
        assert_eq!(lines(&runs, &[pb, end], &[pa]), vec![short(3.0), a.points.clone()]);
        assert!(lines(&runs, &[pa, pb, end], &[]).is_empty());
    }

    /// Every device of a house left out alone, then every storey's devices together: no run ends
    /// where one stood, every other device is still served and no fitting fails.
    #[test]
    fn a_house_without_a_device_has_no_run_to_nowhere() {
        let v = serde_json::json!({"typology": "house", "floors": 2, "services": true, "rules": {"layout.search_ms": 0}});
        let p = build_project(&parse_spec(&v).unwrap()).unwrap();
        let all: BTreeSet<DeviceAt> = p.services.links.iter().map(|l| (l.storey, l.fixture)).collect();
        assert!(all.len() > 10);
        let mut sets: Vec<BTreeSet<DeviceAt>> = all.iter().map(|d| BTreeSet::from([*d])).collect();
        sets.extend((0..p.storeys.len()).map(|k| all.iter().copied().filter(|d| d.0 == k).collect()));
        for gone in sets.iter().filter(|s| !s.is_empty()) {
            let w = without_devices(&p, gone);
            assert!(w.capped.is_empty(), "{gone:?}: {:?} not cut back", w.capped);
            let runs = || w.project.services.water.iter().chain(&w.project.services.elec);
            assert!(runs().count() < p.services.water.len() + p.services.elec.len(), "{gone:?}: nothing left out");
            for l in p.services.links.iter().filter(|l| gone.contains(&(l.storey, l.fixture))) {
                let c = svc::port_world(&p, l.storey, l.fixture, l.connector).unwrap().at;
                let ends = runs().filter(|r| r.sys == l.sys).flat_map(|r| [r.points[0], r.points[r.points.len() - 1]]);
                let on = ends.filter(|q| (v3(q.0, q.1, q.2) - v3(c.0, c.1, c.2)).len() < PORT_TOL).count();
                assert_eq!(on, 0, "{gone:?}: {:?} runs to {c:?}", l.sys);
            }
            let c = &w.project.services.circuits;
            assert!(c.iter().all(|c| !c.devices.is_empty() && !gone.contains(&c.board)));
            assert!(c.iter().flat_map(|c| &c.devices).all(|d| !gone.contains(&(d.0, d.1))));
            assert_eq!(c.len() + w.circuits.len(), p.services.circuits.len());
        }
        assert_eq!(without_devices(&p, &BTreeSet::new()).project, p);
    }
}
