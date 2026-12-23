// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where an element stands, for the read answers: its box and, for flat elements, its outline,
//! so a model can check what it drew without a picture. Metres, project coordinates.
use super::fmt;
use ddc_model::Model;
use serde_json::{json, Value as J};

/// Points of an outline a reply carries; the outline says when it was cut.
const OUTLINE_MAX: usize = ddc_ai::limits::READ_OUTLINE_POINTS.us();

/// `{"min": [x, y, z], "max": [x, y, z]}` of the element's body, `None` for one without a body.
pub(super) fn bbox(m: &Model, cat: &str, id: i64) -> Option<J> {
    let table = super::qspatial::body_table(cat)?;
    let b = m
        .clash_element_bounds(&[(table.to_string(), id)])
        .ok()?
        .pop()
        .flatten()?;
    let p = |v: ddc_geom::V3| json!([fmt::num(v.x), fmt::num(v.y), fmt::num(v.z)]);
    Some(json!({"min": p(b.min), "max": p(b.max)}))
}

/// `{"start": [x, y, z], "end": [x, y, z], "length"}` of a member's line: a beam, brace,
/// column or straight extrusion solid (its section centroid line); a solid that has none says
/// why under `none`. `None` for every other kind.
pub(super) fn axis(m: &Model, cat: &str, id: i64) -> Option<J> {
    let table = match cat {
        "solid" => "solid",
        "beam" => "beam",
        "brace" => "brace",
        "column" => "col",
        _ => return None,
    };
    let p = |v: ddc_geom::V3| json!([fmt::num(v.x), fmt::num(v.y), fmt::num(v.z)]);
    Some(match m.member_axis(table, id) {
        Ok(a) => json!({"start": p(a.start), "end": p(a.end), "length": fmt::num(a.length())}),
        Err(ddc_model::Error::Invalid(why)) => json!({ "none": why }),
        Err(_) => return None,
    })
}

/// The outer outline `[[x, y], ...]` of a floor, ceiling or room, counter-clockwise, with the
/// number of holes; `None` for every other kind.
pub(super) fn outline(m: &Model, cat: &str, id: i64) -> Option<J> {
    let rings = match cat {
        "floor" => m.slab_rings(id).ok()?,
        "ceiling" => m.ceiling_rings(id).ok()?,
        "room" => m.room_quantities(id).ok()??.rings,
        _ => return None,
    };
    let outer = rings.first()?;
    let pts: Vec<J> = outer
        .iter()
        .take(OUTLINE_MAX)
        .map(|p| json!([fmt::num(p.0), fmt::num(p.1)]))
        .collect();
    let mut o = json!({"points": pts, "holes": rings.len() - 1});
    if outer.len() > OUTLINE_MAX {
        o["cut_at"] = json!(OUTLINE_MAX);
        o["of"] = json!(outer.len());
    }
    Some(o)
}
