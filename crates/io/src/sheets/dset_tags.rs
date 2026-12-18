// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags of a drawing set's plan clear of every other text and mark on the sheet: dimension
//! figures, room areas and numbers, axis bubbles, level marks, section heads and view titles,
//! each with its real paper frame. The model places tags at 1:100 among walls only; here the
//! plan is drawn at its sheet scale without tags, and a tag on something moves to the
//! nearest free place about its host, with a leader when its head leaves the host.

use ddc_model::{PlanView, SectionSpec, TagCat, TagSpec, ViewPrim};

use super::dset::mark_box;
use super::set::{area_unit, clip_seg, extent_with_pens, Ctx, PlanMarks};
use super::{data, tag_half, tag_lines, text, pen_weights, Mark, SheetError, CUT, DIMS, GRID, TAGS};

/// Gap a tag keeps from other texts and marks, mm.
const CLEAR: f64 = 0.4;
/// Rings of places tried about a host, and places on a ring.
const RINGS: usize = 10;
const PER_RING: usize = 24;
/// How many times farther a tag looks that found no clear place within the rings.
const FAR: usize = 3;
/// A closed line this small (mm) is a bubble, a head or an arrow, not drawing geometry.
const SMALL: f64 = 30.0;

type Box4 = [f64; 4];

fn hits(a: Box4, b: Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn grown(b: Box4, g: f64) -> Box4 {
    [b[0] - g, b[1] - g, b[2] + g, b[3] + g]
}

fn crosses(seg: &([f64; 2], [f64; 2]), b: Box4) -> bool {
    clip_seg(seg.0, seg.1, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).is_some()
}

/// What a tag keeps clear of, in paper mm.
struct Sheet {
    /// Texts, bubbles, heads and arrows.
    boxes: Vec<Box4>,
    /// Dimension lines and the edges of cut walls.
    lines: Vec<([f64; 2], [f64; 2])>,
    /// Edges of cut walls only: a room tag never crosses into another room.
    walls: Vec<([f64; 2], [f64; 2])>,
    /// The drawing's extent: a tag stays inside it, so the plan keeps its footprint.
    bound: Box4,
}

impl Sheet {
    /// Inside the drawing and clear of texts, marks and the tags placed before.
    fn clear(&self, b: Box4, placed: &[Box4]) -> bool {
        let o = self.bound;
        let inside = b[0] >= o[0] && b[1] >= o[1] && b[2] <= o[2] && b[3] <= o[3];
        let g = grown(b, CLEAR);
        inside && !self.boxes.iter().any(|o| hits(g, *o)) && !placed.iter().any(|o| hits(g, *o))
    }

    /// Clear, and off the dimension lines and the walls too.
    fn free(&self, b: Box4, placed: &[Box4]) -> bool {
        self.clear(b, placed) && !self.lines.iter().any(|s| crosses(s, b))
    }
}

/// A tag looking for a place: its host on paper, the way it looks first (an opening's tag keeps
/// the side its head was given), and whether it is a room's tag.
struct Seek {
    at: [f64; 2],
    from: Option<f64>,
    room: bool,
    step: f64,
}

impl Seek {
    /// The nearest place about the host that `ok` takes, on rings `fine` times closer and `reach`
    /// times as far; a room's tag `inside` its room has no wall between the room point and its head.
    fn nearest(
        &self,
        sh: &Sheet,
        (fine, reach): (usize, usize),
        inside: bool,
        ok: impl Fn([f64; 2]) -> bool,
    ) -> Option<[f64; 2]> {
        let n = PER_RING * fine;
        for r in 1..=RINGS * fine * reach {
            for j in 0..n {
                let k = if self.from.is_some() {
                    ((j + 1) / 2) as f64 * if j % 2 == 1 { 1.0 } else { -1.0 }
                } else {
                    j as f64
                };
                let a = self.from.unwrap_or(0.0) + std::f64::consts::TAU * k / n as f64;
                let d = r as f64 * self.step / fine as f64;
                let c = [self.at[0] + d * a.cos(), self.at[1] + d * a.sin()];
                if ok(c) && !(inside && sh.walls.iter().any(|w| seg_cross(*w, (self.at, c)))) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// A place clear of everything; else one that only runs over lines, looked for closer; a
    /// room too small for its tag sends it out with a leader. A tag that only runs over lines
    /// where it is stays: a text on a text is what nobody can read.
    fn place(
        &self,
        sh: &Sheet,
        placed: &[Box4],
        head: [f64; 2],
        at_c: impl Fn([f64; 2]) -> Box4,
    ) -> Option<[f64; 2]> {
        let free = |c: [f64; 2]| sh.free(at_c(c), placed);
        let clear = |c: [f64; 2]| sh.clear(at_c(c), placed);
        if let Some(c) = self.nearest(sh, (1, 1), self.room, free) {
            return Some(c);
        }
        // a room's tag that stands outside its room looks for a place in the room first
        let out = self.room && sh.walls.iter().any(|w| seg_cross(*w, (self.at, head)));
        if clear(head) && !out {
            return None;
        }
        self.nearest(sh, (3, 1), self.room, clear)
            .or_else(|| clear(head).then_some(head))
            .or_else(|| {
                self.room
                    .then(|| self.nearest(sh, (1, 1), false, free))
                    .flatten()
            })
            .or_else(|| {
                self.room
                    .then(|| self.nearest(sh, (3, 1), false, clear))
                    .flatten()
            })
            // a crowded plan: a longer leader reads better than a text on a text
            .or_else(|| self.nearest(sh, (2, FAR), false, clear))
    }
}

fn sheet_of(marks: &[(Option<usize>, Mark)]) -> Sheet {
    let mut sh = Sheet {
        boxes: vec![],
        lines: vec![],
        walls: vec![],
        bound: [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
    };
    for (vp, m) in marks {
        if *vp != Some(0) {
            continue;
        }
        let b = mark_box(m);
        sh.bound = [
            sh.bound[0].min(b[0]),
            sh.bound[1].min(b[1]),
            sh.bound[2].max(b[2]),
            sh.bound[3].max(b[3]),
        ];
        match m {
            Mark::Text { .. } => sh.boxes.push(b),
            Mark::Line {
                pts, closed, layer, ..
            } => {
                let small = b[2] - b[0] < SMALL && b[3] - b[1] < SMALL;
                if (*layer == GRID || *layer == TAGS) && *closed && small {
                    sh.boxes.push(b);
                }
                let n = pts.len();
                if (*layer == DIMS || *layer == CUT) && n >= 2 {
                    let segs = if *closed && n >= 3 { n } else { n - 1 };
                    for i in 0..segs {
                        let s = (pts[i], pts[(i + 1) % n]);
                        sh.lines.push(s);
                        if *layer == CUT {
                            sh.walls.push(s);
                        }
                    }
                }
            }
            Mark::Fill { .. } => {}
        }
    }
    sh
}

/// Tags of plan `d` (as drawn at 1:`scale` beside `views`' marks, its title and `marks`) that
/// sit on another text or mark, moved clear: their new head offsets and leaders, by host.
/// A tag with no free place about its host stays where it is.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle_tags(
    d: &PlanView,
    scale: f64,
    standard: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    title: &str,
    views: &[SectionSpec],
    marks: &PlanMarks,
) -> Result<Vec<TagSpec>, SheetError> {
    // sized with the finish words the sheet prints
    let mut shown = d.clone();
    super::dset_area::localize_finish(&mut shown, ctx.text);
    let d = &shown;
    let mut bare = d.clone();
    bare.bbox = extent_with_pens(d, scale, standard, pens);
    let mut tags: Vec<&ddc_model::Tag> = d
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Tag { tag } => Some(tag),
            _ => None,
        })
        .collect();
    bare.prims.retain(|p| !matches!(p, ViewPrim::Tag { .. }));
    if tags.is_empty() {
        return Ok(vec![]);
    }
    // rooms first: their tags hold the middle of the room, doors and windows fit about them
    tags.sort_by_key(|t| (t.cat != TagCat::Room, t.id));
    let (dr, _) = super::dset::lone_view(&bare, scale, standard, pens, ctx, title, views, marks, false, true)?;
    let sh = sheet_of(&dr.marks);
    let (sc, mc, s) = dr.transforms[0];
    let tf = |p: (f64, f64)| [sc[0] + (p.0 - mc[0]) / s, sc[1] + (p.1 - mc[1]) / s];
    let th = pen_weights(pens, standard, scale)?.tag;
    let st = &data()["standards"][standard];
    let (unit, sep) = (area_unit(ctx), text(st, "decimal"));
    let mut placed: Vec<Box4> = vec![];
    let mut out = vec![];
    for t in tags {
        let show = st["tag_finish_max_scale"]
            .as_f64()
            .is_some_and(|m| scale <= m);
        let lines = tag_lines(t, &unit, &sep, show);
        let (hw, hh) = tag_half(&lines, th);
        let wing = if t.cat == TagCat::Window {
            hh * 0.6
        } else {
            0.0
        };
        let at_c = |c: [f64; 2]| [c[0] - hw - wing, c[1] - hh, c[0] + hw + wing, c[1] + hh];
        let (head, at) = (tf(t.head), tf(t.anchor));
        if sh.free(at_c(head), &placed) {
            placed.push(at_c(head));
            continue;
        }
        let step = th * 1.2;
        // a door or window tag keeps the side its head was given (the outside of the wall):
        // the ring is walked from that direction outwards to both sides
        let hosted = matches!(t.cat, TagCat::Door | TagCat::Window);
        let away = (head[0] - at[0]).hypot(head[1] - at[1]) > 1e-9;
        let from = hosted.then(|| {
            if away {
                (head[1] - at[1]).atan2(head[0] - at[0])
            } else {
                0.0
            }
        });
        let seek = Seek {
            at,
            from,
            room: t.cat == TagCat::Room,
            step,
        };
        let best = seek.place(&sh, &placed, head, at_c);
        let Some(c) = best else {
            placed.push(at_c(head));
            continue;
        };
        let b = at_c(c);
        placed.push(b);
        let off = [(c[0] - at[0]) * s, (c[1] - at[1]) * s];
        let leader = !(at[0] >= b[0] && at[0] <= b[2] && at[1] >= b[1] && at[1] <= b[3]);
        out.push(TagSpec {
            level: t.spec.level,
            host: t.spec.host,
            offset: (off[0], off[1]),
            leader,
        });
    }
    Ok(out)
}

/// Two segments cross (touching ends do not count).
fn seg_cross(p: ([f64; 2], [f64; 2]), q: ([f64; 2], [f64; 2])) -> bool {
    let o = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let (d1, d2) = (o(q.0, q.1, p.0), o(q.0, q.1, p.1));
    let (d3, d4) = (o(p.0, p.1, q.0), o(p.0, p.1, q.1));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room 12 x 8 mm on paper with a dimension figure over its middle and dimension lines
    /// that leave no place off every line inside it.
    fn room() -> Sheet {
        let walls = vec![
            ([0.0, 0.0], [12.0, 0.0]),
            ([12.0, 0.0], [12.0, 8.0]),
            ([12.0, 8.0], [0.0, 8.0]),
            ([0.0, 8.0], [0.0, 0.0]),
        ];
        let mut lines = walls.clone();
        lines.extend((1..8).map(|y| ([0.0, f64::from(y)], [12.0, f64::from(y)])));
        Sheet {
            boxes: vec![[3.0, 3.0, 9.0, 5.0]],
            lines,
            walls,
            bound: [-50.0, -50.0, 50.0, 50.0],
        }
    }

    #[test]
    fn a_tag_on_a_figure_moves_onto_a_line_and_a_room_too_small_sends_it_out() {
        let sh = room();
        let at = [6.0, 4.0];
        let small = |c: [f64; 2]| [c[0] - 3.0, c[1] - 0.8, c[0] + 3.0, c[1] + 0.8];
        let seek = Seek {
            at,
            from: None,
            room: true,
            step: 3.0,
        };
        let c = seek.place(&sh, &[], at, small).expect("a place");
        assert!(sh.clear(small(c), &[]), "{c:?} is on the figure");
        assert!(
            c[0] > 0.0 && c[0] < 12.0 && c[1] > 0.0 && c[1] < 8.0,
            "{c:?} left the room"
        );
        // a tag that only runs over lines stays where it is
        assert_eq!(seek.place(&sh, &[], [6.0, 1.5], small), None);
        // a tag wider than the room leaves it for a place off every text and line
        let wide = |c: [f64; 2]| [c[0] - 8.0, c[1] - 3.0, c[0] + 8.0, c[1] + 3.0];
        let c = seek.place(&sh, &[], at, wide).expect("a place");
        assert!(sh.free(wide(c), &[]), "{c:?}");
    }
}
