// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clipboard: a snapshot of selected elements (rows of all their tables, lookups by name,
//! levels by elevation) and paste with renumbering into the same or another model as one journal entry.
//! Columns come from the schema, so new columns are copied without changes to this file.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{params_from_iter, types::Value, Connection, OptionalExtension};
use serde_json::{json, Value as J};

use crate::annot::{parse_ref, refs_text, DimRef};
use crate::mass::bool_link::GONE;
use crate::mass::{Form, JoinRow};
use crate::ops::{from_json, to_json, Inv, Snapshots};
use crate::{Error, Model};

mod levels;
mod mat;
pub(crate) mod reg;

pub use levels::{NOTHING_PLACED, SAME_LEVEL, SKIP_HEIGHT, SKIP_NO_LEVEL, SKIP_ROOMS};

const MARK: &str = "DDC-CLIP/1\n";
/// A readable first line of the clipboard text: what was copied, before the payload.
const HEAD: &str = "DDC elements: ";
/// Element refs listed in a description before it ends in "...".
const REFS_MAX: usize = 24;
const GHOST_MAX: usize = 20_000;
/// Pairs one join operation writes: each pair costs a boolean of two solids.
pub const JOIN_PAIRS_MAX: usize = 10_000;
/// OS clipboard text longer than this is not parsed: parsing runs on the UI thread.
pub const CLIP_TEXT_MAX: usize = 64 * 1024 * 1024;
/// From this many parents on, one pass over the table is cheaper than a query per parent.
const SCAN_AT: usize = 256;
const LEVEL_TOL: f64 = 1e-3;
const REHOST_DIST: f64 = 0.5;
const IDENT: [[f64; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];

/// Text columns with coordinates or references inside.
#[derive(Clone, Copy, PartialEq)]
enum Tx {
    Slope,
    PairsJson,
    Ring,
    Lines3,
    Points3,
    Sketch,
    Shape,
    DimRefs,
    Hosts,
    Walls,
    Form,
    /// `x,y;x,y`: ramp axis.
    CommaPairs,
    /// Annotation JSON: points under known keys.
    AnnoJson,
    /// JSON of a spline wall axis (control points).
    SplineAxis,
}

/// How a table takes part in the snapshot: parent, levels, lookups, coordinates.
struct Spec {
    t: &'static str,
    id: Option<&'static str>,
    /// (column, table): the row follows its parent; for a missing parent see `place`.
    owns: &'static [(&'static str, &'static str)],
    /// Optional references: a new copy, a live element of the same model, or NULL.
    refs: &'static [(&'static str, &'static str)],
    /// (kind column, reference column): the kind equals the table name unless `kinds` is given.
    poly: Option<(&'static str, &'static str)>,
    /// (kind, table) for `poly`, when kinds are not stored as table names.
    kinds: &'static [(&'static str, &'static str)],
    levels: &'static [&'static str],
    /// Top levels: must stay above the base after the move.
    tops: &'static [&'static str],
    dicts: &'static [(&'static str, &'static str)],
    xy: &'static [(&'static str, &'static str)],
    tx: &'static [(&'static str, Tx)],
    /// Outline vertices: adjacent rows of one parent are joined in the ghost preview.
    chain: bool,
}

const B: Spec = Spec {
    t: "",
    id: None,
    owns: &[],
    refs: &[],
    poly: None,
    kinds: &[],
    levels: &[],
    tops: &[],
    dicts: &[],
    xy: &[],
    tx: &[],
    chain: false,
};
const ID: Option<&str> = Some("id");
const L: &[&str] = &["level"];
const AB: &[(&str, &str)] = &[("ax", "ay"), ("bx", "by")];
const XY: &[(&str, &str)] = &[("x", "y")];

/// Dependency order: parent before child, roof and slab before wall.
const SPECS: &[Spec] = &[
    Spec {
        t: "roof",
        id: ID,
        levels: L,
        dicts: &[("stype", "slab_type")],
        xy: AB,
        ..B
    },
    Spec {
        t: "roof_vertex",
        owns: &[("roof", "roof")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "roof_ext",
        owns: &[("roof", "roof")],
        refs: &[("join_roof", "roof")],
        ..B
    },
    Spec {
        t: "slab",
        id: ID,
        levels: L,
        dicts: &[("stype", "slab_type")],
        tx: &[("slope", Tx::Slope)],
        ..B
    },
    Spec {
        t: "slab_vertex",
        owns: &[("slab", "slab")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "slab_shape",
        owns: &[("slab", "slab")],
        tx: &[("data", Tx::Shape)],
        ..B
    },
    Spec {
        t: "wall",
        id: ID,
        levels: L,
        dicts: &[("wtype", "wall_type")],
        refs: &[("top_roof", "roof")],
        xy: AB,
        ..B
    },
    Spec {
        t: "opening",
        id: ID,
        owns: &[("wall", "wall")],
        ..B
    },
    Spec {
        t: "wall_profile",
        owns: &[("wall", "wall")],
        ..B
    },
    Spec {
        t: "wall_join",
        owns: &[("wall", "wall")],
        ..B
    },
    Spec {
        t: "wall_sweep",
        id: ID,
        owns: &[("wall", "wall")],
        ..B
    },
    Spec {
        t: "wall_stack",
        owns: &[("wall", "wall")],
        dicts: &[("stack", "stack_type")],
        ..B
    },
    Spec {
        t: "wall_attach",
        owns: &[("wall", "wall")],
        refs: &[("slab", "slab")],
        ..B
    },
    Spec {
        t: "wall_attach_level",
        owns: &[("wall", "wall")],
        levels: L,
        ..B
    },
    Spec {
        t: "curtain_wall",
        id: ID,
        levels: L,
        xy: AB,
        ..B
    },
    Spec {
        t: "curtain_panel",
        owns: &[("cw", "curtain_wall")],
        ..B
    },
    Spec {
        t: "curtain_edit",
        owns: &[("cw", "curtain_wall")],
        ..B
    },
    Spec {
        t: "room",
        id: ID,
        levels: L,
        xy: &[("px", "py")],
        tx: &[("outline", Tx::PairsJson)],
        ..B
    },
    Spec {
        t: "room_sep",
        id: ID,
        levels: L,
        xy: AB,
        ..B
    },
    Spec {
        t: "mesh",
        id: ID,
        levels: L,
        ..B
    },
    Spec {
        t: "view_def",
        id: ID,
        xy: AB,
        ..B
    },
    Spec {
        t: "col",
        id: ID,
        levels: L,
        tops: &["top_level"],
        dicts: &[("mtype", "member_type")],
        xy: &[("x", "y"), ("tx", "ty")],
        ..B
    },
    Spec {
        t: "beam",
        id: ID,
        levels: L,
        tops: &["top_level"],
        dicts: &[("mtype", "member_type")],
        xy: AB,
        ..B
    },
    Spec {
        t: "skylight",
        id: ID,
        owns: &[("roof", "roof")],
        xy: XY,
        ..B
    },
    Spec {
        t: "soffit",
        id: ID,
        owns: &[("roof", "roof")],
        ..B
    },
    Spec {
        t: "sweep",
        id: ID,
        levels: L,
        tx: &[("hosts", Tx::Hosts)],
        ..B
    },
    Spec {
        t: "roof_taper",
        id: ID,
        levels: L,
        owns: &[("slab", "slab")],
        tx: &[("ring", Tx::PairsJson)],
        ..B
    },
    Spec {
        t: "roof_drain",
        id: ID,
        owns: &[("taper", "roof_taper")],
        xy: XY,
        ..B
    },
    Spec {
        t: "grid",
        id: ID,
        tops: &["base_level", "top_level"],
        xy: AB,
        ..B
    },
    Spec {
        t: "ref_plane",
        id: ID,
        xy: AB,
        ..B
    },
    Spec {
        t: "shaft",
        id: ID,
        levels: L,
        tops: &["top_level"],
        ..B
    },
    Spec {
        t: "shaft_vertex",
        owns: &[("shaft", "shaft")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "ceiling",
        id: ID,
        levels: L,
        dicts: &[("stype", "slab_type")],
        ..B
    },
    Spec {
        t: "ceiling_vertex",
        owns: &[("ceiling", "ceiling")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "stair",
        id: ID,
        levels: L,
        tops: &["top_level"],
        xy: XY,
        ..B
    },
    Spec {
        t: "railing",
        id: ID,
        levels: L,
        owns: &[("stair", "stair")],
        ..B
    },
    Spec {
        t: "railing_vertex",
        owns: &[("railing", "railing")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "comp",
        id: ID,
        levels: L,
        dicts: &[("ctype", "comp_type")],
        owns: &[
            ("host_wall", "wall"),
            ("host_slab", "slab"),
            ("host_ceiling", "ceiling"),
            ("host_roof", "roof"),
        ],
        ..B
    },
    Spec {
        t: "mep_run",
        id: ID,
        levels: L,
        dicts: &[("system", "mep_system")],
        tx: &[("points", Tx::Points3)],
        ..B
    },
    Spec {
        t: "mass",
        id: ID,
        levels: L,
        tx: &[("form", Tx::Form)],
        ..B
    },
    Spec {
        t: "mass_paint",
        owns: &[("mass", "mass")],
        ..B
    },
    // the result and every part it still has, or the copied result is a plain form
    Spec {
        t: "mass_bool",
        owns: &[("result", "mass"), ("a", "mass"), ("b", "mass")],
        ..B
    },
    Spec {
        t: "mass_host",
        poly: Some(("kind", "ref")),
        levels: L,
        ..B
    },
    Spec {
        t: "solid",
        id: ID,
        levels: L,
        ..B
    },
    Spec {
        t: "solid_host",
        owns: &[("solid", "solid")],
        ..B
    },
    // a railing pasted without its host stays on its path
    Spec {
        t: "railing_host",
        owns: &[("railing", "railing")],
        poly: Some(("host_kind", "host")),
        ..B
    },
    Spec {
        t: "host_opening",
        id: ID,
        poly: Some(("host_kind", "host")),
        ..B
    },
    Spec {
        t: "iso_footing",
        id: ID,
        levels: L,
        owns: &[("col", "col")],
        xy: XY,
        ..B
    },
    Spec {
        t: "strip_footing",
        id: ID,
        levels: L,
        owns: &[("wall", "wall")],
        xy: AB,
        ..B
    },
    Spec {
        t: "raft",
        id: ID,
        levels: L,
        ..B
    },
    Spec {
        t: "raft_vertex",
        owns: &[("raft", "raft")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "brace",
        id: ID,
        levels: L,
        dicts: &[("mtype", "member_type")],
        xy: AB,
        ..B
    },
    Spec {
        t: "truss",
        id: ID,
        levels: L,
        dicts: &[("chord_type", "member_type"), ("web_type", "member_type")],
        xy: AB,
        ..B
    },
    Spec {
        t: "beam_system",
        id: ID,
        levels: L,
        dicts: &[("mtype", "member_type")],
        ..B
    },
    Spec {
        t: "beam_system_vertex",
        owns: &[("sys", "beam_system")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "toposolid",
        id: ID,
        tx: &[("boundary", Tx::Ring), ("breaklines", Tx::Lines3)],
        ..B
    },
    Spec {
        t: "topo_point",
        owns: &[("topo", "toposolid")],
        xy: XY,
        ..B
    },
    Spec {
        t: "topo_region",
        id: ID,
        owns: &[("topo", "toposolid")],
        tx: &[("ring", Tx::Ring)],
        ..B
    },
    Spec {
        t: "topo_pad",
        id: ID,
        owns: &[("topo", "toposolid")],
        tx: &[("outline", Tx::Ring)],
        ..B
    },
    Spec {
        t: "d_line",
        id: ID,
        dicts: &[("layer", "d_layer"), ("block", "d_block")],
        xy: &[("x1", "y1"), ("x2", "y2")],
        ..B
    },
    Spec {
        t: "d_polyline",
        id: ID,
        dicts: &[("layer", "d_layer"), ("block", "d_block")],
        ..B
    },
    Spec {
        t: "d_vertex",
        owns: &[("polyline", "d_polyline")],
        xy: XY,
        chain: true,
        ..B
    },
    Spec {
        t: "d_arc",
        id: ID,
        dicts: &[("layer", "d_layer"), ("block", "d_block")],
        xy: &[("cx", "cy")],
        ..B
    },
    Spec {
        t: "d_text",
        id: ID,
        dicts: &[("layer", "d_layer"), ("block", "d_block")],
        xy: XY,
        ..B
    },
    Spec {
        t: "d_insert",
        id: ID,
        dicts: &[("layer", "d_layer"), ("def", "d_block"), ("block", "d_block")],
        xy: XY,
        ..B
    },
    Spec {
        t: "d_attr",
        owns: &[("insert_id", "d_insert")],
        ..B
    },
];

/// Attached rows: they come after all elements, including the track tables from `reg`.
const TAIL: &[Spec] = &[
    Spec {
        t: "prop",
        poly: Some(("kind", "ref")),
        ..B
    },
    Spec {
        t: "pparam_val",
        poly: Some(("kind", "ref")),
        dicts: &[("param", "pparam")],
        ..B
    },
    Spec {
        t: "sketch",
        poly: Some(("host_kind", "host")),
        tx: &[("data", Tx::Sketch)],
        ..B
    },
    Spec {
        t: "elem_phase",
        poly: Some(("kind", "ref")),
        dicts: &[("created", "phase"), ("demolished", "phase")],
        ..B
    },
    Spec {
        t: "option_member",
        poly: Some(("kind", "ref")),
        ..B
    },
    Spec {
        t: "datum_extent",
        id: ID,
        poly: Some(("kind", "ref")),
        xy: AB,
        ..B
    },
    Spec {
        t: "dim",
        id: ID,
        levels: L,
        dicts: &[("annot_type", "tag_type"), ("annot_style", "anno_dim_style")],
        tx: &[("refs", Tx::DimRefs)],
        ..B
    },
    Spec {
        t: "constraint_rule",
        id: ID,
        tx: &[("walls", Tx::Walls)],
        ..B
    },
    Spec {
        t: "geom_join",
        ..B
    },
];

/// Lookup: found by key, created with its children when moved to another model.
struct Dict {
    t: &'static str,
    key: &'static [&'static str],
    /// (column, lookup) pairs resolved before this one.
    fks: &'static [(&'static str, &'static str)],
    children: &'static [(
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    )],
    create: bool,
}

const DICTS: &[Dict] = &[
    Dict {
        t: "wall_type",
        key: &["name"],
        fks: &[],
        children: &[
            ("wall_type_layer", "wtype", &[]),
            ("wall_region", "wtype", &[]),
            ("wall_wrap", "wtype", &[]),
            ("wall_layer_flag", "wtype", &[]),
        ],
        create: true,
    },
    Dict {
        t: "slab_type",
        key: &["name"],
        fks: &[],
        children: &[("slab_type_layer", "stype", &[])],
        create: true,
    },
    Dict {
        t: "member_type",
        key: &["name"],
        fks: &[],
        children: &[],
        create: true,
    },
    Dict {
        t: "comp_family",
        key: &["name"],
        fks: &[],
        children: &[],
        create: true,
    },
    Dict {
        t: "comp_type",
        key: &["family", "name"],
        fks: &[("family", "comp_family")],
        children: &[],
        create: true,
    },
    Dict {
        t: "mep_system",
        key: &["name"],
        fks: &[],
        children: &[],
        create: true,
    },
    Dict {
        t: "stack_type",
        key: &["name"],
        fks: &[],
        children: &[("stack_part", "stack", &[("wtype", "wall_type")])],
        create: true,
    },
    Dict {
        t: "d_layer",
        key: &["name"],
        fks: &[],
        children: &[],
        create: true,
    },
    // block geometry lives in the same d_* tables: a block is carried over by name only
    Dict {
        t: "d_block",
        key: &["name"],
        fks: &[],
        children: &[],
        create: false,
    },
    Dict {
        t: "pparam",
        key: &["name"],
        fks: &[],
        children: &[("pparam_cat", "param", &[])],
        create: true,
    },
    Dict {
        t: "sweep_profile",
        key: &["name"],
        fks: &[],
        children: &[],
        create: true,
    },
    // phases of a foreign model are not created: the report names those without a match
    Dict {
        t: "phase",
        key: &["name"],
        fks: &[],
        children: &[],
        create: false,
    },
];

fn specs() -> impl Iterator<Item = &'static Spec> {
    SPECS
        .iter()
        .chain(reg::LANE_SPECS.iter())
        .chain(TAIL.iter())
}

/// Every table of the registry; the element matrix checks that each one is accounted for.
pub fn clip_tables() -> Vec<&'static str> {
    specs().map(|s| s.t).collect()
}

fn dict_specs() -> impl Iterator<Item = &'static Dict> {
    DICTS.iter().chain(reg::LANE_DICTS.iter())
}

/// Table by the value of a kind column.
fn kind_table(s: &Spec, kind: &str) -> Option<&'static str> {
    if s.kinds.is_empty() {
        return specs().find(|x| x.t == kind).map(|x| x.t);
    }
    s.kinds.iter().find(|x| x.0 == kind).map(|x| x.1)
}

/// Constraints with no foreign levels or grids: carried over if all walls are in the snapshot.
const CONSTRAINT_KINDS: [&str; 8] = [
    "lock_len",
    "lock_dist",
    "eq",
    "align",
    "parallel",
    "perp",
    "dist",
    "dist_step",
];
/// Tables whose elements the geometry can join.
const JOIN_KINDS: [&str; 7] = [
    "wall",
    "slab",
    "roof",
    "curtain_wall",
    "col",
    "beam",
    "mass",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipRows {
    pub cols: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

/// A group instance captured whole in the snapshot: paste creates a new instance of the same group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipInst {
    pub group: String,
    pub def: String,
    pub level: i64,
    pub at: (f64, f64),
    /// Turn against the definition: flip when `mirror`, then rotate by `rot` radians about `at`.
    pub rot: f64,
    pub mirror: bool,
    pub members: Vec<(String, i64, i64)>,
}

/// Snapshot of the selection. Holds no references to the model and survives a project switch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub project: String,
    pub base_level: Option<i64>,
    /// (id, name, elevation) of all referenced levels.
    pub levels: Vec<(i64, String, f64)>,
    pub tables: Vec<(String, ClipRows)>,
    pub dicts: Vec<(String, ClipRows)>,
    pub roots: Vec<(String, i64)>,
    /// (xmin, ymin, xmax, ymax); the paste anchor point is its centre.
    pub bbox: Option<(f64, f64, f64, f64)>,
    pub ghost: Vec<[f64; 4]>,
    /// Walls outside the snapshot that host standalone openings and components.
    pub hosts: Vec<ClipHost>,
    pub instances: Vec<ClipInst>,
    /// Model schema version the snapshot was taken from.
    pub schema: i64,
    /// Selected items the clipboard cannot handle: not in the snapshot, the caller reports them.
    pub unsupported: Vec<(String, i64)>,
    /// Group definition: dependent elements deliberately removed from it.
    pub except: Vec<(String, i64)>,
    /// Loads on the elements taken: a cut deletes the rows, the paste brings them back.
    pub loads: Vec<crate::floor_loads::ClipLoad>,
    /// Material rows, their images and mesh materials by name; used by a paste into another project.
    pub materials: Vec<(String, ClipRows)>,
    /// Gap rules of the elements taken, those to elements outside as well.
    pub gaps: Vec<crate::GapRule>,
    /// Areas of the area schemes on the storeys taken whole; a paste to levels brings them.
    pub areas: Vec<(i64, String, Vec<crate::SchemeArea>)>,
    /// A level copied as it is: within the project the copies keep the phases of the originals.
    pub keep_phases: bool,
}

/// (id, ax, ay, bx, by, level, bulge, base offset) of the host wall.
pub type ClipHost = (i64, f64, f64, f64, f64, Option<i64>, f64, f64);

/// What the OS text clipboard holds.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipText {
    /// Foreign text.
    Foreign,
    /// The snapshot is too large for the OS clipboard: a tag of the app instance holding it in memory.
    Marker(String),
    Clip(Box<Clip>),
}

/// Where the snapshot levels land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlaceLevel {
    /// The same levels; in another model, matched by elevation, missing ones are created.
    Same,
    /// The lowest snapshot level lands on this one, the rest by elevation difference.
    Base(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PasteOpts {
    pub dx: f64,
    pub dy: f64,
    pub level: PlaceLevel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PasteReport {
    /// New copies of the selected elements: (table, id).
    pub created: Vec<(String, i64)>,
    /// What could not be placed: (table, old id, reason).
    pub skipped: Vec<(String, i64, String)>,
    /// Material names created in the target project by a paste from another one.
    pub materials_created: Vec<String>,
    /// Names that already exist in the target with other properties; the target row was kept.
    pub materials_differ: Vec<String>,
    /// Phases of the source project that this one lacks, and how many pasted elements were created
    /// or demolished in each: the copies are in the current phase.
    pub phases_missing: Vec<(String, usize)>,
    /// Phases of this project in which pasted elements are demolished in the original, and how
    /// many: a copy is built in the current phase and stands.
    pub demolition_dropped: Vec<(String, usize)>,
}

impl Clip {
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// Snapshot centre: the point that lands under the cursor on paste.
    pub fn center(&self) -> (f64, f64) {
        self.bbox
            .map_or((0.0, 0.0), |b| ((b.0 + b.2) * 0.5, (b.1 + b.3) * 0.5))
    }

    pub(crate) fn rows(&self, t: &str) -> Option<&ClipRows> {
        self.tables.iter().find(|(n, _)| n == t).map(|(_, r)| r)
    }

    fn dict_rows(&self, t: &str) -> Option<&ClipRows> {
        self.dicts.iter().find(|(n, _)| n == t).map(|(_, r)| r)
    }

    /// Text for the system clipboard: a tag and JSON; another app instance reads it on its own.
    pub fn to_text(&self) -> String {
        let tables = |v: &[(String, ClipRows)]| -> J {
            J::Array(v.iter().map(|(n, r)| json!([n, rows_json(r)])).collect())
        };
        let mut body = json!({
            "project": self.project,
            "base": self.base_level,
            "levels": self.levels.iter().map(|l| json!([l.0, l.1, l.2])).collect::<Vec<_>>(),
            "tables": tables(&self.tables),
            "dicts": tables(&self.dicts),
            "materials": tables(&self.materials),
            "roots": self.roots.iter().map(|r| json!([r.0, r.1])).collect::<Vec<_>>(),
            "bbox": self.bbox.map(|b| vec![b.0, b.1, b.2, b.3]),
            "ghost": self.ghost.iter().map(|g| g.to_vec()).collect::<Vec<_>>(),
            "hosts": self.hosts.iter().map(|h| if h.7 == 0.0 {
                json!([h.0, h.1, h.2, h.3, h.4, h.5, h.6])
            } else {
                json!([h.0, h.1, h.2, h.3, h.4, h.5, h.6, h.7])
            }).collect::<Vec<_>>(),
            "schema": self.schema,
            "unsupported": self.unsupported.iter().map(|r| json!([r.0, r.1])).collect::<Vec<_>>(),
            "except": self.except.iter().map(|r| json!([r.0, r.1])).collect::<Vec<_>>(),
            "loads": self.loads,
            "instances": self.instances.iter().map(|i| json!({
                "group": i.group, "def": i.def, "level": i.level, "at": [i.at.0, i.at.1],
                "rot": i.rot, "mirror": i.mirror,
                "members": i.members.iter().map(|m| json!([m.0, m.1, m.2])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        if !self.gaps.is_empty() {
            body["gaps"] = crate::gap_rule::to_json(&self.gaps);
        }
        if !self.areas.is_empty() {
            body["areas"] = json!(self.areas);
        }
        format!("{}\n{MARK}{body}", self.describe())
    }

    /// One line for a person: counts per table and the plan size, e.g. `DDC elements: 3 wall, 1 door; 12.40 x 8.20 m`.
    pub fn describe(&self) -> String {
        let mut kinds: Vec<(&str, usize)> = Vec::new();
        for (t, _) in &self.roots {
            match kinds.iter_mut().find(|k| k.0 == t) {
                Some(k) => k.1 += 1,
                None => kinds.push((t, 1)),
            }
        }
        let list = kinds.iter().map(|(t, n)| format!("{n} {t}")).collect::<Vec<_>>().join(", ");
        let size = self
            .bbox
            .map(|b| format!("; {:.2} x {:.2} m", b.2 - b.0, b.3 - b.1))
            .unwrap_or_default();
        format!("{HEAD}{list}{size}")
    }

    /// The copied elements as refs a chat message can carry, e.g. `wall:3 solid:67`.
    pub fn refs(&self) -> String {
        let mut out: Vec<String> = self.roots.iter().take(REFS_MAX).map(|(t, i)| format!("{t}:{i}")).collect();
        if self.roots.len() > REFS_MAX {
            out.push("...".into());
        }
        out.join(" ")
    }

    /// What a pasted clipboard text means in a text field: its description and refs when it is
    /// our clipboard text, `None` for anything else (the text is pasted as it is).
    pub fn chat_text(s: &str) -> Option<String> {
        match Self::parse(s).ok()? {
            ClipText::Clip(c) => Some(format!("{} ({})", c.describe(), c.refs())),
            ClipText::Marker(_) => Some(s.lines().next().filter(|l| l.starts_with(HEAD))?.to_string()),
            ClipText::Foreign => None,
        }
    }

    /// The text after the marker: the readable first line may stand before it.
    fn payload(s: &str) -> Option<&str> {
        let s = match s.strip_prefix(HEAD) {
            Some(rest) => rest.split_once('\n')?.1,
            None => s,
        };
        s.strip_prefix(MARK)
    }

    /// System clipboard text in place of the snapshot: another app instance cannot paste it.
    pub fn marker(tag: &str) -> String {
        format!("{MARK}#{tag}")
    }

    /// As [`Clip::marker`], under the readable first line of this snapshot.
    pub fn marker_for(&self, tag: &str) -> String {
        format!("{}\n{}", self.describe(), Self::marker(tag))
    }

    /// `None`: the text is not from our clipboard or is corrupted. For group definitions from the model itself.
    pub fn from_text(s: &str) -> Option<Clip> {
        Self::parse_body(Self::payload(s)?).ok()
    }

    /// Parses system clipboard text: foreign text is not an error, our corrupted text is.
    pub fn parse(s: &str) -> Result<ClipText, Error> {
        let Some(body) = Self::payload(s) else {
            return Ok(ClipText::Foreign);
        };
        if body.trim().is_empty() {
            return Ok(ClipText::Marker(String::new()));
        }
        if let Some(tag) = body.strip_prefix('#') {
            return Ok(ClipText::Marker(tag.trim().to_string()));
        }
        if s.len() > CLIP_TEXT_MAX {
            return invalid("clipboard: the payload is too large");
        }
        Self::parse_body(body).map(|c| ClipText::Clip(Box::new(c)))
    }

    fn parse_body(s: &str) -> Result<Clip, Error> {
        let damaged = || Error::Invalid("clipboard: the payload is damaged".to_string());
        let body: J = serde_json::from_str(s).map_err(|_| damaged())?;
        let mut clip = Self::from_body(&body).ok_or_else(damaged)?;
        if clip.schema > crate::schema::VERSION {
            return Err(Error::NewerVersion { found: clip.schema, supported: crate::schema::VERSION });
        }
        clip.ghost.truncate(GHOST_MAX);
        Ok(clip)
    }

    fn from_body(body: &J) -> Option<Clip> {
        let pairs = |k: &str| -> Option<Vec<(String, i64)>> {
            match body.get(k).and_then(J::as_array) {
                Some(v) => v
                    .iter()
                    .map(|r| Some((r.get(0)?.as_str()?.to_string(), r.get(1)?.as_i64()?)))
                    .collect(),
                None => Some(vec![]),
            }
        };
        let tables = |k: &str| -> Option<Vec<(String, ClipRows)>> {
            body.get(k)?
                .as_array()?
                .iter()
                .map(|e| Some((e.get(0)?.as_str()?.to_string(), rows_from(e.get(1)?)?)))
                .collect()
        };
        let f = |v: &J| v.as_f64();
        Some(Clip {
            keep_phases: false,
            project: body.get("project")?.as_str()?.to_string(),
            base_level: body.get("base").and_then(J::as_i64),
            levels: body
                .get("levels")?
                .as_array()?
                .iter()
                .map(|l| {
                    Some((
                        l.get(0)?.as_i64()?,
                        l.get(1)?.as_str()?.to_string(),
                        f(l.get(2)?)?,
                    ))
                })
                .collect::<Option<_>>()?,
            tables: tables("tables")?,
            dicts: tables("dicts")?,
            materials: match body.get("materials") {
                Some(_) => tables("materials")?,
                None => vec![],
            },
            roots: body
                .get("roots")?
                .as_array()?
                .iter()
                .map(|r| Some((r.get(0)?.as_str()?.to_string(), r.get(1)?.as_i64()?)))
                .collect::<Option<_>>()?,
            bbox: body
                .get("bbox")
                .and_then(J::as_array)
                .and_then(|b| Some((f(b.first()?)?, f(b.get(1)?)?, f(b.get(2)?)?, f(b.get(3)?)?))),
            ghost: body
                .get("ghost")?
                .as_array()?
                .iter()
                .map(|g| Some([f(g.get(0)?)?, f(g.get(1)?)?, f(g.get(2)?)?, f(g.get(3)?)?]))
                .collect::<Option<_>>()?,
            hosts: body
                .get("hosts")?
                .as_array()?
                .iter()
                .map(|h| {
                    let level = h.get(5).and_then(J::as_i64);
                    Some((
                        h.get(0)?.as_i64()?,
                        f(h.get(1)?)?,
                        f(h.get(2)?)?,
                        f(h.get(3)?)?,
                        f(h.get(4)?)?,
                        level,
                        h.get(6).and_then(J::as_f64).unwrap_or(0.0),
                        h.get(7).and_then(J::as_f64).unwrap_or(0.0),
                    ))
                })
                .collect::<Option<_>>()?,
            schema: body.get("schema").and_then(J::as_i64).unwrap_or(0),
            unsupported: pairs("unsupported")?,
            except: pairs("except")?,
            loads: match body.get("loads") {
                Some(v) => serde_json::from_value(v.clone()).ok()?,
                None => vec![],
            },
            gaps: body.get("gaps").map(crate::gap_rule::from_json).unwrap_or_default(),
            areas: match body.get("areas") {
                Some(v) => serde_json::from_value(v.clone()).ok()?,
                None => vec![],
            },
            instances: body
                .get("instances")?
                .as_array()?
                .iter()
                .map(|i| {
                    let at = i.get("at")?;
                    Some(ClipInst {
                        group: i.get("group")?.as_str()?.to_string(),
                        def: i.get("def")?.as_str()?.to_string(),
                        level: i.get("level")?.as_i64()?,
                        at: (f(at.get(0)?)?, f(at.get(1)?)?),
                        rot: i.get("rot").and_then(J::as_f64).unwrap_or(0.0),
                        mirror: i.get("mirror").and_then(J::as_bool).unwrap_or(false),
                        members: i
                            .get("members")?
                            .as_array()?
                            .iter()
                            .map(|m| {
                                Some((
                                    m.get(0)?.as_str()?.to_string(),
                                    m.get(1)?.as_i64()?,
                                    m.get(2)?.as_i64()?,
                                ))
                            })
                            .collect::<Option<_>>()?,
                    })
                })
                .collect::<Option<_>>()?,
        })
    }
}

fn rows_json(r: &ClipRows) -> J {
    json!({
        "cols": r.cols,
        "rows": r.rows.iter().map(|x| x.iter().map(to_json).collect::<Vec<J>>()).collect::<Vec<_>>(),
    })
}

/// A row of a different length than `cols` rejects the whole snapshot: paste indexes rows by column.
fn rows_from(j: &J) -> Option<ClipRows> {
    let cols: Vec<String> = j
        .get("cols")?
        .as_array()?
        .iter()
        .map(|c| c.as_str().map(str::to_string))
        .collect::<Option<_>>()?;
    let rows: Vec<Vec<Value>> = j
        .get("rows")?
        .as_array()?
        .iter()
        .map(|r| {
            r.as_array()
                .filter(|v| v.len() == cols.len())
                .map(|v| v.iter().map(from_json).collect::<Vec<Value>>())
        })
        .collect::<Option<_>>()?;
    Some(ClipRows { cols, rows })
}

fn invalid<T>(m: &str) -> Result<T, Error> {
    Err(Error::Invalid(m.to_string()))
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        _ => None,
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Real(f) => Some(*f),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn text(v: &Value) -> Option<&str> {
    match v {
        Value::Text(s) => Some(s.as_str()),
        _ => None,
    }
}

fn has_table(db: &Connection, t: &str) -> Result<bool, Error> {
    let n: i64 = db
        .prepare_cached("SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1")?
        .query_row([t], |r| r.get(0))?;
    Ok(n > 0)
}

/// (column name, NOT NULL) in schema order.
fn columns(db: &Connection, t: &str) -> Result<Vec<(String, bool)>, Error> {
    let mut st = db.prepare(&format!("PRAGMA table_info({t})"))?;
    let v = st
        .query_map([], |r| {
            Ok((r.get::<_, String>(1)?, r.get::<_, i64>(3)? != 0))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn select_rows(
    db: &Connection,
    sql: &str,
    n: usize,
    args: &[Value],
) -> Result<Vec<Vec<Value>>, Error> {
    let mut st = db.prepare_cached(sql)?;
    let rows = st.query_map(params_from_iter(args.iter()), |r| {
        (0..n)
            .map(|i| r.get::<_, Value>(i))
            .collect::<Result<Vec<_>, _>>()
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn ids_where(db: &Connection, t: &str, idc: &str, col: &str, v: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare_cached(&format!(
        "SELECT {idc} FROM {t} WHERE {col}=?1 ORDER BY {idc}"
    ))?;
    let rows = st.query_map([v], |r| r.get::<_, i64>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Model token: the file path; for an in-memory model, random per connection (temporary table).
/// Project of a group definition: always the model that holds it, whatever its file is called
/// (a copy, a Save as, the scratch copy of a draft), so the stored text does not depend on it.
pub(crate) const THIS_MODEL: &str = "this-model";

/// Whether `clip` was taken from the model of `db`.
pub(crate) fn same_project(db: &Connection, clip: &Clip) -> Result<bool, Error> {
    Ok(clip.project == THIS_MODEL || clip.project == project_token(db)?)
}

fn project_token(db: &Connection) -> Result<String, Error> {
    let path: String = db.query_row(
        "SELECT file FROM pragma_database_list WHERE name='main'",
        [],
        |r| r.get::<_, Option<String>>(0).map(Option::unwrap_or_default),
    )?;
    if !path.is_empty() {
        return Ok(path);
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS clip_token(t TEXT NOT NULL)")?;
    let have: Option<String> = db
        .query_row("SELECT t FROM temp.clip_token LIMIT 1", [], |r| r.get(0))
        .ok();
    if let Some(t) = have {
        return Ok(t);
    }
    let t = format!(
        "mem-{}-{}",
        crate::process_id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    db.execute("INSERT INTO temp.clip_token(t) VALUES (?1)", [&t])?;
    Ok(t)
}

fn spec(t: &str) -> Option<&'static Spec> {
    specs().find(|s| s.t == t)
}

/// Kinds `Model::delete_imported` takes in one call.
const BATCHED_BODIES: [&str; 5] = ["mesh", "col", "beam", "mep_run", "ceiling"];

/// The row is there: false also for a table the registry doesn't know, so it stays untouched.
fn row_exists(db: &Connection, t: &str, id: i64) -> Result<bool, Error> {
    let Some(c) = spec(t).and_then(|s| s.id) else {
        return Ok(false);
    };
    let n: i64 = db.query_row(&format!("SELECT count(*) FROM {t} WHERE {c}=?1"), [id], |r| {
        r.get(0)
    })?;
    Ok(n > 0)
}

/// Walls from a constraint's text; `None` if it is not a list of numbers.
fn parse_ids(s: &str) -> Option<Vec<i64>> {
    s.split_whitespace().map(|x| x.parse().ok()).collect()
}

/// Tables and ids mentioned in a dimension or tag reference.
fn ref_targets(tok: &str) -> Vec<(&'static str, i64)> {
    if let Some(rest) = tok.strip_prefix("H ") {
        let mut it = rest.split_whitespace();
        let t = match it.next() {
            Some("w") => "wall",
            Some("o") => "opening",
            Some("r") => "room",
            Some("c") => "comp",
            _ => return vec![],
        };
        return it
            .next()
            .and_then(|v| v.parse().ok())
            .map_or(vec![], |id| vec![(t, id)]);
    }
    match parse_ref(tok) {
        Some(DimRef::Point(_)) | None => vec![],
        Some(DimRef::WallEnd { wall, .. })
        | Some(DimRef::AxisEnd { wall, .. })
        | Some(DimRef::AxisLine { wall })
        | Some(DimRef::ArcFace { wall, .. })
        | Some(DimRef::WallLevel { wall, .. }) => vec![("wall", wall)],
        Some(DimRef::OpeningEdge { opening, .. }) => vec![("opening", opening)],
        Some(DimRef::GridAt { grid, wall, .. }) => vec![("grid", grid), ("wall", wall)],
    }
}

pub(crate) type IdSet = HashMap<&'static str, BTreeSet<i64>>;

pub(crate) fn contains(set: &IdSet, t: &str, id: i64) -> bool {
    set.get(t).is_some_and(|s| s.contains(&id))
}

/// Snapshot option: a group definition excludes dimensions and constraints.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct SnapOpts {
    pub relations: bool,
}

/// The selection and everything depending on it: openings, components, edges, cuts.
/// `except` stays out of the set even if its host pulls it in.
fn closure(
    db: &Connection,
    items: &[(&str, i64)],
    o: SnapOpts,
    except: &[(&str, i64)],
) -> Result<IdSet, Error> {
    let mut set = IdSet::new();
    for (k, id) in items {
        if let Some(s) = spec(k) {
            set.entry(s.t).or_default().insert(*id);
        }
    }
    let out = |t: &str, id: i64| except.iter().any(|x| x.0 == t && x.1 == id);
    for s in specs() {
        let Some(idc) = s.id else { continue };
        if !has_table(db, s.t)? {
            continue;
        }
        for (col, parent) in s.owns {
            let parents: BTreeSet<i64> = set.get(parent).cloned().unwrap_or_default();
            if parents.len() >= SCAN_AT {
                let mut st =
                    db.prepare_cached(&format!("SELECT {idc},{col} FROM {} ORDER BY {idc}", s.t))?;
                let rows = st
                    .query_map([], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (id, p) in rows {
                    if p.is_some_and(|p| parents.contains(&p)) && !out(s.t, id) {
                        set.entry(s.t).or_default().insert(id);
                    }
                }
                continue;
            }
            for p in parents {
                for id in ids_where(db, s.t, idc, col, p)? {
                    if !out(s.t, id) {
                        set.entry(s.t).or_default().insert(id);
                    }
                }
            }
        }
        if let Some((kc, rc)) = s.poly {
            let mut st = db.prepare(&format!("SELECT {idc},{kc},{rc} FROM {}", s.t))?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (id, k, r) in rows {
                if kind_table(s, &k).is_some_and(|t| contains(&set, t, r)) {
                    set.entry(s.t).or_default().insert(id);
                }
            }
        }
        if s.t == "sweep" {
            let mut st = db.prepare("SELECT id,host_kind,hosts FROM sweep")?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (id, k, h) in rows {
                let hosts: Vec<i64> = serde_json::from_str(&h).unwrap_or_default();
                if !hosts.is_empty() && hosts.iter().all(|x| contains(&set, &k, *x)) {
                    set.entry("sweep").or_default().insert(id);
                }
            }
        }
    }
    if o.relations {
        // the tag of a section stays in its section; a file opened read-only may lack the column
        let plans = if crate::schema::has_col(db, "dim", "annot_view")? { " WHERE annot_view IS NULL" } else { "" };
        let mut st = db.prepare(&format!("SELECT id,refs,auto FROM dim{plans}"))?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, refs, auto) in rows {
            let t: Vec<(&str, i64)> = refs.split(';').flat_map(ref_targets).collect();
            // the chains round the facades (1) are made anew, never copied
            if auto != 1 && !t.is_empty() && t.iter().all(|(k, i)| contains(&set, k, *i)) {
                set.entry("dim").or_default().insert(id);
            }
        }
        let mut st = db.prepare("SELECT id,kind,walls FROM constraint_rule")?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, k, w) in rows {
            let all = parse_ids(&w)
                .is_some_and(|v| !v.is_empty() && v.iter().all(|x| contains(&set, "wall", *x)));
            if CONSTRAINT_KINDS.contains(&k.as_str()) && all {
                set.entry("constraint_rule").or_default().insert(id);
            }
        }
    }
    Ok(set)
}

fn read_table(db: &Connection, s: &Spec, set: &IdSet, o: SnapOpts) -> Result<ClipRows, Error> {
    let cols: Vec<String> = columns(db, s.t)?.into_iter().map(|c| c.0).collect();
    let n = cols.len();
    let list = cols.join(",");
    let mut rows = vec![];
    if s.t == "geom_join" {
        if !o.relations {
            return Ok(ClipRows { cols, rows });
        }
        let all = select_rows(
            db,
            &format!("SELECT {list} FROM geom_join ORDER BY rowid"),
            n,
            &[],
        )?;
        let at = |c: &str| cols.iter().position(|x| x == c);
        if let (Some(wk), Some(w), Some(lk), Some(l)) = (
            at("winner_kind"),
            at("winner"),
            at("loser_kind"),
            at("loser"),
        ) {
            for r in all {
                let inside = |k: usize, i: usize| {
                    text(&r[k])
                        .zip(int(&r[i]))
                        .is_some_and(|(t, v)| contains(set, t, v))
                };
                if inside(wk, w) && inside(lk, l) {
                    rows.push(r);
                }
            }
        }
    } else if let Some(idc) = s.id {
        let sql = format!("SELECT {list} FROM {} WHERE {idc}=?1", s.t);
        for id in set.get(s.t).into_iter().flatten() {
            rows.extend(select_rows(db, &sql, n, &[Value::Integer(*id)])?);
        }
    } else if let Some((kc, rc)) = s.poly {
        let massc = cols.iter().position(|c| c == "mass");
        // a shape attachment is needed only together with the shape itself
        let wanted = |r: &[Value]| {
            s.t != "mass_host"
                || massc
                    .and_then(|m| int(&r[m]))
                    .is_some_and(|m| contains(set, "mass", m))
        };
        let total: usize = set.values().map(BTreeSet::len).sum();
        if total >= SCAN_AT {
            let at = |c: &str| cols.iter().position(|x| x == c);
            if let (Some(ki), Some(ri)) = (at(kc), at(rc)) {
                let all = select_rows(
                    db,
                    &format!("SELECT {list} FROM {} ORDER BY rowid", s.t),
                    n,
                    &[],
                )?;
                rows.extend(all.into_iter().filter(|r| {
                    let inside = text(&r[ki]).zip(int(&r[ri])).is_some_and(|(k, v)| {
                        kind_table(s, k).is_some_and(|t| contains(set, t, v))
                    });
                    inside && wanted(r)
                }));
            }
        } else {
            let sql = format!(
                "SELECT {list} FROM {} WHERE {kc}=?1 AND {rc}=?2 ORDER BY rowid",
                s.t
            );
            // hash order would reorder the rows between two snapshots of the same model
            let mut tabs: Vec<_> = set.iter().collect();
            tabs.sort_by_key(|(t, _)| **t);
            for (t, ids) in tabs {
                let names: Vec<&str> = if s.kinds.is_empty() {
                    vec![*t]
                } else {
                    s.kinds.iter().filter(|x| x.1 == *t).map(|x| x.0).collect()
                };
                for kind in names {
                    for id in ids {
                        let got = select_rows(
                            db,
                            &sql,
                            n,
                            &[Value::Text(kind.to_string()), Value::Integer(*id)],
                        )?;
                        rows.extend(got.into_iter().filter(|r| wanted(r)));
                    }
                }
            }
        }
    } else if let Some((col, parent)) = s.owns.first() {
        let parents = set.get(parent);
        if parents.is_some_and(|p| p.len() >= SCAN_AT) {
            if let (Some(p), Some(ci)) = (parents, cols.iter().position(|x| x == col)) {
                let all = select_rows(
                    db,
                    &format!("SELECT {list} FROM {} ORDER BY rowid", s.t),
                    n,
                    &[],
                )?;
                rows.extend(
                    all.into_iter()
                        .filter(|r| int(&r[ci]).is_some_and(|v| p.contains(&v))),
                );
                // stable: vertices of one outline remain neighbours in their original order
                rows.sort_by_key(|r| int(&r[ci]));
            }
        } else {
            let sql = format!("SELECT {list} FROM {} WHERE {col}=?1 ORDER BY rowid", s.t);
            for id in parents.into_iter().flatten() {
                rows.extend(select_rows(db, &sql, n, &[Value::Integer(*id)])?);
            }
        }
        if s.t == "mass_bool" {
            let own: Vec<usize> = s.owns.iter().filter_map(|o| cols.iter().position(|c| c == o.0)).collect();
            rows.retain(|r| own.iter().all(|i| int(&r[*i]).is_some_and(|v| v == GONE || contains(set, "mass", v))));
        }
    }
    Ok(ClipRows { cols, rows })
}

/// Snapshot: writes nothing to the model file.
pub(crate) fn snapshot(db: &Connection, items: &[(&str, i64)], o: SnapOpts) -> Result<Clip, Error> {
    snapshot_except(db, items, o, &[])
}

/// Snapshot without `except`: an opening removed from the group does not come back with its wall.
pub(crate) fn snapshot_except(
    db: &Connection,
    items: &[(&str, i64)],
    o: SnapOpts,
    except: &[(&str, i64)],
) -> Result<Clip, Error> {
    if items.is_empty() {
        return invalid("copy: nothing selected");
    }
    let (known, unknown): (Vec<(&str, i64)>, Vec<(&str, i64)>) = items
        .iter()
        .copied()
        .partition(|(k, _)| spec(k).is_some_and(|s| s.id.is_some()));
    if known.is_empty() {
        return invalid("copy: these elements cannot be copied");
    }
    // a root whose row is gone (deleted, undone) is no element: it never becomes a root
    let mut live = Vec::with_capacity(known.len());
    for (k, id) in known {
        if row_exists(db, k, id)? {
            live.push((k, id));
        }
    }
    let known = live;
    if known.is_empty() {
        return invalid("copy: the selected elements no longer exist");
    }
    // a spline wall is copied whole: its row and every piece of its arc chain
    let mut all = known.clone();
    for &(k, id) in &known {
        for it in crate::wall_spline::group_items(db, k, id)? {
            if !all.contains(&it) {
                all.push(it);
            }
        }
    }
    let items = all.as_slice();
    let set = closure(db, items, o, except)?;
    let mut clip = Clip {
        project: project_token(db)?,
        roots: items.iter().map(|(k, i)| ((*k).to_string(), *i)).collect(),
        schema: crate::schema::VERSION,
        unsupported: unknown
            .iter()
            .map(|(k, i)| ((*k).to_string(), *i))
            .collect(),
        ..Default::default()
    };
    let mut lv: BTreeSet<i64> = BTreeSet::new();
    let mut used: HashMap<&'static str, BTreeSet<i64>> = HashMap::new();
    let mut swept: BTreeSet<String> = BTreeSet::new();
    for s in specs() {
        if !has_table(db, s.t)? {
            continue;
        }
        let r = read_table(db, s, &set, o)?;
        if r.rows.is_empty() {
            continue;
        }
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        for row in &r.rows {
            for c in s.levels.iter().chain(s.tops) {
                if let Some(v) = at(c).and_then(|i| int(&row[i])) {
                    lv.insert(v);
                }
            }
            for (c, d) in s.dicts {
                if let Some(v) = at(c).and_then(|i| int(&row[i])) {
                    used.entry(*d).or_default().insert(v);
                }
            }
            if s.t == "sweep" {
                if let Some(p) = at("profile").and_then(|i| text(&row[i])) {
                    swept.insert(p.to_string());
                }
            }
            // a plan view is a level
            if s.t == "anno" && at("view_kind").and_then(|i| text(&row[i])) == Some("plan") {
                if let Some(v) = at("view_id").and_then(|i| int(&row[i])) {
                    lv.insert(v);
                }
            }
        }
        clip.tables.push((s.t.to_string(), r));
    }
    read_dicts(db, &mut clip, &mut used, &swept)?;
    // level of the host wall: a standalone opening uses it to find a wall on the target floor
    read_hosts(db, &mut clip, &set)?;
    lv.extend(clip.hosts.iter().filter_map(|h| h.5));
    let mut st = db.prepare("SELECT name,elevation FROM level WHERE id=?1")?;
    for id in lv {
        let got: Option<(String, f64)> = st
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((n, e)) = got {
            clip.levels.push((id, n, e));
        }
    }
    drop(st);
    clip.base_level = base_of(&clip, items);
    draw_ghost(&mut clip);
    mat::snapshot(db, &mut clip)?;
    clip.loads = crate::floor_loads::read(db, |t, i| contains(&set, t, i))?;
    if o.relations {
        crate::groups::snapshot_instances(db, &mut clip, &set)?;
    }
    Ok(clip)
}

/// The level each element of the snapshot stands on, by (table, id).
pub(crate) fn floors(clip: &Clip) -> HashMap<(String, i64), i64> {
    let mut out = HashMap::new();
    for (t, r) in &clip.tables {
        let Some(s) = spec(t) else { continue };
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        let (Some(id), Some(level)) = (s.id.and_then(at), s.levels.first().and_then(|l| at(*l))) else { continue };
        for row in &r.rows {
            if let (Some(i), Some(l)) = (int(&row[id]), int(&row[level])) {
                out.insert((t.clone(), i), l);
            }
        }
    }
    out
}

/// Lowest level among the selection: the paste anchor for other floors.
fn base_of(clip: &Clip, items: &[(&str, i64)]) -> Option<i64> {
    let lowest = |a: &(f64, i64), b: &(f64, i64)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
    let all = clip.levels.iter().map(|l| (l.2, l.0));
    let own = floors_of(clip, items).into_iter().min_by(lowest);
    own.or_else(|| all.min_by(|a, b| a.0.total_cmp(&b.0))).map(|b| b.1)
}

/// (elevation, id) of the floor of each element in `items` that has one of its own.
fn floors_of(clip: &Clip, items: &[(&str, i64)]) -> Vec<(f64, i64)> {
    let elev: HashMap<i64, f64> = clip.levels.iter().map(|l| (l.0, l.2)).collect();
    let mut chosen: HashMap<&str, HashSet<i64>> = HashMap::new();
    for (k, id) in items {
        chosen.entry(*k).or_default().insert(*id);
    }
    let mut out = vec![];
    for (k, ids) in &chosen {
        let Some(s) = spec(k) else { continue };
        let (Some(r), Some(lc)) = (clip.rows(s.t), s.levels.first()) else {
            continue;
        };
        let (Some(ic), Some(li)) = (
            r.cols.iter().position(|c| Some(c.as_str()) == s.id),
            r.cols.iter().position(|c| c == lc),
        ) else {
            continue;
        };
        for row in r
            .rows
            .iter()
            .filter(|x| int(&x[ic]).is_some_and(|v| ids.contains(&v)))
        {
            if let Some((l, e)) = int(&row[li]).and_then(|l| elev.get(&l).map(|e| (l, *e))) {
                out.push((e, l));
            }
        }
    }
    out
}

fn read_dicts(
    db: &Connection,
    clip: &mut Clip,
    used: &mut HashMap<&'static str, BTreeSet<i64>>,
    swept: &BTreeSet<String>,
) -> Result<(), Error> {
    // children need other lookups: the assembly composition and the type family
    if let Some(stacks) = used.get("stack_type").cloned() {
        if has_table(db, "stack_part")? {
            for s in stacks {
                for w in ids_where(db, "stack_part", "wtype", "stack", s)? {
                    used.entry("wall_type").or_default().insert(w);
                }
            }
        }
    }
    if let Some(types) = used.get("comp_type").cloned() {
        for c in types {
            for f in ids_where(db, "comp_type", "family", "id", c)? {
                used.entry("comp_family").or_default().insert(f);
            }
        }
    }
    for d in dict_specs() {
        if !has_table(db, d.t)? {
            continue;
        }
        let cols: Vec<String> = columns(db, d.t)?.into_iter().map(|c| c.0).collect();
        let sql = format!("SELECT {} FROM {} WHERE id=?1", cols.join(","), d.t);
        let mut rows = vec![];
        if let Some(ids) = used.get(d.t) {
            for id in ids {
                rows.extend(select_rows(db, &sql, cols.len(), &[Value::Integer(*id)])?);
            }
        }
        if d.t == "sweep_profile" {
            let sql = format!("SELECT {} FROM sweep_profile WHERE name=?1", cols.join(","));
            for p in swept {
                rows.extend(select_rows(
                    db,
                    &sql,
                    cols.len(),
                    &[Value::Text(p.clone())],
                )?);
            }
        }
        if rows.is_empty() {
            continue;
        }
        let ids: Vec<i64> = {
            let i = cols.iter().position(|c| c == "id").unwrap_or(0);
            rows.iter().filter_map(|r| int(&r[i])).collect()
        };
        clip.dicts.push((d.t.to_string(), ClipRows { cols, rows }));
        for (child, col, _) in d.children {
            if !has_table(db, child)? {
                continue;
            }
            let cols: Vec<String> = columns(db, child)?.into_iter().map(|c| c.0).collect();
            let sql = format!(
                "SELECT {} FROM {child} WHERE {col}=?1 ORDER BY rowid",
                cols.join(",")
            );
            let mut rows = vec![];
            for id in &ids {
                rows.extend(select_rows(db, &sql, cols.len(), &[Value::Integer(*id)])?);
            }
            if !rows.is_empty() {
                clip.dicts
                    .push(((*child).to_string(), ClipRows { cols, rows }));
            }
        }
    }
    read_type_props(db, clip)
}

/// Types whose ratings, surface resistances and layer functions are property rows.
const PROP_TYPES: [&str; 2] = ["wall_type", "slab_type"];
/// Their rows among the dictionaries of a snapshot; a version without them passes them over.
const TYPE_PROP: &str = "type_prop";

/// Property rows of the types in the snapshot; the keys of a type belong to its own project.
fn read_type_props(db: &Connection, clip: &mut Clip) -> Result<(), Error> {
    let mut rows = vec![];
    for t in PROP_TYPES {
        let Some(r) = clip.dict_rows(t) else { continue };
        let Some(i) = r.cols.iter().position(|c| c == "id") else { continue };
        for id in r.rows.iter().filter_map(|x| int(&x[i])) {
            rows.extend(select_rows(
                db,
                "SELECT kind,ref,key,value,unit FROM prop WHERE kind=?1 AND ref=?2 AND key NOT IN (?3,?4) ORDER BY key",
                5,
                &[
                    Value::Text(t.into()),
                    Value::Integer(id),
                    Value::Text(crate::keys::KEY_PROP.into()),
                    Value::Text(crate::keys::MINTED_PROP.into()),
                ],
            )?);
        }
    }
    if !rows.is_empty() {
        let cols = ["kind", "ref", "key", "value", "unit"].map(String::from).to_vec();
        clip.dicts.push((TYPE_PROP.to_string(), ClipRows { cols, rows }));
    }
    Ok(())
}

/// Axes of host walls left outside the snapshot: a standalone opening uses them to find a new wall.
fn read_hosts(db: &Connection, clip: &mut Clip, set: &IdSet) -> Result<(), Error> {
    let mut hosts = BTreeSet::new();
    for (t, c) in [("opening", "wall"), ("comp", "host_wall")] {
        if let Some(r) = clip.rows(t) {
            if let Some(i) = r.cols.iter().position(|x| x == c) {
                hosts.extend(
                    r.rows
                        .iter()
                        .filter_map(|x| int(&x[i]))
                        .filter(|w| !contains(set, "wall", *w)),
                );
            }
        }
    }
    let mut st = db.prepare("SELECT ax,ay,bx,by,level,COALESCE(bulge,0),COALESCE(base_offset,0) FROM wall WHERE id=?1")?;
    for w in hosts {
        let host = st.query_row([w], |r| {
            Ok((w, r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?;
        clip.hosts.push(host);
    }
    Ok(())
}

fn host_point(h: &ClipHost, along: f64) -> Option<(f64, f64)> {
    if let Ok(ax) = ddc_geom::arc::ArcAxis::new(ddc_geom::v2(h.1, h.2), ddc_geom::v2(h.3, h.4), h.6, ddc_geom::Tol::default()) {
        let p = ax.point_at(along);
        return Some((p.x, p.y));
    }
    let (ux, uy) = (h.3 - h.1, h.4 - h.2);
    let len = ux.hypot(uy);
    (len > 1e-9).then(|| (h.1 + ux / len * along, h.2 + uy / len * along))
}

/// Polylines of a text column: they give the bounding box and ghost to elements without x/y columns.
fn tx_points(tx: Tx, s: &str) -> Vec<Vec<(f64, f64)>> {
    let spaced = |p: &str| -> Option<(f64, f64)> {
        let mut it = p.split_whitespace().map(|x| x.parse::<f64>().ok());
        Some((it.next()??, it.next()??))
    };
    match tx {
        Tx::Points3 | Tx::Lines3 => s
            .split('|')
            .map(|l| l.split(';').filter_map(|p| spaced(p)).collect())
            .collect(),
        Tx::Ring => vec![s.split(';').filter_map(|p| spaced(p)).collect()],
        Tx::CommaPairs => vec![s
            .split(';')
            .filter_map(|p| {
                let (x, y) = p.split_once(',')?;
                Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
            })
            .collect()],
        Tx::PairsJson => vec![serde_json::from_str(s).unwrap_or_default()],
        Tx::AnnoJson => {
            let mut out: Vec<(f64, f64)> = vec![];
            if let Ok(mut v) = serde_json::from_str::<J>(s) {
                walk_anno(&mut v, &mut |p: &mut J| {
                    if let Some(q) = p
                        .get(0)
                        .and_then(J::as_f64)
                        .zip(p.get(1).and_then(J::as_f64))
                    {
                        out.push(q);
                    }
                });
            }
            vec![out]
        }
        _ => vec![],
    }
}

/// Every data point of an annotation; the text field `head` and an empty `elbow` do not count as points.
fn walk_anno(v: &mut J, f: &mut dyn FnMut(&mut J)) {
    match v {
        J::Array(a) => {
            for x in a {
                walk_anno(x, f);
            }
        }
        J::Object(o) => {
            for (k, x) in o.iter_mut() {
                match k.as_str() {
                    "pos" | "at" | "to" | "elbow" | "head" if x.is_array() => f(x),
                    "pts" | "ring" => {
                        if let J::Array(a) = x {
                            for p in a {
                                f(p);
                            }
                        }
                    }
                    "rings" => {
                        if let J::Array(a) = x {
                            for r in a {
                                if let J::Array(ps) = r {
                                    for p in ps {
                                        f(p);
                                    }
                                }
                            }
                        }
                    }
                    "leaders" => walk_anno(x, f),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn translate_anno(s: &str, dx: f64, dy: f64) -> Option<String> {
    let mut v: J = serde_json::from_str(s).ok()?;
    walk_anno(&mut v, &mut |p: &mut J| {
        if let (Some(x), Some(y)) = (p.get(0).and_then(J::as_f64), p.get(1).and_then(J::as_f64)) {
            *p = json!([x + dx, y + dy]);
        }
    });
    Some(v.to_string())
}

fn translate_comma(s: &str, dx: f64, dy: f64) -> Option<String> {
    let mut out = vec![];
    for p in s.split(';').filter(|p| !p.trim().is_empty()) {
        let (x, y) = p.split_once(',')?;
        let (x, y) = (x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?);
        out.push(format!("{},{}", x + dx, y + dy));
    }
    Some(out.join(";"))
}

fn draw_ghost(clip: &mut Clip) {
    let mut g: Vec<[f64; 4]> = vec![];
    let mut bb: Option<(f64, f64, f64, f64)> = None;
    let mut add = |x: f64, y: f64| {
        bb = Some(bb.map_or((x, y, x, y), |b| {
            (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
        }));
    };
    let host_by_id: HashMap<i64, &ClipHost> = clip.hosts.iter().map(|h| (h.0, h)).collect();
    for (t, r) in &clip.tables {
        let Some(s) = spec(t) else { continue };
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        let pair = |row: &[Value], p: &(&str, &str)| -> Option<(f64, f64)> {
            Some((num(&row[at(p.0)?])?, num(&row[at(p.1)?])?))
        };
        if s.chain {
            let owner = s.owns.first().and_then(|o| at(o.0));
            let mut run: Vec<(f64, f64)> = vec![];
            let mut cur: Option<i64> = None;
            let closed = !matches!(s.t, "railing_vertex");
            let flush = |run: &mut Vec<(f64, f64)>, g: &mut Vec<[f64; 4]>| {
                for w in run.windows(2) {
                    g.push([w[0].0, w[0].1, w[1].0, w[1].1]);
                }
                if closed && run.len() > 2 {
                    let (a, b) = (run[run.len() - 1], run[0]);
                    g.push([a.0, a.1, b.0, b.1]);
                }
                run.clear();
            };
            for row in &r.rows {
                let o = owner.and_then(|i| int(&row[i]));
                if o != cur {
                    flush(&mut run, &mut g);
                    cur = o;
                }
                if let Some(p) = s.xy.first().and_then(|xy| pair(row, xy)) {
                    add(p.0, p.1);
                    run.push(p);
                }
            }
            flush(&mut run, &mut g);
            continue;
        }
        if matches!(s.t, "topo_point" | "datum_extent") {
            continue;
        }
        // openings and components: position along the host wall or absolute in plan
        if matches!(s.t, "opening" | "comp") {
            let (wc, ac) = if s.t == "opening" {
                ("wall", "along")
            } else {
                ("host_wall", "x")
            };
            for row in &r.rows {
                let along = at(ac).and_then(|i| num(&row[i])).unwrap_or(0.0);
                let host = at(wc).and_then(|i| int(&row[i]));
                let p = match host {
                    Some(w) => host_by_id.get(&w).and_then(|h| host_point(h, along)),
                    None => pair(row, &("x", "y")),
                };
                if let Some(p) = p {
                    add(p.0, p.1);
                    const D: f64 = 0.15;
                    g.push([p.0 - D, p.1, p.0 + D, p.1]);
                    g.push([p.0, p.1 - D, p.0, p.1 + D]);
                }
            }
            continue;
        }
        if s.t == "mesh" {
            if let Some(i) = at("positions") {
                for row in &r.rows {
                    if let Value::Blob(b) = &row[i] {
                        let mut lo = (f64::MAX, f64::MAX);
                        let mut hi = (f64::MIN, f64::MIN);
                        for c in b.chunks_exact(24) {
                            let v = |k: usize| {
                                f64::from_le_bytes(c[k..k + 8].try_into().unwrap_or([0; 8]))
                            };
                            lo = (lo.0.min(v(0)), lo.1.min(v(8)));
                            hi = (hi.0.max(v(0)), hi.1.max(v(8)));
                        }
                        if lo.0 <= hi.0 {
                            add(lo.0, lo.1);
                            add(hi.0, hi.1);
                            g.push([lo.0, lo.1, hi.0, lo.1]);
                            g.push([hi.0, lo.1, hi.0, hi.1]);
                            g.push([hi.0, hi.1, lo.0, hi.1]);
                            g.push([lo.0, hi.1, lo.0, lo.1]);
                        }
                    }
                }
            }
            continue;
        }
        for (c, tx) in s.tx {
            let Some(i) = at(c) else { continue };
            for row in &r.rows {
                let Some(body) = text(&row[i]) else { continue };
                for line in tx_points(*tx, body) {
                    for p in &line {
                        add(p.0, p.1);
                    }
                    for w in line.windows(2) {
                        g.push([w[0].0, w[0].1, w[1].0, w[1].1]);
                    }
                }
            }
        }
        for row in &r.rows {
            let pts: Vec<(f64, f64)> = s.xy.iter().filter_map(|p| pair(row, p)).collect();
            for p in &pts {
                add(p.0, p.1);
            }
            match pts.as_slice() {
                [a, b, ..] if s.t != "col" => g.push([a.0, a.1, b.0, b.1]),
                [a, ..] => {
                    const D: f64 = 0.15;
                    g.push([a.0 - D, a.1, a.0 + D, a.1]);
                    g.push([a.0, a.1 - D, a.0, a.1 + D]);
                }
                [] => {}
            }
        }
    }
    g.truncate(GHOST_MAX);
    drop(host_by_id);
    clip.ghost = g;
    clip.bbox = bb;
}

/// Snapshot elements with their ids: members of a group instance (dimensions and constraints excluded).
pub(crate) fn members(clip: &Clip) -> Vec<(String, i64)> {
    let mut out = vec![];
    for (t, r) in &clip.tables {
        let Some(s) = spec(t) else { continue };
        let Some(idc) = s.id else { continue };
        if matches!(s.t, "dim" | "constraint_rule" | "datum_extent") {
            continue;
        }
        let Some(i) = r.cols.iter().position(|c| c == idc) else {
            continue;
        };
        out.extend(
            r.rows
                .iter()
                .filter_map(|x| int(&x[i]))
                .map(|id| (t.clone(), id)),
        );
    }
    out
}

/// The copy of row `id` of `kind`, a row its owner keeps (a skylight, a bar set, an opening in a
/// slab, a drain in the insulation of a slab), once `twin` knows the copy of the owner. Such rows
/// are copied in the order of their ids, so the copy stands at the same place among the rows of
/// the new owner. A profile belongs to all the elements it runs along.
pub(crate) fn twin_child(
    db: &Connection,
    kind: &str,
    id: i64,
    twin: &dyn Fn(&str, i64) -> Option<i64>,
) -> Result<Option<i64>, Error> {
    let Some((s, idc)) = spec(kind).and_then(|s| Some((s, s.id?))) else {
        return Ok(None);
    };
    let same_place = |old: Vec<i64>, new: Vec<i64>| {
        let at = old.iter().position(|x| *x == id)?;
        (old.len() == new.len()).then(|| new[at])
    };
    for &(col, parent) in s.owns {
        let sql = format!("SELECT {col} FROM {} WHERE {idc}=?1", s.t);
        let old: Option<i64> = db.query_row(&sql, [id], |r| r.get::<_, Option<i64>>(0)).optional()?.flatten();
        let Some(old) = old else { continue };
        let new = match twin(parent, old) {
            Some(new) => Some(new),
            None => twin_child(db, parent, old, twin)?,
        };
        if let Some(new) = new {
            return Ok(same_place(ids_where(db, s.t, idc, col, old)?, ids_where(db, s.t, idc, col, new)?));
        }
    }
    if let Some((kc, rc)) = s.poly {
        let sql = format!("SELECT {kc},{rc} FROM {} WHERE {idc}=?1", s.t);
        let host: Option<(String, i64)> = db.query_row(&sql, [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((name, old)) = host else { return Ok(None) };
        let Some(new) = kind_table(s, &name).and_then(|t| twin(t, old)) else { return Ok(None) };
        let sql = format!("SELECT {idc} FROM {} WHERE {kc}=?1 AND {rc}=?2 ORDER BY {idc}", s.t);
        let mut st = db.prepare_cached(&sql)?;
        let mut ids = |host: i64| -> Result<Vec<i64>, Error> {
            let rows = st.query_map(rusqlite::params![name, host], |r| r.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        return Ok(same_place(ids(old)?, ids(new)?));
    }
    if s.t == "sweep" {
        let host: Option<(String, String)> =
            db.query_row("SELECT host_kind,hosts FROM sweep WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((kind, text)) = host else { return Ok(None) };
        let old: Vec<i64> = serde_json::from_str(&text).unwrap_or_default();
        let new: Option<Vec<i64>> = old.iter().map(|h| twin(&kind, *h)).collect();
        let Some(new) = new.filter(|n| !n.is_empty()) else { return Ok(None) };
        let mut st = db.prepare_cached("SELECT id,hosts FROM sweep WHERE host_kind=?1 ORDER BY id")?;
        let rows: Vec<(i64, String)> = st.query_map([&kind], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let along = |hosts: &[i64]| -> Vec<i64> {
            let same = |t: &str| serde_json::from_str::<Vec<i64>>(t).is_ok_and(|h| h == hosts);
            rows.iter().filter(|r| same(&r.1)).map(|r| r.0).collect()
        };
        return Ok(same_place(along(&old), along(&new)));
    }
    if s.t == "wall_spline" {
        for w in ids_where(db, "wall_spline_piece", "wall", "spline", id)? {
            if let Some(n) = twin("wall", w) {
                return Ok(ids_where(db, "wall_spline_piece", "spline", "wall", n)?.first().copied());
            }
        }
    }
    Ok(None)
}

/// Plan points of the snapshot's elements, by (table, id): the vertices of an outline, else what
/// the row itself holds.
pub(crate) fn outlines(clip: &Clip) -> HashMap<(String, i64), Vec<(f64, f64)>> {
    let mut out: HashMap<(String, i64), Vec<(f64, f64)>> = HashMap::new();
    let mut rings: HashMap<(String, i64), Vec<(f64, f64)>> = HashMap::new();
    for (t, r) in &clip.tables {
        let Some(s) = spec(t).filter(|s| !matches!(s.t, "dim" | "constraint_rule")) else { continue };
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        let xy = if s.t == "comp" { XY } else { s.xy };
        let xy: Vec<(usize, usize)> = xy.iter().filter_map(|c| Some((at(c.0)?, at(c.1)?))).collect();
        let id = s.id.and_then(at);
        let owner = s.owns.first().filter(|_| s.chain).and_then(|o| Some((at(o.0)?, o.1)));
        let host = at("host_wall").filter(|_| s.t == "comp");
        for row in &r.rows {
            // a hosted component has no place of its own
            if host.and_then(|i| int(&row[i])).is_some() {
                continue;
            }
            let mut ps: Vec<(f64, f64)> =
                xy.iter().filter_map(|&(x, y)| Some((num(&row[x])?, num(&row[y])?))).collect();
            if let Some(id) = id.and_then(|i| int(&row[i])) {
                // a route, a ramp path, a terrain outline: the points are in a text
                for (c, tx) in s.tx {
                    if let Some(text) = at(c).and_then(|i| text(&row[i])) {
                        ps.extend(tx_points(*tx, text).into_iter().flatten());
                    }
                }
                out.insert((t.clone(), id), ps);
            } else if let Some((i, table)) = owner {
                if let Some(o) = int(&row[i]) {
                    rings.entry((table.to_string(), o)).or_default().extend(ps);
                }
            }
        }
    }
    out.extend(rings);
    out
}

/// Tables paste may write to: for marking the rowids of one journal entry.
pub(crate) fn write_tables(db: &Connection) -> Result<Vec<&'static str>, Error> {
    let mut out = vec!["level", "el_group", "group_inst", "group_member"];
    for t in specs()
        .map(|s| s.t)
        .chain(dict_specs().map(|d| d.t))
        .chain(dict_specs().flat_map(|d| d.children.iter().map(|c| c.0)))
    {
        if !out.contains(&t) && has_table(db, t)? {
            out.push(t);
        }
    }
    // a paste into another project adds material rows; undo drops them with the elements
    for t in ["material", "material_image", "mesh_material"] {
        if has_table(db, t)? {
            out.push(t);
        }
    }
    Ok(out)
}

fn translate_pairs(s: &str, dx: f64, dy: f64) -> Option<String> {
    let v: Vec<(f64, f64)> = serde_json::from_str(s).ok()?;
    let v: Vec<(f64, f64)> = v.into_iter().map(|p| (p.0 + dx, p.1 + dy)).collect();
    serde_json::to_string(&v).ok()
}

fn translate_ring(s: &str, dx: f64, dy: f64) -> Option<String> {
    let mut out = vec![];
    for p in s.split(';').filter(|p| !p.trim().is_empty()) {
        let v: Vec<f64> = p
            .split_whitespace()
            .map(|x| x.parse().ok())
            .collect::<Option<_>>()?;
        out.push(format!("{} {}", v.first()? + dx, v.get(1)? + dy));
    }
    Some(out.join(";"))
}

fn translate_lines3(s: &str, dx: f64, dy: f64, dz: f64) -> Option<String> {
    let mut lines = vec![];
    for l in s.split('|').filter(|l| !l.trim().is_empty()) {
        let mut out = vec![];
        for p in l.split(';').filter(|p| !p.trim().is_empty()) {
            let v: Vec<f64> = p
                .split_whitespace()
                .map(|x| x.parse().ok())
                .collect::<Option<_>>()?;
            out.push(format!(
                "{:?} {:?} {:?}",
                v.first()? + dx,
                v.get(1)? + dy,
                v.get(2)? + dz
            ));
        }
        lines.push(out.join(";"));
    }
    Some(lines.join("|"))
}

/// Sketch curves: kind letter and plan coordinates (`L`, `S`: all pairs; `A`, `E`: the centre).
fn translate_sketch(s: &str, dx: f64, dy: f64) -> Option<String> {
    let mut out = vec![];
    for line in s.lines().filter(|l| !l.trim().is_empty()) {
        let mut it = line.split_whitespace();
        let k = it.next()?;
        let mut v: Vec<f64> = it.map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let pairs = if matches!(k, "A" | "E") {
            2.min(v.len())
        } else {
            v.len()
        };
        for (i, x) in v.iter_mut().take(pairs).enumerate() {
            *x += if i % 2 == 0 { dx } else { dy };
        }
        let nums: Vec<String> = v.iter().map(f64::to_string).collect();
        out.push(format!("{k} {}", nums.join(" ")));
    }
    Some(out.join("\n"))
}

fn translate_shape(s: &str, dx: f64, dy: f64) -> Option<String> {
    let mut out = vec![];
    for line in s.lines() {
        let mut it = line.split_whitespace();
        let k = it.next()?;
        let v: Vec<f64> = it.map(|x| x.parse().ok()).collect::<Option<_>>()?;
        out.push(match (k, v.as_slice()) {
            ("P", [x, y, z]) => format!("P {} {} {z}", x + dx, y + dy),
            ("S", [ax, ay, bx, by, za, zb]) => {
                format!(
                    "S {} {} {} {} {za} {zb}",
                    ax + dx,
                    ay + dy,
                    bx + dx,
                    by + dy
                )
            }
            _ => line.to_string(),
        });
    }
    Some(out.join("\n"))
}

fn translate_form(s: &str, dx: f64, dy: f64) -> Result<String, Error> {
    let f = Form::from_json(&serde_json::from_str::<J>(s)?)?;
    let f = match f {
        Form::Move { base, d } => Form::Move {
            base,
            d: (d.0 + dx, d.1 + dy, d.2),
        },
        f => Form::Move {
            base: Box::new(f),
            d: (dx, dy, 0.0),
        },
    };
    Ok(f.to_json().to_string())
}

/// Paste run: levels, lookups and new ids for one set of offsets.
pub(crate) struct Paster<'a> {
    db: &'a Connection,
    clip: &'a Clip,
    dx: f64,
    dy: f64,
    same_project: bool,
    /// Paste without a move: a reference to a live element outside the snapshot stays valid.
    in_place: bool,
    /// The same levels of the same model: optional references to live elements are kept.
    keep_refs: bool,
    levels: HashMap<i64, i64>,
    src_elev: HashMap<i64, f64>,
    dicts: HashMap<&'static str, HashMap<i64, i64>>,
    /// Old id → new; pre-filled rows are updated rather than inserted.
    pub map: HashMap<String, HashMap<i64, i64>>,
    existing: HashSet<(String, i64)>,
    /// Snapshot rows this group instance deliberately lacks: not recreated.
    absent: HashSet<(String, i64)>,
    hosts: HashMap<i64, &'a ClipHost>,
    /// Target lookups found by name: their children are left alone.
    kept: HashSet<(&'static str, i64)>,
    /// Paste to levels: the rules of `levels` apply.
    by_level: bool,
    /// Height step of a paste onto a level.
    shift: f64,
    /// Rows of the snapshot that stay on their level: references keep the live element.
    stays: HashSet<(String, i64)>,
    /// The person's own paste: its rows are counted aloud.
    counted: bool,
    pub report: PasteReport,
}

impl<'a> Paster<'a> {
    pub(crate) fn new(db: &'a Connection, clip: &'a Clip, o: &PasteOpts) -> Result<Self, Error> {
        let same_project = same_project(db, clip)?;
        let mut p = Paster {
            db,
            clip,
            dx: o.dx,
            dy: o.dy,
            same_project,
            in_place: false,
            keep_refs: false,
            levels: HashMap::new(),
            src_elev: clip.levels.iter().map(|l| (l.0, l.2)).collect(),
            dicts: HashMap::new(),
            map: HashMap::new(),
            existing: HashSet::new(),
            absent: HashSet::new(),
            hosts: clip.hosts.iter().map(|h| (h.0, h)).collect(),
            kept: HashSet::new(),
            by_level: false,
            shift: 0.0,
            stays: HashSet::new(),
            counted: false,
            report: PasteReport::default(),
        };
        p.map_levels(o.level)?;
        p.keep_refs = same_project && p.levels.iter().all(|(a, b)| a == b);
        p.in_place = p.keep_refs && o.dx == 0.0 && o.dy == 0.0;
        p.map_dicts()?;
        Ok(p)
    }

    /// Where the snapshot level landed.
    pub(crate) fn level_of(&self, old: i64) -> Option<i64> {
        self.levels.get(&old).copied()
    }

    /// Update snapshot row `old` in place of live `new` without creating a copy.
    /// (table, old id, new id) of everything placed.
    pub(crate) fn pairs(&self) -> Vec<(&str, i64, i64)> {
        self.map.iter().flat_map(|(t, m)| m.iter().map(move |(a, b)| (t.as_str(), *a, *b))).collect()
    }

    /// `pairs` without the elements that were there before the paste.
    pub(crate) fn new_pairs(&self) -> Vec<(&str, i64, i64)> {
        let mut v = self.pairs();
        v.retain(|p| !self.existing.contains(&(p.0.to_string(), p.1)));
        v
    }

    pub(crate) fn prefill(&mut self, t: &str, old: i64, new: i64) {
        self.map.entry(t.to_string()).or_default().insert(old, new);
        self.existing.insert((t.to_string(), old));
    }

    /// Do not create snapshot row `old`: it was deleted in this group instance.
    pub(crate) fn omit(&mut self, t: &str, old: i64) {
        self.absent.insert((t.to_string(), old));
    }

    fn all_levels(&self) -> Result<Vec<(i64, f64)>, Error> {
        let mut st = self
            .db
            .prepare_cached("SELECT id,elevation FROM level ORDER BY elevation,id")?;
        let v = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    fn map_levels(&mut self, how: PlaceLevel) -> Result<(), Error> {
        let clip = self.clip;
        match how {
            PlaceLevel::Same => {
                for (id, name, e) in &clip.levels {
                    let all = self.all_levels()?;
                    let got = if self.same_project && all.iter().any(|l| l.0 == *id) {
                        Some(*id)
                    } else {
                        all.iter()
                            .find(|l| (l.1 - e).abs() <= LEVEL_TOL)
                            .map(|l| l.0)
                    };
                    let to = match got {
                        Some(t) => t,
                        None => {
                            let name = self.free_name("level", "name", name)?;
                            self.db.execute(
                                "INSERT INTO level(name,elevation) VALUES (?1,?2)",
                                rusqlite::params![name, e],
                            )?;
                            self.db.last_insert_rowid()
                        }
                    };
                    self.levels.insert(*id, to);
                }
            }
            PlaceLevel::Base(target) => {
                let all = self.all_levels()?;
                let Some(te) = all.iter().find(|l| l.0 == target).map(|l| l.1) else {
                    return invalid("paste: no such level");
                };
                let base = clip.base_level.and_then(|b| self.src_elev.get(&b).copied());
                let shift = base.map_or(0.0, |b| te - b);
                self.shift = shift;
                for (id, _, e) in &clip.levels {
                    if Some(*id) == clip.base_level {
                        self.levels.insert(*id, target);
                        continue;
                    }
                    let want = e + shift;
                    let near = all
                        .iter()
                        .min_by(|a, b| (a.1 - want).abs().total_cmp(&(b.1 - want).abs()))
                        .map(|l| l.0);
                    if let Some(n) = near {
                        self.levels.insert(*id, n);
                    }
                }
            }
        }
        Ok(())
    }

    fn free_name(&self, t: &str, col: &str, name: &str) -> Result<String, Error> {
        let mut st = self
            .db
            .prepare_cached(&format!("SELECT count(*) FROM {t} WHERE {col}=?1"))?;
        crate::free_name(name, |n| format!("{name}-{n}"), |cand| {
            Ok::<_, Error>(st.query_row([cand], |r| r.get::<_, i64>(0))? > 0)
        })
    }

    fn map_dicts(&mut self) -> Result<(), Error> {
        let clip = self.clip;
        for d in dict_specs() {
            let Some(r) = clip.dict_rows(d.t) else {
                continue;
            };
            if !has_table(self.db, d.t)? {
                continue;
            }
            let at = |c: &str| r.cols.iter().position(|x| x == c);
            let Some(idc) = at("id") else { continue };
            let target: Vec<String> = columns(self.db, d.t)?.into_iter().map(|c| c.0).collect();
            for row in &r.rows {
                let Some(old) = int(&row[idc]) else { continue };
                let mut vals = row.clone();
                for (c, dict) in d.fks {
                    if let Some(i) = at(c) {
                        let m = int(&vals[i])
                            .and_then(|v| self.dicts.get(dict).and_then(|x| x.get(&v)).copied());
                        vals[i] = m.map_or(Value::Null, Value::Integer);
                    }
                }
                let new = self.resolve_dict(d, &r.cols, &vals, old, &target)?;
                if let Some(n) = new {
                    self.dicts.entry(d.t).or_default().insert(old, n);
                    let creating = n != old || !self.same_project;
                    if creating {
                        self.copy_children(d, old, n)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// A live lookup row or a new copy; `None` if it cannot be created.
    fn resolve_dict(
        &mut self,
        d: &'static Dict,
        cols: &[String],
        vals: &[Value],
        old: i64,
        target: &[String],
    ) -> Result<Option<i64>, Error> {
        let keys: Vec<usize> = d
            .key
            .iter()
            .filter_map(|k| cols.iter().position(|c| c == k))
            .collect();
        if keys.len() != d.key.len() {
            return Ok(None);
        }
        if self.same_project {
            let n: i64 = self.db.query_row(
                &format!("SELECT count(*) FROM {} WHERE id=?1", d.t),
                [old],
                |r| r.get(0),
            )?;
            if n > 0 {
                return Ok(Some(old));
            }
        }
        let clause = d
            .key
            .iter()
            .enumerate()
            .map(|(i, k)| format!("{k}=?{}", i + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        let args: Vec<&Value> = keys.iter().map(|i| &vals[*i]).collect();
        let found: Option<i64> = self
            .db
            .query_row(
                &format!("SELECT id FROM {} WHERE {clause}", d.t),
                params_from_iter(args.iter()),
                |r| r.get(0),
            )
            .ok();
        if let Some(f) = found {
            self.kept.insert((d.t, f));
            return Ok(Some(f));
        }
        if !d.create {
            return Ok(None);
        }
        let keep: Vec<usize> = cols
            .iter()
            .enumerate()
            .filter(|(_, c)| c.as_str() != "id" && target.contains(*c))
            .map(|(i, _)| i)
            .collect();
        let names: Vec<&str> = keep.iter().map(|i| cols[*i].as_str()).collect();
        let marks = vec!["?"; names.len()].join(",");
        let args: Vec<&Value> = keep.iter().map(|i| &vals[*i]).collect();
        let free = if d.t == "pparam" { Some(crate::params::free_id(self.db)?) } else { None };
        self.db.execute(
            &format!("INSERT INTO {}({}) VALUES ({marks})", d.t, names.join(",")),
            params_from_iter(args.iter()),
        )?;
        let id = self.db.last_insert_rowid();
        if let Some(free) = free.filter(|f| *f != id) {
            self.db.execute("UPDATE pparam SET id=?2 WHERE id=?1", [id, free])?;
            return Ok(Some(free));
        }
        Ok(Some(id))
    }

    fn copy_children(&mut self, d: &'static Dict, old: i64, new: i64) -> Result<(), Error> {
        if self.kept.contains(&(d.t, new)) {
            return Ok(());
        }
        let clip = self.clip;
        if let Some(r) = clip.dict_rows(TYPE_PROP).filter(|r| r.cols.len() == 5) {
            for x in r.rows.iter().filter(|x| matches!(&x[0], Value::Text(k) if k == d.t) && int(&x[1]) == Some(old)) {
                self.db.execute(
                    "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,?5)",
                    rusqlite::params![d.t, new, x[2], x[3], x[4]],
                )?;
            }
        }
        for (child, col, fks) in d.children {
            let Some(r) = clip.dict_rows(child) else {
                continue;
            };
            if !has_table(self.db, child)? {
                continue;
            }
            let Some(ci) = r.cols.iter().position(|c| c == col) else {
                continue;
            };
            let target: Vec<String> = columns(self.db, child)?.into_iter().map(|c| c.0).collect();
            let keep: Vec<usize> = (0..r.cols.len())
                .filter(|i| target.contains(&r.cols[*i]))
                .collect();
            let names: Vec<&str> = keep.iter().map(|i| r.cols[*i].as_str()).collect();
            let mut insert = self.db.prepare_cached(&format!(
                "INSERT INTO {child}({}) VALUES ({})",
                names.join(","),
                vec!["?"; names.len()].join(",")
            ))?;
            for row in r.rows.iter().filter(|x| int(&x[ci]) == Some(old)) {
                let mut vals = row.clone();
                vals[ci] = Value::Integer(new);
                let mut lost = false;
                for (c, dict) in fks.iter() {
                    if let Some(i) = r.cols.iter().position(|x| x == c) {
                        match int(&vals[i])
                            .and_then(|v| self.dicts.get(dict).and_then(|x| x.get(&v)).copied())
                        {
                            Some(n) => vals[i] = Value::Integer(n),
                            None => lost = true,
                        }
                    }
                }
                if lost {
                    continue;
                }
                let args: Vec<&Value> = keep.iter().map(|i| &vals[*i]).collect();
                insert.execute(params_from_iter(args.iter()))?;
            }
        }
        Ok(())
    }

    fn lookup(&self, t: &str, id: i64) -> Option<i64> {
        self.map.get(t).and_then(|m| m.get(&id)).copied()
    }

    fn alive(&self, t: &str, id: i64) -> Result<bool, Error> {
        let n: i64 = self
            .db
            .prepare_cached(&format!("SELECT count(*) FROM {t} WHERE id=?1"))?
            .query_row([id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// A new copy, or a live element on the same levels of the same model, or nothing.
    fn resolve(&self, t: &str, id: i64) -> Result<Option<i64>, Error> {
        if let Some(n) = self.lookup(t, id) {
            return Ok(Some(n));
        }
        let stays = !self.stays.is_empty() && self.stays.contains(&(t.to_string(), id));
        if (self.keep_refs || stays) && has_table(self.db, t)? && self.alive(t, id)? {
            return Ok(Some(id));
        }
        Ok(None)
    }

    /// For a host: after a shift the live element is no longer under the row, so a reference to it is wrong.
    fn resolve_owner(&self, t: &str, id: i64) -> Result<Option<i64>, Error> {
        if let Some(n) = self.lookup(t, id) {
            return Ok(Some(n));
        }
        if self.in_place && has_table(self.db, t)? && self.alive(t, id)? {
            return Ok(Some(id));
        }
        Ok(None)
    }

    fn elev_of(&self, level: i64) -> Result<Option<f64>, Error> {
        let e = self
            .db
            .prepare_cached("SELECT elevation FROM level WHERE id=?1")?
            .query_row([level], |r| r.get::<_, f64>(0))
            .ok();
        Ok(e)
    }

    fn map_dim_refs(&self, s: &str) -> Result<Option<String>, Error> {
        let mut out = vec![];
        for tok in s.split(';').filter(|t| !t.trim().is_empty()) {
            if let Some(rest) = tok.strip_prefix("H ") {
                let mut it = rest.split_whitespace();
                let (Some(k), Some(id)) =
                    (it.next(), it.next().and_then(|v| v.parse::<i64>().ok()))
                else {
                    return Ok(None);
                };
                let Some((t, _)) = ref_targets(tok).first().copied() else {
                    return Ok(None);
                };
                let Some(n) = self.resolve(t, id)? else {
                    return Ok(None);
                };
                out.push(format!("H {k} {n}"));
                continue;
            }
            let Some(r) = parse_ref(tok) else {
                out.push(tok.to_string());
                continue;
            };
            let w = |v: i64| self.resolve("wall", v);
            let m = match r {
                DimRef::Point((x, y)) => Some(DimRef::Point((x + self.dx, y + self.dy))),
                DimRef::WallEnd { wall, face, end } => {
                    w(wall)?.map(|wall| DimRef::WallEnd { wall, face, end })
                }
                DimRef::OpeningEdge {
                    opening,
                    edge,
                    face,
                } => self
                    .resolve("opening", opening)?
                    .map(|opening| DimRef::OpeningEdge {
                        opening,
                        edge,
                        face,
                    }),
                DimRef::AxisEnd { wall, end } => w(wall)?.map(|wall| DimRef::AxisEnd { wall, end }),
                DimRef::AxisLine { wall } => w(wall)?.map(|wall| DimRef::AxisLine { wall }),
                DimRef::ArcFace { wall, face } => {
                    w(wall)?.map(|wall| DimRef::ArcFace { wall, face })
                }
                DimRef::WallLevel { wall, top } => {
                    w(wall)?.map(|wall| DimRef::WallLevel { wall, top })
                }
                DimRef::GridAt { grid, wall, side } => match (self.resolve("grid", grid)?, w(wall)?) {
                    (Some(grid), Some(wall)) => Some(DimRef::GridAt { grid, wall, side }),
                    _ => None,
                },
            };
            let Some(m) = m else { return Ok(None) };
            out.push(refs_text(&[m]));
        }
        Ok(Some(out.join(";")))
    }

    /// Wall of the level under point `p` with room for `opening`, over its whole height and under
    /// the wall top; without one any wall there: (id, along the axis, sill). `foot`: the height of
    /// the sill over the level, for a wall whose base lies elsewhere; else the sill is kept.
    fn find_wall(
        &self,
        level: i64,
        p: (f64, f64),
        opening: Option<&crate::OpeningSpec>,
        foot: Option<f64>,
    ) -> Result<Option<(i64, f64, f64)>, Error> {
        let w = opening.map_or(0.0, |o| o.width);
        let mut st = self.db.prepare_cached(
            "SELECT id,ax,ay,bx,by,COALESCE(bulge,0),COALESCE(base_offset,0) FROM wall WHERE level=?1 ORDER BY id",
        )?;
        let walls = st
            .query_map([level], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, f64>(5)?,
                    r.get::<_, f64>(6)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut best: Option<(f64, i64, f64, f64)> = None;
        for (id, ax, ay, bx, by, bulge, base) in walls {
            let sill = foot.map_or(opening.map_or(0.0, |o| o.sill), |z| z - base);
            if foot.is_some() && sill < -1e-6 {
                continue;
            }
            let (ux, uy) = (bx - ax, by - ay);
            let len = ux.hypot(uy);
            if len < 1e-9 {
                continue;
            }
            // place along the axis, distance from it, axis length, and what the hole of an opening
            // needs beyond its width on a curve
            let (t, d, len, m) = if bulge != 0.0 {
                let Some((arc, o0, o1)) = crate::walls::arc_and_faces(self.db, id)? else {
                    continue;
                };
                let q = ddc_geom::v2(p.0, p.1);
                let m = if w > 0.0 { arc.opening_margin(w, o0, o1) } else { 0.0 };
                (arc.param_of(q), ((q - arc.center).len() - arc.radius).abs(), arc.length(), m)
            } else {
                let t = ((p.0 - ax) * ux + (p.1 - ay) * uy) / len;
                (t, ((p.0 - ax) * uy - (p.1 - ay) * ux).abs() / len, len, 0.0)
            };
            let start = t - w * 0.5;
            if d > REHOST_DIST || start < m - 1e-9 || start + w > len - m + 1e-9 {
                continue;
            }
            if let Some(o) = opening {
                let o = crate::OpeningSpec { along: start, sill, ..o.clone() };
                let taken: bool = self
                    .db
                    .prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM opening WHERE wall=?1 AND along < ?3-1e-6 AND ?2 < along+width-1e-6 \
                         AND sill < ?5-1e-6 AND ?4 < sill+height-1e-6)",
                    )?
                    .query_row(rusqlite::params![id, start, start + w, o.sill, o.sill + o.height], |r| r.get(0))?;
                if taken {
                    continue;
                }
                match crate::opening_gaps::under_top(self.db, id, None, &o) {
                    Err(Error::OpeningOutsideHost { .. }) => continue,
                    fits => fits?,
                }
            }
            if best.map_or(true, |b| d < b.0) {
                best = Some((d, id, start, sill));
            }
        }
        Ok(best.map(|b| (b.1, b.2, b.3)))
    }

    /// New host of what stood `z` above the base of wall `old`: a wall of the level, else the
    /// nearest lower one that reaches over it: (id, along the axis, height over its base).
    fn find_host(
        &self,
        level: i64,
        p: (f64, f64),
        old: i64,
        opening: Option<&crate::OpeningSpec>,
        z: f64,
    ) -> Result<Option<(i64, f64, f64)>, Error> {
        if let Some((w, a, _)) = self.find_wall(level, p, opening, None)? {
            return Ok(Some((w, a, z)));
        }
        let Some(elev) = self.elev_of(level)? else { return Ok(None) };
        let foot = elev + self.hosts.get(&old).map_or(0.0, |h| h.7) + z;
        let point = crate::OpeningSpec { along: 0.0, width: 0.0, sill: z, height: 0.0, kind: "opening".into() };
        let o = opening.unwrap_or(&point);
        for (l, e) in crate::views::levels_below_through(self.db, elev, foot + o.height - 1e-6)?.into_iter().rev() {
            if let Some(found) = self.find_wall(l, p, Some(o), Some(foot - e))? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    fn src_point(&self, wall: i64, along: f64) -> Option<(f64, f64)> {
        host_point(self.hosts.get(&wall)?, along)
    }

    /// Slab or ceiling of the level whose outline contains the point.
    fn find_area(&self, t: &str, level: i64, p: (f64, f64)) -> Result<Option<i64>, Error> {
        let vt = format!("{t}_vertex");
        let mut st = self
            .db
            .prepare_cached(&format!("SELECT id FROM {t} WHERE level=?1 ORDER BY id"))?;
        let ids = st
            .query_map([level], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for id in ids {
            let mut v = self.db.prepare_cached(&format!(
                "SELECT x,y FROM {vt} WHERE {t}=?1 AND ring=0 ORDER BY idx"
            ))?;
            let ring = v
                .query_map([id], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut inside = false;
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
                {
                    inside = !inside;
                }
            }
            if inside {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn skip(&mut self, t: &str, id: i64, why: &str) {
        self.report
            .skipped
            .push((t.to_string(), id, why.to_string()));
    }

    /// Snapshot row in target coordinates and ids; `None` if it cannot be placed.
    /// An opening's number is its own: a copy gets none while the number is in use, and an
    /// instance updated from a group definition keeps the one it has.
    fn mark_is_held(&self, cols: &[String], row: &[Value]) -> Result<bool, Error> {
        let at = |c: &str| cols.iter().position(|x| x == c).map(|i| &row[i]);
        if at("kind").and_then(text) != Some("opening") || at("key").and_then(text) != Some("mark") {
            return Ok(false);
        }
        let Some(value) = at("value") else { return Ok(false) };
        let sql = "SELECT 1 FROM prop p JOIN opening o ON o.id=p.ref \
                   WHERE p.kind='opening' AND p.key='mark' AND p.value=?1";
        Ok(self.db.prepare_cached(sql)?.exists([value])?)
    }

    /// Whether a variant membership goes along: a paste from this project into an option that
    /// is still there. A group definition leaves each instance in the variant it is in.
    fn variant_holds(&self, cols: &[String], row: &[Value]) -> Result<bool, Error> {
        let option = cols.iter().position(|c| c == "option_id").and_then(|i| int(&row[i]));
        let Some(option) = option else { return Ok(false) };
        if self.clip.project == THIS_MODEL || !self.same_project {
            return Ok(false);
        }
        Ok(self.db.prepare_cached("SELECT 1 FROM design_option WHERE id=?1")?.exists([option])?)
    }

    fn place(
        &mut self,
        s: &Spec,
        cols: &[String],
        notnull: &HashMap<String, bool>,
        row: &[Value],
    ) -> Result<Option<Vec<Value>>, Error> {
        let at = |c: &str| cols.iter().position(|x| x == c);
        let required = |c: &str| notnull.get(c).copied().unwrap_or(false);
        let id =
            s.id.and_then(|c| at(c))
                .and_then(|i| int(&row[i]))
                .unwrap_or(0);
        if let Some(why) = self.level_rule(s.t, id) {
            self.skip(s.t, id, why);
            return Ok(None);
        }
        let imported = |k: usize| text(&row[k]) == Some(crate::keys::IMPORT_MADE_PROP);
        if s.t == "prop"
            && (at("key").is_some_and(imported) || self.key_is_held(cols, row)? || self.mark_is_held(cols, row)?)
        {
            return Ok(None);
        }
        // pasted elements are built in the current phase, and an instance keeps its own
        if s.t == "elem_phase" || (s.t == "option_member" && !self.variant_holds(cols, row)?) {
            return Ok(None);
        }
        let mut v = row.to_vec();
        // levels
        let (mut src, mut dst) = (None, None);
        for c in s.levels {
            let Some(i) = at(c) else { continue };
            let Some(old) = int(&v[i]) else { continue };
            match self.levels.get(&old).copied() {
                Some(n) => {
                    v[i] = Value::Integer(n);
                    if src.is_none() {
                        src = Some(old);
                        dst = Some(n);
                    }
                }
                None if required(c) => return Ok(None),
                None => v[i] = Value::Null,
            }
        }
        let base_elev = match dst {
            Some(d) => self.elev_of(d)?,
            None => None,
        };
        for c in s.tops {
            let Some(i) = at(c) else { continue };
            let Some(old) = int(&v[i]) else { continue };
            // a top measured from the element's own level stays so
            if let (true, Some(d)) = (Some(old) == src, dst) {
                v[i] = Value::Integer(d);
                continue;
            }
            let mapped = self.levels.get(&old).copied();
            let above = match (mapped, base_elev) {
                (Some(m), Some(b)) => self.elev_of(m)?.is_some_and(|e| e > b + 1e-6),
                (Some(_), None) => true,
                _ => false,
            };
            let next = if above {
                mapped
            } else {
                let b = base_elev.unwrap_or(f64::MIN);
                let all = self.all_levels()?;
                let up = all.iter().find(|l| l.1 > b + 1e-6).map(|l| l.0);
                up
            };
            if let Some(n) = next {
                v[i] = Value::Integer(n);
                continue;
            }
            // no level above: the element keeps its height, measured from its own level
            // (a ramp without a top level: from its base)
            let off = at("top_offset").filter(|_| s.t != "beam");
            let rise = src.and_then(|l| Some(self.src_elev.get(&old)? - self.src_elev.get(&l)?));
            if let (Some(o), Some(rise)) = (off, rise) {
                let base = at("base_offset").filter(|_| s.t == "ramp").and_then(|b| num(&v[b])).unwrap_or(0.0);
                v[o] = Value::Real(num(&v[o]).unwrap_or(0.0) + rise - base);
            }
            v[i] = match dst {
                _ if !required(c) => Value::Null,
                Some(d) if off.is_some() => Value::Integer(d),
                _ => return Ok(None),
            };
        }
        let dz = match (src.and_then(|l| self.src_elev.get(&l).copied()), base_elev) {
            (Some(a), Some(b)) => b - a,
            _ => 0.0,
        };
        // lookups
        for (c, d) in s.dicts {
            let Some(i) = at(c) else { continue };
            let Some(old) = int(&v[i]) else { continue };
            match self.dicts.get(d).and_then(|m| m.get(&old)).copied() {
                Some(n) => v[i] = Value::Integer(n),
                None if required(c) => return Ok(None),
                None => v[i] = Value::Null,
            }
        }
        // hosts
        let (dx, dy) = (self.dx, self.dy);
        let mut hosted_local = false;
        if s.t == "comp" {
            hosted_local = at("host_wall").and_then(|i| int(&v[i])).is_some();
            if !self.place_comp(cols, &mut v, dst)? {
                self.skip(s.t, id, "host");
                return Ok(None);
            }
        } else if s.t == "opening" {
            if !self.place_opening(cols, &mut v)? {
                self.skip(s.t, id, "host");
                return Ok(None);
            }
        } else {
            for (c, parent) in s.owns {
                let Some(i) = at(c) else { continue };
                let Some(old) = int(&v[i]) else { continue };
                if s.t == "mass_bool" && old == GONE {
                    continue;
                }
                // a skylight moved along its own level stays on the roof it was copied from
                let owner = if s.t == "skylight" { self.resolve(parent, old)? } else { self.resolve_owner(parent, old)? };
                match owner {
                    Some(n) => v[i] = Value::Integer(n),
                    None if required(c) || matches!(s.t, "railing" | "mass_bool") => {
                        if s.id.is_some() {
                            self.skip(s.t, id, "host");
                        }
                        return Ok(None);
                    }
                    None => {
                        v[i] = Value::Null;
                        levels::free_footing(s.t, cols, &mut v);
                    }
                }
            }
        }
        for (c, parent) in s.refs {
            let Some(i) = at(c) else { continue };
            let Some(old) = int(&v[i]) else { continue };
            match self.resolve(parent, old)? {
                Some(n) => v[i] = Value::Integer(n),
                None if required(c) => return Ok(None),
                None => v[i] = Value::Null,
            }
        }
        if let Some((kc, rc)) = s.poly {
            let (Some(ki), Some(ri)) = (at(kc), at(rc)) else {
                return Ok(None);
            };
            let (Some(k), Some(old)) = (text(&v[ki]).map(str::to_string), int(&v[ri])) else {
                return Ok(None);
            };
            let Some(n) = kind_table(s, &k).and_then(|t| self.lookup(t, old)) else {
                if s.id.is_some() {
                    self.skip(s.t, id, "host");
                }
                return Ok(None);
            };
            v[ri] = Value::Integer(n);
        }
        match s.t {
            "mass_host" => {
                let Some(i) = at("mass") else { return Ok(None) };
                let Some(n) = int(&v[i]).and_then(|m| self.lookup("mass", m)) else {
                    return Ok(None);
                };
                v[i] = Value::Integer(n);
            }
            "solid_host" => {
                let (Some(ki), Some(ri)) = (at("kind"), at("ref")) else {
                    return Ok(None);
                };
                let (Some(k), Some(old)) = (text(&v[ki]).map(str::to_string), int(&v[ri])) else {
                    return Ok(None);
                };
                let Some(n) = self.resolve(&k, old)? else {
                    return Ok(None);
                };
                v[ri] = Value::Integer(n);
            }
            "brace" => {
                for (hc, rc) in [("host_a", "ref_a"), ("host_b", "ref_b")] {
                    let (Some(hi), Some(ri)) = (at(hc), at(rc)) else {
                        continue;
                    };
                    let (Some(h), Some(old)) = (text(&v[hi]).map(str::to_string), int(&v[ri]))
                    else {
                        continue;
                    };
                    match self.resolve(&h, old)? {
                        Some(n) => v[ri] = Value::Integer(n),
                        None => {
                            v[hi] = Value::Null;
                            v[ri] = Value::Null;
                        }
                    }
                }
            }
            "geom_join" => {
                for (kc, rc) in [("winner_kind", "winner"), ("loser_kind", "loser")] {
                    let (Some(ki), Some(ri)) = (at(kc), at(rc)) else {
                        return Ok(None);
                    };
                    let (Some(k), Some(old)) = (text(&v[ki]).map(str::to_string), int(&v[ri]))
                    else {
                        return Ok(None);
                    };
                    let Some(n) = self.lookup(&k, old) else {
                        return Ok(None);
                    };
                    v[ri] = Value::Integer(n);
                }
            }
            "grid" | "ref_plane" | "view_def" => {
                if let Some(i) = at("name") {
                    if let Some(n) = text(&v[i]).map(str::to_string) {
                        // a live axis or plane of a group instance keeps its own name
                        let live = self.existing.contains(&(s.t.to_string(), id));
                        let name = match self.lookup(s.t, id).filter(|_| live) {
                            Some(l) => self
                                .db
                                .prepare_cached(&format!("SELECT name FROM {} WHERE id=?1", s.t))?
                                .query_row([l], |r| r.get::<_, String>(0))?,
                            None if s.t == "grid" => self.free_name("grid", "name", &n)?,
                            None => crate::datum::next_free(self.db, s.t, &n)?,
                        };
                        v[i] = Value::Text(name);
                    }
                }
            }
            "prop" if at("key").and_then(|i| text(&v[i])) == Some(crate::CEILING_GRID) => {
                if let Some(i) = at("value") {
                    if let Some(t) = text(&v[i]).and_then(|t| crate::ceiling_grid::shifted(t, dx, dy)) {
                        v[i] = Value::Text(t);
                    }
                }
            }
            "anno" => {
                let (Some(ki), Some(ri)) = (at("view_kind"), at("view_id")) else {
                    return Ok(None);
                };
                let plan = text(&v[ki]) == Some("plan");
                let mapped = int(&v[ri]).and_then(|l| self.levels.get(&l).copied());
                match mapped {
                    Some(n) if plan => v[ri] = Value::Integer(n),
                    // a section or a sheet shows the same place: a second copy would hide the first
                    _ if !plan && self.same_project && !self.by_level => {}
                    _ => {
                        self.skip(s.t, id, "view");
                        return Ok(None);
                    }
                }
            }
            _ => {}
        }
        // coordinates
        if !hosted_local {
            for (xc, yc) in s.xy {
                if let (Some(xi), Some(yi)) = (at(xc), at(yc)) {
                    if let Some(x) = num(&v[xi]) {
                        v[xi] = Value::Real(x + dx);
                    }
                    if let Some(y) = num(&v[yi]) {
                        v[yi] = Value::Real(y + dy);
                    }
                }
            }
        }
        if s.t == "comp" && !hosted_local {
            if let (Some(xi), Some(yi)) = (at("x"), at("y")) {
                if let (Some(x), Some(y)) = (num(&v[xi]), num(&v[yi])) {
                    v[xi] = Value::Real(x + dx);
                    v[yi] = Value::Real(y + dy);
                }
            }
        }
        for (c, tx) in s.tx {
            let Some(i) = at(c) else { continue };
            let Some(t) = text(&v[i]).map(str::to_string) else {
                continue;
            };
            if t.trim().is_empty() {
                continue;
            }
            let new = match tx {
                Tx::Slope => {
                    let mut p = crate::slabs::parse_slope(&t)?;
                    p.p0.x += dx;
                    p.p0.y += dy;
                    Some(crate::slabs::slope_text(&p))
                }
                Tx::PairsJson => translate_pairs(&t, dx, dy),
                Tx::Ring => translate_ring(&t, dx, dy),
                Tx::Lines3 => translate_lines3(&t, dx, dy, 0.0),
                Tx::Points3 => translate_lines3(&t, dx, dy, dz),
                Tx::Sketch => translate_sketch(&t, dx, dy),
                Tx::Shape => translate_shape(&t, dx, dy),
                Tx::Form if dx == 0.0 && dy == 0.0 => Some(t.clone()),
                Tx::Form => Some(translate_form(&t, dx, dy)?),
                Tx::CommaPairs => translate_comma(&t, dx, dy),
                Tx::AnnoJson => translate_anno(&t, dx, dy),
                Tx::SplineAxis => crate::wall_spline::translate_axis(&t, dx, dy),
                Tx::DimRefs => self.map_dim_refs(&t)?,
                Tx::Hosts => {
                    let hosts: Vec<i64> = serde_json::from_str(&t).unwrap_or_default();
                    let k = at("host_kind")
                        .and_then(|i| text(&v[i]))
                        .unwrap_or("")
                        .to_string();
                    let m: Option<Vec<i64>> = hosts.iter().map(|h| self.lookup(&k, *h)).collect();
                    m.filter(|x| !x.is_empty())
                        .and_then(|x| serde_json::to_string(&x).ok())
                }
                Tx::Walls => {
                    let m: Option<Vec<i64>> = parse_ids(&t)
                        .and_then(|w| w.iter().map(|x| self.lookup("wall", *x)).collect());
                    m.map(|x| x.iter().map(i64::to_string).collect::<Vec<_>>().join(" "))
                }
            };
            match new {
                Some(n) => v[i] = Value::Text(n),
                None => {
                    if s.id.is_some() && !matches!(tx, Tx::Walls) {
                        self.skip(s.t, id, "refs");
                    }
                    return Ok(None);
                }
            }
        }
        Ok(Some(v))
    }

    /// An element key names one element: a copy of an element that is still there gets none,
    /// an element cut and pasted back keeps its own.
    fn key_is_held(&self, cols: &[String], row: &[Value]) -> Result<bool, Error> {
        let at = |c: &str| cols.iter().position(|x| x == c).map(|i| &row[i]);
        let key = at("key").and_then(text).unwrap_or("");
        if key != crate::keys::KEY_PROP && key != crate::keys::MINTED_PROP {
            return Ok(false);
        }
        let Some(value) = at("value") else { return Ok(false) };
        let holders: Vec<(String, i64)> = self
            .db
            .prepare_cached("SELECT kind,ref FROM prop WHERE key=?1 AND value=?2")?
            .query_map(rusqlite::params![key, value], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (kind, id) in holders {
            let Some(t) = spec(&kind).filter(|s| s.id == Some("id")).map(|s| s.t) else { continue };
            if row_exists(self.db, t, id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Standalone opening: the wall in the snapshot or the nearest suitable one on the target level.
    fn place_opening(&mut self, cols: &[String], v: &mut [Value]) -> Result<bool, Error> {
        let at = |c: &str| cols.iter().position(|x| x == c);
        let (Some(wi), Some(ai), Some(wd), Some(si)) = (at("wall"), at("along"), at("width"), at("sill")) else {
            return Ok(false);
        };
        let Some(old) = int(&v[wi]) else {
            return Ok(false);
        };
        if let Some(n) = self.lookup("wall", old) {
            v[wi] = Value::Integer(n);
            return Ok(true);
        }
        let (Some(along), Some(width)) = (num(&v[ai]), num(&v[wd])) else {
            return Ok(false);
        };
        let of = |c: &str| at(c).and_then(|i| num(&v[i]));
        let (Some(sill), Some(height)) = (of("sill"), of("height")) else {
            return Ok(false);
        };
        let kind = at("kind").and_then(|i| text(&v[i])).unwrap_or("door").to_string();
        let spec = crate::OpeningSpec { along, width, sill, height, kind };
        let Some(p) = self.src_point(old, along + width * 0.5) else {
            return Ok(false);
        };
        let Some(level) = self.host_level(old) else {
            return Ok(false);
        };
        let to = (p.0 + self.dx, p.1 + self.dy);
        let Some((w, a, sill)) = self.find_host(level, to, old, Some(&spec), sill)? else {
            return Ok(false);
        };
        v[wi] = Value::Integer(w);
        v[ai] = Value::Real(a);
        v[si] = Value::Real(sill);
        Ok(true)
    }

    /// Target level for an opening without a wall: where its wall's level landed, otherwise the snapshot anchor.
    fn host_level(&self, wall: i64) -> Option<i64> {
        let own = self.hosts.get(&wall).and_then(|h| h.5);
        own.and_then(|l| self.levels.get(&l).copied()).or_else(|| {
            self.clip
                .base_level
                .and_then(|b| self.levels.get(&b).copied())
        })
    }

    /// Opening of the snapshot that a component at `x`, `z` of wall `wall` fills.
    fn filled_opening(&self, wall: i64, x: f64, z: f64) -> Option<i64> {
        let r = self.clip.rows("opening")?;
        let at = |c: &str| r.cols.iter().position(|n| n == c);
        let (i, w, a, b, s) = (at("id")?, at("wall")?, at("along")?, at("width")?, at("sill")?);
        let row = r.rows.iter().find(|r| {
            let here = |v: Option<f64>, p: f64| v.is_some_and(|v| (v - p).abs() < 0.005);
            int(&r[w]) == Some(wall)
                && here(num(&r[a]).zip(num(&r[b])).map(|(a, b)| a + b * 0.5), x)
                && here(num(&r[s]), z)
        })?;
        int(&row[i])
    }

    /// Puts a component row on wall `to`: (id, along the axis, height over its base), with its level.
    fn hang(&self, cols: &[String], v: &mut [Value], to: (i64, f64, f64)) -> Result<(), Error> {
        let level: i64 = self.db.query_row("SELECT level FROM wall WHERE id=?1", [to.0], |r| r.get(0))?;
        for (c, x) in [
            ("host_wall", Value::Integer(to.0)),
            ("x", Value::Real(to.1)),
            ("z", Value::Real(to.2)),
            ("level", Value::Integer(level)),
        ] {
            if let Some(i) = cols.iter().position(|n| n == c) {
                v[i] = x;
            }
        }
        Ok(())
    }

    fn place_comp(
        &mut self,
        cols: &[String],
        v: &mut [Value],
        dst: Option<i64>,
    ) -> Result<bool, Error> {
        let at = |c: &str| cols.iter().position(|x| x == c);
        let (Some(xi), Some(yi)) = (at("x"), at("y")) else {
            return Ok(false);
        };
        let (Some(x), Some(y)) = (num(&v[xi]), num(&v[yi])) else {
            return Ok(false);
        };
        if let Some(i) = at("host_wall") {
            if let Some(old) = int(&v[i]) {
                if let Some(n) = self.lookup("wall", old) {
                    v[i] = Value::Integer(n);
                    return Ok(true);
                }
                // the body of a door or window goes where its opening went, or not at all
                let z = at("z").and_then(|i| num(&v[i])).unwrap_or(0.0);
                if let Some(o) = self.filled_opening(old, x, z) {
                    let Some(o) = self.lookup("opening", o) else {
                        return Ok(false);
                    };
                    let to = self.db.query_row(
                        "SELECT wall,along+width/2,sill FROM opening WHERE id=?1",
                        [o],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?;
                    self.hang(cols, v, to)?;
                    return Ok(true);
                }
                if self.in_place && self.alive("wall", old)? {
                    return Ok(true);
                }
                let (Some(p), Some(level)) = (self.src_point(old, x), dst) else {
                    return Ok(false);
                };
                let to = (p.0 + self.dx, p.1 + self.dy);
                let Some(to) = self.find_host(level, to, old, None, z)? else {
                    return Ok(false);
                };
                self.hang(cols, v, to)?;
                return Ok(true);
            }
        }
        for (c, t) in [("host_slab", "slab"), ("host_ceiling", "ceiling")] {
            let Some(i) = at(c) else { continue };
            let Some(old) = int(&v[i]) else { continue };
            let n = match self.resolve_owner(t, old)? {
                Some(n) => Some(n),
                None => match dst {
                    Some(level) => self.find_area(t, level, (x + self.dx, y + self.dy))?,
                    None => None,
                },
            };
            let Some(n) = n else { return Ok(false) };
            v[i] = Value::Integer(n);
        }
        if let Some((i, old)) = at("host_roof").and_then(|i| Some((i, int(&v[i])?))) {
            let n = match (self.resolve_owner("roof", old)?, dst) {
                (Some(n), _) => n,
                (None, Some(level)) => match crate::roof_host::over(self.db, level, x + self.dx, y + self.dy)? {
                    Some((n, _)) => n,
                    None => return Ok(false),
                },
                _ => return Ok(false),
            };
            v[i] = Value::Integer(n);
        }
        Ok(true)
    }

    /// Deletes id-less child rows of live elements: the instance being updated gets them anew.
    fn clear_children(&self, s: &Spec, snaps: &mut Snapshots) -> Result<(), Error> {
        let owner_col: Option<(&str, &str)> = s.owns.first().copied();
        for (t, m) in &self.map {
            for (old, new) in m {
                if !self.existing.contains(&(t.clone(), *old)) {
                    continue;
                }
                // an instance's own phase and variant are no part of the definition
                if s.t == "elem_phase" || s.t == "option_member" {
                    continue;
                }
                if s.t == "mass_host" {
                    // a shape attachment outside the instance is not its own: the snapshot neither carries nor restores it
                    let own: Vec<i64> = self
                        .map
                        .get("mass")
                        .map_or(vec![], |m| m.values().copied().collect());
                    let rows: Vec<(i64, i64)> = {
                        let mut st = self.db.prepare_cached(
                            "SELECT rowid,mass FROM mass_host WHERE kind=?1 AND ref=?2",
                        )?;
                        let v = st
                            .query_map(rusqlite::params![t, new], |r| Ok((r.get(0)?, r.get(1)?)))?
                            .collect::<Result<Vec<_>, _>>()?;
                        v
                    };
                    for (rowid, _) in rows.into_iter().filter(|x| own.contains(&x.1)) {
                        snaps.save(self.db, "mass_host", "rowid", rowid)?;
                        self.db
                            .execute("DELETE FROM mass_host WHERE rowid=?1", [rowid])?;
                    }
                } else if let Some((kc, rc)) = s.poly {
                    let n: i64 = self.db.query_row(
                        &format!("SELECT count(*) FROM {} WHERE {kc}=?1 AND {rc}=?2", s.t),
                        rusqlite::params![t, new],
                        |r| r.get(0),
                    )?;
                    if n > 0 {
                        snaps.save(self.db, s.t, rc, *new)?;
                        snaps.push_front(
                            &format!("DELETE FROM {} WHERE {kc}=?1 AND {rc}=?2", s.t),
                            vec![Value::Text(t.clone()), Value::Integer(*new)],
                        );
                        // an instance's own door number is no part of the definition
                        let keep = if s.t == "prop" { " AND NOT (kind='opening' AND key='mark')" } else { "" };
                        self.db.execute(
                            &format!("DELETE FROM {} WHERE {kc}=?1 AND {rc}=?2{keep}", s.t),
                            rusqlite::params![t, new],
                        )?;
                    }
                } else if let Some((col, parent)) = owner_col {
                    if parent == t {
                        snaps.save(self.db, s.t, col, *new)?;
                        snaps.push_front(
                            &format!("DELETE FROM {} WHERE {col}=?1", s.t),
                            vec![Value::Integer(*new)],
                        );
                        self.db
                            .execute(&format!("DELETE FROM {} WHERE {col}=?1", s.t), [*new])?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Walks all snapshot tables. `snaps` is needed only when updating live rows.
    /// Insert and update are prepared once per table: everything runs in one `op` transaction.
    pub(crate) fn run(&mut self, snaps: &mut Snapshots) -> Result<(), Error> {
        let clip = self.clip;
        let db: &'a Connection = self.db;
        let total: usize = specs().filter_map(|s| clip.rows(s.t)).map(|r| r.rows.len()).sum();
        let mut seen = 0;
        for s in specs() {
            let Some(r) = clip.rows(s.t) else { continue };
            let first = seen;
            seen += r.rows.len();
            if !has_table(db, s.t)? {
                continue;
            }
            let target = columns(db, s.t)?;
            let notnull: HashMap<String, bool> = target.iter().cloned().collect();
            let keep: Vec<usize> = (0..r.cols.len())
                .filter(|i| notnull.contains_key(&r.cols[*i]))
                .collect();
            let idc = s.id.and_then(|c| r.cols.iter().position(|x| x == c));
            let names: Vec<&str> = keep
                .iter()
                .filter(|i| Some(**i) != idc)
                .map(|i| r.cols[*i].as_str())
                .collect();
            if s.id.is_none() && !self.existing.is_empty() {
                self.clear_children(s, snaps)?;
            }
            if names.is_empty() {
                continue;
            }
            let or_ignore = if s.poly.is_some() || matches!(s.t, "geom_join" | "mass_bool") {
                "OR IGNORE "
            } else {
                ""
            };
            let mut insert = db.prepare(&format!(
                "INSERT {or_ignore}INTO {}({}) VALUES ({})",
                s.t,
                names.join(","),
                vec!["?"; names.len()].join(",")
            ))?;
            let mut update = match s.id {
                Some(c) if self.existing.iter().any(|e| e.0 == s.t) => {
                    let set = names
                        .iter()
                        .map(|n| format!("{n}=?"))
                        .collect::<Vec<_>>()
                        .join(",");
                    Some(db.prepare(&format!("UPDATE {} SET {set} WHERE {c}=?", s.t))?)
                }
                _ => None,
            };
            for (k, row) in r.rows.iter().enumerate() {
                if self.counted {
                    crate::tick::step("paste", first + k, total)?;
                }
                let old = idc.and_then(|i| int(&row[i]));
                if old.is_some_and(|o| self.absent.contains(&(s.t.to_string(), o))) {
                    continue;
                }
                let Some(mut v) = self.place(s, &r.cols, &notnull, row)? else {
                    continue;
                };
                let args: Vec<Value> = keep
                    .iter()
                    .filter(|i| Some(**i) != idc)
                    .map(|i| std::mem::replace(&mut v[*i], Value::Null))
                    .collect();
                let live = old.filter(|o| self.existing.contains(&(s.t.to_string(), *o)));
                let (new, is_new) = match (live, s.id, update.as_mut()) {
                    (Some(o), Some(c), Some(u)) => {
                        let n = self.lookup(s.t, o).unwrap_or(o);
                        snaps.save(db, s.t, c, n)?;
                        let mut a = args;
                        a.push(Value::Integer(n));
                        // a room's number is its own, not the definition's
                        let number: Option<String> = if s.t == "room" {
                            db.query_row("SELECT number FROM room WHERE id=?1", [n], |r| r.get(0)).ok()
                        } else {
                            None
                        };
                        u.execute(params_from_iter(a.iter()))?;
                        if let Some(number) = number {
                            db.execute("UPDATE room SET number=?2 WHERE id=?1", rusqlite::params![n, number])?;
                        }
                        (n, false)
                    }
                    _ => {
                        if insert.execute(params_from_iter(args.iter()))? == 0 {
                            continue;
                        }
                        (db.last_insert_rowid(), true)
                    }
                };
                let Some(o) = old else { continue };
                // moved along a kept roof it has to fit there; in place it lies on its original
                if is_new && s.t == "skylight" && !self.in_place {
                    let roof: i64 = db.query_row("SELECT roof FROM skylight WHERE id=?1", [new], |r| r.get(0))?;
                    let kept = !self.map.get("roof").is_some_and(|m| m.values().any(|&r| r == roof));
                    if kept && !crate::roof_edge::skylight_fits(db, new)? {
                        db.execute("DELETE FROM skylight WHERE id=?1", [new])?;
                        continue;
                    }
                }
                if is_new {
                    self.map.entry(s.t.to_string()).or_default().insert(o, new);
                    if s.t == "room" && number_taken(db, new)? {
                        crate::rooms::renumber_copy(db, new)?;
                    }
                }
                self.after_row(s, row, &r.cols, new)?;
            }
        }
        let told: HashSet<(String, i64)> = self
            .report
            .skipped
            .iter()
            .map(|x| (x.0.clone(), x.1))
            .collect();
        for (t, id) in &clip.roots {
            match self.lookup(t, *id) {
                Some(n) => self.report.created.push((t.clone(), n)),
                None => {
                    let key = (t.clone(), *id);
                    if !told.contains(&key) && !self.absent.contains(&key) {
                        self.report
                            .skipped
                            .push((t.clone(), *id, "host".to_string()));
                    }
                }
            }
        }
        Ok(())
    }

    /// Bodies with coordinates inside blobs and definitions are carried over by their own functions.
    fn after_row(&self, s: &Spec, row: &[Value], cols: &[String], new: i64) -> Result<(), Error> {
        let (dx, dy) = (self.dx, self.dy);
        match s.t {
            "mesh" => {
                let dz = match cols
                    .iter()
                    .position(|c| c == "level")
                    .and_then(|i| int(&row[i]))
                {
                    Some(old) => match (self.src_elev.get(&old), self.levels.get(&old)) {
                        (Some(a), Some(n)) => self.elev_of(*n)?.map_or(0.0, |b| b - a),
                        _ => 0.0,
                    },
                    None => 0.0,
                };
                if dx != 0.0 || dy != 0.0 || dz != 0.0 {
                    crate::meshes::xf_mesh(self.db, new, IDENT, (dx, dy), dz)?;
                }
            }
            "solid" if dx != 0.0 || dy != 0.0 => {
                crate::solids::transform(self.db, new, IDENT, (dx, dy))?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl Paster<'_> {
    fn keep_phases(&self, snaps: &mut Snapshots) -> Result<(), Error> {
        let Some(r) = self.clip.rows("elem_phase") else { return Ok(()) };
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        let (Some(k), Some(i), Some(c), Some(d)) = (at("kind"), at("ref"), at("created"), at("demolished")) else {
            return Ok(());
        };
        for row in &r.rows {
            let (Some(kind), Some(created)) = (text(&row[k]), int(&row[c])) else { continue };
            let Some(new) = int(&row[i]).and_then(|old| self.lookup(kind, old)) else { continue };
            let e = crate::phases::ElemPhase { created, demolished: int(&row[d]) };
            crate::phases::put_phase_in_batch(self.db, snaps, kind, new, e)?;
        }
        Ok(())
    }

    /// `phases_missing` and `demolition_dropped` of the report, in the order of the source's phases.
    fn lost_phases(&self) -> Result<[Vec<(String, usize)>; 2], Error> {
        let (Some(of), Some(phases)) = (self.clip.rows("elem_phase"), self.clip.dict_rows("phase")) else {
            return Ok(Default::default());
        };
        if !has_table(self.db, "phase")? {
            return Ok(Default::default());
        }
        let here = crate::phases::load_phases(self.db)?;
        let get = |r: &ClipRows, row: &[Value], c: &str| -> Option<Value> {
            r.cols.iter().position(|x| x == c).map(|i| row[i].clone())
        };
        let num = |r: &ClipRows, row: &[Value], c: &str| get(r, row, c).as_ref().and_then(int);
        let mut out = [vec![], vec![]];
        for p in &phases.rows {
            let name = get(phases, p, "name");
            let (Some(id), Some(name)) = (num(phases, p, "id"), name.as_ref().and_then(text)) else { continue };
            let known = self.same_project || crate::phases::find_phase(&here, name).is_some();
            let lost: &[&str] = if known { &["demolished"] } else { &["created", "demolished"] };
            let placed = |e: &&Vec<Value>| {
                let kind = get(of, e, "kind");
                let host = kind.as_ref().and_then(text).zip(num(of, e, "ref"));
                host.is_some_and(|(k, i)| self.lookup(k, i).is_some())
                    && lost.iter().any(|c| num(of, e, c) == Some(id))
            };
            let n = of.rows.iter().filter(placed).count();
            if n > 0 {
                out[usize::from(known)].push((num(phases, p, "seq").unwrap_or(0), name.to_string(), n));
            }
        }
        Ok(out.map(|mut v| {
            v.sort();
            v.into_iter().map(|(_, name, n)| (name, n)).collect()
        }))
    }
}

/// Whether another room of its level has the number of room `id`.
fn number_taken(db: &Connection, id: i64) -> Result<bool, Error> {
    let sql = "SELECT 1 FROM room a JOIN room b ON b.level=a.level AND b.number=a.number AND b.id<>a.id \
               WHERE a.id=?1 AND a.number<>''";
    Ok(db.prepare_cached(sql)?.exists([id])?)
}

fn paste_in(
    db: &Connection,
    snaps: &mut Snapshots,
    clip: &Clip,
    o: &PasteOpts,
    by_level: bool,
) -> Result<PasteReport, Error> {
    let mut p = Paster::new(db, clip, o)?;
    p.counted = true;
    if by_level {
        p.by_level = true;
        // a copy on another level never joins the host or the neighbours of the original
        p.keep_refs = false;
        p.in_place = false;
    }
    p.paste_materials()?;
    p.run(snaps)?;
    p.lift_terrains()?;
    p.paste_mesh_materials()?;
    let left = crate::floor_loads::insert(db, &clip.loads, &p.pairs())?;
    crate::groups::paste_instances(db, snaps, clip, &p, o)?;
    crate::gap_rule::pasted(db, snaps, &clip.gaps, &p.new_pairs())?;
    p.report.skipped.extend(left);
    [p.report.phases_missing, p.report.demolition_dropped] = p.lost_phases()?;
    if clip.keep_phases && p.same_project {
        p.keep_phases(snaps)?;
        p.report.demolition_dropped.clear();
    }
    if by_level {
        let left = crate::area_scheme::paste(db, snaps, &clip.areas, |l| p.level_of(l))?;
        let why = |id| (crate::area_scheme::SKIPPED_AREA.to_string(), id, crate::area_scheme::SKIP_OVERLAP.to_string());
        p.report.skipped.extend(left.into_iter().map(why));
    }
    Ok(p.report)
}

impl Model {
    /// Snapshot of the selection with dependent rows; the model file is unchanged.
    pub fn clip_copy(&self, items: &[(&str, i64)]) -> Result<Clip, Error> {
        let mut clip = snapshot(&self.db, items, SnapOpts { relations: true })?;
        clip.gaps = crate::gap_rule::of_clip(&self.db, &clip.tables)?;
        clip.areas = crate::area_scheme::of_storeys(&self.db, items, clip.levels.iter().map(|l| l.0))?;
        Ok(clip)
    }

    /// Snapshot and delete: one undo step.
    pub fn clip_cut(&mut self, items: &[(&str, i64)]) -> Result<Clip, Error> {
        let clip = self.clip_copy(items)?;
        self.delete_items("wall_cut", items)?;
        Ok(clip)
    }

    /// Pastes a snapshot as one journal entry; an empty paste is an error with no undo step.
    pub fn clip_paste(&mut self, clip: &Clip, o: &PasteOpts) -> Result<PasteReport, Error> {
        self.clip_paste_many(clip, std::slice::from_ref(o), false)
    }

    /// Whether an aligned paste puts `clip` on `level`: elements of one floor of this project,
    /// and another floor than `level`. Else they keep their own floors.
    pub fn clip_goes_to(&self, clip: &Clip, level: i64) -> Result<bool, Error> {
        let items: Vec<(&str, i64)> = clip.roots.iter().map(|(k, i)| (k.as_str(), *i)).collect();
        let floors: HashSet<i64> = floors_of(clip, &items).into_iter().map(|f| f.1).collect();
        Ok(floors.len() == 1 && !floors.contains(&level) && same_project(&self.db, clip)?)
    }

    /// Paste onto selected levels: copy a floor onto several floors at once, one undo step.
    /// What has no level or lives only in its host is skipped with a reason (`clip::levels`).
    pub fn clip_paste_levels(&mut self, clip: &Clip, levels: &[i64]) -> Result<PasteReport, Error> {
        // on the source floor of the same model the copy would land on top of the original
        let same = same_project(&self.db, clip)?;
        let opts: Vec<PasteOpts> = levels
            .iter()
            .filter(|l| !(same && clip.base_level == Some(**l)))
            .map(|l| PasteOpts {
                dx: 0.0,
                dy: 0.0,
                level: PlaceLevel::Base(*l),
            })
            .collect();
        if opts.is_empty() && !levels.is_empty() {
            return invalid(SAME_LEVEL);
        }
        self.clip_paste_many(clip, &opts, true)
    }

    /// [`Model::clip_paste_levels`] onto one level with a shift `by` in plan.
    pub fn clip_paste_storey(&mut self, clip: &Clip, level: i64, by: (f64, f64)) -> Result<PasteReport, Error> {
        let o = PasteOpts { dx: by.0, dy: by.1, level: PlaceLevel::Base(level) };
        self.clip_paste_many(clip, &[o], true)
    }

    fn clip_paste_many(
        &mut self,
        clip: &Clip,
        opts: &[PasteOpts],
        by_level: bool,
    ) -> Result<PasteReport, Error> {
        if clip.is_empty() || opts.is_empty() {
            return invalid("paste: clipboard is empty");
        }
        if clip.dict_rows("wall_layer_flag").is_some() {
            // a file of an earlier release has no place for the layer roles
            crate::wall_edit::ensure(&self.db)?;
        }
        let mut tables = write_tables(&self.db)?;
        tables.push("load");
        self.batch_in("wall_paste", &tables, |db, s| {
            let mut all = PasteReport::default();
            for (k, o) in opts.iter().enumerate() {
                let r = crate::tick::part(k, opts.len(), || paste_in(db, s, clip, o, by_level))?;
                all.created.extend(r.created);
                all.skipped.extend(r.skipped);
                for (dst, src) in [
                    (&mut all.phases_missing, r.phases_missing),
                    (&mut all.demolition_dropped, r.demolition_dropped),
                ] {
                    for (name, n) in src {
                        match dst.iter_mut().find(|p| p.0 == name) {
                            Some(p) => p.1 += n,
                            None => dst.push((name, n)),
                        }
                    }
                }
                for (dst, src) in [
                    (&mut all.materials_created, r.materials_created),
                    (&mut all.materials_differ, r.materials_differ),
                ] {
                    for n in src {
                        if !dst.contains(&n) {
                            dst.push(n);
                        }
                    }
                }
            }
            if all.created.is_empty() {
                return Err(levels::nothing_placed(clip, &all));
            }
            crate::constraints::verify(db)?;
            Ok(all)
        })
    }

    /// `delete_items` and the annotations of the view, as one step named `kind`.
    pub fn delete_items_and_annos(
        &mut self,
        kind: &str,
        items: &[(&str, i64)],
        annos: &[i64],
    ) -> Result<(), Error> {
        let both = |m: &mut Model| {
            // before their hosts: deleting an element may take its own annotations with it
            if !annos.is_empty() {
                m.delete_annos(annos)?;
            }
            m.delete_items(kind, items)
        };
        // a selection that is already gone: no step and no error, which `atomic` would answer
        let mut there = !annos.is_empty();
        for (t, id) in items {
            there = there || row_exists(&self.db, t, *id)?;
        }
        if !there {
            return Ok(());
        }
        // one write: a save on another connection finds all of it there or all of it gone
        if self.db.is_autocommit() {
            self.atomic(kind, both)
        } else {
            self.compound(kind, both)
        }
    }

    /// Deletes a heterogeneous selection in one undo step; items already removed by cascade are skipped.
    pub fn delete_items(&mut self, kind: &str, items: &[(&str, i64)]) -> Result<(), Error> {
        let items: Vec<(String, i64)> = items.iter().map(|(k, i)| ((*k).to_string(), *i)).collect();
        let several = items.len() > 1 && !self.loses_measured(&items)?;
        let delete = move |m: &mut Model| -> Result<(), Error> {
            // batches first: joins and quantities rebuild once, not once per element
            let mut walls: Vec<i64> = vec![];
            for (t, id) in &items {
                if t == "wall" && row_exists(&m.db, t, *id)? {
                    walls.push(*id);
                }
            }
            walls.sort_unstable();
            walls.dedup();
            if !walls.is_empty() {
                m.delete_walls(&walls)?;
            }
            let mut bodies: Vec<(&str, i64)> = vec![];
            for (t, id) in &items {
                if BATCHED_BODIES.contains(&t.as_str()) && row_exists(&m.db, t, *id)? {
                    bodies.push((t.as_str(), *id));
                }
            }
            bodies.sort_unstable();
            bodies.dedup();
            if !bodies.is_empty() {
                m.delete_imported(&bodies)?;
            }
            for (k, (t, id)) in items.iter().enumerate() {
                // walls went in one batch and counted themselves
                if t != "wall" {
                    crate::tick::step("delete", k, items.len())?;
                }
                if t != "wall"
                    && !BATCHED_BODIES.contains(&t.as_str())
                    && row_exists(&m.db, t, *id)?
                {
                    m.delete_one(t, *id)?;
                }
            }
            Ok(())
        };
        self.compound(kind, |m| {
            // the one-by-one deletes would otherwise recompute once per element
            if several {
                m.with_derived_held(delete)
            } else {
                delete(m)
            }
        })
    }

    /// Whether a measurement reads one of `items`: it keeps the last value it had with that
    /// element, which one recompute at the end of a delete would lose.
    fn loses_measured(&self, items: &[(String, i64)]) -> Result<bool, Error> {
        if !crate::measure::has_geo(&self.db)? {
            return Ok(false);
        }
        let mut reads = self.db.prepare("SELECT 1 FROM measure_ref WHERE kind=?1 AND elem=?2")?;
        let mut rooms = false;
        for (t, id) in items {
            if reads.exists(rusqlite::params![t, id])? {
                return Ok(true);
            }
            rooms |= matches!(t.as_str(), "wall" | "room" | "room_sep");
        }
        // a room's measurement changes with whatever bounds it
        Ok(rooms && self.db.prepare("SELECT 1 FROM measure_ref WHERE kind='room'")?.exists([])?)
    }

    fn delete_one(&mut self, t: &str, id: i64) -> Result<(), Error> {
        use crate::drawing::Entity;
        match t {
            "wall" => self.delete_walls(&[id]),
            "opening" => self.delete_opening(id),
            "curtain_wall" => self.delete_curtain_wall(id),
            "slab" => self.delete_slab(id),
            "room" => self.delete_room(id),
            "room_sep" => self.delete_room_sep(id),
            "zone" => self.delete_zone(id),
            "view_def" => self.delete_view_def(id),
            "mesh" | "col" | "beam" | "mep_run" | "ceiling" => self.delete_imported(&[(t, id)]),
            "comp" => self.delete_component(id),
            "roof" => self.delete_roof(id),
            "shaft" => self.delete_shaft(id),
            "zone" => self.delete_zone(id),
            "stair" => self.delete_stair(id),
            "railing" => self.delete_railing(id),
            "iso_footing" => self.delete_struct("footing", id),
            "strip_footing" | "raft" | "brace" | "truss" | "beam_system" => {
                self.delete_struct(t, id)
            }
            "toposolid" => self.delete_toposolid(id),
            "topo_region" => self.delete_topo_region(id),
            "topo_pad" => self.delete_pad(id),
            "grid" => self.delete_grid(id),
            "ref_plane" => self.delete_ref_plane(id),
            "solid" => self.delete_solid(id),
            "freeform" => self.delete_freeform(id),
            "panel_system" => self.delete_panel_system(id),
            "shell_elem" => self.delete_shell_elem(id),
            "rebar_set" => self.delete_rebar(&[id]),
            "mass" => self.delete_mass(id),
            "dim" => {
                let tag: String =
                    self.db
                        .query_row("SELECT kind FROM dim WHERE id=?1", [id], |r| r.get(0))?;
                if tag == "tag" {
                    self.delete_tag(id)
                } else {
                    self.delete_dim(id)
                }
            }
            "skylight" | "soffit" | "sweep" => self.delete_roof_edge(t, id),
            "roof_taper" => self.delete_roof_edge("taper", id),
            "host_opening" => self.delete_host_opening(id),
            "d_line" => self.delete_entity(Entity::Line, id),
            "d_polyline" => self.delete_entity(Entity::Polyline, id),
            "d_arc" => self.delete_entity(Entity::Arc, id),
            "d_text" => self.delete_entity(Entity::Text, id),
            "d_insert" => self.delete_entity(Entity::Insert, id),
            _ => self.delete_registered(t, id),
        }
    }

    /// Registry-driven deletion: the row and its dependents, for tables without their own delete operation.
    fn delete_registered(&mut self, t: &str, id: i64) -> Result<(), Error> {
        let Some((s, idc)) = spec(t).and_then(|s| s.id.map(|c| (s, c))) else {
            return invalid("delete: element kind has no delete");
        };
        self.op("wall_delete_element", |db| {
            let mut inv = Inv::default();
            for c in specs().filter(|c| c.id.is_none()) {
                if !has_table(db, c.t)? {
                    continue;
                }
                for (col, parent) in c.owns {
                    if *parent == s.t {
                        inv = inv.restore(db, c.t, col, id)?;
                        db.execute(&format!("DELETE FROM {} WHERE {col}=?1", c.t), [id])?;
                    }
                }
                if let Some((kc, rc)) = c.poly {
                    inv = inv.restore(db, c.t, rc, id)?;
                    db.execute(
                        &format!("DELETE FROM {} WHERE {rc}=?1 AND {kc}=?2", c.t),
                        rusqlite::params![id, s.t],
                    )?;
                }
            }
            for (child, col, parent) in reg::DELETE_CASCADE {
                if *parent == s.t && has_table(db, child)? {
                    inv = inv.restore(db, child, col, id)?;
                    db.execute(&format!("DELETE FROM {child} WHERE {col}=?1"), [id])?;
                }
            }
            inv = inv.restore(db, s.t, idc, id)?;
            db.execute(&format!("DELETE FROM {} WHERE {idc}=?1", s.t), [id])?;
            Ok(((), id, inv))
        })
    }

    /// Copies type and parameters from a sample onto targets of the same category. Returns the number changed.
    pub fn match_properties(
        &mut self,
        sample: (&str, i64),
        targets: &[(&str, i64)],
    ) -> Result<usize, Error> {
        let (t, sid) = sample;
        let Some(cols) = match_columns(t) else {
            return invalid("match properties: this category has no matchable properties");
        };
        let (t, cols): (String, Vec<&'static str>) = (t.to_string(), cols.to_vec());
        let targets: Vec<i64> = targets
            .iter()
            .filter(|(k, i)| *k == t && *i != sid)
            .map(|x| x.1)
            .collect();
        if targets.is_empty() {
            return invalid("match properties: no target of the same category");
        }
        self.batch_in("wall_match", &["pparam_val"], |db, s| {
            let have: Vec<String> = columns(db, &t)?.into_iter().map(|c| c.0).collect();
            let cols: Vec<&str> = cols.iter().copied().filter(|c| have.iter().any(|h| h == c)).collect();
            if cols.is_empty() {
                return invalid("match properties: no columns");
            }
            let sql = format!("SELECT {} FROM {t} WHERE id=?1", cols.join(","));
            let sampled = select_rows(db, &sql, cols.len(), &[Value::Integer(sid)])?;
            let Some(vals) = sampled.into_iter().next() else {
                return invalid("match properties: sample is gone");
            };
            let update = format!(
                "UPDATE {t} SET {} WHERE id=?",
                cols.iter().map(|c| format!("{c}=?")).collect::<Vec<_>>().join(",")
            );
            let params: Vec<(i64, Value)> = {
                let mut st = db.prepare("SELECT param,value FROM pparam_val WHERE kind=?1 AND ref=?2 ORDER BY rowid")?;
                let v = st
                    .query_map(rusqlite::params![t, sid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Value>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                v
            };
            let mut n = 0;
            for id in &targets {
                if !match_fits(db, &t, *id, &cols, &vals)? {
                    continue;
                }
                s.save(db, &t, "id", *id)?;
                let mut a = vals.clone();
                a.push(Value::Integer(*id));
                n += db.execute(&update, params_from_iter(a.iter()))?;
                for (p, v) in &params {
                    // a locked value of the target is kept
                    if crate::groups::is_locked_param(db, &t, *id, *p)? {
                        continue;
                    }
                    s.save(db, "pparam_val", "ref", *id)?;
                    db.execute(
                        "INSERT OR REPLACE INTO pparam_val(param,kind,ref,value) VALUES (?1,?2,?3,?4)",
                        rusqlite::params![p, t, id, v],
                    )?;
                }
            }
            if n == 0 {
                return invalid("match properties: no target accepts these properties");
            }
            crate::constraints::verify(db)?;
            Ok(n)
        })
    }

    /// Joins geometry of all intersecting pairs in the selection; cut priority is by category.
    pub fn join_selected(&mut self, items: &[(&str, i64)]) -> Result<usize, Error> {
        let pairs = self.pairs_to_join(items)?;
        if pairs.is_empty() {
            return invalid("join: no intersecting elements left to join");
        }
        let mut add = Vec::with_capacity(pairs.len());
        for (a, b) in pairs {
            let voids = (crate::mass::is_void(&self.db, &a.0, a.1)?, crate::mass::is_void(&self.db, &b.0, b.1)?);
            let first = match voids {
                (true, false) => true,
                (false, true) => false,
                _ => crate::mass::join_priority(&b.0) <= crate::mass::join_priority(&a.0),
            };
            add.push(if first { (a, b) } else { (b, a) });
        }
        self.write_joins("mass_join", &[], &add)?;
        Ok(add.len())
    }

    /// Removes joins between the selected elements.
    pub fn unjoin_selected(&mut self, items: &[(&str, i64)]) -> Result<usize, Error> {
        let gone = self.joins_within(items)?;
        if gone.is_empty() {
            return invalid("unjoin: selected elements are not joined");
        }
        self.write_joins("mass_unjoin", &gone, &[])?;
        Ok(gone.len())
    }

    /// Changes the cut order in joined pairs of the selection.
    pub fn switch_joins(&mut self, items: &[(&str, i64)]) -> Result<usize, Error> {
        let pairs = self.joins_within(items)?;
        if pairs.is_empty() {
            return invalid("switch join: selected elements are not joined");
        }
        let mut turned = Vec::with_capacity(pairs.len());
        for (w, l) in pairs {
            if crate::mass::is_void(&self.db, &w.0, w.1)? || crate::mass::is_void(&self.db, &l.0, l.1)? {
                return invalid("switch join: a void always cuts");
            }
            turned.push((l, w));
        }
        self.write_joins("mass_join", &[], &turned)?;
        Ok(turned.len())
    }

    /// Joins with both elements in the selection.
    fn joins_within(&self, items: &[(&str, i64)]) -> Result<Vec<JoinRow>, Error> {
        let set: HashSet<(&str, i64)> = items.iter().copied().collect();
        let inside = |p: &(String, i64)| set.contains(&(p.0.as_str(), p.1));
        Ok(self.joins()?.into_iter().filter(|(a, b)| inside(a) && inside(b)).collect())
    }

    /// Pairs of the selection whose solids after cuts meet by their boxes and are not joined yet,
    /// in selection order. Each solid is built once and the boxes are swept along x.
    fn pairs_to_join(&self, items: &[(&str, i64)]) -> Result<Vec<JoinRow>, Error> {
        let mut seen = HashSet::new();
        let keys: Vec<(&str, i64)> = items
            .iter()
            .copied()
            .filter(|k| JOIN_KINDS.contains(&k.0) && seen.insert(*k))
            .collect();
        let at: HashMap<(&str, i64), usize> = keys.iter().enumerate().map(|(i, k)| (*k, i)).collect();
        let mut done: HashSet<(usize, usize)> = HashSet::new();
        for (w, l) in self.joins()? {
            if let (Some(&i), Some(&j)) = (at.get(&(w.0.as_str(), w.1)), at.get(&(l.0.as_str(), l.1))) {
                done.insert((i.min(j), i.max(j)));
            }
        }
        let cut: HashSet<(String, i64)> = self.cut_elements()?.into_iter().collect();
        let mut bulk = crate::mass::Bulk::many();
        let mut boxes = Vec::with_capacity(keys.len());
        for (i, (k, id)) in keys.iter().enumerate() {
            let is_cut = !cut.is_empty() && cut.contains(&(k.to_string(), *id));
            if let Some([lo, hi]) = crate::mass::join_box(&self.db, k, *id, is_cut, &mut bulk)? {
                boxes.push((i, [lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]));
            }
        }
        boxes.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        let mut pairs: Vec<(usize, usize)> = vec![];
        for (n, b) in boxes.iter().enumerate() {
            if ddc_geom::cancel::requested() {
                return Err(Error::Cancelled);
            }
            for c in &boxes[n + 1..] {
                if c.1[0] > b.2[0] + 1e-3 {
                    break;
                }
                let pair = (b.0.min(c.0), b.0.max(c.0));
                if (1..3).all(|k| b.1[k] <= c.2[k] + 1e-3 && c.1[k] <= b.2[k] + 1e-3) && !done.contains(&pair) {
                    pairs.push(pair);
                }
            }
            if pairs.len() > JOIN_PAIRS_MAX {
                return Err(Error::Invalid(format!(
                    "join: more than {JOIN_PAIRS_MAX} pairs of these {} elements meet; one call joins 1 to \
                     {JOIN_PAIRS_MAX} pairs: give fewer elements, for example one level or two categories",
                    keys.len()
                )));
            }
        }
        pairs.sort_unstable();
        let own = |i: usize| (keys[i].0.to_string(), keys[i].1);
        Ok(pairs.into_iter().map(|(i, j)| (own(i), own(j))).collect())
    }
}

/// Category "type and parameters" columns: geometry and placement are not carried over.
fn match_columns(t: &str) -> Option<&'static [&'static str]> {
    Some(match t {
        "wall" => &["wtype", "base_offset", "height", "offset0"],
        "slab" => &["stype", "offset"],
        "roof" => &["stype", "offset", "overhang", "fascia"],
        "ceiling" => &["stype", "height"],
        "col" => &[
            "mtype",
            "structural",
            "base_offset",
            "top_offset",
            "top_level",
        ],
        "beam" => &[
            "mtype",
            "yjust",
            "zjust",
            "rotation",
            "join_start",
            "join_end",
        ],
        "opening" => &["width", "sill", "height", "kind"],
        "comp" => &["ctype", "vals"],
        "room" => &["height"],
        "mep_run" => &["system", "shape", "width", "height", "diameter"],
        "stair" => &["width", "riser", "tread"],
        "railing" => &["height", "offset", "material"],
        "solid" => &["material"],
        "iso_footing" => &["ex", "ey", "round", "steps", "top_offset", "material"],
        "strip_footing" => &["width", "depth", "material"],
        "raft" => &["thickness", "material"],
        "brace" => &["mtype", "rotation"],
        "truss" => &["height", "heel", "panels", "chord_type", "web_type"],
        "beam_system" => &["mtype", "angle", "spacing", "rule", "end_gap", "zjust"],
        _ => return None,
    })
}

/// An opening must fit in the wall; a component must stay in a family with the same host kind.
fn match_fits(
    db: &Connection,
    t: &str,
    id: i64,
    cols: &[&str],
    vals: &[Value],
) -> Result<bool, Error> {
    let at = |c: &str| cols.iter().position(|x| *x == c);
    match t {
        "opening" => {
            let (along, ax, ay, bx, by): (f64, f64, f64, f64, f64) = db.query_row(
                "SELECT o.along,w.ax,w.ay,w.bx,w.by FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            let width = at("width").and_then(|i| num(&vals[i])).unwrap_or(0.0);
            Ok(along + width <= (bx - ax).hypot(by - ay) + 1e-9)
        }
        "comp" => {
            let Some(c) = at("ctype").and_then(|i| int(&vals[i])) else {
                return Ok(false);
            };
            let n: i64 = db.query_row(
                "SELECT count(*) FROM comp x JOIN comp_type a ON a.id=x.ctype JOIN comp_family f ON f.id=a.family, \
                 comp_type b JOIN comp_family g ON g.id=b.family \
                 WHERE x.id=?1 AND b.id=?2 AND f.host=g.host",
                [id, c],
                |r| r.get(0),
            )?;
            Ok(n > 0)
        }
        _ => Ok(true),
    }
}

#[cfg(test)]
mod delete_held_tests {
    use crate::{LayerSpec, Model, OpeningSpec, WallSpec};

    #[test]
    fn many_openings_are_recomputed_once_when_deleted_together() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (20.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&w).unwrap();
        let doors: Vec<i64> = (0..6)
            .map(|k| {
                let o = OpeningSpec { along: 1.0 + 3.0 * k as f64, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                m.add_opening(w, &o).unwrap()
            })
            .collect();
        let items: Vec<(&str, i64)> = doors.iter().map(|d| ("opening", *d)).collect();
        let count = |m: &Model| -> i64 { m.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get(0)).unwrap() };
        let (done, phases) = crate::perf::scoped(|| m.delete_items("wall_delete_items", &items));
        done.unwrap();
        let recomputed: u64 = phases.iter().filter(|p| p.name == "regen.partial" || p.name == "regen.full").map(|p| p.calls).sum();
        assert_eq!(recomputed, 1, "one recompute for the whole delete");
        assert_eq!(count(&m), 0);
        m.undo().unwrap();
        assert_eq!(count(&m), 6, "one undo step brings all of them back");
        m.assert_integrity();
    }

    #[test]
    fn a_delete_recomputes_once_unless_a_measured_element_goes() {
        use crate::measure::{Anchor, MeasureKind, MeasureSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (20.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&w).unwrap();
        let doors: Vec<i64> = (0..3)
            .map(|k| {
                let o = OpeningSpec { along: 1.0 + 3.0 * k as f64, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                m.add_opening(w, &o).unwrap()
            })
            .collect();
        let face = |f: u8| Anchor::Dim(crate::DimRef::WallEnd { wall: w, face: f, end: 0 });
        let pins = m.measure_pins(&[face(0), face(1)]).unwrap();
        m.add_measure(&MeasureSpec { kind: MeasureKind::Clear, view: crate::ViewKey::Plan(lv), pins, label: String::new() }).unwrap();
        let items: Vec<(&str, i64)> = doors.iter().map(|d| ("opening", *d)).collect();
        let recomputes = |m: &mut Model, items: &[(&str, i64)]| -> u64 {
            let (done, phases) = crate::perf::scoped(|| m.delete_items("wall_delete_items", items));
            done.unwrap();
            phases.iter().filter(|p| p.name == "regen.partial" || p.name == "regen.full").map(|p| p.calls).sum()
        };
        assert_eq!(recomputes(&mut m, &items), 1, "the measured wall stays");

        let st = m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let ring = vec![(0.0, 2.0), (6.0, 2.0), (6.0, 6.0), (0.0, 6.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
        let p = [(1.0, 3.0), (2.0, 3.0), (2.0, 4.0), (1.0, 4.0)].map(|(x, y)| ddc_geom::v2(x, y));
        let curves = (0..4).map(|i| ddc_geom::sketch::SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        let sketch = ddc_geom::sketch::Sketch { curves };
        let hole = m.add_host_opening(crate::OpeningHost::Slab(slab), &sketch, false).unwrap();
        let face = |top| Anchor::SlabFace { kind: "slab".into(), id: slab, top };
        let pins = m.measure_pins(&[face(false), face(true)]).unwrap();
        m.add_measure(&MeasureSpec { kind: MeasureKind::Clear, view: crate::ViewKey::Plan(lv), pins, label: String::new() }).unwrap();
        assert!(recomputes(&mut m, &[("host_opening", hole), ("slab", slab)]) > 1, "the measured slab goes");
    }

    #[test]
    fn a_cancelled_delete_takes_its_steps_back_at_once() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (20.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&w).unwrap();
        let door = |m: &mut Model, along| m.add_opening(w, &OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() });
        let (done, phases) = crate::perf::scoped(|| {
            m.compound("test_steps", |m| {
                door(m, 1.0)?;
                door(m, 4.0)?;
                door(m, 7.0)?;
                Err::<(), _>(crate::Error::Cancelled)
            })
        });
        assert!(matches!(done, Err(crate::Error::Cancelled)));
        let calls = |name: &str| phases.iter().filter(|p| p.name == name).map(|p| p.calls).sum::<u64>();
        assert_eq!((calls("model.undo"), calls("model.undo_to")), (0, 1));
        let left: i64 = m.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn delete_undo_and_purge_tell_their_count() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        m.add_wall_type("Unused", &[LayerSpec { material: "Brick".into(), thickness: 0.1 }]).unwrap();
        let walls: Vec<i64> = (0..3)
            .map(|k| {
                let y = 5.0 * k as f64;
                let w = WallSpec { a: (0.0, y), b: (4.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
                m.add_wall(&w).unwrap()
            })
            .collect();
        let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let counted = |m: &mut Model, f: &dyn Fn(&mut Model)| -> Vec<(&'static str, u64, u64)> {
            let sink = told.clone();
            let tick: crate::TickFn = std::sync::Arc::new(move |what, done, total| sink.lock().unwrap().push((what, done, total)));
            crate::with_ticks(tick, || f(m));
            std::mem::take(&mut *told.lock().unwrap())
        };
        let items: Vec<(&str, i64)> = walls.iter().map(|w| ("wall", *w)).collect();
        let got = counted(&mut m, &|m| m.delete_items("wall_delete_items", &items).unwrap());
        assert!(got.contains(&("delete", 3, 3)), "{got:?}");
        let got = counted(&mut m, &|m| m.undo().unwrap());
        assert!(got.iter().any(|t| t.0 == "undo" && t.1 == t.2), "{got:?}");
        let unused = m.purge_candidates().unwrap();
        let got = counted(&mut m, &|m| {
            m.purge_unused(&unused).unwrap();
        });
        assert!(got.iter().any(|t| t.0 == "purge" && t.1 == t.2), "{got:?}");
    }
}
