// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The office's own layers for the DWG export: name, colour and line weight for each part of a
//! drawing ([`LAYERS`]), kept in the project (`prop` kind `dwg_layers`, ref 0) and shared as a
//! small JSON file. A category of elements, cut or in view, can have a layer of its own.
//! A project without a table writes the program's own layers.

use std::borrow::Cow;
use std::cell::Cell;

use ddc_model::{drawq::Band, Model, ViewPrim};
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};

use super::{Mark, SheetError, BEYOND, CUT, HATCH, LAYERS, LAYOUT_FORBIDDEN, OPEN, PROJ, UNBUILT};
use crate::dxf::{self, Entity, Pair};

const KIND: &str = "dwg_layers";
const KEY: &str = "table";
const FORMAT: &str = "ocd.dwg_layers";
/// A table without categories is written as version 1.
const VERSION: u64 = 2;
/// Element categories (keys of [`ddc_model::GFX_CATEGORIES`]) and the layer names of the ready table.
pub const LAYER_CATS: [(&str, &str); 23] = [
    ("wall", "Walls"),
    ("door", "Doors"),
    ("window", "Windows"),
    ("curtain_wall", "Curtain-walls"),
    ("slab", "Floors"),
    ("col", "Columns"),
    ("beam", "Beams"),
    ("roof", "Roofs"),
    ("ceiling", "Ceilings"),
    ("stair", "Stairs"),
    ("railing", "Railings"),
    ("mep_run", "Services"),
    ("comp", "Components"),
    ("mass", "Masses"),
    ("solid", "Solids"),
    ("iso_footing", "Pad-footings"),
    ("strip_footing", "Strip-footings"),
    ("raft", "Rafts"),
    ("brace", "Braces"),
    ("truss", "Trusses"),
    ("toposolid", "Terrain"),
    ("elec_circuit", "Circuits"),
    ("elec_cable", "Cables"),
];
/// Joins a part and the category row in the layer names of a document before [`LayerTable::apply`].
const ROW_MARK: char = '@';
/// A layer file larger than this is not one.
pub const LAYER_FILE_MAX: usize = 64 * 1024;
pub const LAYER_NAME_MAX: usize = 64;
/// Largest line weight of the format, mm.
pub const LAYER_WEIGHT_MAX: f64 = 2.11;

#[derive(Clone, Debug, PartialEq)]
pub struct LayerRow {
    pub name: String,
    /// CAD colour index 1 to 255; 0: as drawn.
    pub color: u8,
    /// Line weight, mm; 0: each line keeps the weight of its pen.
    pub weight: f64,
}

impl LayerRow {
    fn new(name: String, color: u8, weight: f64) -> Self {
        Self { name, color, weight }
    }

    /// A category row nobody filled in.
    fn unset(&self) -> bool {
        self.name.trim().is_empty() && self.color == 0 && self.weight == 0.0
    }
}

/// `rows`: one for each of [`LAYERS`], in that order. `cats`: one for each [`layer_cat`]; one
/// without a name leaves its elements on the layer of the drawing part.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerTable {
    pub rows: Vec<LayerRow>,
    pub cats: Vec<LayerRow>,
}

fn cat_rows() -> impl Iterator<Item = (&'static str, bool, &'static str)> {
    // a plan and an elevation show doors and windows in view only
    LAYER_CATS.iter().flat_map(|(k, n)| [true, false].map(|cut| (*k, cut, *n))).filter(|(k, cut, _)| !(*cut && ["door", "window"].contains(k)))
}

/// Category and "is cut" of row `k` of [`LayerTable::cats`].
pub fn layer_cat(k: usize) -> Option<(&'static str, bool)> {
    cat_rows().nth(k).map(|(c, cut, _)| (c, cut))
}

fn side(cut: bool) -> &'static str {
    if cut { "cut" } else { "view" }
}

/// English name of a row: the parts first, then the categories.
fn row_name(i: usize) -> String {
    let cat = |k| layer_cat(k).map(|(c, cut)| format!("{c} ({})", side(cut)));
    LAYERS.get(i).map(|l| l.to_string()).or_else(|| cat(i.checked_sub(LAYERS.len())?)).unwrap_or_else(|| "?".into())
}

thread_local! {
    static BY_CATEGORY: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with the marks it composes sorted by category when `on`; only the DWG export asks.
pub(super) fn by_category<T>(on: bool, f: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            BY_CATEGORY.with(|b| b.set(self.0));
        }
    }
    let _back = Back(BY_CATEGORY.with(|b| b.replace(on)));
    f()
}

/// Adds the category row of `p` to the layer of its marks; hatching stays hatching.
pub(super) fn sort_out(marks: &mut [(Option<usize>, Mark)], p: &ViewPrim) {
    if !BY_CATEGORY.with(Cell::get) {
        return;
    }
    let Some((cat, band)) = super::view_style::prim_class(p) else { return };
    let cut = matches!(band, Band::Cut);
    let Some(row) = cat_rows().position(|(c, k, _)| c == cat && k == cut) else { return };
    for (_, m) in marks {
        let (Mark::Line { layer, .. } | Mark::Text { layer, .. } | Mark::Arc { layer, .. } | Mark::Fill { layer, .. }) = m;
        if [CUT, OPEN, PROJ, BEYOND].contains(layer) {
            *layer += LAYERS.len() * (row + 1);
        }
    }
}

/// The place in [`LAYERS`] of a mark's layer, with or without a category.
pub(super) fn part_of(layer: usize) -> usize {
    layer % LAYERS.len()
}

/// The layer name of a mark in a document: the part, and the category row when it has one.
pub(super) fn layer_key(layer: usize) -> Cow<'static, str> {
    let part = LAYERS[part_of(layer)];
    match layer / LAYERS.len() {
        0 => Cow::Borrowed(part),
        k => Cow::Owned(format!("{part}{ROW_MARK}{}", k - 1)),
    }
}

impl Default for LayerTable {
    fn default() -> Self {
        Self { rows: LAYERS.iter().map(|n| LayerRow { name: (*n).into(), color: 0, weight: 0.0 }).collect(), cats: cat_rows().map(|_| LayerRow::new(String::new(), 0, 0.0)).collect() }
    }
}

/// Row numbers count from 0, the parts first, then the categories.
#[derive(Clone, Debug, PartialEq)]
pub enum LayerIssue {
    Name(usize),
    Weight(usize),
    /// Two rows share a layer but not its colour or weight.
    Same(usize, usize),
}

impl LayerIssue {
    pub fn row(&self) -> usize {
        match self {
            LayerIssue::Name(r) | LayerIssue::Weight(r) | LayerIssue::Same(r, _) => *r,
        }
    }
}

impl std::fmt::Display for LayerIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let part = |r: &usize| row_name(*r);
        match self {
            LayerIssue::Name(r) => write!(f, "{}: name empty, longer than {LAYER_NAME_MAX} or with a character CAD refuses", part(r)),
            LayerIssue::Weight(r) => write!(f, "{}: weight outside 0..{LAYER_WEIGHT_MAX} mm", part(r)),
            LayerIssue::Same(r, o) => write!(f, "{} and {}: one layer name, but another colour or weight", part(o), part(r)),
        }
    }
}

/// Why a layer file, or the table a project keeps, gives no table.
#[derive(Clone, Debug, PartialEq)]
pub enum LayerFileError {
    /// Larger than [`LAYER_FILE_MAX`].
    Size,
    Format,
    /// The version the file states.
    Version(String),
    /// Row from 1 and the unknown part it names.
    Part(usize, String),
    /// The name, colour or weight of this part is missing or of a wrong kind.
    Value(usize),
    Row(LayerIssue),
    /// The project itself could not be read.
    Project(String),
}

impl std::fmt::Display for LayerFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LayerFileError::Size => write!(f, "layer file larger than {LAYER_FILE_MAX} bytes"),
            LayerFileError::Format => write!(f, "not a layer file (format {FORMAT})"),
            LayerFileError::Version(v) => write!(f, "layer file version {v}; this program reads versions up to {VERSION}"),
            LayerFileError::Part(r, p) => write!(f, "row {r}: unknown part '{p}'; allowed: {}", LAYERS.join(", ")),
            LayerFileError::Value(k) => write!(f, "{}: name, colour or weight cannot be read", row_name(*k)),
            LayerFileError::Row(i) => write!(f, "{i}"),
            LayerFileError::Project(e) => f.write_str(e),
        }
    }
}

impl LayerTable {
    /// Ready table: a layer and a colour for each category, cut and in view apart.
    pub fn by_category() -> LayerTable {
        let color = |c: &str| LAYER_CATS.iter().position(|(k, _)| *k == c).map_or(0, |i| 10 * (i as u8 + 1));
        let cats = cat_rows().map(|(c, cut, name)| LayerRow::new(format!("{name}-{}", if cut { "Cut" } else { "View" }), color(c), 0.0));
        LayerTable { cats: cats.collect(), ..Default::default() }
    }

    /// Ready table: three layers by line weight.
    pub fn by_weight() -> LayerTable {
        let row = |l: &&str| match *l {
            "Frame" | "Cut" => ("Heavy", 0.5),
            "Openings" | "Projection" | "Titles" | "Stamp" => ("Medium", 0.25),
            l if l == LAYERS[UNBUILT] => (LAYERS[UNBUILT], 0.0),
            _ => ("Thin", 0.13),
        };
        LayerTable { rows: LAYERS.iter().map(row).map(|(n, w)| LayerRow::new(n.into(), 0, w)).collect(), ..Default::default() }
    }

    /// Whether a category has a layer of its own.
    pub fn sorts_categories(&self) -> bool {
        self.cats.iter().any(|r| !r.name.trim().is_empty())
    }

    /// The row of `i`, counted as in [`LayerIssue`].
    fn row(&self, i: usize) -> Option<&LayerRow> {
        self.rows.iter().chain(&self.cats).nth(i)
    }

    /// Row and drawing part for a name of [`layer_key`]; a category without a layer gives its part's.
    fn find(&self, key: &str) -> Option<(&LayerRow, usize)> {
        let (part, cat) = key.split_once(ROW_MARK).map_or((key, None), |(p, k)| (p, k.parse::<usize>().ok()));
        let i = LAYERS.iter().position(|l| *l == part)?;
        let own = cat.and_then(|k| self.cats.get(k)).filter(|r| !r.name.trim().is_empty());
        Some((own.or_else(|| self.rows.get(i))?, i))
    }

    pub fn issues(&self) -> Vec<LayerIssue> {
        let mut out = vec![];
        for (i, r) in self.rows.iter().chain(&self.cats).enumerate() {
            if i >= self.rows.len() && r.unset() {
                continue;
            }
            let n = r.name.trim();
            let bad = |c: char| LAYOUT_FORBIDDEN.contains(&c) || c.is_control();
            if n.is_empty() || n.chars().count() > LAYER_NAME_MAX || n.contains(bad) {
                out.push(LayerIssue::Name(i));
            }
            if !(0.0..=LAYER_WEIGHT_MAX).contains(&r.weight) {
                out.push(LayerIssue::Weight(i));
            }
            let same = |o: &LayerRow| !n.is_empty() && o.name.trim().to_lowercase() == n.to_lowercase();
            if let Some(o) = self.rows.iter().chain(&self.cats).take(i).position(same) {
                if self.row(o).is_some_and(|q| (q.color, q.weight) != (r.color, r.weight)) {
                    out.push(LayerIssue::Same(i, o));
                }
            }
        }
        out
    }

    /// Text of a layer file; the project keeps the same text.
    pub fn to_text(&self) -> String {
        let row = |(p, r): (&&str, &LayerRow)| json!({ "part": p, "name": r.name.trim(), "color": r.color, "weight": r.weight });
        // versions without the last part refuse a table that names it in `rows`; they pass over `more`
        let rows: Vec<Value> = LAYERS.iter().zip(&self.rows).take(UNBUILT).map(row).collect();
        let changed = |(p, r): &(&&str, &LayerRow)| **r != LayerRow::new(p.to_string(), 0, 0.0);
        let more: Vec<Value> = LAYERS.iter().zip(&self.rows).skip(UNBUILT).filter(changed).map(row).collect();
        let cats: Vec<Value> = cat_rows()
            .zip(&self.cats)
            .filter(|(_, r)| !r.unset())
            .map(|((c, cut, _), r)| json!({ "category": c, "part": side(cut), "name": r.name.trim(), "color": r.color, "weight": r.weight }))
            .collect();
        let mut v = json!({ "format": FORMAT, "version": 1, "rows": rows });
        if !cats.is_empty() {
            v["version"] = json!(VERSION);
            v["categories"] = json!(cats);
        }
        if !more.is_empty() {
            v["more"] = json!(more);
        }
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    /// A table from a layer file; parts the file leaves out keep the program's own layer.
    pub fn from_text(text: &str) -> Result<LayerTable, LayerFileError> {
        use LayerFileError as E;
        if text.len() > LAYER_FILE_MAX {
            return Err(E::Size);
        }
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| E::Format)?;
        if v["format"].as_str() != Some(FORMAT) {
            return Err(E::Format);
        }
        if !v["version"].as_u64().is_some_and(|n| (1..=VERSION).contains(&n)) {
            return Err(E::Version(v["version"].to_string()));
        }
        let read = |r: &Value, k: usize| -> Result<LayerRow, E> {
            let name = r["name"].as_str().ok_or(E::Value(k))?;
            let color = match &r["color"] {
                Value::Null => 0,
                c => c.as_u64().and_then(|c| u8::try_from(c).ok()).ok_or(E::Value(k))?,
            };
            let weight = match &r["weight"] {
                Value::Null => 0.0,
                w => w.as_f64().ok_or(E::Value(k))?,
            };
            Ok(LayerRow::new(name.trim().into(), color, weight))
        };
        let mut t = LayerTable::default();
        let more = v["more"].as_array().into_iter().flatten();
        for (i, r) in v["rows"].as_array().ok_or(E::Format)?.iter().chain(more).enumerate() {
            let part = r["part"].as_str().unwrap_or_default();
            let k = LAYERS.iter().position(|l| *l == part).ok_or_else(|| E::Part(i + 1, part.into()))?;
            t.rows[k] = read(r, k)?;
        }
        let cats: &[Value] = match &v["categories"] {
            Value::Null => &[],
            c => c.as_array().ok_or(E::Format)?,
        };
        for (i, r) in cats.iter().enumerate() {
            let (cat, part) = (r["category"].as_str().unwrap_or_default(), r["part"].as_str().unwrap_or_default());
            let k = cat_rows().position(|(c, cut, _)| c == cat && side(cut) == part).ok_or_else(|| E::Part(i + 1, format!("{cat} ({part})")))?;
            t.cats[k] = read(r, LAYERS.len() + k)?;
        }
        match t.issues().into_iter().next() {
            Some(i) => Err(E::Row(i)),
            None => Ok(t),
        }
    }

    /// Puts what `doc` draws on the table's layers.
    pub(super) fn apply(&self, doc: &mut dxf::DxfDocument) {
        let mut old = std::mem::take(&mut doc.layers);
        if let Some(like) = old.first().cloned() {
            let set = self.cats.iter().enumerate().filter(|(_, r)| !r.name.trim().is_empty());
            old.extend(set.map(|(k, _)| dxf::Layer { name: layer_key(CUT + LAYERS.len() * (k + 1)).into_owned(), ..like.clone() }));
        }
        let mut layers: Vec<dxf::Layer> = vec![];
        for mut l in old {
            if let Some((r, _)) = self.find(&l.name) {
                l.name = r.name.trim().to_string();
                if r.color > 0 {
                    l.color = i32::from(r.color);
                }
                if r.weight > 0.0 {
                    l.extra.push(Pair::new(370, format!("{}", (r.weight * 100.0).round() as i32)));
                }
            }
            if !layers.iter().any(|k| k.name.to_lowercase() == l.name.to_lowercase()) {
                layers.push(l);
            }
        }
        doc.layers = layers;
        for e in doc.entities.iter_mut().chain(doc.blocks.iter_mut().flat_map(|b| &mut b.entities)) {
            let c = match e {
                Entity::Line(x) => &mut x.common,
                Entity::LwPolyline(x) => &mut x.common,
                Entity::Circle(x) => &mut x.common,
                Entity::Arc(x) => &mut x.common,
                Entity::Text(x) => &mut x.common,
                Entity::MText(x) => &mut x.common,
                Entity::Insert(x) => &mut x.common,
                Entity::AttDef(x) => &mut x.common,
                Entity::Unknown(rec) => {
                    let Some(p) = rec.iter_mut().find(|p| p.code == 8) else { continue };
                    let of_part = !p.value.contains(ROW_MARK);
                    let Some((r, i)) = self.find(&p.value) else { continue };
                    p.value = r.name.trim().to_string();
                    // a grey fill takes the colour of its part's layer; on a category layer it
                    // keeps its tone, or the lines of the element would drown in it
                    if r.color > 0 && (of_part || self.rows.get(i).is_some_and(|q| std::ptr::eq(q, r))) {
                        rec.retain(|p| p.code != 420 || !grey(&p.value));
                    }
                    continue;
                }
            };
            let Some((r, i)) = self.find(&c.layer) else { continue };
            c.layer = r.name.trim().to_string();
            // colours a view gives its lines stay; the grey of hatching gives way to the layer's
            if r.color > 0 && i == HATCH && c.true_color.is_none() {
                c.color = None;
            }
            if r.weight > 0.0 {
                c.lineweight = None;
            }
        }
    }
}

/// A 24-bit colour without a hue.
fn grey(rgb: &str) -> bool {
    rgb.trim().parse::<u32>().is_ok_and(|c| (c >> 16) & 255 == (c >> 8) & 255 && (c >> 8) & 255 == c & 255)
}

/// The project's own layer table, if it has one.
pub fn dwg_layers(m: &Model) -> Result<Option<LayerTable>, LayerFileError> {
    let rows = m.props(KIND, 0).map_err(|e| LayerFileError::Project(e.to_string()))?;
    Ok(match rows.into_iter().find(|p| p.0 == KEY) {
        Some((_, Sql::Text(t), _)) => Some(LayerTable::from_text(&t)?),
        _ => None,
    })
}

/// Keeps `t` in the project as one undo step; a table equal to the program's own is removed.
pub fn save_dwg_layers(m: &mut Model, t: &LayerTable) -> Result<(), SheetError> {
    if let Some(i) = t.issues().first() {
        return Err(SheetError(i.to_string()));
    }
    // a table this version cannot read is replaced, not a reason to stop
    let now = dwg_layers(m).ok().map(Option::unwrap_or_default);
    if now.as_ref() == Some(t) {
        return Ok(());
    }
    let text = t.to_text();
    let v = (*t != LayerTable::default()).then_some((Sql::Text(text), ""));
    m.set_prop(KIND, 0, KEY, v).map_err(|e| SheetError(e.to_string()))
}
