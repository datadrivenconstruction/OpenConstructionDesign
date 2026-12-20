// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Fonts for the characters Noto Sans (Latin, Greek, Cyrillic) lacks: the script subsets with their layout
//! tables, which the shaper needs (`assets/fonts/shaping/`, built by `tools/build_i18n_fonts.py shaping`;
//! Noto, SIL OFL 1.1, see THIRD_PARTY_LICENSES.txt).
//! A PDF embeds only the glyphs it uses, so a sheet in Arabic, Hebrew, Thai, Hindi, Bengali,
//! Chinese, Japanese or Korean comes out in letters, never as "?" or a box. The browser build
//! carries the small scripts only; its large CJK faces come from the folder of `cjk_fallback_fonts`.

use std::borrow::Cow;

const ARABIC: &[u8] = include_bytes!("../../assets/fonts/shaping/NotoSansArabic.ttf");
const HEBREW: &[u8] = include_bytes!("../../assets/fonts/shaping/NotoSansHebrew.ttf");
const THAI: &[u8] = include_bytes!("../../assets/fonts/shaping/NotoSansThai.ttf");
const DEVANAGARI: &[u8] = include_bytes!("../../assets/fonts/shaping/NotoSansDevanagari.ttf");
const BENGALI: &[u8] = include_bytes!("../../assets/fonts/shaping/NotoSansBengali.ttf");
#[cfg(not(target_arch = "wasm32"))]
const SC: &[u8] = include_bytes!("../../../ui/assets/fonts/i18n/NotoSansSC.ttf");
#[cfg(not(target_arch = "wasm32"))]
const JP: &[u8] = include_bytes!("../../../ui/assets/fonts/i18n/NotoSansJP.ttf");
#[cfg(not(target_arch = "wasm32"))]
const KR: &[u8] = include_bytes!("../../../ui/assets/fonts/i18n/NotoSansKR.ttf");

/// Place of the Chinese and Japanese faces in `candidates`: they share the han letters.
#[cfg(not(target_arch = "wasm32"))]
const SC_AT: usize = 5;
#[cfg(not(target_arch = "wasm32"))]
const JP_AT: usize = 6;

/// The faces of the scripts with letters of unequal width, first in `candidates`.
pub(crate) const SCRIPTS: [&[u8]; 5] = [ARABIC, HEBREW, THAI, DEVANAGARI, BENGALI];

/// Fallback faces in a fixed order (the index is a font's identity in a streamed document), then any
/// full faces a user placed for `cjk_fallback_fonts`.
pub(super) fn candidates() -> Vec<Cow<'static, [u8]>> {
    #[allow(unused_mut)]
    let mut v: Vec<Cow<'static, [u8]>> = SCRIPTS.map(Cow::Borrowed).to_vec();
    #[cfg(not(target_arch = "wasm32"))]
    v.extend([SC, JP, KR].map(Cow::Borrowed));
    v.extend(super::writer::cjk_fallback_fonts().into_iter().map(Cow::Owned));
    v
}

/// Hiragana and katakana: a text that has them is Japanese, so its han letters take the Japanese face.
pub(super) fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F)
}

/// The order in which `candidates` are asked for a character. Han letters exist in the Chinese and the
/// Japanese face with different shapes; Japanese comes first only when the text has kana.
pub(super) fn visit_order(n: usize, japanese: bool) -> Vec<usize> {
    let mut o: Vec<usize> = (0..n).collect();
    #[cfg(not(target_arch = "wasm32"))]
    if japanese && n > JP_AT {
        o.swap(SC_AT, JP_AT);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = japanese;
    o
}
