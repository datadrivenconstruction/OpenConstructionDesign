// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Load expansion (design 1.7, P1 frame-only): stored loads of one case -> solver loads.
//! - point: on a member at station `x` (value `x` or a station key `m:..@x`), or on a node;
//! - line: trapezoidal `q1` at `x1` to `q2` at `x2` over the member stations;
//! - `projected` frame: line load per horizontal length (scaled by the axis' horizontal part);
//! - area: on a slab panel, by the tributary rule ([`crate::tributary`]) to the members and
//!   `line_support` walls along its edges; openings remove load;
//! - a slab without a carrying edge rests on the member nodes under it, each with the part of
//!   the slab nearest to it;
//! - self-weight case: members rho A g, slab panels the sum of rho t g of their layers as an area
//!   load (walls carry their own weight to their footings outside the frame in P1).
//! Stations are along the analytical axis from its first node; a segment with rigid offsets
//! maps them linearly onto its flexible part and keeps the total load.

use ddc_fem::{Axes, Load as FLoad};
use ddc_model::{Analytical, Load, LoadCase, SlabWeight};
use serde_json::Value as J;

use crate::adapter::{to_global, CalcInput, CaseLoads, Seg};
use crate::tributary::{self as tr, Piece, PieceLoad, P2};
use crate::{add3, dot3, mul3, norm3, push_resultant, sub3, unit3, Issue, Resolver, P3, G};

/// Issue of a slab whose edges take the load of other columns under it; its key names the slab.
pub(crate) const EDGES_TAKE_ALL: &str = "edges_take_all";

struct Ex {
    loads: Vec<FLoad>,
    info: CaseLoads,
    issues: Vec<Issue>,
}

impl Ex {
    fn new(case_id: i64, name: &str) -> Ex {
        let info = CaseLoads { case_id, name: name.to_string(), ..CaseLoads::default() };
        Ex { loads: vec![], info, issues: vec![] }
    }

    fn intend(&mut self, f: P3) {
        for k in 0..3 {
            self.info.intended[k] += f[k];
        }
        self.info.scale += norm3(f);
    }

    /// Concentrated force on segment `si` at flexible distance `a`.
    fn point(&mut self, inp: &CalcInput, si: usize, a: f64, f: P3, axes: Axes) {
        let s = &inp.segs[si];
        let g = to_global(s, f, axes);
        push_resultant(&mut self.info.applied, add3(s.start, mul3(s.x, a)), g, [0.0; 3]);
        self.loads.push(FLoad::Point { member: si, a, f, m: [0.0; 3], axes });
    }

    /// Linear line load on segment `si` from `a` to `b` (flexible distances).
    fn dist(&mut self, inp: &CalcInput, si: usize, a: f64, b: f64, w1: P3, w2: P3, axes: Axes) {
        if b - a <= 1e-12 {
            return;
        }
        let s = &inp.segs[si];
        let (g1, g2) = (to_global(s, w1, axes), to_global(s, w2, axes));
        // Simpson is exact: the force is linear and its moment quadratic along the member
        let h = b - a;
        for (wt, t) in [(1.0 / 6.0, 0.0), (4.0 / 6.0, 0.5), (1.0 / 6.0, 1.0)] {
            let w = add3(mul3(g1, 1.0 - t), mul3(g2, t));
            let p = add3(s.start, mul3(s.x, a + t * h));
            push_resultant(&mut self.info.applied, p, mul3(w, wt * h), [0.0; 3]);
        }
        self.loads.push(FLoad::Dist { member: si, a, b, w1, w2, axes });
    }
}

fn axis(c: &str) -> Option<P3> {
    Some(match c {
        "x" => [1.0, 0.0, 0.0],
        "y" => [0.0, 1.0, 0.0],
        "z" => [0.0, 0.0, 1.0],
        "-x" => [-1.0, 0.0, 0.0],
        "-y" => [0.0, -1.0, 0.0],
        "-z" => [0.0, 0.0, -1.0],
        _ => return None,
    })
}

/// Unit direction and its axes: `x`..`-z` global, `lx`..`-lz` local, a JSON vector global;
/// frame `local` makes a global letter or vector local.
pub fn direction(dir: &str, frame: &str) -> Option<(P3, Axes)> {
    let local = frame == "local";
    let ax = |l: bool| if l || local { Axes::Local } else { Axes::Global };
    if let Some(v) = axis(dir) {
        return Some((v, ax(false)));
    }
    let neg = dir.starts_with('-');
    let body = dir.trim_start_matches('-');
    if let Some(r) = body.strip_prefix('l') {
        let v = axis(r)?;
        return Some((if neg { mul3(v, -1.0) } else { v }, Axes::Local));
    }
    let v: Vec<f64> = serde_json::from_str::<Vec<f64>>(dir).ok()?;
    if v.len() != 3 || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let u = unit3([v[0], v[1], v[2]]);
    (norm3(u) > 0.0).then_some((u, ax(false)))
}

fn targets(l: &Load, resolver: Option<Resolver>, iss: &mut Vec<Issue>) -> Vec<String> {
    let key = format!("l:{}", l.id);
    if let Some(q) = l.target.strip_prefix("filter:") {
        return match resolver.map(|r| r(q)) {
            Some(Ok(v)) => {
                if v.is_empty() {
                    iss.push(Issue::warn("filter_empty", key, q.to_string()));
                }
                v
            }
            Some(Err(e)) => {
                iss.push(Issue::warn("filter_failed", key, e));
                vec![]
            }
            None => {
                iss.push(Issue::warn("filter_unresolved", key, "no query resolver"));
                vec![]
            }
        };
    }
    match serde_json::from_str::<J>(&l.target) {
        Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
        _ => vec![l.target.clone()],
    }
}

fn num(v: &J, k: &str) -> Option<f64> {
    v.get(k).and_then(J::as_f64).filter(|x| x.is_finite())
}

/// Segment and flexible distance of station `x` on a member (None past its end).
fn at_station(inp: &CalcInput, segs: &[usize], x: f64) -> Option<(usize, f64)> {
    let total: f64 = segs.iter().map(|&s| inp.segs[s].len).sum();
    if x < -1e-9 || x > total + 1e-9 {
        return None;
    }
    let x = x.clamp(0.0, total);
    for (k, &si) in segs.iter().enumerate() {
        let s: &Seg = &inp.segs[si];
        if x <= s.x0 + s.len || k + 1 == segs.len() {
            return Some((si, ((x - s.x0) * s.flex / s.len).clamp(0.0, s.flex)));
        }
    }
    None
}

/// Expands the loads of one case; the case's resultants go to `CaseLoads`.
pub(crate) fn expand_case(
    a: &Analytical,
    inp: &CalcInput,
    slabs: &[SlabWeight],
    case: &LoadCase,
    loads: &[&Load],
    resolver: Option<Resolver>,
) -> (Vec<FLoad>, CaseLoads, Vec<Issue>) {
    let mut ex = Ex::new(case.id, &case.name);
    if case.self_weight {
        members_weight(a, inp, &mut ex);
        slabs_weight(a, inp, slabs, &mut ex);
    }
    for l in loads {
        one(a, inp, l, resolver, &mut ex);
    }
    ex.info.count = ex.loads.len();
    if ex.loads.is_empty() && ex.info.walls.iter().all(|x| *x == 0.0) {
        ex.issues.push(Issue::warn("zero_load_case", format!("lc:{}", case.id), case.name.clone()));
    }
    (ex.loads, ex.info, ex.issues)
}

/// Own weight of the slabs alone: every modal run counts it as mass, with or without a load case.
pub(crate) fn slab_loads(
    a: &Analytical,
    inp: &CalcInput,
    slabs: &[SlabWeight],
) -> (Vec<FLoad>, CaseLoads, Vec<Issue>) {
    let mut ex = Ex::new(0, "slabs");
    slabs_weight(a, inp, slabs, &mut ex);
    ex.info.count = ex.loads.len();
    (ex.loads, ex.info, ex.issues)
}

/// The slab panels whose weight and loads the calculation takes.
pub(crate) fn is_floor(p: &ddc_model::AnPanel) -> bool {
    p.kind == "slab" && !matches!(p.role, "excluded" | "line_support")
}

fn members_weight(a: &Analytical, inp: &CalcInput, ex: &mut Ex) {
    let mut warned = vec![];
    for (si, s) in inp.segs.iter().enumerate() {
        let fm = &inp.frame.members[si];
        let rho = inp.frame.materials[fm.material].density;
        let area = inp.frame.sections[fm.section].a;
        if rho <= 0.0 {
            if !warned.contains(&s.member) {
                warned.push(s.member);
                let key = a.members[s.member].key.clone();
                ex.issues.push(Issue::warn("no_density", key, "self-weight skipped"));
            }
            continue;
        }
        let w = [0.0, 0.0, -rho * area * G];
        ex.intend(mul3(w, s.flex));
        ex.dist(inp, si, 0.0, s.flex, w, w, Axes::Global);
    }
}

fn slabs_weight(a: &Analytical, inp: &CalcInput, slabs: &[SlabWeight], ex: &mut Ex) {
    for (j, (p, w)) in a.panels.iter().zip(slabs).enumerate() {
        if !is_floor(p) {
            continue;
        }
        if !w.no_density.is_empty() {
            let note = format!("own weight skipped: {}", w.no_density.join(", "));
            ex.issues.push(Issue::warn("no_density", p.key.clone(), note));
        }
        if w.kg_m2 > 0.0 {
            area(a, inp, j, [0.0, 0.0, -w.kg_m2 * G], &p.key, ex);
        }
    }
}

fn one(a: &Analytical, inp: &CalcInput, l: &Load, resolver: Option<Resolver>, ex: &mut Ex) {
    let key = format!("l:{}", l.id);
    if l.kind == "temp" {
        ex.issues.push(Issue::warn("temp_later", key, "temperature loads come in P4"));
        return;
    }
    let Some((dir, axes)) = direction(&l.dir, &l.frame) else {
        ex.issues.push(Issue::warn("bad_dir", key, l.dir.clone()));
        return;
    };
    for t in targets(l, resolver, &mut ex.issues) {
        let (mk, sx) = match t.split_once('@') {
            // num-lint: a stored key this module writes, invariant form
            Some((m, x)) if t.starts_with("m:") => (m.to_string(), x.parse::<f64>().ok()),
            _ => (t.clone(), None),
        };
        match (l.kind.as_str(), t.split(':').next()) {
            ("point", Some("n")) => {
                let Some(n) = inp.node_of(&t) else {
                    ex.issues.push(Issue::warn("bad_target", key.clone(), t));
                    continue;
                };
                if axes == Axes::Local {
                    ex.issues.push(Issue::warn("bad_dir", key.clone(), "local axes on a node"));
                    continue;
                }
                let f = mul3(dir, num(&l.value, "f").unwrap_or(0.0));
                ex.intend(f);
                push_resultant(&mut ex.info.applied, inp.frame.nodes[n], f, [0.0; 3]);
                ex.loads.push(FLoad::Node { node: n, f: [f[0], f[1], f[2], 0.0, 0.0, 0.0] });
            }
            ("point", Some("m")) => {
                let segs = inp.segs_of(a, &mk);
                let x = sx.or(num(&l.value, "x")).unwrap_or(0.0);
                let Some((si, at)) = at_station(inp, &segs, x) else {
                    ex.issues.push(Issue::warn("bad_target", key.clone(), t));
                    continue;
                };
                let f = mul3(dir, num(&l.value, "f").unwrap_or(0.0));
                ex.intend(to_global(&inp.segs[si], f, axes));
                ex.point(inp, si, at, f, axes);
            }
            ("line", Some("m")) => line(a, inp, l, &mk, dir, axes, ex),
            ("area", Some("p")) => {
                let Some(j) = a.panel_of(&t) else {
                    ex.issues.push(Issue::warn("bad_target", key.clone(), t));
                    continue;
                };
                let p = &a.panels[j];
                if axes == Axes::Local || p.kind != "slab" {
                    ex.issues.push(Issue::warn("bad_target", key.clone(), "area loads: slabs"));
                    continue;
                }
                if matches!(p.role, "excluded" | "line_support") {
                    ex.issues.push(Issue::warn("panel_excluded", key.clone(), t));
                    continue;
                }
                let v = mul3(dir, num(&l.value, "p").unwrap_or(0.0));
                area(a, inp, j, v, &key, ex);
            }
            ("line", Some("p")) if t.starts_with("p:wall:") && axes != Axes::Local => wall_line(a, l, &t, dir, ex),
            _ => ex.issues.push(Issue::warn("bad_target", key.clone(), t)),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn line(a: &Analytical, inp: &CalcInput, l: &Load, mk: &str, dir: P3, axes: Axes, ex: &mut Ex) {
    let key = format!("l:{}", l.id);
    let segs = inp.segs_of(a, mk);
    if segs.is_empty() {
        ex.issues.push(Issue::warn("bad_target", key, mk.to_string()));
        return;
    }
    let total: f64 = segs.iter().map(|&s| inp.segs[s].len).sum();
    let q1 = num(&l.value, "q1").unwrap_or(0.0);
    let q2 = num(&l.value, "q2").unwrap_or(q1);
    let x1 = num(&l.value, "x1").unwrap_or(0.0).max(0.0);
    let x2 = num(&l.value, "x2").unwrap_or(total).min(total);
    if x2 - x1 <= 1e-12 {
        ex.issues.push(Issue::warn("bad_value", key, "empty load range"));
        return;
    }
    let q = |x: f64| q1 + (q2 - q1) * (x - x1) / (x2 - x1);
    for si in segs {
        let s = &inp.segs[si];
        let (lo, hi) = (x1.max(s.x0), x2.min(s.x0 + s.len));
        if hi - lo <= 1e-12 {
            continue;
        }
        let mut fac = s.len / s.flex;
        if l.frame == "projected" {
            fac *= (s.x[0] * s.x[0] + s.x[1] * s.x[1]).sqrt();
        }
        let m = s.flex / s.len;
        let (a1, a2) = ((lo - s.x0) * m, (hi - s.x0) * m);
        let (w1, w2) = (mul3(dir, q(lo) * fac), mul3(dir, q(hi) * fac));
        ex.intend(to_global(s, mul3(add3(w1, w2), 0.5 * (a2 - a1)), axes));
        ex.dist(inp, si, a1, a2, w1, w2, axes);
    }
}

/// Where an edge piece of a panel rests.
enum Rest {
    None,
    /// (segment, station of its first node on the piece, of its second node)
    Members(Vec<(usize, f64, f64)>),
    Wall,
}

fn on_piece(p: P3, a: P3, t: P3, len: f64) -> Option<f64> {
    let d = sub3(p, a);
    let s = dot3(d, t);
    let off = norm3(sub3(d, mul3(t, s)));
    let eps = 1e-6 * len.max(1.0);
    (off <= eps && s >= -eps && s <= len + eps).then_some(s)
}

/// Distributes the area load `v` (force per m2, global) of slab panel `j`.
fn area(a: &Analytical, inp: &CalcInput, j: usize, v: P3, key: &str, ex: &mut Ex) {
    let p = &a.panels[j];
    let n = p.nodes.len();
    if n < 3 {
        return;
    }
    let pos = |k: usize| -> P3 {
        let q = a.nodes[p.nodes[k % n]];
        [q.x, q.y, q.z]
    };
    let ring: Vec<P2> = (0..n).map(|k| [pos(k)[0], pos(k)[1]]).collect();
    let holes: Vec<Vec<P2>> =
        p.holes.iter().map(|h| h.iter().map(|q| [q.x, q.y]).collect()).collect();
    let open: f64 = holes.iter().map(|h| tr::signed_area(h).abs()).sum();
    let net = tr::signed_area(&ring).abs() - open;
    ex.intend(mul3(v, net));
    let convex = tr::is_convex(&ring);
    if !convex {
        ex.issues.push(Issue::warn("area_nonconvex", key.to_string(), p.key.clone()));
    }
    let mut rests = vec![];
    let mut pieces = vec![];
    for k in 0..n {
        let (pa, pb) = (pos(k), pos(k + 1));
        let len = norm3(sub3(pb, pa));
        let t = unit3(sub3(pb, pa));
        let mut cover = vec![];
        for (si, s) in inp.segs.iter().enumerate() {
            let m = &a.members[s.member];
            let (u, w) = (a.nodes[m.nodes[s.k]], a.nodes[m.nodes[s.k + 1]]);
            let su = on_piece([u.x, u.y, u.z], pa, t, len);
            let sw = on_piece([w.x, w.y, w.z], pa, t, len);
            if let (Some(su), Some(sw)) = (su, sw) {
                if (su - sw).abs() > 1e-9 {
                    cover.push((si, su, sw));
                }
            }
        }
        let (na, nb) = (p.nodes[k], p.nodes[(k + 1) % n]);
        let wall = a.panels.iter().any(|w| {
            w.role == "line_support" && w.nodes.contains(&na) && w.nodes.contains(&nb)
        });
        let rest = if !cover.is_empty() {
            Rest::Members(cover)
        } else if wall {
            Rest::Wall
        } else {
            Rest::None
        };
        let supported = !matches!(rest, Rest::None);
        pieces.push(Piece { a: ring[k], b: ring[(k + 1) % n], supported });
        rests.push((rest, pa, t, len));
    }
    let one = p.span.filter(|s| s.0 == 1).map(|s| s.1);
    let mut pl = match one {
        Some(deg) => tr::one_way(&pieces, deg),
        None => tr::two_way(&pieces),
    };
    // the nearest-edge rule splits only a convex outline exactly: keep at least the total
    let (sum, gross) = (pl.iter().map(PieceLoad::area).sum::<f64>(), net + open);
    if !convex && one.is_none() && sum > 0.0 {
        for l in &mut pl {
            for t in &mut l.trap {
                (t.1, t.3) = (t.1 * gross / sum, t.3 * gross / sum);
            }
            for p in &mut l.point {
                p.1 *= gross / sum;
            }
        }
    }
    tr::holes(&pieces, &mut pl, &holes, one);
    // a column that no carrying edge meets takes what of the slab is nearer to it than to any
    // edge; a one-way slab keeps the direction it was given
    let outside = |i: &usize| {
        let q = inp.frame.nodes[*i];
        !rests
            .iter()
            .any(|(r, pa, t, len)| !matches!(r, Rest::None) && on_piece(q, *pa, *t, *len).is_some())
    };
    let mut carried = 0.0;
    if one.is_none() && pieces.iter().any(|x| x.supported) {
        let free: Vec<usize> = under(a, inp, p)
            .0
            .into_iter()
            .filter(|i| outside(i))
            .collect();
        let part = take_nearer(inp, &free, &pieces, &mut pl, &ring, &holes);
        for (&n, &part) in free.iter().zip(&part).filter(|x| *x.1 > 0.0) {
            let area = (net + open) * part;
            put(inp, n, mul3(v, area), ex);
            carried += area;
        }
    }
    for (load, (rest, pa, t, len)) in pl.iter().zip(&rests) {
        carried += match rest {
            Rest::None => 0.0,
            Rest::Wall => {
                for (pt, ar) in samples(load, *pa, *t) {
                    push_resultant(&mut ex.info.walls, pt, mul3(v, ar), [0.0; 3]);
                }
                load.area()
            }
            Rest::Members(cover) => to_members(inp, load, cover, *len, v, ex),
        };
    }
    // what the edges leave over, of either sign: a gap beside a short beam, cells of an opening
    let rest = net - carried;
    // the same column under a one-way slab is only said
    if one.is_some() && carried > 0.5 * net && under(a, inp, p).0.iter().any(outside) {
        let note = "the edges take most of the slab, other columns under it get too little";
        ex.issues.push(Issue::warn(EDGES_TAKE_ALL, p.key.clone(), note));
    }
    if rest.abs() > 1e-9 * net.abs() {
        let (heads, flat) = under(a, inp, p);
        let at = if heads.is_empty() { flat } else { heads };
        carried += on_nodes(inp, &at, &ring, &holes, rest, v, ex);
        if at.is_empty() && rest < 0.0 && rests.iter().any(|r| matches!(r.0, Rest::Wall)) {
            let sum = (0..n).fold([0.0; 3], |s, k| add3(s, pos(k)));
            push_resultant(&mut ex.info.walls, mul3(sum, 1.0 / n as f64), mul3(v, rest), [0.0; 3]);
            carried += rest;
        }
    }
    let lost = net - carried;
    if lost.abs() > 1e-9 * net.abs().max(1e-12) {
        if lost > 0.0 {
            ex.info.lost = add3(ex.info.lost, mul3(v, lost));
        }
        let note = format!("{lost:.6} m2 of {net:.6} m2 reaches no support");
        ex.issues.push(Issue::warn("area_load_lost", key.to_string(), note));
    }
}

/// Solver nodes a panel can rest on: heads of columns below it, and nodes of other members that
/// do not rise from it. The foot of a column standing on the slab carries nothing.
fn under(a: &Analytical, inp: &CalcInput, p: &ddc_model::AnPanel) -> (Vec<usize>, Vec<usize>) {
    let (mut heads, mut flat) = (vec![], vec![]);
    for (i, n) in inp.an_node.iter().enumerate() {
        if !p.nodes.contains(n) && !p.inner.contains(n) {
            continue;
        }
        let (mut head, mut level) = (false, false);
        // a diagonal carries no floor: its top is no column head
        for s in inp
            .segs
            .iter()
            .filter(|s| a.members[s.member].kind != "brace")
        {
            let (u, w) = (
                a.members[s.member].nodes[s.k],
                a.members[s.member].nodes[s.k + 1],
            );
            if u != *n && w != *n {
                continue;
            }
            let far = if u == *n { w } else { u };
            let up = (a.nodes[far].z - a.nodes[*n].z) / s.len;
            head |= up < -0.5;
            level |= up <= 1e-6;
        }
        if head {
            heads.push(i);
        } else if level {
            flat.push(i);
        }
    }
    (heads, flat)
}

/// Puts `net` m2 of a slab on the solver nodes `at`, each with its share of the area nearest to
/// it; returns the area carried, none without such a node.
fn on_nodes(
    inp: &CalcInput,
    at: &[usize],
    ring: &[P2],
    holes: &[Vec<P2>],
    net: f64,
    v: P3,
    ex: &mut Ex,
) -> f64 {
    let mut cells: Vec<P2> = tr::cells(ring, 40).into_iter().map(|c| c.0).collect();
    cells.retain(|q| !holes.iter().any(|h| tr::inside(*q, h)));
    if at.is_empty() || cells.is_empty() {
        return 0.0;
    }
    let mut got = vec![0usize; at.len()];
    for q in &cells {
        let far = |n: usize| {
            let p = inp.frame.nodes[n];
            (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)
        };
        let near = (0..at.len()).min_by(|&i, &k| far(at[i]).total_cmp(&far(at[k])));
        got[near.unwrap_or(0)] += 1;
    }
    for (&n, &c) in at.iter().zip(&got).filter(|x| *x.1 > 0) {
        put(inp, n, mul3(v, net * c as f64 / cells.len() as f64), ex);
    }
    net
}

fn put(inp: &CalcInput, n: usize, f: P3, ex: &mut Ex) {
    push_resultant(&mut ex.info.applied, inp.frame.nodes[n], f, [0.0; 3]);
    ex.loads.push(FLoad::Node {
        node: n,
        f: [f[0], f[1], f[2], 0.0, 0.0, 0.0],
    });
}

/// Gives each node of `free` the part of the slab nearer to it than to a supporting edge or to
/// another of them, and takes every bit of it off the edge it came from, at the place along it.
/// Returns the share of the outline per node.
fn take_nearer(
    inp: &CalcInput,
    free: &[usize],
    pieces: &[Piece],
    loads: &mut [PieceLoad],
    ring: &[P2],
    holes: &[Vec<P2>],
) -> Vec<f64> {
    let mut part = vec![0.0; free.len()];
    if free.is_empty() {
        return part;
    }
    let cells = tr::cells(ring, 60);
    let outline = tr::signed_area(ring).abs();
    // how far a point is from an edge, and where along the edge that is
    let to_edge = |q: &P2, e: &Piece| {
        let (dx, dy) = (e.b[0] - e.a[0], e.b[1] - e.a[1]);
        let t = ((q[0] - e.a[0]) * dx + (q[1] - e.a[1]) * dy) / (dx * dx + dy * dy).max(1e-12);
        let t = t.clamp(0.0, 1.0);
        let gap = (q[0] - e.a[0] - t * dx).hypot(q[1] - e.a[1] - t * dy);
        (gap, t * dx.hypot(dy))
    };
    for (q, w) in cells
        .iter()
        .filter(|c| !holes.iter().any(|h| tr::inside(c.0, h)))
    {
        let edges: Vec<(usize, f64, f64)> = pieces
            .iter()
            .enumerate()
            .filter(|e| e.1.supported)
            .map(|(k, e)| {
                let (gap, s) = to_edge(q, e);
                (k, gap, s)
            })
            .collect();
        let edge = edges.iter().fold(f64::INFINITY, |a, e| a.min(e.1));
        let far = |i: usize| {
            let n = inp.frame.nodes[free[i]];
            (n[0] - q[0]).hypot(n[1] - q[1])
        };
        let near = (0..free.len()).fold(f64::INFINITY, |a, i| a.min(far(i)));
        if near >= edge {
            continue;
        }
        let tied: Vec<usize> = (0..free.len()).filter(|i| far(*i) < near + 1e-9).collect();
        for &i in &tied {
            part[i] += w / outline / tied.len() as f64;
        }
        let from: Vec<_> = edges.iter().filter(|e| e.1 < edge + 1e-9).collect();
        for e in &from {
            loads[e.0].point.push((e.2, -w / from.len() as f64));
        }
    }
    part
}

/// Resultant samples (point, area) of a piece load: trapezoids by Simpson, then the points.
fn samples(l: &PieceLoad, pa: P3, t: P3) -> Vec<(P3, f64)> {
    let mut v = vec![];
    for &(s0, d0, s1, d1) in &l.trap {
        let h = s1 - s0;
        for (wt, u) in [(1.0 / 6.0, 0.0), (4.0 / 6.0, 0.5), (1.0 / 6.0, 1.0)] {
            let d = d0 + (d1 - d0) * u;
            v.push((add3(pa, mul3(t, s0 + u * h)), wt * h * d));
        }
    }
    for &(s, ar) in &l.point {
        v.push((add3(pa, mul3(t, s)), ar));
    }
    v
}

/// Puts a piece load on the covering segments; returns the area carried.
fn to_members(
    inp: &CalcInput,
    l: &PieceLoad,
    cover: &[(usize, f64, f64)],
    len: f64,
    v: P3,
    ex: &mut Ex,
) -> f64 {
    let mut carried = 0.0;
    for &(si, su, sw) in cover {
        let s = &inp.segs[si];
        let (lo, hi) = (su.min(sw).max(0.0), su.max(sw).min(len));
        let m = s.flex / s.len;
        // member distance from its first node, on the flexible part
        let at = |x: f64| (if su <= sw { x - su } else { su - x }) * m;
        for &(s0, d0, s1, d1) in &l.trap {
            let (c0, c1) = (s0.max(lo), s1.min(hi));
            if c1 - c0 <= 1e-12 {
                continue;
            }
            let d = |x: f64| d0 + (d1 - d0) * (x - s0) / (s1 - s0);
            let (mut a1, mut a2, mut e1, mut e2) = (at(c0), at(c1), d(c0), d(c1));
            if a1 > a2 {
                std::mem::swap(&mut a1, &mut a2);
                std::mem::swap(&mut e1, &mut e2);
            }
            carried += 0.5 * (e1 + e2) * (c1 - c0);
            let k = 1.0 / m;
            ex.dist(inp, si, a1, a2, mul3(v, e1 * k), mul3(v, e2 * k), Axes::Global);
        }
        for &(x, ar) in &l.point {
            // a point on a shared node goes to the first covering segment only
            let first = cover.iter().find(|c| x >= c.1.min(c.2) - 1e-9 && x <= c.1.max(c.2) + 1e-9);
            if first.map(|c| c.0) != Some(si) {
                continue;
            }
            carried += ar;
            ex.point(inp, si, at(x.clamp(lo, hi)).clamp(0.0, s.flex), mul3(v, ar), Axes::Global);
        }
    }
    carried
}

/// A line load on a wall: the frame does not carry walls, so it joins what stands on them.
fn wall_line(a: &Analytical, l: &Load, t: &str, dir: P3, ex: &mut Ex) {
    let top: Vec<P3> = a.panel_of(t).map_or_else(Vec::new, |j| {
        a.panels[j].nodes.iter().map(|n| a.nodes[*n]).map(|q| [q.x, q.y, q.z]).collect()
    });
    let z = top.iter().map(|p| p[2]).fold(f64::MIN, f64::max);
    let top: Vec<P3> = top.into_iter().filter(|p| p[2] > z - 0.01).collect();
    let mut ends = ([0.0; 3], [0.0; 3], 0.0);
    for (i, p) in top.iter().enumerate() {
        for q in &top[i + 1..] {
            let len = norm3(sub3(*q, *p));
            if len > ends.2 {
                ends = (*p, *q, len);
            }
        }
    }
    let (pa, pb, len) = ends;
    if len <= 0.0 {
        ex.issues.push(Issue::warn("bad_target", format!("l:{}", l.id), t.to_string()));
        return;
    }
    let q1 = num(&l.value, "q1").unwrap_or(0.0);
    let q2 = num(&l.value, "q2").unwrap_or(q1);
    let x1 = num(&l.value, "x1").unwrap_or(0.0).min(len);
    let x2 = num(&l.value, "x2").unwrap_or(len).min(len);
    let f = mul3(dir, (q1 + q2) / 2.0 * (x2 - x1));
    let share = if (q1 + q2).abs() > 0.0 { (q1 + 2.0 * q2) / (3.0 * (q1 + q2)) } else { 0.5 };
    let at = x1 + (x2 - x1) * share;
    ex.intend(f);
    push_resultant(&mut ex.info.walls, add3(pa, mul3(sub3(pb, pa), at / len)), f, [0.0; 3]);
}

#[cfg(test)]
mod wall_line_tests {
    use ddc_model::{LayerSpec, Load, LoadCase, Model, WallSpec};

    #[test]
    fn a_line_load_on_a_wall_is_counted_on_the_walls() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("A", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let wall = m.add_wall(&w).unwrap();
        let c = LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        let lcase = m.add_load_case(&c).unwrap();
        let load = Load {
            id: 0,
            lcase,
            kind: "line".into(),
            target: format!("p:wall:{wall}"),
            frame: "global".into(),
            dir: "-z".into(),
            value: serde_json::json!({"q1": 4000.0}),
            grp: None,
            locked: false,
            src: "manual".into(),
            why: None,
        };
        m.add_load(&load).unwrap();
        let inp = crate::adapter::build_input(&m, None).unwrap();
        // 6 m x 4 kN/m
        assert!((inp.cases[0].walls[2] + 24_000.0).abs() < 1.0, "{:?}", inp.cases[0].walls);
        assert!((inp.cases[0].intended[2] + 24_000.0).abs() < 1.0);
        assert!(!inp.issues.iter().any(|i| i.code == "bad_target"));
    }
}

