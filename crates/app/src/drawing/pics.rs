// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of a drawing, painted under its lines. Each file becomes one texture, kept as long
//! as a drawing uses it.

use std::sync::Arc;

use ddc_geom::{v2, V2};
use egui::{Color32, Painter, Pos2, Rect, TextureHandle};

use super::Drawing;

#[derive(Default)]
pub(super) struct Cache {
    /// File and its texture; none when it cannot be shown.
    files: Vec<(Arc<Vec<u8>>, Option<TextureHandle>)>,
}

/// RGBA made smaller by averaging so that no side is longer than `max`.
fn shrink(w: usize, h: usize, px: Vec<u8>, max: usize) -> (usize, usize, Vec<u8>) {
    let k = w.max(h).div_ceil(max.max(1));
    if k <= 1 {
        return (w, h, px);
    }
    let (nw, nh) = (w.div_ceil(k), h.div_ceil(k));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for yy in y * k..((y + 1) * k).min(h) {
                for xx in x * k..((x + 1) * k).min(w) {
                    let at = (yy * w + xx) * 4;
                    (0..4).for_each(|c| sum[c] += u32::from(px[at + c]));
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    (nw, nh, out)
}

impl Cache {
    /// Forgets textures no drawing uses any more.
    pub(super) fn keep(&mut self, list: &[Drawing]) {
        let used = |f: &Arc<Vec<u8>>| list.iter().any(|d| d.u.images.iter().any(|i| Arc::ptr_eq(&i.data, f)));
        self.files.retain(|(f, _)| used(f));
    }

    fn texture(&mut self, ctx: &egui::Context, file: &Arc<Vec<u8>>) -> Option<TextureHandle> {
        if let Some((_, t)) = self.files.iter().find(|(f, _)| Arc::ptr_eq(f, file)) {
            return t.clone();
        }
        let max = ctx.input(|i| i.max_texture_side);
        let t = crate::mat_tex::decode_image(file).map(|(w, h, px)| {
            let (w, h, px) = shrink(w as usize, h as usize, px, max);
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
            ctx.load_texture(format!("drawing.pic.{}", self.files.len()), img, egui::TextureOptions::LINEAR)
        });
        self.files.push((file.clone(), t.clone()));
        t
    }

    pub(super) fn paint(&mut self, d: &Drawing, p: &Painter, to_s: &dyn Fn(V2) -> Pos2, clip: Rect) {
        for i in d.u.images.iter().filter(|i| !i.data.is_empty() && d.shown(&i.layer)) {
            let at = i.corners.map(|c| to_s(v2(c.0, c.1)));
            if at.iter().any(|q| !q.is_finite()) || !Rect::from_points(&at).intersects(clip) {
                continue;
            }
            let Some(t) = self.texture(p.ctx(), &i.data) else { continue };
            let [lo, hi] = i.uv.map(|q| (q.0 as f32, q.1 as f32));
            let uv = [(lo.0, hi.1), (hi.0, hi.1), (hi.0, lo.1), (lo.0, lo.1)];
            let mut m = egui::Mesh::with_texture(t.id());
            for (pos, uv) in at.into_iter().zip(uv) {
                m.vertices.push(egui::epaint::Vertex { pos, uv: uv.into(), color: Color32::WHITE }); // design-lint: data
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            p.add(egui::Shape::mesh(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_averaged_down() {
        // 4 x 2: left half black, right half white
        let px: Vec<u8> = (0..8).flat_map(|i| [if i % 4 < 2 { 0 } else { 255 }; 4]).collect();
        let (w, h, out) = shrink(4, 2, px.clone(), 2);
        assert_eq!((w, h, out), (2, 1, vec![0, 0, 0, 0, 255, 255, 255, 255]));
        assert_eq!(shrink(4, 2, px.clone(), 4), (4, 2, px));
    }
}
