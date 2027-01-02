// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Architectural (CL) and structural (SC) column: click inserts, Space rotates 90°,
//! "At intersections" places columns at all grid intersections in one journal entry.

use super::{Active, Kind, Rec};
use crate::editor::Editor;
use ddc_geom::V2;
use ddc_model::{ColumnSpec, Error, MemberShape, Model};

/// Architectural column types: size in the type name and section.
pub const ARCH: [(&str, MemberShape); 4] = [
    ("400×400", MemberShape::Rect { b: 0.4, h: 0.4 }),
    ("300×300", MemberShape::Rect { b: 0.3, h: 0.3 }),
    ("600×400", MemberShape::Rect { b: 0.6, h: 0.4 }),
    ("Ø400", MemberShape::Circle { d: 0.4 }),
];

/// Names of the architectural column types in the catalog language (new documents only: a type
/// already stored in a document keeps its name).
pub fn arch_names(cat: &ddc_ui::Catalog) -> Vec<String> {
    let word = cat.t("agent_draft.type.column");
    ARCH.iter().map(|t| format!("{word} {}", t.0)).collect()
}

/// Section of an architectural column type by its name in any language.
pub fn arch_shape(name: &str) -> Option<MemberShape> {
    let (word, size) = name.rsplit_once(' ')?;
    if !crate::all_langs::column_words().iter().any(|w| w == word) {
        return None;
    }
    ARCH.iter().find(|t| t.0 == size).map(|t| t.1.clone())
}

/// Catalog sizes for structural columns and beams.
pub fn catalog_names(kind: Kind) -> Vec<String> {
    let all = ddc_geom::member::catalog();
    let pick = |pre: &str| -> Vec<String> {
        all.iter()
            .filter(|c| c.0.starts_with(pre))
            .map(|c| c.0.to_string())
            .collect()
    };
    let mut v = match kind {
        Kind::Beam => pick("IPE"),
        _ => pick("HEB"),
    };
    if v.is_empty() {
        v = all.iter().take(8).map(|c| c.0.to_string()).collect();
    }
    v
}

/// Section of the selected type (for preview), m.
pub fn section(a: &Active) -> MemberShape {
    let name = a.type_name();
    if let Some((_, s)) = a.own.as_ref().filter(|o| o.0 == name) {
        return s.clone();
    }
    if let Some(super::project_types::Size::Section(s)) = a.project_type().map(|t| &t.size) {
        return s.clone();
    }
    shape_named(name).unwrap_or(MemberShape::Rect { b: 0.3, h: 0.3 })
}

/// Section of a tool's own size `name`: an architectural column or a catalog profile.
pub fn shape_named(name: &str) -> Option<MemberShape> {
    arch_shape(name).or_else(|| ddc_geom::member::catalog().into_iter().find(|c| c.0 == name).map(|c| c.1))
}

/// Section extents (b along local x, h along y).
pub fn extent(s: &MemberShape) -> (f64, f64) {
    match s {
        MemberShape::Rect { b, h } => (*b, *h),
        MemberShape::Circle { d } => (*d, *d),
        MemberShape::I { h, b, .. } => (*b, *h),
        _ => (0.3, 0.3),
    }
}

/// Member type by name; created if missing (architectural — concrete, catalog — steel).
pub fn ensure_member(m: &mut Model, name: &str) -> Result<(i64, usize), Error> {
    let types = m.member_types()?;
    let Some(s) = arch_shape(name) else {
        let id = m.member_type_for_section(name)?;
        return Ok((id, usize::from(!types.iter().any(|t| t.0 == id))));
    };
    match types.into_iter().find(|t| t.1 == name) {
        Some(t) => Ok((t.0, 0)),
        None => Ok((m.add_member_type(name, &s, "Concrete")?, 1)),
    }
}

pub fn specs(a: &Active, at: &[V2]) -> Vec<ColumnSpec> {
    // level above exists — attach the top to it, otherwise use an unconnected height
    let (top_level, top_offset) = match a.above {
        Some((id, _)) => (Some(id), 0.0),
        None => (None, a.opts.top_off),
    };
    at.iter()
        .map(|p| ColumnSpec {
            level: a.level,
            top_level,
            member_type: 0,
            structural: a.kind == Kind::StructColumn,
            at: (p.x, p.y),
            base_offset: a.opts.base_off,
            top_offset,
            rotation: a.rotation(),
            top_at: None,
        })
        .collect()
}

pub fn rec(a: &Active, at: &[V2]) -> Result<Rec, String> {
    let ty = a.pick();
    let specs = specs(a, at);
    if specs.is_empty() {
        return Err(a.t("tool.err.no_grids"));
    }
    Ok(Rec::new("column", move |m| {
        let (t, n) = ty.member(m)?;
        let ss: Vec<ColumnSpec> = specs
            .iter()
            .cloned()
            .map(|mut s| {
                s.member_type = t;
                s
            })
            .collect();
        m.add_room_columns(&ss)?;
        Ok(n + 1)
    }))
}

/// Columns at the grid intersections that have none on this level (one journal entry).
pub fn at_grids(ed: &mut Editor, a: &mut Active) {
    let all = ed.model.grid_intersections().unwrap_or_default();
    let mut held = standing(ed);
    let mut pts: Vec<V2> = vec![];
    for ((x, y), ..) in &all {
        let p = ddc_geom::v2(*x, *y);
        // three grids may cross at one point
        if !held.iter().any(|q| (*q - p).len() < SAME) {
            held.push(p);
            pts.push(p);
        }
    }
    let r = if pts.is_empty() && !all.is_empty() { Err(a.t("tool.err.all_there")) } else { rec(a, &pts) };
    super::commit(ed, a, r);
}

/// Two columns nearer than this stand at one place, m.
const SAME: f64 = 0.01;

fn standing(ed: &Editor) -> Vec<V2> {
    let sql = "SELECT id, x, y FROM col WHERE level=?1";
    super::structx::ids(ed, sql, ed.level).into_iter().map(|c| ddc_geom::v2(c.1, c.2)).collect()
}
