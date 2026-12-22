// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which circuits heat each other, from where their cables run: the same tray or conduit, or a
//! parallel one close enough that the warm layers meet (`ampacity::air_layer`, at least one
//! diameter of the larger; in the ground `ampacity::GROUND_REACH`), over a length the conductors
//! cannot cool away (`ampacity::healing_length`). A neighbour counts with the heat its caller
//! gives for it. The answer does not depend on the order of circuits or carriers.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ampacity::{self, Cable, Laying, Metal};
use crate::math::V3;

/// Points this close are one, m.
const JOIN: f64 = 5e-3;
/// Cell of the neighbour search, m.
const CELL: f64 = 2.0;
/// Sine of the angle up to which two pieces are parallel.
const PARALLEL: f64 = 0.05;
/// Ambient taken where a circuit states none the model holds for, C.
const AMBIENT: f64 = 30.0;

/// A tray or conduit: axis points and section, m.
#[derive(Clone, Debug)]
pub struct Carrier {
    pub points: Vec<V3>,
    pub width: f64,
    pub height: f64,
    pub tray: bool,
}

/// A straight piece of a carrier that a cable runs in.
#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    pub a: V3,
    pub b: V3,
    pub width: f64,
    pub height: f64,
    pub tray: bool,
}

/// The cable of a circuit along its pieces.
#[derive(Clone, Debug)]
pub struct Route {
    pub stretches: Vec<Stretch>,
    pub ambient_c: f64,
    pub loaded: u32,
    pub ground: bool,
}

/// `circuits` run together, this one included, over a length that counts, laid as `laying`; the
/// others give off `watts` W/m over such a length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Together {
    pub laying: Laying,
    pub circuits: u32,
    pub watts: f64,
}

type Key = (i64, i64, i64);

fn key(p: V3) -> Key {
    let q = |x: f64| (x / JOIN).round() as i64;
    (q(p.x), q(p.y), q(p.z))
}

fn cells(a: V3, b: V3, pad: f64) -> impl Iterator<Item = Key> {
    let range = |u: f64, v: f64| {
        let (lo, hi) = (u.min(v) - pad, u.max(v) + pad);
        (lo / CELL).floor() as i64..=(hi / CELL).floor() as i64
    };
    let (xs, ys, zs) = (range(a.x, b.x), range(a.y, b.y), range(a.z, b.z));
    xs.flat_map(move |x| {
        let zs = zs.clone();
        ys.clone().flat_map(move |y| zs.clone().map(move |z| (x, y, z)))
    })
}

/// The carriers as a graph: pieces joined at shared points and where one ends on another.
pub struct Graph {
    nodes: HashMap<Key, usize>,
    pieces: Vec<(usize, usize, Stretch)>,
    adj: Vec<Vec<(usize, usize)>>,
}

impl Graph {
    pub fn new(carriers: &[Carrier]) -> Graph {
        let mut ends: HashMap<Key, Vec<V3>> = HashMap::new();
        for c in carriers {
            for p in c.points.first().into_iter().chain(c.points.last()) {
                for k in cells(*p, *p, 0.0) {
                    ends.entry(k).or_default().push(*p);
                }
            }
        }
        let mut g = Graph { nodes: HashMap::new(), pieces: vec![], adj: vec![] };
        for c in carriers {
            for w in c.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                let len = (b - a).len();
                if len < JOIN {
                    continue;
                }
                let dir = (b - a) * (1.0 / len);
                let mut at: Vec<(f64, V3)> = vec![(0.0, a), (len, b)];
                for k in cells(a, b, JOIN) {
                    for &e in ends.get(&k).into_iter().flatten() {
                        let t = (e - a).dot(dir);
                        if t > JOIN && t < len - JOIN && ((e - a) - dir * t).len() < JOIN {
                            at.push((t, e));
                        }
                    }
                }
                at.sort_by(|x, y| x.0.total_cmp(&y.0));
                at.dedup_by(|x, y| (x.0 - y.0).abs() < JOIN);
                for s in at.windows(2) {
                    let (u, v) = (g.node(s[0].1), g.node(s[1].1));
                    let e = g.pieces.len();
                    g.pieces.push((u, v, Stretch { a: s[0].1, b: s[1].1, width: c.width, height: c.height, tray: c.tray }));
                    g.adj[u].push((v, e));
                    g.adj[v].push((u, e));
                }
            }
        }
        g
    }

    fn node(&mut self, p: V3) -> usize {
        let next = self.adj.len();
        let n = *self.nodes.entry(key(p)).or_insert(next);
        if n == next {
            self.adj.push(vec![]);
        }
        n
    }

    fn find(&self, p: V3) -> Option<usize> {
        let (x, y, z) = key(p);
        let near = (-1..=1).flat_map(|i| (-1..=1).flat_map(move |j| (-1..=1).map(move |k| (x + i, y + j, z + k))));
        std::iter::once((x, y, z)).chain(near).find_map(|k| self.nodes.get(&k).copied())
    }

    /// Shortest paths from `from`: per node the piece towards it.
    pub fn tree(&self, from: V3) -> Tree<'_> {
        let mut back: Vec<Option<(usize, usize)>> = vec![None; self.adj.len()];
        let root = self.find(from);
        if let Some(root) = root {
            let mut dist = vec![f64::INFINITY; self.adj.len()];
            dist[root] = 0.0;
            let mut heap = std::collections::BinaryHeap::from([std::cmp::Reverse((0f64.to_bits(), root))]);
            while let Some(std::cmp::Reverse((bits, u))) = heap.pop() {
                if f64::from_bits(bits) > dist[u] {
                    continue;
                }
                for &(w, e) in &self.adj[u] {
                    let s = &self.pieces[e].2;
                    let d = dist[u] + (s.b - s.a).len();
                    if d < dist[w] - 1e-9 {
                        dist[w] = d;
                        back[w] = Some((u, e));
                        heap.push(std::cmp::Reverse((d.to_bits(), w)));
                    }
                }
            }
        }
        Tree { graph: self, back, root }
    }
}

/// Shortest-path tree of a `Graph`.
pub struct Tree<'a> {
    graph: &'a Graph,
    back: Vec<Option<(usize, usize)>>,
    root: Option<usize>,
}

impl Tree<'_> {
    /// The pieces from the root to every target it reaches, each once.
    pub fn route(&self, to: &[V3]) -> Vec<Stretch> {
        let mut used = BTreeSet::new();
        for &p in to {
            let Some(mut n) = self.graph.find(p) else { continue };
            if self.root != Some(n) && self.back[n].is_none() {
                continue;
            }
            while let Some((m, e)) = self.back[n] {
                used.insert(e);
                n = m;
            }
        }
        used.into_iter().map(|e| self.graph.pieces[e].2).collect()
    }
}

/// One distinct piece of carrier with the circuits in it.
struct Piece {
    s: Stretch,
    ground: bool,
    owners: BTreeSet<usize>,
    ambient: f64,
}

/// Part of a piece with the circuits that heat each other there.
struct Atom {
    piece: usize,
    ends: [Key; 2],
    len: f64,
    together: BTreeSet<usize>,
}

fn usable(ambient: f64) -> f64 {
    if ambient.is_finite() && ambient <= AMBIENT + 30.0 {
        ambient
    } else {
        AMBIENT
    }
}

/// The part of `u` (from, to, m along it) beside which `v` runs close enough to heat it.
fn beside(u: &Piece, v: &Piece) -> Option<(f64, f64)> {
    if u.ground != v.ground {
        return None;
    }
    let len = (u.s.b - u.s.a).len();
    let dir = (u.s.b - u.s.a) * (1.0 / len);
    let other = (v.s.b - v.s.a).normalized();
    if dir.cross(other).len() > PARALLEL {
        return None;
    }
    let (p, q) = ((v.s.a - u.s.a).dot(dir), (v.s.b - u.s.a).dot(dir));
    let (from, to) = (p.min(q).max(0.0), p.max(q).min(len));
    if to - from < JOIN {
        return None;
    }
    let mid = (v.s.a + v.s.b) * 0.5 - u.s.a;
    let off = mid - dir * mid.dot(dir);
    let heats = if u.ground {
        off.len() < ampacity::GROUND_REACH
    } else {
        let hor = (off.x.hypot(off.y) - (u.s.width + v.s.width) / 2.0).max(0.0);
        let ver = (off.z.abs() - (u.s.height + v.s.height) / 2.0).max(0.0);
        let body = |p: &Piece| p.s.width.min(p.s.height).max(JOIN);
        let layer = |p: &Piece| ampacity::air_layer(body(p), p.ambient);
        hor.hypot(ver) <= (layer(u) + layer(v)).max(body(u).max(body(v)))
    };
    heats.then_some((from, to))
}

/// Distinct pieces in the order of their place, whatever the order of the routes.
fn pieces(routes: &[Route]) -> Vec<Piece> {
    let mut all: BTreeMap<(Key, Key, bool, bool), Piece> = BTreeMap::new();
    for (c, r) in routes.iter().enumerate() {
        for s in &r.stretches {
            let (ka, kb) = (key(s.a), key(s.b));
            if ka == kb {
                continue;
            }
            let (lo, hi, s) = if ka < kb { (ka, kb, *s) } else { (kb, ka, Stretch { a: s.b, b: s.a, ..*s }) };
            let p = all.entry((lo, hi, s.tray, r.ground)).or_insert_with(|| Piece { s, ground: r.ground, owners: BTreeSet::new(), ambient: AMBIENT });
            // the wider carrier and the warmer place, whoever came first
            p.s.width = p.s.width.max(s.width);
            p.s.height = p.s.height.max(s.height);
            p.ambient = p.ambient.max(usable(r.ambient_c));
            p.owners.insert(c);
        }
    }
    all.into_values().collect()
}

fn atoms(pieces: &[Piece]) -> Vec<Atom> {
    let mut grid: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        for k in cells(p.s.a, p.s.b, 0.0) {
            grid.entry(k).or_default().push(i);
        }
    }
    let widest = pieces.iter().map(|p| p.s.width.max(p.s.height)).fold(0.0, f64::max);
    let mut out = vec![];
    for (i, u) in pieces.iter().enumerate() {
        // the layer of a body is thinner than the body
        let pad = if u.ground { ampacity::GROUND_REACH } else { 2.0 * (u.s.width.max(u.s.height) + widest) };
        let near: BTreeSet<usize> = cells(u.s.a, u.s.b, pad).flat_map(|k| grid.get(&k).into_iter().flatten().copied()).collect();
        let over: Vec<(f64, f64, usize)> = near.into_iter().filter(|&j| j != i).filter_map(|j| beside(u, &pieces[j]).map(|(a, b)| (a, b, j))).collect();
        let len = (u.s.b - u.s.a).len();
        let mut cuts: Vec<f64> = vec![0.0, len];
        cuts.extend(over.iter().flat_map(|o| [o.0, o.1]));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < JOIN);
        let dir = (u.s.b - u.s.a) * (1.0 / len);
        for w in cuts.windows(2) {
            let mid = (w[0] + w[1]) / 2.0;
            let mut together = u.owners.clone();
            for o in over.iter().filter(|o| o.0 < mid && mid < o.1) {
                together.extend(pieces[o.2].owners.iter().copied());
            }
            let at = |t: f64| key(if t >= len { u.s.b } else { u.s.a + dir * t });
            out.push(Atom { piece: i, ends: [at(w[0]), at(w[1])], len: w[1] - w[0], together });
        }
    }
    out
}

fn root(up: &mut [usize], mut x: usize) -> usize {
    while up[x] != x {
        up[x] = up[up[x]];
        x = up[x];
    }
    x
}

/// The carriers of the routes cut where their company changes: worked out once, then asked for
/// whatever the circuits give off.
pub struct Runs {
    pieces: Vec<Piece>,
    atoms: Vec<Atom>,
    /// Per route: its atoms, whether it lies in the ground, the length from which a stretch counts.
    routes: Vec<(Vec<usize>, bool, f64)>,
}

/// Per way of laying, the highest `weight` a connected stretch of `own` at least `counts_from`
/// long keeps over its whole length; only atoms with company count.
fn heaviest(pieces: &[Piece], atoms: &[Atom], own: &[usize], counts_from: f64, weight: &dyn Fn(usize) -> f64) -> [Option<f64>; 3] {
    let mut own: Vec<(f64, usize)> = own.iter().filter(|&&i| atoms[i].together.len() > 1).map(|&i| (weight(i), i)).collect();
    own.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    // join the atoms from the heaviest down; a part long enough gives its layings the weight
    let mut up: Vec<usize> = (0..own.len()).collect();
    let mut length: Vec<f64> = own.iter().map(|&(_, i)| atoms[i].len).collect();
    let mut layings: Vec<u8> = own.iter().map(|&(_, i)| if pieces[atoms[i].piece].s.tray { 2 } else { 1 }).collect();
    let mut at: HashMap<Key, usize> = HashMap::new();
    let mut found = [None; 3];
    let mut start = 0;
    while start < own.len() {
        let level = own[start].0;
        let end = start + own[start..].iter().take_while(|o| o.0.total_cmp(&level).is_eq()).count();
        for x in start..end {
            for k in atoms[own[x].1].ends {
                match at.get(&k).copied() {
                    Some(y) => {
                        let (a, b) = (root(&mut up, x), root(&mut up, y));
                        if a != b {
                            up[a] = b;
                            length[b] += length[a];
                            layings[b] |= layings[a];
                        }
                    }
                    None => {
                        at.insert(k, x);
                    }
                }
            }
        }
        for x in start..end {
            let top = root(&mut up, x);
            if length[top] + JOIN < counts_from {
                continue;
            }
            for bit in [1u8, 2] {
                let slot = &mut found[usize::from(bit)];
                if layings[top] & bit != 0 && slot.is_none() {
                    *slot = Some(level);
                }
            }
        }
        start = end;
    }
    found
}

impl Runs {
    pub fn new(routes: &[Route]) -> Runs {
        let pieces = pieces(routes);
        let atoms = atoms(&pieces);
        let mut mine: Vec<Vec<usize>> = vec![vec![]; routes.len()];
        for (i, a) in atoms.iter().enumerate() {
            for &c in &pieces[a.piece].owners {
                mine[c].push(i);
            }
        }
        let routes = routes
            .iter()
            .zip(mine)
            .map(|(r, own)| {
                let least = Cable {
                    metal: Metal::Copper,
                    section: ampacity::LEAST_SECTION,
                    loaded: r.loaded.clamp(2, 3),
                    laying: if r.ground { Laying::Ground } else { Laying::Conduit },
                    ambient_c: usable(r.ambient_c),
                    grouped: 1,
                };
                (own, r.ground, ampacity::healing_length(&least).unwrap_or(0.0))
            })
            .collect();
        Runs { pieces, atoms, routes }
    }

    /// Per route, the groups it runs in while each route gives off `watts` W/m: for each way of
    /// laying, the most circuits and the most heat of the others over a stretch that counts. Only
    /// groups of two or more are listed. A caller asked to stop gets a partial answer.
    pub fn together(&self, watts: &[f64]) -> Vec<Vec<Together>> {
        // the heat of everyone in each atom, summed in the order of size
        let all: Vec<f64> = self
            .atoms
            .iter()
            .map(|a| {
                let mut w: Vec<f64> = a.together.iter().map(|&c| watts[c]).collect();
                w.sort_by(f64::total_cmp);
                w.iter().sum()
            })
            .collect();
        self.routes
            .iter()
            .enumerate()
            .map(|(c, (own, ground, counts_from))| {
                if crate::cancel::requested() {
                    return vec![];
                }
                let find = |w: &dyn Fn(usize) -> f64| heaviest(&self.pieces, &self.atoms, own, *counts_from, w);
                let most = find(&|i| self.atoms[i].together.len() as f64);
                let heat = find(&|i| (all[i] - watts[c]).max(0.0));
                [(1, Laying::Conduit), (2, Laying::Surface)]
                    .into_iter()
                    .filter_map(|(slot, laying)| {
                        let circuits = most[slot]? as u32;
                        let laying = if *ground { Laying::Ground } else { laying };
                        Some(Together { laying, circuits, watts: heat[slot].unwrap_or(0.0) })
                    })
                    .collect()
            })
            .collect()
    }
}

/// The most circuits any group of `together` has; 1 for none.
pub fn most(together: &[Together]) -> u32 {
    together.iter().map(|t| t.circuits).max().unwrap_or(1)
}

/// The least current, whole amperes, of a cable over its stretches: as `base` says, and beside
/// the heat of every group it runs in, held at `rated` A.
pub fn amps(base: &Cable, rated: f64, together: &[Together]) -> Result<f64, ampacity::Outside> {
    together.iter().try_fold(ampacity::amps(base)?, |least, t| {
        let c = Cable { laying: t.laying, ..*base };
        Ok(least.min(ampacity::amps_beside(&c, rated, t.watts)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::v3;

    fn conduit(y: f64, x0: f64, x1: f64) -> Stretch {
        Stretch { a: v3(x0, y, 2.5), b: v3(x1, y, 2.5), width: 0.02, height: 0.02, tray: false }
    }

    fn route(stretches: Vec<Stretch>) -> Route {
        Route { stretches, ambient_c: 30.0, loaded: 2, ground: false }
    }

    fn counts(routes: &[Route]) -> Vec<u32> {
        Runs::new(routes).together(&vec![1.0; routes.len()]).iter().map(|t| most(t)).collect()
    }

    #[test]
    fn close_parallel_runs_group_and_distant_or_crossing_ones_do_not() {
        let a = route(vec![conduit(0.0, 0.0, 5.0)]);
        assert_eq!(counts(std::slice::from_ref(&a)), [1]);
        assert_eq!(counts(&[a.clone(), route(vec![conduit(0.022, 0.0, 5.0)])]), [2, 2]);
        assert_eq!(counts(&[a.clone(), route(vec![conduit(1.0, 0.0, 5.0)])]), [1, 1]);
        // end to end, and a short brush past: nothing the conductors cannot cool away
        assert_eq!(counts(&[a.clone(), route(vec![conduit(0.0, 5.0, 9.0)])]), [1, 1]);
        assert_eq!(counts(&[a.clone(), route(vec![conduit(0.0, 4.98, 9.0)])]), [1, 1]);
        let cross = Stretch { a: v3(2.0, -1.0, 2.5), b: v3(2.0, 1.0, 2.5), ..conduit(0.0, 0.0, 1.0) };
        assert_eq!(counts(&[a, route(vec![cross])]), [1, 1]);
    }

    #[test]
    fn the_count_is_of_one_place_and_not_of_the_whole_route() {
        // two others, each beside another half: never more than two together
        let long = route(vec![conduit(0.0, 0.0, 10.0)]);
        let got = counts(&[long.clone(), route(vec![conduit(0.0, 0.0, 4.0)]), route(vec![conduit(0.0, 6.0, 10.0)])]);
        assert_eq!(got, [2, 2, 2]);
        let back = counts(&[route(vec![conduit(0.0, 6.0, 10.0)]), route(vec![conduit(0.0, 0.0, 4.0)]), long]);
        assert_eq!(back, [2, 2, 2]);
    }

    #[test]
    fn conduits_up_to_their_own_diameter_apart_heat_each_other() {
        let a = route(vec![conduit(0.0, 0.0, 5.0)]);
        // axes 39 mm apart: 19 mm between two 20 mm conduits
        assert_eq!(counts(&[a.clone(), route(vec![conduit(0.039, 0.0, 5.0)])]), [2, 2]);
        assert_eq!(counts(&[a, route(vec![conduit(0.2, 0.0, 5.0)])]), [1, 1]);
    }

    #[test]
    fn every_route_hears_the_heat_of_the_others_only() {
        let at = |x0, x1| route(vec![conduit(0.0, x0, x1)]);
        let got = Runs::new(&[at(0.0, 10.0), at(0.0, 4.0), at(6.0, 10.0)]).together(&[1.0, 2.0, 5.0]);
        // the long one hears its hotter neighbour, not both: they are never beside it at once
        let heat: Vec<f64> = got.iter().map(|t| t[0].watts).collect();
        assert_eq!(heat, [5.0, 1.0, 1.0]);
    }

    #[test]
    fn ten_thousand_circuits_in_one_run_are_all_counted() {
        let routes = vec![route(vec![conduit(0.0, 0.0, 10.0)]); 10_000];
        let got = Runs::new(&routes).together(&vec![1.0; routes.len()]);
        assert!(got.iter().all(|t| t.len() == 1 && t[0].circuits == 10_000 && t[0].watts == 9999.0));
    }

    #[test]
    fn a_graph_routes_through_a_tap() {
        let run = |a: V3, b: V3| Carrier { points: vec![a, b], width: 0.02, height: 0.02, tray: false };
        let g = Graph::new(&[run(v3(0.0, 0.0, 0.0), v3(10.0, 0.0, 0.0)), run(v3(4.0, 0.0, 0.0), v3(4.0, 3.0, 0.0))]);
        let len: f64 = g.tree(v3(0.0, 0.0, 0.0)).route(&[v3(4.0, 3.0, 0.0)]).iter().map(|s| (s.b - s.a).len()).sum();
        assert!((len - 7.0).abs() < 1e-9, "{len}");
    }
}
