// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A view's crop region on a plan or section canvas: the view is drawn only inside it, its frame shows and an
//! edge or a corner dragged in select mode moves it. Release writes `Model::set_view_crop`, the
//! command view properties and the assistant use, as one undo step.

use crate::editor::Editor;
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_ui::px;
use ddc_model::drawq::MIN_CROP;
use ddc_model::ViewKey;
use egui::{Pos2, Rect};

/// Edge grab distance in points.
const GRAB: f32 = 6.0;
const LEFT: u8 = 1;
const BOTTOM: u8 = 2;
const RIGHT: u8 = 4;
const TOP: u8 = 8;

#[derive(Default)]
pub struct CropUi {
    /// The edges held and the region as dragged so far.
    drag: Option<(u8, [f64; 4])>,
    /// `Editor::cache_key` and view the stored region was read under.
    cache: Option<((u64, u64), ViewKey, Option<[f64; 4]>)>,
}

/// The region in screen points, `to_s` mapping model to screen (y up becomes y down).
pub fn screen(c: [f64; 4], to_s: &impl Fn(V2) -> Pos2) -> Rect {
    Rect::from_two_pos(to_s(v2(c[0], c[1])), to_s(v2(c[2], c[3])))
}

/// The edges of `r` within the grab distance of `p`; 0 when none.
pub fn edges_at(r: Rect, p: Pos2) -> u8 {
    let near = |a: f32, b: f32| (a - b).abs() <= GRAB;
    let inside_x = p.x >= r.left() - GRAB && p.x <= r.right() + GRAB;
    let inside_y = p.y >= r.top() - GRAB && p.y <= r.bottom() + GRAB;
    let mut e = 0;
    if inside_y && near(p.x, r.left()) {
        e |= LEFT;
    } else if inside_y && near(p.x, r.right()) {
        e |= RIGHT;
    }
    // screen y grows down: the region's top (larger model y) is the rect's top
    if inside_x && near(p.y, r.bottom()) {
        e |= BOTTOM;
    } else if inside_x && near(p.y, r.top()) {
        e |= TOP;
    }
    e
}

/// `c` with the held edges moved to the model point `w`, never smaller than `MIN_CROP` a side.
pub fn moved(c: [f64; 4], edges: u8, w: V2) -> [f64; 4] {
    let mut c = c;
    if edges & LEFT != 0 {
        c[0] = w.x.min(c[2] - MIN_CROP);
    }
    if edges & RIGHT != 0 {
        c[2] = w.x.max(c[0] + MIN_CROP);
    }
    if edges & BOTTOM != 0 {
        c[1] = w.y.min(c[3] - MIN_CROP);
    }
    if edges & TOP != 0 {
        c[3] = w.y.max(c[1] + MIN_CROP);
    }
    c
}

impl CropUi {
    /// An edge is held: the canvas does not pan with this drag.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The region shown now: the one being dragged, else the stored one of view `v`.
    pub fn crop(&mut self, ed: &Editor, v: ViewKey) -> Option<[f64; 4]> {
        if let Some((_, c)) = self.drag {
            return Some(c);
        }
        let key = ed.cache_key();
        match self.cache {
            Some((k, w, c)) if k == key && w == v => c,
            _ => {
                let c = ed.model.view_crop(v).unwrap_or(None);
                self.cache = Some((key, v, c));
                c
            }
        }
    }

    /// Press, drag and release on the frame's edges; true while it holds the pointer.
    pub fn input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        v: ViewKey,
        to_s: &impl Fn(V2) -> Pos2,
        to_w: &impl Fn(Pos2) -> V2,
    ) -> bool {
        let free = !ed.tool_armed() && !ed.opening_mode;
        let Some(c) = self.crop(ed, v) else {
            self.drag = None;
            return false;
        };
        let r = screen(c, to_s);
        let primary = egui::PointerButton::Primary;
        if self.drag.is_none() {
            let hot = resp.hover_pos().filter(|_| free).map_or(0, |p| edges_at(r, p));
            if hot != 0 {
                ui.ctx().set_cursor_icon(cursor(hot));
            }
            let at = crate::plan_view::drag_origin(resp).filter(|_| free).map_or(0, |p| edges_at(r, p));
            if at != 0 && resp.drag_started_by(primary) {
                self.drag = Some((at, c));
            }
        }
        let Some((edges, held)) = self.drag else {
            return false;
        };
        ui.ctx().set_cursor_icon(cursor(edges));
        if let Some(p) = resp.interact_pointer_pos() {
            self.drag = Some((edges, moved(held, edges, to_w(p))));
        }
        if resp.drag_stopped_by(primary) || !ui.input(|i| i.pointer.primary_down()) {
            let (_, done) = self.drag.take().unwrap_or((edges, held));
            if Some(done) != ed.model.view_crop(v).unwrap_or(None) {
                crate::view_gfx_ui::run(ed, move |m| m.set_view_crop(v, Some(done)));
            }
        }
        true
    }

    /// The frame and its edge handles, on the unclipped painter.
    pub fn paint(&self, painter: &egui::Painter, r: Rect, t: &Tokens) {
        let col = t.accent;
        let ppp = painter.ctx().pixels_per_point();
        let s = px::stroke(ppp, col);
        for (a, b) in [
            (r.left_top(), r.right_top()),
            (r.right_top(), r.right_bottom()),
            (r.right_bottom(), r.left_bottom()),
            (r.left_bottom(), r.left_top()),
        ] {
            painter.extend(egui::Shape::dashed_line(&[a, b], s, 6.0, 4.0));
        }
        for p in [r.left_center(), r.right_center(), r.center_top(), r.center_bottom()] {
            painter.rect_filled(Rect::from_center_size(p, egui::vec2(7.0, 7.0)), 1.0, col);
        }
        if self.drag.is_some() {
            painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5, col), egui::StrokeKind::Middle);
        }
    }
}

fn cursor(edges: u8) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    match edges {
        x if x == LEFT | TOP || x == RIGHT | BOTTOM => C::ResizeNwSe,
        x if x == LEFT | BOTTOM || x == RIGHT | TOP => C::ResizeNeSw,
        LEFT | RIGHT => C::ResizeHorizontal,
        _ => C::ResizeVertical,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_or_corner_is_grabbed_near_the_frame_and_moves_without_inverting() {
        let r = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(300.0, 200.0));
        assert_eq!(edges_at(r, Pos2::new(103.0, 150.0)), LEFT);
        assert_eq!(edges_at(r, Pos2::new(200.0, 198.0)), BOTTOM);
        assert_eq!(edges_at(r, Pos2::new(299.0, 101.0)), RIGHT | TOP);
        assert_eq!(edges_at(r, Pos2::new(200.0, 150.0)), 0, "inside is not an edge");
        assert_eq!(edges_at(r, Pos2::new(103.0, 260.0)), 0, "beyond the edge's span");
        let c = [0.0, 0.0, 10.0, 8.0];
        assert_eq!(moved(c, LEFT, v2(2.0, 99.0)), [2.0, 0.0, 10.0, 8.0]);
        assert_eq!(moved(c, RIGHT | TOP, v2(12.0, 9.0)), [0.0, 0.0, 12.0, 9.0]);
        assert_eq!(moved(c, LEFT, v2(30.0, 0.0)), [10.0 - MIN_CROP, 0.0, 10.0, 8.0], "never inverted");
    }
}
