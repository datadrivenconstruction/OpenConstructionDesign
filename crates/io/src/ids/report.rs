// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An IDS check result as a document: one self-contained HTML page, an XLSX book and a PDF.
//! All words come from [`Labels`] (English by default, the app fills them from its catalog); the
//! facets and found values stay in IFC words. Long lists are capped and say how many are left out.

use super::{Card, Report, SpecResult};

/// Failing elements listed per specification in the HTML and in the XLSX.
pub const ROWS_MAX: usize = 2000;
/// Failing elements listed per specification in the PDF (the page count is bounded as well).
const PDF_ROWS: usize = 150;
const PDF_PAGES: usize = 120;
/// Longest text one spreadsheet cell takes, in characters.
const CELL_MAX: usize = 30_000;

/// Words of a report. `{name}` marks a place a value is put in.
#[derive(Clone, Debug)]
pub struct Labels {
    pub report: String,
    pub source: String,
    pub elements_checked: String,
    /// `{ok}`, `{n}`
    pub specs_pass: String,
    pub pass: String,
    pub fail: String,
    pub cardinality: String,
    pub required: String,
    pub optional: String,
    pub prohibited: String,
    /// `{what}`
    pub applies: String,
    pub applicable: String,
    pub passed: String,
    pub failing: String,
    pub instructions: String,
    /// `{what}`
    pub not_checked: String,
    pub none_required: String,
    pub prohibited_found: String,
    pub element: String,
    pub table: String,
    pub id: String,
    pub reasons: String,
    pub reason: String,
    pub facet: String,
    pub found: String,
    pub found_none: String,
    /// `{n}`
    pub more: String,
    pub unnamed: String,
    pub basis: String,
    pub specification: String,
    pub status: String,
    pub applies_col: String,
    pub description: String,
    pub unknown_col: String,
    pub summary: String,
    pub specifications: String,
    pub failures: String,
    /// `{facet}`
    pub why_missing: String,
    /// `{facet}`, `{found}`
    pub why_on_parts: String,
    /// `{facet}`
    pub why_unread: String,
    /// Parts whose quantities were not checked: `{what}`
    pub unread: String,
    /// `{facet}`, `{found}`
    pub why_wrong: String,
    /// `{facet}`, `{found}`
    pub why_prohibited: String,
}

impl Default for Labels {
    fn default() -> Self {
        let s = |t: &str| t.to_string();
        Labels {
            report: s("IDS check report"),
            source: s("IDS file"),
            elements_checked: s("Elements checked"),
            specs_pass: s("{ok} of {n} specifications pass"),
            pass: s("Pass"),
            fail: s("Fail"),
            cardinality: s("Cardinality"),
            required: s("required"),
            optional: s("optional"),
            prohibited: s("prohibited"),
            applies: s("Applies to: {what}"),
            applicable: s("Applicable"),
            passed: s("Passed"),
            failing: s("Failing"),
            instructions: s("Instructions"),
            not_checked: s("Not checked (unknown facets): {what}"),
            none_required: s("The IDS requires such elements, but the model has none"),
            prohibited_found: s("The IDS prohibits such elements, but the model has them"),
            element: s("Element"),
            table: s("Table"),
            id: s("Id"),
            reasons: s("Reasons"),
            reason: s("Reason"),
            facet: s("Facet"),
            found: s("Found"),
            found_none: s("nothing"),
            more: s("and {n} more not listed here"),
            unnamed: s("Unnamed specification"),
            basis: s("Checks only that the listed information is present and well-formed, as the IFC export names it. Passing is not proof of code compliance."),
            specification: s("Specification"),
            status: s("Status"),
            applies_col: s("Applies to"),
            description: s("Description"),
            unknown_col: s("Unknown facets"),
            summary: s("Summary"),
            specifications: s("Specifications"),
            failures: s("Failures"),
            why_missing: s("missing {facet}"),
            why_on_parts: s("{facet}: stated only on the parts of the element ({found})"),
            why_unread: s("{facet}: not checked, this element could not be exported to IFC"),
            unread: s("Quantities not checked, these parts could not be exported to IFC: {what}"),
            why_wrong: s("{facet} expected, found {found}"),
            why_prohibited: s("not allowed: {facet} (found {found})"),
        }
    }
}

fn fill(t: &str, vals: &[(&str, &str)]) -> String {
    let mut o = t.to_string();
    for (k, v) in vals {
        o = o.replace(&format!("{{{k}}}"), v);
    }
    o
}

impl Labels {
    /// The parts of the export that failed, in one line.
    fn lost(&self, r: &Report) -> Option<String> {
        (!r.unread.is_empty()).then(|| fill(&self.unread, &[("what", &r.unread.join("; "))]))
    }

    fn card(&self, c: Card) -> &str {
        match c {
            Card::Required => &self.required,
            Card::Optional => &self.optional,
            Card::Prohibited => &self.prohibited,
        }
    }

    /// One reason in words, the facet in IFC words.
    pub fn reason_text(&self, r: &super::Reason) -> String {
        let found = if r.found.is_empty() { self.found_none.clone() } else { r.found.join(", ") };
        let t = match r.code {
            "missing" => &self.why_missing,
            "on_parts" => &self.why_on_parts,
            "unread" => &self.why_unread,
            "prohibited" => &self.why_prohibited,
            _ => &self.why_wrong,
        };
        fill(t, &[("facet", &r.facet), ("found", &found)])
    }

    fn spec_name<'a>(&'a self, s: &'a SpecResult) -> &'a str {
        if s.name.is_empty() {
            &self.unnamed
        } else {
            &s.name
        }
    }

    fn note(&self, s: &SpecResult) -> Option<&str> {
        match s.card {
            Card::Required if s.applicable.is_empty() => Some(&self.none_required),
            Card::Prohibited if !s.applicable.is_empty() => Some(&self.prohibited_found),
            _ => None,
        }
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

const CSS: &str = "\
:root{--bg:#fff;--fg:#1d2330;--mut:#5b6475;--line:#d9dee7;--card:#f6f8fb;--ok:#14733a;--okbg:#e2f4e9;--bad:#a8261c;--badbg:#fbe7e5}\
@media (prefers-color-scheme:dark){:root{--bg:#14171d;--fg:#e6e9ef;--mut:#9aa3b5;--line:#2c3340;--card:#1b1f27;--ok:#6fd397;--okbg:#17301f;--bad:#ff8f86;--badbg:#3a1b19}}\
*{box-sizing:border-box}body{margin:0;padding:24px;background:var(--bg);color:var(--fg);font:14px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}\
main{max-width:1100px;margin:0 auto}h1{font-size:22px;margin:0 0 4px}h2{font-size:16px;margin:0}\
.mut{color:var(--mut)}.sum{margin:12px 0 20px;font-weight:600}\
section{background:var(--card);border:1px solid var(--line);border-radius:8px;padding:14px 16px;margin:0 0 14px}\
.head{display:flex;gap:10px;align-items:center;flex-wrap:wrap}\
.badge{display:inline-block;padding:1px 10px;border-radius:999px;font-size:12px;font-weight:700}\
.pass{background:var(--okbg);color:var(--ok)}.fail{background:var(--badbg);color:var(--bad)}\
.meta{margin:8px 0 0;display:flex;gap:6px 18px;flex-wrap:wrap;font-size:13px}\
.warn{margin:8px 0 0;color:var(--bad)}\
table{border-collapse:collapse;width:100%;margin-top:10px;font-size:13px}\
th,td{text-align:left;vertical-align:top;border-top:1px solid var(--line);padding:5px 8px}th{color:var(--mut);font-weight:600}\
td.r{word-break:break-word}\
footer{margin-top:20px;font-size:12px}\
@media print{body{padding:0}section{break-inside:avoid}}";

/// A self-contained HTML page: light and dark by the reader's setting, no script, no outside file.
pub fn html(r: &Report, source_name: &str) -> String {
    html_with(r, source_name, &Labels::default())
}

pub fn html_with(r: &Report, source_name: &str, l: &Labels) -> String {
    let mut o = String::with_capacity(16 * 1024);
    let title = if r.title.is_empty() { &l.report } else { &r.title };
    o.push_str("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">");
    o.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    o.push_str(&format!("<title>{}</title><style>{CSS}</style></head><body><main>", esc(title)));
    o.push_str(&format!("<h1>{}</h1>", esc(title)));
    o.push_str(&format!(
        "<div class=\"mut\">{}: {} &middot; {}: {}</div>",
        esc(&l.source),
        esc(source_name),
        esc(&l.elements_checked),
        r.elements
    ));
    let sum = fill(
        &l.specs_pass,
        &[("ok", &r.passed_specs().to_string()), ("n", &r.specs.len().to_string())],
    );
    o.push_str(&format!("<div class=\"sum\">{}</div>", esc(&sum)));
    if let Some(t) = l.lost(r) {
        o.push_str(&format!("<div>{}</div>", esc(&t)));
    }
    for s in &r.specs {
        spec_html(&mut o, s, l);
    }
    o.push_str(&format!("<footer class=\"mut\">{}</footer></main></body></html>\n", esc(&l.basis)));
    o
}

fn spec_html(o: &mut String, s: &SpecResult, l: &Labels) {
    let (cls, word) = if s.ok() { ("pass", &l.pass) } else { ("fail", &l.fail) };
    o.push_str("<section><div class=\"head\">");
    o.push_str(&format!("<h2>{}</h2><span class=\"badge {cls}\">{}</span></div>", esc(l.spec_name(s)), esc(word)));
    if !s.description.is_empty() {
        o.push_str(&format!("<div class=\"mut\">{}</div>", esc(&s.description)));
    }
    o.push_str("<div class=\"meta\">");
    o.push_str(&format!("<span>{}: {}</span>", esc(&l.cardinality), esc(l.card(s.card))));
    o.push_str(&format!("<span>{}</span>", esc(&fill(&l.applies, &[("what", &s.applies_to)]))));
    o.push_str(&format!("<span>{}: {}</span>", esc(&l.applicable), s.applicable.len()));
    o.push_str(&format!("<span>{}: {}</span>", esc(&l.passed), s.passed()));
    o.push_str(&format!("<span>{}: {}</span>", esc(&l.failing), s.fails.len()));
    o.push_str("</div>");
    if !s.instructions.is_empty() {
        o.push_str(&format!("<div class=\"meta\"><span>{}: {}</span></div>", esc(&l.instructions), esc(&s.instructions)));
    }
    if let Some(n) = l.note(s) {
        o.push_str(&format!("<div class=\"warn\">{}</div>", esc(n)));
    }
    if !s.unknown.is_empty() {
        let w = fill(&l.not_checked, &[("what", &s.unknown.join(", "))]);
        o.push_str(&format!("<div class=\"warn\">{}</div>", esc(&w)));
    }
    if !s.fails.is_empty() {
        o.push_str(&format!(
            "<table><thead><tr><th>{}</th><th>{}</th></tr></thead><tbody>",
            esc(&l.element),
            esc(&l.reasons)
        ));
        for f in s.fails.iter().take(ROWS_MAX) {
            let why: Vec<String> = f.reasons.iter().map(|x| esc(&l.reason_text(x))).collect();
            o.push_str(&format!(
                "<tr><td>{} <span class=\"mut\">({}:{})</span></td><td class=\"r\">{}</td></tr>",
                esc(&f.label),
                esc(&f.key.0),
                f.key.1,
                why.join("<br>")
            ));
        }
        o.push_str("</tbody></table>");
        if s.fails.len() > ROWS_MAX {
            let n = (s.fails.len() - ROWS_MAX).to_string();
            o.push_str(&format!("<div class=\"mut\">{}</div>", esc(&fill(&l.more, &[("n", &n)]))));
        }
    }
    o.push_str("</section>");
}

// ---- xlsx ----

enum Cell {
    S(String),
    N(f64),
}

fn clip(s: &str) -> String {
    s.chars().take(CELL_MAX).collect()
}

fn s(t: &str) -> Cell {
    Cell::S(clip(t))
}

fn n(v: usize) -> Cell {
    Cell::N(v as f64)
}

/// Sheet names: at most 31 characters and none of `[]:*?/\`.
fn sheet_name(t: &str, fallback: &str) -> String {
    let c: String = t.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
    if c.trim().is_empty() {
        fallback.to_string()
    } else {
        c
    }
}

fn put_sheet(
    wb: &mut rust_xlsxwriter::Workbook,
    name: &str,
    head: &[&str],
    widths: &[f64],
    rows: &[Vec<Cell>],
) -> Result<(), String> {
    let e = |x: rust_xlsxwriter::XlsxError| x.to_string();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    let ws = wb.add_worksheet();
    ws.set_name(name).map_err(e)?;
    for (j, h) in head.iter().enumerate() {
        ws.write_string_with_format(0, j as u16, *h, &bold).map_err(e)?;
        ws.set_column_width(j as u16, widths.get(j).copied().unwrap_or(16.0)).map_err(e)?;
    }
    for (i, row) in rows.iter().enumerate() {
        for (j, c) in row.iter().enumerate() {
            let (r, col) = ((i + 1) as u32, j as u16);
            match c {
                Cell::S(t) => ws.write_string(r, col, t.as_str()).map(|_| ()).map_err(e)?,
                Cell::N(v) => ws.write_number(r, col, *v).map(|_| ()).map_err(e)?,
            }
        }
    }
    ws.set_freeze_panes(1, 0).map_err(e)?;
    Ok(())
}

/// A workbook: Summary (one row per specification), Specifications (details) and Failures (one
/// row per failing element and reason). Texts are written as text, never as formulas.
pub fn xlsx(r: &Report) -> Result<Vec<u8>, String> {
    xlsx_with(r, &Labels::default())
}

pub fn xlsx_with(r: &Report, l: &Labels) -> Result<Vec<u8>, String> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let status = |x: &SpecResult| if x.ok() { l.pass.as_str() } else { l.fail.as_str() };

    let mut rows: Vec<Vec<Cell>> = vec![
        vec![s(&l.elements_checked), n(r.elements)],
        vec![s(&l.specifications), n(r.specs.len())],
        vec![s(&l.pass), n(r.passed_specs())],
        vec![s(&l.fail), n(r.specs.len() - r.passed_specs())],
    ];
    if !r.title.is_empty() {
        rows.insert(0, vec![s(&l.report), s(&r.title)]);
    }
    rows.extend(l.lost(r).map(|t| vec![s(&t), s("")]));
    rows.push(vec![s(&l.basis), s("")]);
    put_sheet(&mut wb, &sheet_name(&l.summary, "Summary"), &["", ""], &[34.0, 40.0], &rows)?;

    let rows: Vec<Vec<Cell>> = r
        .specs
        .iter()
        .map(|x| {
            vec![
                s(l.spec_name(x)),
                s(status(x)),
                s(l.card(x.card)),
                s(&x.applies_to),
                n(x.applicable.len()),
                n(x.passed()),
                n(x.fails.len()),
                s(&x.instructions),
                s(&x.description),
                s(&x.unknown.join(", ")),
            ]
        })
        .collect();
    let head = [
        l.specification.as_str(),
        l.status.as_str(),
        l.cardinality.as_str(),
        l.applies_col.as_str(),
        l.applicable.as_str(),
        l.passed.as_str(),
        l.failing.as_str(),
        l.instructions.as_str(),
        l.description.as_str(),
        l.unknown_col.as_str(),
    ];
    let widths = [36.0, 10.0, 12.0, 40.0, 12.0, 10.0, 10.0, 40.0, 40.0, 24.0];
    put_sheet(&mut wb, &sheet_name(&l.specifications, "Specifications"), &head, &widths, &rows)?;

    // one sheet holds 1 048 576 rows: stop short of it and say so in the last row
    let cap = 1_000_000usize;
    let mut rows: Vec<Vec<Cell>> = vec![];
    'all: for x in &r.specs {
        for f in &x.fails {
            if f.reasons.is_empty() {
                rows.push(fail_row(l, x, f, None));
            }
            for why in &f.reasons {
                rows.push(fail_row(l, x, f, Some(why)));
            }
            if rows.len() >= cap {
                rows.push(vec![s(&fill(&l.more, &[("n", "?")]))]);
                break 'all;
            }
        }
    }
    let head = [
        l.specification.as_str(),
        l.element.as_str(),
        l.table.as_str(),
        l.id.as_str(),
        l.reason.as_str(),
        l.facet.as_str(),
        l.found.as_str(),
        l.reasons.as_str(),
    ];
    let widths = [36.0, 36.0, 16.0, 10.0, 12.0, 40.0, 30.0, 60.0];
    put_sheet(&mut wb, &sheet_name(&l.failures, "Failures"), &head, &widths, &rows)?;
    wb.save_to_buffer().map(crate::fsutil::named_app).map_err(|e| e.to_string())
}

fn fail_row(l: &Labels, x: &SpecResult, f: &super::Fail, why: Option<&super::Reason>) -> Vec<Cell> {
    let (code, facet, found, text) = match why {
        Some(w) => (w.code.to_string(), w.facet.clone(), w.found.join(", "), l.reason_text(w)),
        None => (String::new(), String::new(), String::new(), String::new()),
    };
    vec![
        s(l.spec_name(x)),
        s(&f.label),
        s(&f.key.0),
        Cell::N(f.key.1 as f64),
        s(&code),
        s(&facet),
        s(&found),
        s(&text),
    ]
}

// ---- pdf ----

const PAGE_W: f64 = 210.0;
const PAGE_H: f64 = 297.0;
const MARGIN: f64 = 15.0;
/// Characters per line at the body size (estimated: the writer has no text measure).
const LINE_CHARS: usize = 80;

struct Pager {
    pages: Vec<crate::pdf::Sheet>,
    y: f64,
}

impl Pager {
    fn new() -> Pager {
        let mut p = Pager { pages: vec![], y: 0.0 };
        p.page();
        p
    }

    fn page(&mut self) {
        self.pages.push(crate::pdf::Sheet {
            width_mm: PAGE_W,
            height_mm: PAGE_H,
            layers: vec![crate::pdf::SheetLayer { name: "Report".to_string(), visible: true }],
            items: vec![],
        });
        // the first baseline sits a text height below the margin line, so the letters stay inside it
        self.y = PAGE_H - MARGIN - 4.0;
    }

    fn full(&self) -> bool {
        self.pages.len() >= PDF_PAGES && self.y < MARGIN + 6.0
    }

    /// One wrapped paragraph; `h` is the text height in mm.
    fn text(&mut self, t: &str, h: f64, indent: f64, rgb: [u8; 3]) {
        let width = ((LINE_CHARS as f64) * (3.4 / h) - indent * 0.9).max(20.0) as usize;
        for line in wrap(t, width) {
            if self.y < MARGIN {
                if self.pages.len() >= PDF_PAGES {
                    return;
                }
                self.page();
            }
            if let Some(sh) = self.pages.last_mut() {
                sh.items.push(crate::pdf::Item::Text {
                    pos: [MARGIN + indent, self.y],
                    height_mm: h,
                    rotation: 0.0,
                    string: line,
                    rgb,
                    layer: 0,
                });
            }
            self.y -= h * 1.5;
        }
    }

    fn gap(&mut self, mm: f64) {
        self.y -= mm;
    }
}

/// Width of a character in units of one Latin letter: East Asian full-width characters take two.
fn units(c: char) -> usize {
    match c as u32 {
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

fn width_of(w: &[char]) -> usize {
    w.iter().map(|c| units(*c)).sum()
}

/// Words kept whole where they fit; a word longer than the line is cut.
fn wrap(t: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for para in t.lines() {
        let mut cur = String::new();
        let mut len = 0usize;
        for word in para.split_whitespace() {
            let mut w: Vec<char> = word.chars().collect();
            while width_of(&w) > width {
                if len > 0 {
                    out.push(std::mem::take(&mut cur));
                    len = 0;
                }
                let (mut n, mut u) = (0, 0);
                while n < w.len() && u + units(w[n]) <= width {
                    u += units(w[n]);
                    n += 1;
                }
                let rest = w.split_off(n.max(1));
                out.push(w.iter().collect());
                w = rest;
            }
            let wl = width_of(&w);
            if len > 0 && len + 1 + wl > width {
                out.push(std::mem::take(&mut cur));
                len = 0;
            }
            if len > 0 {
                cur.push(' ');
                len += 1;
            }
            cur.extend(w);
            len += wl;
        }
        if !cur.is_empty() || para.trim().is_empty() {
            out.push(cur);
        }
    }
    out
}

/// A PDF of the report on A4 pages: summary, then per specification its counts and failing
/// elements (at most 150 each; the HTML and the workbook list more).
pub fn pdf(r: &Report, source_name: &str) -> Result<Vec<u8>, String> {
    pdf_with(r, source_name, &Labels::default())
}

pub fn pdf_with(r: &Report, source_name: &str, l: &Labels) -> Result<Vec<u8>, String> {
    crate::pdf::export_pdf(&pdf_pages(r, source_name, l)).map_err(|e| e.to_string())
}

/// The pages of the PDF report as drawing items, before they are written.
fn pdf_pages(r: &Report, source_name: &str, l: &Labels) -> Vec<crate::pdf::Sheet> {
    let ink = [29, 35, 48];
    let mute = [91, 100, 117];
    let good = [20, 115, 58];
    let bad = [168, 38, 28];
    let mut p = Pager::new();
    let title = if r.title.is_empty() { &l.report } else { &r.title };
    p.text(title, 6.0, 0.0, ink);
    p.text(&format!("{}: {}", l.source, source_name), 3.4, 0.0, mute);
    p.text(&format!("{}: {}", l.elements_checked, r.elements), 3.4, 0.0, mute);
    let sum = fill(&l.specs_pass, &[("ok", &r.passed_specs().to_string()), ("n", &r.specs.len().to_string())]);
    p.gap(2.0);
    p.text(&sum, 4.2, 0.0, ink);
    if let Some(t) = l.lost(r) {
        p.text(&t, 3.4, 0.0, bad);
    }
    for x in &r.specs {
        if p.full() {
            break;
        }
        p.gap(4.0);
        let (word, rgb) = if x.ok() { (&l.pass, good) } else { (&l.fail, bad) };
        p.text(&format!("{} [{}]", l.spec_name(x), word), 4.2, 0.0, rgb);
        let counts = format!(
            "{}: {} | {}: {} | {}: {} | {}: {}",
            l.cardinality,
            l.card(x.card),
            l.applicable,
            x.applicable.len(),
            l.passed,
            x.passed(),
            l.failing,
            x.fails.len()
        );
        p.text(&counts, 3.4, 3.0, mute);
        p.text(&fill(&l.applies, &[("what", &x.applies_to)]), 3.4, 3.0, mute);
        if !x.instructions.is_empty() {
            p.text(&format!("{}: {}", l.instructions, x.instructions), 3.4, 3.0, mute);
        }
        if let Some(n) = l.note(x) {
            p.text(n, 3.4, 3.0, bad);
        }
        if !x.unknown.is_empty() {
            p.text(&fill(&l.not_checked, &[("what", &x.unknown.join(", "))]), 3.4, 3.0, bad);
        }
        for f in x.fails.iter().take(PDF_ROWS) {
            let why: Vec<String> = f.reasons.iter().map(|w| l.reason_text(w)).collect();
            p.text(&format!("{} ({}:{}): {}", f.label, f.key.0, f.key.1, why.join("; ")), 3.2, 6.0, ink);
        }
        if x.fails.len() > PDF_ROWS {
            let more = (x.fails.len() - PDF_ROWS).to_string();
            p.text(&fill(&l.more, &[("n", &more)]), 3.2, 6.0, mute);
        }
    }
    p.gap(4.0);
    p.text(&l.basis, 3.0, 0.0, mute);
    p.pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{Fail, Reason, Report, SpecResult};

    fn rep() -> Report {
        let spec = |name: &str, nfail: usize| SpecResult {
            name: name.to_string(),
            description: String::new(),
            instructions: "Fill <b>it</b>".to_string(),
            card: Card::Required,
            applies_to: "IfcWall".to_string(),
            applicable: (0..5).map(|i| ("wall".to_string(), i)).collect(),
            fails: (0..nfail)
                .map(|i| Fail {
                    key: ("wall".to_string(), i as i64),
                    label: format!("Wall <{i}> & co"),
                    reasons: vec![Reason {
                        code: "missing",
                        facet: "Pset_WallCommon.FireRating".to_string(),
                        found: vec![],
                    }],
                })
                .collect(),
            unknown: vec![],
        };
        Report { title: "T".to_string(), specs: vec![spec("A", 0), spec("B", ROWS_MAX + 5)], elements: 5, unread: vec![] }
    }

    #[test]
    fn html_is_escaped_and_capped() {
        let h = html(&rep(), "x<y>.ids");
        assert!(h.contains("x&lt;y&gt;.ids"));
        assert!(h.contains("Fill &lt;b&gt;it&lt;/b&gt;"));
        assert!(!h.contains("<b>it</b>"));
        assert!(h.contains("Wall &lt;1&gt; &amp; co"));
        assert!(h.contains("and 5 more not listed here"));
        assert_eq!(h.matches("<tr><td>").count(), ROWS_MAX);
        assert!(h.contains("prefers-color-scheme:dark"));
    }

    #[test]
    fn xlsx_is_a_zip_with_three_sheets() {
        let b = xlsx(&rep()).unwrap();
        assert_eq!(&b[..2], b"PK");
        let s = String::from_utf8_lossy(&b);
        assert!(s.contains("xl/worksheets/sheet3.xml"));
    }

    #[test]
    fn wrap_cuts_long_words_and_keeps_short_ones() {
        let w = wrap("aaaa bbbb cccccccccc", 8);
        assert_eq!(w, vec!["aaaa", "bbbb", "cccccccc", "cc"]);
    }

    /// A report with many failing elements, long reasons and a name of wide characters.
    fn long_rep() -> Report {
        let mut r = rep();
        r.specs[1].name = "\u{58c1}\u{306f}\u{8010}\u{706b}\u{6027}\u{80fd}\u{3092}\u{793a}\u{3059}\u{3053}\u{3068}".repeat(6);
        for (i, f) in r.specs[1].fails.iter_mut().enumerate() {
            f.label = format!("W{i:04} {}", "long-element-name ".repeat(5));
            f.reasons[0].facet = format!("Pset_WallCommon.VeryLongPropertyNameWithoutAnySpaces{i}{}", "X".repeat(70));
        }
        r
    }

    /// Where the estimated right end of a text line lies, as the layout estimates it: a Latin
    /// letter is 0.6 of the text height wide and a full-width character twice that.
    fn right_end(x: f64, h: f64, s: &str) -> f64 {
        x + width_of(&s.chars().collect::<Vec<_>>()) as f64 * 0.6 * h
    }

    #[test]
    fn pdf_text_stays_inside_the_margins_and_the_list_runs_on_to_the_next_page() {
        let r = long_rep();
        let pages = pdf_pages(&r, "x.ids", &Labels::default());
        assert!(pages.len() >= 3, "{} pages", pages.len());
        let mut lines = 0;
        for (n, pg) in pages.iter().enumerate() {
            assert!(!pg.items.is_empty(), "page {n} is empty");
            for it in &pg.items {
                let crate::pdf::Item::Text { pos, height_mm, string, .. } = it else { continue };
                assert!(pos[0] >= MARGIN - 1e-9, "left margin: {string}");
                assert!(pos[1] >= MARGIN - 1e-9 && pos[1] <= PAGE_H - MARGIN + 1e-9, "page {n}: y {} of {string}", pos[1]);
                let end = right_end(pos[0], *height_mm, string);
                assert!(end <= PAGE_W - MARGIN + 1e-9, "page {n}: {string} ends at {end:.1} mm");
                lines += usize::from(string.starts_with('W') && string.contains("long-element-name"));
            }
        }
        // every failing element up to the cap is on some page, none twice
        assert!(lines >= PDF_ROWS, "{lines} element lines for {PDF_ROWS} rows");
        assert!(pages.last().is_some_and(|p| p.items.len() > 1));
        preview(&pages);
    }

    #[test]
    fn full_width_characters_count_twice_when_a_line_is_cut() {
        let w = wrap("\u{58c1}\u{58c1}\u{58c1}\u{58c1}\u{58c1}", 6);
        assert_eq!(w, vec!["\u{58c1}\u{58c1}\u{58c1}", "\u{58c1}\u{58c1}"]);
    }

    /// A map of the first pages (one bar per text line, the margins framed) as a PNG, base64 in
    /// the log of a CI run, so the layout can be looked at without a PDF viewer.
    fn preview(pages: &[crate::pdf::Sheet]) {
        if std::env::var("CI").is_err() {
            return;
        }
        let (k, shown) = (2.0, pages.len().min(3));
        let (pw, ph) = ((PAGE_W * k) as usize, (PAGE_H * k) as usize);
        let (w, h) = (pw * shown + 4 * (shown - 1), ph);
        let mut px = vec![255u8; w * h * 3];
        let mut put = |x: usize, y: usize, c: [u8; 3]| {
            if x < w && y < h {
                px[(y * w + x) * 3..][..3].copy_from_slice(&c);
            }
        };
        for (n, pg) in pages.iter().take(shown).enumerate() {
            let ox = n * (pw + 4);
            let (m0, m1) = ((MARGIN * k) as usize, ((PAGE_W - MARGIN) * k) as usize);
            let (t0, t1) = ((MARGIN * k) as usize, ((PAGE_H - MARGIN) * k) as usize);
            for x in m0..=m1 {
                put(ox + x, t0, [150, 190, 255]);
                put(ox + x, t1, [150, 190, 255]);
            }
            for y in t0..=t1 {
                put(ox + m0, y, [150, 190, 255]);
                put(ox + m1, y, [150, 190, 255]);
            }
            for x in 0..pw {
                put(ox + x, 0, [120, 120, 120]);
                put(ox + x, ph - 1, [120, 120, 120]);
            }
            for it in &pg.items {
                let crate::pdf::Item::Text { pos, height_mm, string, rgb, .. } = it else { continue };
                let x0 = (pos[0] * k) as usize;
                let x1 = (right_end(pos[0], *height_mm, string) * k) as usize;
                let y1 = ((PAGE_H - pos[1]) * k) as usize;
                let y0 = y1.saturating_sub((height_mm * 0.7 * k) as usize);
                for y in y0..y1 {
                    for x in x0..x1 {
                        put(ox + x, y, [rgb[0] / 2 + 100, rgb[1] / 2 + 100, rgb[2] / 2 + 100]);
                    }
                }
            }
        }
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            if let Ok(mut wr) = e.write_header() {
                let _ = wr.write_image_data(&px);
            }
        }
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::new();
        for c in out.chunks(3) {
            let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= c.len() {
                    b64.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    b64.push('=');
                }
            }
        }
        use std::io::Write as _;
        let _ = std::io::stderr().write_all(format!("IDSPDFPAGE {b64}\n").as_bytes());
    }

    #[test]
    fn pdf_starts_with_the_header() {
        let b = pdf(&rep(), "x.ids").unwrap();
        assert_eq!(&b[..5], b"%PDF-");
    }
}
