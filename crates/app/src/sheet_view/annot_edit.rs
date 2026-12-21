// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags and dimensions of a plan viewport, edited on the sheet: in the active viewport the
//! pointer works as in the plan (press and drag a tag head or an elbow grip, drag the value
//! text or the line of a dimension, Shift adds, right click opens the menu). The sheet point is
//! taken back to the model of the viewport's level, so the edit is the one the plan makes and
//! is one undo step; the sheet is composed again from the model.

use super::io;
use crate::editor::Editor;
use crate::modify_tools::dims::{self, DimSel};
use crate::modify_tools::tag_hand::{self, TagSel};
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{DimGeom, ViewRef, ViewportDef};
use egui::{Pos2, Stroke};

#[derive(Default)]
pub(super) struct SheetAnn {
    pub tags: TagSel,
    pub dims: DimSel,
    pub menu: Option<(Pos2, V2)>,
    vp: i64,
}

/// The level of a plan viewport; other views have no level annotations.
pub(super) fn level_of(def: &ViewportDef) -> Option<i64> {
    match def.view {
        ViewRef::Plan { level, .. } => Some(level),
        _ => None,
    }
}

pub(super) fn model_at(pl: &io::Placed, def: &ViewportDef, s: [f64; 2]) -> V2 {
    v2(
        pl.model_c[0] + (s[0] - def.center.0) * pl.scale / 1000.0,
        pl.model_c[1] + (s[1] - def.center.1) * pl.scale / 1000.0,
    )
}

fn sheet_at(pl: &io::Placed, def: &ViewportDef, q: V2) -> [f64; 2] {
    [
        def.center.0 + (q.x - pl.model_c[0]) * 1000.0 / pl.scale,
        def.center.1 + (q.y - pl.model_c[1]) * 1000.0 / pl.scale,
    ]
}

impl SheetAnn {
    /// A drag of an annotation is going on.
    pub fn active(&self) -> bool {
        self.tags.drag.is_some() || self.dims.drag.is_some()
    }

    /// Takes the viewport `vp` as the one edited: another viewport starts with no selection.
    fn bind(&mut self, vp: i64, pl: &io::Placed, def: &ViewportDef) -> Option<i64> {
        let level = level_of(def)?;
        if self.vp != vp || self.tags.level != Some(level) {
            *self = SheetAnn { vp, ..Default::default() };
        }
        self.tags.level = Some(level);
        self.tags.scale = pl.scale;
        self.dims.level = Some(level);
        Some(level)
    }

    /// Pick margin: 8 screen pixels (`k` pixels to the mm of the sheet), in m of the model.
    fn margin(pl: &io::Placed, k: f32) -> f64 {
        8.0 / f64::from(k.max(1e-3)) * pl.scale / 1000.0
    }

    /// Press at sheet point `s` (mm). True: it is an annotation's.
    pub fn press(&mut self, ed: &mut Editor, vp: i64, pl: &io::Placed, def: &ViewportDef, s: [f64; 2], k: f32, shift: bool) -> bool {
        if self.bind(vp, pl, def).is_none() {
            return false;
        }
        let (p, r) = (model_at(pl, def, s), Self::margin(pl, k));
        if self.tags.press(ed, p, r, shift) {
            self.dims.id = None;
            return true;
        }
        self.dims.press(ed, p, r, false) && {
            self.tags.ids.clear();
            true
        }
    }

    pub fn moved(&mut self, pl: &io::Placed, def: &ViewportDef, s: [f64; 2]) {
        let p = model_at(pl, def, s);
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

    /// Click without a drag: selects a tag or a dimension, or clears the selection.
    pub fn click(&mut self, ed: &mut Editor, vp: i64, pl: &io::Placed, def: &ViewportDef, s: [f64; 2], k: f32, shift: bool) -> bool {
        if self.bind(vp, pl, def).is_none() {
            return false;
        }
        let (p, r) = (model_at(pl, def, s), Self::margin(pl, k));
        if self.tags.click(ed, p, r, shift) {
            self.dims.id = None;
            return true;
        }
        self.dims.click(ed, p, r, false)
    }

    /// Right click: selects what is under the pointer and asks for its menu.
    pub fn pick(&mut self, ed: &mut Editor, vp: i64, pl: &io::Placed, def: &ViewportDef, at: Pos2, s: [f64; 2], k: f32) {
        if self.bind(vp, pl, def).is_none() {
            return;
        }
        let (p, r) = (model_at(pl, def, s), Self::margin(pl, k));
        if let Some(t) = self.tags.hit(ed, p, r) {
            if !self.tags.ids.contains(&t.id) {
                self.tags.ids = vec![t.id];
            }
            self.dims.id = None;
            self.menu = Some((at, p));
        } else if let Some((id, _)) = dims::hit_in(ed, level_of(def).unwrap_or(ed.level), p, r) {
            self.dims.id = Some(id);
            self.tags.ids.clear();
            self.menu = Some((at, p));
        }
    }

    pub fn escape(&mut self) -> bool {
        let (a, b) = (self.tags.escape(), self.dims.escape());
        self.menu = None;
        a || b
    }

    /// Del: removes the selected tags or the selected dimension.
    pub fn delete(&mut self, ed: &mut Editor) -> Result<bool, String> {
        if self.tags.ids.is_empty() {
            self.dims.delete(ed)
        } else {
            self.tags.delete(ed)
        }
    }

    pub fn has_selection(&self) -> bool {
        !self.tags.ids.is_empty() || self.dims.id.is_some()
    }

    /// The menu of the selected annotation.
    pub fn show_menu(&mut self, ui: &egui::Ui, ed: &mut Editor, pl: &io::Placed, k: f32) {
        let r = Self::margin(pl, k);
        tag_hand::menu(ui, ed, &mut self.tags, &mut self.dims, &mut self.menu, r);
    }

    /// Selection frames and the picture of a drag in progress, over the sheet.
    pub fn draw(&self, ed: &Editor, p: &egui::Painter, pl: &io::Placed, def: &ViewportDef, to_s: &dyn Fn([f64; 2]) -> Pos2, t: &Tokens) {
        let model_s = |q: V2| to_s(sheet_at(pl, def, q));
        tag_hand::draw_selected(p, ed, &self.tags, &model_s, t);
        let Some(a) = self.dims.current(ed) else { return };
        let DimGeom::Linear(l) = a.geom else { return };
        let col = t.ov().hover;
        let shown = match self.dims.drag {
            Some((_, _, to)) if self.dims.text => {
                p.circle_stroke(model_s(to), 5.0, Stroke::new(1.5, col));
                return;
            }
            Some((_, from, to)) => match dims::dragged(&a, from, to) {
                Some((DimGeom::Linear(m), _)) => m,
                _ => l,
            },
            None => l,
        };
        let (s0, s1) = shown.line(0.0);
        p.line_segment([model_s(s0), model_s(s1)], Stroke::new(2.0, col));
    }
}
