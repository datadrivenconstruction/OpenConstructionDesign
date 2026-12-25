// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What keeps a view readable on paper: room tags fitted to the walls about them, lines that stop
//! at the texts standing on them, and the heavier contour of an elevation.

use ddc_geom::cancel::requested;
use std::collections::HashMap;

use ddc_model::{LineClass, Tag, TagCat, ViewPrim};

use super::annot::text_width;
use super::set::clip_seg;
use super::{tag_half, tag_lines, Mark, BEYOND, DIMS, GRID, HATCH, LEVELS, OPEN, PROJ, TAGS};

pub(super) type Seg = ([f64; 2], [f64; 2]);
pub(super) type Box4 = [f64; 4];

/// Space a text keeps from the lines that stop at it, mm.
const HALO: f64 = 0.3;
/// Side of a cell of the text index, mm.
const CELL: f64 = 20.0;
/// Width of a column of the elevation contour, mm, and the most columns of one view.
const COLUMN: f64 = 0.2;
const COLUMNS: usize = 8000;

pub(super) fn crosses(s: &Seg, b: Box4) -> bool {
    clip_seg(s.0, s.1, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).is_some()
}

fn box_of(s: &Seg) -> Box4 {
    [s.0[0].min(s.1[0]), s.0[1].min(s.1[1]), s.0[0].max(s.1[0]), s.0[1].max(s.1[1])]
}

/// Lines of a view by the cells their boxes touch, for the many rooms that ask for those about them.
pub(super) struct Lines<'a> {
    segs: &'a [Seg],
    lo: [f64; 2],
    step: [f64; 2],
    n: [usize; 2],
    cells: Vec<Vec<u32>>,
    /// Lines over more than `WIDE` cells: every question looks at them.
    wide: Vec<u32>,
}

impl<'a> Lines<'a> {
    pub(super) fn of(segs: &'a [Seg]) -> Self {
        const MOST: f64 = 128.0;
        const WIDE: usize = 512;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        // asked of the ends: the box of a line with one lost coordinate looks whole
        let whole = |s: &Seg| s.0.iter().chain(&s.1).all(|v| v.is_finite());
        for b in segs.iter().filter(|s| whole(s)).map(box_of) {
            for k in 0..2 {
                lo[k] = lo[k].min(b[k]);
                hi[k] = hi[k].max(b[k + 2]);
            }
        }
        if lo[0] > hi[0] {
            (lo, hi) = ([0.0; 2], [0.0; 2]);
        }
        let step = [0, 1].map(|k| ((hi[k] - lo[k]) / MOST).max(CELL));
        let n = [0, 1].map(|k| ((hi[k] - lo[k]) / step[k]).floor() as usize + 1);
        let mut out = Lines { segs, lo, step, n, cells: vec![vec![]; n[0] * n[1]], wide: vec![] };
        for (i, s) in segs.iter().enumerate() {
            let [x0, y0, x1, y1] = out.span(box_of(s));
            if !whole(s) || (x1 - x0 + 1) * (y1 - y0 + 1) > WIDE {
                out.wide.push(i as u32);
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    out.cells[y * n[0] + x].push(i as u32);
                }
            }
        }
        out
    }

    fn span(&self, b: Box4) -> [usize; 4] {
        [0, 1, 2, 3].map(|i| {
            let k = i % 2;
            (((b[i] - self.lo[k]) / self.step[k]).floor().max(0.0) as usize).min(self.n[k] - 1)
        })
    }

    /// The lines that cross `b`, in the order of the view.
    pub(super) fn across(&self, b: Box4) -> Vec<&'a Seg> {
        /// Rounding of the cut itself, mm.
        const NEAR: f64 = 1e-3;
        let [x0, y0, x1, y1] = self.span([b[0] - NEAR, b[1] - NEAR, b[2] + NEAR, b[3] + NEAR]);
        let mut on = self.wide.clone();
        for y in y0..=y1 {
            for x in x0..=x1 {
                on.extend(&self.cells[y * self.n[0] + x]);
            }
        }
        on.sort_unstable();
        on.dedup();
        on.into_iter().map(|i| &self.segs[i as usize]).filter(|s| crosses(s, b)).collect()
    }
}

/// Edges of everything a view cuts, on paper: no tag and no figure stands on them.
pub(super) fn cut_edges(prims: &[ViewPrim], tf: &dyn Fn((f64, f64)) -> [f64; 2]) -> Vec<Seg> {
    let mut out = vec![];
    let mut ring = |r: &[(f64, f64)]| {
        for k in 0..r.len() {
            out.push((tf(r[k]), tf(r[(k + 1) % r.len()])));
        }
    };
    for p in prims {
        match p {
            ViewPrim::Cut { ring: r, .. } => ring(r),
            ViewPrim::SectionCut { rings, holes, .. } => {
                ring(rings);
                holes.iter().for_each(|h| ring(h));
            }
            _ => {}
        }
    }
    out
}

/// The lines of `tag` as it reads with its head at `c`. A room tag that would lie on a wall first
/// gives up its finish (the finishes schedule has it), then puts the name under the number, then
/// all in one line; one that fits in no form keeps all its lines. Returns how far down that list it went as well.
pub(super) fn tag_words(tag: &Tag, unit: &str, sep: &str, finish: bool, th: f64, c: [f64; 2], walls: &[Seg]) -> (Vec<String>, usize) {
    let full = tag_lines(tag, unit, sep, finish);
    if tag.cat != TagCat::Room {
        return (full, 0);
    }
    let on_wall = |l: &[String]| {
        let (hw, hh) = tag_half(tag.cat, l, th);
        let b = [c[0] - hw, c[1] - hh, c[0] + hw, c[1] + hh];
        walls.iter().any(|s| crosses(s, b))
    };
    if !on_wall(&full) {
        return (full, 0);
    }
    let short = tag_lines(tag, unit, sep, false);
    let mut narrow = short.clone();
    let name = tag.text.name.trim();
    if let Some(num) = narrow[0].strip_suffix(name).map(|s| s.trim_end().to_string()).filter(|s| !s.is_empty() && !name.is_empty()) {
        narrow[0] = num;
        narrow.insert(1, name.to_string());
    }
    let flat = vec![short.join(" ")];
    for (k, l) in [short, narrow, flat].into_iter().enumerate() {
        if !on_wall(&l) {
            return (l, k + 1);
        }
    }
    (full, 0)
}

/// Body edges a view shows beyond its cut, on paper; a text stands beside them where it can.
pub(super) fn seen_edges(prims: &[ViewPrim], quiet: &dyn Fn(&ViewPrim) -> bool, tf: &dyn Fn((f64, f64)) -> [f64; 2]) -> Vec<Seg> {
    prims
        .iter()
        .filter(|p| !quiet(p))
        .filter_map(|p| match p {
            ViewPrim::Edge { class: LineClass::Projection | LineClass::Beyond, a, b, .. } => Some((tf(*a), tf(*b))),
            _ => None,
        })
        .collect()
}

/// How far a room's name (box `r`) moves within the room's cut of size `room` about `at` to
/// stand off stairs and slabs the view cuts and beside the doors behind it.
/// A search stopped halfway has no place: the caller then ends with an error.
pub(super) fn shift_in(r: Box4, at: [f64; 2], room: [f64; 2], soft: &Lines, cut: &Lines) -> [f64; 2] {
    shift_counted(r, at, room, soft, cut).0
}

/// The prices of a cut line and of an edge under the name, in mm of moving; the search step.
const CUT_LINE: f64 = 100.0;
const EDGE: f64 = 10.0;
const STEP: f64 = 1.0;
/// A name further than this from the middle of its room is no longer read as its name, mm.
const REACH: f64 = 150.0;

/// The lines a name may meet in its room, and the box of the name.
struct Under {
    cut: Vec<(Seg, Box4)>,
    soft: Vec<(Seg, Box4)>,
    name: Box4,
    looks: std::cell::Cell<usize>,
    places: std::cell::Cell<usize>,
}

impl Under {
    /// The price of the name moved by `d`; None once it is over `most`. Only lines whose box
    /// reaches the name are cut with it.
    fn price(&self, d: [f64; 2], most: f64) -> Option<f64> {
        /// Rounding of the cut itself, mm.
        const NEAR: f64 = 1e-3;
        self.places.set(self.places.get() + 1);
        let r = self.name;
        // the clearance goes on last: rounded another way, a line on the very edge counts or not
        let b = [r[0] + d[0] - 0.5, r[1] + d[1] - 0.5, r[2] + d[0] + 0.5, r[3] + d[1] + 0.5];
        let way = d[0].hypot(d[1]);
        let (mut cut, mut soft) = (0.0, 0.0);
        let mut c = way;
        for (of, n) in [(&self.cut, 0), (&self.soft, 1)] {
            for (s, q) in of {
                self.looks.set(self.looks.get() + 1);
                if q[0] > b[2] + NEAR || q[2] < b[0] - NEAR || q[1] > b[3] + NEAR || q[3] < b[1] - NEAR || !crosses(s, b) {
                    continue;
                }
                if n == 0 {
                    cut += 1.0;
                } else {
                    soft += 1.0;
                }
                c = way + CUT_LINE * cut + EDGE * soft;
                if c > most {
                    return None;
                }
            }
        }
        (c <= most).then_some(c)
    }
}

/// [`shift_in`] and how many lines it looked at: bounded by the reach, not by the room's size.
fn shift_counted(r: Box4, at: [f64; 2], room: [f64; 2], soft: &Lines, cut: &Lines) -> ([f64; 2], usize, usize) {
    let all = [at[0] - room[0] / 2.0, at[1] - room[1] / 2.0, at[0] + room[0] / 2.0, at[1] + room[1] / 2.0];
    let near = |v: &Lines| -> Vec<(Seg, Box4)> { v.across(all).into_iter().map(|s| (*s, box_of(s))).collect() };
    let span = |lo: f64, hi: f64| ((lo / STEP).ceil() as i64, (hi / STEP).floor() as i64);
    let (x, y) = (span(all[0] + 0.5 - r[0], all[2] - 0.5 - r[2]), span(all[1] + 0.5 - r[1], all[3] - 0.5 - r[3]));
    if x.0 > x.1 || y.0 > y.1 {
        return ([0.0, 0.0], 0, 0);
    }
    let under = Under { cut: near(cut), soft: near(soft), name: r, looks: Default::default(), places: Default::default() };
    // the place nearest to the middle sets the price: no place further away than that is better
    let home = [0i64.clamp(x.0, x.1), 0i64.clamp(y.0, y.1)];
    let to = |i: i64, j: i64| [i as f64 * STEP, j as f64 * STEP];
    let mut most = under.price(to(home[0], home[1]), f64::INFINITY).unwrap_or(f64::INFINITY);
    let near = |v: (i64, i64), h: i64, most: f64| {
        let l = (most.min(REACH) / STEP).ceil() as i64;
        v.0.max(h.min(-l))..=v.1.min(h.max(l))
    };
    // a coarse look first: the cheaper the best known place, the fewer places are worth a look
    const COARSE: usize = 8;
    'coarse: for i in near(x, home[0], most).step_by(COARSE) {
        for j in near(y, home[1], most).step_by(COARSE) {
            let d = to(i, j);
            if d[0].hypot(d[1]) < most {
                if requested() {
                    break 'coarse;
                }
                most = under.price(d, most).unwrap_or(most);
            }
        }
    }
    let mut best = (f64::INFINITY, [0.0, 0.0]);
    'fine: for i in near(x, home[0], most) {
        for j in near(y, home[1], most) {
            let d = to(i, j);
            let way = d[0].hypot(d[1]);
            if way >= best.0 || way > most {
                continue;
            }
            if requested() {
                break 'fine;
            }
            match under.price(d, most.min(best.0)) {
                Some(c) if c < best.0 => best = (c, d),
                _ => {}
            }
        }
    }
    (best.1, under.looks.get(), under.places.get())
}

/// Paper box a line keeps out of for the text of `m`; None for a text no line stops at (titles,
/// axis names, notes with a frame of their own) and for one that is not upright or turned 90°.
fn halo(m: &Mark) -> Option<Box4> {
    let Mark::Text { pos, h, rot, s, layer } = m else { return None };
    if ![TAGS, DIMS, LEVELS].contains(layer) || s.trim().is_empty() {
        return None;
    }
    // figures have no descenders, and their own dimension line runs just under them
    let low = if *layer == DIMS { 0.1 } else { 0.25 };
    let (w, y0, y1) = (text_width(s, *h) + HALO, -low * h - HALO, 0.8 * h + HALO);
    let [x, y] = *pos;
    if rot.abs() < 1e-6 {
        Some([x - HALO, y + y0, x + w, y + y1])
    } else if (rot - 90.0).abs() < 1e-6 {
        Some([x - y1, y - HALO, x - y0, y + w])
    } else if (rot + 90.0).abs() < 1e-6 {
        Some([x + y0, y - w, x + y1, y + HALO])
    } else {
        None
    }
}

/// The parts of a path outside `boxes`; None when it touches none of them.
fn outside(pts: &[[f64; 2]], closed: bool, boxes: &[Box4]) -> Option<Vec<Vec<[f64; 2]>>> {
    let n = pts.len();
    let segs = if closed && n >= 3 { n } else { n.saturating_sub(1) };
    let mut out: Vec<Vec<[f64; 2]>> = vec![];
    let mut open: Vec<[f64; 2]> = vec![];
    let mut hit = false;
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let mut gaps: Vec<(f64, f64)> = boxes
            .iter()
            .filter_map(|r| clip_seg(a, b, [r[0], r[1], r[2] - r[0], r[3] - r[1]]))
            .filter(|g| g.1 - g.0 > 1e-9)
            .collect();
        hit |= !gaps.is_empty();
        gaps.sort_by(|x, y| x.0.total_cmp(&y.0));
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let mut t = 0.0;
        for (g0, g1) in gaps {
            if g0 > t + 1e-9 {
                if open.is_empty() {
                    open.push(at(t));
                }
                open.push(at(g0));
            }
            if open.len() > 1 {
                out.push(std::mem::take(&mut open));
            }
            open.clear();
            t = g1.max(t);
        }
        if t < 1.0 - 1e-9 {
            if open.is_empty() {
                open.push(at(t));
            }
            open.push(b);
        }
    }
    if open.len() > 1 {
        out.push(open);
    }
    hit.then_some(out)
}

/// Lines of view `vp` from mark `from` on stop at the figures, tags and level marks that stand on
/// them, as a draughtsman leaves a gap for a text; cut outlines, axis bubbles, arrowheads and
/// frames stay whole.
pub(super) fn break_lines(marks: &mut Vec<(Option<usize>, Mark)>, vp: usize, from: usize) {
    break_on(marks, vp, from, true, &|layer, closed| match layer {
        HATCH | OPEN | PROJ | BEYOND => true,
        GRID | LEVELS | DIMS => !closed,
        _ => false,
    });
}

/// The same for the dashes of the section lines, drawn from mark `from` on: they stop at the
/// texts drawn before them, not at the numbers in their own heads.
pub(super) fn break_dashes(marks: &mut Vec<(Option<usize>, Mark)>, vp: usize, from: usize) {
    break_on(marks, vp, from, false, &|layer, closed| layer == TAGS && !closed);
}

fn break_on(marks: &mut Vec<(Option<usize>, Mark)>, vp: usize, from: usize, own: bool, stops: &dyn Fn(usize, bool) -> bool) {
    let mut boxes: Vec<Box4> = vec![];
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let cell = |v: f64| (v / CELL).floor() as i64;
    let texts = if own { marks.len() } else { from };
    for (_, m) in marks[..texts].iter().filter(|(v, _)| *v == Some(vp)) {
        if let Some(b) = halo(m) {
            for i in cell(b[0])..=cell(b[2]) {
                for j in cell(b[1])..=cell(b[3]) {
                    cells.entry((i, j)).or_default().push(boxes.len());
                }
            }
            boxes.push(b);
        }
    }
    if boxes.is_empty() {
        return;
    }
    let tail: Vec<(Option<usize>, Mark)> = marks.drain(from..).collect();
    for (v, m) in tail {
        let Mark::Line { pts, closed, weight, rgb, layer } = m else {
            marks.push((v, m));
            continue;
        };
        // stopped: the line stays whole and the composing ends with an error
        let near: Vec<Box4> = if v == Some(vp) && stops(layer, closed) && !requested() {
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for p in &pts {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let mut on: Vec<usize> = vec![];
            // a line that reaches far off the sheet covers more cells than there are texts
            let over = |k: usize| (hi[k] - lo[k]) / CELL + 2.0;
            if !(lo[0].is_finite() && lo[1].is_finite() && hi[0].is_finite() && hi[1].is_finite()) {
                // nothing to break on a line without a place
            } else if over(0) * over(1) > boxes.len().max(64) as f64 {
                on.extend(0..boxes.len());
            } else {
                for i in cell(lo[0])..=cell(hi[0]) {
                    for j in cell(lo[1])..=cell(hi[1]) {
                        on.extend(cells.get(&(i, j)).into_iter().flatten());
                    }
                }
            }
            on.sort_unstable();
            on.dedup();
            on.into_iter()
                .map(|k| boxes[k])
                .filter(|b| b[0] <= hi[0] && lo[0] <= b[2] && b[1] <= hi[1] && lo[1] <= b[3])
                .collect()
        } else {
            vec![]
        };
        let parts = if near.is_empty() { None } else { outside(&pts, closed, &near) };
        match parts {
            None => marks.push((v, Mark::Line { pts, closed, weight, rgb, layer })),
            Some(parts) => marks.extend(parts.into_iter().map(|pts| (v, Mark::Line { pts, closed: false, weight, rgb, layer }))),
        }
    }
}

/// One side of the contour over columns `x0 + k * w`: per column the outermost edge, `up` the
/// highest, else the lowest.
fn envelope(segs: &[Seg], x0: f64, w: f64, n: usize, up: bool) -> Vec<Option<(f64, usize)>> {
    let mut out: Vec<Option<(f64, usize)>> = vec![None; n];
    for (k, (a, b)) in segs.iter().enumerate() {
        if requested() {
            break;
        }
        let (a, b) = if a[0] <= b[0] { (a, b) } else { (b, a) };
        if b[0] - a[0] < 1e-6 {
            continue;
        }
        let i0 = ((a[0] - x0) / w - 0.5).ceil().max(0.0) as usize;
        let i1 = ((b[0] - x0) / w - 0.5).floor();
        if i1 < 0.0 {
            continue;
        }
        for (i, c) in out.iter_mut().enumerate().take((i1 as usize).saturating_add(1).min(n)).skip(i0) {
            let y = a[1] + (b[1] - a[1]) * (x0 + (i as f64 + 0.5) * w - a[0]) / (b[0] - a[0]);
            if c.is_none_or(|(v, _)| if up { y > v } else { y < v }) {
                *c = Some((y, k));
            }
        }
    }
    out
}

/// The points of an envelope over the columns `lo..hi`, left to right: each edge on its own line,
/// its ends where the edge ends or the next one takes over.
fn trace(segs: &[Seg], env: &[Option<(f64, usize)>], x0: f64, w: f64, (lo, hi): (usize, usize)) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = vec![];
    let mut i = lo;
    while i < hi {
        let Some((_, k)) = env[i] else { break };
        let mut j = i;
        while j + 1 < hi && env[j + 1].is_some_and(|e| e.1 == k) {
            j += 1;
        }
        let (a, b) = if segs[k].0[0] <= segs[k].1[0] { segs[k] } else { (segs[k].1, segs[k].0) };
        let y = |x: f64| a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]);
        // an end of the edge within a column of the run's end is the true corner
        let ends = [(x0 + i as f64 * w, a[0]), (x0 + (j + 1) as f64 * w, b[0])];
        for (x, own) in ends {
            let x = if (x - own).abs() <= 1.5 * w { own } else { x };
            out.push([x, y(x)]);
        }
        i = j + 1;
    }
    out
}

/// Closed contours of what an elevation draws (`segs` on paper): the outermost lines of the
/// building, one ring per body that stands apart.
pub(super) fn contours(segs: &[Seg]) -> Vec<Vec<[f64; 2]>> {
    let (mut x0, mut x1) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in segs.iter().flat_map(|s| [s.0, s.1]) {
        x0 = x0.min(p[0]);
        x1 = x1.max(p[0]);
    }
    if !(x1 - x0).is_finite() || x1 - x0 < COLUMN {
        return vec![];
    }
    let n = (((x1 - x0) / COLUMN).ceil() as usize).clamp(1, COLUMNS);
    let w = (x1 - x0) / n as f64;
    let (top, low) = (envelope(segs, x0, w, n, true), envelope(segs, x0, w, n, false));
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if top[i].is_none() {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && top[j].is_some() {
            j += 1;
        }
        let mut ring = trace(segs, &top, x0, w, (i, j));
        ring.extend(trace(segs, &low, x0, w, (i, j)).into_iter().rev());
        ring.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
        if ring.len() >= 3 {
            out.push(ring);
        }
        i = j;
    }
    out
}

/// The body edges an elevation's contour runs along; empty for a plan, a section and a view with
/// no building in it. `quiet` elements (services, the site) make no contour.
pub(super) fn facade_edges(prims: &[ViewPrim], quiet: &dyn Fn(&ViewPrim) -> bool, tf: &dyn Fn((f64, f64)) -> [f64; 2]) -> Vec<Seg> {
    let cut = |p: &ViewPrim| matches!(p, ViewPrim::Cut { .. } | ViewPrim::SectionCut { .. });
    if prims.iter().any(cut) || !prims.iter().any(|p| matches!(p, ViewPrim::Level { .. })) {
        return vec![];
    }
    prims
        .iter()
        .filter(|p| !quiet(p))
        .filter_map(|p| match p {
            ViewPrim::Edge { table: "wall" | "curtain_wall" | "slab" | "roof" | "mass" | "solid", class: LineClass::Projection, a, b, .. } => Some((tf(*a), tf(*b))),
            _ => None,
        })
        .collect()
}

/// A height an elevation writes on the building itself: where its mark stands, in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Height {
    pub x: f64,
    pub z: f64,
}

/// The line the ground meets the building at and the heights of its top and its eaves, for an
/// elevation; levels that say the same height already are not repeated.
pub(super) struct Facade {
    /// Ends of the ground line.
    pub ground: Option<[(f64, f64); 2]>,
    pub top: Option<Height>,
    pub eaves: Option<Height>,
}

pub(super) fn facade(prims: &[ViewPrim], quiet: &dyn Fn(&ViewPrim) -> bool) -> Facade {
    /// A lower roof than this has no eaves of its own to tell.
    const PITCHED: f64 = 0.8;
    const SAME: f64 = 5e-3;
    let levels: Vec<(f64, f64, f64)> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Level { elevation, a, b, .. } => Some((*elevation, a.0, b.0)),
            _ => None,
        })
        .collect();
    // a drawn terrain is the ground itself
    let terrain = prims.iter().any(|p| matches!(p, ViewPrim::Edge { table: "toposolid", .. }));
    let ground = levels
        .iter()
        .filter(|_| !terrain)
        .min_by(|p, q| p.0.abs().total_cmp(&q.0.abs()))
        .map(|&(z, a, b)| [(a, z), (b, z)]);
    let of = |tables: &[&str]| -> Vec<[(f64, f64); 2]> {
        prims
            .iter()
            .filter(|p| !quiet(p))
            .filter_map(|p| match p {
                ViewPrim::Edge { table, class: LineClass::Projection, a, b, .. } if tables.contains(table) => Some([*a, *b]),
                _ => None,
            })
            .collect()
    };
    let said = |z: f64| levels.iter().any(|l| (l.0 - z).abs() < SAME);
    // the longest level edge at `z`, left to right, else a point there
    let edge_at = |e: &[[(f64, f64); 2]], z: f64| -> Option<(f64, f64)> {
        let on = |p: (f64, f64)| (p.1 - z).abs() < SAME;
        let flat = e.iter().filter(|s| on(s[0]) && on(s[1])).map(|s| (s[0].0.min(s[1].0), s[0].0.max(s[1].0)));
        flat.max_by(|p, q| (p.1 - p.0).total_cmp(&(q.1 - q.0)))
            .or_else(|| e.iter().flatten().find(|p| on(**p)).map(|p| (p.0, p.0)))
    };
    let span = |e: &[[(f64, f64); 2]]| e.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.1), h.max(p.1)));
    let roof = of(&["roof"]);
    let all = of(&["wall", "curtain_wall", "slab", "roof", "mass", "solid"]);
    let hi = span(&all).1;
    let top = (hi.is_finite() && !said(hi)).then(|| edge_at(&all, hi)).flatten().map(|(a, b)| Height { x: (a + b) / 2.0, z: hi });
    let (lo, ridge) = span(&roof);
    let eaves = (ridge - lo > PITCHED && !said(lo)).then(|| edge_at(&roof, lo)).flatten().map(|(a, _)| Height { x: a, z: lo });
    Facade { ground, top, eaves }
}

/// Strokes that make a pane (box on paper) read as glass; none on a pane too small for them.
pub(super) fn glints(r: Box4) -> Vec<Seg> {
    const LEAST: f64 = 4.0;
    let k = (r[2] - r[0]).min(r[3] - r[1]);
    if k < LEAST {
        return vec![];
    }
    let c = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let at = |off: f64, half: f64| ([c[0] + off - half, c[1] - off - half], [c[0] + off + half, c[1] - off + half]);
    vec![at(-0.05 * k, 0.2 * k), at(0.05 * k, 0.12 * k)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(table: &'static str, a: (f64, f64), b: (f64, f64)) -> ViewPrim {
        ViewPrim::Edge { table, element: 1, class: LineClass::Projection, a, b }
    }

    #[test]
    fn an_elevation_has_a_ground_line_and_the_heights_no_level_says() {
        let level = |z: f64| ViewPrim::Level { name: "L".into(), elevation: z, a: (-1.0, z), b: (11.0, z) };
        let mut v = vec![
            level(0.0),
            level(6.0),
            edge("wall", (0.0, -0.3), (10.0, -0.3)),
            edge("roof", (-0.5, 5.4), (10.5, 5.4)),
            edge("roof", (-0.5, 5.4), (3.0, 9.0)),
            edge("roof", (3.0, 9.0), (7.0, 9.0)),
            edge("solid", (20.0, 0.0), (20.0, 30.0)),
        ];
        // the solid is a tree beside the house
        let quiet = |p: &ViewPrim| matches!(p, ViewPrim::Edge { table: "solid", .. });
        let f = facade(&v, &quiet);
        assert_eq!(f.ground, Some([(-1.0, 0.0), (11.0, 0.0)]));
        assert_eq!(f.top, Some(Height { x: 5.0, z: 9.0 }));
        assert_eq!(f.eaves, Some(Height { x: -0.5, z: 5.4 }));
        v.push(level(9.0));
        v.push(edge("toposolid", (-9.0, 0.2), (19.0, 0.1)));
        let f = facade(&v, &quiet);
        assert!(f.ground.is_none() && f.top.is_none() && f.eaves.is_some());
    }

    #[test]
    fn glints_stay_inside_their_pane() {
        let r = [10.0, 10.0, 16.0, 24.0];
        let g = glints(r);
        assert_eq!(g.len(), 2);
        assert!(g.iter().flat_map(|s| [s.0, s.1]).all(|p| p[0] > r[0] && p[0] < r[2] && p[1] > r[1] && p[1] < r[3]), "{g:?}");
        assert!(glints([0.0, 0.0, 3.0, 20.0]).is_empty());
    }

    #[test]
    fn a_door_behind_the_cut_is_under_a_name_as_much_as_one_beside_it() {
        let mut far = edge("opening", (1.0, 0.0), (1.0, 2.0));
        if let ViewPrim::Edge { class, .. } = &mut far {
            *class = LineClass::Beyond;
        }
        let tf = |p: (f64, f64)| [p.0, p.1];
        assert_eq!(seen_edges(&[far], &|_| false, &tf).len(), 1);
    }

    fn text(x: f64, y: f64, rot: f64, s: &str, layer: usize) -> (Option<usize>, Mark) {
        (Some(0), Mark::Text { pos: [x, y], h: 2.5, rot, s: s.into(), layer })
    }

    fn line(a: [f64; 2], b: [f64; 2], layer: usize) -> (Option<usize>, Mark) {
        (Some(0), Mark::Line { pts: vec![a, b], closed: false, weight: 0.18, rgb: None, layer })
    }

    fn lines(m: &[(Option<usize>, Mark)], on: usize) -> Vec<Vec<[f64; 2]>> {
        m.iter()
            .filter_map(|(_, k)| match k {
                Mark::Line { pts, layer, .. } if *layer == on => Some(pts.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_line_stops_at_a_text_and_goes_on_after_it() {
        let mut m = vec![line([0.0, 1.0], [40.0, 1.0], PROJ), line([0.0, 1.0], [40.0, 1.0], super::super::CUT), text(10.0, 0.0, 0.0, "6000", DIMS)];
        break_lines(&mut m, 0, 0);
        let got = lines(&m, PROJ);
        assert_eq!(got.len(), 2, "{got:?}");
        let w = text_width("6000", 2.5);
        assert!((got[0][1][0] - (10.0 - HALO)).abs() < 1e-9 && (got[1][0][0] - (10.0 + w + HALO)).abs() < 1e-9, "{got:?}");
        // the outline of a cut wall is never broken
        assert_eq!(lines(&m, super::super::CUT), [vec![[0.0, 1.0], [40.0, 1.0]]]);
    }

    #[test]
    fn a_line_keeps_the_drawn_width_of_a_right_to_left_text_clear() {
        // an Arabic and a Hebrew room name: the gap is as wide as the glyphs the PDF draws
        for (k, name) in [(0, "\u{645}\u{643}\u{62A}\u{628}"), (1, "\u{5E9}\u{5DC}\u{5D5}\u{5DD}")] {
            let drawn = crate::pdf::shaped_em(crate::pdf::SCRIPTS[k], name) * 2.5;
            let mut m = vec![line([0.0, 1.0], [40.0, 1.0], PROJ), text(10.0, 0.0, 0.0, name, TAGS)];
            break_lines(&mut m, 0, 0);
            let got = lines(&m, PROJ);
            assert_eq!(got.len(), 2, "{name}: {got:?}");
            let gap = got[1][0][0] - got[0][1][0];
            assert!((gap - drawn - 2.0 * HALO).abs() < 0.01, "{name}: gap {gap}, drawn {drawn}");
            let (hw, _) = tag_half(TagCat::Room, &[name.to_string()], 2.5);
            assert!(2.0 * hw >= drawn - 0.01, "{name}: tag box {hw}, drawn {drawn}");
        }
    }

    #[test]
    fn a_line_to_a_stray_element_far_away_is_broken_at_once() {
        // 1000 km at 1:100 on both axes; the line passes the text at (10, 1)
        let far = 1e7;
        let mut m = vec![line([10.0 - far, 1.0 - far], [10.0 + far, 1.0 + far], PROJ), text(10.0, 0.0, 0.0, "6000", DIMS), text(90.0, 0.0, 0.0, "6000", DIMS)];
        break_lines(&mut m, 0, 0);
        let got = lines(&m, PROJ);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!((got[0][0][0] - (10.0 - far)).abs() < 1e-6 && (got[1][1][0] - (10.0 + far)).abs() < 1e-6, "{got:?}");
    }

    #[test]
    fn a_dimension_line_under_its_own_figure_stays_whole() {
        // figure 1 mm above the line, upright and turned
        let mut m = vec![line([0.0, 0.0], [40.0, 0.0], DIMS), text(10.0, 1.0, 0.0, "6000", DIMS), line([50.0, 0.0], [50.0, 40.0], DIMS), text(49.0, 10.0, 90.0, "6000", DIMS)];
        break_lines(&mut m, 0, 0);
        assert_eq!(lines(&m, DIMS).len(), 2);
    }

    #[test]
    fn a_name_in_a_section_steps_off_the_stair_and_the_door() {
        // a room 40 by 30 about the origin, the name 10 by 8 in its middle
        let r = [-5.0, -4.0, 5.0, 4.0];
        let stair = [([-20.0, -10.0], [0.0, 5.0])];
        let door = [([-4.0, -15.0], [-4.0, 6.0]), ([4.0, -15.0], [4.0, 6.0])];
        assert_eq!(shift_in(r, [0.0, 0.0], [40.0, 30.0], &Lines::of(&[]), &Lines::of(&[])), [0.0, 0.0]);
        // a room 200 km wide is searched no further than a name may stand from its middle
        let wall = ([0.0, -1e9], [0.0, 1e9]);
        let (d, seen, places) = shift_counted(r, [0.0, 0.0], [2e9, 2e9], &Lines::of(&[]), &Lines::of(&[wall; 9]));
        assert!(d[0].abs() > 1.0 && places < 100_000 && seen < 9 * 100_000, "{d:?} after {places} places, {seen} lines");
        let d = shift_in(r, [0.0, 0.0], [40.0, 30.0], &Lines::of(&door), &Lines::of(&stair));
        let b = [r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]];
        assert!(!stair.iter().chain(&door).any(|s| crosses(s, b)), "{d:?}");
        assert!(b[0] >= -20.0 && b[2] <= 20.0 && b[1] >= -15.0 && b[3] <= 15.0, "{b:?}");
    }

    #[test]
    fn the_lines_across_a_box_are_those_of_a_look_at_every_line() {
        let mut seed = 88_172_645_463_325_252u64;
        let mut rnd = |a: f64, b: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            a + (b - a) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        // on a grid of 5 mm, so that lines and boxes touch and lie on the edges of the cells
        let mut segs: Vec<Seg> = vec![];
        for k in 0..900 {
            let a = [rnd(-300.0, 900.0), rnd(-200.0, 600.0)];
            let long = if k % 30 == 0 { 2000.0 } else { 40.0 };
            let (dx, dy) = (rnd(-long, long), rnd(-long, long));
            let d = [[dx, 0.0], [0.0, dy], [dx, dy], [0.0, 0.0]][k % 4];
            let snap = |v: f64| if k % 3 == 0 { v } else { (v / 5.0).round() * 5.0 };
            segs.push((a.map(snap), [snap(a[0] + d[0]), snap(a[1] + d[1])]));
        }
        let far = ([-1e9, 7.0], [1e9, 7.0]);
        let lost = ([f64::NAN, 1.0], [5.0, 1.0]);
        let mut found = 0;
        for segs in [vec![], segs.clone(), [segs, vec![far, lost]].concat()] {
            let by = Lines::of(&segs);
            for k in 0..400 {
                let (x, y) = (rnd(-400.0, 1000.0), rnd(-300.0, 700.0));
                let (w, h) = (rnd(0.0, 90.0), rnd(0.0, 60.0));
                let snap = |v: f64| if k % 2 == 0 { v } else { (v / 5.0).round() * 5.0 };
                let b = [x, y, x + w, y + h].map(snap);
                // as text: a line without a place is not equal to itself
                let all: Vec<&Seg> = segs.iter().filter(|s| crosses(s, b)).collect();
                assert_eq!(format!("{:?}", by.across(b)), format!("{all:?}"), "{b:?}");
                found += all.len();
            }
        }
        assert!(found > 1000, "{found} lines found");
    }

    /// Every place priced with every line: the rule the search follows, and the lines it looks at.
    fn every_place(r: Box4, at: [f64; 2], room: [f64; 2], soft: &[Seg], cut: &[Seg]) -> ([f64; 2], usize) {
        let all = [at[0] - room[0] / 2.0, at[1] - room[1] / 2.0, at[0] + room[0] / 2.0, at[1] + room[1] / 2.0];
        let near = |v: &[Seg]| -> Vec<Seg> { v.iter().filter(|s| crosses(s, all)).copied().collect() };
        let (soft, cut) = (near(soft), near(cut));
        let span = |lo: f64, hi: f64| lo.ceil() as i64..=hi.floor() as i64;
        let (mut best, mut looks) = ((f64::INFINITY, [0.0, 0.0]), 0);
        for i in span(all[0] + 0.5 - r[0], all[2] - 0.5 - r[2]) {
            for j in span(all[1] + 0.5 - r[1], all[3] - 0.5 - r[3]) {
                let d = [i as f64, j as f64];
                let b = [r[0] + d[0] - 0.5, r[1] + d[1] - 0.5, r[2] + d[0] + 0.5, r[3] + d[1] + 0.5];
                let n = |v: &[Seg]| v.iter().filter(|s| crosses(s, b)).count() as f64;
                looks += cut.len() + soft.len();
                let c = d[0].hypot(d[1]) + CUT_LINE * n(&cut) + EDGE * n(&soft);
                if c < best.0 {
                    best = (c, d);
                }
            }
        }
        (best.1, looks)
    }

    /// Services drawn in a room must not make its name cost the whole room times every line.
    #[test]
    fn a_name_among_many_lines_finds_the_same_place_with_little_work() {
        let mut seed = 88_172_645_463_325_252u64;
        let mut rnd = |a: f64, b: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            a + (b - a) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let (mut looks, mut plain) = (0, 0);
        // a cut line on the very edge of the clearance
        let sill = [([-20.0, -3.1], [20.0, -3.1])];
        assert_eq!(shift_in([-5.0, -3.6, 5.0, 4.4], [0.0, 0.0], [40.0, 30.0], &Lines::of(&[]), &Lines::of(&sill)), [0.0, 2.0]);
        for k in 0..120 {
            // two rooms of three have everything on a grid, as drawings do: equal prices, touching edges
            let snap = |v: f64| match k % 3 {
                0 => (v * 2.0).round() / 2.0,
                1 => (v * 10.0).round() / 10.0,
                _ => v,
            };
            let room = [rnd(12.0, 90.0), rnd(10.0, 40.0)].map(snap);
            let at = [rnd(-50.0, 50.0), rnd(-50.0, 50.0)].map(snap);
            let half = [rnd(2.0, 8.0), rnd(1.5, 4.5)].map(snap);
            let r = [at[0] - half[0], at[1] - half[1], at[0] + half[0], at[1] + half[1]];
            let mut lines = |n: usize| -> Vec<Seg> {
                (0..n)
                    .map(|_| {
                        let a = [at[0] + room[0] * rnd(-0.6, 0.6), at[1] + room[1] * rnd(-0.1, 0.6)];
                        let (dx, dy) = (rnd(-8.0, 8.0), rnd(-8.0, 8.0));
                        let to = [[dx, 0.0], [0.0, dy], [dx, dy]][rnd(0.0, 3.0) as usize % 3];
                        (a.map(snap), [snap(a[0] + to[0]), snap(a[1] + to[1])])
                    })
                    .collect()
            };
            let (soft, cut) = (lines(k), lines(k / 4));
            let (d, n, _) = shift_counted(r, at, room, &Lines::of(&soft), &Lines::of(&cut));
            let (want, all) = every_place(r, at, room, &soft, &cut);
            assert_eq!(d, want, "room {k}");
            (looks, plain) = (looks + n, plain + all);
        }
        assert!(plain > 0 && looks * 5 < plain, "{looks} lines looked at, {plain} by trying every place");
    }

    #[test]
    fn a_gabled_front_gets_one_ring_with_its_eaves_and_walls() {
        // walls 2..18 wide, 10 high; the roof reaches 1 mm past them on each side from y = 9
        let s = [
            ([2.0, 0.0], [18.0, 0.0]),
            ([2.0, 0.0], [2.0, 10.0]),
            ([18.0, 0.0], [18.0, 10.0]),
            ([1.0, 9.0], [19.0, 9.0]),
            ([1.0, 9.0], [10.0, 16.0]),
            ([10.0, 16.0], [19.0, 9.0]),
        ];
        let c = contours(&s);
        assert_eq!(c.len(), 1, "{c:?}");
        let has = |x: f64, y: f64| c[0].iter().any(|p| (p[0] - x).abs() < 0.35 && (p[1] - y).abs() < 0.35);
        for (x, y) in [(1.0, 9.0), (10.0, 16.0), (19.0, 9.0), (18.0, 9.0), (18.0, 0.0), (2.0, 0.0), (2.0, 9.0)] {
            assert!(has(x, y), "no corner at {x}, {y}: {c:?}");
        }
        assert!(contours(&[]).is_empty());
    }
}
