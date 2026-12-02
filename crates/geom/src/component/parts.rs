// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Built-in parts a family may nest by name; the part's text is copied in and stays editable.

use super::Family;

const PARTS: &str = include_str!("parts.ddcf");

pub fn sources() -> Vec<(&'static str, &'static str)> {
    PARTS
        .split("\n---\n")
        .filter_map(|s| {
            let s = s.trim();
            Some((s.lines().next()?.strip_prefix("family ")?.trim(), s))
        })
        .collect()
}

pub fn source(name: &str) -> Option<&'static str> {
    sources().into_iter().find(|p| p.0 == name).map(|p| p.1)
}

/// `text` with every part it nests but does not define added as a `begin ... end` block.
pub fn embed(text: &str) -> String {
    let mut out = text.to_string();
    let mut seen: Vec<String> = vec![];
    while let Err(e) = Family::parse(&out) {
        let msg = e.to_string();
        let Some(name) = msg.split_once("no nested family '").and_then(|(_, r)| r.split_once('\'')).map(|x| x.0) else {
            break;
        };
        let Some(def) = source(name).filter(|_| !seen.iter().any(|s| s == name)) else { break };
        out = format!("{}\nbegin\n{def}\nend\n", out.trim_end());
        seen.push(name.to_string());
    }
    out
}
