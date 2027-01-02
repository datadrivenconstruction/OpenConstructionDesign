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
    /// The view and open dependent view of the drag, the edges held and the region so far.
    drag: Option<((ViewKey, Option<i64>), u8, [f64; 4])>,
    /// The drag was given up with the button still down: the rest of it moves nothing.
    given_up: bool,
    /// `Editor::cache_key`, open dependent view and view the stored region was read under.
    cache: Option<((u64, u64), Option<i64>, ViewKey, Option<[f64; 4]>)>,
    /// The annotation crop, mm on paper, read under the same key.
    past: Option<((u64, u64), ViewKey, f64)>,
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
        self.drag.is_some() || self.given_up
    }

    /// The region shown now: the one being dragged, else the stored one of view `v`.
    pub fn crop(&mut self, ed: &Editor, v: ViewKey) -> Option<[f64; 4]> {
        let (key, dep) = (ed.cache_key(), crate::dependent_ui::active_id(ed));
        if let Some((_, _, c)) = self.drag.filter(|d| d.0 == (v, dep)) {
            return Some(c);
        }
        match self.cache {
            Some((k, d, w, c)) if k == key && d == dep && w == v => c,
            _ => {
                let c = crate::dependent_ui::crop(ed, v);
                self.cache = Some((key, dep, v, c));
                c
            }
        }
    }

    /// Where the annotations of view `v` end: the region `r` on screen grown by the annotation crop
    /// at the view's scale, as on the sheet. `px_per_m` is the zoom.
    pub fn annotation_rect(&mut self, ed: &Editor, v: ViewKey, r: Rect, px_per_m: f64) -> Rect {
        let key = ed.cache_key();
        let mm = match self.past {
            Some((k, w, mm)) if k == key && w == v => mm,
            _ => {
                let mm = ed.model.annotation_crop(v).ok().flatten().unwrap_or(0.0);
                self.past = Some((key, v, mm));
                mm
            }
        };
        let anno = match v {
            ViewKey::Plan(l) => ddc_model::AnnoView::Plan(l),
            ViewKey::Section(id) => ddc_model::AnnoView::Section(id),
            ViewKey::ThreeD => return r,
        };
        let denom = ed.model.anno_scale(anno).unwrap_or(100.0);
        r.expand((mm * denom / 1000.0 * px_per_m) as f32)
    }

    /// Press, drag and release on the frame's edges; true while it holds the pointer. Esc, or another
    /// view under the held button, gives the drag up.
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
        let on = (v, crate::dependent_ui::active_id(ed));
        if let Some(d) = self.drag {
            let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if esc || d.0 != on {
                self.drag = None;
                self.given_up = true;
            }
        }
        if self.given_up {
            self.given_up = ui.input(|i| i.pointer.primary_down());
            return true;
        }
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
                self.drag = Some((on, at, c));
            }
        }
        let Some((_, edges, held)) = self.drag else {
            return false;
        };
        ui.ctx().set_cursor_icon(cursor(edges));
        if let Some(p) = resp.interact_pointer_pos() {
            self.drag = Some((on, edges, moved(held, edges, to_w(p))));
        }
        if resp.drag_stopped_by(primary) || !ui.input(|i| i.pointer.primary_down()) {
            let done = self.drag.take().map_or(held, |d| d.2);
            if Some(done) != crate::dependent_ui::crop(ed, v) {
                crate::dependent_ui::set_crop(ed, v, Some(done));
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
    fn annotations_end_where_they_do_on_the_sheet() {
        let mut ed = Editor::new_in_memory().unwrap();
        let v = ViewKey::Plan(ed.level);
        let r = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(300.0, 200.0));
        assert_eq!(CropUi::default().annotation_rect(&ed, v, r, 40.0), r, "off: at the region");
        ed.model.set_annotation_crop(v, Some(10.0)).unwrap();
        ed.model.set_anno_scale(ddc_model::AnnoView::Plan(ed.level), 50.0).unwrap();
        // 10 mm at 1:50 are 0.5 m, 20 px at 40 px a metre
        assert_eq!(CropUi::default().annotation_rect(&ed, v, r, 40.0), r.expand(20.0));
    }

    /// One frame of a canvas of 10 px a metre, y up from 200 px.
    fn frame(c: &mut CropUi, ed: &mut Editor, ctx: &egui::Context, events: Vec<egui::Event>) -> bool {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
        let raw = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
        let mut took = false;
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                let v = ViewKey::Plan(ed.level);
                let to_s = |p: V2| Pos2::new(p.x as f32 * 10.0, 200.0 - p.y as f32 * 10.0);
                let to_w = |p: Pos2| v2(p.x as f64 / 10.0, (200.0 - p.y as f64) / 10.0);
                took = c.input(ui, &resp, ed, v, &to_s, &to_w);
            });
        });
        took
    }

    #[test]
    fn esc_or_another_view_gives_up_the_drag_of_an_edge() {
        // in Select: an armed tool keeps the press to itself
        let mut ed = Editor::new_as_app().unwrap();
        let (l1, l2) = (ed.level, ed.model.add_level("Upper", 3.0).unwrap());
        let (r1, r2) = ([2.0, 2.0, 10.0, 8.0], [1.0, 1.0, 20.0, 9.0]);
        ed.model.set_view_crop(ViewKey::Plan(l1), Some(r1)).unwrap();
        ed.model.set_view_crop(ViewKey::Plan(l2), Some(r2)).unwrap();
        let ctx = egui::Context::default();
        let mut c = CropUi::default();
        let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        // the right edge at x = 10 m, half way up
        let (p, mid, q) = (Pos2::new(100.0, 150.0), Pos2::new(130.0, 150.0), Pos2::new(150.0, 150.0));
        for change_view in [false, true] {
            ed.level = l1;
            for e in [vec![], vec![egui::Event::PointerMoved(p)], vec![btn(p, true)], vec![egui::Event::PointerMoved(mid)]] {
                frame(&mut c, &mut ed, &ctx, e);
            }
            assert!(c.drag.is_some(), "the edge is held");
            let steps = ed.undo_len();
            if change_view {
                ed.level = l2;
                assert!(frame(&mut c, &mut ed, &ctx, vec![]));
            } else {
                assert!(frame(&mut c, &mut ed, &ctx, vec![esc.clone()]));
            }
            assert!(c.drag.is_none() && c.dragging(), "the rest of the drag stays with the region");
            assert!(frame(&mut c, &mut ed, &ctx, vec![egui::Event::PointerMoved(q)]));
            frame(&mut c, &mut ed, &ctx, vec![btn(q, false)]);
            assert!(!c.dragging());
            assert_eq!(ed.model.view_crop(ViewKey::Plan(l1)).unwrap(), Some(r1));
            assert_eq!(ed.model.view_crop(ViewKey::Plan(l2)).unwrap(), Some(r2));
            assert_eq!(ed.undo_len(), steps);
        }
        // the next drag works again
        ed.level = l1;
        for e in [vec![], vec![egui::Event::PointerMoved(p)], vec![btn(p, true)], vec![egui::Event::PointerMoved(q)], vec![btn(q, false)]] {
            frame(&mut c, &mut ed, &ctx, e);
        }
        assert_eq!(ed.model.view_crop(ViewKey::Plan(l1)).unwrap().map(|r| r[2]), Some(15.0));
    }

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
