// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Vector export of sheets to PDF: line weights in mm, RGB, layers (OCG), searchable text.
//! Our own PDF writer; font — ttf-parser/subsetter, compression — miniz_oxide.

mod bitmap;
mod book;
mod embedded;
mod font;
mod ink;
pub mod import;
mod rtl;
mod shape;
mod tile;
mod writer;

pub use bitmap::picture;
pub use ink::Ink;
pub use tile::{tile_origins, tiles, TILE_OVERLAP_MM};
pub use book::{PdfBook, Place, PRODUCER};
pub(crate) use embedded::SCRIPTS;
pub(crate) use rtl::{first_strong_is_rtl, in_rtl};
#[cfg(test)]
pub(crate) use shape::shaped_em;
pub(crate) use shape::{measured_em, needs_shaping};
pub(crate) use font::glyph_or_alike;
pub use writer::{
    cjk_fallback_fonts, export_pdf, export_pdf_with_font, export_pdf_with_fonts, EMBEDDED_FONT,
};

/// Export error (e.g. non-finite coordinates).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfError(pub String);

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PDF: {}", self.0)
    }
}
impl std::error::Error for PdfError {}

/// A sheet layer; becomes an optional content group (OCG).
#[derive(Clone, Debug)]
pub struct SheetLayer {
    pub name: String,
    /// Default state when opened in a viewer.
    pub visible: bool,
}

/// A sheet item. Coordinates in mm, origin bottom-left, Y up. `layer` — index into `Sheet::layers`.
#[derive(Clone, Debug)]
pub enum Item {
    Polyline {
        pts: Vec<[f64; 2]>,
        closed: bool,
        weight_mm: f64,
        rgb: [u8; 3],
        layer: usize,
    },
    Text {
        pos: [f64; 2],
        height_mm: f64,
        /// Degrees counter-clockwise.
        rotation: f64,
        string: String,
        rgb: [u8; 3],
        layer: usize,
    },
    /// Region fill by the even-odd rule: the first ring is the outline, the rest are holes.
    Fill {
        rings: Vec<Vec<[f64; 2]>>,
        rgb: [u8; 3],
        layer: usize,
    },
    /// A circular arc: centre, radius, counter-clockwise from `a0` to `a1` (degrees, `a1 > a0`).
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        a1: f64,
        weight_mm: f64,
        rgb: [u8; 3],
        layer: usize,
    },
    /// A raster image (logo) in rectangle [x, y, w, h], mm; transparency is preserved.
    Image {
        rect: [f64; 4],
        image: std::sync::Arc<PdfImage>,
        layer: usize,
    },
    /// A raster image placed by the matrix `m` (unit square to mm, the image upright in it),
    /// seen only within the rectangle `clip`.
    Picture {
        m: [f64; 6],
        clip: [f64; 4],
        image: std::sync::Arc<PdfImage>,
        layer: usize,
    },
}

impl Item {
    pub fn layer_mut(&mut self) -> &mut usize {
        match self {
            Item::Polyline { layer, .. }
            | Item::Arc { layer, .. }
            | Item::Text { layer, .. }
            | Item::Fill { layer, .. }
            | Item::Image { layer, .. }
            | Item::Picture { layer, .. } => layer,
        }
    }
}

/// Points of a circular arc counter-clockwise from `a0` to `a1` degrees, no chord farther than
/// `chord` from the arc; both ends included.
pub fn arc_points(c: [f64; 2], r: f64, a0: f64, a1: f64, chord: f64) -> Vec<[f64; 2]> {
    let t = (a1 - a0).to_radians();
    let step = 2.0 * (1.0 - (chord / r.max(1e-12)).min(1.0)).acos();
    let n = ((t.abs() / step.max(1e-9)).ceil() as usize).clamp(1, 4096);
    (0..=n)
        .map(|k| {
            let a = a0.to_radians() + t * k as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

impl Item {
    /// The item with an arc replaced by its polyline (0.01 mm chord), for consumers that draw
    /// straight strokes only.
    pub fn flattened(&self) -> std::borrow::Cow<'_, Item> {
        match self {
            Item::Arc { c, r, a0, a1, weight_mm, rgb, layer } => std::borrow::Cow::Owned(Item::Polyline {
                pts: arc_points(*c, *r, *a0, *a1, 0.01),
                closed: false,
                weight_mm: *weight_mm,
                rgb: *rgb,
                layer: *layer,
            }),
            _ => std::borrow::Cow::Borrowed(self),
        }
    }
}

/// An 8-bit RGBA image, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Sheet {
    pub width_mm: f64,
    pub height_mm: f64,
    pub layers: Vec<SheetLayer>,
    pub items: Vec<Item>,
}

#[cfg(test)]
mod tests;
