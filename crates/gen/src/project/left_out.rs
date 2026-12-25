// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The services and the fire protection of a project without some of its devices: what served
//! those alone is left out, back to where a run still leads to another device; the rest stays
//! as designed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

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
    /// Devices whose runs could not be cut back and stay as designed, with the systems.
    pub uncut: BTreeMap<DeviceAt, Vec<SvcSys>>,
    /// Devices left out that fed others: boards, pump sets, fire inlets.
    pub sources: BTreeSet<DeviceAt>,
}

/// `p` without the devices `gone`; its storeys and their fixtures stay, so indices hold.
pub fn without_devices(p: &GProject, gone: &BTreeSet<DeviceAt>) -> WithoutDevices {
    let mut q = p.clone();
    let mut sources: BTreeSet<DeviceAt> = p.services.boards.iter().map(|b| b.at).collect();
    let fire_links = p.fire.links.iter().chain(p.fire.standpipes.iter().flat_map(|s| &s.links));
    sources.extend(fire_links.filter(|l| l.connector == "Outlet").map(|l| (l.storey, l.fixture)));
    sources.retain(|d| gone.contains(d));
    let mut uncut: BTreeMap<DeviceAt, Vec<SvcSys>> = BTreeMap::new();
    let at = |l: DeviceAt, c: &str| svc::port_world(p, l.0, l.1, c).map(|c| v3(c.at.0, c.at.1, c.at.2));
    for sys in [SvcSys::Cold, SvcSys::Hot, SvcSys::Sanitary, SvcSys::Power] {
        let (mut lost, mut live) = (vec![], vec![]);
        for l in p.services.links.iter().filter(|l| l.sys == sys) {
            let d = (l.storey, l.fixture);
            let Some(c) = at(d, l.connector) else { continue };
            if gone.contains(&d) {
                lost.push((d, c));
            } else {
                live.push(c);
            }
        }
        let runs = if sys == SvcSys::Power { &mut q.services.elec } else { &mut q.services.water };
        // no device feeds the water and the drains; a board that goes leaves the way of the flow open
        let narrow = sys != SvcSys::Power || !p.services.boards.iter().any(|b| gone.contains(&b.at));
        for d in cut_back(runs, |r| r, |_, r| r, (sys, narrow), &lost, &live) {
            uncut.entry(d).or_default().push(sys);
        }
    }
    let mut fire = |runs: &mut Vec<GFireRun>, links: &mut Vec<GFireLink>| {
        let (mut lost, mut live) = (vec![], vec![]);
        for l in links.iter() {
            let d = (l.storey, l.fixture);
            let Some(c) = at(d, l.connector) else { continue };
            if gone.contains(&d) {
                lost.push((d, c));
            } else {
                live.push(c);
            }
        }
        for d in cut_back(runs, |r| &r.run, |r, run| GFireRun { run, ..r.clone() }, (SvcSys::Fire, false), &lost, &live) {
            uncut.entry(d).or_default().push(SvcSys::Fire);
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
    WithoutDevices { project: q, circuits, uncut, sources }
}

/// Rounds over the connectors one by one: a cut may only fit once its neighbour is made.
const ROUNDS: usize = 3;

/// Cuts the runs of `sys` in `all` back from the connectors `lost` to where they serve `live` ones.
/// Gives the devices whose cut the fittings would not take: their runs stay as designed, a pipe
/// that ends where one was with a cap. With `narrow` a piece the fittings refuse may take the size
/// of what it still carries: only where every lost connector took from the runs, never fed them.
fn cut_back<T: Clone>(
    all: &mut Vec<T>,
    run: impl Fn(&T) -> &GRun,
    with: impl Fn(&T, GRun) -> T,
    (sys, narrow): (SvcSys, bool),
    lost: &[(DeviceAt, V3)],
    live: &[V3],
) -> BTreeSet<DeviceAt> {
    let (mine, rest): (Vec<T>, Vec<T>) = all.iter().cloned().partition(|t| run(t).sys == sys);
    if lost.is_empty() || mine.is_empty() {
        return BTreeSet::new();
    }
    let runs: Vec<&GRun> = mine.iter().map(&run).collect();
    // the runs without the connectors of `lost` but for those of `stay`, if the fittings take it
    let without = |stay: &[usize]| -> Option<Vec<(usize, GRun)>> {
        let (kept, off): (Vec<usize>, Vec<usize>) = (0..lost.len()).partition(|i| stay.contains(i));
        let off: Vec<V3> = off.into_iter().map(|i| lost[i].1).collect();
        let on: Vec<V3> = live.iter().copied().chain(kept.into_iter().map(|i| lost[i].1)).collect();
        let fits = |cut: &[(usize, GRun)]| {
            let now: Vec<&GRun> = cut.iter().map(|c| &c.1).collect();
            no_new_fault(&runs, &now, &off, &on)
        };
        let cut = pruned(&runs, &off, &on);
        if fits(&cut) {
            return Some(cut);
        }
        if !narrow {
            return None;
        }
        let cut = narrowed(&runs, cut);
        fits(&cut).then_some(cut)
    };
    let mut stay: Vec<usize> = vec![];
    let mut cut = without(&stay).unwrap_or_else(|| {
        stay = (0..lost.len()).collect();
        let mut cut: Vec<(usize, GRun)> = runs.iter().map(|r| (*r).clone()).enumerate().collect();
        for _ in 0..ROUNDS {
            let before = stay.len();
            for i in 0..lost.len() {
                let less: Vec<usize> = stay.iter().copied().filter(|s| *s != i).collect();
                if less.len() < stay.len() {
                    if let Some(c) = without(&less) {
                        (cut, stay) = (c, less);
                    }
                }
            }
            if stay.len() == before {
                break;
            }
        }
        cut
    });
    // conduit and cable are never capped
    if sys != SvcSys::Power && !stay.is_empty() {
        let ends: Vec<V3> = stay.iter().map(|&i| lost[i].1).collect();
        let net = svc::network(&cut.iter().map(|c| &c.1).collect::<Vec<_>>());
        for (n, arms) in net.nodes.iter().zip(&net.arms) {
            let [(e, end)] = arms[..] else { continue };
            if at_one(&ends, *n) && !at_one(live, *n) {
                let (i, tag) = (net.edges[e].0, net.edges[e].3[end]);
                cut[i].1.caps.0 |= tag == 0;
                cut[i].1.caps.1 |= tag == 1;
            }
        }
    }
    let of: Vec<T> = cut.into_iter().map(|(i, r)| with(&mine[i], r)).collect();
    *all = rest;
    all.extend(of);
    stay.into_iter().map(|i| lost[i].0).collect()
}

fn at_one(ports: &[V3], p: V3) -> bool {
    ports.iter().any(|q| (*q - p).len() < PORT_TOL)
}

/// What a fault is, without its numbers and its place.
fn kind_of(fault: &str) -> String {
    let what = fault.split(" at ").next().unwrap_or(fault);
    what.split(' ').filter(|w| w.parse::<usize>().is_err()).collect::<Vec<_>>().join(" ")
}

/// Whether the runs `now` have no fault that `was` did not have at the same place. A connector
/// fed by nothing but the device that went is off the network rightly.
fn no_new_fault(was: &[&GRun], now: &[&GRun], lost: &[V3], live: &[V3]) -> bool {
    if now.is_empty() {
        return true;
    }
    let nodes = svc::network(now).nodes;
    let on: Vec<V3> = live.iter().copied().filter(|p| at_one(&nodes, *p)).collect();
    let had = svc::net_faults_at(was, &[lost, live].concat());
    // of the whole network, told as a count: "3 parts"
    let whole = |f: &str| f.split_once(' ').filter(|x| matches!(x.1, "parts" | "loops")).and_then(|x| Some((x.0.parse::<usize>().ok()?, x.1.to_string())));
    svc::net_faults_at(now, &on).iter().all(|(at, f)| match whole(f) {
        Some((n, what)) => had.iter().filter_map(|h| whole(&h.1)).any(|h| h.1 == what && h.0 >= n),
        None => had.iter().any(|h| kind_of(&h.1) == kind_of(f) && (h.0 - *at).len() < TOL),
    })
}

/// How many parts of the network, over the edges `on`, the nodes `live` are in.
fn parts_of(net: &svc::Net, on: &[bool], live: &[bool]) -> usize {
    let mut seen = vec![false; live.len()];
    let mut parts = 0;
    for n in (0..live.len()).filter(|&n| live[n]) {
        if std::mem::replace(&mut seen[n], true) {
            continue;
        }
        parts += 1;
        let mut todo = vec![n];
        while let Some(n) = todo.pop() {
            for &(e, end) in net.arms[n].iter().filter(|a| on[a.0]) {
                let far = net.edges[e].2[1 - end];
                if !std::mem::replace(&mut seen[far], true) {
                    todo.push(far);
                }
            }
        }
    }
    parts
}

/// The runs that are left, each with the index of the run it is or was part of.
fn pruned(runs: &[&GRun], lost: &[V3], live: &[V3]) -> Vec<(usize, GRun)> {
    let net = svc::network(runs);
    let at = |ports: &[V3]| -> Vec<bool> {
        net.nodes.iter().map(|n| at_one(ports, *n)).collect()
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
    let back = |on: &mut Vec<bool>, mut todo: Vec<usize>| {
        while let Some(n) = todo.pop() {
            let mut arms = net.arms[n].iter().filter(|a| on[a.0]);
            if let (false, Some(&(e, end)), None) = (live[n], arms.next(), arms.next()) {
                on[e] = false;
                todo.push(net.edges[e].2[1 - end]);
            }
        }
    };
    let storeys: BTreeSet<usize> = start.iter().flat_map(|&n| &net.arms[n]).map(|a| runs[net.edges[a.0].0].storey).collect();
    back(&mut on, start);
    // the mains of a sprinklered storey lie level, close in loops and end in caps, which nothing
    // leads back from: with its last head they go, unless the rest is fed through them
    let level = |e: usize| net.edges[e].1.iter().any(|q| (q.x - net.edges[e].1[0].x).hypot(q.y - net.edges[e].1[0].y) > TOL);
    for k in storeys {
        let mut mains: Vec<usize> = (0..net.edges.len())
            .filter(|&e| on[e] && level(e) && runs[net.edges[e].0].sys == SvcSys::Fire && runs[net.edges[e].0].storey == k)
            .collect();
        while let Some(e) = mains.pop() {
            let (mut part, mut i) = (vec![e], 0);
            while i < part.len() {
                let ends = net.edges[part[i]].2;
                let (near, far): (Vec<usize>, Vec<usize>) = mains.iter().partition(|&&m| net.edges[m].2.iter().any(|n| ends.contains(n)));
                part.extend(near);
                mains = far;
                i += 1;
            }
            let mut less = on.clone();
            part.iter().for_each(|&e| less[e] = false);
            if !part.iter().any(|&e| net.edges[e].2.iter().any(|&n| live[n])) && parts_of(&net, &less, &live) == parts_of(&net, &on, &live) {
                on = less;
                back(&mut on, part.iter().flat_map(|&e| net.edges[e].2).collect());
            }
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

/// The cut runs where a joint that lost an arm joins two sizes: the piece on from it carries only
/// what the smaller one brings, so it takes that size and needs no reducer. Only a piece no other
/// run joins along its way.
fn narrowed(was: &[&GRun], mut cut: Vec<(usize, GRun)>) -> Vec<(usize, GRun)> {
    let before = svc::network(was);
    let joint = |p: V3| before.nodes.iter().zip(&before.arms).any(|(n, a)| a.len() > 2 && (*n - p).len() < TOL);
    for _ in 0..ROUNDS {
        let net = svc::network(&cut.iter().map(|c| &c.1).collect::<Vec<_>>());
        let single = |i: usize| net.edges.iter().filter(|e| e.0 == i).count() == 1;
        let mut to = None;
        for (n, arms) in net.nodes.iter().zip(&net.arms) {
            let [(a, _), (b, _)] = arms[..] else { continue };
            let (a, b) = (net.edges[a].0, net.edges[b].0);
            let area = |i: usize| cut[i].1.section.envelope().area();
            let (small, big) = if area(a) < area(b) { (a, b) } else { (b, a) };
            if area(small) < area(big) && single(big) && joint(*n) {
                to = Some((small, big));
                break;
            }
        }
        let Some((small, big)) = to else { break };
        let like = cut[small].1.clone();
        let run = &mut cut[big].1;
        (run.section, run.pipe, run.bend) = (like.section, like.pipe, like.bend);
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::super::{build_project, parse_spec, FireRun};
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

    /// A wide drain goes on from a tee for a short way: without the wide arm it takes the size of
    /// the narrow one, as a reducer has no room there.
    #[test]
    fn a_short_piece_after_a_lost_arm_takes_the_size_of_what_it_carries() {
        let of = |dn: u32, a: (f64, f64, f64), b: (f64, f64, f64)| svc::pipe_run(SvcSys::Sanitary, 0, PipeMaterial::Pvc, dn, vec![v3(a.0, a.1, a.2), v3(b.0, b.1, b.2)]);
        let main = of(100, (0.0, 2.0, 0.0), (0.0, 0.0, 0.0));
        let stack = of(100, (0.0, 0.0, -2.0), (0.0, 0.0, 2.0));
        let basin = of(50, (1.5, 0.28, 0.0), (0.0, 0.28, 0.0));
        let (wc, tap) = (v3(0.0, 2.0, 0.0), v3(1.5, 0.28, 0.0));
        let ends = [v3(0.0, 0.0, -2.0), v3(0.0, 0.0, 2.0)];
        let designed = vec![main, stack.clone(), basin.clone()];
        let mut now = designed.clone();
        let live = [tap, ends[0], ends[1]];
        assert!(cut_back(&mut now, |r| r, |_, r| r, (SvcSys::Sanitary, true), &[((0, 0), wc)], &live).is_empty());
        let short = now.iter().find(|r| **r != stack && **r != basin).expect("the piece to the stack");
        assert_eq!((short.pipe, &short.section), (basin.pipe, &basin.section));
        assert_eq!(short.points.iter().map(|q| (mm(q.0), mm(q.1))).collect::<Vec<_>>(), [(0.0, 0.28), (0.0, 0.0)]);
        assert!(now.contains(&stack) && now.contains(&basin) && now.len() == 3);
        // where the lost one may have fed the others, the size stays and the run with it
        let mut now = designed.clone();
        assert_eq!(cut_back(&mut now, |r| r, |_, r| r, (SvcSys::Sanitary, false), &[((0, 0), wc)], &live), BTreeSet::from([(0, 0)]));
        assert_eq!(now.iter().map(|r| (&r.points, r.pipe)).collect::<Vec<_>>(), designed.iter().map(|r| (&r.points, r.pipe)).collect::<Vec<_>>());
    }

    fn links(p: &GProject) -> Vec<(SvcSys, DeviceAt, &'static str)> {
        let fire = p.fire.links.iter().chain(p.fire.standpipes.iter().flat_map(|s| &s.links));
        let fire = fire.map(|l| (SvcSys::Fire, (l.storey, l.fixture), l.connector));
        p.services.links.iter().map(|l| (l.sys, (l.storey, l.fixture), l.connector)).chain(fire).collect()
    }

    fn runs(p: &GProject) -> Vec<&GRun> {
        let fire = p.fire.runs.iter().chain(p.fire.standpipes.iter().flat_map(|s| &s.runs)).map(|r| &r.run);
        p.services.water.iter().chain(&p.services.elec).chain(fire).collect()
    }

    /// The faults a cut would leave, with the runs near them before and after.
    fn why_uncut(p: &GProject, gone: &BTreeSet<DeviceAt>, uncut: &BTreeMap<DeviceAt, Vec<SvcSys>>) -> Vec<String> {
        let mut out = vec![];
        for sys in SvcSys::ALL.into_iter().chain([SvcSys::Fire]).filter(|s| uncut.values().flatten().any(|u| u == s)) {
            let was: Vec<&GRun> = runs(p).into_iter().filter(|r| r.sys == sys).collect();
            let of = |dead: bool| -> Vec<V3> {
                let at = links(p).into_iter().filter(|l| l.0 == sys && gone.contains(&l.1) == dead);
                at.filter_map(|(_, d, c)| svc::port_world(p, d.0, d.1, c)).map(|c| v3(c.at.0, c.at.1, c.at.2)).collect()
            };
            let (lost, live) = (of(true), of(false));
            let cut = pruned(&was, &lost, &live);
            let now: Vec<&GRun> = cut.iter().map(|c| &c.1).collect();
            out.push(format!("lost {lost:?}"));
            for (q, f) in svc::net_faults_at(&now, &live) {
                let near = |r: &&&GRun| r.points.iter().any(|x| (v3(x.0, x.1, x.2) - q).len() < 0.6);
                out.push(format!("{f} at {q:?}"));
                out.extend(was.iter().filter(near).map(|r| format!("was {:?} {:?}", r.points, r.caps)));
                out.extend(now.iter().filter(near).map(|r| format!("now {:?} {:?}", r.points, r.caps)));
            }
        }
        out
    }

    /// No run ends where a device of `gone` stood, unless it goes on there, and every other
    /// device has its runs as before.
    fn check(p: &GProject, gone: &BTreeSet<DeviceAt>) -> WithoutDevices {
        let w = without_devices(p, gone);
        assert!(w.uncut.is_empty(), "{gone:?}: {:?} not cut back, {:#?}", w.uncut, why_uncut(p, gone, &w.uncut));
        for (sys, d, c) in links(p) {
            let Some(c) = svc::port_world(p, d.0, d.1, c).map(|c| v3(c.at.0, c.at.1, c.at.2)) else { continue };
            let ends = |p: &GProject| -> usize {
                let of = runs(p).into_iter().filter(|r| r.sys == sys);
                of.flat_map(|r| [r.points[0], r.points[r.points.len() - 1]]).filter(|q| at_one(&[c], v3(q.0, q.1, q.2))).count()
            };
            let (was, now) = (ends(p), ends(&w.project));
            if gone.contains(&d) {
                assert!(now != 1 && now <= was, "{gone:?}: {sys:?} runs to {c:?}");
            } else {
                assert!(was == 0 || now > 0, "{gone:?}: {d:?} lost its {sys:?}");
            }
        }
        assert!(links(&w.project).iter().all(|l| !gone.contains(&l.1)));
        w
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
            let w = check(&p, gone);
            let c = &w.project.services.circuits;
            assert!(c.iter().all(|c| !c.devices.is_empty() && !gone.contains(&c.board)));
            assert!(c.iter().flat_map(|c| &c.devices).all(|d| !gone.contains(&(d.0, d.1))));
            assert_eq!(c.len() + w.circuits.len(), p.services.circuits.len());
        }
        assert_eq!(without_devices(&p, &BTreeSet::new()).project, p);
    }

    /// Sprinkler runs are never resized: each keeps the pipe of a designed run it lies on.
    fn sizes_stay(p: &GProject, w: &WithoutDevices) {
        let all = |p: &GProject| -> Vec<GRun> { p.fire.runs.iter().chain(p.fire.standpipes.iter().flat_map(|s| &s.runs)).map(|r| r.run.clone()).collect() };
        let was = all(p);
        for r in all(&w.project) {
            let on = |q: &GRun| q.pipe == r.pipe && q.section == r.section && r.points.iter().all(|x| q.points.windows(2).any(|s| {
                let (a, b, x) = (v3(s[0].0, s[0].1, s[0].2), v3(s[1].0, s[1].1, s[1].2), v3(x.0, x.1, x.2));
                (a - x).len() + (x - b).len() - (a - b).len() < 1e-6
            }));
            assert!(was.iter().any(on), "{:?} {:?} is no designed run", r.pipe, r.points);
        }
    }

    /// One head, then every head of a storey, then a pump set: the riser still feeds the other
    /// storey, and the pump set is named as one that fed others.
    #[test]
    fn sprinklers_without_some_heads_keep_the_riser_and_the_others() {
        let v = serde_json::json!({"typology": "office", "floors": 2, "sprinklers": true, "rules": {"layout.search_ms": 0}});
        let p = build_project(&parse_spec(&v).unwrap()).unwrap();
        let of = |c: &str| -> Vec<DeviceAt> {
            p.fire.links.iter().filter(|l| l.connector == c).map(|l| (l.storey, l.fixture)).collect()
        };
        let (pumps, heads) = (of("Outlet"), of("Inlet"));
        let heads: Vec<DeviceAt> = heads.into_iter().filter(|d| !pumps.contains(d)).collect();
        assert!(!pumps.is_empty() && heads.iter().any(|d| d.0 == 0) && heads.iter().any(|d| d.0 == 1));
        assert!(check(&p, &BTreeSet::from([heads[0]])).sources.is_empty());
        let upper: BTreeSet<DeviceAt> = heads.iter().copied().filter(|d| d.0 == 1).collect();
        let w = check(&p, &upper);
        assert!(w.project.fire.runs.iter().all(|r| r.run.storey != 1), "pipes without a head on the upper storey");
        assert!(!w.project.fire.runs.is_empty());
        // the riser starts at the pump set of the lower storey: only the riser is left there
        let lower: BTreeSet<DeviceAt> = heads.iter().copied().filter(|d| d.0 == 0).collect();
        let w = check(&p, &lower);
        let left: Vec<_> = w.project.fire.runs.iter().filter(|r| r.run.storey == 0).map(|r| r.kind).collect();
        assert!(!left.is_empty() && left.iter().all(|k| *k == FireRun::Riser), "{left:?}");
        assert!(w.project.fire.runs.iter().any(|r| r.run.storey == 1));
        sizes_stay(&p, &w);
        let w = check(&p, &BTreeSet::from([pumps[0]]));
        sizes_stay(&p, &w);
        assert_eq!(w.sources, BTreeSet::from([pumps[0]]));
    }

    /// With the last head of a building of one storey nothing is left to the pump set.
    #[test]
    fn sprinklers_of_one_storey_without_heads_leave_no_pipe() {
        let v = serde_json::json!({"typology": "office", "floors": 1, "sprinklers": true, "rules": {"layout.search_ms": 0}});
        let p = build_project(&parse_spec(&v).unwrap()).unwrap();
        let pumps: BTreeSet<DeviceAt> = p.fire.links.iter().filter(|l| l.connector == "Outlet").map(|l| (l.storey, l.fixture)).collect();
        let heads: BTreeSet<DeviceAt> = p.fire.links.iter().map(|l| (l.storey, l.fixture)).filter(|d| !pumps.contains(d)).collect();
        assert!(!pumps.is_empty() && !heads.is_empty() && !p.fire.runs.is_empty());
        let w = without_devices(&p, &heads);
        assert!(w.uncut.is_empty(), "{:?}", w.uncut);
        assert!(w.project.fire.runs.is_empty(), "{:?}", w.project.fire.runs);
        assert!(w.project.fire.links.iter().all(|l| pumps.contains(&(l.storey, l.fixture))));
    }

    /// A riser of the fire service with a valve on every storey.
    #[test]
    fn a_standpipe_without_its_top_valve_keeps_the_others() {
        let v = serde_json::json!({"typology": "office", "floors": 3, "rules": {"layout.search_ms": 0, "fire.standpipe_height": 1.0}});
        let p = build_project(&parse_spec(&v).unwrap()).unwrap();
        let s = p.fire.standpipes.first().expect("a standpipe");
        let top = *s.valves.last().unwrap();
        let w = check(&p, &BTreeSet::from([top]));
        sizes_stay(&p, &w);
        assert_eq!(w.project.fire.standpipes[0].links.len(), s.links.len() - 1);
        assert_eq!(w.project.fire.standpipes.len(), p.fire.standpipes.len());
    }

    /// The bend left where a tee was needs more room than the short branch has.
    #[test]
    fn a_cut_the_fittings_do_not_take_leaves_the_runs_capped() {
        let bent = |a, b| GRun { bend: Some(0.3), ..pipe(&[a, b]) };
        let at = (1.0, 0.0, 0.0);
        let all = vec![bent((0.0, 0.0, 0.0), at), bent(at, (2.0, 0.0, 0.0)), bent(at, (1.0, 0.2, 0.0))];
        let (src, lost, live) = (v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0), v3(1.0, 0.2, 0.0));
        let refs: Vec<&GRun> = all.iter().collect();
        assert_eq!(svc::net_faults(&refs, &[src, lost, live]), Vec::<String>::new());
        let mut now = all.clone();
        let of = |d: usize| (0, d);
        assert_eq!(cut_back(&mut now, |r| r, |_, r| r, (SvcSys::Cold, true), &[(of(1), lost)], &[src, live]), BTreeSet::from([of(1)]));
        assert_eq!(now.iter().map(|r| r.caps).collect::<Vec<_>>(), [(false, false), (false, true), (false, false)]);
        assert_eq!(now.iter().map(|r| &r.points).collect::<Vec<_>>(), all.iter().map(|r| &r.points).collect::<Vec<_>>());
    }

    /// One device whose cut the fittings do not take keeps its run; the others are cut back.
    #[test]
    fn one_cut_that_does_not_fit_leaves_the_others_cut() {
        let bent = |a, b| GRun { bend: Some(0.3), ..pipe(&[a, b]) };
        let at = (1.0, 0.0, 0.0);
        let main = bent((-9.0, 0.0, 0.0), at);
        let tap = pipe(&[(-5.0, 0.0, 0.0), (-5.0, 2.0, 0.0)]);
        let mut now = vec![main.clone(), bent(at, (2.0, 0.0, 0.0)), bent(at, (1.0, 0.2, 0.0)), tap];
        let lost = [((0, 1), v3(2.0, 0.0, 0.0)), ((0, 2), v3(-5.0, 2.0, 0.0))];
        let live = [v3(-9.0, 0.0, 0.0), v3(1.0, 0.2, 0.0)];
        assert_eq!(cut_back(&mut now, |r| r, |_, r| r, (SvcSys::Cold, true), &lost, &live), BTreeSet::from([(0, 1)]));
        assert_eq!(now.iter().map(|r| r.caps).collect::<Vec<_>>(), [(false, false), (false, true), (false, false)]);
        assert_eq!(now[0].points, main.points);
    }

    #[test]
    fn faults_are_told_apart_by_what_they_are() {
        assert_eq!(kind_of("run 5 at (1.0, 0.0, 0.0): too short"), "run");
        assert_eq!(kind_of("5 branches at (1.0, 0.0, 0.0)"), "branches");
        assert_ne!(kind_of("open end at (1.0, 0.0, 0.0)"), kind_of("connector at (1.0, 0.0, 0.0) off the network"));
    }

    /// As many faults as before, but one at another place.
    #[test]
    fn a_new_fault_does_not_hide_behind_one_that_went() {
        let (a, b) = (pipe(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]), pipe(&[(5.0, 0.0, 0.0), (6.0, 0.0, 0.0)]));
        let (p, q, r) = (v3(0.0, 0.0, 0.0), v3(5.0, 0.0, 0.0), v3(1.0, 0.0, 0.0));
        assert!(no_new_fault(&[&a], &[&a], &[], &[p]), "the open end it had stays its only one");
        assert_eq!(svc::net_faults(&[&a], &[p]).len(), svc::net_faults(&[&b], &[q]).len());
        assert!(!no_new_fault(&[&a], &[&b], &[r], &[p, q]));
    }
}
