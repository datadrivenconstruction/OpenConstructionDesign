// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the 3D measure tool does with a click: which anchor a snapped point gives.

use ddc_model::Model;
use ddc_render::glam::Vec3;

use super::measure_saved::{Anchor, Mode};
use super::pick::{Cat, Target};
use crate::scene_ids::EXT_MASS;

/// Modes that measure between the points the cursor snaps to; the others read faces.
pub fn by_points(mode: Mode) -> bool {
    matches!(mode, Mode::Distance | Mode::Slope)
}

/// A scene point in model metres (the scene's z starts at the active level).
pub fn model_point(p: Vec3, z0: f64) -> [f64; 3] {
    [f64::from(p.x), f64::from(p.y), f64::from(p.z) + z0]
}

/// The anchor of a snapped point: a box corner of the wall, slab or mass under the cursor when the
/// point is one (the measurement then follows the element), else the point itself.
pub fn point_anchor(m: &Model, p: [f64; 3], under: Option<Target>) -> Anchor {
    let kind = under.and_then(|t| match t.cat {
        Cat::Wall => Some(("wall", t.id)),
        Cat::Slab => Some(("slab", t.id)),
        Cat::Ext(c) if c == EXT_MASS => Some(("mass", t.id)),
        _ => None,
    });
    if let Some((kind, id)) = kind {
        for corner in 0..8 {
            let a = Anchor::ElemBox { kind: kind.into(), id, corner };
            let Ok(pins) = m.measure_pins(std::slice::from_ref(&a)) else { break };
            let near = pins.first().is_some_and(|q| {
                q.fallback.iter().zip(p).all(|(a, b)| (a - b).abs() < 2e-3)
            });
            if near {
                return a;
            }
        }
    }
    Anchor::Point(p)
}
