// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which stored run a planned run of a revised network is, so that a run that only moved keeps
//! its element. An exact spec goes first; then a run of the same class (storey, system, size)
//! between the same two anchors. An anchor is a connector, an end of an exactly kept run, or a
//! junction known by what it joins; a position alone is never one. A choice between two
//! candidates is no match for any of them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

pub type P3 = (f64, f64, f64);

/// A run of any network, in one coordinate system with the ports of its side.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Storey, system and size: equal for runs that may be one element.
    pub class: String,
    /// The whole planned spec: equal means the same run.
    pub spec: u64,
    pub points: Vec<P3>,
    /// Changed by hand since it was built: never matched, yet it counts as a candidate.
    pub held: bool,
}

/// A connector of a component. The same kind standing where it stood is the same connector;
/// a moved one is known by its key, as long as nothing in its group changed its key: a key
/// counted over a list names another component once the list shifts.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    /// The components whose keys are counted together: those of a storey.
    pub group: String,
    /// Component type and connector name.
    pub kind: String,
    /// The component and the connector, as the revision keeps them.
    pub key: String,
    pub at: P3,
}

/// Ends closer than this meet, m: the port tolerance of the networks.
const MEET: f64 = 5e-3;
/// Cell of the search grid, m.
const CELL: f64 = 2.0;

fn sub(a: P3, b: P3) -> P3 {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2)
}

fn dot(a: P3, b: P3) -> f64 {
    a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

fn meet(a: P3, b: P3) -> bool {
    let d = sub(a, b);
    dot(d, d) <= MEET * MEET
}

fn on_segment(q: P3, a: P3, b: P3) -> bool {
    let u = sub(b, a);
    let l = dot(u, u);
    let t = if l > 0.0 { (dot(sub(q, a), u) / l).clamp(0.0, 1.0) } else { 0.0 };
    meet(q, (a.0 + u.0 * t, a.1 + u.1 * t, a.2 + u.2 * t))
}

type Cell = (i64, i64, i64);

fn cell(p: P3, size: f64) -> Cell {
    ((p.0 / size).floor() as i64, (p.1 / size).floor() as i64, (p.2 / size).floor() as i64)
}

/// What leaves a node: the class of a run (or of a host run the node sits on) and its far node.
type Edge = (String, usize);

struct Net {
    ends: Vec<[usize; 2]>,
    /// Per node: what leaves it and the run it goes along.
    out: Vec<Vec<(Edge, usize)>>,
}

struct Nodes {
    at: Vec<P3>,
    grid: HashMap<Cell, Vec<usize>>,
}

impl Nodes {
    fn find(&self, p: P3) -> Option<usize> {
        let (x, y, z) = cell(p, 2.0 * MEET);
        for i in [x - 1, x, x + 1] {
            for j in [y - 1, y, y + 1] {
                for k in [z - 1, z, z + 1] {
                    let here = self.grid.get(&(i, j, k)).into_iter().flatten();
                    if let Some(n) = here.copied().find(|&n| meet(self.at[n], p)) {
                        return Some(n);
                    }
                }
            }
        }
        None
    }

    fn node(&mut self, p: P3) -> usize {
        if let Some(n) = self.find(p) {
            return n;
        }
        self.at.push(p);
        self.grid.entry(cell(p, 2.0 * MEET)).or_default().push(self.at.len() - 1);
        self.at.len() - 1
    }
}

fn net(runs: &[Run]) -> (Net, Nodes) {
    let mut nodes = Nodes { at: vec![], grid: HashMap::new() };
    let none = (f64::NAN, 0.0, 0.0);
    let ends: Vec<[usize; 2]> = runs
        .iter()
        .map(|r| [r.points.first(), r.points.last()].map(|q| nodes.node(q.copied().unwrap_or(none))))
        .collect();
    let mut out: Vec<Vec<(Edge, usize)>> = vec![vec![]; nodes.at.len()];
    for (i, (r, e)) in runs.iter().zip(&ends).enumerate() {
        out[e[0]].push(((r.class.clone(), e[1]), i));
        out[e[1]].push(((r.class.clone(), e[0]), i));
    }
    // an end on the side of another run: the host is told apart by its own two ends
    let mut touching: HashMap<Cell, Vec<usize>> = HashMap::new();
    for (n, p) in nodes.at.iter().enumerate() {
        touching.entry(cell(*p, CELL)).or_default().push(n);
    }
    let mut sides = BTreeSet::new();
    for (i, r) in runs.iter().enumerate() {
        for s in r.points.windows(2) {
            let (a, b) = (cell(s[0], CELL), cell(s[1], CELL));
            for x in a.0.min(b.0) - 1..=a.0.max(b.0) + 1 {
                for y in a.1.min(b.1) - 1..=a.1.max(b.1) + 1 {
                    for z in a.2.min(b.2) - 1..=a.2.max(b.2) + 1 {
                        for &n in touching.get(&(x, y, z)).into_iter().flatten() {
                            if !ends[i].contains(&n) && on_segment(nodes.at[n], s[0], s[1]) {
                                sides.insert((n, i));
                            }
                        }
                    }
                }
            }
        }
    }
    for (n, i) in sides {
        for e in ends[i] {
            out[n].push(((format!("side {}", runs[i].class), e), i));
        }
    }
    (Net { ends, out }, nodes)
}

/// Nodes of the two sides found to be one, both ways.
#[derive(Default)]
struct Pairs {
    new_of: BTreeMap<usize, usize>,
    old_of: BTreeMap<usize, usize>,
}

impl Pairs {
    /// Adds the proposed pairs that name one partner on each side and contradict nothing known.
    fn add(&mut self, votes: BTreeSet<(usize, usize)>) -> bool {
        let mut a: BTreeMap<usize, usize> = BTreeMap::new();
        let mut b: BTreeMap<usize, usize> = BTreeMap::new();
        for v in &votes {
            *a.entry(v.0).or_default() += 1;
            *b.entry(v.1).or_default() += 1;
        }
        let mut more = false;
        for (o, n) in votes {
            let free = !self.new_of.contains_key(&o) && !self.old_of.contains_key(&n);
            if free && a[&o] == 1 && b[&n] == 1 {
                self.new_of.insert(o, n);
                self.old_of.insert(n, o);
                more = true;
            }
        }
        more
    }
}

/// The connectors found to be one on both sides, as positions: old, new.
fn same_ports(old: &[Port], new: &[Port]) -> Vec<(P3, P3)> {
    let still = |ports: &[Port]| {
        let spot = |p: &Port| cell((p.at.0 + 0.0005, p.at.1 + 0.0005, p.at.2 + 0.0005), 1e-3);
        single(ports.iter().enumerate().map(|(i, p)| ((p.group.clone(), p.kind.clone(), spot(p)), i)))
    };
    let (a, b) = (still(old), still(new));
    let (mut got, mut shifted) = (vec![], BTreeSet::new());
    let (mut done_old, mut done_new) = (BTreeSet::new(), BTreeSet::new());
    for (k, o) in &a {
        let (Some(o), Some(Some(n))) = (*o, b.get(k).copied()) else { continue };
        got.push((old[o].at, new[n].at));
        done_old.insert(o);
        done_new.insert(n);
        if old[o].key != new[n].key {
            shifted.insert(k.0.clone());
        }
    }
    let keyed = |ports: &[Port], done: &BTreeSet<usize>| {
        let left = ports.iter().enumerate().filter(|(i, p)| !done.contains(i) && !shifted.contains(&p.group));
        single(left.map(|(i, p)| ((p.group.clone(), p.kind.clone(), p.key.clone()), i)))
    };
    let (a, b) = (keyed(old, &done_old), keyed(new, &done_new));
    for (k, o) in &a {
        if let (Some(o), Some(Some(n))) = (*o, b.get(k).copied()) {
            got.push((old[o].at, new[n].at));
        }
    }
    got
}

/// What each key names; a key that names several things names none.
fn single<K: Ord>(keys: impl Iterator<Item = (K, usize)>) -> BTreeMap<K, Option<usize>> {
    let mut m: BTreeMap<K, Option<usize>> = BTreeMap::new();
    for (k, v) in keys {
        m.entry(k).and_modify(|x| *x = x.filter(|y| *y == v)).or_insert(Some(v));
    }
    m
}

/// The unknown node that a class of run reaches from each known node; known nodes go by the
/// number of the new side.
fn reach(net: &Net, name: impl Fn(usize) -> Option<usize>) -> BTreeMap<Edge, Option<usize>> {
    let name = &name;
    single(net.out.iter().enumerate().filter(|(n, _)| name(*n).is_none()).flat_map(|(n, edges)| {
        edges.iter().filter_map(move |((class, far), _)| Some(((class.clone(), name(*far)?), n)))
    }))
}

/// Runs of one spec are interchangeable: they pair in order when both sides hold as many of
/// them, otherwise which of them went is unknown and none pairs.
fn exact(old: &[Run], new: &[Run]) -> Vec<Option<usize>> {
    let mut by: BTreeMap<u64, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (i, r) in old.iter().enumerate() {
        by.entry(r.spec).or_default().0.push(i);
    }
    for (j, r) in new.iter().enumerate() {
        by.entry(r.spec).or_default().1.push(j);
    }
    let mut got = vec![None; new.len()];
    for (o, n) in by.into_values().filter(|(o, n)| o.len() == n.len()) {
        for (i, j) in o.into_iter().zip(n) {
            got[j] = Some(i).filter(|&i| !old[i].held);
        }
    }
    got
}

/// For every planned run, the stored run it is.
pub fn rematch(old: &[Run], old_ports: &[Port], new: &[Run], new_ports: &[Port]) -> Vec<Option<usize>> {
    let mut got = exact(old, new);
    let taken: BTreeSet<usize> = got.iter().flatten().copied().collect();
    let ((a, at_old), (b, at_new)) = (net(old), net(new));
    let mut pairs = Pairs::default();
    let ports = same_ports(old_ports, new_ports);
    pairs.add(ports.into_iter().filter_map(|(o, n)| Some((at_old.find(o)?, at_new.find(n)?))).collect());
    let mut kept = BTreeSet::new();
    for (j, i) in got.iter().enumerate() {
        if let Some(i) = *i {
            kept.extend(a.ends[i].into_iter().zip(b.ends[j]));
        }
    }
    pairs.add(kept);
    let sure: BTreeSet<usize> = pairs.new_of.keys().copied().collect();
    loop {
        let o = reach(&a, |n| pairs.new_of.get(&n).copied());
        let n = reach(&b, |n| pairs.old_of.contains_key(&n).then_some(n));
        let votes = o.iter().filter_map(|(k, v)| Some(((*v)?, n.get(k).copied().flatten()?))).collect();
        if !pairs.add(votes) {
            break;
        }
    }
    // a run proves no anchor of its own: something else must leave the junction the same way
    let mut proven: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (&o, &n) in &pairs.new_of {
        let there: BTreeSet<&Edge> = b.out[n].iter().map(|e| &e.0).collect();
        for ((class, far), run) in &a.out[o] {
            let Some(&f) = pairs.new_of.get(far) else { continue };
            if there.contains(&(class.clone(), f)) {
                proven.entry(o).or_default().insert(*run);
            }
        }
    }
    let holds = |o: usize, run: usize| {
        sure.contains(&o) || proven.get(&o).is_some_and(|w| w.iter().any(|&r| r != run))
    };
    let key = |r: &Run, e: [usize; 2]| (r.class.clone(), e[0].min(e[1]), e[0].max(e[1]));
    let olds = single(old.iter().enumerate().filter(|(i, _)| !taken.contains(i)).filter_map(|(i, r)| {
        let [x, y] = a.ends[i];
        Some((key(r, [*pairs.new_of.get(&x)?, *pairs.new_of.get(&y)?]), i))
    }));
    let open: Vec<usize> = (0..new.len()).filter(|&j| got[j].is_none()).collect();
    let news = single(open.into_iter().map(|j| (key(&new[j], b.ends[j]), j)));
    for (k, j) in news {
        let (Some(j), Some(Some(i))) = (j, olds.get(&k).copied()) else { continue };
        if !old[i].held && a.ends[i].iter().all(|&e| holds(e, i)) {
            got[j] = Some(i);
        }
    }
    got
}

#[cfg(test)]
#[path = "rematch_tests.rs"]
mod tests;
