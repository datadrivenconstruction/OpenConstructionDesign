// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `elements.parquet` of a revision package (contract `ddc-elements/1`).
//!
//! `rows` reads one row per element out of the model (quantities from the same `*_qty` tables
//! the schedules and the xlsx export read), `writer` puts rows into a Parquet file and reads
//! them back. Geometry columns (bounding box, geometry hash) come from the caller, which owns
//! the meshes; elements without a mesh get a box derived from the model where it has one.
//!
//! Layered elements (walls, slabs, roofs, ceilings) also carry one row per material layer, see
//! `layers` (format `ddc-element-layers/4`). The rows ride in `props` as `DDC_Layers`, so the columns of
//! `ddc-elements/1` stay as the contract lists them. No price, cost item or rate is written: the
//! ERP chooses works and prices.

mod extra;
mod facts;
mod measure;
mod qto_class;
mod rows;
// only the Parquet file itself needs the codec; the rows are read in every build
#[cfg(feature = "link")]
mod writer;

#[cfg(all(test, feature = "link"))]
mod erp_gap_tests;
#[cfg(all(test, feature = "link"))]
mod erp_roof_tests;
#[cfg(all(test, feature = "link"))]
mod extra_tests;
#[cfg(all(test, feature = "link"))]
mod facts_tests;
#[cfg(all(test, feature = "link"))]
mod qty_tests;
#[cfg(all(test, feature = "link"))]
mod tests;

pub use crate::takeoff::{
    collect_layers, layer_function, layers_json, quantity_for_unit, CostItem, CostMatch, CostSuggestion, CostTable, LayerRow, MatchBy,
    LAYERS_FORMAT, LAYERS_PROP,
};
pub use measure::{measure_body, MeasureMap, Shell};
pub use qto_class::{codes as class_codes, qto_by_class, qto_json, QtoByClass, QtoLine, KINDS as QTO_KINDS};
pub use rows::{
    collect, collect_with, glb_box, missing_reason, short_hash, slug, Collected, Geo, GeoMap, GEOMETRY_NONE, LAYER_WHY_PREFIX, QTY_REASON_PREFIX,
};
#[cfg(feature = "link")]
pub use writer::{read_parquet, write_parquet, COLUMNS, ROW_GROUP_MAX};
#[cfg(all(test, feature = "link"))]
use writer::write_parquet_with;

/// One row of `elements.parquet`. `key` is written to `id`, `stable_id` and `element_key`.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementRow {
    pub key: String,
    pub element_type: String,
    pub ifc_class: String,
    pub type_key: String,
    pub name: String,
    pub storey: Option<String>,
    pub space: Option<String>,
    pub discipline: String,
    pub material: Option<String>,
    pub phase: Option<String>,
    /// IfcSpace only (DIN 277 style use); `None` where the model does not record the use.
    pub space_usage: Option<String>,
    pub geometry_hash: String,
    pub length_m: Option<f64>,
    pub area_m2: Option<f64>,
    pub area_gross_m2: Option<f64>,
    pub volume_m3: Option<f64>,
    pub volume_gross_m3: Option<f64>,
    pub weight_kg: Option<f64>,
    pub count: Option<i64>,
    /// min x, y, z, max x, y, z in GLB space (Y-up, metres).
    pub bbox: [f64; 6],
    /// JSON object text of the remaining parameters.
    pub props: Option<String>,
}

/// What a writer or collector noticed and repaired or refused to guess; never silent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub key: String,
    pub field: &'static str,
    pub what: String,
}

/// The key grammar of the contract (`^[A-Za-z0-9_$][A-Za-z0-9._#/:$-]*$`, at most 255 characters).
pub fn key_ok(k: &str) -> bool {
    let mut c = k.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric() || f == '_' || f == '$')
        && c.all(|x| x.is_ascii_alphanumeric() || "._#/:-$".contains(x))
        && k.len() <= 255
}
