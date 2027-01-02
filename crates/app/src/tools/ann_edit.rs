// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pointer editing of the annotations of a view that is not the live plan: a plan viewport on a
//! sheet and a saved view (tags and dimensions of its level), and the marks a saved section or
//! elevation derives itself (room tags, level marks, grid bubbles). One press, move and release is
//! one undo step; the picture comes from the model again, so what is on screen is what is saved.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use super::dims::{self, DimSel};
use super::tag_hand::{self, TagSel};
use crate::editor::{Editor, OpFn};
use crate::status::Severity;
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{DimGeom, ViewKey};
use egui::{Pos2, Stroke};
use std::sync::Arc;

/// Tags and dimensions of one level shown in a view of its own.
#[derive(Default)]
pub struct AnnEdit {
    pub tags: TagSel,
    pub dims: DimSel,
    pub menu: Option<(Pos2, V2)>,
    key: i64,
}

impl AnnEdit {
    /// A drag is going on.
    pub fn active(&self) -> bool {
        self.tags.drag.is_some() || self.dims.drag.is_some()
    }

    pub fn has_selection(&self) -> bool {
        !self.tags.ids.is_empty() || self.dims.id.is_some()
    }

    /// Takes `key` (the viewport or the view) at `level` and plan scale `scale` (1:n; 0 when the
    /// view is 1:1 in metres) as the one edited; another view starts with no selection.
    pub fn bind(&mut self, key: i64, level: i64, scale: f64) {
        if self.key != key || self.tags.level != Some(level) {
            *self = AnnEdit { key, ..Default::default() };
        }
        self.tags.level = Some(level);
        self.tags.scale = scale;
        self.dims.level = Some(level);
        self.dims.scale = Some(scale).filter(|s| *s > 0.0);
    }

    /// Tags and dimensions that are gone, or an element selected elsewhere, end the selection.
    pub fn sync(&mut self, ed: &Editor) {
        self.tags.sync(ed);
        self.dims.sync(ed);
    }

    pub fn press(&mut self, ed: &mut Editor, p: V2, r: f64, shift: bool) -> bool {
        if self.tags.press(ed, p, r, shift) {
            self.dims.id = None;
            return true;
        }
        if self.dims.press(ed, p, r, false) {
            self.tags.ids.clear();
            return true;
        }
        false
    }

    pub fn moved(&mut self, p: V2) {
        self.tags.moved(p);
        self.dims.moved(p);
    }

    pub fn release(&mut self, ed: &mut Editor) -> Result<(), String> {
        if self.tags.drag.is_some() {
            self.tags.release(ed).map(|_| ())
        } else {
            self.dims.release(ed).map(|_| ())
        }
    }

    /// A click without a drag selects a tag or a dimension, or lets the selection go.
    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64, shift: bool) -> bool {
        if self.tags.click(ed, p, r, shift) {
            self.dims.id = None;
            return true;
        }
        if shift {
            return self.dims.toggle(ed, p, r);
        }
        self.dims.click(ed, p, r, false)
    }

    /// Right click: selects what is under the pointer and asks for its menu.
    pub fn pick(&mut self, ed: &mut Editor, level: i64, at: Pos2, p: V2, r: f64) {
        if let Some(t) = self.tags.hit(ed, p, r) {
            if !self.tags.ids.contains(&t.id) {
                self.tags.ids = vec![t.id];
            }
            self.dims.id = None;
            ed.selection.clear();
            self.menu = Some((at, p));
        } else if let Some((id, _)) = dims::hit_in(ed, level, p, r, self.dims.scale) {
            if !self.dims.ids().contains(&id) {
                self.dims.pick(id);
            }
            self.tags.ids.clear();
            ed.selection.clear();
            self.menu = Some((at, p));
        }
    }

    /// The menu of the selection by the keyboard, at the selection; `to_s` gives screen points.
    pub fn open_by_key(&mut self, ui: &egui::Ui, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2) {
        if self.has_selection() && !self.active() && self.menu.is_none() && tag_hand::menu_key(ui) {
            self.menu = tag_hand::key_anchor(ed, &self.tags, &self.dims).map(|q| (to_s(q), q));
        }
    }

    /// Esc: the menu alone, else the drag, then the selection. True: something was let go.
    pub fn escape(&mut self) -> bool {
        if self.menu.take().is_some() {
            return true;
        }
        let (a, b) = (self.tags.escape(), self.dims.escape());
        a || b
    }

    /// Del: the selected tags or the selected dimension.
    pub fn delete(&mut self, ed: &mut Editor) -> Result<bool, String> {
        if self.tags.ids.is_empty() {
            self.dims.delete(ed)
        } else {
            self.tags.delete(ed)
        }
    }

    pub fn show_menu(&mut self, ui: &egui::Ui, ed: &mut Editor, r: f64) {
        tag_hand::menu(ui, ed, &mut self.tags, &mut self.dims, &mut self.menu, r);
    }

    /// The whole pointer path of a view whose model point under a screen point is `to_m`:
    /// press (at the place the button went down, not where the drag was noticed), move, release,
    /// click, right click, Del and Esc. True: the pointer is the annotations'.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        key: i64,
        level: i64,
        scale: f64,
        to_m: &dyn Fn(Pos2) -> V2,
        r: f64,
    ) -> bool {
        self.bind(key, level, scale);
        self.sync(ed);
        // Space + left drag is a pan: the press is the view's, not a tag's or a dimension's
        if !self.active() && crate::nav_scheme::key_nav(ui) && ui.input(|i| i.pointer.primary_down()) {
            return false;
        }
        let shift = ui.input(|i| i.modifiers.shift);
        let primary = egui::PointerButton::Primary;
        if resp.drag_started_by(primary) {
            let o = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some(o) = o {
                self.press(ed, to_m(o), r, shift);
            }
        }
        let mut took = self.active();
        if took {
            if let Some(h) = resp.hover_pos().or(resp.interact_pointer_pos()) {
                self.moved(to_m(h));
            }
            if resp.drag_stopped_by(primary) {
                if let Err(m) = self.release(ed) {
                    ed.say(Severity::Refusal, m);
                }
            }
        } else if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                took = self.click(ed, to_m(p), r, shift);
            }
        } else if resp.secondary_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.pick(ed, level, p, to_m(p), r);
                took = self.menu.is_some();
            }
        }
        if keys_free(ui) && (self.has_selection() || self.active()) {
            self.open_by_key(ui, ed, &|q| screen_of(to_m, q));
            if took_key(ui, egui::Key::Delete) {
                if let Err(m) = self.delete(ed) {
                    ed.say(Severity::Refusal, m);
                }
            } else if took_key(ui, egui::Key::Escape) {
                self.escape();
            }
        }
        self.show_menu(ui, ed, r);
        took
    }

    /// Selection frames and the picture of a drag in progress.
    pub fn draw(&self, ed: &Editor, p: &egui::Painter, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) {
        tag_hand::draw_selected(p, ed, &self.tags, to_s, t);
        let Some(a) = self.dims.current(ed) else { return };
        let on = ed.dims_at(a.spec.level, self.dims.scale).unwrap_or_default();
        for o in on.iter().filter(|o| self.dims.more.contains(&o.id)) {
            if let DimGeom::Linear(l) = &o.geom {
                let (s0, s1) = l.line(0.0);
                p.line_segment([to_s(s0), to_s(s1)], Stroke::new(2.0, t.ov().hover));
            }
        }
        for (_, g) in self.dims.dragged_along(ed, &a) {
            if let DimGeom::Linear(l) = g {
                let (s0, s1) = l.line(0.0);
                p.line_segment([to_s(s0), to_s(s1)], Stroke::new(2.0, t.ov().hover));
            }
        }
        let geom = dims::shown(&a, &self.dims);
        let DimGeom::Linear(l) = &geom else { return };
        let col = t.ov().hover;
        let (s0, s1) = l.line(0.0);
        p.line_segment([to_s(s0), to_s(s1)], Stroke::new(2.0, col));
        let Some((_, _, to)) = self.dims.drag else { return };
        // the dragged point or the text: the line above stays where it is
        let mark = match self.dims.end {
            Some(_) => Some(to),
            None => dims::label_of(&geom).filter(|_| self.dims.text),
        };
        if let Some(q) = mark {
            p.circle_stroke(to_s(q), 5.0, Stroke::new(1.5, col));
        }
    }
}

/// No text field and no window has the keyboard.
fn keys_free(ui: &egui::Ui) -> bool {
    crate::ui_kit::canvas_owns_keys(ui.ctx()) && !crate::shell::pane_focus::keys_taken(ui.ctx())
}

/// `key` was pressed; nobody after this sees it.
fn took_key(ui: &egui::Ui, key: egui::Key) -> bool {
    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key))
}

/// The screen point of model point `q` in a view that maps screen to model by `to_m`: a scale
/// per axis and a shift.
fn screen_of(to_m: &dyn Fn(Pos2) -> V2, q: V2) -> Pos2 {
    const SPAN: f32 = 1000.0;
    let (o, e) = (to_m(Pos2::ZERO), to_m(Pos2::new(SPAN, SPAN)));
    let part = |q: f64, o: f64, e: f64| ((q - o) / (e - o)) as f32 * SPAN;
    Pos2::new(part(q.x, o.x, e.x), part(q.y, o.y, e.y))
}

/// The marks of a saved section or elevation that can be placed by hand.
#[derive(Default)]
pub struct MarkSel {
    /// The selected mark (its key in `view_hand`).
    pub key: Option<String>,
    drag: Option<(String, V2, V2)>,
    pub menu: Option<Pos2>,
}

impl MarkSel {
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    /// The mark nearest to `p` within `r`.
    fn near(handles: &[(String, V2)], p: V2, r: f64) -> Option<String> {
        handles
            .iter()
            .map(|(k, q)| (k, (*q - p).len()))
            .filter(|(_, d)| *d <= r)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, _)| k.clone())
    }

    /// Press on a mark starts its drag. True: taken.
    pub fn press(&mut self, handles: &[(String, V2)], p: V2, r: f64) -> bool {
        match Self::near(handles, p, r) {
            Some(k) => {
                self.key = Some(k.clone());
                self.drag = Some((k, p, p));
                true
            }
            None => false,
        }
    }

    pub fn moved(&mut self, p: V2) {
        if let Some(d) = &mut self.drag {
            d.2 = p;
        }
    }

    /// Click: selects the mark under the pointer, or lets go. True: a mark was picked.
    pub fn click(&mut self, handles: &[(String, V2)], p: V2, r: f64) -> bool {
        self.drag = None;
        self.key = Self::near(handles, p, r);
        self.key.is_some()
    }

    fn run(ed: &mut Editor, view: ViewKey, items: Vec<(String, Option<(f64, f64)>)>) -> Result<bool, String> {
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = n.clone();
        let op = OpFn(Arc::new(move |m| {
            seen.store(m.set_view_hands(view, &items)?, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }));
        ed.run_op(op).map_err(|e| crate::tr("dims.err", &[("e", &e.in_words())]))?;
        Ok(n.load(std::sync::atomic::Ordering::Relaxed) > 0)
    }

    /// Release: the mark's new shift, from the one it had, as one undo step.
    pub fn release(&mut self, ed: &mut Editor, view: ViewKey) -> Result<bool, String> {
        let Some((k, from, to)) = self.drag.take() else {
            return Ok(false);
        };
        let d = to - from;
        if d.len() < 1e-9 {
            return Ok(false);
        }
        let now = ed.model.view_hands(view).ok().and_then(|h| h.get(&k).copied()).unwrap_or((0.0, 0.0));
        Self::run(ed, view, vec![(k, Some((now.0 + d.x, now.1 + d.y)))])
    }

    /// The selected mark back to the place the program chose.
    pub fn reset(&mut self, ed: &mut Editor, view: ViewKey) -> Result<bool, String> {
        let Some(k) = self.key.clone() else {
            return Ok(false);
        };
        Self::run(ed, view, vec![(k, None)])
    }

    /// Esc: the menu alone, else the drag, then the selection. True: something was let go.
    pub fn escape(&mut self) -> bool {
        self.menu.take().is_some() || self.drag.take().is_some() || self.key.take().is_some()
    }

    /// True when the selected mark has been moved by hand.
    pub fn moved_by_hand(&self, ed: &Editor, view: ViewKey) -> bool {
        self.key.as_ref().is_some_and(|k| ed.model.view_hands(view).is_ok_and(|h| h.contains_key(k)))
    }

    /// The whole pointer path for the marks of one view: press where the button went down, move,
    /// release, click, right click (menu) and Esc. True: the pointer is the marks'.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        view: ViewKey,
        handles: &[(String, V2)],
        to_m: &dyn Fn(Pos2) -> V2,
        r: f64,
    ) -> bool {
        let primary = egui::PointerButton::Primary;
        if !self.active() && crate::nav_scheme::key_nav(ui) && ui.input(|i| i.pointer.primary_down()) {
            return false;
        }
        if resp.drag_started_by(primary) {
            let o = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some(o) = o {
                self.press(handles, to_m(o), r);
            }
        }
        let mut took = self.active();
        if took {
            if let Some(h) = resp.hover_pos().or(resp.interact_pointer_pos()) {
                self.moved(to_m(h));
            }
            if resp.drag_stopped_by(primary) {
                if let Err(m) = self.release(ed, view) {
                    ed.say(Severity::Refusal, m);
                }
            }
        } else if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                took = self.click(handles, to_m(p), r);
            }
        } else if resp.secondary_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if self.click(handles, to_m(p), r) {
                    self.menu = Some(p);
                    took = true;
                }
            }
        }
        // a mark the drawing no longer has cannot stay selected
        if self.drag.is_none() && self.key.as_ref().is_some_and(|k| handles.iter().all(|h| h.0 != *k)) {
            self.key = None;
        }
        if keys_free(ui) && (self.key.is_some() || self.active()) {
            let at = handles.iter().find(|h| Some(&h.0) == self.key.as_ref()).map(|h| h.1);
            if let (Some(q), false, None) = (at, self.active(), self.menu) {
                if tag_hand::menu_key(ui) {
                    self.menu = Some(screen_of(to_m, q));
                }
            }
            if took_key(ui, egui::Key::Escape) {
                self.escape();
            }
        }
        self.show_menu(ui, ed, view);
        took
    }

    /// The right-click menu of the selected mark: back to the automatic place.
    fn show_menu(&mut self, ui: &egui::Ui, ed: &mut Editor, view: ViewKey) {
        use ddc_ui::widgets::{menu_item, MenuTone};
        let Some(pos) = self.menu else { return };
        let th = ddc_ui::theme::of(ui.ctx());
        let ok = self.moved_by_hand(ed, view);
        let mut act = false;
        let area = egui::Area::new(egui::Id::new("annot.mark_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(220.0);
                    let resp = menu_item(ui, &th, &crate::tr("annot.menu.mark_reset", &[]), "", MenuTone::Normal, ok);
                    let resp = if ok { resp } else { resp.why_hover(crate::tr("annot.menu.no_mark_shift", &[])) };
                    if ok {
                        tag_hand::focus_row(ui, &resp);
                    }
                    act = ok && resp.clicked();
                });
            });
        let outside = ui.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer();
        if act {
            if let Err(m) = self.reset(ed, view) {
                ed.say(Severity::Refusal, m);
            }
        }
        if act || outside || took_key(ui, egui::Key::Escape) {
            self.menu = None;
        }
    }

    /// The selected mark, and the ghost of one being dragged.
    pub fn draw(&self, p: &egui::Painter, handles: &[(String, V2)], to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) {
        let col = t.ov().hover;
        for (k, q) in handles {
            if self.key.as_ref() == Some(k) {
                let at = match &self.drag {
                    Some((dk, from, to)) if dk == k => *q + (*to - *from),
                    _ => *q,
                };
                p.circle_stroke(to_s(at), 8.0, Stroke::new(1.5, col));
            }
        }
    }
}

/// The marks of a drawing as (key, place) pairs.
pub fn mark_handles(prims: &[ddc_model::ViewPrim]) -> Vec<(String, V2)> {
    prims
        .iter()
        .flat_map(ddc_model::view_handles)
        .map(|(k, q)| (k, v2(q.0, q.1)))
        .collect()
}

#[cfg(test)]
#[path = "ann_edit_tests.rs"]
pub(crate) mod tests;
