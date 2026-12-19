// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents of a project, built from the model each time they are drawn: the design
//! description and the outline specification by element type. A figure is always read from the
//! model (`report_facts`), so it follows a change; what the model does not know is listed as an
//! open point at the end. Prose and stated facts come from [`DocTexts`], where a figure is named as
//! `{field}`. The same document goes on sheets (a table that flows) and on A4 pages.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{DocTexts, Model};

use super::report_facts::{self as facts, me, Facts, Sections};
use super::table::{wrap, Table};
use super::{text_w, LengthUnits, SheetError};
use crate::pdf::{self, Item, Place, SheetLayer};

/// Schedule keys of the two documents on a sheet.
pub const DESCRIPTION: &str = "doc:description";
pub const SPECIFICATION: &str = "doc:specification";
pub const DOCUMENTS: [&str; 2] = [DESCRIPTION, SPECIFICATION];

type Text<'a> = &'a dyn Fn(&str) -> String;

#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    /// Read from the model.
    Known(String),
    /// Given by a person for something the model does not hold.
    Stated(String),
    /// The building has no element of the kind.
    Absent,
    Gap,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Name of the field in prose and of the gap in `DocTexts::stated`.
    pub id: String,
    pub label: String,
    pub fact: Fact,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: &'static str,
    pub title: String,
    /// Prose with its fields filled in; empty when nobody wrote any.
    pub prose: String,
    /// Somebody wrote the prose; otherwise it is the document's own.
    pub own: bool,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub title: String,
    pub project: String,
    pub sections: Vec<Section>,
    /// Numbers in the prose that no value of the documents has.
    pub unsourced: Vec<String>,
    gap: String,
    stated: String,
    none: String,
    open: String,
    see: String,
}

impl Document {
    /// Ids of the facts still missing, in document order.
    pub fn gaps(&self) -> Vec<&str> {
        let rows = self.sections.iter().flat_map(|s| &s.rows);
        rows.filter(|r| r.fact == Fact::Gap).map(|r| r.id.as_str()).collect()
    }

    fn shown(&self, r: &Row) -> String {
        match &r.fact {
            Fact::Known(v) => v.clone(),
            Fact::Stated(v) => self.stated.replace("{value}", v),
            Fact::Absent => self.none.clone(),
            Fact::Gap => self.gap.replace("{what}", &r.label),
        }
    }

    pub(super) fn open_title(&self) -> &str {
        &self.open
    }

    /// What a chapter prints as (label, value): all but its gaps; one with nothing else says
    /// where they are.
    pub(super) fn body(&self, s: &Section) -> Vec<(String, String)> {
        let known = s.rows.iter().filter(|r| r.fact != Fact::Gap);
        let out: Vec<(String, String)> = known.map(|r| (r.label.clone(), self.shown(r))).collect();
        if out.is_empty() && s.prose.is_empty() && !s.rows.is_empty() {
            let chapter = format!("{}. {}", self.sections.len() + 1, self.open);
            return vec![(String::new(), self.see.replace("{chapter}", &chapter))];
        }
        out
    }

    /// The missing facts of the whole document, one line a chapter: (chapter, what is missing).
    pub(super) fn open_points(&self) -> Vec<(String, String)> {
        let of = |s: &Section| {
            let what: Vec<&str> = s.rows.iter().filter(|r| r.fact == Fact::Gap).map(|r| r.label.as_str()).collect();
            (!what.is_empty()).then(|| (s.title.clone(), self.gap.replace("{what}", &what.join(", "))))
        };
        self.sections.iter().filter_map(of).collect()
    }
}

/// The chapter the description opens with: prose alone.
const SUMMARY: &str = "summary";
/// Its sentences; one is left out when the model has not all it names.
const SENTENCES: [&str; 3] = ["doctext.say.building", "doctext.say.areas", "doctext.say.construction"];

/// The numbers of a text: digits of any script with the points and commas between them.
fn numbers(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !(c.is_numeric() || c == '.' || c == ','))
        .map(|n| n.trim_matches(['.', ',']))
        .filter(|n| n.chars().any(char::is_numeric))
}

/// Catalogue key of a section heading.
fn section_key(id: &str) -> &'static str {
    match id {
        SUMMARY => "doctext.sec.summary",
        "site" => "doctext.sec.site",
        "building" => "doctext.sec.building",
        "areas" => "doctext.sec.areas",
        "construction" => "doctext.sec.construction",
        "buildups" => "doctext.sec.buildups",
        "openings" => "elem.opening.many",
        "services" | "spec.services" => "doctext.sec.services",
        "structure" | "spec.structure" => "flt.cat.structure",
        "assumptions" => "doctext.sec.assumptions",
        "spec.walls" => "elem.wall.many",
        "spec.floors" => "elem.slab.many",
        "spec.roofs" => "elem.roof.many",
        "spec.ceilings" => "elem.ceiling.many",
        "spec.curtain" => "elem.curtain_wall.many",
        "spec.doors" => "flt.cat.door",
        "spec.windows" => "flt.cat.window",
        "spec.stairs" => "elem.stair.many",
        _ => "flt.cat.comp",
    }
}

/// Prose cut into (is a field, text) pieces; a `{` without its `}` is text.
fn parts(s: &str) -> Vec<(bool, &str)> {
    let mut out = vec![];
    let mut rest = s;
    while let Some(a) = rest.find('{') {
        let Some(b) = rest[a..].find('}') else { break };
        out.push((false, &rest[..a]));
        out.push((true, rest[a + 1..a + b].trim()));
        rest = &rest[a + b + 1..];
    }
    out.push((false, rest));
    out
}

/// Rows a person added: stated ids the document has no row for, with a label, under the
/// section their id starts with.
fn add_own(list: &mut Sections, given: &DocTexts) {
    for (id, s) in given.stated.iter().filter(|(_, s)| !s.label.is_empty()) {
        if list.iter().any(|(_, rows)| rows.iter().any(|r| r.id == *id)) {
            continue;
        }
        let home = list.iter_mut().find(|(sec, _)| id.strip_prefix(*sec).is_some_and(|r| r.starts_with('.')));
        if let Some((_, rows)) = home {
            rows.push(Row { id: id.clone(), label: s.label.clone(), fact: Fact::Stated(s.value.clone()) });
        }
    }
}

/// The facts of both documents: prose of one may name a field of the other.
fn both(m: &Model, given: &DocTexts, units: LengthUnits, text: Text) -> Result<(Sections, Sections), SheetError> {
    let f = Facts::new(m, given, units, text);
    let (mut d, mut s) = (facts::description(&f)?, facts::specification(&f)?);
    add_own(&mut d, given);
    add_own(&mut s, given);
    Ok((d, s))
}

/// The document of a key ([`DESCRIPTION`], [`SPECIFICATION`]) as the model stands now.
pub fn document(m: &Model, key: &str, units: LengthUnits, text: Text) -> Result<Document, SheetError> {
    let given = m.doc_texts().map_err(me)?;
    let (description, specification) = both(m, &given, units, text)?;
    let (gap, none) = (text("doctext.gap"), text("doctext.none"));
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for r in description.iter().chain(&specification).flat_map(|(_, rows)| rows) {
        let v = match &r.fact {
            Fact::Known(v) | Fact::Stated(v) => v.clone(),
            Fact::Absent => none.clone(),
            Fact::Gap => gap.replace("{what}", &r.label),
        };
        values.insert(r.id.clone(), v);
    }
    let fill = |s: &str| -> String {
        let one = |(field, p): (bool, &str)| match field {
            false => p.to_string(),
            // an element type may go after the text was written: its place stays a visible gap
            true => values.get(p).cloned().unwrap_or_else(|| gap.replace("{what}", p)),
        };
        parts(s).into_iter().map(one).collect()
    };
    let spec = key == SPECIFICATION;
    let known: BTreeSet<&str> = description
        .iter()
        .flat_map(|(_, rows)| rows)
        .filter(|r| matches!(r.fact, Fact::Known(_) | Fact::Stated(_)))
        .map(|r| r.id.as_str())
        .collect();
    let said = || -> String {
        let whole = |s: &String| parts(s).iter().all(|(field, p)| !field || known.contains(p));
        let list = SENTENCES.iter().map(|k| (k, text(k))).filter(|(k, s)| **k != s.as_str() && whole(s));
        list.map(|(_, s)| fill(&s)).collect::<Vec<_>>().join(" ")
    };
    let own = given.texts.get(SUMMARY).map(|s| fill(s));
    let opening = (!spec).then(|| Section {
        id: SUMMARY,
        title: text(section_key(SUMMARY)),
        own: own.is_some(),
        prose: own.unwrap_or_else(said),
        rows: vec![],
    });
    let chapters = if spec { specification } else { description }
        .into_iter()
        .map(|(id, rows)| Section {
            id,
            title: text(section_key(id)),
            own: given.texts.contains_key(id),
            prose: given.texts.get(id).map_or(String::new(), |s| fill(s)),
            rows,
        });
    let sections: Vec<Section> = opening.into_iter().filter(|s| !s.prose.is_empty()).chain(chapters).collect();
    let sourced: BTreeSet<&str> = values.values().flat_map(|v| numbers(v)).collect();
    let stray = sections.iter().flat_map(|s| numbers(&s.prose)).filter(|n| !sourced.contains(n));
    let unsourced = stray.map(String::from).collect();
    let info = m.project_info().map_err(me)?;
    let project: Vec<String> = [info.number, info.name].into_iter().filter(|s| !s.trim().is_empty()).collect();
    Ok(Document {
        title: text(if spec { "doctext.specification" } else { "doctext.description" }),
        project: project.join("  "),
        sections,
        unsourced,
        gap,
        stated: text("doctext.stated"),
        none,
        open: text("doctext.open"),
        see: text("doctext.open_see"),
    })
}

/// Fields prose may name, with their present values (`None`: a gap).
pub fn fields(m: &Model, units: LengthUnits, text: Text) -> Result<Vec<(String, Option<String>)>, SheetError> {
    let (d, s) = both(m, &m.doc_texts().map_err(me)?, units, text)?;
    let value = |r: Row| match r.fact {
        Fact::Known(v) | Fact::Stated(v) => (r.id, Some(v)),
        Fact::Absent => (r.id, Some(text("doctext.none"))),
        Fact::Gap => (r.id, None),
    };
    Ok(d.into_iter().chain(s).flat_map(|(_, rows)| rows).map(value).collect())
}

/// What is wrong with texts about to be stored, for their writer to correct: a figure typed
/// into prose, a field or section that does not exist, a stated value for a figure of the model.
pub fn check_texts(m: &Model, new: &DocTexts, units: LengthUnits, text: Text) -> Result<Vec<String>, SheetError> {
    let mut all = m.doc_texts().map_err(me)?;
    all.merge(new);
    let (d, s) = both(m, &all, units, text)?;
    let sections: Vec<&str> = d.iter().chain(&s).map(|(id, _)| *id).chain([SUMMARY]).collect();
    let rows: BTreeMap<&str, &Fact> =
        d.iter().chain(&s).flat_map(|(_, r)| r).map(|r| (r.id.as_str(), &r.fact)).collect();
    let mut out = vec![];
    for (id, s) in new.texts.iter().filter(|(_, s)| !s.trim().is_empty()) {
        if !sections.contains(&id.as_str()) {
            out.push(format!("no section '{id}'; sections: {}", sections.join(", ")));
            continue;
        }
        for (field, p) in parts(s) {
            if field && !rows.contains_key(p) {
                let root = p.split('.').next().unwrap_or(p);
                let near: Vec<&str> = rows.keys().copied().filter(|k| k.starts_with(root)).take(24).collect();
                let list = if near.is_empty() { sections.join(", ") } else { near.join(", ") };
                out.push(format!("section '{id}': no field '{{{p}}}'; near: {list}"));
            }
            if !field && p.chars().any(char::is_numeric) {
                let word = p.split_whitespace().find(|w| w.chars().any(char::is_numeric)).unwrap_or(p);
                out.push(format!(
                    "section '{id}': '{word}' is a typed figure. Name the model's value as {{field}}; a figure \
                     the person gave goes into stated and is named as {{field}} too"
                ));
            }
        }
    }
    for (id, s) in new.stated.iter().filter(|(_, s)| !s.value.trim().is_empty()) {
        match rows.get(id.as_str()) {
            Some(Fact::Known(v)) => {
                out.push(format!("'{id}' is read from the model ({v}): change the model, not the document"));
            }
            Some(_) => {}
            None if s.label.trim().is_empty() => out.push(format!("no gap '{id}': a new row needs a label")),
            None => out.push(format!("'{id}' must start with a section id and a dot: {}", sections.join(", "))),
        }
    }
    Ok(out)
}

/// The document as a table of a sheet: numbered headings, prose and facts as rows. `None`: not
/// a document's key.
pub(super) fn table(m: &Model, key: &str, units: LengthUnits, text: Text) -> Result<Option<Table>, SheetError> {
    if !DOCUMENTS.contains(&key) {
        return Ok(None);
    }
    let d = document(m, key, units, text)?;
    let mut rows = vec![];
    for (i, s) in d.sections.iter().enumerate() {
        rows.push(vec![format!("{}. {}", i + 1, s.title), String::new()]);
        if !s.prose.is_empty() {
            rows.push(vec![String::new(), s.prose.clone()]);
        }
        rows.extend(d.body(s).into_iter().map(|(a, b)| vec![a, b]));
    }
    let open = d.open_points();
    if !open.is_empty() {
        rows.push(vec![format!("{}. {}", d.sections.len() + 1, d.open), String::new()]);
        rows.extend(open.into_iter().map(|(a, b)| vec![a, b]));
    }
    let mut header = vec![text("doctext.col.item"), text("doctext.col.text")];
    if pdf::first_strong_is_rtl(&d.title) {
        header.reverse();
        for r in &mut rows {
            r.reverse();
            r.iter_mut().for_each(|c| *c = pdf::in_rtl(c).into_owned());
        }
    }
    Ok(Some(Table { title: d.title, header, rows, swatches: vec![] }))
}

const PAGE: [f64; 2] = [210.0, 297.0];
const MARGIN: f64 = 20.0;
const LABEL_W: f64 = 58.0;
const BODY: f64 = 3.2;
const LINE: f64 = 1.45;
const INK: [u8; 3] = [0, 0, 0];
const SOFT: [u8; 3] = [90, 90, 90];
/// Gaps stand out on screen and on a colour print; the brackets mark them on a black one.
const MISSING: [u8; 3] = [176, 80, 0];

struct Pages {
    pages: Vec<Vec<Item>>,
    y: f64,
    rtl: bool,
    /// Headings as they were set: text, page, height of its top.
    heads: Vec<(String, usize, f64)>,
}

/// The pages of a document with the places its contents lead to: rectangle on the first page.
struct Laid {
    sheets: Vec<pdf::Sheet>,
    places: Vec<Place>,
    links: Vec<[f64; 4]>,
}

impl Pages {
    /// Starts a page when `h` does not fit below the last line.
    fn room(&mut self, h: f64) {
        if self.y - h < MARGIN {
            self.pages.push(vec![]);
            self.y = PAGE[1] - MARGIN;
        }
    }

    fn push(&mut self, item: Item) {
        if let Some(p) = self.pages.last_mut() {
            p.push(item);
        }
    }

    /// One line from the top at `y`, starting `x` from the edge reading starts at.
    fn line(&mut self, s: &str, h: f64, x: f64, rgb: [u8; 3]) {
        let item = self.placed(s, h, x, self.y - h, rgb, false);
        self.push(item);
    }

    /// A line at height `y`, `x` from the edge reading starts at, or (`far`) ending `x` from the other.
    fn placed(&self, s: &str, h: f64, x: f64, y: f64, rgb: [u8; 3], far: bool) -> Item {
        let s = if self.rtl { pdf::in_rtl(s) } else { s.into() };
        let px = if self.rtl != far { (PAGE[0] - x - text_w(&s, h)).max(2.0) } else { x };
        Item::Text { pos: [px, y], height_mm: h, rotation: 0.0, string: s.into_owned(), rgb, layer: 0 }
    }

    fn block(&mut self, s: &str, h: f64, rgb: [u8; 3]) {
        for l in wrap(s, h, PAGE[0] - 2.0 * MARGIN) {
            self.room(h * LINE);
            self.line(&l, h, MARGIN, rgb);
            self.y -= h * LINE;
        }
    }

    fn fact(&mut self, label: &str, value: &str, rgb: [u8; 3]) {
        let h = BODY * LINE;
        let label = wrap(label, BODY, LABEL_W - 3.0);
        let value = wrap(value, BODY, PAGE[0] - 2.0 * MARGIN - LABEL_W);
        let n = label.len().max(value.len());
        // a row is kept on one page unless it is longer than one
        self.room(h * n.min(40) as f64);
        for k in 0..n {
            self.room(h);
            if let Some(l) = label.get(k) {
                self.line(l, BODY, MARGIN, SOFT);
            }
            if let Some(l) = value.get(k) {
                self.line(l, BODY, MARGIN + LABEL_W, rgb);
            }
            self.y -= h;
        }
        self.y -= 0.8;
    }

    fn heading(&mut self, s: &str) {
        self.y -= 5.0;
        // a heading keeps its first rows with it
        self.room(22.0);
        self.heads.push((s.to_string(), self.pages.len() - 1, self.y));
        self.block(s, 4.4, INK);
        let y = self.y + 0.6;
        self.push(Item::Polyline {
            pts: vec![[MARGIN, y], [PAGE[0] - MARGIN, y]],
            closed: false,
            weight_mm: 0.18,
            rgb: SOFT,
            layer: 0,
        });
        self.y -= 1.5;
    }
}

/// A4 portrait pages of a document; right-to-left languages read from the right edge.
pub fn document_pages(d: &Document) -> Vec<pdf::Sheet> {
    lay_out(d).sheets
}

fn lay_out(d: &Document) -> Laid {
    let rtl = pdf::first_strong_is_rtl(&d.title);
    let mut p = Pages { pages: vec![vec![]], y: PAGE[1] - MARGIN, rtl, heads: vec![] };
    p.block(&d.title, 6.0, INK);
    if !d.project.is_empty() {
        p.y -= 1.0;
        p.block(&d.project, 4.0, SOFT);
    }
    let open = d.open_points();
    // the contents stand here, filled in when the pages of the chapters are known
    const ENTRY: f64 = 5.2;
    let contents = p.y - 6.0;
    let before = p.pages[0].len();
    p.y = contents - (d.sections.len() + usize::from(!open.is_empty())) as f64 * ENTRY;
    for (i, s) in d.sections.iter().enumerate() {
        p.heading(&format!("{}. {}", i + 1, s.title));
        if !s.prose.is_empty() {
            p.block(&s.prose, BODY, INK);
            p.y -= 2.0;
        }
        for (label, value) in d.body(s) {
            match label.is_empty() {
                true => p.block(&value, BODY, SOFT),
                false => p.fact(&label, &value, INK),
            }
        }
    }
    if !open.is_empty() {
        p.heading(&format!("{}. {}", d.sections.len() + 1, d.open));
        for (label, value) in open {
            p.fact(&label, &value, MISSING);
        }
    }
    let (mut links, mut entries) = (vec![], vec![]);
    for (i, (title, page, _)) in p.heads.clone().into_iter().enumerate() {
        let y = contents - (i + 1) as f64 * ENTRY;
        let entry = p.placed(&title, BODY, MARGIN, y, INK, false);
        let number = p.placed(&(page + 1).to_string(), BODY, MARGIN, y, SOFT, true);
        entries.extend([entry, number]);
        links.push([MARGIN, y - 1.0, PAGE[0] - 2.0 * MARGIN, ENTRY]);
    }
    p.pages[0].splice(before..before, entries);
    for k in 1..p.pages.len() {
        let y = PAGE[1] - 12.0;
        let title = p.placed(&d.title, 2.8, MARGIN, y, SOFT, false);
        let project = p.placed(&d.project, 2.8, MARGIN, y, SOFT, true);
        p.pages[k].extend([title, project]);
    }
    let chapters = p.heads.iter().map(|(t, page, y)| Place { title: t.clone(), page: *page, y: *y, chapter: true });
    let first = Place { title: d.title.clone(), page: 0, y: PAGE[1], chapter: false };
    let places = std::iter::once(first).chain(chapters).collect();
    let n = p.pages.len();
    let sheet = |(i, mut items): (usize, Vec<Item>)| {
        let s = format!("{} / {n}", i + 1);
        let pos = [(PAGE[0] - text_w(&s, 2.8)) / 2.0, 10.0];
        items.push(Item::Text { pos, height_mm: 2.8, rotation: 0.0, string: s, rgb: SOFT, layer: 0 });
        pdf::Sheet {
            width_mm: PAGE[0],
            height_mm: PAGE[1],
            layers: vec![SheetLayer { name: "Text".into(), visible: true }],
            items,
        }
    };
    Laid { sheets: p.pages.into_iter().enumerate().map(sheet).collect(), places, links }
}

/// One PDF with the documents of `keys`, each from its own first page, with bookmarks and
/// contents that lead to the chapters.
pub fn documents_pdf(m: &Model, keys: &[&str], units: LengthUnits, text: Text) -> Result<Vec<u8>, SheetError> {
    let docs = keys.iter().map(|k| document(m, k, units, text)).collect::<Result<Vec<_>, _>>()?;
    let mut book = pdf::PdfBook::new(Vec::new()).map_err(me)?;
    let name = docs.iter().map(|d| d.title.as_str()).collect::<Vec<_>>().join(", ");
    book.set_info(&name, pdf::PRODUCER);
    let mut places: Vec<Place> = vec![];
    for d in &docs {
        let laid = lay_out(d);
        let (page, place) = (book.page_count(), places.len());
        for (i, rect) in laid.links.iter().enumerate() {
            book.link_on_next_page(*rect, place + 1 + i);
        }
        places.extend(laid.places.into_iter().map(|p| Place { page: page + p.page, ..p }));
        for s in &laid.sheets {
            book.add_page(s).map_err(me)?;
        }
    }
    book.set_places(places);
    book.finish().map_err(me)
}
