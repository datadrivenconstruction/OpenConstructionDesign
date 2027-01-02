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
    /// The Move tool runs.
    Moving(Moving),
}

pub(crate) struct Moving {
    /// The press, screen: a release back within the threshold of it writes nothing.
    press: Pos2,
    /// From the pressed point to the move's base (a grabbed corner), kept so nothing jumps.
    shift: V2,
    /// The direction aid held from the last frame.
    axis: Option<V2>,
    step: Option<crate::angle_aid::Held>,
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
        let (down, multi, esc, ctrl, lost) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.multi_touch().is_some(),
                i.key_pressed(egui::Key::Escape),
                i.modifiers.command,
                i.events.iter().any(ends_the_press),
            )
        });
        if lost {
            if matches!(self, BodyDrag::Moving(_)) {
                modify::stop(ed);
            }
            *self = BodyDrag::Idle;
            return;
        }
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
                        *self = match begin(ed, vis, to_w(o), r) {
                            Some(shift) => BodyDrag::Moving(Moving {
                                press: o,
                                shift,
                                axis: None,
                                step: None,
                            }),
                            None => BodyDrag::Idle,
                        };
                    }
                }
                _ => *self = BodyDrag::Idle,
            }
        }
        let BodyDrag::Moving(m) = self else {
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
            aim(ed, to_w(p), r, m);
            if let Some(t) = modify::tool_mut(ed) {
                t.unbound = t.snap().is_some_and(|s| (s.p - t.cursor).len() > 1e-9);
            }
        }
        if let Some(p) = pos.filter(|_| released) {
            if (p - m.press).length() >= DRAG_PX {
                commit(ed);
            } else {
                modify::stop(ed);
            }
            *self = BodyDrag::Idle;
        } else if !down || multi {
            modify::stop(ed);
            *self = BodyDrag::Idle;
        }
    }
}

/// The system took the pointer away: no release follows, though the button still counts as down.
fn ends_the_press(e: &egui::Event) -> bool {
    use egui::{Event, TouchPhase};
    matches!(
        e,
        Event::WindowFocused(false)
            | Event::Touch {
                phase: TouchPhase::Cancel,
                ..
            }
    )
}

/// A door, window or component under a press is dragged at once: it is selected first. Walls,
/// floors and roofs move only once selected, so a stray drag cannot take a house apart.
pub(crate) fn take_direct(ed: &mut Editor, vis: &Vis, p: V2, r: f64) -> Option<Sel> {
    // a grip the user can see keeps the press
    if crate::grips::hit(ed, p).is_some() {
        return None;
    }
    let s = crate::pick_rules::items_here(ed, vis, p, r).first()?.sel;
    if !matches!(s, Sel::Opening(_) | Sel::Comp(_)) || ed.selection.contains(&s) {
        return None;
    }
    ed.selection = vec![s];
    Some(s)
}

/// The selected element a click at `p` would pick.
fn pressed_item(ed: &Editor, vis: &Vis, p: V2, r: f64) -> Option<Sel> {
    // a selected element of a category switched off since is still dragged, but only where
    // nothing else lies on top of it
    let ok = |s: Sel| vis.visible(ed, s) && (ed.selection.contains(&s) || ed.pick_filter.allows(ed, s));
    let first = || {
        crate::selection::candidates(ed, p, r, ok).iter().find_map(|c| match c.as_slice() {
            [s] => Some(*s),
            _ => None,
        })
    };
    ed.pick_at(p, &ok).or_else(first).filter(|s| ed.selection.contains(s))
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

/// Starts the move; the answer is the offset from the pressed point to the base.
fn begin(ed: &mut Editor, vis: &Vis, press: V2, r: f64) -> Option<V2> {
    if let Some(name) = pinned(ed) {
        ed.say(
            Severity::Refusal,
            format!("{} ({name})", crate::tr("clip.pinned", &[])),
        );
        return None;
    }
    // a corner beside the press is the reference, so a snap puts exactly that corner on a target
    let base = pressed_item(ed, vis, press, r)
        .into_iter()
        .flat_map(|s| crate::selection::outlines(ed, s))
        .flatten()
        .filter(|q| (*q - press).len() <= r)
        .min_by(|a, b| (*a - press).len().total_cmp(&(*b - press).len()))
        .unwrap_or(press);
    if !modify::start(ed, Op::Move) {
        return None;
    }
    let t = modify::tool_mut(ed)?;
    (t.opts.copy, t.opts.multiple, t.opts.constrain) = (false, false, false);
    t.pts = vec![base];
    t.cursor = base;
    t.r = r;
    Some(base - press)
}

/// The move target under the cursor: object snaps, else the hand's own offset under the
/// direction aids of the middle grip (Shift locks or releases them, Alt frees everything).
fn aim(ed: &mut Editor, raw: V2, r: f64, m: &mut Moving) {
    modify::with(ed, |t, ed| {
        let Some(&base) = t.pts.first() else {
            return;
        };
        t.unbound = false;
        // Shift is read by the aids below; the tool's own constraint would bend the drag again
        let held = std::mem::take(&mut ed.tool.ortho_flip);
        t.hover(ed, raw);
        ed.tool.ortho_flip = held;
        let to = raw + m.shift;
        // near the start the only snaps are the moving element's own old lines
        if (to - base).len() <= r {
            t.cursor = to;
            return;
        }
        if t.snap().is_some_and(|s| crate::angle_aid::binding(s.kind)) {
            return;
        }
        t.cursor = to;
        let Some(strict) = crate::grips::drag_lock(&ed.tool) else {
            return;
        };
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
            to,
            &bases,
            own,
            m.axis,
            m.step,
            strict,
            crate::angle_aid::step_deg(),
            r,
        );
        if let Some((p, a, h)) = pulled {
            (m.axis, m.step) = (a, h);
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
        let swapped = ghost.outlines(&ed, &sel[1..11]);
        assert!(
            !std::sync::Arc::ptr_eq(&swapped, &ghost.outlines(&ed, &sel[..10])),
            "same count, other elements"
        );
    }

    #[test]
    fn a_wall_on_top_of_a_selected_filtered_slab_is_not_passed_through() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 1.0), (4.0, 1.0))]);
        let layer = ddc_model::LayerSpec { material: "concrete".into(), thickness: 0.2 };
        let st = ed.model.add_slab_type("s", &[layer]).unwrap();
        let slab = ddc_model::SlabSpec {
            level: ed.level,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)],
            holes: vec![],
        };
        let id = ed.model.add_slab(&slab).unwrap();
        ed.reload().unwrap();
        ed.selection = vec![Sel::Slab(id)];
        ed.pick_filter.off.insert("floor");
        let vis = crate::isolate::Vis::default();
        let at = |ed: &Editor, y: f64| super::pressed_item(ed, &vis, ddc_geom::v2(2.0, y), 0.1);
        assert_eq!(at(&ed, 2.0), Some(Sel::Slab(id)));
        assert_eq!(at(&ed, 1.0), None);
    }
}
