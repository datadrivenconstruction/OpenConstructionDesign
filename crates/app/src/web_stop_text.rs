// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Texts of the "editor stopped" notice in every language. They are part of the editor itself: after
//! a stop the catalog may be the thing that broke, and a language file may never have arrived.

use std::collections::BTreeMap;

use ddc_ui::i18n::Lang;

macro_rules! t {
    ($l:literal) => {
        ($l, include_str!(concat!("../../ui/data/i18n/", $l, "/web_stop.json")))
    };
}

static TEXTS: &[(&str, &str)] = &[
    t!("ar"),
    t!("bg"),
    t!("bn"),
    t!("cs"),
    t!("da"),
    t!("de"),
    t!("el"),
    t!("en"),
    t!("en-GB"),
    t!("en-US"),
    t!("es"),
    t!("es-CL"),
    t!("es-CO"),
    t!("es-MX"),
    t!("et"),
    t!("fa"),
    t!("fi"),
    t!("fil"),
    t!("fr"),
    t!("he"),
    t!("hi"),
    t!("hr"),
    t!("hu"),
    t!("id"),
    t!("it"),
    t!("ja"),
    t!("kk"),
    t!("ko"),
    t!("ky"),
    t!("mn"),
    t!("nl"),
    t!("no"),
    t!("pl"),
    t!("pt"),
    t!("pt-BR"),
    t!("ro"),
    t!("ru"),
    t!("sv"),
    t!("th"),
    t!("tr"),
    t!("uk"),
    t!("ur"),
    t!("uz"),
    t!("vi"),
    t!("zh"),
];

/// The text of `key` (`title`, `kept`, `lost`, `reload`, `memory`), English where `lang` has none.
pub fn text(lang: Lang, key: &str) -> String {
    let of = |code: &str| {
        let src = TEXTS.iter().find(|t| t.0 == code)?.1;
        serde_json::from_str::<BTreeMap<String, String>>(src).ok()?.remove(&format!("web_stop.{key}"))
    };
    of(lang.code()).or_else(|| of("en")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_speaks_every_language() {
        assert_eq!(TEXTS.len(), Lang::ALL.len());
        for l in Lang::ALL.iter().copied() {
            for key in ["title", "kept", "lost", "reload", "memory"] {
                let t = text(l, key);
                assert!(!t.is_empty(), "{} {key}", l.code());
                assert_eq!(t == text(Lang::En, key), l.code().starts_with("en"), "{} {key}: {t}", l.code());
            }
        }
        assert!(Lang::from_code("ar-EG").is_rtl() && text(Lang::from_code("ar-EG"), "title") != text(Lang::En, "title"));
    }
}
