// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Size tables of a family: catalogue data kept as data, read by key.
//!
//! ```text
//! table Sizes cols(key DN length mm, D length mm, N int, Article text) rows(
//! 50, 165, 4, "A-50";
//! 80, 200, 8, "A-80")
//! param D length type = lookup(Sizes, D, DN)
//! param Article text type = lookup(Sizes, Article, DN)
//! ```
//!
//! `lookup` wants the exact key, `lookup_lower` takes the nearest row below it, `lookup_upper`
//! the nearest row above, `lookup_linear` interpolates between the two. With several key columns
//! the keys follow in column order; the last one may be approximate, the others are exact.
//! A missing key, a key outside the table and an empty cell are errors that name the table.
//!
//! Cells hold numbers in the unit of their column. Rows keep their order; a sorted index answers
//! a lookup in `O(log n)`. Formulas are bound to their table when the family is parsed.

use crate::pm::Pm;
use std::sync::{Arc, Mutex};

use super::catalog::{self, CatalogError, NumRead, Sheet};
use super::expr::{self, Cx, Expr, Fail, NUMBER, Q};
use super::{source, Family, FamilyType, Kind, Value};
use crate::csv::{self, Style};

pub const MAX_ROWS: usize = 20_000;
pub const MAX_COLS: usize = 200;
/// Types a family may get from its rows: each is built and checked before it is stored.
pub const MAX_TYPES: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    /// Unit of the cells as written; empty for plain numbers and texts.
    pub unit: String,
    pub key: bool,
    /// SI factor of `unit`.
    k: f64,
}

impl Column {
    /// A column; an empty `unit` is the usual one of the kind, except that a length needs it named.
    pub fn new(name: &str, kind: Kind, unit: &str, key: bool) -> Result<Column, String> {
        if !ident(name) {
            return Err(format!("column name '{name}': letters, digits and _ only, a letter first"));
        }
        let unit = match unit.trim() {
            "" if kind == Kind::Length => {
                return Err(format!("column {name}: give the unit of the length, such as {name} length mm"))
            }
            "" => catalog::unit_of(kind),
            "millimeters" => "mm",
            "centimeters" => "cm",
            "meters" => "m",
            "inches" => "in",
            "feet" => "ft",
            "degrees" | "°" => "deg",
            "radians" => "rad",
            "m²" => "m2",
            "m³" => "m3",
            u => u,
        };
        let k = if kind.is_text() {
            if !unit.is_empty() {
                return Err(format!("column {name}: a text has no unit"));
            }
            1.0
        } else {
            match catalog::unit_scale(unit) {
                Some((k, d)) if d == kind.dim() => k,
                Some(_) => return Err(format!("column {name}: unit {unit} does not fit {}", kind.name())),
                None => return Err(format!("column {name}: unknown unit '{unit}'")),
            }
        };
        Ok(Column { name: name.into(), kind, unit: unit.into(), key, k })
    }

    /// `DN (mm)`, or the name alone for a column without a unit.
    pub fn title(&self) -> String {
        if self.unit.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.unit)
        }
    }
}

/// Cells of one column; an empty number is NaN.
#[derive(Clone, Debug)]
enum Cells {
    Num(Vec<f64>),
    Text(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub cols: Vec<Column>,
    data: Vec<Cells>,
    rows: usize,
    /// Key columns in order.
    keys: Vec<usize>,
    /// Key values sorted by all keys, one list per key column; texts by their code.
    sorted: Vec<Vec<f64>>,
    /// Row of each sorted position.
    order: Vec<u32>,
}

impl PartialEq for Table {
    fn eq(&self, o: &Table) -> bool {
        self.name == o.name
            && self.cols == o.cols
            && self.rows == o.rows
            && self.data.iter().zip(&o.data).all(|(a, b)| match (a, b) {
                // bits: an empty cell equals an empty cell
                (Cells::Num(a), Cells::Num(b)) => a.iter().map(|x| x.to_bits()).eq(b.iter().map(|x| x.to_bits())),
                (Cells::Text(a), Cells::Text(b)) => a == b,
                _ => false,
            })
    }
}

/// How a key that has no row of its own is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Exact,
    Lower,
    Upper,
    Linear,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Exact, Mode::Lower, Mode::Upper, Mode::Linear];

    /// Function name in a formula.
    pub fn func(self) -> &'static str {
        match self {
            Mode::Exact => "lookup",
            Mode::Lower => "lookup_lower",
            Mode::Upper => "lookup_upper",
            Mode::Linear => "lookup_linear",
        }
    }

    /// The mode of a function name; `None` for any other function.
    pub fn of(func: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.func() == func)
    }

    /// `exact`, `lower`, `upper` or `linear`.
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s {
            "exact" => Mode::Exact,
            "lower" => Mode::Lower,
            "upper" => Mode::Upper,
            "linear" => Mode::Linear,
            _ => return None,
        })
    }
}

/// A `lookup` bound to its table. A text key is kept as `Var` with a leading quote: `"Name` is a
/// text parameter, `"Name"` a text written in the formula.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    pub table: Arc<Table>,
    pub col: usize,
    pub mode: Mode,
    pub args: Vec<Expr>,
}

#[derive(Clone, Copy, Debug)]
enum Hit {
    Row(usize),
    /// Rows below and above and the share of the upper one.
    Between(usize, usize, f64),
}

fn ident(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A column name from a header cell: every run of other characters becomes `_`.
fn ident_from(s: &str) -> String {
    if ident(s) {
        return s.into();
    }
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let t = out.trim_matches('_');
    if t.chars().next().is_some_and(|c| c.is_alphabetic()) {
        t.to_string()
    } else {
        format!("_{t}")
    }
}

/// Key value free of binary noise (12 significant digits), so `0.05` finds `50 * 0.001`.
fn canon(v: f64) -> f64 {
    if v.abs() < 1e-12 {
        return 0.0;
    }
    let e = 11 - v.abs().log10_p().floor() as i32;
    if e.abs() > 300 {
        return v;
    }
    let s = 10f64.powi(e);
    (v * s).round() / s
}

/// A text as a key number: 52 bits of its FNV-1a hash. A table refuses two key texts that share
/// a code. `"` counts as `'`, as a type stores it.
pub fn code(s: &str) -> f64 {
    let bytes = s.bytes().map(|b| if b == b'"' { b'\'' } else { b });
    let h = bytes.fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    (h >> 12) as f64
}

impl Table {
    /// A table from rows of cell texts: numbers with a point in the unit of their column (or with
    /// a unit of their own), empty for no value.
    pub fn new(name: &str, cols: Vec<Column>, rows: &[Vec<String>]) -> Result<Table, String> {
        let mut data = blank_cells(&cols, rows.len());
        for (r, row) in rows.iter().enumerate() {
            if row.len() > cols.len() {
                return Err(format!("row {}: {} cells for {} columns", r + 1, row.len(), cols.len()));
            }
            for (c, col) in cols.iter().enumerate() {
                let raw = row.get(c).map_or("", String::as_str);
                push_cell(&mut data[c], col, raw, &plain).map_err(|m| format!("row {}, {}: {m}", r + 1, col.name))?;
            }
        }
        Table::build(name, cols, data, rows.len())
    }

    /// Checks names and keys and builds the index.
    fn build(name: &str, cols: Vec<Column>, data: Vec<Cells>, rows: usize) -> Result<Table, String> {
        if !ident(name) {
            return Err(format!("table name '{name}': letters, digits and _ only, a letter first"));
        }
        if cols.len() > MAX_COLS || rows > MAX_ROWS {
            return Err(format!("table {name}: at most {MAX_COLS} columns and {MAX_ROWS} rows, got {} and {rows}", cols.len()));
        }
        for (i, c) in cols.iter().enumerate() {
            if cols[..i].iter().any(|o| o.name == c.name) {
                return Err(format!("table {name}: column {} twice", c.name));
            }
        }
        let keys: Vec<usize> = (0..cols.len()).filter(|c| cols[*c].key).collect();
        if keys.is_empty() {
            return Err(format!("table {name}: mark at least one column as key"));
        }
        if rows == 0 {
            return Err(format!("table {name} has no rows"));
        }
        let mut raw: Vec<Vec<f64>> = Vec::with_capacity(keys.len());
        for &c in &keys {
            let empty = |r: usize| format!("table {name}, row {}: the key {} is empty", r + 1, cols[c].name);
            raw.push(match &data[c] {
                Cells::Num(v) => {
                    if let Some(r) = v.iter().position(|x| x.is_nan()) {
                        return Err(empty(r));
                    }
                    v.iter().map(|x| canon(x * cols[c].k)).collect()
                }
                Cells::Text(v) => {
                    if let Some(r) = v.iter().position(|x| x.is_empty()) {
                        return Err(empty(r));
                    }
                    let mut seen = std::collections::HashMap::new();
                    for t in v {
                        if *seen.entry(code(t).to_bits()).or_insert(t) != t {
                            return Err(format!("table {name}: change the key text '{t}', it cannot be told from another"));
                        }
                    }
                    v.iter().map(|t| code(t)).collect()
                }
            });
        }
        let cmp = |a: usize, b: usize| {
            raw.iter().map(|k| k[a].total_cmp(&k[b])).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
        };
        let mut order: Vec<u32> = (0..rows as u32).collect();
        order.sort_by(|a, b| cmp(*a as usize, *b as usize).then(a.cmp(b)));
        let sorted = raw.iter().map(|k| order.iter().map(|r| k[*r as usize]).collect()).collect();
        let twice = order.windows(2).find(|w| cmp(w[0] as usize, w[1] as usize).is_eq()).map(|w| (w[0], w[1]));
        let t = Table { name: name.into(), cols, data, rows, keys, sorted, order };
        match twice {
            Some((a, b)) => Err(format!(
                "table {name}: rows {} and {} have the same key {}",
                a + 1,
                b + 1,
                t.key_text(a as usize)
            )),
            None => Ok(t),
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Key columns in order.
    pub fn keys(&self) -> impl Iterator<Item = &Column> {
        self.keys.iter().map(|c| &self.cols[*c])
    }

    pub fn column(&self, name: &str) -> Option<usize> {
        self.cols.iter().position(|c| c.name == name)
    }

    /// Refuses a column with a fraction for a parameter of whole numbers.
    fn fits_whole(&self, col: usize, kind: Kind) -> Result<(), String> {
        let Cells::Num(v) = &self.data[col] else { return Ok(()) };
        match v.iter().position(|x| kind == Kind::Int && !x.is_nan() && !whole(*x)) {
            Some(r) => Err(format!("table {}, row {}, {}: '{}' is not a whole number", self.name, r + 1, self.cols[col].name, v[r])),
            None => Ok(()),
        }
    }

    /// Cell text in the unit of its column, with a point; empty for no value.
    pub fn cell(&self, row: usize, col: usize) -> String {
        match &self.data[col] {
            Cells::Num(v) if v[row].is_nan() => String::new(),
            Cells::Num(v) => v[row].to_string(),
            Cells::Text(v) => v[row].clone(),
        }
    }

    /// Value of a cell in SI; `None` when it is empty.
    pub fn value(&self, row: usize, col: usize) -> Option<Value> {
        match &self.data[col] {
            Cells::Num(v) => (!v[row].is_nan()).then(|| Value::Num(v[row] * self.cols[col].k)),
            Cells::Text(v) => (!v[row].is_empty()).then(|| Value::Text(v[row].clone())),
        }
    }

    fn row_texts(&self, row: usize) -> Vec<String> {
        (0..self.cols.len()).map(|c| self.cell(row, c)).collect()
    }

    /// The table with row `row` replaced, or with a new last row for `None`.
    pub fn with_row(&self, row: Option<usize>, cells: &[String]) -> Result<Table, String> {
        let mut data = self.data.clone();
        let mut one = blank_cells(&self.cols, 1);
        for (c, col) in self.cols.iter().enumerate() {
            let raw = cells.get(c).map_or("", String::as_str);
            push_cell(&mut one[c], col, raw, &plain).map_err(|m| format!("{}: {m}", col.name))?;
            match (&mut data[c], &mut one[c]) {
                (Cells::Num(v), Cells::Num(x)) => put(v, row, x[0]),
                (Cells::Text(v), Cells::Text(x)) => put(v, row, std::mem::take(&mut x[0])),
                _ => {}
            }
        }
        let n = self.rows + usize::from(row.is_none());
        Table::build(&self.name, self.cols.clone(), data, n)
    }

    pub fn without_row(&self, row: usize) -> Result<Table, String> {
        let mut data = self.data.clone();
        for d in &mut data {
            match d {
                Cells::Num(v) => {
                    v.remove(row);
                }
                Cells::Text(v) => {
                    v.remove(row);
                }
            }
        }
        Table::build(&self.name, self.cols.clone(), data, self.rows - 1)
    }

    /// `DN = 50 mm, PN = 16` of a row.
    fn key_text(&self, row: usize) -> String {
        self.first_keys(row, self.keys.len())
    }

    fn first_keys(&self, row: usize, n: usize) -> String {
        let one = |c: &usize| format!("{} = {}", self.cols[*c].name, self.shown(row, *c));
        self.keys.iter().take(n).map(one).collect::<Vec<_>>().join(", ")
    }

    /// Cell with its unit, a text in quotes.
    fn shown(&self, row: usize, col: usize) -> String {
        let (t, c) = (self.cell(row, col), &self.cols[col]);
        match (c.kind.is_text(), c.unit.is_empty()) {
            (true, _) => format!("\"{t}\""),
            (_, true) => t,
            _ => format!("{t} {}", c.unit),
        }
    }

    fn find(&self, mode: Mode, q: &[f64]) -> Result<Hit, String> {
        let (mut lo, mut hi) = (0, self.rows);
        for (j, &v) in q.iter().enumerate() {
            let k = &self.sorted[j];
            // `a` is the first row above or at the key inside the rows the earlier keys left
            let a = lo + k[lo..hi].partition_point(|x| x.total_cmp(&v).is_lt());
            let b = a + k[a..hi].partition_point(|x| x.total_cmp(&v).is_le());
            if a < b {
                (lo, hi) = (a, b);
                continue;
            }
            let row = |i: usize| self.order[i] as usize;
            let near = j + 1 == q.len();
            let hit = match mode {
                Mode::Lower if near && a > lo => Some(Hit::Row(row(a - 1))),
                Mode::Upper if near && a < hi => Some(Hit::Row(row(a))),
                Mode::Linear if near && a > lo && a < hi => {
                    Some(Hit::Between(row(a - 1), row(a), (v - k[a - 1]) / (k[a] - k[a - 1])))
                }
                _ => None,
            };
            return hit.ok_or_else(|| self.miss(j, v, lo, hi, a));
        }
        Ok(Hit::Row(self.order[lo] as usize))
    }

    /// Why key `j` finds no row among the sorted rows `lo..hi`; `a` is the place it would take.
    fn miss(&self, j: usize, v: f64, lo: usize, hi: usize, a: usize) -> String {
        let c = self.keys[j];
        let col = &self.cols[c];
        let at = |i: usize| self.shown(self.order[i] as usize, c);
        let given = if j == 0 {
            String::new()
        } else {
            format!(" for {}", self.first_keys(self.order[lo] as usize, j))
        };
        if col.kind.is_text() {
            let mut all: Vec<String> = vec![];
            for i in lo..hi {
                let t = at(i);
                if !all.contains(&t) {
                    all.push(t);
                }
                if all.len() > 8 {
                    break;
                }
            }
            let more = if all.len() > 8 { ", ..." } else { "" };
            all.truncate(8);
            all.sort();
            return format!("table {} has no row for this {}{given}; it has {}{more}", self.name, col.name, all.join(", "));
        }
        let n = catalog::num_text(v / col.k);
        let n = if col.unit.is_empty() { n } else { format!("{n} {}", col.unit) };
        let near = match (a > lo, a < hi) {
            (true, true) => format!("the nearest are {} and {}", at(a - 1), at(a)),
            (true, false) => format!("the largest is {}", at(a - 1)),
            _ => format!("the smallest is {}", at(a)),
        };
        format!("table {} has no row {} = {n}{given}; {near}", self.name, col.name)
    }

    fn no_value(&self, row: usize, col: usize) -> String {
        format!("table {}: {} is empty for {}", self.name, self.cols[col].name, self.key_text(row))
    }

    /// Statement text; `parse` reads the same table back.
    pub fn to_text(&self) -> String {
        let mut s = format!("table {} cols(", self.name);
        for (i, c) in self.cols.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            if c.key {
                s.push_str("key ");
            }
            s.push_str(&c.name);
            s.push(' ');
            s.push_str(c.kind.name());
            if !c.unit.is_empty() {
                s.push(' ');
                s.push_str(&c.unit);
            }
        }
        s.push_str(") rows(");
        for r in 0..self.rows {
            s.push_str(if r == 0 { "\n" } else { ";\n" });
            for (c, d) in self.data.iter().enumerate() {
                if c > 0 {
                    s.push_str(", ");
                }
                match d {
                    Cells::Num(v) if v[r].is_nan() => {}
                    Cells::Num(v) => s.push_str(&v[r].to_string()),
                    Cells::Text(v) => {
                        s.push('"');
                        s.push_str(&source::escape(&v[r]));
                        s.push('"');
                    }
                }
            }
        }
        s.push(')');
        s
    }

    /// Header and rows for a CSV file or the clipboard.
    fn csv_rows(&self, st: Style) -> Vec<Vec<String>> {
        let mut out = vec![self.cols.iter().map(Column::title).collect::<Vec<_>>()];
        for r in 0..self.rows {
            let row = (0..self.cols.len()).map(|c| match self.cols[c].kind.is_text() {
                true => self.cell(r, c),
                false => st.mark(self.cell(r, c)),
            });
            out.push(row.collect());
        }
        out
    }

    /// CSV for the editor box and the clipboard: `,` separated, LF, no byte order mark.
    pub fn csv(&self) -> String {
        csv::join(self.csv_rows(Style::EN), ',', "\n")
    }

    /// CSV file in the locale's style, see `catalog::export_csv_file`.
    pub fn csv_file(&self, decimal_comma: bool) -> String {
        let st = Style::for_decimal_comma(decimal_comma);
        csv::file(self.csv_rows(st), st)
    }
}

fn put<T>(v: &mut Vec<T>, row: Option<usize>, x: T) {
    match row.and_then(|r| v.get_mut(r)) {
        Some(slot) => *slot = x,
        None => v.push(x),
    }
}

fn blank_cells(cols: &[Column], rows: usize) -> Vec<Cells> {
    cols.iter()
        .map(|c| match c.kind.is_text() {
            true => Cells::Text(Vec::with_capacity(rows)),
            false => Cells::Num(Vec::with_capacity(rows)),
        })
        .collect()
}

fn plain(s: &str) -> Result<f64, String> {
    // num-lint: family definition text, invariant form
    s.trim().parse::<f64>().map_err(|_| format!("'{}' is not a number", s.trim()))
}

fn whole(x: f64) -> bool {
    (x - x.round()).abs() < 1e-9
}

/// Appends a cell; a number may carry a unit of its own (`2in` in a column of mm).
fn push_cell(d: &mut Cells, col: &Column, raw: &str, num: NumRead) -> Result<(), String> {
    match d {
        Cells::Text(v) => v.push(raw.trim().to_string()),
        Cells::Num(v) => {
            let raw = raw.trim();
            if raw.is_empty() {
                v.push(f64::NAN);
                return Ok(());
            }
            let (n, u) = catalog::split_unit(raw);
            let x = if u.is_empty() || u == col.unit || n.is_empty() {
                num(if u == col.unit && !n.is_empty() { n } else { raw })?
            } else {
                match catalog::unit_scale(u) {
                    Some((k, dim)) if dim == col.kind.dim() => canon(num(n)? * k / col.k),
                    _ => return Err(format!("'{raw}' does not read as {} {}", col.kind.name(), col.unit).trim_end().to_string()),
                }
            };
            if !x.is_finite() {
                return Err(format!("'{raw}' is not a number"));
            }
            if col.kind == Kind::Int && !whole(x) {
                return Err(format!("'{raw}' is not a whole number"));
            }
            v.push(if col.kind == Kind::Int { x.round() } else { x });
        }
    }
    Ok(())
}

/// Tables parsed lately, by their text: one edit, type switch or rebuild parses the family
/// several times, and a long table is read once.
static PARSED: Mutex<Vec<(Box<str>, Arc<Table>)>> = Mutex::new(Vec::new());
const KEEP: usize = 8;
/// Shorter texts are read anew, that is as fast.
const KEEP_FROM: usize = 4096;

/// `<name> cols(...) rows(...)`.
pub(super) fn parse(rest: &str) -> Result<Arc<Table>, String> {
    if rest.len() < KEEP_FROM {
        return parse_text(rest).map(Arc::new);
    }
    let lock = || PARSED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, t)) = lock().iter().find(|(s, _)| **s == *rest) {
        return Ok(t.clone());
    }
    let t = Arc::new(parse_text(rest)?);
    let mut kept = lock();
    if kept.len() >= KEEP {
        kept.remove(0);
    }
    kept.push((rest.into(), t.clone()));
    Ok(t)
}

fn parse_text(rest: &str) -> Result<Table, String> {
    let usage = "table <name> cols(key <column> <kind> [unit], ...) rows(<value>, ...; ...)";
    let (name, r) = super::split1(rest);
    let (cols, r) = r.strip_prefix("cols(").and_then(|r| r.split_once(')')).ok_or(usage)?;
    let body = r.trim().strip_prefix("rows(").and_then(|r| r.strip_suffix(')')).ok_or(usage)?;
    let cols = cols.split(',').map(column).collect::<Result<Vec<_>, _>>()?;
    let mut data = blank_cells(&cols, 0);
    let b = body.as_bytes();
    let skip = |mut i: usize| {
        while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
            i += 1;
        }
        i
    };
    let (mut i, mut c, mut rows) = (skip(0), 0, 0);
    while i < b.len() || c > 0 {
        let at = |m: String| format!("table {name}, row {}: {m}", rows + 1);
        let Some(col) = cols.get(c) else {
            return Err(at(format!("more than {} cells", cols.len())));
        };
        if b.get(i) == Some(&b'"') {
            let end = body[i + 1..].find('"').ok_or_else(|| at("unterminated string".into()))?;
            let Cells::Text(v) = &mut data[c] else {
                return Err(at(format!("{} is a number, got a text", col.name)));
            };
            v.push(source::unescape(&body[i + 1..i + 1 + end]));
            i += end + 2;
        } else {
            let end = b[i..].iter().position(|c| matches!(c, b',' | b';')).map_or(b.len(), |n| i + n);
            let raw = body[i..end].trim();
            match &mut data[c] {
                Cells::Text(v) if raw.is_empty() => v.push(String::new()),
                Cells::Text(_) => return Err(at(format!("{}: put the text in quotes", col.name))),
                d => push_cell(d, col, raw, &plain).map_err(|m| at(format!("{}: {m}", col.name)))?,
            }
            i = end;
        }
        i = skip(i);
        match b.get(i) {
            Some(b',') => c += 1,
            None | Some(b';') => {
                if c + 1 != cols.len() {
                    return Err(at(format!("{} cells for {} columns", c + 1, cols.len())));
                }
                (c, rows) = (0, rows + 1);
            }
            Some(_) => return Err(at(format!("{}: expected , or ; after the value", col.name))),
        }
        i = skip(i + 1);
    }
    Table::build(name, cols, data, rows)
}

/// `key DN length mm`.
fn column(s: &str) -> Result<Column, String> {
    let w: Vec<&str> = s.split_whitespace().collect();
    let (key, w) = match w.as_slice() {
        // a column may itself be called key: `key length mm`
        ["key", rest @ ..] if rest.len() > 1 && Kind::parse(rest[1]).is_some() => (true, rest),
        all => (false, all),
    };
    let (name, kind, unit) = match w {
        [n, k] => (n, k, ""),
        [n, k, u] => (n, k, *u),
        _ => return Err(format!("column '{}': [key] <name> <kind> [unit]", s.trim())),
    };
    let kind = Kind::parse(kind).ok_or_else(|| format!("column {name}: unknown kind '{kind}'"))?;
    Column::new(name, kind, unit, key)
}

/// What `bind` knows of the family: its tables and text parameters (`true`: given by a formula).
pub(super) struct Scope<'a> {
    pub tables: &'a [Arc<Table>],
    pub texts: &'a [(String, bool)],
    /// Binding a text formula: text formulas before it are known by then.
    pub late: bool,
}

/// Ties every `lookup` of a formula to its table.
pub(super) fn bind(e: &mut Expr, sc: &Scope) -> Result<(), String> {
    if let Expr::Call(f, args) = e {
        if let Some(mode) = Mode::of(f) {
            let l = resolve(mode, std::mem::take(args), sc, false)?;
            *e = Expr::Lookup(Box::new(l));
            return Ok(());
        }
    }
    match e {
        Expr::Num(_) | Expr::Var(_) | Expr::Lookup(_) => Ok(()),
        Expr::Neg(x) | Expr::Not(x) => bind(x, sc),
        Expr::Bin(_, a, b) => {
            bind(a, sc)?;
            bind(b, sc)
        }
        Expr::Call(_, args) => args.iter_mut().try_for_each(|a| bind(a, sc)),
    }
}

/// Ties the lookups of a formula shown outside its family (a parameter draft); `texts` are the
/// text parameters. The environment then answers `"Name` with the code of that text.
pub fn tie(e: &mut Expr, tables: &[Arc<Table>], texts: &[String]) -> Result<(), String> {
    let texts: Vec<(String, bool)> = texts.iter().map(|t| (t.clone(), false)).collect();
    bind(e, &Scope { tables, texts: &texts, late: false })
}

/// `bind` for a text formula: the lookup reads a text column.
pub(super) fn bind_text(e: &mut Expr, sc: &Scope) -> Result<(), String> {
    if let Expr::Call(f, args) = e {
        if let Some(mode) = Mode::of(f) {
            let l = resolve(mode, std::mem::take(args), sc, true)?;
            *e = Expr::Lookup(Box::new(l));
        }
    }
    Ok(())
}

fn resolve(mode: Mode, args: Vec<Expr>, sc: &Scope, text: bool) -> Result<Lookup, String> {
    let f = mode.func();
    let mut it = args.into_iter();
    let (Some(Expr::Var(t)), Some(Expr::Var(c))) = (it.next(), it.next()) else {
        return Err(format!("{f}(Table, Column, key, ...) starts with the names of a table and its column"));
    };
    // the names may be quoted like a text
    let (t, c) = (t.trim_matches('"').to_string(), c.trim_matches('"').to_string());
    let Some(table) = sc.tables.iter().find(|x| x.name == t) else {
        let all: Vec<&str> = sc.tables.iter().map(|t| t.name.as_str()).collect();
        return Err(match all.is_empty() {
            true => format!("{f}(): no table '{t}'; the family has no tables"),
            false => format!("{f}(): no table '{t}'; tables: {}", all.join(", ")),
        });
    };
    let Some(col) = table.column(&c) else {
        let all: Vec<&str> = table.cols.iter().map(|c| c.name.as_str()).collect();
        return Err(format!("{f}(): table {t} has no column '{c}'; columns: {}", all.join(", ")));
    };
    if table.cols[col].kind.is_text() != text {
        return Err(match text {
            true => format!("{f}(): column {c} holds numbers; a text parameter needs a text column"),
            false => format!("{f}(): column {c} holds texts; read it in a text parameter"),
        });
    }
    let mut args: Vec<Expr> = it.collect();
    if args.len() != table.keys.len() {
        let all: Vec<&str> = table.keys().map(|c| c.name.as_str()).collect();
        return Err(format!("{f}({t}, {c}, ...) needs {} key(s): {}; got {}", all.len(), all.join(", "), args.len()));
    }
    for (a, k) in args.iter_mut().zip(table.keys()) {
        let quoted = matches!(a, Expr::Var(n) if n.starts_with('"'));
        if !k.kind.is_text() {
            if quoted {
                return Err(format!("{f}(): the key {} is a number, got a text", k.name));
            }
            bind(a, sc)?;
            continue;
        }
        if quoted {
            continue;
        }
        let Expr::Var(n) = a else {
            return Err(format!("{f}(): the key {} is a text: a text parameter or \"text\"", k.name));
        };
        match sc.texts.iter().find(|x| x.0 == *n) {
            None => return Err(format!("{f}(): the key {} is a text; {n} is not a text parameter", k.name)),
            Some((_, true)) if !sc.late => {
                return Err(format!("{f}(): {n} is a text formula and cannot be a key of a number; use a plain text parameter"))
            }
            Some(_) => n.insert(0, '"'),
        }
    }
    if (text || table.keys().last().is_some_and(|k| k.kind.is_text())) && mode == Mode::Linear {
        return Err(format!("{f}(): texts cannot be interpolated"));
    }
    if mode != Mode::Exact && table.keys().last().is_some_and(|k| k.kind.is_text()) {
        return Err(format!("{f}(): the last key is a text and has no nearest row; use lookup()"));
    }
    Ok(Lookup { table: table.clone(), col, mode, args })
}

impl Lookup {
    fn hit(&self, cx: &Cx) -> Result<Hit, Fail> {
        let mut q = Vec::with_capacity(self.args.len());
        for (a, k) in self.args.iter().zip(self.table.keys()) {
            let v = match a {
                Expr::Var(n) if n.len() > 1 && n.starts_with('"') && n.ends_with('"') => code(&n[1..n.len() - 1]),
                _ => {
                    let v = a.eval_with(cx)?;
                    // the environment answers a text parameter with its code
                    if k.kind.is_text() {
                        v.v
                    } else if expr::zero_fits(v, k.kind.dim()) {
                        canon(v.v)
                    } else {
                        let m = format!("table {}: the key {} is a {}, got {}", self.table.name, k.name, k.kind.name(), v.d);
                        return Err(Fail::env(m));
                    }
                }
            };
            q.push(v);
        }
        self.table.find(self.mode, &q).map_err(Fail::env)
    }

    pub(super) fn num(&self, cx: &Cx) -> Result<Q, Fail> {
        let d = self.table.cols[self.col].kind.dim();
        if cx.dry {
            return Ok(expr::q(1.0, d));
        }
        let at = |r: usize| match self.table.value(r, self.col) {
            Some(Value::Num(v)) => Ok(v),
            _ => Err(Fail::env(self.table.no_value(r, self.col))),
        };
        Ok(expr::q(
            match self.hit(cx)? {
                Hit::Row(r) => at(r)?,
                Hit::Between(a, b, t) => at(a)? * (1.0 - t) + at(b)? * t,
            },
            d,
        ))
    }

    pub(super) fn text(&self, env: &dyn Fn(&str) -> Option<Q>) -> Result<String, String> {
        let known = |n: &str| env(n).ok_or_else(|| Fail::env(format!("unknown name '{}'", n.trim_start_matches('"'))));
        let cx = Cx { env: &known, lenient: false, dry: false };
        let r = match self.hit(&cx).map_err(|f| f.msg)? {
            Hit::Row(r) | Hit::Between(r, ..) => r,
        };
        // an empty text cell is an empty text, not an error: a catalogue leaves notes out
        Ok(self.table.cell(r, self.col))
    }

    /// `lookup(Sizes, D, ` ... the names before the keys, for printing a formula.
    pub fn head(&self) -> (&'static str, &str, &str) {
        (self.mode.func(), &self.table.name, &self.table.cols[self.col].name)
    }
}

/// How a CSV or a pasted range becomes a table.
pub struct Import<'a> {
    pub name: &'a str,
    /// Key columns by header name; empty: the first column.
    pub keys: &'a [String],
    /// Project length unit, for a length column whose header names none.
    pub length: &'a str,
    pub num: NumRead<'a>,
    /// Kind of the parameter a column is named after, if there is one.
    pub kind: &'a dyn Fn(&str) -> Option<Kind>,
}

/// Table from CSV cells with the header `Name (unit)`, and what was assumed on the way.
pub fn import(sheet: &Sheet, o: &Import) -> Result<(Table, Vec<CatalogError>), CatalogError> {
    let hl = sheet.head.0;
    let bad = |line: usize, msg: String| CatalogError { line, msg };
    let heads: Vec<(String, Option<String>)> =
        sheet.head.1.iter().map(|h| catalog::header(h)).map(|(n, u)| (ident_from(&n), u)).collect();
    // a spreadsheet leaves empty columns at the right edge
    let used = heads.iter().zip(&sheet.head.1).rposition(|(_, raw)| !raw.trim().is_empty()).map_or(0, |i| i + 1);
    let heads = &heads[..used];
    let keys: Vec<String> = match o.keys.is_empty() {
        true => heads.first().map(|h| h.0.clone()).into_iter().collect(),
        false => o.keys.iter().map(|k| ident_from(&catalog::header(k).0)).collect(),
    };
    let is_key = |n: &str| keys.iter().any(|k| k.eq_ignore_ascii_case(n));
    if let Some(k) = keys.iter().find(|k| !heads.iter().any(|h| h.0.eq_ignore_ascii_case(k))) {
        let all: Vec<&str> = heads.iter().map(|h| h.0.as_str()).collect();
        return Err(bad(hl, format!("no key column {k}; columns: {}", all.join(", "))));
    }
    let mut warnings = vec![];
    let mut cols = vec![];
    // units the formulas do not know, by column
    let mut foreign: Vec<Option<String>> = vec![];
    for (c, (name, unit)) in heads.iter().enumerate() {
        let cells = || sheet.body.iter().filter_map(move |(_, r)| r.get(c)).map(|s| s.trim()).filter(|s| !s.is_empty());
        let by_unit = |u: &str| {
            let (_, d) = catalog::unit_scale(u)?;
            [Kind::Length, Kind::Angle, Kind::Area, Kind::Volume].into_iter().find(|k| k.dim() == d)
        };
        let want = (o.kind)(name);
        let known = unit.as_deref().is_none_or(|u| u.trim().is_empty() || by_unit(&u.to_lowercase()).is_some());
        let other = unit.as_deref().map(str::trim).filter(|_| !known);
        let bare = |s: &str| catalog::is_number_text(without_unit(s, other));
        foreign.push(other.map(str::to_string));
        let (kind, unit) = match (unit.as_deref().map(str::trim).filter(|u| !u.is_empty()), want) {
            (Some(u), _) if known => by_unit(&u.to_lowercase()).map_or((Kind::Number, String::new()), |k| (k, u.to_lowercase())),
            (Some(u), Some(k)) if !k.is_text() && k.dim() != NUMBER => {
                return Err(bad(hl, format!("{name} is a {}: unknown unit '{u}'", k.name())));
            }
            (Some(_), Some(k)) if k.is_text() => (Kind::Text, String::new()),
            (Some(u), want) if cells().all(bare) && cells().next().is_some() => {
                warnings.push(bad(hl, format!("{name}: {u} is no unit of the formulas, read as plain numbers")));
                (want.filter(|k| *k == Kind::Int).unwrap_or(Kind::Number), String::new())
            }
            (Some(_), _) => (Kind::Text, String::new()),
            (None, Some(Kind::Length)) => {
                warnings.push(bad(hl, format!("{name}: no unit in the header, read in {}", o.length)));
                (Kind::Length, o.length.to_string())
            }
            (None, Some(Kind::Bool)) => (Kind::Number, String::new()),
            (None, Some(k)) => (k, catalog::unit_of(k).to_string()),
            (None, None) if cells().all(catalog::is_number_text) && cells().next().is_some() => (Kind::Number, String::new()),
            // `50mm` in every cell: the first one names the unit
            (None, None) => match cells().next().map(catalog::split_unit) {
                Some((n, u)) if catalog::is_number_text(n) && cells().all(|s| by_unit(catalog::split_unit(s).1).is_some()) => {
                    by_unit(u).map_or((Kind::Text, String::new()), |k| (k, u.to_lowercase()))
                }
                _ => (Kind::Text, String::new()),
            },
        };
        cols.push(Column::new(name, kind, &unit, is_key(name)).map_err(|m| bad(hl, m))?);
    }
    let mut data = blank_cells(&cols, sheet.body.len());
    for (ln, row) in &sheet.body {
        if row.iter().skip(cols.len()).any(|c| !c.trim().is_empty()) {
            return Err(bad(*ln, format!("{} cells, header has {}", row.len(), cols.len())));
        }
        for (c, col) in cols.iter().enumerate() {
            let raw = row.get(c).map_or("", String::as_str);
            let raw = if col.kind.is_text() { csv::unguard(raw.trim()) } else { without_unit(raw, foreign[c].as_deref()) };
            push_cell(&mut data[c], col, raw, o.num).map_err(|m| bad(*ln, format!("{}: {m}", col.name)))?;
        }
    }
    let t = Table::build(o.name, cols, data, sheet.body.len()).map_err(|m| bad(0, m))?;
    Ok((t, warnings))
}

/// `12 kg` without the `kg` its column names.
fn without_unit<'a>(s: &'a str, unit: Option<&str>) -> &'a str {
    let s = s.trim();
    unit.and_then(|u| s.strip_suffix(u)).map_or(s, str::trim_end)
}

/// Parameter that carries key `j` of `t`: the one its lookups use, else the one named like it.
fn key_param(f: &Family, t: &Table, j: usize, c: &Column) -> Option<String> {
    fn used(e: &Expr, t: &Table, j: usize) -> Option<String> {
        match e {
            Expr::Lookup(l) if l.table.name == t.name => match l.args.get(j) {
                Some(Expr::Var(n)) if !(n.len() > 1 && n.ends_with('"')) => Some(n.trim_start_matches('"').to_string()),
                _ => None,
            },
            Expr::Lookup(l) => l.args.iter().find_map(|a| used(a, t, j)),
            Expr::Num(_) | Expr::Var(_) => None,
            Expr::Neg(x) | Expr::Not(x) => used(x, t, j),
            Expr::Bin(_, a, b) => used(a, t, j).or_else(|| used(b, t, j)),
            Expr::Call(_, a) => a.iter().find_map(|a| used(a, t, j)),
        }
    }
    let free = |n: &str| f.param(n).is_some_and(|p| p.formula.is_none() && !f.ext.has_text_formula(n));
    f.params
        .iter()
        .filter_map(|p| p.formula.as_ref())
        .find_map(|e| used(e, t, j))
        .filter(|n| free(n))
        .or_else(|| free(&c.name).then(|| c.name.clone()))
}

/// Parameters that carry the keys of `t`, in key order.
pub fn key_params(f: &Family, t: &Table) -> Result<Vec<String>, String> {
    t.keys()
        .enumerate()
        .map(|(j, c)| {
            key_param(f, t, j, c)
                .ok_or_else(|| format!("no parameter takes the key {} of table {}: add one named {}", c.name, t.name, c.name))
        })
        .collect()
}

/// What the rows of a table make of the types of a family.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowTypes {
    /// New and changed types with all their values, in row order.
    pub types: Vec<FamilyType>,
    pub added: usize,
    /// Types of the family whose values already match their row.
    pub same: usize,
}

impl RowTypes {
    pub fn changed(&self) -> usize {
        self.types.len() - self.added
    }
}

/// One type per row: the key parameters take the key cells, and a column named like a parameter
/// without a formula sets it too. `pattern` names the types, `{Column}` stands for a cell. A type
/// of that name keeps every value the row does not give.
pub fn types_from_rows(f: &Family, t: &Table, pattern: Option<&str>) -> Result<RowTypes, String> {
    if t.rows > MAX_TYPES {
        return Err(format!("{} rows give too many types, {MAX_TYPES} at most; formulas read any row without a type", t.rows));
    }
    let keys = key_params(f, t)?;
    let mut to: Vec<(usize, &super::Param)> = vec![];
    for (c, n) in t.keys.iter().zip(&keys) {
        to.extend(f.param(n).map(|p| (*c, p)));
    }
    for (c, col) in t.cols.iter().enumerate() {
        let Some(p) = f.param(&col.name).filter(|_| !col.key && !keys.contains(&col.name)) else { continue };
        if !p.instance && p.formula.is_none() && !f.ext.has_text_formula(&p.name) {
            to.push((c, p));
        }
    }
    if let Some((c, p)) = to.iter().find(|(c, p)| {
        let k = t.cols[*c].kind;
        k.is_text() != p.kind.is_text() || k.dim() != p.kind.dim()
    }) {
        return Err(format!("column {} is a {}, parameter {} a {}", t.cols[*c].name, t.cols[*c].kind.name(), p.name, p.kind.name()));
    }
    for (c, p) in &to {
        t.fits_whole(*c, p.kind)?;
    }
    let current: std::collections::HashMap<&str, &FamilyType> = f.types.iter().map(|t| (t.name.as_str(), t)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = RowTypes::default();
    for r in 0..t.rows {
        let name = type_name(t, r, pattern)?;
        if !seen.insert(name.clone()) {
            return Err(format!("two rows give the type name {name}; use more columns in the name"));
        }
        let old = current.get(name.as_str());
        let mut values = old.map_or_else(Vec::new, |t| t.values.clone());
        let mut changed = false;
        for (c, p) in &to {
            // an empty cell: the current value stays
            let Some(new) = t.value(r, *c) else { continue };
            match values.iter_mut().find(|v| v.0 == p.name) {
                Some(v) if catalog::same(&v.1, &new) => {}
                Some(v) => (v.1, changed) = (new, true),
                None => {
                    changed |= !catalog::same(&p.default, &new);
                    values.push((p.name.clone(), new));
                }
            }
        }
        match (old.is_some(), changed) {
            (true, false) => {
                out.same += 1;
                continue;
            }
            (true, true) => {}
            (false, _) => out.added += 1,
        }
        out.types.push(FamilyType { name, values });
    }
    if f.types.len() + out.added > MAX_TYPES {
        return Err(format!("{} types with the new ones, {MAX_TYPES} at most", f.types.len() + out.added));
    }
    Ok(out)
}

/// `DN50 PN16` from the keys, or the pattern with its `{Column}` places filled.
pub fn type_name(t: &Table, row: usize, pattern: Option<&str>) -> Result<String, String> {
    let name = match pattern.map(str::trim).filter(|p| !p.is_empty()) {
        None => {
            let one = |c: &usize| {
                let (col, v) = (&t.cols[*c], t.cell(row, *c));
                match (col.kind.is_text(), col.name.chars().count() < 4) {
                    (true, _) => v,
                    (_, true) => format!("{}{v}", col.name),
                    _ => format!("{} {v}", col.name),
                }
            };
            t.keys.iter().map(one).collect::<Vec<_>>().join(" ")
        }
        Some(p) => {
            let (mut out, mut rest) = (String::new(), p);
            while let Some((a, b)) = rest.split_once('{') {
                let (n, b) = b.split_once('}').ok_or("type name: { without }")?;
                let c = t.column(n.trim()).ok_or_else(|| format!("type name: table {} has no column '{n}'", t.name))?;
                out.push_str(a);
                out.push_str(&t.cell(row, c));
                rest = b;
            }
            out + rest
        }
    };
    let mut name = name.replace('"', "'").replace(['\n', '\r', '#'], " ");
    if name.matches('(').count() != name.matches(')').count() {
        name = name.replace(['(', ')'], " ");
    }
    match name.trim() {
        "" => Err(format!("row {} gives an empty type name", row + 1)),
        n => Ok(n.to_string()),
    }
}

/// Parameter lines that make every column of `t` a parameter: `(name, line)`. A key takes the
/// first row as its value; a column whose parameter has a formula of its own is left alone.
pub(super) fn links(f: &Family, t: &Table, mode: Mode) -> Result<Vec<(String, String)>, String> {
    let (mut keys, mut out) = (vec![], vec![]);
    for (j, (c, col)) in t.keys.iter().zip(t.keys()).enumerate() {
        if let Some(n) = key_param(f, t, j, col) {
            keys.push(n);
            continue;
        }
        if f.param(&col.name).is_some() {
            return Err(format!("{} has a formula and cannot be the key of table {}", col.name, t.name));
        }
        let v = match t.value(0, *c) {
            Some(Value::Num(x)) => {
                let s = format!("{}{}", t.cell(0, *c), col.unit);
                let reads = expr::parse(&s).is_ok_and(|e| e.eval(&|_| None).is_ok());
                if reads { s } else { expr::literal(expr::q(x, col.kind.dim())) }
            }
            _ => format!("\"{}\"", t.cell(0, *c).replace('"', "'")),
        };
        out.push((col.name.clone(), format!("param {} {} type {v}", col.name, col.kind.name())));
        keys.push(col.name.clone());
    }
    for (c_at, c) in t.cols.iter().enumerate().filter(|(_, c)| !c.key && !keys.contains(&c.name)) {
        let (kind, scope) = match f.param(&c.name) {
            Some(p) if p.formula.is_some() || f.ext.has_text_formula(&p.name) => continue,
            Some(p) if c.kind.is_text() != p.kind.is_text() || c.kind.dim() != p.kind.dim() => {
                return Err(format!("column {} is a {}, the parameter a {}", c.name, c.kind.name(), p.kind.name()));
            }
            Some(p) => {
                t.fits_whole(c_at, p.kind)?;
                (p.kind, if p.instance { "instance" } else { "type" })
            }
            None => (c.kind, "type"),
        };
        let mode = if c.kind.is_text() && mode == Mode::Linear { Mode::Exact } else { mode };
        let fx = formula(t, &c.name, mode, &keys);
        out.push((c.name.clone(), format!("param {} {} {scope} = {fx}", c.name, kind.name())));
    }
    Ok(out)
}

/// `lookup(Sizes, D, DN)`.
pub fn formula(t: &Table, col: &str, mode: Mode, keys: &[String]) -> String {
    format!("{}({}, {col}, {})", mode.func(), t.name, keys.join(", "))
}

impl Table {
    /// Cells of one row for an edit form.
    pub fn row(&self, row: usize) -> Vec<String> {
        self.row_texts(row)
    }
}
