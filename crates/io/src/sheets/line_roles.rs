// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one table of what a line of a drawing is and how heavy it is drawn: the contour of what
//! carries, the edge of a layer, of a thin layer, of the ground. No line takes more than a share
//! of the layer it bounds, and lines of a cut end at the break line that ends it.

use ddc_model::cut_join::{CutEdge, CutLine};
use ddc_model::ViewPrim;

use super::detail_hatch::{self, DETAIL_MAX};
use super::{data, num, paper_mm, set, Mark, PenSet, Weights};

type Pt = [f64; 2];
/// Paper rectangle [x, y, w, h].
type Rect = [f64; 4];

/// A layer up to this thick is a finish or a sheet, m.
const FILM: f64 = 0.03;
/// A layer thinner than this on paper, mm, is not told apart by lines of its own.
const SHOWN: f64 = 0.6;
/// The most of a layer's thickness on paper a line on its edge may take.
const SHARE: f64 = 0.35;
/// Lightness of a thin layer in a detail.
const FILM_GRAY: u8 = 205;
/// Step of the close hatch of a cut part that carries, paper mm, where the hatch of its material
/// is too wide to tell it from what is seen, and the smallest scale at which that one does.
const CORE_STEP: f64 = 0.7;
const HATCH_SHOWN: f64 = 50.0;
/// Marks of the ground: their step along its face and their length, paper mm.
const EARTH_STEP: f64 = 9.0;
const EARTH_LEN: f64 = 2.6;

/// The weights of details at 1:`denom`, unless the project draws with a pen set of its own.
pub(super) fn for_scale(mut w: Weights, pens: Option<&PenSet>, denom: f64) -> Weights {
    let own = pens.is_some_and(|p| super::draw_std::DrawStd::of_pens(Some(p)).is_none());
    if denom <= DETAIL_MAX && !own {
        let d = &data()["detail_lines"];
        for (to, k) in [(&mut w.cut, "cut"), (&mut w.outline, "outline"), (&mut w.thin, "thin"), (&mut w.hatch, "hatch"), (&mut w.dim, "dim")] {
            *to = num(d, k);
        }
    }
    w
}

/// How heavy a line of a cut is at 1:`scale`; None: its layer is too thin there to be parted.
pub(super) fn cut_pen(l: &CutLine, wt: &Weights, scale: f64) -> Option<f64> {
    let detail = scale <= DETAIL_MAX;
    let film = l.thin <= FILM + 1e-6;
    if l.kind == CutEdge::Layer && paper_mm(l.thin, scale) < SHOWN {
        return None;
    }
    // what is cut keeps the cut line however thin it is: a finer one reads as a line behind it.
    // In a detail that is so for a part of one layer, a layered one is told apart by its layers
    if l.kind == CutEdge::Outer && l.body > FILM + 1e-6 && (!detail || l.thin + 1e-6 >= l.body) {
        return Some(wt.cut);
    }
    let role = match l.kind {
        CutEdge::Joint if detail && l.core => wt.cut,
        CutEdge::Ground | CutEdge::Joint => wt.outline,
        CutEdge::Outer if !detail || l.core => wt.cut,
        CutEdge::Layer if !detail => wt.thin,
        CutEdge::Layer if l.core => wt.cut,
        CutEdge::Outer | CutEdge::Layer if film => wt.thin,
        CutEdge::Outer | CutEdge::Layer => wt.outline,
    };
    // the contour of a film in a small scale has the room of the whole part
    let room = if detail || l.kind != CutEdge::Outer { l.thin } else { l.body };
    let most = SHARE * paper_mm(room, scale) + 1e-9;
    let ladder = [wt.cut, wt.outline, wt.thin, wt.hatch];
    Some(ladder.into_iter().find(|w| *w <= role + 1e-9 && *w <= most).unwrap_or(wt.hatch.min(role)))
}

/// The tone of a thin layer in a detail: it is filled, a hatch has no room in it.
pub(super) fn film_gray(rings: &[Vec<Pt>], scale: f64) -> Option<u8> {
    let (_, _, su, sv) = detail_hatch::band(rings.first()?)?;
    let t = sv[1] - sv[0];
    (scale <= DETAIL_MAX && t <= paper_mm(FILM, scale) + 1e-6 && su[1] - su[0] > 2.0 * t).then_some(FILM_GRAY)
}

/// The step of the close hatch of a carrying part at 1:`scale`: between the larger scales, that show its material,
/// and the small ones, that fill every cut solid.
pub(super) fn core_step(scale: f64) -> Option<f64> {
    (scale > HATCH_SHOWN && scale < set::POCHE_FROM).then_some(CORE_STEP)
}

/// Puts the tones of cut parts before the lines of `marks` from `first` on, so the tone of one
/// part never covers half the line it shares with the next.
pub(super) fn tones_first(marks: &mut [(Option<usize>, Mark)], first: usize) {
    let tone = |m: &Mark| matches!(m, Mark::Fill { gray: FILM_GRAY, rgb: None, layer, .. } if *layer == super::CUT);
    marks[first..].sort_by_key(|m| !tone(&m.1));
}

/// What the break lines of a view leave of it, on paper: a cut ends on the line that breaks it.
pub(super) fn window(prims: &[ViewPrim], tf: &dyn Fn((f64, f64)) -> Pt, mid: Pt) -> Option<Rect> {
    const FAR: f64 = 1e5;
    let mut w = [-FAR, -FAR, FAR, FAR];
    let mut any = false;
    for p in prims {
        let ViewPrim::Edge { table: "break", a, b, .. } = p else { continue };
        let (a, b) = (tf(*a), tf(*b));
        for k in 0..2 {
            // a straight stretch, not the notch
            if (a[k] - b[k]).abs() < 1e-6 && (a[1 - k] - b[1 - k]).abs() > 1e-6 {
                any = true;
                if a[k] < mid[k] {
                    w[k] = w[k].max(a[k]);
                } else {
                    w[k + 2] = w[k + 2].min(a[k]);
                }
            }
        }
    }
    any.then_some([w[0], w[1], w[2] - w[0], w[3] - w[1]])
}

/// Cuts the marks from `first` on to `w`.
pub(super) fn trim(marks: &mut Vec<(Option<usize>, Mark)>, first: usize, vp: usize, w: Rect) {
    let tail = marks.split_off(first);
    set::clip_marks(tail, marks, vp, w);
}

/// Strokes under the face of the ground from `a` to `b` on paper: threes at even steps.
pub(super) fn earth(a: Pt, b: Pt) -> Vec<[Pt; 2]> {
    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
    if l < EARTH_STEP {
        return vec![];
    }
    let (a, b) = if a[0] <= b[0] { (a, b) } else { (b, a) };
    let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
    let n = ((l - 4.0) / EARTH_STEP).floor().max(0.0) as usize;
    let mut out = vec![];
    for i in 0..n {
        for k in 0..3 {
            let s = EARTH_LEN + 1.0 + i as f64 * EARTH_STEP + k as f64 * 1.2;
            let p = [a[0] + u[0] * s, a[1] + u[1] * s];
            let c = EARTH_LEN * std::f64::consts::FRAC_1_SQRT_2;
            out.push([p, [p[0] - c * (u[0] - u[1]), p[1] - c * (u[1] + u[0])]]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: CutEdge, thin: f64, body: f64, core: bool) -> CutLine {
        CutLine { pts: vec![], closed: false, kind, thin, body, core }
    }

    #[test]
    fn a_layer_never_drowns_in_its_lines() {
        for standard in super::super::standards() {
            for scale in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0] {
                let wt = super::super::weights(&standard, scale).unwrap();
                for t in [0.0002, 0.002, 0.0125, 0.015, 0.02, 0.06, 0.16, 0.3] {
                    // a layer between two others, one of them the carrying one
                    let sides = [line(CutEdge::Layer, t, 0.3, true), line(CutEdge::Layer, t, 0.3, false)];
                    let w: Vec<f64> = sides.iter().filter_map(|l| cut_pen(l, &wt, scale)).collect();
                    let paper = paper_mm(t, scale);
                    let left = paper - w.iter().sum::<f64>() / 2.0;
                    assert!(w.is_empty() || left >= 0.25, "{standard} 1:{scale}, {t} m: {left} mm of {paper} left between {w:?}");
                }
            }
        }
    }

    #[test]
    fn a_cut_partition_is_heavier_than_any_line_behind_it() {
        for standard in super::super::standards() {
            for scale in [20.0, 25.0, 50.0, 100.0, 200.0] {
                let wt = super::super::weights(&standard, scale).unwrap();
                for t in [0.05, 0.075, 0.1, 0.15] {
                    for core in [true, false] {
                        let w = cut_pen(&line(CutEdge::Outer, t, t, core), &wt, scale).unwrap();
                        assert!(w > wt.outline && w > wt.thin, "{standard} 1:{scale}, {t} m, core {core}: {w} against {}", wt.outline);
                    }
                }
            }
        }
    }

    #[test]
    fn a_detail_has_a_weight_for_each_role() {
        let wt = super::super::weights("iso", 10.0).unwrap();
        let pen = |kind, thin, core| cut_pen(&line(kind, thin, 0.175, core), &wt, 10.0).unwrap();
        let carries = pen(CutEdge::Outer, 0.175, true);
        let layer = pen(CutEdge::Layer, 0.06, false);
        let film = pen(CutEdge::Outer, 0.015, false);
        assert!(carries >= 1.9 * layer && layer > film && film > wt.hatch, "{carries} {layer} {film} {}", wt.hatch);
        // small scales draw one contour, whatever finish the wall wears
        let wt = super::super::weights("iso", 100.0).unwrap();
        assert_eq!(cut_pen(&line(CutEdge::Outer, 0.015, 0.175, false), &wt, 100.0), Some(wt.cut));
        assert_eq!(cut_pen(&line(CutEdge::Layer, 0.015, 0.175, true), &wt, 100.0), None);
    }

    #[test]
    fn a_pen_set_of_the_project_keeps_its_weights() {
        let own = PenSet::from_profile("Own", "iso").unwrap();
        let w = super::super::pen_weights(Some(&own), "iso", 10.0).unwrap();
        assert_eq!(w.cut, own.weights(10.0).unwrap().cut);
        assert!(super::super::weights("iso", 10.0).unwrap().cut < w.cut);
    }

    #[test]
    fn a_cut_ends_on_its_break_line() {
        let edge = |a, b| ViewPrim::Edge { table: "break", element: 0, class: ddc_model::LineClass::Beyond, a, b };
        let prims = [edge((0.0, 9.0), (4.0, 9.0)), edge((4.0, 9.0), (4.5, 11.0)), edge((5.0, 9.0), (10.0, 9.0))];
        let w = window(&prims, &|p| [p.0, p.1], [5.0, 5.0]).unwrap();
        let mut marks = vec![(Some(0), Mark::Line { pts: vec![[3.0, 0.0], [3.0, 12.0]], closed: false, weight: 0.5, rgb: None, layer: super::super::CUT })];
        trim(&mut marks, 0, 0, w);
        let Mark::Line { pts, .. } = &marks[0].1 else { panic!() };
        assert!((pts[1][1] - 9.0).abs() < 1e-6 && pts[0][1] == 0.0, "{pts:?}");
        assert!(window(&[], &|p| [p.0, p.1], [0.0, 0.0]).is_none());
    }
}
