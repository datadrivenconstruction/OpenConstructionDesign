// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a value comes from: `source <param> [type="<T>"] url="…" page=N quote="…" conf=0.9 att=N`.
//! One statement per parameter (or per parameter of one type); the family carries its sources
//! into every project it is copied to. Quoted fields escape `% " # ( )` and line breaks as
//! `%XX`, so the line-based parser and its comment and parenthesis rules never see them.

use std::fmt;

/// Longest quote kept, in characters.
pub const QUOTE_MAX: usize = 300;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub url: Option<String>,
    pub page: Option<u32>,
    pub quote: Option<String>,
    /// 0..=1.
    pub confidence: Option<f64>,
    /// Id of a document attached to the project (`attachment` table).
    pub attachment: Option<i64>,
}

impl Source {
    /// Nothing to point at: no url, quote or attachment.
    pub fn is_empty(&self) -> bool {
        self.url.is_none() && self.quote.is_none() && self.attachment.is_none()
    }

    /// Range and length checks shared by the family text and the project table.
    pub fn check(&self) -> Result<(), String> {
        if let Some(c) = self.confidence {
            if !(0.0..=1.0).contains(&c) {
                return Err(format!("confidence must be 0..1, got {c}"));
            }
        }
        if self.quote.as_ref().is_some_and(|q| q.chars().count() > QUOTE_MAX) {
            return Err(format!("quote longer than {QUOTE_MAX} characters"));
        }
        if self.is_empty() {
            return Err("a source needs url, quote or att".into());
        }
        Ok(())
    }
}

/// `source` statement of a family: `param`, optionally limited to one type.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamSource {
    pub param: String,
    pub ty: Option<String>,
    pub src: Source,
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' => o.push_str("%25"),
            '"' => o.push_str("%22"),
            '#' => o.push_str("%23"),
            '(' => o.push_str("%28"),
            ')' => o.push_str("%29"),
            '\n' => o.push_str("%0A"),
            '\r' => o.push_str("%0D"),
            c => o.push(c),
        }
    }
    o
}

pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `key=value` fields; values are bare tokens or `"quoted"`.
fn fields(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    let mut rest = s.trim();
    while !rest.is_empty() {
        let (k, r) = rest
            .split_once('=')
            .ok_or_else(|| format!("expected key=value at '{rest}'"))?;
        let k = k.trim();
        let r = r.trim_start();
        let (v, r) = if let Some(q) = r.strip_prefix('"') {
            let (v, r) = q.split_once('"').ok_or("unterminated quote")?;
            (unescape(v), r)
        } else {
            let (v, r) = r.split_once(char::is_whitespace).unwrap_or((r, ""));
            (v.to_string(), r)
        };
        out.push((k.to_string(), v));
        rest = r.trim_start();
    }
    Ok(out)
}

fn once<T>(slot: &mut Option<T>, v: T, k: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate '{k}' in source"));
    }
    *slot = Some(v);
    Ok(())
}

/// Body of a `source` statement (everything after the head).
pub fn parse(rest: &str) -> Result<ParamSource, String> {
    const USAGE: &str = "source <param> [type=\"<T>\"] url=\"…\" page=N quote=\"…\" conf=0..1 att=N";
    let (param, body) = rest.trim().split_once(char::is_whitespace).unwrap_or((rest.trim(), ""));
    if param.is_empty() || param.contains('=') {
        return Err(USAGE.into());
    }
    let mut ps = ParamSource {
        param: param.to_string(),
        ty: None,
        src: Source::default(),
    };
    for (k, v) in fields(body)? {
        let s = &mut ps.src;
        match k.as_str() {
            "type" => once(&mut ps.ty, v, &k)?,
            "url" => once(&mut s.url, v, &k)?,
            "quote" => once(&mut s.quote, v, &k)?,
            "page" => once(&mut s.page, v.parse().map_err(|_| format!("bad page '{v}'"))?, &k)?,
            "conf" => once(&mut s.confidence, v.parse().map_err(|_| format!("bad conf '{v}'"))?, &k)?,
            "att" => once(&mut s.attachment, v.parse().map_err(|_| format!("bad att '{v}'"))?, &k)?,
            o => return Err(format!("unknown source field '{o}'; {USAGE}")),
        }
    }
    ps.src.check()?;
    Ok(ps)
}

impl fmt::Display for ParamSource {
    /// The statement, canonical: fields in a fixed order.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "source {}", self.param)?;
        if let Some(t) = &self.ty {
            write!(f, " type=\"{}\"", escape(t))?;
        }
        let s = &self.src;
        if let Some(u) = &s.url {
            write!(f, " url=\"{}\"", escape(u))?;
        }
        if let Some(p) = s.page {
            write!(f, " page={p}")?;
        }
        if let Some(q) = &s.quote {
            write!(f, " quote=\"{}\"", escape(q))?;
        }
        if let Some(c) = s.confidence {
            write!(f, " conf={c}")?;
        }
        if let Some(a) = s.attachment {
            write!(f, " att={a}")?;
        }
        Ok(())
    }
}

/// `text` with the `source` statement of (`param`, `ty`) of the outer family replaced by
/// `src`, or added after the last header/param line; `None` removes it.
pub fn set_in_text(text: &str, param: &str, ty: Option<&str>, src: Option<&Source>) -> String {
    let mut depth = 0usize;
    let mut out: Vec<String> = vec![];
    let mut at: Option<usize> = None;
    for line in text.lines() {
        let head = line.split_whitespace().next().unwrap_or("");
        match head {
            "begin" => depth += 1,
            "end" => depth = depth.saturating_sub(1),
            "source" if depth == 0 => {
                if let Ok(p) = parse(line.trim_start().strip_prefix("source").unwrap_or("")) {
                    if p.param == param && p.ty.as_deref() == ty {
                        at.get_or_insert(out.len());
                        continue;
                    }
                }
            }
            _ => {}
        }
        out.push(line.to_string());
    }
    if let Some(s) = src {
        let st = ParamSource {
            param: param.to_string(),
            ty: ty.map(str::to_string),
            src: s.clone(),
        };
        let k = at.unwrap_or_else(|| {
            out.iter()
                .position(|l| l.split_whitespace().next() == Some("begin"))
                .unwrap_or(out.len())
        });
        out.insert(k, st.to_string());
    }
    out.join("\n") + "\n"
}
