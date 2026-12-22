// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A JSON answer over the size limit is shortened so that it stays JSON and says what is gone.

use serde::de::IgnoredAny;
use serde_json::{json, Map, Value as J};

const NOTE: &str = "the answer passed the size limit: ask for less (a narrower filter, fewer fields, the next page)";
/// Top-level names listed in the notice; the rest only count in `chars_left_out`.
const NAMED: usize = 12;

/// `s` in at most `max` characters when it is a JSON object or array: whole members and items
/// from the front, then `cut`. `None` when it is not JSON. Field order is kept.
pub(crate) fn cut_json(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    if !s.starts_with(['{', '[']) || serde_json::from_str::<IgnoredAny>(s).is_err() {
        return None;
    }
    let total = s.chars().count();
    let whole: Option<Map<String, J>> = serde_json::from_str(s).ok();
    let root = if s.starts_with('{') { '}' } else { ']' };
    // (bytes kept, characters kept, closers still open) wherever the text can end
    let mut ends: Vec<(usize, usize, Vec<char>)> = vec![];
    let (mut open, mut string, mut escaped) = (vec![], false, false);
    for (n, (at, c)) in s.char_indices().enumerate() {
        if string {
            string = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => string = true,
            '{' | '[' => {
                open.push(if c == '{' { '}' } else { ']' });
                if n + open.len() <= max {
                    ends.push((at + 1, n + 1, open.clone()));
                }
            }
            '}' | ']' => {
                open.pop();
            }
            ',' if n + open.len() <= max => ends.push((at, n, open.clone())),
            _ => {}
        }
    }
    for (bytes, chars, open) in ends.into_iter().rev() {
        let mut out = s[..bytes].to_string();
        out.extend(open.iter().skip(1).rev());
        let mut cut = json!({"chars_left_out": total - chars, "note": NOTE});
        if let Some(whole) = &whole {
            let kept: Map<String, J> = serde_json::from_str(&format!("{out}{root}")).ok()?;
            let gone = |partial: bool| {
                let differs = |k: &str, v: &J| match kept.get(k) {
                    Some(x) => partial && x != v,
                    None => !partial,
                };
                whole
                    .iter()
                    .filter(|(k, v)| differs(k, v))
                    .map(|x| x.0)
                    .take(NAMED)
                    .collect::<Vec<_>>()
            };
            for (name, partial) in [("left_out", false), ("shortened", true)] {
                let names = gone(partial);
                if !names.is_empty() {
                    cut[name] = json!(names);
                }
            }
        }
        if !out.ends_with(['{', '[']) {
            out.push(',');
        }
        match root {
            '}' => out.push_str(&format!("\"cut\":{cut}}}")),
            _ => out.push_str(&format!("{{\"cut\":{cut}}}]")),
        }
        if out.chars().count() <= max {
            return Some(out);
        }
    }
    Some(json!({"cut": {"chars_left_out": total}}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_answer_is_json_at_every_size_and_says_what_is_gone() {
        let rows: Vec<J> = (0..40)
            .map(|i| json!([i, "a \"quoted\", [b] {c} \\ \u{044f}"]))
            .collect();
        let full = format!(
            "{{\"untrusted\":\"data\",\"item\":1,\"rows\":{},\"last\":{{\"a\":\"{}\"}}}}",
            J::from(rows),
            "x".repeat(300)
        );
        for max in 300..full.len() {
            let out = cut_json(&full, max).expect("json");
            assert!(out.chars().count() <= max, "{max}: {out}");
            let v: J = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{max}: {e}: {out}"));
            assert!(out.starts_with("{\"untrusted\":\"data\""), "{max}: {out}");
            assert!(
                v["cut"]["chars_left_out"].as_u64().is_some_and(|n| n > 0),
                "{max}: {out}"
            );
            let said = format!("{}{}", v["cut"]["left_out"], v["cut"]["shortened"]);
            assert!(said.contains("last"), "{max}: {out}");
        }
    }

    #[test]
    fn an_array_is_cut_by_items_and_text_is_left_to_the_caller() {
        let full = J::from(vec!["abcdefgh"; 100]).to_string();
        let out = cut_json(&full, 300).unwrap();
        let v: J = serde_json::from_str(&out).unwrap();
        assert!(
            out.chars().count() <= 300 && v.as_array().unwrap().last().unwrap()["cut"].is_object(),
            "{out}"
        );
        assert_eq!(cut_json("plain text", 4), None);
        assert_eq!(cut_json("{not json", 4), None);
    }
}
