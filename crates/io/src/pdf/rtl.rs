// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Display shaping of right-to-left text for the PDF writer. A sheet text is drawn glyph by glyph
//! from left to right with no joining and no bidi, so logical text is turned into what can be drawn:
//! Arabic letters become their contextual presentation forms (ar, fa, ur), then the Unicode bidi
//! algorithm (UAX #9, `unicode-bidi`) orders the runs so digits and Latin words stay left to right.
//! Shaping and ordering are those of `crates/ui/src/rtl.rs` (same table, same code, checked by a
//! test); this file adds what a PDF needs: the way back from a drawn form to its letter, for text
//! extraction, and the paragraph direction from the first strong letter.
use std::borrow::Cow;

use super::rtl_table::{FORMS, LAM_ALEF};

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

/// Directional marks, embeddings and isolates: never drawn, whoever put them in the text.
fn bidi_control(c: char) -> bool {
    matches!(c as u32, 0x61C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069)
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
    out
}

fn has_rtl(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

fn is_shaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

/// Shapes and reorders `s` for drawing. Text without right-to-left letters is returned as is.
pub fn display_for(s: &str, base_rtl: bool) -> Cow<'_, str> {
    if !has_rtl(s) {
        return Cow::Borrowed(s);
    }
    // already shaped (a caller applied `display` earlier): reversing twice would undo it
    if is_shaped(s) {
        return Cow::Borrowed(s);
    }
    let shaped = shape_arabic(s);
    Cow::Owned(shaped.split('\n').map(|l| reorder_line(l, base_rtl)).collect::<Vec<_>>().join("\n"))
}

const RLM: char = '\u{200F}';

/// The paragraph direction of `s`: right to left when its first letter is Hebrew or Arabic script
/// or a right-to-left mark stands before it.
pub fn first_strong_is_rtl(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic() || *c == RLM)
        .is_some_and(|c| matches!(c as u32, 0x200F | 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// `s` as a line of a right-to-left document: one that mixes scripts and begins with a Latin word
/// gets a mark, so that it is ordered from the right too.
pub fn in_rtl(s: &str) -> Cow<'_, str> {
    if has_rtl(s) && !first_strong_is_rtl(s) {
        Cow::Owned(format!("{RLM}{s}"))
    } else {
        Cow::Borrowed(s)
    }
}

/// What a PDF draws for `s`: the text itself without right-to-left letters, else shaped and in visual order.
pub fn visual(s: &str) -> Cow<'_, str> {
    display_for(s, first_strong_is_rtl(s))
}

/// The logical letters behind a drawn presentation form (the lam-alef ligature gives two), `None` for
/// every other character. Used for the ToUnicode map, so copied text is the letters, not their shapes.
pub fn unshape(c: char) -> Option<String> {
    let u = c as u32;
    if let Some((base, _)) = FORMS.iter().find(|(_, f)| f.contains(&u)) {
        return Some(base.to_string());
    }
    LAM_ALEF
        .iter()
        .find(|(_, f)| f.contains(&u))
        .map(|(alef, _)| format!("\u{644}{alef}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(cps: &[u32]) -> String {
        cps.iter().filter_map(|c| char::from_u32(*c)).collect()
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
    fn direction_follows_the_first_letter() {
        assert!(first_strong_is_rtl("123 \u{633}\u{644}\u{627}\u{645} abc"));
        assert!(!first_strong_is_rtl("A-101 \u{633}\u{644}\u{627}\u{645}"));
        assert!(!first_strong_is_rtl("1234"));
    }

    #[test]
    fn plain_text_stays_and_arabic_is_shaped_and_reversed() {
        assert!(matches!(visual("Plan A-101"), Cow::Borrowed(_)));
        assert_eq!(visual("\u{633}\u{644}\u{627}\u{645} 42"), format!("42 {}", s(&[0xFEE1, 0xFEFC, 0xFEB3])));
    }

    #[test]
    fn a_mixed_line_of_a_right_to_left_document_is_ordered_from_the_right() {
        let line = "Brick 120 \u{645}";
        assert!(visual(line).starts_with("Brick"), "by itself it reads from the left");
        let marked = in_rtl(line);
        assert!(first_strong_is_rtl(&marked));
        assert_eq!(visual(&marked), format!("{} Brick 120", s(&[0xFEE1])));
        assert!(matches!(in_rtl("Brick 120"), Cow::Borrowed(_)));
        assert!(matches!(in_rtl("\u{645} Brick"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_drawn_form_leads_back_to_its_letter() {
        assert_eq!(unshape('\u{FE91}').as_deref(), Some("\u{628}"));
        assert_eq!(unshape('\u{FEFC}').as_deref(), Some("\u{644}\u{627}"));
        assert_eq!(unshape('a'), None);
        let word = "\u{645}\u{643}\u{62A}\u{628}";
        let back: String = shape_arabic(word).chars().filter_map(unshape).collect();
        assert_eq!(back, word);
    }

    /// The ui crate owns the original; a change there must be made here too.
    #[test]
    fn the_shaping_code_is_the_one_of_the_ui_crate() {
        let read = |p: &str| ddc_model::fs::read_to_string(format!("{}/{p}", env!("CARGO_MANIFEST_DIR"))).unwrap().replace("\r\n", "\n");
        let after = |t: String| t.split_once("// Generated by").map(|x| x.1.to_string()).unwrap();
        assert_eq!(after(read("../ui/src/rtl_table.rs")), after(read("src/pdf/rtl_table.rs")));
        let (ui, mine) = (read("../ui/src/rtl.rs"), read("src/pdf/rtl.rs"));
        for f in ["pub fn shape_arabic", "pub fn reorder_line", "fn join_of", "fn mirror", "fn is_mark"] {
            let body = |t: &str| {
                let i = t.find(f).unwrap_or_else(|| panic!("{f} missing"));
                let rest = &t[i..];
                rest[..rest.find("\n}\n").unwrap()].to_string()
            };
            assert_eq!(body(&ui), body(&mine), "{f} differs from crates/ui/src/rtl.rs");
        }
    }
}
