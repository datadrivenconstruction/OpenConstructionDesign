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

pub(super) fn read(d: &[u8], prog: &mut dyn Progress) -> Result<Cloud, String> {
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
    let scale = [f64_at(d, 131), f64_at(d, 139), f64_at(d, 147)];
    let off = [f64_at(d, 155), f64_at(d, 163), f64_at(d, 171)];
    if data_at > d.len() || header_size > data_at {
        return Err("LAS: bad point data offset".into());
    }
    let owned;
    let pts: &[u8] = if compressed {
        let vlr = laz_vlr(d, header_size, n_vlr, data_at)?;
        let mut out = vec![
            0u8;
            (count as usize)
                .checked_mul(rec_len)
                .ok_or("LAS: too many points")?
        ];
        let mut src = std::io::Cursor::new(d);
        src.set_position(data_at as u64);
        let mut dec = laz::LasZipDecompressor::new(src, vlr).map_err(|e| format!("LAZ: {e}"))?;
        // decode in slices so progress and cancel stay live on big files
        let step = rec_len * 65536;
        let mut at = 0;
        while at < out.len() {
            let end = (at + step).min(out.len());
            dec.decompress_many(&mut out[at..end])
                .map_err(|e| format!("LAZ: {e}"))?;
            at = end;
            if !prog.tick((at / rec_len) as u64 / 2, count) {
                return Err(CANCELLED.into());
            }
        }
        owned = out;
        &owned
    } else {
        let avail = (d.len() - data_at) / rec_len;
        count = count.min(avail as u64);
        &d[data_at..data_at + count as usize * rec_len]
    };
    let rgb_at = rgb_offset(fmt);
    // 16-bit colors; files that only use 0..255 are kept as they are
    let wide = rgb_at.is_some_and(|o| {
        pts.chunks_exact(rec_len)
            .take(4096)
            .any(|r| u16_at(r, o) > 255 || u16_at(r, o + 2) > 255 || u16_at(r, o + 4) > 255)
    });
    let mut b = Builder::with_capacity(count as usize);
    let base = if compressed { count / 2 } else { 0 };
    let span = if compressed { count - base } else { count };
    for (k, r) in pts.chunks_exact(rec_len).enumerate() {
        if k % 65536 == 0 && !prog.tick(base + k as u64 * span / count.max(1), count) {
            return Err(CANCELLED.into());
        }
        let p = [
            i32_at(r, 0) as f64 * scale[0] + off[0],
            i32_at(r, 4) as f64 * scale[1] + off[1],
            i32_at(r, 8) as f64 * scale[2] + off[2],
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
    prog.tick(count, count);
    Ok(b.finish())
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
