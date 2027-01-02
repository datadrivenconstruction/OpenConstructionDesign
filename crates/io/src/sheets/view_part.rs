// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a sheet draws for one part of a view that did not fit it whole: the match lines with the
//! number of the neighbouring view and sheet, and a small key with all parts, this one toned.
//! Read from the placements, so the references follow a renumbering.

use ddc_model::view_parts::{of_crops, Part};
use ddc_model::{Model, PlanView, ViewPrim, ViewRef, DSET_COPY, DSET_FIELD};

use super::dset::mark_box;
use super::mark_room::stem;
use super::set::Ctx;
use super::{dashed, text_w, Mark, Pen, SheetDrawing, SheetError, DETAIL, DIMS, GRID, LEVELS, NOTES, TAGS, TITLES};

/// Overlap beyond a match line, sheet mm.
pub(super) const LAP: f64 = 10.0;
/// Match line: weight, dashes and how far it runs past the drawing.
const WEIGHT: f64 = 0.7;
const DASH: [f64; 4] = [12.0, 2.5, 2.5, 2.5];
const PAST: f64 = 4.0;
/// Beyond a match line: line weight, tone of lines, and of fills at the least.
const PALE_LINE: f64 = 0.13;
const PALE: u8 = 165;
const PALE_FILL: u8 = 215;
/// Text heights of the match label and of the key.
const LABEL_H: f64 = 2.5;
const KEY_H: f64 = 1.8;
/// Largest key, and the most cut faces it draws.
const KEY: (f64, f64) = (46.0, 18.0);
const FACES: usize = 1500;

/// A part of a view on its sheet, with all parts of the view.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedPart {
    pub viewport: i64,
    pub at: usize,
    pub parts: Vec<Part>,
    /// Number of the view and of its sheet, by part.
    pub refs: Vec<String>,
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Lines thin and grey, fills light: the drawing beyond a match line.
fn pale(marks: &mut [(Option<usize>, Mark)], k: usize) {
    for (_, m) in marks.iter_mut().filter(|(v, _)| *v == Some(k)) {
        match m {
            Mark::Line { weight, rgb, .. } | Mark::Arc { weight, rgb, .. } => (*weight, *rgb) = (weight.min(PALE_LINE), Some([PALE; 3])),
            Mark::Fill { gray, rgb, .. } => {
                *gray = (*gray).max(PALE_FILL);
                *rgb = rgb.map(|c| c.map(|v| v.max(PALE_FILL)));
            }
            Mark::Text { .. } => {}
        }
    }
}

fn number(detail: &str, sheet: &str) -> String {
    match detail.is_empty() {
        true => sheet.to_string(),
        false => format!("{detail}/{sheet}"),
    }
}

/// The parts of views on the plans, sections and elevations of the model's drawing set.
pub(super) fn placed(m: &Model) -> Result<Vec<PlacedPart>, SheetError> {
    /// The viewports of one view: id, crop, number.
    type Group = (ViewRef, Vec<(i64, [f64; 4], String)>);
    let mut views: Vec<Group> = vec![];
    let mut sheets = m.sheets().map_err(me)?;
    // sources first: the references name them, not the copies of their sheets
    sheets.sort_by_key(|(_, s)| s.fields.contains_key(DSET_COPY));
    for (id, s) in sheets {
        if !s.fields.contains_key(DSET_FIELD) || !super::set::of_building(&s) {
            continue;
        }
        let details = m.viewport_details(id).map_err(me)?;
        for (vid, v) in m.viewports(id).map_err(me)? {
            let Some(crop) = v.crop else { continue };
            // a dependent view put here by hand is no part of the set's plan
            if m.viewport_dependent(vid).map_err(me)?.is_some() {
                continue;
            }
            let detail = details.iter().find(|d| d.0 == vid).map_or("", |d| d.1.as_str());
            let one = (vid, crop, number(detail, &s.number));
            match views.iter_mut().find(|g| g.0 == v.view) {
                Some(g) => g.1.push(one),
                None => views.push((v.view, vec![one])),
            }
        }
    }
    let mut out = vec![];
    for (_, on) in views {
        // one part for each crop: a copied sheet shows the part of its source
        let (mut crops, mut refs): (Vec<[f64; 4]>, Vec<String>) = (vec![], vec![]);
        let at: Vec<usize> = on
            .iter()
            .map(|o| {
                crops.iter().position(|c| *c == o.1).unwrap_or_else(|| {
                    crops.push(o.1);
                    refs.push(o.2.clone());
                    crops.len() - 1
                })
            })
            .collect();
        let Some(parts) = of_crops(&crops) else { continue };
        out.extend(on.iter().zip(at).map(|(o, at)| PlacedPart { viewport: o.0, at, parts: parts.clone(), refs: refs.clone() }));
    }
    Ok(out)
}

impl PlacedPart {
    /// Part `at` of a view not placed yet: its references as wide as they get.
    pub(super) fn planned(at: usize, parts: &[Part]) -> PlacedPart {
        PlacedPart { viewport: 0, at, parts: parts.to_vec(), refs: vec!["0/A-000".into(); parts.len()] }
    }

    pub(super) fn part(&self) -> &Part {
        &self.parts[self.at]
    }

    /// The part's box for the marks of sections: at a match line it ends there, less the inset
    /// `m` those marks keep from an edge.
    pub(super) fn marks_rect(&self, dr: &SheetDrawing, k: usize, rect: [f64; 4], m: f64) -> [f64; 4] {
        let p = self.part();
        let (sc, mc, s) = dr.transforms[k];
        let on = |x: usize, v: f64| sc[x] + (v - mc[x]) / s;
        let side = |i: usize, edge: f64, out: f64| if p.next[i].is_some() { on(i % 2, p.own[i]) + out } else { edge };
        let (x0, y0) = (side(0, rect[0], -m), side(1, rect[1], -m));
        [x0, y0, side(2, rect[0] + rect[2], m) - x0, side(3, rect[1] + rect[3], m) - y0]
    }

    /// Lines and fills of view `k` cut at the crop `r`; the marks of the part were chosen by
    /// [`ddc_model::view_parts::show`] and stay whole. Where the part has no neighbour, drawn
    /// details and notes reach `more` mm past `r`; `areas` as in [`SheetDrawing::clip_view`].
    pub(super) fn clip(&self, dr: &mut SheetDrawing, k: usize, r: [f64; 4], more: f64, areas: bool) {
        let whole = |m: &Mark| match m {
            Mark::Text { .. } => true,
            Mark::Line { layer, .. } | Mark::Arc { layer, .. } | Mark::Fill { layer, .. } => [TAGS, DIMS, GRID, LEVELS, TITLES].contains(layer),
        };
        let mut marks = std::mem::take(&mut dr.marks);
        self.own_heights(&mut marks, k, dr.transforms[k], more);
        let (keep, cut): (Vec<_>, Vec<_>) = marks.into_iter().partition(|(v, m)| *v != Some(k) || whole(m));
        let note = |m: &Mark| match m {
            Mark::Fill { rgb: Some(_), layer: DETAIL, .. } if areas => false,
            m => more > 0.0 && [DETAIL, NOTES].contains(&super::mask::layer_of(m)),
        };
        let (notes, cut): (Vec<_>, Vec<_>) = cut.into_iter().partition(|(_, m)| note(m));
        // the cuts below know nothing of the links of the marks kept whole
        let links = std::mem::take(&mut dr.links);
        let mut all = self.laid(dr, k, r, cut);
        if !notes.is_empty() {
            let d = self.part().next.map(|n| if n.is_none() { more } else { 0.0 });
            all.append(&mut self.laid(dr, k, [r[0] - d[0], r[1] - d[1], r[2] + d[0] + d[2], r[3] + d[1] + d[3]], notes));
        }
        all.extend(keep);
        (dr.marks, dr.links) = (all, links);
    }

    /// `cut` cut at the box `r`, pale beyond the match lines: what the neighbour draws too stands back.
    fn laid(&self, dr: &mut SheetDrawing, k: usize, r: [f64; 4], cut: Vec<(Option<usize>, Mark)>) -> Vec<(Option<usize>, Mark)> {
        let p = self.part();
        let (sc, mc, s) = dr.transforms[k];
        let on = |i: usize, edge: f64| if p.next[i].is_some() { sc[i % 2] + (p.own[i] - mc[i % 2]) / s } else { edge };
        let (x0, y0, x1, y1) = (r[0], r[1], r[0] + r[2], r[1] + r[3]);
        let o = [on(0, x0), on(1, y0), on(2, x1), on(3, y1)];
        let laps = [[x0, y0, x1, o[1]], [x0, o[3], x1, y1], [x0, o[1], o[0], o[3]], [o[2], o[1], x1, o[3]]];
        let mut all = vec![];
        for (lap, b) in laps.into_iter().map(|b| (true, b)).chain([(false, o)]) {
            if b[2] - b[0] < 1e-6 || b[3] - b[1] < 1e-6 {
                continue;
            }
            dr.marks = cut.clone();
            dr.clip(k, [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
            if lap {
                pale(&mut dr.marks, k);
            }
            all.append(&mut dr.marks);
        }
        all
    }

    /// The heights of the ridge and the eaves stand on the part that holds their point. A height
    /// mark is a triangle on that point and the texts after it; a level ends at the right edge.
    fn own_heights(&self, marks: &mut Vec<(Option<usize>, Mark)>, k: usize, (sc, mc, s): ([f64; 2], [f64; 2], f64), more: f64) {
        // how far a level mark may be set off its line, mm
        const OFF: f64 = 10.0;
        let p = self.part().past(more * s);
        let at = |q: [f64; 2]| (mc[0] + (q[0] - sc[0]) * s, mc[1] + (q[1] - sc[1]) * s);
        let mut on = true;
        marks.retain(|(v, m)| match m {
            _ if *v != Some(k) => true,
            Mark::Line { pts, closed: true, layer: LEVELS, .. } if pts.len() == 3 => {
                let q = at(pts[0]);
                let level = p.next[2].is_none() && [-OFF, OFF].iter().any(|d| p.holds((q.0, q.1 + d * s)));
                // a level ends at the edge of the part; a height farther right is another part's
                on = p.holds(q) || level || (q.0 >= p.crop[2] - 1e-6 && q.0 <= p.crop[2] + OFF * s);
                on
            }
            Mark::Text { layer: LEVELS, .. } => on,
            _ => true,
        });
    }

    /// The match lines of view `k` and their labels, outside everything the view draws.
    pub(super) fn match_lines(&self, dr: &mut SheetDrawing, k: usize, rect: [f64; 4], ctx: &Ctx) {
        let p = self.part();
        let (sc, mc, s) = dr.transforms[k];
        let mut all = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
        for (_, m) in dr.marks.iter().filter(|(v, _)| *v == Some(k)) {
            let b = mark_box(m);
            all = [all[0].min(b[0]), all[1].min(b[1]), all[2].max(b[2]), all[3].max(b[3])];
        }
        let bubbles: Vec<[f64; 4]> = dr
            .marks
            .iter()
            .filter(|(v, m)| *v == Some(k) && matches!(m, Mark::Line { closed: true, layer: GRID, pts, .. } if pts.len() > 8))
            .map(|(_, m)| mark_box(m))
            .collect();
        let round = bubbles.first().map_or(0.0, |b| (b[2] - b[0]) / 2.0 + 1.0);
        let mut pen = Pen { out: &mut dr.marks, vp: Some(k) };
        for (i, n) in p.next.iter().enumerate() {
            let Some(n) = *n else { continue };
            let x = i % 2;
            let v = sc[x] + (p.own[i] - mc[x]) / s;
            let label = (ctx.text)("dset.part.match").replace("{ref}", &self.refs[n]);
            let (w, gap) = (text_w(&label, LABEL_H), 1.5);
            let (a, b, at, rot) = if x == 0 {
                let mid = rect[1] + rect[3] / 2.0 - w / 2.0;
                let tx = if i == 0 { all[0] - gap } else { all[2] + gap + LABEL_H };
                ([v, rect[1] - PAST], [v, rect[1] + rect[3] + PAST], [tx, mid], 90.0)
            } else {
                let mid = rect[0] + rect[2] / 2.0 - w / 2.0;
                let ty = if i == 1 { all[1] - gap - LABEL_H } else { all[3] + gap };
                ([rect[0] - PAST, v], [rect[0] + rect[2] + PAST, v], [mid, ty], 0.0)
            };
            for d in stem(a, b, round, &bubbles).into_iter().flat_map(|[a, b]| dashed(a, b, &DASH)) {
                pen.line(d.to_vec(), false, WEIGHT, TITLES);
            }
            pen.text(at, LABEL_H, rot, &label, TITLES);
        }
    }

    /// The key: the cut faces of the whole view, its parts with the numbers of their sheets, this
    /// one toned. It stands under the view beside its title where there is room clear of the other
    /// notes, else below them.
    pub(super) fn key(&self, dr: &mut SheetDrawing, k: usize, below: [f64; 4], whole: &PlanView) {
        let e = self.parts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |e, p| {
            [e[0].min(p.own[0]), e[1].min(p.own[1]), e[2].max(p.own[2]), e[3].max(p.own[3])]
        });
        let (w, h) = (e[2] - e[0], e[3] - e[1]);
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        let f = (KEY.0 / w).min(KEY.1 / h);
        let (kw, kh) = (w * f, h * f);
        let taken: Vec<[f64; 4]> = dr.marks.iter().filter(|(v, _)| *v == Some(k)).map(|(_, m)| mark_box(m)).collect();
        let hit = |b: [f64; 4]| taken.iter().filter(|t| t[0] < b[2] && t[2] > b[0] && t[1] < b[3] && t[3] > b[1]).map(|t| t[1]).reduce(f64::min);
        // clear of the title, the level mark and the north arrow
        const OFF: f64 = 8.0;
        let last = below[0] + below[2] - kw;
        let beside = (0..).map(|n| below[0] + 5.0 * f64::from(n)).take_while(|x| *x <= last + 1e-9);
        let high = below[1] - 3.0 - kh;
        let free = beside.into_iter().find(|x| hit([x - OFF, high - 2.0, x + kw + OFF, high + kh]).is_none());
        let (x, y) = match free {
            Some(x) => (x, high),
            None => {
                let (x, mut top) = (below[0], below[1] - 3.0);
                // one pass per mark in the way at most
                for _ in 0..taken.len().min(64) {
                    match hit([x - 2.0, top - kh, x + kw + 2.0, top]) {
                        Some(low) if low - 4.0 < top => top = low - 4.0,
                        _ => break,
                    }
                }
                (x, top - kh)
            }
        };
        let on = |q: (f64, f64)| [x + (q.0 - e[0]) * f, y + (q.1 - e[1]) * f];
        let mut pen = Pen { out: &mut dr.marks, vp: Some(k) };
        let ring = |o: [f64; 4]| vec![on((o[0], o[1])), on((o[2], o[1])), on((o[2], o[3])), on((o[0], o[3]))];
        pen.fill(vec![ring(self.part().own)], 215, TITLES);
        let faces: Vec<&Vec<(f64, f64)>> = whole
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Cut { ring, .. } => Some(ring),
                ViewPrim::SectionCut { rings, table, .. } if *table != "toposolid" => Some(rings),
                _ => None,
            })
            .collect();
        if faces.len() <= FACES {
            for r in faces {
                pen.fill(vec![r.iter().map(|q| on((q.0.clamp(e[0], e[2]), q.1.clamp(e[1], e[3])))).collect()], 140, TITLES);
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            pen.line(ring(p.own), true, if i == self.at { 0.35 } else { 0.18 }, TITLES);
        }
        for (i, p) in self.parts.iter().enumerate() {
            let c = on(((p.own[0] + p.own[2]) / 2.0, (p.own[1] + p.own[3]) / 2.0));
            let room = (p.own[2] - p.own[0]) * f - 1.0;
            // the sheet says enough unless it holds two parts
            let sheet = |r: &String| r.rsplit_once('/').map_or(r.clone(), |x| x.1.to_string());
            let twice = self.refs.iter().filter(|r| sheet(r) == sheet(&self.refs[i])).count() > 1;
            let s = &if twice && self.viewport != 0 { self.refs[i].clone() } else { sheet(&self.refs[i]) };
            let th = KEY_H.min(KEY_H * room / text_w(s, KEY_H).max(1e-6)).min((p.own[3] - p.own[1]) * f * 0.6);
            if th > 0.8 {
                let tw = text_w(s, th);
                let (l, b) = (c[0] - tw / 2.0, c[1] - th / 2.0);
                // the number stays readable over the cut faces
                pen.fill(vec![vec![[l - 0.4, b - 0.4], [l + tw + 0.4, b - 0.4], [l + tw + 0.4, b + th + 0.4], [l - 0.4, b + th + 0.4]]], 255, TITLES);
                pen.text([l, b], th, 0.0, s, TITLES);
            }
        }
    }
}

#[cfg(test)]
#[path = "view_part_tests.rs"]
mod tests;
