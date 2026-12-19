// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The data store of AC1027 and later drawings: modeler data of solids by entity handle.
//! A segment index lists all segments; the data index names the segment, offset and schema of
//! each record; a `_data_` segment holds record headers and, behind them, the sized data.

use std::collections::HashMap;

use super::bits::{le16, le32, le64};
use super::{err, R};

const MAGIC: u32 = 0x6472_616A;
const SEGMENT: u16 = 0xD5AC;
/// Size field of data that lies in blob segments of its own.
const BLOB: u32 = 0xBB10_6BB1;
const HEAD: usize = 48;
const MAX_SEGMENTS: usize = 1 << 20;

struct Seg<'a> {
    name: &'a [u8],
    /// Objects start this far into the segment.
    data: usize,
    d: &'a [u8],
}

fn cut(b: &[u8], at: usize, n: usize) -> R<&[u8]> {
    at.checked_add(n).and_then(|e| b.get(at..e)).ok_or_else(|| err("data store is cut off"))
}

fn segment<'a>(b: &'a [u8], index: &[(usize, usize)], i: usize) -> R<Seg<'a>> {
    let &(at, size) = index.get(i).ok_or_else(|| err("data store: unknown segment"))?;
    let d = cut(b, at, size)?;
    if le16(d, 0)? != SEGMENT {
        return Err(err("data store: segment signature"));
    }
    let name = cut(d, 2, 6)?;
    let data = (le32(d, 36)? as usize).saturating_mul(16);
    Ok(Seg { name, data, d })
}

/// Modeler data by entity handle. Records that cannot be read are left out and counted.
pub(crate) fn solids(b: &[u8]) -> R<(HashMap<u64, Vec<u8>>, usize)> {
    if le32(b, 0)? != MAGIC {
        return Err(err("data store signature"));
    }
    let (at, n) = (le32(b, 24)? as usize, le32(b, 32)? as usize);
    if n > MAX_SEGMENTS || n > b.len() / 12 {
        return Err(err("data store: segment count"));
    }
    let mut index = Vec::with_capacity(n);
    for k in 0..n {
        let e = at.saturating_add(HEAD).saturating_add(12 * k);
        let off = usize::try_from(le64(b, e)?).map_err(|_| err("data store: segment offset"))?;
        index.push((off, le32(b, e.saturating_add(8))? as usize));
    }
    let dat = segment(b, &index, le32(b, 40)? as usize)?;
    let count = le32(dat.d, HEAD)? as usize;
    if count > dat.d.len() / 12 {
        return Err(err("data store: record count"));
    }
    let (mut out, mut bad, mut used) = (HashMap::new(), 0, 0usize);
    for k in 0..count {
        let e = HEAD + 8 + 12 * k;
        let (seg, off) = (le32(dat.d, e)? as usize, le32(dat.d, e + 4)? as usize);
        if seg == 0 {
            continue; // free slot
        }
        match record(b, &index, seg, off) {
            // each byte of the store may be copied once: no growth from repeated references
            Ok((h, data)) if used + data.len() <= b.len() => {
                if crate::acis::is_binary(&data) {
                    used += data.len();
                    out.insert(h, data);
                }
            }
            _ => bad += 1,
        }
    }
    Ok((out, bad))
}

fn record(b: &[u8], index: &[(usize, usize)], seg: usize, off: usize) -> R<(u64, Vec<u8>)> {
    let s = segment(b, index, seg)?;
    if s.name != b"_data_" {
        return Err(err("data store: record outside a data segment"));
    }
    let h = HEAD.saturating_add(off);
    let handle = le64(s.d, h.saturating_add(8))?;
    let at = s.data.saturating_add(le32(s.d, h.saturating_add(16))? as usize);
    let size = le32(s.d, at)?;
    if size != BLOB {
        return Ok((handle, cut(s.d, at.saturating_add(4), size as usize)?.to_vec()));
    }
    // total size, page count, record size, page size, last page size, two fields more, then
    // the segment and size of each page
    let f = |k: usize| le32(s.d, at.saturating_add(4 * k));
    let (total, pages) = (le64(s.d, at.saturating_add(4))?, f(3)? as usize);
    let total = usize::try_from(total).ok().filter(|t| *t <= b.len());
    let total = total.ok_or_else(|| err("data store: blob size"))?;
    if pages > index.len() {
        return Err(err("data store: blob page count"));
    }
    let mut out = Vec::with_capacity(total);
    for k in 0..pages {
        let p = segment(b, index, f(9 + 2 * k)? as usize)?;
        if p.name != b"blob01" {
            return Err(err("data store: blob page outside a blob segment"));
        }
        // page header: total size, start, page number, page count, page size
        let long = |at: usize| le64(p.d, HEAD + at);
        let size = usize::try_from(long(24)?).unwrap_or(usize::MAX);
        if long(0)? != total as u64 || long(8)? != out.len() as u64 || size > total - out.len() {
            return Err(err("data store: blob pages do not fit together"));
        }
        out.extend_from_slice(cut(p.d, HEAD + 32, size)?);
    }
    if out.len() != total {
        return Err(err("data store: blob is incomplete"));
    }
    Ok((handle, out))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::acis::fixture::{cuboid, sab};

    fn seg(name: &[u8; 6], k: u32, body: &[u8], data: usize) -> Vec<u8> {
        let mut s = SEGMENT.to_le_bytes().to_vec();
        s.extend(name);
        for v in [k, 0, (HEAD + body.len()) as u32, 0, 1, 0, 0, (data / 16) as u32, 0x5555_5555, 0x5555_5555] {
            s.extend(u32::to_le_bytes(v));
        }
        s.extend(body);
        s.resize(s.len().next_multiple_of(64), 0x70);
        s
    }

    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A store with one record per solid; data longer than `page` goes to blob segments.
    pub(crate) fn store(solids: &[(u64, Vec<u8>)], page: usize) -> Vec<u8> {
        // segment 0 is unused, 1 the index itself, 2 the data index, 3 the data, then blobs
        let data = (HEAD + 20 * solids.len()).next_multiple_of(16);
        let (mut heads, mut datas, mut blobs) = (vec![], vec![], vec![]);
        let mut index = words(&[solids.len() as u32 + 1, 0, 0, 0, 0]);
        for (k, (h, d)) in solids.iter().enumerate() {
            index.extend(words(&[3, 20 * k as u32, 1]));
            heads.extend(words(&[20, 1]));
            heads.extend(h.to_le_bytes());
            heads.extend((datas.len() as u32).to_le_bytes());
            if d.len() <= page {
                datas.extend((d.len() as u32).to_le_bytes());
                datas.extend(d);
                continue;
            }
            let n = d.len().div_ceil(page) as u32;
            datas.extend(BLOB.to_le_bytes());
            datas.extend((d.len() as u64).to_le_bytes());
            datas.extend(words(&[n, 0, page as u32, 0, 0, 0]));
            for (j, c) in d.chunks(page).enumerate() {
                datas.extend(words(&[4 + blobs.len() as u32, c.len() as u32]));
                let mut b = (d.len() as u64).to_le_bytes().to_vec();
                b.extend(((j * page) as u64).to_le_bytes());
                b.extend(words(&[j as u32, n]));
                b.extend((c.len() as u64).to_le_bytes());
                b.extend(c);
                blobs.push(b);
            }
        }
        heads.resize(data - HEAD, 0);
        heads.extend(datas);
        let mut segs = vec![seg(b"datidx", 2, &index, 0), seg(b"_data_", 3, &heads, data)];
        segs.extend(blobs.iter().enumerate().map(|(k, b)| seg(b"blob01", 4 + k as u32, b, 0)));
        let mut out = vec![0u8; 128];
        let mut list = words(&[0, 0, 0, 0, 0, 0]);
        for s in &segs {
            list.extend((out.len() as u64).to_le_bytes());
            list.extend((s.len() as u32).to_le_bytes());
            out.extend(s);
        }
        let at = out.len() as u32;
        out.extend(seg(b"segidx", 1, &list, 0));
        let head = words(&[MAGIC, 128, 2, 2, 0, 0, at, 0, segs.len() as u32 + 2, 0, 2, 3, 0, 0]);
        out[..head.len()].copy_from_slice(&head);
        out
    }

    #[test]
    fn solids_by_handle_inline_and_in_blob_segments() {
        let (a, b) = (sab(&cuboid(1.0, 2.0, 3.0)), sab(&cuboid(4.0, 5.0, 6.0)));
        for page in [1 << 20, 1000] {
            let s = store(&[(0x2A, a.clone()), (0x1_0000_0001, b.clone()), (7, b"no solid".to_vec())], page);
            let (got, bad) = solids(&s).unwrap();
            assert_eq!((got.len(), bad), (2, 0));
            assert_eq!((&got[&0x2A], &got[&0x1_0000_0001]), (&a, &b));
        }
    }

    #[test]
    fn a_damaged_store_never_panics() {
        let s = store(&[(1, sab(&cuboid(1.0, 1.0, 1.0)))], 1000);
        for at in 0..s.len() {
            for v in [0x00, 0xFF] {
                let mut d = s.clone();
                d[at] = v;
                let _ = solids(&d);
            }
        }
        for n in 0..s.len() {
            let _ = solids(&s[..n]);
        }
    }
}
