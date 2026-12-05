// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Experiment switch for the design-check study: `DDC_AI_VARIANT=base|i1|i1i2|i5|i6|i7`
//! (ids may also be joined by `+` or `,`). Unset or `base`: the product as it is.

use std::sync::OnceLock;

fn raw() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| std::env::var("DDC_AI_VARIANT").unwrap_or_default().trim().to_lowercase())
}

/// The ids in a variant string: `i1i2` -> `i1`, `i2`.
pub fn ids(v: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for part in v.split(['+', ',', ' ']) {
        let mut cur = String::new();
        for ch in part.chars() {
            if ch == 'i' && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out.retain(|s| s.len() > 1 && s.starts_with('i'));
    out
}

/// Whether idea `id` (`i1`, `i2`, ...) is on in this process.
pub fn on(id: &str) -> bool {
    ids(raw()).iter().any(|x| x == id)
}

/// The variant name for ledgers: `base` when nothing is on.
pub fn name() -> String {
    let v = ids(raw());
    if v.is_empty() {
        "base".into()
    } else {
        v.concat()
    }
}

/// The order of design questions added to the prompt by idea `i5`.
pub const ORDER_LINE: &str = "- Work a building brief through the design questions in this order, and name each in your answer: 1 programme (rooms, areas, storeys), 2 levels and rooms with doors and windows, 3 vertical circulation (a stair room and a stair joining every pair of storeys), 4 daylight (windows of habitable rooms at least 1/8 of the floor), 5 structure (slabs, roof, frame), 6 services if asked, 7 checks: call `norms_check` and `run_checks`, fix what they find, then list what is still open.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_strings_split_into_ideas() {
        assert_eq!(ids("i1i2"), vec!["i1", "i2"]);
        assert_eq!(ids("i1+i6"), vec!["i1", "i6"]);
        assert_eq!(ids("base"), Vec::<String>::new());
        assert_eq!(ids(""), Vec::<String>::new());
        assert_eq!(ids("i7"), vec!["i7"]);
    }
}
