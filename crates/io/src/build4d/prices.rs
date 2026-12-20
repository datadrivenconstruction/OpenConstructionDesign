// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Price lists from CSV or XLSX: one row per item with code, name, unit and rate, optional
//! currency and region. Columns are found by their header (English, German, Spanish, French
//! words); the separator of a CSV is the one most used in its header line. Numbers accept a
//! decimal comma and thousands separators. A row that cannot be read is listed in `skipped`
//! with its reason, never dropped silently.

use std::io::Cursor;

#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub code: String,
    pub name: String,
    /// Normalised unit: `m2`, `m3`, `m`, `pcs`, `kg`, `t`, `h`, `ls` (lump sum).
    pub unit: String,
    pub rate: f64,
    /// ISO code from the row, else from the list; may be empty.
    pub currency: String,
    pub region: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    /// 1-based row in the source, header included.
    pub row: usize,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PriceList {
    pub items: Vec<Price>,
    pub skipped: Vec<Skipped>,
}

impl PriceList {
    pub fn find(&self, code: &str) -> Option<&Price> {
        let c = code.trim();
        self.items.iter().find(|p| p.code.eq_ignore_ascii_case(c))
    }
}

/// Unit text to its normal form; `None` when unknown.
pub fn normalize_unit(u: &str) -> Option<&'static str> {
    let k: String = u.trim().to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '.').collect();
    Some(match k.as_str() {
        "m2" | "m²" | "sqm" | "qm" | "sq.m" => "m2",
        "m3" | "m³" | "cum" | "cbm" | "cu.m" => "m3",
        "m" | "lm" | "rm" | "lfm" | "ml" => "m",
        "pcs" | "pc" | "ea" | "each" | "nr" | "no" | "stk" | "st" | "ud" | "u" | "pce" | "pièce" | "piece" => "pcs",
        "kg" => "kg",
        "t" | "to" | "tonne" | "ton" => "t",
        "h" | "hr" | "std" | "hour" => "h",
        "ls" | "psch" | "pa" | "lumpsum" | "forfait" => "ls",
        _ => return None,
    })
}

/// A number with a decimal point or comma and optional thousands separators
/// (`1,234.50`, `1.234,50`, `1 234,5`, `12,5`).
pub fn parse_number(s: &str) -> Option<f64> {
    let t: String = s.trim().chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}' && *c != '\'').collect();
    if t.is_empty() {
        return None;
    }
    let (dot, comma) = (t.rfind('.'), t.rfind(','));
    let norm = match (dot, comma) {
        (Some(d), Some(c)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        (None, Some(c)) if t.matches(',').count() == 1 && t.len() - c - 1 != 3 => t.replace(',', "."),
        (None, Some(_)) if t.matches(',').count() > 1 => t.replace(',', ""),
        // one comma and exactly three digits after it: a decimal comma is far more common in
        // price lists than a thousands comma without decimals, but `1,000` is ambiguous
        (None, Some(_)) => t.replace(',', "."),
        _ => t,
    };
    norm.parse::<f64>().ok().filter(|x| x.is_finite())
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Code,
    Name,
    Unit,
    Rate,
    Currency,
    Region,
}

fn col_of(h: &str) -> Option<Col> {
    let k = h.trim().to_lowercase();
    let k = k.trim_matches(|c: char| !c.is_alphanumeric());
    Some(match k {
        "code" | "item" | "item code" | "position" | "pos" | "nr" | "no" | "id" | "código" | "codigo" | "artikel" | "artikelnummer" | "référence" | "reference" => Col::Code,
        "name" | "description" | "desc" | "text" | "bezeichnung" | "beschreibung" | "kurztext" | "descripción" | "descripcion" | "nombre" | "désignation" | "designation" | "libellé" => Col::Name,
        "unit" | "uom" | "einheit" | "me" | "unidad" | "ud" | "unité" | "unite" => Col::Unit,
        "rate" | "price" | "unit price" | "unit rate" | "cost" | "preis" | "einheitspreis" | "ep" | "precio" | "precio unitario" | "prix" | "prix unitaire" => Col::Rate,
        "currency" | "cur" | "währung" | "waehrung" | "moneda" | "devise" => Col::Currency,
        "region" | "country" | "land" | "región" | "país" | "pays" => Col::Region,
        _ => return None,
    })
}

/// Price list from rows of cell text; the first row with a code, unit and rate column is the
/// header. `currency` and `region` fill rows that have none.
pub fn price_list_from_rows(rows: &[Vec<String>], currency: &str, region: &str) -> Result<PriceList, String> {
    let mut head: Option<(usize, Vec<Option<Col>>)> = None;
    for (i, r) in rows.iter().enumerate().take(20) {
        let cols: Vec<Option<Col>> = r.iter().map(|h| col_of(h)).collect();
        let has = |c: Col| cols.contains(&Some(c));
        if has(Col::Code) && has(Col::Unit) && has(Col::Rate) {
            head = Some((i, cols));
            break;
        }
    }
    let Some((hi, cols)) = head else {
        return Err("no header with code, unit and rate columns in the first 20 rows".into());
    };
    let at = |r: &Vec<String>, c: Col| -> String {
        cols.iter().position(|x| *x == Some(c)).and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default()
    };
    let mut list = PriceList::default();
    for (i, r) in rows.iter().enumerate().skip(hi + 1) {
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let row = i + 1;
        let code = at(r, Col::Code);
        if code.is_empty() {
            list.skipped.push(Skipped { row, reason: "no code".into() });
            continue;
        }
        let unit_text = at(r, Col::Unit);
        let Some(unit) = normalize_unit(&unit_text) else {
            list.skipped.push(Skipped { row, reason: format!("unknown unit \"{unit_text}\"") });
            continue;
        };
        let rate_text = at(r, Col::Rate);
        let Some(rate) = parse_number(&rate_text) else {
            list.skipped.push(Skipped { row, reason: format!("rate \"{rate_text}\" is not a number") });
            continue;
        };
        if rate < 0.0 {
            list.skipped.push(Skipped { row, reason: format!("negative rate {rate}") });
            continue;
        }
        let cur = at(r, Col::Currency);
        let reg = at(r, Col::Region);
        list.items.push(Price {
            code,
            name: at(r, Col::Name),
            unit: unit.to_string(),
            rate,
            currency: if cur.is_empty() { currency.trim().to_uppercase() } else { cur.to_uppercase() },
            region: if reg.is_empty() { region.trim().to_string() } else { reg },
        });
    }
    Ok(list)
}

fn split_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first = text.lines().next().unwrap_or("");
    let sep = [';', ',', '\t'].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap_or(',');
    let mut rows = vec![];
    let mut row: Vec<String> = vec![];
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            quoted = true;
        } else if c == sep {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

pub fn read_price_csv(text: &str, currency: &str, region: &str) -> Result<PriceList, String> {
    price_list_from_rows(&split_csv(text), currency, region)
}

/// First sheet of an XLSX workbook.
pub fn read_price_xlsx(bytes: &[u8], currency: &str, region: &str) -> Result<PriceList, String> {
    use calamine::{Data, Reader, Xlsx};
    let mut wb: Xlsx<_> = Xlsx::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let name = wb.sheet_names().first().cloned().ok_or("workbook has no sheet")?;
    let range = wb.worksheet_range(&name).map_err(|e| e.to_string())?;
    let rows: Vec<Vec<String>> = range
        .rows()
        .map(|r| {
            r.iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    Data::Float(f) => f.to_string(),
                    Data::Int(i) => i.to_string(),
                    other => other.to_string(),
                })
                .collect()
        })
        .collect();
    price_list_from_rows(&rows, currency, region)
}
