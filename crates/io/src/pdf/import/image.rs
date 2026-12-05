// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Image XObjects of a page (a scanned plan): JPEG data as stored, every other image as 8-bit
//! grey pixels. Colour spaces: grey, RGB, CMYK, ICC-based with 1, 3 or 4 components, indexed
//! over those, and image masks; 1, 2, 4 or 8 bits per component.

use std::rc::Rc;

use super::lexer::{Dict, Obj};
use super::objects::Document;

/// Pictures above this many pixels are not read (the plan reader's own limit).
pub const MAX_PIXELS: usize = 40_000_000;

/// Pixels of a placed picture, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub enum ImagePixels {
    /// A baseline or progressive JPEG file, as stored in the PDF.
    Jpeg(Vec<u8>),
    /// 8-bit grey, `width * height` bytes, 0 black.
    Gray(Vec<u8>),
}

/// How one source pixel's components become grey.
enum Space {
    Gray,
    Rgb,
    Cmyk,
    /// Base space and the palette bytes of an indexed image.
    Indexed(Box<Space>, Vec<u8>),
}

impl Space {
    fn n(&self) -> usize {
        match self {
            Space::Gray | Space::Indexed(..) => 1,
            Space::Rgb => 3,
            Space::Cmyk => 4,
        }
    }
}

fn luma(r: f64, g: f64, b: f64) -> u8 {
    (0.299 * r + 0.587 * g + 0.114 * b).round().clamp(0.0, 255.0) as u8
}

/// Grey of one pixel from components scaled to 0..1 (an indexed image passes the raw index).
fn grey(s: &Space, c: &[f64]) -> u8 {
    match s {
        Space::Gray => (c[0] * 255.0).round().clamp(0.0, 255.0) as u8,
        Space::Rgb => luma(c[0] * 255.0, c[1] * 255.0, c[2] * 255.0),
        Space::Cmyk => {
            let k = 1.0 - c[3];
            luma(255.0 * (1.0 - c[0]) * k, 255.0 * (1.0 - c[1]) * k, 255.0 * (1.0 - c[2]) * k)
        }
        Space::Indexed(base, lut) => {
            let n = base.n();
            let i = c[0] as usize * n;
            let Some(e) = lut.get(i..i + n) else { return 255 };
            let v: Vec<f64> = e.iter().map(|&b| b as f64 / 255.0).collect();
            grey(base, &v)
        }
    }
}

fn space(doc: &Document, o: &Obj, depth: usize) -> Option<Space> {
    if depth > 4 {
        return None;
    }
    let o = doc.resolve(o);
    if let Some(n) = o.name() {
        return match n {
            b"DeviceGray" | b"G" | b"CalGray" => Some(Space::Gray),
            b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(Space::Rgb),
            b"DeviceCMYK" | b"CMYK" => Some(Space::Cmyk),
            _ => None,
        };
    }
    let a = o.array()?;
    match a.first()?.name()? {
        b"ICCBased" => {
            let s = doc.resolve(a.get(1)?);
            match doc.get_in(s.dict()?, b"N").int()? {
                1 => Some(Space::Gray),
                3 => Some(Space::Rgb),
                4 => Some(Space::Cmyk),
                _ => None,
            }
        }
        b"CalGray" => Some(Space::Gray),
        b"CalRGB" | b"Lab" => Some(Space::Rgb),
        b"Indexed" | b"I" => {
            let base = space(doc, a.get(1)?, depth + 1)?;
            let lut = match &*doc.resolve(a.get(3)?) {
                Obj::Str(s) => s.clone(),
                Obj::Stream(d, raw) => doc.decode_stream(d, raw).ok()?.to_vec(),
                _ => return None,
            };
            Some(Space::Indexed(Box::new(base), lut))
        }
        _ => None,
    }
}

/// The pixels of an image XObject, or `None` when it cannot be read.
pub fn read(doc: &Document, d: &Dict, raw: &Rc<[u8]>) -> Option<(usize, usize, ImagePixels)> {
    let w = usize::try_from(doc.get_in(d, b"Width").int()?).ok()?;
    let h = usize::try_from(doc.get_in(d, b"Height").int()?).ok()?;
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    let filters: Vec<Vec<u8>> = match &*doc.get_in(d, b"Filter") {
        Obj::Name(n) => vec![n.clone()],
        Obj::Array(a) => a.iter().filter_map(|x| doc.resolve(x).name().map(<[u8]>::to_vec)).collect(),
        _ => vec![],
    };
    if filters.last().is_some_and(|f| f == b"DCTDecode" || f == b"DCT") {
        // only a JPEG stored as is: a chain ending in DCT would need the other filters first
        return (filters.len() == 1 && raw.starts_with(&[0xFF, 0xD8])).then(|| (w, h, ImagePixels::Jpeg(raw.to_vec())));
    }
    let data = doc.decode_stream(d, raw).ok()?;
    let mask = matches!(*doc.get_in(d, b"ImageMask"), Obj::Bool(true));
    let (sp, bpc) = if mask {
        (Space::Gray, 1)
    } else {
        (space(doc, &doc.get_in(d, b"ColorSpace"), 0)?, doc.get_in(d, b"BitsPerComponent").int()?)
    };
    if ![1, 2, 4, 8].contains(&bpc) {
        return None;
    }
    let bpc = bpc as usize;
    let n = sp.n();
    let row = (w * n * bpc).div_ceil(8);
    if data.len() < row * h {
        return None;
    }
    let max = ((1usize << bpc) - 1) as f64;
    // Decode pairs; an image mask paints where its sample is 0 unless Decode is [1 0]
    let dec: Vec<f64> = doc.get_in(d, b"Decode").array().map_or(vec![], |a| a.iter().filter_map(Obj::num).collect());
    let indexed = matches!(sp, Space::Indexed(..));
    let mut out = vec![255u8; w * h];
    let mut c = vec![0.0; n];
    for y in 0..h {
        let r = &data[y * row..(y + 1) * row];
        for x in 0..w {
            for (k, ck) in c.iter_mut().enumerate() {
                let bit = (x * n + k) * bpc;
                let v = if bpc == 8 { r[bit / 8] as usize } else { ((r[bit / 8] as usize) >> (8 - bpc - bit % 8)) & ((1 << bpc) - 1) };
                let (d0, d1) = match dec.get(2 * k..2 * k + 2) {
                    Some(p) => (p[0], p[1]),
                    None if indexed => (0.0, max),
                    None => (0.0, 1.0),
                };
                *ck = d0 + v as f64 * (d1 - d0) / max;
            }
            out[y * w + x] = if mask {
                if c[0] < 0.5 { 0 } else { 255 }
            } else {
                grey(&sp, &c)
            };
        }
    }
    Some((w, h, ImagePixels::Gray(out)))
}
