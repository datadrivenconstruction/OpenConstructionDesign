// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D creation on the level plane by the plan tools: the 3D view is only a way to
//! point. Its pointer (`View3dAdapter`) and keys go to `Editor::input`, the same route as the
//! plan, so a wall, floor, column or beam drawn in 3D is the record drawn in plan. So is a wall on
//! a raised plane; the other elements there and vertical planes stay with `create`.
//! Any plan tool armed while the 3D view is idle (ribbon, hotkey, script: doors, rooms, stairs,
//! railings, annotations, modify sessions…) is `live` and takes the same route on the level plane.
use super::create::Kind;
use super::plane::WorkPlane;
use super::Key3;
use crate::editor::Editor;
use crate::interact::{Btn, Feat, HostHit, Input, Interaction, Key, Mods, Pointer, Ray3, Scope, ScopeKind, Target};
use ddc_geom::{v3, V3};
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

/// The running tool takes free points that an object corner may hold. Tools that point at an
/// element (a wall to trim, a face to stand on, walls of an outline) read what is under the cursor.
pub fn takes_corners(ed: &Editor) -> bool {
    if !takes_pointer(ed) || ed.tool.no_snap {
        return false;
    }
    if let Some(a) = crate::interact::sessions::model_tool::get(ed) {
        if a.opts.walls || a.opts.pick {
            return false;
        }
    }
    match ed.ix.scope().kind() {
        ScopeKind::Drafting => true,
        ScopeKind::Moving => {
            use crate::modify_tools::Op;
            let t = crate::interact::sessions::modify::tool(ed);
            t.is_some_and(|t| {
                matches!(t.op, Op::Move | Op::Copy | Op::Rotate | Op::MirrorDraw | Op::Array | Op::Scale) || t.ends_free_line()
            })
        }
        _ => false,
    }
}

/// Every click of the running modify session is on an element, so each one is read at the
/// height of the face it hits.
pub fn picks_lines(ed: &Editor) -> bool {
    crate::interact::sessions::modify::tool(ed).is_some_and(|t| t.op == crate::modify_tools::Op::Trim)
}

/// The pointer on an object point `at` (model coordinates): the plan tool gets the place of that
/// point in plan, not of the plane point behind it. A point in the work plane itself stays with
/// the snaps of the plan.
pub fn on_corner(mut p: Pointer, at: V3) -> Pointer {
    let z = p.plane.origin.z;
    if p.plane.is_horizontal() && ((at.z - z).abs() > 1e-3 || p.plane.origin == at) {
        p.ray = Ray3 { o: v3(at.x, at.y, z + 1.0), d: v3(0.0, 0.0, -1.0) };
    }
    p
}

/// Work plane a live plan tool points on: the active level, whatever plane 3D tools use. A
/// wall of this view's own button is drawn on the raised plane (`WallTool::plane`). A
/// modify session past its first point points on the horizontal plane through that point
/// (`base_z`, model elevation), so a click above the level lands where the cursor is. A run is
/// pointed at its own elevation.
pub fn plane_for(ed: &Editor, own: WorkPlane, base_z: Option<f64>) -> WorkPlane {
    if let Some(z) = run_height(ed).filter(|_| live(ed)) {
        WorkPlane::level(ed.level, z as f32)
    } else if live(ed) && ed.tool.lift() != 0.0 {
        WorkPlane::level(ed.level, ed.tool.lift() as f32)
    } else if live(ed) {
        let z = base_z.filter(|_| points(ed) > 0).map_or(0.0, |z| z - ed.elevation);
        WorkPlane::level(ed.level, z as f32)
    } else {
        own
    }
}

/// Height above the active level at which the armed duct, pipe, tray, conduit or route tool draws.
pub fn run_height(ed: &Editor) -> Option<f64> {
    crate::interact::sessions::model_tool::get(ed).and_then(crate::tools::mep::height)
}

/// The running tool joins networks: a run or a connection under the ray is read at its height.
pub fn joins_network(ed: &Editor) -> bool {
    crate::interact::sessions::model_tool::get(ed).is_some_and(|a| a.kind.snaps_network())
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
    let at = |p: ddc_geom::V2| ed.plan_origin.at(p.x, p.y, zs);
    let o = ddc_geom::v2(0.0, 0.0);
    let x = match (t.op, t.pts.as_slice()) {
        (Op::Move | Op::Copy, _) => {
            let d = apply(o) - o;
            let line = t.guides(ed).first().map(|g| (at(g.0), at(g.1), d.len() as f32));
            return Some((ts, Xform::Move(Vec3::new(d.x as f32, d.y as f32, 0.0)), line));
        }
        (Op::Rotate, [c, ..]) => {
            let u = apply(*c + ddc_geom::v2(1.0, 0.0)) - apply(*c);
            Xform::Rotate { pivot: at(*c), axis: Vec3::Z, angle: u.y.atan2(u.x) as f32 }
        }
        (Op::MirrorDraw | Op::Mirror, [_]) => {
            let (a, b) = *t.guides(ed).first()?;
            Xform::Mirror { a: at(a), b: at(b) }
        }
        _ => return None,
    };
    Some((ts, x, None))
}

/// The picked targets with every placement the running array, scale or wall-axis mirror would
/// make, as the plan draws them (plan points; heights stay).
#[allow(clippy::type_complexity)]
pub fn placements(ed: &Editor) -> Option<(Vec<super::pick::Target>, Vec<Box<dyn Fn(ddc_geom::V2) -> ddc_geom::V2>>)> {
    use crate::modify_tools::Op;
    let t = crate::interact::sessions::modify::tool(ed).filter(|t| !t.selecting)?;
    let fs = match (t.op, t.pts.as_slice()) {
        (Op::Array, _) => t.array_xfs(ed),
        (Op::Scale, _) | (Op::Mirror, []) => vec![t.xf(ed)?],
        _ => return None,
    };
    let ts = t.targets.iter().filter_map(|s| super::pick::Target::from_sel(*s)).collect();
    Some((ts, fs))
}

/// Guide lines of the running modify session beside the move vector, and its measure at the
/// cursor (angle, factor, count and step).
pub fn guides(ed: &Editor) -> (Vec<(ddc_geom::V2, ddc_geom::V2)>, Option<String>) {
    use crate::modify_tools::Op;
    let Some(t) = crate::interact::sessions::modify::tool(ed) else {
        return (vec![], None);
    };
    let lines = if matches!(t.op, Op::Move | Op::Copy) { vec![] } else { t.guides(ed) };
    (lines, t.measure(ed))
}

/// Feeds the preview of a tool that works by clicks on lines, once per frame; seconds to the next
/// trial, if one is due.
pub fn pulse(ed: &mut Editor, now: f64, frame: u64) -> Option<f64> {
    use crate::interact::sessions::modify;
    if !modify::tool(ed).is_some_and(|t| t.picks_lines()) {
        return None;
    }
    modify::with(ed, |t, ed| t.pulse(ed, now, frame)).flatten()
}

/// The result of the edit at the cursor as plan lines, when [`pulse`] has tried it.
pub fn result_lines(ed: &Editor, frame: u64) -> Vec<(ddc_geom::V2, ddc_geom::V2)> {
    let Some(t) = crate::interact::sessions::modify::tool(ed).filter(|t| t.picks_lines()) else {
        return vec![];
    };
    let g = t.trial.ghost(ed.model.serial(), frame).unwrap_or_default();
    g.iter().flat_map(|s| s.windows(2).map(|w| (w[0], w[1]))).collect()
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

/// The aids of the plan at the pointer `p`: the snap radius and the grid step follow the scale of
/// this view, not the last zoom of a plan; Alt turns the snaps off, Shift turns the orthogonal
/// lock over. `true` when a key changed, so the point is taken again without a mouse move.
pub fn aids(ed: &mut Editor, p: &Pointer, alt: bool, shift: bool) -> bool {
    if p.px_per_m.is_finite() && p.px_per_m > 0.0 {
        let r = crate::snap_refine::radius_m(crate::snap_refine::snap_px(), p.px_per_m);
        (ed.tool.radius, ed.otool.radius) = (r, r);
        ed.tool.grid = crate::plan_view::grid_step(p.px_per_m);
    }
    let was = (ed.tool.no_snap, ed.tool.ortho_flip);
    (ed.tool.no_snap, ed.tool.ortho_flip) = (alt, shift);
    was != (alt, shift)
}

/// The pointer of a placing tool on the wall in sight. An opening goes into that wall and no other;
/// for the rest a wall of the active level is a face like any other (`on_face`).
pub fn on_wall(ed: &mut Editor, mut p: Pointer, sight: Option<(V3, crate::interact::host::Stand)>) -> Pointer {
    let opening = ed.opening_mode;
    if opening {
        ed.sight_opening(sight.as_ref().map(|s| &s.1));
        (p.seen, p.host) = (true, None);
    }
    if let Some((at, s)) = sight.filter(|s| opening || s.1.level != ed.level) {
        p.host = Some(crate::interact::host::hit_on(ed, &s, &p.ray, at));
        p.plane.origin = at;
    }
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

/// The right button ends the chain being drawn, as on the plan; whether there was one.
pub fn end_chain(ed: &mut Editor, p: Pointer, right: bool) -> bool {
    let ends = right && !ed.chain().is_empty();
    if ends {
        ed.input(Input::Click(p, Btn::Right));
    }
    ends
}

/// A key of the 3D view for the plan tool; `true` when the tool is left (scope back to Idle).
pub fn key(ed: &mut Editor, k: Key3) -> bool {
    let i = match k {
        Key3::Esc => Input::Key(Key::Escape, Mods::NONE),
        Key3::Tab => Input::Key(Key::Tab, Mods::NONE),
        Key3::Enter => Input::Key(Key::Enter, Mods::NONE),
        Key3::Back => Input::Key(Key::Backspace, Mods::NONE),
        // A (the same key gives a Cyrillic letter) turns to arcs or to the next shape, as in plan
        Key3::Char('a' | 'A' | '\u{444}' | '\u{424}')
            if ed.wall_draft().input.is_empty() && !ed.opening_mode && ed.wall_mode() == crate::wall_tool::Mode::Polyline =>
        {
            Input::Key(Key::Arc, Mods::NONE)
        }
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
