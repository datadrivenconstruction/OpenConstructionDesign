// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Frames on plans and sections around the parts another sheet of the set draws larger, with the
//! number of that view and of its sheet. Read from the placements, so they follow a renumbering.

use ddc_model::{Model, ViewRef, ViewportDef, DSET_COPY, DSET_FIELD};

use super::dset::mark_box;
use super::{arc_pts, dashed, text_w, Mark, Pen, SheetDrawing, SheetError, TAGS};

/// A larger view elsewhere in the set: what it shows, its crop, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    pub view: ViewRef,
    pub crop: [f64; 4],
    pub detail: String,
    pub sheet: i64,
    pub viewport: i64,
    pub sheet_number: String,
}

/// Bubble radius and line weight, mm.
const R: f64 = 4.0;
const WEIGHT: f64 = 0.25;
const DASH: [f64; 2] = [3.0, 1.5];

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// The enlarged views and details of the drawing sets of the model.
pub(super) fn callouts(m: &Model) -> Result<Vec<Callout>, SheetError> {
    let mut out: Vec<Callout> = vec![];
    let mut sheets = m.sheets().map_err(me)?;
    // a copy of a sheet draws as its source: the frame keeps naming the source
    sheets.sort_by_key(|(_, s)| s.fields.contains_key(DSET_COPY));
    for (id, s) in sheets {
        let copy = s.fields.contains_key(DSET_COPY);
        let key = s.fields.get(DSET_FIELD).map_or("", String::as_str);
        if !key.starts_with("enlarged:") && !key.starts_with("details:") {
            continue;
        }
        let details = m.viewport_details(id).map_err(me)?;
        for (vid, v) in m.viewports(id).map_err(me)? {
            if let Some(crop) = v.crop {
                if copy && out.iter().any(|c| c.view == v.view && c.crop == crop) {
                    continue;
                }
                let detail = details.iter().find(|d| d.0 == vid).map_or_else(String::new, |d| d.1.clone());
                out.push(Callout {
                    view: v.view,
                    crop,
                    detail,
                    sheet: id,
                    viewport: vid,
                    sheet_number: s.number.clone(),
                });
            }
        }
    }
    Ok(out)
}

fn hit(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Callouts of `all` on viewport `k` of sheet `sheet`; a plan shows those of its `levels`.
pub(super) fn draw(
    dr: &mut SheetDrawing,
    k: usize,
    sheet: i64,
    v: &ViewportDef,
    levels: &[i64],
    all: &[Callout],
    rect: [f64; 4],
) {
    let shown = |c: &&Callout| match (c.view, v.view) {
        (ViewRef::Plan { level, .. }, ViewRef::Plan { .. }) => levels.contains(&level),
        (ViewRef::View(a), ViewRef::View(b)) => a == b,
        _ => false,
    };
    let here: Vec<&Callout> = all.iter().filter(|c| c.sheet != sheet).filter(shown).collect();
    if here.is_empty() {
        return;
    }
    let (sc, mc, s) = dr.transforms[k];
    let tf = |x: f64, y: f64| [sc[0] + (x - mc[0]) / s, sc[1] + (y - mc[1]) / s];
    let mut taken: Vec<[f64; 4]> = dr
        .marks
        .iter()
        .filter(|(vp, m)| *vp == Some(k) && matches!(m, Mark::Text { .. }))
        .map(|(_, m)| mark_box(m))
        .collect();
    let frame = |c: &Callout| (tf(c.crop[0], c.crop[1]), tf(c.crop[2], c.crop[3]));
    // the frames stop at the figures and names of the view, as its section lines do
    let from = dr.marks.len();
    let mut pen = Pen { out: &mut dr.marks, vp: Some(k) };
    for c in &here {
        let (a, b) = frame(c);
        let ring = [a, [b[0], a[1]], b, [a[0], b[1]]];
        for i in 0..4 {
            for seg in dashed(ring[i], ring[(i + 1) % 4], &DASH) {
                pen.line(seg.to_vec(), false, WEIGHT, TAGS);
            }
        }
    }
    super::declutter::break_dashes(&mut dr.marks, k, from);
    let drawn: Vec<([f64; 2], [f64; 2])> = dr
        .marks
        .iter()
        .filter(|(vp, _)| *vp == Some(k))
        .map(|(_, m)| (m.stroke_points(0.2), matches!(m, Mark::Line { closed: true, .. })))
        .flat_map(|(p, closed)| {
            let last = if closed && p.len() > 2 { Some((p[p.len() - 1], p[0])) } else { None };
            p.windows(2).map(|w| (w[0], w[1])).chain(last).collect::<Vec<_>>()
        })
        .collect();
    for c in here {
        let (a, b) = frame(c);
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: Some(k),
        };
        // outside a corner first, then inside one, then further off: the place that covers the
        // fewest texts, then lines
        let mut spots = vec![];
        for d in [R + 1.0, R + 4.0, R + 8.0, R + 13.0, R + 19.0] {
            for (sx, sy) in [(1.0, 1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, -1.0)] {
                for (p, x, y) in [(b, 1.0, 1.0), ([a[0], b[1]], -1.0, 1.0), ([b[0], a[1]], 1.0, -1.0), (a, -1.0, -1.0)] {
                    spots.push((p, [p[0] + sx * x * d, p[1] + sy * y * d]));
                }
            }
        }
        let cost = |(p, o): ([f64; 2], [f64; 2])| {
            let bx = [o[0] - R, o[1] - R, o[0] + R, o[1] + R];
            let off = bx[0] < rect[0] || bx[1] < rect[1] || bx[2] > rect[0] + rect[2] || bx[3] > rect[1] + rect[3];
            // nor does its leader run through a word
            let over = |t: &[f64; 4]| hit(*t, bx) || super::declutter::crosses(&(p, o), *t);
            let texts = taken.iter().filter(|t| over(t)).count() + if off { 100 } else { 0 };
            (texts, drawn.iter().filter(|s| super::declutter::crosses(s, bx)).count())
        };
        let Some(&(corner, o)) = spots.iter().min_by_key(|s| cost(**s)) else {
            continue;
        };
        let to = [o[0] - corner[0], o[1] - corner[1]];
        let l = to[0].hypot(to[1]);
        pen.line(vec![corner, [o[0] - to[0] / l * R, o[1] - to[1] / l * R]], false, WEIGHT, TAGS);
        pen.line(arc_pts(o, R, 0.0, 360.0), true, WEIGHT, TAGS);
        pen.line(vec![[o[0] - R, o[1]], [o[0] + R, o[1]]], false, WEIGHT, TAGS);
        for (t, h, dy) in [(&c.detail, 2.5, R * 0.45), (&c.sheet_number, 1.8, -R * 0.45)] {
            let w = text_w(t, h);
            let h = if w > R * 1.6 { h * R * 1.6 / w } else { h };
            pen.text([o[0] - text_w(t, h) / 2.0, o[1] + dy - h / 2.0], h, 0.0, t, TAGS);
        }
        dr.links.push(super::SheetLink {
            view: Some(k),
            rect: [o[0] - R, o[1] - R, 2.0 * R, 2.0 * R],
            sheet: c.sheet,
            viewport: Some(c.viewport),
        });
        taken.push([o[0] - R, o[1] - R, o[0] + R, o[1] + R]);
    }
}
