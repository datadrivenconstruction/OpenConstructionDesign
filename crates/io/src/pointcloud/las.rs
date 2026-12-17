// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! LAS 1.0-1.4 (point formats 0-10) and LAZ (LASzip, decoded with the `laz` crate).
use super::{Builder, Cloud, Progress, CANCELLED};

fn u16_at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn i32_at(d: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn u64_at(d: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}
fn f64_at(d: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}

/// Byte offset of red in a point record, by point format.
fn rgb_offset(fmt: u8) -> Option<usize> {
    match fmt {
        2 => Some(20),
        3 | 5 => Some(28),
        7 | 8 | 10 => Some(30),
        _ => None,
    }
}

const BASE_LEN: [usize; 11] = [20, 28, 26, 34, 57, 63, 30, 36, 38, 59, 67];

/// Points kept from one file at most (about 1.4 GB in memory); a bigger file keeps every k-th point.
pub const MAX_POINTS: u64 = 80_000_000;
/// Real LASzip data packs 5-20 record bytes into one byte; a header claiming far more is damaged.
const LAZ_MAX_RATIO: u64 = 4096;
/// Records decoded per step: progress and cancel stay live, and memory stays small.
const STEP: u64 = 65_536;

pub(super) fn read(d: &[u8], prog: &mut dyn Progress) -> Result<Cloud, String> {
    read_capped(d, prog, MAX_POINTS)
}

pub(super) fn read_capped(
    d: &[u8],
    prog: &mut dyn Progress,
    max_points: u64,
) -> Result<Cloud, String> {
    if d.len() < 227 || &d[..4] != b"LASF" {
        return Err("LAS: missing 'LASF' signature".into());
    }
    let minor = d[25];
    let header_size = u16_at(d, 94) as usize;
    let data_at = u32_at(d, 96) as usize;
    let n_vlr = u32_at(d, 100) as usize;
    let fmt_raw = d[104];
    let rec_len = u16_at(d, 105) as usize;
    // bit 7 (or 6) of the format id marks LASzip compression
    let compressed = fmt_raw & 0xC0 != 0;
    let fmt = fmt_raw & 0x3F;
    if fmt > 10 {
        return Err(format!("LAS: unknown point format {fmt}"));
    }
    if rec_len < BASE_LEN[fmt as usize] {
        return Err("LAS: point record shorter than its format".into());
    }
    let mut count = u32_at(d, 107) as u64;
    if minor >= 4 && d.len() >= 255 && count == 0 {
        count = u64_at(d, 247);
    }
    if data_at > d.len() || header_size > data_at {
        return Err("LAS: bad point data offset".into());
    }
    let stored = (d.len() - data_at) as u64;
    if compressed {
        if count > stored.saturating_mul(LAZ_MAX_RATIO) / rec_len as u64 {
            return Err(format!(
                "LAZ: the header claims {count} points, more than {stored} bytes of compressed data can hold; the file is damaged"
            ));
        }
    } else {
        count = count.min(stored / rec_len as u64);
    }
    let every = count.div_ceil(max_points.max(1)).max(1);
    let mut b = Builder::with_capacity(count.div_ceil(every) as usize);
    let mut recs = Records {
        rec_len,
        scale: [f64_at(d, 131), f64_at(d, 139), f64_at(d, 147)],
        off: [f64_at(d, 155), f64_at(d, 163), f64_at(d, 171)],
        rgb_at: rgb_offset(fmt),
        every,
        wide: None,
    };
    if compressed {
        let vlr = laz_vlr(d, header_size, n_vlr, data_at)?;
        let mut src = std::io::Cursor::new(d);
        src.set_position(data_at as u64);
        let mut dec = laz::LasZipDecompressor::new(src, vlr).map_err(|e| format!("LAZ: {e}"))?;
        // decoded step by step into a small buffer, never the whole file at once
        let mut buf = Vec::new();
        let mut at = 0u64;
        while at < count {
            if !prog.tick(at, count) {
                return Err(CANCELLED.into());
            }
            let n = (count - at).min(STEP) as usize;
            buf.resize(n * rec_len, 0);
            dec.decompress_many(&mut buf)
                .map_err(|e| format!("LAZ: point {at} of {count}: {e}"))?;
            recs.add(&mut b, &buf, at);
            at += n as u64;
        }
    } else {
        let pts = &d[data_at..data_at + count as usize * rec_len];
        for (j, chunk) in pts.chunks(STEP as usize * rec_len).enumerate() {
            let at = j as u64 * STEP;
            if !prog.tick(at, count) {
                return Err(CANCELLED.into());
            }
            recs.add(&mut b, chunk, at);
        }
    }
    prog.tick(count, count);
    let mut c = b.finish();
    if every > 1 {
        c.file_points = count;
    }
    Ok(c)
}

/// How the point records of one file turn into points.
struct Records {
    rec_len: usize,
    scale: [f64; 3],
    off: [f64; 3],
    rgb_at: Option<usize>,
    /// Every k-th record is kept.
    every: u64,
    /// 16-bit colors; files that only use 0..255 are kept as they are. Decided on the first records.
    wide: Option<bool>,
}

impl Records {
    /// Adds the kept records of `recs`, whose first record is number `first` in the file.
    fn add(&mut self, b: &mut Builder, recs: &[u8], first: u64) {
        let (rec_len, rgb_at) = (self.rec_len, self.rgb_at);
        let wide = *self.wide.get_or_insert_with(|| {
            rgb_at.is_some_and(|o| {
                recs.chunks_exact(rec_len).take(4096).any(|r| {
                    u16_at(r, o) > 255 || u16_at(r, o + 2) > 255 || u16_at(r, o + 4) > 255
                })
            })
        });
        let skip = (self.every - first % self.every) % self.every;
        for r in recs
            .chunks_exact(rec_len)
            .skip(skip as usize)
            .step_by(self.every as usize)
        {
            let p = [
                i32_at(r, 0) as f64 * self.scale[0] + self.off[0],
                i32_at(r, 4) as f64 * self.scale[1] + self.off[1],
                i32_at(r, 8) as f64 * self.scale[2] + self.off[2],
            ];
            let rgb = rgb_at.map(|o| {
                let c = |j: usize| {
                    let v = u16_at(r, o + 2 * j);
                    if wide {
                        (v >> 8) as u8
                    } else {
                        v as u8
                    }
                };
                [c(0), c(1), c(2)]
            });
            b.push(p, rgb, Some(u16_at(r, 12)));
        }
    }
}

/// The LASzip VLR (user "laszip encoded", record 22204).
fn laz_vlr(
    d: &[u8],
    header_size: usize,
    n_vlr: usize,
    data_at: usize,
) -> Result<laz::LazVlr, String> {
    let mut at = header_size;
    for _ in 0..n_vlr {
        if at + 54 > data_at {
            break;
        }
        let user = &d[at + 2..at + 18];
        let rid = u16_at(d, at + 18);
        let len = u16_at(d, at + 20) as usize;
        let body = at + 54;
        if user.starts_with(b"laszip encoded") && rid == 22204 {
            let b = d.get(body..body + len).ok_or("LAZ: truncated VLR")?;
            return laz::LazVlr::from_buffer(b).map_err(|e| format!("LAZ: {e}"));
        }
        at = body + len;
    }
    Err("LAZ: no LASzip VLR".into())
}
