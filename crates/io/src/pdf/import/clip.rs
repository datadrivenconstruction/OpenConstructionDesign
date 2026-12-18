// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clipping of painted paths to the rectangle around the current clip region. A region that is
//! not a rectangle counts with its bounds: too much is kept, never too little.

use super::{cubic, PathSeg, Shape, SubPath, P};

/// Sheet rectangle `[x0, y0, x1, y1]`, mm.
pub type Rect = [f64; 4];

/// Lines drawn exactly on the clip edge stay (table borders, viewport frames), mm.
const EDGE: f64 = 0.05;

pub fn meet(a: Option<Rect>, b: Rect) -> Rect {
    a.map_or(b, |a| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

/// Bounds of the points of a path, control points included.
pub fn bounds<'a>(subs: impl IntoIterator<Item = &'a SubPath>) -> Option<Rect> {
    let mut r = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut add = |p: P| r = [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])];
    for s in subs {
        add(s.start);
        for g in &s.segs {
            match *g {
                PathSeg::Line(p) => add(p),
                PathSeg::Cubic(a, b, c) => [a, b, c].into_iter().for_each(&mut add),
            }
        }
    }
    r.iter().all(|v| v.is_finite()).then_some(r)
}

fn inside(b: &Rect, c: &Rect) -> bool {
    b[0] >= c[0] && b[1] >= c[1] && b[2] <= c[2] && b[3] <= c[3]
}
fn apart(b: &Rect, c: &Rect) -> bool {
    b[2] < c[0] || b[3] < c[1] || b[0] > c[2] || b[1] > c[3]
}

/// Part of the segment inside `c` (Liang–Barsky).
fn segment(a: P, b: P, c: &Rect) -> Option<(P, P)> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for k in 0..2 {
        for (p, q) in [(-d[k], a[k] - c[k]), (d[k], c[k + 2] - a[k])] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
    }
    let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    (t0 <= t1).then(|| {
        (if t0 == 0.0 { a } else { at(t0) }, if t1 == 1.0 { b } else { at(t1) })
    })
}

/// Points of a subpath with its curves split into short chords.
pub fn flat(s: &SubPath) -> Vec<P> {
    let mut v = vec![s.start];
    for g in &s.segs {
        match *g {
            PathSeg::Line(p) => v.push(p),
            PathSeg::Cubic(a, b, c) => {
                let p0 = v[v.len() - 1];
                v.extend((1..=24).map(|k| cubic(p0, a, b, c, f64::from(k) / 24.0)));
            }
        }
    }
    v
}

/// Open pieces of a stroked subpath inside `c`.
fn stroke(s: &SubPath, c: &Rect, out: &mut Vec<SubPath>) {
    let mut pts = flat(s);
    if s.closed {
        pts.push(s.start);
    }
    let mut last: Option<P> = None;
    for w in pts.windows(2) {
        let Some((a, b)) = segment(w[0], w[1], c) else {
            last = None;
            continue;
        };
        match (last == Some(a), out.last_mut()) {
            (true, Some(o)) => o.segs.push(PathSeg::Line(b)),
            _ => out.push(SubPath { start: a, segs: vec![PathSeg::Line(b)], closed: false }),
        }
        last = (b == w[1]).then_some(b);
    }
}

/// A filled ring cut to `c` (Sutherland–Hodgman).
fn ring(s: &SubPath, c: &Rect) -> Option<SubPath> {
    let mut pts = flat(s);
    for (k, side) in [(0, 1.0), (1, 1.0), (0, -1.0), (1, -1.0)] {
        let lim = if side > 0.0 { c[k] } else { c[k + 2] };
        let d = |p: &P| (p[k] - lim) * side;
        let mut next = Vec::with_capacity(pts.len() + 4);
        for (i, p) in pts.iter().enumerate() {
            let q = &pts[(i + 1) % pts.len()];
            let (dp, dq) = (d(p), d(q));
            if dp >= 0.0 {
                next.push(*p);
            }
            if (dp > 0.0 && dq < 0.0) || (dp < 0.0 && dq > 0.0) {
                let t = dp / (dp - dq);
                next.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        pts = next;
        if pts.len() < 3 {
            return None;
        }
    }
    Some(SubPath {
        start: pts[0],
        segs: pts[1..].iter().map(|p| PathSeg::Line(*p)).collect(),
        closed: true,
    })
}

/// The visible part of a shape: unchanged when it lies inside, nothing when it lies outside.
/// A path that is both filled and stroked comes back as a fill and its outline pieces.
pub fn shape(sh: Shape, clip: Option<Rect>) -> Vec<Shape> {
    let Some(c) = clip.filter(|_| !std::hint::black_box(true)) else { return vec![sh] };
    let c = [c[0] - EDGE, c[1] - EDGE, c[2] + EDGE, c[3] + EDGE];
    match bounds(&sh.subpaths) {
        Some(b) if inside(&b, &c) => return vec![sh],
        Some(b) if !apart(&b, &c) => {}
        _ => return vec![],
    }
    let mut out = vec![];
    if sh.fill {
        let subpaths: Vec<SubPath> = sh.subpaths.iter().filter_map(|s| ring(s, &c)).collect();
        if !subpaths.is_empty() {
            out.push(Shape { subpaths, stroke: false, rgb: sh.fill_rgb.unwrap_or(sh.rgb), ..sh.clone() });
        }
    }
    if sh.stroke {
        let mut subpaths = vec![];
        for s in &sh.subpaths {
            match bounds([s]) {
                Some(b) if inside(&b, &c) => subpaths.push(s.clone()),
                _ => stroke(s, &c, &mut subpaths),
            }
        }
        if !subpaths.is_empty() {
            out.push(Shape { subpaths, fill: false, fill_rgb: None, ..sh });
        }
    }
    out
}
