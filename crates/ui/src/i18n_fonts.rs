// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Fallback fonts for scripts DDC Sans does not cover (Noto, SIL OFL 1.1; assets/fonts/i18n/, built by
//! tools/build_i18n_fonts.py). They join egui's font lists only while the interface language needs
//! them, or once a text on screen has letters no loaded face draws (`miss`), so a Latin or
//! Cyrillic session carries just the symbol, math, block and emoji faces.
use crate::i18n::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    Arabic,
    Hebrew,
    Devanagari,
    Bengali,
    Thai,
    /// Vietnamese and Uzbek letters outside DDC Sans.
    LatinVi,
    ChineseSc,
    Japanese,
    Korean,
    /// Check marks, ballot boxes, geometric shapes, misc symbols, dingbats; always loaded.
    Symbols,
    /// Arrows, math operators and technical signs; always loaded.
    Math,
    /// Box drawing and block elements (the text caret); always loaded.
    Blocks,
    /// Monochrome emoji in user text; the browser build fetches it for the first one on screen.
    Emoji,
    /// The few emoji the interface itself draws; the browser build carries them in place of `Emoji`.
    Marks,
    /// Letters of the language names, so the language list reads in every language; always loaded.
    Names,
}

impl Script {
    pub const ALL: [Script; 15] = [
        Script::Arabic,
        Script::Hebrew,
        Script::Devanagari,
        Script::Bengali,
        Script::Thai,
        Script::LatinVi,
        Script::ChineseSc,
        Script::Japanese,
        Script::Korean,
        Script::Symbols,
        Script::Math,
        Script::Blocks,
        Script::Emoji,
        Script::Marks,
        Script::Names,
    ];

    /// egui font name.
    pub fn name(self) -> &'static str {
        match self {
            Script::Arabic => "ddc.i18n.arabic",
            Script::Hebrew => "ddc.i18n.hebrew",
            Script::Devanagari => "ddc.i18n.devanagari",
            Script::Bengali => "ddc.i18n.bengali",
            Script::Thai => "ddc.i18n.thai",
            Script::LatinVi => "ddc.i18n.latin-vi",
            Script::ChineseSc => "ddc.i18n.cjk-sc",
            Script::Japanese => "ddc.i18n.cjk-jp",
            Script::Korean => "ddc.i18n.cjk-kr",
            Script::Symbols => "ddc.i18n.symbols",
            Script::Math => "ddc.i18n.math",
            Script::Blocks => "ddc.i18n.blocks",
            Script::Emoji => "ddc.i18n.emoji",
            Script::Marks => "ddc.i18n.marks",
            Script::Names => "ddc.i18n.names",
        }
    }

    /// File under `assets/fonts/i18n/` (and under `fonts/` in the browser bundle).
    pub fn file(self) -> &'static str {
        match self {
            Script::Arabic => "NotoSansArabic.ttf",
            Script::Hebrew => "NotoSansHebrew.ttf",
            Script::Devanagari => "NotoSansDevanagari.ttf",
            Script::Bengali => "NotoSansBengali.ttf",
            Script::Thai => "NotoSansThai.ttf",
            Script::LatinVi => "NotoSansLatinVi.ttf",
            Script::ChineseSc => "NotoSansSC.ttf",
            Script::Japanese => "NotoSansJP.ttf",
            Script::Korean => "NotoSansKR.ttf",
            Script::Symbols => "NotoSansSymbols2.ttf",
            Script::Math => "NotoSansMath.ttf",
            Script::Blocks => "NotoSansMono.ttf",
            Script::Emoji => "NotoEmoji.ttf",
            Script::Marks => "NotoEmojiMarks.ttf",
            Script::Names => "NotoLanguageNames.ttf",
        }
    }

    /// Loaded in every language; the browser build carries only these inside.
    pub fn always(self) -> bool {
        always(cfg!(feature = "external-assets")).contains(&self)
    }

    /// Nothing more to wait for: the bytes are in, or the browser build could not fetch them.
    fn settled(self) -> bool {
        self.failed() || self.bytes().is_some()
    }

    fn failed(self) -> bool {
        #[cfg(feature = "external-assets")]
        let failed = !self.always() && crate::assets::failed(&crate::assets::font_path(self.file()));
        #[cfg(not(feature = "external-assets"))]
        let failed = false;
        failed
    }

    /// Font bytes; `None` while the browser build still waits for the bundle file.
    pub fn bytes(self) -> Option<&'static [u8]> {
        #[cfg(feature = "external-assets")]
        if !self.always() {
            return crate::assets::get(&crate::assets::font_path(self.file()));
        }
        Some(self.embedded())
    }

    #[cfg(not(feature = "external-assets"))]
    fn embedded(self) -> &'static [u8] {
        match self {
            Script::Arabic => include_bytes!("../assets/fonts/i18n/NotoSansArabic.ttf"),
            Script::Hebrew => include_bytes!("../assets/fonts/i18n/NotoSansHebrew.ttf"),
            Script::Devanagari => include_bytes!("../assets/fonts/i18n/NotoSansDevanagari.ttf"),
            Script::Bengali => include_bytes!("../assets/fonts/i18n/NotoSansBengali.ttf"),
            Script::Thai => include_bytes!("../assets/fonts/i18n/NotoSansThai.ttf"),
            Script::LatinVi => include_bytes!("../assets/fonts/i18n/NotoSansLatinVi.ttf"),
            Script::ChineseSc => include_bytes!("../assets/fonts/i18n/NotoSansSC.ttf"),
            Script::Japanese => include_bytes!("../assets/fonts/i18n/NotoSansJP.ttf"),
            Script::Korean => include_bytes!("../assets/fonts/i18n/NotoSansKR.ttf"),
            Script::Symbols => include_bytes!("../assets/fonts/i18n/NotoSansSymbols2.ttf"),
            Script::Math => include_bytes!("../assets/fonts/i18n/NotoSansMath.ttf"),
            Script::Blocks => include_bytes!("../assets/fonts/i18n/NotoSansMono.ttf"),
            Script::Emoji => include_bytes!("../assets/fonts/i18n/NotoEmoji.ttf"),
            Script::Marks => include_bytes!("../assets/fonts/i18n/NotoEmojiMarks.ttf"),
            Script::Names => include_bytes!("../assets/fonts/i18n/NotoLanguageNames.ttf"),
        }
    }

    #[cfg(feature = "external-assets")]
    fn embedded(self) -> &'static [u8] {
        match self {
            Script::Symbols => include_bytes!("../assets/fonts/i18n/NotoSansSymbols2.ttf"),
            Script::Math => include_bytes!("../assets/fonts/i18n/NotoSansMath.ttf"),
            Script::Blocks => include_bytes!("../assets/fonts/i18n/NotoSansMono.ttf"),
            Script::Marks => include_bytes!("../assets/fonts/i18n/NotoEmojiMarks.ttf"),
            Script::Names => include_bytes!("../assets/fonts/i18n/NotoLanguageNames.ttf"),
            _ => &[],
        }
    }
}

/// Faces of every language; `web`: the emoji face (half a megabyte packed) stays outside.
fn always(web: bool) -> [Script; 5] {
    let emoji = if web { Script::Marks } else { Script::Emoji };
    [Script::Symbols, Script::Math, Script::Blocks, emoji, Script::Names]
}

/// Scripts the interface in `lang` needs beyond DDC Sans.
pub fn scripts_for(lang: Lang) -> Vec<Script> {
    let mut v = match lang {
        Lang::Ar | Lang::Fa | Lang::Ur => vec![Script::Arabic],
        Lang::He => vec![Script::Hebrew],
        Lang::Hi => vec![Script::Devanagari],
        Lang::Bn => vec![Script::Bengali],
        Lang::Th => vec![Script::Thai],
        Lang::Vi | Lang::Uz => vec![Script::LatinVi],
        Lang::Zh => vec![Script::ChineseSc],
        Lang::Ja => vec![Script::Japanese],
        Lang::Ko => vec![Script::Korean],
        _ => vec![],
    };
    v.extend(always(cfg!(feature = "external-assets")));
    // once here it belongs to every font set, those of offscreen pictures included
    #[cfg(feature = "external-assets")]
    if crate::assets::has(&crate::assets::font_path(Script::Emoji.file())) {
        v.push(Script::Emoji);
    }
    v
}

/// Identity of the font set for `lang`; equal values need no font reinstall.
/// A face arriving later (browser build) changes the key, so the set is reinstalled with it.
pub fn set_key(lang: Lang) -> u16 {
    scripts_for(lang).into_iter().filter(|s| s.bytes().is_some()).fold(0, |m, s| m | bit(s))
}

fn bit(s: Script) -> u16 {
    1 << Script::ALL.iter().position(|x| *x == s).unwrap_or(0)
}

/// Faces that may draw a letter or an emoji DDC Sans lacks, best first; empty for other characters.
fn faces_of(c: char) -> &'static [Script] {
    match c as u32 {
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => &[Script::Hebrew],
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC => &[Script::Arabic],
        0x0900..=0x097F => &[Script::Devanagari],
        0x0980..=0x09FF => &[Script::Bengali],
        0x0E00..=0x0E7F => &[Script::Thai],
        0x01A0..=0x01B0 | 0x02BB..=0x02BC | 0x1EA0..=0x1EF9 => &[Script::LatinVi],
        0x3040..=0x30FF | 0x31F0..=0x31FF => &[Script::Japanese],
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7A3 => &[Script::Korean],
        0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF => {
            &[Script::ChineseSc, Script::Japanese, Script::Korean]
        }
        0x2139 | 0x2300..=0x23FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x3297 | 0x3299 | 0x1F000..=0x1FAFF => &[Script::Emoji],
        _ => &[],
    }
}

/// True for a letter that may need a face the interface language does not load.
pub(crate) fn foreign(c: char) -> bool {
    !faces_of(c).is_empty()
}

fn extra_id() -> egui::Id {
    egui::Id::new("ddc.fonts.extra")
}

/// Faces texts on screen asked for so far.
pub(crate) fn extra(ctx: &egui::Context) -> u16 {
    ctx.data(|d| d.get_temp(extra_id())).unwrap_or(0)
}

fn replaced_id() -> egui::Id {
    egui::Id::new("ddc.fonts.replaced")
}

/// A new set was given to egui: this pass still draws with the one before.
pub(crate) fn replaced(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(replaced_id(), pass));
}

/// Takes the letters drawn in a pass; those no loaded face has add their face, which
/// `theme::install_fonts_for` installs at the next pass.
pub(crate) fn miss(ctx: &egui::Context, drawn: &std::collections::BTreeSet<char>) {
    if ctx.data(|d| d.get_temp::<u64>(replaced_id())) == Some(ctx.cumulative_pass_nr()) {
        return;
    }
    if drawn.is_empty() {
        note(ctx, Faces::Ready);
        return;
    }
    let had = extra(ctx);
    let id = crate::typo::font(crate::typo::Role::Body);
    let lost: Vec<char> = ctx.fonts(|f| drawn.iter().copied().filter(|c| !f.has_glyph(&id, *c)).collect());
    #[cfg(feature = "external-assets")]
    ask_again(ctx, &lost);
    let asked = scripts_for(crate::i18n::current()).into_iter().fold(had, |m, s| m | bit(s));
    let settled =
        Script::ALL.into_iter().filter(|s| asked & bit(*s) != 0 && s.settled()).fold(0, |m, s| m | bit(s));
    let want = wanted(lost.clone(), had, asked, settled);
    let failed = Script::ALL.into_iter().filter(|s| s.failed()).fold(0, |m, s| m | bit(s));
    note(ctx, state_of(&lost, (asked | want) & !settled, failed));
    if want != had {
        ctx.data_mut(|d| d.insert_temp(extra_id(), want));
        ctx.request_repaint();
    }
}

/// Whether every letter on screen has its face; a picture of the window is taken only when `Ready`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Faces {
    Ready,
    Loading,
    /// The page could not fetch a face, or it took too long: some letters show as boxes.
    Failed,
}

/// The longest a picture waits for a face.
const FACE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// A face that could not be fetched is asked for again this much later while its letters show.
#[cfg(feature = "external-assets")]
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 60 } else { 10_000 });

fn faces_id() -> egui::Id {
    egui::Id::new("ddc.fonts.faces")
}

fn note(ctx: &egui::Context, now: Faces) {
    let was = ctx.data(|d| d.get_temp::<(Faces, web_time::Instant)>(faces_id()));
    if was.map_or(Faces::Ready, |w| w.0) != now {
        ctx.data_mut(|d| d.insert_temp(faces_id(), (now, web_time::Instant::now())));
    }
}

/// The letters of the last pass.
pub fn faces(ctx: &egui::Context) -> Faces {
    match ctx.data(|d| d.get_temp::<(Faces, web_time::Instant)>(faces_id())) {
        Some((Faces::Loading, since)) if since.elapsed() > FACE_WAIT => Faces::Failed,
        Some((f, _)) => f,
        None => Faces::Ready,
    }
}

/// `coming`: faces on their way.
fn state_of(lost: &[char], coming: u16, failed: u16) -> Faces {
    let any = |mask: u16| lost.iter().any(|c| faces_of(*c).iter().any(|s| mask & bit(*s) != 0));
    match (any(coming), any(failed)) {
        (true, _) => Faces::Loading,
        (_, true) => Faces::Failed,
        _ => Faces::Ready,
    }
}

#[cfg(feature = "external-assets")]
fn ask_again(ctx: &egui::Context, lost: &[char]) {
    for s in Script::ALL.into_iter().filter(|s| lost.iter().any(|c| faces_of(*c).contains(s))) {
        let path = crate::assets::font_path(s.file());
        match crate::assets::failed_for(&path) {
            Some(t) if t >= ASK_AGAIN => {
                crate::assets::retry(&path);
                // this runs at the end of a pass; the page takes the request in the next one
                ctx.request_repaint();
            }
            Some(t) => ctx.request_repaint_after(ASK_AGAIN - t),
            None => {}
        }
    }
}

/// `had` plus the faces to add for the letters no loaded face draws. A letter whose face is still
/// on its way (browser build) waits for it: the next candidate, often megabytes, is asked for only
/// when that one has arrived without the letter, or could not be fetched (`settled`).
fn wanted(mut lost: Vec<char>, had: u16, asked: u16, settled: u16) -> u16 {
    // letters of one script first: kana brings the Japanese face, which then draws the ideographs too
    lost.sort_by_key(|c| faces_of(*c).len());
    lost.into_iter().fold(had, |m, c| {
        let faces = faces_of(c);
        if faces.iter().any(|s| (asked | m) & !settled & bit(*s) != 0) {
            return m;
        }
        faces.iter().find(|s| asked & bit(**s) == 0).map_or(m, |s| m | bit(*s))
    })
}

/// `set_key` with the faces of `extra` that have arrived.
pub(crate) fn full_key(lang: Lang, extra: u16) -> u16 {
    Script::ALL.into_iter().filter(|s| extra & bit(*s) != 0 && s.bytes().is_some()).fold(set_key(lang), |m, s| m | bit(s))
}

/// Appends the faces of `key` the set does not hold yet.
pub(crate) fn add_extra(fd: &mut egui::FontDefinitions, key: u16) {
    for s in Script::ALL.into_iter().filter(|s| key & bit(*s) != 0) {
        push(fd, s);
    }
}

/// Appends the fonts of `lang` to the end of every family, after the Latin faces. The toolkit's
/// default fonts are not built in (feature `default_fonts` off): these are the only fallbacks.
pub fn add_to(fd: &mut egui::FontDefinitions, lang: Lang) {
    for s in scripts_for(lang) {
        push(fd, s);
    }
}

fn push(fd: &mut egui::FontDefinitions, s: Script) {
    let Some(bytes) = s.bytes().filter(|_| !fd.font_data.contains_key(s.name())) else { return };
    fd.font_data.insert(s.name().to_owned(), std::sync::Arc::new(egui::FontData::from_static(bytes)));
    for list in fd.families.values_mut() {
        list.push(s.name().to_owned());
    }
}

// the browser build's faces arrive at run time (assets.rs); these check the embedded set
#[cfg(all(test, not(feature = "external-assets")))]
mod tests {
    use super::*;
    use crate::theme::{font_definitions_for_lang, UiFont, W_REGULAR};
    use egui::FontFamily;

    /// One typical string per locale: endonym, letters with diacritics, digits, UI punctuation, marks.
    fn sample(l: Lang) -> &'static str {
        match l.code() {
            "ar" => "العربية: مرحبا بالعالم ٠١٢٣ ✓ ✗ ﻻ",
            "fa" => "فارسی: سلام دنیا پچژگ ۱۲۳ ✓",
            "ur" => "اردو: ٹڈڑ ںے ھ ہ ی کھیل ✓",
            "he" => "עברית: שלום עולם ✓",
            "hi" => "हिन्दी: नमस्ते दुनिया ✓",
            "bn" => "বাংলা: হ্যালো বিশ্ব ✓",
            "th" => "ไทย: สวัสดีชาวโลก ✓",
            "zh" => "中文：你好，世界。文件 编辑 视图 ✓",
            "ja" => "日本語：こんにちは世界、ファイル 編集 表示 ✓",
            "ko" => "한국어: 안녕하세요 세계 파일 편집 ✓",
            "vi" => "Tiếng Việt: Xin chào thế giới ạảấầ ơư đ ✓",
            "uz" => "Oʻzbekcha: Gʻ gʻ oʻ ✓",
            "pl" => "Polski: Zażółć gęślą jaźń ✓",
            "cs" => "Čeština: Příliš žluťoučký kůň ✓",
            "tr" => "Türkçe: İıĞğŞş Çç Öö Üü ✓",
            "ro" => "Română: ăâîșț ĂÂÎȘȚ ţ ✓",
            "hu" => "Magyar: árvíztűrő tükörfúrógép ŐŰ ✓",
            "et" => "Eesti: õäöü šž ✓",
            "fi" | "sv" => "Suomi Svenska: åäö ÅÄÖ ✓",
            "da" | "no" => "Dansk Norsk: æøå ÆØÅ ✓",
            "hr" => "Hrvatski: čćžšđ ČĆŽŠĐ ✓",
            "de" => "Deutsch: äöüß ÄÖÜ ✓",
            "fr" => "Français: àâçéèêëîïôùûüÿœæ ✓",
            "es" | "es-CL" | "es-CO" | "es-MX" => "Español: ñ¿¡áéíóú ✓",
            "pt" | "pt-BR" => "Português: ãõçáâêô ✓",
            "it" => "Italiano: àèéìòù ✓",
            "nl" => "Nederlands: ëï ✓",
            "el" => "Ελληνικά: άέήίόύώ ΐΰ ς ✓",
            "bg" => crate::test_fx::fx("font_bg"),
            "ru" => crate::test_fx::fx("font_ru"),
            "uk" => crate::test_fx::fx("font_uk"),
            "kk" => crate::test_fx::fx("font_kk"),
            "ky" => crate::test_fx::fx("font_ky"),
            "mn" => crate::test_fx::fx("font_mn"),
            _ => "English Filipino Indonesia: “quoted” — … ’ → ✓ ✗ ☐",
        }
    }

    fn chars_of(v: &serde_json::Value, out: &mut String) {
        match v {
            serde_json::Value::String(s) => out.push_str(s),
            serde_json::Value::Array(a) => a.iter().for_each(|x| chars_of(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| chars_of(x, out)),
            _ => {}
        }
    }

    /// Characters of the translations already shipped for `lang`.
    fn shipped_text(lang: Lang) -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/i18n").join(lang.code());
        let mut out = String::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "json") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(e.path()).unwrap_or_default()) {
                    chars_of(&v, &mut out);
                }
            }
        }
        out
    }

    /// The mark of ordered Hebrew: egui gives it no width and looks up no glyph.
    fn unseen(c: char) -> bool {
        c == crate::rtl::ORDERED
    }

    fn covered(fd: &egui::FontDefinitions, family: &FontFamily, c: char) -> bool {
        fd.families[family].iter().any(|name| {
            let d = &fd.font_data[name];
            ttf_parser::Face::parse(&d.font, d.index).is_ok_and(|f| f.glyph_index(c).is_some())
        })
    }

    #[test]
    fn every_locale_sample_has_glyphs_in_its_font_chain() {
        for &l in Lang::ALL {
            let fd = font_definitions_for_lang(UiFont::Sans, l);
            let mut text = sample(l).to_owned();
            text.push_str(l.native_name());
            // what the shaping step emits for right-to-left locales
            if l.is_rtl() {
                text = crate::rtl::display_for(&text, true).into_owned();
            }
            for fam in [FontFamily::Proportional, crate::theme::family(crate::theme::W_REGULAR)] {
                let miss: Vec<char> = text
                    .chars()
                    .filter(|c| !c.is_whitespace() && !c.is_control() && !unseen(*c) && !covered(&fd, &fam, *c))
                    .collect();
                assert!(miss.is_empty(), "{} lacks glyphs for {miss:?}", l.code());
            }
        }
    }

    /// The language list shows every name in its own script, whatever the interface language is.
    #[test]
    fn every_language_name_can_be_read_in_every_language() {
        for &l in Lang::ALL {
            for face in [UiFont::Sans, UiFont::Plex] {
                let fd = font_definitions_for_lang(face, l);
                for &named in Lang::ALL {
                    let text = crate::rtl::display_for(named.native_name(), l.is_rtl()).into_owned();
                    for fam in fd.families.keys() {
                        let miss: Vec<char> =
                            text.chars().filter(|c| !c.is_whitespace() && !unseen(*c) && !covered(&fd, fam, *c)).collect();
                        assert!(miss.is_empty(), "{} list, {}: no glyph for {miss:?}", l.code(), named.code());
                    }
                }
            }
        }
    }

    #[test]
    fn shipped_translations_have_glyphs() {
        for &l in Lang::ALL {
            let fd = font_definitions_for_lang(UiFont::Sans, l);
            let text = shipped_text(l);
            let text = if l.is_rtl() { crate::rtl::display_for(&text, true).into_owned() } else { text };
            let mut miss: Vec<char> = text
                .chars()
                .filter(|c| !c.is_whitespace() && !c.is_control() && !unseen(*c) && !covered(&fd, &FontFamily::Proportional, *c))
                .collect();
            miss.sort_unstable();
            miss.dedup();
            assert!(miss.is_empty(), "{}: no glyph for {miss:?}", l.code());
        }
    }

    #[test]
    fn check_marks_resolve_for_every_locale() {
        for &l in Lang::ALL {
            let fd = font_definitions_for_lang(UiFont::Sans, l);
            for c in ['\u{2713}', '\u{2717}'] {
                assert!(covered(&fd, &FontFamily::Proportional, c), "{} {c}", l.code());
            }
        }
    }

    /// Warning, close, dropdown, swap, diameter, angle, text caret, lock.
    const UI_MARKS: [char; 8] = [
        '\u{26a0}', '\u{2715}', '\u{25be}', '\u{21c5}', '\u{2300}', '\u{2220}', '\u{258f}', '\u{1f512}',
    ];

    /// Symbols the interface draws as text, and emoji in user text, resolve without the toolkit's
    /// default fonts; only our own faces are registered.
    #[test]
    fn ui_symbols_resolve_from_our_own_fonts() {
        for &l in Lang::ALL {
            for face in UiFont::ALL {
                let fd = font_definitions_for_lang(face, l);
                for name in fd.font_data.keys() {
                    let ours = name.starts_with("ddc.") || name.starts_with(W_REGULAR);
                    assert!(ours, "{} {face:?}: {name}", l.code());
                }
                for c in UI_MARKS {
                    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                        let ok = covered(&fd, &fam, c);
                        assert!(ok, "{} {face:?} {fam:?} U+{:04X}", l.code(), c as u32);
                    }
                }
            }
        }
    }

    #[test]
    fn fonts_load_only_where_the_script_is_needed() {
        let has = |l: Lang, s: Script| font_definitions_for_lang(UiFont::Sans, l).font_data.contains_key(s.name());
        assert!(has(Lang::Ar, Script::Arabic) && has(Lang::Fa, Script::Arabic) && has(Lang::Ur, Script::Arabic));
        assert!(has(Lang::He, Script::Hebrew) && has(Lang::Ko, Script::Korean) && has(Lang::Ja, Script::Japanese));
        assert!(!has(Lang::De, Script::Arabic) && !has(Lang::Ru, Script::ChineseSc) && !has(Lang::En, Script::Thai));
        assert!(has(Lang::En, Script::Symbols));
        assert_eq!(set_key(Lang::De), set_key(Lang::Fr));
        assert_ne!(set_key(Lang::Ar), set_key(Lang::De));
    }

    /// Names people type in their own script read whatever the interface language is.
    #[test]
    fn a_text_in_another_script_brings_its_face() {
        let ctx = egui::Context::default();
        crate::rtl_pass::install(&ctx);
        let texts = ["عرض الباب", "רוחב", "चौड़ाई", "প্রস্থ", "ความกว้าง", "Chiều rộng", "宽度", "ドア 幅", "너비"];
        let id = crate::typo::font(crate::typo::Role::Body);
        let lost = |ctx: &egui::Context, t: &str| {
            ctx.fonts(|f| t.chars().filter(|c| foreign(*c) && !f.has_glyph(&id, *c)).collect::<String>())
        };
        let pass = |shown: &[&str]| {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                if crate::theme::install_fonts(ctx) {
                    egui::CentralPanel::default().show(ctx, |ui| shown.iter().for_each(|t| _ = ui.label(*t)));
                }
            });
        };
        (0..4).for_each(|_| pass(&["Width"]));
        assert_eq!(extra(&ctx), 0, "a Latin text loads nothing");
        (0..6).for_each(|_| pass(&texts));
        for t in texts {
            assert_eq!(lost(&ctx, t), "", "{t}");
        }
        let settled = extra(&ctx);
        (0..3).for_each(|_| pass(&texts));
        assert_eq!(extra(&ctx), settled, "the set comes to rest");
    }

    /// A menu with a name in another script stays open while the face of that script comes in.
    #[test]
    fn a_menu_stays_open_when_a_text_in_it_brings_a_face() {
        let ctx = egui::Context::default();
        crate::rtl_pass::install(&ctx);
        let mut menu = None;
        for frame in 0..10 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                if !crate::theme::install_fonts(ctx) {
                    return;
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ui.button("Menu");
                    let id = egui::Popup::default_response_id(&r);
                    if frame == 3 {
                        egui::Popup::open_id(ctx, id);
                    }
                    egui::Popup::menu(&r).show(|ui| ui.label("宽"));
                    menu = Some(id);
                });
            });
        }
        assert!(egui::Popup::is_id_open(&ctx, menu.unwrap()), "the menu closed");
        let id = crate::typo::font(crate::typo::Role::Body);
        assert!(ctx.fonts(|f| f.has_glyph(&id, '宽')), "its letter has no face");
        assert_eq!(extra(&ctx) & !bit(Script::ChineseSc), 0, "one letter brings one face");
    }

    /// The browser build fetches a face when asked: one ideograph must not bring three CJK files.
    #[test]
    fn a_face_on_its_way_is_waited_for_before_the_next_one() {
        let (sc, jp) = (bit(Script::ChineseSc), bit(Script::Japanese));
        assert_eq!(wanted(vec!['宽', '度'], 0, 0, 0), sc);
        assert_eq!(wanted(vec!['宽'], sc, sc, 0), sc, "Chinese face still on its way");
        assert_eq!(wanted(vec!['幅'], 0, jp, 0), 0, "the Japanese interface's face is on its way");
        assert_eq!(wanted(vec!['ア', '幅'], 0, 0, 0), jp, "kana names the face that has both");
        assert_eq!(wanted(vec!['幅'], sc, sc, sc), sc | jp, "arrived and lacks the letter: the next one");
        assert_eq!(wanted(vec!['幅'], 0, jp, jp), sc, "the Japanese face failed: the next one is not blocked");
    }

    /// The browser build: the emoji the interface draws are inside, any other one brings the full face.
    #[test]
    fn the_browser_build_carries_the_interface_emoji_and_fetches_the_rest() {
        assert!(always(false).contains(&Script::Emoji) && !always(false).contains(&Script::Marks));
        assert!(always(true).contains(&Script::Marks) && !always(true).contains(&Script::Emoji));
        let has = |s: Script, c: char| {
            let f = ttf_parser::Face::parse(s.embedded(), 0).unwrap();
            f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g))
        };
        let inside = |c: char| always(true).into_iter().any(|s| has(s, c).is_some());
        for c in UI_MARKS {
            assert!(inside(c), "U+{:04X}", c as u32);
        }
        for c in ['\u{1f512}', '\u{1f513}'] {
            assert_eq!(has(Script::Marks, c), has(Script::Emoji, c), "U+{:04X}", c as u32);
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for &l in Lang::ALL {
            let mut text = shipped_text(l);
            for e in std::fs::read_dir(root.join("data/help").join(l.code())).into_iter().flatten().flatten() {
                text.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
            }
            let lost: String = text
                .chars()
                .filter(|c| faces_of(*c) == [Script::Emoji] && has(Script::Emoji, *c).is_some() && !inside(*c))
                .collect();
            assert_eq!(lost, "", "{}: emoji of the interface texts belong in NotoEmojiMarks", l.code());
        }
        let escape = regex::Regex::new(r"\\u\{([0-9a-fA-F_]{4,6})\}").unwrap();
        // where the tests at the end of a file begin; a `mod x_tests;` line is not that
        let tests = regex::Regex::new(r"\n#\[cfg\((all\()?test\b[^\n]*\n(pub(\(crate\))? )?mod \w+ \{").unwrap();
        let (mut dirs, mut read) = (vec![root.join("..")], 0);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
                if p.is_dir() {
                    if !matches!(name.as_str(), "tests" | "target" | "data" | "benches" | "examples") {
                        dirs.push(p);
                    }
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("tests.rs") || name.starts_with("test") {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap_or_default().replace("\r\n", "\n");
                read += 1;
                let code = &src[..tests.find(&src).map_or(src.len(), |m| m.start())];
                for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
                    let written = escape.captures_iter(line).filter_map(|c| char::from_u32(u32::from_str_radix(&c[1].replace('_', ""), 16).ok()?));
                    for c in line.chars().chain(written) {
                        let lost = faces_of(c) == [Script::Emoji] && has(Script::Emoji, c).is_some() && !inside(c);
                        assert!(!lost, "{}: U+{:04X} belongs in NotoEmojiMarks: {line}", p.display(), c as u32);
                    }
                }
            }
        }
        assert!(read > 300, "only {read} sources");
        assert_eq!(wanted(vec!['\u{1f600}'], 0, 0, 0), bit(Script::Emoji));
        assert_eq!(wanted(vec!['\u{1f600}'], 0, bit(Script::Emoji), bit(Script::Emoji)), 0, "asked for once");
    }

    #[test]
    fn a_picture_waits_for_a_face_on_its_way_and_knows_a_lost_one() {
        let (e, sc, jp) = (bit(Script::Emoji), bit(Script::ChineseSc), bit(Script::Japanese));
        let smile = ['\u{1f600}'];
        assert_eq!(state_of(&[], e, e), Faces::Ready);
        assert_eq!(state_of(&smile, e, 0), Faces::Loading);
        assert_eq!(state_of(&smile, 0, e), Faces::Failed);
        assert_eq!(state_of(&smile, 0, sc), Faces::Ready, "no face has it: nothing to wait for");
        assert_eq!(state_of(&['幅'], jp, sc), Faces::Loading, "the next face may still bring it");
    }

    #[test]
    fn subsets_stay_small() {
        for s in [Script::ChineseSc, Script::Japanese, Script::Korean] {
            let n = s.bytes().map_or(0, <[u8]>::len);
            assert!(n <= 3 * 1024 * 1024, "{s:?} is {n} bytes");
        }
    }
}

#[cfg(all(test, feature = "external-assets"))]
mod web_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// An emoji typed offline: a box, asked for again a little later, drawn once its face is here.
    #[test]
    fn an_emoji_brings_its_face_and_a_failed_fetch_is_repeated() {
        let _turn = crate::assets::HOOK_TURN.lock().unwrap_or_else(|e| e.into_inner());
        let path = crate::assets::font_path(Script::Emoji.file());
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a = asked.clone();
        crate::assets::set_hook(move |p| a.lock().unwrap().push(p.to_owned()));
        let asks = || asked.lock().unwrap().iter().filter(|p| **p == path).count();
        let ctx = egui::Context::default();
        crate::rtl_pass::install(&ctx);
        let pass = |ctx: &egui::Context, t: &str| {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                if crate::theme::install_fonts(ctx) {
                    egui::CentralPanel::default().show(ctx, |ui| _ = ui.label(t));
                }
            });
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        let has = |ctx: &egui::Context| ctx.fonts(|f| f.has_glyph(&crate::typo::font(crate::typo::Role::Body), '\u{1f600}'));
        (0..4).for_each(|_| _ = pass(&ctx, "Width \u{1f512}"));
        assert_eq!((asks(), faces(&ctx)), (0, Faces::Ready), "the lock is inside");
        (0..4).for_each(|_| _ = pass(&ctx, "\u{1f600}"));
        assert_eq!((asks(), faces(&ctx)), (1, Faces::Loading));
        crate::assets::fail(&path);
        (0..3).for_each(|_| _ = pass(&ctx, "\u{1f600}"));
        assert_eq!((asks(), faces(&ctx)), (1, Faces::Failed), "not in every frame");
        std::thread::sleep(ASK_AGAIN * 2);
        let next = pass(&ctx, "\u{1f600}");
        assert_eq!((asks(), next), (2, std::time::Duration::ZERO), "an idle page draws once more to send the request");
        (0..3).for_each(|_| _ = pass(&ctx, "\u{1f600}"));
        assert_eq!((asks(), faces(&ctx)), (2, Faces::Loading));
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/i18n/NotoEmoji.ttf");
        crate::assets::add(&path, std::fs::read(file).unwrap());
        (0..3).for_each(|_| _ = pass(&ctx, "\u{1f600}"));
        assert!(has(&ctx) && faces(&ctx) == Faces::Ready);
        let other = egui::Context::default();
        (0..2).for_each(|_| _ = pass(&other, "Width"));
        assert!(has(&other), "a later font set has it from the start");
    }

    /// The semibold face comes from ddc-geom here: the same bytes as the desktop's.
    #[test]
    fn the_shared_semibold_is_the_interface_face() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/DDCSans-SemiBold.ttf");
        assert!(ddc_geom::component::SEMIBOLD == std::fs::read(file).unwrap());
    }
}
