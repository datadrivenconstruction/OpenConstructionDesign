// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Text width from the built-in PDF font metrics, rendering of model dimension objects
//! and label layout (room tags, dimension texts) without overlaps.

use std::sync::OnceLock;

use ddc_geom::label::{self, Label, Rect};
use ddc_model::{DimGeom, Side};
use serde_json::Value;

use super::{arc_pts, fmt_num, format_length, num, paper_mm, LengthUnits, Pen, Weights, DIMS};

/// (units per em, code point advances 0..=0xFFFF; `None` — no glyph, `Some(0)` — a zero-width glyph such as a combining mark).
fn metrics() -> &'static (f64, Vec<Option<u16>>) {
    static M: OnceLock<(f64, Vec<Option<u16>>)> = OnceLock::new();
    M.get_or_init(|| {
        let Ok(face) = ttf_parser::Face::parse(crate::pdf::EMBEDDED_FONT, 0) else {
            return (1000.0, vec![]);
        };
        let mut w = vec![None; 0x10000];
        for (c, slot) in w.iter_mut().enumerate() {
            if let Some(g) = char::from_u32(c as u32).and_then(|ch| crate::pdf::glyph_or_alike(&face, ch)) {
                *slot = Some(face.glyph_hor_advance(g).unwrap_or(0));
            }
        }
        let upem = face.units_per_em().max(1) as f64;
        for script in crate::pdf::SCRIPTS.iter().filter_map(|f| ttf_parser::Face::parse(f, 0).ok()) {
            let scale = upem / script.units_per_em().max(1) as f64;
            for (c, slot) in w.iter_mut().enumerate().filter(|(_, s)| s.is_none()) {
                let g = char::from_u32(c as u32).and_then(|ch| script.glyph_index(ch));
                *slot = g.map(|g| (script.glyph_hor_advance(g).unwrap_or(0) as f64 * scale).round() as u16);
            }
        }
        (upem, w)
    })
}

/// Width of a line of height `h` from the glyph widths of the built-in fonts (no kerning: PDF does not
/// apply it). No glyph: wide characters (CJK) take 1 em, others 0.55 em. Right-to-left text is
/// measured as drawn, in its joined forms.
pub fn text_width(s: &str, h: f64) -> f64 {
    let (upem, w) = metrics();
    let em: f64 = crate::pdf::visual(s)
        .chars()
        .map(|c| match w.get(c as usize).copied().flatten() {
            None if c as u32 >= 0x2E80 => 1.0,
            None => 0.55,
            Some(a) => a as f64 / upem,
        })
        .sum();
    em * h
}

/// A label awaiting layout: lines (offset from the anchor, text), anchor, rotation, candidates.
pub(super) struct Pending {
    pub lines: Vec<([f64; 2], String)>,
    pub h: f64,
    pub rot: f64,
    pub layer: usize,
    pub moves: Vec<[f64; 2]>,
}

/// Line extents: from the descender (−0.25 h) to the cap height (0.8 h), with rotation.
pub(super) fn text_rect(p: [f64; 2], h: f64, rot: f64, t: &str) -> Rect {
    let (s, c) = rot.to_radians().sin_cos();
    let w = text_width(t, h);
    let mut r = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (x, y) in [(0.0, -0.25), (w, -0.25), (w, 0.8), (0.0, 0.8)] {
        let y = y * h;
        let q = [p[0] + x * c - y * s, p[1] + x * s + y * c];
        r = [
            r[0].min(q[0]),
            r[1].min(q[1]),
            r[2].max(q[0]),
            r[3].max(q[1]),
        ];
    }
    r
}

impl Pending {
    pub(super) fn rect(&self) -> Rect {
        let mut r = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for (p, t) in &self.lines {
            let q = text_rect(*p, self.h, self.rot, t);
            r = [
                r[0].min(q[0]),
                r[1].min(q[1]),
                r[2].max(q[2]),
                r[3].max(q[3]),
            ];
        }
        r
    }
}

/// Clearance of a level mark's label from other texts, in letter heights.
pub(super) const CLEAR: f64 = 0.5;
/// A height on the building stands a full letter off a level mark: two values side by side read as one.
pub(super) const CLEAR_HEIGHT: f64 = 1.0;

/// Lays out labels of marks (levels, heights) clear of every text and line the view has drawn
/// so far (`clear` letter heights off the texts), and emits them; labels of one call keep off each other but need no clearance.
pub(super) fn flush_clear(pen: &mut Pen, items: Vec<Pending>, clear: f64) {
    let mut texts: Vec<Rect> = vec![];
    let mut lines: Vec<[[f64; 2]; 2]> = vec![];
    for (v, m) in pen.out.iter() {
        if *v != pen.vp {
            continue;
        }
        match m {
            // a mark's label keeps `clear` letters clear of the texts about it, not merely off them
            super::Mark::Text { pos, h, rot, s, .. } => {
                let (r, g) = (text_rect(*pos, *h, *rot, s), h * clear);
                texts.push([r[0] - g, r[1] - g, r[2] + g, r[3] + g]);
            }
            super::Mark::Line { pts, closed, .. } => {
                lines.extend(pts.windows(2).map(|w| [w[0], w[1]]));
                if *closed && pts.len() > 2 {
                    lines.push([pts[pts.len() - 1], pts[0]]);
                }
            }
            _ => {}
        }
    }
    let labels: Vec<Label> = items.iter().map(|p| Label { rect: p.rect(), moves: p.moves.clone() }).collect();
    let pick = label::place_clear(&texts, &lines, &labels);
    for (p, k) in items.iter().zip(pick) {
        let m = p.moves.get(k).copied().unwrap_or([0.0, 0.0]);
        for (q, t) in &p.lines {
            pen.text([q[0] + m[0], q[1] + m[1]], p.h, p.rot, t, p.layer);
        }
    }
}

/// Lays out the view's labels and emits them; obstacles are the texts of this view already emitted.
/// `keep`: paper boxes besides the texts that no label may cover (axis bubbles).
pub(super) fn flush(pen: &mut Pen, items: Vec<Pending>, keep: &[Rect]) {
    let mut obstacles: Vec<Rect> = pen
        .out
        .iter()
        .filter(|(v, _)| *v == pen.vp)
        .filter_map(|(_, m)| match m {
            super::Mark::Text { pos, h, rot, s, .. } => Some(text_rect(*pos, *h, *rot, s)),
            _ => None,
        })
        .collect();
    obstacles.extend_from_slice(keep);
    let labels: Vec<Label> = items
        .iter()
        .map(|p| Label {
            rect: p.rect(),
            moves: p.moves.clone(),
        })
        .collect();
    let pick = label::place(&obstacles, &labels);
    for (p, k) in items.iter().zip(pick) {
        let m = p.moves.get(k).copied().unwrap_or([0.0, 0.0]);
        for (q, t) in &p.lines {
            pen.text([q[0] + m[0], q[1] + m[1]], p.h, p.rot, t, p.layer);
        }
    }
}

fn norm(v: [f64; 2]) -> Option<[f64; 2]> {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    (l > 1e-9).then(|| [v[0] / l, v[1] / l])
}

/// Text rotation along `u`, readable from the bottom/right: (−90°, 90°].
fn readable(u: [f64; 2]) -> f64 {
    let a = u[1].atan2(u[0]).to_degrees();
    let a = if a > 90.0 + 1e-9 {
        a - 180.0
    } else if a <= -90.0 + 1e-9 {
        a + 180.0
    } else {
        a
    };
    (a * 1e9).round() / 1e9
}

/// Text centred on segment `mid` along `u`, offset by `n·gap`; candidates: along the line and on the other side.
fn along(s: String, mid: [f64; 2], u: [f64; 2], n: [f64; 2], h: f64, gap: f64) -> Pending {
    let rot = readable(u);
    let (sn, cs) = rot.to_radians().sin_cos();
    let (d, up) = ([cs, sn], [-sn, cs]);
    let w = text_width(&s, h);
    // the baseline is above the dimension line by gap on the n side
    let side = if up[0] * n[0] + up[1] * n[1] >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let off = if side > 0.0 { gap } else { -(gap + 0.8 * h) };
    let p = [
        mid[0] - d[0] * w / 2.0 + up[0] * off,
        mid[1] - d[1] * w / 2.0 + up[1] * off,
    ];
    let flip = -side * (2.0 * gap + 0.8 * h);
    let k = w + 1.0;
    let moves = vec![
        [0.0, 0.0],
        [d[0] * k, d[1] * k],
        [-d[0] * k, -d[1] * k],
        [up[0] * flip, up[1] * flip],
        [d[0] * 2.0 * k, d[1] * 2.0 * k],
        [-d[0] * 2.0 * k, -d[1] * 2.0 * k],
    ];
    Pending {
        lines: vec![(p, s)],
        h,
        rot,
        layer: DIMS,
        moves,
    }
}

/// An internal dimension waiting for its text to find a free place: the line is drawn only
/// when it does.
pub(super) struct InnerDim {
    pa: [f64; 2],
    pb: [f64; 2],
    u: [f64; 2],
    n: [f64; 2],
    /// Side of the line its figure stands on: above it, or left of an upright one.
    up: [f64; 2],
    s: String,
    /// The size itself, m.
    value: f64,
    /// The line runs where it was measured (a radius) and is not moved aside.
    fixed: bool,
}

/// How far an internal dimension steps aside, either way, to make room for its figure, mm.
const ASIDE: [f64; 7] = [0.0, 2.5, -2.5, 5.0, -5.0, 8.0, -8.0];
/// Two internal dimension lines side by side keep this far apart, mm.
const APART: f64 = 2.0;
/// A dimension line ends on a wall when it is this close to it, mm.
const ON_WALL: f64 = 0.35;

/// Whether two lines run along each other closer than `APART`, so that they read as one.
fn beside(a: &super::declutter::Seg, b: &super::declutter::Seg) -> bool {
    let d = [a.1[0] - a.0[0], a.1[1] - a.0[1]];
    let l = d[0].hypot(d[1]);
    let e = [b.1[0] - b.0[0], b.1[1] - b.0[1]];
    let m = e[0].hypot(e[1]);
    if l < 1e-9 || m < 1e-9 || (d[0] * e[1] - d[1] * e[0]).abs() > 0.02 * l * m {
        return false;
    }
    let u = [d[0] / l, d[1] / l];
    let on = |p: [f64; 2]| [(p[0] - a.0[0]) * u[0] + (p[1] - a.0[1]) * u[1], (p[1] - a.0[1]) * u[0] - (p[0] - a.0[0]) * u[1]];
    let (p, q) = (on(b.0), on(b.1));
    // lines of one chain share the line and only touch at their ends
    p[1].abs() < APART && p[0].min(q[0]) < l - 0.5 && p[0].max(q[0]) > 0.5
}

fn near_seg(p: [f64; 2], s: &super::declutter::Seg) -> bool {
    let d = [s.1[0] - s.0[0], s.1[1] - s.0[1]];
    let l = d[0] * d[0] + d[1] * d[1];
    let t = if l < 1e-12 { 0.0 } else { (((p[0] - s.0[0]) * d[0] + (p[1] - s.0[1]) * d[1]) / l).clamp(0.0, 1.0) };
    (p[0] - s.0[0] - t * d[0]).hypot(p[1] - s.0[1] - t * d[1]) <= ON_WALL
}

impl Ctx<'_> {
    /// The internal dimension between paper points `pa` and `pb` facing `side`; None when it
    /// is shorter on paper than the standard's `inner_min`.
    pub fn inner(&self, side: Side, pa: [f64; 2], pb: [f64; 2], value: f64, radius: bool) -> Option<InnerDim> {
        let n = match side {
            Side::South => [0.0, -1.0],
            Side::North => [0.0, 1.0],
            Side::West => [-1.0, 0.0],
            Side::East => [1.0, 0.0],
        };
        let u = norm([pb[0] - pa[0], pb[1] - pa[1]])?;
        let len = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
        if len < num(self.dim, "inner_min") {
            return None;
        }
        let rot = readable(u).to_radians();
        Some(InnerDim {
            pa,
            pb,
            u,
            n,
            up: [-rot.sin(), rot.cos()],
            s: format!("{}{}", if radius { "R" } else { "" }, format_length(value, self.units)),
            value,
            fixed: radius,
        })
    }

    /// The lines an internal dimension may be drawn on, nearest first, each with the shifts its
    /// figure may take along it. The figure never stands between the line and the wall without
    /// room for it; a line moved aside still ends on the walls it ended on.
    fn inner_lines(&self, it: &InnerDim, walls: &[super::declutter::Seg]) -> Vec<([f64; 2], [f64; 2], Vec<f64>)> {
        let (gap, th, tg) = (num(self.dim, "inner_gap"), self.wt.dim_text, num(self.dim, "text_gap"));
        let toward = it.up[0] * it.n[0] + it.up[1] * it.n[1] < 0.0;
        let first = if toward && !it.fixed { gap.max(tg + 0.8 * th + 0.6) } else { gap };
        let at = |p: [f64; 2], o: f64| [p[0] + it.n[0] * o, p[1] + it.n[1] * o];
        let on = |p: [f64; 2]| walls.iter().any(|s| near_seg(p, s));
        let ends = (on(at(it.pa, first)), on(at(it.pb, first)));
        let len = (it.pb[0] - it.pa[0]).hypot(it.pb[1] - it.pa[1]);
        let w = text_width(&it.s, th);
        let k = w + 1.0;
        let slides = if len > 2.0 * k {
            vec![0.0, len / 6.0, -len / 6.0, len / 3.0, -len / 3.0]
        } else {
            vec![0.0, k, -k, 2.0 * k, -2.0 * k]
        };
        ASIDE
            .iter()
            .take(if it.fixed { 1 } else { ASIDE.len() })
            .map(|a| (at(it.pa, first + a), at(it.pb, first + a)))
            .filter(|(da, db)| (!ends.0 || on(*da)) && (!ends.1 || on(*db)))
            .map(|(da, db)| (da, db, slides.clone()))
            .collect()
    }

    /// Draws the internal dimensions whose figure has a place clear of every text and tag already
    /// on the view, of the cut `walls`, of the whole blocks of the `tags` and of the dimensions
    /// drawn before it; the rest are left out. Returns how many were drawn.
    pub fn flush_inner(&self, pen: &mut Pen, items: Vec<InnerDim>, walls: &[super::declutter::Seg], tags: &[Rect]) -> usize {
        const CLEAR: f64 = 0.3;
        let grow = |r: Rect| [r[0] - CLEAR, r[1] - CLEAR, r[2] + CLEAR, r[3] + CLEAR];
        let hit = |a: &Rect, b: &Rect| a[2].min(b[2]) > a[0].max(b[0]) && a[3].min(b[3]) > a[1].max(b[1]);
        let mut placed: Vec<Rect> = pen
            .out
            .iter()
            .filter(|(v, _)| *v == pen.vp)
            .filter_map(|(_, m)| match m {
                super::Mark::Text { pos, h, rot, s, .. } => Some(grow(text_rect(*pos, *h, *rot, s))),
                // the frame of a door or window tag
                super::Mark::Line { closed: true, layer: super::TAGS, .. } => Some(super::dset::mark_box(m)),
                _ => None,
            })
            .collect();
        placed.extend(tags.iter().map(|t| grow(*t)));
        let mut lines: Vec<super::declutter::Seg> = vec![];
        let mut drawn = 0;
        for it in items {
            // first off the walls and with the line clear of tags and of other size lines, then
            // off the walls; where that leaves the figure no place at all it may stand on one, as
            // a size read with effort is worth more than none
            let mut found = None;
            'find: for strict in [2, 1, 0] {
                for (da, db, slides) in self.inner_lines(&it, walls) {
                    let own = (da, db);
                    if strict == 2 && (tags.iter().any(|t| super::declutter::crosses(&own, *t)) || lines.iter().any(|l| beside(&own, l))) {
                        continue;
                    }
                    let mid = [(da[0] + db[0]) / 2.0, (da[1] + db[1]) / 2.0];
                    for s in slides {
                        let c = [mid[0] + it.u[0] * s, mid[1] + it.u[1] * s];
                        let text = along(it.s.clone(), c, it.u, it.up, self.wt.dim_text, num(self.dim, "text_gap"));
                        let r = grow(text.rect());
                        if placed.iter().any(|p| hit(&r, p)) || strict > 0 && walls.iter().any(|w| super::declutter::crosses(w, r)) {
                            continue;
                        }
                        found = Some((da, db, text, r));
                        break 'find;
                    }
                }
            }
            let Some((da, db, text, r)) = found else { continue };
            placed.push(r);
            lines.push((da, db));
            pen.line(vec![da, db], false, self.wt.dim, DIMS);
            self.tick(pen, da, it.u, it.n);
            self.tick(pen, db, [-it.u[0], -it.u[1]], it.n);
            for (q, t) in &text.lines {
                pen.text(*q, text.h, text.rot, t, text.layer);
            }
            drawn += 1;
        }
        drawn
    }
}

/// The sizes left when each is said once: rooms in one row have the same depth, and one figure
/// for it serves the row. A size further than [`REACH`] from the same one is said again.
pub(super) fn said_once(items: Vec<InnerDim>) -> Vec<InnerDim> {
    /// Half the width of an A3 sheet, mm: as far as the eye follows a wall line.
    const REACH: f64 = 100.0;
    /// Openings are narrower, m: each door keeps its own size.
    const ROOM: f64 = 1.7;
    /// Ends on one wall line, mm.
    const SAME: f64 = 0.05;
    let mut out: Vec<InnerDim> = vec![];
    for it in items {
        let mid = |d: &InnerDim| [(d.pa[0] + d.pb[0]) / 2.0, (d.pa[1] + d.pb[1]) / 2.0];
        let says = |o: &InnerDim| {
            let along = |p: [f64; 2]| p[0] * it.u[0] + p[1] * it.u[1];
            let ends = |d: &InnerDim| {
                let (a, b) = (along(d.pa), along(d.pb));
                (a.min(b), a.max(b))
            };
            let (p, q) = (ends(&it), ends(o));
            let (m, n) = (mid(&it), mid(o));
            o.s == it.s
                && it.value >= ROOM
                && !o.fixed
                && (o.u[0] * it.u[1] - o.u[1] * it.u[0]).abs() < 1e-6
                && (p.0 - q.0).abs() < SAME
                && (p.1 - q.1).abs() < SAME
                && (m[0] - n[0]).hypot(m[1] - n[1]) <= REACH
        };
        if it.fixed || !out.iter().any(says) {
            out.push(it);
        }
    }
    out
}

/// Room tag: three centred lines; candidates — shifts up/down/sideways.
pub(super) fn room_tag(c: [f64; 2], lines: &[&str], h: f64, layer: usize) -> Pending {
    let ls = lines
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let y = c[1] + (lines.len() as f64 - 2.0) * h * 0.8 - i as f64 * h * 1.6;
            ([c[0] - text_width(s, h) / 2.0, y], s.to_string())
        })
        .collect();
    let s = 1.6 * h;
    let moves = vec![
        [0.0, 0.0],
        [0.0, -s],
        [0.0, s],
        [0.0, -2.0 * s],
        [0.0, 2.0 * s],
        [-3.0 * s, 0.0],
        [3.0 * s, 0.0],
    ];
    Pending {
        lines: ls,
        h,
        rot: 0.0,
        layer,
        moves,
    }
}

pub(super) fn elev_text(e: f64, sep: &str) -> String {
    if e.abs() < 5e-4 {
        format!("±{}", fmt_num(0.0, 3, sep))
    } else if e > 0.0 {
        format!("+{}", fmt_num(e, 3, sep))
    } else {
        format!("-{}", fmt_num(-e, 3, sep))
    }
}

pub(super) struct Ctx<'a> {
    pub dim: &'a Value,
    pub wt: &'a Weights,
    pub scale: f64,
    pub units: LengthUnits,
    pub sep: &'a str,
}

impl Ctx<'_> {
    fn tick(&self, pen: &mut Pen, p: [f64; 2], u: [f64; 2], n: [f64; 2]) {
        let sz = num(self.dim, "size");
        if super::text(self.dim, "terminator") == "dot" {
            pen.fill(vec![arc_pts(p, super::DOT_R, 0.0, 360.0)], 0, DIMS);
            return;
        }
        if super::text(self.dim, "terminator") == "tick" {
            let t = [
                (u[0] + n[0]) * sz / 2.0 / 2f64.sqrt(),
                (u[1] + n[1]) * sz / 2.0 / 2f64.sqrt(),
            ];
            pen.line(
                vec![[p[0] - t[0], p[1] - t[1]], [p[0] + t[0], p[1] + t[1]]],
                false,
                self.wt.outline,
                DIMS,
            );
        } else {
            let base = [p[0] + u[0] * sz, p[1] + u[1] * sz];
            let hw = sz / 6.0;
            pen.line(
                vec![
                    p,
                    [base[0] + n[0] * hw, base[1] + n[1] * hw],
                    [base[0] - n[0] * hw, base[1] - n[1] * hw],
                ],
                true,
                self.wt.dim,
                DIMS,
            );
        }
    }

    /// Paper offset of row `tier` (< 0 — none).
    fn tier(&self, tier: i32) -> f64 {
        if tier < 0 {
            0.0
        } else {
            num(self.dim, "first") + tier as f64 * num(self.dim, "step")
        }
    }

    /// Draws a dimension; returns the label for layout. `tf` — model (m) → sheet (mm).
    pub fn draw(
        &self,
        pen: &mut Pen,
        tf: &dyn Fn((f64, f64)) -> [f64; 2],
        tier: i32,
        g: &DimGeom,
    ) -> Option<Pending> {
        let (gap, over) = (num(self.dim, "gap"), num(self.dim, "overshoot"));
        let (wd, th, tg) = (self.wt.dim, self.wt.dim_text, num(self.dim, "text_gap"));
        let extra = self.tier(tier);
        match g {
            DimGeom::Linear(l) => {
                let n = [l.n.x, l.n.y];
                let (la, lb) = l.line(0.0);
                let sh = |p: [f64; 2]| [p[0] + n[0] * extra, p[1] + n[1] * extra];
                let (da, db) = (sh(tf((la.x, la.y))), sh(tf((lb.x, lb.y))));
                let (pa, pb) = (tf((l.a.x, l.a.y)), tf((l.b.x, l.b.y)));
                let u = norm([db[0] - da[0], db[1] - da[1]])?;
                pen.line(vec![da, db], false, wd, DIMS);
                for (p, d) in [(pa, da), (pb, db)] {
                    let e = norm([d[0] - p[0], d[1] - p[1]]).unwrap_or(n);
                    let len = ((d[0] - p[0]).powi(2) + (d[1] - p[1]).powi(2)).sqrt();
                    if len > gap {
                        pen.line(
                            vec![
                                [p[0] + e[0] * gap, p[1] + e[1] * gap],
                                [d[0] + e[0] * over, d[1] + e[1] * over],
                            ],
                            false,
                            wd,
                            DIMS,
                        );
                    }
                }
                self.tick(pen, da, u, n);
                self.tick(pen, db, [-u[0], -u[1]], n);
                let mid = [(da[0] + db[0]) / 2.0, (da[1] + db[1]) / 2.0];
                Some(along(
                    format_length(l.value(), self.units),
                    mid,
                    u,
                    n,
                    th,
                    tg,
                ))
            }
            DimGeom::Arc {
                center,
                radius,
                a0,
                a1,
                value,
            } => {
                let c = tf(*center);
                let r0 = paper_mm(*radius, self.scale);
                let rp = r0 + extra;
                pen.line(arc_pts(c, rp, *a0, *a1), false, wd, DIMS);
                let dir = |a: f64| {
                    let t = a.to_radians();
                    [t.cos(), t.sin()]
                };
                for (a, s) in [(*a0, 1.0), (*a1, -1.0)] {
                    let e = dir(a);
                    if extra > gap {
                        pen.line(
                            vec![
                                [c[0] + e[0] * (r0 + gap), c[1] + e[1] * (r0 + gap)],
                                [c[0] + e[0] * (rp + over), c[1] + e[1] * (rp + over)],
                            ],
                            false,
                            wd,
                            DIMS,
                        );
                    }
                    let tan = [-e[1] * s, e[0] * s];
                    self.tick(pen, [c[0] + e[0] * rp, c[1] + e[1] * rp], tan, e);
                }
                let sweep = (a1 - a0).rem_euclid(360.0);
                let e = dir(a0 + sweep / 2.0);
                let mid = [c[0] + e[0] * rp, c[1] + e[1] * rp];
                Some(along(
                    format_length(*value, self.units),
                    mid,
                    [-e[1], e[0]],
                    e,
                    th,
                    tg,
                ))
            }
            DimGeom::Radial {
                center,
                radius,
                angle,
            } => {
                let c = tf(*center);
                let rp = paper_mm(*radius, self.scale);
                let t = angle.to_radians();
                let e = [t.cos(), t.sin()];
                let tip = [c[0] + e[0] * rp, c[1] + e[1] * rp];
                pen.line(vec![c, tip], false, wd, DIMS);
                self.tick(pen, tip, [-e[0], -e[1]], [-e[1], e[0]]);
                let mid = [c[0] + e[0] * rp * 0.5, c[1] + e[1] * rp * 0.5];
                let s = format!("R{}", format_length(*radius, self.units));
                Some(along(s, mid, e, [-e[1], e[0]], th, tg))
            }
            DimGeom::Angular {
                center,
                radius,
                a0,
                a1,
                value,
            } => {
                let c = tf(*center);
                let rp = paper_mm(*radius, self.scale).max(num(self.dim, "first")) + extra;
                pen.line(arc_pts(c, rp, *a0, *a1), false, wd, DIMS);
                let dir = |a: f64| {
                    let t = a.to_radians();
                    [t.cos(), t.sin()]
                };
                for (a, s) in [(*a0, 1.0), (*a1, -1.0)] {
                    let e = dir(a);
                    self.tick(
                        pen,
                        [c[0] + e[0] * rp, c[1] + e[1] * rp],
                        [-e[1] * s, e[0] * s],
                        e,
                    );
                }
                let sweep = (a1 - a0).rem_euclid(360.0);
                let e = dir(a0 + sweep / 2.0);
                let mid = [c[0] + e[0] * rp, c[1] + e[1] * rp];
                Some(along(
                    format!("{}°", fmt_num(*value, 2, self.sep)),
                    mid,
                    [-e[1], e[0]],
                    e,
                    th,
                    tg,
                ))
            }
            DimGeom::Spot { at, value } => {
                let p = tf(*at);
                let k = self.wt.tag * 0.8;
                pen.line(
                    vec![p, [p[0] - k, p[1] + k], [p[0] + k, p[1] + k]],
                    true,
                    self.wt.thin,
                    DIMS,
                );
                pen.line(
                    vec![[p[0] - k, p[1] + k], [p[0] + k + 2.0 * k, p[1] + k]],
                    false,
                    self.wt.thin,
                    DIMS,
                );
                let s = elev_text(*value, self.sep);
                Some(along(
                    s,
                    [
                        p[0] + k + text_width(&elev_text(*value, self.sep), th) / 2.0,
                        p[1] + k,
                    ],
                    [1.0, 0.0],
                    [0.0, 1.0],
                    th,
                    tg,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_of_a_row_of_rooms_is_said_once() {
        let d = |x: f64, y0: f64, y1: f64, s: &str| InnerDim { pa: [x, y0], pb: [x, y1], u: [0.0, 1.0], n: [1.0, 0.0], up: [-1.0, 0.0], s: s.into(), value: (y1 - y0).abs() / 10.0, fixed: false };
        let left = said_once(vec![
            d(10.0, 0.0, 42.0, "4200"),
            // the next room of the row, and the same drawn downwards
            d(40.0, 0.0, 42.0, "4200"),
            InnerDim { pa: [60.0, 42.0], pb: [60.0, 0.0], u: [0.0, -1.0], ..d(60.0, 0.0, 42.0, "4200") },
            // another row, another size, and the far end of a long floor
            d(10.0, 60.0, 102.0, "4200"),
            d(20.0, 0.0, 30.0, "3000"),
            d(140.0, 0.0, 42.0, "4200"),
            // two doors of one size, one over the other
            d(10.0, 110.0, 119.0, "900"),
            d(30.0, 110.0, 119.0, "900"),
        ]);
        let at: Vec<f64> = left.iter().map(|d| d.pa[0]).collect();
        assert_eq!(at, [10.0, 10.0, 20.0, 140.0, 10.0, 30.0]);
    }

    #[test]
    fn font_widths_exact() {
        // embedded font advances, 1/1000 em: digits 572, 'R' 622, '.' 268, '±' 572, '°' 428
        let (upem, _) = metrics();
        assert_eq!(*upem, 1000.0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(text_width("6000", 2.5), 5.72));
        assert!(near(text_width("R5000", 2.5), 7.275));
        assert!(near(text_width("±0.000", 1.0), 3.128));
        assert!(near(text_width("53.13°", 1.0), 2.984));
        // CJK without a glyph in the primary font: 1 em
        assert!(near(text_width("\u{4E2D}", 2.0), 2.0));
        assert_eq!(text_width("", 3.0), 0.0);
    }

    #[test]
    fn combining_marks_add_no_width() {
        // a base letter plus a combining accent is as wide as the base letter alone
        for (base, composed) in [("e", "e\u{301}"), ("l", "l\u{328}"), ("c", "c\u{327}")] {
            assert_eq!(text_width(composed, 4.0), text_width(base, 4.0), "{composed:?}");
        }
        // the diameter sign is measured as the glyph it is drawn with
        assert_eq!(text_width("\u{2300}", 4.0), text_width("\u{D8}", 4.0));
        // zero-width spaces take no room either
        assert_eq!(text_width("a\u{200B}b", 4.0), text_width("ab", 4.0));
    }

    #[test]
    fn other_scripts_are_as_wide_as_the_glyphs_the_pdf_draws() {
        let words = [
            (0, "\u{645}\u{643}\u{62A}\u{628}"),
            (1, "\u{5E9}\u{5DC}\u{5D5}\u{5DD}"),
            (2, "\u{E1C}\u{E31}\u{E07}"),
            (3, "\u{928}\u{915}\u{94D}\u{936}\u{93E}"),
            (4, "\u{9A8}\u{995}\u{9B6}\u{9BE}"),
        ];
        for (k, word) in words {
            let face = ttf_parser::Face::parse(crate::pdf::SCRIPTS[k], 0).unwrap();
            let upem = face.units_per_em() as f64;
            let one = |c: char| face.glyph_hor_advance(face.glyph_index(c).unwrap()).unwrap_or(0) as f64 / upem;
            let drawn: f64 = crate::pdf::visual(word).chars().map(one).sum();
            assert!((text_width(word, 4.0) - drawn * 4.0).abs() < 0.02, "{word}: {} {}", text_width(word, 4.0), drawn * 4.0);
            assert!((drawn - 0.55 * word.chars().count() as f64).abs() > 0.02, "{word}: no better than the guess");
        }
    }

    #[test]
    fn readable_rotation() {
        assert_eq!(readable([1.0, 0.0]), 0.0);
        assert_eq!(readable([-1.0, 0.0]), 0.0);
        assert_eq!(readable([0.0, -1.0]), 90.0);
        assert_eq!(readable([0.0, 1.0]), 90.0);
        assert_eq!(readable([-0.6, -0.8]), 53.130102354);
    }
}
