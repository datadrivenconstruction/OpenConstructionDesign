// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a sheet needs to show the reference drawings of a level in its plan viewports: where a
//! viewport puts the model on the paper, and the items of a picture. Files are decoded only when
//! a page is written.

use ddc_geom::pm::Pm;
use std::sync::Arc;

use ddc_model::{Model, ViewRef};

use super::{Composed, PlacedKind};
use crate::pdf::{Item, PdfImage};

/// A plan viewport on a sheet, mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// Index of the viewport on the sheet.
    pub vp: usize,
    pub level: i64,
    /// [x, y, w, h].
    pub clip: [f64; 4],
    /// The same point on the sheet and in the model.
    at: [f64; 2],
    model: [f64; 2],
    /// Model metres per sheet mm.
    pub per_mm: f64,
}

impl Window {
    pub fn to_sheet(&self, x: f64, y: f64) -> [f64; 2] {
        [self.at[0] + (x - self.model[0]) / self.per_mm, self.at[1] + (y - self.model[1]) / self.per_mm]
    }
}

/// The plan viewports of `sheet`, also when it was fitted to another paper.
pub fn windows(m: &Model, sheet: i64, c: &Composed) -> Vec<Window> {
    let mut out = vec![];
    for (vp, (id, def)) in m.viewports(sheet).unwrap_or_default().into_iter().enumerate() {
        let ViewRef::Plan { level, .. } = def.view else { continue };
        let Some(p) = c.placed.iter().find(|p| p.kind == PlacedKind::Viewport(id)) else { continue };
        let Some(&(at, model, per_mm)) = c.drawing.transforms.get(vp) else { continue };
        if !(per_mm > 0.0) {
            continue;
        }
        let mut w = Window { vp, level, clip: [0.0; 4], at, model, per_mm };
        let fit = p.scale / 1000.0 / per_mm;
        let (mid, sx, sy) = (w.to_sheet(p.model_c[0], p.model_c[1]), p.rect[2] * fit, p.rect[3] * fit);
        w.clip = [mid[0] - sx / 2.0, mid[1] - sy / 2.0, sx, sy];
        if w.clip.iter().all(|v| v.is_finite()) {
            out.push(w);
        }
    }
    out
}

/// A picture on a sheet, mm. Corners: below left, below right, above right, above left.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPicture {
    pub corners: [[f64; 2]; 4],
    /// [x, y, w, h].
    pub clip: [f64; 4],
    /// The shown part, 0..1 from the upper left corner: least, greatest.
    pub uv: [(f64, f64); 2],
    pub data: Arc<Vec<u8>>,
    pub layer: usize,
}

impl SheetPicture {
    /// Whether any of it lies in its viewport.
    pub fn seen(&self) -> bool {
        let span = |k: usize| self.corners.iter().fold((f64::MAX, f64::MIN), |r, c| (r.0.min(c[k]), r.1.max(c[k])));
        let ([x, y, w, h], (xs, ys)) = (self.clip, (span(0), span(1)));
        let fine = self.corners.iter().flatten().all(|v| v.is_finite());
        fine && xs.1 > x && xs.0 < x + w && ys.1 > y && ys.0 < y + h
    }
}

/// Dots per inch a picture is printed with.
const DPI: f64 = 200.0;

impl SheetPicture {
    /// Pixels the longest side of the whole file needs in print.
    pub fn side(&self) -> usize {
        let len = |a: usize, b: usize| {
            let (p, q) = (self.corners[a], self.corners[b]);
            (p[0] - q[0]).hypot_p(p[1] - q[1])
        };
        let [lo, hi] = self.uv;
        let mm = (len(0, 1) / (hi.0 - lo.0).max(1e-3)).max(len(0, 3) / (hi.1 - lo.1).max(1e-3));
        (mm / 25.4 * DPI).clamp(1.0, 1e5) as usize
    }
}

/// Page items of `list`. `decode`: file and wanted longest side to
/// pixels; a file it cannot read is left out.
pub fn items(list: &[SheetPicture], decode: &dyn Fn(&[u8], usize) -> Option<PdfImage>) -> Vec<Item> {
    let mut out = vec![];
    for p in list {
        let Some(img) = decode(&p.data, p.side()).and_then(|i| part(&i, p.uv)) else { continue };
        let [a, b, _, d] = p.corners;
        out.push(Item::Picture {
            m: [b[0] - a[0], b[1] - a[1], d[0] - a[0], d[1] - a[1], a[0], a[1]],
            clip: p.clip,
            image: Arc::new(img),
            layer: p.layer,
        });
    }
    out
}

/// The part `uv` of an image.
fn part(i: &PdfImage, uv: [(f64, f64); 2]) -> Option<PdfImage> {
    let (w, h) = (i.width as usize, i.height as usize);
    if w == 0 || h == 0 || i.rgba.len() != w * h * 4 {
        return None;
    }
    let cut = |lo: f64, hi: f64, n: usize| {
        let a = ((lo * n as f64).round() as usize).min(n - 1);
        (a, ((hi * n as f64).round() as usize).clamp(a + 1, n))
    };
    let ((x0, x1), (y0, y1)) = (cut(uv[0].0, uv[1].0, w), cut(uv[0].1, uv[1].1, h));
    let rgba = (y0..y1).flat_map(|y| &i.rgba[(y * w + x0) * 4..(y * w + x1) * 4]).copied().collect();
    Some(PdfImage { width: (x1 - x0) as u32, height: (y1 - y0) as u32, rgba })
}

#[cfg(test)]
mod tests {
    use super::super::{print_composed, Ctx, LengthUnits};
    use super::*;
    use crate::pdf::{Sheet, SheetLayer};

    /// Upper left quarter red, the rest blue; shown turned by a quarter.
    #[test]
    fn a_picture_prints_in_its_viewport_at_its_place() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L", 0.0).unwrap();
        let s = m.add_sheet(&ddc_model::SheetDef::new("A-1", "a")).unwrap();
        m.add_viewport(&ddc_model::ViewportDef {
            sheet: s,
            view: ViewRef::Plan { level: lv, cut: 1.2 },
            scale: 100.0,
            center: (200.0, 150.0),
            crop: Some([0.0, 0.0, 8.0, 6.0]),
            title: String::new(),
        })
        .unwrap();
        let file = Arc::new(b"file".to_vec());
        let (none, text) = (|_: &str| None, |k: &str| k.to_string());
        for (paper, f) in [(None, 1.0), (Some(("A4", true)), 210.0 / 297.0)] {
            let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper, text: &text, refs: None };
            let c = print_composed(&m, s, &ctx).unwrap();
            let w = windows(&m, s, &c);
            assert_eq!((w.len(), w[0].level), (1, lv));
            let pic = |dx: f64| SheetPicture {
                corners: [(4.0, 1.0), (4.0, 3.0), (2.0, 3.0), (2.0, 1.0)].map(|q| w[0].to_sheet(q.0 + dx, q.1)),
                clip: w[0].clip,
                uv: [(0.0, 0.0), (0.5, 0.5)],
                data: file.clone(),
                layer: 0,
            };
            assert!(pic(0.0).seen() && !pic(9.0).seen() && !pic(f64::NAN).seen());
            let list = [pic(0.0)];
            let size = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot_p(a[1] - b[1]);
            let q = list[0].corners;
            assert!((size(q[0], q[1]) - 20.0 * f).abs() < 1e-3, "{q:?}");
            assert!((list[0].clip[2] - 80.0 * f).abs() < 1e-3, "{:?}", list[0].clip);
            // 4 m right and 3 m up is the middle of the view
            let mid = [list[0].clip[0] + 40.0 * f, list[0].clip[1] + 30.0 * f];
            assert!((q[1][0] - mid[0]).abs() < 1e-3 && (q[1][1] - mid[1]).abs() < 1e-3, "{q:?}");
            assert_eq!(list[0].side(), (40.0 * f / 25.4 * DPI) as usize);
            let red_blue = |_: &[u8], _: usize| {
                let px = |i: usize| if i % 4 < 2 && i < 8 { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
                Some(PdfImage { width: 4, height: 4, rgba: (0..16).flat_map(px).collect() })
            };
            let items = items(&list, &red_blue);
            let Item::Picture { m: mx, image, .. } = &items[0] else { panic!() };
            assert_eq!((image.width, image.height), (2, 2));
            assert!(image.rgba.chunks(4).all(|p| p == [255, 0, 0, 255]), "the shown quarter");
            assert!(mx[0].abs() < 1e-6 && (mx[1] - 20.0 * f).abs() < 1e-3 && (mx[2] + 20.0 * f).abs() < 1e-3);
            let page = Sheet {
                width_mm: 297.0,
                height_mm: 210.0,
                layers: vec![SheetLayer { name: "a".into(), visible: true }],
                items,
            };
            let pdf = crate::pdf::export_pdf(std::slice::from_ref(&page)).unwrap();
            let has = |s: &str| pdf.windows(s.len()).any(|w| w == s.as_bytes());
            assert!(has("/Subtype /Image"));
            let svg = crate::svg::write(&page, &Default::default()).unwrap();
            assert!(svg.contains("clip-path=\"url(#") && svg.contains("transform=\"matrix(0 "), "{svg}");
        }
        assert!(items(&[], &|_, _| None).is_empty());
    }
}
