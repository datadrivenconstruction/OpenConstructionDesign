// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Geometric properties of elements: one registry row per editable value. A row writes one
//! model op through `Editor::run_op`, so plan, 3D and undo follow the normal path. Tests fail
//! when a spec field is neither a row nor listed in `ELSEWHERE`.

use crate::fault::Said as _;
use crate::edit3d::grips::{ceiling_spec, opening_row, wall_spec};
use crate::editor::bodies::BodyItem;
use crate::editor::{Editor, OpFn, Sel};
use crate::tr;
use crate::ui_kit;
use crate::units::{display_length, edit_length, unit_label, Units};
use ddc_geom::mesh::Mesh;
use ddc_geom::mesh_ops::Affine;
use ddc_geom::v3;
use ddc_model::{
    BeamSpec, CeilingSpec, CurtainSpec, Edit, Error, GridLines, Just, MepShape, Model,
    MullionSection, OpeningSpec, RoomSpec, WallSpec,
};
use std::sync::{Arc, Mutex, OnceLock};

pub type Get = fn(&Model, i64) -> Result<f64, Error>;
pub type Set = fn(&mut Model, i64, f64) -> Result<(), Error>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    /// Metres; shown in the current units.
    Len,
    /// Radians in the model, degrees on screen.
    Deg,
    /// Percent, shown as is.
    Pct,
    /// Whole number of items, at least one.
    Count,
    /// 0 or 1, a check box.
    Flag,
    /// Row id in this type table.
    Type(&'static str),
    /// Index into these i18n keys.
    Choice(&'static [&'static str]),
}

/// What a change must visibly do; checked for every row by the table test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Scene,
    ScenePlan,
    /// No body of its own: the room height drives its volume.
    Qty,
}

#[derive(Clone, Copy)]
pub struct Row {
    /// Model table of the element.
    pub kind: &'static str,
    /// i18n key of the label.
    pub key: &'static str,
    pub unit: Unit,
    pub lo: f64,
    pub hi: f64,
    /// A valid test edit from the fixture value.
    pub delta: f64,
    pub effect: Effect,
    /// Spec fields this row writes.
    pub fields: &'static [&'static str],
    /// False: the element's own panel already has this value.
    pub in_panel: bool,
    pub get: Get,
    pub set: Set,
}

/// Spec fields without a row: (kind, field, where they are edited or why they are not geometry).
pub const ELSEWHERE: &[(&str, &str, &str)] = &[
    ("solid", "level", "formula bar"),
    ("solid", "name", "name field"),
    ("solid", "void", "classification, not geometry"),
    ("solid", "ifc", "IFC class: classification, not geometry"),
    ("solid", "material", "material field"),
    ("solid", "frame", "gizmo move and rotate"),
    ("mass", "level", "formula bar"),
    ("mass", "name", "name field"),
    ("mass", "void", "classification, not geometry"),
    ("mass", "inplace", "classification, not geometry"),
    ("analytical_adj", "start", "axis panel"),
    ("analytical_adj", "end", "axis panel"),
    ("analytical_adj", "release_start", "axis panel"),
    ("analytical_adj", "release_end", "axis panel"),
    ("toposolid", "name", "name field"),
    ("toposolid", "material", "material field"),
    ("toposolid", "points", "topography point tools"),
    ("toposolid", "breaklines", "topography point tools"),
    ("toposolid", "boundary", "topography boundary tool"),
    ("wall", "a", "plan and 3D grips"),
    ("wall", "b", "panel length, grips"),
    ("wall", "level", "formula bar"),
    ("wall", "offset0", "flip grip"),
    ("opening", "kind", "category, not a size"),
    ("slab", "level", "formula bar"),
    ("slab", "outer", "vertex grips"),
    ("slab", "holes", "sketch tools"),
    ("roof", "level", "roof tool"),
    ("roof", "fascia", "quantity only, no geometry"),
    ("roof", "kind", "vertex grips, roof edge tools"),
    ("col", "level", "formula bar"),
    ("col", "top_level", "formula bar"),
    ("col", "structural", "classification, not geometry"),
    ("col", "top_at", "end grip of a slanted column"),
    ("beam", "level", "formula bar"),
    ("beam", "top_level", "formula bar"),
    ("beam", "bulge", "arc grip"),
    ("beam", "join_start", "joins are resolved automatically"),
    ("beam", "join_end", "joins are resolved automatically"),
    ("ceiling", "level", "formula bar"),
    ("ceiling", "outer", "vertex grips"),
    ("ceiling", "holes", "sketch tools"),
    ("curtain_wall", "level", "formula bar"),
    ("curtain_wall", "name", "not geometry"),
    ("curtain_wall", "a", "grips"),
    ("curtain_wall", "b", "grips"),
    ("curtain_wall", "bulge", "arc grip"),
    (
        "curtain_wall",
        "lines",
        "per-line sections in the curtain tools",
    ),
    ("curtain_wall", "top", "curtain tools"),
    ("stair", "level", "stair tool"),
    ("stair", "top_level", "stair tool"),
    ("stair", "origin", "move grip"),
    ("stair", "angle", "rotate grip"),
    ("stair", "material", "not geometry"),
    ("railing", "level", "railing tool"),
    ("railing", "host", "vertex grips"),
    ("railing", "material", "not geometry"),
    ("mep_run", "level", "not geometry: points are absolute"),
    ("mep_run", "dn", "pipe catalog"),
    ("mep_run", "bend", "fitting rule"),
    ("mep_run", "points", "vertex and end-stretch grips, start elevation, length and angle rows"),
    ("mep_run", "caps", "network tools"),
    ("room", "level", "room boundary follows walls"),
    ("room", "name", "not geometry"),
    ("room", "number", "not geometry"),
    ("room", "point", "plan drag"),
    ("shaft", "level", "shaft panel"),
    ("shaft", "top_level", "shaft panel"),
    ("shaft", "base_offset", "shaft panel field"),
    ("shaft", "top_offset", "shaft panel field"),
    ("shaft", "ring", "vertex grips"),
    ("zone", "name", "zone panel"),
    ("zone", "rooms", "zone panel"),
    ("room_sep", "level", "formula bar"),
    ("room_sep", "a", "end grips"),
    ("iso_footing", "level", "formula bar"),
    ("iso_footing", "column", "follows its column"),
    ("iso_footing", "at", "move grip"),
    ("iso_footing", "round", "chosen when placed"),
    ("iso_footing", "material", "not geometry"),
    ("strip_footing", "level", "formula bar"),
    ("strip_footing", "wall", "follows its wall"),
    ("strip_footing", "a", "end grips"),
    ("strip_footing", "b", "end grips"),
    ("strip_footing", "bulge", "chosen when placed"),
    ("strip_footing", "material", "not geometry"),
    ("raft", "level", "formula bar"),
    ("raft", "ring", "vertex grips"),
    ("raft", "edge_width", "raft panel"),
    ("raft", "edge_depth", "raft panel"),
    ("raft", "material", "not geometry"),
    ("brace", "level", "formula bar"),
    ("brace", "start", "follows its member"),
    ("brace", "end", "follows its member"),
    ("truss", "level", "formula bar"),
    ("truss", "web", "truss panel"),
    ("truss", "chord", "truss panel"),
    ("truss", "a", "end grips"),
    ("truss", "b", "end grips"),
    ("truss", "panels", "truss panel"),
    ("truss", "chord_type", "member type list"),
    ("truss", "web_type", "member type list"),
    ("beam_system", "level", "formula bar"),
    ("beam_system", "member_type", "member type list"),
    ("beam_system", "ring", "vertex grips"),
    ("beam_system", "holes", "sketch tools"),
    ("beam_system", "start_edge", "beam system options"),
    ("beam_system", "layout", "beam system panel"),
    ("beam_system", "end_gap", "beam system panel"),
    ("beam_system", "zjust", "beam system options"),
    ("ramp", "level", "formula bar"),
    ("ramp", "top_level", "ramp panel"),
    ("ramp", "base_offset", "ramp panel"),
    ("ramp", "top_offset", "ramp panel"),
    ("ramp", "slope", "ramp panel"),
    ("ramp", "landing", "ramp panel"),
    ("ramp", "max_run", "ramp panel"),
    ("ramp", "path", "vertex grips"),
    ("ramp", "material", "not geometry"),
    ("shaft", "level", "formula bar"),
    ("shaft", "top_level", "formula bar"),
    ("shaft", "ring", "vertex grips"),
    ("zone", "name", "zone panel"),
    ("zone", "rooms", "zone panel"),
    ("anno", "pts", "annotation grips on the canvas"),
    ("anno", "closed", "annotation draw tools"),
];

const LEN: (f64, f64) = (-1e4, 1e4);
const SIZE: (f64, f64) = (0.001, 1e3);
const DEG: (f64, f64) = (-360.0, 360.0);
const Y_JUST: &[&str] = &["geom.just.side_a", "geom.just.center", "geom.just.side_b"];
const Z_JUST: &[&str] = &["geom.just.bottom", "geom.just.center", "geom.just.top"];
/// Same bar as the default of the conversion window: lower is a guess.
const MIN_CONFIDENCE: f64 = 0.6;
const FLAT_TOL: f64 = 1e-6;

fn pair(g: Get, s: Set) -> (Get, Set) {
    (g, s)
}

/// Rows of a spec with its own reader and writer: `field!(read, write, |s| s.path)`.
macro_rules! field {
    ($read:ident, $write:ident, |$s:ident| $place:expr) => {
        pair(
            |m: &Model, id: i64| {
                let $s = m.$read(id)?;
                Ok($place)
            },
            |m: &mut Model, id: i64, v: f64| {
                let mut $s = m.$read(id)?;
                $place = v;
                m.$write(id, &$s)
            },
        )
    };
}

/// Id of a type in a spec, kept as a number in the row.
macro_rules! type_field {
    ($read:ident, $write:ident, |$s:ident| $place:expr) => {
        pair(
            |m: &Model, id: i64| {
                let $s = m.$read(id)?;
                Ok($place as f64)
            },
            |m: &mut Model, id: i64, v: f64| {
                let mut $s = m.$read(id)?;
                $place = v as i64;
                m.$write(id, &$s)
            },
        )
    };
}

pub(crate) fn wall_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut WallSpec)) -> Result<(), Error> {
    let mut spec = wall_spec(m, id)?;
    f(&mut spec);
    let bulge = m.wall_bulge(id)?;
    m.apply_edits(&[Edit::Wall { id, spec, bulge }])
}

fn opening_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut OpeningSpec)) -> Result<(), Error> {
    let (wall, mut s) = opening_row(m, id)?;
    f(&mut s);
    m.opening_under_top(wall, Some(id), &s)?;
    m.update_opening(id, &s)
}

fn slab_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut i64, &mut f64)) -> Result<(), Error> {
    let (level, mut slab_type, mut offset) = crate::query::slab_spec(m, id)?;
    f(&mut slab_type, &mut offset);
    m.apply_edits(&[Edit::Slab {
        id,
        level,
        slab_type,
        offset,
    }])
}

pub(crate) fn ceiling_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut CeilingSpec)) -> Result<(), Error> {
    let mut s = ceiling_spec(m, id)?;
    f(&mut s);
    m.update_ceiling(id, &s)
}

pub(crate) fn curtain_edit(
    m: &mut Model,
    id: i64,
    f: impl FnOnce(&mut CurtainSpec) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut s = m.curtain_layout(id)?.spec;
    f(&mut s)?;
    m.set_curtain_wall(id, &s).map(|_| ())
}

fn spacing(g: &GridLines) -> Result<f64, Error> {
    match g {
        GridLines::Spacing(v) => Ok(*v),
        GridLines::At(_) => Err(Error::Invalid("grid is set line by line".into())),
    }
}

fn section_size(s: &MullionSection) -> Result<(f64, f64), Error> {
    match s {
        MullionSection::Rect { w, d } => Ok((*w, *d)),
        _ => Err(Error::Invalid("section is not rectangular".into())),
    }
}

fn rect(w: f64, d: f64) -> MullionSection {
    MullionSection::Rect { w, d }
}

pub(crate) fn room_spec(m: &Model, id: i64) -> Result<RoomSpec, Error> {
    Ok(m.sql().query_row(
        "SELECT level, name, number, px, py, height FROM room WHERE id=?1",
        [id],
        |r| {
            Ok(RoomSpec {
                level: r.get(0)?,
                name: r.get(1)?,
                number: r.get(2)?,
                point: (r.get(3)?, r.get(4)?),
                height: r.get(5)?,
            })
        },
    )?)
}

fn just_index(j: Just) -> f64 {
    match j {
        Just::Neg => 0.0,
        Just::Center => 1.0,
        Just::Pos => 2.0,
    }
}

fn just_of(v: f64) -> Just {
    match v as i64 {
        0 => Just::Neg,
        2 => Just::Pos,
        _ => Just::Center,
    }
}

fn beam_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut BeamSpec)) -> Result<(), Error> {
    let mut s = m.beam(id)?;
    f(&mut s);
    m.update_beam(id, &s)
}

fn z_range(mesh: &Mesh) -> Option<(f64, f64)> {
    let mut it = mesh.positions.iter().map(|p| p.z);
    let first = it.next()?;
    Some(it.fold((first, first), |r, z| (r.0.min(z), r.1.max(z))))
}

/// Every vertex lies on the bottom or the top plane. Stretching along Z then only moves the
/// top plane, so the shape stays what it was. Any other shape would be distorted.
pub fn mesh_height_exact(mesh: &Mesh) -> bool {
    let Some((lo, hi)) = z_range(mesh) else {
        return false;
    };
    hi - lo > FLAT_TOL
        && mesh
            .positions
            .iter()
            .all(|p| (p.z - lo).abs() < FLAT_TOL || (p.z - hi).abs() < FLAT_TOL)
}

fn mesh_z(m: &Model, id: i64) -> Result<(f64, f64), Error> {
    z_range(&m.imported_mesh(id)?.mesh).ok_or_else(|| Error::Invalid("empty mesh".into()))
}

fn set_mesh_height(m: &mut Model, id: i64, h: f64) -> Result<(), Error> {
    let mesh = m.imported_mesh(id)?.mesh;
    if !mesh_height_exact(&mesh) {
        return Err(Error::Invalid(tr("geom.mesh_not_prism", &[])));
    }
    let (lo, hi) = mesh_z(m, id)?;
    let scale = Affine::scale(v3(0.0, 0.0, lo), v3(1.0, 1.0, h / (hi - lo)));
    m.transform_meshes(&[id], &scale)
}

/// Full registry; cheap enough to build per panel frame.
fn no_height() -> Error {
    Error::Invalid("this form has no single height".into())
}

fn solid_height(m: &Model, id: i64) -> Result<f64, Error> {
    match m.solid(id)?.form {
        ddc_model::SolidForm::Extrusion { start, end, .. } => Ok(end - start),
        _ => Err(no_height()),
    }
}

fn set_solid_height(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    let mut s = m.solid(id)?;
    match &mut s.form {
        ddc_model::SolidForm::Extrusion { start, end, .. } => *end = *start + v,
        _ => return Err(no_height()),
    }
    m.update_solid(id, &s)
}

fn mass_height(m: &Model, id: i64) -> Result<f64, Error> {
    match m.mass(id)?.form {
        ddc_model::Form::Cuboid { lo, hi } => Ok(hi.2 - lo.2),
        ddc_model::Form::Extrude { h, .. } => Ok(h),
        _ => Err(no_height()),
    }
}

fn set_mass_height(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    let mut s = m.mass(id)?;
    match &mut s.form {
        ddc_model::Form::Cuboid { lo, hi } => hi.2 = lo.2 + v,
        ddc_model::Form::Extrude { h, .. } => *h = v,
        _ => return Err(no_height()),
    }
    m.update_mass(id, &s)
}

fn topo_thickness(m: &Model, id: i64) -> Result<f64, Error> {
    Ok(m.toposolid(id)?.thickness)
}

fn set_topo_thickness(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    let s = m.toposolid(id)?;
    m.set_topo_props(id, &s.name, v, &s.material)
}

pub fn rows() -> Vec<Row> {
    use Effect::{Qty, Scene, ScenePlan};
    let row = |kind: &'static str,
               key: &'static str,
               unit: Unit,
               range: (f64, f64),
               delta: f64,
               effect: Effect,
               fields: &'static [&'static str],
               in_panel: bool,
               acc: (Get, Set)| Row {
        kind,
        key,
        unit,
        lo: range.0,
        hi: range.1,
        delta,
        effect,
        fields,
        in_panel,
        get: acc.0,
        set: acc.1,
    };
    let (wt, st, mt) = (
        Unit::Type("wall_type"),
        Unit::Type("slab_type"),
        Unit::Type("member_type"),
    );
    let mut all = vec![
        row(
            "wall",
            "geom.height",
            Unit::Len,
            SIZE,
            0.5,
            Scene,
            &["height"],
            false,
            pair(
                |m: &Model, id: i64| Ok(wall_spec(m, id)?.height),
                |m: &mut Model, id: i64, v: f64| wall_edit(m, id, |s| s.height = v),
            ),
        ),
        row(
            "wall",
            "geom.base_offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["base_offset"],
            true,
            pair(
                |m: &Model, id: i64| Ok(wall_spec(m, id)?.base_offset),
                |m: &mut Model, id: i64, v: f64| wall_edit(m, id, |s| s.base_offset = v),
            ),
        ),
        row(
            "wall",
            "geom.wall_lean",
            Unit::Deg,
            (-60.0, 60.0),
            0.2,
            ScenePlan,
            &["lean"],
            true,
            pair(
                |m: &Model, id: i64| Ok(m.wall_lean(id)?.angle),
                |m: &mut Model, id: i64, v: f64| {
                    let l = m.wall_lean(id)?;
                    m.set_wall_lean(id, ddc_model::Lean { angle: v, ..l })
                },
            ),
        ),
        row(
            "wall",
            "geom.wall_top_scale",
            Unit::Pct,
            (10.0, 1000.0),
            -40.0,
            Scene,
            &["top_scale"],
            true,
            pair(
                |m: &Model, id: i64| Ok(m.wall_lean(id)?.top_scale * 100.0),
                |m: &mut Model, id: i64, v: f64| {
                    let l = m.wall_lean(id)?;
                    m.set_wall_lean(id, ddc_model::Lean { top_scale: v / 100.0, ..l })
                },
            ),
        ),
        row(
            "wall",
            "geom.type",
            wt,
            LEN,
            0.0,
            ScenePlan,
            &["wall_type"],
            false,
            pair(
                |m: &Model, id: i64| Ok(wall_spec(m, id)?.wall_type as f64),
                |m: &mut Model, id: i64, v: f64| wall_edit(m, id, |s| s.wall_type = v as i64),
            ),
        ),
        row(
            "opening",
            "geom.width",
            Unit::Len,
            SIZE,
            -0.25,
            ScenePlan,
            &["width"],
            false,
            pair(
                |m: &Model, id: i64| Ok(opening_row(m, id)?.1.width),
                |m: &mut Model, id: i64, v: f64| opening_edit(m, id, |s| s.width = v),
            ),
        ),
        row(
            "opening",
            "geom.height",
            Unit::Len,
            SIZE,
            -0.25,
            Scene,
            &["height"],
            false,
            pair(
                |m: &Model, id: i64| Ok(opening_row(m, id)?.1.height),
                |m: &mut Model, id: i64, v: f64| opening_edit(m, id, |s| s.height = v),
            ),
        ),
        row(
            "opening",
            "geom.sill",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["sill"],
            false,
            pair(
                |m: &Model, id: i64| Ok(opening_row(m, id)?.1.sill),
                |m: &mut Model, id: i64, v: f64| opening_edit(m, id, |s| s.sill = v),
            ),
        ),
        row(
            "opening",
            "geom.along",
            Unit::Len,
            LEN,
            0.25,
            ScenePlan,
            &["along"],
            true,
            pair(
                |m: &Model, id: i64| Ok(opening_row(m, id)?.1.along),
                |m: &mut Model, id: i64, v: f64| opening_edit(m, id, |s| s.along = v),
            ),
        ),
        row(
            "slab",
            "geom.offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["offset"],
            true,
            pair(
                |m: &Model, id: i64| Ok(crate::query::slab_spec(m, id)?.2),
                |m: &mut Model, id: i64, v: f64| slab_edit(m, id, |_, o| *o = v),
            ),
        ),
        row(
            "slab",
            "geom.type",
            st,
            LEN,
            0.0,
            Scene,
            &["slab_type"],
            true,
            pair(
                |m: &Model, id: i64| Ok(crate::query::slab_spec(m, id)?.1 as f64),
                |m: &mut Model, id: i64, v: f64| slab_edit(m, id, |t, _| *t = v as i64),
            ),
        ),
        row(
            "roof",
            "geom.offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["offset"],
            true,
            field!(roof, update_roof, |s| s.offset),
        ),
        row(
            "roof",
            "geom.overhang",
            Unit::Len,
            (0.0, 100.0),
            0.25,
            Scene,
            &["overhang"],
            true,
            field!(roof, update_roof, |s| s.overhang),
        ),
        row(
            "roof",
            "geom.type",
            st,
            LEN,
            0.0,
            Scene,
            &["slab_type"],
            true,
            type_field!(roof, update_roof, |s| s.slab_type),
        ),
        row(
            "solid",
            "geom.height",
            Unit::Len,
            (0.01, 1e4),
            0.5,
            Scene,
            &["form"],
            true,
            pair(solid_height, set_solid_height),
        ),
        row(
            "mass",
            "geom.height",
            Unit::Len,
            (0.01, 1e4),
            0.5,
            Scene,
            &["form"],
            true,
            pair(mass_height, set_mass_height),
        ),
        row(
            "toposolid",
            "geom.thickness",
            Unit::Len,
            (0.01, 1e3),
            0.5,
            Scene,
            &["thickness"],
            true,
            pair(topo_thickness, set_topo_thickness),
        ),
        row(
            "col",
            "geom.base_offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["base_offset"],
            true,
            field!(column, update_column, |s| s.base_offset),
        ),
        row(
            "col",
            "geom.top_offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["top_offset"],
            true,
            field!(column, update_column, |s| s.top_offset),
        ),
        row(
            "col",
            "geom.rotation",
            Unit::Deg,
            DEG,
            0.25,
            Scene,
            &["rotation"],
            true,
            field!(column, update_column, |s| s.rotation),
        ),
        row(
            "col",
            "geom.x",
            Unit::Len,
            LEN,
            0.25,
            ScenePlan,
            &["at"],
            true,
            field!(column, update_column, |s| s.at.0),
        ),
        row(
            "col",
            "geom.y",
            Unit::Len,
            LEN,
            0.25,
            ScenePlan,
            &["at"],
            true,
            field!(column, update_column, |s| s.at.1),
        ),
        row(
            "col",
            "geom.type",
            mt,
            LEN,
            0.0,
            ScenePlan,
            &["member_type"],
            true,
            type_field!(column, update_column, |s| s.member_type),
        ),
        row(
            "beam",
            "geom.z_start",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["a"],
            true,
            field!(beam, update_beam, |s| s.a.2),
        ),
        row(
            "beam",
            "geom.z_end",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["b"],
            true,
            field!(beam, update_beam, |s| s.b.2),
        ),
        row(
            "beam",
            "geom.rotation",
            Unit::Deg,
            DEG,
            0.25,
            Scene,
            &["rotation"],
            true,
            field!(beam, update_beam, |s| s.rotation),
        ),
        row(
            "beam",
            "geom.start_ext",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["start_ext"],
            true,
            field!(beam, update_beam, |s| s.start_ext),
        ),
        row(
            "beam",
            "geom.end_ext",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["end_ext"],
            true,
            field!(beam, update_beam, |s| s.end_ext),
        ),
        row(
            "beam",
            "geom.yjust",
            Unit::Choice(Y_JUST),
            (0.0, 2.0),
            1.0,
            Scene,
            &["yjust"],
            true,
            pair(
                |m: &Model, id: i64| Ok(just_index(m.beam(id)?.yjust)),
                |m: &mut Model, id: i64, v: f64| beam_edit(m, id, |s| s.yjust = just_of(v)),
            ),
        ),
        row(
            "beam",
            "geom.zjust",
            Unit::Choice(Z_JUST),
            (0.0, 2.0),
            1.0,
            Scene,
            &["zjust"],
            true,
            pair(
                |m: &Model, id: i64| Ok(just_index(m.beam(id)?.zjust)),
                |m: &mut Model, id: i64, v: f64| beam_edit(m, id, |s| s.zjust = just_of(v)),
            ),
        ),
        row(
            "beam",
            "geom.type",
            mt,
            LEN,
            0.0,
            Scene,
            &["member_type"],
            true,
            type_field!(beam, update_beam, |s| s.member_type),
        ),
        row(
            "ceiling",
            "geom.height",
            Unit::Len,
            LEN,
            -0.25,
            Scene,
            &["height"],
            true,
            pair(
                |m: &Model, id: i64| Ok(ceiling_spec(m, id)?.height),
                |m: &mut Model, id: i64, v: f64| ceiling_edit(m, id, |s| s.height = v),
            ),
        ),
        row(
            "ceiling",
            "geom.type",
            st,
            LEN,
            0.0,
            Scene,
            &["slab_type"],
            true,
            pair(
                |m: &Model, id: i64| Ok(ceiling_spec(m, id)?.slab_type as f64),
                |m: &mut Model, id: i64, v: f64| ceiling_edit(m, id, |s| s.slab_type = v as i64),
            ),
        ),
        row(
            "curtain_wall",
            "geom.height",
            Unit::Len,
            SIZE,
            0.5,
            Scene,
            &["height"],
            false,
            pair(
                |m: &Model, id: i64| Ok(m.curtain_layout(id)?.spec.height),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.height = v;
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.base_offset",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &["base_offset"],
            true,
            pair(
                |m: &Model, id: i64| Ok(m.curtain_layout(id)?.spec.base_offset),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.base_offset = v;
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.grid_u",
            Unit::Len,
            SIZE,
            -0.25,
            Scene,
            &["u"],
            false,
            pair(
                |m: &Model, id: i64| spacing(&m.curtain_layout(id)?.spec.u),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.u = GridLines::Spacing(v);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.grid_v",
            Unit::Len,
            SIZE,
            -0.25,
            Scene,
            &["v"],
            false,
            pair(
                |m: &Model, id: i64| spacing(&m.curtain_layout(id)?.spec.v),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.v = GridLines::Spacing(v);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.mullion_w",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["interior"],
            false,
            pair(
                |m: &Model, id: i64| Ok(section_size(&m.curtain_layout(id)?.spec.interior)?.0),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.interior = rect(v, section_size(&s.interior)?.1);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.mullion_d",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["interior"],
            false,
            pair(
                |m: &Model, id: i64| Ok(section_size(&m.curtain_layout(id)?.spec.interior)?.1),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.interior = rect(section_size(&s.interior)?.0, v);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.border_w",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["border"],
            true,
            pair(
                |m: &Model, id: i64| Ok(section_size(&m.curtain_layout(id)?.spec.border)?.0),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.border = rect(v, section_size(&s.border)?.1);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "curtain_wall",
            "geom.border_d",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["border"],
            true,
            pair(
                |m: &Model, id: i64| Ok(section_size(&m.curtain_layout(id)?.spec.border)?.1),
                |m: &mut Model, id: i64, v: f64| {
                    curtain_edit(m, id, |s| {
                        s.border = rect(section_size(&s.border)?.0, v);
                        Ok(())
                    })
                },
            ),
        ),
        row(
            "stair",
            "geom.base_offset",
            Unit::Len,
            LEN,
            0.125,
            Scene,
            &["base_offset"],
            true,
            field!(stair, update_stair, |s| s.base_offset),
        ),
        row(
            "stair",
            "geom.top_offset",
            Unit::Len,
            LEN,
            -0.125,
            Scene,
            &["top_offset"],
            true,
            field!(stair, update_stair, |s| s.top_offset),
        ),
        row(
            "stair",
            "geom.width",
            Unit::Len,
            SIZE,
            -0.125,
            ScenePlan,
            &["width"],
            true,
            pair(
                |m: &Model, id: i64| Ok(with_flights(m, id)?.width),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = with_flights(m, id)?;
                    s.width = v;
                    m.update_stair(id, &s)
                },
            ),
        ),
        row(
            "stair",
            "geom.thickness",
            Unit::Len,
            SIZE,
            0.0625,
            Scene,
            &["thickness"],
            true,
            field!(stair, update_stair, |s| s.thickness),
        ),
        row(
            "stair",
            "geom.landing",
            Unit::Len,
            SIZE,
            0.25,
            Scene,
            &["landing"],
            true,
            pair(
                |m: &Model, id: i64| Ok(with_flights(m, id)?.landing),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = with_flights(m, id)?;
                    s.landing = v;
                    m.update_stair(id, &s)
                },
            ),
        ),
        row(
            "stair",
            "geom.max_riser",
            Unit::Len,
            SIZE,
            -0.03125,
            Scene,
            &["max_riser"],
            true,
            field!(stair, update_stair, |s| s.max_riser),
        ),
        row(
            "stair",
            "geom.tread",
            Unit::Len,
            SIZE,
            // the comfort rule (2r + t within 0.60..0.65) leaves about 0.02 m either way
            0.015625,
            Scene,
            &["tread"],
            true,
            pair(
                |m: &Model, id: i64| match with_flights(m, id)?.tread {
                    Some(t) => Ok(t),
                    None => Ok(m.stair_layout(id)?.tread),
                },
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = with_flights(m, id)?;
                    s.tread = Some(v);
                    m.update_stair(id, &s)
                },
            ),
        ),
        row(
            "stair",
            "geom.stringer_w",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["stringer"],
            true,
            pair(
                |m: &Model, id: i64| m.stair(id)?.stringer.map(|v| v.0).ok_or_else(no_stringer),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = m.stair(id)?;
                    let cur = s.stringer.ok_or_else(no_stringer)?;
                    s.stringer = Some((v, cur.1));
                    m.update_stair(id, &s)
                },
            ),
        ),
        row(
            "stair",
            "geom.stringer_h",
            Unit::Len,
            SIZE,
            0.0625,
            Scene,
            &["stringer"],
            true,
            pair(
                |m: &Model, id: i64| m.stair(id)?.stringer.map(|v| v.1).ok_or_else(no_stringer),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = m.stair(id)?;
                    let cur = s.stringer.ok_or_else(no_stringer)?;
                    s.stringer = Some((cur.0, v));
                    m.update_stair(id, &s)
                },
            ),
        ),
        row(
            "stair",
            "geom.stair_shape",
            Unit::Choice(STAIR_SHAPES),
            (0.0, 2.0),
            -1.0,
            ScenePlan,
            &["shape"],
            true,
            pair(stair_shape_get, stair_shape_set),
        ),
        row(
            "stair",
            "geom.stair_turn",
            Unit::Choice(STAIR_TURNS),
            (0.0, 1.0),
            1.0,
            ScenePlan,
            &["shape"],
            true,
            pair(stair_turn_get, stair_turn_set),
        ),
        row(
            "stair",
            "geom.spiral_post",
            Unit::Flag,
            (0.0, 1.0),
            1.0,
            Scene,
            &["post", "spiral_post"],
            true,
            pair(stair_post_get, stair_post_set),
        ),
        row(
            "railing",
            "geom.height",
            Unit::Len,
            SIZE,
            0.125,
            Scene,
            &["height"],
            true,
            field!(railing, update_railing, |s| s.height),
        ),
        row(
            "railing",
            "geom.post_spacing",
            Unit::Len,
            SIZE,
            0.5,
            Scene,
            &["post_spacing"],
            true,
            field!(railing, update_railing, |s| s.post_spacing),
        ),
        row(
            "railing",
            "geom.baluster_spacing",
            Unit::Len,
            SIZE,
            0.0625,
            Scene,
            &["baluster_spacing"],
            true,
            field!(railing, update_railing, |s| s.baluster_spacing),
        ),
        row(
            "railing",
            "geom.post",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["post"],
            true,
            field!(railing, update_railing, |s| s.post),
        ),
        row(
            "railing",
            "geom.baluster",
            Unit::Len,
            SIZE,
            0.0078125,
            Scene,
            &["baluster"],
            true,
            field!(railing, update_railing, |s| s.baluster),
        ),
        row(
            "railing",
            "geom.rail_w",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["rail"],
            true,
            field!(railing, update_railing, |s| s.rail.0),
        ),
        row(
            "railing",
            "geom.rail_h",
            Unit::Len,
            SIZE,
            0.015625,
            Scene,
            &["rail"],
            true,
            field!(railing, update_railing, |s| s.rail.1),
        ),
        row(
            "mep_run",
            "geom.width",
            Unit::Len,
            SIZE,
            // from one catalog size of the test pipe to another: a pipe keeps a nominal diameter
            0.054,
            Scene,
            &["section"],
            false,
            pair(
                |m: &Model, id: i64| Ok(m.mep_run(id)?.section.shape.wh().0),
                |m: &mut Model, id: i64, v: f64| set_run_side(m, id, v, true),
            ),
        ),
        row(
            "mep_run",
            "geom.height",
            Unit::Len,
            SIZE,
            // from one catalog size of the test pipe to another: a pipe keeps a nominal diameter
            0.054,
            Scene,
            &["section"],
            false,
            pair(
                |m: &Model, id: i64| Ok(m.mep_run(id)?.section.shape.wh().1),
                |m: &mut Model, id: i64, v: f64| set_run_side(m, id, v, false),
            ),
        ),
        row(
            "mep_run",
            "geom.insulation",
            Unit::Len,
            (0.0, 10.0),
            0.015625,
            Scene,
            &["section"],
            false,
            pair(
                |m: &Model, id: i64| Ok(m.mep_run(id)?.section.insulation),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = m.mep_run(id)?;
                    s.section.insulation = v;
                    m.update_mep_run(id, &s)
                },
            ),
        ),
        row(
            "room",
            "geom.height",
            Unit::Len,
            SIZE,
            0.25,
            Qty,
            &["height"],
            true,
            pair(
                |m: &Model, id: i64| Ok(room_spec(m, id)?.height),
                |m: &mut Model, id: i64, v: f64| {
                    let mut s = room_spec(m, id)?;
                    s.height = v;
                    m.update_room(id, &s)
                },
            ),
        ),
        row(
            "mesh",
            "geom.mesh_bottom",
            Unit::Len,
            LEN,
            0.25,
            Scene,
            &[],
            true,
            pair(
                |m: &Model, id: i64| Ok(mesh_z(m, id)?.0),
                |m: &mut Model, id: i64, v: f64| {
                    let dz = v - mesh_z(m, id)?.0;
                    m.move_mesh(id, (0.0, 0.0, dz))
                },
            ),
        ),
        row(
            "mesh",
            "geom.height",
            Unit::Len,
            SIZE,
            0.25,
            Scene,
            &[],
            true,
            pair(
                |m: &Model, id: i64| {
                    let (lo, hi) = mesh_z(m, id)?;
                    Ok(hi - lo)
                },
                set_mesh_height,
            ),
        ),
    ];
    all.extend(crate::elem::struct_rows::rows());
    all.extend(crate::elem::mep::rows());
    all.extend(crate::elem::rebar::geom_rows());
    all.extend(crate::elem::zone_shaft::rows());
    all.extend(crate::elem::datum::rows());
    all.extend(crate::elem::room_fam::rows());
    all
}

const STAIR_SHAPES: &[&str] = &["geom.shape.straight", "geom.shape.l", "geom.shape.u"];
const STAIR_TURNS: &[&str] = &["geom.turn.left", "geom.turn.right"];
/// Gap between the two flights of a stair that becomes U-shaped.
const U_GAP: f64 = 0.2;

fn stair_shape_get(m: &Model, id: i64) -> Result<f64, Error> {
    Ok(match m.stair(id)?.shape {
        ddc_model::StairShape::Straight => 0.0,
        ddc_model::StairShape::L { .. } => 1.0,
        ddc_model::StairShape::U { .. } => 2.0,
        ddc_model::StairShape::Spiral { .. } => 3.0,
    })
}

/// Straight, L or U; the turn side and the first flight carry over.
fn stair_shape_set(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    use ddc_model::StairShape as S;
    let mut s = m.stair(id)?;
    let (left, first, gap) = match s.shape {
        S::Straight => (true, None, U_GAP),
        S::L { left, first } => (left, first, U_GAP),
        S::U { left, first, gap } => (left, first, gap),
        S::Spiral { .. } => (true, None, U_GAP),
    };
    s.shape = match v.round() as i64 {
        0 => S::Straight,
        1 => S::L { left, first },
        2 => S::U { left, first, gap },
        3 => return Err(Error::Invalid("set spiral to [radius m, core m, turn deg] to make a spiral stair".into())),
        _ => return Err(Error::Invalid("stair shape out of range".into())),
    };
    m.update_stair(id, &s)
}

fn stair_turn_get(m: &Model, id: i64) -> Result<f64, Error> {
    use ddc_model::StairShape as S;
    match m.stair(id)?.shape {
        S::L { left, .. } | S::U { left, .. } => Ok(if left { 0.0 } else { 1.0 }),
        S::Straight | S::Spiral { .. } => Err(Error::Invalid("a straight stair does not turn".into())),
    }
}

fn stair_turn_set(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    use ddc_model::StairShape as S;
    let mut s = m.stair(id)?;
    let to_left = v < 0.5;
    match &mut s.shape {
        S::L { left, .. } | S::U { left, .. } => *left = to_left,
        S::Straight | S::Spiral { .. } => return Err(Error::Invalid("a straight stair does not turn".into())),
    }
    m.update_stair(id, &s)
}

/// Only a spiral whose core is narrow enough for a post has the row.
fn stair_post_get(m: &Model, id: i64) -> Result<f64, Error> {
    let s = m.stair(id)?;
    if s.shape.takes_post() {
        Ok(f64::from(u8::from(s.post)))
    } else {
        Err(Error::Invalid("only a spiral stair with a core up to 0.2 m has a post".into()))
    }
}

fn stair_post_set(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    stair_post_get(m, id)?;
    let mut s = m.stair(id)?;
    s.post = v >= 0.5;
    m.update_stair(id, &s)
}

/// The stair, if it has straight flights: a spiral takes its going and width from radius and turn.
fn with_flights(m: &Model, id: i64) -> Result<ddc_model::StairSpec, Error> {
    let s = m.stair(id)?;
    if matches!(s.shape, ddc_model::StairShape::Spiral { .. }) {
        return Err(Error::Invalid("a spiral stair has no flight: set spiral [radius, core, turn]".into()));
    }
    Ok(s)
}

fn no_stringer() -> Error {
    Error::Invalid("stair has no stringer".into())
}

fn row_of(kind: &str, key: &str) -> Option<Row> {
    rows().into_iter().find(|r| r.kind == kind && r.key == key)
}

/// (id, name) of a type table; the name is a constant of the registry.
pub fn type_options(m: &Model, table: &str) -> Vec<(i64, String)> {
    let Ok(mut st) = m
        .sql()
        .prepare(&format!("SELECT id, name FROM {table} ORDER BY id"))
    else {
        return vec![];
    };
    let Ok(rows) = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) else {
        return vec![];
    };
    rows.filter_map(Result::ok).collect()
}

/// One grid row. `known` replaces the model read where the caller has the value already.
fn edit_row(ui: &mut egui::Ui, ed: &Editor, r: &Row, id: i64, known: Option<f64>) -> Option<f64> {
    // idle frames read nothing: the value is cached on (revision, total_changes), like port-perf
    let rk = ed.cache_key();
    let cur = match known {
        Some(v) => v,
        None => {
            let ck = egui::Id::new(("geom_props.get", r.kind, r.key, id));
            let hit = ui
                .data(|d| d.get_temp::<((u64, u64), Option<f64>)>(ck))
                .filter(|c| c.0 == rk);
            let got = match hit {
                Some(c) => c.1,
                None => {
                    let g = (r.get)(&ed.model, id).ok();
                    ui.data_mut(|d| d.insert_temp(ck, (rk, g)));
                    g
                }
            };
            // NaN: the parts of one element differ, there is no one value to show
            got.filter(|v| !v.is_nan())?
        }
    };
    let label = tr(r.key, &[]);
    let u = ed.tool.units;
    let key = egui::Id::new(("geom_props", r.kind, r.key, id));
    let rev = ed.revision;
    let mut v = ui
        .data(|d| d.get_temp::<(u64, f64)>(key))
        .filter(|b| b.0 == rev)
        .map_or(cur, |b| b.1);
    let done = match r.unit {
        Unit::Len => ui_kit::kv_field(ui, key, &label, &mut v, ui_kit::NumKind::Len(u), r.lo, r.hi, unit_label(u)),
        Unit::Deg => {
            let shown = v.to_degrees();
            let mut d = shown;
            let c = ui_kit::kv_field(ui, key, &label, &mut d, ui_kit::NumKind::DEG, r.lo, r.hi, "\u{b0}");
            if d != shown {
                v = d.to_radians();
            }
            c
        }
        Unit::Pct => ui_kit::kv_field(ui, key, &label, &mut v, ui_kit::NumKind::PCT, r.lo, r.hi, "%"),
        Unit::Count => ui_kit::kv_field(ui, key, &label, &mut v, ui_kit::NumKind::COUNT, r.lo, r.hi, ""),
        Unit::Flag => match ui_kit::kv_check(ui, &label, Some(v >= 0.5)) {
            Some(on) => {
                v = f64::from(u8::from(on));
                true
            }
            None => false,
        },
        Unit::Type(table) => {
            let tk = egui::Id::new(("geom_props.types", table));
            let opts = match ui
                .data(|d| d.get_temp::<((u64, u64), Vec<(i64, String)>)>(tk))
                .filter(|c| c.0 == rk)
            {
                Some(c) => c.1,
                None => {
                    let o = type_options(&ed.model, table);
                    ui.data_mut(|d| d.insert_temp(tk, (rk, o.clone())));
                    o
                }
            };
            let name = opts
                .iter()
                .find(|o| o.0 == v as i64)
                .map_or("\u{2014}".to_string(), |o| o.1.clone());
            pick(ui, &label, key, name, opts.into_iter(), &mut v)
        }
        Unit::Choice(keys) => {
            let opts = keys.iter().enumerate().map(|(i, k)| (i as i64, tr(k, &[])));
            let name = keys
                .get(v as usize)
                .map_or_else(String::new, |k| tr(k, &[]));
            pick(ui, &label, key, name, opts, &mut v)
        }
    };
    ui.data_mut(|d| d.insert_temp(key, (rev, v)));
    let len_u = matches!(r.unit, Unit::Len).then_some(u);
    (done && value_changed(cur, v, len_u)).then_some(v)
}

/// Lengths compare by their shown text: Enter on an untouched field re-parses the rounded text
/// and must not commit it.
fn value_changed(cur: f64, v: f64, len_units: Option<Units>) -> bool {
    if (v - cur).abs() <= 1e-9 {
        return false;
    }
    len_units.is_none_or(|u| edit_length(cur, u) != edit_length(v, u))
}

fn pick(
    ui: &mut egui::Ui,
    label: &str,
    salt: egui::Id,
    selected: String,
    opts: impl Iterator<Item = (i64, String)>,
    v: &mut f64,
) -> bool {
    let (mut ids, mut names): (Vec<i64>, Vec<String>) = opts.unzip();
    // a value missing from the list shows `selected` as a placeholder row that sets nothing
    if !ids.contains(&(*v as i64)) {
        ids.insert(0, i64::MIN);
        names.insert(0, selected);
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut at = ids.iter().position(|i| *i == *v as i64 || *i == i64::MIN).unwrap_or(0);
    let changed = ui_kit::kv_dropdown(ui, label, salt, &mut at, &names).changed();
    if changed {
        if let Some(id) = ids.get(at).filter(|i| **i != i64::MIN) {
            *v = *id as f64;
            return true;
        }
    }
    false
}

/// Applies one row as one undo step; a refusal reaches the status line.
pub fn commit(ed: &mut Editor, r: &Row, id: i64, v: f64) {
    let set = r.set;
    let op = OpFn(Arc::new(move |m: &mut Model| set(m, id, v)));
    ed.status = Some(match ed.run_op(op) {
        Ok(()) => tr("geom.changed", &[]),
        Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
    });
}

/// Panel rows of this element kind.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, kind: &str, id: i64) {
    show_rows(ui, ed, kind, id, |_| true);
}

/// The panel rows of this element kind that `keep` lets through.
pub fn show_rows(ui: &mut egui::Ui, ed: &mut Editor, kind: &str, id: i64, keep: impl Fn(&Row) -> bool) {
    let rows: Vec<Row> = multi_rows(kind).into_iter().filter(|r| keep(r)).collect();
    if rows.is_empty() {
        return;
    }
    let mut pending = None;
    let shown: &Editor = ed;
    // sizes first, then the rows that pick a type or a variant
    let (build, size): (Vec<Row>, Vec<Row>) = rows
        .into_iter()
        .partition(|r| matches!(r.unit, Unit::Type(_) | Unit::Choice(_)));
    let kw = ui_kit::shared_key_w(ui);
    for (key, group) in [("geom_props.dimensions", size), ("geom_props.construction", build)] {
        if group.is_empty() {
            continue;
        }
        ui_kit::group_title(ui, &tr(key, &[]));
        ui_kit::props_at(ui, &format!("geom.{kind}.{id}.{key}"), kw, |ui| {
            for r in &group {
                if let Some(v) = edit_row(ui, shown, r, id, None) {
                    pending = Some((*r, v));
                }
            }
        });
    }
    if let Some((r, v)) = pending {
        commit(ed, &r, id, v);
    }
    if kind == "col" {
        limits_rooms_row(ui, ed, id, kw);
    }
    // the kinds whose own panel has no material field
    if matches!(kind, "stair" | "railing") {
        material_row(ui, ed, kind, id, kw);
    }
}

/// Whether the column takes its section off the rooms it stands in.
fn limits_rooms_row(ui: &mut egui::Ui, ed: &mut Editor, id: i64, kw: f32) {
    let Ok(was) = ed.model.column_limits_rooms(id) else {
        return;
    };
    let mut on = was;
    ui_kit::props_at(ui, &format!("geom.col.{id}.limits_rooms"), kw, |ui| {
        ui_kit::kv_widget(ui, &tr("sched.col.limits_rooms", &[]), |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            ddc_ui::widgets::checkbox(ui, &th, &mut on, &tr(if was { "sch.val.yes" } else { "sch.val.no" }, &[]));
        });
    });
    if on != was {
        let op = OpFn(Arc::new(move |m: &mut Model| m.set_column_limits_rooms(id, on)));
        ed.status = Some(match ed.run_op(op) {
            Ok(()) => tr("geom.changed", &[]),
            Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
        });
    }
}

/// Text of the material, set by the property the AI tools set.
fn material_row(ui: &mut egui::Ui, ed: &mut Editor, kind: &str, id: i64, kw: f32) {
    let Some(f) = crate::elem::fields::of(kind).find(|f| f.name == "material") else {
        return;
    };
    let rk = ed.cache_key();
    let key = egui::Id::new(("geom_props.material", f.table, id));
    let mut text = match ui.data(|d| d.get_temp::<((u64, u64), String)>(key)).filter(|c| c.0 == rk) {
        Some(c) => c.1,
        None => match (f.get)(&ed.model, id) {
            Ok(t) => t,
            Err(_) => return,
        },
    };
    let (mut done, mut left) = (false, false);
    ui_kit::props_at(ui, &format!("geom.{kind}.{id}.material"), kw, |ui| {
        ui_kit::kv_widget(ui, &tr("sp.material", &[]), |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut text).id(key.with("edit")));
            left = r.lost_focus();
            done = left && !ui.input(|i| i.key_pressed(egui::Key::Escape));
            if r.has_focus() && (f.get)(&ed.model, id).is_ok_and(|now| now != text) {
                ddc_ui::widgets::field::note_typing(ui.ctx(), r.id, &tr("sp.material", &[]), &text);
            }
        });
    });
    if done && (f.get)(&ed.model, id).is_ok_and(|now| now != text.trim()) {
        commit_text(ed, f, id, text.clone());
    }
    // a left field shows the model again: Esc and a refusal both drop the typed text
    if left {
        ui.data_mut(|d| d.remove::<((u64, u64), String)>(key));
    } else {
        ui.data_mut(|d| d.insert_temp(key, (rk, text)));
    }
}

pub(crate) fn commit_text(ed: &mut Editor, f: &'static crate::elem::fields::Field, id: i64, text: String) {
    let op = OpFn(Arc::new(move |m: &mut Model| (f.set)(m, id, &text)));
    ed.status = Some(match ed.run_op(op) {
        Ok(()) => tr("geom.changed", &[]),
        Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
    });
}

/// Stairs and railings have no `Sel` yet: a 3D click leaves them in the grip focus only.
pub fn show_focus(ui: &mut egui::Ui, ed: &mut Editor) -> bool {
    use crate::grips::Kind;
    if !ed.selection.is_empty() {
        return false;
    }
    let [(k, id)] = ed.grip.focus.as_slice() else {
        return false;
    };
    let id = *id;
    let (kind, title) = match k {
        Kind::Stair => ("stair", "geom.title.stair"),
        Kind::Railing => ("railing", "geom.title.railing"),
        _ => return false,
    };
    let alive = rows()
        .iter()
        .any(|r| r.kind == kind && (r.get)(&ed.model, id).is_ok());
    if !alive {
        return false;
    }
    ui_kit::element_header(ui, kind, &tr(title, &[]), "", id);
    show(ui, ed, kind, id);
    true
}

fn note(ui: &mut egui::Ui, text: String) {
    ui.add(egui::Label::new(egui::RichText::new(text).small().weak()).wrap());
}

/// Imported mesh: what is measured from its triangles and what may honestly change.
pub fn mesh_block(ui: &mut egui::Ui, ed: &mut Editor, b: &BodyItem) {
    let u = ed.tool.units;
    let exact = b.mesh.as_deref().is_some_and(mesh_height_exact);
    let (bottom, height) = (b.zmin, b.zmax - b.zmin);
    let mut pending = None;
    let shown: &Editor = ed;
    ui_kit::props(ui, &format!("geom.mesh.{}", b.id), |ui| {
        if height >= 0.0 {
            if let Some(r) = row_of("mesh", "geom.mesh_bottom") {
                if let Some(v) = edit_row(ui, shown, &r, b.id, Some(bottom)) {
                    pending = Some((r, v));
                }
            }
        }
        match row_of("mesh", "geom.height").filter(|_| exact) {
            Some(r) => {
                if let Some(v) = edit_row(ui, shown, &r, b.id, Some(height)) {
                    pending = Some((r, v));
                }
            }
            None if height >= 0.0 => {
                prop_row(ui, &tr("geom.height", &[]), &display_length(height, u));
            }
            None => {}
        }
    });
    if !exact {
        note(ui, tr("geom.mesh_not_prism", &[]));
    }
    if let Some((r, v)) = pending {
        commit(ed, &r, b.id, v);
    }
    note(ui, tr("geom.from_shape", &[("cmd", &tr("geom.make_editable", &[]))]));
    let th = ddc_ui::theme::of(ui.ctx());
    let button = ddc_ui::widgets::Button::secondary(&tr("geom.make_editable", &[]))
        .show(ui, &th)
        .on_hover_text(tr("geom.make_editable_tip", &[]));
    if button.clicked() {
        make_editable(ed, b.id);
    }
}

/// Converts on a confident recognition only; otherwise explains and opens the review window.
pub fn make_editable(ed: &mut Editor, id: i64) {
    let found = match ed.model.recognize_mesh(id, None) {
        Ok(c) => c,
        Err(e) => {
            ed.status = Some(tr("geom.not_changed", &[("e", e.in_words().as_str())]));
            return;
        }
    };
    let best = found
        .into_iter()
        .filter(|c| c.consistent && c.confidence >= MIN_CONFIDENCE)
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence));
    let Some(best) = best else {
        ed.status = Some(tr("geom.no_fit", &[]));
        crate::mesh_tools::open_convert();
        return;
    };
    let report: Arc<Mutex<Option<ddc_model::ConvertReport>>> = Arc::new(Mutex::new(None));
    let out = report.clone();
    let items = vec![(id, best.fit)];
    let keep = crate::mesh_tools::keep_source();
    let op = OpFn(Arc::new(move |m: &mut Model| {
        let r = m.convert_meshes(&items, keep)?;
        if let Ok(mut g) = out.lock() {
            *g = Some(r);
        }
        Ok(())
    }));
    if let Err(e) = ed.run_op(op) {
        ed.status = Some(tr("geom.not_changed", &[("e", e.in_words().as_str())]));
        return;
    }
    let rep = report.lock().ok().and_then(|g| g.clone());
    match rep.as_ref().and_then(|r| r.done.first()) {
        Some(c) => {
            select_converted(ed, c.table, c.id);
            ed.status = Some(tr("geom.converted", &[]));
        }
        None => {
            // the op changed nothing: leave no empty undo step behind it
            ed.undo();
            ed.status = Some(tr("geom.no_fit", &[]));
            crate::mesh_tools::open_convert();
        }
    }
}

fn select_converted(ed: &mut Editor, table: &str, id: i64) {
    use crate::editor::bodies::BodyKind as K;
    use crate::grips::Kind;
    let sel = match table {
        "wall" => Some(Sel::Wall(id)),
        "slab" => Some(Sel::Slab(id)),
        "col" => Some(Sel::Body(K::Column, id)),
        "beam" => Some(Sel::Body(K::Beam, id)),
        "ceiling" => Some(Sel::Body(K::Ceiling, id)),
        "mep_run" => Some(Sel::Mep(id)),
        "curtain_wall" => Some(Sel::Curtain(id)),
        "roof" | "stair" | "railing" | "grid" | "ref_plane" => {
            crate::elem::by_table(table).and_then(|f| f.sel(id))
        }
        _ => None,
    };
    ed.selection = sel.into_iter().collect();
    ed.grip.focus = match table {
        "stair" => vec![(Kind::Stair, id)],
        "railing" => vec![(Kind::Railing, id)],
        _ => vec![],
    };
}

fn words() -> &'static [String] {
    static WORDS: OnceLock<Vec<String>> = OnceLock::new();
    WORDS.get_or_init(|| {
        use ddc_ui::i18n::{Catalog, Lang};
        let c = Catalog::new(Lang::En);
        [Lang::En, Lang::Ru]
            .into_iter()
            .flat_map(|l| {
                c.t_in(l, "geom.words")
                    .split(',')
                    .map(|w| w.trim().to_lowercase())
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// Words of a source key: "Dimensions: BaseOffset" gives dimensions, base, offset.
fn tokens(key: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if !c.is_alphanumeric() || (prev_lower && c.is_uppercase()) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }
        if c.is_alphanumeric() {
            cur.extend(c.to_lowercase());
        }
        prev_lower = c.is_lowercase();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A stored source value named like a dimension. It stays data: its meaning in the source
/// (base, reference, unit) is not known here, so it never drives geometry.
pub fn looks_geometric(key: &str) -> bool {
    let w = words();
    tokens(key).iter().any(|t| w.contains(t))
}

/// A stored property row; dimension-like names carry a visible data-only tag.
pub fn prop_row(ui: &mut egui::Ui, k: &str, v: &str) {
    if looks_geometric(k) {
        let tag = format!("{k} \u{b7} {}", tr("geom.data_tag", &[]));
        ui_kit::kv_num(ui, &tag, v.to_string());
    } else {
        ui_kit::kv_num(ui, k, v.to_string());
    }
}

/// One line under the stored rows when some of them read like dimensions.
pub fn data_note<'a>(ui: &mut egui::Ui, mesh: bool, mut keys: impl Iterator<Item = &'a str>) {
    if keys.any(looks_geometric) {
        let key = if mesh {
            "geom.data_only.mesh"
        } else {
            "geom.data_only.native"
        };
        note(ui, tr(key, &[]));
    }
}

fn no_slope() -> Error {
    Error::Invalid("roof: no sloped edge".into())
}

/// Radians; NaN when the sloped edges of this roof differ.
pub(crate) fn roof_slope_get(m: &Model, id: i64) -> Result<f64, Error> {
    let s = m.roof(id)?;
    let ddc_model::RoofKind::Footprint { slopes, .. } = &s.kind else {
        return Err(no_slope());
    };
    let mut it = slopes.iter().flatten();
    let first = *it.next().ok_or_else(no_slope)?;
    Ok(if it.all(|x| (x - first).abs() < 1e-9) {
        first.to_radians()
    } else {
        f64::NAN
    })
}

pub(crate) fn roof_slope_set(m: &mut Model, id: i64, v: f64) -> Result<(), Error> {
    let mut s = m.roof(id)?;
    let ddc_model::RoofKind::Footprint { slopes, .. } = &mut s.kind else {
        return Err(no_slope());
    };
    if slopes.iter().all(Option::is_none) {
        return Err(no_slope());
    }
    let deg = (v.to_degrees() * 1e9).round() / 1e9;
    for x in slopes.iter_mut().flatten() {
        *x = deg;
    }
    m.update_roof(id, &s)
}

/// Rows of a multi-selection of one table: the panel rows plus values only a selection needs.
pub fn multi_rows(kind: &str) -> Vec<Row> {
    let mut v: Vec<Row> = rows()
        .into_iter()
        .filter(|r| r.kind == kind && r.in_panel)
        .collect();
    if kind == "roof" {
        v.push(Row {
            kind: "roof",
            key: "geom_props.roof_slope",
            unit: Unit::Deg,
            lo: 1.0,
            hi: 88.0,
            delta: 5f64.to_radians(),
            effect: Effect::Scene,
            fields: &["kind"],
            in_panel: true,
            get: roof_slope_get,
            set: roof_slope_set,
        });
    }
    v
}

/// A row that is a plain stored column, read for all `ids` in one query; None for the other rows
/// and when an id has no value there (its reader then says why).
fn column_values(m: &Model, kind: &str, key: &str, ids: &[i64]) -> Option<Vec<f64>> {
    let col = match (kind, key) {
        ("wall", "geom.base_offset") => "base_offset",
        ("slab", "geom.offset") => "offset",
        ("slab", "geom.type") => "stype",
        ("col", "geom.base_offset") => "base_offset",
        ("col", "geom.top_offset") => "top_offset",
        ("col", "geom.rotation") => "rotation",
        ("col", "geom.x") => "x",
        ("col", "geom.y") => "y",
        ("col", "geom.type") => "mtype",
        ("beam", "geom.z_start") => "az",
        ("beam", "geom.z_end") => "bz",
        ("beam", "geom.rotation") => "rotation",
        ("beam", "geom.start_ext") => "start_ext",
        ("beam", "geom.end_ext") => "end_ext",
        ("beam", "geom.type") => "mtype",
        ("railing", "geom.height") => "height",
        ("railing", "geom.post_spacing") => "post_spacing",
        ("railing", "geom.baluster_spacing") => "baluster_spacing",
        ("railing", "geom.post") => "post",
        ("railing", "geom.baluster") => "baluster",
        ("railing", "geom.rail_w") => "rail_w",
        ("railing", "geom.rail_h") => "rail_h",
        _ => return None,
    };
    let list = format!("[{}]", ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
    let sql = format!("SELECT id, {col} FROM {kind} WHERE id IN (SELECT value FROM json_each(?1))");
    let mut st = m.sql().prepare_cached(&sql).ok()?;
    let found: std::collections::HashMap<i64, f64> = st
        .query_map([list], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()?
        .collect::<Result<_, _>>()
        .ok()?;
    ids.iter().map(|id| found.get(id).copied()).collect()
}

/// How many of `ids` are pinned, in one query.
fn pinned_count(m: &Model, kind: &str, ids: &[i64]) -> usize {
    let list = format!("[{}]", ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
    let sql = "SELECT count(DISTINCT ref) FROM el_pin WHERE kind=?1 AND ref IN (SELECT value FROM json_each(?2))";
    let n: rusqlite::Result<i64> = m.sql().query_row(sql, (kind, list), |r| r.get(0));
    n.map_or(0, |n| n as usize)
}

/// Rows every element has, with the shared value or None when the values differ.
pub fn multi_values(m: &Model, kind: &str, ids: &[i64]) -> Vec<(Row, Option<f64>)> {
    if ids.is_empty() {
        return vec![];
    }
    multi_rows(kind)
        .into_iter()
        .filter_map(|r| {
            let vals: Vec<f64> = match column_values(m, kind, r.key, ids) {
                Some(v) => v,
                None => ids.iter().map(|&id| (r.get)(m, id)).collect::<Result<_, _>>().ok()?,
            };
            let first = vals[0];
            let same = first.is_finite() && vals.iter().all(|v| (v - first).abs() <= 1e-9);
            Some((r, same.then_some(first)))
        })
        .collect()
}

/// Selected ids per element table, in order of first appearance; sub-elements are skipped.
pub fn tables_of(sels: &[Sel]) -> Vec<(&'static str, Vec<i64>)> {
    let mut out: Vec<(&'static str, Vec<i64>)> = vec![];
    for s in sels {
        let id = match *s {
            Sel::Panel(..) => continue,
            Sel::Wall(i)
            | Sel::Opening(i)
            | Sel::Curtain(i)
            | Sel::Slab(i)
            | Sel::Room(i)
            | Sel::Mass(i)
            | Sel::Mep(i)
            | Sel::Comp(i)
            | Sel::Anno(i)
            | Sel::Ext(_, i)
            | Sel::Body(_, i) => i,
        };
        let Some(f) = crate::elem::of_sel(*s) else {
            continue;
        };
        match out.iter_mut().find(|g| g.0 == f.table) {
            Some(g) => g.1.push(id),
            None => out.push((f.table, vec![id])),
        }
    }
    out
}

/// Why the value may not go to these elements; checked for all of them before any write.
pub fn refusal(m: &Model, r: &Row, ids: &[i64], v: f64, u: Units) -> Option<String> {
    match r.unit {
        Unit::Type(table) => {
            if !type_options(m, table).iter().any(|o| o.0 as f64 == v) {
                return Some(tr("geom_props.no_type", &[]));
            }
        }
        Unit::Choice(keys) => {
            if !(v >= 0.0 && (v as usize) < keys.len()) {
                return Some(tr("geom_props.no_type", &[]));
            }
        }
        _ => {
            let shown = if r.unit == Unit::Deg { v.to_degrees() } else { v };
            if !shown.is_finite() || shown < r.lo - 1e-9 || shown > r.hi + 1e-9 {
                let f = |x: f64| match r.unit {
                    Unit::Len => display_length(x, u),
                    Unit::Deg => format!("{x}\u{b0}"),
                    _ => format!("{x}"),
                };
                return Some(tr(
                    "geom_props.out_of_range",
                    &[("lo", f(r.lo).as_str()), ("hi", f(r.hi).as_str())],
                ));
            }
        }
    }
    for &id in ids {
        match m.is_pinned(r.kind, id) {
            Ok(false) => {}
            Ok(true) => return Some(tr("geom_props.pinned", &[("id", id.to_string().as_str())])),
            Err(e) => return Some(e.to_string()),
        }
    }
    None
}

/// One row to every id as one model record and one undo step; any refusal writes nothing.
/// Returns how many elements changed.
pub fn commit_many(ed: &mut Editor, r: &Row, ids: &[i64], v: f64) -> usize {
    if let Some(why) = refusal(&ed.model, r, ids, v, ed.tool.units) {
        let why = crate::units::named_reason(crate::ui_is_ru(), &tr(r.key, &[]), &why);
        ed.say(crate::status::Severity::Refusal, tr("geom_props.refused", &[("e", why.as_str())]));
        return 0;
    }
    let todo: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|&id| match (r.get)(&ed.model, id) {
            Ok(c) => c.is_nan() || (c - v).abs() > 1e-9,
            Err(_) => true,
        })
        .collect();
    let n = todo.len();
    if n == 0 {
        ed.say(crate::status::Severity::Info, tr("geom_props.same", &[("n", ids.len().to_string().as_str())]));
        return 0;
    }
    let (set, kind) = (r.set, format!("{}_geom_multi", r.kind));
    // one journal record, so one undo restores every element; an error rolls all of it back
    let op = OpFn(Arc::new(move |m: &mut Model| {
        // the derived tables are recomputed once, not once per element
        m.atomic(&kind, |m| m.with_derived_held(|m| todo.iter().try_for_each(|&id| set(m, id, v))))
    }));
    let top = ed.model.op_top().ok();
    let ns = n.to_string();
    match ed.run_op(op) {
        Ok(()) => {
            ed.status = Some(tr("geom_props.changed", &[("n", ns.as_str())]));
            n
        }
        // the record is written and only the reload failed
        Err(e) if ed.model.op_top().ok() != top => {
            ed.status = Some(tr("geom_props.not_refreshed", &[("e", e.in_words().as_str())]));
            n
        }
        Err(e) => {
            ed.status = Some(tr("geom_props.refused", &[("e", e.in_words().as_str())]));
            0
        }
    }
}

/// One row of a multi-selection: the shared value, or an empty field marked as varying.
fn multi_row(
    ui: &mut egui::Ui,
    ed: &Editor,
    r: &Row,
    ids: &[i64],
    common: Option<f64>,
) -> Option<f64> {
    let label = tr(r.key, &[]);
    let varies = tr("geom_props.varies", &[]);
    let tip = tr("geom_props.tip", &[("n", ids.len().to_string().as_str())]);
    let u = ed.tool.units;
    let key = egui::Id::new(("geom_multi", r.kind, r.key, ids));
    match r.unit {
        Unit::Len | Unit::Deg | Unit::Pct | Unit::Count => {
            let hint = if common.is_none() { varies.as_str() } else { "" };
            let (kind, unit) = match r.unit {
                Unit::Len => (ui_kit::NumKind::Len(u), unit_label(u)),
                Unit::Deg => (ui_kit::NumKind::DEG, "\u{b0}"),
                Unit::Pct => (ui_kit::NumKind::PCT, "%"),
                _ => (ui_kit::NumKind::COUNT, ""),
            };
            let deg = r.unit == Unit::Deg;
            let cur = common.map(|v| if deg { v.to_degrees() } else { v });
            let out = ui_kit::kv_opt(ui, key, &label, cur, kind, r.lo, r.hi, unit, &tip, hint);
            out.map(|v| if deg { v.to_radians() } else { v })
        }
        Unit::Flag => ui_kit::kv_check(ui, &label, common.map(|v| v >= 0.5)).map(|on| f64::from(u8::from(on))),
        Unit::Type(table) => {
            let opts = type_options(&ed.model, table);
            let name = match common {
                None => varies,
                Some(v) => opts
                    .iter()
                    .find(|o| o.0 as f64 == v)
                    .map_or("\u{2014}".to_string(), |o| o.1.clone()),
            };
            let mut v = common.unwrap_or(-1.0);
            pick(ui, &label, key, name, opts.into_iter(), &mut v).then_some(v)
        }
        Unit::Choice(keys) => {
            let name = match common {
                None => varies,
                Some(v) => keys
                    .get(v as usize)
                    .map_or_else(String::new, |k| tr(k, &[])),
            };
            let opts = keys.iter().enumerate().map(|(i, k)| (i as i64, tr(k, &[])));
            let mut v = common.unwrap_or(-1.0);
            pick(ui, &label, key, name, opts, &mut v).then_some(v)
        }
    }
}

/// Shared values and pinned count of one table group, read once per model revision.
/// One table block: table, ids, shared values, pinned count.
type MultiGroup = (&'static str, Vec<i64>, Vec<(Row, Option<f64>)>, usize);

/// Properties of a multi-selection: one block per element table with the rows all of its
/// elements have; a differing value shows as varying, Enter writes it to all of them in one
/// undo step. False: no selected table has such rows (the caller shows its own hint).
pub fn show_multi(ui: &mut egui::Ui, ed: &mut Editor, sels: &[Sel]) -> bool {
    let groups = crate::selection::kept(ui, "geom_multi", ed.cache_key(), sels, || {
        tables_of(sels)
            .into_iter()
            .map(|(table, ids)| {
                let vals = multi_values(&ed.model, table, &ids);
                let pinned = pinned_count(&ed.model, table, &ids);
                (table, ids, vals, pinned)
            })
            .filter(|g| !g.2.is_empty())
            .collect::<Vec<MultiGroup>>()
    });
    if groups.is_empty() {
        return false;
    }
    let mut pending = None;
    let shown: &Editor = ed;
    for (table, ids, vals, pinned) in groups.iter() {
        let kind = tr(&format!("geom_props.kind.{table}"), &[]);
        let n = ids.len().to_string();
        let head = tr("geom_props.head", &[("kind", kind.as_str()), ("n", n.as_str())]);
        let Some(mut rows_ui) = ui_kit::section_keyed(ui, &format!("geom_props.head.{table}"), &head, None) else { continue };
        let ui = rows_ui.ui();
        ui_kit::props(ui, &format!("geom.multi.{table}"), |ui| {
            for (r, common) in vals {
                if let Some(v) = multi_row(ui, shown, r, ids, *common) {
                    pending = Some((*r, ids.clone(), v));
                }
            }
        });
        if *pinned > 0 {
            ui_kit::hint(ui, tr("geom_props.pinned_note", &[("n", pinned.to_string().as_str())]));
        }
    }
    if let Some((r, ids, v)) = pending {
        commit_many(ed, &r, &ids, v);
    }
    true
}

/// Width or height of a run's section. A pipe of a catalog keeps a nominal diameter: the one whose
/// outer diameter is nearest.
fn set_run_side(m: &mut Model, id: i64, v: f64, width: bool) -> Result<(), Error> {
    let mut s = m.mep_run(id)?;
    let (w, h) = s.section.shape.wh();
    let (w, h) = if width { (v, h) } else { (w, v) };
    if let (MepShape::Round { .. }, Some(of)) = (s.section.shape, s.material) {
        let nearest = of.sizes().into_iter().min_by(|a, b| (a.od - v).abs().total_cmp(&(b.od - v).abs()));
        if let Some(size) = nearest {
            return m.update_mep_run(id, &ddc_model::with_dn(&s, size.dn)?);
        }
    }
    s.section.shape = match s.section.shape {
        MepShape::Round { .. } => {
            s.dn = None;
            MepShape::Round { d: v }
        }
        MepShape::Oval { .. } => MepShape::Oval { w, h },
        _ => MepShape::Rect { w, h },
    };
    m.update_mep_run(id, &s)
}

#[cfg(test)]
#[path = "geom_props_multi_tests.rs"]
mod multi_tests;

#[cfg(test)]
#[path = "geom_props_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
mod column_tests {
    use super::*;

    #[test]
    fn a_pipe_keeps_a_nominal_diameter_when_its_width_is_set() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let system = m.add_mep_system("CW", ddc_model::SystemKind::ColdWater).unwrap();
        let steel = ddc_model::PipeMaterial::Steel;
        let sizes = steel.sizes();
        let (from, to) = (sizes[5], sizes[8]);
        let points = vec![(0.0, 0.0, 2.0), (4.0, 0.0, 2.0)];
        let id = m.add_mep_run(&ddc_model::RunSpec::pipe(system, level, steel, from.dn, points).unwrap()).unwrap();
        set_run_side(&mut m, id, to.od + 0.0004, true).unwrap();
        let s = m.mep_run(id).unwrap();
        assert_eq!((s.dn, s.section.shape.wh().0, s.section.wall), (Some(to.dn), to.od, to.wall));
    }

    /// The one-query read of a row gives what its reader gives element by element.
    #[test]
    fn columns_read_at_once_match_the_readers_and_cost_one_query() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wall_type = m.add_wall_type("W200", &[ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let shape = ddc_model::MemberShape::parse("rect 0.3 0.3").unwrap();
        let member = m.add_member_type("C1", &shape, "concrete").unwrap();
        let walls: Vec<ddc_model::WallSpec> = (0..200)
            .map(|i| ddc_model::WallSpec {
                a: (0.0, i as f64),
                b: (6.0, i as f64),
                level,
                base_offset: 0.25,
                height: 3.0,
                wall_type,
                offset0: None,
            })
            .collect();
        let walls = m.add_walls(&walls).unwrap();
        let cols: Vec<ddc_model::ColumnSpec> = (0..200)
            .map(|i| ddc_model::ColumnSpec {
                level,
                top_level: None,
                member_type: member,
                structural: true,
                at: (1.0, i as f64),
                base_offset: 0.1,
                top_offset: 3.0,
                rotation: 0.5,
                top_at: None,
            })
            .collect();
        let cols = m.add_columns(&cols).unwrap();
        m.count_sql().unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.25 };
        let slab_type = m.add_slab_type("S250", &[layer]).unwrap();
        let slabs: Vec<i64> = (0..5)
            .map(|i| {
                let x = 10.0 * i as f64;
                let outer = vec![(x, 0.0), (x + 4.0, 0.0), (x + 4.0, 4.0), (x, 4.0)];
                m.add_slab(&ddc_model::SlabSpec { level, slab_type, offset: 0.1 * i as f64, outer, holes: vec![] })
                    .unwrap()
            })
            .collect();
        let beams: Vec<ddc_model::BeamSpec> = (0..20)
            .map(|i| ddc_model::BeamSpec {
                level,
                member_type: member,
                a: (0.0, 300.0 + i as f64, 3.0),
                b: (6.0, 300.0 + i as f64, 3.2),
                bulge: 0.0,
                yjust: Default::default(),
                zjust: Default::default(),
                rotation: 0.3,
                start_ext: 0.05,
                end_ext: -0.05,
                join_start: Default::default(),
                join_end: Default::default(),
                top_level: None,
            })
            .collect();
        let beams = m.add_beams(&beams).unwrap();
        let railings: Vec<i64> = (0..5)
            .map(|i| {
                let y = 400.0 + i as f64;
                let path = ddc_model::RailingHost::Path(vec![(0.0, y, 0.0), (4.0, y, 0.0)]);
                m.add_railing(&ddc_model::RailingSpec::new(level, path)).unwrap()
            })
            .collect();
        for (kind, ids) in [("wall", &walls), ("col", &cols), ("slab", &slabs), ("beam", &beams), ("railing", &railings)] {
            let mut checked = 0;
            for r in multi_rows(kind) {
                ddc_model::sql_count::take();
                let Some(at_once) = column_values(&m, kind, r.key, ids) else { continue };
                assert_eq!(ddc_model::sql_count::take().statements, 1, "{kind} {}", r.key);
                let one_by_one: Vec<f64> = ids.iter().map(|&id| (r.get)(&m, id).unwrap()).collect();
                assert_eq!(at_once, one_by_one, "{kind} {}", r.key);
                checked += 1;
            }
            let plain = match kind {
                "wall" => 1,
                "slab" => 2,
                "col" | "beam" => 6,
                _ => 7,
            };
            assert_eq!(checked, plain, "{kind}: every plain column is compared");
        }
        ddc_model::sql_count::take();
        assert_eq!(pinned_count(&m, "wall", &walls), 0);
        assert_eq!(ddc_model::sql_count::take().statements, 1);
    }
}

