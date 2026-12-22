// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One schedule as a PDF of its own: A4, the title on the first page, the header row on every
//! page, group heads and subtotal lines set off, page numbers at the foot. No title block: the
//! schedules placed on drawing sheets go through `table.rs`.

use super::text_width;
use crate::pdf::{Item, PdfBook, Sheet, SheetLayer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Body,
    /// Group header: shaded, text spills over the empty cells.
    Head,
    /// Subtotal or total: a rule above, shaded.
    Sum,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PdfLine {
    pub cells: Vec<String>,
    pub kind: LineKind,
}

const MARGIN: f64 = 12.0;
const PAD: f64 = 1.2;
const MAX_COL: f64 = 70.0;
const MIN_COL: f64 = 8.0;
const INK: [u8; 3] = [20, 20, 20];
const GREY: [u8; 3] = [90, 90, 90];
const SHADE: [u8; 3] = [236, 236, 236];
const HEAD_SHADE: [u8; 3] = [214, 226, 240];

fn rect(x: f64, y: f64, w: f64, h: f64, rgb: [u8; 3]) -> Item {
    Item::Fill { rings: vec![vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]], rgb, layer: 0 }
}

fn rule(x0: f64, x1: f64, y: f64) -> Item {
    Item::Polyline { pts: vec![[x0, y], [x1, y]], closed: false, weight_mm: 0.15, rgb: GREY, layer: 0 }
}

fn text(x: f64, y: f64, h: f64, s: &str, rgb: [u8; 3]) -> Item {
    Item::Text { pos: [x, y], height_mm: h, rotation: 0.0, string: s.to_string(), rgb, layer: 0 }
}

/// `s` cut with an ellipsis to fit `w` mm.
fn fit(s: &str, h: f64, w: f64) -> String {
    // the width was built from this very measure: rounding must not cut the widest text
    if text_width(s, h) <= w + 1e-6 {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && text_width(&format!("{out}\u{2026}"), h) > w {
        out.pop();
    }
    format!("{out}\u{2026}")
}

/// Column widths for text height `h` within `avail`: the widest text of each column, capped,
/// then all narrowed alike if they still do not fit.
fn widths(header: &[String], lines: &[PdfLine], h: f64, avail: f64) -> (Vec<f64>, f64) {
    let n = header.len();
    let mut w: Vec<f64> = (0..n).map(|j| text_width(&header[j], h)).collect();
    for l in lines.iter().filter(|l| l.kind != LineKind::Head) {
        for (j, c) in l.cells.iter().enumerate().take(n) {
            w[j] = w[j].max(text_width(c, h));
        }
    }
    let mut w: Vec<f64> = w.into_iter().map(|x| (x + 2.0 * PAD).clamp(MIN_COL, MAX_COL)).collect();
    let sum: f64 = w.iter().sum();
    let natural = sum;
    if sum > avail {
        let k = (avail - MIN_COL * n as f64).max(0.0) / (sum - MIN_COL * n as f64).max(1e-9);
        for x in &mut w {
            *x = MIN_COL + (*x - MIN_COL) * k.min(1.0);
        }
    }
    (w, natural)
}

/// Pages of the schedule: `title`, the header, `lines`; `numeric[j]` right-aligns column j.
/// Returns the PDF bytes and the page count.
pub fn schedule_pdf(
    title: &str,
    header: &[String],
    numeric: &[bool],
    lines: &[PdfLine],
) -> Result<(Vec<u8>, usize), String> {
    if header.is_empty() {
        return Err("no columns".into());
    }
    // the first layout where every column keeps its natural width: A4 portrait, then landscape,
    // then smaller text; the smallest is narrowed to fit
    let tries = [(210.0, 297.0, 3.0), (297.0, 210.0, 3.0), (297.0, 210.0, 2.6), (297.0, 210.0, 2.2), (297.0, 210.0, 1.9)];
    let mut chosen = None;
    for &(pw, ph, h) in &tries {
        let (w, natural) = widths(header, lines, h, pw - 2.0 * MARGIN);
        if natural <= pw - 2.0 * MARGIN + 1e-6 {
            chosen = Some((pw, ph, h, w));
            break;
        }
    }
    let (pw, ph, h, w) = chosen.unwrap_or_else(|| {
        let (pw, ph, h) = tries[tries.len() - 1];
        (pw, ph, h, widths(header, lines, h, pw - 2.0 * MARGIN).0)
    });
    let row_h = h * 1.8;
    let title_h = if title.trim().is_empty() { 0.0 } else { h * 3.4 };
    let foot = MARGIN + h * 2.0;
    let body_top = ph - MARGIN;
    let room = |first: bool| body_top - foot - row_h - if first { title_h } else { 0.0 };
    // rows per page: the header takes one row; a first page also the title
    let mut pages: Vec<std::ops::Range<usize>> = vec![];
    let mut at = 0;
    while at < lines.len() || pages.is_empty() {
        let fit_n = ((room(pages.is_empty()) / row_h).floor() as usize).max(1);
        let end = (at + fit_n).min(lines.len());
        pages.push(at..end);
        at = end;
        if at >= lines.len() {
            break;
        }
    }
    let total = pages.len();
    let x0 = MARGIN;
    let x1 = pw - MARGIN;
    let xs: Vec<f64> = w.iter().scan(x0, |x, c| { let s = *x; *x += c; Some(s) }).collect();
    let mut book = PdfBook::new(Vec::new()).map_err(|e| e.to_string())?;
    book.set_info(title, crate::pdf::PRODUCER);
    for (pi, r) in pages.iter().enumerate() {
        let mut items: Vec<Item> = vec![];
        let mut y = body_top;
        if pi == 0 && title_h > 0.0 {
            items.push(text(x0, y - h * 1.9, h * 1.6, &fit(title, h * 1.6, x1 - x0), INK));
            y -= title_h;
        }
        items.push(rect(x0, y - row_h, x1 - x0, row_h, HEAD_SHADE));
        for (j, hd) in header.iter().enumerate() {
            let cw = w[j] - 2.0 * PAD;
            let s = fit(hd, h, cw);
            let x = if numeric.get(j).copied().unwrap_or(false) { xs[j] + w[j] - PAD - text_width(&s, h) } else { xs[j] + PAD };
            items.push(text(x, y - row_h + h * 0.55, h, &s, INK));
        }
        items.push(rule(x0, x1, y - row_h));
        y -= row_h;
        for l in &lines[r.clone()] {
            let base = y - row_h + h * 0.55;
            match l.kind {
                LineKind::Head => {
                    items.push(rect(x0, y - row_h, x1 - x0, row_h, SHADE));
                    let s = l.cells.iter().find(|c| !c.is_empty()).cloned().unwrap_or_default();
                    items.push(text(x0 + PAD, base, h, &fit(&s, h, x1 - x0 - 2.0 * PAD), INK));
                }
                kind => {
                    if kind == LineKind::Sum {
                        items.push(rect(x0, y - row_h, x1 - x0, row_h, SHADE));
                        items.push(rule(x0, x1, y));
                    }
                    for (j, c) in l.cells.iter().enumerate().take(header.len()) {
                        if c.is_empty() {
                            continue;
                        }
                        let s = fit(c, h, w[j] - 2.0 * PAD);
                        let x = if numeric.get(j).copied().unwrap_or(false) { xs[j] + w[j] - PAD - text_width(&s, h) } else { xs[j] + PAD };
                        items.push(text(x, base, h, &s, INK));
                    }
                }
            }
            y -= row_h;
        }
        items.push(rule(x0, x1, y));
        let foot_s = format!("{} / {total}", pi + 1);
        items.push(text(x1 - text_width(&foot_s, h * 0.9), MARGIN, h * 0.9, &foot_s, GREY));
        items.push(text(x0, MARGIN, h * 0.9, &fit(title, h * 0.9, x1 - x0 - 30.0), GREY));
        book.add_page(&Sheet {
            width_mm: pw,
            height_mm: ph,
            layers: vec![SheetLayer { name: "Schedule".into(), visible: true }],
            items,
        })
        .map_err(|e| e.to_string())?;
    }
    let bytes = book.finish().map_err(|e| e.to_string())?;
    Ok((bytes, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<PdfLine> {
        (0..n).map(|i| PdfLine { cells: vec![format!("W{i}"), format!("{}", i * 10)], kind: LineKind::Body }).collect()
    }

    #[test]
    fn a_long_schedule_breaks_into_pages_and_every_page_has_the_header_and_its_number() {
        let head = vec!["Mark".to_string(), "Length, mm".to_string()];
        let (bytes, pages) = schedule_pdf("Walls", &head, &[false, true], &lines(200)).unwrap();
        assert!(pages >= 4, "{pages}");
        assert!(bytes.starts_with(b"%PDF"));
        let one = schedule_pdf("Walls", &head, &[false, true], &lines(3)).unwrap();
        assert_eq!(one.1, 1);
    }

    #[test]
    fn a_wide_schedule_goes_landscape_or_smaller_and_an_empty_one_still_has_a_page() {
        let head: Vec<String> = (0..14).map(|i| format!("Column number {i}")).collect();
        let row = PdfLine { cells: (0..14).map(|i| format!("value {i}")).collect(), kind: LineKind::Body };
        let (_, pages) = schedule_pdf("Wide", &head, &[], &[row]).unwrap();
        assert_eq!(pages, 1);
        let (b, p) = schedule_pdf("", &head[..2], &[], &[]).unwrap();
        assert_eq!((p, b.starts_with(b"%PDF")), (1, true));
        assert!(schedule_pdf("x", &[], &[], &[]).is_err());
    }

    #[test]
    fn a_text_wider_than_its_column_is_cut_with_an_ellipsis() {
        let s = fit("a very long text that cannot fit", 3.0, 20.0);
        assert!(s.ends_with('\u{2026}') && text_width(&s, 3.0) <= 20.0 + 1e-6, "{s}");
        assert_eq!(fit("ok", 3.0, 20.0), "ok");
        let exact = text_width("Length, mm", 3.0);
        assert_eq!(fit("Length, mm", 3.0, exact + 2.4 - 2.4), "Length, mm", "the column made for a text holds it");
    }
}
