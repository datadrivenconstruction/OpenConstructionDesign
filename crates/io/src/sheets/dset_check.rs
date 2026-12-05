// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Checks of a composed drawing set, for tests and for the reply to the person: every view and
//! schedule inside its sheet frame and clear of the title block and of each other, no tag
//! text on top of another tag or any other text of a view, and no two texts of one view on
//! each other at all (dimension figures, axes, levels, room words, titles).

use ddc_model::Model;

use super::dset::{mark_box, text_corners, Region};
use super::set::{compose_sheet, Ctx, PlacedKind};
use super::{Mark, SheetError, BEYOND, CUT, DIMS, GRID, HATCH, LEVELS, OPEN, PROJ, TAGS};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DsetReport {
    pub sheets: usize,
    pub views: usize,
    pub schedules: usize,
    /// «sheet: what» for a view or schedule outside the frame or on the title block.
    pub outside: Vec<String>,
    /// «sheet: a / b» for two views or schedules on top of each other.
    pub overlaps: Vec<String>,
    /// Pairs of tag texts (or a tag and another text of a view) that overlap.
    pub tag_overlaps: usize,
    /// «sheet: a / b» for the first overlapping tag pairs, to find them.
    pub tag_pairs: Vec<String>,
    /// Pairs of any two texts of one view that overlap: dimension figures, axis and level
    /// marks, room words, titles and tags alike.
    pub text_overlaps: usize,
    /// «sheet: a / b» for the first overlapping text pairs.
    pub text_pairs: Vec<String>,
    /// Texts other than the axis label that cross an axis bubble of their view.
    pub bubble_hits: usize,
    /// «sheet: text at [x, y]» for the first of them.
    pub bubble_pairs: Vec<String>,
    /// Dimension line pieces that run through an axis bubble of their view.
    pub dim_bubble_hits: usize,
    /// Tag texts (rooms, doors, windows) lying on the linework of their view: walls, cuts,
    /// openings, stairs, edges in projection, axis lines, section lines and leaders.
    pub tag_line_hits: usize,
    /// «sheet: text at [x, y]» for the first of them.
    pub tag_line_pairs: Vec<String>,
    /// Text drawn on the sheets, for the page text check.
    pub texts: Vec<String>,
    /// Level mark texts (+3.300 and the level name) on sections and elevations.
    pub level_marks: usize,
    /// Hatch strokes and fills of cut materials.
    pub hatches: usize,
}

fn hit(a: [f64; 4], b: [f64; 4], shrink: f64) -> bool {
    a[0] + shrink < b[2] && b[0] + shrink < a[2] && a[1] + shrink < b[3] && b[1] + shrink < a[3]
}

/// Distance from `p` to the segment `a`-`b`.
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 < 1e-12 { 0.0 } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0) };
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}

/// The segment `a`-`b` passes through the box [x0, y0, x1, y1] (Liang-Barsky).
fn seg_in_box(a: [f64; 2], b: [f64; 2], r: [f64; 4]) -> bool {
    if r[0] >= r[2] || r[1] >= r[3] {
        return false;
    }
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d[0], a[0] - r[0]), (d[0], r[2] - a[0]), (-d[1], a[1] - r[1]), (d[1], r[3] - a[1])] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

fn quad_box(q: &[[f64; 2]; 4]) -> [f64; 4] {
    q.iter().fold(
        [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
        |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])],
    )
}

/// Separating axes of two convex quads: true when they overlap by more than `eps`.
fn quads_hit(a: &[[f64; 2]; 4], b: &[[f64; 2]; 4], eps: f64) -> bool {
    for q in [a, b] {
        for i in 0..4 {
            let (p, r) = (q[i], q[(i + 1) % 4]);
            let n = [-(r[1] - p[1]), r[0] - p[0]];
            let l = n[0].hypot(n[1]).max(1e-12);
            let pr = |s: &[[f64; 2]; 4]| {
                s.iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                        let d = (v[0] * n[0] + v[1] * n[1]) / l;
                        (lo.min(d), hi.max(d))
                    })
            };
            let (a0, a1) = pr(a);
            let (b0, b1) = pr(b);
            if a1 <= b0 + eps || b1 <= a0 + eps {
                return false;
            }
        }
    }
    true
}

/// Composes each sheet of `ids` (numbered in that order) and checks it; see the module note.
pub fn check_set(m: &Model, ids: &[i64], ctx: &Ctx) -> Result<DsetReport, SheetError> {
    let mut rep = DsetReport {
        sheets: ids.len(),
        ..Default::default()
    };
    for (n, &id) in ids.iter().enumerate() {
        let s = m.sheet(id).map_err(|e| SheetError(e.to_string()))?;
        let c = Ctx {
            units: ctx.units,
            schedules: ctx.schedules,
            index: Some((n + 1, ids.len())),
            paper: ctx.paper,
            text: ctx.text,
            refs: ctx.refs,
        };
        let comp = compose_sheet(m, id, &c)?;
        let reg = Region::of(&s.standard, &s.paper)?;
        let mut boxes: Vec<(String, [f64; 4])> = vec![];
        let mut vp = 0;
        for p in &comp.placed {
            match p.kind {
                PlacedKind::Viewport(_) => {
                    let mut bb = [
                        f64::INFINITY,
                        f64::INFINITY,
                        f64::NEG_INFINITY,
                        f64::NEG_INFINITY,
                    ];
                    for (v, mk) in &comp.drawing.marks {
                        if *v == Some(vp) {
                            let b = mark_box(mk);
                            bb = [
                                bb[0].min(b[0]),
                                bb[1].min(b[1]),
                                bb[2].max(b[2]),
                                bb[3].max(b[3]),
                            ];
                        }
                    }
                    vp += 1;
                    rep.views += 1;
                    boxes.push((format!("view {vp}"), bb));
                }
                PlacedKind::Schedule(_) => {
                    rep.schedules += 1;
                    let r = p.rect;
                    boxes.push((
                        format!("schedule {}", rep.schedules),
                        [r[0], r[1], r[0] + r[2], r[1] + r[3]],
                    ));
                }
                _ => {}
            }
        }
        for (what, b) in &boxes {
            let f = reg.frame;
            let st = reg.stamp;
            let inside = b[0] >= f[0] - 0.01
                && b[2] <= f[2] + 0.01
                && b[1] >= f[1] - 0.01
                && b[3] <= f[3] + 0.01;
            let on_stamp = b[2] > st[0] + 0.01 && b[1] < st[1] - 0.01;
            if !inside || on_stamp {
                rep.outside.push(format!("{}: {what}", s.number));
            }
        }
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                if hit(boxes[i].1, boxes[j].1, 0.01) {
                    rep.overlaps
                        .push(format!("{}: {} / {}", s.number, boxes[i].0, boxes[j].0));
                }
            }
        }
        let mut tags = vec![];
        let mut others = vec![];
        let mut every: Vec<(usize, [[f64; 2]; 4], String)> = vec![];
        let mut bubbles: Vec<(usize, [f64; 4])> = vec![];
        let mut non_axis: Vec<usize> = vec![];
        let mut tag_texts: Vec<usize> = vec![];
        let mut dim_segs: Vec<(usize, [f64; 2], [f64; 2])> = vec![];
        let mut work: Vec<(usize, [f64; 2], [f64; 2])> = vec![];
        for (v, mk) in &comp.drawing.marks {
            if let (Some(v), Mark::Line { pts, closed: true, layer, .. }) = (v, mk) {
                if *layer == GRID && pts.len() > 8 {
                    let b = pts.iter().fold(
                        [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
                        |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])],
                    );
                    bubbles.push((*v, b));
                }
            }
            if let (Some(v), Mark::Line { pts, closed, layer, .. }) = (v, mk) {
                let to = if *layer == DIMS {
                    Some(&mut dim_segs)
                } else if [CUT, OPEN, PROJ, BEYOND].contains(layer) || ([GRID, TAGS].contains(layer) && !closed) {
                    Some(&mut work)
                } else {
                    None
                };
                if let Some(to) = to {
                    let n = pts.len();
                    let k = if *closed && n > 2 { n } else { n.saturating_sub(1) };
                    to.extend((0..k).map(|i| (*v, pts[i], pts[(i + 1) % n])));
                }
            }
            match mk {
                Mark::Line { layer, .. } | Mark::Fill { layer, .. } if *layer == HATCH => {
                    rep.hatches += 1
                }
                Mark::Text { layer, .. } if *layer == LEVELS => rep.level_marks += 1,
                _ => {}
            }
            if let Mark::Text {
                pos,
                h,
                rot,
                s: t,
                layer,
            } = mk
            {
                rep.texts.push(t.clone());
                let q = text_corners(*pos, *h, *rot, t);
                if let Some(v) = v {
                    if *layer != GRID {
                        non_axis.push(every.len());
                    }
                    if *layer == TAGS {
                        tag_texts.push(every.len());
                    }
                    every.push((*v, q, t.clone()));
                }
                if *layer == TAGS {
                    tags.push((q, t.clone()));
                } else if v.is_some() {
                    others.push((q, t.clone()));
                }
            }
        }
        let mut note = |rep: &mut DsetReport, a: &([[f64; 2]; 4], String), b: &String| {
            rep.tag_overlaps += 1;
            if rep.tag_pairs.len() < 12 {
                let at = a.0[0].map(|v| (v * 10.0).round() / 10.0);
                rep.tag_pairs
                    .push(format!("{}: {} / {b} at {at:?}", s.number, a.1));
            }
        };
        for i in 0..tags.len() {
            for j in i + 1..tags.len() {
                if quads_hit(&tags[i].0, &tags[j].0, 0.05) {
                    note(&mut rep, &tags[i], &tags[j].1);
                }
            }
            for d in &others {
                if quads_hit(&tags[i].0, &d.0, 0.05) {
                    note(&mut rep, &tags[i], &d.1);
                }
            }
        }
        let bb: Vec<[f64; 4]> = every.iter().map(|e| quad_box(&e.1)).collect();
        for (v, a, b) in &dim_segs {
            let on = bubbles.iter().any(|(w, c)| {
                let (m, r) = ([(c[0] + c[2]) / 2.0, (c[1] + c[3]) / 2.0], (c[2] - c[0]) / 2.0);
                w == v && seg_dist(m, *a, *b) < r - 0.05
            });
            rep.dim_bubble_hits += on as usize;
        }
        for (i, e) in every.iter().enumerate() {
            if !tag_texts.contains(&i) {
                continue;
            }
            let b = bb[i];
            let inner = [b[0] + 0.1, b[1] + 0.1, b[2] - 0.1, b[3] - 0.1];
            if work.iter().any(|(w, p, q)| *w == e.0 && seg_in_box(*p, *q, inner)) {
                rep.tag_line_hits += 1;
                if rep.tag_line_pairs.len() < 24 {
                    let at = e.1[0].map(|x| (x * 10.0).round() / 10.0);
                    rep.tag_line_pairs.push(format!("{}: {} at {at:?}", s.number, e.2));
                }
            }
        }
        for &i in &non_axis {
            let (v, b) = (every[i].0, quad_box(&every[i].1));
            if bubbles.iter().any(|(w, c)| *w == v && hit(b, *c, 0.05)) {
                rep.bubble_hits += 1;
                if rep.bubble_pairs.len() < 24 {
                    let at = every[i].1[0].map(|x| (x * 10.0).round() / 10.0);
                    rep.bubble_pairs.push(format!("{}: {} at {at:?}", s.number, every[i].2));
                }
            }
        }
        for i in 0..every.len() {
            for j in i + 1..every.len() {
                let (a, b) = (&every[i], &every[j]);
                if a.0 != b.0 || !hit(bb[i], bb[j], 0.05) || !quads_hit(&a.1, &b.1, 0.05) {
                    continue;
                }
                rep.text_overlaps += 1;
                if rep.text_pairs.len() < 24 {
                    let at = a.1[0].map(|v| (v * 10.0).round() / 10.0);
                    rep.text_pairs
                        .push(format!("{}: {} / {} at {at:?}", s.number, a.2, b.2));
                }
            }
        }
    }
    Ok(rep)
}
