// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Site context: neighbouring buildings, parcels, roads and other features read from GeoJSON
//! (footprints with a height property, polygons, lines, points) and CityJSON 1.1 / 2.0
//! (LOD1 and LOD2 solids and surfaces), moved into the project coordinate system.
//!
//! `parse_geojson` and `parse_cityjson` give items in the coordinates of the file; `import`
//! brings them to the project (coordinate system conversion, base point, rotation to true
//! north, ground height) and prepares one layer for the model. `body` builds the closed mesh of
//! an item for 3D and for shadows (`sun`).

mod cityjson;
pub mod crs;
mod geojson;
pub mod geodesy;
pub mod grid;
pub mod import;
mod mesh;
mod metrics;
pub mod national;
pub mod sun;
pub mod vgrid;
pub mod web;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod web_tests;
#[cfg(test)]
mod grid_tests;
#[cfg(test)]
mod national_tests;
#[cfg(test)]
mod grid_tiff_tests;
#[cfg(test)]
mod crs_catalog_tests;

pub use cityjson::parse_cityjson;
pub use geojson::parse_geojson;
pub use metrics::{distance_to_ring, point_in_ring};
pub use mesh::{body, extrude, ring_area, ring_perimeter, triangulate_face};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a feature is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Building,
    Parcel,
    Road,
    Water,
    Green,
    #[default]
    Other,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Building, Kind::Parcel, Kind::Road, Kind::Water, Kind::Green, Kind::Other];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Building => "building",
            Kind::Parcel => "parcel",
            Kind::Road => "road",
            Kind::Water => "water",
            Kind::Green => "green",
            Kind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        let s = s.trim().to_ascii_lowercase();
        Kind::ALL.into_iter().find(|k| k.key() == s || format!("{}s", k.key()) == s)
    }
}

/// A closed triangle mesh of a solid, or the triangles of a surface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshData {
    pub p: Vec<[f64; 3]>,
    pub t: Vec<[u32; 3]>,
}

/// One feature. Coordinates are x, y, z in metres.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub id: String,
    /// Level of detail of the shape: 0 footprint, 1 extruded footprint, 2 roof shape or more.
    #[serde(default)]
    pub lod: f64,
    /// Height above the base, m; 0 when the file gives none.
    #[serde(default)]
    pub height: f64,
    /// A polygon: the outer ring, then holes; a line: one open path; a point: one ring of one point.
    #[serde(default)]
    pub rings: Vec<Vec<[f64; 3]>>,
    /// The rings are closed polygons.
    #[serde(default)]
    pub closed: bool,
    /// The exact body when the file has one (CityJSON); otherwise the footprint is extruded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<MeshData>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, String>,
}

/// The stored text of a layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub items: Vec<Item>,
}

impl Layer {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"items\":[]}".into())
    }

    pub fn from_json(s: &str) -> Result<Layer, String> {
        serde_json::from_str(s).map_err(|e| format!("site layer: {e}"))
    }
}

/// Source format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    GeoJson,
    CityJson,
}

impl Format {
    pub fn key(self) -> &'static str {
        match self {
            Format::GeoJson => "geojson",
            Format::CityJson => "cityjson",
        }
    }
}

/// What a file gave, in the coordinates of the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub items: Vec<Item>,
    /// `AUTHORITY:CODE` or the text the file names its system by; None when it names none.
    pub crs: Option<String>,
    /// Features that could not be read (no geometry, bad numbers).
    pub skipped: usize,
    pub notes: Vec<String>,
}

/// The format of a file by its content: a CityJSON document or GeoJSON.
pub fn detect(bytes: &[u8]) -> Option<Format> {
    let v: serde_json::Value = serde_json::from_slice(strip_bom(bytes)).ok()?;
    match v.get("type")?.as_str()? {
        "CityJSON" => Some(Format::CityJson),
        "FeatureCollection" | "Feature" | "Point" | "MultiPoint" | "LineString" | "MultiLineString" | "Polygon"
        | "MultiPolygon" | "GeometryCollection" => Some(Format::GeoJson),
        _ => None,
    }
}

pub(crate) fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

/// Extensions the site import offers (besides the terrain ones).
pub const EXTENSIONS: [&str; 2] = ["geojson", "json"];

/// True when the file name looks like a site context file (`.geojson`, `.city.json`, `.json`).
pub fn is_site_file_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".geojson") || n.ends_with(".json") || n.ends_with(".city.json")
}
