// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction helpers for the PDF writer: the paragraph direction from the first strong letter, a mark that
//! makes a mixed line read from the right, and the number isolates that keep dates and decimals whole.
//! Joining, ligatures, marks and glyph order come from `shape.rs` (rustybuzz and the Unicode bidi algorithm).
use std::borrow::Cow;

const LRI: char = '\u{2066}';
const PDI: char = '\u{2069}';

/// Directional marks, embeddings and isolates: never drawn, whoever put them in the text.
pub(super) fn bidi_control(c: char) -> bool {
    matches!(c as u32, 0x61C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069)
}

/// Puts a number that follows Arabic text (digits with `- . / : ,` between them: a date, a time, a decimal,
/// a range) into a left-to-right isolate. After an Arabic letter the bidi rules turn digits into Arabic numerals and
/// the separators between them into neutrals, which then read right to left: 2020-01-10 came out as 10-01-2020.
/// After Hebrew or Latin the standard rules keep a number whole, and its place in the line stays theirs.
pub(super) fn isolate_numbers(line: &str) -> String {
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

pub(super) fn has_rtl(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_follows_the_first_letter() {
        assert!(first_strong_is_rtl("123 \u{633}\u{644}\u{627}\u{645} abc"));
        assert!(!first_strong_is_rtl("A-101 \u{633}\u{644}\u{627}\u{645}"));
        assert!(!first_strong_is_rtl("1234"));
    }

    #[test]
    fn a_mixed_line_gets_a_mark_only_when_it_needs_one() {
        let marked = in_rtl("Brick 120 \u{645}");
        assert!(first_strong_is_rtl(&marked));
        assert!(matches!(in_rtl("Brick 120"), Cow::Borrowed(_)));
        assert!(matches!(in_rtl("\u{645} Brick"), Cow::Borrowed(_)));
    }
}
