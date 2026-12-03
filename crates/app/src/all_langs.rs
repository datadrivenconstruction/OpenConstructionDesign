// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A few default names in every shipped language, without loading 45 whole catalogs. They
//! recognise a name that was stored while the interface was in another language.

use std::sync::OnceLock;

macro_rules! bundles {
    (@ $file:literal $($code:literal)+) => {
        &[$(($code, include_str!(concat!("../../ui/data/i18n/", $code, "/", $file)))),+]
    };
    ($file:literal) => {
        bundles!(@ $file
            "ar" "bg" "bn" "cs" "da" "de" "el" "en" "en-GB" "en-US" "es" "es-CL" "es-CO" "es-MX" "et"
            "fa" "fi" "fil" "fr" "he" "hi" "hr" "hu" "id" "it" "ja" "kk" "ko" "ky" "mn"
            "nl" "no" "pl" "pt" "pt-BR" "ro" "ru" "sv" "th" "tr" "uk" "ur" "uz" "vi" "zh"
        )
    };
}

/// Locale code and text of one bundle file.
type Bundles = &'static [(&'static str, &'static str)];

static SEED: Bundles = bundles!("project_seed.json");
static TYPES: Bundles = bundles!("agent_draft_preview.json");

fn texts(files: Bundles, key: &str) -> Vec<String> {
    let parsed = files.iter().filter(|f| f.0 == "en" || f.0 == "ru").filter_map(|f| serde_json::from_str::<serde_json::Value>(f.1).ok());
    let mut v: Vec<String> = parsed.filter_map(|j| Some(j.get(key)?.as_str()?.to_string())).collect();
    v.sort();
    v.dedup();
    v
}

/// The name of the default level of a new project, in every language.
pub(crate) fn seed_levels() -> &'static [String] {
    static V: OnceLock<Vec<String>> = OnceLock::new();
    V.get_or_init(|| texts(SEED, "project_seed.seed_level"))
}

/// The word the default architectural column types start with, in every language.
pub(crate) fn column_words() -> &'static [String] {
    static V: OnceLock<Vec<String>> = OnceLock::new();
    V.get_or_init(|| texts(TYPES, "agent_draft.type.column"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::i18n::Lang;

    #[test]
    fn all_langs_lists_every_shipped_language() {
        let mut want: Vec<&str> = Lang::ALL.iter().map(|l| l.code()).collect();
        want.sort_unstable();
        for files in [SEED, TYPES] {
            let mut got: Vec<&str> = files.iter().map(|f| f.0).collect();
            got.sort_unstable();
            assert_eq!(got, want);
        }
        for l in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
            assert!(seed_levels().contains(&crate::tr_in(l, "project_seed.seed_level", &[])), "{l:?}");
            assert!(column_words().contains(&crate::tr_in(l, "agent_draft.type.column", &[])), "{l:?}");
        }
    }
}
