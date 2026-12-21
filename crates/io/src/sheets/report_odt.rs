// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents as one OpenDocument text file (ODF 1.3), the same content and layout as the
//! Word file: numbered headings, tables with a repeating header row, pictures in the line,
//! header with the project and page numbers in the footer. Right-to-left languages get
//! right-to-left pages, paragraphs and tables.


use ddc_model::Model;

use super::report::{col_widths, document, figures, Block, Document};
use super::report_docx::esc;
use super::report_pics::{count, pictures, Picture};
use super::{LengthUnits, SheetError};
use crate::job::Progress;
use crate::pdf;

const MIME: &str = "application/vnd.oasis.opendocument.text";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
/// Namespaces every part of the package may use.
const NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
    xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
    xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
    xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
    xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
    xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
    xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
    xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
    xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\" \
    xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
    office:version=\"1.3\"";
/// About 200 dots an inch: sharp in print, small in the file.
const PX_PER_MM: f64 = 8.0;
/// Text width of A4 with the margins of the page layout, and the label column of a facts table.
const TEXT_MM: f64 = 170.0;
const LABEL_MM: f64 = 58.0;

/// Text of a paragraph: escaped, with the spaces ODF would fold kept and tabs as tabs.
fn inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut spaces = 0usize;
    let flush = |out: &mut String, n: &mut usize| {
        if *n == 0 {
            return;
        }
        // a space after a character is plain; a leading one and the rest of a run are counted
        if out.is_empty() {
            out.push_str(&format!("<text:s text:c=\"{n}\"/>"));
        } else {
            out.push(' ');
            if *n > 1 {
                out.push_str(&format!("<text:s text:c=\"{}\"/>", *n - 1));
            }
        }
        *n = 0;
    };
    for c in s.chars() {
        match c {
            ' ' => spaces += 1,
            c if c < ' ' && c != '\t' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => spaces += 1,
            '\t' => {
                flush(&mut out, &mut spaces);
                out.push_str("<text:tab/>");
            }
            c => {
                flush(&mut out, &mut spaces);
                out.push_str(&esc(&c.to_string()));
            }
        }
    }
    flush(&mut out, &mut spaces);
    out
}

/// Language and country of a tag such as `de-CH`, for the styles.
fn lang_attrs(lang: &str, complex: bool) -> String {
    let mut it = lang.split(['-', '_']);
    let l = it.next().filter(|l| !l.is_empty()).unwrap_or("en");
    let c = it.find(|c| c.len() == 2 && c.chars().all(|c| c.is_ascii_alphabetic()));
    let (lk, ck) = if complex { ("style:language-complex", "style:country-complex") } else { ("fo:language", "fo:country") };
    let mut s = format!(" {lk}=\"{}\"", esc(l));
    if let Some(c) = c {
        s.push_str(&format!(" {ck}=\"{}\"", esc(&c.to_uppercase())));
    }
    s
}

struct Doc {
    rtl: bool,
    /// The contents is a field: the file holds one document.
    live: bool,
    tables: usize,
    body: String,
    /// Automatic styles of the content: widths of the columns of each table.
    autos: String,
    /// PNG files of the pictures, in order.
    pics: Vec<Vec<u8>>,
}

impl Doc {
    fn para(&self, style: &str, inner: &str) -> String {
        format!("<text:p text:style-name=\"{style}\">{inner}</text:p>")
    }

    fn text(&mut self, style: &str, s: &str) {
        for l in s.split('\n') {
            let p = self.para(style, &inline(l));
            self.body.push_str(&p);
        }
    }

    /// The contents. One document: a field of the file with its entries, which a program fills
    /// with page numbers when it updates; several documents share the file, and a field would
    /// list the headings of all, so each gets its entries as plain lines.
    fn contents(&mut self, titles: &[String]) {
        if !self.live {
            for (i, t) in titles.iter().enumerate() {
                self.text("ContentsEntry", &format!("{}. {t}", i + 1));
            }
            return;
        }
        let entries: String = titles
            .iter()
            .enumerate()
            .map(|(i, t)| self.para("ContentsEntry", &inline(&format!("{}. {t}", i + 1))))
            .collect();
        self.body.push_str(&format!(
            "<text:table-of-content text:name=\"Contents\" text:protected=\"false\"><text:table-of-content-source \
             text:outline-level=\"1\"><text:table-of-content-entry-template text:outline-level=\"1\" \
             text:style-name=\"ContentsEntry\"><text:index-entry-chapter text:display=\"number\"/>\
             <text:index-entry-span>. </text:index-entry-span><text:index-entry-text/>\
             <text:index-entry-tab-stop style:type=\"right\" style:leader-char=\".\"/><text:index-entry-page-number/>\
             </text:table-of-content-entry-template></text:table-of-content-source><text:index-body>{entries}\
             </text:index-body></text:table-of-content>"
        ));
    }

    /// A numbered heading; the first of a document starts the numbering again.
    fn heading(&mut self, s: &str, first: bool) {
        let restart = if first { " text:restart-numbering=\"true\" text:start-value=\"1\"" } else { "" };
        self.body.push_str(&format!(
            "<text:h text:style-name=\"Heading_20_1\" text:outline-level=\"1\"{restart}>{}</text:h>",
            inline(s)
        ));
    }

    /// Two tables in a row would look as one without a paragraph between them.
    fn put_table(&mut self, t: &str) {
        if self.body.ends_with("</table:table>") {
            let p = self.para("Cell", "");
            self.body.push_str(&p);
        }
        self.body.push_str(t);
    }

    /// A table of `widths` (millimetres): an optional header row the page repeats, then the rows
    /// as (text, paragraph style).
    fn grid_of(&mut self, widths: &[f64], head: Option<&[String]>, rows: &[Vec<(String, &'static str)>]) {
        self.tables += 1;
        let n = self.tables;
        let side = if self.rtl { " style:writing-mode=\"rl-tb\"" } else { "" };
        self.autos.push_str(&format!(
            "<style:style style:name=\"T{n}\" style:family=\"table\"><style:table-properties style:width=\"{TEXT_MM:.2}mm\" \
             table:align=\"margins\"{side}/></style:style>"
        ));
        let mut t = format!("<table:table table:name=\"Table{n}\" table:style-name=\"T{n}\">");
        for (k, w) in widths.iter().enumerate() {
            self.autos.push_str(&format!(
                "<style:style style:name=\"T{n}.{k}\" style:family=\"table-column\"><style:table-column-properties \
                 style:column-width=\"{w:.2}mm\"/></style:style>"
            ));
            t.push_str(&format!("<table:table-column table:style-name=\"T{n}.{k}\"/>"));
        }
        if let Some(h) = head {
            let cells: Vec<(&str, &str)> = h.iter().map(|s| (s.as_str(), "CellLabel")).collect();
            t.push_str(&format!("<table:table-header-rows>{}</table:table-header-rows>", self.row(&cells)));
        }
        for r in rows {
            let cells: Vec<(&str, &str)> = r.iter().map(|(s, st)| (s.as_str(), *st)).collect();
            t.push_str(&self.row(&cells));
        }
        t.push_str("</table:table>");
        self.put_table(&t);
    }

    /// A row of (text, paragraph style) cells.
    fn row(&self, cells: &[(&str, &str)]) -> String {
        let one = |(s, style): &(&str, &str)| {
            format!(
                "<table:table-cell table:style-name=\"Box\" office:value-type=\"string\">{}</table:table-cell>",
                self.para(style, &inline(s))
            )
        };
        format!("<table:table-row table:style-name=\"Row\">{}</table:table-row>", cells.iter().map(one).collect::<String>())
    }

    fn table(&mut self, rows: &[(String, String)], style: &'static str) {
        let rows: Vec<Vec<(String, &'static str)>> = rows
            .iter()
            .map(|(a, b)| vec![(a.clone(), "CellLabel"), (b.clone(), if style.is_empty() { "Cell" } else { style })])
            .collect();
        self.grid_of(&[LABEL_MM, TEXT_MM - LABEL_MM], None, &rows);
    }

    fn grid(&mut self, head: &[String], rows: &[Vec<String>]) {
        let mm = col_widths(head, rows, 3.5, TEXT_MM);
        let sum: f64 = mm.iter().sum();
        let widths: Vec<f64> = mm.iter().map(|w| w / sum.max(1.0) * TEXT_MM).collect();
        // the far side in both directions: `end` follows the direction of the paragraph
        let far = |k: usize| if k > 0 && figures(rows, k) { "CellNum" } else { "Cell" };
        let body: Vec<Vec<(String, &'static str)>> =
            rows.iter().map(|r| r.iter().enumerate().map(|(k, s)| (s.clone(), far(k))).collect()).collect();
        self.grid_of(&widths, Some(head), &body);
    }

    /// A picture in the line with its caption.
    fn picture(&mut self, p: &Picture) -> Result<(), SheetError> {
        self.pics.push(crate::svg::png(&pdf::picture(&p.sheet, PX_PER_MM)).map_err(SheetError)?);
        let n = self.pics.len();
        let alt = esc(&p.caption);
        let frame = format!(
            "<draw:frame draw:style-name=\"Frame\" draw:name=\"Picture {n}\" text:anchor-type=\"as-char\" \
             svg:width=\"{:.2}mm\" svg:height=\"{:.2}mm\"><draw:image xlink:href=\"Pictures/image{n}.png\" \
             xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/><svg:title>{alt}</svg:title></draw:frame>",
            p.sheet.width_mm, p.sheet.height_mm
        );
        let picture = self.para("Picture", &frame);
        self.body.push_str(&picture);
        self.text("Caption", &p.caption);
        Ok(())
    }

    fn document(&mut self, d: &Document, first: bool, pics: &[Picture]) -> Result<(), SheetError> {
        self.text(if first { "Title" } else { "TitleNext" }, &d.title);
        if !d.project.is_empty() {
            self.text("Subtitle", &d.project);
        }
        if !d.cover.is_empty() {
            self.table(&d.cover, "");
        }
        let open = d.open_points();
        let mut titles: Vec<String> = d.sections.iter().map(|s| s.title.clone()).collect();
        if !open.is_empty() {
            titles.push(d.open_title().to_string());
        }
        self.contents(&titles);
        let mut first_heading = true;
        for s in &d.sections {
            self.heading(&s.title, std::mem::take(&mut first_heading));
            if !s.prose.is_empty() {
                self.text("Text_20_body", &s.prose);
            }
            for b in d.blocks(s, pics) {
                match b {
                    Block::Note(v) => self.text("Note", &v),
                    Block::Facts(rows) => self.table(&rows, ""),
                    Block::Grid { head, rows } => self.grid(&head, &rows),
                    Block::Picture(k) => self.picture(&pics[k])?,
                }
            }
        }
        if !open.is_empty() {
            self.heading(d.open_title(), std::mem::take(&mut first_heading));
            self.table(&open, "CellOpen");
        }
        Ok(())
    }
}

/// `styles.xml`: paragraph styles, the numbering of the headings, the page with its header and
/// footer. The direction of the pages is set once for the whole document.
fn styles(rtl: bool, lang: &str, project: &str) -> String {
    let dir = if rtl { " style:writing-mode=\"rl-tb\"" } else { "" };
    let para = |name: &str, display: &str, parent: &str, p: &str, t: &str| {
        let parent = if parent.is_empty() { String::new() } else { format!(" style:parent-style-name=\"{parent}\"") };
        let display = if display.is_empty() { String::new() } else { format!(" style:display-name=\"{display}\"") };
        format!(
            "<style:style style:name=\"{name}\"{display} style:family=\"paragraph\"{parent} style:class=\"text\">\
             <style:paragraph-properties {p}/><style:text-properties {t}/></style:style>"
        )
    };
    let mut s = format!("{HEAD}<office:document-styles {NS}>");
    s.push_str(&format!(
        "<office:styles><style:default-style style:family=\"paragraph\"><style:paragraph-properties{dir} \
         fo:orphans=\"2\" fo:widows=\"2\"/><style:text-properties fo:font-family=\"Arial\" fo:font-size=\"10pt\"{}{}/>\
         </style:default-style>",
        lang_attrs(lang, false),
        lang_attrs(lang, true)
    ));
    s.push_str(&para("Standard", "", "", "fo:margin-top=\"0mm\" fo:margin-bottom=\"2mm\"", "fo:font-size=\"10pt\""));
    s.push_str(&para(
        "Title",
        "",
        "Standard",
        "fo:margin-top=\"0mm\" fo:margin-bottom=\"3mm\"",
        "fo:font-size=\"22pt\" fo:font-weight=\"bold\"",
    ));
    s.push_str(&para(
        "TitleNext",
        "Title (next document)",
        "Title",
        "fo:break-before=\"page\"",
        "fo:font-size=\"22pt\" fo:font-weight=\"bold\"",
    ));
    s.push_str(&para("Subtitle", "", "Standard", "fo:margin-bottom=\"6mm\"", "fo:font-size=\"12pt\" fo:color=\"#555555\""));
    s.push_str(
        &para(
            "Heading_20_1",
            "Heading 1",
            "Standard",
            "fo:margin-top=\"7mm\" fo:margin-bottom=\"2.5mm\" fo:keep-with-next=\"always\"",
            "fo:font-size=\"14pt\" fo:font-weight=\"bold\"",
        )
        .replacen("style:family=\"paragraph\"", "style:family=\"paragraph\" style:default-outline-level=\"1\"", 1),
    );
    s.push_str(&para("Text_20_body", "Text body", "Standard", "fo:margin-bottom=\"3mm\"", "fo:font-size=\"10pt\""));
    s.push_str(&para("ContentsEntry", "Contents entry", "Standard", "fo:margin-bottom=\"0.5mm\" fo:margin-left=\"4mm\"", "fo:font-size=\"10pt\""));
    s.push_str(&para("Note", "", "Standard", "fo:margin-bottom=\"3mm\"", "fo:font-size=\"9.5pt\" fo:font-style=\"italic\" fo:color=\"#555555\""));
    s.push_str(&para("Cell", "", "Standard", "fo:margin-top=\"0.6mm\" fo:margin-bottom=\"0.6mm\"", "fo:font-size=\"9.5pt\""));
    s.push_str(&para("CellLabel", "Cell label", "Cell", "", "fo:font-weight=\"bold\""));
    s.push_str(&para("CellNum", "Cell number", "Cell", "fo:text-align=\"end\"", "fo:font-size=\"9.5pt\""));
    s.push_str(&para("CellOpen", "Cell open point", "Cell", "", "fo:color=\"#9a3412\""));
    s.push_str(&para("Picture", "", "Standard", "fo:text-align=\"center\" fo:keep-with-next=\"always\" fo:margin-top=\"3mm\"", "fo:font-size=\"10pt\""));
    s.push_str(&para("Caption", "", "Standard", "fo:text-align=\"center\" fo:margin-bottom=\"4mm\"", "fo:font-size=\"9pt\" fo:color=\"#555555\""));
    s.push_str(&para("Header", "", "Standard", "fo:text-align=\"start\"", "fo:font-size=\"8.5pt\" fo:color=\"#555555\""));
    s.push_str(&para("Footer", "", "Standard", "fo:text-align=\"center\"", "fo:font-size=\"8.5pt\" fo:color=\"#555555\""));
    s.push_str(
        "<text:outline-style style:name=\"Outline\"><text:outline-level-style text:level=\"1\" style:num-suffix=\".\" \
         style:num-format=\"1\"><style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\">\
         <style:list-level-label-alignment text:label-followed-by=\"listtab\" text:list-tab-stop-position=\"10mm\" \
         fo:text-indent=\"-10mm\" fo:margin-left=\"10mm\"/></style:list-level-properties></text:outline-level-style>\
         </text:outline-style></office:styles>",
    );
    s.push_str(&format!(
        "<office:automatic-styles><style:page-layout style:name=\"pm1\"><style:page-layout-properties \
         fo:page-width=\"210mm\" fo:page-height=\"297mm\" style:print-orientation=\"portrait\" fo:margin-top=\"8mm\" \
         fo:margin-bottom=\"20mm\" fo:margin-left=\"20mm\" fo:margin-right=\"20mm\"{dir}/>\
         <style:header-style><style:header-footer-properties fo:min-height=\"6mm\" fo:margin-bottom=\"4mm\"/></style:header-style>\
         <style:footer-style><style:header-footer-properties fo:min-height=\"6mm\" fo:margin-top=\"4mm\"/></style:footer-style>\
         </style:page-layout></office:automatic-styles>"
    ));
    // "3 / 9" keeps that order on pages of either direction
    s.push_str(&format!(
        "<office:master-styles><style:master-page style:name=\"Standard\" style:page-layout-name=\"pm1\">\
         <style:header><text:p text:style-name=\"Header\">{}</text:p></style:header>\
         <style:footer><text:p text:style-name=\"Footer\"><text:page-number text:select-page=\"current\">1</text:page-number> / \
         <text:page-count>1</text:page-count></text:p></style:footer></style:master-page></office:master-styles>",
        inline(project)
    ));
    s + "</office:document-styles>"
}

/// One OpenDocument file with the documents of `keys`, each from a page of its own; `lang` is
/// the language tag of the document for spelling and hyphenation.
pub fn documents_odt(
    m: &Model,
    keys: &[&str],
    units: LengthUnits,
    text: &dyn Fn(&str) -> String,
    lang: &str,
) -> Result<Vec<u8>, SheetError> {
    documents_odt_ctl(m, keys, units, text, lang, None)
}

/// [`documents_odt`] that counts its pictures in `ctl` and stops when that is cancelled.
pub fn documents_odt_ctl(
    m: &Model,
    keys: &[&str],
    units: LengthUnits,
    text: &dyn Fn(&str) -> String,
    lang: &str,
    ctl: Option<&Progress>,
) -> Result<Vec<u8>, SheetError> {
    let docs = keys.iter().map(|k| document(m, k, units, text)).collect::<Result<Vec<_>, _>>()?;
    count(m, &docs, ctl)?;
    let rtl = docs.first().is_some_and(|d| pdf::first_strong_is_rtl(&d.title));
    let mut w = Doc { rtl, live: docs.len() == 1, tables: 0, body: String::new(), autos: String::new(), pics: vec![] };
    for (i, d) in docs.iter().enumerate() {
        w.document(d, i == 0, &pictures(m, d, units, text, ctl)?)?;
    }
    let project = docs.first().map_or("", |d| d.project.as_str());
    let name = docs.iter().map(|d| d.title.as_str()).collect::<Vec<_>>().join(", ");
    let content = format!(
        "{HEAD}<office:document-content {NS}><office:automatic-styles>\
         <style:style style:name=\"Box\" style:family=\"table-cell\"><style:table-cell-properties fo:padding=\"1mm\" \
         fo:border=\"0.5pt solid #9a9a9a\"/></style:style>\
         <style:style style:name=\"Row\" style:family=\"table-row\"><style:table-row-properties fo:keep-together=\"always\"/></style:style>\
         <style:style style:name=\"Frame\" style:family=\"graphic\"><style:graphic-properties style:vertical-pos=\"top\" \
         style:vertical-rel=\"baseline\" style:horizontal-pos=\"center\" style:horizontal-rel=\"paragraph\" \
         fo:padding=\"0mm\" fo:border=\"none\"/></style:style>{}</office:automatic-styles>\
         <office:body><office:text>{}</office:text></office:body></office:document-content>",
        w.autos, w.body
    );
    let meta = format!(
        "{HEAD}<office:document-meta {NS}><office:meta><dc:title>{}</dc:title><dc:subject>{}</dc:subject>\
         <dc:language>{}</dc:language></office:meta></office:document-meta>",
        esc(&name),
        esc(project),
        esc(lang)
    );
    let mut manifest = format!(
        "{HEAD}<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\
         <manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"{MIME}\"/>"
    );
    let entry = |p: &str, t: &str| format!("<manifest:file-entry manifest:full-path=\"{p}\" manifest:media-type=\"{t}\"/>");
    for p in ["content.xml", "styles.xml", "meta.xml"] {
        manifest.push_str(&entry(p, "text/xml"));
    }
    for n in 1..=w.pics.len() {
        manifest.push_str(&entry(&format!("Pictures/image{n}.png"), "image/png"));
    }
    manifest.push_str("</manifest:manifest>");
    let files = [
        ("META-INF/manifest.xml", manifest),
        ("content.xml", content),
        ("styles.xml", styles(rtl, lang, project)),
        ("meta.xml", meta),
    ];
    // the type goes first and unpacked, so that a program can tell the file without reading it
    let mut entries: Vec<(String, &[u8], bool)> = vec![("mimetype".into(), MIME.as_bytes(), false)];
    for (n, data) in &files {
        entries.push((n.to_string(), data.as_bytes(), true));
    }
    for (k, png) in w.pics.iter().enumerate() {
        entries.push((format!("Pictures/image{}.png", k + 1), png, false));
    }
    Ok(zip_package(&entries))
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// A zip package of (name, bytes, deflated) entries in this order, written by hand: ODF wants no
/// extra field on the first entry, `mimetype`, and none is written on any other.
fn zip_package(entries: &[(String, &[u8], bool)]) -> Vec<u8> {
    let mut out: Vec<u8> = vec![];
    let mut central: Vec<u8> = vec![];
    for (name, data, deflate) in entries {
        let packed = if *deflate { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
        let method: u16 = if *deflate { 8 } else { 0 };
        let (crc, at) = (crc32(data), out.len() as u32);
        let common = |v: &mut Vec<u8>| {
            v.extend(20u16.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            v.extend(method.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            // 2000-01-01 00:00: a reader takes the DOS date 1980-01-01 for no date and adds an extra field of its own
            v.extend(0x2821u16.to_le_bytes());
            v.extend(crc.to_le_bytes());
            v.extend((packed.len() as u32).to_le_bytes());
            v.extend((data.len() as u32).to_le_bytes());
            v.extend((name.len() as u16).to_le_bytes());
            v.extend(0u16.to_le_bytes());
        };
        out.extend(0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend(name.as_bytes());
        out.extend(&packed);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        common(&mut central);
        central.extend([0u8; 10]);
        central.extend(at.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let (start, n) = (out.len() as u32, entries.len() as u16);
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}
