// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents of a project, built from the model each time they are drawn: design
//! description, specification, room book, technical report, short summary, and documents of the
//! project's own. Each is a choice of chapters from one pool ([`KINDS`]). A figure is always read from the
//! model (`report_facts`), so it follows a change; what the model does not know is listed as an
//! open point at the end. Prose and stated facts come from [`DocTexts`], where a figure is named as
//! `{field}`. The same document goes on sheets (a table that flows) and on A4 pages.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{DocTexts, Model, OwnDoc};

use super::report_facts::{self as facts, me, Facts, Sections};
use super::report_pics::{count, pictures, Picture};
use super::table::{wrap, Table};
use super::{text_w, LengthUnits, SheetError};
use crate::job::Progress;
use crate::pdf::{self, Item, Place, SheetLayer};

/// Schedule keys of the documents on a sheet.
pub const DESCRIPTION: &str = "doc:description";
pub const SPECIFICATION: &str = "doc:specification";
pub const ROOM_BOOK: &str = "doc:rooms";
pub const TECHNICAL: &str = "doc:technical";
pub const BRIEF: &str = "doc:brief";
/// Not built in: a pack or the assistant creates it with the chapter `register`.
pub const REGISTER: &str = "doc:register";
/// The pair every project starts with.
pub const DOCUMENTS: [&str; 2] = [DESCRIPTION, SPECIFICATION];
/// How the keys of all documents start.
pub const DOC_PREFIX: &str = "doc:";

/// The built-in documents: key, title, chapters.
pub const KINDS: [(&str, &str, &[&str]); 5] = [
    (
        DESCRIPTION,
        "doctext.description",
        &[SUMMARY, "site", "building", "areas", "construction", "buildups", "openings", "services", "structure", "assumptions"],
    ),
    (
        SPECIFICATION,
        "doctext.specification",
        &[
            "spec.walls",
            "spec.floors",
            "spec.roofs",
            "spec.ceilings",
            "spec.curtain",
            "spec.doors",
            "spec.windows",
            "spec.stairs",
            "spec.structure",
            "spec.services",
            "spec.components",
        ],
    ),
    (ROOM_BOOK, "doctext.rooms", &["areas", "rooms"]),
    (TECHNICAL, "doctext.technical", &["building", "structure", "buildups", "services", "assumptions"]),
    (BRIEF, "doctext.brief", &[SUMMARY, "site", "building", "areas"]),
];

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
    /// The same fact by the columns of its section; empty for a row that is none of a table.
    pub cells: Vec<String>,
}

/// What a chapter prints one after the other on pages.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Block {
    Facts(Vec<(String, String)>),
    Grid { head: Vec<String>, rows: Vec<Vec<String>> },
    Note(String),
    /// A picture by its index.
    Picture(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: String,
    pub title: String,
    /// Prose with its fields filled in; empty when nobody wrote any.
    pub prose: String,
    /// Somebody wrote the prose; otherwise it is the document's own.
    pub own: bool,
    pub rows: Vec<Row>,
    /// Labels of the facts that changed after somebody wrote the prose.
    pub changed: Vec<String>,
    /// Headings of the columns `Row::cells` go by.
    cols: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub title: String,
    pub project: String,
    /// Who, what stage and when, as far as the project information says.
    pub cover: Vec<(String, String)>,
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

    /// The same for pages, where rows with cells stand in a table and the pictures between them.
    pub(super) fn blocks(&self, s: &Section, pics: &[Picture]) -> Vec<Block> {
        let mut out: Vec<Block> = vec![];
        if let Some((_, note)) = self.body(s).first().filter(|r| r.0.is_empty()) {
            return vec![Block::Note(note.clone())];
        }
        let put = |out: &mut Vec<Block>, row: Option<&str>| {
            let here = |p: &&Picture| p.section == s.id && p.row.as_deref() == row;
            out.extend(pics.iter().enumerate().filter(|(_, p)| here(p)).map(|(k, _)| Block::Picture(k)));
        };
        for r in s.rows.iter().filter(|r| r.fact != Fact::Gap) {
            let grid = !r.cells.is_empty() && r.cells.len() == s.cols.len();
            match (grid, out.last_mut()) {
                (true, Some(Block::Grid { rows, .. })) => rows.push(r.cells.clone()),
                (true, _) => out.push(Block::Grid { head: s.cols.clone(), rows: vec![r.cells.clone()] }),
                (false, Some(Block::Facts(rows))) => rows.push((r.label.clone(), self.shown(r))),
                (false, _) => out.push(Block::Facts(vec![(r.label.clone(), self.shown(r))])),
            }
            put(&mut out, Some(&r.id));
        }
        put(&mut out, None);
        out
    }

    /// The chapters whose words may no longer fit: (chapter, what changed since they were written).
    pub fn outdated(&self) -> Vec<(&str, &[String])> {
        let old = self.sections.iter().filter(|s| !s.changed.is_empty());
        old.map(|s| (s.title.as_str(), s.changed.as_slice())).collect()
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

/// Project information under the title.
const COVER: [&str; 7] = ["client", "organization", "author", "checker", "stage", "status", "issue_date"];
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

/// Catalogue key of a section heading; `None`: no section of the pool.
fn section_key(id: &str) -> Option<&'static str> {
    Some(match id {
        SUMMARY => "doctext.sec.summary",
        "site" => "doctext.sec.site",
        "building" => "doctext.sec.building",
        "areas" => "doctext.sec.areas",
        "rooms" => "elem.room.many",
        "register" => "doctext.sec.register",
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
        "spec.components" => "flt.cat.comp",
        _ => return None,
    })
}

/// Columns of the sections whose rows stand in a table.
fn columns(id: &str) -> &'static [&'static str] {
    match id {
        "rooms" => &[
            "dset.finish.col.number",
            "dset.finish.col.name",
            "dset.area.col.net",
            "dset.finish.col.floor",
            "dset.finish.col.walls",
            "dset.finish.col.ceiling",
            "dset.finish.col.basis",
        ],
        "register" => &[
            "sheets.paper.col_sheet",
            "sheets.paper.col_name",
            "doctext.col.paper",
            "sheets.paper.col_rev",
            "sheets.paper.col_date",
        ],
        "buildups" => &["props.type", "props.layers", "props.thickness"],
        "spec.walls" | "spec.floors" | "spec.roofs" | "spec.ceilings" => {
            &["props.type", "props.layers", "props.thickness", "props.area"]
        }
        "spec.doors" | "spec.windows" => &["doctext.size", "xlc.count", "dset.area.col.storey"],
        _ => &[],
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
fn add_own(list: &mut [(String, Vec<Row>)], given: &DocTexts) {
    for (id, s) in given.stated.iter().filter(|(_, s)| !s.label.is_empty()) {
        if list.iter().any(|(_, rows)| rows.iter().any(|r| r.id == *id)) {
            continue;
        }
        let home = list.iter_mut().find(|(sec, _)| id.strip_prefix(sec.as_str()).is_some_and(|r| r.starts_with('.')));
        if let Some((_, rows)) = home {
            let fact = Fact::Stated(s.value.clone());
            rows.push(Row { id: id.clone(), label: s.label.clone(), fact, cells: vec![] });
        }
    }
}

/// Every section of the project with its facts: prose of one may name a field of another.
/// Chapters of the project's own come last, with nothing but what was stated for them.
fn pool(m: &Model, given: &DocTexts, units: LengthUnits, text: Text) -> Result<Vec<(String, Vec<Row>)>, SheetError> {
    let f = Facts::new(m, given, units, text);
    let sections: [Sections; 4] =
        [facts::description(&f)?, facts::rooms(&f)?, facts::specification(&f)?, facts::register(&f)?];
    let mut out: Vec<(String, Vec<Row>)> = sections.into_iter().flatten().map(|(id, r)| (id.to_string(), r)).collect();
    for c in given.documents.values().flat_map(|d| &d.chapters) {
        if section_key(c).is_none() && !out.iter().any(|(id, _)| id == c) {
            out.push((c.clone(), vec![]));
        }
    }
    add_own(&mut out, given);
    for (id, rows) in &mut out {
        // a chapter somebody asked for and nobody filled is an open point itself
        if section_key(id).is_none() && rows.is_empty() && !given.texts.contains_key(id.as_str()) {
            rows.push(Row { id: id.clone(), label: id.clone(), fact: Fact::Gap, cells: vec![] });
        }
    }
    Ok(out)
}

/// Fingerprint (FNV-1a) of a value: the same in every version of the program.
fn print_of(v: &str) -> String {
    let h = v.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{h:016x}")
}

/// Fingerprints of the facts every text is about: those of its section and those it names.
/// Taken without language and units, so switching either changes none.
fn prints(m: &Model, given: &DocTexts) -> Result<BTreeMap<String, BTreeMap<String, String>>, SheetError> {
    let all = pool(m, given, LengthUnits::Metric, &|k| k.to_string())?;
    let print = |r: &Row| {
        let v = match &r.fact {
            Fact::Known(v) | Fact::Stated(v) => v.as_str(),
            Fact::Absent | Fact::Gap => "",
        };
        (r.id.clone(), print_of(v))
    };
    let of = |(id, text): (&String, &String)| {
        let named: Vec<&str> = parts(text).into_iter().filter(|p| p.0).map(|p| p.1).collect();
        let about = all.iter().flat_map(|(sec, rows)| rows.iter().map(move |r| (sec, r)));
        let about = about.filter(|(sec, r)| *sec == id || named.contains(&r.id.as_str()));
        (id.clone(), about.map(|(_, r)| print(r)).collect())
    };
    Ok(given.texts.iter().map(of).collect())
}

/// Notes in `t` the facts the texts of `sections` are written against: to call when they are stored.
pub fn note_seen(m: &Model, t: &mut DocTexts, sections: &[&String]) -> Result<(), SheetError> {
    let now = prints(m, t)?;
    for id in sections {
        if let Some(p) = now.get(*id) {
            t.seen.insert((*id).clone(), p.clone());
        }
    }
    Ok(())
}

/// Keys of the documents of the project: the built-in ones, then its own.
pub fn documents(m: &Model) -> Result<Vec<String>, SheetError> {
    let own = m.doc_texts().map_err(me)?.documents;
    let more = own.into_keys().filter(|k| !KINDS.iter().any(|b| b.0 == k));
    Ok(KINDS.iter().map(|b| b.0.to_string()).chain(more).collect())
}

/// Title and chapter ids of a document as planned, without reading the model's figures.
pub fn document_plan(m: &Model, key: &str, text: Text) -> Option<(String, Vec<String>)> {
    plan(&m.doc_texts().ok()?, key, text)
}

/// Title of a document; `None`: the project has none of that key.
pub fn document_title(m: &Model, key: &str, text: Text) -> Option<String> {
    plan(&m.doc_texts().ok()?, key, text).map(|p| p.0)
}

/// Title and chapters of a document.
fn plan(given: &DocTexts, key: &str, text: Text) -> Option<(String, Vec<String>)> {
    let own: Option<&OwnDoc> = given.documents.get(key);
    let title = own.map(|d| d.title.clone()).filter(|t| !t.is_empty());
    let chapters = own.map(|d| d.chapters.clone()).filter(|c| !c.is_empty());
    match KINDS.iter().find(|b| b.0 == key) {
        Some((_, t, c)) => Some((
            title.unwrap_or_else(|| text(t)),
            chapters.unwrap_or_else(|| c.iter().map(|c| c.to_string()).collect()),
        )),
        None => Some((title?, chapters?)),
    }
}

/// The document of a key ([`KINDS`], or one of the project's own) as the model stands now.
pub fn document(m: &Model, key: &str, units: LengthUnits, text: Text) -> Result<Document, SheetError> {
    let given = m.doc_texts().map_err(me)?;
    let Some((title, chapters)) = plan(&given, key, text) else {
        return Err(SheetError(format!("no document '{key}'; documents: {}", documents(m)?.join(", "))));
    };
    build(m, &given, title, Some(&chapters), units, text)
}

/// Every section the documents can take, as one long document without a title of its own.
pub fn all_sections(m: &Model, units: LengthUnits, text: Text) -> Result<Document, SheetError> {
    build(m, &m.doc_texts().map_err(me)?, String::new(), None, units, text)
}

fn build(
    m: &Model,
    given: &DocTexts,
    title: String,
    chapters: Option<&[String]>,
    units: LengthUnits,
    text: Text,
) -> Result<Document, SheetError> {
    let mut all = pool(m, given, units, text)?;
    let (gap, none) = (text("doctext.gap"), text("doctext.none"));
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let mut known: BTreeSet<String> = BTreeSet::new();
    for r in all.iter().flat_map(|(_, rows)| rows) {
        let v = match &r.fact {
            Fact::Known(v) | Fact::Stated(v) => {
                known.insert(r.id.clone());
                v.clone()
            }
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
    let said = || -> String {
        let whole = |s: &String| parts(s).iter().all(|(field, p)| !field || known.contains(*p));
        let list = SENTENCES.iter().map(|k| (k, text(k))).filter(|(k, s)| **k != s.as_str() && whole(s));
        list.map(|(_, s)| fill(&s)).collect::<Vec<_>>().join(" ")
    };
    let now = if given.seen.is_empty() { BTreeMap::new() } else { prints(m, given)? };
    let labels: BTreeMap<String, String> =
        all.iter().flat_map(|(_, rows)| rows).map(|r| (r.id.clone(), r.label.clone())).collect();
    let changed = |id: &str| -> Vec<String> {
        let (Some(was), Some(is)) = (given.seen.get(id), now.get(id)) else { return vec![] };
        let ids: BTreeSet<&String> = was.keys().chain(is.keys()).filter(|f| was.get(*f) != is.get(*f)).collect();
        // a fact that is gone has no label any more: its id names it
        ids.into_iter().map(|f| labels.get(f).unwrap_or(f).clone()).collect()
    };
    all.insert(0, (SUMMARY.to_string(), vec![]));
    let order: Vec<String> = match chapters {
        Some(c) => c.to_vec(),
        None => all.iter().map(|(id, _)| id.clone()).collect(),
    };
    let mut sections = vec![];
    for id in order {
        // a kind of element the model does not have gets no chapter; nor does one named twice
        let Some(at) = all.iter().position(|(have, _)| *have == id) else { continue };
        let (_, rows) = all.remove(at);
        let own = given.texts.get(&id).map(|s| fill(s));
        let s = Section {
            title: section_key(&id).map_or_else(|| id.clone(), text),
            own: own.is_some(),
            prose: own.unwrap_or_else(|| if id == SUMMARY { said() } else { String::new() }),
            changed: changed(&id),
            cols: columns(&id).iter().map(|k| text(k)).collect(),
            rows,
            id,
        };
        if !s.prose.is_empty() || !s.rows.is_empty() {
            sections.push(s);
        }
    }
    let sourced: BTreeSet<&str> = values.values().flat_map(|v| numbers(v)).collect();
    let stray = sections.iter().flat_map(|s| numbers(&s.prose)).filter(|n| !sourced.contains(n));
    let unsourced = stray.map(String::from).collect();
    let info = m.project_info().map_err(me)?;
    let cover = info.fields().into_iter().filter(|(k, v)| COVER.contains(k) && !v.trim().is_empty());
    let cover = cover.map(|(k, v)| (text(&format!("sheets.stamp_tpl.field.{k}")), v.to_string())).collect();
    let project: Vec<String> = [info.number, info.name].into_iter().filter(|s| !s.trim().is_empty()).collect();
    Ok(Document {
        title,
        project: project.join("  "),
        cover,
        sections,
        unsourced,
        gap,
        stated: text("doctext.stated"),
        none,
        open: text("doctext.open"),
        see: text("doctext.open_see"),
    })
}

/// What is wrong with texts about to be stored, for their writer to correct: a figure typed
/// into prose, a field or section that does not exist, a stated value for a figure of the model.
pub fn check_texts(m: &Model, new: &DocTexts, units: LengthUnits, text: Text) -> Result<Vec<String>, SheetError> {
    let mut all = m.doc_texts().map_err(me)?;
    all.merge(new);
    let list = pool(m, &all, units, text)?;
    let sections: Vec<&str> = list.iter().map(|(id, _)| id.as_str()).chain([SUMMARY]).collect();
    let rows: BTreeMap<&str, &Fact> = list.iter().flat_map(|(_, r)| r).map(|r| (r.id.as_str(), &r.fact)).collect();
    let mut out = vec![];
    for (key, d) in &new.documents {
        if (!d.title.is_empty() || !d.chapters.is_empty()) && plan(&all, key, text).is_none() {
            out.push(format!("'{key}' is a new document: it needs a title and chapters"));
        }
    }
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
    if !key.starts_with(DOC_PREFIX) || document_title(m, key, text).is_none() {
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

/// A drawing item at another place of the page, on its one layer.
pub(super) fn moved(item: &Item, by: [f64; 2]) -> Item {
    let at = |p: &[f64; 2]| [p[0] + by[0], p[1] + by[1]];
    let mut out = item.clone();
    match &mut out {
        Item::Polyline { pts, layer, .. } => {
            pts.iter_mut().for_each(|p| *p = at(p));
            *layer = 0;
        }
        Item::Fill { rings, layer, .. } => {
            rings.iter_mut().flatten().for_each(|p| *p = at(p));
            *layer = 0;
        }
        Item::Text { pos, layer, .. } => {
            *pos = at(pos);
            *layer = 0;
        }
        Item::Arc { c, layer, .. } => {
            *c = at(c);
            *layer = 0;
        }
        Item::Image { rect, layer, .. } => {
            (rect[0], rect[1]) = (rect[0] + by[0], rect[1] + by[1]);
            *layer = 0;
        }
        Item::Picture { m, clip, layer, .. } => {
            (m[4], m[5]) = (m[4] + by[0], m[5] + by[1]);
            (clip[0], clip[1]) = (clip[0] + by[0], clip[1] + by[1]);
            *layer = 0;
        }
    }
    out
}

/// Text of a table, the space between its columns and that below a line of it, mm.
const SMALL: f64 = 2.9;
const GAP: f64 = 3.0;
const RULE: f64 = 1.1;

/// Height of a table row of broken cells.
fn tall(cells: &[Vec<String>]) -> f64 {
    SMALL * LINE * cells.iter().map(Vec::len).max().unwrap_or(1).max(1) as f64 + 0.9
}

/// Whether a column holds figures alone (`24.50 m²`, not `900 × 2100 mm`).
pub(super) fn figures(rows: &[Vec<String>], k: usize) -> bool {
    let one = |s: &str| {
        s.starts_with(char::is_numeric) && !s.contains(['×', ':', ';', '(', '+']) && s.split_whitespace().count() <= 2
    };
    rows.iter().all(|r| r.get(k).is_some_and(|s| s.is_empty() || one(s)))
}

/// Widths of the columns over `total`: what the text needs, the widest giving way first.
pub(super) fn col_widths(head: &[String], rows: &[Vec<String>], h: f64, total: f64) -> Vec<f64> {
    let need = |k: usize| {
        let cells = rows.iter().filter_map(|r| r.get(k)).chain(head.get(k));
        cells.map(|s| text_w(s, h)).fold(6.0, f64::max) + GAP
    };
    let want: Vec<f64> = (0..head.len()).map(need).collect();
    let sum: f64 = want.iter().sum();
    if sum <= total {
        let more = (total - sum) / want.len().max(1) as f64;
        return want.iter().map(|w| w + more).collect();
    }
    let (mut low, mut high) = (0.0, total);
    for _ in 0..40 {
        let cap = (low + high) / 2.0;
        match want.iter().map(|w| w.min(cap)).sum::<f64>() > total {
            true => high = cap,
            false => low = cap,
        }
    }
    want.iter().map(|w| w.min(low)).collect()
}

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

    /// A picture in the middle of the page with its caption below.
    fn picture(&mut self, pic: &Picture) {
        let (w, h) = (pic.sheet.width_mm, pic.sheet.height_mm);
        self.y -= 3.0;
        self.room(h + 12.0);
        let by = [(PAGE[0] - w) / 2.0, self.y - h];
        pic.sheet.items.iter().for_each(|i| self.push(moved(i, by)));
        self.y -= h + 1.5;
        for l in wrap(&pic.caption, SMALL, PAGE[0] - 2.0 * MARGIN) {
            let x = (PAGE[0] - text_w(&l, SMALL)) / 2.0;
            let line = self.placed(&l, SMALL, x, self.y - SMALL, SOFT, false);
            self.push(line);
            self.y -= SMALL * LINE;
        }
        self.y -= 3.0;
    }

    /// One row of a table from the present height down.
    fn cells(&mut self, cells: &[Vec<String>], widths: &[f64], right: &[bool], rgb: [u8; 3]) {
        let mut x = MARGIN;
        for ((lines, w), right) in cells.iter().zip(widths).zip(right) {
            for (k, l) in lines.iter().enumerate() {
                let from = if *right { x + w - GAP - text_w(l, SMALL) } else { x };
                let item = self.placed(l, SMALL, from, self.y - SMALL * LINE * k as f64 - SMALL, rgb, false);
                self.push(item);
            }
            x += w;
        }
        self.y -= tall(cells);
    }

    /// A table over the width of the page; its header stands again on every page it goes on to.
    fn grid(&mut self, head: &[String], rows: &[Vec<String>]) {
        let widths = col_widths(head, rows, SMALL, PAGE[0] - 2.0 * MARGIN);
        let right: Vec<bool> = (0..head.len()).map(|k| k > 0 && figures(rows, k)).collect();
        let broken = |r: &[String]| -> Vec<Vec<String>> {
            r.iter().zip(&widths).map(|(c, w)| wrap(c, SMALL, w - GAP)).collect()
        };
        let head = broken(head);
        self.y -= 1.0;
        // the header keeps a row with it
        self.room(tall(&head) + rows.first().map_or(0.0, |r| tall(&broken(r))) + RULE);
        self.cells(&head, &widths, &right, SOFT);
        for r in rows {
            let r = broken(r);
            let page = self.pages.len();
            self.room(tall(&r) + RULE);
            if self.pages.len() > page {
                self.cells(&head, &widths, &right, SOFT);
            }
            let pts = vec![[MARGIN, self.y], [PAGE[0] - MARGIN, self.y]];
            self.push(Item::Polyline { pts, closed: false, weight_mm: 0.1, rgb: [190, 190, 190], layer: 0 });
            self.y -= RULE;
            self.cells(&r, &widths, &right, INK);
        }
        self.y -= 1.5;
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
    lay_out(d, &[]).sheets
}

fn lay_out(d: &Document, pics: &[Picture]) -> Laid {
    let rtl = pdf::first_strong_is_rtl(&d.title);
    let mut p = Pages { pages: vec![vec![]], y: PAGE[1] - MARGIN, rtl, heads: vec![] };
    p.block(&d.title, 6.0, INK);
    if !d.project.is_empty() {
        p.y -= 1.0;
        p.block(&d.project, 4.0, SOFT);
    }
    p.y -= 2.0;
    d.cover.iter().for_each(|(label, value)| p.fact(label, value, INK));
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
        for b in d.blocks(s, pics) {
            match b {
                Block::Note(v) => p.block(&v, BODY, SOFT),
                Block::Facts(rows) => rows.iter().for_each(|(label, value)| p.fact(label, value, INK)),
                Block::Grid { head, rows } => p.grid(&head, &rows),
                Block::Picture(k) => p.picture(&pics[k]),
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
    documents_pdf_ctl(m, keys, units, text, None)
}

/// [`documents_pdf`] that counts its pictures in `ctl` and stops when that is cancelled.
pub fn documents_pdf_ctl(
    m: &Model,
    keys: &[&str],
    units: LengthUnits,
    text: Text,
    ctl: Option<&Progress>,
) -> Result<Vec<u8>, SheetError> {
    let docs = keys.iter().map(|k| document(m, k, units, text)).collect::<Result<Vec<_>, _>>()?;
    count(m, &docs, ctl)?;
    let mut book = pdf::PdfBook::new(Vec::new()).map_err(me)?;
    let name = docs.iter().map(|d| d.title.as_str()).collect::<Vec<_>>().join(", ");
    book.set_info(&name, pdf::PRODUCER);
    let info = m.project_info().map_err(me)?;
    book.set_credit(&info.author, &info.issue_date);
    let mut places: Vec<Place> = vec![];
    for d in &docs {
        let laid = lay_out(d, &pictures(m, d, units, text, ctl)?);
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
