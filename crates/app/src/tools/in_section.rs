// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Structural tools drawn in a section: beams, braces and trusses by two points of the cut plane,
//! columns and footings where the cut is clicked. A column beside the plane takes the point to its
//! axis.

use super::{click, column, refresh, structx, Active, Kind};
use crate::units::{parse_typed, Typed};
use crate::editor::Editor;
use crate::interact::{Preview, Prim};
use crate::section_edit::{round, Frame};
use ddc_geom::{v2, V2};
use ddc_model::{SectionSpec, ViewKind};

/// The armed tool draws in the section `s`. A cut with steps has no single plane to draw on, and
/// the line of an elevation stands outside the building.
pub(crate) fn takes(ed: &Editor, s: &SectionSpec) -> bool {
    let kind = |k: Kind| matches!(k, Kind::Beam | Kind::Brace | Kind::Truss | Kind::Column | Kind::StructColumn | Kind::Footing);
    s.kind == ViewKind::Section && s.steps.is_empty() && ed.model_tool().is_some_and(|a| kind(a.kind))
}

/// What is near the pointer on the drawing.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Near {
    /// Reach of the snaps, m.
    pub reach: f64,
    /// Shift: along the drawing at the height of the first point.
    pub lock: bool,
    pub snap: Option<V2>,
    /// Elevation of a level line.
    pub level: Option<f64>,
}

/// Where a click goes: the plan point and the height above the level of the tool.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub q: V2,
    pub z: f64,
}

/// Height above the level of the first point.
fn from(a: &Active) -> f64 {
    a.from_z.unwrap_or(a.opts.z)
}

/// The spot for the drawing point `w` (along the section line, elevation).
pub(crate) fn aim(ed: &Editor, f: &Frame, w: V2, n: Near) -> Option<Spot> {
    let a = ed.model_tool()?;
    let snaps = !ed.tool.no_snap;
    let post = matches!(a.kind, Kind::Column | Kind::StructColumn);
    // a second column does not go where one stands
    let col = structx::ids(ed, "SELECT id, x, y FROM col WHERE level=?1", ed.level)
        .into_iter()
        .map(|c| v2(c.1, c.2))
        .filter(|p| snaps && !post && f.aside(*p).abs() <= structx::BRACE_SNAP && (f.along_of(*p) - w.x).abs() <= n.reach)
        .min_by(|p, q| (f.along_of(*p) - w.x).abs().total_cmp(&(f.along_of(*q) - w.x).abs()));
    let snap = n.snap.filter(|_| snaps);
    let s = snap.map_or_else(|| round(w.x), |p| p.x);
    let mut z = snap.map(|p| p.y).or(n.level.filter(|_| snaps)).map_or_else(|| round(w.y - ed.elevation), |z| z - ed.elevation);
    if !a.pts.is_empty() {
        let z0 = from(a);
        let level = a.kind == Kind::Truss || a.kind == Kind::Beam && snap.is_none() && (z - z0).abs() <= n.reach;
        if level || n.lock {
            z = z0;
        }
    }
    Some(Spot { q: col.unwrap_or_else(|| f.plan(s)), z })
}

/// The options of the tool as the spot has them.
fn set(a: &mut Active, s: Spot) {
    a.seen = true;
    a.cur = s.q;
    match a.kind {
        Kind::Beam | Kind::Truss => a.opts.z = s.z,
        // the first point keeps the height it was clicked at
        Kind::Brace => {
            a.flip = false;
            if a.pts.is_empty() {
                a.opts.z = s.z;
            } else {
                a.opts.height = s.z;
            }
        }
        _ => {}
    }
}

/// The length typed for the line being drawn.
fn length(ed: &Editor, a: &Active) -> Option<f64> {
    let t = parse_typed(&ed.wall_draft().input, ed.tool.units, ed.tool.mark).ok()?;
    if let (Typed::Polar(Some(l), None), false) = (t, a.pts.is_empty()) { Some(l) } else { None }
}

/// A typed value is a length on the cut plane.
pub(super) fn reads(ed: &Editor, a: &Active) -> bool {
    length(ed, a).is_some()
}

/// `s` with the length typed: that of the element itself, sloped or not, towards `s`.
fn typed(ed: &Editor, a: &Active, s: Spot) -> Spot {
    let (Some(l), Some(&p)) = (length(ed, a), a.pts.first()) else { return s };
    let (d, dz) = (s.q - p, s.z - from(a));
    let n = d.len().hypot(dz);
    if n < 1e-9 {
        return s;
    }
    Spot { q: p + d * (l / n), z: s.z - dz + dz * (l / n) }
}

/// The draft with the pointer at `s`.
pub(crate) fn draft(ed: &mut Editor, s: Spot) -> Preview {
    let Some(to) = ed.model_tool().map(|a| typed(ed, a, s)) else { return Preview::default() };
    // the point has the typed length already: the plan must not read it again
    let input = std::mem::take(&mut ed.wall_draft_mut().input);
    let Some(a) = ed.model_tool_mut() else { return Preview::default() };
    let keep = (a.opts.clone(), a.flip);
    set(a, to);
    a.cut = Some(s);
    let mut out = ed.preview_prims();
    let e = ed.elevation;
    if let Some(a) = ed.model_tool() {
        if let Some((za, zb)) = structx::heights(a) {
            // the length is that of the element, not of its plan
            for p in &mut out.0 {
                if let Prim::TempDim { a, b, value, .. } = p {
                    (a.z, b.z) = (e + za, e + zb);
                    *value = (*b - *a).len();
                }
            }
        }
        out.0.extend(bodies(ed, a));
    }
    if let Some(a) = ed.model_tool_mut() {
        (a.opts, a.flip) = keep;
    }
    ed.wall_draft_mut().input = input;
    out
}

/// The column or the footing the next click places.
fn bodies(ed: &Editor, a: &Active) -> Vec<Prim> {
    let e = ed.elevation;
    let prism = |(ring, z0, z1): (Vec<V2>, f64, f64)| Prim::Prism { ring, z0: e + z0, z1: e + z1 };
    match a.kind {
        Kind::Column | Kind::StructColumn => {
            let (b, h) = column::extent(&column::section(a));
            let top = a.above.as_ref().map_or(a.opts.base_off + a.opts.top_off, |t| t.1 - e);
            let (sn, co) = a.rotation().sin_cos();
            vec![prism((structx::quad(a.cur, v2(co, sn), h, b), a.opts.base_off, top))]
        }
        Kind::Footing => {
            // one that goes under a column has its top at the foot of the column
            let (by, up) = structx::near_column(ed, a.cur).map_or((v2(0.0, 0.0), 0.0), |(id, at)| {
                let k = ddc_model::Anchor { host: ddc_model::MemberHost::Column, id, t: 0.0 };
                let foot = ed.model.anchor_axis(&k).ok().flatten().map_or(e, |x| x.0.z.min(x.1.z));
                (at - a.cur, foot - e - a.opts.base_off)
            });
            let moved = |(ring, z0, z1): (Vec<V2>, f64, f64)| (ring.into_iter().map(|p| p + by).collect(), z0 + up, z1 + up);
            structx::blocks(a).into_iter().map(moved).map(prism).collect()
        }
        _ => vec![],
    }
}

/// A click at `s`: the first point of a member or an element.
pub(crate) fn place(ed: &mut Editor, s: Spot) {
    crate::interact::sessions::model_tool::with(ed, |ed, a| click_at(ed, a, s));
}

/// The click, or Enter with a length typed, at the spot `s` of the pointer.
pub(super) fn click_at(ed: &mut Editor, a: &mut Active, s: Spot) {
    let s = typed(ed, a, s);
    let keep = (a.opts.clone(), a.flip);
    let first = a.pts.is_empty();
    set(a, s);
    ed.wall_draft_mut().input.clear();
    click(ed, a, s.q);
    (a.opts, a.flip) = keep;
    // the next one of a chain of beams starts at the height this one ended
    if !a.pts.is_empty() && (first || a.pts.first() == Some(&s.q)) {
        a.from_z = Some(s.z);
    }
    refresh(ed, a);
}
