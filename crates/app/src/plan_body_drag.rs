// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A left drag on the body of a selected element in plan moves the selection. It is the Move
//! tool driven by one drag: the same preview, snaps, typed distance, refusals and undo step.
use crate::editor::{Editor, Sel};
use crate::interact::sessions::modify;
use crate::isolate::Vis;
use crate::modify_tools::Op;
use crate::status::Severity;
use ddc_geom::V2;
use egui::{PointerButton, Pos2};

/// Pointer travel before a press becomes a move, px.
const DRAG_PX: f32 = 6.0;

#[derive(Default)]
pub(crate) enum BodyDrag {
    #[default]
    Idle,
    /// Pressed on a selected element at this screen point, not yet past the threshold.
    Armed(Pos2),
    /// The Move tool runs; the direction aid held from the last frame.
    Moving(Option<V2>, Option<crate::angle_aid::Held>),
}

impl BodyDrag {
    /// Call once per frame after the grips had their press. `free`: nothing else owns a press.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        vis: &Vis,
        to_w: &dyn Fn(Pos2) -> V2,
        r: f64,
        free: bool,
    ) {
        let (down, multi, esc, ctrl) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.multi_touch().is_some(),
                i.key_pressed(egui::Key::Escape),
                i.modifiers.command,
            )
        });
        let released = resp.drag_stopped_by(PointerButton::Primary);
        let pos = resp.interact_pointer_pos();
        // Ctrl+drag keeps its meaning; a grip or a hosted opening took the press
        if matches!(self, BodyDrag::Idle)
            && free
            && !ctrl
            && resp.drag_started_by(PointerButton::Primary)
            && ed.grip.active.is_none()
            && ed.drag.is_none()
        {
            if let Some(o) = crate::plan_view::drag_origin(resp) {
                if pressed_item(ed, vis, to_w(o), r).is_some() {
                    *self = BodyDrag::Armed(o);
                }
            }
        }
        if let BodyDrag::Armed(o) = *self {
            match pos {
                Some(p) if (down || released) && !multi && !esc => {
                    if (p - o).length() >= DRAG_PX {
                        // the move is measured from where the threshold was passed: no jump
                        let from = to_w(o + (p - o).normalized() * DRAG_PX);
                        *self = if begin(ed, vis, to_w(o), from, r) {
                            BodyDrag::Moving(None, None)
                        } else {
                            BodyDrag::Idle
                        };
                    }
                }
                _ => *self = BodyDrag::Idle,
            }
        }
        let BodyDrag::Moving(axis, step) = self else {
            return;
        };
        // Esc and a typed distance end the move in the session itself
        if !modify::tool(ed).is_some_and(|t| t.pts.len() == 1) {
            modify::stop(ed);
            *self = BodyDrag::Idle;
            return;
        }
        // the Esc key reaches the session later in this frame: do not commit under it
        if esc {
            return;
        }
        if let Some(p) = pos {
            aim(ed, to_w(p), r, axis, step);
        }
        if released && pos.is_some() {
            commit(ed);
            *self = BodyDrag::Idle;
        } else if !down || multi {
            modify::stop(ed);
            *self = BodyDrag::Idle;
        }
    }
}

/// The selected element a click at `p` would pick.
fn pressed_item(ed: &Editor, vis: &Vis, p: V2, r: f64) -> Option<Sel> {
    crate::pick_rules::items_here(ed, vis, p, r)
        .first()
        .map(|h| h.sel)
        .filter(|s| ed.selection.contains(s))
}

/// "Walls Basic 200 #12" for the first pinned element of the selection.
fn pinned(ed: &Editor) -> Option<String> {
    ed.selection.iter().find_map(|&s| {
        let (kind, id) = crate::clip_tools::sel_item(s)?;
        ed.model.is_pinned(&kind, id).unwrap_or(false).then(|| {
            let cat = crate::elem::panel_rule::kinds(ed, &[s]);
            let ty = crate::plan_hovertip::type_name(ed, s);
            format!("{cat} {ty} #{id}")
        })
    })
}

fn begin(ed: &mut Editor, vis: &Vis, press: V2, from: V2, r: f64) -> bool {
    if let Some(name) = pinned(ed) {
        ed.say(
            Severity::Refusal,
            format!("{} ({name})", crate::tr("clip.pinned", &[])),
        );
        return false;
    }
    // a grabbed corner stays under the cursor, so it can be put exactly on another
    let base = pressed_item(ed, vis, press, r)
        .into_iter()
        .flat_map(|s| crate::selection::outlines(ed, s))
        .flatten()
        .filter(|q| (*q - press).len() <= r)
        .min_by(|a, b| (*a - press).len().total_cmp(&(*b - press).len()))
        .unwrap_or(from);
    if !modify::start(ed, Op::Move) {
        return false;
    }
    let Some(t) = modify::tool_mut(ed) else {
        return false;
    };
    (t.opts.copy, t.opts.multiple, t.opts.constrain) = (false, false, false);
    t.pts = vec![base];
    t.cursor = base;
    t.r = r;
    true
}

/// The move target under the cursor: object snaps, else the direction aids of the middle grip
/// (Shift frees them, Alt frees everything).
fn aim(
    ed: &mut Editor,
    raw: V2,
    r: f64,
    axis: &mut Option<V2>,
    step: &mut Option<crate::angle_aid::Held>,
) {
    modify::with(ed, |t, ed| {
        let Some(&base) = t.pts.first() else {
            return;
        };
        t.hover(ed, raw);
        // near the start the only snaps are the moving element's own old lines
        if (raw - base).len() <= r {
            t.cursor = raw;
            return;
        }
        if ed.tool.no_snap
            || ed.tool.ortho_flip
            || t.snap().is_some_and(|s| crate::angle_aid::binding(s.kind))
        {
            return;
        }
        let own = match t.targets.as_slice() {
            [Sel::Wall(id)] => ed
                .walls
                .iter()
                .find(|w| w.id == *id)
                .map(|w| (w.b - w.a).y.atan2((w.b - w.a).x)),
            _ => None,
        };
        let moving: std::collections::HashSet<i64> = t
            .targets
            .iter()
            .filter_map(|s| {
                if let Sel::Wall(id) = s {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect();
        let near = crate::angle_aid::joined(
            base,
            ed.walls
                .iter()
                .filter(|w| !moving.contains(&w.id))
                .map(|w| (w.a, w.b)),
        );
        let bases = crate::angle_aid::frames(base, &[], &near);
        let tool = &ed.tool;
        let pulled = crate::angle_aid::pull(
            base,
            raw,
            &bases,
            own,
            *axis,
            *step,
            tool.ortho,
            crate::angle_aid::step_deg(),
            r,
        );
        if let Some((p, a, h)) = pulled {
            (*axis, *step) = (a, h);
            let grid = if tool.grid_on { tool.grid } else { 0.0 };
            t.cursor = crate::angle_aid::settle(base, p, &[], grid, r);
        }
    });
}

/// Release: one move, one undo step; back at the start nothing is written.
fn commit(ed: &mut Editor) {
    let out = modify::with(ed, |t, ed| {
        let moved = t.pts.first().is_some_and(|&b| (t.cursor - b).len() > 1e-9);
        moved.then(|| t.click(ed, t.cursor))
    });
    if let Some(Some(o)) = out {
        modify::out(ed, o);
    }
    modify::stop(ed);
}

#[cfg(test)]
mod tests {
    use crate::editor::{Editor, Sel};
    use crate::modify_tools::Ghost;

    #[test]
    fn the_ghost_of_5000_walls_is_built_once_per_revision() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let first = ddc_model::Target::Wall(ed.walls[0].id);
        let offsets: Vec<(f64, f64)> = (1..5000).map(|k| (0.0, f64::from(k))).collect();
        ed.model.copy_elements(&[first], &offsets).unwrap();
        ed.reload().unwrap();
        let sel: Vec<Sel> = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        assert_eq!(sel.len(), 5000);
        let ghost = Ghost::default();
        let (a, b) = (ghost.outlines(&ed, &sel), ghost.outlines(&ed, &sel));
        assert_eq!(a.len(), 5000);
        assert!(
            std::sync::Arc::ptr_eq(&a, &b),
            "rebuilt on the second frame"
        );
        assert!(
            !std::sync::Arc::ptr_eq(&a, &ghost.outlines(&ed, &sel[..10])),
            "a new selection is rebuilt"
        );
    }
}
