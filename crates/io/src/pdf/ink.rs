// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A page printed in greys or in black and white.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Item, PdfImage, Sheet};

/// How the colours of a page come out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ink {
    #[default]
    Colour,
    /// Everything as its grey of equal lightness.
    Grey,
    /// Coloured lines and texts black; fills and pictures grey.
    Black,
}

fn grey(c: [u8; 3]) -> u8 {
    ((299 * u32::from(c[0]) + 587 * u32::from(c[1]) + 114 * u32::from(c[2]) + 500) / 1000) as u8
}

impl Ink {
    /// The colour of a line or a text. In black and white a grey or a tint (no channel below half)
    /// keeps its grey: hatching, halftones and white lettering are meant so.
    pub fn line(self, c: [u8; 3]) -> [u8; 3] {
        match self {
            Ink::Colour => c,
            Ink::Grey => [grey(c); 3],
            Ink::Black if (c[0] == c[1] && c[1] == c[2]) || c.iter().all(|v| *v >= 127) => [grey(c); 3],
            Ink::Black => [0; 3],
        }
    }

    /// The colour of a filled region.
    pub fn fill(self, c: [u8; 3]) -> [u8; 3] {
        match self {
            Ink::Colour => c,
            Ink::Grey | Ink::Black => [grey(c); 3],
        }
    }

    pub fn apply(self, page: &mut Sheet) {
        if self == Ink::Colour {
            return;
        }
        // one picture drawn several times is converted once
        let mut done: HashMap<*const PdfImage, Arc<PdfImage>> = HashMap::new();
        let mut pale = |image: &mut Arc<PdfImage>| {
            let new = done.entry(Arc::as_ptr(image)).or_insert_with(|| {
                let mut i = (**image).clone();
                for px in i.rgba.chunks_exact_mut(4) {
                    let g = grey([px[0], px[1], px[2]]);
                    px[..3].fill(g);
                }
                Arc::new(i)
            });
            *image = new.clone();
        };
        for item in &mut page.items {
            match item {
                Item::Polyline { rgb, .. } | Item::Arc { rgb, .. } | Item::Text { rgb, .. } => *rgb = self.line(*rgb),
                Item::Fill { rgb, .. } => *rgb = self.fill(*rgb),
                Item::Image { image, .. } | Item::Picture { image, .. } => pale(image),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_and_white_keeps_lines_dark_and_turns_fills_and_pictures_grey() {
        let red = [220, 20, 20];
        let line = |rgb| Item::Polyline { pts: vec![[0.0; 2], [1.0, 0.0]], closed: false, weight_mm: 0.25, rgb, layer: 0 };
        let fill = Item::Fill { rings: vec![], rgb: red, layer: 0 };
        let image = Arc::new(PdfImage { width: 1, height: 1, rgba: vec![220, 20, 20, 128] });
        let picture = Item::Image { rect: [0.0; 4], image, layer: 0 };
        let mut page = Sheet { width_mm: 10.0, height_mm: 10.0, layers: vec![], items: vec![line(red), line([150; 3]), fill, picture] };
        Ink::Black.apply(&mut page);
        let g = grey(red);
        match &page.items[..] {
            [Item::Polyline { rgb: a, .. }, Item::Polyline { rgb: b, .. }, Item::Fill { rgb: f, .. }, Item::Image { image, .. }] => {
                assert_eq!((*a, *b, *f), ([0; 3], [150; 3], [g; 3]));
                assert_eq!(image.rgba, vec![g, g, g, 128]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(Ink::Grey.line(red), [g; 3]);
        assert_eq!(Ink::Colour.line(red), red);
        assert_eq!(Ink::Black.line([255, 137, 137]), [grey([255, 137, 137]); 3], "a halftone stays one");
        assert_eq!(Ink::Black.line([255, 255, 0]), [0; 3]);
    }
}
