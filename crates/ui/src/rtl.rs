// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Display shaping for right-to-left text: egui draws glyphs left to right, one per code point, with
//! no joining and no bidi. `display` turns logical text into what egui can draw: Arabic letters
//! replaced by their contextual presentation forms (ar, fa, ur), then the Unicode bidi algorithm
//! (UAX #9, `unicode-bidi`) reorders runs so digits and Latin words stay left to right.
//! Apply once, at draw time (`Theme::rich` does); never to text that is stored, compared or searched.
use std::borrow::Cow;

use crate::rtl_table::{FORMS, LAM_ALEF};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Join {
    /// Joins both neighbours (also ZWJ).
    Dual,
    /// Joins the previous letter only (alef, dal, waw, ...).
    Right,
    /// Combining mark: ignored when looking for neighbours.
    Trans,
    None,
}

fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6DC | 0x6DF..=0x6E4 | 0x6E7 | 0x6E8
        | 0x6EA..=0x6ED | 0x8D3..=0x8FF | 0x591..=0x5BD | 0x5BF | 0x5C1 | 0x5C2 | 0x5C4 | 0x5C5 | 0x5C7)
}

fn forms(c: char) -> Option<&'static [u32; 4]> {
    FORMS.binary_search_by_key(&c, |e| e.0).ok().map(|i| &FORMS[i].1)
}

fn join_of(c: char) -> Join {
    if c == '\u{200D}' {
        return Join::Dual;
    }
    if is_mark(c) {
        return Join::Trans;
    }
    match forms(c) {
        Some(f) if f[2] != 0 || f[3] != 0 => Join::Dual,
        Some(f) if f[1] != 0 => Join::Right,
        _ => Join::None,
    }
}

/// Replaces Arabic-script letters by the isolated/final/initial/medial presentation forms and joins
/// lam+alef into its ligature. Logical order is kept; ZWJ/ZWNJ are consumed.
pub fn shape_arabic(s: &str) -> String {
    let ch: Vec<char> = s.chars().collect();
    let kinds: Vec<Join> = ch.iter().map(|c| join_of(*c)).collect();
    let prev_joins = |i: usize| {
        kinds[..i].iter().rev().find(|k| **k != Join::Trans).is_some_and(|k| *k == Join::Dual)
    };
    let next_joins = |i: usize| {
        kinds[i + 1..].iter().find(|k| **k != Join::Trans).is_some_and(|k| matches!(k, Join::Dual | Join::Right))
    };
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        i += 1;
        if c == '\u{200C}' || c == '\u{200D}' {
            continue;
        }
        let Some(f) = forms(c) else {
            out.push(c);
            continue;
        };
        let pj = prev_joins(i - 1);
        if c == '\u{644}' {
            if let Some(l) = ch.get(i).and_then(|a| LAM_ALEF.iter().find(|e| e.0 == *a)) {
                let g = if pj { l.1[1] } else { l.1[0] };
                out.extend(char::from_u32(g));
                i += 1;
                continue;
            }
        }
        let nj = kinds[i - 1] == Join::Dual && next_joins(i - 1);
        // index: 0 isolated, 1 final, 2 initial, 3 medial
        let want = match (pj, nj) {
            (true, true) => 3,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 0,
        };
        let g = [f[want], f[if want == 3 { 1 } else { want }], f[0]].into_iter().find(|g| *g != 0);
        out.push(g.and_then(char::from_u32).unwrap_or(c));
    }
    out
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        '⟨' => '⟩',
        '⟩' => '⟨',
        c => c,
    }
}

const LRI: char = '\u{2066}';
const PDI: char = '\u{2069}';
const FSI: char = '\u{2068}';

/// Directional marks, embeddings and isolates: never drawn, whoever put them in the text.
fn bidi_control(c: char) -> bool {
    matches!(c as u32, 0x61C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069)
}

/// `s` as one unit for the bidi algorithm: a name from the person or the model inside a sentence
/// of the other direction keeps its own order and does not drag the punctuation around it.
/// Only meaningful where the text then goes through [`display`].
pub fn isolate(s: &str) -> String {
    let inner: String = s.chars().filter(|c| !bidi_control(*c)).collect();
    if inner.is_empty() {
        return inner;
    }
    format!("{FSI}{inner}{PDI}")
}

/// Puts a number that follows Arabic text (digits with `- . / : ,` between them: a date, a time, a decimal,
/// a range) into a left-to-right isolate. After an Arabic letter the bidi rules turn digits into Arabic numerals and
/// the separators between them into neutrals, which then read right to left: 2020-01-10 came out as 10-01-2020.
/// After Hebrew or Latin the standard rules keep a number whole, and its place in the line stays theirs.
fn isolate_numbers(line: &str) -> String {
    let cs: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 8);
    use unicode_bidi::{bidi_class, BidiClass};
    let (mut i, mut after_arabic) = (0, false);
    while i < cs.len() {
        if !cs[i].is_ascii_digit() || !after_arabic {
            match bidi_class(cs[i]) {
                BidiClass::AL => after_arabic = true,
                BidiClass::L | BidiClass::R => after_arabic = false,
                _ => {}
            }
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < cs.len() {
            let joins = matches!(cs[j], '-' | '.' | '/' | ':' | ',') && cs.get(j + 1).is_some_and(|c| c.is_ascii_digit());
            if cs[j].is_ascii_digit() || joins {
                j += 1;
            } else {
                break;
            }
        }
        out.push(LRI);
        out.extend(&cs[i..j]);
        out.push(PDI);
        i = j;
    }
    out
}

thread_local! {
    /// Hebrew lines and words as `reorder_line` wrote them. Arabic shows by its letter forms that it is
    /// ordered already; Hebrew looks the same either way, so the draw pass needs this memory.
    static VISUAL: std::cell::RefCell<(std::collections::HashSet<String>, std::collections::HashSet<String>)> = Default::default();
}

/// The Hebrew words of two letters and more in `s`, points and accents left out.
fn hebrew_words(s: &str) -> Vec<String> {
    let bare: String = s.chars().filter(|c| !matches!(*c as u32, 0x591..=0x5BD | 0x5BF..=0x5C7)).collect();
    bare.split(|c: char| !matches!(c as u32, 0x5D0..=0x5EA)).filter(|w| w.chars().count() > 1).map(str::to_owned).collect()
}

fn note_visual(out: &str) {
    let words = hebrew_words(out);
    if words.is_empty() {
        return;
    }
    VISUAL.with(|v| {
        let (lines, known) = &mut *v.borrow_mut();
        if known.len() > 50_000 || lines.len() > 50_000 {
            lines.clear();
            known.clear();
        }
        lines.insert(out.to_owned());
        // "no" and "to" are each other backwards and both common: a word alone proves nothing
        known.extend(words.into_iter().filter(|w| w != "לא" && w != "אל"));
    });
}

/// (Hebrew words in `s`, how many of them came out of `reorder_line`).
fn hebrew_seen(s: &str) -> (usize, usize) {
    let words = hebrew_words(s);
    let seen = VISUAL.with(|v| {
        let (lines, known) = &*v.borrow();
        if s.split('\n').all(|l| lines.contains(l)) {
            words.len()
        } else {
            words.iter().filter(|w| known.contains(*w)).count()
        }
    });
    (words.len(), seen)
}

/// Hebrew still in typing order: no more than half of its words are known to be ordered.
pub(crate) fn logical_hebrew(s: &str) -> bool {
    let (words, seen) = hebrew_seen(s);
    words > 0 && seen * 2 <= words
}

/// Hebrew that a caller has ordered already.
pub(crate) fn visual_hebrew(s: &str) -> bool {
    let (words, seen) = hebrew_seen(s);
    seen * 2 > words
}

/// Visual (left-to-right drawing) order of one line of logical text; `base_rtl` is the paragraph direction.
pub fn reorder_line(line: &str, base_rtl: bool) -> String {
    use unicode_bidi::{BidiInfo, Level};
    let level = if base_rtl { Level::rtl() } else { Level::ltr() };
    let isolated = isolate_numbers(line);
    let line = isolated.as_str();
    let info = BidiInfo::new(line, Some(level));
    let mut out = String::with_capacity(line.len());
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let seg = &line[run.clone()];
            if !levels[run.start].is_rtl() {
                out.extend(seg.chars().filter(|c| !bidi_control(*c)));
                continue;
            }
            // reverse clusters, not code points. A mark has no width and is drawn where the pen
            // stands, so it goes before its base letter: after it, it would land on the next letter.
            let mut clusters: Vec<(char, String)> = Vec::new();
            for c in seg.chars() {
                match clusters.last_mut() {
                    _ if bidi_control(c) => {}
                    Some(last) if is_mark(c) => last.1.push(c),
                    _ => clusters.push((mirror(c), String::new())),
                }
            }
            for (base, marks) in clusters.iter().rev() {
                out.push_str(marks);
                out.push(*base);
            }
        }
    }
    note_visual(&out);
    out
}

/// True when `s` has Hebrew or Arabic-script letters, i.e. needs `display`.
pub fn contains_rtl(s: &str) -> bool {
    has_rtl(s)
}

fn has_rtl(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

fn is_shaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

/// `s` as a left-to-right isolate inside right-to-left text when `rtl` and it has no
/// right-to-left letters itself (an English error in an Arabic sentence); else `s` unchanged.
/// `display_for` drops the marks again at draw time.
pub fn isolate_ltr_if(s: &str, rtl: bool) -> String {
    if rtl && !s.is_empty() && !has_rtl(s) {
        format!("{LRI}{s}{PDI}")
    } else {
        s.to_owned()
    }
}

/// Shapes and reorders `s` for drawing. Text without right-to-left letters is returned as is.
pub fn display_for(s: &str, base_rtl: bool) -> Cow<'_, str> {
    if !has_rtl(s) {
        // a wrapped line may hold one half of an isolate: its mark must not reach the screen
        if s.contains([LRI, PDI]) {
            return Cow::Owned(s.chars().filter(|c| !matches!(*c, LRI | PDI)).collect());
        }
        return Cow::Borrowed(s);
    }
    // already shaped (a caller applied `display` earlier): reversing twice would undo it
    if is_shaped(s) {
        return Cow::Borrowed(s);
    }
    // Hebrew has no shaped forms: every word ordered before means the whole line was
    let (words, seen) = hebrew_seen(s);
    if words > 0 && seen == words && !crate::rtl_pass::unshaped(s) {
        return Cow::Borrowed(s);
    }
    let shaped = shape_arabic(s);
    Cow::Owned(shaped.split('\n').map(|l| reorder_line(l, base_rtl)).collect::<Vec<_>>().join("\n"))
}

/// `display_for` in the direction of the interface language.
pub fn display(s: &str) -> Cow<'_, str> {
    display_for(s, crate::i18n::rtl())
}

/// Wraps logical `s` into lines no wider than `max` (measured on the displayed line by `width`), then
/// orders each line visually, joined by `\n`. For multi-line labels: wrapping already-reordered text
/// would cut the visual line, not the logical one, and scramble the reading order.
pub fn display_wrapped(s: &str, base_rtl: bool, max: f32, mut width: impl FnMut(&str) -> f32) -> String {
    let mut lines: Vec<String> = Vec::new();
    for para in s.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let cand = if cur.is_empty() { word.to_owned() } else { format!("{cur} {word}") };
            if !cur.is_empty() && width(&display_for(&cand, base_rtl)) > max {
                lines.push(std::mem::replace(&mut cur, word.to_owned()));
            } else {
                cur = cand;
            }
        }
        lines.push(cur);
    }
    lines.iter().map(|l| display_for(l, base_rtl).into_owned()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(cps: &[u32]) -> String {
        cps.iter().filter_map(|c| char::from_u32(*c)).collect()
    }

    /// Mixed Hebrew lines: letters turn, everything read left to right stays whole.
    #[test]
    fn mixed_hebrew_lines_keep_numbers_and_latin_whole() {
        assert_eq!(display_for("שלום עולם", true), "םלוע םולש");
        for (line, whole) in [
            ("שטח 12.5 m²", "12.5"),
            ("קובץ plan.ifc", "plan.ifc"),
            ("קיצור (Ctrl+K) לחיפוש", "Ctrl+K"),
            ("ראה https://example.com/a/b", "https://example.com/a/b"),
        ] {
            let shown = display_for(line, true);
            assert!(shown.contains(whole), "{line:?}: {shown:?}");
        }
        assert!(display_for("(שלום)", true) == "(םולש)", "brackets keep facing their word");
        assert_eq!(display_for("שלום\nעולם", true), "םולש\nםלוע", "lines keep their order");
    }

    #[test]
    fn hebrew_is_known_as_ordered_only_after_it_was_ordered() {
        assert!(logical_hebrew("תפריט ראשי"));
        let shown = display_for("תפריט ראשי", true).into_owned();
        assert!(visual_hebrew(&shown) && !logical_hebrew(&shown));
        assert!(logical_hebrew("תפריט ראשי"), "ordering a text does not mark its source");
        assert!(!logical_hebrew("Level 1"));
        let _ = display_for("אל תציג", true);
        assert!(logical_hebrew("לא"), "a word that reads as another backwards is not taken for ordered");
    }

    #[test]
    fn salam_takes_joined_forms() {
        // س initial, lam+alef final ligature, م isolated (alef does not join forward)
        assert_eq!(shape_arabic("سلام"), s(&[0xFEB3, 0xFEFC, 0xFEE1]));
        // no ligature: ب initial, ا final; ك medial between joiners
        assert_eq!(shape_arabic("باب"), s(&[0xFE91, 0xFE8E, 0xFE8F]));
        assert_eq!(shape_arabic("مكتب"), s(&[0xFEE3, 0xFEDC, 0xFE98, 0xFE90]));
    }

    #[test]
    fn a_foreign_reason_is_an_isolate_that_keeps_its_own_order() {
        let reason = "http status 400: API usage limit 5.00";
        assert_eq!(isolate_ltr_if(reason, false), reason);
        assert_eq!(isolate_ltr_if("", true), "");
        assert_eq!(isolate_ltr_if("خطأ", true), "خطأ");
        let line = format!("توقف الدور: {}", isolate_ltr_if(reason, true));
        let shown = display_for(&line, true);
        assert!(shown.contains(reason), "the reason reads left to right, whole: {shown}");
        assert!(!shown.contains(LRI) && !shown.contains(PDI), "no mark reaches the screen");
        // a wrapped line holding only one half of the isolate drops the mark too
        assert_eq!(display_for(&format!("limit 5.00{PDI}"), true), "limit 5.00");
    }

    #[test]
    fn single_letters_and_non_arabic_stay() {
        assert_eq!(shape_arabic("ب"), s(&[0xFE8F]));
        assert_eq!(shape_arabic("abc 123 ."), "abc 123 .");
    }

    #[test]
    fn lam_alef_is_one_ligature() {
        assert_eq!(shape_arabic("لا"), s(&[0xFEFB]));
        assert_eq!(shape_arabic("بلا"), s(&[0xFE91, 0xFEFC]));
    }

    #[test]
    fn marks_do_not_break_joining() {
        // ب + fatha + ل: ba is initial through the mark
        assert_eq!(shape_arabic("بَل"), s(&[0xFE91, 0x64E, 0xFEDE]));
    }

    /// A mark is drawn at the pen position and takes no width: it must come right before its base
    /// letter in drawing order, or it ends up on the neighbour.
    #[test]
    fn a_vowel_mark_is_drawn_on_its_own_letter() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        // beh + fatha, teh + damma, seen: logical order
        let logical = "\u{628}\u{64e}\u{62a}\u{64f}\u{633}";
        let shown = display_for(logical, true).into_owned();
        ctx.run(egui::RawInput::default(), |ctx| {
            let g = ctx.fonts(|f| f.layout_no_wrap(shown.clone(), egui::FontId::proportional(20.0), egui::Color32::WHITE));
            let gl = &g.rows[0].row.glyphs;
            for (k, x) in gl.iter().enumerate() {
                if is_mark(x.chr) {
                    let base = gl.get(k + 1).expect("a mark is followed by its letter");
                    assert!(!is_mark(base.chr) && (x.pos.x - base.pos.x).abs() < 0.01, "{shown:?}: mark {:?} at {} base {:?} at {}", x.chr, x.pos.x, base.chr, base.pos.x);
                }
            }
            assert_eq!(gl.iter().filter(|x| is_mark(x.chr)).count(), 2, "{shown:?}");
        });
    }

    #[test]
    fn persian_and_urdu_letters_join() {
        // گ (U+06AF) initial FB94, ی (U+06CC) final FBFD
        assert_eq!(shape_arabic("گی"), s(&[0xFB94, 0xFBFD]));
        // ے (U+06D2) is right-joining: final after ن
        assert_eq!(shape_arabic("نے"), s(&[0xFEE7, 0xFBAF]));
    }

    #[test]
    fn zwnj_breaks_and_zwj_forces_joining() {
        assert_eq!(shape_arabic("ب\u{200C}ب"), s(&[0xFE8F, 0xFE8F]));
        assert_eq!(shape_arabic("ب\u{200D}"), s(&[0xFE91]));
    }

    #[test]
    fn hebrew_is_reversed_without_shaping() {
        assert_eq!(reorder_line("שלום", true), "םולש");
    }

    #[test]
    fn numbers_and_latin_keep_left_to_right_inside_rtl() {
        let out = reorder_line("שלום 123 abc", true);
        // visual: abc, space, 123, space, reversed Hebrew
        assert_eq!(out, "abc 123 םולש");
        let out = reorder_line("abc שלום 12", false);
        // the number after a Hebrew word belongs to the right-to-left run but keeps its own digit order
        assert_eq!(out, "abc 12 םולש");
    }

    #[test]
    fn brackets_mirror_in_rtl_runs() {
        assert_eq!(reorder_line("(שלום)", true), "(םולש)");
        assert_eq!(reorder_line("א (ב)", true), "(ב) א");
    }

    #[test]
    fn display_orders_shaped_arabic_with_embedded_number() {
        let out = display_for("سلام 42", true);
        // number on the left, then the word reversed: meem, lam-alef, seen
        assert_eq!(out, format!("42 {}", s(&[0xFEE1, 0xFEFC, 0xFEB3])));
    }

    #[test]
    fn plain_and_already_shaped_text_is_untouched() {
        assert!(matches!(display_for("Open file", true), Cow::Borrowed(_)));
        let done = display_for("سلام", true).into_owned();
        assert_eq!(display_for(&done, true), done);
    }

    #[test]
    fn wrapping_cuts_the_logical_line() {
        // width = number of chars; three Hebrew words of 2 letters, max 5 -> two words per line
        let out = display_wrapped("אב גד הו", true, 5.0, |t| t.chars().count() as f32);
        assert_eq!(out, "דג בא\nוה");
    }

    #[test]
    fn a_date_or_time_after_arabic_text_keeps_its_order() {
        for n in ["2020-01-10", "12:30", "1,5", "3.25", "10/11/2026", "2020-01-10T09:00"] {
            let out = display_for(&format!("الاستحقاق: {n}"), true).into_owned();
            assert!(out.contains(n.split('T').next().unwrap()), "{n} stays whole and in order: {out}");
            assert!(!out.contains(LRI) && !out.contains(PDI), "no control characters are drawn");
        }
        let out = display_for("من 2020-01-10 إلى 2020-02-01", true).into_owned();
        assert!(out.contains("2020-01-10") && out.contains("2020-02-01"), "{out}");
        assert!(out.find("2020-02-01") < out.find("2020-01-10"), "the later reading position is on the left: {out}");
    }

    #[test]
    fn a_sign_or_text_around_digits_is_not_swallowed() {
        assert_eq!(isolate_numbers("ب-5 b"), format!("ب-{LRI}5{PDI} b"));
        assert_eq!(isolate_numbers("ب 5- x"), format!("ب {LRI}5{PDI}- x"));
        assert_eq!(isolate_numbers("ب x 5"), "ب x 5", "a Latin word between ends the Arabic context");
        assert_eq!(isolate_numbers("no digits"), "no digits");
    }
    #[test]
    fn an_isolated_name_keeps_its_order_and_no_control_is_drawn() {
        let ar = format!("أضفت {} في الطابق", isolate("Level 2"));
        let out = display_for(&ar, true).into_owned();
        assert!(out.contains("Level 2"), "{out}");
        assert!(!out.chars().any(bidi_control), "{out:?}");
        let en = format!("Added {}.", isolate("الطابق الأول"));
        let out = display_for(&en, false).into_owned();
        assert!(out.starts_with("Added ") && out.ends_with('.'), "{out}");
        assert!(!out.chars().any(bidi_control), "{out:?}");
        assert_eq!(isolate(""), "");
        assert_eq!(isolate("a\u{202e}b"), format!("{FSI}ab{PDI}"));
        // marks a person typed are used for the order and never drawn
        let out = display_for("ab\u{200f}\u{5d0}\u{5d1}", false).into_owned();
        assert!(!out.chars().any(bidi_control), "{out:?}");
    }
}
