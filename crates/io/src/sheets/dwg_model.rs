// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model's sheets as one DWG file: the one path of `ddc open --export dwg`, File > Export,
//! the sheets window and the assistant's `export_dwg`. Words and schedules are the caller's
//! (the document language), never the interface language, so every door writes the same bytes
//! for the same model. The work is stepwise (one sheet per call) so a window can show phase and
//! count and stop between two sheets.

use std::collections::HashMap;
use std::sync::OnceLock;

use ddc_model::{Model, SheetDef};

use super::{print_composed, Ctx, LengthUnits, SheetDrawing, SheetRefs, Table};
use crate::dwg::DwgWriteReport;

/// Why a model cannot be exported as sheets.
pub const NO_SHEET: &str = "the model has no sheet to write as DWG";

/// Starts a note about something a written sheet leaves empty or unresolved.
pub const INCOMPLETE: &str = "incomplete: ";

/// The finished file and what the export has to say about it.
pub struct DwgFile {
    pub bytes: Vec<u8>,
    pub report: DwgWriteReport,
    pub sheets: usize,
    /// Compose warnings (prefixed with the sheet number), then the writer's log.
    pub notes: Vec<String>,
}

/// English labels the editor's catalog gives a sheet (no UI crate in the batch tool).
fn english(key: &str) -> String {
    static CAT: OnceLock<Vec<serde_json::Value>> = OnceLock::new();
    let cat = CAT.get_or_init(|| {
        [
            include_str!("../../../ui/data/i18n/en/sheets_issue.json"),
            include_str!("../../../ui/data/i18n/en/dset.json"),
            include_str!("../../../ui/data/i18n/en/dwg_layers.json"),
        ]
        .iter()
        .filter_map(|t| serde_json::from_str(t).ok())
        .collect()
    });
    cat.iter()
        .find_map(|c| c.get(key).and_then(|v| v.as_str()))
        .unwrap_or(key)
        .to_string()
}

/// Message when reference drawings are switched on for the sheets: files written without the
/// window do not show them.
pub fn drawings_left_out(m: &Model) -> Option<String> {
    let names = m.underlays_on_sheets().ok().filter(|n| !n.is_empty())?;
    let more = if names.len() > 5 { ", ..." } else { "" };
    let first: Vec<&str> = names.iter().take(5).map(String::as_str).collect();
    Some(format!("reference drawings are not written here, print the sheets from the program: {}{more}", first.join(", ")))
}

/// Names of the linked models switched on in the project: sheets do not show them, and the
/// writer has no external references.
fn links_left_out(m: &Model) -> Option<String> {
    let names: Vec<String> = m.links().ok()?.into_iter().filter(|l| l.visible).map(|l| l.name).collect();
    let more = if names.len() > 5 { ", ..." } else { "" };
    (!names.is_empty()).then(|| format!("{}{more}", names[..names.len().min(5)].join(", ")))
}

/// The sheet words of a language.
pub type Words = Box<dyn Fn(&str) -> String + Send>;

/// Sheets composed one by one, then written as one file.
pub struct DwgBuild {
    words: Option<Words>,
    tables: HashMap<String, Table>,
    sheets: Vec<(i64, SheetDef)>,
    refs: SheetRefs,
    done: Vec<(SheetDef, SheetDrawing)>,
    notes: Vec<String>,
    units: LengthUnits,
    layers: Option<super::LayerTable>,
    /// The project's layer table cannot be read: the program's own layers are used.
    layers_lost: bool,
    links: Option<String>,
}

impl DwgBuild {
    /// `sheets` in the order they are written; at least one.
    pub fn new(m: &Model, sheets: Vec<(i64, SheetDef)>) -> Result<DwgBuild, String> {
        if sheets.is_empty() {
            return Err(NO_SHEET.into());
        }
        let refs = SheetRefs::load(m).map_err(|e| e.to_string())?;
        let layers = super::dwg_layers(m);
        Ok(DwgBuild { links: links_left_out(m), words: None, tables: HashMap::new(), sheets, refs, done: vec![], notes: drawings_left_out(m).into_iter().collect(), units: LengthUnits::Metric, layers_lost: layers.is_err(), layers: layers.ok().flatten() })
    }

    /// Dimension captions and level marks in these units (default metric).
    pub fn in_units(mut self, units: LengthUnits) -> DwgBuild {
        self.units = units;
        self
    }

    /// The words and schedule tables the sheets print (default: English words, no tables).
    pub fn in_words(mut self, words: Words, tables: HashMap<String, Table>) -> DwgBuild {
        self.words = Some(words);
        self.tables = tables;
        self
    }

    pub fn total(&self) -> usize {
        self.sheets.len()
    }

    /// Sheets composed so far.
    pub fn composed(&self) -> usize {
        self.done.len()
    }

    /// `<number> <name>` of the sheet the next step composes.
    pub fn next_label(&self) -> Option<String> {
        self.sheets.get(self.done.len()).map(|(_, d)| format!("{} {}", d.number, d.name).trim().to_string())
    }

    /// Composes the next sheet; true when none is left.
    pub fn step(&mut self, m: &Model) -> Result<bool, String> {
        let i = self.done.len();
        let Some((id, def)) = self.sheets.get(i) else {
            return Ok(true);
        };
        let tables = |k: &str| self.tables.get(&crate::words::sheet_table_key(k)).cloned();
        let text = |k: &str| self.words.as_ref().map_or_else(|| english(k), |w| w(k));
        let ctx = Ctx {
            units: self.units,
            schedules: &tables,
            index: Some((i + 1, self.sheets.len())),
            paper: None,
            text: &text,
            refs: Some(&self.refs),
        };
        let sorted = self.layers.as_ref().is_some_and(super::LayerTable::sorts_categories);
        let c = super::dwg_layers::by_category(sorted, || print_composed(m, *id, &ctx)).map_err(|e| format!("{}: {e}", def.number))?;
        self.notes.extend(c.warnings.iter().map(|w| format!("{}: {w}", def.number)));
        let note = |(i, w): (usize, &String)| format!("{}{}: {w}", if i < c.blank { "" } else { INCOMPLETE }, def.number);
        self.notes.extend(c.unfilled.iter().enumerate().map(note));
        self.done.push((def.clone(), c.drawing));
        Ok(self.done.len() == self.sheets.len())
    }

    /// The sheets composed so far, as they are written.
    pub fn drawings(&self) -> impl Iterator<Item = &super::SheetDrawing> {
        self.done.iter().map(|d| &d.1)
    }

    /// Writes the composed sheets; all of them must be composed.
    pub fn finish(self) -> Result<DwgFile, String> {
        if self.done.len() != self.sheets.len() {
            return Err("the sheets are not all composed".into());
        }
        let list: Vec<_> = self.done.iter().map(|(d, s)| (d.number.as_str(), d.name.as_str(), s)).collect();
        let (bytes, report, log) = super::to_dwg_on(&list, self.layers.as_ref())?;
        let mut notes = vec![];
        let say = |k: &str| self.words.as_ref().map(|w| w(k)).filter(|t| t != k).unwrap_or_else(|| english(k));
        // first: the window shows the first note
        if self.layers_lost {
            notes.push(say("dwg_layers.unreadable"));
        }
        if let Some(names) = &self.links {
            notes.push(say("dwg_layers.links_left").replace("{names}", names));
        }
        notes.extend(self.notes);
        notes.extend(log);
        Ok(DwgFile { bytes, report, sheets: self.done.len(), notes })
    }
}

/// The sheets of `m` named by `sheets` as one DWG, start to end.
pub fn model_to_dwg(m: &Model, sheets: Vec<(i64, SheetDef)>) -> Result<DwgFile, String> {
    model_to_dwg_in(m, sheets, LengthUnits::Metric)
}

/// [`model_to_dwg`] with the captions in `units`.
pub fn model_to_dwg_in(m: &Model, sheets: Vec<(i64, SheetDef)>, units: LengthUnits) -> Result<DwgFile, String> {
    let mut b = DwgBuild::new(m, sheets)?.in_units(units);
    while !b.step(m)? {}
    b.finish()
}
