// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Regions drawn by hand: they lie over the model and under dimensions, tags, axes and levels.
//! A CAD file has no paper colour to cover with, so there a masking region cuts what lies under it.

use std::borrow::Cow;

use ddc_geom::{poly, v2, V2};
use ddc_model::{AnnoShape, ViewPrim};

use super::{Mark, DETAIL, DIMS, GRID, LEVELS, NOTES, TAGS};

type Marks = [(Option<usize>, Mark)];

/// Orders the marks of one view: model, then drawn details, then annotations. Without a drawn
/// region the order does not matter and stays.
pub(super) fn order(marks: &mut Marks, prims: &[ViewPrim]) {
    let region = |p: &ViewPrim| matches!(p, ViewPrim::Anno { item } if matches!(item.shape, AnnoShape::Region { .. }));
    if !prims.iter().any(region) {
        return;
    }
    let areas = prims.iter().any(|p| matches!(p, ViewPrim::AreaFill { .. }));
    marks.sort_by_key(|(_, m)| match m {
        // the room colours of an area plan share the layer and lie under everything
        Mark::Fill { rgb: Some(_), layer: DETAIL, .. } if areas => 0,
        m => match layer_of(m) {
            DETAIL | NOTES => 1,
            TAGS | DIMS | GRID | LEVELS => 2,
            _ => 0,
        },
    });
}

/// The part of the drawing a mark belongs to: its place in `LAYERS`.
pub(super) fn layer_of(m: &Mark) -> usize {
    super::dwg_layers::part_of(match m {
        Mark::Line { layer, .. } | Mark::Text { layer, .. } | Mark::Arc { layer, .. } | Mark::Fill { layer, .. } => *layer,
    })
}

struct Mask {
    vp: Option<usize>,
    rings: Vec<Vec<V2>>,
    bb: [f64; 4],
}

fn v(p: &[f64; 2]) -> V2 {
    v2(p[0], p[1])
}

fn bounds<'a>(pts: impl Iterator<Item = &'a [f64; 2]>) -> [f64; 4] {
    pts.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
        [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]
    })
}

fn is_mask(m: &Mark) -> bool {
    matches!(m, Mark::Fill { gray: 255, rgb: None, layer: DETAIL, .. })
}

/// The marks with everything under a later mask of the same view cut away.
pub(super) fn cut(marks: &Marks) -> Cow<'_, Marks> {
    if !marks.iter().any(|(_, m)| is_mask(m)) {
        return Cow::Borrowed(marks);
    }
    let mut masks: Vec<Mask> = vec![];
    let mut out: Vec<(Option<usize>, Mark)> = vec![];
    for (vp, m) in marks.iter().rev() {
        let mut parts = vec![m.clone()];
        for k in masks.iter().filter(|k| k.vp == *vp) {
            parts = parts.into_iter().flat_map(|m| under(m, k)).collect();
        }
        out.extend(parts.into_iter().rev().map(|m| (*vp, m)));
        if let (true, Mark::Fill { rings, .. }) = (is_mask(m), m) {
            masks.push(Mask {
                vp: *vp,
                bb: bounds(rings.iter().flatten()),
                rings: rings.iter().map(|r| r.iter().map(v).collect()).collect(),
            });
        }
    }
    out.reverse();
    Cow::Owned(out)
}

fn under(m: Mark, k: &Mask) -> Vec<Mark> {
    let bb = match &m {
        Mark::Line { pts, .. } => bounds(pts.iter()),
        Mark::Arc { .. } => bounds(m.stroke_points(0.05).iter()),
        Mark::Fill { rings, .. } => bounds(rings.iter().flatten()),
        Mark::Text { .. } => super::dset::mark_box(&m),
    };
    if bb[0] >= k.bb[2] || bb[2] <= k.bb[0] || bb[1] >= k.bb[3] || bb[3] <= k.bb[1] {
        return vec![m];
    }
    match m {
        Mark::Arc { .. } => {
            let f = m.flat(0.05);
            let cut = line(f.clone(), k);
            // an arc the mask does not reach stays an arc
            if cut.len() == 1 && cut[0].stroke_points(0.05).len() == f.stroke_points(0.05).len() { vec![m] } else { cut }
        }
        Mark::Line { .. } => line(m, k),
        // a CAD text cannot be cut: one the mask reaches is hidden whole
        Mark::Text { pos, h, rot, ref s, .. } => {
            if reaches(k, &super::dset::text_corners(pos, h, rot, s)) { vec![] } else { vec![m] }
        }
        Mark::Fill { rings, gray, rgb, layer } => fill(rings, gray, rgb, layer, k),
    }
}

/// The mask covers some of the box `q`.
fn reaches(k: &Mask, q: &[[f64; 2]; 4]) -> bool {
    let q: Vec<V2> = q.iter().map(v).collect();
    let edge = (0..4).any(|i| poly::inside_intervals(q[i], q[(i + 1) % 4], &k.rings).iter().any(|t| t.1 - t.0 > 1e-6));
    let on_box = std::slice::from_ref(&q);
    edge || k.rings.iter().flatten().any(|p| poly::contains(on_box, *p))
}

/// The parts of a stroke outside the mask; whole strokes keep their form.
fn line(m: Mark, k: &Mask) -> Vec<Mark> {
    let Mark::Line { pts, closed, weight, rgb, layer } = m else { return vec![m] };
    let mut path = pts.clone();
    if closed && path.len() > 2 {
        path.push(path[0]);
    }
    let mut runs: Vec<Vec<[f64; 2]>> = vec![];
    let mut cur: Vec<[f64; 2]> = vec![];
    let mut whole = true;
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let mut from = 0.0;
        let mut hidden = poly::inside_intervals(v(&a), v(&b), &k.rings);
        hidden.push((1.0, 1.0));
        for (t0, t1) in hidden {
            if t0 - from > 1e-9 {
                if cur.is_empty() {
                    cur.push(at(from));
                }
                cur.push(at(t0));
            }
            if t1 - t0 > 1e-9 {
                whole = false;
                if cur.len() > 1 {
                    runs.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            from = t1;
        }
    }
    if whole {
        return vec![Mark::Line { pts, closed, weight, rgb, layer }];
    }
    if cur.len() > 1 {
        runs.push(cur);
    }
    runs.into_iter().map(|pts| Mark::Line { pts, closed: false, weight, rgb, layer }).collect()
}

fn fill(rings: Vec<Vec<[f64; 2]>>, gray: u8, rgb: Option<[u8; 3]>, layer: usize, k: &Mask) -> Vec<Mark> {
    let host: Vec<Vec<V2>> = rings.iter().map(|r| r.iter().map(v).collect()).collect();
    // a mask with holes, or a contour the cut cannot close: hidden only when it is wholly covered
    let pieces = if k.rings.len() == 1 { poly::subtract(&host, &k.rings) } else { None };
    let Some(pieces) = pieces else {
        let covered = host.iter().flatten().all(|p| poly::contains(&k.rings, *p));
        return if covered { vec![] } else { vec![Mark::Fill { rings, gray, rgb, layer }] };
    };
    let back = |r: Vec<V2>| r.into_iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
    pieces
        .into_iter()
        .map(|(o, hs)| Mark::Fill { rings: std::iter::once(o).chain(hs).map(back).collect(), gray, rgb, layer })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(a: f64, b: f64) -> Vec<[f64; 2]> {
        vec![[a, a], [b, a], [b, b], [a, b]]
    }

    fn mask(vp: Option<usize>) -> (Option<usize>, Mark) {
        (vp, Mark::Fill { rings: vec![sq(4.0, 6.0)], gray: 255, rgb: None, layer: DETAIL })
    }

    fn stroke(y: f64) -> Mark {
        Mark::Line { pts: vec![[0.0, y], [10.0, y]], closed: false, weight: 0.3, rgb: None, layer: super::super::CUT }
    }

    #[test]
    fn a_mask_cuts_what_was_drawn_before_it_in_its_view() {
        let marks = [(Some(0), stroke(5.0)), (Some(1), stroke(5.0)), (Some(0), stroke(8.0)), mask(Some(0)), (Some(0), stroke(5.0))];
        let out = cut(&marks);
        let pts: Vec<_> = out.iter().filter(|(_, m)| !is_mask(m)).map(|(vp, m)| (*vp, m.stroke_points(0.05))).collect();
        assert_eq!(pts[0], (Some(0), vec![[0.0, 5.0], [4.0, 5.0]]));
        assert_eq!(pts[1], (Some(0), vec![[6.0, 5.0], [10.0, 5.0]]));
        // another view, a line beside the mask and one drawn after it stay whole
        assert!(pts[2..].iter().all(|(_, p)| p.len() == 2 && p[0][0] == 0.0 && p[1][0] == 10.0), "{pts:?}");
        assert_eq!(pts.len(), 5);
    }

    #[test]
    fn a_fill_under_a_mask_loses_the_covered_part() {
        let f = Mark::Fill { rings: vec![sq(0.0, 10.0)], gray: 0, rgb: None, layer: super::super::CUT };
        let out = cut(&[(None, f), mask(None)]).into_owned();
        let area: f64 = out
            .iter()
            .filter(|(_, m)| !is_mask(m))
            .map(|(_, m)| match m {
                Mark::Fill { rings, .. } => {
                    let a = |r: &Vec<[f64; 2]>| poly::area(&r.iter().map(v).collect::<Vec<_>>()).abs();
                    a(&rings[0]) - rings[1..].iter().map(a).sum::<f64>()
                }
                _ => 0.0,
            })
            .sum();
        assert!((area - 96.0).abs() < 1e-6, "{area}");
    }

    #[test]
    fn a_text_goes_when_the_mask_reaches_its_box() {
        let text = |x: f64, y: f64, rot: f64| Mark::Text { pos: [x, y], h: 1.0, rot, s: "Entrance hall".into(), rgb: None, layer: NOTES };
        let shown = |t: Mark| cut(&[(None, t), mask(None)]).iter().any(|(_, m)| matches!(m, Mark::Text { .. }));
        let w = super::super::text_w("Entrance hall", 1.0);
        assert!(w > 3.0, "{w}");
        // only its last letters, only its first ones, and a mask smaller than the text
        assert!(!shown(text(4.5 - w, 4.5, 0.0)));
        assert!(!shown(text(5.5, 4.5, 0.0)));
        assert!(!shown(text(5.0 - w / 2.0, 4.5, 0.0)));
        // beside the mask, and turned so that only the box around its box meets the mask
        assert!(shown(text(3.9 - w, 4.5, 0.0)));
        assert!(shown(text(6.1, 4.5, 0.0)));
        assert!(shown(text(6.5, 2.8, 45.0)));
    }

    #[test]
    fn without_a_mask_nothing_is_copied() {
        assert!(matches!(cut(&[(None, stroke(1.0))]), Cow::Borrowed(_)));
    }
}
