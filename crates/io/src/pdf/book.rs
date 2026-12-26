// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Streamed multi-page PDF: a page is compressed and written to the file at once, only object
//! offsets and the character set stay in memory. The font is built up on the fly: CIDs are issued on a glyph's
//! first appearance and never change, so pages already written stay valid; the font subset,
//! page tree and catalog are written at the end.

use std::io::Write;

use subsetter::GlyphRemapper;

use super::font::FontSubset;
use super::writer::{
    begin, content, end, font_objects, num, sheet_images, type0_body,
    used_chars, validate, write_image, write_stream, write_utf16_hex, Fonts, EMBEDDED_FONT, PT_PER_MM,
};
use super::{Item, PdfError, PdfImage, Sheet};
use std::sync::Arc;

/// The program named in the document information of every PDF it writes.
pub const PRODUCER: &str = concat!("OpenConstructionDesign ", env!("CARGO_PKG_VERSION"));
const CATALOG: usize = 1;
const PAGES: usize = 2;
const F1: usize = 3;
const F1_NAME: &str = "AAAAAA+NotoSans";

/// A fallback font already used in the document.
struct Fallback {
    /// Index in the candidate list.
    source: usize,
    remap: GlyphRemapper,
    type0: usize,
}

/// A place in the document a bookmark and links lead to.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub title: String,
    /// Index of the page, from 0, and the height on it, mm from the bottom.
    pub page: usize,
    pub y: f64,
    /// A chapter under the last place that is none.
    pub chapter: bool,
}

pub struct PdfBook<W: Write> {
    places: Vec<Place>,
    /// Links of the next page: rectangle [x, y, w, h], mm, and the index of the place.
    links: Vec<([f64; 4], usize)>,
    /// What the viewer calls each page instead of its number; empty: the number.
    names: Vec<String>,
    w: W,
    pos: usize,
    /// Object offset by number − 1; 0 — the number is reserved, the object will be written later.
    offs: Vec<usize>,
    pages: Vec<usize>,
    /// (name, visibility, object).
    ocgs: Vec<(String, bool, usize)>,
    fonts: Option<Fonts>,
    remap: GlyphRemapper,
    fallbacks: Vec<Fallback>,
    candidates: Option<Vec<std::borrow::Cow<'static, [u8]>>>,
    /// Images already written to the file, and their object numbers.
    images: Vec<(Arc<PdfImage>, usize)>,
    broken: bool,
    /// Document information (title, producer) written at the end.
    info: Option<(String, String)>,
    /// Author and creation date (PDF date string) from the project information.
    credit: Option<(String, Option<String>)>,
}

/// `2026-12-09` or `09.12.2026` as the PDF date `D:20261209`; None for anything else.
pub fn pdf_date(s: &str) -> Option<String> {
    let s = s.trim();
    let num = |t: &str, n: usize| (t.len() == n && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u32>().ok()).flatten();
    let parts: Vec<&str> = s.split(['-', '.']).collect();
    let (y, m, d) = match (parts.as_slice(), s.contains('-')) {
        ([y, m, d], true) => (num(y, 4)?, num(m, 2)?, num(d, 2)?),
        ([d, m, y], false) => (num(y, 4)?, num(m, 2)?, num(d, 2)?),
        _ => return None,
    };
    ((1..=12).contains(&m) && (1..=31).contains(&d) && y >= 1900).then(|| format!("D:{y:04}{m:02}{d:02}"))
}

fn io_err(e: std::io::Error) -> PdfError {
    PdfError(e.to_string())
}

impl<W: Write> PdfBook<W> {
    pub fn new(mut w: W) -> Result<Self, PdfError> {
        let head = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n";
        w.write_all(head).map_err(io_err)?;
        Ok(PdfBook {
            w,
            pos: head.len(),
            offs: vec![0; F1],
            pages: vec![],
            ocgs: vec![],
            fonts: FontSubset::empty(EMBEDDED_FONT).map(|primary| Fonts {
                primary,
                fallbacks: vec![],
            }),
            remap: GlyphRemapper::new(),
            fallbacks: vec![],
            candidates: None,
            images: vec![],
            broken: false,
            info: None,
            credit: None,
            places: vec![],
            links: vec![],
            names: vec![],
        })
    }

    /// The document information a PDF viewer shows: its title and the program that made it.
    pub fn set_info(&mut self, title: &str, producer: &str) {
        self.info = Some((title.to_string(), producer.to_string()));
    }

    /// Bookmarks of the document, in reading order; links name a place by its index here.
    pub fn set_places(&mut self, places: Vec<Place>) {
        self.places = places;
    }

    /// Names of the pages, in order; a viewer shows them in place of the numbers.
    pub fn set_page_names(&mut self, names: Vec<String>) {
        self.names = names;
    }

    /// The page added next leads from the rectangle [x, y, w, h], mm, to a place.
    pub fn link_on_next_page(&mut self, rect: [f64; 4], place: usize) {
        self.links.push((rect, place));
    }

    /// Author and issue date from the project information; an empty author and an issue date
    /// that is not a date leave their entries out.
    pub fn set_credit(&mut self, author: &str, issue_date: &str) {
        self.credit = Some((author.trim().to_string(), pdf_date(issue_date)));
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Writing to the file failed: the document can no longer be assembled, unlike a single-page error.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// Page characters: the primary font first, whatever it lacks — the first suitable fallback.
    fn add_chars(&mut self, sh: &Sheet) {
        let Some(f) = &mut self.fonts else {
            return;
        };
        let used = used_chars(std::slice::from_ref(sh));
        let _ = f
            .primary
            .grow(EMBEDDED_FONT, &mut self.remap, used.iter().copied());
        let has = |s: &FontSubset, c: char| s.char_cid.get(&c).is_some_and(|&g| g != 0);
        let mut rest: Vec<char> = used
            .iter()
            .copied()
            .filter(|&c| {
                !c.is_whitespace()
                    && !c.is_control()
                    && !has(&f.primary, c)
                    && !f.fallbacks.iter().any(|s| has(s, c))
            })
            .collect();
        if rest.is_empty() {
            return;
        }
        let candidates = self.candidates.get_or_insert_with(super::embedded::candidates);
        let order = super::embedded::visit_order(candidates.len(), used.iter().any(|&c| super::embedded::is_kana(c)));
        for source in order {
            let bytes: &[u8] = &candidates[source];
            if rest.is_empty() {
                break;
            }
            let Ok(face) = ttf_parser::Face::parse(bytes, 0) else {
                continue;
            };
            let (mine, other): (Vec<char>, Vec<char>) =
                rest.iter().partition(|&&c| face.glyph_index(c).is_some());
            rest = other;
            if mine.is_empty() {
                continue;
            }
            let k = match self.fallbacks.iter().position(|s| s.source == source) {
                Some(k) => k,
                None => {
                    let Some(sub) = FontSubset::empty(bytes) else {
                        continue;
                    };
                    f.fallbacks.push(sub);
                    self.offs.push(0);
                    self.fallbacks.push(Fallback {
                        source,
                        remap: GlyphRemapper::new(),
                        type0: self.offs.len(),
                    });
                    self.fallbacks.len() - 1
                }
            };
            let _ = f.fallbacks[k].grow(bytes, &mut self.fallbacks[k].remap, mine);
        }
    }

    /// The font files in the order of the fonts: the primary, then the fallbacks.
    fn sources(&self) -> Vec<&[u8]> {
        let mut v: Vec<&[u8]> = vec![EMBEDDED_FONT];
        if let Some(c) = &self.candidates {
            v.extend(self.fallbacks.iter().map(|f| &*c[f.source]));
        }
        v
    }

    /// The shaped glyphs of the page: joined forms, ligatures and conjuncts have no character of their own.
    fn add_glyphs(&mut self, sh: &Sheet) {
        let Some(f) = &mut self.fonts else {
            return;
        };
        let mut srcs: Vec<&[u8]> = vec![EMBEDDED_FONT];
        if let Some(c) = &self.candidates {
            srcs.extend(self.fallbacks.iter().map(|fb| &*c[fb.source]));
        }
        let mut per: Vec<std::collections::BTreeMap<u16, String>> = vec![Default::default(); srcs.len()];
        for it in &sh.items {
            if let Item::Text { string, .. } = it {
                for g in super::shape::layout(string, &srcs).into_iter().filter(|g| g.shaped) {
                    let t = per[g.font].entry(g.gid).or_default();
                    if t.is_empty() {
                        *t = g.text;
                    }
                }
            }
        }
        let mut per = per.into_iter();
        let _ = f.primary.grow_glyphs(EMBEDDED_FONT, &mut self.remap, per.next().unwrap_or_default());
        for (k, g) in per.enumerate() {
            let _ = f.fallbacks[k].grow_glyphs(srcs[k + 1], &mut self.fallbacks[k].remap, g);
        }
    }

    /// Buffer with objects from index `first`: offsets in it become file offsets.
    fn flush(&mut self, buf: &[u8], first: usize) -> Result<(), PdfError> {
        let pos = self.pos;
        for o in &mut self.offs[first..] {
            *o += pos;
        }
        self.write(buf)
    }

    fn write(&mut self, buf: &[u8]) -> Result<(), PdfError> {
        if let Err(e) = self.w.write_all(buf) {
            self.broken = true;
            return Err(io_err(e));
        }
        self.pos += buf.len();
        Ok(())
    }

    /// An object with a pre-reserved number.
    fn object(&mut self, id: usize, body: &[u8]) -> Result<(), PdfError> {
        self.offs[id - 1] = self.pos;
        let mut buf = Vec::with_capacity(body.len() + 32);
        writeln!(buf, "{id} 0 obj").map_err(io_err)?;
        buf.extend_from_slice(body);
        end(&mut buf);
        self.write(&buf)
    }

    /// A page goes to the file whole; a sheet data error leaves no trace in the file.
    pub fn add_page(&mut self, sh: &Sheet) -> Result<(), PdfError> {
        // a page that fails takes its links with it
        let links = std::mem::take(&mut self.links);
        validate(std::slice::from_ref(sh))?;
        self.add_chars(sh);
        self.add_glyphs(sh);
        let mut layer_ids = Vec::with_capacity(sh.layers.len());
        for l in &sh.layers {
            let id = match self.ocgs.iter().find(|o| o.0 == l.name) {
                Some(o) => o.2,
                None => {
                    self.offs.push(0);
                    let id = self.offs.len();
                    self.ocgs.push((l.name.clone(), l.visible, id));
                    id
                }
            };
            layer_ids.push(id);
        }
        let c = content(sh, self.fonts.as_ref(), &self.sources());
        let first = self.offs.len();
        let mut buf = Vec::with_capacity(c.len() / 2 + 512);
        let mut xobj = String::new();
        let mut fresh: Vec<(Arc<PdfImage>, usize)> = vec![];
        for (k, im) in sheet_images(sh).iter().enumerate() {
            let known = self
                .images
                .iter()
                .chain(&fresh)
                .find(|(x, _)| **x == **im)
                .map(|(_, id)| *id);
            let id = match known {
                Some(id) => id,
                None => {
                    let id = write_image(&mut buf, &mut self.offs, im);
                    fresh.push((im.clone(), id));
                    id
                }
            };
            xobj += &format!("/Im{k} {id} 0 R ");
        }
        let page_id = self.offs.len() + 1;
        begin(&mut buf, &mut self.offs);
        buf.extend_from_slice(b"<< /Type /Page /Parent 2 0 R ");
        if !links.is_empty() {
            buf.extend_from_slice(b"/Annots [");
            for ([x, y, w, h], to) in links {
                buf.extend_from_slice(b"<< /Type /Annot /Subtype /Link /Border [0 0 0] /Rect [");
                for v in [x, y, x + w, y + h] {
                    num(&mut buf, v * PT_PER_MM);
                }
                buf.extend_from_slice(format!("] /Dest /p{to} >> ").as_bytes());
            }
            buf.extend_from_slice(b"] ");
        }
        buf.extend_from_slice(b"/MediaBox [0 0 ");
        num(&mut buf, sh.width_mm * PT_PER_MM);
        num(&mut buf, sh.height_mm * PT_PER_MM);
        let mut f2 = String::new();
        for (k, s) in self.fallbacks.iter().enumerate() {
            f2 += &format!("/F{} {} 0 R ", k + 2, s.type0);
        }
        write!(
            buf,
            "] /Resources << /Font << /F1 {F1} 0 R {f2}>> /Properties << "
        )
        .map_err(io_err)?;
        for (li, g) in layer_ids.iter().enumerate() {
            write!(buf, "/L{li} {g} 0 R ").map_err(io_err)?;
        }
        if xobj.is_empty() {
            write!(buf, ">> >> /Contents {} 0 R >>", page_id + 1).map_err(io_err)?;
        } else {
            write!(buf, ">> /XObject << {xobj}>> >> /Contents {} 0 R >>", page_id + 1)
                .map_err(io_err)?;
        }
        end(&mut buf);
        begin(&mut buf, &mut self.offs);
        write_stream(&mut buf, "", &c);
        end(&mut buf);
        self.flush(&buf, first)?;
        self.images.extend(fresh);
        self.pages.push(page_id);
        Ok(())
    }

    /// Fonts, page tree, catalog, xref. Returns the writer: flushing and closing are up to the caller.
    pub fn finish(mut self) -> Result<W, PdfError> {
        if self.pages.is_empty() {
            return Err(PdfError("no pages".into()));
        }
        self.write_fonts()?;
        for (name, _, id) in self.ocgs.clone() {
            let mut b = b"<< /Type /OCG /Name ".to_vec();
            write_utf16_hex(&mut b, &name);
            b.extend_from_slice(b" >>");
            self.object(id, &b)?;
        }
        let mut pages = format!("<< /Type /Pages /Count {} /Kids [", self.pages.len());
        for p in &self.pages {
            pages += &format!("{p} 0 R ");
        }
        pages += "] >>";
        self.object(PAGES, pages.as_bytes())?;
        let refs: String = self.ocgs.iter().map(|o| format!("{} 0 R ", o.2)).collect();
        let off: String = self
            .ocgs
            .iter()
            .filter(|o| !o.1)
            .map(|o| format!("{} 0 R ", o.2))
            .collect();
        let marks = self.write_places()? + &self.page_labels();
        let cat = format!(
            "<< /Type /Catalog /Pages {PAGES} 0 R {marks}/OCProperties << /OCGs [{refs}] \
             /D << /Order [{refs}] /OFF [{off}] >> >> >>"
        );
        self.object(CATALOG, cat.as_bytes())?;
        let mut info_ref = String::new();
        if let Some((title, producer)) = self.info.clone() {
            self.offs.push(0);
            let id = self.offs.len();
            let mut b = b"<< /Title ".to_vec();
            write_utf16_hex(&mut b, &title);
            b.extend_from_slice(b" /Producer ");
            write_utf16_hex(&mut b, &producer);
            if let Some((author, date)) = self.credit.clone() {
                if !author.is_empty() {
                    b.extend_from_slice(b" /Author ");
                    write_utf16_hex(&mut b, &author);
                }
                if let Some(d) = date {
                    b.extend_from_slice(format!(" /CreationDate ({d})").as_bytes());
                }
            }
            b.extend_from_slice(b" >>");
            self.object(id, &b)?;
            info_ref = format!(" /Info {id} 0 R");
        }

        let xref = self.pos;
        let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", self.offs.len() + 1);
        for off in &self.offs {
            tail += &format!("{off:010} 00000 n \n");
        }
        tail += &format!(
            "trailer\n<< /Size {} /Root {CATALOG} 0 R{info_ref} >>\nstartxref\n{xref}\n%%EOF\n",
            self.offs.len() + 1
        );
        self.write(tail.as_bytes())?;
        Ok(self.w)
    }

    /// The bookmark tree; returns what the catalog says about it and the places by name.
    fn write_places(&mut self) -> Result<String, PdfError> {
        let pages = self.pages.len();
        // links are already written with the index a place was given: a place without a page is left out, the others keep theirs
        let (names, list): (Vec<usize>, Vec<Place>) = self.places.iter().cloned().enumerate().filter(|p| p.1.page < pages).unzip();
        if list.is_empty() {
            return Ok(String::new());
        }
        let root = self.offs.len() + 1;
        self.offs.extend(std::iter::repeat_n(0, list.len() + 1));
        let id = |k: usize| root + 1 + k;
        // a chapter before any document stands on the upper level
        let parent: Vec<Option<usize>> =
            (0..list.len()).map(|k| if list[k].chapter { (0..k).rev().find(|j| !list[*j].chapter) } else { None }).collect();
        let under = |of: Option<usize>| -> Vec<usize> { (0..list.len()).filter(|k| parent[*k] == of).collect() };
        let ends = |kids: &[usize], shown: usize| match (kids.first(), kids.last()) {
            (Some(a), Some(b)) => format!("/First {} 0 R /Last {} 0 R /Count {shown} ", id(*a), id(*b)),
            _ => String::new(),
        };
        let mut objects = vec![(root, format!("<< /Type /Outlines {}>>", ends(&under(None), list.len())).into_bytes())];
        let mut dests = String::new();
        for (k, p) in list.iter().enumerate() {
            let beside = under(parent[k]);
            let at = beside.iter().position(|x| *x == k).unwrap_or(0);
            let mut b = b"<< /Title ".to_vec();
            write_utf16_hex(&mut b, &p.title);
            let kids = under(Some(k));
            let mut rest = format!(" /Parent {} 0 R /Dest /p{} {}", parent[k].map_or(root, id), names[k], ends(&kids, kids.len()));
            if at > 0 {
                rest += &format!("/Prev {} 0 R ", id(beside[at - 1]));
            }
            if let Some(n) = beside.get(at + 1) {
                rest += &format!("/Next {} 0 R ", id(*n));
            }
            b.extend_from_slice(rest.as_bytes());
            b.extend_from_slice(b">>");
            objects.push((id(k), b));
            dests += &format!("/p{} [{} 0 R /XYZ null {:.2} null] ", names[k], self.pages[p.page], p.y * PT_PER_MM);
        }
        for (id, b) in objects {
            self.object(id, &b)?;
        }
        Ok(format!("/Outlines {root} 0 R /PageMode /UseOutlines /Dests << {dests}>> "))
    }

    /// The catalog entry that names the pages; empty when none has a name.
    fn page_labels(&self) -> String {
        if self.names.iter().all(|n| n.is_empty()) {
            return String::new();
        }
        let mut out = b"/PageLabels << /Nums [".to_vec();
        for k in 0..self.pages.len() {
            out.extend_from_slice(format!("{k} << ").as_bytes());
            match self.names.get(k).filter(|n| !n.is_empty()) {
                Some(n) => {
                    out.extend_from_slice(b"/P ");
                    // a plain name as plain text: not every reader decodes the other form here
                    match n.chars().all(|c| c.is_ascii_graphic() && !"()\\".contains(c)) {
                        true => out.extend_from_slice(format!("({n})").as_bytes()),
                        false => write_utf16_hex(&mut out, n),
                    }
                }
                None => out.extend_from_slice(format!("/S /D /St {}", k + 1).as_bytes()),
            }
            out.extend_from_slice(b" >> ");
        }
        out.extend_from_slice(b"] >> ");
        String::from_utf8_lossy(&out).into_owned()
    }

    fn write_fonts(&mut self) -> Result<(), PdfError> {
        let Some(mut fonts) = self.fonts.take() else {
            return self.object(
                F1,
                b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            );
        };
        let bad = || PdfError("font subset failed".into());
        fonts
            .primary
            .seal(EMBEDDED_FONT, &self.remap)
            .ok_or_else(bad)?;
        let first = self.offs.len();
        let base = first + 1;
        let mut buf = vec![];
        font_objects(&mut buf, &mut self.offs, &fonts.primary, F1_NAME, base);
        self.flush(&buf, first)?;
        let mut t0 = vec![];
        type0_body(&mut t0, F1_NAME, base);
        self.object(F1, &t0)?;
        let candidates = self.candidates.take().unwrap_or_default();
        for k in 0..fonts.fallbacks.len() {
            let (source, type0) = (self.fallbacks[k].source, self.fallbacks[k].type0);
            fonts.fallbacks[k]
                .seal(&candidates[source], &self.fallbacks[k].remap)
                .ok_or_else(bad)?;
            let name = format!("AAAAA{}+NotoSansFallback", (b'B' + k as u8) as char);
            let first = self.offs.len();
            let base = first + 1;
            let mut buf = vec![];
            font_objects(&mut buf, &mut self.offs, &fonts.fallbacks[k], &name, base);
            self.flush(&buf, first)?;
            let mut t0 = vec![];
            type0_body(&mut t0, &name, base);
            self.object(type0, &t0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::import::PdfFile;
    use super::super::{Item, SheetLayer};
    use super::*;

    fn page(s: &str, layer: &str) -> Sheet {
        Sheet {
            width_mm: 210.0,
            height_mm: 297.0,
            layers: vec![SheetLayer {
                name: layer.into(),
                visible: true,
            }],
            items: vec![
                Item::Text {
                    pos: [20.0, 20.0],
                    height_mm: 3.0,
                    rotation: 0.0,
                    string: s.into(),
                    rgb: [0, 0, 0],
                    layer: 0,
                },
                Item::Polyline {
                    pts: vec![[0.0, 0.0], [10.0, 10.0]],
                    closed: false,
                    weight_mm: 0.25,
                    rgb: [0, 0, 0],
                    layer: 0,
                },
            ],
        }
    }

    #[test]
    fn bookmarks_and_links_lead_to_pages_that_are_there() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        let place = |title: &str, page, chapter| Place { title: title.into(), page, y: 200.0, chapter };
        b.link_on_next_page([20.0, 100.0, 50.0, 5.0], 1);
        b.add_page(&page("one", "A")).unwrap();
        b.add_page(&page("two", "A")).unwrap();
        b.set_places(vec![place("Book", 0, false), place("First", 0, true), place("Second", 1, true), place("Gone", 9, true)]);
        let bytes = b.finish().unwrap();
        assert_eq!(PdfFile::parse(&bytes).unwrap().page_count(), 2);
        let t = String::from_utf8_lossy(&bytes).into_owned();
        assert_eq!(t.matches("/Subtype /Link").count(), 1, "the link is on the first page alone");
        assert!(t.contains("/Outlines ") && t.contains("/Dest /p1 ") && t.contains("/p2 ["));
        assert_eq!(t.matches(" /Parent ").count() - 2, 3, "a place on a page that is not there is left out");
        let kids = t.split("/Type /Outlines").nth(1).unwrap().split(">>").next().unwrap();
        assert!(kids.contains("/Count 3 "), "every place is open: {kids}");
        let ends: Vec<&str> = kids.split_whitespace().collect();
        assert_eq!(ends[1], ends[5], "one document on the upper level: {kids}");
    }

    #[test]
    fn pages_written_before_new_glyphs_keep_their_text() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        let ru = crate::ru_fixtures::ru;
        let world = format!("World {} 42", ru("cyr_zhe"));
        b.add_page(&page(ru("hello_word"), "A")).unwrap();
        // new glyphs after a written page: the CIDs of the first one do not shift
        b.add_page(&page(&world, "B")).unwrap();
        b.add_page(&page(ru("hello_word"), "A")).unwrap();
        assert_eq!(b.page_count(), 3);
        let bytes = b.finish().unwrap();
        let pdf = PdfFile::parse(&bytes).unwrap();
        assert_eq!(pdf.page_count(), 3);
        let text = |k: usize| pdf.page(k).unwrap().texts[0].string.clone();
        assert_eq!(text(0), ru("hello_word"));
        assert_eq!(text(1), world);
        assert_eq!(text(2), ru("hello_word"));
    }

    #[test]
    fn bad_page_leaves_no_trace_and_empty_book_is_an_error() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        let mut bad = page("x", "A");
        bad.width_mm = f64::NAN;
        assert!(b.add_page(&bad).is_err());
        assert!(!b.is_broken());
        assert_eq!(b.page_count(), 0);
        assert!(PdfBook::new(Vec::new()).unwrap().finish().is_err());
        b.add_page(&page("ok", "A")).unwrap();
        let pdf = PdfFile::parse(&b.finish().unwrap()).unwrap();
        assert_eq!(pdf.page_count(), 1);
    }

    #[test]
    fn document_information_carries_title_and_producer() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        b.set_info("Haus Müller", "OpenConstructionDesign 1");
        b.add_page(&page("ok", "A")).unwrap();
        let bytes = b.finish().unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Info "), "the trailer names the information object");
        let hex = |s: &str| s.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>();
        assert!(text.contains(&format!("/Title <FEFF{}>", hex("Haus Müller"))));
        assert!(text.contains(&format!("/Producer <FEFF{}>", hex("OpenConstructionDesign 1"))));
        assert_eq!(PdfFile::parse(&bytes).unwrap().page_count(), 1, "still a valid book");
    }
    #[test]
    fn document_information_carries_author_and_issue_date() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        b.set_info("Haus", "OCD");
        b.set_credit("Erika Müller", "09.12.2026");
        b.add_page(&page("ok", "A")).unwrap();
        let text = String::from_utf8_lossy(&b.finish().unwrap()).into_owned();
        let hex = |s: &str| s.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>();
        assert!(text.contains(&format!("/Author <FEFF{}>", hex("Erika Müller"))));
        assert!(text.contains("/CreationDate (D:20261209)"));
        let info = text.split("/Title ").nth(1).and_then(|t| t.split(">>").next()).unwrap_or_default();
        assert!(info.contains("/Author") && info.contains("/CreationDate"), "in the information dictionary: {info}");
    }

    #[test]
    fn empty_author_and_unreadable_date_leave_their_entries_out() {
        let mut b = PdfBook::new(Vec::new()).unwrap();
        b.set_info("Haus", "OCD");
        b.set_credit("  ", "soon");
        b.add_page(&page("ok", "A")).unwrap();
        let text = String::from_utf8_lossy(&b.finish().unwrap()).into_owned();
        assert!(!text.contains("/Author") && !text.contains("/CreationDate"));
        assert_eq!(pdf_date("2026-12-09").as_deref(), Some("D:20261209"));
        assert_eq!(pdf_date("2026-13-09"), None);
        assert_eq!(pdf_date("9.12.26"), None);
    }
}
