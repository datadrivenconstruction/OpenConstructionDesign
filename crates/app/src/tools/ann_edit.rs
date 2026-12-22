// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pointer editing of the annotations of a view that is not the live plan: a plan viewport on a
//! sheet and a saved view (tags and dimensions of its level), and the marks a saved section or
//! elevation derives itself (room tags, level marks, grid bubbles). One press, move and release is
//! one undo step; the picture comes from the model again, so what is on screen is what is saved.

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
        self.dims.click(ed, p, r, false)
    }

    /// Right click: selects what is under the pointer and asks for its menu.
    pub fn pick(&mut self, ed: &mut Editor, level: i64, at: Pos2, p: V2, r: f64) {
        if let Some(t) = self.tags.hit(ed, p, r) {
            if !self.tags.ids.contains(&t.id) {
                self.tags.ids = vec![t.id];
            }
            self.dims.id = None;
            self.menu = Some((at, p));
        } else if let Some((id, _)) = dims::hit_in(ed, level, p, r) {
            self.dims.id = Some(id);
            self.tags.ids.clear();
            self.menu = Some((at, p));
        }
    }

    /// Esc: the drag, the menu, then the selection. True: something was let go.
    pub fn escape(&mut self) -> bool {
        let menu = self.menu.take().is_some();
        let (a, b) = (self.tags.escape(), self.dims.escape());
        menu || a || b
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
        if !ui.ctx().wants_keyboard_input() && self.has_selection() {
            if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
                if let Err(m) = self.delete(ed) {
                    ed.say(Severity::Refusal, m);
                }
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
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
        let DimGeom::Linear(l) = a.geom else { return };
        let col = t.ov().hover;
        let shown = match self.dims.drag {
            Some((_, _, to)) if self.dims.text => {
                p.circle_stroke(to_s(to), 5.0, Stroke::new(1.5, col));
                return;
            }
            Some((_, from, to)) => match dims::dragged(&a, from, to) {
                Some((DimGeom::Linear(m), _)) => m,
                _ => l,
            },
            None => l,
        };
        let (s0, s1) = shown.line(0.0);
        p.line_segment([to_s(s0), to_s(s1)], Stroke::new(2.0, col));
    }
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
        ed.run_op(op).map_err(|e| crate::tr("dims.err", &[("e", &e.to_string())]))?;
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

    /// Esc: the drag first, then the selection. True: something was let go.
    pub fn escape(&mut self) -> bool {
        let menu = self.menu.take().is_some();
        self.drag.take().is_some() || self.key.take().is_some() || menu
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
        if !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.escape();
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
                    let resp = if ok { resp } else { resp.on_disabled_hover_text(crate::tr("annot.menu.no_mark_shift", &[])) };
                    act = ok && resp.clicked();
                });
            });
        let outside = ui.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer();
        if act {
            if let Err(m) = self.reset(ed, view) {
                ed.say(Severity::Refusal, m);
            }
        }
        if act || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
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
