// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own title blocks: an office draws its stamp as cells (a caption, a project or sheet field,
//! fixed text, the logo or revision rows), keeps it in the project file and in a JSON template
//! file, and sheets take it instead of the profile's stamp. The profile's stamp and a template
//! are drawn by the same `draw_stamp`; `apply_stamp_edit` is the one write for the editor
//! window and the AI tool.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use ddc_model::{Model, Revision, SheetDef};
use rusqlite::types::Value as Sql;
use serde_json::{json, Map, Value};

use super::{
    data, fit_text, num, paper_size, std_word, text, text_w, Pen, SheetError, SheetLogo, StampCell,
    LOGO_FIELDS, STAMP,
};

/// Sheet field naming the template the sheet draws. A profile name (iso, gost) means the
/// profile's own stamp: a drawing set run keeps old values, so going back needs a value.
pub const STAMP_TEMPLATE_FIELD: &str = "stamp_template";
/// Property kind of stored templates (row 0): key = template name, value = the template file.
const KIND: &str = "stamp_template";
pub const FILE_FORMAT: &str = "ocd.stamp_template";
const FILE_VERSION: u64 = 1;
pub const MAX_NAME: usize = 60;
pub const MAX_CELLS: usize = 120;
pub const MAX_ROWS: u32 = 20;
pub const MAX_TEXT: usize = 200;
/// Largest stamp side, mm: the long side of A0.
pub const MAX_SIDE: f64 = 1189.0;
/// Allowed value text height of a cell, mm.
pub const VALUE_H: (f64, f64) = (1.0, 10.0);
/// Lowest revision row, mm: text below it is not readable on paper.
pub const MIN_ROW_H: f64 = 2.5;
/// Values a sheet fills itself, beside the project information fields.
pub const SHEET_FIELDS: [&str; 8] = [
    "title",
    "sheet",
    "sheets",
    "scale",
    "revision",
    "identification",
    "date",
    "issue_date",
];
/// Most problems listed at once; the rest are counted.
const MAX_ISSUES: usize = 20;
const EPS: f64 = 1e-6;
/// Inner lines of revision rows, mm.
const ROW_WEIGHT: f64 = 0.25;

type Words<'a> = Option<&'a dyn Fn(&str) -> String>;

/// What a template cell shows under its caption.
#[derive(Clone, Debug, PartialEq)]
pub enum CellSource {
    /// Only the frame and the caption.
    None,
    /// A project or sheet value by its field name (`known_fields`).
    Field(String),
    /// Fixed text; a catalog key is written in the document language.
    Text(String),
    /// The project logo.
    Logo,
    /// The latest revisions of the sheet, newest first, under a header row.
    Revisions(u32),
}

/// A template cell: [x, y] from the lower-left corner of the stamp, mm.
#[derive(Clone, Debug, PartialEq)]
pub struct TplCell {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Caption at the top of the cell; a catalog key is written in the document language.
    pub label: String,
    pub source: CellSource,
    /// Value text height, mm; None: the profile's.
    pub value_h: Option<f64>,
}

impl TplCell {
    pub fn new(x: f64, y: f64, w: f64, h: f64, label: &str, source: CellSource) -> Self {
        TplCell {
            x,
            y,
            w,
            h,
            label: label.to_string(),
            source,
            value_h: None,
        }
    }

    fn to_json(&self) -> Value {
        let mut o = Map::new();
        for (k, v) in [("x", self.x), ("y", self.y), ("w", self.w), ("h", self.h)] {
            o.insert(k.into(), json!(v));
        }
        if !self.label.is_empty() {
            o.insert("label".into(), json!(self.label));
        }
        match &self.source {
            CellSource::None => {}
            CellSource::Field(f) => {
                o.insert("field".into(), json!(f));
            }
            CellSource::Text(t) => {
                o.insert("text".into(), json!(t));
            }
            CellSource::Logo => {
                o.insert("logo".into(), json!(true));
            }
            CellSource::Revisions(n) => {
                o.insert("revisions".into(), json!(n));
            }
        }
        if let Some(h) = self.value_h {
            o.insert("value_h".into(), json!(h));
        }
        Value::Object(o)
    }
}

/// An office's own title block.
#[derive(Clone, Debug, PartialEq)]
pub struct StampTemplate {
    pub name: String,
    /// Size, mm.
    pub w: f64,
    pub h: f64,
    pub cells: Vec<TplCell>,
}

/// A problem of a template or an edit, told in words: the field, what came, what is allowed.
#[derive(Clone, Debug, PartialEq)]
pub struct StampIssue {
    pub code: &'static str,
    /// The cell (index from 0, caption) the problem is about.
    pub cell: Option<(usize, String)>,
    /// Slot values; a value `@<catalog key>` is a word of the catalog.
    pub args: Vec<(&'static str, String)>,
}

/// English texts: the fallback of every language and the words of the AI tool.
const EN: &str = include_str!("../../../ui/data/i18n/en/sheets_stamp_tpl.json");

fn en(key: &str) -> String {
    static MAP: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| serde_json::from_str(EN).unwrap_or_default())
        .get(key)
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

/// `key` in the catalog `words`, else English.
fn word(words: Words, key: &str) -> String {
    match words.map(|w| w(key)) {
        Some(s) if !s.is_empty() && s != key => s,
        _ => en(key),
    }
}

/// A caption or fixed text: a catalog key in the document language, other text as written.
pub fn catalog_word(words: Words, s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    match words.map(|w| w(s)) {
        Some(t) if !t.is_empty() && t != s => t,
        _ if s.starts_with("sheets.") => match en(s) {
            t if t != s => t,
            _ => s.to_string(),
        },
        _ => s.to_string(),
    }
}

fn fill(t: &str, args: &[(&str, String)]) -> String {
    args.iter()
        .fold(t.to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

/// Millimetres for a message: one decimal at most.
fn mm(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    }
}

impl StampIssue {
    fn new(code: &'static str, args: Vec<(&'static str, String)>) -> Self {
        StampIssue {
            code,
            cell: None,
            args,
        }
    }

    fn at(mut self, i: usize, c: &TplCell) -> Self {
        self.cell = Some((i, c.label.clone()));
        self
    }

    /// The sentence in the catalog `words` (the document or interface language), else English.
    pub fn text(&self, words: Words) -> String {
        let mut args: Vec<(&str, String)> = self
            .args
            .iter()
            .map(|(k, v)| match v.strip_prefix('@') {
                Some(key) => (*k, word(words, key)),
                None => (*k, v.clone()),
            })
            .collect();
        if let Some((i, label)) = &self.cell {
            let n = (i + 1).to_string();
            let label = catalog_word(words, label);
            let at = if label.trim().is_empty() {
                fill(&word(words, "sheets.stamp_tpl.err.cell"), &[("n", n)])
            } else {
                let a = [("n", n), ("label", label)];
                fill(&word(words, "sheets.stamp_tpl.err.cell_named"), &a)
            };
            args.push(("at", at));
        }
        fill(
            &word(words, &format!("sheets.stamp_tpl.err.{}", self.code)),
            &args,
        )
    }
}

impl std::fmt::Display for StampIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text(None))
    }
}

/// Several problems, one per line.
pub fn issues_text(issues: &[StampIssue], words: Words) -> String {
    issues
        .iter()
        .map(|i| i.text(words))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Fields a cell may show: the project information, the sheet's own values, the profiles' cells.
pub fn known_fields() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    let mut put = |f: &'static str| {
        if !out.contains(&f) {
            out.push(f);
        }
    };
    for (k, _) in ddc_model::ProjectInfo::default().fields() {
        put(k);
    }
    for k in SHEET_FIELDS {
        put(k);
    }
    let d: &'static Value = data();
    for st in d["standards"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        for c in st["stamp"]["cells"].as_array().into_iter().flatten() {
            if let Some(f) = c.get("field").and_then(Value::as_str) {
                put(f);
            }
        }
    }
    out
}

/// A built-in title block name: it cannot name a template.
pub fn is_profile(name: &str) -> bool {
    super::standards()
        .iter()
        .any(|s| s.eq_ignore_ascii_case(name.trim()))
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "@sheets.stamp_tpl.type.nothing",
        Value::Bool(_) => "@sheets.stamp_tpl.type.bool",
        Value::Number(_) => "@sheets.stamp_tpl.type.number",
        Value::String(_) => "@sheets.stamp_tpl.type.text",
        Value::Array(_) => "@sheets.stamp_tpl.type.list",
        Value::Object(_) => "@sheets.stamp_tpl.type.object",
    }
}

const TOP_KEYS: [&str; 6] = ["format", "version", "name", "w", "h", "cells"];
const CELL_KEYS: [&str; 10] = [
    "x",
    "y",
    "w",
    "h",
    "label",
    "field",
    "text",
    "logo",
    "revisions",
    "value_h",
];

impl StampTemplate {
    /// An empty template of `w` x `h` mm.
    pub fn new(name: &str, w: f64, h: f64) -> Self {
        StampTemplate {
            name: name.to_string(),
            w,
            h,
            cells: vec![],
        }
    }

    pub fn to_json(&self) -> Value {
        let cells: Vec<Value> = self.cells.iter().map(TplCell::to_json).collect();
        json!({
            "format": FILE_FORMAT,
            "version": FILE_VERSION,
            "name": self.name,
            "w": self.w,
            "h": self.h,
            "cells": cells,
        })
    }

    /// The template file: the same JSON the project keeps.
    pub fn to_file(&self) -> String {
        serde_json::to_string_pretty(&self.to_json()).unwrap_or_default() + "\n"
    }

    pub fn from_file(text: &str) -> Result<Self, Vec<StampIssue>> {
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| vec![StampIssue::new("json", vec![("why", e.to_string())])])?;
        Self::from_json(&v)
    }

    /// The template of a file or a tool argument; the shape only, `check` judges the content.
    pub fn from_json(v: &Value) -> Result<Self, Vec<StampIssue>> {
        let Some(o) = v.as_object() else {
            let a = vec![
                ("key", "template".into()),
                ("want", "@sheets.stamp_tpl.type.object".into()),
                ("got", kind_of(v).into()),
            ];
            return Err(vec![StampIssue::new("top_type", a)]);
        };
        let mut issues = vec![];
        for k in o.keys().filter(|k| !TOP_KEYS.contains(&k.as_str())) {
            let a = vec![("got", k.clone()), ("want", TOP_KEYS.join(", "))];
            issues.push(StampIssue::new("top_key", a));
        }
        if let Some(f) = o.get("format") {
            if f.as_str() != Some(FILE_FORMAT) {
                let got = f.as_str().map_or_else(|| f.to_string(), str::to_string);
                issues.push(StampIssue::new(
                    "format",
                    vec![("got", got), ("want", FILE_FORMAT.into())],
                ));
            }
        }
        if let Some(n) = o.get("version") {
            if n.as_u64() != Some(FILE_VERSION) {
                let a = vec![("got", n.to_string()), ("want", FILE_VERSION.to_string())];
                issues.push(StampIssue::new("version", a));
            }
        }
        let top_type = |key: &'static str, want: &'static str, got: &Value| {
            let a = vec![
                ("key", key.to_string()),
                ("want", want.to_string()),
                ("got", kind_of(got).to_string()),
            ];
            StampIssue::new("top_type", a)
        };
        let name = match o.get("name") {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(x) => {
                issues.push(top_type("name", "@sheets.stamp_tpl.type.text", x));
                String::new()
            }
        };
        let mut side = |key: &'static str| match o.get(key) {
            Some(x) if x.is_number() => x.as_f64().unwrap_or(f64::NAN),
            x => {
                issues.push(top_type(
                    key,
                    "@sheets.stamp_tpl.type.number",
                    x.unwrap_or(&Value::Null),
                ));
                f64::NAN
            }
        };
        let (w, h) = (side("w"), side("h"));
        let mut cells = vec![];
        match o.get("cells") {
            None => {}
            Some(Value::Array(list)) => {
                for (i, c) in list.iter().enumerate() {
                    match cell_of(i, c) {
                        Ok(c) => cells.push(c),
                        Err(mut e) => issues.append(&mut e),
                    }
                }
            }
            Some(x) => issues.push(top_type("cells", "@sheets.stamp_tpl.type.list", x)),
        }
        if issues.is_empty() {
            Ok(StampTemplate { name, w, h, cells })
        } else {
            Err(capped(issues))
        }
    }

    /// Problems of the template in words; empty: it can be saved and drawn.
    pub fn check(&self) -> Vec<StampIssue> {
        let mut out = vec![];
        let name = self.name.trim();
        let chars = name.chars().count();
        if name.is_empty() {
            out.push(StampIssue::new("name_empty", vec![]));
        } else if chars > MAX_NAME {
            let a = vec![("got", chars.to_string()), ("max", MAX_NAME.to_string())];
            out.push(StampIssue::new("name_long", a));
        } else if is_profile(name) {
            out.push(StampIssue::new(
                "name_reserved",
                vec![("got", name.to_string())],
            ));
        }
        let side_ok = |v: f64| v.is_finite() && v > 0.0 && v <= MAX_SIDE;
        let (w_ok, h_ok) = (side_ok(self.w), side_ok(self.h));
        if !(w_ok && h_ok) {
            let a = vec![("w", mm(self.w)), ("h", mm(self.h)), ("max", mm(MAX_SIDE))];
            out.push(StampIssue::new("size", a));
        }
        if self.cells.is_empty() {
            out.push(StampIssue::new("no_cells", vec![]));
        } else if self.cells.len() > MAX_CELLS {
            let a = vec![
                ("got", self.cells.len().to_string()),
                ("max", MAX_CELLS.to_string()),
            ];
            out.push(StampIssue::new("many_cells", a));
        }
        let known = known_fields();
        let mut sized = vec![];
        for (i, c) in self.cells.iter().enumerate() {
            let fin = [c.x, c.y, c.w, c.h].iter().all(|v| v.is_finite());
            if !fin || c.w <= 0.0 || c.h <= 0.0 {
                let a = vec![("w", mm(c.w)), ("h", mm(c.h))];
                out.push(StampIssue::new("cell_size", a).at(i, c));
                continue;
            }
            sized.push(i);
            if w_ok && (c.x < -EPS || c.x + c.w > self.w + EPS) {
                let a = vec![
                    ("from", mm(c.x)),
                    ("to", mm(c.x + c.w)),
                    ("max", mm(self.w)),
                ];
                out.push(StampIssue::new("outside_x", a).at(i, c));
            }
            if h_ok && (c.y < -EPS || c.y + c.h > self.h + EPS) {
                let a = vec![
                    ("from", mm(c.y)),
                    ("to", mm(c.y + c.h)),
                    ("max", mm(self.h)),
                ];
                out.push(StampIssue::new("outside_y", a).at(i, c));
            }
            let long = |s: &str| s.chars().count() > MAX_TEXT;
            if long(&c.label) {
                let a = vec![
                    ("got", c.label.chars().count().to_string()),
                    ("max", MAX_TEXT.to_string()),
                ];
                out.push(StampIssue::new("text_long", a).at(i, c));
            }
            match &c.source {
                CellSource::Field(f) if !known.contains(&f.as_str()) => {
                    let a = vec![("got", f.clone()), ("want", known.join(", "))];
                    out.push(StampIssue::new("field", a).at(i, c));
                }
                CellSource::Text(t) if long(t) => {
                    let a = vec![
                        ("got", t.chars().count().to_string()),
                        ("max", MAX_TEXT.to_string()),
                    ];
                    out.push(StampIssue::new("text_long", a).at(i, c));
                }
                CellSource::Revisions(n) if *n < 1 || *n > MAX_ROWS => {
                    let a = vec![("got", n.to_string()), ("max", MAX_ROWS.to_string())];
                    out.push(StampIssue::new("rows", a).at(i, c));
                }
                CellSource::Revisions(n) if c.h / f64::from(n + 1) < MIN_ROW_H - EPS => {
                    let a = vec![("got", mm(c.h / f64::from(n + 1))), ("min", mm(MIN_ROW_H))];
                    out.push(StampIssue::new("row_h", a).at(i, c));
                }
                _ => {}
            }
            if let Some(vh) = c.value_h {
                if !(vh.is_finite() && vh >= VALUE_H.0 && vh <= VALUE_H.1) {
                    let a = vec![
                        ("got", mm(vh)),
                        ("min", mm(VALUE_H.0)),
                        ("max", mm(VALUE_H.1)),
                    ];
                    out.push(StampIssue::new("value_h", a).at(i, c));
                }
            }
        }
        // each pair once; the later cell is named, the earlier one is the other
        for (k, &j) in sized.iter().enumerate() {
            for &i in &sized[..k] {
                let (a, b) = (&self.cells[i], &self.cells[j]);
                let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                if ox > EPS && oy > EPS {
                    let a = vec![("other", (i + 1).to_string()), ("w", mm(ox)), ("h", mm(oy))];
                    out.push(StampIssue::new("overlap", a).at(j, b));
                }
            }
        }
        capped(out)
    }

    /// Why the template does not fit inside the frame of a sheet; None: it fits.
    pub fn fit_issue(&self, sheet: &SheetDef) -> Option<StampIssue> {
        let (fw, fh) = frame_inner(&sheet.standard, &sheet.paper, sheet.landscape).ok()?;
        if self.w <= fw + EPS && self.h <= fh + EPS {
            return None;
        }
        let a = vec![
            ("sheet", sheet.number.clone()),
            ("w", mm(self.w)),
            ("h", mm(self.h)),
            ("paper", sheet.paper.clone()),
            ("fw", mm(fw)),
            ("fh", mm(fh)),
        ];
        Some(StampIssue::new("fit", a))
    }

    /// The cells as the stamp draws them, words in the document language.
    pub(super) fn draw_cells(&self, words: Words) -> Vec<CellDraw> {
        self.cells
            .iter()
            .map(|c| {
                let (field, value, logo, rows) = match &c.source {
                    CellSource::None => (None, None, false, 0),
                    CellSource::Field(f) => (Some(f.clone()), None, false, 0),
                    CellSource::Text(t) => (None, Some(catalog_word(words, t)), false, 0),
                    CellSource::Logo => (None, None, true, 0),
                    CellSource::Revisions(n) => (None, None, false, *n as usize),
                };
                CellDraw {
                    rect: [c.x, c.y, c.w, c.h],
                    label: catalog_word(words, &c.label),
                    fixed: String::new(),
                    value,
                    field,
                    value_h: c.value_h,
                    logo,
                    rows,
                }
            })
            .collect()
    }
}

fn capped(mut v: Vec<StampIssue>) -> Vec<StampIssue> {
    if v.len() > MAX_ISSUES {
        let more = v.len() - MAX_ISSUES;
        v.truncate(MAX_ISSUES);
        v.push(StampIssue::new("more", vec![("n", more.to_string())]));
    }
    v
}

fn cell_of(i: usize, v: &Value) -> Result<TplCell, Vec<StampIssue>> {
    let blank = TplCell::new(0.0, 0.0, 0.0, 0.0, "", CellSource::None);
    let Some(o) = v.as_object() else {
        let a = vec![
            ("key", "cell".into()),
            ("want", "@sheets.stamp_tpl.type.object".into()),
            ("got", kind_of(v).into()),
        ];
        return Err(vec![StampIssue::new("type", a).at(i, &blank)]);
    };
    let label = o.get("label").and_then(Value::as_str).unwrap_or_default();
    let here = TplCell::new(0.0, 0.0, 0.0, 0.0, label, CellSource::None);
    let mut issues = vec![];
    for k in o.keys().filter(|k| !CELL_KEYS.contains(&k.as_str())) {
        let a = vec![("got", k.clone()), ("want", CELL_KEYS.join(", "))];
        issues.push(StampIssue::new("key", a).at(i, &here));
    }
    let mut bad = |key: &'static str, want: &'static str, got: &Value| {
        let a = vec![
            ("key", key.to_string()),
            ("want", want.to_string()),
            ("got", kind_of(got).to_string()),
        ];
        issues.push(StampIssue::new("type", a).at(i, &here));
    };
    let mut n = |key: &'static str, need: bool| match o.get(key) {
        Some(x) if x.is_number() => x.as_f64(),
        None if !need => None,
        x => {
            bad(
                key,
                "@sheets.stamp_tpl.type.number",
                x.unwrap_or(&Value::Null),
            );
            Some(f64::NAN)
        }
    };
    let (x, y, w, h) = (n("x", true), n("y", true), n("w", true), n("h", true));
    let value_h = n("value_h", false);
    let mut text_of = |key: &'static str| match o.get(key) {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(x) => {
            bad(key, "@sheets.stamp_tpl.type.text", x);
            None
        }
    };
    if o.contains_key("label") && !o["label"].is_string() {
        text_of("label");
    }
    let field = text_of("field");
    let fixed = text_of("text");
    let logo = match o.get("logo") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(x) => {
            bad("logo", "@sheets.stamp_tpl.type.bool", x);
            false
        }
    };
    let rows = match o.get("revisions") {
        None => None,
        Some(x) => match x.as_u64() {
            Some(r) => Some(u32::try_from(r).unwrap_or(u32::MAX)),
            None => {
                bad("revisions", "@sheets.stamp_tpl.type.whole", x);
                None
            }
        },
    };
    let mut given = vec![];
    if field.is_some() {
        given.push("field");
    }
    if fixed.is_some() {
        given.push("text");
    }
    if logo {
        given.push("logo");
    }
    if rows.is_some() {
        given.push("revisions");
    }
    if given.len() > 1 {
        let a = vec![("got", given.join(", "))];
        issues.push(StampIssue::new("two_sources", a).at(i, &here));
    }
    if !issues.is_empty() {
        return Err(issues);
    }
    let source = match (field, fixed, logo, rows) {
        (Some(f), ..) => CellSource::Field(f),
        (_, Some(t), ..) => CellSource::Text(t),
        (_, _, true, _) => CellSource::Logo,
        (.., Some(r)) => CellSource::Revisions(r),
        _ => CellSource::None,
    };
    let nan = f64::NAN;
    Ok(TplCell {
        x: x.unwrap_or(nan),
        y: y.unwrap_or(nan),
        w: w.unwrap_or(nan),
        h: h.unwrap_or(nan),
        label: label.to_string(),
        source,
        value_h,
    })
}

/// Width and height inside the frame of a sheet, mm.
fn frame_inner(standard: &str, paper: &str, landscape: bool) -> Result<(f64, f64), SheetError> {
    let (w, h) = paper_size(paper, landscape)?;
    let fr = &data()["standards"][standard]["frame"];
    let x = num(fr, "left") + num(fr, "right");
    let y = num(fr, "top") + num(fr, "bottom");
    Ok((w - x, h - y))
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Stored templates by name; a row that no longer reads is left out.
pub fn templates(m: &Model) -> Result<Vec<StampTemplate>, SheetError> {
    let mut out = vec![];
    for (k, v, _) in m.props(KIND, 0).map_err(me)? {
        if let Sql::Text(s) = v {
            if let Ok(mut t) = StampTemplate::from_file(&s) {
                t.name = k;
                out.push(t);
            }
        }
    }
    Ok(out)
}

/// Names of the stored templates, without reading them.
pub fn template_names(m: &Model) -> Vec<String> {
    m.props(KIND, 0)
        .map(|v| v.into_iter().map(|p| p.0).collect())
        .unwrap_or_default()
}

/// The stored template `name`.
pub fn template(m: &Model, name: &str) -> Result<Option<StampTemplate>, SheetError> {
    Ok(templates(m)?.into_iter().find(|t| t.name == name))
}

/// The template a sheet draws; None: the profile's stamp (no field, a profile or a missing name).
pub fn sheet_template(m: &Model, def: &SheetDef) -> Result<Option<StampTemplate>, SheetError> {
    match def.fields.get(STAMP_TEMPLATE_FIELD).map(|s| s.trim()) {
        Some(n) if !n.is_empty() && !is_profile(n) => template(m, n),
        _ => Ok(None),
    }
}

/// The template the sheets of the drawing set draw, if they draw one.
pub fn drawing_set_template(m: &Model) -> Option<String> {
    let first = m.drawing_set_sheets().ok()?.first()?.0;
    let def = m.sheet(first).ok()?;
    sheet_template(m, &def).ok()?.map(|t| t.name)
}

/// Title-block cells with a field, at their place on the sheet: the template's when the sheet
/// draws one, else the profile's.
pub fn sheet_stamp_cells(m: &Model, def: &SheetDef) -> Result<Vec<StampCell>, SheetError> {
    let Some(t) = sheet_template(m, def)? else {
        return super::stamp_cells(&def.standard, &def.paper, def.landscape);
    };
    let (w, _) = paper_size(&def.paper, def.landscape)?;
    let fr = &data()["standards"][def.standard.as_str()]["frame"];
    let (sx, sy) = (w - num(fr, "right") - t.w, num(fr, "bottom"));
    Ok(t.cells
        .iter()
        .filter_map(|c| match &c.source {
            CellSource::Field(f) => Some(StampCell {
                key: f.clone(),
                label: catalog_word(None, &c.label),
                rect: [sx + c.x, sy + c.y, c.w, c.h],
            }),
            _ => None,
        })
        .collect())
}

/// Sheets an edit selects the stamp on.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetScope {
    All,
    /// The sheets the drawing set made.
    DrawingSet,
    /// A sheet set by name.
    Set(String),
}

/// One change of templates: save (create or replace), delete, select on sheets. `name` is a
/// template, or a profile (iso, gost) to select the profile's stamp again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StampEdit {
    pub name: String,
    pub template: Option<StampTemplate>,
    pub delete: bool,
    pub select: Option<SheetScope>,
}

/// What an edit writes: the template saved or deleted, and the sheets with their new values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StampChange {
    pub saved: bool,
    pub deleted: bool,
    pub sheets: Vec<(i64, SheetDef)>,
}

/// Why an edit was not written.
#[derive(Debug)]
pub enum StampFail {
    Refused(Vec<StampIssue>),
    Model(ddc_model::Error),
}

impl StampFail {
    pub fn text(&self, words: Words) -> String {
        match self {
            StampFail::Refused(v) => issues_text(v, words),
            StampFail::Model(e) => e.to_string(),
        }
    }

    /// Nothing would change: the edit is already in place.
    pub fn is_no_effect(&self) -> bool {
        matches!(self, StampFail::Refused(v) if v.len() == 1 && v[0].code == "nothing")
    }

    pub fn into_model(self) -> ddc_model::Error {
        match self {
            StampFail::Refused(v) => ddc_model::Error::Invalid(issues_text(&v, None)),
            StampFail::Model(e) => e,
        }
    }
}

impl From<ddc_model::Error> for StampFail {
    fn from(e: ddc_model::Error) -> Self {
        StampFail::Model(e)
    }
}

fn refused<T>(code: &'static str, args: Vec<(&'static str, String)>) -> Result<T, StampFail> {
    Err(StampFail::Refused(vec![StampIssue::new(code, args)]))
}

fn scope_sheets(m: &Model, scope: &SheetScope) -> Result<Vec<i64>, StampFail> {
    let ids: Vec<i64> = match scope {
        SheetScope::All => m.sheets()?.into_iter().map(|s| s.0).collect(),
        SheetScope::DrawingSet => m.drawing_set_sheets()?.into_iter().map(|s| s.0).collect(),
        SheetScope::Set(name) => {
            let sets = m.sheet_sets()?;
            let want = name.trim();
            match sets.iter().find(|s| s.1.trim().eq_ignore_ascii_case(want)) {
                Some(s) => s.2.clone(),
                None => {
                    let names: Vec<&str> = sets.iter().map(|s| s.1.as_str()).collect();
                    let list = match names.is_empty() {
                        true => "@sheets.stamp_tpl.scope.none".to_string(),
                        false => names.join(", "),
                    };
                    return refused("no_set", vec![("got", want.to_string()), ("want", list)]);
                }
            }
        }
    };
    if ids.is_empty() {
        let got = match scope {
            SheetScope::All => "@sheets.stamp_tpl.scope.all".to_string(),
            SheetScope::DrawingSet => "@sheets.stamp_tpl.scope.drawing_set".to_string(),
            SheetScope::Set(n) => n.clone(),
        };
        return refused("no_sheets", vec![("got", got)]);
    }
    Ok(ids)
}

/// What `e` would write, checked in full; nothing is written.
pub fn plan_stamp_edit(m: &Model, e: &StampEdit) -> Result<StampChange, StampFail> {
    let name = e.name.trim().to_string();
    let profile = is_profile(&name);
    if e.template.is_none() && !e.delete && e.select.is_none() {
        return refused("nothing_asked", vec![]);
    }
    if e.delete && e.template.is_some() {
        return refused("delete_and_save", vec![]);
    }
    if profile && (e.template.is_some() || e.delete) {
        return refused("name_reserved", vec![("got", name)]);
    }
    let stored = if profile {
        None
    } else {
        template(m, &name).map_err(|x| StampFail::Model(ddc_model::Error::Invalid(x.0)))?
    };
    let unknown = || {
        let names: Vec<String> = templates(m)
            .map(|v| v.into_iter().map(|t| t.name).collect())
            .unwrap_or_default();
        let list = if names.is_empty() {
            "@sheets.stamp_tpl.scope.none".to_string()
        } else {
            names.join(", ")
        };
        refused::<StampChange>("unknown", vec![("got", name.clone()), ("want", list)])
    };
    let after = match &e.template {
        Some(t) => {
            let mut t = t.clone();
            t.name.clone_from(&name);
            let issues = t.check();
            if !issues.is_empty() {
                return Err(StampFail::Refused(issues));
            }
            Some(t)
        }
        None if profile => None,
        None => match &stored {
            Some(t) => Some(t.clone()),
            None => return unknown(),
        },
    };
    if e.delete && e.select.is_some() && !profile {
        return refused("delete_and_select", vec![]);
    }
    let mut change = StampChange {
        saved: e.template.is_some() && stored != after,
        deleted: e.delete,
        sheets: vec![],
    };
    let sheets = m.sheets()?;
    if e.delete {
        for (id, def) in &sheets {
            if def.fields.get(STAMP_TEMPLATE_FIELD).map(|s| s.trim()) == Some(name.as_str()) {
                let mut d = def.clone();
                d.fields.remove(STAMP_TEMPLATE_FIELD);
                change.sheets.push((*id, d));
            }
        }
    }
    if let Some(scope) = &e.select {
        let mut issues = vec![];
        for id in scope_sheets(m, scope)? {
            let Some((_, def)) = sheets.iter().find(|s| s.0 == id) else {
                continue;
            };
            let mut d = def.clone();
            match &after {
                Some(t) => {
                    if let Some(i) = t.fit_issue(def) {
                        issues.push(i);
                    }
                    d.fields.insert(STAMP_TEMPLATE_FIELD.into(), name.clone());
                }
                None => {
                    d.standard = name.to_ascii_lowercase();
                    // a drawing set run keeps an old value: the profile name replaces it
                    if d.fields.contains_key(STAMP_TEMPLATE_FIELD) {
                        d.fields
                            .insert(STAMP_TEMPLATE_FIELD.into(), d.standard.clone());
                    }
                }
            }
            if &d != def {
                change.sheets.push((id, d));
            }
        }
        if !issues.is_empty() {
            return Err(StampFail::Refused(capped(issues)));
        }
    }
    if !change.saved && !change.deleted && change.sheets.is_empty() {
        return refused("nothing", vec![]);
    }
    Ok(change)
}

/// Checks and writes `e`: the template row, then the sheets. The caller makes it one undo step
/// (`Editor::run_op`, an AI plan's Apply).
pub fn apply_stamp_edit(m: &mut Model, e: &StampEdit) -> Result<StampChange, StampFail> {
    let change = plan_stamp_edit(m, e)?;
    let name = e.name.trim();
    if change.deleted {
        m.set_prop(KIND, 0, name, None)?;
    } else if change.saved {
        if let Some(t) = &e.template {
            let mut t = t.clone();
            t.name = name.to_string();
            m.set_prop(KIND, 0, name, Some((Sql::Text(t.to_file()), "")))?;
        }
    }
    for (id, def) in &change.sheets {
        m.update_sheet(*id, def)?;
    }
    Ok(change)
}

/// One cell as the title block draws it, from the profile data or a template; `rect` is
/// [x, y, w, h] from the stamp's lower-left corner, words already in the document language.
pub(super) struct CellDraw {
    pub rect: [f64; 4],
    pub label: String,
    /// Fixed text before the value, drawn when there is no caption (profile cells).
    pub fixed: String,
    /// The value itself, when it is not a field (template text).
    pub value: Option<String>,
    pub field: Option<String>,
    pub value_h: Option<f64>,
    pub logo: bool,
    /// Revision rows under a header row; 0: none.
    pub rows: usize,
}

/// Text heights and the frame weight of a profile's stamp, mm.
pub(super) struct StampStyle {
    pub lh: f64,
    pub vh: f64,
    pub min_h: f64,
    pub weight: f64,
    /// Lines between the cells; as heavy as the frame where the standard sets none.
    pub inner: f64,
}

impl StampStyle {
    pub(super) fn of(st: &Value) -> Self {
        let (lh, vh) = (num(st, "stamp_label_h"), num(st, "stamp_value_h"));
        let min_h = st
            .get("stamp_min_h")
            .and_then(Value::as_f64)
            .unwrap_or(lh.min(vh));
        StampStyle {
            lh,
            vh,
            min_h,
            weight: num(&st["frame"], "weight"),
            inner: st.get("stamp_inner").and_then(Value::as_f64).unwrap_or_else(|| num(&st["frame"], "weight")),
        }
    }
}

/// The cells of a profile's stamp from the data file.
pub(super) fn profile_cells(sp: &Value, standard: &str, words: Words) -> Vec<CellDraw> {
    sp["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let key = text(c, "key");
            let field = c.get("field").and_then(Value::as_str).map(str::to_string);
            CellDraw {
                rect: [num(c, "x"), num(c, "y"), num(c, "w"), num(c, "h")],
                label: std_word(words, standard, &key, &text(c, "label")),
                fixed: std_word(words, standard, &key, &text(c, "text")),
                value: None,
                logo: field.as_deref().is_some_and(|f| LOGO_FIELDS.contains(&f)),
                field,
                value_h: c.get("value_h").and_then(Value::as_f64),
                rows: 0,
            }
        })
        .collect()
}

/// Draws the stamp's cells at `at` (sheet mm): frames, captions, values fitted to the cell
/// (smaller text, then "…"), the logo in the first cell that holds it, revision rows.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_stamp(
    pen: &mut Pen,
    at: [f64; 2],
    cells: &[CellDraw],
    fields: &BTreeMap<String, String>,
    revisions: &[Revision],
    logo: Option<&crate::logo::Logo>,
    s: &StampStyle,
    words: Words,
) -> Option<SheetLogo> {
    let mut logo_place: Option<SheetLogo> = None;
    if s.inner < s.weight {
        let ends = |k: usize| {
            let lo = cells.iter().map(|c| c.rect[k]).fold(f64::INFINITY, f64::min);
            (lo, cells.iter().map(|c| c.rect[k] + c.rect[k + 2]).fold(lo, f64::max))
        };
        let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
        if x0.is_finite() && y0.is_finite() {
            pen.rect(at[0] + x0, at[1] + y0, x1 - x0, y1 - y0, s.weight, STAMP);
        }
    }
    for c in cells {
        let (cx, cy, cw, ch) = (at[0] + c.rect[0], at[1] + c.rect[1], c.rect[2], c.rect[3]);
        pen.rect(cx, cy, cw, ch, s.inner, STAMP);
        if c.rows > 0 {
            revision_rows(pen, [cx, cy, cw, ch], c.rows, revisions, s, words);
            continue;
        }
        let value = c
            .value
            .clone()
            .or_else(|| c.field.as_ref().and_then(|f| fields.get(f)).cloned())
            .unwrap_or_default();
        let vh = c.value_h.unwrap_or(s.vh);
        let mut x = cx + 1.0;
        if let (Some(lg), true, None) = (logo, c.logo, &logo_place) {
            // the picture takes the left of the cell under the caption; the text keeps the rest
            let top = if c.label.is_empty() { 0.0 } else { s.lh + 1.5 };
            let bw = if c.field.is_some() {
                cw * 0.42
            } else {
                cw - 2.0
            };
            let bh = ch - 2.0 - top;
            if bw > 1.0 && bh > 1.0 {
                let [_, oy, fw, fh] = lg.fit(bw, bh);
                logo_place = Some(SheetLogo {
                    rect: [cx + 1.0, cy + 1.0 + oy, fw, fh],
                    image: lg.to_pdf_image(),
                });
                x = cx + 1.0 + fw + 1.5;
            }
        }
        if !c.label.is_empty() {
            let (lh, label) = fit_text(&c.label, s.lh, 0.75 * s.lh, cw - 1.5);
            pen.text([cx + 1.0, cy + ch - s.lh - 1.0], lh, 0.0, &label, STAMP);
            let (vh, value) = fit_text(&value, vh, s.min_h, cx + cw - 1.0 - x);
            pen.text(
                [x, cy + (ch - s.lh - 1.0 - vh) / 2.0],
                vh,
                0.0,
                &value,
                STAMP,
            );
            continue;
        }
        if !c.fixed.is_empty() {
            // fixed words stay in the cell too and leave the value up to 40 % of it
            let all = cx + cw - 1.0 - x;
            let kept = if value.is_empty() { 0.0 } else { (text_w(&value, vh) + 1.5).min(0.4 * all) };
            let (h, fixed) = fit_text(&c.fixed, s.lh, s.min_h.min(0.75 * s.lh), all - kept);
            pen.text([x, cy + (ch - h) / 2.0], h, 0.0, &fixed, STAMP);
            x += text_w(&fixed, h) + 1.5;
        }
        let (vh, value) = fit_text(&value, vh, s.min_h, cx + cw - 1.0 - x);
        pen.text([x, cy + (ch - vh) / 2.0], vh, 0.0, &value, STAMP);
    }
    logo_place
}

/// Column shares of a revision row: mark, date, description, by.
const REV_COLS: [f64; 4] = [0.14, 0.22, 0.44, 0.20];

/// A header row and `rows` rows of the latest revisions, newest at the top.
fn revision_rows(
    pen: &mut Pen,
    r: [f64; 4],
    rows: usize,
    revs: &[Revision],
    s: &StampStyle,
    words: Words,
) {
    let [cx, cy, cw, ch] = r;
    let rh = ch / (rows + 1) as f64;
    let mut xs = vec![cx];
    for k in REV_COLS {
        let last = xs[xs.len() - 1];
        xs.push(last + cw * k);
    }
    for k in 1..=rows {
        let y = cy + rh * k as f64;
        pen.line(vec![[cx, y], [cx + cw, y]], false, ROW_WEIGHT, STAMP);
    }
    for x in &xs[1..REV_COLS.len()] {
        pen.line(vec![[*x, cy], [*x, cy + ch]], false, ROW_WEIGHT, STAMP);
    }
    let lh = s.lh.min(rh - 1.0).max(0.5);
    let vh = s.vh.min(rh - 1.0).max(0.5);
    let mut put = |row: usize, col: usize, t: &str, h: f64| {
        let avail = xs[col + 1] - xs[col] - 2.0;
        if avail <= 0.0 || t.is_empty() {
            return;
        }
        let (h, t) = fit_text(t, h, s.min_h.min(h), avail);
        let y0 = cy + ch - rh * (row + 1) as f64;
        pen.text([xs[col] + 1.0, y0 + (rh - h) / 2.0], h, 0.0, &t, STAMP);
    };
    let head = ["rev_mark", "rev_date", "rev_desc", "rev_by"];
    let own = ["Rev.", "Date", "Description", "By"];
    for (col, k) in head.iter().enumerate() {
        let key = format!("sheets.paper.{k}");
        let t = match words.map(|w| w(&key)) {
            Some(t) if !t.is_empty() && t != key => t,
            _ => own[col].to_string(),
        };
        put(0, col, &t, lh);
    }
    for (i, rv) in revs.iter().rev().take(rows).enumerate() {
        let vals = [&rv.mark, &rv.date, &rv.description, &rv.author];
        for (col, t) in vals.into_iter().enumerate() {
            put(i + 1, col, t, vh);
        }
    }
}

/// The template drawn alone at the origin with the base profile's text heights: the editor's
/// live preview. `logo_word` marks logo cells, which have no picture here.
pub fn stamp_marks(
    t: &StampTemplate,
    standard: &str,
    fields: &BTreeMap<String, String>,
    revisions: &[Revision],
    words: Words,
    logo_word: &str,
) -> Vec<super::Mark> {
    let d = data();
    let st = d["standards"]
        .get(standard)
        .or_else(|| d["standards"].get("iso"))
        .cloned()
        .unwrap_or(Value::Null);
    let style = StampStyle::of(&st);
    let mut out = vec![];
    let mut pen = Pen {
        out: &mut out,
        vp: None,
    };
    let mut cells = t.draw_cells(words);
    for c in cells.iter_mut().filter(|c| c.logo) {
        c.value = Some(logo_word.to_string());
    }
    draw_stamp(
        &mut pen,
        [0.0, 0.0],
        &cells,
        fields,
        revisions,
        None,
        &style,
        words,
    );
    out.into_iter().map(|(_, m)| m).collect()
}

/// A template drawn instead of the profile's stamp, with the revisions of its sheet.
pub struct OwnStamp<'a> {
    pub template: &'a StampTemplate,
    pub revisions: &'a [Revision],
}

#[cfg(test)]
mod cell_tests {
    use super::super::Mark;
    use super::*;

    #[test]
    fn long_fixed_words_and_a_value_of_two_lines_stay_in_the_cell() {
        let cell = |x: f64, fixed: &str, field: Option<&str>| CellDraw {
            rect: [x, 0.0, 40.0, 8.0],
            label: String::new(),
            fixed: fixed.into(),
            value: None,
            field: field.map(str::to_string),
            value_h: None,
            logo: false,
            rows: 0,
        };
        let cells = [cell(0.0, "Verantwortliche Abteilung und Ansprechpartner des Bauherrn", Some("a")), cell(40.0, "", Some("b"))];
        let fields: BTreeMap<String, String> = [("a", "7"), ("b", "Main St 1\nTown")].map(|f| (f.0.to_string(), f.1.to_string())).into();
        let style = StampStyle { lh: 2.5, vh: 3.5, min_h: 1.8, weight: 0.5, inner: 0.25 };
        let mut marks = vec![];
        let mut pen = Pen { out: &mut marks, vp: None };
        draw_stamp(&mut pen, [0.0, 0.0], &cells, &fields, &[], None, &style, None);
        let texts: Vec<(f64, f64, String)> = marks
            .into_iter()
            .filter_map(|(_, m)| match m {
                Mark::Text { pos, h, s, .. } => Some((pos[0], h, s)),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
        for (x, h, s) in &texts {
            let end = if *x < 40.0 { 40.0 } else { 80.0 };
            assert!(x + text_w(s, *h) <= end + 1e-6, "{s} leaves its cell");
        }
        assert_eq!(texts[1].2, "7");
        assert_eq!(texts[2].2, "Main St 1, Town");
    }
}
