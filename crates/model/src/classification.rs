// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Classification codes on elements and types: Uniclass 2015, OmniClass, DIN 276, CCI and CoClass.
//! A code is the project parameter `Classification.<system>` (per element or per type), so
//! schedules, quantity exports, IFC and the ERP rows read it like any parameter. No code table
//! ships: the publishers' licences do not allow it (or are unclear), so a person loads the
//! official table as CSV; without one only the form of a code is checked. The hand path and the
//! assistant both build their change with [`Model::classify_plan`]; other systems stay free text.

use regex::Regex;
use std::sync::OnceLock;

use crate::{Edit, Error, Model, PVal, ParamSpec, ParamType, CLASSIFICATION_PREFIX};

/// Where a loaded table is kept: `classification.table.<system id>`.
const KEY_TABLE: &str = "classification.table.";
/// Rows of one table at most; Uniclass 2015 as a whole has about 15 000.
pub const MAX_ROWS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct System {
    /// Parameter suffix: `Classification.<id>`.
    pub id: &'static str,
    /// Name as the publisher writes it; also the IfcClassification name.
    pub name: &'static str,
    pub publisher: &'static str,
    /// Why no table ships, in one line (English, for the CLI and the assistant).
    pub licence: &'static str,
    /// Words that name the system in a request.
    aliases: &'static [&'static str],
    /// Form of a code, anchored.
    form: &'static str,
}

pub const SYSTEMS: [System; 5] = [
    System {
        id: "Uniclass",
        name: "Uniclass 2015",
        publisher: "NBS",
        licence: "CC BY-ND 4.0: verbatim copies only; load the official NBS table as CSV",
        aliases: &["uniclass", "uniclass2015", "uc"],
        form: r"^[A-Z][A-Za-z]?(_\d{2}){1,5}$",
    },
    System {
        id: "OmniClass",
        name: "OmniClass",
        publisher: "CSI",
        licence: "CSI licence, redistribution not granted; load your licensed table as CSV",
        aliases: &["omniclass", "omni"],
        form: r"^\d{2}-\d{2}(\s\d{2}){0,5}$",
    },
    System {
        id: "DIN276",
        name: "DIN 276",
        publisher: "DIN",
        licence: "DIN standard, copyrighted; load your licensed table as CSV",
        aliases: &["din276", "kg", "kostengruppe", "kostengruppen"],
        form: r"^[1-8]\d{2}(\.\d+)?$",
    },
    System {
        id: "CCI",
        name: "CCI",
        publisher: "CCIC",
        licence: "free to use, but no redistribution licence published; load the table as CSV",
        aliases: &["cci", "constructionclassificationinternational"],
        form: r"^[A-Z]{1,4}[A-Z0-9.]{0,12}$",
    },
    System {
        id: "CoClass",
        name: "CoClass",
        publisher: "Svensk Byggtjänst",
        licence: "licensed service, no redistribution; load the table as CSV",
        aliases: &["coclass"],
        form: r"^[A-Z]{1,4}[A-Z0-9.]{0,12}$",
    },
];

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The system a word names: its id, its name or an alias, without case or spaces.
pub fn system(word: &str) -> Option<&'static System> {
    let w = norm(word.strip_prefix(CLASSIFICATION_PREFIX).unwrap_or(word));
    SYSTEMS
        .iter()
        .find(|s| norm(s.id) == w || norm(s.name) == w || s.aliases.contains(&w.as_str()))
}

impl System {
    pub fn param(&self) -> String {
        format!("{CLASSIFICATION_PREFIX}{}", self.id)
    }

    /// The code as it is kept: trimmed, `KG 331` read as `331`.
    pub fn clean(&self, code: &str) -> String {
        let c = code.trim();
        if self.id == "DIN276" {
            let c = c.strip_prefix("KG").or_else(|| c.strip_prefix("kg")).unwrap_or(c).trim_start();
            return c.split_whitespace().next().unwrap_or_default().to_string();
        }
        c.to_string()
    }

    /// Has the form of a code of this system (the table, when loaded, decides membership).
    pub fn form_ok(&self, code: &str) -> bool {
        static RE: OnceLock<Vec<Regex>> = OnceLock::new();
        let res = RE.get_or_init(|| SYSTEMS.iter().map(|s| Regex::new(s.form).expect("form")).collect());
        let i = SYSTEMS.iter().position(|s| s.id == self.id).unwrap_or(0);
        res[i].is_match(&self.clean(code))
    }
}

/// One row of a loaded table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub code: String,
    pub title: String,
}

fn split_line(line: &str, sep: char) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).collect()
}

/// A code table as CSV: the columns `Code` and `Title` (any case; a first row without them is
/// data, read as code then title), separated by `,`, `;` or tab. Rows whose code has not the
/// system's form are refused with their line numbers, so a wrong file never half-loads.
pub fn parse_csv(sys: &System, text: &str) -> Result<Vec<Row>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let sep = [';', '\t', ','].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap_or(',');
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).peekable();
    let head = lines.peek().map(|(_, l)| split_line(l, sep)).unwrap_or_default();
    let find = |names: &[&str]| head.iter().position(|h| names.contains(&norm(h).as_str()));
    let (code_col, title_col) = match (find(&["code", "number", "nummer", "kod"]), find(&["title", "name", "titel", "bezeichnung", "benämning", "benamning"])) {
        (Some(c), t) => {
            lines.next();
            (c, t.unwrap_or(if c == 0 { 1 } else { 0 }))
        }
        (None, _) => (0, 1),
    };
    let mut rows: Vec<Row> = vec![];
    let mut bad: Vec<usize> = vec![];
    for (n, l) in lines {
        let cells = split_line(l, sep);
        let code = sys.clean(cells.get(code_col).map_or("", String::as_str));
        if code.is_empty() {
            continue;
        }
        if !sys.form_ok(&code) {
            bad.push(n + 1);
            continue;
        }
        let title = cells.get(title_col).cloned().unwrap_or_default();
        if !rows.iter().any(|r| r.code == code) {
            rows.push(Row { code, title });
        }
        if rows.len() > MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
    }
    if !bad.is_empty() {
        let shown: Vec<String> = bad.iter().take(10).map(usize::to_string).collect();
        return Err(format!("{} rows are not {} codes (lines {})", bad.len(), sys.name, shown.join(", ")));
    }
    if rows.is_empty() {
        return Err("the file has no codes".into());
    }
    Ok(rows)
}

/// Codes of `rows` whose code or title holds every word of `query`, codes first then titles.
pub fn search<'a>(rows: &'a [Row], query: &str, limit: usize) -> Vec<&'a Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let hit = |r: &Row| {
        let hay = format!("{} {}", r.code.to_lowercase(), r.title.to_lowercase());
        words.iter().all(|w| hay.contains(w.as_str()))
    };
    let mut out: Vec<&Row> = rows.iter().filter(|r| hit(r)).collect();
    out.sort_by_key(|r| (!r.code.to_lowercase().starts_with(&query.trim().to_lowercase()), r.code.len()));
    out.truncate(limit);
    out
}

/// The parameter of a system word: a known system by its id (`Uniclass 2015` ->
/// `Classification.Uniclass`), any other word as typed (`Classification.MasterFormat`).
pub fn param_of(word: &str) -> String {
    let w = word.trim();
    match system(w) {
        Some(s) => s.param(),
        None => format!("{CLASSIFICATION_PREFIX}{}", w.strip_prefix(CLASSIFICATION_PREFIX).unwrap_or(w).trim()),
    }
}

/// A row that takes a code: (table, id, category); a type row (`wall_type`) takes a per-type code.
pub type ClassRow = (String, i64, String);

/// The change one assignment makes: the parameter to add or widen first, then the values.
/// Errors are `cls.err.*` message keys.
#[derive(Clone, Debug)]
pub struct ClassifyPlan {
    pub param: String,
    pub new_param: Option<ParamSpec>,
    /// The existing parameter with the categories it lacked added.
    pub widen: Option<(i64, ParamSpec)>,
    pub edits: Vec<Edit>,
}

fn key_err<T>(k: &str) -> Result<T, Error> {
    Err(Error::Invalid(k.to_string()))
}

impl Model {
    /// A loaded code table of `sys`, `None` when none was loaded.
    pub fn class_table(&self, sys: &System) -> Result<Option<Vec<Row>>, Error> {
        let Some(t) = self.ai_policy(&format!("{KEY_TABLE}{}", sys.id))? else { return Ok(None) };
        let v: Vec<(String, String)> = serde_json::from_str(&t)?;
        Ok(Some(v.into_iter().map(|(code, title)| Row { code, title }).collect()))
    }

    /// Keeps a code table with the project, replacing the earlier one of the system.
    pub fn set_class_table(&self, sys: &System, rows: &[Row]) -> Result<(), Error> {
        let v: Vec<(&str, &str)> = rows.iter().map(|r| (r.code.as_str(), r.title.as_str())).collect();
        self.set_ai_policy(&format!("{KEY_TABLE}{}", sys.id), &serde_json::to_string(&v)?)
    }

    /// The code as kept, or why not (`cls.err.no_code`, `cls.err.not_in_table`,
    /// `cls.err.bad_code`): a known system checks its loaded table, or the code's form without one.
    pub fn check_code(&self, system_word: &str, code: &str) -> Result<String, Error> {
        let Some(sys) = system(system_word) else {
            let c = code.trim();
            return if c.is_empty() { key_err("cls.err.no_code") } else { Ok(c.to_string()) };
        };
        let c = sys.clean(code);
        if c.is_empty() {
            return key_err("cls.err.no_code");
        }
        match self.class_table(sys)? {
            Some(rows) if !rows.iter().any(|r| r.code == c) => key_err("cls.err.not_in_table"),
            None if !sys.form_ok(&c) => key_err("cls.err.bad_code"),
            _ => Ok(c),
        }
    }

    /// Every code of an element, its own over its type's, by system id.
    pub fn codes_of(&self, kind: &str, id: i64) -> Result<Vec<(String, String)>, Error> {
        let mut out = vec![];
        for d in self.params()? {
            let Some(sys) = d.spec.name.strip_prefix(CLASSIFICATION_PREFIX) else { continue };
            if let Some(v) = self.param_value_of(&d, kind, id)? {
                let t = v.text();
                if !t.trim().is_empty() {
                    out.push((sys.to_string(), t));
                }
            }
        }
        Ok(out)
    }

    /// The rows elements give a code to: themselves, or with `on_type` their types (each once).
    /// Elements without a category (or a type) are left out.
    pub fn class_rows(&self, elements: &[(String, i64)], on_type: bool) -> Result<Vec<ClassRow>, Error> {
        let mut out: Vec<ClassRow> = vec![];
        for (kind, id) in elements {
            let Some(cat) = self.category_of(kind, *id)? else { continue };
            let table = crate::PARAM_CATEGORIES.iter().find(|c| c.0 == cat).map_or(kind.as_str(), |c| c.1);
            let row = if on_type {
                let Some(t) = self.type_ref(table, *id)? else { continue };
                (t.kind.table().to_string(), t.id, cat.to_string())
            } else {
                (table.to_string(), *id, cat.to_string())
            };
            if !out.contains(&row) {
                out.push(row);
            }
        }
        Ok(out)
    }

    /// What writing `code` of `system_word` on `rows` changes (`None` clears). The Classify
    /// window and the assistant's `set_classification` both build their change here.
    pub fn classify_plan(&self, system_word: &str, code: Option<&str>, rows: &[ClassRow]) -> Result<ClassifyPlan, Error> {
        if rows.is_empty() {
            return key_err("cls.err.nothing");
        }
        let name = param_of(system_word);
        if name.len() == CLASSIFICATION_PREFIX.len() {
            return key_err("cls.err.no_system");
        }
        let code = match code {
            Some(c) => Some(self.check_code(system_word, c)?),
            None => None,
        };
        // type rows need a per-type parameter, element rows a per-element one
        let per_type = rows.iter().any(|r| crate::PARAM_TYPE_OF.iter().any(|x| x.1 == r.0));
        let mut cats: Vec<String> = rows.iter().map(|r| r.2.clone()).collect();
        cats.sort();
        cats.dedup();
        let mut plan = ClassifyPlan { param: name.clone(), new_param: None, widen: None, edits: vec![] };
        let bound = match self.param_by_name(&name)? {
            Some(d) => {
                if d.spec.ptype != ParamType::Text {
                    return key_err("cls.err.not_text");
                }
                if d.spec.per_type != per_type {
                    return key_err("cls.err.scope_kind");
                }
                let missing: Vec<String> = cats.iter().filter(|c| !d.spec.categories.contains(c)).cloned().collect();
                if code.is_some() && !missing.is_empty() {
                    let mut spec = d.spec.clone();
                    spec.categories.extend(missing);
                    plan.widen = Some((d.id, spec.clone()));
                    spec.categories
                } else {
                    d.spec.categories
                }
            }
            // clearing a system the project does not have changes nothing
            None if code.is_none() => return Ok(plan),
            None => {
                plan.new_param = Some(ParamSpec {
                    name: name.clone(),
                    ptype: ParamType::Text,
                    per_type,
                    unit: String::new(),
                    group: "Classification".into(),
                    guid: None,
                    categories: cats.clone(),
                });
                cats
            }
        };
        plan.edits = rows
            .iter()
            .filter(|r| bound.contains(&r.2))
            .map(|r| Edit::ParamValue { param: name.clone(), kind: r.0.clone(), id: r.1, value: code.clone().map(PVal::Text) })
            .collect();
        Ok(plan)
    }

    /// Applies [`Model::classify_plan`]: the parameter first, then the values. Returns how many
    /// rows were written.
    pub fn classify(&mut self, system_word: &str, code: Option<&str>, rows: &[ClassRow]) -> Result<usize, Error> {
        let plan = self.classify_plan(system_word, code, rows)?;
        if let Some(spec) = &plan.new_param {
            self.add_param(spec)?;
        }
        if let Some((id, spec)) = &plan.widen {
            self.edit_param(*id, spec)?;
        }
        self.apply_edits(&plan.edits)?;
        Ok(plan.edits.len())
    }
}

#[cfg(test)]
#[path = "classification_tests.rs"]
mod tests;
