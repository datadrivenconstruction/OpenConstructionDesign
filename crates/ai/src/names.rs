// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Names of levels, types, rooms, sheets and families as a person or a model means them: the
//! same name in another case (any script with case), with other spaces, with zero-width or bidi
//! marks, full-width letters, digits of another script, or the Persian forms of Arabic yeh and
//! kaf is the same name. Accents stay: `Etage` and `Étage` are two names.

/// Zeros of the digit runs a name may carry (Arabic-Indic, Persian, Devanagari, Bengali,
/// Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, Thai, Lao).
const ZEROS: [u32; 13] = [0x660, 0x6F0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xE50, 0xED0];

/// The comparison form of a name.
pub fn key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        let u = c as u32;
        if matches!(u, 0xAD | 0x61C | 0x640 | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF) {
            continue;
        }
        if c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        if u == 0x3099 {
            // a dakuten typed as its own mark joins the kana before it
            if let Some(p) = out.pop() {
                out.push(crate::toolset::voiced(p).unwrap_or(p));
            }
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        let r = match u {
            0x649 | 0x6CC => '\u{64A}',
            0x6A9 => '\u{643}',
            0x3C2 => '\u{3c3}',
            0xFF01..=0xFF5E => char::from_u32(u - 0xFEE0).unwrap_or(c),
            _ => match ZEROS.iter().find(|z| (**z..**z + 10).contains(&u)) {
                Some(z) => char::from(b'0' + (u - z) as u8),
                None => c,
            },
        };
        out.push(r);
    }
    out
}

/// Whether two names are the same name.
pub fn same(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_of_every_script_spaces_and_marks_do_not_make_a_new_name() {
        for (a, b) in [
            ("Level 1", "  level\u{a0}1 "),
            ("Ebene  Erdgeschoss", "ebene erdgeschoss"),
            ("\u{c9}tage 2", "\u{e9}tage 2"),
            ("\u{41d}\u{43e}\u{432}\u{44b}\u{439} \u{44d}\u{442}\u{430}\u{436}", "\u{43d}\u{43e}\u{432}\u{44b}\u{439}\u{3000}\u{44d}\u{442}\u{430}\u{436}"),
            ("\u{391}\u{3a1}\u{399}\u{3a3}", "\u{3b1}\u{3c1}\u{3b9}\u{3c2}"),
            ("\u{15e}ube", "\u{15f}ube"),
            ("\u{627}\u{644}\u{637}\u{627}\u{628}\u{642} 1", "\u{200f}\u{627}\u{644}\u{637}\u{627}\u{628}\u{642} \u{661}"),
            ("\u{627}\u{644}\u{62f}\u{648}\u{631} \u{627}\u{644}\u{623}\u{648}\u{644}", "\u{2067}\u{627}\u{644}\u{62f}\u{648}\u{631} \u{627}\u{644}\u{623}\u{648}\u{644}\u{2069}"),
            ("\u{6a9}\u{62a}\u{627}\u{628}\u{62e}\u{627}\u{646}\u{647}", "\u{643}\u{62a}\u{627}\u{628}\u{62e}\u{627}\u{646}\u{647}"),
            ("\u{62e}\u{627}\u{646}\u{6cc}", "\u{62e}\u{627}\u{646}\u{64a}"),
            ("\u{ff2c}\u{ff45}\u{ff56}\u{ff45}\u{ff4c}\u{ff11}", "level1"),
            ("1\u{968}\u{9e9}", "123"),
            ("\u{30d6}\u{30ed}\u{30c3}\u{30af}", "\u{30d5}\u{3099}\u{30ed}\u{30c3}\u{30af}"),
            ("\u{4e00}\u{5c42}", "\u{4e00}\u{5c42}\u{200b}"),
            ("\u{92e}\u{91c}\u{93c}\u{93f}", "\u{92e}\u{91c}\u{93c}\u{93f}"),
        ] {
            assert!(same(a, b), "{a:?} vs {b:?}: {:?} {:?}", key(a), key(b));
        }
    }

    #[test]
    fn other_names_stay_other() {
        for (a, b) in [("Level 1", "Level 2"), ("Etage", "\u{c9}tage"), ("A1", "A 1"), ("\u{4e00}\u{5c42}", "\u{4e8c}\u{5c42}"), ("", "x")] {
            assert!(!same(a, b), "{a:?} vs {b:?}");
        }
        assert_eq!(key("  \u{200f}  "), "");
    }
}
