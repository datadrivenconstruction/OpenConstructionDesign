// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Terrain from a GeoTIFF elevation grid: one band of 8, 16, 32 or 64 bits (unsigned, signed or
//! float), stored in strips or tiles, uncompressed, Deflate or LZW (horizontal predictor
//! included), little or big endian. The grid is georeferenced by its tie point and pixel scale
//! (or a transformation matrix). Cells hold the elevation at their centre. A grid in
//! longitude and latitude is moved to the UTM zone of its centre. The points are thinned to
//! every k-th cell so that the surface stays workable; the cells left out are counted.

use super::TopoSource;

/// Points kept at most; a larger grid is thinned to every k-th row and column.
pub const MAX_POINTS: usize = 100_000;

struct Rd<'a> {
    b: &'a [u8],
    le: bool,
}

impl Rd<'_> {
    fn u16(&self, o: usize) -> Option<u16> {
        let s: [u8; 2] = self.b.get(o..o + 2)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
    }

    fn u32(&self, o: usize) -> Option<u32> {
        let s: [u8; 4] = self.b.get(o..o + 4)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    }

    fn f64(&self, o: usize) -> Option<f64> {
        let s: [u8; 8] = self.b.get(o..o + 8)?.try_into().ok()?;
        Some(if self.le { f64::from_le_bytes(s) } else { f64::from_be_bytes(s) })
    }
}

#[derive(Clone, Copy)]
struct Tag {
    ty: u16,
    count: usize,
    /// Position of the first value in the file.
    at: usize,
}

struct Ifd<'a> {
    rd: Rd<'a>,
    tags: Vec<(u16, Tag)>,
}

fn size_of_type(ty: u16) -> usize {
    match ty {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

impl<'a> Ifd<'a> {
    fn read(b: &'a [u8]) -> Result<Ifd<'a>, String> {
        let le = match b.get(0..2) {
            Some(b"II") => true,
            Some(b"MM") => false,
            _ => return Err("not a TIFF file".into()),
        };
        let rd = Rd { b, le };
        match rd.u16(2) {
            Some(42) => {}
            Some(43) => return Err("BigTIFF is not supported; write a classic GeoTIFF".into()),
            _ => return Err("not a TIFF file".into()),
        }
        let ifd = rd.u32(4).ok_or("damaged TIFF header")? as usize;
        let n = rd.u16(ifd).ok_or("damaged TIFF directory")? as usize;
        let mut tags = vec![];
        for i in 0..n {
            let e = ifd + 2 + i * 12;
            let (Some(tag), Some(ty), Some(count)) = (rd.u16(e), rd.u16(e + 2), rd.u32(e + 4)) else {
                return Err("damaged TIFF directory".into());
            };
            let size = size_of_type(ty).saturating_mul(count as usize);
            let at = if size <= 4 { e + 8 } else { rd.u32(e + 8).ok_or("damaged TIFF directory")? as usize };
            tags.push((tag, Tag { ty, count: count as usize, at }));
        }
        Ok(Ifd { rd, tags })
    }

    fn tag(&self, id: u16) -> Option<Tag> {
        self.tags.iter().find(|t| t.0 == id).map(|t| t.1)
    }

    fn ints(&self, id: u16) -> Option<Vec<usize>> {
        let t = self.tag(id)?;
        let sz = size_of_type(t.ty);
        (0..t.count)
            .map(|i| match t.ty {
                3 => self.rd.u16(t.at + i * sz).map(|v| v as usize),
                4 => self.rd.u32(t.at + i * sz).map(|v| v as usize),
                _ => None,
            })
            .collect()
    }

    fn int(&self, id: u16) -> Option<usize> {
        self.ints(id)?.first().copied()
    }

    fn doubles(&self, id: u16) -> Option<Vec<f64>> {
        let t = self.tag(id)?;
        if t.ty != 12 {
            return None;
        }
        (0..t.count).map(|i| self.rd.f64(t.at + i * 8)).collect()
    }

    fn ascii(&self, id: u16) -> Option<String> {
        let t = self.tag(id)?;
        let s = self.rd.b.get(t.at..t.at + t.count)?;
        Some(String::from_utf8_lossy(s).trim_end_matches('\0').trim().to_string())
    }
}

/// What the file says about the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct GridInfo {
    pub width: usize,
    pub height: usize,
    /// EPSG code of the grid when the file names one.
    pub epsg: Option<i64>,
    /// The cell size and corner are in degrees.
    pub geographic: bool,
}

struct Geo {
    /// Map position of the corner of cell (0, 0) and the step per column and per row.
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    epsg: Option<i64>,
    geographic: bool,
    point_is_area: bool,
}

fn geo_of(f: &Ifd) -> Result<Geo, String> {
    let keys = f.ints(34735).unwrap_or_default();
    let mut epsg = None;
    let mut model = 1;
    let mut raster = 1;
    // header: version, revision, minor, number of keys; then 4 shorts per key
    let n = keys.get(3).copied().unwrap_or(0);
    for k in 0..n {
        let o = 4 + k * 4;
        if let (Some(&id), Some(&loc), Some(&v)) = (keys.get(o), keys.get(o + 1), keys.get(o + 3)) {
            if loc != 0 {
                continue;
            }
            match id {
                1024 => model = v,
                1025 => raster = v,
                2048 if v != 32767 => epsg = Some(v as i64),
                3072 if v != 32767 => epsg = Some(v as i64),
                _ => {}
            }
        }
    }
    let (x0, y0, dx, dy) = if let Some(m) = f.doubles(34264) {
        if m.len() < 16 || m[1] != 0.0 || m[4] != 0.0 {
            return Err("a rotated or sheared grid is not supported".into());
        }
        (m[3], m[7], m[0], m[5])
    } else {
        let sc = f.doubles(33550).filter(|s| s.len() >= 2).ok_or("the TIFF has no GeoTIFF georeference (no pixel scale)")?;
        let tp = f.doubles(33922).filter(|t| t.len() >= 6).ok_or("the TIFF has no GeoTIFF tie point")?;
        (tp[3] - tp[0] * sc[0], tp[4] + tp[1] * sc[1], sc[0], -sc[1])
    };
    if !(dx.is_finite() && dy.is_finite() && x0.is_finite() && y0.is_finite()) || dx == 0.0 || dy == 0.0 {
        return Err("the grid has no usable cell size".into());
    }
    Ok(Geo { x0, y0, dx, dy, epsg, geographic: model == 2, point_is_area: raster != 2 })
}

fn lzw(data: &[u8], expect: usize) -> Result<Vec<u8>, String> {
    let bad = || "damaged LZW data".to_string();
    let mut out = Vec::with_capacity(expect);
    let (mut prefix, mut suffix, mut first, mut length) = ([0u16; 4096], [0u8; 4096], [0u8; 4096], [0u32; 4096]);
    for i in 0..256usize {
        suffix[i] = i as u8;
        first[i] = i as u8;
        length[i] = 1;
    }
    let mut next = 258usize;
    let mut width = 9u32;
    let mut prev: Option<usize> = None;
    let (mut buf, mut nbits, mut pos) = (0u64, 0u32, 0usize);
    let emit = |out: &mut Vec<u8>, code: usize, prefix: &[u16; 4096], suffix: &[u8; 4096], length: &[u32; 4096]| {
        let len = length[code] as usize;
        let start = out.len();
        out.resize(start + len, 0);
        let mut c = code;
        for k in (0..len).rev() {
            out[start + k] = suffix[c];
            c = prefix[c] as usize;
        }
    };
    while out.len() < expect {
        while nbits < width && pos < data.len() {
            buf = (buf << 8) | data[pos] as u64;
            pos += 1;
            nbits += 8;
        }
        if nbits < width {
            break;
        }
        let code = ((buf >> (nbits - width)) & ((1u64 << width) - 1)) as usize;
        nbits -= width;
        buf &= (1u64 << nbits) - 1;
        if code == 257 {
            break;
        }
        if code == 256 {
            next = 258;
            width = 9;
            prev = None;
            continue;
        }
        let add = |next: &mut usize, p: usize, c: u8, prefix: &mut [u16; 4096], suffix: &mut [u8; 4096], first: &mut [u8; 4096], length: &mut [u32; 4096]| {
            if *next < 4096 {
                prefix[*next] = p as u16;
                suffix[*next] = c;
                first[*next] = first[p];
                length[*next] = length[p] + 1;
                *next += 1;
            }
        };
        if code < next && (code < 256 || code >= 258) {
            if let Some(p) = prev {
                let c = first[code];
                add(&mut next, p, c, &mut prefix, &mut suffix, &mut first, &mut length);
            }
        } else if code == next {
            let p = prev.ok_or_else(bad)?;
            let c = first[p];
            add(&mut next, p, c, &mut prefix, &mut suffix, &mut first, &mut length);
        } else {
            return Err(bad());
        }
        if code >= next {
            return Err(bad());
        }
        emit(&mut out, code, &prefix, &suffix, &length);
        prev = Some(code);
        width = if next >= 2047 { 12 } else if next >= 1023 { 11 } else if next >= 511 { 10 } else { 9 };
    }
    Ok(out)
}

/// Reads the grid; the points are map positions with the cell's elevation. A grid in degrees
/// is moved to the UTM zone of its centre; `src.skipped` counts empty cells and `src.filtered`
/// the cells left out by thinning.
pub fn from_geotiff(bytes: &[u8]) -> Result<TopoSource, String> {
    let f = Ifd::read(bytes)?;
    let (w, h) = (f.int(256).ok_or("no image width")?, f.int(257).ok_or("no image height")?);
    if w == 0 || h == 0 || w.saturating_mul(h) > 2_000_000_000 {
        return Err("the grid has an unusable size".into());
    }
    let bits = f.int(258).unwrap_or(8);
    let fmt = f.int(339).unwrap_or(1);
    let comp = f.int(259).unwrap_or(1);
    let spp = f.int(277).unwrap_or(1);
    let predictor = f.int(317).unwrap_or(1);
    let planar = f.int(284).unwrap_or(1);
    if spp > 1 || planar > 2 {
        return Err("only a one-band elevation grid is supported".into());
    }
    if !matches!((bits, fmt), (8, 1) | (8, 2) | (16, 1) | (16, 2) | (32, 1) | (32, 2) | (32, 3) | (64, 3)) {
        return Err(format!("{bits}-bit samples of format {fmt} are not supported as elevations"));
    }
    if !matches!(comp, 1 | 5 | 8 | 32946) {
        return Err(format!("TIFF compression {comp} is not supported (none, Deflate and LZW are)"));
    }
    if predictor != 1 && predictor != 2 {
        return Err("the floating-point predictor is not supported; write the grid without it".into());
    }
    let geo = geo_of(&f)?;
    let nodata: Option<f64> = f.ascii(42113).and_then(|s| s.parse().ok());
    let bytes_per = bits / 8;

    // chunks: tiles, or strips
    let tiled = f.tag(322).is_some();
    let (cw, ch, offs, counts) = if tiled {
        (
            f.int(322).ok_or("no tile width")?,
            f.int(323).ok_or("no tile height")?,
            f.ints(324).ok_or("no tile offsets")?,
            f.ints(325).ok_or("no tile sizes")?,
        )
    } else {
        (w, f.int(278).unwrap_or(h).min(h).max(1), f.ints(273).ok_or("no strip offsets")?, f.ints(279).ok_or("no strip sizes")?)
    };
    if cw == 0 || ch == 0 {
        return Err("the grid has an unusable tile size".into());
    }
    let across = w.div_ceil(cw);
    let down = h.div_ceil(ch);
    if offs.len() < across * down || counts.len() < across * down {
        return Err("the TIFF lists fewer chunks than the grid needs".into());
    }
    let step = ((w as f64 * h as f64 / MAX_POINTS as f64).sqrt().ceil() as usize).max(1);
    let rd = Rd { b: bytes, le: f.rd.le };
    let mut pts = vec![];
    let (mut empty, mut thinned) = (0usize, 0usize);
    for ty in 0..down {
        for tx in 0..across {
            let k = ty * across + tx;
            let raw = bytes
                .get(offs[k]..offs[k].saturating_add(counts[k]))
                .ok_or("a chunk of the TIFF lies beyond the end of the file")?;
            let rows = if tiled { ch } else { ch.min(h - ty * ch) };
            let need = cw * rows * bytes_per;
            let mut data = match comp {
                1 => raw.to_vec(),
                5 => lzw(raw, need)?,
                _ => miniz_oxide::inflate::decompress_to_vec_zlib(raw).map_err(|e| format!("damaged Deflate data: {e:?}"))?,
            };
            if data.len() < need {
                return Err("a chunk of the TIFF holds fewer samples than its size says".into());
            }
            data.truncate(need);
            if predictor == 2 {
                let row_bytes = cw * bytes_per;
                for row in data.chunks_mut(row_bytes) {
                    match bytes_per {
                        1 => {
                            for i in 1..row.len() {
                                row[i] = row[i].wrapping_add(row[i - 1]);
                            }
                        }
                        2 => {
                            let mut acc = 0u16;
                            for c in row.chunks_exact_mut(2) {
                                let v = if rd.le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) };
                                acc = acc.wrapping_add(v);
                                let o = if rd.le { acc.to_le_bytes() } else { acc.to_be_bytes() };
                                c.copy_from_slice(&o);
                            }
                        }
                        4 => {
                            let mut acc = 0u32;
                            for c in row.chunks_exact_mut(4) {
                                let q = [c[0], c[1], c[2], c[3]];
                                let v = if rd.le { u32::from_le_bytes(q) } else { u32::from_be_bytes(q) };
                                acc = acc.wrapping_add(v);
                                let o = if rd.le { acc.to_le_bytes() } else { acc.to_be_bytes() };
                                c.copy_from_slice(&o);
                            }
                        }
                        _ => return Err("the horizontal predictor needs 8, 16 or 32-bit samples".into()),
                    }
                }
            }
            for r in 0..rows {
                let row = ty * ch + r;
                if row >= h {
                    break;
                }
                for c in 0..cw {
                    let col = tx * cw + c;
                    if col >= w {
                        break;
                    }
                    if row % step != 0 || col % step != 0 {
                        thinned += 1;
                        continue;
                    }
                    let o = (r * cw + c) * bytes_per;
                    let s = &data[o..o + bytes_per];
                    let le = rd.le;
                    let v: f64 = match (bits, fmt) {
                        (8, 1) => s[0] as f64,
                        (8, 2) => s[0] as i8 as f64,
                        (16, 1) => (if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) }) as f64,
                        (16, 2) => (if le { i16::from_le_bytes([s[0], s[1]]) } else { i16::from_be_bytes([s[0], s[1]]) }) as f64,
                        (32, 1) => (if le { u32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) }) as f64,
                        (32, 2) => (if le { i32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { i32::from_be_bytes([s[0], s[1], s[2], s[3]]) }) as f64,
                        (32, _) => (if le { f32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { f32::from_be_bytes([s[0], s[1], s[2], s[3]]) }) as f64,
                        _ => {
                            let q = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                            if le { f64::from_le_bytes(q) } else { f64::from_be_bytes(q) }
                        }
                    };
                    if !v.is_finite() || v.abs() > 1e30 || nodata.is_some_and(|n| v == n) {
                        empty += 1;
                        continue;
                    }
                    let half = if geo.point_is_area { 0.5 } else { 0.0 };
                    let x = geo.x0 + (col as f64 + half) * geo.dx;
                    let y = geo.y0 + (row as f64 + half) * geo.dy;
                    pts.push((x, y, v));
                }
            }
        }
    }
    if pts.len() < 3 {
        return Err("the grid holds fewer than three elevations".into());
    }
    if geo.geographic {
        let (lon, lat) = (
            pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64,
            pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64,
        );
        let (code, _) = ddc_model::suggest_utm(lat, lon).ok_or("the grid lies where no UTM zone is suggested")?;
        let utm = crate::site::crs::Crs::from_code(&code)?;
        for p in &mut pts {
            let (x, y) = utm.from_lonlat(p.0, p.1)?;
            p.0 = x;
            p.1 = y;
        }
    }
    Ok(TopoSource { points: pts, skipped: empty, filtered: thinned, ..Default::default() })
}

/// What the file says about the grid, without reading the cells.
pub fn geotiff_info(bytes: &[u8]) -> Result<GridInfo, String> {
    let f = Ifd::read(bytes)?;
    let geo = geo_of(&f)?;
    Ok(GridInfo {
        width: f.int(256).ok_or("no image width")?,
        height: f.int(257).ok_or("no image height")?,
        epsg: geo.epsg,
        geographic: geo.geographic,
    })
}

#[cfg(test)]
pub(crate) fn lzw_for_test(data: &[u8], expect: usize) -> Result<Vec<u8>, String> {
    lzw(data, expect)
}
