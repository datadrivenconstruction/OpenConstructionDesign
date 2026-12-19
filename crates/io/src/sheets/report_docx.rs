// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents as one Word file: headings are styles with Word's own numbering, so a
//! person can go on writing in it; contents, header and page numbers are fields. Right-to-left
//! languages get right-to-left paragraphs and tables.

use std::io::{Cursor, Write};

use ddc_model::Model;

use super::report::{col_widths, document, figures, Block, Document};
use super::report_facts::me;
use super::report_pics::{count, pictures, Picture};
use super::{LengthUnits, SheetError};
use crate::job::Progress;
use crate::pdf;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
const CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006";
/// About 200 dots an inch: sharp in print, small in the file.
const PX_PER_MM: f64 = 8.0;
/// Text width of A4 with the margins below and the label column, in twentieths of a point.
const TEXT_W: u32 = 9638;
const LABEL_W: u32 = 3288;

/// Text safe inside XML: escaped, without the control characters XML 1.0 has no place for.
pub(super) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push(c),
            c if c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// A run reads from the right only with letters that do: a date, a number or a project code in a
/// right-to-left document keeps its order.
pub(super) fn rtl_run(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

struct Doc {
    rtl: bool,
    marks: usize,
    body: String,
    /// PNG files of the pictures, in order.
    pics: Vec<Vec<u8>>,
}

impl Doc {
    /// A run; `style` is a character style or empty.
    fn run(&self, s: &str, style: &str) -> String {
        let mut p = String::new();
        if !style.is_empty() {
            p.push_str(&format!("<w:rStyle w:val=\"{style}\"/>"));
        }
        if self.rtl && rtl_run(s) {
            p.push_str("<w:rtl/>");
        }
        format!("<w:r><w:rPr>{p}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(s))
    }

    fn para(&self, style: &str, more: &str, inner: &str) -> String {
        let bidi = if self.rtl { "<w:bidi/>" } else { "" };
        format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{more}{bidi}</w:pPr>{inner}</w:p>")
    }

    fn text(&mut self, style: &str, s: &str) {
        for l in s.split('\n') {
            let p = self.para(style, "", &self.run(l, ""));
            self.body.push_str(&p);
        }
    }

    /// A numbered heading of the list `num`, with the bookmark the contents point to.
    fn heading(&mut self, num: usize, s: &str) {
        self.marks += 1;
        let id = self.marks;
        let inner =
            format!("<w:bookmarkStart w:id=\"{id}\" w:name=\"_Toc{id}\"/>{}<w:bookmarkEnd w:id=\"{id}\"/>", self.run(s, ""));
        let list = format!("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{num}\"/></w:numPr>");
        let p = self.para("Heading1", &list, &inner);
        self.body.push_str(&p);
    }

    /// The contents as a field with its present entries: right at once, and Word can update it.
    fn contents(&mut self, titles: &[String]) {
        let fld = |k: &str| format!("<w:r><w:fldChar w:fldCharType=\"{k}\"/></w:r>");
        for (i, t) in titles.iter().enumerate() {
            let mark = self.marks + i + 1;
            let mut inner = String::new();
            if i == 0 {
                inner.push_str(&fld("begin"));
                // the field covers this document alone: its headings carry the bookmark below
                let code = format!(" TOC \\b _Doc{mark} \\h \\n \\o \"1-1\" ");
                inner.push_str(&format!("<w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>", esc(&code)));
                inner.push_str(&fld("separate"));
            }
            inner.push_str(&format!("<w:hyperlink w:anchor=\"_Toc{mark}\">{}</w:hyperlink>", self.run(t, "")));
            if i + 1 == titles.len() {
                inner.push_str(&fld("end"));
            }
            let p = self.para("TOC1", "", &inner);
            self.body.push_str(&p);
        }
    }

    fn table(&mut self, rows: &[(String, String)], style: &str) {
        let side = if self.rtl { "<w:bidiVisual/>" } else { "" };
        let mut t = format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"Facts\"/>{side}<w:tblW w:w=\"{TEXT_W}\" w:type=\"dxa\"/>\
             <w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"{LABEL_W}\"/>\
             <w:gridCol w:w=\"{}\"/></w:tblGrid>",
            TEXT_W - LABEL_W
        );
        for (label, value) in rows {
            t.push_str("<w:tr><w:trPr><w:cantSplit/></w:trPr>");
            for (w, s, c) in [(LABEL_W, label, "Label"), (TEXT_W - LABEL_W, value, style)] {
                let p = self.para("Cell", "", &self.run(s, c));
                t.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/></w:tcPr>{p}</w:tc>"));
            }
            t.push_str("</w:tr>");
        }
        t.push_str("</w:tbl>");
        self.put_table(&t);
    }

    /// Two tables in a row would grow together in Word without a paragraph between them.
    fn put_table(&mut self, t: &str) {
        if self.body.ends_with("</w:tbl>") {
            self.body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Cell\"/></w:pPr></w:p>");
        }
        self.body.push_str(t);
    }

    /// A table with a header row Word repeats on every page.
    fn grid(&mut self, head: &[String], rows: &[Vec<String>]) {
        let mm = col_widths(head, rows, 3.5, 170.0);
        let sum: f64 = mm.iter().sum();
        let widths: Vec<u32> = mm.iter().map(|w| (w / sum.max(1.0) * f64::from(TEXT_W)) as u32).collect();
        let (side, bidi) = if self.rtl { ("<w:bidiVisual/>", "<w:bidi/>") } else { ("", "") };
        let mut t = format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"Facts\"/>{side}<w:tblW w:w=\"{TEXT_W}\" w:type=\"dxa\"/>\
             <w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid>"
        );
        widths.iter().for_each(|w| t.push_str(&format!("<w:gridCol w:w=\"{w}\"/>")));
        t.push_str("</w:tblGrid>");
        // Word turns "right" over in a right-to-left paragraph: the far side in both directions
        let far = |k: usize| if k > 0 && figures(rows, k) { "<w:jc w:val=\"right\"/>" } else { "" };
        let head = std::iter::once((head, "<w:tblHeader/>", "Label"));
        for (cells, more, style) in head.chain(rows.iter().map(|r| (r.as_slice(), "", ""))) {
            t.push_str(&format!("<w:tr><w:trPr><w:cantSplit/>{more}</w:trPr>"));
            for (k, (s, w)) in cells.iter().zip(&widths).enumerate() {
                let p = format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"Cell\"/>{bidi}{}</w:pPr>{}</w:p>",
                    far(k),
                    self.run(s, style)
                );
                t.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/></w:tcPr>{p}</w:tc>"));
            }
            t.push_str("</w:tr>");
        }
        t.push_str("</w:tbl>");
        self.put_table(&t);
    }

    /// A picture in the line with its caption; the caption stays on the page of the picture.
    fn picture(&mut self, p: &Picture) -> Result<(), SheetError> {
        self.pics.push(crate::svg::png(&pdf::picture(&p.sheet, PX_PER_MM)).map_err(SheetError)?);
        let n = self.pics.len();
        let emu = |mm: f64| (mm * 36_000.0).round() as i64;
        let (w, h) = (emu(p.sheet.width_mm), emu(p.sheet.height_mm));
        let alt = esc(&p.caption);
        let inner = format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/>\
             <wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{alt}\"/><a:graphic><a:graphicData uri=\"{DRAW}/picture\">\
             <pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"image{n}.png\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill>\
             <a:blip r:embed=\"rIdP{n}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm>\
             <a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
             </pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        );
        let picture = self.para("Picture", "", &inner);
        self.body.push_str(&picture);
        self.text("Caption", &p.caption);
        Ok(())
    }

    fn document(&mut self, d: &Document, num: usize, pics: &[Picture]) -> Result<(), SheetError> {
        self.text("Title", &d.title);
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
        let shown: Vec<String> = titles.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect();
        self.contents(&shown);
        // ids of their own, past any heading's
        let own = 100_000 + self.marks;
        self.body.push_str(&format!("<w:bookmarkStart w:id=\"{own}\" w:name=\"_Doc{}\"/>", self.marks + 1));
        for s in &d.sections {
            self.heading(num, &s.title);
            if !s.prose.is_empty() {
                self.text("BodyText", &s.prose);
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
            self.heading(num, d.open_title());
            self.table(&open, "OpenPoint");
        }
        self.body.push_str(&format!("<w:bookmarkEnd w:id=\"{own}\"/>"));
        Ok(())
    }
}

fn styles(rtl: bool, lang: &str) -> String {
    let bidi = if rtl { "<w:bidi/>" } else { "" };
    let lang = esc(lang);
    let para = |id: &str, name: &str, ppr: &str, rpr: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/>\
             <w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>"
        )
    };
    let size = |n: u32| format!("<w:sz w:val=\"{n}\"/><w:szCs w:val=\"{n}\"/>");
    let word = |id: &str, name: &str, color: &str| {
        format!(
            "<w:style w:type=\"character\" w:customStyle=\"1\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>\
             <w:rPr><w:color w:val=\"{color}\"/></w:rPr></w:style>"
        )
    };
    let mut s = format!(
        "{HEAD}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Arial\"/>{}\
         <w:lang w:val=\"{lang}\" w:eastAsia=\"{lang}\" w:bidi=\"{lang}\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr>{bidi}<w:spacing w:after=\"120\" w:line=\"264\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault>\
         </w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>",
        size(21)
    );
    s.push_str(&para("Title", "Title", "<w:pageBreakBefore/><w:spacing w:after=\"60\"/>", &size(44)));
    let soft = |n: u32| format!("<w:color w:val=\"5A5A5A\"/>{}", size(n));
    s.push_str(&para("Subtitle", "Subtitle", "<w:spacing w:after=\"240\"/>", &soft(26)));
    let rule = "<w:keepNext/><w:pBdr><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"2\" w:color=\"A0A0A0\"/></w:pBdr>\
                <w:spacing w:before=\"320\" w:after=\"120\"/><w:outlineLvl w:val=\"0\"/>";
    s.push_str(&para("Heading1", "heading 1", rule, &format!("<w:b/><w:bCs/>{}", size(28))));
    s.push_str(&para("BodyText", "Body Text", "<w:spacing w:after=\"140\"/>", ""));
    s.push_str(&para("Note", "Note", "", "<w:color w:val=\"5A5A5A\"/>"));
    s.push_str(&para("Cell", "Table Cell", "<w:spacing w:before=\"30\" w:after=\"30\"/>", &size(20)));
    s.push_str(&para("Picture", "Picture", "<w:keepNext/><w:spacing w:before=\"120\" w:after=\"60\"/><w:jc w:val=\"center\"/>", ""));
    s.push_str(&para("Caption", "caption", "<w:spacing w:after=\"200\"/><w:jc w:val=\"center\"/>", &soft(18)));
    s.push_str(&para("TOC1", "toc 1", "<w:spacing w:after=\"40\"/>", ""));
    s.push_str(&para("Header", "header", "<w:spacing w:after=\"0\"/>", &soft(17)));
    s.push_str(&para("Footer", "footer", "<w:spacing w:after=\"0\"/><w:jc w:val=\"center\"/>", &soft(17)));
    s.push_str(&word("Label", "Fact Label", "5A5A5A"));
    s.push_str(&word("OpenPoint", "Open Point", "B05000"));
    s.push_str(
        "<w:style w:type=\"table\" w:customStyle=\"1\" w:styleId=\"Facts\"><w:name w:val=\"Facts\"/><w:tblPr><w:tblBorders>\
         <w:insideH w:val=\"single\" w:sz=\"2\" w:space=\"0\" w:color=\"D9D9D9\"/></w:tblBorders><w:tblCellMar>\
         <w:left w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"113\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style></w:styles>",
    );
    s
}

/// One list per document: each starts its chapters at 1.
fn numbering(n: usize) -> String {
    let mut s = format!("{HEAD}<w:numbering {NS}>");
    for i in 1..=n {
        s.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\">\
             <w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:suff w:val=\"space\"/><w:lvlText w:val=\"%1.\"/>\
             <w:lvlJc w:val=\"left\"/></w:lvl></w:abstractNum>"
        ));
    }
    for i in 1..=n {
        s.push_str(&format!("<w:num w:numId=\"{i}\"><w:abstractNumId w:val=\"{i}\"/></w:num>"));
    }
    s + "</w:numbering>"
}

fn field(name: &str) -> String {
    format!("<w:fldSimple w:instr=\" {name} \"><w:r><w:t>1</w:t></w:r></w:fldSimple>")
}

/// One Word file with the documents of `keys`, each from a page of its own; `lang` is the
/// language tag of the document for spelling and hyphenation.
pub fn documents_docx(
    m: &Model,
    keys: &[&str],
    units: LengthUnits,
    text: &dyn Fn(&str) -> String,
    lang: &str,
) -> Result<Vec<u8>, SheetError> {
    documents_docx_ctl(m, keys, units, text, lang, None)
}

/// [`documents_docx`] that counts its pictures in `ctl` and stops when that is cancelled.
pub fn documents_docx_ctl(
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
    let mut w = Doc { rtl, marks: 0, body: String::new(), pics: vec![] };
    for (i, d) in docs.iter().enumerate() {
        w.document(d, i + 1, &pictures(m, d, units, text, ctl)?)?;
    }
    let project = docs.first().map_or("", |d| d.project.as_str());
    let name = docs.iter().map(|d| d.title.as_str()).collect::<Vec<_>>().join(", ");
    let body = format!(
        "{HEAD}<w:document {NS} xmlns:wp=\"{DRAW}/wordprocessingDrawing\" xmlns:a=\"{DRAW}/main\" \
         xmlns:pic=\"{DRAW}/picture\"><w:body>{}<w:p/><w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId3\"/>\
         <w:footerReference w:type=\"default\" r:id=\"rId4\"/><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
         <w:pgMar w:top=\"1304\" w:right=\"1134\" w:bottom=\"1134\" w:left=\"1134\" w:header=\"624\" w:footer=\"567\" w:gutter=\"0\"/>\
         {}</w:sectPr></w:body></w:document>",
        w.body,
        if rtl { "<w:bidi/>" } else { "" }
    );
    let header = format!("{HEAD}<w:hdr {NS}>{}</w:hdr>", w.para("Header", "", &w.run(project, "")));
    let pages = format!("{}<w:r><w:t xml:space=\"preserve\"> / </w:t></w:r>{}", field("PAGE"), field("NUMPAGES"));
    // "3 / 9" stays in that order on pages of either direction
    let footer = format!("{HEAD}<w:ftr {NS}><w:p><w:pPr><w:pStyle w:val=\"Footer\"/><w:bidi w:val=\"0\"/></w:pPr>{pages}</w:p></w:ftr>");
    let part = |n: &str, t: &str| format!("<Override PartName=\"/{n}\" ContentType=\"{t}+xml\"/>");
    let types = format!(
        "{HEAD}<Types xmlns=\"{PKG}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>{}{}{}{}{}{}</Types>",
        part("word/document.xml", &format!("{CT}.document.main")),
        part("word/styles.xml", &format!("{CT}.styles")),
        part("word/numbering.xml", &format!("{CT}.numbering")),
        part("word/header1.xml", &format!("{CT}.header")),
        part("word/footer1.xml", &format!("{CT}.footer")),
        part("docProps/core.xml", "application/vnd.openxmlformats-package.core-properties"),
    );
    let rels = |list: &[(&str, String, &str)]| {
        let one = |(id, kind, to): &(&str, String, &str)| format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{to}\"/>");
        format!("{HEAD}<Relationships xmlns=\"{PKG}/relationships\">{}</Relationships>", list.iter().map(one).collect::<String>())
    };
    let core = format!(
        "{HEAD}<cp:coreProperties xmlns:cp=\"{PKG}/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
         <dc:title>{}</dc:title><dc:subject>{}</dc:subject><dc:language>{}</dc:language></cp:coreProperties>",
        esc(&name),
        esc(project),
        esc(lang)
    );
    let names: Vec<(String, String)> =
        (1..=w.pics.len()).map(|n| (format!("rIdP{n}"), format!("media/image{n}.png"))).collect();
    let mut parts = vec![
        ("rId1", format!("{REL}/styles"), "styles.xml"),
        ("rId2", format!("{REL}/numbering"), "numbering.xml"),
        ("rId3", format!("{REL}/header"), "header1.xml"),
        ("rId4", format!("{REL}/footer"), "footer1.xml"),
    ];
    parts.extend(names.iter().map(|(id, file)| (id.as_str(), format!("{REL}/image"), file.as_str())));
    let files = [
        ("[Content_Types].xml", types),
        (
            "_rels/.rels",
            rels(&[
                ("rId1", format!("{REL}/officeDocument"), "word/document.xml"),
                ("rId2", format!("{PKG}/relationships/metadata/core-properties"), "docProps/core.xml"),
            ]),
        ),
        (
            "word/_rels/document.xml.rels",
            rels(&parts),
        ),
        ("docProps/core.xml", core),
        ("word/document.xml", body),
        ("word/styles.xml", styles(rtl, lang)),
        ("word/numbering.xml", numbering(docs.len())),
        ("word/header1.xml", header),
        ("word/footer1.xml", footer),
    ];
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, data) in &files {
        z.start_file(*n, opt).map_err(me)?;
        z.write_all(data.as_bytes()).map_err(me)?;
    }
    for ((_, name), png) in names.iter().zip(&w.pics) {
        z.start_file(format!("word/{name}"), opt).map_err(me)?;
        z.write_all(png).map_err(me)?;
    }
    Ok(z.finish().map_err(me)?.into_inner())
}
