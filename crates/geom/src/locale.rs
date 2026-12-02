// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! UI locale codes shared by the assistant and the generator (one per folder of
//! `crates/ui/data/i18n`; a test of ddc-gen keeps the list equal to the folders).

pub const LOCALES: [&str; 45] = ["ar", "bg", "bn", "cs", "da", "de", "el", "en", "en-GB", "en-US", "es", "es-CL", "es-CO", "es-MX", "et", "fa", "fi", "fil", "fr", "he", "hi", "hr", "hu", "id", "it", "ja", "kk", "ko", "ky", "mn", "nl", "no", "pl", "pt", "pt-BR", "ro", "ru", "sv", "th", "tr", "uk", "ur", "uz", "vi", "zh"];

/// Every UI locale code.
pub fn locales() -> &'static [&'static str] {
    &LOCALES
}

/// The UI locale of a BCP-47 tag (`pt_BR`, `de-AT`, `iw`): the exact tag, then its language;
/// anything else is `en`.
pub fn locale(tag: &str) -> &'static str {
    let norm = tag.trim().split(['.', '@']).next().unwrap_or("").replace('_', "-");
    let hit = |c: &str| LOCALES.iter().copied().find(|l| l.eq_ignore_ascii_case(c));
    if let Some(l) = hit(&norm) {
        return l;
    }
    match norm.split('-').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "nb" | "nn" => "no",
        "tl" => "fil",
        "iw" => "he",
        p => hit(p).unwrap_or("en"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_region_tag_falls_back_to_its_language_and_unknown_to_en() {
        assert_eq!(super::locale("pt_BR"), "pt-BR");
        assert_eq!(super::locale("de-AT"), "de");
        assert_eq!(super::locale("nb"), "no");
        assert_eq!(super::locale("xx"), "en");
    }
}
