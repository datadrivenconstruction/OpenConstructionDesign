// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags in Select mode: a press on a tag selects it and drags its head (a leader appears when
//! the head leaves its element), a press on the elbow grip of a selected tag bends the leader,
//! Shift adds to the selection and the selected tags move together. Reset, align and delete work
//! on the selection, each as one undo step. Placement made here is kept by a rebuilt drawing set.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use crate::editor::{Editor, OpFn};
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{Tag, TagAlign};
use egui::{Pos2, Stroke};
use std::sync::Arc;


/// What the pointer is dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TagDrag {
    /// The selected heads follow the pointer: press point, current point.
    Heads(V2, V2),
    /// The elbow of one tag: tag id, press point, current point.
    Elbow(i64, V2, V2),
    /// An untagged room's automatic label: room, press point, current point, label centre. The
    /// drop makes it a room tag placed by hand, which can be sent back like any tag.
    Label(i64, V2, V2, V2),
}

/// Selected tags of the plan and their drag.
#[derive(Clone, Debug, Default)]
pub struct TagSel {
    pub ids: Vec<i64>,
    pub drag: Option<TagDrag>,
    /// The level whose tags these are; None: the level of the editor (a sheet viewport sets
    /// the level of its plan).
    pub level: Option<i64>,
    /// Plan scale of a sheet viewport (1:n, n); 0 for the plan itself. Tags keep their paper
    /// size, so on a sheet their extent in the model grows with n.
    pub scale: f64,
    /// The tags of a saved section on its drawing: they belong to no level.
    pub own: Option<Vec<Tag>>,
}

/// The grip that bends the leader of `t`: its elbow, or the middle of the leader before it is
/// bent. None: the head holds its host, so there is no leader.
pub fn elbow_grip(t: &Tag) -> Option<V2> {
    let (a, h) = (v2(t.anchor.0, t.anchor.1), v2(t.head.0, t.head.1));
    let (w, hh) = ddc_model::tag_size(t.cat, &t.text);
    if !t.spec.leader || ((a.x - h.x).abs() <= w / 2.0 && (a.y - h.y).abs() <= hh / 2.0) {
        return None;
    }
    Some(t.elbow.map_or((a + h) * 0.5, |e| v2(e.0, e.1)))
}

fn run(ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<usize, ddc_model::Error> + Send + Sync + 'static) -> Result<bool, String> {
    let n = std::sync::atomic::AtomicUsize::new(0);
    let n = Arc::new(n);
    let seen = n.clone();
    let op = OpFn(Arc::new(move |m| {
        seen.store(f(m)?, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }));
    ed.run_op(op).map_err(|e| crate::tr("dims.err", &[("e", &e.in_words())]))?;
    Ok(n.load(std::sync::atomic::Ordering::Relaxed) > 0)
}

impl TagSel {
    /// An element selection made elsewhere replaces the tag selection; vanished tags leave it.
    pub fn sync(&mut self, ed: &Editor) {
        if self.drag.is_none() {
            if !ed.selection.is_empty() {
                self.ids.clear();
            }
            if let Some(own) = &self.own {
                self.ids.retain(|id| own.iter().any(|t| t.id == *id));
                return;
            }
            match self.other_level(ed) {
                Some(l) => match ed.tags_on(l) {
                    Ok(ts) => self.ids.retain(|id| ts.iter().any(|t| t.id == *id)),
                    Err(_) => self.ids.clear(),
                },
                None => self.ids.retain(|id| ed.tags.iter().any(|t| t.id == *id)),
            }
        }
    }

    fn other_level(&self, ed: &Editor) -> Option<i64> {
        self.level.filter(|l| *l != ed.level)
    }

    pub(super) fn tag(&self, ed: &Editor, id: i64) -> Option<Tag> {
        if let Some(own) = &self.own {
            return own.iter().find(|t| t.id == id).cloned();
        }
        match self.other_level(ed) {
            Some(l) => ed.tags_on(l).ok()?.iter().find(|t| t.id == id).cloned(),
            None => ed.tags.iter().find(|t| t.id == id).cloned(),
        }
    }

    /// The tag under `p` (pick margin `r`, m).
    pub fn hit(&self, ed: &Editor, p: V2, r: f64) -> Option<Tag> {
        let k = if self.scale > 0.0 { self.scale / 100.0 } else { 1.0 };
        let near = |t: &Tag| super::tags::on_head(t, k, p, r * 0.5);
        if let Some(own) = &self.own {
            return own.iter().find(|t| near(t)).cloned();
        }
        match self.other_level(ed) {
            Some(l) => ed.tags_on(l).ok()?.iter().find(|t| near(t)).cloned(),
            None => ed.tags.iter().find(|t| near(t)).cloned(),
        }
    }

    /// Plan click: selects the tag under the pointer (Shift toggles). True: the click was taken.
    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64, shift: bool) -> bool {
        self.drag = None;
        match self.hit(ed, p, r) {
            Some(t) => {
                if shift {
                    match self.ids.iter().position(|i| *i == t.id) {
                        Some(k) => {
                            self.ids.remove(k);
                        }
                        None => self.ids.push(t.id),
                    }
                } else {
                    self.ids = vec![t.id];
                }
                ed.selection.clear();
                true
            }
            None => {
                self.ids.clear();
                false
            }
        }
    }

    /// Press on an elbow grip of a selected tag, or on a tag: starts the drag. True: taken.
    pub fn press(&mut self, ed: &mut Editor, p: V2, r: f64, shift: bool) -> bool {
        for id in &self.ids {
            if let Some(g) = self.tag(ed, *id).as_ref().and_then(elbow_grip) {
                if (g - p).len() <= r {
                    self.drag = Some(TagDrag::Elbow(*id, p, p));
                    return true;
                }
            }
        }
        let Some(t) = self.hit(ed, p, r) else {
            return false;
        };
        if shift {
            return self.click(ed, p, r, true);
        }
        if !self.ids.contains(&t.id) {
            self.ids = vec![t.id];
        }
        ed.selection.clear();
        self.drag = Some(TagDrag::Heads(p, p));
        true
    }

    pub fn moved(&mut self, p: V2) {
        match &mut self.drag {
            Some(TagDrag::Heads(_, to) | TagDrag::Elbow(_, _, to) | TagDrag::Label(_, _, to, _)) => *to = p,
            None => {}
        }
    }

    /// Release: the heads or the elbow as one undo step. Ok(false): nothing changed.
    pub fn release(&mut self, ed: &mut Editor) -> Result<bool, String> {
        match self.drag.take() {
            Some(TagDrag::Heads(from, to)) => {
                let d = to - from;
                if d.len() < 1e-9 {
                    return Ok(false);
                }
                let moves: Vec<(i64, (f64, f64))> = self
                    .ids
                    .iter()
                    .filter_map(|id| self.tag(ed, *id))
                    .map(|t| (t.id, (t.spec.offset.0 + d.x, t.spec.offset.1 + d.y)))
                    .collect();
                run(ed, move |m| m.drag_tags(&moves))
            }
            Some(TagDrag::Elbow(id, from, to)) => {
                let (Some(t), true) = (self.tag(ed, id), (to - from).len() >= 1e-9) else {
                    return Ok(false);
                };
                let off = (to.x - t.anchor.0, to.y - t.anchor.1);
                run(ed, move |m| m.set_tag_elbow(id, Some(off)).map(|_| 1))
            }
            Some(TagDrag::Label(room, from, to, centre)) => {
                let d = to - from;
                if d.len() < 1e-9 {
                    return Ok(false);
                }
                // a tag's offset counts from the room's placed point, not from where the label was drawn
                let (px, py): (f64, f64) = ed
                    .model
                    .sql()
                    .query_row("SELECT px, py FROM room WHERE id=?1", [room], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|e| crate::tr("dims.err", &[("e", &e.in_words())]))?;
                let off = (centre.x + d.x - px, centre.y + d.y - py);
                let spec = ddc_model::TagSpec {
                    level: self.level.unwrap_or(ed.level),
                    host: ddc_model::TagHost::Room(room),
                    offset: off,
                    leader: false,
                };
                // marked as placed by hand, or a rebuilt drawing set moves it again
                run(ed, move |m| {
                    let ids = m.add_tags(&[spec])?;
                    m.move_tag(ids[0], off)?;
                    Ok(ids.len())
                })
            }
            None => Ok(false),
        }
    }

    /// Back to the place the program chooses (no hand mark, no elbow).
    pub fn reset(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let ids = self.ids.clone();
        run(ed, move |m| m.reset_tags(&ids))
    }

    /// Straightens the leader of the selected tags.
    pub fn unbend(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let ids = self.ids.clone();
        run(ed, move |m| m.unbend_tags(&ids))
    }

    pub fn align(&mut self, ed: &mut Editor, how: TagAlign) -> Result<bool, String> {
        let ids = self.ids.clone();
        run(ed, move |m| m.align_tags(&ids, how))
    }

    /// Level, along the element or upright text for the selected tags, one undo step.
    pub fn orient(&mut self, ed: &mut Editor, to: ddc_model::TagOrient) -> Result<bool, String> {
        let ids = self.ids.clone();
        run(ed, move |m| m.set_tag_orient(&ids, to))
    }

    /// Del: removes the selected tags as one undo step.
    pub fn delete(&mut self, ed: &mut Editor) -> Result<bool, String> {
        self.drag = None;
        let ids = std::mem::take(&mut self.ids);
        run(ed, move |m| m.delete_tags(&ids))
    }

    /// Esc: cancels the drag first, then clears the selection. True: something was cleared.
    pub fn escape(&mut self) -> bool {
        self.drag.take().is_some() || !std::mem::take(&mut self.ids).is_empty()
    }
}

/// Selection frames, elbow grips and the ghost of a drag in progress.
pub fn draw_selected(p: &egui::Painter, ed: &Editor, s: &TagSel, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) {
    let col = t.ov().hover;
    // a dragged room label has no tag yet: its frame follows the hand
    if let Some(TagDrag::Label(room, from, to, _)) = s.drag {
        if let Some(r) = crate::plan_view::room_label_rect(p.ctx(), room) {
            p.rect_stroke(r.translate(to_s(to) - to_s(from)), 2.0, Stroke::new(1.5, col), egui::StrokeKind::Outside);
        }
    }
    for id in &s.ids {
        let Some(tag) = s.tag(ed, *id) else {
            continue;
        };
        let tag = &tag;
        let k = if s.scale > 0.0 { s.scale / 100.0 } else { 1.0 };
        let (w, h) = ddc_model::tag_size(tag.cat, &tag.text);
        let (w, h) = (w * k, h * k);
        let mut head = v2(tag.head.0, tag.head.1);
        let mut elbow = elbow_grip(tag);
        match s.drag {
            Some(TagDrag::Heads(from, to)) => {
                head = head + (to - from);
                p.line_segment([to_s(v2(tag.anchor.0, tag.anchor.1)), to_s(head)], Stroke::new(1.0, col));
            }
            Some(TagDrag::Elbow(i, _, to)) if i == tag.id => elbow = Some(to),
            _ => {}
        }
        if tag.angle.abs() > 1e-6 {
            // the frame turns with the text
            let ring = ddc_geom::turned_box::corners(head, w / 2.0, h / 2.0, tag.angle).map(to_s);
            p.add(egui::Shape::closed_line(ring.to_vec(), Stroke::new(1.5, col)));
        } else {
            let r = egui::Rect::from_two_pos(to_s(head - v2(w / 2.0, h / 2.0)), to_s(head + v2(w / 2.0, h / 2.0))).expand(2.0);
            p.rect_stroke(r, 2.0, Stroke::new(1.5, col), egui::StrokeKind::Outside);
        }
        if let Some(g) = elbow {
            let c = to_s(g);
            p.circle_filled(c, 4.0, t.paper);
            p.circle_stroke(c, 4.0, Stroke::new(1.5, col));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    TagTypes,
    TagReset,
    TagUnbend,
    TagAlign(TagAlign),
    TagOrient(ddc_model::TagOrient),
    TagDelete,
    DimFlip,
    DimText,
    DimAdd,
    DimRemove,
    DimEqual,
    DimDelete,
}

fn focus_flag() -> egui::Id {
    egui::Id::new("annot.menu.by_key")
}

/// Shift+F10, the menu key of the platform: true when it was pressed. The menu opened by it
/// takes the keyboard (`focus_row`).
pub(crate) fn menu_key(ui: &egui::Ui) -> bool {
    let hit = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
    if hit {
        ui.ctx().data_mut(|d| d.insert_temp(focus_flag(), true));
        ui.ctx().request_repaint();
    }
    hit
}

/// The first row that can be chosen in a menu opened by the key gets the focus: from there the
/// arrows and Enter are egui's own.
pub(crate) fn focus_row(ui: &egui::Ui, row: &egui::Response) {
    // the measuring pass of a new window is not shown and keeps no focus
    if !ui.is_sizing_pass() && ui.ctx().data_mut(|d| d.remove_temp::<bool>(focus_flag())).is_some() {
        row.request_focus();
    }
}

/// Where the menu of the selection opens when no pointer asked for it: the head of the first
/// selected tag or the value of the dimension.
pub(crate) fn key_anchor(ed: &Editor, tags: &TagSel, dims: &super::dims::DimSel) -> Option<V2> {
    if let Some(t) = tags.ids.iter().find_map(|i| tags.tag(ed, *i)) {
        return Some(v2(t.head.0, t.head.1));
    }
    super::dims::label_at(ed, dims)
}

/// Right-click menu of the selected tags or dimension; `open` is the pointer (screen, model)
/// where it was asked for, cleared when it closes. Every row says why it is disabled.
pub fn menu(
    ui: &egui::Ui,
    ed: &mut Editor,
    tags: &mut TagSel,
    dims: &mut super::dims::DimSel,
    open: &mut Option<(Pos2, V2)>,
    r: f64,
) {
    use ddc_ui::widgets::{menu_item, MenuTone};
    let Some((pos, at)) = *open else { return };
    let th = ddc_ui::theme::of(ui.ctx());
    let mut act = None;
    let sel: Vec<Tag> = tags.ids.iter().filter_map(|i| tags.tag(ed, *i)).collect();
    let dim = dims.current(ed);
    let steps = dims.stepped_walls(ed);
    let area = egui::Area::new(egui::Id::new("annot.menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(220.0);
                let mut row = |ui: &mut egui::Ui, key: &str, why: &str, ok: bool, tone: MenuTone, a: Act| {
                    let resp = menu_item(ui, &th, &crate::tr(key, &[]), "", tone, ok);
                    let resp = if ok || why.is_empty() { resp } else { resp.why_hover(crate::tr(why, &[])) };
                    if ok {
                        focus_row(ui, &resp);
                        if resp.clicked() {
                            act = Some(a);
                        }
                    }
                };
                if !sel.is_empty() {
                    row(ui, "tagt.menu", "", true, MenuTone::Normal, Act::TagTypes);
                    let hand = sel.iter().any(|t| t.hand);
                    row(ui, "annot.menu.tag_reset", "annot.menu.nothing_to_reset", hand, MenuTone::Normal, Act::TagReset);
                    let bent = sel.iter().any(|t| t.elbow.is_some());
                    row(ui, "annot.menu.tag_unbend", "annot.menu.no_bend", bent, MenuTone::Normal, Act::TagUnbend);
                    let two = sel.len() >= 2;
                    for (key, how) in [
                        ("annot.menu.align_left", TagAlign::Left),
                        ("annot.menu.align_right", TagAlign::Right),
                        ("annot.menu.align_top", TagAlign::Top),
                        ("annot.menu.align_bottom", TagAlign::Bottom),
                        ("annot.menu.align_center_x", TagAlign::CenterX),
                        ("annot.menu.align_center_y", TagAlign::CenterY),
                    ] {
                        row(ui, key, "annot.menu.need_two", two, MenuTone::Normal, Act::TagAlign(how));
                    }
                    let along = sel.iter().all(|t| t.cat != ddc_model::TagCat::Room);
                    for (key, why, ok, to) in [
                        ("annot.menu.orient_level", "", true, ddc_model::TagOrient::Horizontal),
                        ("annot.menu.orient_along", "annot.menu.no_along", along, ddc_model::TagOrient::Along),
                        ("annot.menu.orient_upright", "", true, ddc_model::TagOrient::Vertical),
                    ] {
                        row(ui, key, why, ok, MenuTone::Normal, Act::TagOrient(to));
                    }
                    row(ui, "annot.menu.tag_delete", "", true, MenuTone::Danger, Act::TagDelete);
                } else if let Some(d) = &dim {
                    let linear = matches!(d.geom, ddc_model::DimGeom::Linear(_));
                    let shifted = matches!(d.geom, ddc_model::DimGeom::Linear(l) if l.text.len() > 1e-9);
                    row(ui, "annot.menu.dim_flip", "annot.menu.no_linear", linear, MenuTone::Normal, Act::DimFlip);
                    row(ui, "annot.menu.dim_text_reset", "annot.menu.no_text_shift", shifted, MenuTone::Normal, Act::DimText);
                    row(ui, "annot.menu.dim_point_add", "annot.menu.no_linear", linear, MenuTone::Normal, Act::DimAdd);
                    row(ui, "annot.menu.dim_point_del", "annot.menu.no_linear", linear, MenuTone::Normal, Act::DimRemove);
                    let on = steps.as_deref().is_some_and(|w| super::dims::DimSel::steps_rule(ed, w).is_some());
                    let key = if on { "annot.menu.dim_equal_off" } else { "modify_ops.con.equal" };
                    row(ui, key, "annot.menu.no_equal", steps.is_some(), MenuTone::Normal, Act::DimEqual);
                    row(ui, "annot.menu.dim_delete", "", true, MenuTone::Danger, Act::DimDelete);
                }
            });
        });
    let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let outside = ui.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer();
    if act.is_some() || esc || outside || (sel.is_empty() && dim.is_none()) {
        *open = None;
    }
    let out = match act {
        Some(Act::TagTypes) => {
            super::tag_types_ui::open(ed, &sel);
            Ok(true)
        }
        Some(Act::TagReset) => tags.reset(ed),
        Some(Act::TagUnbend) => tags.unbend(ed),
        Some(Act::TagAlign(how)) => tags.align(ed, how),
        Some(Act::TagOrient(to)) => tags.orient(ed, to),
        Some(Act::TagDelete) => tags.delete(ed),
        Some(Act::DimFlip) => dims.flip(ed),
        Some(Act::DimText) => dims.reset_text(ed),
        Some(Act::DimAdd) => dims.add_point(ed, at, r),
        Some(Act::DimRemove) => dims.remove_point(ed, at),
        Some(Act::DimEqual) => dims.equal_steps(ed),
        Some(Act::DimDelete) => dims.delete(ed),
        None => return,
    };
    if let Err(m) = out {
        ed.say(crate::status::Severity::Refusal, m);
    }
}

#[cfg(test)]
#[path = "tag_hand_tests.rs"]
mod tests;
