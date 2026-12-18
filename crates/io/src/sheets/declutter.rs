// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What keeps a view readable on paper: room tags fitted to the walls about them, lines that stop
//! at the texts standing on them, and the heavier contour of an elevation.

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
            ViewPrim::Edge { class: LineClass::Projection, a, b, .. } => Some((tf(*a), tf(*b))),
            _ => None,
        })
        .collect()
}

/// How far a room's name (box `r`) moves within the room's cut of size `room` about `at` to
/// stand off stairs and slabs the view cuts and beside the doors behind it.
pub(super) fn shift_in(r: Box4, at: [f64; 2], room: [f64; 2], soft: &[Seg], cut: &[Seg]) -> [f64; 2] {
    /// The prices of a cut line and of an edge under the name, in mm of moving; the search step.
    const CUT_LINE: f64 = 100.0;
    const EDGE: f64 = 10.0;
    const STEP: f64 = 1.0;
    let all = [at[0] - room[0] / 2.0, at[1] - room[1] / 2.0, at[0] + room[0] / 2.0, at[1] + room[1] / 2.0];
    let near = |v: &[Seg]| -> Vec<Seg> { v.iter().filter(|s| crosses(s, all)).copied().collect() };
    let (soft, cut) = (near(soft), near(cut));
    let span = |lo: f64, hi: f64| (lo / STEP).ceil() as i64..=(hi / STEP).floor() as i64;
    let mut best = (f64::INFINITY, [0.0, 0.0]);
    for i in span(all[0] + 0.5 - r[0], all[2] - 0.5 - r[2]) {
        for j in span(all[1] + 0.5 - r[1], all[3] - 0.5 - r[3]) {
            let d = [i as f64 * STEP, j as f64 * STEP];
            let way = d[0].hypot(d[1]);
            if way >= best.0 {
                continue;
            }
            let b = [r[0] + d[0] - 0.5, r[1] + d[1] - 0.5, r[2] + d[0] + 0.5, r[3] + d[1] + 0.5];
            let n = |v: &[Seg]| v.iter().filter(|s| crosses(s, b)).count() as f64;
            let cost = way + CUT_LINE * n(&cut) + EDGE * n(&soft);
            if cost < best.0 {
                best = (cost, d);
            }
        }
    }
    best.1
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
        let near: Vec<Box4> = if v == Some(vp) && stops(layer, closed) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let face = ttf_parser::Face::parse(crate::pdf::SCRIPTS[k], 0).unwrap();
            let one = |c: char| face.glyph_hor_advance(face.glyph_index(c).unwrap()).unwrap_or(0) as f64;
            let drawn = crate::pdf::visual(name).chars().map(one).sum::<f64>() / face.units_per_em() as f64 * 2.5;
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
        assert_eq!(shift_in(r, [0.0, 0.0], [40.0, 30.0], &[], &[]), [0.0, 0.0]);
        let d = shift_in(r, [0.0, 0.0], [40.0, 30.0], &door, &stair);
        let b = [r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]];
        assert!(!stair.iter().chain(&door).any(|s| crosses(s, b)), "{d:?}");
        assert!(b[0] >= -20.0 && b[2] <= 20.0 && b[1] >= -15.0 && b[3] <= 15.0, "{b:?}");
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
