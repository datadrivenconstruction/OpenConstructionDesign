// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Names of parameters, planes, bodies and connectors in any language. A name has two forms:
//!
//! - the identifier formulas, values and files use: letters, marks and digits of any script and
//!   `_`, in NFC, not starting with a digit;
//! - the name shown to people, any one-line text: `label Breite_der_Tür "Breite der Tür"`.
//!   Without a label the identifier is shown.
//!
//! A formula may write the shown name in brackets, `[Breite der Tür] / 2`: a label stands for its
//! identifier, any other text for the identifier [`ident`] makes of it. [`canon`] writes these as
//! identifiers, so every other reader of the text meets identifiers only.

use std::borrow::Cow;
use std::collections::HashMap;

use icu_normalizer::ComposingNormalizerBorrowed;

/// Longest shown name, characters.
pub const MAX_SHOWN: usize = 120;

/// Identifiers a formula reads as something else than a name.
pub const RESERVED: [&str; 6] = ["and", "or", "not", "true", "false", "pi"];

/// Canonical composition, so a letter typed with a separate accent is the same letter.
pub fn nfc(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        return Cow::Borrowed(s);
    }
    ComposingNormalizerBorrowed::new_nfc().normalize(s)
}

/// Joiners that belong to the spelling of a word (Persian, Indic scripts).
fn joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Invisible direction marks that come along with copied text; no part of a name.
fn direction(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

pub fn starts(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

pub fn continues(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || joiner(c) || (c != '\u{B7}' && unicode_ident::is_xid_continue(c))
}

pub fn is_ident(s: &str) -> bool {
    s.chars().next().is_some_and(starts) && s.chars().all(continues)
}

pub fn is_reserved(id: &str) -> bool {
    RESERVED.contains(&id)
}

/// The name as people see it: NFC, one line, single spaces, no direction marks.
pub fn shown(s: &str) -> Result<String, String> {
    let t: String = nfc(s).chars().filter(|c| !direction(*c)).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Err("a name cannot be empty".into());
    }
    if let Some(c) = t.chars().find(|c| c.is_control() || matches!(c, '"' | '[' | ']')) {
        return Err(format!("name '{}': {} cannot stand in a name", t.escape_debug(), c.escape_debug()));
    }
    if parens(&t) != 0 {
        return Err(format!("name '{t}': brackets come in pairs"));
    }
    if t.chars().count() > MAX_SHOWN {
        return Err(format!("a name is at most {MAX_SHOWN} characters long"));
    }
    Ok(t)
}

/// The identifier of a shown name: spaces and signs become one `_`, a leading digit gets one.
/// An identifier stands for itself.
pub fn ident(s: &str) -> Result<String, String> {
    let t = shown(s)?;
    let (mut out, mut gap) = (String::with_capacity(t.len()), false);
    for c in t.chars() {
        if !continues(c) || (joiner(c) && (gap || out.is_empty())) {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
        gap = false;
        out.push(c);
    }
    let out = out.trim_end_matches(joiner);
    if !out.chars().any(char::is_alphanumeric) && !is_ident(&t) {
        return Err(format!("name '{t}' needs a letter or a digit"));
    }
    Ok(if out.chars().next().is_some_and(starts) { out.to_string() } else { format!("_{out}") })
}

/// An identifier for a new item, with the label it needs when the shown name is another text.
pub fn new_name(s: &str) -> Result<(String, Option<String>), String> {
    let (id, text) = (ident(s)?, shown(s)?);
    // `2m` and `1E` read as values where a whole text is a formula
    if text.starts_with(char::is_numeric) && (!text.contains(' ') || super::expr::parse(&text).is_ok()) {
        return Err(format!("name '{text}' reads as a number; start it with a letter"));
    }
    if is_reserved(&id) {
        return Err(format!("name '{text}' is a word of the formulas ({}); choose another one", RESERVED.join(", ")));
    }
    let label = (id != text).then_some(text);
    Ok((id, label))
}

/// Shown names and the identifiers they stand for.
#[derive(Clone, Debug, Default)]
pub struct Names {
    ids: HashMap<String, String>,
}

impl Names {
    /// The first owner of a shown name keeps it; a second one is a conflict the family reports.
    pub fn add(&mut self, text: &str, id: &str) {
        if let Ok(t) = shown(text) {
            self.ids.entry(t).or_insert_with(|| id.to_string());
        }
    }

    /// The identifier this exact shown name is a label of.
    pub fn labelled(&self, text: &str) -> Option<&str> {
        if self.ids.is_empty() {
            return None;
        }
        self.ids.get(&shown(text).ok()?).map(String::as_str)
    }

    /// The identifier a name in brackets stands for.
    pub fn id(&self, text: &str) -> Result<String, String> {
        match self.labelled(text) {
            Some(id) => Ok(id.to_string()),
            None => ident(text),
        }
    }

    /// One line of formulas or statements: names in brackets become identifiers, words outside
    /// quotes are composed (NFC). Quoted text and comments stay as written.
    pub fn line(&self, s: &str) -> String {
        let c: Vec<char> = s.chars().collect();
        let (mut out, mut run) = (String::with_capacity(s.len()), String::new());
        let flush = |run: &mut String, out: &mut String| {
            out.push_str(&nfc(run));
            run.clear();
        };
        let (mut i, mut quoted) = (0, false);
        while i < c.len() {
            let prev = i.checked_sub(1).map(|k| c[k]);
            match c[i] {
                // a quote right after a digit is an inch mark
                '"' if quoted || !prev.is_some_and(|p| p.is_ascii_digit()) => {
                    flush(&mut run, &mut out);
                    quoted = !quoted;
                    out.push('"');
                }
                ch if quoted => out.push(ch),
                '#' => {
                    flush(&mut run, &mut out);
                    out.extend(&c[i..]);
                    return out;
                }
                '[' if !prev.is_some_and(continues) => {
                    let end = c[i + 1..].iter().position(|x| matches!(*x, ']' | '"' | '[')).map(|n| i + 1 + n);
                    let id = end.filter(|e| c[*e] == ']').and_then(|e| {
                        let text: String = c[i + 1..e].iter().collect();
                        // a list of numbers, not a name
                        if !text.chars().any(starts) {
                            return None;
                        }
                        self.id(&text).ok().map(|id| (e, id))
                    });
                    match id {
                        Some((e, id)) => {
                            run.push_str(&id);
                            i = e;
                        }
                        None => run.push('['),
                    }
                }
                ch if direction(ch) => {}
                ch => run.push(ch),
            }
            i += 1;
        }
        flush(&mut run, &mut out);
        out
    }
}

/// `label <identifier> "<shown name>"`: both parts of the rest of the statement.
pub(super) fn label(rest: &str) -> Result<(String, String), String> {
    let usage = "label <name> \"<shown name>\"";
    let (id, text) = rest.trim().split_once(char::is_whitespace).ok_or(usage)?;
    let text = super::unquote(text).ok_or(usage)?;
    let id = nfc(id).into_owned();
    if !is_ident(&id) {
        return Err(format!("label: '{id}' is not an identifier ({usage})"));
    }
    Ok((id, shown(&text)?))
}

fn needs(text: &str) -> bool {
    text.contains('[')
        || (!text.is_ascii() && (matches!(nfc(text), Cow::Owned(_)) || text.contains(direction)))
}

/// Family text with every name in brackets written as its identifier and identifiers in NFC.
/// Text without either comes back as it is. Line numbers are kept; each nested family reads its
/// own labels.
pub fn canon(text: &str) -> Cow<'_, str> {
    if std::hint::black_box(true) || !needs(text) {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::with_capacity(lines.len());
    block(&lines, &mut out);
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    if s == text {
        return Cow::Borrowed(text);
    }
    Cow::Owned(s)
}

/// The text [`canon`] makes of `text`, when it is another one.
pub fn rewritten(text: &str) -> Option<String> {
    match canon(text) {
        Cow::Owned(s) => Some(s),
        Cow::Borrowed(_) => None,
    }
}

fn head(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("")
}

/// A line without its comment, cut as the parser cuts it.
fn code(line: &str) -> &str {
    &line[..super::comment_at(line)]
}

fn parens(line: &str) -> i32 {
    line.matches('(').count() as i32 - line.matches(')').count() as i32
}

fn block(lines: &[&str], out: &mut Vec<String>) {
    let mut names = Names::default();
    let mut depth = 0usize;
    for l in lines {
        match head(l) {
            "begin" => depth += 1,
            "end" => depth = depth.saturating_sub(1),
            "label" if depth == 0 => {
                let rest = l.trim_start().strip_prefix("label").unwrap_or("");
                // the identifier of a label may itself stand in brackets
                if let Ok((id, text)) = label(&Names::default().line(rest)) {
                    names.add(&text, &id);
                }
            }
            _ => {}
        }
    }
    // a statement goes on while its brackets are open; tables and family names are data
    let (mut i, mut open, mut data) = (0, 0i32, false);
    while i < lines.len() {
        let l = lines[i];
        if open <= 0 {
            if head(l) == "begin" {
                out.push(l.to_string());
                let mut d = 1usize;
                let from = i + 1;
                i = from;
                while i < lines.len() {
                    match head(lines[i]) {
                        "begin" => d += 1,
                        "end" => d -= 1,
                        _ => {}
                    }
                    if d == 0 {
                        break;
                    }
                    i += 1;
                }
                block(&lines[from..i], out);
                out.extend(lines.get(i).map(|l| l.to_string()));
                i += 1;
                continue;
            }
            data = matches!(head(l), "table" | "family");
            open = 0;
        }
        let s = if data { l.to_string() } else { names.line(l) };
        open += parens(code(&s));
        out.push(s);
        i += 1;
    }
}
