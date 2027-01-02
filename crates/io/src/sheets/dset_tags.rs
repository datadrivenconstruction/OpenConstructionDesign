// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags of a drawing set's plan clear of every other text and mark on the sheet: dimension
//! figures, room areas and numbers, axis bubbles, level marks, section heads and view titles,
//! each with its real paper frame. The model places tags at 1:100 among walls only; here the
//! plan is drawn at its sheet scale without tags, and a tag on something moves to the
//! nearest free place about its host, with a leader when its head leaves the host.

use ddc_model::{PlanView, SectionSpec, TagCat, TagHost, TagSpec, ViewPrim, INNER_CHAIN};

use std::collections::HashMap;

use super::declutter::{cut_edges, tag_words, Seg};
use super::dset::mark_box;
use super::set::{area_unit, clip_seg, extent_with_pens, Ctx, PlanMarks};
use super::{data, pen_weights, tag_half, text, turned_frame, Mark, SheetError, CUT, DETAIL, DIMS, GRID, OPEN, PROJ, TAGS};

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
    /// Door swings, furniture and steps: a tag stands beside them where it can.
    soft: Vec<([f64; 2], [f64; 2])>,
    /// Axis and section lines: a tag stands between them where it can, a dash-dot line through
    /// words is hard to read.
    axes: Vec<([f64; 2], [f64; 2])>,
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
        soft: vec![],
        axes: vec![],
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
        // a door swing and the round parts of a symbol are arcs: what they cover is a line too
        let flat;
        let m = match m {
            Mark::Arc { .. } => {
                flat = m.flat(0.2);
                &flat
            }
            m => m,
        };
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
                let layer = &super::dwg_layers::part_of(*layer);
                let small = b[2] - b[0] < SMALL && b[3] - b[1] < SMALL;
                if (*layer == GRID || *layer == TAGS) && *closed && small {
                    sh.boxes.push(b);
                }
                let n = pts.len();
                // axes and the dash-dot section lines: the plan is drawn here without its tags
                if (*layer == GRID || *layer == TAGS) && !*closed && n >= 2 {
                    sh.axes.extend(pts.windows(2).map(|w| (w[0], w[1])));
                }
                if (*layer == OPEN || *layer == PROJ || *layer == DETAIL) && n >= 2 {
                    sh.soft.extend(pts.windows(2).map(|w| (w[0], w[1])));
                }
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
            Mark::Arc { .. } | Mark::Fill { .. } => {}
        }
    }
    sh
}

/// The place of a room's tag within the room's `rings` (paper): clear of every text, off the walls,
/// near the room point `at`, and beside doors and furniture rather than on them. `words` gives
/// the lines the tag shows with its head at a place, and how much it gave up to fit there.
/// None: the room is too small for its tag in any form.
fn in_room(
    sh: &Sheet,
    placed: &[Box4],
    rings: &[Vec<[f64; 2]>],
    at: [f64; 2],
    th: f64,
    words: &dyn Fn([f64; 2], &[Seg]) -> (Vec<String>, usize),
) -> Option<([f64; 2], Box4)> {
    /// Places tried at most, and the price in mm of a form given up and of a line run over.
    const PLACES: f64 = 2500.0;
    const FORM: f64 = 12.0;
    const LINE: f64 = 3.0;
    const LINES_MOST: usize = 6;
    /// An axis through the words costs more than a door swing, less than a shorter form of the tag.
    const AXIS: f64 = 10.0;
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in rings.iter().flatten() {
        bb = [bb[0].min(p[0]), bb[1].min(p[1]), bb[2].max(p[0]), bb[3].max(p[1])];
    }
    if !bb.iter().all(|v| v.is_finite()) {
        return None;
    }
    let near = |v: &[Seg]| -> Vec<Seg> { v.iter().filter(|s| crosses(s, grown(bb, 1.0))).copied().collect() };
    let (walls, soft, axes) = (near(&sh.walls), near(&sh.soft), near(&sh.axes));
    let edges: Vec<Seg> = rings.iter().flat_map(|r| (0..r.len()).map(move |k| (r[k], r[(k + 1) % r.len()]))).collect();
    let inside = |p: [f64; 2]| {
        edges
            .iter()
            .filter(|(a, b)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]))
            .count()
            % 2
            == 1
    };
    let step = ((bb[2] - bb[0]) * (bb[3] - bb[1]) / PLACES).sqrt().max(1.0);
    let span = |lo: f64, hi: f64, c: f64| ((lo - c) / step).ceil() as i64..=((hi - c) / step).floor() as i64;
    let mut tries: Vec<(f64, [f64; 2])> = vec![];
    for i in span(bb[0], bb[2], at[0]) {
        for j in span(bb[1], bb[3], at[1]) {
            let (dx, dy) = (i as f64 * step, j as f64 * step);
            tries.push((dx.hypot(dy), [at[0] + dx, at[1] + dy]));
        }
    }
    tries.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<(f64, [f64; 2], Box4)> = None;
    for (dist, c) in tries {
        if best.is_some_and(|b| dist >= b.0) {
            break;
        }
        if ddc_geom::cancel::requested() {
            return None;
        }
        if !inside(c) {
            continue;
        }
        let (lines, given_up) = words(c, &walls);
        let (hw, hh) = tag_half(TagCat::Room, &lines, th);
        let b = [c[0] - hw, c[1] - hh, c[0] + hw, c[1] + hh];
        if edges.iter().chain(&walls).any(|s| crosses(s, b)) || !sh.clear(b, placed) {
            continue;
        }
        let over = soft.iter().filter(|s| crosses(s, b)).take(LINES_MOST).count();
        let on_axis = axes.iter().filter(|s| crosses(s, b)).count();
        let cost = dist + FORM * given_up as f64 + LINE * over as f64 + AXIS * on_axis as f64;
        if best.is_none_or(|b| cost < b.0) {
            best = Some((cost, c, b));
        }
    }
    best.map(|(_, c, b)| (c, b))
}

/// A place for an opening's tag near its host, on the side `from` first, off every line.
/// Looks `near` rings far: past them a longer leader is worse than a line under the tag.
/// Its leader never runs through a wall; `soft`: the tag may stand on a door swing or an axis.
fn beside(sh: &Sheet, placed: &[Box4], at: [f64; 2], from: f64, (step, near): (f64, usize), soft: bool, at_c: &dyn Fn([f64; 2]) -> Box4) -> Option<[f64; 2]> {
    (2..=2 * near).find_map(|r| {
        (0..PER_RING).find_map(|j| {
            let k = ((j + 1) / 2) as f64 * if j % 2 == 1 { 1.0 } else { -1.0 };
            let a = from + std::f64::consts::TAU * k / PER_RING as f64;
            let d = r as f64 * step / 2.0;
            let c = [at[0] + d * a.cos(), at[1] + d * a.sin()];
            let b = at_c(c);
            // never on its own opening
            let own = b[0] < at[0] && at[0] < b[2] && b[1] < at[1] && at[1] < b[3];
            let on_line = || !soft && sh.soft.iter().chain(&sh.axes).any(|s| crosses(s, b));
            (!own && sh.free(b, placed) && !on_line() && !sh.walls.iter().any(|w| seg_cross(*w, (at, c)))).then_some(c)
        })
    })
}

/// Tags of plan `d` (as drawn at 1:`scale` beside `views`' marks, its title and `marks`) that
/// sit on another text or mark, moved clear: their new head offsets and leaders, by host.
/// A tag with no free place about its host stays where it is; one placed by hand always does, and
/// the others keep off it. `rooms` are the outlines of the
/// rooms by id: a room's tag stays in its room, and the sizes inside the plan give way to it.
/// `frames` are the model boxes other sheets draw larger: their callout frames are drawn later.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle_tags(
    d: &PlanView,
    rooms: &HashMap<i64, Vec<Vec<(f64, f64)>>>,
    scale: f64,
    standard: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    title: &str,
    views: &[SectionSpec],
    marks: &PlanMarks,
    frames: &[[f64; 4]],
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
    // the sizes inside the plan find their places after the tags; services are only a background
    bare.prims.retain(|p| match p {
        ViewPrim::Tag { .. } | ViewPrim::Edge { table: "mep_run", .. } => false,
        ViewPrim::Dim { chain, .. } => *chain < INNER_CHAIN,
        _ => true,
    });
    if tags.is_empty() {
        return Ok(vec![]);
    }
    // rooms first: their tags hold the middle of the room, doors and windows fit about them
    tags.sort_by_key(|t| (t.cat != TagCat::Room, t.id));
    let (dr, _) = super::dset::lone_view(&bare, scale, standard, pens, ctx, title, views, marks, false, true, None)?;
    let mut sh = sheet_of(&dr.marks);
    let (sc, mc, s) = dr.transforms[0];
    let tf = |p: (f64, f64)| [sc[0] + (p.0 - mc[0]) / s, sc[1] + (p.1 - mc[1]) / s];
    for f in frames {
        let q = [tf((f[0], f[1])), tf((f[2], f[1])), tf((f[2], f[3])), tf((f[0], f[3]))];
        sh.axes.extend((0..4).map(|k| (q[k], q[(k + 1) % 4])));
    }
    let th = pen_weights(pens, standard, scale)?.tag;
    let st = &data()["standards"][standard];
    let (unit, sep) = (area_unit(ctx), text(st, "decimal"));
    let walls = cut_edges(&d.prims, &tf);
    let show = st["tag_finish_max_scale"].as_f64().is_some_and(|m| scale <= m);
    let (held, tags): (Vec<_>, Vec<_>) = tags.into_iter().partition(|t| t.hand);
    let mut placed: Vec<Box4> = held
        .iter()
        .map(|t| {
            let (th, c) = (super::tag_th(t, th), tf(t.head));
            let (hw, hh) = tag_half(t.cat, &tag_words(t, &unit, &sep, show, th, c, &walls).0, th);
            let wing = if t.cat == TagCat::Window { hh * 0.6 } else { 0.0 };
            turned_frame(c, (hw + wing, hh), t.angle)
        })
        .collect();
    let mut out = vec![];
    for t in tags {
        super::dset::go_on()?;
        let th = super::tag_th(t, th);
        let words = |c: [f64; 2], w: &[Seg]| tag_words(t, &unit, &sep, show, th, c, w);
        let ring = match t.spec.host {
            TagHost::Room(id) => rooms.get(&id),
            _ => None,
        };
        if let Some(rs) = ring {
            let rs: Vec<Vec<[f64; 2]>> = rs.iter().map(|r| r.iter().map(|&p| tf(p)).collect()).collect();
            let at = tf(t.anchor);
            if let Some((c, b)) = in_room(&sh, &placed, &rs, at, th, &words) {
                placed.push(b);
                let head = tf(t.head);
                if (head[0] - c[0]).hypot(head[1] - c[1]) > 1e-6 || t.spec.leader {
                    out.push(TagSpec { offset: ((c[0] - at[0]) * s, (c[1] - at[1]) * s), leader: false, ..t.spec });
                }
                continue;
            }
        }
        let (lines, _) = words(tf(t.head), &walls);
        let (hw, hh) = tag_half(t.cat, &lines, th);
        let wing = if t.cat == TagCat::Window {
            hh * 0.6
        } else {
            0.0
        };
        let at_c = |c: [f64; 2]| {
            // away from its room a tag has place for all its lines again
            let (hw, hh) = if ring.is_some() { tag_half(t.cat, &words(c, &walls).0, th) } else { (hw, hh) };
            [c[0] - hw - wing, c[1] - hh, c[0] + hw + wing, c[1] + hh]
        };
        let (head, at) = (tf(t.head), tf(t.anchor));
        let on_soft = |b: Box4| ring.is_none() && sh.soft.iter().any(|s| crosses(s, b));
        // the tag of a room it does not fit stands outside every room's walls with a leader
        if sh.free(at_c(head), &placed) && !on_soft(at_c(head)) && ring.is_none() {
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
            room: t.cat == TagCat::Room && ring.is_none(),
            step,
        };
        let near = if ring.is_some() { RINGS } else { 5 };
        let best = from
            .or(ring.map(|_| 0.0))
            .and_then(|f| {
                let look = |near: usize, soft: bool| beside(&sh, &placed, at, f, (step, near), soft, &at_c);
                look(near, false).or_else(|| hosted.then(|| look(2 * near, false).or_else(|| look(near, true))).flatten())
            })
            .or_else(|| seek.place(&sh, &placed, head, at_c));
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
    super::dset::go_on()?;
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

    #[test]
    fn a_room_tag_sees_the_arcs_and_symbols_it_would_cover() {
        let arc = Mark::Arc { c: [5.0, 5.0], r: 4.0, a0: 0.0, a1: 90.0, weight: 0.18, rgb: None, layer: OPEN };
        let symbol = Mark::Line { pts: vec![[20.0, 20.0], [22.0, 22.0]], closed: false, weight: 0.18, rgb: None, layer: DETAIL };
        let sh = sheet_of(&[(Some(0), arc), (Some(0), symbol)]);
        assert!(sh.soft.iter().any(|s| crosses(s, [6.5, 6.5, 9.0, 9.0])), "the swing: {:?}", sh.soft);
        assert!(sh.soft.iter().any(|s| crosses(s, [20.5, 20.5, 21.5, 21.5])), "the symbol");
    }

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
            soft: vec![],
            axes: vec![],
            bound: [-50.0, -50.0, 50.0, 50.0],
        }
    }

    /// Four walls of `w` by `h` mm at the origin, as a sheet and as the ring of the room.
    fn empty(w: f64, h: f64) -> (Sheet, Vec<Vec<[f64; 2]>>) {
        let r = vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        let walls: Vec<Seg> = (0..4).map(|k| (r[k], r[(k + 1) % 4])).collect();
        (Sheet { boxes: vec![], lines: walls.clone(), walls, soft: vec![], axes: vec![], bound: [-50.0, -50.0, 50.0, 50.0] }, vec![r])
    }

    fn room_tag() -> ddc_model::Tag {
        let spec = TagSpec { level: 1, host: TagHost::Room(1), offset: (0.0, 0.0), leader: false };
        let text = ddc_model::TagText { mark: "102".into(), name: "Stair hall".into(), area: Some(9.33), finish: Some("Ceramic tile floor".into()), ..Default::default() };
        ddc_model::Tag { id: 1, spec, cat: TagCat::Room, anchor: (0.0, 0.0), head: (0.0, 0.0), text, hand: false, elbow: None, orient: Default::default(), angle: 0.0 }
    }

    #[test]
    fn a_room_tag_stays_in_its_room_and_gives_up_the_finish_first() {
        let t = room_tag();
        let words = |c: [f64; 2], w: &[Seg]| tag_words(&t, "m2", ".", true, 2.5, c, w);
        // (width, lines): the whole tag, without its finish, the name under the number
        for (w, want) in [(30.0, 3), (20.0, 2), (15.0, 3)] {
            let (sh, ring) = empty(w, 20.0);
            let (c, b) = in_room(&sh, &[], &ring, [w / 2.0, 10.0], 2.5, &words).expect("a place");
            assert!(b[0] > 0.0 && b[2] < w && b[1] > 0.0 && b[3] < 20.0, "{w}: {b:?}");
            let l = words(c, &sh.walls).0;
            assert_eq!(l.len(), want, "{w}: {l:?}");
            assert_eq!(l.contains(&"Ceramic tile floor".to_string()), w > 25.0, "{l:?}");
            assert!(l.iter().any(|s| s.contains("Stair hall")) && l.iter().any(|s| s.contains("9.33")), "{l:?}");
        }
        let (sh, ring) = empty(5.0, 5.0);
        assert!(in_room(&sh, &[], &ring, [2.5, 2.5], 2.5, &words).is_none());
    }

    #[test]
    fn the_leader_of_an_opening_tag_stays_in_its_room() {
        // a window in the wall x = 0; the room is 12 mm wide with its far wall at x = -12
        let wall = |x: f64| ([x, -50.0], [x, 50.0]);
        let mut sh = Sheet { boxes: vec![[-11.0, -8.0, -1.0, 8.0], [1.0, -60.0, 60.0, 60.0]], lines: vec![wall(-12.0)], walls: vec![wall(-12.0)], soft: vec![], axes: vec![], bound: [-60.0, -60.0, 60.0, 60.0] };
        let at_c = |c: [f64; 2]| [c[0] - 3.0, c[1] - 2.0, c[0] + 3.0, c[1] + 2.0];
        let c = beside(&sh, &[], [0.0, 0.0], 0.0, (3.6, 5), false, &at_c).unwrap();
        assert!(c[0] > -9.0 && c[1].abs() > 10.0, "{c:?}");
        // an axis through the only free places: the tag stands on it rather than next door
        sh.axes = [-5.0, -9.0].map(|x| ([x, -50.0], [x, 50.0])).to_vec();
        sh.boxes[0] = [-1.0, -60.0, 0.9, 60.0];
        assert_eq!(beside(&sh, &[], [0.0, 0.0], 0.0, (3.6, 5), false, &at_c), None);
        let c = beside(&sh, &[], [0.0, 0.0], 0.0, (3.6, 5), true, &at_c).unwrap();
        assert!(c[0] > -9.0 && c[0] < -4.0, "{c:?}");
    }

    #[test]
    fn a_shallow_corridor_gets_its_tag_in_one_line() {
        let t = room_tag();
        let words = |c: [f64; 2], w: &[Seg]| tag_words(&t, "m2", ".", true, 2.5, c, w);
        for (h, want) in [(9.0, 2), (5.0, 1)] {
            let (sh, ring) = empty(49.0, h);
            let (c, b) = in_room(&sh, &[], &ring, [24.5, h / 2.0], 2.5, &words).expect("a place");
            assert!(b[1] > 0.0 && b[3] < h, "{h}: {b:?}");
            assert_eq!(words(c, &sh.walls).0.len(), want, "{h}");
        }
    }

    #[test]
    fn a_room_tag_moves_off_the_furniture_but_not_out_of_the_room() {
        let t = room_tag();
        let words = |c: [f64; 2], w: &[Seg]| tag_words(&t, "m2", ".", true, 2.5, c, w);
        let (mut sh, ring) = empty(60.0, 40.0);
        sh.soft = (0..10).map(|k| ([20.0, 15.0 + f64::from(k)], [40.0, 15.0 + f64::from(k)])).collect();
        let (_, b) = in_room(&sh, &[], &ring, [30.0, 20.0], 2.5, &words).expect("a place");
        assert!(!sh.soft.iter().any(|s| crosses(s, b)), "{b:?}");
        assert!(b[0] > 0.0 && b[1] > 0.0 && b[2] < 60.0 && b[3] < 40.0, "{b:?}");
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
