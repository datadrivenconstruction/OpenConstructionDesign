// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use std::time::Instant;

/// The PDF + the decompressed contents of all Flate streams, for substring search.
fn inflated(pdf: &[u8]) -> Vec<u8> {
    let mut all = pdf.to_vec();
    for s in streams(pdf) {
        all.extend_from_slice(&s);
    }
    all
}

pub(super) fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut res = Vec::new();
    let mut i = 0;
    while let Some(p) = find(&pdf[i..], b">>\nstream\n") {
        let start = i + p + 10;
        let end = start + find(&pdf[start..], b"\nendstream").unwrap();
        if let Ok(d) = miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[start..end]) {
            res.push(d);
        }
        i = end;
    }
    res
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn has(hay: &[u8], needle: &str) -> bool {
    let all = inflated(hay);
    find(&all, needle.as_bytes()).is_some()
}

fn a1(n: usize) -> Sheet {
    let mut items = Vec::with_capacity(n + 1);
    for i in 0..n {
        let x = (i % 100) as f64 * 8.0;
        let y = (i / 100) as f64 * 5.0;
        items.push(Item::Polyline {
            pts: vec![[x, y], [x + 7.5, y + 3.25]],
            closed: false,
            weight_mm: 0.25,
            rgb: [200, 30, 30],
            layer: i % 2,
        });
    }
    items.push(Item::Text {
        pos: [100.0, 100.0],
        height_mm: 5.0,
        rotation: 90.0,
        string: "Wall (A-101)".into(),
        rgb: [0, 0, 0],
        layer: 1,
    });
    Sheet {
        width_mm: 841.0,
        height_mm: 594.0,
        layers: vec![
            SheetLayer {
                name: "A-WALL".into(),
                visible: true,
            },
            SheetLayer {
                name: "A-ANNO".into(),
                visible: false,
            },
        ],
        items,
    }
}

#[test]
fn a1_10k_lines() {
    let sh = a1(10_000);
    let t = Instant::now();
    let pdf = export_pdf(&[sh]).unwrap();
    let dt = t.elapsed();
    println!("pdf export 10k lines: {:?}, {} bytes", dt, pdf.len());
    assert!(dt.as_millis() < 2000);
    assert!(pdf.starts_with(b"%PDF"));
    assert!(has(&pdf, "/OCProperties"));
    // "A-WALL" and "A-ANNO" as UTF-16BE hex
    assert!(has(&pdf, "<FEFF0041002D00570041004C004C>"));
    assert!(has(&pdf, "<FEFF0041002D0041004E004E004F>"));
    assert!(has(&pdf, "/OFF [5 0 R ]"));
    let plain = export_pdf_with_font(&[a1(3)], None).unwrap();
    assert!(has(&plain, "(Wall \\(A-101\\)) Tj"));
    assert!(has(&pdf, "/Count 1"));
}

#[test]
fn two_sheets_two_pages() {
    let pdf = export_pdf(&[a1(3), a1(5)]).unwrap();
    assert!(has(&pdf, "/Count 2"));
    let pages = pdf.windows(15).filter(|w| *w == b"/Type /Page /Pa").count();
    assert_eq!(pages, 2);
}

pub(super) fn text_sheet(s: &str) -> Sheet {
    Sheet {
        width_mm: 297.0,
        height_mm: 210.0,
        layers: vec![],
        items: vec![Item::Text {
            pos: [10.0, 10.0],
            height_mm: 3.5,
            rotation: 0.0,
            string: s.into(),
            rgb: [255, 0, 0],
            layer: 0,
        }],
    }
}

pub(super) fn hex16(s: &str) -> Vec<u16> {
    (0..s.len() / 4)
        .map(|i| u16::from_str_radix(&s[4 * i..4 * i + 4], 16).unwrap())
        .collect()
}

#[test]
fn unicode_text_roundtrips_via_tounicode() {
    let text = format!("{} A-101 — 3000 mm", crate::ru_fixtures::ru("wall_word"));
    let pdf = export_pdf(&[text_sheet(&text)]).unwrap();
    let st = streams(&pdf);
    let utf = |d: &Vec<u8>| String::from_utf8_lossy(d).into_owned();
    let cmap = st
        .iter()
        .map(utf)
        .find(|s| s.contains("beginbfchar"))
        .unwrap();
    let content = st.iter().map(utf).find(|s| s.contains(" Tj")).unwrap();
    assert!(content.contains("1 0 0 rg"));

    let mut map = std::collections::HashMap::new();
    for l in cmap.lines() {
        if let Some((a, b)) = l.strip_prefix('<').and_then(|l| l.split_once("> <")) {
            let b = b.trim_end_matches('>');
            map.insert(hex16(a)[0], String::from_utf16(&hex16(b)).unwrap());
        }
    }
    let hexs = content
        .split_once("Tm <")
        .unwrap()
        .1
        .split_once("> Tj")
        .unwrap()
        .0;
    let got: String = hex16(hexs).iter().map(|c| map[c].as_str()).collect();
    assert_eq!(got, text);
    assert!(has(&pdf, "/CIDFontType2"));
    assert!(has(&pdf, "/FontFile2"));
    // a subset, not the whole font (~620 KB)
    assert!(pdf.len() < 60_000, "{}", pdf.len());
}

#[test]
fn mixed_scripts_survive_pdf_text_extraction() {
    // Latin with diacritics, Cyrillic, Greek, a decomposed accent, symbols; one string and several items
    let texts = [
        "\u{141}\u{f3}d\u{17a} caf\u{e9} \u{c7}atalh\u{f6}y\u{fc}k \u{15e}i\u{15f}li",
        "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{41f}\u{43b}\u{430}\u{43d} \u{2116}7 A-101",
        "\u{395}\u{3bb}\u{3bb}\u{3ac}\u{3b4}\u{3b1} \u{3a9} \u{b1}0.000 \u{2300}12 e\u{301}",
    ];
    for text in texts {
        let pdf = export_pdf(&[text_sheet(text)]).unwrap();
        let st = streams(&pdf);
        let utf = |d: &Vec<u8>| String::from_utf8_lossy(d).into_owned();
        let cmap = st.iter().map(utf).find(|s| s.contains("beginbfchar")).unwrap();
        let content = st.iter().map(utf).find(|s| s.contains(" Tj")).unwrap();
        let mut map = std::collections::HashMap::new();
        for l in cmap.lines() {
            if let Some((a, b)) = l.strip_prefix('<').and_then(|l| l.split_once("> <")) {
                map.insert(hex16(a)[0], String::from_utf16(&hex16(b.trim_end_matches('>'))).unwrap());
            }
        }
        let hexs = content.split_once("Tm <").unwrap().1.split_once("> Tj").unwrap().0;
        let got: String = hex16(hexs).iter().map(|c| map.get(c).map_or("\u{fffd}", |s| s.as_str())).collect();
        assert_eq!(got, text);
        assert!(!hex16(hexs).contains(&0), "a character without a glyph: {text}");
    }
}

#[test]
fn compression_shrinks_10k_sheet_3x() {
    let sh = a1(10_000);
    let packed = export_pdf(&[sh.clone()]).unwrap().len();
    let raw = writer::content(&sh, None, &[]).len();
    println!("content raw {raw}, pdf {packed}");
    assert!(raw >= 3 * packed, "raw {raw} packed {packed}");
}

#[test]
fn non_finite_input_is_rejected() {
    let mut sh = text_sheet("x");
    sh.width_mm = f64::NAN;
    assert!(export_pdf(&[sh]).is_err());
    let mut sh = a1(3);
    if let Item::Polyline { pts, .. } = &mut sh.items[0] {
        pts[0][0] = f64::INFINITY;
    }
    assert!(export_pdf(&[sh]).is_err());
    let mut sh = text_sheet("x");
    if let Item::Text { rotation, .. } = &mut sh.items[0] {
        *rotation = f64::INFINITY;
    }
    assert!(export_pdf_with_font(&[sh], None).is_err());
}

#[test]
fn cjk_text_uses_fallback_font_and_extracts_back() {
    let fonts = cjk_fallback_fonts();
    let Some(fb) = (fonts.len() == 2).then_some(&fonts) else {
        eprintln!("SKIP: CJK font not found; run tools/fetch_cjk_font.ps1 or set DDC_CJK_FONT_DIR");
        return;
    };
    let text = "平面图 1F 図面 도면";
    let pdf =
        export_pdf_with_fonts(&[text_sheet(text)], Some(EMBEDDED_FONT), &[&fb[0], &fb[1]]).unwrap();
    assert!(pdf.len() < 200_000, "{}", pdf.len());
    let st = streams(&pdf);
    let utf = |d: &Vec<u8>| String::from_utf8_lossy(d).into_owned();
    let content = st.iter().map(utf).find(|s| s.contains(" Tj")).unwrap();
    // CMap of each font: cid -> text; Tj runs: (font, hex).
    let cmaps: Vec<_> = st
        .iter()
        .map(utf)
        .filter(|s| s.contains("beginbfchar"))
        .collect();
    assert_eq!(cmaps.len(), 3);
    let parse = |cmap: &str| {
        let mut map = std::collections::HashMap::new();
        for l in cmap.lines() {
            if let Some((a, b)) = l.strip_prefix('<').and_then(|l| l.split_once("> <")) {
                let b = b.trim_end_matches('>');
                map.insert(hex16(a)[0], String::from_utf16(&hex16(b)).unwrap());
            }
        }
        map
    };
    let maps: Vec<_> = cmaps.iter().map(|c| parse(c)).collect();
    let mut font = 0;
    let mut got = String::new();
    for tok in content.split(&[' ', '\n'][..]) {
        if tok == "/F1" {
            font = 0;
        } else if tok == "/F2" {
            font = 1;
        } else if tok == "/F3" {
            font = 2;
        } else if let Some(h) = tok.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
            got.extend(hex16(h).iter().map(|c| maps[font][c].as_str()));
        }
    }
    assert_eq!(got, text);
}

fn logo_sheet(alpha: u8, copies: usize) -> Sheet {
    let px: Vec<u8> = (0..4).flat_map(|i| [i * 40, 10, 200, alpha]).collect();
    let image = std::sync::Arc::new(PdfImage {
        width: 2,
        height: 2,
        rgba: px,
    });
    Sheet {
        width_mm: 100.0,
        height_mm: 50.0,
        layers: vec![SheetLayer {
            name: "Logo".into(),
            visible: true,
        }],
        items: (0..copies)
            .map(|k| Item::Image {
                rect: [5.0 + k as f64 * 20.0, 5.0, 16.0, 8.0],
                image: image.clone(),
                layer: 0,
            })
            .collect(),
    }
}

#[test]
fn image_is_an_xobject_and_transparency_becomes_a_soft_mask() {
    let pdf = export_pdf(&[logo_sheet(128, 1)]).unwrap();
    assert!(find(&pdf, b"/Subtype /Image").is_some());
    assert!(find(&pdf, b"/SMask").is_some(), "alpha kept as a soft mask");
    assert!(find(&pdf, b"/XObject << /Im0").is_some());
    assert!(has(&pdf, "/Im0 Do"), "the page draws the image");
    let opaque = export_pdf(&[logo_sheet(255, 1)]).unwrap();
    assert!(find(&opaque, b"/Subtype /Image").is_some());
    assert!(find(&opaque, b"/SMask").is_none(), "opaque image needs no mask");
}

#[test]
fn one_image_used_twice_is_stored_once() {
    let pdf = export_pdf(&[logo_sheet(255, 3), logo_sheet(255, 1)]).unwrap();
    let n = pdf.windows(15).filter(|w| *w == b"/Subtype /Image").count();
    assert_eq!(n, 1);
    let mut book = PdfBook::new(Vec::new()).unwrap();
    book.add_page(&logo_sheet(128, 2)).unwrap();
    book.add_page(&logo_sheet(128, 2)).unwrap();
    let bytes = book.finish().unwrap();
    // one image and its mask, shared by both pages
    assert_eq!(bytes.windows(15).filter(|w| *w == b"/Subtype /Image").count(), 2);
    assert!(find(&bytes, b"/XObject << /Im0").is_some());
}

#[test]
fn malformed_image_is_refused() {
    let mut sh = logo_sheet(255, 1);
    if let Item::Image { image, .. } = &mut sh.items[0] {
        *image = std::sync::Arc::new(PdfImage {
            width: 3,
            height: 3,
            rgba: vec![0; 8],
        });
    }
    assert!(export_pdf(&[sh]).is_err());
}

/// What a viewer copies from the page texts: ActualText when a text has it, else ToUnicode of the
/// drawn glyphs. Also the glyph ids drawn, to see a missing glyph (0) or a "?" fallback.
pub(super) struct Extracted {
    pub(super) texts: Vec<String>,
    by_glyph: Vec<String>,
    notdef: usize,
    /// Glyphs drawn in all.
    glyphs: usize,
}

fn extract(pdf: &[u8]) -> Extracted {
    let st = streams(pdf);
    let utf = |d: &Vec<u8>| String::from_utf8_lossy(d).into_owned();
    // every font has a ToUnicode CMap, also one that draws nothing here (no bfchar): /F<n> is its index
    let maps: Vec<std::collections::HashMap<u16, String>> = st
        .iter()
        .map(utf)
        .filter(|s| s.contains("begincmap"))
        .map(|cmap| {
            let mut m = std::collections::HashMap::new();
            for l in cmap.lines() {
                if let Some((a, b)) = l.strip_prefix('<').and_then(|l| l.split_once("> <")) {
                    m.insert(hex16(a)[0], String::from_utf16(&hex16(b.trim_end_matches('>'))).unwrap());
                }
            }
            m
        })
        .collect();
    let mut out = Extracted { texts: vec![], by_glyph: vec![], notdef: 0, glyphs: 0 };
    for content in st.iter().map(utf).filter(|s| s.contains(" Tj")) {
        let (mut font, mut actual_next) = (0usize, false);
        let (mut actual, mut cur): (Option<String>, String) = (None, String::new());
        for tok in content.split(&[' ', '\n'][..]) {
            if tok == "/ActualText" {
                actual_next = true;
            } else if let Some(n) = tok.strip_prefix("/F").and_then(|n| n.parse::<usize>().ok()) {
                font = n - 1;
            } else if tok == "BT" {
                cur.clear();
            } else if tok == "ET" {
                out.by_glyph.push(cur.clone());
                out.texts.push(actual.take().unwrap_or_else(|| cur.clone()));
            } else if let Some(h) = tok.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
                let units = hex16(h);
                if actual_next {
                    actual_next = false;
                    assert_eq!(units[0], 0xFEFF, "ActualText is UTF-16BE with a BOM");
                    actual = Some(String::from_utf16(&units[1..]).unwrap());
                } else {
                    for c in units {
                        out.notdef += (c == 0) as usize;
                        out.glyphs += 1;
                        cur.push_str(maps[font].get(&c).map_or("\u{fffd}", |s| s.as_str()));
                    }
                }
            }
        }
    }
    out
}

pub(super) fn exported_text(text: &str) -> Extracted {
    extract(&export_pdf(&[text_sheet(text)]).unwrap())
}

const AR_OFFICE: &str = "\u{645}\u{643}\u{62A}\u{628} \u{627}\u{644}\u{647}\u{646}\u{62F}\u{633}\u{629}";
const AR_FLOOR: &str = "\u{627}\u{644}\u{637}\u{627}\u{628}\u{642} \u{627}\u{644}\u{623}\u{648}\u{644} 42";

#[test]
fn arabic_is_shaped_and_copies_as_its_logical_text() {
    for text in [AR_OFFICE, AR_FLOOR, "\u{627}\u{644}\u{62C}\u{62F}\u{627}\u{631} A-101 (2.5 m)"] {
        let e = exported_text(text);
        assert_eq!(e.notdef, 0, "a letter without a glyph: {text}");
        assert_eq!(e.texts, [text], "copied text");
        assert!(!e.by_glyph[0].contains('?'));
        // what is drawn is the joined forms in visual order, not the logical letters
        assert_ne!(e.by_glyph[0], text);
        assert!(e.by_glyph[0].chars().all(|c| c != '\u{fffd}'), "{:?}", e.by_glyph[0]);
    }
    // the drawn word is the logical one reversed, so a reader sees it right to left
    let e = exported_text(AR_OFFICE);
    let drawn: Vec<char> = e.by_glyph[0].chars().collect();
    assert_eq!(drawn.first(), AR_OFFICE.chars().last().as_ref());
}

#[test]
fn hindi_conjuncts_and_vowel_signs_are_shaped() {
    // na + ka-virama-sha (a conjunct) + aa: three glyphs, not five letters side by side
    let text = "\u{928}\u{915}\u{94D}\u{936}\u{93E}";
    let e = exported_text(text);
    assert_eq!(e.notdef, 0, "a letter without a glyph: {text}");
    assert_eq!(e.texts, [text], "copied text");
    assert!(e.glyphs < text.chars().count(), "joined: {} glyphs for {} letters", e.glyphs, text.chars().count());
    let e = exported_text("\u{915}\u{93F}\u{924}\u{93E}\u{92C} 12");
    assert_eq!((e.notdef, e.texts.len()), (0, 1));
    // the sign of ki goes before ka: drawn first, the text of the pair stays in logical order
    let e = exported_text("\u{915}\u{93F}");
    assert_eq!(e.texts, ["\u{915}\u{93F}"]);
}

#[test]
fn right_to_left_lines_copy_back_as_their_source() {
    for text in [
        "\u{5E9}\u{5DC}\u{5D5}\u{5DD} 123 abc",
        "abc \u{5E9}\u{5DC}\u{5D5}\u{5DD} 12",
        "(\u{5E9}\u{5DC}\u{5D5}\u{5DD}) \u{5D0} (\u{5D1})",
        "\u{645}\u{646} 2020-01-10 \u{625}\u{644}\u{649} 2020-02-01",
        "\u{644}\u{627} \u{627}\u{644}\u{644}\u{647} \u{628}\u{644}\u{627}",
    ] {
        let e = exported_text(text);
        assert_eq!(e.notdef, 0, "{text}");
        assert_eq!(e.texts, [text], "copied text of {text}");
        // without ActualText the glyph texts still hold every letter of the line
        let mut a: Vec<char> = e.by_glyph[0].chars().filter(|c| !c.is_whitespace()).collect();
        let mut b: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b, "glyph texts of {text}");
    }
}

#[test]
fn hebrew_comes_out_in_letters() {
    let text = "\u{5E9}\u{5DC}\u{5D5}\u{5DD} 7";
    let e = exported_text(text);
    assert_eq!((e.notdef, e.texts.as_slice()), (0, [text.to_string()].as_slice()));
}

#[test]
fn japanese_cyrillic_and_german_come_out_in_letters() {
    for text in [
        "\u{5e73}\u{9762}\u{56f3} \u{56f3}\u{9762} \u{3072}\u{3089}\u{304c}\u{306a} \u{30ab}\u{30bf}\u{30ab}\u{30ca} 1F",
        "\u{41f}\u{43b}\u{430}\u{43d} \u{44d}\u{442}\u{430}\u{436}\u{430} \u{2116}7 Gr\u{fc}\u{df}e",
        "\u{ab}Se\u{f1}or\u{bb} \u{c4}\u{d6}\u{dc} \u{e7}",
    ] {
        let e = exported_text(text);
        assert_eq!(e.notdef, 0, "a letter without a glyph: {text}");
        assert_eq!(e.texts, [text]);
        assert!(!e.texts[0].contains('?') || text.contains('?'));
    }
}

#[test]
fn every_script_in_one_sheet_stays_a_small_subset() {
    let all = [AR_FLOOR, "\u{5e73}\u{9762}\u{56f3} \u{30ab}", "\u{41f}\u{43b}\u{430}\u{43d}", "Plan", "\u{e1}\u{e2}\u{e43}"];
    let mut sh = text_sheet(all[0]);
    for (i, t) in all.iter().enumerate().skip(1) {
        sh.items.push(Item::Text {
            pos: [10.0, 20.0 + i as f64 * 8.0],
            height_mm: 3.5,
            rotation: 0.0,
            string: (*t).into(),
            rgb: [0, 0, 0],
            layer: 0,
        });
    }
    let pdf = export_pdf(&[sh]).unwrap();
    let e = extract(&pdf);
    assert_eq!(e.notdef, 0);
    assert_eq!(e.texts, all);
    // glyphs of the used letters only: not the megabytes of the CJK faces
    assert!(pdf.len() < 400_000, "{}", pdf.len());
}

#[test]
fn a_book_page_in_hindi_extracts_back() {
    let hi = "\u{928}\u{915}\u{94D}\u{936}\u{93E} \u{915}\u{93F}\u{924}\u{93E}\u{92C}";
    let mut book = PdfBook::new(Vec::new()).unwrap();
    book.add_page(&text_sheet("Plan")).unwrap();
    book.add_page(&text_sheet(hi)).unwrap();
    book.add_page(&text_sheet(AR_FLOOR)).unwrap();
    let e = extract(&book.finish().unwrap());
    assert_eq!(e.notdef, 0);
    assert_eq!(e.texts, ["Plan", hi, AR_FLOOR]);
}

#[test]
fn a_book_page_in_arabic_and_japanese_extracts_back() {
    let mut book = PdfBook::new(Vec::new()).unwrap();
    book.add_page(&text_sheet(AR_FLOOR)).unwrap();
    book.add_page(&text_sheet("\u{5e73}\u{9762}\u{56f3} \u{30ab}\u{30bf}")).unwrap();
    let e = extract(&book.finish().unwrap());
    assert_eq!(e.notdef, 0);
    assert_eq!(e.texts, [AR_FLOOR, "\u{5e73}\u{9762}\u{56f3} \u{30ab}\u{30bf}"]);
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn han_letters_take_the_japanese_face_only_with_kana() {
    use super::embedded::{candidates, is_kana, visit_order};
    let n = candidates().len();
    let (zh, ja) = (visit_order(n, false), visit_order(n, true));
    let at = |o: &[usize], face: usize| o.iter().position(|&i| i == face).unwrap();
    assert!(at(&zh, 5) < at(&zh, 6), "Chinese face first without kana");
    assert!(at(&ja, 6) < at(&ja, 5), "Japanese face first with kana");
    assert!(is_kana('\u{3042}') && is_kana('\u{30AB}') && !is_kana('\u{76F4}'));
    assert_eq!(exported_text("\u{76f4}\u{3042}").notdef, 0);
}
