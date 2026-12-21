// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GeoTIFF terrain: grids written by the test itself (no binary sample files), read back.

use super::geotiff::{from_geotiff, geotiff_info, lzw_for_test, MAX_POINTS};

struct Spec {
    w: u32,
    h: u32,
    bits: u16,
    fmt: u16,
    comp: u16,
    predictor: u16,
    /// Data of each strip (or tile), already encoded.
    chunks: Vec<Vec<u8>>,
    rows_per_strip: u32,
    tile: Option<(u32, u32)>,
    /// x0, y0 (corner), cell size.
    origin: (f64, f64, f64),
    epsg: u16,
    geographic: bool,
    nodata: Option<&'static str>,
    georef: bool,
    big: bool,
}

impl Spec {
    fn new(w: u32, h: u32, bits: u16, fmt: u16, chunks: Vec<Vec<u8>>) -> Spec {
        Spec {
            w,
            h,
            bits,
            fmt,
            comp: 1,
            predictor: 1,
            chunks,
            rows_per_strip: h,
            tile: None,
            origin: (500_000.0, 5_000_000.0, 10.0),
            epsg: 25832,
            geographic: false,
            nodata: None,
            georef: true,
            big: false,
        }
    }
}

fn shorts(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn longs(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn doubles(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A little-endian classic TIFF.
fn tiff(s: &Spec) -> Vec<u8> {
    // (tag, type, count, bytes)
    let mut tags: Vec<(u16, u16, u32, Vec<u8>)> = vec![];
    let mut blob: Vec<u8> = vec![];
    let n_tags = 7 + if s.tile.is_some() { 4 } else { 3 } + if s.georef { 3 } else { 0 } + usize::from(s.nodata.is_some()) + usize::from(s.predictor != 1);
    let blob_start = 8 + 2 + n_tags * 12 + 4;
    let mut offsets = vec![];
    let mut counts = vec![];
    for c in &s.chunks {
        offsets.push((blob_start + blob.len()) as u32);
        counts.push(c.len() as u32);
        blob.extend(c);
        if blob.len() % 2 == 1 {
            blob.push(0);
        }
    }
    tags.push((256, 4, 1, longs(&[s.w])));
    tags.push((257, 4, 1, longs(&[s.h])));
    tags.push((258, 3, 1, shorts(&[s.bits])));
    tags.push((259, 3, 1, shorts(&[s.comp])));
    tags.push((262, 3, 1, shorts(&[1])));
    tags.push((277, 3, 1, shorts(&[1])));
    tags.push((339, 3, 1, shorts(&[s.fmt])));
    if let Some((tw, th)) = s.tile {
        tags.push((322, 4, 1, longs(&[tw])));
        tags.push((323, 4, 1, longs(&[th])));
        tags.push((324, 4, offsets.len() as u32, longs(&offsets)));
        tags.push((325, 4, counts.len() as u32, longs(&counts)));
    } else {
        tags.push((273, 4, offsets.len() as u32, longs(&offsets)));
        tags.push((278, 4, 1, longs(&[s.rows_per_strip])));
        tags.push((279, 4, counts.len() as u32, longs(&counts)));
    }
    if s.predictor != 1 {
        tags.push((317, 3, 1, shorts(&[s.predictor])));
    }
    if s.georef {
        let (x0, y0, d) = s.origin;
        tags.push((33550, 12, 3, doubles(&[d, d, 0.0])));
        tags.push((33922, 12, 6, doubles(&[0.0, 0.0, 0.0, x0, y0, 0.0])));
        let (model, key) = if s.geographic { (2u16, 2048u16) } else { (1, 3072) };
        // two keys: model type and the coordinate system
        let keys = shorts(&[1, 1, 0, 2, 1024, 0, 1, model, key, 0, 1, s.epsg]);
        tags.push((34735, 3, 12, keys));
    }
    if let Some(nd) = s.nodata {
        let mut b = nd.as_bytes().to_vec();
        b.push(0);
        tags.push((42113, 2, b.len() as u32, b));
    }
    assert_eq!(tags.len(), n_tags, "tag count of the builder");
    tags.sort_by_key(|t| t.0);
    let mut ent = vec![];
    for (tag, ty, count, bytes) in &tags {
        ent.extend(tag.to_le_bytes());
        ent.extend(ty.to_le_bytes());
        ent.extend(count.to_le_bytes());
        if bytes.len() <= 4 {
            let mut v = bytes.clone();
            v.resize(4, 0);
            ent.extend(v);
        } else {
            ent.extend(((blob_start + blob.len()) as u32).to_le_bytes());
            blob.extend(bytes);
            if blob.len() % 2 == 1 {
                blob.push(0);
            }
        }
    }
    let mut out = vec![];
    out.extend(b"II");
    out.extend((if s.big { 43u16 } else { 42 }).to_le_bytes());
    out.extend(8u32.to_le_bytes());
    out.extend((tags.len() as u16).to_le_bytes());
    out.extend(ent);
    out.extend(0u32.to_le_bytes());
    out.extend(blob);
    out
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn a_float_grid_becomes_points_at_cell_centres() {
    let z: Vec<f32> = (0..9).map(|i| 100.0 + i as f32).collect();
    let s = Spec::new(3, 3, 32, 3, vec![f32s(&z)]);
    let f = tiff(&s);
    let src = from_geotiff(&f).unwrap();
    assert_eq!(src.points.len(), 9);
    // first row, first column: the corner plus half a cell, north is row 0
    assert_eq!(src.points[0], (500_005.0, 4_999_995.0, 100.0));
    assert_eq!(src.points[4], (500_015.0, 4_999_985.0, 104.0));
    assert_eq!(src.points[8], (500_025.0, 4_999_975.0, 108.0));
    let info = geotiff_info(&f).unwrap();
    assert_eq!((info.width, info.height, info.epsg, info.geographic), (3, 3, Some(25832), false));
}

#[test]
fn deflate_with_the_horizontal_predictor_reads_signed_16_bit() {
    let vals: [i16; 8] = [-5, 0, 5, 10, 100, 101, 99, 98];
    // two rows of four; each row stores the differences to the cell before
    let mut raw = vec![];
    for row in vals.chunks(4) {
        let mut prev = 0i16;
        for &v in row {
            raw.extend(v.wrapping_sub(prev).to_le_bytes());
            prev = v;
        }
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut s = Spec::new(4, 2, 16, 2, vec![z]);
    s.comp = 8;
    s.predictor = 2;
    let src = from_geotiff(&tiff(&s)).unwrap();
    let got: Vec<f64> = src.points.iter().map(|p| p.2).collect();
    assert_eq!(got, vals.iter().map(|&v| v as f64).collect::<Vec<_>>());
}

#[test]
fn empty_cells_are_left_out_and_counted() {
    let z = [1.0f32, 2.0, -9999.0, 4.0];
    let mut s = Spec::new(2, 2, 32, 3, vec![f32s(&z)]);
    s.nodata = Some("-9999");
    let src = from_geotiff(&tiff(&s)).unwrap();
    assert_eq!((src.points.len(), src.skipped), (3, 1));
}

#[test]
fn tiles_are_laid_in_row_order_and_the_padding_is_dropped() {
    // 3x3 grid in 2x2 tiles: four tiles, the right and bottom ones padded
    let g = |r: usize, c: usize| (r * 10 + c) as f32;
    let tile = |tr: usize, tc: usize| {
        let mut v = vec![];
        for r in 0..2 {
            for c in 0..2 {
                let (row, col) = (tr * 2 + r, tc * 2 + c);
                v.push(if row < 3 && col < 3 { g(row, col) } else { -1.0 });
            }
        }
        f32s(&v)
    };
    let mut s = Spec::new(3, 3, 32, 3, vec![tile(0, 0), tile(0, 1), tile(1, 0), tile(1, 1)]);
    s.tile = Some((2, 2));
    let src = from_geotiff(&tiff(&s)).unwrap();
    assert_eq!(src.points.len(), 9);
    let at = |col: usize, row: usize| {
        let (x, y) = (500_000.0 + (col as f64 + 0.5) * 10.0, 5_000_000.0 - (row as f64 + 0.5) * 10.0);
        src.points.iter().find(|p| p.0 == x && p.1 == y).map(|p| p.2)
    };
    assert_eq!(at(2, 0), Some(2.0));
    assert_eq!(at(0, 2), Some(20.0));
    assert_eq!(at(2, 2), Some(22.0));
}

#[test]
fn a_grid_in_degrees_is_moved_to_the_utm_zone_of_its_centre() {
    let z: Vec<f32> = vec![500.0; 9];
    let mut s = Spec::new(3, 3, 32, 3, vec![f32s(&z)]);
    s.geographic = true;
    s.epsg = 4326;
    s.origin = (11.5, 48.2, 0.001);
    let src = from_geotiff(&tiff(&s)).unwrap();
    let (e, n) = (src.points[4].0, src.points[4].1);
    assert!((6.8e5..7.0e5).contains(&e) && (5.3e6..5.4e6).contains(&n), "{e} {n}");
    // 0.001 degree of latitude is 111 m
    let d = (src.points[1].1 - src.points[7].1).abs();
    assert!((d - 2.0 * 111.2).abs() < 1.0, "{d}");
}

#[test]
fn a_big_grid_is_thinned_to_the_point_limit() {
    let (w, h) = (700usize, 700usize);
    let z: Vec<f32> = (0..w * h).map(|i| (i % 97) as f32).collect();
    let s = Spec::new(w as u32, h as u32, 32, 3, vec![f32s(&z)]);
    let src = from_geotiff(&tiff(&s)).unwrap();
    assert!(src.points.len() <= MAX_POINTS && src.points.len() > MAX_POINTS / 4, "{}", src.points.len());
    assert_eq!(src.points.len() + src.filtered + src.skipped, w * h);
}

#[test]
fn a_tiff_that_cannot_be_read_says_why() {
    let z = f32s(&[1.0; 4]);
    let mut big = Spec::new(2, 2, 32, 3, vec![z.clone()]);
    big.big = true;
    assert!(from_geotiff(&tiff(&big)).unwrap_err().contains("BigTIFF"));
    let mut plain = Spec::new(2, 2, 32, 3, vec![z.clone()]);
    plain.georef = false;
    assert!(from_geotiff(&tiff(&plain)).unwrap_err().contains("georeference"));
    let mut jpeg = Spec::new(2, 2, 32, 3, vec![z]);
    jpeg.comp = 7;
    assert!(from_geotiff(&tiff(&jpeg)).unwrap_err().contains("compression"));
    assert!(from_geotiff(b"not a tiff").is_err());
    assert!(from_geotiff(&[]).is_err());
}

#[test]
fn lzw_decodes_the_codes_of_the_specification_example() {
    // clear, 7, 258, 8, 8, 258, 6, 6, end: nine bits each, most significant bit first
    let codes: [u32; 9] = [256, 7, 258, 8, 8, 258, 6, 6, 257];
    let (mut bits, mut acc, mut n) = (vec![], 0u64, 0u32);
    for c in codes {
        acc = (acc << 9) | c as u64;
        n += 9;
        while n >= 8 {
            bits.push((acc >> (n - 8)) as u8);
            n -= 8;
            acc &= (1u64 << n) - 1;
        }
    }
    if n > 0 {
        bits.push((acc << (8 - n)) as u8);
    }
    assert_eq!(lzw_for_test(&bits, 9).unwrap(), vec![7, 7, 7, 8, 8, 7, 7, 6, 6]);
    assert!(lzw_for_test(&[0xFF, 0xFF, 0xFF], 4).is_err());
}
