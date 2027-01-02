// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Multi-category schedule stored in the project: categories, columns (parameters or formulas),
//! filters, sort, groups and totals. [`build`] lays the categories into one table; formula
//! columns see the columns before them and may aggregate (`sum`, `avg`, `count`, `total`).
//! A cell edit is a [`Draft`]: [`preview`] lists what would change, [`apply`] writes every
//! category as one model op (one undo step). Computed columns are read-only. The XLSX round
//! trip ([`export_xlsx`], [`import_file`]) matches rows by the Id column ("category:id").

use super::ui::preset::{Laid, Preset};
use super::xlsx_in::{self, Plan};
use super::{extra, fmt, formula, header, linked, paint, tl, Cat, Col, Edit, Kind, Row, Table, Val};
use crate::editor::Editor;
use crate::doc_lang::AsLang;
use crate::units::Units;
use ddc_ui::i18n::Lang;
use ddc_io::xlsx::{SheetCell, TableCell as C, TableLine as L};
use serde_json::{json, Value as J};
use std::collections::{HashMap, HashSet};

/// One column of a schedule definition.
#[derive(Clone, Debug, PartialEq)]
pub enum ColSpec {
    /// Column key of the category tables (`len`, `h`, a project parameter key).
    Param(String),
    Formula {
        name: String,
        expr: String,
    },
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MultiDef {
    /// Stable number of a schedule view (sheets place it by this); 0: never given one.
    pub id: u32,
    pub name: String,
    pub cats: Vec<Cat>,
    pub columns: Vec<ColSpec>,
    /// Column key and filter text of the filter row.
    pub filters: Vec<(String, String)>,
    /// Column key, ascending.
    pub sort: Option<(String, bool)>,
    /// Group column keys, outermost first.
    pub group: Vec<String>,
    /// Group subtotals and the grand total.
    pub totals: bool,
    /// Levels the view lists, by id; empty: the whole building.
    pub levels: Vec<i64>,
    /// Cell colours by condition, the first that fits wins.
    pub format: Vec<paint::Rule>,
    /// Lists the elements of linked models too, after the own ones.
    pub links: bool,
}

fn cat_of(key: &str) -> Option<Cat> {
    Cat::ALL.iter().copied().find(|c| c.key() == key)
}

impl MultiDef {
    pub fn scope(&self) -> super::Scope {
        match self.levels.is_empty() {
            true => super::Scope::Building,
            false => super::Scope::Levels(self.levels.clone()),
        }
    }

    pub fn to_json(&self) -> J {
        let cols: Vec<J> = self
            .columns
            .iter()
            .map(|c| match c {
                ColSpec::Param(k) => json!({ "col": k }),
                ColSpec::Formula { name, expr } => json!({ "name": name, "formula": expr }),
            })
            .collect();
        let mut j = json!({
            "name": self.name,
            "cats": self.cats.iter().map(|c| c.key()).collect::<Vec<_>>(),
            "columns": cols,
            "filters": self.filters.iter().map(|(k, t)| json!([k, t])).collect::<Vec<_>>(),
            "sort": self.sort.as_ref().map(|(k, a)| json!({ "col": k, "asc": a })),
            "group": self.group,
            "totals": self.totals,
        });
        if self.id != 0 {
            j["id"] = json!(self.id);
        }
        if !self.levels.is_empty() {
            j["levels"] = json!(self.levels);
        }
        if !self.format.is_empty() {
            j["format"] = paint::to_json(&self.format);
        }
        if self.links {
            j["links"] = json!(true);
        }
        j
    }

    pub fn from_json(j: &J) -> Result<MultiDef, String> {
        let text = |v: &J| v.as_str().map(str::to_string);
        let mut d = MultiDef {
            id: j["id"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            name: text(&j["name"]).unwrap_or_default(),
            levels: j["levels"].as_array().map_or_else(Vec::new, |v| v.iter().filter_map(J::as_i64).collect()),
            format: paint::from_json(&j["format"])?,
            links: j["links"].as_bool().unwrap_or(false),
            ..Default::default()
        };
        for k in j["cats"].as_array().ok_or("cats")? {
            let k = k.as_str().ok_or("cats")?;
            d.cats
                .push(cat_of(k).ok_or_else(|| format!("unknown category: {k}"))?);
        }
        for c in j["columns"].as_array().ok_or("columns")? {
            d.columns
                .push(match (text(&c["col"]), text(&c["formula"])) {
                    (Some(k), _) => ColSpec::Param(k),
                    (None, Some(expr)) => ColSpec::Formula {
                        name: text(&c["name"]).unwrap_or_default(),
                        expr,
                    },
                    _ => return Err("column".into()),
                });
        }
        for f in j["filters"].as_array().map_or(&[][..], |v| v.as_slice()) {
            match (text(&f[0]), text(&f[1])) {
                (Some(k), Some(t)) => d.filters.push((k, t)),
                _ => return Err("filter".into()),
            }
        }
        if let (Some(k), Some(a)) = (text(&j["sort"]["col"]), j["sort"]["asc"].as_bool()) {
            d.sort = Some((k, a));
        }
        for g in j["group"].as_array().map_or(&[][..], |v| v.as_slice()) {
            d.group.push(text(g).ok_or("group")?);
        }
        d.totals = j["totals"].as_bool().unwrap_or(false);
        Ok(d)
    }
}

#[cfg(test)]
pub fn defs_to_text(defs: &[MultiDef]) -> String {
    json!({ "v": 1, "schedules": defs.iter().map(MultiDef::to_json).collect::<Vec<_>>() })
        .to_string()
}

/// One stored schedule; one this build cannot read keeps its text.
type Item = Result<MultiDef, J>;

fn items_of(t: &str) -> Result<Vec<Item>, String> {
    let j: J = serde_json::from_str(t).map_err(|e| e.to_string())?;
    let all = j["schedules"].as_array().ok_or("schedules")?;
    Ok(all.iter().map(|d| MultiDef::from_json(d).map_err(|_| d.clone())).collect())
}

#[cfg(test)]
pub fn defs_from_text(t: &str) -> Result<Vec<MultiDef>, String> {
    items_of(t)?.into_iter().map(|d| d.map_err(|j| j.to_string())).collect()
}

/// The stored schedules in their order. `Err`: the list as a whole cannot be read.
fn items(ed: &Editor) -> Result<Vec<Item>, String> {
    match ed.model.schedule_defs().map_err(|e| e.to_string())? {
        Some(t) => items_of(&t),
        None => Ok(vec![]),
    }
}

/// The definitions stored in the project that this build can read; [`unread`] names the others.
pub fn load(ed: &Editor) -> Vec<MultiDef> {
    items(ed).unwrap_or_default().into_iter().flatten().collect()
}

/// A stored schedule this build cannot read.
#[derive(Clone, Debug, PartialEq)]
pub struct Unread {
    /// 0: it has none, or the list as a whole cannot be read.
    pub id: u32,
    pub name: String,
}

impl Unread {
    /// "Doors (cannot be read, kept unchanged)".
    pub fn label(&self) -> String {
        crate::tr("schv.unreadable", &[("name", &self.name)])
    }
}

pub fn unread(ed: &Editor) -> Vec<Unread> {
    let Ok(all) = items(ed) else {
        return vec![Unread { id: 0, name: crate::tr("schv.browser", &[]) }];
    };
    let of = |j: J| Unread {
        id: j["id"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        name: match j["name"].as_str().map(str::trim) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => crate::tr("schv.default", &[]),
        },
    };
    all.into_iter().filter_map(Result::err).map(of).collect()
}

/// The text that stores `defs`: what this build cannot read stays in it as it is, in its place.
pub fn text_with(ed: &Editor, defs: &[MultiDef]) -> Result<String, String> {
    let Ok(old) = items(ed) else {
        return Err(unread(ed)[0].label());
    };
    let mut list: Vec<J> = defs.iter().map(MultiDef::to_json).collect();
    for (i, item) in old.into_iter().enumerate() {
        if let Err(j) = item {
            list.insert(i.min(list.len()), j);
        }
    }
    Ok(json!({ "v": 1, "schedules": list }).to_string())
}

/// Stores `defs` in the project as one undo step, beside those this build cannot read;
/// `Ok(false)`: nothing changed.
pub fn save(ed: &mut Editor, defs: &[MultiDef]) -> Result<bool, String> {
    let t = text_with(ed, defs)?;
    let top = ed.model.op_top().ok();
    let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
        m.set_schedule_defs(&t).map(|_| ())
    }));
    ed.run_op(op).map_err(|e| e.to_string())?;
    Ok(ed.model.op_top().ok() != top)
}

/// A column item whose name part is a plausible formula name (no operators or brackets).
fn formula_split(item: &str) -> Option<(&str, &str)> {
    let (n, e) = item.split_once('=')?;
    let bad = |c: char| matches!(c, '<' | '>' | '!' | '(' | ')' | '[' | ']');
    (!n.chars().any(bad) && !e.trim().is_empty()).then_some((n.trim(), e.trim()))
}

/// Columns as typed in the form: items split by `;` or a line break; `key` is a column
/// (project parameter keys such as `p:12` included), `Name = expression` a formula column.
pub fn parse_columns(text: &str) -> Vec<ColSpec> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| match formula_split(t) {
            Some((n, e)) => ColSpec::Formula {
                name: n.into(),
                expr: e.into(),
            },
            None => ColSpec::Param(t.into()),
        })
        .collect()
}

pub fn columns_text(cols: &[ColSpec]) -> String {
    let one = |c: &ColSpec| match c {
        ColSpec::Param(k) => k.clone(),
        ColSpec::Formula { name, expr } => format!("{name} = {expr}"),
    };
    cols.iter().map(one).collect::<Vec<_>>().join("; ")
}

/// Keys separated by commas.
pub fn parse_keys(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// Filters as typed in the form: `key: filter` items split by `;` or a line break, the filter
/// in the syntax of the filter row of a schedule (`>5`, `<>x`, `!x`, a substring). The key is
/// what precedes the first ": "; without one, what precedes the last ':' (`p:12:>5`).
pub fn parse_filters(text: &str) -> Vec<(String, String)> {
    text.split([';', '\n'])
        .filter_map(|t| t.split_once(": ").or_else(|| split_key(t)))
        .map(|(k, f)| (k.trim().to_string(), f.trim().to_string()))
        .filter(|(k, f)| !k.is_empty() && !f.is_empty())
        .collect()
}

/// `key:filter` without a space: a project parameter key (`p:12`) keeps its own colon.
fn split_key(t: &str) -> Option<(&str, &str)> {
    let from = if t.trim_start().starts_with("p:") {
        t.find(':')? + 1
    } else {
        0
    };
    let at = from + t[from..].find(':')?;
    Some((&t[..at], &t[at + 1..]))
}

/// Filter text `t` with its number operands (`>5`, `1..10`) through `f`; a plain search stays.
fn operands(t: &str, f: &dyn Fn(&str) -> String) -> String {
    let t = t.trim();
    if let Some(r) = t.strip_prefix('!') {
        return format!("!{}", operands(r, f));
    }
    for op in ["<>", ">=", "<=", ">", "<", "="] {
        if let Some(r) = t.strip_prefix(op) {
            return format!("{op}{}", f(r));
        }
    }
    match t.split_once("..") {
        Some((a, b)) => format!("{}..{}", f(a), f(b)),
        None => t.to_string(),
    }
}

/// The filter as it is stored: numbers with a decimal point and no thousands groups, which every
/// language reads alike. A number the interface language cannot read stays as typed.
pub fn plain_filter(t: &str) -> String {
    plain_from(t, crate::units::ui_decimal_mark())
}

/// A filter typed with the decimal mark `old`, in the mark of the person now.
pub fn turned_filter(t: &str, old: crate::units::DecimalMark) -> String {
    own_filter(&plain_from(t, old))
}

fn plain_from(t: &str, mark: crate::units::DecimalMark) -> String {
    operands(t, &|s| {
        // in feet and inches a space parts the fraction, it groups no thousands
        let groups = !s.contains(['\'', '"', '/']);
        crate::units::normalize_locale_numbers(s, mark, groups).unwrap_or_else(|_| s.to_string())
    })
}

/// A stored filter in the decimal mark of the person.
pub fn own_filter(t: &str) -> String {
    if crate::units::ui_decimal_mark() == crate::units::DecimalMark::Point {
        return t.to_string();
    }
    operands(t, &|s| {
        if s.contains(',') {
            return s.to_string();
        }
        let next = s.chars().skip(1).map(Some).chain([None]);
        s.chars().zip(next).map(|(c, n)| if c == '.' && n.is_some_and(|n| n.is_ascii_digit()) { ',' } else { c }).collect()
    })
}

/// Rewrites the filters and colour rules on number columns with `f`. A rule of a later version
/// stays as it is.
pub fn map_filters(filters: &mut [(String, String)], format: &mut [paint::Rule], numeric: &dyn Fn(&str) -> bool, f: &dyn Fn(&str) -> String) {
    let rules = format.iter_mut().filter(|r| r.raw.is_none()).map(|r| (&r.key, &mut r.when));
    for (key, text) in filters.iter_mut().map(|(k, t)| (&*k, t)).chain(rules) {
        let new = f(text);
        if new != *text && numeric(key) {
            *text = new;
        }
    }
}

/// `d` with its filters through `f`; the columns are looked up only when a text would change.
pub(super) fn mapped(ed: &Editor, d: &MultiDef, f: &dyn Fn(&str) -> String) -> MultiDef {
    let mut d = d.clone();
    let cats = d.cats.clone();
    let numeric = |k: &str| {
        let all = &super::Scope::Building;
        let has = |c: &Cat| super::build_scope(ed, *c, crate::ui_lang(), all).numeric(k);
        k.starts_with("f:") || cats.iter().any(has)
    };
    map_filters(&mut d.filters, &mut d.format, &numeric, f);
    d
}

/// [`load`] with the numbers of the filters in the person's decimal mark, for a form.
pub fn load_own(ed: &Editor) -> Vec<MultiDef> {
    load(ed).iter().map(|d| mapped(ed, d, &own_filter)).collect()
}

/// [`save`] of definitions from [`load_own`]: a schedule nobody changed keeps its stored text.
pub fn save_own(ed: &mut Editor, defs: &[MultiDef]) -> Result<bool, String> {
    let was: Vec<(MultiDef, MultiDef)> = load(ed).into_iter().map(|d| (mapped(ed, &d, &own_filter), d)).collect();
    let kept = |d: &MultiDef| was.iter().find(|w| w.0 == *d).map(|w| w.1.clone());
    let out: Vec<MultiDef> = defs.iter().map(|d| kept(d).unwrap_or_else(|| mapped(ed, d, &plain_filter))).collect();
    save(ed, &out)
}

pub fn filters_text(f: &[(String, String)]) -> String {
    f.iter()
        .map(|(k, t)| format!("{k}: {t}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// `key` ascending or `key desc`.
pub fn parse_sort(text: &str) -> Option<(String, bool)> {
    let t = text.trim();
    let (k, desc) = match t.strip_suffix(" desc") {
        Some(k) => (k.trim(), true),
        None => (t, false),
    };
    (!k.is_empty()).then(|| (k.to_string(), !desc))
}

pub fn sort_text(s: &Option<(String, bool)>) -> String {
    match s {
        Some((k, true)) => k.clone(),
        Some((k, false)) => format!("{k} desc"),
        None => String::new(),
    }
}

/// A schedule laid out over the current model.
pub struct Multi {
    pub def: MultiDef,
    /// All rows of all categories; column 0 is the category.
    pub table: Table,
    /// The category tables, in the order of `def.cats` (duplicates dropped), then those of
    /// linked models: a search by category finds the own table first.
    pub parts: Vec<Table>,
    /// Per part: the linked model it comes from. Its rows are read-only, and their numbers may
    /// equal those of own elements.
    pub links: Vec<Option<i64>>,
    /// Linked models a background thread reads now; those also in `stale` show their last rows,
    /// the others none yet. Always empty outside [`linked::live`].
    pub reading: Vec<String>,
    pub stale: Vec<String>,
    /// Linked models whose reading the person stopped.
    pub stopped: Vec<String>,
    /// Per row of `table`: (category index, row of that category's table).
    pub origin: Vec<(usize, usize)>,
    /// Per category, per column of `table`: the column of the category's table.
    pub colmap: Vec<Vec<Option<usize>>>,
    /// Per category: (element id, panel) -> row of that category's table.
    pub index: Vec<HashMap<(i64, u32), usize>>,
    /// Problems of the definition: unknown columns, bad formulas.
    pub notes: Vec<String>,
    /// Columns of `table` the schedule shows. The rest, at the end, only filter, sort, group or colour.
    pub shown: usize,
    /// What the rows lack against the definition: a filter without its column, a linked model
    /// that is not loaded.
    pub lost: Vec<String>,
}

/// A formula, category or other column that no cell edit can write.
pub fn is_computed(m: &Multi, col: usize) -> bool {
    col == 0
        || m.table
            .cols
            .get(col)
            .is_some_and(|c| c.key.starts_with("f:"))
}

/// Value of `Val` as a number, for aggregates.
fn num(v: &Val) -> Option<f64> {
    match v {
        Val::N(x) if x.is_finite() => Some(*x),
        _ => None,
    }
}

/// `(sum, numeric cells, rows)` per group id and column; group `usize::MAX` is all rows.
type Stats = HashMap<(usize, usize), (f64, usize, usize)>;

/// Only the rows that `inc` lets through count, so group functions agree with the visible
/// subtotals.
fn stats(rows: &[Row], gid: &[usize], inc: &[bool], cols: &[usize]) -> Stats {
    let mut s = Stats::new();
    for ((r, &g), _) in rows.iter().zip(gid).zip(inc).filter(|(_, on)| **on) {
        for &j in cols {
            for k in [g, usize::MAX] {
                let e = s.entry((k, j)).or_default();
                e.2 += 1;
                if let Some(x) = r.vals.get(j).and_then(num) {
                    e.0 += x;
                    e.1 += 1;
                }
            }
        }
    }
    s
}

/// Rows that pass the filters on non-computed columns, judged on the category tables.
fn included(
    parts: &[Table],
    cats: &[Cat],
    origin: &[(usize, usize)],
    def: &MultiDef,
    lang: Lang,
    u: Units,
) -> Vec<bool> {
    let mut inc = vec![true; origin.len()];
    for (key, text) in def.filters.iter().filter(|f| !f.0.starts_with("f:")) {
        let kind = parts
            .iter()
            .find_map(|t| t.cols.iter().find(|c| c.key == *key))
            .map(|c| c.kind);
        let Some(kind) = kind.or((key == "cat").then_some(Kind::Text)) else {
            continue;
        };
        for (on, &(p, i)) in inc.iter_mut().zip(origin) {
            let v = if key == "cat" {
                Val::T(cats[p].title_in(lang))
            } else {
                match parts[p].cols.iter().position(|c| c.key == *key) {
                    Some(j) => parts[p].rows[i].vals[j].clone(),
                    None => Val::T(String::new()),
                }
            };
            *on = *on && super::matches(&v, kind, text, u);
        }
    }
    inc
}

/// The rows of the view's own levels, as the window and a sheet show them.
pub fn build(ed: &Editor, def: &MultiDef, ru: impl AsLang) -> Multi {
    build_scoped(ed, def, ru.lang(), &def.scope())
}

/// Same, for the levels of `scope`.
pub fn build_scoped(ed: &Editor, def: &MultiDef, lang: Lang, scope: &super::Scope) -> Multi {
    build_def(ed, def, lang, Some(scope))
}

/// The levels of `cats` in words; `None`: each category's own, as a view placed before shows them.
pub fn scope_words(ed: &Editor, cats: &[Cat], scope: Option<&super::Scope>, lang: Lang) -> String {
    if let Some(s) = scope {
        return s.words(ed, lang);
    }
    let each: Vec<(Cat, String)> = cats.iter().map(|&c| (c, super::Scope::placed(ed, c).words(ed, lang))).collect();
    match each.windows(2).all(|w| w[0].1 == w[1].1) {
        true => each.first().map_or_else(String::new, |e| e.1.clone()),
        false => each.iter().map(|(c, w)| format!("{}: {w}", c.title_in(lang))).collect::<Vec<_>>().join("; "),
    }
}

/// The rows of linked models under the own ones, both with the column that names the model.
/// What is missing goes to `lost`: the window and the paper say so.
fn join_links(
    ed: &Editor,
    cats: &mut Vec<Cat>,
    parts: &mut Vec<Table>,
    lang: Lang,
    scope: Option<&super::Scope>,
    lost: &mut Vec<String>,
) -> (Vec<Option<i64>>, linked::Linked) {
    let own = parts.len();
    let mut from = vec![None; own];
    for t in parts.iter_mut() {
        *t = linked::named(t, "", lang);
    }
    // levels are numbered per model: a chosen level says nothing about a linked one
    if matches!(scope, Some(super::Scope::Levels(_))) {
        lost.push(tl(lang, "schm.links.levels"));
        return (from, Default::default());
    }
    let mut got = linked::tables(ed, cats, lang);
    for mut p in std::mem::take(&mut got.parts) {
        if let Some(h) = parts[..own].iter().find(|t| t.cat == p.table.cat) {
            linked::match_params(&mut p.table, h);
        }
        cats.push(p.table.cat);
        parts.push(p.table);
        from.push(Some(p.link));
    }
    for (key, names) in [
        ("schm.links.missing", &got.missing),
        ("schm.links.unread", &got.unread),
        ("schm.links.stopped", &got.stopped),
    ] {
        lost.extend(names.iter().map(|n| crate::tr_in(lang, key, &[("n", n)])));
    }
    (from, got)
}

/// [`build`] for a copy of the project whose own file is `project`: the read copies of its links
/// lie beside that file.
pub fn build_beside(ed: &Editor, def: &MultiDef, lang: Lang, project: Option<&std::path::Path>) -> Multi {
    let _home = linked::home_of(project);
    build(ed, def, lang)
}

/// [`build_scoped`], or with `None` each category's own levels ([`super::Scope::placed`]).
pub fn build_def(ed: &Editor, def: &MultiDef, lang: Lang, scope: Option<&super::Scope>) -> Multi {
    build_def_until(ed, def, lang, scope, &|| false)
}

/// [`build_def`] that gives up between levels once `stop` says so: the result is then partial.
pub(crate) fn build_def_until(ed: &Editor, def: &MultiDef, lang: Lang, scope: Option<&super::Scope>, stop: &dyn Fn() -> bool) -> Multi {
    let u = ed.tool.units;
    let mut cats: Vec<Cat> = vec![];
    for &c in &def.cats {
        if !cats.contains(&c) {
            cats.push(c);
        }
    }
    let mut parts: Vec<Table> = cats
        .iter()
        .map(|&c| super::build_scope_until(ed, c, lang, &scope.cloned().unwrap_or_else(|| super::Scope::placed(ed, c)), stop))
        .collect();
    let own = cats.len();
    let mut lost: Vec<String> = vec![];
    let (links, got) = match def.links {
        true => join_links(ed, &mut cats, &mut parts, lang, scope, &mut lost),
        false => (vec![None; own], Default::default()),
    };
    let mut cols = vec![super::col(
        "cat",
        tl(lang, "schm.col.cat"),
        Kind::Text,
        Edit::No,
    )];
    let mut rows: Vec<Row> = vec![];
    let mut origin = vec![];
    let mut index: Vec<HashMap<(i64, u32), usize>> = vec![];
    for (p, t) in parts.iter().enumerate() {
        index.push(
            t.rows
                .iter()
                .enumerate()
                .map(|(i, r)| ((r.id, r.sub), i))
                .collect(),
        );
        for (i, r) in t.rows.iter().enumerate() {
            origin.push((p, i));
            rows.push(Row {
                sel: r.sel.clone(),
                id: r.id,
                sub: r.sub,
                vals: vec![Val::T(cats[p].title_in(lang))],
            });
        }
    }
    let inc = included(&parts, &cats, &origin, def, lang, u);
    let mut colmap: Vec<Vec<Option<usize>>> = vec![vec![None]; parts.len()];
    let mut notes = vec![];
    let mut nf = 0;
    let mut used_agg = false;
    let mut gcache: Option<Groups> = None;
    let mut gaps = formula::Gaps::default();
    let hidden = hidden_cols(&parts, &origin, def);
    for spec in &def.columns {
        match spec {
            ColSpec::Param(key) if key == "cat" => {}
            ColSpec::Param(key) => {
                let found = parts
                    .iter()
                    .find_map(|t| t.cols.iter().find(|c| c.key == *key));
                let Some(proto) = found else {
                    notes.push(crate::tr_in(lang, "schm.unknown_col", &[("k", key)]));
                    continue;
                };
                cols.push(proto.clone());
                for (p, t) in parts.iter().enumerate() {
                    colmap[p].push(t.cols.iter().position(|c| c.key == *key));
                }
                for (r, &(p, i)) in rows.iter_mut().zip(&origin) {
                    let at = colmap[p].last().copied().flatten();
                    r.vals.push(
                        at.map_or(Val::T(String::new()), |j| parts[p].rows[i].vals[j].clone()),
                    );
                }
            }
            ColSpec::Formula { name, expr } => {
                let n = nf;
                nf += 1;
                let title = match name.trim() {
                    "" => crate::tr("sch.f.default_name", &[("n", &(n + 1).to_string())]),
                    t => t.to_string(),
                };
                let key = format!("f:{n}");
                let made = formula::parse(expr, &cols).and_then(|e| e.unit(&cols).map(|k| (e, k)));
                for m in &mut colmap {
                    m.push(None);
                }
                match made {
                    Ok((e, kind)) => {
                        used_agg |= !e.aggs().is_empty();
                        let vals = eval_column(&e, &cols, &hidden, &rows, &inc, &def.group, &mut gcache, u, &mut gaps);
                        for (r, v) in rows.iter_mut().zip(vals) {
                            r.vals.push(v);
                        }
                        cols.push(super::col(key, title, kind, Edit::No));
                    }
                    Err(m) => {
                        notes.push(crate::tr_in(
                            lang,
                            "schm.bad_formula",
                            &[("n", &title), ("e", &m)],
                        ));
                        for r in rows.iter_mut() {
                            r.vals.push(Val::T(format!("#{m}")));
                        }
                        cols.push(super::col(key, title, Kind::Num, Edit::No));
                    }
                }
            }
        }
    }
    let known = |k: &str| cols.iter().chain(hidden.iter().map(|h| &h.0)).any(|c| c.key == k);
    let idle = def.filters.iter().filter(|f| !f.1.trim().is_empty() && !known(&f.0));
    lost.extend(idle.map(|f| crate::tr_in(lang, "schm.filter_lost", &[("k", &f.0)])));
    notes.extend(lost.iter().cloned());
    let used = def.group.iter().chain(def.sort.iter().map(|s| &s.0)).chain(def.format.iter().map(|r| &r.key).filter(|k| !k.is_empty()));
    for k in used {
        if !known(k) {
            notes.push(crate::tr_in(lang, "schm.unknown_col", &[("k", k)]));
        }
    }
    if used_agg && def.filters.iter().any(|f| f.0.starts_with("f:")) {
        notes.push(crate::tr_in(lang, "schm.filter_after_agg", &[]));
    }
    // two columns under one header cannot be told apart in the book
    let heads: Vec<String> = cols.iter().map(|c| header(c, u).to_lowercase()).collect();
    for (j, h) in heads.iter().enumerate() {
        if heads[..j].contains(h) {
            notes.push(crate::tr_in(
                lang,
                "schm.dup_header",
                &[("h", &header(&cols[j], u))],
            ));
        }
    }
    let shown = cols.len();
    for (c, vals) in hidden {
        cols.push(c);
        // no column of a category: nothing edits it or reads it back from a book
        for m in &mut colmap {
            m.push(None);
        }
        for (r, v) in rows.iter_mut().zip(vals) {
            r.vals.push(v);
        }
    }
    let n = rows.len();
    let scope = format!("{}: {}", super::tl(lang, "shv.scope"), scope_words(ed, &cats[..own], scope, lang));
    let table = Table {
        cat: cats.first().copied().unwrap_or(Cat::Walls),
        cols,
        rows,
        row_phase: vec![None; n],
        levels: Default::default(),
        scope: std::iter::once(&scope).chain(&lost).cloned().collect::<Vec<_>>().join(". "),
        phases: vec![],
        format: def.format.clone(),
        gaps,
    };
    Multi {
        def: def.clone(),
        table,
        parts,
        links,
        reading: got.reading.iter().chain(&got.stale).cloned().collect(),
        stale: got.stale,
        stopped: got.stopped,
        origin,
        colmap,
        index,
        notes,
        shown,
        lost,
    }
}

/// Columns the definition filters, sorts, groups or colours by without showing them, with a value per row.
fn hidden_cols(parts: &[Table], origin: &[(usize, usize)], def: &MultiDef) -> Vec<(Col, Vec<Val>)> {
    let keys = def
        .filters
        .iter()
        .map(|f| &f.0)
        .chain(&def.group)
        .chain(def.sort.iter().map(|s| &s.0))
        .chain(def.format.iter().map(|r| &r.key).filter(|k| !k.is_empty()));
    let mut out: Vec<(Col, Vec<Val>)> = vec![];
    for k in keys {
        let shown = k == "cat" || def.columns.iter().any(|c| matches!(c, ColSpec::Param(p) if p == k));
        if shown || out.iter().any(|h| h.0.key == *k) {
            continue;
        }
        let at: Vec<Option<usize>> = parts.iter().map(|t| t.cols.iter().position(|c| c.key == *k)).collect();
        let Some(proto) = parts.iter().zip(&at).find_map(|(t, j)| j.map(|j| t.cols[j].clone())) else {
            continue;
        };
        let vals = origin
            .iter()
            .map(|&(p, i)| at[p].map_or(Val::T(String::new()), |j| parts[p].rows[i].vals[j].clone()))
            .collect();
        out.push((proto, vals));
    }
    out
}

/// Group id per row: rows of one shown group share one. Computed once per set of
/// group columns, not once per formula.
struct Groups {
    by: Vec<usize>,
    gid: Vec<usize>,
}

fn groups<'a>(
    cache: &'a mut Option<Groups>,
    cols: &[Col],
    hidden: &[(Col, Vec<Val>)],
    rows: &[Row],
    group: &[String],
    u: Units,
) -> &'a [usize] {
    // a place past `cols` is a hidden column
    let by: Vec<usize> = group
        .iter()
        .filter_map(|k| cols.iter().chain(hidden.iter().map(|h| &h.0)).position(|c| c.key == *k))
        .collect();
    if cache.as_ref().is_none_or(|g| g.by != by) {
        let ranks: Vec<Vec<usize>> = by
            .iter()
            .map(|&j| match j.checked_sub(cols.len()) {
                Some(h) => super::group::classes(hidden[h].0.kind, &hidden[h].1.iter().collect::<Vec<_>>(), u),
                None => super::group::classes(cols[j].kind, &rows.iter().map(|r| &r.vals[j]).collect::<Vec<_>>(), u),
            })
            .collect();
        let mut ids: HashMap<Vec<usize>, usize> = HashMap::new();
        let gid = (0..rows.len())
            .map(|i| {
                let k: Vec<usize> = ranks.iter().map(|r| r[i]).collect();
                let n = ids.len();
                *ids.entry(k).or_insert(n)
            })
            .collect();
        *cache = Some(Groups { by, gid });
    }
    cache.as_ref().map_or(&[], |g| g.gid.as_slice())
}

/// One formula over every row; group functions see the rows in `inc` and the group columns
/// that exist before it.
#[allow(clippy::too_many_arguments)]
fn eval_column(
    e: &formula::Expr,
    cols: &[Col],
    hidden: &[(Col, Vec<Val>)],
    rows: &[Row],
    inc: &[bool],
    group: &[String],
    cache: &mut Option<Groups>,
    u: Units,
    gaps: &mut formula::Gaps,
) -> Vec<Val> {
    let j = cols.len();
    let aggs = e.aggs();
    if aggs.is_empty() {
        return rows
            .iter()
            .enumerate()
            .map(|(ri, r)| {
                let v = cell_of(e.eval(r));
                if matches!(v, Val::N(_)) {
                    e.note_gaps(r, ri, j, &|_, _| None, gaps);
                }
                v
            })
            .collect();
    }
    let gid = groups(cache, cols, hidden, rows, group, u);
    let used: Vec<usize> = aggs.iter().map(|a| a.1).collect();
    let st = stats(rows, gid, inc, &used);
    rows.iter()
        .zip(gid)
        .enumerate()
        .map(|(ri, (r, &g))| {
            let look = |f: &str, j: usize| {
                let (sum, n, all) = *st.get(&(if f == "total" { usize::MAX } else { g }, j))?;
                match f {
                    "count" => Some(all as f64),
                    "avg" => (n > 0).then(|| sum / n as f64),
                    _ => Some(sum),
                }
            };
            let v = cell_of(e.eval_agg(r, &look));
            if matches!(v, Val::N(_)) {
                e.note_gaps(r, ri, j, &look, gaps);
            }
            v
        })
        .collect()
}

fn cell_of(r: Result<f64, String>) -> Val {
    match r {
        Ok(x) => Val::N(x),
        Err(m) => Val::T(format!("#{m}")),
    }
}

/// The preset the definition lays the table out by.
pub fn preset(m: &Multi) -> Preset {
    Preset {
        cat: m.table.cat,
        columns: vec![],
        group: m.def.group.clone(),
        sort: m.def.sort.clone(),
        filters: m.def.filters.clone(),
        subtotals: m.def.totals,
        scope: Default::default(),
        format: m.def.format.clone(),
    }
}

/// Visible rows, columns and group lines.
pub fn lay(m: &Multi, u: Units) -> Laid {
    let mut laid = preset(m).lay(&m.table, u);
    laid.cols.retain(|&j| j < m.shown);
    laid
}

/// Totals per column over the visible rows; empty when the definition has no totals.
pub fn totals(m: &Multi, laid: &Laid) -> Vec<Option<f64>> {
    if m.def.totals {
        super::totals(&m.table, &laid.ord)
    } else {
        vec![]
    }
}

/// [`super::partial`] of column `j`, over the rows of the categories that have the column: a door
/// without a volume leaves nothing out. A formula column is not judged.
pub fn partial(m: &Multi, rows: &[u32], j: usize) -> Option<super::Partial> {
    let of: Vec<u32> = rows
        .iter()
        .copied()
        .filter(|&i| m.colmap[m.origin[i as usize].0].get(j).copied().flatten().is_some())
        .collect();
    super::partial(&m.table, &of, j)
}

// ---------- cell edits as a draft ----------

/// One staged cell. It names the element and the column by key, not by position, so an
/// element deleted or a model undone while the draft is open can never redirect the write.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftCell {
    pub cat: Cat,
    pub id: i64,
    pub sub: u32,
    /// Column key of the category's table.
    pub col: String,
    pub text: String,
}

type CellKey = (Cat, i64, u32, String);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    cells: Vec<DraftCell>,
    at: HashMap<CellKey, usize>,
    /// Cells refused before staging (computed or absent): category, element, column title.
    pub skipped: Vec<(Cat, i64, String)>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn cells(&self) -> &[DraftCell] {
        &self.cells
    }

    /// Staged text of a cell.
    pub fn text(&self, cat: Cat, id: i64, sub: u32, col: &str) -> Option<&str> {
        let i = *self.at.get(&(cat, id, sub, col.to_string()))?;
        Some(self.cells[i].text.as_str())
    }

    /// Stages a cell; staging it again replaces its text.
    pub fn set(&mut self, c: DraftCell) {
        let k = (c.cat, c.id, c.sub, c.col.clone());
        match self.at.get(&k) {
            Some(&i) => self.cells[i] = c,
            None => {
                self.at.insert(k, self.cells.len());
                self.cells.push(c);
            }
        }
    }

    /// Adds the cells of `o`; a cell staged again keeps its newest text.
    pub fn merge(&mut self, o: Draft) {
        for c in o.cells {
            self.set(c);
        }
        self.skipped.extend(o.skipped);
    }
}

/// Stages `(row, column, text)` cells of the schedule table.
pub fn draft_cells(m: &Multi, cells: &[(usize, usize, String)]) -> Draft {
    let mut d = Draft::default();
    for (r, c, text) in cells {
        let Some(&(p, i)) = m.origin.get(*r) else {
            continue;
        };
        let row = &m.parts[p].rows[i];
        let title = m
            .table
            .cols
            .get(*c)
            .map_or(String::new(), |c| c.title.clone());
        let j = m.colmap[p].get(*c).copied().flatten();
        match j {
            Some(j) if !is_computed(m, *c) && m.links[p].is_none() => d.set(DraftCell {
                cat: m.parts[p].cat,
                id: row.id,
                sub: row.sub,
                col: m.parts[p].cols[j].key.clone(),
                text: text.clone(),
            }),
            _ => d.skipped.push((m.parts[p].cat, row.id, title)),
        }
    }
    d
}

/// A draft cell found in the current model, as `(row, column)` of its category's table.
type Found = (usize, usize, String);

/// Where a draft cell stands: category table, row, column. `None` when it is gone.
fn place(m: &Multi, c: &DraftCell) -> Option<(usize, usize, usize)> {
    let p = m.parts.iter().position(|t| t.cat == c.cat)?;
    let i = *m.index[p].get(&(c.id, c.sub))?;
    let j = m.parts[p].cols.iter().position(|x| x.key == c.col)?;
    Some((p, i, j))
}

/// Tables that hold every category of the draft, when `m` lacks a cell of it: the cell may have been
/// staged in another schedule. `None` when `m` holds them all.
pub fn draft_tables(ed: &Editor, m: Option<&Multi>, d: &Draft, lang: impl AsLang) -> Option<Multi> {
    if m.is_some_and(|m| d.cells().iter().all(|c| place(m, c).is_some())) {
        return None;
    }
    let cats = Cat::ALL.iter().copied().filter(|k| d.cells().iter().any(|c| c.cat == *k)).collect();
    Some(build(ed, &MultiDef { cats, ..Default::default() }, lang))
}

/// The draft against the current tables: cells per category, and the ones whose element or
/// column is gone.
fn resolve(m: &Multi, d: &Draft) -> (Vec<(usize, Vec<Found>)>, Vec<(Cat, i64, String)>) {
    let mut parts: Vec<(usize, Vec<Found>)> = vec![];
    let mut lost = vec![];
    for c in d.cells() {
        match place(m, c) {
            Some((p, i, j)) => match parts.iter_mut().find(|x| x.0 == p) {
                Some(x) => x.1.push((i, j, c.text.clone())),
                None => parts.push((p, vec![(i, j, c.text.clone())])),
            },
            None => lost.push((c.cat, c.id, c.col.clone())),
        }
    }
    (parts, lost)
}

/// One cell a draft would change.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub cat: Cat,
    pub id: i64,
    pub sub: u32,
    pub column: String,
    pub before: String,
    pub after: String,
    /// Sheet row and column (1-based) of an imported cell.
    pub at: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub changes: Vec<Change>,
    /// Cells that already hold the value.
    pub unchanged: usize,
    /// One line per refused cell.
    pub refused: Vec<String>,
}

/// What [`apply`] would change; nothing is written.
pub fn preview(ed: &Editor, m: &Multi, d: &Draft, u: Units) -> Preview {
    let mut p = Preview::default();
    let refuse = |p: &mut Preview, cat: Cat, id: i64, col: &str, why: String| {
        p.refused.push(crate::tr(
            "schm.refused",
            &[
                ("cat", &cat.title()),
                ("id", &id.to_string()),
                ("col", col),
                ("why", &why),
            ],
        ));
    };
    for (cat, id, col) in &d.skipped {
        refuse(&mut p, *cat, *id, col, crate::tr("schm.not_editable", &[]));
    }
    let (parts, lost) = resolve(m, d);
    for (cat, id, col) in &lost {
        refuse(&mut p, *cat, *id, col, crate::tr("schm.gone", &[]));
    }
    for (pi, cells) in &parts {
        let tb = &m.parts[*pi];
        for (i, j, text) in cells {
            let row = &tb.rows[*i];
            match extra::check_cell(ed, tb, *i, *j, text) {
                Ok(true) => p.changes.push(Change {
                    cat: tb.cat,
                    id: row.id,
                    sub: row.sub,
                    column: header(&tb.cols[*j], u),
                    before: fmt(&row.vals[*j], tb.cols[*j].kind, u),
                    after: text.clone(),
                    at: None,
                }),
                Ok(false) => p.unchanged += 1,
                Err(s) => {
                    let why = match s {
                        extra::Skip::ReadOnly => crate::tr("sched_import.why_ro", &[]),
                        extra::Skip::Bad => crate::tr("sched_import.why_bad", &[]),
                        extra::Skip::Refused(r) => r.text_ui(),
                    };
                    refuse(&mut p, tb.cat, row.id, &tb.cols[*j].title, why);
                }
            }
        }
    }
    p
}

/// Writes the draft: every category in ONE model op, so one undo step. Cells whose element
/// is gone are skipped; `m` must be built from the current model. Returns the draft of what was
/// not written.
pub fn apply(ed: &mut Editor, m: &Multi, d: &Draft) -> (extra::Outcome, Draft) {
    let (found, lost) = resolve(m, d);
    let at: Vec<usize> = found.iter().map(|x| x.0).collect();
    let parts: Vec<(&Table, Vec<Found>)> =
        found.into_iter().map(|(p, c)| (&m.parts[p], c)).collect();
    let (mut o, left) = extra::write_cells_multi(ed, &parts);
    o.bad += lost.len();
    let left: HashSet<_> = left.into_iter().map(|(k, i, j)| (at[k], i, j)).collect();
    let mut rest = Draft { skipped: d.skipped.clone(), ..Default::default() };
    for c in d.cells().iter().filter(|c| place(m, c).is_none_or(|p| left.contains(&p))) {
        rest.set(c.clone());
    }
    (o, rest)
}

// ---------- XLSX ----------

fn id_text(cat: Cat, r: &Row) -> String {
    match xlsx_in::id_cell(cat, r.id, r.sub) {
        C::Num(x) => format!("{}:{}", cat.key(), x as i64),
        C::Text(t) => format!("{}:{t}", cat.key()),
        _ => String::new(),
    }
}

/// Sheet name of a schedule: spreadsheet limits, forbidden characters, no apostrophe at either end
/// and not the reserved name "History".
pub fn sheet_name(def: &MultiDef) -> String {
    let s: String = def
        .name
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\'))
        .take(31)
        .collect();
    let s = s.trim().trim_matches('\'').trim().to_string();
    match s.as_str() {
        "" => "Schedule".into(),
        h if h.eq_ignore_ascii_case("history") => "Schedule history".into(),
        _ => s,
    }
}

/// Writes the visible rows to `path`: leading Id column ("category:id"), the shown columns,
/// group lines and totals, and the key sheet with the project uid and every exported cell.
pub fn export_xlsx(
    model: &ddc_model::Model,
    m: &Multi,
    laid: &Laid,
    u: Units,
    path: &std::path::Path,
) -> Result<(), String> {
    let tb = &m.table;
    let mut headers = vec![xlsx_in::ID_HEADER.to_string()];
    headers.extend(laid.cols.iter().map(|&j| header(&tb.cols[j], u)));
    let formats: Vec<String> = std::iter::once("0".to_string())
        .chain(laid.cols.iter().map(|&j| super::rules::export_format(tb.cols[j].kind, u)))
        .collect();
    let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
    let cell = |x: f64, k: Kind| C::Num(super::export_num(x, k, u));
    let data: Vec<Vec<C>> = laid
        .ord
        .iter()
        .map(|&i| {
            let (p, _) = m.origin[i as usize];
            let r = &tb.rows[i as usize];
            // an import reads "category:number" only: a linked row never lands on an own element
            let id = id_text(m.parts[p].cat, r);
            let mut row = vec![C::Text(m.links[p].map_or(id.clone(), |l| format!("link{l}:{id}")))];
            for &j in &laid.cols {
                row.push(match &r.vals[j] {
                    Val::N(x) => cell(*x, tb.cols[j].kind),
                    Val::T(s) => C::Text(s.clone()),
                });
            }
            row
        })
        .collect();
    let sum_cells = |tot: &[Option<f64>], of: &[u32], common: &[super::group::Common], label: C| -> Vec<C> {
        let mut v = vec![C::Text(String::new())];
        for (p, &j) in laid.cols.iter().enumerate() {
            v.push(match tot.get(j).copied().flatten() {
                Some(x) if x.is_nan() => C::Text("#".into()),
                Some(x) => match partial(m, of, j) {
                    Some(p) => C::Partial(super::export_num(x, tb.cols[j].kind, u), p.tip()),
                    None => C::Subtotal(109, super::export_num(x, tb.cols[j].kind, u)),
                },
                None if p == 0 => label.clone(),
                None => C::Text(super::common_text(common.get(j))),
            });
        }
        v
    };
    let tot = totals(m, laid);
    let trow = m.def.totals.then(|| {
        let n = laid.ord.len().to_string();
        sum_cells(&tot, &laid.ord, &[], C::Text(crate::tr("sch.total", &[("n", &n)])))
    });
    let mut lines: Vec<L> = vec![];
    // the rows written so far: a subtotal is of the last `n` of them
    let mut done: Vec<u32> = vec![];
    for l in &laid.lines {
        lines.push(match l {
            super::group::Line::Row(pos) => {
                done.extend(laid.ord.get(*pos));
                L::Row(*pos)
            }
            super::group::Line::Head { depth, text, n } => L::Head {
                text: format!("{}{text} \u{b7} {n}", "  ".repeat(*depth as usize)),
            },
            super::group::Line::Sub { depth, tot, n, common, .. } => {
                let lab = crate::tr("sch.group_total", &[("n", &n.to_string())]);
                let lab = C::Text(format!("{}{lab}", "  ".repeat(*depth as usize)));
                L::Sub {
                    cells: sum_cells(tot, &done[done.len().saturating_sub(*n)..], common, lab),
                }
            }
        });
    }
    if lines.is_empty() {
        lines = (0..data.len()).map(L::Row).collect();
    }
    let key = xlsx_in::key_grid(model, &headers, &data);
    // the Id column stands before the shown ones
    let fills: Vec<Vec<(usize, [u8; 3])>> = laid
        .ord
        .iter()
        .map(|&i| paint::fills(tb, &tb.rows[i as usize], &laid.cols, u).into_iter().map(|(k, c)| (k + 1, c)).collect())
        .collect();
    ddc_io::xlsx::export_filled_table_lines(
        path,
        &sheet_name(&m.def),
        &headers,
        &formats,
        &data,
        &lines,
        trow.as_deref(),
        Some(&key),
        &super::closing_note(tb, &laid.ord, &laid.cols, crate::ui_lang()),
        &fills,
    )
}

/// What an edited book changes.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    pub draft: Draft,
    pub preview: Preview,
    /// Book rows matched to elements.
    pub rows: usize,
    /// Rows with an Id of a category the schedule does not hold, or a deleted element.
    pub unknown: usize,
    /// Book columns that match no column of the schedule (not read).
    pub ignored: Vec<String>,
    /// Headers shared by several book columns (not read).
    pub ambiguous: Vec<String>,
}

fn is_blank_cell(c: &SheetCell) -> bool {
    matches!(c, SheetCell::Empty) || matches!(c, SheetCell::Text(s) if s.trim().is_empty())
}

fn is_id_head(c: &SheetCell) -> bool {
    matches!(c, SheetCell::Text(s) if s.trim().eq_ignore_ascii_case(xlsx_in::ID_HEADER))
}

/// Reads the schedule sheet of an exported book; nothing is written.
pub fn import_file(
    ed: &Editor,
    m: &Multi,
    u: Units,
    path: &std::path::Path,
) -> Result<Imported, String> {
    use crate::shell::xlsx_project::{origin_of, Origin};
    if let Some(k) = xlsx_in::Key::read(path) {
        if origin_of(&ed.model, k.project) == Origin::Other {
            return Err(crate::tr("xlsx_project.title", &[]));
        }
    }
    let (name, grid) = ddc_io::xlsx::read_sheet_cells(path, Some(&sheet_name(&m.def)))?;
    import_grid(ed, m, u, &name, &grid)
}

/// [`import_file`] on the cells of the sheet `sheet`: rows are matched by the Id column,
/// columns by header, and the difference to the model is the draft.
pub fn import_grid(
    ed: &Editor,
    m: &Multi,
    u: Units,
    sheet: &str,
    grid: &[Vec<SheetCell>],
) -> Result<Imported, String> {
    let hr = grid
        .iter()
        .take(30)
        .position(|r| r.iter().any(is_id_head))
        .ok_or_else(|| crate::tr("sched_import.no_id_col", &[]))?;
    let idc = grid[hr].iter().position(is_id_head).unwrap_or(0);
    let shown = |c: &SheetCell| match c {
        SheetCell::Text(s) => s.trim().to_lowercase(),
        SheetCell::Num(x) => format!("{x}"),
        _ => String::new(),
    };
    let mut by_head: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, c) in grid[hr]
        .iter()
        .enumerate()
        .filter(|(j, c)| *j != idc && !shown(c).is_empty())
    {
        by_head.entry(shown(c)).or_default().push(j);
    }
    let mut out = Imported::default();
    // a header that two book columns share cannot say which one is meant: neither is read
    let mut labels: HashMap<String, usize> = HashMap::new();
    let mut heads_sorted: Vec<_> = by_head.into_iter().collect();
    heads_sorted.sort();
    for (h, js) in heads_sorted {
        if js.len() == 1 {
            labels.insert(h, js[0]);
        } else {
            out.preview
                .refused
                .push(crate::tr("schm.ambiguous_header", &[("h", &h)]));
            out.ambiguous.push(h);
        }
    }
    let mut used = vec![false; grid[hr].len()];
    // per category: (header, book column) per mapped table column, the rows, book row numbers
    struct Part {
        heads: Vec<(usize, usize)>,
        rows: Vec<Vec<SheetCell>>,
        src: Vec<u32>,
    }
    let mut ps: Vec<Part> = vec![];
    for p in 0..m.parts.len() {
        let mut heads = vec![];
        for j in 0..m.table.cols.len() {
            let (Some(pj), false) = (m.colmap[p][j], is_computed(m, j)) else {
                continue;
            };
            if let Some(&bj) = labels.get(&header(&m.table.cols[j], u).to_lowercase()) {
                heads.push((pj, bj));
                used[bj] = true;
            }
        }
        ps.push(Part {
            heads,
            rows: vec![],
            src: vec![],
        });
    }
    for (ri, r) in grid.iter().enumerate().skip(hr + 1) {
        let Some(SheetCell::Text(id)) = r.get(idc) else {
            continue;
        };
        let Some((k, rest)) = id.trim().split_once(':') else {
            continue;
        };
        // a group heading or total line writes text here, never "category:number"
        let is_id = |t: &str| {
            let (a, b) = t.split_once('/').unwrap_or((t, "0"));
            a.trim().parse::<i64>().is_ok() && b.trim().parse::<u32>().is_ok()
        };
        let typed = r
            .iter()
            .enumerate()
            .any(|(j, c)| j != idc && !is_blank_cell(c));
        if !is_id(rest) || !typed {
            continue;
        }
        let Some(p) = cat_of(k).and_then(|c| m.parts.iter().position(|t| t.cat == c)) else {
            out.unknown += 1;
            continue;
        };
        let idc_cell = match rest.trim().parse::<i64>() {
            Ok(v) => SheetCell::Num(v as f64),
            Err(_) => SheetCell::Text(rest.trim().to_string()),
        };
        let mut row = vec![idc_cell];
        row.extend(
            ps[p]
                .heads
                .iter()
                .map(|&(_, bj)| r.get(bj).cloned().unwrap_or(SheetCell::Empty)),
        );
        ps[p].rows.push(row);
        ps[p].src.push(ri as u32 + 1);
    }
    out.ignored = grid[hr]
        .iter()
        .enumerate()
        .filter(|(j, c)| *j != idc && !used[*j] && !shown(c).is_empty())
        .filter(|(_, c)| !out.ambiguous.contains(&shown(c)))
        .filter(|(_, c)| {
            !m.table
                .cols
                .iter()
                .any(|t| header(t, u).to_lowercase() == shown(c))
        })
        .map(|(_, c)| shown(c))
        .collect();
    for (p, part) in ps.into_iter().enumerate() {
        if part.rows.is_empty() {
            continue;
        }
        let tb = &m.parts[p];
        let mut g = vec![std::iter::once(SheetCell::Text(xlsx_in::ID_HEADER.into()))
            .chain(
                part.heads
                    .iter()
                    .map(|&(pj, _)| SheetCell::Text(header(&tb.cols[pj], u))),
            )
            .collect::<Vec<_>>()];
        g.extend(part.rows);
        let plan: Plan = xlsx_in::plan_keyed(ed, tb, u, sheet, &g, None)?;
        out.rows += plan.rows;
        out.unknown += plan.unknown_ids;
        out.preview.unchanged += plan.unchanged;
        // back to the coordinates of the book
        let book_row = |r: u32| {
            part.src
                .get((r as usize).wrapping_sub(2))
                .copied()
                .unwrap_or(r)
        };
        let book_col = |c: u32| match (c as usize).checked_sub(2) {
            Some(k) => part.heads.get(k).map_or(c, |h| h.1 as u32 + 1),
            None => idc as u32 + 1,
        };
        for c in &plan.changes {
            out.preview.changes.push(Change {
                cat: tb.cat,
                id: c
                    .element
                    .split('/')
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                sub: c
                    .element
                    .split('/')
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                column: c.column.clone(),
                before: c.before.clone(),
                after: c.after.clone(),
                at: Some((book_row(c.row), book_col(c.col))),
            });
        }
        for r in &plan.refusals {
            let mut r = r.clone();
            r.row = book_row(r.row);
            r.col = book_col(r.col);
            out.preview.refused.push(r.line(sheet));
        }
        for (i, j, text) in plan.cells {
            let row = &tb.rows[i];
            out.draft.set(DraftCell {
                cat: tb.cat,
                id: row.id,
                sub: row.sub,
                col: tb.cols[j].key.clone(),
                text,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
