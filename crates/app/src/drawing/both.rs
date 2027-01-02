// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls from the double lines of an underlay: one click takes both faces of a wall, its
//! thickness is their distance. Openings in the faces are bridged.

use std::sync::{Arc, Mutex};

use ddc_geom::{v2, V2};
use ddc_io::drawing_model::{self as dm, AcceptOptions, Memory, Proposals, WallCand};
use egui::{Painter, Pos2};

use super::{seg_dist, Drawings, Side};
use crate::editor::{Editor, OpFn, WallLine};
use crate::status::Severity;

/// Thinnest and thickest wall taken from two lines (m).
const THIN: f64 = 0.04;
const THICK: f64 = 0.6;
/// Widest opening in a face that is bridged (m).
const GAP: f64 = 2.5;
/// A wall type this near in thickness (m) is the one drawn.
const SAME_TYPE: f64 = 0.005;
/// Lines less than this (rad) apart are parallel.
const PARALLEL: f64 = 0.01;
/// A line this near (m) to the face belongs to it.
const ON_FACE: f64 = 0.003;

/// A wall seen in two lines: its axis and thickness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub a: V2,
    pub b: V2,
    pub w: f64,
}

/// A line along the face `a` + `u`: the stretch it covers and its distance to the left.
struct Along {
    from: f64,
    to: f64,
    h: f64,
}

/// The wall one face of which is `face`, among the lines `near` it. Of two partners the one on
/// the side of `p` is taken, then the nearer one.
pub fn pair_of(face: (V2, V2), near: &[(V2, V2)], p: V2) -> Option<Pair> {
    let o = face.0;
    let len = (face.1 - o).len();
    if len < ON_FACE {
        return None;
    }
    let u = (face.1 - o) * (1.0 / len);
    let n = v2(-u.y, u.x);
    let (t, side) = ((p - o).dot(u), (p - o).dot(n));
    let mut along = vec![];
    let mut across = vec![];
    for (a, b) in near {
        let d = *b - *a;
        let l = d.len();
        if l < ON_FACE {
            continue;
        }
        if (d.cross(u) / l).abs() <= PARALLEL {
            let (s, e) = ((*a - o).dot(u), (*b - o).dot(u));
            let h = ((*a - o).dot(n) + (*b - o).dot(n)) * 0.5;
            along.push(Along { from: s.min(e), to: s.max(e), h });
        } else if (d.dot(u) / l).abs() <= PARALLEL {
            across.push((*a, *b));
        }
    }
    let partner = along
        .iter()
        .filter(|x| (THIN..=THICK).contains(&x.h.abs()))
        // beside the click, or beside the face next to an opening
        .filter(|x| x.from.max(0.0) < x.to.min(len) && x.from - GAP <= t && t <= x.to + GAP)
        .min_by(|x, y| {
            let key = |x: &Along| (x.h.signum() != side.signum(), x.h.abs());
            let (i, j) = (key(x), key(y));
            i.0.cmp(&j.0).then(i.1.total_cmp(&j.1))
        })?
        .h;
    let w = partner.abs();
    // both faces end at a cross wall: what follows is another wall, not the other side of a door
    let corner = |s: f64| {
        [0.0, partner].iter().all(|h| {
            let q = o + u * s + n * *h;
            across.iter().any(|(a, b)| (*b - *a).len() > w + 0.1 && seg_dist(q, *a, *b) <= ON_FACE)
        })
    };
    let run = |h: f64, mut from: f64, mut to: f64| {
        let mut on: Vec<&Along> = along.iter().filter(|x| (x.h - h).abs() <= ON_FACE).collect();
        on.sort_by(|a, b| a.from.total_cmp(&b.from));
        let open = |g: f64, s: f64| g <= ON_FACE || g <= GAP && !corner(s);
        for x in &on {
            if x.to > to && open(x.from - to, to) {
                to = x.to;
            }
        }
        on.sort_by(|a, b| b.to.total_cmp(&a.to));
        for x in &on {
            if x.from < from && open(from - x.to, from) {
                from = x.from;
            }
        }
        (from, to)
    };
    let (s0, e0) = run(0.0, 0.0, len);
    let seed = along
        .iter()
        .filter(|x| (x.h - partner).abs() <= ON_FACE && x.from < e0 && x.to > s0)
        .min_by(|x, y| {
            let off = |x: &Along| (x.from - t).max(t - x.to).max(0.0);
            off(x).total_cmp(&off(y))
        })?;
    let (s1, e1) = run(partner, seed.from, seed.to);
    // at a corner the faces end a wall thickness apart, and the axis half way; farther apart the
    // longer line goes on without this wall
    let end = |x: f64, y: f64, inner: f64| if (x - y).abs() <= THICK + 0.1 { (x + y) * 0.5 } else { inner };
    let (s, e) = (end(s0, s1, s0.max(s1)), end(e0, e1, e0.min(e1)));
    let at = |s: f64| o + u * s + n * (partner * 0.5);
    (e - s > ON_FACE).then(|| Pair { a: at(s), b: at(e), w: (w * 1e4).round() / 1e4 })
}

impl Drawings {
    /// The wall whose face is under `p` on `level`.
    pub fn pair_at(&self, level: i64, p: V2, tol: f64) -> Option<Pair> {
        let all = || self.on_level(level).flat_map(|(_, d)| d.u.lines.iter().map(move |l| (d, l)));
        let ends = |l: &dm::ULine| (v2(l.a.0, l.a.1), v2(l.b.0, l.b.1));
        let mut best: Option<(f64, (V2, V2))> = None;
        for (d, l) in all() {
            let (a, b) = ends(l);
            let far = seg_dist(p, a, b);
            if far <= tol && best.is_none_or(|x| far < x.0) && d.shown(&l.layer) {
                best = Some((far, (a, b)));
            }
        }
        let (_, face) = best?;
        let u = (face.1 - face.0) * (1.0 / (face.1 - face.0).len().max(1e-12));
        let off = |q: V2| (q - face.0).cross(u).abs() <= THICK + ON_FACE;
        let near: Vec<(V2, V2)> = all()
            .filter(|(d, l)| {
                let (a, b) = ends(l);
                (off(a) || off(b)) && d.shown(&l.layer)
            })
            .map(|(_, l)| ends(l))
            .collect();
        pair_of(face, &near, p)
    }

    /// The wall at `p` with its ends on the axes of the walls it meets.
    fn pair_to_walls(&self, ed: &Editor, p: V2, tol: f64) -> Option<Pair> {
        let pair = self.pair_at(ed.level, p, tol)?;
        let (a, b) = (to_axis(ed, pair.a, pair), to_axis(ed, pair.b, pair));
        ((b - a).dot(pair.b - pair.a) > 0.0).then_some(Pair { a, b, ..pair }).or(Some(pair))
    }

    /// A click with [`Side::Both`]: one undo step, a new wall type included.
    pub(super) fn both_click(&mut self, ed: &mut Editor, p: V2, tol: f64) -> bool {
        let Some(pair) = self.pair_to_walls(ed, p, tol) else {
            ed.say(Severity::Refusal, crate::tr("dwg_edit.both_none", &[]));
            return true;
        };
        if let Some(i) = type_of(ed, pair.w, SAME_TYPE) {
            let was = (ed.current_type, ed.wall_line, ed.wall_offset);
            (ed.current_type, ed.wall_line, ed.wall_offset) = (i, WallLine::Centre, 0.0);
            ed.commit_walls(vec![(pair.a, pair.b)]);
            (ed.current_type, ed.wall_line, ed.wall_offset) = was;
            return true;
        }
        let wall = WallCand {
            id: 1,
            a: (pair.a.x, pair.a.y),
            b: (pair.b.x, pair.b.y),
            thickness: pair.w,
            height: ed.height,
            confidence: 1.0,
            wall_type: None,
            type_delta: None,
        };
        let props = Proposals { walls: vec![wall], ..Default::default() };
        let mut opt = AcceptOptions::new(ed.level);
        opt.lang = crate::doc_lang::doc_lang(&ed.model).code().to_string();
        let skipped: Arc<Mutex<Vec<String>>> = Arc::default();
        let out = skipped.clone();
        let op = OpFn(Arc::new(move |m: &mut ddc_model::Model| {
            let r = dm::accept_proposals(m, &props, &[1], &opt, &mut Memory::default())?;
            if let Ok(mut g) = out.lock() {
                *g = r.warnings;
            }
            Ok(())
        }));
        let why = match ed.run_op(op) {
            Err(e) => Some(e.to_string()),
            Ok(()) => skipped.lock().ok().and_then(|g| g.first().cloned()),
        };
        match (why, type_of(ed, pair.w, 0.001)) {
            (Some(why), _) => ed.say(Severity::Error, why),
            (None, Some(i)) => {
                let name = ed.types[i].name.clone();
                ed.say(Severity::Info, crate::tr("dwg_edit.both_type", &[("name", &name)]));
            }
            _ => {}
        }
        true
    }

    /// The wall a click would draw, with its thickness.
    pub fn paint_both(
        &self,
        p: &Painter,
        to_s: &dyn Fn(V2) -> Pos2,
        ed: &Editor,
        hover: Option<V2>,
        tol: f64,
        ov: &crate::overlay::Palette,
    ) {
        if self.trace.is_none_or(|t| t.side != Side::Both) || !super::wall_tool_active(ed) {
            return;
        }
        let Some((h, pair)) = hover.and_then(|h| Some((h, self.pair_to_walls(ed, h, tol)?))) else {
            return;
        };
        let d = pair.b - pair.a;
        let n = v2(-d.y, d.x) * (pair.w * 0.5 / d.len().max(1e-12));
        let ring = [pair.a + n, pair.b + n, pair.b - n, pair.a - n];
        crate::overlay::ghost_poly(p, ring.iter().map(|q| to_s(*q)).collect(), ov);
        let text = crate::units::display_length(pair.w, ed.tool.units);
        crate::overlay::snap_label(p, to_s(h), text, ov);
    }
}

/// The type of thickness `w`, at most `off` away from it.
fn type_of(ed: &Editor, w: f64, off: f64) -> Option<usize> {
    let far = |i: usize| (ed.types[i].thickness() - w).abs();
    (0..ed.types.len()).filter(|&i| far(i) <= off + 1e-9).min_by(|&i, &j| far(i).total_cmp(&far(j)))
}

/// End `q` of the pair moved along it to the axis of a straight wall it stops at.
fn to_axis(ed: &Editor, q: V2, pair: Pair) -> V2 {
    let d = pair.b - pair.a;
    let u = d * (1.0 / d.len().max(1e-12));
    let mut best: Option<(f64, V2)> = None;
    for w in ed.walls.iter().filter(|w| w.bulge == 0.0) {
        let (e, l) = (w.b - w.a, (w.b - w.a).len());
        let turn = u.cross(e) / l.max(1e-12);
        if l < ON_FACE || turn.abs() < 0.2 {
            continue;
        }
        let thick = ed.types.iter().find(|t| t.id == w.wall_type).map_or(0.2, |t| t.thickness());
        let reach = (thick * 0.5 + 0.05) / turn.abs();
        let s = (w.a - q).cross(e) / u.cross(e);
        let hit = q + u * s;
        let on = (hit - w.a).dot(e) / l;
        let over = pair.w * 0.5 + 0.05;
        if s.abs() <= reach && on >= -over && on <= l + over && best.is_none_or(|b| s.abs() < b.0) {
            best = Some((s.abs(), hit));
        }
    }
    best.map_or(q, |b| b.1)
}

#[cfg(test)]
mod tests {
    use super::super::{Origin, Trace};
    use super::*;
    use ddc_io::drawing_model::{ULine, Underlay};

    type S = ((f64, f64), (f64, f64));

    fn segs(l: &[S]) -> Vec<(V2, V2)> {
        l.iter().map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1))).collect()
    }

    fn near(p: V2, x: f64, y: f64) {
        assert!((p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9, "{p:?} for ({x}, {y})");
    }

    /// A room 6 x 4 m outside with walls of 0.3: the lower wall has a door of 1 m at x = 2..3.
    const ROOM: [S; 11] = [
        ((0.0, 0.0), (2.0, 0.0)),
        ((3.0, 0.0), (6.0, 0.0)),
        ((0.3, 0.3), (2.0, 0.3)),
        ((3.0, 0.3), (5.7, 0.3)),
        // jambs of the door
        ((2.0, 0.0), (2.0, 0.3)),
        ((3.0, 0.0), (3.0, 0.3)),
        // right and left wall
        ((6.0, 0.0), (6.0, 4.0)),
        ((5.7, 0.3), (5.7, 3.7)),
        ((0.0, 0.0), (0.0, 4.0)),
        ((0.3, 0.3), (0.3, 3.7)),
        ((0.0, 4.0), (6.0, 4.0)),
    ];

    #[test]
    fn two_faces_give_axis_and_thickness_across_a_door() {
        let l = segs(&ROOM);
        for (face, p) in [(0, v2(1.0, 0.01)), (1, v2(4.0, 0.01)), (2, v2(1.0, 0.29)), (3, v2(4.0, 0.31))] {
            let w = pair_of(l[face], &l, p).unwrap();
            assert!((w.w - 0.3).abs() < 1e-9, "{w:?}");
            // outer face 0..6, inner 0.3..5.7: the axis from 0.15 to 5.85 at y = 0.15
            near(w.a, 0.15, 0.15);
            near(w.b, 5.85, 0.15);
        }
    }

    #[test]
    fn a_wall_behind_a_corridor_is_another_one() {
        // two walls in line, 0.2 thick, a corridor of 2 m between them with its own long faces
        let l = segs(&[
            ((0.0, 0.0), (4.0, 0.0)),
            ((0.0, 0.2), (4.0, 0.2)),
            ((6.0, 0.0), (9.0, 0.0)),
            ((6.0, 0.2), (9.0, 0.2)),
            ((4.0, -3.0), (4.0, 3.0)),
            ((6.0, -3.0), (6.0, 3.0)),
        ]);
        let w = pair_of(l[0], &l, v2(1.0, 0.0)).unwrap();
        near(w.a, 0.0, 0.1);
        near(w.b, 4.0, 0.1);
    }

    #[test]
    fn the_side_of_the_cursor_decides_between_two_partners() {
        let l = segs(&[((0.0, 0.0), (5.0, 0.0)), ((0.0, 0.1), (5.0, 0.1)), ((0.0, -0.4), (5.0, -0.4))]);
        assert!((pair_of(l[0], &l, v2(1.0, 0.02)).unwrap().w - 0.1).abs() < 1e-9);
        assert!((pair_of(l[0], &l, v2(1.0, -0.02)).unwrap().w - 0.4).abs() < 1e-9);
        // a line alone, or one a room away, is no wall
        assert!(pair_of(l[0], &segs(&[((0.0, 3.0), (5.0, 3.0))]), v2(1.0, 0.0)).is_none());
    }

    #[test]
    fn a_click_draws_the_wall_in_its_thickness_and_one_undo_takes_it_back() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut ds = Drawings::default();
        let line = |s: &S| ULine { layer: "0".into(), a: s.0, b: s.1, dashed: false, pen: 0 };
        let mut u = Underlay { lines: ROOM.iter().map(line).collect(), ..Default::default() };
        // 0.271: no type is that thick
        for l in &mut u.lines[9..10] {
            (l.a.0, l.b.0) = (0.271, 0.271);
        }
        ds.add_underlay(u, 1.0, "r", None, ed.level, Origin::AsIs, v2(0.0, 0.0));
        ds.trace = Some(Trace { side: Side::Both, offset: 0.0 });
        let (walls, types, was) = (ed.walls.len(), ed.types.len(), ed.current_type);
        let thick = |ed: &Editor, i: usize| {
            let t = ed.walls[i].wall_type;
            ed.types.iter().find(|x| x.id == t).unwrap().thickness()
        };
        assert!(ds.trace_click(&mut ed, v2(0.01, 2.0), 0.05));
        assert_eq!((ed.walls.len(), ed.types.len()), (walls + 1, types + 1), "{:?}", ed.status);
        assert!((thick(&ed, walls) - 0.271).abs() < 1e-9);
        assert_eq!(ed.current_type, was, "the chosen type stays chosen");
        ed.undo();
        assert_eq!((ed.walls.len(), ed.types.len()), (walls, types));
        // once more, then the lower wall: it ends on the axis of the left one
        ds.trace_click(&mut ed, v2(0.01, 2.0), 0.05);
        let types = ed.types.len();
        assert!(ds.trace_click(&mut ed, v2(1.0, 0.01), 0.05));
        assert_eq!(ed.walls.len(), walls + 2, "{:?}", ed.status);
        let w = ed.walls.last().unwrap().clone();
        assert!((w.a.y - 0.15).abs() < 1e-9 && (w.a.x - 0.1355).abs() < 1e-9, "{w:?}");
        assert!((thick(&ed, walls + 1) - 0.3).abs() <= SAME_TYPE + 1e-9);
        assert!(ed.types.len() <= types + 1);
        // no double line: nothing is drawn, and it is said
        assert!(ds.trace_click(&mut ed, v2(3.0, 4.0), 0.05));
        assert_eq!(ed.walls.len(), walls + 2);
        assert_eq!(ed.status.clone().unwrap_or_default(), crate::tr("dwg_edit.both_none", &[]));
    }
}
