// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Detailed bodies for the built-in 3D providers, at the 3D view's level of detail: railings with
//! round handrails, posts and balusters; tread nosings; true member sections where the exact
//! joined body is too costly; roof edges (parapet copings, gutters, rain heads and downpipes).

use std::collections::HashMap;

use ddc_geom::detail::{rail, section, stair, Detail, Lod, Mat};
use ddc_geom::mesh::Mesh;
use ddc_geom::v3;
use ddc_render::glam::Vec3;

use super::pick::{push_mesh, Cat, Target};
use super::scene3d::{Part, TAG_RAILING};
use crate::editor::opening_fill::{STEEL, STONE};
use crate::editor::Editor;

pub fn lod(ed: &Editor) -> Lod {
    crate::view_gfx_ui::lod_3d(&ed.model)
}

fn push(p: &mut Part, d: &Detail, z0: f64) {
    for (_, m) in &d.parts {
        p.push(m, z0);
    }
}

/// A railing drawn from its path and sizes; `None` when the railing does not check out.
pub fn railing(ed: &Editor, id: i64) -> Option<Part> {
    let rl = ed.model.railing_geom(id).ok()?;
    let d = rail::build(&rl, lod(ed));
    if d.parts.is_empty() {
        return None;
    }
    let mut p = Part::new(Target::new(Cat::Railing, id), TAG_RAILING);
    push(&mut p, &d, ed.elevation);
    Some(p)
}

/// Nosings of the stair's treads, added to its body.
pub fn stair_nosings(ed: &Editor, id: i64, p: &mut Part) {
    if let Ok(s) = ed.model.stair_layout(id) {
        push(p, &stair::nosings(&s, ed.detail.nosing, lod(ed)), ed.elevation);
    }
}

pub fn member_shapes(m: &ddc_model::Model) -> HashMap<i64, ddc_model::MemberShape> {
    m.member_types().unwrap_or_default().into_iter().map(|t| (t.0, t.2)).collect()
}

/// Straight member a → b (scene frame) with its true section, the section's depth along `up`.
pub fn section_bar(s: &ddc_model::MemberShape, a: Vec3, b: Vec3, up: Vec3, lod: Lod) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let f = |q: Vec3| v3(q.x as f64, q.y as f64, q.z as f64);
    let mut m = Mesh::default();
    section::bar(&mut m, s, f(a), f(b), f(up), lod);
    let (mut pos, mut tris) = (vec![], vec![]);
    push_mesh(&mut pos, &mut tris, &m, 0.0);
    (pos, tris)
}

/// Edge details of the level's roofs, as parts of each roof: stone copings, metal drainage.
pub fn roof_edges(ed: &Editor, lv: i64) -> Vec<Part> {
    let mut out = vec![];
    for (id, e) in ed.model.roof_edge_details(lv, &ed.detail, lod(ed)) {
        for (mat, mesh) in &e.parts {
            let rgb = if *mat == Mat::Stone { STONE } else { STEEL };
            let mut p = Part::new(Target::new(Cat::Roof, id), ddc_render::tag_rgb(rgb, false));
            p.push(mesh, ed.elevation);
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_sections_are_not_blocks() {
        let s = ddc_model::MemberShape::I { h: 0.3, b: 0.15, tw: 0.007, tf: 0.011 };
        let (pos, tris) = section_bar(&s, Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0), Vec3::X, Lod::Coarse);
        assert!(pos.len() > 8 && tris.len() > 12);
    }
}
