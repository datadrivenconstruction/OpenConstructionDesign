// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The two storage forms of modeler data, text (SAT) and tagged binary (SAB), read into one
//! list of records. Both hold the same fields in the same order; only the spelling differs.

/// Records one body file may hold; real ones stay far below.
const MAX_RECS: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Int(i64),
    Num(f64),
    /// Record number, -1 for none.
    Ptr(i64),
    Word(String),
    Str(String),
    /// Two-valued fields: forward/reversed, single/double, I (unbounded)/F (bounded).
    Flag(bool),
    Open,
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rec {
    /// Type from the most derived name to the base, joined with `-` (`plane-surface`).
    pub name: String,
    pub toks: Vec<Tok>,
}

impl Rec {
    /// Base type: `coedge` for both `coedge` and `tcoedge-coedge`.
    pub fn base(&self) -> &str {
        self.name.rsplit('-').next().unwrap_or("")
    }
}

/// SAB starts with one of these, whatever the producer.
pub fn is_binary(b: &[u8]) -> bool {
    b.starts_with(b"ACIS BinaryFile") || b.starts_with(b"ASM BinaryFile")
}

fn word(s: &str) -> Tok {
    match s {
        "forward" | "single" | "forward_v" | "I" | "out" => Tok::Flag(false),
        "reversed" | "double" | "reverse_v" | "F" | "in" => Tok::Flag(true),
        "open" => Tok::Int(0),
        "closed" => Tok::Int(1),
        "periodic" => Tok::Int(2),
        "{" => Tok::Open,
        "}" => Tok::Close,
        _ => {
            if let Some(p) = s.strip_prefix('$').and_then(|p| p.parse().ok()) {
                return Tok::Ptr(p);
            }
            if let Ok(i) = s.parse::<i64>() {
                return Tok::Int(i);
            }
            match s.parse::<f64>() {
                Ok(v) if v.is_finite() && s.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c)) => Tok::Num(v),
                _ => Tok::Word(s.to_string()),
            }
        }
    }
}

/// Text form. The first line holds the version; from version 200 on, two more header lines.
pub fn sat(text: &str) -> Result<Vec<Rec>, String> {
    let text = text.trim_start();
    let (first, rest) = text.split_once('\n').ok_or("modeler text without records")?;
    let version: i64 = first
        .split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("modeler text without a version")?;
    let mut body = rest;
    if version >= 200 {
        for _ in 0..2 {
            body = body.split_once('\n').ok_or("modeler text header is cut off")?.1;
        }
    }
    let b = body.as_bytes();
    let mut out: Vec<Rec> = vec![];
    let mut cur: Vec<Tok> = vec![];
    let mut name: Option<String> = None;
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        // token borders are ASCII, so these are character borders too
        let t = body.get(start..i).unwrap_or("");
        if t == "#" {
            let Some(name) = name.take() else {
                return Err("modeler record without a type".into());
            };
            if out.len() >= MAX_RECS {
                return Err("too many modeler records".into());
            }
            out.push(Rec { name, toks: std::mem::take(&mut cur) });
            continue;
        }
        if name.is_none() {
            if t.starts_with("End-of-") {
                return Ok(out);
            }
            // an explicit record number must agree with the position
            if let Some(n) = t.strip_prefix('-').and_then(|n| n.parse::<usize>().ok()) {
                if n != out.len() {
                    return Err("modeler records out of order".into());
                }
                continue;
            }
            name = Some(t.to_string());
            continue;
        }
        // `@n text`: exactly n bytes after one space, whatever they hold
        if let Some(n) = t.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
            let end = (i + 1).checked_add(n).filter(|e| *e <= b.len());
            if let Some(end) = end.filter(|e| b.get(*e).is_none_or(u8::is_ascii_whitespace)) {
                cur.push(Tok::Str(String::from_utf8_lossy(&b[i + 1..end]).into_owned()));
                i = end;
                continue;
            }
        }
        cur.push(word(t));
    }
    if name.is_some() {
        return Err("modeler text ends inside a record".into());
    }
    Ok(out)
}

struct Cur<'a> {
    b: &'a [u8],
    at: usize,
    /// 8-byte integers (`…BinaryFile8`).
    wide: bool,
}

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len());
        let end = end.ok_or("binary modeler data is cut off")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }
    fn int(&mut self) -> Result<i64, String> {
        Ok(if self.wide {
            i64::from_le_bytes(self.arr()?)
        } else {
            i64::from(i32::from_le_bytes(self.arr()?))
        })
    }
    fn num(&mut self) -> Result<Tok, String> {
        let v = f64::from_le_bytes(self.arr()?);
        if v.is_finite() {
            Ok(Tok::Num(v))
        } else {
            Err("modeler data holds a number that is not finite".into())
        }
    }
    fn text(&mut self, n: usize) -> Result<String, String> {
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// Binary form: a 15-byte signature, four integers, then tagged values; tag 17 closes a record.
pub fn sab(b: &[u8]) -> Result<Vec<Rec>, String> {
    if !is_binary(b) {
        return Err("unknown binary modeler data".into());
    }
    let mut c = Cur { b, at: 15, wide: b.get(14) == Some(&b'8') };
    let version = c.int()?;
    for _ in 0..3 {
        c.int()?;
    }
    if !(100..1_000_000).contains(&version) {
        return Err("binary modeler data without a version".into());
    }
    let mut out: Vec<Rec> = vec![];
    let mut cur: Vec<Tok> = vec![];
    let mut name: Vec<String> = vec![];
    // the type is complete once its last part (tag 13) is read
    let mut named = false;
    while c.at < b.len() {
        let tag = c.take(1)?[0];
        let tok = match tag {
            2 => Tok::Int(i64::from(c.take(1)?[0])),
            3 => Tok::Int(i64::from(i16::from_le_bytes(c.arr()?))),
            4 => Tok::Int(c.int()?),
            5 => {
                let v = f64::from(f32::from_le_bytes(c.arr()?));
                if !v.is_finite() {
                    return Err("modeler data holds a number that is not finite".into());
                }
                Tok::Num(v)
            }
            6 => c.num()?,
            7 | 8 | 9 | 18 => {
                let n = match tag {
                    7 => usize::from(c.take(1)?[0]),
                    8 => usize::from(u16::from_le_bytes(c.arr()?)),
                    _ => u32::from_le_bytes(c.arr()?) as usize,
                };
                let s = c.text(n)?;
                if !named {
                    continue; // header: producer, version text, date
                }
                Tok::Str(s)
            }
            10 => Tok::Flag(true),
            11 => Tok::Flag(false),
            12 => Tok::Ptr(c.int()?),
            13 | 14 => {
                let n = usize::from(c.take(1)?[0]);
                let s = c.text(n)?;
                if named {
                    Tok::Word(s)
                } else {
                    if tag == 13 && name.first().is_some_and(|n| n == "End") {
                        return Ok(out);
                    }
                    name.push(s);
                    named = tag == 13;
                    continue;
                }
            }
            15 => Tok::Open,
            16 => Tok::Close,
            17 => {
                if !named {
                    return Err("modeler record without a type".into());
                }
                if out.len() >= MAX_RECS {
                    return Err("too many modeler records".into());
                }
                out.push(Rec { name: name.join("-"), toks: std::mem::take(&mut cur) });
                name.clear();
                named = false;
                continue;
            }
            19 | 20 | 22 => {
                for _ in 0..if tag == 22 { 2 } else { 3 } {
                    let v = c.num()?;
                    if named {
                        cur.push(v);
                    }
                }
                continue;
            }
            21 => Tok::Int(c.int()?),
            23 => Tok::Int(i64::from_le_bytes(c.arr()?)),
            t => return Err(format!("unknown value type {t} in binary modeler data")),
        };
        // header numbers (units, tolerances) come before the first type
        if named {
            cur.push(tok);
        }
    }
    if named {
        return Err("binary modeler data ends inside a record".into());
    }
    Ok(out)
}
