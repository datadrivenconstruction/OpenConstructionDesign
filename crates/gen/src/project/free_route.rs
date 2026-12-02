// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Routing of pipes and ducts through a storey of a model that has no corridor spine: the
//! storey's walls, openings, columns, fixtures and the runs already there are the obstacles of
//! the 3D lattice search the model's autoroute uses, walls are crossed with sleeves, and a tree
//! comes back as pieces sized by what flows downstream.

use super::{svc, GProject, GRun, GSleeve};
use ddc_geom::math::{v2, v3, V2, V3};
use ddc_geom::mep::route3d::{self, Index, Obstacle, Pass, Routed, RoutedIndex, Rules, Source, Terminal, Tree};
use ddc_geom::mep::Shape;

/// Gap kept to structure and other runs, m.
pub(super) const GAP: f64 = 0.05;
/// Fixtures stand this high when they are an obstacle to a run, m.
const FIXTURE_TOP: f64 = 2.3;

/// A storey's obstacles and the runs placed on it.
pub(super) struct Site {
    pub ix: Index,
    pub others: RoutedIndex,
    pub lo: V2,
    pub hi: V2,
}

/// A thin box round the segment `a..b`, `half` either side and `pad` beyond the ends.
fn quad(a: (f64, f64), b: (f64, f64), half: f64, pad: f64) -> Vec<V2> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy).max(1e-9);
    let (u, n) = ((dx / l, dy / l), (-dy / l, dx / l));
    let (p, q) = ((a.0 - u.0 * pad, a.1 - u.1 * pad), (b.0 + u.0 * pad, b.1 + u.1 * pad));
    vec![
        v2(p.0 + n.0 * half, p.1 + n.1 * half),
        v2(q.0 + n.0 * half, q.1 + n.1 * half),
        v2(q.0 - n.0 * half, q.1 - n.1 * half),
        v2(p.0 - n.0 * half, p.1 - n.1 * half),
    ]
}

/// Half the envelope of a run across.
pub(super) fn half(r: &GRun) -> f64 {
    match r.section.shape {
        Shape::Round { d } => d / 2.0 + r.section.insulation,
        Shape::Rect { w, h } => w.max(h) / 2.0 + r.section.insulation,
        _ => 0.1,
    }
}

/// The storey `k` of `p` as a search space. Fixtures in `skip` are left out (the ones whose
/// ports the routes start at).
pub(super) fn site(p: &GProject, k: usize, skip: &[usize]) -> Site {
    let st = &p.storeys[k];
    let l = &st.layout;
    let (z0, z1) = (st.elevation, st.elevation + st.height);
    let mut obs = vec![];
    for (i, w) in l.walls.iter().enumerate() {
        obs.push(Obstacle { ring: quad(w.a, w.b, w.role.thickness() / 2.0, 0.0), z0, z1, pass: Pass::Wall, tag: i as i64 });
    }
    for o in &l.openings {
        let Some(w) = l.walls.get(o.wall) else { continue };
        let (a, b) = (w.at(o.along), w.at(o.along + o.width));
        let sill = if o.door { 0.0 } else { o.sill };
        obs.push(Obstacle {
            ring: quad(a, b, w.role.thickness() / 2.0 + 0.1, 0.05),
            z0: z0 + sill - 0.05,
            z1: z0 + sill + o.height + 0.05,
            pass: Pass::Block,
            tag: -1,
        });
    }
    for c in &l.columns {
        let (cx, cy) = c.at;
        let (w, d) = (c.section.0 / 2.0, c.section.1 / 2.0);
        let (s, k2) = c.rotation.sin_cos();
        let ring = [(-w, -d), (w, -d), (w, d), (-w, d)].map(|(x, y)| v2(cx + x * k2 - y * s, cy + x * s + y * k2));
        obs.push(Obstacle { ring: ring.to_vec(), z0, z1, pass: Pass::Block, tag: -1 });
    }
    for sh in &l.shafts {
        obs.push(Obstacle { ring: sh.ring.iter().map(|q| v2(q.0, q.1)).collect(), z0, z1, pass: Pass::Block, tag: -1 });
    }
    for (i, f) in l.fixtures.iter().enumerate() {
        if skip.contains(&i) {
            continue;
        }
        if let Some(r) = svc::footprint(f) {
            let ring = vec![v2(r[0], r[1]), v2(r[2], r[1]), v2(r[2], r[3]), v2(r[0], r[3])];
            obs.push(Obstacle { ring, z0: z0 + f.z, z1: z0 + f.z + FIXTURE_TOP, pass: Pass::Block, tag: -1 });
        }
    }
    let mut segs = vec![];
    let runs = p
        .services
        .water
        .iter()
        .chain(&p.services.elec)
        .chain(&p.services.heat)
        .chain(p.fire.runs.iter().map(|r| &r.run));
    for r in runs.filter(|r| r.storey == k) {
        let c = half(r) + svc::gap();
        segs.extend(r.points.windows(2).map(|w| Routed { a: v3(w[0].0, w[0].1, w[0].2), b: v3(w[1].0, w[1].1, w[1].2), clearance: c }));
    }
    for d in p.hvac.ducts.iter().filter(|d| d.storey == k) {
        let c = d.size.0.max(d.size.1) / 2.0 + svc::gap();
        segs.extend(d.points.windows(2).map(|w| Routed { a: v3(w[0].0, w[0].1, w[0].2), b: v3(w[1].0, w[1].1, w[1].2), clearance: c }));
    }
    let b = svc::bbox(&l.slab);
    let (lo, hi) = if l.slab.len() >= 3 { (v2(b[0] - 1.0, b[1] - 1.0), v2(b[2] + 1.0, b[3] + 1.0)) } else { (v2(-1e3, -1e3), v2(1e3, 1e3)) };
    Site { ix: Index::new(obs), others: RoutedIndex::new(segs), lo, hi }
}

/// Search rules of one network at one level `layer` (absolute z) for runs of half-envelope `r`.
pub(super) fn rules(site: &Site, r: f64, layer: f64) -> Rules {
    let mut rules = Rules::new(r + GAP, (2.0 * r).max(0.3), vec![layer], (site.lo, site.hi));
    rules.zone = (layer - 0.01, layer + 0.01);
    rules
}

/// A port as a route end: the point and the way a run leaves it.
pub(super) fn end(at: (f64, f64, f64), dir: (f64, f64, f64)) -> Terminal {
    Terminal { at: v3(at.0, at.1, at.2), dir: Some(v3(dir.0, dir.1, dir.2)) }
}

/// Grows the tree from `source` to `targets` and keeps its segments clear for what follows.
pub(super) fn route(site: &mut Site, rules: &Rules, source: Terminal, targets: &[Terminal]) -> Tree {
    route3d::route_tree(&site.ix, rules, &Source::Terminal(source), targets, &mut site.others)
}

/// Marks a routed piece as taken, for the networks that follow.
pub(super) fn keep(site: &mut Site, pts: &[V3], clearance: f64) {
    for w in pts.windows(2) {
        site.others.push(Routed { a: w[0], b: w[1], clearance });
    }
}

/// Arc length at the point of the polyline nearest `q`.
fn param_on(p: &[V3], q: V3) -> f64 {
    let (mut best, mut at, mut acc) = (f64::MAX, 0.0, 0.0);
    for w in p.windows(2) {
        let d = w[1] - w[0];
        let l = d.len();
        let t = if l > 1e-12 { (((q - w[0]).x * d.x + (q - w[0]).y * d.y + (q - w[0]).z * d.z) / (l * l)).clamp(0.0, 1.0) } else { 0.0 };
        let c = w[0] + d * t;
        let dist = (c - q).len();
        if dist < best {
            best = dist;
            at = acc + t * l;
        }
        acc += l;
    }
    at
}

/// The polyline between arc lengths `s0` and `s1`.
fn slice(p: &[V3], s0: f64, s1: f64) -> Vec<V3> {
    let mut out: Vec<V3> = vec![];
    let mut acc = 0.0;
    for w in p.windows(2) {
        let l = (w[1] - w[0]).len();
        let (a, b) = (acc, acc + l);
        acc = b;
        if b <= s0 || a >= s1 || l < 1e-12 {
            continue;
        }
        let at = |s: f64| w[0] + (w[1] - w[0]) * ((s - a) / l);
        let (from, to) = (at(s0.max(a)), at(s1.min(b)));
        if out.is_empty() {
            out.push(from);
        }
        out.push(to);
    }
    out
}

/// The tree cut where others join it: each piece with what flows through it, `loads[i]` being
/// what target `i` takes.
pub(super) fn pieces(tree: &Tree, loads: &[f64]) -> Vec<(Vec<V3>, f64)> {
    let n = tree.branches.len();
    let mut kids: Vec<Vec<(f64, usize)>> = vec![vec![]; n];
    for (i, b) in tree.branches.iter().enumerate() {
        if let Some(p) = b.parent {
            kids[p].push((param_on(&tree.branches[p].points, b.join), i));
        }
    }
    for k in &mut kids {
        k.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    fn subtree(i: usize, t: &Tree, kids: &[Vec<(f64, usize)>], l: &[f64], s: &mut [f64]) {
        let mut acc = l[t.branches[i].target];
        for &(_, k) in &kids[i] {
            subtree(k, t, kids, l, s);
            acc += s[k];
        }
        s[i] = acc;
    }
    let mut sub = vec![0.0; n];
    for i in 0..n {
        if tree.branches[i].parent.is_none() {
            subtree(i, tree, &kids, loads, &mut sub);
        }
    }
    let mut out = vec![];
    for (i, b) in tree.branches.iter().enumerate() {
        let total = route3d::poly_len(&b.points);
        let (mut cut, mut load) = (0.0, loads[b.target]);
        for &(at, k) in &kids[i] {
            let pts = slice(&b.points, cut, at);
            if pts.len() >= 2 {
                out.push((pts, load));
            }
            cut = at;
            load += sub[k];
        }
        let pts = slice(&b.points, cut, total);
        if pts.len() >= 2 {
            out.push((pts, load));
        }
    }
    out
}

/// Sleeves for a run of half-envelope `r` along `pts` on storey `k`, merged into `out`.
pub(super) fn sleeves(p: &GProject, k: usize, pts: &[V3], r: f64, out: &mut Vec<GSleeve>) {
    let st = &p.storeys[k];
    let rad = r + svc::gap() + 0.01;
    for seg in pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let d = (b.x - a.x, b.y - a.y);
        let dl = d.0.hypot(d.1);
        if dl < 1e-9 {
            continue;
        }
        for (wi, w) in st.layout.walls.iter().enumerate() {
            if w.bulge != 0.0 {
                continue;
            }
            let e = (w.b.0 - w.a.0, w.b.1 - w.a.1);
            let el = e.0.hypot(e.1);
            let den = d.0 * e.1 - d.1 * e.0;
            if el < 1e-9 || den.abs() < 1e-9 {
                continue;
            }
            let (qx, qy) = (w.a.0 - a.x, w.a.1 - a.y);
            let t = (qx * e.1 - qy * e.0) / den;
            let s = (qx * d.1 - qy * d.0) / den * el;
            if !(-1e-9..=1.0 + 1e-9).contains(&t) || s < -1e-9 || s > el + 1e-9 {
                continue;
            }
            let sin = (den / (dl * el)).abs().max(0.2);
            let cos = (1.0 - sin * sin).max(0.0).sqrt();
            let width = 2.0 * rad / sin + w.role.thickness() * cos / sin;
            let (zlo, zhi) = if (b.z - a.z).abs() < 1e-6 { (a.z - rad, a.z + rad) } else { (a.z.min(b.z) - rad, a.z.max(b.z) + rad) };
            let sill = (zlo - st.elevation).max(0.0);
            let along = (s - width / 2.0).max(0.0);
            let new = GSleeve {
                storey: k,
                wall: wi,
                along,
                width: (s + width / 2.0).min(el) - along,
                sill,
                height: (zhi - st.elevation - sill).min(st.height - sill),
            };
            merge(out, new);
        }
    }
}

/// Adds `s`, joined with the sleeves of the same wall it meets.
fn merge(out: &mut Vec<GSleeve>, mut s: GSleeve) {
    loop {
        let hit = out.iter().position(|o| {
            o.storey == s.storey
                && o.wall == s.wall
                && o.along <= s.along + s.width
                && s.along <= o.along + o.width
                && o.sill <= s.sill + s.height
                && s.sill <= o.sill + o.height
        });
        let Some(i) = hit else { break };
        let o = out.remove(i);
        let (a0, a1) = (o.along.min(s.along), (o.along + o.width).max(s.along + s.width));
        let (z0, z1) = (o.sill.min(s.sill), (o.sill + o.height).max(s.sill + s.height));
        s = GSleeve { along: a0, width: a1 - a0, sill: z0, height: z1 - z0, ..s };
    }
    out.push(s);
}
