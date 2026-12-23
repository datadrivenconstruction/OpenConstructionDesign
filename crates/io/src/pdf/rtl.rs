// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction helpers for the PDF writer: the paragraph direction from the first strong letter, a mark that
//! makes a mixed line read from the right, and the number isolates that keep dates and decimals whole.
//! Joining, ligatures, marks and glyph order come from `shape.rs` (harfrust and the Unicode bidi algorithm).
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

    /// Contours in font units: outlines are compared, so the numbering of a font subset does not matter.
    #[derive(Default)]
    struct Contours(Vec<Vec<[f32; 2]>>);

    impl ttf_parser::OutlineBuilder for Contours {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push(vec![[x, y]]);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.last_mut().unwrap().push([x, y]);
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.last_mut().unwrap().extend([[x1, y1], [x, y]]);
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.last_mut().unwrap().extend([[x1, y1], [x2, y2], [x, y]]);
        }
        fn close(&mut self) {}
    }

    fn contours(face: &ttf_parser::Face, gid: u16, at: [f32; 2]) -> Vec<Vec<[f32; 2]>> {
        let mut c = Contours::default();
        face.outline_glyph(ttf_parser::GlyphId(gid), &mut c);
        for p in c.0.iter_mut().flatten() {
            *p = [p[0] + at[0], p[1] + at[1]];
        }
        c.0
    }

    /// The contours an exported PDF draws for `text`: its glyph ids and positions, with the font files in it.
    fn drawn(text: &str) -> Vec<Vec<[f32; 2]>> {
        use crate::pdf::tests::{exported_text, hex16, streams, text_sheet};
        let e = exported_text(text);
        assert_eq!(e.texts, [text], "copied text");
        let st = streams(&crate::pdf::export_pdf(&[text_sheet(text)]).unwrap());
        let fonts: Vec<ttf_parser::Face> = st.iter().filter_map(|s| ttf_parser::Face::parse(s, 0).ok()).collect();
        let page = st.iter().map(|s| String::from_utf8_lossy(s)).find(|s| s.contains(" Tj")).unwrap();
        let toks: Vec<&str> = page.split_ascii_whitespace().collect();
        let val = |i: usize| toks[i].parse::<f32>().unwrap();
        let (mut font, mut size, mut out) = (0, 1.0, Vec::new());
        let mut pos = [0.0; 2];
        for (i, t) in toks.iter().enumerate() {
            match *t {
                "Tf" => {
                    font = toks[i - 2].strip_prefix("/F").unwrap().parse::<usize>().unwrap() - 1;
                    size = val(i - 1);
                }
                "Tm" => pos = [val(i - 2), val(i - 1)],
                "Tj" => {
                    let gids = hex16(toks[i - 1].trim_matches(&['<', '>'][..]));
                    assert_eq!(gids.len(), 1, "a shaped glyph is placed by itself");
                    assert_ne!(gids[0], 0, "a letter without a glyph");
                    let em = fonts[font].units_per_em() as f32 / size;
                    // text_sheet puts the text at 10, 10
                    out.extend(contours(&fonts[font], gids[0], [(pos[0] - 10.0) * em, (pos[1] - 10.0) * em]));
                }
                _ => {}
            }
        }
        out
    }

    /// The contours of presentation forms (U+FB50.., U+FE70..) set side by side from the left, as the
    /// font's own character map has them: an answer that does not pass through the shaper.
    fn forms(from_left: &[char]) -> Vec<Vec<[f32; 2]>> {
        let face = ttf_parser::Face::parse(crate::pdf::SCRIPTS[0], 0).unwrap();
        let (mut pen, mut out) = (0.0, Vec::new());
        for &c in from_left {
            let g = face.glyph_index(c).unwrap_or_else(|| panic!("U+{:04X} is not in the font", c as u32));
            out.extend(contours(&face, g.0, [pen, 0.0]));
            pen += face.glyph_hor_advance(g).unwrap() as f32;
        }
        out
    }

    fn same(a: &[Vec<[f32; 2]>], b: &[Vec<[f32; 2]>]) -> bool {
        let near = |p: &[f32; 2], q: &[f32; 2]| (p[0] - q[0]).abs() < 1.0 && (p[1] - q[1]).abs() < 1.0;
        let eq = |x: &Vec<[f32; 2]>, y: &Vec<[f32; 2]>| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| near(p, q));
        a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| eq(x, y))) && b.iter().all(|y| a.iter().any(|x| eq(x, y)))
    }

    #[test]
    fn marks_do_not_break_joining() {
        // beh + fatha + lam: beh is initial through the mark, lam is final
        let mut d = drawn("\u{628}\u{64E}\u{644}");
        let letters = forms(&['\u{FEDE}', '\u{FE91}']);
        let fatha = forms(&['\u{64E}']);
        let shape = |c: &Vec<[f32; 2]>| c.iter().map(|p| [p[0] - c[0][0], p[1] - c[0][1]]).collect::<Vec<_>>();
        let at = d.iter().position(|c| same(&[shape(c)], &[shape(&fatha[0])])).expect("the fatha is drawn");
        let mark = d.remove(at);
        assert!(same(&d, &letters), "{d:?}\n{letters:?}");
        // the mark stands over the beh, which is right of the lam
        let lam = forms(&['\u{FEDE}']).iter().flatten().map(|p| p[0]).fold(f32::MIN, f32::max);
        assert!(mark.iter().map(|p| p[0]).sum::<f32>() / mark.len() as f32 > lam, "{mark:?}, lam ends at {lam}");
    }

    #[test]
    fn persian_and_urdu_letters_join() {
        // gaf + Farsi yeh: initial and final
        assert!(same(&drawn("\u{6AF}\u{6CC}"), &forms(&['\u{FBFD}', '\u{FB94}'])));
        // noon + yeh barree, which joins only to the right: initial and final
        assert!(same(&drawn("\u{646}\u{6D2}"), &forms(&['\u{FBAF}', '\u{FEE7}'])));
    }

    #[test]
    fn zwnj_breaks_and_zwj_forces_joining() {
        assert!(same(&drawn("\u{628}\u{200C}\u{628}"), &forms(&['\u{FE8F}', '\u{FE8F}'])));
        assert!(same(&drawn("\u{628}\u{200D}"), &forms(&['\u{FE91}'])));
        // without a joiner the pair joins, so the forms above are not what any input gives
        assert!(same(&drawn("\u{628}\u{628}"), &forms(&['\u{FE90}', '\u{FE91}'])));
    }
}
