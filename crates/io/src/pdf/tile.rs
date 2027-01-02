// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A page larger than the paper, printed at its own size over several pages.

use super::{Item, Sheet};

/// Neighbouring pages repeat this much, mm: a printer leaves a margin unprinted on each side.
pub const TILE_OVERLAP_MM: f64 = 10.0;

/// Lower left corners, on a `width`×`height` page, of the `w`×`h` pages that cover it: rows from
/// the top, left to right. A side shorter than the paper is centred.
pub fn tile_origins(width: f64, height: f64, w: f64, h: f64) -> Vec<[f64; 2]> {
    let count = |len: f64, page: f64| {
        if len <= page + 0.5 {
            1
        } else {
            ((len - TILE_OVERLAP_MM) / (page - TILE_OVERLAP_MM).max(1.0) - 1e-6).ceil() as usize
        }
    };
    let (nx, ny) = (count(width, w), count(height, h));
    let x = |k: usize| if nx == 1 { (width - w) / 2.0 } else { k as f64 * (w - TILE_OVERLAP_MM) };
    let y = |k: usize| {
        if ny == 1 {
            (height - h) / 2.0
        } else {
            height - h - k as f64 * (h - TILE_OVERLAP_MM)
        }
    };
    (0..ny).flat_map(|j| (0..nx).map(move |i| [x(i), y(j)])).collect()
}

/// `page` cut into `w`×`h` mm pages at 100 %; what lies outside a page is not seen on it.
pub fn tiles(page: &Sheet, w: f64, h: f64) -> Vec<Sheet> {
    tile_origins(page.width_mm, page.height_mm, w, h)
        .into_iter()
        .map(|o| Sheet {
            width_mm: w,
            height_mm: h,
            layers: page.layers.clone(),
            items: page.items.iter().filter(|it| on(it, o, w, h)).map(|it| moved(it, o)).collect(),
        })
        .collect()
}

/// Whether `item` shows on the `w`×`h` page at `o`. A text is kept: its width is not known here.
fn on(item: &Item, o: [f64; 2], w: f64, h: f64) -> bool {
    let boxed = |pts: &mut dyn Iterator<Item = [f64; 2]>, pad: f64| {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in pts {
            b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        }
        b[2] + pad >= o[0] && b[0] - pad <= o[0] + w && b[3] + pad >= o[1] && b[1] - pad <= o[1] + h
    };
    let rect = |r: &[f64; 4]| boxed(&mut [[r[0], r[1]], [r[0] + r[2], r[1] + r[3]]].into_iter(), 0.0);
    match item {
        Item::Polyline { pts, weight_mm, .. } => boxed(&mut pts.iter().copied(), *weight_mm),
        Item::Arc { c, r, weight_mm, .. } => boxed(&mut [*c].into_iter(), r + weight_mm),
        Item::Fill { rings, .. } => boxed(&mut rings.iter().flatten().copied(), 0.0),
        Item::Text { .. } => true,
        Item::Image { rect: r, .. } => rect(r),
        Item::Picture { clip, .. } => rect(clip),
    }
}

fn moved(item: &Item, o: [f64; 2]) -> Item {
    let mut item = item.clone();
    let shift = |p: &mut [f64; 2]| *p = [p[0] - o[0], p[1] - o[1]];
    match &mut item {
        Item::Polyline { pts, .. } => pts.iter_mut().for_each(shift),
        Item::Text { pos, .. } => shift(pos),
        Item::Fill { rings, .. } => rings.iter_mut().flatten().for_each(shift),
        Item::Arc { c, .. } => shift(c),
        Item::Image { rect, .. } => (rect[0], rect[1]) = (rect[0] - o[0], rect[1] - o[1]),
        Item::Picture { m, clip, .. } => {
            (m[4], m[5]) = (m[4] - o[0], m[5] - o[1]);
            (clip[0], clip[1]) = (clip[0] - o[0], clip[1] - o[1]);
        }
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_larger_than_the_paper_is_tiled_at_full_size_without_gaps() {
        let line = Item::Polyline {
            pts: vec![[100.0, 500.0], [200.0, 500.0]],
            closed: false,
            weight_mm: 0.5,
            rgb: [0; 3],
            layer: 0,
        };
        let page = Sheet { width_mm: 841.0, height_mm: 594.0, layers: vec![], items: vec![line] };
        let at = tile_origins(841.0, 594.0, 420.0, 297.0);
        assert_eq!(at.len(), 9);
        assert_eq!(at[0], [0.0, 297.0], "the top left page comes first");
        assert!(at[2][0] + 420.0 >= 841.0 && at[8][1] <= 0.0, "the pages reach every edge: {at:?}");
        assert!(at[0][0] + 420.0 - at[1][0] >= TILE_OVERLAP_MM);
        let pages = tiles(&page, 420.0, 297.0);
        assert_eq!((pages[0].width_mm, pages[0].height_mm), (420.0, 297.0));
        match &pages[0].items[0] {
            Item::Polyline { pts, weight_mm, .. } => {
                assert_eq!((pts[1][0] - pts[0][0], pts[0][1], *weight_mm), (100.0, 203.0, 0.5))
            }
            other => panic!("{other:?}"),
        }
        assert!(pages[8].items.is_empty(), "the line is not on the bottom right page");
        assert_eq!(tile_origins(297.0, 210.0, 420.0, 297.0), vec![[-61.5, -43.5]]);
    }
}
