// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Binary DXF: the same (code, value) stream as the text form, so the reader that builds the
//! document from pairs serves both. After the 22-byte sentinel each group is a code (a byte in
//! R12 and older, with 0xFF as the escape of a 16-bit code; a 16-bit value in R13 and newer)
//! and a value whose type the code decides. Values come out as the text the ASCII form holds.

use super::{DxfError, Pair};

/// Bytes of the sentinel: producer tag, space, "Binary DXF", CR LF, 0x1A, NUL.
const SENTINEL: usize = 22;

fn fail(msg: impl std::fmt::Display) -> DxfError {
    DxfError(format!("binary DXF: {msg}"))
}

/// What follows a group code.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Text,
    Short,
    Int,
    Long,
    Real,
    Flag,
    Chunk,
}

fn kind_of(code: i32) -> Option<Kind> {
    Some(match code {
        0..=9 | 100..=102 | 105 | 300..=309 | 320..=369 | 390..=399 | 410..=419 | 430..=439
        | 470..=481 | 999 | 1000..=1003 | 1005 => Kind::Text,
        10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => Kind::Real,
        60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => Kind::Short,
        90..=99 | 420..=429 | 440..=459 | 1071 => Kind::Int,
        160..=169 => Kind::Long,
        290..=299 => Kind::Flag,
        310..=319 | 1004 => Kind::Chunk,
        _ => return None,
    })
}

struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DxfError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len());
        let Some(end) = end else {
            return Err(fail(format!("the file ends inside a value at byte {}", SENTINEL + self.at)));
        };
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DxfError> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    fn text(&mut self) -> Result<&'a [u8], DxfError> {
        let rest = &self.b[self.at..];
        let Some(n) = rest.iter().position(|b| *b == 0) else {
            return Err(fail(format!("a string is not closed at byte {}", SENTINEL + self.at)));
        };
        self.at += n + 1;
        Ok(&rest[..n])
    }
}

/// All pairs of a binary DXF (`bytes` starts with the sentinel, see `reader::is_binary_dxf`).
/// `stop` is polled every 64k groups.
pub(super) fn pairs(bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<Vec<Pair>, DxfError> {
    let data = bytes.get(SENTINEL..).unwrap_or_default();
    if data.is_empty() {
        return Err(fail("the file has no data after its header"));
    }
    // the first group is (0, "SECTION"): a 16-bit code makes the first two bytes zero
    let wide = data.len() >= 2 && data[0] == 0 && data[1] == 0;
    let mut c = Cur { b: data, at: 0 };
    let mut out: Vec<Pair> = vec![];
    let (mut page, mut old, mut var) = (None, true, String::new());
    // strings that are not ASCII wait for the whole file: only then its encoding is known
    let mut odd: Vec<(usize, &[u8])> = vec![];
    while c.at < data.len() {
        if out.len() % 65_536 == 0 && !out.is_empty() && stop() {
            return Err(DxfError(crate::job::CANCELLED.into()));
        }
        let at = SENTINEL + c.at;
        let code = if wide {
            i32::from(u16::from_le_bytes(c.array()?))
        } else {
            match c.array::<1>()?[0] {
                255 => i32::from(u16::from_le_bytes(c.array()?)),
                b => i32::from(b),
            }
        };
        let kind = kind_of(code).ok_or_else(|| fail(format!("unknown group code {code} at byte {at}")))?;
        let value = match kind {
            Kind::Text => {
                let b = c.text()?;
                if !b.is_ascii() && code != 999 {
                    odd.push((out.len(), b));
                }
                String::from_utf8_lossy(b).into_owned()
            }
            Kind::Short => i16::from_le_bytes(c.array()?).to_string(),
            Kind::Int => i32::from_le_bytes(c.array()?).to_string(),
            Kind::Long => i64::from_le_bytes(c.array()?).to_string(),
            Kind::Flag => c.array::<1>()?[0].to_string(),
            Kind::Real => {
                let v = f64::from_le_bytes(c.array()?);
                if !v.is_finite() {
                    return Err(fail(format!("bad number for code {code} at byte {at}")));
                }
                v.to_string()
            }
            Kind::Chunk => {
                let n = usize::from(c.array::<1>()?[0]);
                c.take(n)?.iter().map(|b| format!("{b:02X}")).collect()
            }
        };
        if code == 999 {
            continue; // comment
        }
        match (code, var.as_str()) {
            (3, "$DWGCODEPAGE") => page = super::codepage::page(&value),
            (1, "$ACADVER") => old = value.trim() < "AC1021",
            _ => {}
        }
        var = if code == 9 { value.clone() } else { String::new() };
        out.push(Pair::new(code, value));
    }
    let paged = super::reader::in_page(old, page, odd.iter().map(|o| o.1));
    for (k, b) in odd {
        out[k].value = match std::str::from_utf8(b) {
            Ok(s) if !paged => s.to_string(),
            _ => super::codepage::decode(b, page),
        };
    }
    Ok(out)
}
