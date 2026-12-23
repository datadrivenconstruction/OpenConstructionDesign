// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dimension arrows on a 3D shape, shared by the family editor and the model view. Drag (mouse
//! or finger), type the number while dragging, or Tab to an arrow and use the arrow keys or
//! digits; Esc returns. The caller writes the released value as one undo step.

use std::sync::Arc;

use ddc_geom::component::drag::{self, Handle, Job, Live, Stop};
use ddc_geom::component::{Built, Family, Lod, Value};
use ddc_geom::{v3, V3};
use egui::{Color32, Event, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};

use crate::dim_look::{edges, place, screen_box, Edges};
use crate::units::{format_length, parse_edit_length, unit_label, Units};

/// Screen point and depth (larger is farther) of a point in family coordinates.
pub type Project<'a> = dyn Fn(V3) -> Option<(Pos2, f32)> + 'a;

/// Half the side of the square that takes a finger.
const TOUCH: f32 = 22.0;

/// Screen size of a body below which only one arrow is shown.
const SMALL: f32 = 120.0;

/// A press that jitters less than this far in screen points changes nothing.
const SLOP: f32 = 6.0;

struct Active {
    index: usize,
    start: f64,
    value: f64,
    typed: String,
    pointer: bool,
    /// Where the pointer drag began.
    from: Pos2,
    /// Screen pixels of one metre along the axis when it began, so a view that refits under the
    /// finger does not move the value.
    along: Vec2,
    stop: Option<Stop>,
    /// Let go: written once the full build of the value succeeds.
    released: bool,
    /// The pointer has once gone farther than [`SLOP`] from where it was pressed.
    moved: bool,
    checked: Option<Result<(), String>>,
}

#[derive(Default)]
pub struct DimDrag {
    key: String,
    family: Option<Arc<Family>>,
    types: Vec<(String, Value)>,
    inst: Vec<(String, Value)>,
    live: Live,
    handles: Vec<Handle>,
    /// The last shape that built.
    shape: Option<Built>,
    edges: Edges,
    /// The shape before the change.
    base: Option<Built>,
    base_edges: Edges,
    /// The arrows have been looked for.
    probed: bool,
    /// What does not hold at the value asked for: a broken rule or a body that cannot be built.
    broken: Option<String>,
    /// A released value that could not be built: parameter, the value kept, why.
    refused: Option<(String, f64, String)>,
    active: Option<Active>,
    hits: Vec<Rect>,
    /// Ends of the arrows not shown on a small body: the view leaves a press there alone.
    hidden: Vec<Rect>,
    /// On a small body: the pointer, or the focus, chose last.
    pointer_at: Option<Pos2>,
    by_pointer: bool,
    last_focus: Option<usize>,
    /// The note that found no free room over the view.
    unplaced: Option<String>,
    /// An arrow has keyboard focus.
    focused: bool,
}

impl DimDrag {
    /// Follows the family and values shown; `key` changes when they do.
    pub fn follow(&mut self, key: &str, family: impl FnOnce() -> Option<(Family, Vec<(String, Value)>, Vec<(String, Value)>)>) {
        if self.key == key {
            return;
        }
        // the old shape and arrows stay until the new ones are found, and with them the focus
        let (shape, edges, handles) = (self.shape.take(), std::mem::take(&mut self.edges), std::mem::take(&mut self.handles));
        *self = DimDrag { key: key.to_string(), shape, edges, handles, ..Default::default() };
        let Some((f, types, inst)) = family() else {
            self.shape = None;
            self.handles.clear();
            return;
        };
        self.family = Some(Arc::new(f));
        self.types = types;
        self.inst = inst;
        if let Some(job) = self.job(None, Lod::Medium) {
            self.live.ask_handles(job);
        }
    }

    /// A drag held at `value` metres, for pictures (`dim-demo`).
    fn hold(&mut self, name: &str, value: f64) -> Result<(), String> {
        let index = self.handles.iter().position(|h| h.param == name).ok_or_else(|| format!("no arrow of {name} yet"))?;
        let start = self.handles[index].value;
        self.active = Some(Active { index, start, value: start, typed: String::new(), pointer: false, from: Pos2::ZERO, along: Vec2::ZERO, stop: None, released: false, moved: false, checked: None });
        self.set(index, value);
        Ok(())
    }

    pub fn shape(&self) -> Option<&Built> {
        self.shape.as_ref()
    }

    pub fn base(&self) -> Option<&Built> {
        self.base.as_ref()
    }

    /// Edges of [`Self::shape`], found once per rebuild.
    pub fn edges(&self) -> &[(V3, V3)] {
        &self.edges
    }

    pub fn base_edges(&self) -> &[(V3, V3)] {
        &self.base_edges
    }

    /// Volume of the shape under the finger; `None` while it cannot be built.
    pub fn preview_volume(&self) -> Option<f64> {
        self.shape.as_ref().filter(|_| self.broken.is_none()).map(|s| s.volume)
    }

    /// The parameter and value under the finger, not written yet.
    pub fn preview(&self) -> Option<(&str, f64)> {
        let a = self.active.as_ref()?;
        Some((self.handles.get(a.index)?.param.as_str(), a.value))
    }

    /// The family was looked through and nothing of it can be dragged.
    pub fn no_arrows(&self) -> bool {
        self.probed && self.handles.is_empty()
    }

    pub fn dragging(&self) -> bool {
        self.active.is_some()
    }

    /// Whether the keys belong to an arrow, not to the view behind it.
    pub fn takes_keys(&self) -> bool {
        self.active.is_some() || self.focused
    }

    /// The note to say elsewhere: over the view it would cover a grip or a label.
    pub fn unplaced(&self) -> Option<&str> {
        self.unplaced.as_deref()
    }

    /// Whether `p` is on an arrow of the last frame, so the view must not take the press.
    pub fn over(&self, p: Pos2) -> bool {
        self.active.is_some() || self.hits.iter().chain(&self.hidden).any(|r| r.contains(p))
    }

    fn job(&self, change: Option<(&str, f64)>, lod: Lod) -> Option<Job> {
        let family = self.family.clone()?;
        let (types, inst) = match change {
            Some((name, v)) => drag::changed(&family, &self.types, &self.inst, name, v),
            None => (self.types.clone(), self.inst.clone()),
        };
        Some(Job { family, types, inst, lod })
    }

    fn set(&mut self, index: usize, raw: f64) {
        let (Some(f), Some(h)) = (self.family.as_deref(), self.handles.get(index)) else { return };
        let (value, stop) = drag::settle(f, &h.param, raw);
        let name = h.param.clone();
        let Some(a) = self.active.as_mut() else { return };
        a.stop = stop;
        if value != a.value {
            a.value = value;
            a.released = false;
            a.checked = None;
            self.refused = None;
            if let Some(job) = self.job(Some((&name, value)), Lod::Coarse) {
                self.live.ask(job);
            }
        }
    }

    fn back(&mut self) {
        self.active = None;
        self.broken = None;
        if let Some(job) = self.job(None, Lod::Medium) {
            self.live.ask(job);
        }
    }

    /// Lets go: the value is built in full before [`Self::commit`] gives it out.
    fn release(&mut self) {
        let Some(a) = self.active.as_ref().filter(|a| !a.released) else { return };
        let (value, start) = (a.value, a.start);
        let Some(name) = self.handles.get(a.index).map(|h| h.param.clone()) else { return };
        if value == start {
            self.back();
            return;
        }
        if let Some(job) = self.job(Some((&name, value)), Lod::Medium) {
            self.live.ask(job);
        }
        if let Some(a) = self.active.as_mut() {
            a.released = true;
            a.checked = None;
        }
    }

    /// The parameter and value to write: only a released value whose full build succeeded.
    fn commit(&mut self) -> Option<(String, f64)> {
        let a = self.active.as_ref().filter(|a| a.released)?;
        let verdict = match &a.checked {
            Some(v) => v.clone(),
            None if self.live.busy() => return None,
            // the rebuild ended without an answer
            None => Err(String::new()),
        };
        let (index, value, start) = (a.index, a.value, a.start);
        let name = self.handles.get(index)?.param.clone();
        if let Err(why) = verdict {
            self.back();
            self.refused = Some((name, start, why));
            return None;
        }
        self.active = None;
        // the arrow shows the written value until it is probed again
        if let Some(h) = self.handles.get_mut(index) {
            let moved = (value - h.value) * h.speed;
            h.moving = h.moving + [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)][h.axis] * moved;
            h.value = value;
        }
        Some((name, value))
    }

    /// Notes the answer about the released value, when `done` is its full build.
    fn check(&mut self, job: &Job, built: &Result<Built, String>) {
        let Some(a) = self.active.as_ref().filter(|a| a.released && job.lod == Lod::Medium) else { return };
        let (Some(f), Some(h)) = (self.family.as_deref(), self.handles.get(a.index)) else { return };
        let (types, inst) = drag::changed(f, &self.types, &self.inst, &h.param, a.value);
        if job.types == types && job.inst == inst {
            let verdict = built.as_ref().map(|_| ()).map_err(Clone::clone);
            if let Some(a) = self.active.as_mut() {
                a.checked = Some(verdict);
            }
        }
    }

    fn take_result(&mut self) {
        if let Some(done) = self.live.poll() {
            self.check(&done.job, &done.built);
            match done.built {
                Ok(b) => {
                    self.edges = edges(&b);
                    if done.handles.is_some() {
                        self.base = Some(b.clone());
                        self.base_edges = self.edges.clone();
                    }
                    self.shape = Some(b);
                    self.broken = None;
                }
                Err(e) => self.broken = Some(e),
            }
            if let Some(h) = done.handles {
                self.probed = true;
                self.handles = h;
            }
        }
    }

    /// On a body too small on screen for every arrow, the one shown: the pulled one, the one
    /// under a pointer that moved, the focused one, else the one nearest to the pointer.
    fn only(&mut self, ui: &egui::Ui, id: egui::Id, body: Rect, project: &Project<'_>) -> Option<usize> {
        if !body.is_positive() || body.width().max(body.height()) >= SMALL || self.handles.len() < 2 {
            return None;
        }
        let memory = ui.memory(|m| m.focused());
        let focus = self.handles.iter().position(|h| Some(id.with(("dim", &h.param))) == memory);
        let (pointer, pressed) = ui.input(|x| (x.pointer.latest_pos(), x.pointer.any_pressed()));
        // Tab moves the choice to the focus, the next move of the pointer takes it back
        if focus != self.last_focus {
            self.last_focus = focus;
            self.by_pointer = false;
        }
        if pressed || pointer != self.pointer_at {
            self.pointer_at = pointer;
            self.by_pointer = true;
        }
        if let Some(a) = &self.active {
            if !a.released {
                return Some(a.index);
            }
        }
        let end = |i: usize| pointer.zip(project(self.handles[i].moving)).map(|(p, q)| q.0 - p);
        let far = |i: &usize| end(*i).map_or(0.0, Vec2::length_sq);
        let nearest = |a: &usize, b: &usize| far(a).total_cmp(&far(b));
        let all = 0..self.handles.len();
        let under = all.clone().filter(|i| end(*i).is_some_and(|d| d.x.abs() <= TOUCH && d.y.abs() <= TOUCH)).min_by(nearest);
        under.filter(|_| self.by_pointer).or(self.active.as_ref().map(|a| a.index)).or(focus).or_else(|| all.min_by(nearest))
    }

    /// Draws the arrows and answers them; `Some` is the value to write.
    pub fn show(&mut self, ui: &mut egui::Ui, id: egui::Id, clip: Rect, project: &Project<'_>, units: Units) -> Option<(String, f64)> {
        self.take_result();
        if self.live.busy() {
            ui.ctx().request_repaint();
        }
        let step = drag::step_of(units == Units::Imperial);
        let length = |v: f64| format!("{} {}", format_length(v, units), unit_label(units));
        let painter = ui.painter_at(clip);
        let font = FontId::proportional(ddc_ui::theme::type_size::CAPTION);
        let out = self.commit();
        self.hits.clear();
        self.hidden.clear();
        self.focused = false;
        let mut drawn: Vec<Drawn> = vec![];
        let body = [&self.shape, &self.base].into_iter().flatten().map(|s| screen_box(s, project)).fold(Rect::NOTHING, Rect::union);
        let only: Option<usize> = { let _ = (Self::only, SMALL, id, body); None };
        for i in 0..self.handles.len() {
            let h = self.handles[i].clone();
            let mine = self.active.as_ref().filter(|a| a.index == i);
            let value = mine.map_or(h.value, |a| a.value);
            let mut tip = h.moving;
            let moved = (value - h.value) * h.speed;
            let unit = [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)][h.axis];
            tip = v3(tip.x + unit.x * moved, tip.y + unit.y * moved, tip.z + unit.z * moved);
            let (Some(a), Some(b)) = (project(h.fixed), project(tip)) else { continue };
            let (a, b) = (a.0, b.0);
            let hit = Rect::from_center_size(b, Vec2::splat(2.0 * TOUCH));
            // the one being pulled is answered wherever its end is, or it would never be let go
            if !clip.intersects(hit) && !self.active.as_ref().is_some_and(|a| a.index == i) {
                continue;
            }
            // too small for all: the others can still be reached with Tab
            if only.is_some_and(|o| o != i) {
                self.hidden.push(hit);
                let resp = ui.interact(hit, id.with(("dim", &h.param)), Sense::focusable_noninteractive());
                if resp.has_focus() {
                    self.focused = true;
                    ui.ctx().request_repaint();
                }
                continue;
            }
            self.hits.push(hit);
            let resp = ui.interact(hit, id.with(("dim", &h.param)), Sense::click_and_drag());
            // the pointer chose another arrow than the focused one: the keys go where the eye is
            if only == Some(i) && self.by_pointer && self.last_focus.is_some_and(|f| f != i) {
                resp.request_focus();
            }
            let resp = resp.on_hover_text(crate::tr("fe.drag.hint", &[("name", &h.param)]));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, format!("{} {}", h.param, length(value))));
            if resp.clicked() || resp.drag_started() {
                resp.request_focus();
            }
            // pixels of one metre along the axis
            let along = match (project(h.moving), project(v3(h.moving.x + unit.x, h.moving.y + unit.y, h.moving.z + unit.z))) {
                (Some(p), Some(q)) => q.0 - p.0,
                _ => Vec2::ZERO,
            };
            // a value still being built is not thrown away by grabbing another arrow
            let waiting = self.active.as_ref().filter(|a| a.released).map(|a| (a.index, a.value));
            // shown by this very press (a finger has no hover), so no drag of it was seen by egui
            let pressed = only.is_some() && self.active.is_none() && ui.input(|x| x.pointer.primary_pressed()) && ui.rect_contains_pointer(hit);
            let pulled = self.active.as_ref().is_some_and(|a| a.pointer && a.index == i && !a.released);
            if (pressed || resp.drag_started_by(egui::PointerButton::Primary) && !pulled) && waiting.is_none_or(|w| w.0 == i) {
                if pressed {
                    resp.request_focus();
                }
                self.refused = None;
                let from = ui.input(|x| x.pointer.press_origin()).unwrap_or(b);
                self.active = Some(Active { index: i, start: h.value, value: h.value, typed: String::new(), pointer: true, from, along, stop: None, released: false, moved: false, checked: None });
            }
            let focused = resp.has_focus();
            if focused {
                self.focused = true;
                // Esc returns the value and keeps the focus, also while pulling
                ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() }));
            }
            let waiting = self.active.as_ref().filter(|a| a.released && a.index == i).map(|a| a.value);
            if focused && (self.active.is_none() || waiting.is_some()) {
                let presses = ui.input_mut(|x| {
                    let up = x.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) + x.count_and_consume_key(Modifiers::NONE, Key::ArrowRight);
                    let down = x.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) + x.count_and_consume_key(Modifiers::NONE, Key::ArrowLeft);
                    up as f64 - down as f64
                });
                let typing = ui.input(|x| x.events.iter().any(|e| matches!(e, Event::Text(t) if t.starts_with(|c: char| c.is_ascii_digit()))));
                if waiting.is_none() && (presses != 0.0 || typing) {
                    self.refused = None;
                    self.active = Some(Active { index: i, start: h.value, value: h.value, typed: String::new(), pointer: false, from: b, along, stop: None, released: false, moved: false, checked: None });
                }
                if presses != 0.0 {
                    self.set(i, drag::snap(waiting.unwrap_or(h.value), step) + presses * step);
                    self.release();
                }
            }
            if self.active.as_ref().is_some_and(|a| a.index == i && a.released) {
                if ui.input_mut(|x| x.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.back();
                }
            } else if self.active.as_ref().is_some_and(|a| a.index == i) {
                let (enter, esc, text, erase) = ui.input_mut(|x| {
                    let mut text = String::new();
                    x.events.retain(|e| match e {
                        Event::Text(t) => {
                            text.push_str(t);
                            false
                        }
                        _ => true,
                    });
                    (
                        x.consume_key(Modifiers::NONE, Key::Enter),
                        x.consume_key(Modifiers::NONE, Key::Escape),
                        text,
                        x.count_and_consume_key(Modifiers::NONE, Key::Backspace),
                    )
                });
                let mut retyped = !text.is_empty() || erase > 0;
                let mut want = None;
                if let Some(act) = self.active.as_mut() {
                    act.typed.push_str(&text);
                    for _ in 0..erase {
                        act.typed.pop();
                    }
                    retyped &= act.pointer || !act.typed.is_empty();
                    if !act.typed.is_empty() {
                        // an exact number is taken as written, not snapped
                        want = parse_edit_length(&act.typed, units);
                    } else if act.pointer {
                        let k = act.along;
                        let metres = ui.input(|x| x.pointer.latest_pos()).filter(|_| k.length_sq() > 1.0).map(|p| (p - act.from).dot(k) / k.length_sq());
                        want = metres.map(|m| drag::snap(act.start + m as f64 / h.speed, step));
                        // until the pointer has really moved, the exact value stays
                        act.moved |= ui.input(|x| x.pointer.latest_pos()).is_some_and(|p| p.distance(act.from) > SLOP);
                        if !act.moved {
                            want = Some(act.start);
                        }
                    }
                }
                if let Some(v) = want {
                    self.set(i, v);
                } else if retyped {
                    ui.ctx().request_repaint();
                }
                let pointer = self.active.as_ref().is_some_and(|a| a.pointer);
                if esc {
                    self.back();
                } else if enter || (pointer && (resp.drag_stopped() || ui.input(|x| !x.pointer.primary_down()))) || (!pointer && resp.lost_focus()) {
                    self.release();
                }
            }
            let mine = self.active.as_ref().filter(|a| a.index == i);
            let hot = mine.is_some() || resp.hovered() || focused;
            let mut label = match mine {
                Some(a) if !a.typed.is_empty() => format!("{} {}|", h.param, a.typed),
                Some(a) => format!("{} {}", h.param, length(a.value)),
                None => format!("{} {}", h.param, length(h.value)),
            };
            if let Some(a) = mine {
                if let Some(shape) = &self.shape {
                    let volume = crate::unit_text::vol(shape.volume, crate::ui_is_ru(), units);
                    label = format!("{label}\n{volume} ({})", crate::tr("fe.drag.preview", &[]));
                }
                if let Some(s) = a.stop {
                    label = format!("{label}\n{}", crate::tr("fe.drag.stop", &[("name", &h.param), ("value", &length(s.bound))]));
                }
            }
            drawn.push(Drawn { name: h.param.clone(), a, b, label, hot, focused, active: mine.is_some() });
        }
        let kept = self.refused.as_ref().map(|(name, v, why)| (name.clone(), format!("{}\n{why}", crate::tr("fe.drag.kept", &[("name", name), ("value", &length(*v))]))));
        let pulled = self.active.as_ref().and_then(|a| self.handles.get(a.index)).map(|h| h.param.clone());
        let note = kept.or_else(|| self.broken.clone().map(|why| (pulled.unwrap_or_default(), why)));
        self.unplaced = paint_arrows(ui.ctx(), &painter, clip, body, drawn, note, font);
        if self.active.as_ref().is_some_and(|a| a.released) {
            ui.ctx().request_repaint();
        }
        out
    }
}

struct Drawn {
    name: String,
    a: Pos2,
    b: Pos2,
    label: String,
    hot: bool,
    focused: bool,
    active: bool,
}

/// The arrows with an outline that shows on any body, then labels and the note where they cover
/// no grip and not each other; the others fade while one is dragged. `note`: (parameter, text).
/// Returns the note when no free room was left for it.
fn paint_arrows(ctx: &egui::Context, painter: &egui::Painter, clip: Rect, body: Rect, mut drawn: Vec<Drawn>, note: Option<(String, String)>, font: FontId) -> Option<String> {
    let th = ddc_ui::theme::of(ctx);
    let paper = th.c("canvas.paper");
    let dragging = drawn.iter().any(|d| d.active);
    drawn.sort_by_key(|d| !d.hot);
    let fade = |d: &Drawn, c: Color32| if dragging && !d.active { c.gamma_multiply(0.4) } else { c };
    let col = |d: &Drawn| fade(d, if d.hot { th.c("accent") } else { th.c("text.primary") });
    let galleys: Vec<_> = drawn.iter().map(|d| painter.layout(d.label.clone(), font.clone(), col(d), 220.0)).collect();
    let at: Vec<_> = drawn.iter().zip(&galleys).map(|(d, g)| (d.b, d.b - d.a, g.size() + Vec2::splat(6.0))).collect();
    let lines: Vec<[Pos2; 2]> = drawn.iter().map(|d| [d.a, d.b]).collect();
    let grips: Vec<Rect> = drawn.iter().map(|d| Rect::from_center_size(d.b, Vec2::splat(if d.hot { 2.0 * TOUCH * 0.6 } else { 14.0 }))).collect();
    let places = place(&at, body, &lines, &grips, clip);
    let mut unplaced = None;
    let note = note.and_then(|(name, text)| {
        let beside = drawn.iter().find(|d| d.name == name).map_or((clip.left_top() + Vec2::new(16.0, 40.0), Vec2::new(1.0, 1.0)), |d| (d.b, d.b - d.a));
        let taken: Vec<Rect> = grips.iter().copied().chain(places.iter().copied().flatten()).collect();
        let width = (clip.width() - 16.0).clamp(40.0, 260.0);
        let whole = painter.layout(text.clone(), font.clone(), th.c("error"), width);
        // one line of it, where the whole has no room
        let mut job = egui::text::LayoutJob::simple(text.lines().next().unwrap_or_default().to_string(), font.clone(), th.c("error"), width);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        for galley in [whole, painter.layout_job(job)] {
            let at = [(beside.0, beside.1, galley.size() + Vec2::splat(6.0))];
            if let Some(r) = place(&at, body, &lines, &taken, clip).into_iter().flatten().next() {
                return Some((galley, r.min + Vec2::splat(3.0)));
            }
        }
        unplaced = Some(text);
        None
    });
    // every outline first, so that none cuts another arrow
    for d in &drawn {
        let halo = fade(d, paper);
        arrow(painter, d.a, d.b, Stroke::new(if d.hot { 6.0 } else { 4.5 }, halo));
        painter.circle_filled(d.b, if d.hot { 9.5 } else { 7.5 }, halo);
    }
    for d in &drawn {
        let c = col(d);
        arrow(painter, d.a, d.b, Stroke::new(if d.hot { 2.5 } else { 1.5 }, c));
        painter.circle_filled(d.b, if d.hot { 7.0 } else { 5.0 }, c);
        if d.focused {
            painter.circle_stroke(d.b, TOUCH * 0.6, Stroke::new(1.5, th.c("accent")));
        }
    }
    for (d, r) in drawn.iter().zip(&places) {
        let Some(r) = r else { continue };
        let near = r.clamp(d.b);
        if (near - d.b).length() > 9.0 {
            painter.line_segment([d.b, near], Stroke::new(0.75, col(d).gamma_multiply(0.6)));
        }
    }
    for ((d, galley), r) in drawn.iter().zip(galleys).zip(&places) {
        let Some(r) = *r else { continue };
        painter.rect_filled(r, 3.0, fade(d, paper));
        painter.galley(r.min + Vec2::splat(3.0), galley, col(d));
    }
    if let Some((galley, at)) = note {
        text_plate(painter, at, galley, th.c("error"), paper);
    }
    unplaced
}

fn text_plate(p: &egui::Painter, at: Pos2, galley: Arc<egui::Galley>, col: Color32, back: Color32) {
    p.rect_filled(Rect::from_min_size(at, galley.size()).expand(3.0), 3.0, back);
    p.galley(at, galley, col);
}

fn arrow(p: &egui::Painter, a: Pos2, b: Pos2, st: Stroke) {
    p.line_segment([a, b], st);
    let d = (b - a).normalized() * 9.0;
    let n = Vec2::new(-d.y, d.x) * 0.5;
    for (tip, dir) in [(a, d), (b, -d)] {
        p.line_segment([tip, tip + dir + n], st);
        p.line_segment([tip, tip + dir - n], st);
    }
}

const SMALL_DEMO: &str = "family Box\ncategory furniture\nparam Width length instance 200mm\nparam Height length instance 200mm\nextrude Body rect(-Width/2, 0mm, Width/2, 150mm) z(0mm, Height)\n";

const PLAIN: &str = "family Plain\ncategory furniture\nextrude Body rect(-300mm, 0mm, 300mm, 400mm) z(100mm, 800mm)\nextrude Leg rect(-300mm, 0mm, -250mm, 50mm) z(0mm, 100mm)\n";

const DEMO: &str = "family Cabinet\ncategory furniture\nparam Width length type 600mm\nparam Depth length type 400mm\nparam Height length instance 800mm\nlimit Width 300mm 1200mm\nextrude Body rect(-Width/2, 0mm, Width/2, Depth) z(100mm, Height)\nextrude LegA rect(-Width/2, 0mm, -Width/2 + 50mm, 50mm) z(0mm, 100mm)\nextrude LegB rect(Width/2 - 50mm, 0mm, Width/2, 50mm) z(0mm, 100mm)\ntype \"600\" Width=600mm\n";

/// `ui-shot` step `dim-demo`: `family` opens the demo family in 3D, `model` places it and selects
/// it, `small` places one that is small on screen, `hold family|model NAME MM` holds a drag.
pub fn demo(app: &mut crate::shell::EditorApp, arg: &str) -> Result<(), String> {
    let w: Vec<&str> = arg.split_whitespace().collect();
    match w.as_slice() {
        ["family"] => crate::family_editor::open_3d(DEMO),
        ["plain"] => crate::family_editor::open_3d(PLAIN),
        ["model"] => {
            let m = &mut app.ed.model;
            let family = m.load_family(DEMO).map_err(|e| e.to_string())?;
            let ctype = m.comp_types(family).map_err(|e| e.to_string())?.first().map(|t| t.0).ok_or("no type")?;
            let spec = ddc_model::CompSpec::at(app.ed.level, ctype, 0.0, 0.0);
            let id = m.add_component(&spec).map_err(|e| e.to_string())?;
            m.add_component(&ddc_model::CompSpec::at(app.ed.level, ctype, 2.0, 0.0)).map_err(|e| e.to_string())?;
            app.ed.revision += 1;
            app.ed.selection = vec![crate::editor::Sel::Comp(id)];
            Ok(())
        }
        // small on screen: the view is framed around two placed far apart
        ["small"] => {
            let m = &mut app.ed.model;
            let family = m.load_family(SMALL_DEMO).map_err(|e| e.to_string())?;
            let ctype = m.comp_types(family).map_err(|e| e.to_string())?.first().map(|t| t.0).ok_or("no type")?;
            let id = m.add_component(&ddc_model::CompSpec::at(app.ed.level, ctype, 0.0, 0.0)).map_err(|e| e.to_string())?;
            m.add_component(&ddc_model::CompSpec::at(app.ed.level, ctype, 4.0, 0.0)).map_err(|e| e.to_string())?;
            app.ed.revision += 1;
            app.ed.selection = vec![crate::editor::Sel::Comp(id)];
            Ok(())
        }
        ["hold", whose, name, mm] => {
            let v = ddc_model::parse_stored(mm).ok_or("not a number")? / 1000.0;
            match *whose {
                "family" => crate::family_editor::hold_3d(|d| d.hold(name, v)),
                _ => app.view.e3.comp_dims.dims.hold(name, v),
            }
        }
        _ => Err("dim-demo family|plain|model|hold family|model NAME MM".into()),
    }
}

#[cfg(test)]
#[path = "dim_drag_tests.rs"]
mod tests;
