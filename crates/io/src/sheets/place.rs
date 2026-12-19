// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a viewport may stand on its sheet: the drawing area inside the frame with the title
//! block cut out, how far a placed view reaches on paper with everything it draws (title, level
//! marks, dimensions), the centres that keep it on the paper and the middle of the free area.

use ddc_model::Model;

use super::set::{Composed, PlacedKind};
use super::{data, num, paper_size, sheet_template, SheetError};

/// Drawing area of a sheet, mm from its lower-left corner: inside the frame `[x0, y0, x1, y1]`,
/// the title block `[x0, y0, x1, y1]` in its lower-right corner cut out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetArea {
    pub frame: [f64; 4],
    pub stamp: [f64; 4],
}

/// How far a placed view reaches from its viewport centre on paper, mm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reach {
    pub l: f64,
    pub r: f64,
    pub b: f64,
    pub t: f64,
}

impl Reach {
    pub fn w(&self) -> f64 {
        self.l + self.r
    }

    pub fn h(&self) -> f64 {
        self.b + self.t
    }

    /// The box [x0, y0, x1, y1] around centre `c`.
    pub fn around(&self, c: (f64, f64)) -> [f64; 4] {
        [c.0 - self.l, c.1 - self.b, c.0 + self.r, c.1 + self.t]
    }

    /// The reach at scale `to` of a view drawn at `from` in frame `rect` [x, y, w, h]: the drawing
    /// inside the frame, `model` [w, h] metres, scales; what the sheet draws in paper mm (the
    /// frame's margin, the title, level labels and dimensions past it) keeps its size.
    pub fn rescaled(&self, rect: [f64; 4], model: [f64; 2], from: f64, to: f64) -> Reach {
        let size = |paper: f64, m: f64| m * 1000.0 / to + (paper - m * 1000.0 / from);
        let (w, h) = (size(rect[2], model[0]), size(rect[3], model[1]));
        Reach {
            l: self.l - rect[2] / 2.0 + w / 2.0,
            r: self.r - rect[2] / 2.0 + w / 2.0,
            b: self.b - rect[3] / 2.0 + h / 2.0,
            t: self.t - rect[3] / 2.0 + h / 2.0,
        }
    }
}

/// The centres a view may take: x and y inside the frame, and off the title block either left of
/// `left_of` or above `above`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CentreRange {
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub left_of: f64,
    pub above: f64,
}

impl CentreRange {
    pub fn holds(&self, c: (f64, f64)) -> bool {
        let e = 1e-6;
        c.0 >= self.x[0] - e
            && c.0 <= self.x[1] + e
            && c.1 >= self.y[0] - e
            && c.1 <= self.y[1] + e
            && (c.0 <= self.left_of + e || c.1 >= self.above - e)
    }
}

impl SheetArea {
    /// The area of sheet `id`: its paper, profile and own title block template, as the sheet
    /// keeps its views in when it is drawn.
    pub fn of(m: &Model, id: i64) -> Result<SheetArea, SheetError> {
        SheetArea::of_def(m, &m.sheet(id).map_err(|e| SheetError(e.to_string()))?)
    }

    /// Same for a sheet that need not be in the model.
    pub fn of_def(m: &Model, s: &ddc_model::SheetDef) -> Result<SheetArea, SheetError> {
        let (w, h) = paper_size(&s.paper, s.landscape)?;
        let st = &data()["standards"][s.standard.as_str()];
        if st.is_null() {
            return Err(SheetError(format!("unknown standard '{}'", s.standard)));
        }
        let fr = &st["frame"];
        let frame = [num(fr, "left"), num(fr, "bottom"), w - num(fr, "right"), h - num(fr, "top")];
        let (sw, sh) = match sheet_template(m, s)? {
            Some(t) => (t.w, t.h),
            None => (num(&st["stamp"], "w"), num(&st["stamp"], "h")),
        };
        Ok(SheetArea::new(frame, (sw, sh)))
    }

    /// The area inside `frame` with a title block of `stamp` (w, h) in its lower-right corner.
    pub fn new(frame: [f64; 4], stamp: (f64, f64)) -> SheetArea {
        SheetArea { frame, stamp: super::stamp_box(frame, stamp) }
    }

    /// The centres that keep a view of reach `e` inside the frame and off the title block; None
    /// when the view is larger than the frame.
    pub fn centres(&self, e: &Reach) -> Option<CentreRange> {
        let f = self.frame;
        let x = [f[0] + e.l, f[2] - e.r];
        let y = [f[1] + e.b, f[3] - e.t];
        if x[0] > x[1] + 1e-6 || y[0] > y[1] + 1e-6 {
            return None;
        }
        let r = CentreRange { x, y, left_of: self.stamp[0] - e.r, above: self.stamp[3] + e.b };
        // beside the title block or above it, at least one of the two must be in the frame
        (r.left_of >= x[0] - 1e-6 || r.above <= y[1] + 1e-6).then_some(r)
    }

    /// The middle of the larger free part of the sheet a view of reach `e` fits: beside the title
    /// block over the full height, or above it over the full width. None when it fits neither.
    pub fn centred(&self, e: &Reach) -> Option<(f64, f64)> {
        let f = self.frame;
        let parts = [[f[0], f[1], self.stamp[0], f[3]], [f[0], self.stamp[3], f[2], f[3]]];
        parts
            .iter()
            .filter_map(|p| {
                let (w, h) = (p[2] - p[0], p[3] - p[1]);
                let slack = (w - e.w()).min(h - e.h());
                (slack >= -1e-6).then(|| {
                    let c = (p[0] + (w - e.w()) / 2.0 + e.l, p[1] + (h - e.h()) / 2.0 + e.b);
                    (slack, c)
                })
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }
}

/// Viewport `vp` as composed sheet `c` draws it: its frame [x, y, w, h] and how far its view,
/// title, marks and dimensions reach around the frame's centre. None when the sheet has no such
/// viewport.
pub fn viewport_reach(c: &Composed, vp: i64) -> Option<([f64; 4], Reach)> {
    let k = c.placed.iter().position(|p| p.kind == PlacedKind::Viewport(vp))?;
    let rect = c.placed[k].rect;
    let mut b = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
    for (_, m) in c.drawing.marks.iter().filter(|(v, _)| *v == Some(k)) {
        let q = super::dset::mark_box(m);
        if q.iter().all(|v| v.is_finite()) {
            b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[2]), b[3].max(q[3])];
        }
    }
    let (cx, cy) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    Some((rect, Reach { l: cx - b[0], r: b[2] - cx, b: cy - b[1], t: b[3] - cy }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An A3 landscape sheet with a 185 x 55 mm title block, as the ISO profile draws it.
    fn a3() -> SheetArea {
        SheetArea::new([20.0, 10.0, 410.0, 287.0], (185.0, 55.0))
    }

    #[test]
    fn the_keep_out_is_the_box_the_sheet_draws_its_title_block_in() {
        assert_eq!(a3().stamp, crate::sheets::stamp_box([20.0, 10.0, 410.0, 287.0], (185.0, 55.0)));
        assert_eq!(a3().stamp, [225.0, 10.0, 410.0, 65.0]);
    }

    #[test]
    fn a_view_stands_inside_the_frame_and_off_the_title_block() {
        let a = a3();
        let e = Reach { l: 50.0, r: 50.0, b: 30.0, t: 30.0 };
        let r = a.centres(&e).unwrap();
        assert_eq!((r.x, r.y), ([70.0, 360.0], [40.0, 257.0]));
        assert_eq!((r.left_of, r.above), (175.0, 95.0));
        assert!(r.holds((100.0, 100.0)));
        assert!(r.holds((300.0, 200.0)), "above the title block");
        assert!(!r.holds((300.0, 60.0)), "over the title block");
        assert!(!r.holds((50.0, 100.0)), "past the left frame");
        assert!(!r.holds((100.0, 270.0)), "past the top frame");
        let big = Reach { l: 200.0, r: 200.0, b: 10.0, t: 10.0 };
        assert!(a.centres(&big).is_none(), "wider than the frame");
        // as tall as the frame and too wide to stand beside the title block
        let tall = Reach { l: 150.0, r: 150.0, b: 135.0, t: 135.0 };
        assert!(a.centres(&tall).is_none());
    }

    #[test]
    fn a_centred_view_takes_the_middle_of_the_larger_free_part() {
        let a = a3();
        let tall = Reach { l: 40.0, r: 40.0, b: 120.0, t: 120.0 };
        let c = a.centred(&tall).unwrap();
        assert_eq!(c, (122.5, 148.5), "beside the title block, full height");
        let wide = Reach { l: 180.0, r: 180.0, b: 50.0, t: 50.0 };
        let c = a.centred(&wide).unwrap();
        assert_eq!(c, (215.0, 176.0), "above the title block, full width");
        assert!(a.centres(&tall).unwrap().holds(a.centred(&tall).unwrap()));
        assert!(a.centres(&wide).unwrap().holds(c));
        // the title hangs below: the box is centred, not the frame
        let titled = Reach { l: 40.0, r: 40.0, b: 60.0, t: 40.0 };
        let c = a.centred(&titled).unwrap();
        assert_eq!(c.1 - titled.b + titled.h() / 2.0, (a.frame[1] + a.frame[3]) / 2.0);
        assert!(a.centred(&Reach { l: 300.0, r: 300.0, b: 1.0, t: 1.0 }).is_none());
    }

    #[test]
    fn a_rescaled_view_scales_its_drawing_and_keeps_its_paper_margins() {
        // 20 x 10 m at 1:100 in a frame with 6 mm margins, its title 12 mm below
        let rect = [0.0, 0.0, 212.0, 112.0];
        let e = Reach { l: 106.0, r: 106.0, b: 68.0, t: 56.0 };
        let half = e.rescaled(rect, [20.0, 10.0], 100.0, 200.0);
        assert_eq!(half, Reach { l: 56.0, r: 56.0, b: 43.0, t: 31.0 });
        assert_eq!(e.rescaled(rect, [20.0, 10.0], 100.0, 100.0), e);
    }
}
