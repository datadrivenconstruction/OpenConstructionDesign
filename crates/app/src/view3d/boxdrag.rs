// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Face handles of the section box on the canvas: six arrows at the face centres; dragging
//! moves a face along its normal with live preview. One gesture is one undo step,
//! Esc restores the box, a face never crosses the opposite one. Pure functions are separated from
//! egui so they can be tested without a window.

use crate::viewport::Viewport;
pub use ddc_view::section::{
    about_z, lower, moved, ray_axis_param, ray_line_param, snap_value, turned_point, Face, FACES,
    MIN_SIZE,
};
use ddc_view::section::keep_in_place;
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, OrbitCamera, Scene};
use egui::{self, Key, Modifiers, Pos2, Rect, Sense, Vec2};

/// Snap radius to model bounds, screen px.
pub const SNAP_PX: f32 = 8.0;
/// One arrow-key step of a section box face, metres.
pub const NUDGE_M: f32 = 0.1;

/// On-screen handle: face, centre and the screen-space vector of one metre along the face axis.
#[derive(Clone, Copy, Debug)]
pub struct HandlePos {
    pub face: Face,
    pub screen: Pos2,
    pub axis_px: Vec2,
    /// Where on its face it stands, as shares of the half sides.
    pub slot: (f32, f32),
}

fn to_screen(cam: &OrbitCamera, rect: Rect, aspect: f32, p: Vec3) -> Option<Pos2> {
    let n = cam.project(p, aspect);
    (n.z > 0.0 && n.z < 1.0 && n.x.is_finite() && n.y.is_finite()).then(|| {
        Pos2::new(
            rect.min.x + (n.x + 1.0) * 0.5 * rect.width(),
            rect.min.y + (1.0 - n.y) * 0.5 * rect.height(),
        )
    })
}

/// Handles visible in the frame (faces behind the camera are skipped).
pub fn handle_positions(cam: &OrbitCamera, rect: Rect, aspect: f32, b: &Aabb) -> Vec<HandlePos> {
    handle_positions_turned(cam, rect, aspect, b, 0.0)
}

/// The same for a box turned about Z.
pub fn handle_positions_turned(
    cam: &OrbitCamera,
    rect: Rect,
    aspect: f32,
    b: &Aabb,
    turn: f32,
) -> Vec<HandlePos> {
    let mut out = Vec::with_capacity(6);
    for face in FACES {
        let c = turned_point(b, turn, face.center(b));
        let mut unit = Vec3::ZERO;
        unit[face.axis] = 1.0;
        let step = c + about_z(unit, turn);
        if let (Some(s), Some(e)) = (
            to_screen(cam, rect, aspect, c),
            to_screen(cam, rect, aspect, step),
        ) {
            out.push(HandlePos {
                face,
                screen: s,
                axis_px: e - s,
                slot: (0.0, 0.0),
            });
        }
    }
    out
}

/// Handles the view offers: a section plane (`section_plane`) drags its one face only.
pub fn offered(v: &Viewport, mut handles: Vec<HandlePos>) -> Vec<HandlePos> {
    if let Some(f) = super::section_plane::active(v) {
        handles.retain(|h| h.face == f);
    }
    handles
}

/// Nearest handle within `radius` px of the cursor.
pub fn hit_test(handles: &[HandlePos], pos: Pos2, radius: f32) -> Option<Face> {
    handles
        .iter()
        .map(|h| (h.screen.distance(pos), h.face))
        .filter(|(d, _)| *d <= radius)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
}

/// Face shift in metres from the cursor's screen shift: projection onto the face's screen axis.
pub fn face_drag(axis_px: Vec2, delta_px: Vec2) -> f32 {
    let len2 = axis_px.length_sq();
    if len2 < 1e-6 {
        return 0.0;
    }
    delta_px.dot(axis_px) / len2
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    face: Face,
    start: Aabb,
    t0: f32,
}

/// Everything that cuts the 3D view, as one undo step stores it (scene z at `z0`).
#[derive(Clone, Copy, Debug, Default)]
pub struct CutState {
    pub section_box: Option<Aabb>,
    pub plane: Option<super::section_plane::Cut>,
    pub level_view: Option<(i64, f64)>,
    pub free: Option<super::free_plane::FreePlane>,
    pub turn: f32,
    z0: f64,
    /// The section fill; kept only by a step that changes it, no part of the cut itself.
    caps: Option<bool>,
}

impl PartialEq for CutState {
    fn eq(&self, o: &Self) -> bool {
        (self.section_box, self.plane, self.level_view, self.free, self.turn)
            == (o.section_box, o.plane, o.level_view, o.free, o.turn)
    }
}

impl CutState {
    pub fn of(v: &Viewport) -> Self {
        Self {
            section_box: v.section_box,
            plane: v.section_plane,
            level_view: v.nav.level_view,
            free: v.free,
            turn: v.turn,
            z0: v.nav.elevation.unwrap_or(0.0),
            caps: Some(v.nav.caps),
        }
    }

    fn with_box(mut self, b: Aabb) -> Self {
        (self.section_box, self.caps) = (Some(b), None);
        self
    }

    /// Puts the state back on the view, in the scene of the level shown now.
    pub fn put(mut self, v: &mut Viewport) {
        let dz = (v.nav.elevation.unwrap_or(0.0) - self.z0) as f32;
        if let Some(b) = &mut self.section_box {
            lower(b, dz);
        }
        if let Some(c) = &mut self.plane {
            c.lower(dz);
        }
        if let Some(p) = &mut self.free {
            p.lower(dz);
        }
        v.free = self.free;
        v.turn = self.turn;
        v.section_box = self.section_box;
        v.section_plane = self.plane;
        v.nav.level_view = self.level_view;
        v.nav.caps = self.caps.unwrap_or(v.nav.caps);
    }
}

impl Viewport {
    /// The section box goes; the next [`Self::switch_box`] with nothing selected brings it back.
    pub fn box_off(&mut self) {
        let shown = match super::section_plane::active(self).and(self.section_plane) {
            Some(c) => c.saved.map(|b| (b, c.saved_turn)),
            None => self.section_box.map(|b| (b, self.turn)),
        };
        // the cut of a level view belongs to its level
        if let Some((b, turn)) = shown.filter(|_| self.nav.level_view.is_none()) {
            self.boxed.last = Some((b, turn, self.nav.elevation.unwrap_or(0.0)));
        }
        (self.section_box, self.nav.level_view, self.turn) = (None, None, 0.0);
    }

    /// The button: a box that is on goes; else it comes round the selection `own`, without one as
    /// it was last, and round the model `all` the first time.
    pub fn switch_box(&mut self, own: Option<Aabb>, all: Option<Aabb>) {
        if self.section_box.is_some() {
            self.box_off();
            // round everything as the model is now: later it goes round what has been built since
            let now = self.nav.elevation.unwrap_or(0.0);
            if self.boxed.last.is_some_and(|(b, turn, z0)| turn == 0.0 && z0 == now && cuts_nothing(&b, all)) {
                self.boxed.last = None;
            }
            return;
        }
        let last = self.boxed.last.filter(|_| own.is_none()).and_then(|(mut b, turn, z0)| {
            lower(&mut b, (self.nav.elevation.unwrap_or(0.0) - z0) as f32);
            let of_use = all.is_some_and(|m| !cuts_nothing(&b, Some(m)) && (turn != 0.0 || touch(&b, &m)));
            of_use.then_some((b, turn))
        });
        match last {
            Some((b, turn)) => (self.section_box, self.turn, self.nav.level_view) = (Some(b), turn, None),
            None => self.toggle_section_box(own.or(all)),
        }
    }

    /// Another view is opened: the box of the one before is not brought back in it.
    pub fn forget_box(&mut self) {
        self.boxed.last = None;
    }

    /// A change of the cut made by a command or a button: one undo step (see `sync_undo`).
    pub fn change_cut<R>(&mut self, f: impl FnOnce(&mut Viewport) -> R) -> R {
        let before = CutState::of(self);
        let r = f(self);
        let after = CutState::of(self);
        self.boxed.record(before, after);
        r
    }
}

/// Gesture state of the handles; a finished drag waits in `step` for the editor's undo stack.
#[derive(Default, Debug)]
pub struct BoxEditor {
    drag: Option<Drag>,
    /// Finished drag (before, after) not yet handed to `Editor::push_section_box`.
    step: Option<(Aabb, Aabb)>,
    /// Gesture cancelled with Esc: input is ignored until the button is released.
    suppress: bool,
    /// Handle under the cursor in this frame.
    pub hover: Option<Face>,
    /// Change by a command or a typed value (before, after) not yet on the undo stack.
    change: Option<(CutState, CutState)>,
    /// A value is being typed or dragged this frame: its changes stay one step.
    pub hold: bool,
    /// A handle has been pulled since the box was switched on: the hint has done its work.
    pub pulled: bool,
    /// The face plane's offset or bearing at the press on its handle, and the pointer's then.
    pub plane_grab: Option<(f32, f32)>,
    /// A tool that picks points is on: the handles stay at their face centres, small, so that
    /// none of them moves onto a point to be picked.
    pub picking: bool,
    /// Distance typed during the pull.
    pub typed: String,
    /// Where on its face the held handle was taken.
    slot: (f32, f32),
    /// The handles of the last frame, where the pointer finds them.
    pub placed: Vec<HandlePos>,
    /// The box last switched off, its turn and the elevation its z is measured from.
    last: Option<(Aabb, f32, f64)>,
}

impl BoxEditor {
    /// The axis parameter the pull began at.
    fn start_t(&self) -> Option<f32> {
        self.drag.map(|d| d.t0)
    }

    /// A box handle stands at `p`: whatever else is there gives way to it.
    pub fn covers(&self, p: Pos2) -> bool {
        self.placed.iter().any(|h| (h.screen - p).abs().max_elem() <= HIT_PX * 0.5 + 6.0)
    }

    pub fn begin(&mut self, face: Face, start: Aabb, t0: f32) {
        self.typed.clear();
        self.pulled = true;
        self.drag = Some(Drag { face, start, t0 });
    }

    /// The box at gesture start.
    pub fn start_box(&self) -> Option<Aabb> {
        self.drag.map(|d| d.start)
    }

    pub fn active(&self) -> Option<Face> {
        self.drag.map(|d| d.face)
    }

    /// Handle is highlighted: hovered or being dragged.
    pub fn is_hot(&self, f: Face) -> bool {
        self.active() == Some(f) || (self.drag.is_none() && self.hover == Some(f))
    }

    /// Box for the current cursor position on the axis (`t` is the axis parameter).
    pub fn preview(&self, t: f32, both: bool, targets: &[f32], tol: f32) -> Option<Aabb> {
        let d = self.drag?;
        Some(moved(&d.start, d.face, t - d.t0, both, targets, tol))
    }

    /// Release: a changed box becomes one step (before, after) for the editor's undo stack.
    pub fn commit(&mut self, now: &Aabb) {
        if let Some(d) = self.drag.take() {
            if d.start != *now {
                // two drags in one frame never happen; keep the oldest start if they did
                let before = self.step.map_or(d.start, |s| s.0);
                self.step = Some((before, *now));
            }
        }
    }

    /// Esc: back to the start of the gesture; no step is recorded.
    pub fn cancel(&mut self) -> Option<Aabb> {
        let d = self.drag.take()?;
        self.suppress = true;
        Some(d.start)
    }

    /// Keyboard step of `face` by `delta` (metres along its axis), recorded like a finished drag.
    pub fn nudge(&mut self, now: &Aabb, face: Face, delta: f32, both: bool) {
        let nb = moved(now, face, delta, both, &[], 0.0);
        if nb != *now {
            let before = self.step.map_or(*now, |s| s.0);
            self.step = Some((before, nb));
        }
    }

    /// Adds a change to the pending step; the oldest start wins.
    pub fn record(&mut self, before: CutState, after: CutState) {
        if before != after {
            let first = self.change.map_or(before, |c| c.0);
            self.change = Some((first, after));
        }
    }

    /// The finished drag, once.
    pub fn take_step(&mut self) -> Option<(Aabb, Aabb)> {
        self.step.take()
    }

    /// Undo or redo moved the box: a gesture in progress would overwrite it.
    pub fn drop_drag(&mut self) {
        if self.drag.take().is_some() {
            self.suppress = true;
        }
    }

    /// The view draws again: a field or handle says anew whether it is still held. True when a
    /// change waits for that, so one more frame is needed to record it.
    pub fn begin_frame(&mut self) -> bool {
        std::mem::take(&mut self.hold) && self.change.is_some()
    }

    pub fn clear(&mut self) {
        self.drag = None;
        self.suppress = false;
    }
}

/// Once per frame: finished changes of the cut go to the editor's undo stack (global Ctrl+Z
/// undoes them), and a state that undo or redo reached goes back on the view.
pub fn sync_undo(v: &mut Viewport, ed: &mut crate::editor::Editor) -> bool {
    if let Some((before, after)) = v.boxed.take_step() {
        let now = CutState::of(v);
        ed.push_section_box(now.with_box(before), now.with_box(after));
    }
    // only read: the shell calls this twice a frame; the view lets the hold go when it draws again
    if !v.boxed.hold {
        if let Some((mut before, mut after)) = v.boxed.change.take().filter(|c| c.0 != c.1) {
            if before.caps == after.caps {
                (before.caps, after.caps) = (None, None);
            }
            ed.push_section_box(before, after);
        }
    }
    match ed.take_box_due() {
        Some(s) => {
            v.boxed.drop_drag();
            v.boxed.change = None;
            s.put(v);
            true
        }
        None => false,
    }
}

/// Grab area of a box handle, px; larger than the drawing, so a near miss still takes it.
pub const HIT_PX: f32 = 28.0;
/// A handle whose face is outside the picture waits this far inside its edge.
const MARGIN_PX: f32 = 22.0;

/// `p` moved into `rect`, `MARGIN_PX` off its edges; the middle on a side too short for both margins.
pub(super) fn keep_inside(p: Pos2, rect: Rect) -> Pos2 {
    let axis = |v: f32, lo: f32, hi: f32| {
        let (a, b) = (lo + MARGIN_PX, hi - MARGIN_PX);
        if a <= b { v.clamp(a, b) } else { (lo + hi) * 0.5 }
    };
    Pos2::new(axis(p.x, rect.min.x, rect.max.x), axis(p.y, rect.min.y, rect.max.y))
}

/// Where a handle may stand on its face, as shares of the half sides; the centre first.
const SLOTS: [(f32, f32); 17] = [
    (0.0, 0.0), (0.0, 0.5), (0.5, 0.0), (0.0, -0.5), (-0.5, 0.0), (0.5, 0.5), (-0.5, 0.5), (0.5, -0.5), (-0.5, -0.5),
    (0.0, 0.9), (0.9, 0.0), (0.0, -0.9), (-0.9, 0.0), (0.9, 0.9), (-0.9, 0.9), (0.9, -0.9), (-0.9, -0.9),
];
/// Half the room a handle needs around its centre, px.
const CLEAR_PX: f32 = 16.0;
/// Two handles never stand closer than this, px.
const APART_PX: f32 = 52.0;

/// The point of `face` at `slot`, in the scene.
fn on_face(b: &Aabb, face: Face, slot: (f32, f32), turn: f32) -> Vec3 {
    let mut p = face.center(b);
    let (u, w) = ((face.axis + 1) % 3, (face.axis + 2) % 3);
    p[u] += slot.0 * (b.max[u] - b.min[u]) * 0.5;
    p[w] += slot.1 * (b.max[w] - b.min[w]) * 0.5;
    turned_point(b, turn, p)
}

/// Nothing lies on a handle here: inside the picture, off the cube and its buttons, under no panel.
/// A tooltip is no panel: it goes with the pointer, and an arrow must not jump because of it.
pub fn free_spot(ctx: &egui::Context, rect: Rect, p: Pos2) -> bool {
    let cube = Rect::from_min_max(Pos2::new(rect.max.x - 300.0, rect.min.y), Pos2::new(rect.max.x, rect.min.y + 190.0));
    rect.shrink(MARGIN_PX).contains(p)
        && !cube.expand(CLEAR_PX).contains(p)
        && [Vec2::ZERO, Vec2::new(CLEAR_PX, 0.0), Vec2::new(-CLEAR_PX, 0.0), Vec2::new(0.0, CLEAR_PX), Vec2::new(0.0, -CLEAR_PX)]
            .into_iter()
            .all(|d| ctx.layer_id_at(p + d).is_none_or(|l| l == egui::LayerId::background() || l.order == egui::Order::Tooltip))
}

/// The handles as the person has them: each slides along its face to a free spot, and a face out
/// of the picture keeps its arrow inside it.
pub fn screen_handles(v: &Viewport, ctx: &egui::Context, rect: Rect, aspect: f32, b: &Aabb) -> Vec<HandlePos> {
    let mut out: Vec<HandlePos> = Vec::new();
    // the strip is drawn on the view itself: `free_spot` finds no layer there
    let strip = v.nav.strip.map(|s| s.expand(ARROW_REACH_PX));
    let all = offered(v, handle_positions_turned(&v.camera, rect, aspect, b, v.turn));
    if v.boxed.picking {
        return all;
    }
    for mut h in all {
        let face = h.face;
        let free = |p: Pos2, out: &[HandlePos]| free_spot(ctx, rect, p) && !strip.is_some_and(|s| s.contains(p)) && out.iter().all(|o| o.screen.distance(p) >= APART_PX);
        // a held handle stays where it was taken
        let held = v.boxed.active() == Some(face);
        // a face out of the picture keeps its arrow at the edge, not somewhere across the model
        let slots: &[(f32, f32)] = if held {
            std::slice::from_ref(&v.boxed.slot)
        } else if rect.contains(h.screen) {
            &SLOTS
        } else {
            &SLOTS[..1]
        };
        let found = slots.iter().find_map(|&slot| {
            let at = on_face(b, face, slot, v.turn);
            let p = to_screen(&v.camera, rect, aspect, at)?;
            (held || free(p, &out)).then_some((slot, at, p))
        });
        match found {
            Some((slot, at, p)) => {
                let mut unit = Vec3::ZERO;
                unit[face.axis] = 1.0;
                if let Some(e) = to_screen(&v.camera, rect, aspect, at + about_z(unit, v.turn)) {
                    h.axis_px = e - p;
                }
                (h.slot, h.screen) = (slot, p);
            }
            None => {
                // no spot on the face itself: the nearest free one around it
                let from = keep_inside(h.screen, rect);
                let around = (0..10).flat_map(|r| (0..8).map(move |k| from + Vec2::angled(k as f32 * std::f32::consts::FRAC_PI_4) * (r as f32 * 36.0)));
                h.screen = around.into_iter().find(|&p| free(p, &out)).unwrap_or(from);
            }
        }
        out.push(h);
    }
    out
}

/// A double arrow along `axis`, filled in the accent with a rim that sets it off the model.
pub(super) fn arrow(p: &egui::Painter, at: Pos2, axis: Vec2, hot: bool, ov: &crate::overlay::Palette) {
    let d = if axis.length_sq() > 1e-6 { axis.normalized() } else { Vec2::new(0.0, -1.0) };
    let n = Vec2::new(-d.y, d.x);
    let k = if hot { 1.35 } else { 1.0 };
    let fill = if hot { ov.selection.lerp_to_gamma(ov.elevated, 0.25) } else { ov.selection };
    let (len, head, wide, shaft) = (21.0 * k, 12.0 * k, 9.0 * k, 3.5 * k);
    let shapes = |stroke: egui::Stroke, fill: egui::Color32| {
        for s in [1.0f32, -1.0] {
            let tip = at + d * s * len;
            let base = tip - d * s * head;
            p.add(egui::Shape::convex_polygon(vec![tip, base + n * s * wide, base - n * s * wide], fill, stroke));
        }
        let reach = d * (len - head + 1.0);
        p.add(egui::Shape::convex_polygon(vec![at + reach + n * shaft, at - reach + n * shaft, at - reach - n * shaft, at + reach - n * shaft], fill, stroke));
    };
    // the rim first, the body over it
    shapes(egui::Stroke::new(5.0, ov.elevated), ov.elevated);
    shapes(egui::Stroke::NONE, fill);
}

/// The step a pulled face moves in at this zoom, metres.
pub fn pull_step(m_per_px: f32) -> f32 {
    let want = m_per_px * 2.0;
    [0.001, 0.005, 0.01, 0.05, 0.1, 0.25, 0.5].into_iter().find(|s| *s >= want).unwrap_or(1.0)
}

/// `x` on the step.
pub fn stepped(x: f32, step: f32) -> f32 {
    ((f64::from(x) / f64::from(step)).round() * f64::from(step)) as f32
}

/// Half the side of the square an arrow fills when it is grown under the pointer.
pub const ARROW_REACH_PX: f32 = 29.0;

/// Where a note of `size` about the handle at `at` stands: above, below or beside it, the first
/// place that is inside the view and on no handle.
fn hint_spot(rect: Rect, at: Pos2, size: Vec2, handles: &[HandlePos]) -> Pos2 {
    let inner = rect.shrink(8.0);
    let gap = Vec2::splat(ARROW_REACH_PX + 4.0) + size * 0.5;
    let fit = |c: Pos2| (c - size * 0.5).clamp(inner.min, (inner.max - size).max(inner.min)) + size * 0.5;
    let free = |c: Pos2| {
        let r = Rect::from_center_size(c, size);
        !handles.iter().any(|h| r.intersects(Rect::from_center_size(h.screen, Vec2::splat(ARROW_REACH_PX * 2.0))))
    };
    (0..6)
        .flat_map(|k| {
            let far = k as f32 * 30.0;
            [(0.0, -1.0), (0.0, 1.0), (1.0, 0.0), (-1.0, 0.0), (1.0, -1.0), (-1.0, -1.0)]
                .map(|(x, y): (f32, f32)| fit(at + Vec2::new(x * (gap.x + far), y * (gap.y + far))))
        })
        .find(|&c| free(c))
        .unwrap_or_else(|| fit(at - Vec2::new(0.0, gap.y)))
}

/// A short note on a chip that reads over any model.
fn chip(p: &egui::Painter, rect: Rect, at: Pos2, text: String, ov: &crate::overlay::Palette) {
    let galley = p.layout(text, egui::FontId::proportional(ddc_ui::sem::type_size::TITLE), ov.selection, 340.0);
    let size = galley.size() + Vec2::new(16.0, 10.0);
    let inner = rect.shrink(8.0);
    let min = (at - size * 0.5).clamp(inner.min, (inner.max - size).max(inner.min));
    let r = Rect::from_min_size(min, size);
    p.rect_filled(r, 6.0, ov.elevated);
    p.rect_stroke(r, 6.0, egui::Stroke::new(1.0, ov.selection), egui::StrokeKind::Inside);
    p.galley(min + Vec2::new(8.0, 5.0), galley, ov.selection);
}

/// Where the note of the box stood in the last frame (layout checks).
pub fn hint_id() -> egui::Id {
    egui::Id::new("layout.v3d_box_note")
}

/// The box over the model: frame, arrows, and what the person has to know about it.
pub fn paint(v: &Viewport, ui: &egui::Ui, rect: Rect, aspect: f32, scene: &Scene, b: &Aabb) {
    ui.ctx().data_mut(|d| d.remove::<Rect>(hint_id()));
    let p = ui.painter_at(rect);
    let ov = crate::overlay::pal(v.dark);
    let corner = |i: usize| {
        let at = Vec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        );
        turned_point(b, v.turn, at)
    };
    // a section plane draws its own face only
    let plane = super::section_plane::active(v);
    let on_plane = |i: usize| plane.is_none_or(|f| (((i >> f.axis) & 1) == 1) == f.hi);
    let cam = crate::edit3d::math::Cam::new(&v.camera, rect);
    let mut edges = Vec::new();
    for i in 0..8usize {
        for bit in [1usize, 2, 4] {
            if i & bit != 0 || !on_plane(i) || !on_plane(i | bit) {
                continue;
            }
            edges.extend(cam.seg_to_screen(corner(i), corner(i | bit)));
        }
    }
    // a halo under the line: the frame shows on light and on dark surfaces
    for &e in &edges {
        p.line_segment(e, egui::Stroke::new(4.0, ov.elevated.gamma_multiply(0.75)));
    }
    for &e in &edges {
        p.line_segment(e, egui::Stroke::new(2.0, ov.selection));
    }
    let handles = screen_handles(v, ui.ctx(), rect, aspect, b);
    for h in &handles {
        arrow(&p, h.screen, h.axis_px, v.boxed.is_hot(h.face), ov);
    }
    if let (Some(face), Some(start)) = (v.boxed.active(), v.boxed.start_box()) {
        if let Some(h) = handles.iter().find(|h| h.face == face) {
            let text = if v.boxed.typed.is_empty() {
                let moved = pulled_by(&start, b, face.axis);
                crate::units::format_length(moved as f64, v.nav.units)
            } else {
                typed_chip(&v.boxed.typed, v.nav.units, crate::ui_is_ru())
            };
            chip(&p, rect, h.screen + Vec2::new(0.0, -32.0), text, ov);
        }
    } else if !v.boxed.pulled && !v.face_pick && v.turn == 0.0 && plane.is_none() && v.free.is_none() && cuts_nothing(b, scene.bounds) && !super::overlay::hint_due(v) {
        if let Some(top) = handles.iter().find(|h| h.face.axis == 2 && h.face.hi) {
            let text = v.nav.t("v3d.box.whole").to_owned();
            let galley = p.layout(text.clone(), egui::FontId::proportional(ddc_ui::sem::type_size::TITLE), ov.selection, 340.0);
            let size = galley.size() + Vec2::new(16.0, 10.0);
            let at = hint_spot(rect, top.screen, size, &handles);
            ui.ctx().data_mut(|d| d.insert_temp(hint_id(), Rect::from_center_size(at, size)));
            chip(&p, rect, at, text, ov);
        }
    }
}

/// Digits typed while a handle is held: the distance from where the pull began.
fn typed_distance(v: &mut Viewport, ui: &mut egui::Ui) -> bool {
    let mut enter = false;
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Text(t) if t.chars().all(|c| crate::units::typed_char(&v.boxed.typed, c)) => {
                v.boxed.typed.push_str(t);
                false
            }
            egui::Event::Key { key: Key::Backspace, pressed: true, .. } => {
                v.boxed.typed.pop();
                false
            }
            egui::Event::Key { key: Key::Enter, pressed: true, .. } => {
                enter = !v.boxed.typed.is_empty();
                false
            }
            _ => true,
        })
    });
    enter
}

/// The chip while a length is typed; a refused one says why, under the field's name.
fn typed_chip(typed: &str, units: crate::units::Units, ru: bool) -> String {
    match crate::units::parse_edit_length_lang(typed, units, &crate::expr_field::Scope::none(), crate::units::flag_mark(ru)) {
        Ok(_) => format!("{typed}_"),
        Err(e) => format!("{typed}_  {}", e.in_unit_field(crate::units::UnitField::Distance, ru)),
    }
}

/// Air a section box leaves round what it is put on, m.
pub const PAD: f32 = 0.3;

/// The box `b` of rooms whose ceiling begins at `top`, so that with [`PAD`] the cut runs just under
/// it and one looks into the room; the top handle opens it further.
pub fn look_in(mut b: Aabb, top: Option<f32>) -> Aabb {
    const UNDER: f32 = 0.05;
    if let Some(top) = top {
        b.max.z = top - UNDER - PAD;
    }
    b
}

/// What the section box goes round when something is selected.
pub fn selected_bounds(v: &Viewport, scene: &Scene) -> Option<Aabb> {
    let top = v.nav.room_top.filter(|_| v.sel_set.is_empty());
    v.sel_box(scene).map(|b| look_in(b, top))
}

fn touch(a: &Aabb, b: &Aabb) -> bool {
    (0..3).all(|k| a.min[k] < b.max[k] && a.max[k] > b.min[k])
}

/// The box holds the whole model: it is on and nothing is cut, which has to be said.
pub fn cuts_nothing(b: &Aabb, model: Option<Aabb>) -> bool {
    model.is_some_and(|m| (0..3).all(|k| b.min[k] <= m.min[k] && b.max[k] >= m.max[k]))
}

/// How far the drag went: a pulled face changes the size, a box slid with Shift only its centre.
/// A turned box shifts its centre on a pull too, so the size is asked first.
fn pulled_by(start: &Aabb, now: &Aabb, axis: usize) -> f32 {
    let grown = ((now.max[axis] - now.min[axis]) - (start.max[axis] - start.min[axis])).abs();
    if grown > 1e-4 {
        grown
    } else {
        ((now.min + now.max) - (start.min + start.max)).length() * 0.5
    }
}

/// Model bounds along an axis (snap targets).
fn snap_targets(scene: &Scene, axis: usize) -> Vec<f32> {
    scene
        .bounds
        .map(|b| vec![b.min[axis], b.max[axis]])
        .unwrap_or_default()
}

/// Handle frame: input, preview, Esc, cancel. Returns true if the cursor is over a handle
/// or dragging it (the click does not go to picking).
pub fn gizmo(v: &mut Viewport, ui: &mut egui::Ui, rect: Rect, aspect: f32, scene: &Scene) -> bool {
    let Some(b0) = v.section_box else {
        v.boxed.clear();
        v.boxed.placed.clear();
        v.boxed.hover = None;
        v.boxed.pulled = false;
        return false;
    };
    if v.boxed.active().is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if let Some(start) = v.boxed.cancel() {
            v.section_box = Some(start);
        }
    }
    let b = v.section_box.unwrap_or(b0);
    let turn = v.turn;
    let handles = screen_handles(v, ui.ctx(), rect, aspect, &b);
    v.boxed.placed = handles.clone();
    if v.boxed.active().is_some() {
        (v.hovered, v.hover_range) = (None, None);
    }
    let along = |axis: usize| {
        let mut u = Vec3::ZERO;
        u[axis] = 1.0;
        about_z(u, turn)
    };
    // a plane has no opposite face to keep the size with
    let shift = ui.input(|i| i.modifiers.shift) && super::section_plane::active(v).is_none();
    let tip = v.nav.t("v3d.box.handle.tip").to_owned();
    let mut busy = false;
    let mut hover = None;
    let mut ended = false;
    let mut any_drag = false;
    for h in &handles {
        let resp = ui.interact(
            Rect::from_center_size(h.screen, Vec2::splat(if v.boxed.picking { 18.0 } else { HIT_PX })),
            ui.id().with(("sbox", h.face.axis, h.face.hi)),
            Sense::drag(),
        );
        let dragging = resp.dragged();
        any_drag |= dragging;
        if resp.hovered() || dragging {
            hover = Some(h.face);
            // the grab area is wide, but a click beside the drawn centre still reaches the model
            busy |= dragging || resp.hover_pos().is_some_and(|p| (p - h.screen).abs().max_elem() <= 9.0);
            ui.ctx().set_cursor_icon(if dragging {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if resp.drag_stopped() {
            ended = true;
        } else if resp.drag_started() && !v.boxed.suppress {
            let cur = v.section_box.unwrap_or(b);
            let t0 = ui
                .input(|i| i.pointer.press_origin())
                .and_then(|p| v.ray_at(p))
                .and_then(|r| {
                    let o = on_face(&cur, h.face, h.slot, turn);
                    ray_line_param(&r, o, along(h.face.axis))
                });
            if let Some(t0) = t0 {
                v.boxed.begin(h.face, cur, t0);
                v.boxed.slot = h.slot;
            }
        } else if resp.hovered() && !dragging {
            resp.on_hover_text(tip.clone());
        }
    }
    if !any_drag {
        v.boxed.suppress = false;
    }
    // arrows nudge the face under the cursor one step, Shift both faces; each press is one undo step
    if let (None, Some(face)) = (v.boxed.active(), hover) {
        let n = ui.input_mut(|i| {
            let mut n = 0i32;
            for (k, d) in [(Key::ArrowUp, 1), (Key::ArrowRight, 1), (Key::ArrowDown, -1), (Key::ArrowLeft, -1)] {
                for m in [Modifiers::NONE, Modifiers::SHIFT] {
                    if i.consume_key(m, k) {
                        n += d;
                    }
                }
            }
            n
        });
        if n != 0 {
            let cur = v.section_box.unwrap_or(b);
            v.boxed.nudge(&cur, face, n as f32 * NUDGE_M, shift);
            if let Some((before, now)) = v.boxed.step {
                let now = keep_in_place(&cur, now, turn);
                v.boxed.step = Some((before, now));
                v.section_box = Some(now);
            }
        }
    }
    if let Some(face) = v.boxed.active() {
        busy = true;
        let enter = typed_distance(v, ui);
        // the gesture axis is fixed at gesture start, otherwise the parameter drifts with the face
        let h = handles.iter().find(|h| h.face == face);
        if let (Some(start), Some(h)) = (v.boxed.start_box(), h) {
            let ray = ui.input(|i| i.pointer.latest_pos()).and_then(|p| v.ray_at(p));
            let origin = on_face(&start, face, v.boxed.slot, turn);
            if let Some(t) = ray.and_then(|r| ray_line_param(&r, origin, along(face.axis))) {
                // a model bound attracts within SNAP_PX of screen distance
                let m_per_px = 1.0 / h.axis_px.length().max(1e-3);
                // model bounds are no targets for a face that stands askew
                let targets = if turn == 0.0 || face.axis == 2 {
                    snap_targets(scene, face.axis)
                } else {
                    vec![]
                };
                let mark = crate::units::flag_mark(crate::ui_is_ru());
                let typed = crate::units::parse_edit_length_lang(&v.boxed.typed, v.nav.units, &crate::expr_field::Scope::none(), mark);
                let (t, targets) = match (typed, v.boxed.start_t()) {
                    // toward where the pointer went; before it moved, into the box
                    (Ok(m), Some(t0)) => {
                        let inward = if face.hi { -1.0 } else { 1.0 };
                        let way = if (t - t0).abs() > m_per_px { (t - t0).signum() } else { inward };
                        (t0 + way * m as f32, vec![])
                    }
                    _ => (t, targets),
                };
                if let Some(mut nb) = v.boxed.preview(t, shift, &targets, SNAP_PX * m_per_px) {
                    // whole steps by zoom; typed, Shift and a snap to the model stay exact
                    let value = face.value(&nb);
                    if v.boxed.typed.is_empty() && !shift && !targets.contains(&value) {
                        let to = stepped(value, pull_step(m_per_px));
                        if face.hi {
                            nb.max[face.axis] = to.max(nb.min[face.axis] + MIN_SIZE);
                        } else {
                            nb.min[face.axis] = to.min(nb.max[face.axis] - MIN_SIZE);
                        }
                    }
                    v.section_box = Some(keep_in_place(&start, nb, turn));
                }
            }
        }
        if ended || enter {
            // Enter ends the pull while the button is still down
            v.boxed.suppress = !ended;
            if let Some(now) = v.section_box {
                v.boxed.commit(&now);
            }
        }
    }
    v.boxed.hover = hover;
    busy
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::Ray;

    #[test]
    fn a_handle_stays_inside_a_view_lower_than_its_margins() {
        let far = Pos2::new(-500.0, 900.0);
        let wide = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 300.0));
        assert_eq!(keep_inside(far, wide), Pos2::new(32.0, 298.0));
        let low = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 30.0));
        assert_eq!(keep_inside(far, low), Pos2::new(32.0, 35.0));
        let tiny = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(8.0, 1.0));
        assert_eq!(keep_inside(far, tiny), tiny.center());
    }

    /// The tooltip of one arrow over the place of the next: that arrow stays where it was seen.
    #[test]
    fn a_tooltip_does_not_push_a_box_handle_away() {
        let at = Pos2::new(300.0, 400.0);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        let free_under = |order: egui::Order| {
            let ctx = egui::Context::default();
            let mut free = true;
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let _ = ctx.run(input, |ctx| {
                    egui::Area::new(egui::Id::new("over")).order(order).fixed_pos(at - Vec2::splat(40.0)).show(ctx, |ui| {
                        ui.allocate_space(Vec2::splat(80.0));
                    });
                    free = free_spot(ctx, screen, at);
                });
            }
            free
        };
        assert!(free_under(egui::Order::Tooltip), "a tooltip took the place of the arrow");
        assert!(!free_under(egui::Order::Middle), "an arrow stands under a panel");
    }

    fn unit_box() -> Aabb {
        Aabb {
            min: Vec3::new(0.0, 0.0, 0.0),
            max: Vec3::new(4.0, 3.0, 2.0),
        }
    }

    fn cam(ortho: bool) -> OrbitCamera {
        let mut c = OrbitCamera::default();
        c.ortho = ortho;
        c.target = Vec3::new(2.0, 1.5, 1.0);
        c.distance = 12.0;
        c
    }

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))
    }

    #[test]
    fn face_center_and_value() {
        let b = unit_box();
        let f = Face { axis: 1, hi: true };
        assert_eq!(f.value(&b), 3.0);
        let c = f.center(&b);
        assert_eq!((c.x, c.y, c.z), (2.0, 3.0, 1.0));
        let lo = Face { axis: 2, hi: false }.center(&b);
        assert_eq!(lo.z, 0.0);
    }

    #[test]
    fn handles_visible_for_both_projections() {
        for ortho in [false, true] {
            let h = handle_positions(&cam(ortho), rect(), 800.0 / 600.0, &unit_box());
            assert_eq!(h.len(), 6, "ortho={ortho}");
            assert!(h.iter().all(|p| rect().contains(p.screen)));
            assert!(h.iter().all(|p| p.axis_px.length() > 0.0));
        }
    }

    #[test]
    fn handles_skip_faces_behind_camera() {
        let mut c = cam(false);
        c.distance = 0.5;
        let big = Aabb {
            min: Vec3::splat(-500.0),
            max: Vec3::splat(500.0),
        };
        let h = handle_positions(&c, rect(), 1.0, &big);
        assert!(h.len() < 6);
    }

    #[test]
    fn hit_test_picks_nearest_in_radius() {
        let hs = [
            HandlePos {
                face: FACES[0],
                screen: Pos2::new(100.0, 100.0),
                axis_px: Vec2::X,
                slot: (0.0, 0.0),
            },
            HandlePos {
                face: FACES[1],
                screen: Pos2::new(110.0, 100.0),
                axis_px: Vec2::X,
                slot: (0.0, 0.0),
            },
        ];
        assert_eq!(hit_test(&hs, Pos2::new(108.0, 100.0), 9.0), Some(FACES[1]));
        assert_eq!(hit_test(&hs, Pos2::new(101.0, 100.0), 9.0), Some(FACES[0]));
        assert_eq!(hit_test(&hs, Pos2::new(300.0, 300.0), 9.0), None);
    }

    #[test]
    fn face_drag_sign_and_scale() {
        // 50 px per metre to the right
        let ax = Vec2::new(50.0, 0.0);
        assert!((face_drag(ax, Vec2::new(25.0, 0.0)) - 0.5).abs() < 1e-6);
        assert!((face_drag(ax, Vec2::new(-50.0, 0.0)) + 1.0).abs() < 1e-6);
        // a transverse shift does not move the face
        assert_eq!(face_drag(ax, Vec2::new(0.0, 30.0)), 0.0);
        // axis points at the camera: zero projection, no division by zero
        assert_eq!(face_drag(Vec2::ZERO, Vec2::new(5.0, 5.0)), 0.0);
    }

    #[test]
    fn face_drag_scale_follows_zoom_in_ortho_and_perspective() {
        for ortho in [false, true] {
            let c = cam(ortho);
            let b = unit_box();
            let near = handle_positions(&c, rect(), 800.0 / 600.0, &b);
            let h = near.iter().find(|h| h.face.axis == 0 && h.face.hi).unwrap();
            // a cursor shift of exactly one screen metre gives one metre
            let m = face_drag(h.axis_px, h.axis_px);
            assert!((m - 1.0).abs() < 1e-5, "ortho={ortho}");
        }
    }

    #[test]
    fn ray_axis_param_recovers_point_on_axis() {
        let c = cam(false);
        let aspect = 800.0 / 600.0;
        let b = unit_box();
        let f = Face { axis: 0, hi: true };
        let o = f.center(&b);
        let target = o + Vec3::new(1.5, 0.0, 0.0);
        let n = c.project(target, aspect);
        let ray = c.ray(n.x, n.y, aspect);
        let t = ray_axis_param(&ray, o, 0).unwrap();
        assert!((t - 1.5).abs() < 1e-3, "t={t}");
        // and in ortho
        let c = cam(true);
        let n = c.project(target, aspect);
        let ray = c.ray(n.x, n.y, aspect);
        let t = ray_axis_param(&ray, o, 0).unwrap();
        assert!((t - 1.5).abs() < 1e-3, "t={t}");
    }

    #[test]
    fn ray_parallel_to_axis_gives_none() {
        let ray = Ray {
            origin: Vec3::new(0.0, 0.0, 5.0),
            dir: Vec3::X,
        };
        assert!(ray_axis_param(&ray, Vec3::ZERO, 0).is_none());
    }

    #[test]
    fn the_pulled_distance_of_a_turned_box_is_the_distance_pulled() {
        let b = unit_box();
        for turn in [0.0, 90.0, 37.0] {
            let face = Face { axis: 0, hi: true };
            let one = ddc_view::section::keep_in_place(&b, moved(&b, face, 1.0, false, &[], 0.0), turn);
            assert!((pulled_by(&b, &one, 0) - 1.0).abs() < 1e-4, "{turn}: {}", pulled_by(&b, &one, 0));
            let both = ddc_view::section::keep_in_place(&b, moved(&b, face, 1.0, true, &[], 0.0), turn);
            assert!((pulled_by(&b, &both, 0) - 1.0).abs() < 1e-4, "{turn}, both: {}", pulled_by(&b, &both, 0));
        }
    }

    #[test]
    fn moved_hi_and_lo_faces() {
        let b = unit_box();
        let hi = moved(&b, Face { axis: 0, hi: true }, 1.0, false, &[], 0.0);
        assert_eq!((hi.min.x, hi.max.x), (0.0, 5.0));
        let lo = moved(&b, Face { axis: 0, hi: false }, -1.0, false, &[], 0.0);
        assert_eq!((lo.min.x, lo.max.x), (-1.0, 4.0));
        // other axes are untouched
        assert_eq!((hi.min.y, hi.max.y, hi.min.z, hi.max.z), (0.0, 3.0, 0.0, 2.0));
    }

    #[test]
    fn clamp_keeps_min_size_and_never_crosses() {
        let b = unit_box();
        let hi = moved(&b, Face { axis: 2, hi: true }, -50.0, false, &[], 0.0);
        assert!((hi.max.z - hi.min.z - MIN_SIZE).abs() < 1e-6);
        assert_eq!(hi.min.z, 0.0);
        let lo = moved(&b, Face { axis: 1, hi: false }, 50.0, false, &[], 0.0);
        assert!((lo.max.y - lo.min.y - MIN_SIZE).abs() < 1e-6);
        assert_eq!(lo.max.y, 3.0);
        for a in 0..3 {
            assert!(hi.min[a] < hi.max[a] && lo.min[a] < lo.max[a]);
        }
    }

    #[test]
    fn shift_moves_both_faces_keeping_size() {
        let b = unit_box();
        let m = moved(&b, Face { axis: 0, hi: true }, 2.0, true, &[], 0.0);
        assert_eq!((m.min.x, m.max.x), (2.0, 6.0));
        let m = moved(&b, Face { axis: 0, hi: false }, -3.0, true, &[], 0.0);
        assert_eq!((m.min.x, m.max.x), (-3.0, 1.0));
    }

    #[test]
    fn snap_to_model_bounds_within_tolerance() {
        assert_eq!(snap_value(9.95, &[10.0, 0.0], 0.1), 10.0);
        assert_eq!(snap_value(9.5, &[10.0, 0.0], 0.1), 9.5);
        assert_eq!(snap_value(1.0, &[], 1.0), 1.0);
        let b = unit_box();
        let m = moved(&b, Face { axis: 0, hi: true }, 3.97, false, &[8.0], 0.1);
        assert_eq!(m.max.x, 8.0);
    }

    #[test]
    fn arrow_nudge_moves_the_face_and_is_one_undo_step() {
        let b0 = unit_box();
        let f = Face { axis: 2, hi: true };
        let mut e = BoxEditor::default();
        e.nudge(&b0, f, NUDGE_M, false);
        let (before, after) = e.step.expect("a step");
        assert_eq!(before, b0);
        assert!((after.max.z - b0.max.z - NUDGE_M).abs() < 1e-6 && after.min.z == b0.min.z);
        // a second press before the step is taken keeps the first start
        e.nudge(&after, f, -2.0 * NUDGE_M, true);
        let (before, now) = e.take_step().unwrap();
        assert_eq!(before, b0);
        assert!((now.max.z - b0.max.z + NUDGE_M).abs() < 1e-6 && (now.min.z - b0.min.z + 2.0 * NUDGE_M).abs() < 1e-6);
    }

    #[test]
    fn esc_restores_start_and_leaves_history() {
        let mut e = BoxEditor::default();
        let b = unit_box();
        let f = Face { axis: 0, hi: true };
        e.begin(f, b, 4.0);
        let live = e.preview(5.0, false, &[], 0.0).unwrap();
        assert_eq!(live.max.x, 5.0);
        let back = e.cancel().unwrap();
        assert_eq!(back, b);
        assert!(e.active().is_none());
        assert!(e.take_step().is_none());
        // a repeated Esc does nothing
        assert!(e.cancel().is_none());
    }

    #[test]
    fn one_undo_step_per_drag() {
        let mut e = BoxEditor::default();
        let b = unit_box();
        let f = Face { axis: 0, hi: true };
        e.begin(f, b, 4.0);
        // many preview frames, one commit
        let mut now = b;
        for k in 1..=30 {
            now = e.preview(4.0 + k as f32 * 0.1, false, &[], 0.0).unwrap();
        }
        e.commit(&now);
        assert_eq!(e.take_step(), Some((b, now)));
        assert!(e.take_step().is_none());
    }

    #[test]
    fn unchanged_drag_adds_no_step() {
        let mut e = BoxEditor::default();
        let b = unit_box();
        e.begin(Face { axis: 1, hi: false }, b, 0.0);
        e.commit(&b);
        assert!(e.take_step().is_none());
    }

    #[test]
    fn drag_is_one_step_of_the_editor_undo_and_redo() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut v = Viewport::new();
        let b = unit_box();
        v.section_box = Some(b);
        v.boxed.begin(FACES[1], b, 0.0);
        let n = v.boxed.preview(1.0, false, &[], 0.0).unwrap();
        v.section_box = Some(n);
        v.boxed.commit(&n);
        let undo0 = ed.undo_len();
        assert!(!sync_undo(&mut v, &mut ed));
        assert_eq!(ed.undo_len(), undo0 + 1);
        ed.undo();
        assert!(sync_undo(&mut v, &mut ed));
        assert_eq!(v.section_box, Some(b));
        ed.redo();
        assert!(sync_undo(&mut v, &mut ed));
        assert_eq!(v.section_box, Some(n));
    }

    /// Each arrow in turn stands where a hint is written: it slides off it, stays in the picture
    /// and apart from the others, and is back when the hint goes. A held one stays in the hand.
    #[test]
    fn a_box_arrow_keeps_off_the_hint_strip() {
        let (rect, b) = (Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 640.0)), unit_box());
        let aspect = rect.width() / rect.height();
        let ctx = egui::Context::default();
        let mut v = Viewport::new();
        v.camera = cam(false);
        v.section_box = Some(b);
        let _ = ctx.run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |_| ());
        let places = |v: &Viewport| screen_handles(v, &ctx, rect, aspect, &b);
        let home = places(&v);
        assert_eq!(home.len(), 6);
        for h in &home {
            let strip = Rect::from_center_size(h.screen, Vec2::new(420.0, 32.0));
            v.nav.strip = Some(strip);
            let now = places(&v);
            for (i, a) in now.iter().enumerate() {
                let arrow = Rect::from_center_size(a.screen, Vec2::splat(ARROW_REACH_PX * 2.0));
                assert!(!arrow.shrink(0.1).intersects(strip), "{:?} at {:?} on the strip {strip:?}", a.face, a.screen);
                assert!(rect.contains(a.screen), "{:?} left the picture", a.face);
                assert!(now[i + 1..].iter().all(|o| o.screen.distance(a.screen) >= APART_PX), "{:?} on another arrow", a.face);
            }
            v.boxed.begin(h.face, b, 0.0);
            v.boxed.slot = h.slot;
            let held = places(&v).into_iter().find(|a| a.face == h.face).unwrap();
            assert!(held.screen.distance(h.screen) < 0.5, "{:?} slid out of the hand", h.face);
            v.boxed.cancel();
            v.nav.strip = None;
            assert!(places(&v).iter().zip(&home).all(|(a, o)| a.screen == o.screen), "an arrow stays away without a hint");
        }
    }

    #[test]
    fn numeric_fields_stay_in_sync_with_drag() {
        // the box fields read section_box every frame: after preview the bounds are equal
        let b = unit_box();
        let m = moved(&b, Face { axis: 0, hi: true }, 1.25, false, &[], 0.0);
        let elevation = 3.0_f64;
        let shown = m.max.z as f64 + elevation;
        assert_eq!(m.max.x, 5.25);
        assert_eq!(shown, 5.0);
        // a numeric edit after a gesture does not break the size
        let typed = moved(&m, Face { axis: 0, hi: true }, 0.0, false, &[], 0.0);
        assert_eq!(typed, m);
    }

    #[test]
    fn typed_changes_wait_for_the_field_and_are_one_step() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut v = Viewport::new();
        v.section_box = Some(unit_box());
        let start = v.section_box;
        let pushes = ed.pushes;
        // a frame of the shell: two syncs, then the view and its fields
        let frame = |v: &mut Viewport, ed: &mut crate::editor::Editor| {
            sync_undo(v, ed);
            sync_undo(v, ed);
            v.boxed.begin_frame();
        };
        for x in [3.0, 3.5, 3.6] {
            frame(&mut v, &mut ed);
            v.change_cut(|v| v.section_box = v.section_box.map(|mut b| { b.max.x = x; b }));
            v.boxed.hold = true;
        }
        assert_eq!(ed.pushes, pushes, "nothing while the field is edited");
        frame(&mut v, &mut ed);
        frame(&mut v, &mut ed);
        assert_eq!(ed.pushes - pushes, 1, "one step");
        ed.undo();
        assert!(sync_undo(&mut v, &mut ed));
        assert_eq!(v.section_box, start);
    }

    #[test]
    fn hot_state_prefers_active_drag() {
        let mut e = BoxEditor::default();
        e.hover = Some(FACES[0]);
        assert!(e.is_hot(FACES[0]));
        e.begin(FACES[1], unit_box(), 0.0);
        assert!(e.is_hot(FACES[1]));
        assert!(!e.is_hot(FACES[0]));
    }
}

#[cfg(test)]
mod typed_chip_tests {
    #[test]
    fn a_refused_box_length_names_its_field() {
        use crate::units::{UnitField, Units};
        assert_eq!(super::typed_chip("250", Units::Metric, false), "250_");
        let bad = super::typed_chip("2q", Units::Metric, false);
        let field = crate::tr_lang(false, UnitField::Distance.key(), &[]);
        assert!(bad.starts_with("2q_  ") && bad.contains(&field), "{bad}");
    }
}
