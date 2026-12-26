// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D creation on the level plane by the plan tools: the 3D view is only a way to
//! point. Its pointer (`View3dAdapter`) and keys go to `Editor::input`, the same route as the
//! plan, so a wall, floor, column or beam drawn in 3D is the record drawn in plan. Raised and
//! vertical work planes (offset elements, inclined beams) stay with `create`.
//! Any plan tool armed while the 3D view is idle (ribbon, hotkey, script: doors, rooms, stairs,
//! railings, annotations, modify sessions…) is `live` and takes the same route on the level plane.
use super::create::Kind;
use super::plane::WorkPlane;
use super::Key3;
use crate::editor::Editor;
use crate::interact::{Btn, Feat, HostHit, Input, Interaction, Key, Mods, Pointer, Scope, ScopeKind, Target};
use ddc_geom::V3;
use ddc_render::glam::Vec3;

/// Plan tool of a 3D creation kind (hotkey of the ribbon).
pub fn hotkey(k: Kind) -> &'static str {
    match k {
        Kind::Wall => "WA",
        Kind::Floor => "SB",
        Kind::Column => "CL",
        Kind::Beam => "BM",
        // no two-letter alias in `script::arm`: the command id arms the tool
        Kind::Roof => "arch.roof",
    }
}

/// The work plane is the active level itself: the plan tools apply as they are.
pub fn on_level(wp: &WorkPlane) -> bool {
    wp.is_horizontal() && wp.z().abs() < 1e-6
}

/// A plan tool owns the editor input (drafting, placing, a modify session) and it is not the
/// 3D view's own bridge session: its pointer and keys come from the 3D view.
pub fn live(ed: &Editor) -> bool {
    !crate::interact::sessions::view3d::running(ed)
        && matches!(ed.ix.scope().kind(), ScopeKind::Drafting | ScopeKind::Placing | ScopeKind::Moving)
}

/// `live` and clicks are points of the tool; a modify session still collecting its selection
/// takes the 3D pick instead.
pub fn takes_pointer(ed: &Editor) -> bool {
    live(ed) && !crate::interact::sessions::modify::tool(ed).is_some_and(|t| t.selecting)
}

/// Work plane a live plan tool points on: the active level, whatever plane 3D tools use. A
/// modify session past its first point points on the horizontal plane through that point
/// (`base_z`, model elevation), so a click above the level lands where the cursor is.
pub fn plane_for(ed: &Editor, own: WorkPlane, base_z: Option<f64>) -> WorkPlane {
    if live(ed) {
        let z = base_z.filter(|_| points(ed) > 0).map_or(0.0, |z| z - ed.elevation);
        WorkPlane::level(ed.level, z as f32)
    } else {
        own
    }
}

/// What the running move, copy, rotate or draw-mirror session would do with its selection at
/// the cursor, for the 3D ghost: the picked targets, the transform in scene coordinates (`z0` is
/// the active level's elevation) and, for a move, the vector line with its length.
pub fn ghost(ed: &Editor, z0: f64, base_z: Option<f64>) -> Option<(Vec<super::pick::Target>, super::xform::Xform, Option<(Vec3, Vec3, f32)>)> {
    use crate::modify_tools::Op;
    use super::xform::Xform;
    let t = crate::interact::sessions::modify::tool(ed).filter(|t| !t.selecting)?;
    let ts: Vec<_> = t.targets.iter().filter_map(|s| super::pick::Target::from_sel(*s)).collect();
    let apply = t.xf(ed)?;
    let zs = (base_z.unwrap_or(z0) - z0) as f32;
    let at = |p: ddc_geom::V2| Vec3::new(p.x as f32, p.y as f32, zs);
    let o = ddc_geom::v2(0.0, 0.0);
    let x = match (t.op, t.pts.as_slice()) {
        (Op::Move | Op::Copy, [p0]) => {
            let d = apply(o) - o;
            let (a, b) = (at(*p0), at(*p0 + d));
            return Some((ts, Xform::Move(Vec3::new(d.x as f32, d.y as f32, 0.0)), Some((a, b, d.len() as f32))));
        }
        (Op::Rotate, [c, _]) => {
            let u = apply(*c + ddc_geom::v2(1.0, 0.0)) - apply(*c);
            Xform::Rotate { pivot: at(*c), axis: Vec3::Z, angle: u.y.atan2(u.x) as f32 }
        }
        (Op::MirrorDraw | Op::Mirror, [a]) => Xform::Mirror { a: at(*a), b: at(t.cursor) },
        _ => return None,
    };
    Some((ts, x, None))
}

/// Points the person has clicked in the running modify session: the center a rotation starts
/// with (the selection's own, or put under the cursor with Space) is not one of them.
pub fn points(ed: &Editor) -> usize {
    let own = |t: &crate::modify_tools::ModTool| usize::from(t.op == crate::modify_tools::Op::Rotate);
    crate::interact::sessions::modify::tool(ed).map_or(0, |t| t.pts.len().saturating_sub(own(t)))
}

/// A pointer for the first point of a modify session: its work plane runs through the point of
/// the element under the ray (model coordinates), so the plan point is the one seen, not the
/// level-plane point behind it.
pub fn at_height(mut p: Pointer, hit: Option<V3>) -> Pointer {
    if let (Some(at), true) = (hit, p.plane.is_horizontal()) {
        p.plane.origin = at;
    }
    p
}

/// A placing tool points at the face under the ray (model point, normal facing the ray, the
/// element when it has grips), not at the level plane behind it: its plan point is the hit (a
/// light on the ceiling seen from below, a lamp on a table) and the element is its host.
pub fn on_face(mut p: Pointer, hit: Option<(V3, V3, Option<Target>)>) -> Pointer {
    let Some((at, n, host)) = hit else { return p };
    if !p.plane.is_horizontal() {
        return p;
    }
    p.plane.origin = at;
    p.host = host.map(|target| HostHit { target, feat: Feat::Face, p: at, n, axis: at });
    p
}

/// Pointer of this frame: a move when it changed, then the click.
pub fn pointer(ed: &mut Editor, p: Pointer, last: &mut Option<[f32; 2]>, click: bool) {
    if *last != Some(p.screen) {
        ed.input(Input::Move(p));
        *last = Some(p.screen);
    }
    if click {
        crate::view_gfx_ui::noting_new_axes(ed, |ed| ed.input(Input::Click(p, Btn::Left)));
    }
}

/// The right button ends the chain being drawn, as on the plan.
pub fn end_chain(ed: &mut Editor, p: Pointer, right: bool) {
    if right && !ed.chain().is_empty() {
        ed.input(Input::Click(p, Btn::Right));
    }
}

/// A key of the 3D view for the plan tool; `true` when the tool is left (scope back to Idle).
pub fn key(ed: &mut Editor, k: Key3) -> bool {
    let i = match k {
        Key3::Esc => Input::Key(Key::Escape, Mods::NONE),
        Key3::Tab => Input::Key(Key::Tab, Mods::NONE),
        Key3::Enter => Input::Key(Key::Enter, Mods::NONE),
        Key3::Back => Input::Key(Key::Backspace, Mods::NONE),
        Key3::Char(c) => Input::Char(c),
        // only the measure tool sends these, and it handles them itself
        Key3::Delete | Key3::Copy => return false,
    };
    crate::view_gfx_ui::noting_new_axes(ed, |ed| ed.input(i));
    *ed.ix.scope() == Scope::Idle
}

/// Leave the plan tool armed for 3D (another 3D tool, a raised plane).
pub fn disarm(ed: &mut Editor) {
    crate::interact::sessions::select::reset(ed);
    Interaction::refresh(ed);
}

#[cfg(test)]
#[path = "plan_route_tests.rs"]
mod tests;
