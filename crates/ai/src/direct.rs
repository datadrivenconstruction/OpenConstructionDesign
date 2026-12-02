// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The direct Claude preset: the model maker's own `ContentBlocks` endpoint, its key header,
//! the version header the format requires, and the models it offers with their prices.

use crate::profile::{AuthKind, Profile, Protocol, ToolCalling};

pub const URL: &str = "https://api.anthropic.com/v1";
pub const KEY_HEADER: &str = "x-api-key";
pub const VERSION_HEADER: (&str, &str) = ("anthropic-version", "2023-06-01");

/// (id, input, output) in dollars per million tokens; the first is the default.
pub const MODELS: [(&str, f64, f64); 3] = [
    ("claude-sonnet-5-5", 2.0, 10.0),
    ("claude-haiku-5-5", 0.1, 0.5),
    ("claude-opus-5-5", 4.0, 20.0),
];

pub const DEFAULT_MODEL: &str = MODELS[0].0;

/// Room for a long plan in one answer; the reply streams, so a large cap costs nothing unused.
pub const MAX_OUTPUT: u32 = 32_000;

/// Prices of a model this preset knows, per million tokens (in, out).
pub fn prices(model: &str) -> Option<(f64, f64)> {
    MODELS.iter().find(|m| m.0 == model.trim()).map(|m| (m.1, m.2))
}

/// Fills `p` as the direct preset with `model` (the default when empty) and its prices.
pub fn apply(p: &mut Profile, model: &str) {
    let model = if model.trim().is_empty() { DEFAULT_MODEL } else { model.trim() };
    p.base_url = URL.to_string();
    p.protocol = Protocol::ContentBlocks;
    p.auth = AuthKind::Header { name: KEY_HEADER.to_string() };
    p.extra_headers.retain(|(k, _)| !k.eq_ignore_ascii_case(VERSION_HEADER.0));
    p.extra_headers.push((VERSION_HEADER.0.to_string(), VERSION_HEADER.1.to_string()));
    p.tool_calling = ToolCalling::Native;
    p.images = true;
    p.context_tokens = 1_000_000;
    p.max_output_tokens = MAX_OUTPUT;
    p.model = model.to_string();
    let pr = prices(model);
    p.price_in_per_mtok = pr.map(|x| x.0);
    p.price_out_per_mtok = pr.map(|x| x.1);
}

/// Cost in dollars of one or more requests (5-minute cache): writes at 1.25 times the input
/// price, reads at the model's own share of it (both are parts of `input`). Haiku's dearer
/// rate for prompts over 100K tokens is not applied, so its figure is a lower bound there.
pub fn cost(model: &str, input: u64, cache_read: u64, cache_write: u64, output: u64) -> Option<f64> {
    let (pi, po) = prices(model)?;
    let read = if model.contains("haiku") { 0.1 } else { 0.05 };
    let plain = input.saturating_sub(cache_read + cache_write) as f64;
    let inp = plain + cache_read as f64 * read + cache_write as f64 * 1.25;
    Some((inp * pi + output as f64 * po) / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_fills_the_messages_endpoint_with_key_and_version_headers() {
        let mut p = crate::profile::blank("a".into(), "n".into());
        apply(&mut p, "");
        assert_eq!((p.base_url.as_str(), p.model.as_str()), (URL, "claude-sonnet-5-5"));
        assert_eq!(p.protocol, Protocol::ContentBlocks);
        assert_eq!(p.auth, AuthKind::Header { name: "x-api-key".into() });
        assert_eq!(p.extra_headers, vec![("anthropic-version".to_string(), "2023-06-01".to_string())]);
        assert_eq!((p.price_in_per_mtok, p.price_out_per_mtok), (Some(2.0), Some(10.0)));
        assert_eq!(p.max_output_tokens, 32_000);
        apply(&mut p, "claude-haiku-5-5");
        assert_eq!(p.extra_headers.len(), 1, "the version header is not doubled");
        assert_eq!(p.price_in_per_mtok, Some(0.1));
    }

    #[test]
    fn cached_input_is_billed_at_its_own_rate() {
        let c = cost("claude-sonnet-5-5", 1_000_000, 500_000, 100_000, 0).unwrap();
        assert!((c - (0.4 * 2.0 + 0.025 * 2.0 + 0.125 * 2.0)).abs() < 1e-9, "{c}");
        assert_eq!(cost("other", 1, 0, 0, 1), None);
    }
}
