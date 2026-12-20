// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own pen sets: a named line-weight table started from a built-in profile (iso, gost), kept in
//! the project (`prop` rows of kind `pen_set`, ref 0, key the name, value the template JSON) and
//! shared between projects as a small JSON template file. A sheet names its set in the field
//! `pens`; empty or missing, it draws with the profile of its title block.

use ddc_model::{Model, SheetDef, PENS_FIELD};
use rusqlite::types::Value as Sql;
use serde_json::{json, Map, Value};

use super::{data, num, standards, SheetError, Weights};

/// `prop` kind of the project's pen sets.
pub const PEN_KIND: &str = "pen_set";
/// `format` of a template file, and the version this program writes and reads.
pub const TEMPLATE_FORMAT: &str = "ocd.pen_set";
pub const TEMPLATE_VERSION: u64 = 1;
/// A template larger than this is not a pen set.
pub const TEMPLATE_MAX_BYTES: usize = 64 * 1024;
/// Line weights on paper, mm.
pub const WEIGHT_MM: (f64, f64) = (0.05, 5.0);
/// Text heights on paper, mm.
pub const TEXT_MM: (f64, f64) = (1.0, 20.0);
/// Scale denominators a row may end at.
pub const SCALE_LIMITS: (f64, f64) = (1.0, 100_000.0);
pub const NAME_MAX: usize = 64;
pub const ROWS_MAX: usize = 12;
/// Columns of a row: line weights, then text heights (the keys of the data file and template).
pub const WEIGHT_COLS: [&str; 5] = ["cut", "outline", "thin", "hatch", "dim"];
pub const TEXT_COLS: [&str; 3] = ["tag", "dim_text", "grid_text"];

impl Weights {
    /// Value of a column of [`WEIGHT_COLS`] or [`TEXT_COLS`]; 0 for another name.
    pub fn get(&self, col: &str) -> f64 {
        match col {
            "cut" => self.cut,
            "outline" => self.outline,
            "thin" => self.thin,
            "hatch" => self.hatch,
            "dim" => self.dim,
            "tag" => self.tag,
            "dim_text" => self.dim_text,
            "grid_text" => self.grid_text,
            _ => 0.0,
        }
    }

    pub fn set(&mut self, col: &str, v: f64) {
        let slot = match col {
            "cut" => &mut self.cut,
            "outline" => &mut self.outline,
            "thin" => &mut self.thin,
            "hatch" => &mut self.hatch,
            "dim" => &mut self.dim,
            "tag" => &mut self.tag,
            "dim_text" => &mut self.dim_text,
            "grid_text" => &mut self.grid_text,
            _ => return,
        };
        *slot = v;
    }

    /// A scale row of the data file.
    pub(super) fn of_row(r: &Value) -> Weights {
        Weights {
            cut: num(r, "cut"),
            outline: num(r, "outline"),
            thin: num(r, "thin"),
            hatch: num(r, "hatch"),
            dim: num(r, "dim"),
            tag: num(r, "tag"),
            dim_text: num(r, "dim_text"),
            grid_text: num(r, "grid_text"),
        }
    }
}

/// One row of the table: used up to scale 1:`max`; `None` on the last row, any coarser scale.
#[derive(Clone, Debug, PartialEq)]
pub struct PenRow {
    pub max: Option<f64>,
    pub w: Weights,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PenSet {
    pub name: String,
    /// Built-in profile the rows started from: `iso` or `gost`.
    pub base: String,
    /// From fine to coarse scales.
    pub rows: Vec<PenRow>,
}

impl PenSet {
    /// A set named `name` with the rows of the built-in profile `base`.
    pub fn from_profile(name: &str, base: &str) -> Result<PenSet, SheetError> {
        let Some(rows) = data()["standards"].get(base).and_then(|st| st["scales"].as_array()) else {
            return Err(SheetError(format!("base: '{base}' is not a profile; allowed: {}", standards().join(", "))));
        };
        let n = rows.len();
        Ok(PenSet {
            name: name.trim().to_string(),
            base: base.to_string(),
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, r)| PenRow { max: (i + 1 < n).then(|| num(r, "max")), w: Weights::of_row(r) })
                .collect(),
        })
    }

    /// Weights of the row for scale 1:`denom`.
    pub fn weights(&self, denom: f64) -> Option<&Weights> {
        self.rows.iter().find(|r| r.max.is_none_or(|m| denom <= m)).map(|r| &r.w)
    }
}

/// What is wrong with a pen set: the field, what came and what is allowed. Rows count from 0
/// here and from 1 in the words.
#[derive(Clone, Debug, PartialEq)]
pub enum PenIssue {
    NameEmpty,
    NameLong { len: usize },
    NameBuiltIn { name: String },
    NameTaken { name: String },
    Base { got: String },
    NoRows,
    TooManyRows { n: usize },
    Value { row: usize, col: &'static str, got: f64 },
    Scale { row: usize, got: f64 },
    Order { row: usize, got: f64, prev: f64 },
    OpenEarly { row: usize },
    LastClosed { got: f64 },
}

fn n(v: f64) -> String {
    format!("{v}")
}

impl PenIssue {
    /// Catalog key of the words; [`PenIssue::args`] fills it (`field` is a column key the
    /// caller may put into words with `pens.col.<field>`).
    pub fn key(&self) -> &'static str {
        match self {
            PenIssue::NameEmpty => "pens.err.name_empty",
            PenIssue::NameLong { .. } => "pens.err.name_long",
            PenIssue::NameBuiltIn { .. } => "pens.err.name_builtin",
            PenIssue::NameTaken { .. } => "pens.err.name_taken",
            PenIssue::Base { .. } => "pens.err.base",
            PenIssue::NoRows => "pens.err.no_rows",
            PenIssue::TooManyRows { .. } => "pens.err.rows_many",
            PenIssue::Value { col, .. } if TEXT_COLS.contains(col) => "pens.err.text",
            PenIssue::Value { .. } => "pens.err.weight",
            PenIssue::Scale { .. } => "pens.err.scale",
            PenIssue::Order { .. } => "pens.err.order",
            PenIssue::OpenEarly { .. } => "pens.err.open_early",
            PenIssue::LastClosed { .. } => "pens.err.last_closed",
        }
    }

    pub fn args(&self) -> Vec<(&'static str, String)> {
        let row = |r: &usize| ("row", (r + 1).to_string());
        match self {
            PenIssue::NameEmpty | PenIssue::NoRows => vec![],
            PenIssue::NameLong { len } => vec![("len", len.to_string()), ("max", NAME_MAX.to_string())],
            PenIssue::NameBuiltIn { name } | PenIssue::NameTaken { name } => vec![("name", name.clone())],
            PenIssue::Base { got } => vec![("got", got.clone()), ("allowed", standards().join(", "))],
            PenIssue::TooManyRows { n: k } => vec![("n", k.to_string()), ("max", ROWS_MAX.to_string())],
            PenIssue::Value { row: r, col, got } => {
                let (lo, hi) = if TEXT_COLS.contains(col) { TEXT_MM } else { WEIGHT_MM };
                vec![row(r), ("field", (*col).to_string()), ("got", n(*got)), ("min", n(lo)), ("max", n(hi))]
            }
            PenIssue::Scale { row: r, got } => {
                vec![row(r), ("got", n(*got)), ("min", n(SCALE_LIMITS.0)), ("max", n(SCALE_LIMITS.1))]
            }
            PenIssue::Order { row: r, got, prev } => vec![row(r), ("got", n(*got)), ("prev", n(*prev))],
            PenIssue::OpenEarly { row: r } => vec![row(r)],
            PenIssue::LastClosed { got } => vec![("got", n(*got))],
        }
    }

    /// Row of the table the issue is about, if any.
    pub fn row(&self) -> Option<usize> {
        match self {
            PenIssue::Value { row, .. }
            | PenIssue::Scale { row, .. }
            | PenIssue::Order { row, .. }
            | PenIssue::OpenEarly { row } => Some(*row),
            _ => None,
        }
    }
}

impl std::fmt::Display for PenIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let a: std::collections::BTreeMap<&str, String> = self.args().into_iter().collect();
        let g = |k: &str| a.get(k).cloned().unwrap_or_default();
        match self {
            PenIssue::NameEmpty => write!(f, "name: empty; give the pen set a name"),
            PenIssue::NameLong { .. } => write!(f, "name: {} characters; at most {}", g("len"), g("max")),
            PenIssue::NameBuiltIn { .. } => {
                write!(f, "name: '{}' is a built-in profile; choose another name", g("name"))
            }
            PenIssue::NameTaken { .. } => {
                write!(f, "name: '{}' is already a pen set of this project; choose another name", g("name"))
            }
            PenIssue::Base { .. } => write!(f, "base: '{}'; allowed: {}", g("got"), g("allowed")),
            PenIssue::NoRows => write!(f, "rows: none; a pen set needs at least one row"),
            PenIssue::TooManyRows { .. } => write!(f, "rows: {}; at most {}", g("n"), g("max")),
            PenIssue::Value { .. } => write!(
                f,
                "row {}, {}: {} mm; allowed {}..{} mm",
                g("row"),
                g("field"),
                g("got"),
                g("min"),
                g("max")
            ),
            PenIssue::Scale { .. } => {
                write!(f, "row {}, max: 1:{}; allowed 1:{}..1:{}", g("row"), g("got"), g("min"), g("max"))
            }
            PenIssue::Order { .. } => write!(
                f,
                "row {}, max: 1:{} after 1:{}; rows go from fine to coarse scales, each max larger than the one before",
                g("row"),
                g("got"),
                g("prev")
            ),
            PenIssue::OpenEarly { .. } => {
                write!(f, "row {}, max: missing; only the last row is open-ended, the others need max", g("row"))
            }
            PenIssue::LastClosed { .. } => {
                write!(f, "last row, max: 1:{}; the last row is open-ended (leave max out)", g("got"))
            }
        }
    }
}

/// Every issue of `set`; `taken` are the names of the project's other pen sets.
pub fn validate(set: &PenSet, taken: &[String]) -> Vec<PenIssue> {
    let mut out = vec![];
    let name = set.name.trim();
    let len = name.chars().count();
    let same = |t: &String| t.trim().to_lowercase() == name.to_lowercase();
    if name.is_empty() {
        out.push(PenIssue::NameEmpty);
    } else if len > NAME_MAX {
        out.push(PenIssue::NameLong { len });
    } else if standards().iter().any(same) {
        out.push(PenIssue::NameBuiltIn { name: name.to_string() });
    } else if taken.iter().any(same) {
        out.push(PenIssue::NameTaken { name: name.to_string() });
    }
    if !standards().contains(&set.base) {
        out.push(PenIssue::Base { got: set.base.clone() });
    }
    let k = set.rows.len();
    if k == 0 {
        out.push(PenIssue::NoRows);
    } else if k > ROWS_MAX {
        out.push(PenIssue::TooManyRows { n: k });
    }
    let mut prev: Option<f64> = None;
    for (i, r) in set.rows.iter().enumerate() {
        let last = i + 1 == k;
        match r.max {
            Some(m) if last => out.push(PenIssue::LastClosed { got: m }),
            None if !last => out.push(PenIssue::OpenEarly { row: i }),
            Some(m) if !(m.is_finite() && (SCALE_LIMITS.0..=SCALE_LIMITS.1).contains(&m)) => {
                out.push(PenIssue::Scale { row: i, got: m })
            }
            Some(m) => {
                if let Some(p) = prev.filter(|p| m <= *p) {
                    out.push(PenIssue::Order { row: i, got: m, prev: p });
                }
                prev = Some(m);
            }
            None => {}
        }
        let cols = WEIGHT_COLS.iter().map(|c| (*c, WEIGHT_MM)).chain(TEXT_COLS.iter().map(|c| (*c, TEXT_MM)));
        for (col, (lo, hi)) in cols {
            let v = r.w.get(col);
            // 1e-9: a value typed as 0.05 must not fall out on the last bit
            if !(v.is_finite() && v >= lo - 1e-9 && v <= hi + 1e-9) {
                out.push(PenIssue::Value { row: i, col, got: v });
            }
        }
    }
    out
}

/// The set as template JSON (the same value the project keeps).
pub fn to_json(set: &PenSet) -> Value {
    let rows: Vec<Value> = set
        .rows
        .iter()
        .map(|r| {
            let mut o = Map::new();
            if let Some(m) = r.max {
                o.insert("max".into(), json!(m));
            }
            for c in WEIGHT_COLS.iter().chain(&TEXT_COLS) {
                o.insert((*c).to_string(), json!(r.w.get(c)));
            }
            Value::Object(o)
        })
        .collect();
    json!({
        "format": TEMPLATE_FORMAT,
        "version": TEMPLATE_VERSION,
        "name": set.name,
        "base": set.base,
        "rows": rows,
    })
}

/// Text of a template file.
pub fn to_template(set: &PenSet) -> String {
    serde_json::to_string_pretty(&to_json(set)).unwrap_or_default() + "\n"
}

/// A set from template JSON; the words name the field, what came and what is wanted. The values
/// are not checked here: [`validate`] does that, and saving refuses an invalid set.
pub fn from_json(v: &Value) -> Result<PenSet, SheetError> {
    fn bad<T>(m: String) -> Result<T, SheetError> {
        Err(SheetError(m))
    }
    match v["format"].as_str() {
        Some(TEMPLATE_FORMAT) => {}
        Some(f) => return bad(format!("format: '{f}'; a pen set template has format {TEMPLATE_FORMAT}")),
        None => return bad(format!("format: missing; a pen set template has format {TEMPLATE_FORMAT}")),
    }
    match v["version"].as_u64() {
        Some(k) if (1..=TEMPLATE_VERSION).contains(&k) => {}
        Some(k) => return bad(format!("version: {k}; this program reads version {TEMPLATE_VERSION}")),
        None => return bad(format!("version: missing; a whole number, {TEMPLATE_VERSION}")),
    }
    let text = |k: &str| match v[k].as_str() {
        Some(s) => Ok(s.to_string()),
        None => bad(format!("{k}: missing; a text is needed")),
    };
    let (name, base) = (text("name")?, text("base")?);
    let Some(rows) = v["rows"].as_array() else {
        return bad("rows: missing; a list of scale rows is needed".into());
    };
    if rows.len() > ROWS_MAX {
        return bad(format!("rows: {}; at most {ROWS_MAX}", rows.len()));
    }
    let mut out = vec![];
    for (i, r) in rows.iter().enumerate() {
        let at = i + 1;
        if !r.is_object() {
            return bad(format!("row {at}: not an object; a row has max and {}", WEIGHT_COLS.join(", ")));
        }
        let max = match &r["max"] {
            Value::Null => None,
            m => Some(m.as_f64().ok_or_else(|| SheetError(format!("row {at}, max: not a number; a scale denominator such as 100")))?),
        };
        let mut w = Weights::of_row(&Value::Null);
        for c in WEIGHT_COLS.iter().chain(&TEXT_COLS) {
            let Some(x) = r[*c].as_f64() else {
                return bad(format!("row {at}, {c}: missing or not a number; a value in paper mm"));
            };
            w.set(c, x);
        }
        out.push(PenRow { max, w });
    }
    Ok(PenSet { name, base, rows: out })
}

/// A set from the text of a template file.
pub fn from_template(text: &str) -> Result<PenSet, SheetError> {
    if text.len() > TEMPLATE_MAX_BYTES {
        return Err(SheetError(format!(
            "file: {} bytes; a pen set template is at most {TEMPLATE_MAX_BYTES} bytes",
            text.len()
        )));
    }
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| SheetError(format!("file: not JSON ({e}); a pen set template is a JSON object")))?;
    from_json(&v)
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// The project's pen sets in name order; a row that does not read as a set is left out.
pub fn pen_sets(m: &Model) -> Result<Vec<PenSet>, SheetError> {
    Ok(m.props(PEN_KIND, 0)
        .map_err(me)?
        .into_iter()
        .filter_map(|(key, v, _)| {
            let Sql::Text(s) = v else { return None };
            let mut p = from_json(&serde_json::from_str::<Value>(&s).ok()?).ok()?;
            // the row key is the name sheets refer to
            p.name = key;
            Some(p)
        })
        .collect())
}

pub fn pen_set(m: &Model, name: &str) -> Result<Option<PenSet>, SheetError> {
    Ok(pen_sets(m)?.into_iter().find(|p| p.name == name))
}

fn names(m: &Model) -> Result<Vec<String>, SheetError> {
    Ok(pen_sets(m)?.into_iter().map(|p| p.name).collect())
}

fn missing(m: &Model, name: &str) -> Result<SheetError, SheetError> {
    let mut all = standards();
    all.extend(names(m)?);
    Ok(SheetError(format!("pens: '{name}' is not a pen set of this project; allowed: {}", all.join(", "))))
}

/// Saves `set` under its name as one undo step. `old` is the name it had (None: a new set);
/// a rename moves the sheets that used the old name onto the new one. Refuses an invalid set
/// with every issue in words. Returns the set as saved (name trimmed).
pub fn save_pen_set(m: &mut Model, old: Option<&str>, set: &PenSet) -> Result<PenSet, SheetError> {
    let mut set = set.clone();
    set.name = set.name.trim().to_string();
    let all = names(m)?;
    if let Some(o) = old.filter(|o| !all.iter().any(|n| n.as_str() == *o)) {
        return Err(missing(m, o)?);
    }
    let others: Vec<String> = all.into_iter().filter(|n| Some(n.as_str()) != old).collect();
    let issues = validate(&set, &others);
    if !issues.is_empty() {
        let words: Vec<String> = issues.iter().map(ToString::to_string).collect();
        return Err(SheetError(words.join("; ")));
    }
    let renamed = old.filter(|o| *o != set.name);
    if renamed.is_none() && pen_set(m, &set.name)?.as_ref() == Some(&set) {
        return Ok(set);
    }
    let text = to_template(&set);
    m.step(|m| {
        if let Some(o) = renamed {
            m.set_prop(PEN_KIND, 0, o, None)?;
            for (id, mut d) in m.sheets()? {
                if d.fields.get(PENS_FIELD).map(String::as_str) == Some(o) {
                    d.fields.insert(PENS_FIELD.into(), set.name.clone());
                    m.update_sheet(id, &d)?;
                }
            }
        }
        m.set_prop(PEN_KIND, 0, &set.name, Some((Sql::Text(text), "")))
    })
    .map_err(me)?;
    Ok(set)
}

/// Saves `set` by name: a set of that name is replaced, else a new one is added.
pub fn put_pen_set(m: &mut Model, set: &PenSet) -> Result<PenSet, SheetError> {
    let name = set.name.trim().to_string();
    let old = names(m)?.into_iter().find(|n| *n == name);
    save_pen_set(m, old.as_deref(), set)
}

/// Removes the set as one undo step; its sheets go back to their title block's weights.
pub fn delete_pen_set(m: &mut Model, name: &str) -> Result<(), SheetError> {
    if pen_set(m, name)?.is_none() {
        return Err(missing(m, name)?);
    }
    m.step(|m| {
        m.set_prop(PEN_KIND, 0, name, None)?;
        for (id, mut d) in m.sheets()? {
            if d.fields.get(PENS_FIELD).map(String::as_str) == Some(name) {
                d.fields.remove(PENS_FIELD);
                m.update_sheet(id, &d)?;
            }
        }
        Ok(())
    })
    .map_err(me)?;
    Ok(())
}

/// A name a template can be added under: its own, else with " (2)", " (3)"... when taken.
pub fn free_name(m: &Model, name: &str) -> Result<String, SheetError> {
    let all = names(m)?;
    let base = name.trim();
    let taken = |n: &str| all.iter().any(|t| t.to_lowercase() == n.to_lowercase());
    if !taken(base) {
        return Ok(base.to_string());
    }
    Ok((2..)
        .map(|k| format!("{base} ({k})"))
        .find(|n| !taken(n))
        .unwrap_or_default())
}

/// Adds the set of a template file, under a free name when its own is taken.
pub fn import_pen_set(m: &mut Model, text: &str) -> Result<PenSet, SheetError> {
    let mut set = from_template(text)?;
    set.name = free_name(m, &set.name)?;
    save_pen_set(m, None, &set)
}

/// A pen set name a sheet may take: empty (its title block's own), a profile or a set of `m`;
/// `extra` is a set about to be saved with the same call.
pub fn check_pens_name(m: &Model, name: &str, extra: Option<&PenSet>) -> Result<(), SheetError> {
    let name = name.trim();
    if name.is_empty()
        || standards().iter().any(|s| s == name)
        || extra.is_some_and(|p| p.name.trim() == name)
        || pen_set(m, name)?.is_some()
    {
        return Ok(());
    }
    Err(missing(m, name)?)
}

/// Sets the pen set of `sheets` (empty name: their title block's own) as one undo step.
pub fn select_pen_set(m: &mut Model, sheets: &[i64], name: &str) -> Result<(), SheetError> {
    let name = name.trim().to_string();
    check_pens_name(m, &name, None)?;
    let mut todo = vec![];
    for &id in sheets {
        let mut d = m.sheet(id).map_err(me)?;
        let now = d.fields.get(PENS_FIELD).cloned().unwrap_or_default();
        if now == name {
            continue;
        }
        if name.is_empty() {
            d.fields.remove(PENS_FIELD);
        } else {
            d.fields.insert(PENS_FIELD.into(), name.clone());
        }
        todo.push((id, d));
    }
    m.step(|m| {
        for (id, d) in &todo {
            m.update_sheet(*id, d)?;
        }
        Ok(())
    })
    .map_err(me)?;
    Ok(())
}

/// The pen set sheet `s` draws with: its own, else the graphic standard of the project's country
/// (`std:<id>`); with the name it asks for when that set is no longer in the project (the sheet
/// then draws with the standard's).
pub fn sheet_pens(m: &Model, s: &SheetDef) -> Result<(Option<PenSet>, Option<String>), SheetError> {
    let Some(name) = s.fields.get(PENS_FIELD).map(|n| n.trim()).filter(|n| !n.is_empty()) else {
        return Ok((Some(super::DrawStd::of_model(m, &s.standard)?.pens), None));
    };
    if standards().iter().any(|b| b == name) {
        return Ok((Some(PenSet::from_profile(name, name)?), None));
    }
    Ok(match pen_set(m, name)? {
        Some(p) => (Some(p), None),
        None => (Some(super::DrawStd::of_model(m, &s.standard)?.pens), Some(name.to_string())),
    })
}
