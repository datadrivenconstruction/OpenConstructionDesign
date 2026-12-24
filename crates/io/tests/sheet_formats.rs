// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two sheets to DWG (read back), DXF and SVG: every text and every line arrives, per sheet.

use ddc_io::dxf::{decode_unicode, DxfDocument, Entity};
use ddc_io::sheets::{to_dwg, Mark, SheetDrawing};

/// Non-Latin, signs outside ASCII and the characters XML escapes.
const TEXTS: [&str; 2] = ["Küche 12 m² <A&B> \"x\"", "Ø100 ±0.000 厨房 Ελληνικά"];

fn sheet(text: &str) -> SheetDrawing {
    let line = |pts: Vec<[f64; 2]>| Mark::Line {
        pts,
        closed: false,
        weight: 0.25,
        rgb: None,
        layer: 0,
    };
    let marks = vec![
        line(vec![[10.0, 10.0], [90.0, 10.0]]),
        line(vec![[10.0, 20.0], [50.0, 20.0], [50.0, 40.0]]),
        Mark::Arc {
            c: [60.0, 60.0],
            r: 10.0,
            a0: 0.0,
            a1: 90.0,
            weight: 0.25,
            rgb: None,
            layer: 0,
        },
        Mark::Text {
            pos: [20.0, 80.0],
            h: 3.5,
            rot: 0.0,
            s: text.into(),
            layer: 0,
        },
    ];
    SheetDrawing {
        width: 200.0,
        height: 100.0,
        marks: marks.into_iter().map(|m| (None, m)).collect(),
        transforms: vec![],
        logo: None,
        links: vec![],
    }
}

/// Texts (sorted) and the number of lines, polylines and arcs of every space of `doc`.
fn content(doc: &DxfDocument) -> (Vec<String>, usize) {
    let mut texts = vec![];
    let mut curves = 0;
    for e in doc.entities.iter().chain(doc.blocks.iter().flat_map(|b| &b.entities)) {
        match e {
            Entity::Text(t) => texts.push(decode_unicode(&t.text)),
            Entity::Line(_) | Entity::LwPolyline(_) | Entity::Arc(_) => curves += 1,
            _ => {}
        }
    }
    texts.sort();
    (texts, curves)
}

fn sorted() -> Vec<String> {
    let mut t: Vec<String> = TEXTS.iter().map(|s| s.to_string()).collect();
    t.sort();
    t
}

#[test]
fn a_dwg_of_two_sheets_holds_every_text_and_line() {
    let (a, b) = (sheet(TEXTS[0]), sheet(TEXTS[1]));
    let (bytes, rep, _) = to_dwg(&[("A1", "Plan", &a), ("A2", "Section", &b)]).unwrap();
    assert!(rep.unsupported.is_empty(), "{:?}", rep.unsupported);
    let back = ddc_io::dwg::read_bytes(&bytes).unwrap();
    assert_eq!(content(&back), (sorted(), 6));
}

#[test]
fn the_dxf_and_svg_of_a_sheet_hold_every_text_and_line() {
    for text in TEXTS {
        let s = sheet(text);
        assert_eq!(content(&s.to_dxf()), (vec![text.to_string()], 3));
        let svg = ddc_io::svg::write(&s.to_pdf_sheet(), &ddc_io::svg::Options::default()).unwrap();
        let plain = svg
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        assert!(plain.contains(&format!(">{text}</text>")), "{svg}");
        assert_eq!(svg.matches("<polyline ").count(), 2, "{svg}");
        assert_eq!(svg.matches("<path ").count(), 1, "{svg}");
    }
}
