// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A sheet as a picture, for files that take no vector page: lines at their weight, even-odd
//! fills and the letters of the PDF fonts in the order and shape the PDF writes them.

use super::{embedded, shape, Item, PdfImage, Sheet, EMBEDDED_FONT};

/// Scan lines per pixel row; across, the coverage is exact.
const SUB: usize = 4;
/// Pieces a curve of a letter is cut into.
const CURVE: usize = 6;

struct Canvas {
    w: usize,
    h: usize,
    /// Pixels per mm.
    k: f64,
    rgba: Vec<u8>,
    cover: Vec<f64>,
}

impl Canvas {
    fn fill(&mut self, rings: &[Vec<[f64; 2]>], rgb: [u8; 3], even_odd: bool) {
        let mut edges: Vec<([f64; 2], [f64; 2], i32)> = vec![];
        let px = |p: [f64; 2]| [p[0] * self.k, self.h as f64 - p[1] * self.k];
        for r in rings {
            for (a, b) in r.iter().zip(r.iter().cycle().skip(1)) {
                let (a, b) = (px(*a), px(*b));
                if a[1] < b[1] {
                    edges.push((a, b, 1));
                } else if a[1] > b[1] {
                    edges.push((b, a, -1));
                }
            }
        }
        edges.sort_by(|x, y| x.0[1].total_cmp(&y.0[1]));
        let Some(top) = edges.first().map(|e| e.0[1]) else { return };
        let bottom = edges.iter().map(|e| e.1[1]).fold(top, f64::max);
        let rows = top.clamp(0.0, self.h as f64) as usize..bottom.clamp(0.0, self.h as f64).ceil() as usize;
        for y in rows {
            let mut touched = (self.w, 0);
            for s in 0..SUB {
                let at = y as f64 + (s as f64 + 0.5) / SUB as f64;
                let mut cross: Vec<(f64, i32)> = edges
                    .iter()
                    .take_while(|e| e.0[1] <= at)
                    .filter(|e| at < e.1[1])
                    .map(|(a, b, d)| (a[0] + (at - a[1]) * (b[0] - a[0]) / (b[1] - a[1]), *d))
                    .collect();
                cross.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut wind = 0;
                for pair in cross.windows(2) {
                    wind += if even_odd { 1 } else { pair[0].1 };
                    let inside = if even_odd { wind % 2 != 0 } else { wind != 0 };
                    if inside {
                        self.span(pair[0].0, pair[1].0, &mut touched);
                    }
                }
            }
            self.blend(y, touched, rgb);
        }
    }

    fn span(&mut self, x0: f64, x1: f64, touched: &mut (usize, usize)) {
        let (x0, x1) = (x0.max(0.0), x1.min(self.w as f64));
        if x1 <= x0 {
            return;
        }
        let (from, to) = (x0 as usize, (x1.ceil() as usize).min(self.w));
        for x in from..to {
            self.cover[x] += (x1.min(x as f64 + 1.0) - x0.max(x as f64)) / SUB as f64;
        }
        *touched = (touched.0.min(from), touched.1.max(to));
    }

    fn blend(&mut self, y: usize, (from, to): (usize, usize), rgb: [u8; 3]) {
        for x in from..to {
            let c = std::mem::take(&mut self.cover[x]).min(1.0);
            let at = (y * self.w + x) * 4;
            for (d, s) in self.rgba[at..at + 3].iter_mut().zip(rgb) {
                *d = (f64::from(*d) * (1.0 - c) + f64::from(s) * c).round() as u8;
            }
        }
    }

    /// A stroke as a thin box; none is thinner than a pixel.
    fn line(&mut self, a: [f64; 2], b: [f64; 2], weight: f64, rgb: [u8; 3]) {
        let half = weight.max(1.0 / self.k) / 2.0;
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = d[0].hypot(d[1]);
        if len <= 0.0 {
            return;
        }
        let u = [d[0] / len * half, d[1] / len * half];
        // half a weight past the ends closes the corners of a polyline
        let (a, b) = ([a[0] - u[0], a[1] - u[1]], [b[0] + u[0], b[1] + u[1]]);
        let ring = vec![
            [a[0] - u[1], a[1] + u[0]],
            [b[0] - u[1], b[1] + u[0]],
            [b[0] + u[1], b[1] - u[0]],
            [a[0] + u[1], a[1] - u[0]],
        ];
        self.fill(&[ring], rgb, false);
    }
}

/// Outline of a letter, its curves flattened, in font units.
#[derive(Default)]
struct Outline {
    rings: Vec<Vec<[f64; 2]>>,
}

impl Outline {
    fn last(&self) -> [f64; 2] {
        self.rings.last().and_then(|r| r.last()).copied().unwrap_or_default()
    }

    fn put(&mut self, p: [f64; 2]) {
        if let Some(r) = self.rings.last_mut() {
            r.push(p);
        }
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.rings.push(vec![[x.into(), y.into()]]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.put([x.into(), y.into()]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.last(), [f64::from(x1), f64::from(y1)], [f64::from(x), f64::from(y)]);
        for i in 1..=CURVE {
            let t = i as f64 / CURVE as f64;
            let at = |k: usize| (1.0 - t) * (1.0 - t) * a[k] + 2.0 * t * (1.0 - t) * b[k] + t * t * c[k];
            self.put([at(0), at(1)]);
        }
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let a = self.last();
        let [b, c, d] = [(x1, y1), (x2, y2), (x, y)].map(|(x, y)| [f64::from(x), f64::from(y)]);
        for i in 1..=CURVE {
            let t = i as f64 / CURVE as f64;
            let s = 1.0 - t;
            let at = |k: usize| s * s * s * a[k] + 3.0 * s * s * t * b[k] + 3.0 * s * t * t * c[k] + t * t * t * d[k];
            self.put([at(0), at(1)]);
        }
    }

    fn close(&mut self) {}
}

/// The sheet on white at `px_per_mm`. Images on it are left out.
pub(crate) fn picture(sheet: &Sheet, px_per_mm: f64) -> PdfImage {
    let side = |mm: f64| (mm * px_per_mm).ceil().clamp(1.0, 8000.0) as usize;
    let (w, h) = (side(sheet.width_mm), side(sheet.height_mm));
    let mut c = Canvas { w, h, k: px_per_mm, rgba: vec![255; w * h * 4], cover: vec![0.0; w] };
    let more = embedded::candidates();
    let (mut faces, mut datas): (Vec<ttf_parser::Face>, Vec<&[u8]>) = (vec![], vec![]);
    let kana = |i: &Item| matches!(i, Item::Text { string, .. } if string.chars().any(embedded::is_kana));
    let order = embedded::visit_order(more.len(), sheet.items.iter().any(kana));
    for data in std::iter::once(EMBEDDED_FONT).chain(order.iter().map(|k| more[*k].as_ref())) {
        if let Ok(f) = ttf_parser::Face::parse(data, 0) {
            faces.push(f);
            datas.push(data);
        }
    }
    for it in &sheet.items {
        let it = it.flattened();
        match it.as_ref() {
            Item::Arc { .. } => {}
            Item::Polyline { pts, closed, weight_mm, rgb, .. } => {
                pts.windows(2).for_each(|p| c.line(p[0], p[1], *weight_mm, *rgb));
                if let (true, Some(a), Some(b)) = (*closed, pts.last(), pts.first()) {
                    c.line(*a, *b, *weight_mm, *rgb);
                }
            }
            Item::Fill { rings, rgb, .. } => c.fill(rings, *rgb, true),
            Item::Text { pos, height_mm, rotation, string, rgb, .. } => {
                let (sin, cos) = rotation.to_radians().sin_cos();
                let mut along = 0.0;
                // shaped and in drawing order, as the PDF writer lays the same text out
                for g in shape::layout(string, &datas) {
                    let Some(face) = faces.get(g.font).filter(|_| g.gid != 0) else {
                        along += height_mm * 0.55;
                        continue;
                    };
                    let id = ttf_parser::GlyphId(g.gid);
                    let k = height_mm / f64::from(face.units_per_em());
                    let mut o = Outline::default();
                    face.outline_glyph(id, &mut o);
                    let place = |p: &[f64; 2]| {
                        let (x, y) = (along + g.dx * height_mm + p[0] * k, g.dy * height_mm + p[1] * k);
                        [pos[0] + x * cos - y * sin, pos[1] + x * sin + y * cos]
                    };
                    let rings: Vec<Vec<[f64; 2]>> = o.rings.iter().map(|r| r.iter().map(place).collect()).collect();
                    c.fill(&rings, *rgb, false);
                    along += g.adv * height_mm;
                }
            }
            Item::Image { .. } | Item::Picture { .. } => {}
        }
    }
    PdfImage { width: w as u32, height: h as u32, rgba: c.rgba }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(items: Vec<Item>) -> Sheet {
        Sheet { width_mm: 20.0, height_mm: 10.0, layers: vec![], items }
    }

    fn at(p: &PdfImage, x: usize, y: usize) -> [u8; 3] {
        let i = (y * p.width as usize + x) * 4;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
    }

    #[test]
    fn lines_and_fills_stand_where_the_sheet_has_them() {
        let ring = |a: f64, b: f64| vec![[a, a], [b, a], [b, b], [a, b]];
        let items = vec![
            Item::Fill { rings: vec![ring(1.0, 9.0), ring(3.0, 7.0)], rgb: [200, 0, 0], layer: 0 },
            Item::Polyline { pts: vec![[12.0, 2.0], [18.0, 2.0]], closed: false, weight_mm: 0.5, rgb: [0, 0, 0], layer: 0 },
        ];
        let p = picture(&sheet(items), 10.0);
        assert_eq!((p.width, p.height), (200, 100));
        assert_eq!(at(&p, 20, 50), [200, 0, 0]);
        assert_eq!(at(&p, 50, 50), [255, 255, 255], "the hole stays white");
        assert_eq!(at(&p, 150, 80), [0, 0, 0], "y counts from the lower edge");
        assert_eq!(at(&p, 150, 70), [255, 255, 255]);
    }

    #[test]
    fn letters_of_every_script_leave_ink() {
        for s in ["A", "\u{0636}", "\u{05D0}", "\u{0E01}", "\u{0905}"] {
            let t = Item::Text { pos: [5.0, 3.0], height_mm: 6.0, rotation: 0.0, string: s.into(), rgb: [0, 0, 0], layer: 0 };
            let p = picture(&sheet(vec![t]), 10.0);
            let dark = p.rgba.chunks_exact(4).filter(|c| c[0] < 128).count();
            assert!((50..4000).contains(&dark), "{s}: {dark} dark pixels");
        }
    }
}
