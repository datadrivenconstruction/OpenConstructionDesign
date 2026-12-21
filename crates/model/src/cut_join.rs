// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How the parts a section cuts meet on the drawing. The bodies of a model overlap where walls,
//! floors and roofs meet; a drawing shows each point once. Where two cut parts overlap the one
//! that carries more keeps the place, one material reads as one body, the layers of an element
//! are parted by a thin line, and nothing behind the plane shows through a cut face.

use std::collections::HashSet;

use ddc_geom::poly::{area, subtract};
use ddc_geom::predicates::point_in_ring;
use ddc_geom::{v2, V2};

use crate::material_look::look_of;
use crate::views::ViewPrim;

type P = (f64, f64);
type Rings = (Vec<V2>, Vec<Vec<V2>>);

/// Parts this close stand against each other, m.
const TOUCH: f64 = 1e-3;
/// A line this close to a cut outline is that outline, m.
const ON: f64 = 2e-4;
/// Pieces smaller than this are rounding, m2.
const LEAST: f64 = 1e-6;

/// What a line around a cut part divides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutEdge {
    /// The cut from what is not cut: the heavy line.
    Outer,
    /// Two elements of different materials.
    Joint,
    /// Two layers of one element.
    Layer,
    /// The face of the ground.
    Ground,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CutLine {
    pub pts: Vec<P>,
    pub closed: bool,
    pub kind: CutEdge,
    /// Thickness of the thinnest part the line bounds, m.
    pub thin: f64,
    /// Thickness of the thickest layer of its element, m.
    pub body: f64,
    /// Bounds a layer that carries its element.
    pub core: bool,
}

/// What a stretch of an outline is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stretch {
    kind: CutEdge,
    thin: f64,
    body: f64,
    core: bool,
}

/// The primitives of a view with the cuts joined.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Joined {
    pub prims: Vec<ViewPrim>,
    /// Lines of the cut `prims[i]`; empty for every other primitive.
    pub lines: Vec<Vec<CutLine>>,
    /// Whether `prims[i]` is a cut part that carries its element.
    pub core: Vec<bool>,
}

/// The building's own bodies: they give way to each other. Openings, services, reinforcement
/// and furniture stand in them and keep their outline.
fn fabric(table: &str) -> Option<i32> {
    Some(match table {
        "col" => 60,
        "beam" | "brace" | "truss" | "beam_system" => 50,
        "footing" | "iso_footing" | "strip_footing" | "raft" => 45,
        "slab" | "roof" | "stair" | "ramp" => 40,
        "wall" => 30,
        "mesh" | "solid" => 20,
        "ceiling" => 10,
        "toposolid" => 0,
        _ => return None,
    })
}

/// How much a material carries: the stronger runs through where two parts meet.
fn strength(material: &str) -> i32 {
    match look_of(material).map(|l| l.key) {
        Some("steel" | "iron") => 95,
        Some("concrete") => 90,
        Some("masonry" | "brick" | "stone") => 80,
        Some("timber") => 70,
        None => 60,
        Some("insulation") => 30,
        Some("gravel" | "soil") => 5,
        Some(_) => 20,
    }
}

/// A material placed as one mass: two elements of it join without a line. Members of steel and
/// timber stay separate pieces.
fn runs_on(material: &str) -> bool {
    !matches!(look_of(material).map(|l| l.key), Some("steel" | "iron" | "copper" | "aluminium" | "timber" | "bark"))
}

struct Region {
    prim: usize,
    table: &'static str,
    element: i64,
    material: String,
    rings: Rings,
    rank: (i32, i32),
    /// A layer that carries the element.
    core: bool,
    /// Own thickness and that of the thickest layer of the element.
    wide: f64,
    body: f64,
    fabric: bool,
    lo: V2,
    hi: V2,
}

fn bounds(r: &[V2]) -> (V2, V2) {
    let start = (v2(f64::INFINITY, f64::INFINITY), v2(f64::NEG_INFINITY, f64::NEG_INFINITY));
    r.iter().fold(start, |(l, h), p| (v2(l.x.min(p.x), l.y.min(p.y)), v2(h.x.max(p.x), h.y.max(p.y))))
}

fn size(r: &Rings) -> f64 {
    area(&r.0).abs() - r.1.iter().map(|h| area(h).abs()).sum::<f64>()
}

/// Mean width of a long part.
fn width(r: &Rings) -> f64 {
    let n = r.0.len();
    let round: f64 = (0..n).map(|i| (r.0[(i + 1) % n] - r.0[i]).len()).sum();
    2.0 * size(r) / round.max(1e-9)
}

fn from_edge(p: V2, ring: &[V2]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, d) = (ring[i], ring[(i + 1) % n] - ring[i]);
            let t = ((p - a).dot(d) / d.dot(d).max(1e-18)).clamp(0.0, 1.0);
            (p - (a + d * t)).len()
        })
        .fold(f64::INFINITY, f64::min)
}

impl Region {
    fn holds(&self, p: V2) -> bool {
        p.x >= self.lo.x
            && p.x <= self.hi.x
            && p.y >= self.lo.y
            && p.y <= self.hi.y
            && point_in_ring(p, &self.rings.0) == 1
            && self.rings.1.iter().all(|h| point_in_ring(p, h) < 0)
    }

    /// Inside the part or on its outline.
    fn covers(&self, p: V2) -> bool {
        let near = p.x >= self.lo.x - ON && p.x <= self.hi.x + ON && p.y >= self.lo.y - ON && p.y <= self.hi.y + ON;
        near && (self.holds(p) || std::iter::once(&self.rings.0).chain(&self.rings.1).any(|r| from_edge(p, r) <= ON))
    }

    fn near(&self, lo: V2, hi: V2, by: f64) -> bool {
        self.lo.x < hi.x + by && self.hi.x > lo.x - by && self.lo.y < hi.y + by && self.hi.y > lo.y - by
    }

    fn same(&self, o: &Region) -> bool {
        self.table == o.table && self.element == o.element
    }

    fn one_body(&self, o: &Region) -> bool {
        let named = |s: &str| s.trim().to_lowercase();
        self.fabric && o.fabric && named(&self.material) == named(&o.material) && (self.same(o) || self.core == o.core && runs_on(&self.material))
    }

    fn footing(&self) -> bool {
        matches!(self.table, "footing" | "iso_footing" | "strip_footing" | "raft")
    }

    /// A layer that lies on a floor and does not carry it.
    fn topping(&self) -> bool {
        self.table == "slab" && !self.core && self.wide < 0.0
    }

    /// `self` keeps the place where it overlaps `o`.
    fn beats(&self, o: &Region) -> bool {
        (self.rank, std::cmp::Reverse(self.prim)) > (o.rank, std::cmp::Reverse(o.prim))
    }

    /// The part as outlines without holes.
    fn solid_rings(&self) -> Vec<Vec<V2>> {
        let mut todo = vec![self.rings.clone()];
        let mut out = vec![];
        while let Some((r, holes)) = todo.pop() {
            let Some(h) = holes.first() else {
                out.push(r);
                continue;
            };
            let (lo, hi) = bounds(&r);
            let (a, b) = bounds(h);
            let x = (a.x + b.x) / 2.0;
            let side = |x0: f64, x1: f64| vec![v2(x0, lo.y - 1.0), v2(x1, lo.y - 1.0), v2(x1, hi.y + 1.0), v2(x0, hi.y + 1.0)];
            let host: Vec<Vec<V2>> = std::iter::once(r.clone()).chain(holes.iter().cloned()).collect();
            let halves = [side(lo.x - 1.0, x), side(x, hi.x + 1.0)].map(|s| subtract(&host, &[s]));
            match halves {
                [Some(p), Some(q)] if p.iter().chain(&q).all(|s| s.1.len() < holes.len()) => todo.extend(p.into_iter().chain(q)),
                _ => return vec![],
            }
        }
        out
    }
}

/// Parameters where a→b meets or runs along the outline of `r`, 0 and 1 included.
fn stops(a: V2, b: V2, r: &Region, ts: &mut Vec<f64>) {
    let d = b - a;
    let l = d.len();
    for ring in std::iter::once(&r.rings.0).chain(&r.rings.1) {
        let n = ring.len();
        for i in 0..n {
            let (c, e) = (ring[i], ring[(i + 1) % n] - ring[i]);
            if d.cross(c - a).abs() <= TOUCH * l {
                ts.push((c - a).dot(d) / (l * l));
            }
            let den = d.cross(e);
            if den.abs() > 1e-12 * l * e.len() {
                let (t, s) = ((c - a).cross(e) / den, (c - a).cross(d) / den);
                if (-1e-6..=1.0 + 1e-6).contains(&s) {
                    ts.push(t);
                }
            }
        }
    }
}

fn settle(mut ts: Vec<f64>, l: f64) -> Vec<f64> {
    ts.extend([0.0, 1.0]);
    ts.retain(|t| (0.0..=1.0).contains(t));
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|b, a| (*b - *a) * l < 1e-6);
    // the end itself stays, not a stop a hair before it
    if let Some(t) = ts.last_mut() {
        *t = 1.0;
    }
    ts
}

fn read(prims: &[ViewPrim]) -> Vec<Region> {
    let mut out: Vec<Region> = vec![];
    for (prim, p) in prims.iter().enumerate() {
        let ViewPrim::SectionCut { table, element, material, rings, holes } = p else { continue };
        let pts = |r: &[P]| r.iter().map(|&(x, y)| v2(x, y)).collect::<Vec<_>>();
        let rings = (pts(rings), holes.iter().map(|h| pts(h)).collect::<Vec<_>>());
        if rings.0.len() < 3 {
            continue;
        }
        let (lo, hi) = bounds(&rings.0);
        let place = fabric(table);
        let rank = (if *table == "toposolid" { 0 } else { strength(material) }, place.unwrap_or(0));
        let wide = width(&rings);
        out.push(Region { wide, body: wide, prim, table, element: *element, material: material.clone(), rings, rank, core: true, fabric: place.is_some(), lo, hi });
    }
    // a screed is concrete too, yet the floor stands on the thick layer: of the layers of one
    // element in its strongest class, those thinner than half the thickest only cover it
    let mut order: Vec<usize> = (0..out.len()).filter(|&i| out[i].fabric).collect();
    order.sort_by_key(|&i| (out[i].table, out[i].element));
    let groups: Vec<Vec<usize>> = order.chunk_by(|&a, &b| out[a].same(&out[b])).map(<[usize]>::to_vec).collect();
    for group in &groups {
        let top = group.iter().map(|&i| out[i].rank.0).max().unwrap_or(0);
        let w: Vec<f64> = group.iter().map(|&i| width(&out[i].rings)).collect();
        let most = group.iter().zip(&w).filter(|(&i, _)| out[i].rank.0 == top).map(|(_, w)| *w).fold(0.0, f64::max);
        let body = w.iter().copied().fold(0.0, f64::max);
        for (&i, w) in group.iter().zip(&w) {
            out[i].body = body;
            out[i].core = out[i].rank.0 == top && *w >= most / 2.0;
            if out[i].rank.0 == top && !out[i].core {
                out[i].rank.0 = top.min(40);
            }
        }
    }
    out
}

/// The layers on a floor end at the face of a wall that stands on the same footing: the wall
/// bears on the footing, not on them.
fn beds(whole: Vec<Region>) -> Vec<Region> {
    let mut out: Vec<Region> = vec![];
    let mut under: Vec<(usize, Vec<Rings>)> = vec![];
    for (i, r) in whole.iter().enumerate().filter(|(_, r)| r.topping()) {
        let mut strips = vec![];
        for f in whole.iter().filter(|f| f.footing() && overlap(r, f)) {
            for w in whole.iter().filter(|w| w.table == "wall" && (w.lo.y - f.hi.y).abs() < 0.05 && w.near(f.lo, f.hi, 0.05)) {
                let (a, b) = (v2(w.lo.x, f.lo.y), v2(w.hi.x, f.hi.y));
                let rings = (vec![a, v2(b.x, a.y), b, v2(a.x, b.y)], vec![]);
                strips.push(Region { rings, lo: a, hi: b, material: String::new(), ..*f });
            }
        }
        if let Some(v) = (!strips.is_empty()).then(|| cut_by(r, &strips.iter().collect::<Vec<_>>())).flatten() {
            under.push((i, v));
        }
    }
    let mut under = under.into_iter().peekable();
    for (i, r) in whole.into_iter().enumerate() {
        match under.next_if(|u| u.0 == i) {
            Some((_, v)) => out.extend(v.into_iter().map(|rings| {
                let (lo, hi) = bounds(&rings.0);
                Region { rings, lo, hi, material: r.material.clone(), ..r }
            })),
            None => out.push(r),
        }
    }
    out
}

/// Pairs of parts whose boxes meet, both ways.
fn neighbours(rs: &[Region]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..rs.len()).collect();
    order.sort_by(|&a, &b| rs[a].lo.x.total_cmp(&rs[b].lo.x));
    let mut out = vec![vec![]; rs.len()];
    let mut open: Vec<usize> = vec![];
    for &i in &order {
        open.retain(|&j| rs[j].hi.x + 2.0 * TOUCH >= rs[i].lo.x);
        for &j in &open {
            if rs[i].near(rs[j].lo, rs[j].hi, 2.0 * TOUCH) {
                out[i].push(j);
                out[j].push(i);
            }
        }
        open.push(i);
    }
    out.iter_mut().for_each(|v| v.sort_unstable());
    out
}

fn overlap(a: &Region, b: &Region) -> bool {
    a.near(b.lo, b.hi, -1e-6)
}

fn cut_by(r: &Region, by: &[&Region]) -> Option<Vec<Rings>> {
    let host: Vec<Vec<V2>> = std::iter::once(r.rings.0.clone()).chain(r.rings.1.iter().cloned()).collect();
    let cuts: Vec<Vec<V2>> = by.iter().flat_map(|b| b.solid_rings()).collect();
    let mut v = subtract(&host, &cuts)?;
    v.retain(|p| size(p) > LEAST && width(p) > 1e-4);
    Some(v)
}

/// A point inside `r`.
fn within(r: &Rings) -> Option<V2> {
    let pts: Vec<V2> = r.0.iter().chain(r.1.iter().flatten()).copied().collect();
    let faces = ddc_geom::mesh_ops::triangulate_region(&r.0, &r.1)?;
    let faces = faces.into_iter().map(|t| t.map(|i| pts[i]));
    faces.max_by(|a, b| tri(a).total_cmp(&tri(b))).map(|t| (t[0] + t[1] + t[2]) * (1.0 / 3.0))
}

fn tri(t: &[V2; 3]) -> f64 {
    (t[1] - t[0]).cross(t[2] - t[0]).abs()
}

/// Joins the cuts of a view; the primitives of a view without a cut come back as they are.
pub fn join(prims: &[ViewPrim]) -> Joined {
    let whole = beds(read(prims));
    if whole.is_empty() {
        return Joined { prims: prims.to_vec(), lines: vec![vec![]; prims.len()], core: vec![false; prims.len()] };
    }
    let near = neighbours(&whole);
    // the element a carrying layer cuts right through ends there: a stub of it left inside the
    // stronger element, between its layers, belongs to that element
    let mut ends: HashSet<((&str, i64), (&str, i64))> = HashSet::new();
    for (i, r) in whole.iter().enumerate().filter(|(_, r)| r.fabric && r.core) {
        for &j in &near[i] {
            let o = &whole[j];
            if !o.fabric || !o.core || r.same(o) || !overlap(r, o) || !o.beats(r) {
                continue;
            }
            let Some(mut parts) = cut_by(r, &[o]).filter(|p| p.len() > 1) else { continue };
            parts.sort_by(|a, b| size(b).total_cmp(&size(a)));
            let stub = |p: &Rings| within(p).is_some_and(|q| whole.iter().any(|w| w.same(o) && w.holds(q)));
            if parts[1..].iter().any(stub) {
                ends.insert(((r.table, r.element), (o.table, o.element)));
            }
        }
    }
    let key = |r: &Region| (r.table, r.element);
    let wins = |a: &Region, b: &Region| {
        // a footing that reaches up into the floor is cast up to its layers
        if a.topping() && b.footing() || a.footing() && b.topping() {
            return a.topping();
        }
        if ends.contains(&(key(b), key(a))) {
            return true;
        }
        !ends.contains(&(key(a), key(b))) && a.beats(b)
    };
    let mut parts: Vec<Region> = vec![];
    for (i, r) in whole.iter().enumerate() {
        let by: Vec<&Region> = near[i]
            .iter()
            .map(|&j| &whole[j])
            .filter(|o| r.fabric && o.fabric && overlap(r, o) && (!r.same(o) || r.one_body(o)) && wins(o, r))
            .collect();
        let left = if by.is_empty() { None } else { cut_by(r, &by) };
        for rings in left.unwrap_or_else(|| vec![r.rings.clone()]) {
            let (lo, hi) = bounds(&rings.0);
            parts.push(Region { rings, lo, hi, material: r.material.clone(), ..*r });
        }
    }
    let drawn = outlines(&parts);
    let shades = Shades::of(&whole);
    let mut out = Joined::default();
    let mut next = parts.iter().zip(drawn).peekable();
    for (i, p) in prims.iter().enumerate() {
        match p {
            ViewPrim::SectionCut { table, element, material, rings, .. } if rings.len() >= 3 => {
                while let Some((r, lines)) = next.next_if(|(r, _)| r.prim == i) {
                    let pts = |v: &[V2]| v.iter().map(|q| (q.x, q.y)).collect::<Vec<P>>();
                    out.prims.push(ViewPrim::SectionCut {
                        table,
                        element: *element,
                        material: material.clone(),
                        rings: pts(&r.rings.0),
                        holes: r.rings.1.iter().map(|h| pts(h)).collect(),
                    });
                    out.lines.push(lines);
                    out.core.push(r.fabric && r.core && r.table != "toposolid");
                }
            }
            // a break line is drawn over the cut it ends
            ViewPrim::Edge { table, element, class, a, b } if *table != "break" => {
                for (a, b) in shades.leaves(v2(a.0, a.1), v2(b.0, b.1)) {
                    out.prims.push(ViewPrim::Edge { table, element: *element, class: *class, a: (a.x, a.y), b: (b.x, b.y) });
                    out.lines.push(vec![]);
                    out.core.push(false);
                }
            }
            _ => {
                out.prims.push(p.clone());
                out.lines.push(vec![]);
                out.core.push(false);
            }
        }
    }
    out
}

/// The cut faces over a grid of columns, for hiding what lies behind them.
struct Shades<'a> {
    rs: &'a [Region],
    x0: f64,
    step: f64,
    cols: Vec<Vec<usize>>,
}

impl<'a> Shades<'a> {
    fn of(rs: &'a [Region]) -> Self {
        let (x0, x1) = rs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), r| (l.min(r.lo.x), h.max(r.hi.x)));
        let n = rs.len().clamp(1, 512);
        let step = ((x1 - x0) / n as f64).max(1e-3);
        let mut s = Shades { rs, x0, step, cols: vec![vec![]; n] };
        for (i, r) in rs.iter().enumerate() {
            for c in s.span(r.lo.x - ON, r.hi.x + ON) {
                s.cols[c].push(i);
            }
        }
        s
    }

    fn span(&self, lo: f64, hi: f64) -> std::ops::RangeInclusive<usize> {
        let at = |x: f64| (((x - self.x0) / self.step).floor().max(0.0) as usize).min(self.cols.len() - 1);
        at(lo)..=at(hi)
    }

    /// The parts of a→b that no cut face hides.
    fn leaves(&self, a: V2, b: V2) -> Vec<(V2, V2)> {
        let l = (b - a).len();
        let (lo, hi) = bounds(&[a, b]);
        let mut by: Vec<usize> = self.cols[self.span(lo.x, hi.x)].iter().flatten().copied().filter(|&i| self.rs[i].near(lo, hi, ON)).collect();
        by.sort_unstable();
        by.dedup();
        if by.is_empty() || l < 1e-9 {
            return vec![(a, b)];
        }
        let mut ts = vec![];
        by.iter().for_each(|&i| stops(a, b, &self.rs[i], &mut ts));
        let ts = settle(ts, l);
        let mut out: Vec<(V2, V2)> = vec![];
        let mut last = f64::NEG_INFINITY;
        for w in ts.windows(2) {
            let m = a + (b - a) * ((w[0] + w[1]) / 2.0);
            if (w[1] - w[0]) * l < ON || by.iter().any(|&i| self.rs[i].covers(m)) {
                continue;
            }
            let q = a + (b - a) * w[1];
            match out.last_mut() {
                Some(o) if last == w[0] => o.1 = q,
                _ => out.push((a + (b - a) * w[0], q)),
            }
            last = w[1];
        }
        out
    }
}

/// The lines around each part, every shared line once.
fn outlines(parts: &[Region]) -> Vec<Vec<CutLine>> {
    let near = neighbours(parts);
    let mut out = vec![];
    for (i, r) in parts.iter().enumerate() {
        let by: Vec<usize> = near[i].iter().copied().filter(|&j| r.fabric && parts[j].fabric).collect();
        let mut lines = vec![];
        for ring in std::iter::once(&r.rings.0).chain(&r.rings.1) {
            let n = ring.len();
            // the part lies to the left of an outline that runs counter-clockwise
            let hole = !std::ptr::eq(ring, &r.rings.0);
            let out_left = (area(ring) > 0.0) == hole;
            let mut run: Vec<(V2, V2, Option<Stretch>)> = vec![];
            for k in 0..n {
                let (a, b) = (ring[k], ring[(k + 1) % n]);
                let l = (b - a).len();
                if l < 1e-9 {
                    continue;
                }
                let d = (b - a) * (1.0 / l);
                let side = if out_left { v2(-d.y, d.x) } else { v2(d.y, -d.x) };
                let (lo, hi) = bounds(&[a, b]);
                let beside: Vec<usize> = by.iter().copied().filter(|&j| parts[j].near(lo, hi, 2.0 * TOUCH)).collect();
                let mut ts = vec![];
                beside.iter().for_each(|&j| stops(a, b, &parts[j], &mut ts));
                for w in settle(ts, l).windows(2) {
                    let (p, q) = (a + (b - a) * w[0], a + (b - a) * w[1]);
                    let probe = (p + q) * 0.5 + side * TOUCH;
                    let own = |kind| Stretch { kind, thin: r.wide, body: r.body, core: r.core };
                    let kind = match beside.iter().find(|&&j| parts[j].holds(probe)) {
                        None if r.table == "toposolid" => Some(own(CutEdge::Ground)),
                        None => Some(own(CutEdge::Outer)),
                        Some(&j) => {
                            let o = &parts[j];
                            let both = |kind, core| Stretch { kind, thin: r.wide.min(o.wide), body: r.body.min(o.body), core };
                            match (r.table == "toposolid", o.table == "toposolid") {
                                (false, true) => Some(own(CutEdge::Outer)),
                                (true, false) => None,
                                _ if r.one_body(o) || j < i => None,
                                _ if r.same(o) => Some(both(CutEdge::Layer, r.core || o.core)),
                                _ => Some(both(CutEdge::Joint, r.core || o.core)),
                            }
                        }
                    };
                    match run.last_mut() {
                        Some(s) if s.2 == kind && w[0] > 0.0 => s.1 = q,
                        _ => run.push((p, q, kind)),
                    }
                }
            }
            chain(run, &mut lines);
        }
        out.push(lines);
    }
    out
}

/// Runs of pieces of one kind around a ring as lines.
fn chain(mut run: Vec<(V2, V2, Option<Stretch>)>, out: &mut Vec<CutLine>) {
    let Some(first) = run.first().map(|s| s.2) else { return };
    let turn = run.iter().position(|s| s.2 != first);
    let Some(at) = turn else {
        if let Some(Stretch { kind, thin, body, core }) = first {
            out.push(CutLine { pts: run.iter().map(|s| (s.0.x, s.0.y)).collect(), closed: true, kind, thin, body, core });
        }
        return;
    };
    run.rotate_left(at);
    for g in run.chunk_by(|a, b| a.2 == b.2) {
        if let Some(Stretch { kind, thin, body, core }) = g[0].2 {
            let mut pts: Vec<P> = g.iter().map(|s| (s.0.x, s.0.y)).collect();
            let e = g[g.len() - 1].1;
            pts.push((e.x, e.y));
            out.push(CutLine { pts, closed: false, kind, thin, body, core });
        }
    }
}

#[cfg(test)]
#[path = "cut_join_tests.rs"]
mod tests;
