// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags as elements: TG, a tag by click (door/window → wall → room under the cursor),
//! head dragging, Delete removes the tag under the cursor; TA — "Tag all" with category
//! selection and a counter of new tags; NU — click numbering (number +1 per click, each
//! click is one undo step); AD — dimension chains along the selected walls (no selection — whole level).
//! A tag shows "?" for an empty number. Plan tag drawing — [`draw_tags`].

use crate::editor::{Editor, OpFn, Sel};
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{Tag, TagCat, TagHost};
use egui::{self, Color32, Pos2, Stroke};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnMode {
    Tag,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumCat {
    Door,
    Window,
    Room,
}

pub enum AnnOut {
    Nothing,
    Done(String),
    Exit,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct AnnTool {
    pub mode: AnnMode,
    pub leader: bool,
    pub cat: NumCat,
    /// Next numbering value.
    pub next: String,
    pub cursor: V2,
    /// Tag drag: id, head offset at start, grab point.
    pub drag: Option<(i64, (f64, f64), V2)>,
}

/// Tag host under the point: opening, then wall, then room.
pub fn host_at(ed: &Editor, p: V2, r: f64) -> Option<TagHost> {
    if let Some(o) = super::distribute::opening_at(ed, p, r) {
        return Some(TagHost::Opening(o));
    }
    let wall = ed
        .walls
        .iter()
        .map(|w| {
            let t = ed
                .types
                .iter()
                .find(|t| t.id == w.wall_type)
                .map_or(0.2, |t| t.thickness());
            let d = (crate::snap::closest_on_segment(p, w.a, w.b).0 - p).len();
            (d - t / 2.0, w.id)
        })
        .filter(|x| x.0 <= r)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, id)) = wall {
        return Some(TagHost::Wall(id));
    }
    ed.room_pick(p).map(TagHost::Room)
}

/// Used numbers: opening tags or room numbers (host group of `h`).
pub(crate) fn taken_marks(ed: &Editor, h: TagHost) -> std::collections::BTreeSet<String> {
    let sql = match h {
        TagHost::Room(_) => "SELECT number FROM room",
        _ => "SELECT CAST(value AS TEXT) FROM prop WHERE kind='opening' AND key='mark'",
    };
    let Ok(mut st) = ed.model.sql().prepare(sql) else {
        return Default::default();
    };
    let taken = st
        .query_map([], |r| r.get::<_, Option<String>>(0))
        .map(|rows| {
            rows.flatten()
                .flatten()
                .map(|s| s.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    taken
}

/// Inline edit of a tag head (double click): the number/mark of a door, window or room, plus
/// the room name. Enter writes it as one operation, Esc drops it.
#[derive(Clone, Debug, PartialEq)]
pub struct TagEdit {
    pub tag: i64,
    pub host: TagHost,
    pub mark: String,
    pub name: String,
    pub orig: (String, String),
    /// World position of the head (the field is placed over it).
    pub head: V2,
    pub fresh: bool,
}

impl TagEdit {
    /// Opens the edit for tag `id`; `Err` is the reason a tag is read-only or locked.
    pub fn begin(ed: &Editor, id: i64) -> Result<TagEdit, String> {
        let t = ed
            .tags
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| crate::tr("tags.gone", &[]))?;
        let (kind, hid) = match t.spec.host {
            TagHost::Opening(h) => ("opening", h),
            TagHost::Room(h) => ("room", h),
            TagHost::Wall(_) => return Err(crate::tr("tags.readonly_wall", &[])),
            TagHost::Comp(_) => return Err(crate::tr("tags.readonly_comp", &[])),
        };
        if ed.model.is_pinned(kind, hid).unwrap_or(false) {
            return Err(crate::tr("tags.locked", &[]));
        }
        let mark = ed.model.mark(t.spec.host).map_err(|e| e.to_string())?;
        let name = if kind == "room" {
            t.text.name.clone()
        } else {
            String::new()
        };
        Ok(TagEdit {
            tag: id,
            host: t.spec.host,
            orig: (mark.clone(), name.clone()),
            mark,
            name,
            head: v2(t.head.0, t.head.1),
            fresh: true,
        })
    }

    /// Opens the same edit on an untagged room's plan label (number and name), placed at
    /// `head`; `tag` is 0 as no tag element stands there.
    pub fn for_room(ed: &Editor, room: i64, head: V2) -> Result<TagEdit, String> {
        if ed.model.is_pinned("room", room).unwrap_or(false) {
            return Err(crate::tr("tags.locked", &[]));
        }
        let r = ed.rooms.iter().find(|r| r.id == room).ok_or_else(|| crate::tr("tags.gone", &[]))?;
        let host = TagHost::Room(room);
        let mark = ed.model.mark(host).map_err(|e| e.to_string())?;
        Ok(TagEdit {
            tag: 0,
            host,
            orig: (mark.clone(), r.name.clone()),
            mark,
            name: r.name.clone(),
            head,
            fresh: true,
        })
    }

    pub fn is_room(&self) -> bool {
        matches!(self.host, TagHost::Room(_))
    }

    /// "D12 also on 2 doors": the typed mark is already used; it is still written.
    pub fn warning(&self, ed: &Editor) -> Option<String> {
        let n = ed.model.other_marks(self.host, &self.mark).ok()?;
        if n == 0 {
            return None;
        }
        let key = match self.host {
            TagHost::Room(_) => "tags.dup_room",
            TagHost::Opening(id) => match ed.openings.iter().find(|o| o.id == id).map(|o| o.kind) {
                Some(crate::opening_tool::Kind::Window) => "tags.dup_window",
                _ => "tags.dup_door",
            },
            _ => return None,
        };
        Some(crate::tr(key, &[("mark", self.mark.trim()), ("n", &n.to_string())]))
    }

    pub fn changed(&self) -> bool {
        (self.mark.trim(), self.name.trim()) != (self.orig.0.trim(), self.orig.1.trim())
    }

    /// Writes the edit as one undo step; an unchanged value writes nothing.
    pub fn commit(&self, ed: &mut Editor) -> AnnOut {
        if !self.changed() {
            return AnnOut::Nothing;
        }
        let (host, mark) = (self.host, self.mark.clone());
        let name = self.is_room().then(|| self.name.clone());
        let f = OpFn(Arc::new(move |m| m.set_tag_text(host, &mark, name.as_deref())));
        match ed.run_op(f) {
            Ok(()) => AnnOut::Done(crate::tr("tags.done", &[])),
            Err(e) if e.to_string().contains("element is pinned") => {
                AnnOut::Error(crate::tr("tags.locked", &[]))
            }
            Err(e) => AnnOut::Error(crate::tr("tags.failed", &[("e", &e.to_string())])),
        }
    }
}

/// Tag labels: lines (first is number/mark, "?" when empty).
pub fn tag_lines(t: &Tag) -> Vec<String> {
    let mark = if t.text.mark.trim().is_empty() {
        "?".to_string()
    } else {
        t.text.mark.clone()
    };
    match t.cat {
        TagCat::Room => {
            let mut v = vec![format!("{} {}", mark, t.text.name).trim().to_string()];
            v.push(match t.text.area {
                Some(a) => crate::unit_text::area_ui(a),
                None => crate::tr("room.not_enclosed", &[]),
            });
            v
        }
        _ => vec![mark],
    }
}

/// Screen rectangle of the tag head.
fn tag_rect(p: &egui::Painter, t: &Tag, to_s: &dyn Fn(V2) -> Pos2, px: f32) -> egui::Rect {
    let font = egui::FontId::proportional(px);
    let w = tag_lines(t)
        .iter()
        .map(|s| {
            p.layout_no_wrap(s.clone(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0f32, f32::max);
    let h = px * 1.25 * tag_lines(t).len() as f32;
    egui::Rect::from_center_size(
        to_s(v2(t.head.0, t.head.1)),
        egui::vec2(w + px * 0.9, h + px * 0.5),
    )
}

/// Tag font size: 0.22 m of paper at the current scale, 9…16 px.
fn tag_px(to_s: &dyn Fn(V2) -> Pos2) -> f32 {
    let s = (to_s(v2(1.0, 0.0)) - to_s(v2(0.0, 0.0))).length();
    // never below the caption size: at fit zoom a smaller tag is unreadable
    (0.22 * s).clamp(ddc_ui::theme::type_size::CAPTION, 16.0)
}

/// Tag under a plan point: head extent in metres (as in the model layout) plus the pick margin.
pub fn tag_at(ed: &Editor, p: V2, r: f64) -> Option<Tag> {
    ed.tags
        .iter()
        .find(|t| {
            let (w, h) = ddc_model::tag_size(t.cat, &t.text);
            (p.x - t.head.0).abs() <= w / 2.0 + r && (p.y - t.head.1).abs() <= h / 2.0 + r
        })
        .cloned()
}

/// Tool preview: the host under the cursor and what the click will affect.
pub fn draw_ann(
    p: &egui::Painter,
    ed: &Editor,
    a: &AnnTool,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    t: &Tokens,
) {
    if let Some((id, off, grab)) = a.drag {
        if let Some(tag) = ed.tags.iter().find(|x| x.id == id) {
            let d = a.cursor - grab;
            let head = v2(tag.anchor.0 + off.0 + d.x, tag.anchor.1 + off.1 + d.y);
            p.line_segment(
                [to_s(v2(tag.anchor.0, tag.anchor.1)), to_s(head)],
                Stroke::new(1.0, col),
            );
            p.circle_stroke(to_s(head), 5.0, Stroke::new(1.5, col));
        }
        return;
    }
    if a.target(ed, a.cursor, 0.15).is_none() {
        return;
    }
    let s = match a.mode {
        AnnMode::Tag => "+".to_string(),
        AnnMode::Number => a.next.clone(),
    };
    let at = to_s(a.cursor) + egui::vec2(14.0, -14.0);
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::LABEL);
    let g = p.layout_no_wrap(s, font, col);
    let r = egui::Rect::from_min_size(at, g.size()).expand(3.0);
    p.rect_filled(r, ddc_ui::theme::radius::SM, t.paper);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
    p.galley(at, g, col);
}

/// Level tags: frame by category, leader to the host.
pub fn draw_tags(
    p: &egui::Painter,
    ed: &Editor,
    to_s: &dyn Fn(V2) -> Pos2,
    t: &Tokens,
    hot: Option<i64>,
) {
    draw_tag_list(p, &ed.tags, to_s, t, hot);
}

/// Tags of any level the same way (a read-only plan pane draws another level's).
pub fn draw_tag_list(
    p: &egui::Painter,
    tags: &[ddc_model::Tag],
    to_s: &dyn Fn(V2) -> Pos2,
    t: &Tokens,
    hot: Option<i64>,
) {
    let px = tag_px(to_s);
    let font = egui::FontId::proportional(px);
    for tag in tags {
        let r = tag_rect(p, tag, to_s, px);
        let col = if hot == Some(tag.id) {
            t.ov().hover
        } else {
            t.text
        };
        let anchor = to_s(v2(tag.anchor.0, tag.anchor.1));
        let outside = !turned_contains(r, tag.angle, anchor, 2.0);
        if tag.spec.leader && outside {
            // a bent leader runs from the frame border to its elbow, then to the host; the dot is on the host
            let elbow = tag.elbow.map(|e| to_s(v2(e.0, e.1)));
            let from = leader_start(r, tag.angle, elbow.unwrap_or(anchor));
            let mut pts = vec![from];
            pts.extend(elbow);
            pts.push(anchor);
            p.add(egui::Shape::line(pts, Stroke::new(1.0, col)));
            p.circle_filled(anchor, 2.2, col);
        }
        let st = Stroke::new(1.0, col);
        if tag.angle.abs() > 1e-6 {
            draw_turned(p, tag, r, px, &font, st, hot == Some(tag.id), t);
            continue;
        }
        match tag.cat {
            TagCat::Door => {
                p.rect_filled(r, r.height() / 2.0, t.paper);
                p.rect_stroke(r, r.height() / 2.0, st, egui::StrokeKind::Inside);
            }
            TagCat::Window => {
                let c = r.center();
                let (hw, hh) = (r.width() / 2.0 + px * 0.2, r.height() / 2.0);
                let hex = vec![
                    egui::pos2(c.x - hw, c.y),
                    egui::pos2(c.x - hw + hh * 0.6, c.y - hh),
                    egui::pos2(c.x + hw - hh * 0.6, c.y - hh),
                    egui::pos2(c.x + hw, c.y),
                    egui::pos2(c.x + hw - hh * 0.6, c.y + hh),
                    egui::pos2(c.x - hw + hh * 0.6, c.y + hh),
                ];
                p.add(egui::Shape::convex_polygon(hex, t.paper, st));
            }
            TagCat::Room => {
                p.rect_filled(r, ddc_ui::theme::radius::SM, t.paper.gamma_multiply(0.85));
                if hot == Some(tag.id) {
                    p.rect_stroke(r, ddc_ui::theme::radius::SM, st, egui::StrokeKind::Inside);
                }
                if tag_lines(tag).len() > 1 {
                    p.hline(
                        r.x_range().shrink(px * 0.3),
                        r.center().y,
                        Stroke::new(0.75, t.text_dim),
                    );
                }
            }
            TagCat::Wall | TagCat::Comp => {
                p.rect_filled(r, 0.0, t.paper);
                p.rect_stroke(r, 0.0, st, egui::StrokeKind::Inside);
            }
        }
        let lines = tag_lines(tag);
        let lh = px * 1.25;
        let y0 = r.center().y - lh * lines.len() as f32 / 2.0;
        for (i, s) in lines.iter().enumerate() {
            // hover is shown by a frame: the hover colour in the light theme is below the text contrast threshold
            let c = if i == 0 { t.text } else { t.text_dim };
            let g = p.layout_no_wrap(s.clone(), font.clone(), c);
            let at = egui::pos2(
                r.center().x - g.size().x / 2.0,
                y0 + lh * i as f32 + (lh - g.size().y) / 2.0,
            );
            p.galley(at, g, c);
        }
    }
}

/// A tag whose text is turned (along its element or upright): frame and lines turn about the
/// middle of the head; the frame is a plain polygon.
#[allow(clippy::too_many_arguments)]
/// Middle of text line `i` of `n` of a tag whose frame is `r` turned by `angle`.
pub(crate) fn line_mid(r: egui::Rect, px: f32, n: usize, i: usize, angle: f64) -> Pos2 {
    let c = r.center();
    let lh = px * 1.25;
    let y0 = c.y - lh * n as f32 / 2.0;
    let rot = egui::emath::Rot2::from_angle(-(angle as f32));
    c + rot * (egui::pos2(c.x, y0 + lh * (i as f32 + 0.5)) - c)
}

/// Screen point `q` in the frame's own axes (x along the text), the frame being `r` turned by the
/// model angle `angle` about its middle (the screen's y points down, so the turn is reversed).
fn frame_local(r: egui::Rect, angle: f64, q: Pos2) -> ddc_geom::V2 {
    let c = r.center();
    ddc_geom::turned_box::local(v2(c.x as f64, c.y as f64), -angle, v2(q.x as f64, q.y as f64))
}

/// Whether `q` lies in the turned frame grown by `pad` px.
pub(crate) fn turned_contains(r: egui::Rect, angle: f64, q: Pos2, pad: f32) -> bool {
    let l = frame_local(r, angle, q);
    l.x.abs() <= (r.width() / 2.0 + pad) as f64 && l.y.abs() <= (r.height() / 2.0 + pad) as f64
}

/// Where a leader toward `tip` leaves the turned frame: a point of its border.
pub(crate) fn leader_start(r: egui::Rect, angle: f64, tip: Pos2) -> Pos2 {
    let c = r.center();
    let p = ddc_geom::turned_box::border_toward(
        v2(c.x as f64, c.y as f64),
        r.width() as f64 / 2.0,
        r.height() as f64 / 2.0,
        -angle,
        v2(tip.x as f64, tip.y as f64),
    );
    egui::pos2(p.x as f32, p.y as f32)
}

fn draw_turned(p: &egui::Painter, tag: &Tag, r: egui::Rect, px: f32, font: &egui::FontId, st: Stroke, hot: bool, t: &Tokens) {
    let c = r.center();
    // model angles turn counter-clockwise, the screen's y points down
    let rot = egui::emath::Rot2::from_angle(-(tag.angle as f32));
    let at = |q: Pos2| c + rot * (q - c);
    let (hw, hh) = (r.width() / 2.0, r.height() / 2.0);
    let outline: Vec<Pos2> = match tag.cat {
        TagCat::Window => {
            let k = hh * 0.6;
            vec![
                egui::pos2(c.x - hw - k, c.y),
                egui::pos2(c.x - hw, c.y - hh),
                egui::pos2(c.x + hw, c.y - hh),
                egui::pos2(c.x + hw + k, c.y),
                egui::pos2(c.x + hw, c.y + hh),
                egui::pos2(c.x - hw, c.y + hh),
            ]
        }
        _ => vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()],
    };
    let fill = if tag.cat == TagCat::Room { t.paper.gamma_multiply(0.85) } else { t.paper };
    let line = if tag.cat == TagCat::Room && !hot { Stroke::NONE } else { st };
    p.add(egui::Shape::convex_polygon(outline.into_iter().map(at).collect(), fill, line));
    let lines = tag_lines(tag);
    for (i, s) in lines.iter().enumerate() {
        let col = if i == 0 { t.text } else { t.text_dim };
        let g = p.layout_no_wrap(s.clone(), font.clone(), col);
        let mid = line_mid(r, px, lines.len(), i, tag.angle);
        let shape = egui::epaint::TextShape::new(mid - g.size() / 2.0, g, col).with_angle_and_anchor(-(tag.angle as f32), egui::Align2::CENTER_CENTER);
        p.add(shape);
    }
}

impl AnnTool {
    pub fn new(mode: AnnMode) -> Self {
        Self {
            mode,
            leader: false,
            cat: NumCat::Door,
            next: "1".into(),
            cursor: v2(0.0, 0.0),
            drag: None,
        }
    }

    pub fn hint_tool(&self) -> &'static str {
        match self.mode {
            AnnMode::Tag => "tag",
            AnnMode::Number => "number",
        }
    }

    fn fits(&self, ed: &Editor, h: TagHost) -> bool {
        let kind = |id: i64| ed.openings.iter().find(|o| o.id == id).map(|o| o.kind);
        use crate::opening_tool::Kind as Op;
        match (self.cat, h) {
            (NumCat::Room, TagHost::Room(_)) => true,
            (NumCat::Door, TagHost::Opening(id)) => kind(id) == Some(Op::Door),
            (NumCat::Window, TagHost::Opening(id)) => kind(id) == Some(Op::Window),
            _ => false,
        }
    }

    /// Host the click will affect (highlight).
    pub fn target(&self, ed: &Editor, p: V2, r: f64) -> Option<TagHost> {
        let h = match self.mode {
            AnnMode::Number if self.cat == NumCat::Room => ed.room_pick(p).map(TagHost::Room),
            _ => host_at(ed, p, r),
        }?;
        (self.mode == AnnMode::Tag || self.fits(ed, h)).then_some(h)
    }

    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64) -> AnnOut {
        let Some(h) = self.target(ed, p, r) else {
            return AnnOut::Nothing;
        };
        match self.mode {
            AnnMode::Tag => {
                let tagged = ed.tags.iter().any(|t| t.spec.host == h);
                if tagged {
                    return AnnOut::Error(crate::tr("sketch_edit.tag_dup", &[]));
                }
                let (lv, leader) = (ed.level, self.leader);
                let f = OpFn(Arc::new(move |m| m.tag_element(lv, h, leader).map(|_| ())));
                match ed.run_op(f) {
                    Ok(()) => AnnOut::Done(crate::tr("sketch_edit.tag_ok", &[])),
                    Err(e) => AnnOut::Error(crate::tr("sketch_edit.tag_fail", &[("e", &e.to_string())])),
                }
            }
            AnnMode::Number => {
                let s = self.next.trim().to_string();
                if s.is_empty() {
                    return AnnOut::Error(crate::tr("sketch_edit.num_need", &[]));
                }
                let v = s.clone();
                let f = OpFn(Arc::new(move |m| m.set_mark(h, &v)));
                match ed.run_op(f) {
                    Ok(()) => {
                        // used numbers of the same group (openings / rooms) are skipped
                        let taken = taken_marks(ed, h);
                        let mut next = ddc_model::next_mark(&s);
                        for _ in 0..10_000 {
                            if !taken.contains(&next) {
                                break;
                            }
                            next = ddc_model::next_mark(&next);
                        }
                        self.next = next;
                        AnnOut::Done(crate::tr(
                            "sketch_edit.num_ok",
                            &[("s", &s), ("next", &self.next)],
                        ))
                    }
                    Err(e) => AnnOut::Error(crate::tr("sketch_edit.num_fail", &[("e", &e.to_string())])),
                }
            }
        }
    }

    /// Releasing a dragged tag: the new offset in one operation.
    pub fn drop_drag(&mut self, ed: &mut Editor, at: V2) -> AnnOut {
        let Some((id, off, grab)) = self.drag.take() else {
            return AnnOut::Nothing;
        };
        let d = at - grab;
        if d.len() < 1e-6 {
            return AnnOut::Nothing;
        }
        let o = (off.0 + d.x, off.1 + d.y);
        match ed.run_op(OpFn(Arc::new(move |m| m.move_tag(id, o)))) {
            Ok(()) => AnnOut::Nothing,
            Err(e) => AnnOut::Error(format!("{e}")),
        }
    }

    pub fn delete(&mut self, ed: &mut Editor, id: i64) -> AnnOut {
        match ed.run_op(OpFn(Arc::new(move |m| m.delete_tag(id)))) {
            Ok(()) => AnnOut::Done(crate::tr("sketch_edit.tag_deleted", &[])),
            Err(e) => AnnOut::Error(format!("{e}")),
        }
    }

    pub fn escape(&mut self) -> AnnOut {
        if self.drag.take().is_some() {
            AnnOut::Nothing
        } else {
            AnnOut::Exit
        }
    }
}

/// "Tag all" dialog: categories, leader, number of new tags.
#[derive(Clone, Debug)]
pub struct TagAllDlg {
    pub cats: Vec<(TagCat, bool)>,
    pub leader: bool,
    /// Count of untagged elements per category and the (revision, level) it was computed for.
    pub counts: Vec<usize>,
    pub counted: Option<(u64, i64)>,
}

impl Default for TagAllDlg {
    fn default() -> Self {
        Self {
            cats: vec![
                (TagCat::Door, true),
                (TagCat::Window, true),
                (TagCat::Room, true),
                (TagCat::Wall, false),
            ],
            leader: false,
            counts: vec![],
            counted: None,
        }
    }
}

pub fn cat_key(c: TagCat) -> &'static str {
    match c {
        TagCat::Door => "tg.cat.door",
        TagCat::Window => "tg.cat.window",
        TagCat::Room => "tg.cat.room",
        TagCat::Wall => "tg.cat.wall",
        TagCat::Comp => "tg.cat.comp",
    }
}

impl TagAllDlg {
    /// Recount untagged elements only after a model edit or level change (not every frame).
    pub fn refresh(&mut self, ed: &Editor) {
        let key = (ed.revision, ed.level);
        if self.counted != Some(key) {
            self.counts = self
                .cats
                .iter()
                .map(|(c, _)| ed.model.untagged(ed.level, &[*c]).map_or(0, |v| v.len()))
                .collect();
            self.counted = Some(key);
        }
    }

    pub fn chosen(&self) -> Vec<TagCat> {
        self.cats.iter().filter(|c| c.1).map(|c| c.0).collect()
    }

    pub fn commit(&self, ed: &mut Editor) -> AnnOut {
        let (lv, cats, leader) = (ed.level, self.chosen(), self.leader);
        let n = ed.model.untagged(lv, &cats).map_or(0, |v| v.len());
        if n == 0 {
            return AnnOut::Done(crate::tr("sketch_edit.tag_all_done", &[]));
        }
        let f = OpFn(Arc::new(move |m| m.tag_all(lv, &cats, leader).map(|_| ())));
        match ed.run_op(f) {
            Ok(()) => AnnOut::Done(crate::tr("sketch_edit.tag_all_ok", &[("n", &n.to_string())])),
            Err(e) => AnnOut::Error(crate::tr("sketch_edit.tag_all_fail", &[("e", &e.to_string())])),
        }
    }
}

/// AD: selected walls — chains along them; no selection — auto-dimension the level.
pub fn dim_auto(ed: &mut Editor) -> AnnOut {
    let walls: Vec<i64> = ed
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Wall(w) => Some(*w),
            _ => None,
        })
        .collect();
    if !walls.is_empty()
        && ed
            .model
            .chain_skipped(&walls)
            .is_ok_and(|n| n == walls.len())
    {
        return AnnOut::Error(crate::annot_text::cat().t("annot_text.dim_no_straight"));
    }
    let lv = ed.level;
    let f = if walls.is_empty() {
        // the openings of partitions too, as annotate_plans does
        OpFn(Arc::new(move |m| {
            m.auto_dimension(lv)?;
            m.dimension_loose_openings(lv).map(|_| ())
        }))
    } else {
        OpFn(Arc::new(move |m| {
            m.auto_dimension_chain(lv, &walls).map(|_| ())
        }))
    };
    let before = ed.model.dims(lv).map_or(0, |d| d.len());
    match ed.run_op(f) {
        Ok(()) => {
            let after = ed.model.dims(lv).map_or(0, |d| d.len());
            AnnOut::Done(crate::tr(
                "sketch_edit.dims_ok",
                &[("after", &after.to_string()), ("before", &before.to_string())],
            ))
        }
        Err(e) => AnnOut::Error(crate::tr("sketch_edit.dims_fail", &[("e", &e.to_string())])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modify_tools::tests::walls;

    #[test]
    fn tag_text_stays_readable_at_fit_zoom() {
        for scale in [2.0_f32, 10.0, 30.0, 200.0] {
            let to_s = move |p: V2| egui::pos2(p.x as f32 * scale, -p.y as f32 * scale);
            let px = tag_px(&to_s);
            assert!(px >= ddc_ui::theme::type_size::CAPTION && px <= 16.0, "{scale}: {px}");
        }
    }

    #[test]
    fn a_turned_tags_leader_starts_on_its_frame_border_and_its_text_is_inside() {
        let px = 12.0_f32;
        let r = egui::Rect::from_center_size(egui::pos2(300.0, 200.0), egui::vec2(60.0, 22.0));
        for deg in [0.0_f64, 30.0, 90.0] {
            let a = deg.to_radians();
            for tip in [egui::pos2(420.0, 120.0), egui::pos2(180.0, 260.0), egui::pos2(300.0, 40.0)] {
                let from = leader_start(r, a, tip);
                let l = frame_local(r, a, from);
                let edge = (l.x.abs() / 30.0).max(l.y.abs() / 11.0);
                assert!((edge - 1.0).abs() < 1e-4, "{deg} deg: leader leaves at {l:?}, not on the border");
                assert!(!turned_contains(r, a, tip, 2.0));
            }
            for (n, rr) in [(1usize, r), (2, egui::Rect::from_center_size(r.center(), egui::vec2(60.0, 34.0)))] {
                for i in 0..n {
                    let l = frame_local(rr, a, line_mid(rr, px, n, i, a));
                    assert!(l.x.abs() <= 30.0 && l.y.abs() + px as f64 * 0.5 <= rr.height() as f64 / 2.0 + 1.0, "{deg} deg line {i}: {l:?}");
                }
            }
        }
    }

    #[test]
    fn a_host_inside_the_turned_frame_draws_no_leader() {
        let r = egui::Rect::from_center_size(egui::pos2(0.0, 0.0), egui::vec2(60.0, 20.0));
        assert!(turned_contains(r, 90f64.to_radians(), egui::pos2(0.0, 25.0), 2.0));
        assert!(!turned_contains(r, 90f64.to_radians(), egui::pos2(25.0, 0.0), 2.0));
        assert!(turned_contains(r, 0.0, egui::pos2(25.0, 0.0), 2.0));
    }

    fn room(ed: &mut Editor) -> (i64, i64) {
        walls(
            ed,
            &[
                ((0.0, 0.0), (6.0, 0.0)),
                ((6.0, 0.0), (6.0, 4.0)),
                ((6.0, 4.0), (0.0, 4.0)),
                ((0.0, 4.0), (0.0, 0.0)),
            ],
        );
        let s = ed.walls[0].id;
        let d = ed
            .model
            .add_opening(
                s,
                &ddc_model::OpeningSpec {
                    along: 1.0,
                    width: 0.9,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap();
        ed.reload().unwrap();
        (s, d)
    }

    #[test]
    fn tag_click_follows_door_move_and_undo() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (_, d) = room(&mut ed);
        let mut t = AnnTool::new(AnnMode::Tag);
        assert!(matches!(
            t.click(&mut ed, v2(1.45, 0.02), 0.1),
            AnnOut::Done(_)
        ));
        assert!(matches!(
            t.click(&mut ed, v2(1.45, 0.02), 0.1),
            AnnOut::Error(_)
        ));
        let tag = ed.model.tags(ed.level).unwrap()[0].clone();
        assert_eq!(tag.spec.host, TagHost::Opening(d));
        assert_eq!(tag_lines(&tag), vec!["?".to_string()]);
        // moving the door — the tag follows, the head offset is preserved
        let f = OpFn(Arc::new(move |m| {
            m.move_elements(&[ddc_model::Target::Opening(d)], (2.0, 0.0))
        }));
        ed.run_op(f).unwrap();
        let moved = ed.model.tags(ed.level).unwrap()[0].clone();
        assert!((moved.head.0 - tag.head.0 - 2.0).abs() < 1e-9);
        ed.undo();
        ed.undo();
        assert!(ed.model.tags(ed.level).unwrap().is_empty());
    }

    #[test]
    fn numbering_clicks_increment_each_one_undo() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, _) = room(&mut ed);
        let d2 = ed
            .model
            .add_opening(
                s,
                &ddc_model::OpeningSpec {
                    along: 4.0,
                    width: 0.9,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap();
        ed.reload().unwrap();
        let mut t = AnnTool::new(AnnMode::Number);
        t.next = "D1".into();
        assert!(matches!(
            t.click(&mut ed, v2(1.45, 0.0), 0.1),
            AnnOut::Done(_)
        ));
        assert!(matches!(
            t.click(&mut ed, v2(4.45, 0.0), 0.1),
            AnnOut::Done(_)
        ));
        assert_eq!(t.next, "D3");
        assert_eq!(ed.model.mark(TagHost::Opening(d2)).unwrap(), "D2");
        // a wall under the cursor is not numbered
        assert!(matches!(
            t.click(&mut ed, v2(3.0, 4.0), 0.1),
            AnnOut::Nothing
        ));
        ed.undo();
        assert_eq!(ed.model.mark(TagHost::Opening(d2)).unwrap(), "");
    }

    #[test]
    fn tag_all_dialog_counts_and_dim_auto_selected_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, _) = room(&mut ed);
        let dlg = TagAllDlg::default();
        assert!(matches!(dlg.commit(&mut ed), AnnOut::Done(_)));
        assert_eq!(ed.model.tags(ed.level).unwrap().len(), 1);
        ed.selection = vec![Sel::Wall(s)];
        assert!(matches!(dim_auto(&mut ed), AnnOut::Done(_)));
        // openings 1.0 | 0.9 | 4.1 and extent 6
        assert_eq!(ed.model.dims(ed.level).unwrap().len(), 4);
        ed.undo();
        assert!(ed.model.dims(ed.level).unwrap().is_empty());
    }
    fn tag_of(ed: &Editor, h: TagHost) -> i64 {
        ed.tags.iter().find(|t| t.spec.host == h).unwrap().id
    }

    fn lane_edit(ed: &mut Editor, h: TagHost) -> crate::modify_tools::Lane {
        let id = match ed.tags.iter().find(|t| t.spec.host == h) {
            Some(t) => t.id,
            None => {
                let lv = ed.level;
                ed.model.tag_element(lv, h, false).unwrap();
                ed.reload().unwrap();
                tag_of(ed, h)
            }
        };
        let mut lane = crate::modify_tools::Lane::default();
        lane.hot_tag = Some(id);
        assert!(lane.begin_tag_edit(ed));
        lane
    }

    #[test]
    fn double_click_tag_edits_mark_one_undo() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (_, d) = room(&mut ed);
        ed.model.set_mark(TagHost::Opening(d), "D1").unwrap();
        let mut lane = lane_edit(&mut ed, TagHost::Opening(d));
        // the field shows the value the tag shows
        assert_eq!(lane.tag_edit.as_ref().unwrap().mark, "D1");
        lane.tag_edit.as_mut().unwrap().mark = " D7 ".into();
        let n = ed.undo_len();
        lane.finish_tag_edit(&mut ed, true);
        assert!(lane.tag_edit.is_none());
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "D7");
        assert_eq!(tag_lines(&ed.tags[0]), vec!["D7".to_string()]);
        assert_eq!(ed.undo_len(), n + 1);
        ed.undo();
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "D1");
        // empty clears the mark: the tag shows the placeholder again
        let mut lane = lane_edit(&mut ed, TagHost::Opening(d));
        lane.tag_edit.as_mut().unwrap().mark = "  ".into();
        lane.finish_tag_edit(&mut ed, true);
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "");
        assert_eq!(tag_lines(&ed.tags[0]), vec!["?".to_string()]);
    }

    /// A double click on the plan label of a room with no tag edits its number and name in
    /// place: one undo step, through the same tag text write as a room tag.
    #[test]
    fn double_click_on_an_untagged_room_label_edits_number_and_name() {
        let mut ed = Editor::new_in_memory().unwrap();
        room(&mut ed);
        crate::tools::room::place_all(&mut ed).unwrap();
        let r = ed.rooms[0].clone();
        assert!(ed.tags.is_empty(), "the room has no tag element");
        let ctx = egui::Context::default();
        let label = egui::Rect::from_center_size(egui::pos2(300.0, 200.0), egui::vec2(80.0, 30.0));
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new(crate::plan_view::ROOM_LABEL_HITS), vec![(r.id, label)])
        });
        let to_w = |p: Pos2| v2(p.x as f64 / 100.0, p.y as f64 / 100.0);
        let mut lane = crate::modify_tools::Lane::default();
        // beside the label: nothing opens
        assert!(!lane.begin_room_label_edit(&ctx, &mut ed, Some(egui::pos2(10.0, 10.0)), &to_w));
        assert!(lane.tag_edit.is_none());
        assert!(lane.begin_room_label_edit(&ctx, &mut ed, Some(egui::pos2(310.0, 205.0)), &to_w));
        let e = lane.tag_edit.as_mut().expect("the label opens the edit");
        assert!(e.is_room());
        assert_eq!((e.mark.as_str(), e.name.as_str()), (r.number.as_str(), r.name.as_str()));
        e.mark = "B.12".into();
        e.name = "Kitchen".into();
        let n = ed.undo_len();
        lane.finish_tag_edit(&mut ed, true);
        let now = ed.rooms.iter().find(|x| x.id == r.id).unwrap();
        assert_eq!((now.number.as_str(), now.name.as_str()), ("B.12", "Kitchen"));
        assert_eq!(ed.undo_len(), n + 1, "one undo step");
        ed.undo();
        let back = ed.rooms.iter().find(|x| x.id == r.id).unwrap();
        assert_eq!((back.number.as_str(), back.name.as_str()), (r.number.as_str(), r.name.as_str()));
    }

    #[test]
    fn esc_cancels_tag_edit() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (_, d) = room(&mut ed);
        ed.model.set_mark(TagHost::Opening(d), "D1").unwrap();
        let mut lane = lane_edit(&mut ed, TagHost::Opening(d));
        lane.tag_edit.as_mut().unwrap().mark = "ZZ".into();
        let n = ed.undo_len();
        lane.finish_tag_edit(&mut ed, false);
        assert!(lane.tag_edit.is_none());
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "D1");
        assert_eq!(ed.undo_len(), n);
        // an unchanged Enter writes nothing either
        let mut lane = lane_edit(&mut ed, TagHost::Opening(d));
        lane.finish_tag_edit(&mut ed, true);
        assert_eq!(ed.undo_len(), n);
    }

    #[test]
    fn duplicate_mark_warns_and_writes() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, d) = room(&mut ed);
        let mk = |along: f64| ddc_model::OpeningSpec {
            along,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        };
        let d2 = ed.model.add_opening(s, &mk(3.0)).unwrap();
        let d3 = ed.model.add_opening(s, &mk(4.5)).unwrap();
        ed.model.set_mark(TagHost::Opening(d2), "D12").unwrap();
        ed.model.set_mark(TagHost::Opening(d3), "D12").unwrap();
        ed.reload().unwrap();
        let mut lane = lane_edit(&mut ed, TagHost::Opening(d));
        let e = lane.tag_edit.as_mut().unwrap();
        e.mark = "D12".into();
        let w = e.warning(&ed).expect("warning");
        assert!(w.contains("D12") && w.contains('2'), "{w}");
        // a free mark has no warning
        e.mark = "D99".into();
        assert!(e.warning(&ed).is_none());
        e.mark = "D12".into();
        lane.finish_tag_edit(&mut ed, true);
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "D12");
    }

    #[test]
    fn room_tag_edits_number_and_name() {
        let mut ed = Editor::new_in_memory().unwrap();
        room(&mut ed);
        let rid = ed
            .model
            .add_room(&ddc_model::RoomSpec {
                level: ed.level,
                name: "Old".into(),
                number: "1".into(),
                point: (3.0, 2.0),
                height: 2.7,
            })
            .unwrap();
        ed.reload().unwrap();
        let mut lane = lane_edit(&mut ed, TagHost::Room(rid));
        let e = lane.tag_edit.as_mut().unwrap();
        assert!(e.is_room());
        assert_eq!((e.mark.as_str(), e.name.as_str()), ("1", "Old"));
        e.mark = "205".into();
        e.name = "Hall".into();
        let n = ed.undo_len();
        lane.finish_tag_edit(&mut ed, true);
        assert_eq!(ed.undo_len(), n + 1);
        let t = ed.tags.iter().find(|t| t.spec.host == TagHost::Room(rid)).unwrap();
        assert_eq!(tag_lines(t)[0], "205 Hall");
        ed.undo();
        let t = ed.tags.iter().find(|t| t.spec.host == TagHost::Room(rid)).unwrap();
        assert_eq!(tag_lines(t)[0], "1 Old");
    }

    #[test]
    fn wall_tag_is_read_only_and_pinned_host_is_locked() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, d) = room(&mut ed);
        let lv = ed.level;
        ed.model.tag_element(lv, TagHost::Wall(s), false).unwrap();
        ed.model.tag_element(lv, TagHost::Opening(d), false).unwrap();
        ed.reload().unwrap();
        let wall_tag = tag_of(&ed, TagHost::Wall(s));
        assert!(TagEdit::begin(&ed, wall_tag).is_err());
        let door_tag = tag_of(&ed, TagHost::Opening(d));
        assert!(TagEdit::begin(&ed, door_tag).is_ok());
        ed.model.pin(&[("opening", d)]).unwrap();
        assert!(TagEdit::begin(&ed, door_tag).is_err());
        // a lock set while the field is open still refuses the write and keeps the value
        ed.model.unpin(&[("opening", d)]).unwrap();
        let mut e = TagEdit::begin(&ed, door_tag).unwrap();
        e.mark = "X1".into();
        ed.model.pin(&[("opening", d)]).unwrap();
        assert!(matches!(e.commit(&mut ed), AnnOut::Error(_)));
        assert_eq!(ed.model.mark(TagHost::Opening(d)).unwrap(), "");
    }
}
