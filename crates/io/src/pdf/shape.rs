// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Text to glyphs for the PDF writer. The Unicode bidi algorithm (`unicode-bidi`) splits a line into
//! directional runs; a run of a script that needs it (Arabic, Hebrew, Indic, Thai, Khmer, ...) and every
//! right-to-left run is shaped with harfrust (the HarfBuzz port; joining, ligatures, conjuncts, matras, marks, mirroring);
//! other text is one nominal glyph per character, as before. The glyphs come out in drawing order.
use super::font::glyph_or_alike;
use super::rtl::{bidi_control, first_strong_is_rtl, has_rtl, isolate_numbers};

/// One glyph to draw.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Glyph {
    /// Index of the font: 0 the primary, k the k-th fallback.
    pub font: usize,
    pub gid: u16,
    /// Advance and offsets as fractions of the em.
    pub adv: f64,
    pub dx: f64,
    pub dy: f64,
    /// The letters this glyph stands for: several for a ligature or a conjunct, none for a glyph that
    /// completes the cluster of the one before (or after) it.
    pub text: String,
    /// Shaped by harfrust: placed by its own advance and offsets. Else a nominal glyph of `text`.
    pub shaped: bool,
}

/// Characters that are never drawn: controls and direction marks.
pub(crate) fn drawn(c: char) -> bool {
    !c.is_control() && !bidi_control(c)
}

/// Zero-width joiner and non-joiner, zero-width space, word joiner, byte order mark: kept for the shaper,
/// never drawn by nominal glyphs.
fn invisible(c: char) -> bool {
    matches!(c as u32, 0x200B..=0x200D | 0x2060 | 0xFEFF)
}

/// A character of a script that needs shaping.
fn complex(c: char) -> bool {
    matches!(c as u32,
        0x0590..=0x10FF | 0x1700..=0x1CFF | 0x200C | 0x200D | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether the text holds anything that is not drawn one glyph per character.
pub(crate) fn needs_shaping(s: &str) -> bool {
    has_rtl(s) || s.chars().any(complex)
}

/// The glyphs of `s` in drawing order. `faces` are the fonts, the primary first: a character takes the
/// first face that has its glyph.
pub(crate) fn layout(s: &str, faces: &[&[u8]]) -> Vec<Glyph> {
    let parsed: Vec<Option<ttf_parser::Face>> = faces.iter().map(|f| ttf_parser::Face::parse(f, 0).ok()).collect();
    let mut out = Vec::new();
    if !needs_shaping(s) {
        plain_run(s, &parsed, &mut out);
        return out;
    }
    let base_rtl = first_strong_is_rtl(s);
    for line in s.split('\n') {
        if !has_rtl(line) {
            run(line, false, faces, &parsed, &mut out);
            continue;
        }
        use unicode_bidi::{BidiInfo, Level};
        let isolated = isolate_numbers(line);
        let line = isolated.as_str();
        let info = BidiInfo::new(line, Some(if base_rtl { Level::rtl() } else { Level::ltr() }));
        for para in &info.paragraphs {
            let (levels, runs) = info.visual_runs(para, para.range.clone());
            for r in runs {
                let rtl = levels[r.start].is_rtl();
                run(&line[r], rtl, faces, &parsed, &mut out);
            }
        }
    }
    out
}

fn pick(c: char, prev: usize, parsed: &[Option<ttf_parser::Face>]) -> usize {
    // a joiner belongs to the letters around it, whatever the primary font draws for it
    if invisible(c) {
        return prev;
    }
    if let Some(k) = parsed.iter().position(|f| f.as_ref().is_some_and(|f| glyph_or_alike(f, c).is_some())) {
        return k;
    }
    if c.is_whitespace() {
        prev
    } else {
        0
    }
}

/// One directional run: nominal glyphs when it is left to right and plain, else shaped.
fn run(text: &str, rtl: bool, faces: &[&[u8]], parsed: &[Option<ttf_parser::Face>], out: &mut Vec<Glyph>) {
    let clean: String = text.chars().filter(|&c| !bidi_control(c) && !c.is_control()).collect();
    if clean.is_empty() {
        return;
    }
    if !rtl && !clean.chars().any(complex) {
        plain_run(&clean, parsed, out);
        return;
    }
    // sub-runs of one font, in logical order
    let mut subs: Vec<(usize, String)> = Vec::new();
    let mut prev = 0;
    for c in clean.chars() {
        let k = pick(c, prev, parsed);
        prev = k;
        match subs.last_mut() {
            Some((sk, t)) if *sk == k => t.push(c),
            _ => subs.push((k, c.to_string())),
        }
    }
    let mut shaped: Vec<Vec<Glyph>> = subs.iter().map(|(k, t)| shape_run(t, rtl, *k, faces[*k], parsed[*k].as_ref())).collect();
    if rtl {
        shaped.reverse();
    }
    out.extend(shaped.into_iter().flatten());
}

fn nominal(c: char, k: usize, face: Option<&ttf_parser::Face>) -> Glyph {
    let (gid, adv) = face.map_or((0, 0.0), |f| {
        let g = glyph_or_alike(f, c).unwrap_or(ttf_parser::GlyphId(0));
        let upem = f.units_per_em().max(1) as f64;
        (g.0, f.glyph_hor_advance(g).unwrap_or(0) as f64 / upem)
    });
    Glyph { font: k, gid, adv, dx: 0.0, dy: 0.0, text: c.to_string(), shaped: false }
}

fn plain_run(s: &str, parsed: &[Option<ttf_parser::Face>], out: &mut Vec<Glyph>) {
    let mut prev = 0;
    for c in s.chars().filter(|&c| drawn(c) && !invisible(c)) {
        let k = pick(c, prev, parsed);
        prev = k;
        out.push(nominal(c, k, parsed.get(k).and_then(|f| f.as_ref())));
    }
}

/// Shapes `text` (one font) and attaches to every glyph the letters of its cluster.
fn shape_run(
    text: &str,
    rtl: bool,
    font: usize,
    bytes: &[u8],
    parsed: Option<&ttf_parser::Face>,
) -> Vec<Glyph> {
    let Ok(font_ref) = harfrust::FontRef::from_index(bytes, 0) else {
        return text.chars().map(|c| nominal(c, font, parsed)).collect();
    };
    let data = harfrust::ShaperData::new(&font_ref);
    let shaper = data.shaper(&font_ref).build();
    let mut buf = harfrust::UnicodeBuffer::new();
    buf.push_str(text);
    buf.set_direction(if rtl { harfrust::Direction::RightToLeft } else { harfrust::Direction::LeftToRight });
    buf.guess_segment_properties();
    let g = shaper.shape(buf, harfrust::ShapeOptions::new());
    let upem = shaper.units_per_em().max(1) as f64;
    let (infos, pos) = (g.glyph_infos(), g.glyph_positions());
    let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let cluster_text = |c: usize| {
        let end = starts.iter().copied().find(|&s| s > c).unwrap_or(text.len());
        text.get(c..end).unwrap_or("").to_string()
    };
    let mut out: Vec<Glyph> = infos
        .iter()
        .zip(pos)
        .map(|(i, p)| Glyph {
            font,
            gid: i.glyph_id as u16,
            adv: p.x_advance as f64 / upem,
            dx: p.x_offset as f64 / upem,
            dy: p.y_offset as f64 / upem,
            text: String::new(),
            shaped: true,
        })
        .collect();
    // the letters go to the first glyph of a cluster in reading order
    let order: Vec<usize> = if rtl { (0..out.len()).rev().collect() } else { (0..out.len()).collect() };
    let mut seen = std::collections::BTreeSet::new();
    for i in order {
        let c = infos[i].cluster as usize;
        if seen.insert(c) {
            out[i].text = cluster_text(c);
        }
    }
    out
}

/// Width of `s` in ems with the fonts the PDF falls back to; a letter none of them has takes 1 em (CJK)
/// or 0.55 em.
pub(crate) fn width_em(s: &str, faces: &[&[u8]]) -> f64 {
    layout(s, faces)
        .iter()
        .map(|g| match g.text.chars().next() {
            Some(c) if g.gid == 0 => {
                if c as u32 >= 0x2E80 {
                    1.0
                } else {
                    0.55
                }
            }
            _ => g.adv,
        })
        .sum()
}

/// `width_em` with the fonts the PDF always has (Noto Sans and the script faces); layout code asks it
/// often, so answers are kept.
pub(crate) fn measured_em(s: &str) -> f64 {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static KEPT: RefCell<HashMap<String, f64>> = RefCell::new(HashMap::new());
    }
    if let Some(w) = KEPT.with(|k| k.borrow().get(s).copied()) {
        return w;
    }
    let faces: Vec<&[u8]> = std::iter::once(super::EMBEDDED_FONT).chain(super::SCRIPTS).collect();
    let w = width_em(s, &faces);
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() > 4096 {
            k.clear();
        }
        k.insert(s.to_string(), w);
    });
    w
}

/// Width in ems of `s` shaped straight by harfrust in one face: what tests compare layout against.
#[cfg(test)]
pub(crate) fn shaped_em(face: &[u8], s: &str) -> f64 {
    let font = harfrust::FontRef::from_index(face, 0).unwrap();
    let data = harfrust::ShaperData::new(&font);
    let shaper = data.shaper(&font).build();
    let mut buf = harfrust::UnicodeBuffer::new();
    buf.push_str(s);
    buf.guess_segment_properties();
    let g = shaper.shape(buf, harfrust::ShapeOptions::new());
    g.glyph_positions().iter().map(|p| p.x_advance as f64).sum::<f64>() / shaper.units_per_em() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{EMBEDDED_FONT, SCRIPTS};

    fn faces() -> Vec<&'static [u8]> {
        std::iter::once(EMBEDDED_FONT).chain(SCRIPTS).collect()
    }

    fn texts(s: &str) -> String {
        layout(s, &faces()).iter().map(|g| g.text.as_str()).collect()
    }

    const HINDI: &str = "\u{928}\u{915}\u{94D}\u{936}\u{93E}";

    #[test]
    fn latin_and_digits_are_one_nominal_glyph_per_letter() {
        let g = layout("Plan A-101", &faces());
        assert_eq!(g.len(), 10);
        assert!(g.iter().all(|g| !g.shaped && g.font == 0 && g.gid != 0));
    }

    #[test]
    fn a_hindi_conjunct_is_one_glyph_and_the_matra_is_placed() {
        // na + ka + virama + sha + aa: the conjunct k-sha is a glyph, not letters side by side
        let g = layout(HINDI, &faces());
        assert!(g.iter().all(|g| g.shaped && g.font == 4 && g.gid != 0), "{g:?}");
        assert!(g.len() < HINDI.chars().count(), "joined: {} glyphs for {} letters", g.len(), HINDI.chars().count());
        assert_eq!(texts(HINDI), HINDI);
    }

    #[test]
    fn the_short_i_matra_is_drawn_before_its_consonant() {
        // ki = ka + vowel sign i: the sign is a glyph left of the consonant, so the first glyph is the sign
        let g = layout("\u{915}\u{93F}", &faces());
        assert_eq!(g.len(), 2);
        assert_eq!(texts("\u{915}\u{93F}"), "\u{915}\u{93F}");
        let plain = layout("\u{915}", &faces());
        assert_ne!(g[0].gid, plain[0].gid);
    }

    #[test]
    fn arabic_letters_take_their_joined_forms() {
        let word = "\u{633}\u{644}\u{627}\u{645}";
        let g = layout(word, &faces());
        assert!(g.iter().all(|g| g.shaped && g.font == 1));
        assert_eq!(g.len(), 4);
        let isolated: Vec<u16> = word.chars().map(|c| layout(&c.to_string(), &faces())[0].gid).collect();
        let drawn: Vec<u16> = g.iter().rev().map(|g| g.gid).collect();
        assert_ne!(drawn[0], isolated[0], "the initial form differs from the isolated one");
        // drawn from the left: the last letter first
        assert_eq!(g[0].text, "\u{645}");
        // a letter with a dot is a base glyph and a dot glyph; the joined forms differ in the base
        let seq = |w: &str| layout(w, &faces()).iter().map(|g| g.gid).collect::<Vec<_>>();
        let (joined, alone) = (seq("\u{628}\u{628}\u{628}"), seq("\u{628}"));
        assert_eq!(joined.len(), 6);
        let bases = [joined[0], joined[2], joined[4]];
        assert!(bases[0] == bases[1] && bases[1] == bases[2], "dotless bases are shared");
        assert_ne!(joined[1], joined[3], "final and medial forms differ");
        assert_ne!(joined[3], joined[5], "medial and initial forms differ");
        assert_ne!(joined[3], alone[1], "medial differs from isolated");
    }

    #[test]
    fn lam_before_alef_takes_its_own_form() {
        // Noto Sans Arabic draws lam-alef with a dedicated lam (by GSUB contexts), not as the plain initial lam
        let lam_alef = layout("\u{644}\u{627}", &faces());
        let lam_beh = layout("\u{644}\u{628}", &faces());
        assert_eq!(lam_alef.len(), 2);
        let lam_of_alef = lam_alef.last().unwrap();
        let lam_of_beh = lam_beh.last().unwrap();
        assert_eq!(lam_of_alef.text, "\u{644}");
        assert_ne!(lam_of_alef.gid, lam_of_beh.gid);
        // and the pair copies back as its two letters
        assert_eq!(texts("\u{644}\u{627}"), "\u{627}\u{644}");
    }

    #[test]
    fn hebrew_is_reversed() {
        assert_eq!(texts("\u{5E9}\u{5DC}\u{5D5}\u{5DD}"), "\u{5DD}\u{5D5}\u{5DC}\u{5E9}");
    }

    #[test]
    fn numbers_and_latin_keep_left_to_right_inside_rtl() {
        assert_eq!(texts("\u{5E9}\u{5DC}\u{5D5}\u{5DD} 123 abc"), "abc 123 \u{5DD}\u{5D5}\u{5DC}\u{5E9}");
        assert_eq!(texts("abc \u{5E9}\u{5DC}\u{5D5}\u{5DD} 12"), "abc 12 \u{5DD}\u{5D5}\u{5DC}\u{5E9}");
    }

    #[test]
    fn brackets_mirror_in_rtl_runs() {
        let gid = |c: &str| layout(c, &faces())[0].gid;
        let g = layout("(\u{5E9}\u{5DC}\u{5D5}\u{5DD})", &faces());
        // the first drawn glyph is the mirror of the closing bracket, which looks like an opening one
        assert_eq!(g.first().map(|g| g.gid), Some(gid("(")));
        assert_eq!(g.last().map(|g| g.gid), Some(gid(")")));
        assert_eq!(layout("\u{5D0} (\u{5D1})", &faces()).first().map(|g| g.gid), Some(gid("(")));
    }

    #[test]
    fn a_number_after_arabic_keeps_its_digit_order() {
        let t = texts("\u{645}\u{646} 2020-01-10 \u{625}\u{644}\u{649}");
        assert!(t.contains("2020-01-10"), "{t}");
    }

    #[test]
    fn a_mixed_line_of_a_right_to_left_document_is_ordered_from_the_right() {
        let line = "Brick 120 \u{645}";
        assert!(texts(line).starts_with("Brick"), "by itself it reads from the left");
        let marked = crate::pdf::in_rtl(line);
        assert_eq!(texts(&marked), "\u{645} Brick 120");
    }

    #[test]
    fn thai_and_bengali_get_their_own_face() {
        assert!(layout("\u{E1C}\u{E31}\u{E07}", &faces()).iter().all(|g| g.font == 3));
        assert!(layout("\u{9A8}\u{995}\u{9B6}\u{9BE}", &faces()).iter().all(|g| g.font == 5));
    }
}
