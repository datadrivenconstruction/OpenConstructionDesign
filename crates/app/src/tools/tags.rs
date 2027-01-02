// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags as elements: TG, a tag by click (door/window → wall → room under the cursor),
//! head dragging, Delete removes the tag under the cursor; TA — "Tag all" with category
//! selection and a counter of new tags; NU — click numbering (number +1 per click, each
//! click is one undo step); AD — dimension chains along the selected walls (no selection — whole level).
//! A tag shows "?" for an empty number. Plan tag drawing — [`draw_tags`].

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn, Sel};
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{Tag, TagCat, TagFmt, TagHost, ViewKey};
use egui::{self, Color32, Pos2, Stroke};
use std::collections::HashMap;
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

/// Outline of the plan symbol of every component of the level.
fn comp_hulls(ed: &Editor) -> Arc<HashMap<i64, Vec<V2>>> {
    let (m, level) = (&ed.model, ed.level);
    let read = || -> Result<_, ddc_model::Error> {
        let mut pts: HashMap<i64, Vec<V2>> = HashMap::new();
        for p in m.components_plan(level, m.view_lod(ViewKey::Plan(level))?)? {
            if let ddc_model::ViewPrim::Edge { element, a, b, .. } = p {
                pts.entry(element).or_default().extend([v2(a.0, a.1), v2(b.0, b.1)]);
            }
        }
        Ok(Arc::new(pts.into_iter().map(|(id, p)| (id, crate::editor::bodies::hull(p))).collect()))
    };
    m.read_cached("tag_comp_hulls", level, 0, read).unwrap_or_default()
}

/// The component drawn at `p` and how far its outline is; the family of a door or window stands
/// for its opening.
fn comp_at(ed: &Editor, p: V2, r: f64) -> Option<(TagHost, f64)> {
    let fills = ed.model.opening_fills().unwrap_or_default();
    let hulls = comp_hulls(ed);
    let near = |id: i64| {
        // a door's symbol covers its swing: the opening itself is picked in its wall
        let rings = match hulls.get(&id).filter(|_| !fills.contains_key(&id)) {
            Some(h) => vec![h.clone()],
            None => ed.big.outlines(Sel::Comp(id)),
        };
        let d = rings.iter().filter(|o| o.len() >= 3).fold(f64::MAX, |best, o| {
            if crate::selection::inside_poly(p, o) {
                return 0.0;
            }
            let edges = (0..o.len()).map(|i| (crate::snap::closest_on_segment(p, o[i], o[(i + 1) % o.len()]).0 - p).len());
            edges.fold(best, f64::min)
        });
        let size = rings.iter().map(|o| ddc_geom::poly::area(o).abs()).sum::<f64>();
        (id, d, size)
    };
    let comps = ed.big.plan_sels(ed.level).into_iter().filter_map(|s| match s {
        Sel::Comp(id) => Some(near(id)),
        _ => None,
    });
    // a chair under a table: the smaller one
    let (id, d, _) = comps.filter(|c| c.1 <= r).min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))?;
    Some((fills.get(&id).map_or(TagHost::Comp(id), |o| TagHost::Opening(*o)), d))
}

/// Tag host under the point: opening, component, wall, a component close by, room.
pub fn host_at(ed: &Editor, p: V2, r: f64) -> Option<TagHost> {
    if let Some(o) = super::distribute::opening_at(ed, p, r) {
        return Some(TagHost::Opening(o));
    }
    let comp = comp_at(ed, p, r);
    if let Some((h, _)) = comp.filter(|c| c.1 <= 0.0) {
        return Some(h);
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
            let d = (w.nearest(p) - p).len();
            (d - t / 2.0, w.id)
        })
        .filter(|x| x.0 <= r)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, id)) = wall {
        return Some(TagHost::Wall(id));
    }
    if let Some((h, _)) = comp {
        return Some(h);
    }
    ed.room_pick(p).map(TagHost::Room)
}

/// Walls of lower levels the plan cuts, and the outlines of the symbols of their openings.
fn through_shapes(ed: &Editor) -> Arc<Vec<(TagHost, Vec<V2>)>> {
    use ddc_model::ViewPrim as Vp;
    let (m, level) = (&ed.model, ed.level);
    let read = || -> Result<_, ddc_model::Error> {
        let mut out: Vec<(TagHost, Vec<V2>)> = vec![];
        let mut open: std::collections::BTreeMap<i64, Vec<V2>> = Default::default();
        for p in m.walls_through(level, m.plan_view_range(level).cut)? {
            match p {
                Vp::Cut { wall, ring, .. } => out.push((TagHost::Wall(wall), ring.into_iter().map(|q| v2(q.0, q.1)).collect())),
                Vp::DoorLeaf { opening, a, b, .. } | Vp::WindowLine { opening, a, b, .. } => {
                    open.entry(opening).or_default().extend([v2(a.0, a.1), v2(b.0, b.1)]);
                }
                Vp::DoorSwing { opening, center, radius, a0, a1, .. } => {
                    let sweep = (a1 - a0).rem_euclid(360.0);
                    let at = |k: i32| {
                        let t = (a0 + sweep * f64::from(k) / 12.0).to_radians();
                        v2(center.0 + radius * t.cos(), center.1 + radius * t.sin())
                    };
                    open.entry(opening).or_default().extend((0..=12).map(at));
                }
                _ => {}
            }
        }
        for (id, mut pts) in open {
            // the swing stands on one face of the wall: the gap through the wall counts too
            let f = m.opening_frame(id)?;
            let half = pts.iter().map(|q| (*q - f.mid).dot(f.along).abs()).fold(0.0, f64::max);
            let (u, n) = (f.along * half, f.left() * (f.thick / 2.0));
            pts.extend([f.mid - u - n, f.mid + u - n, f.mid + u + n, f.mid - u + n]);
            out.push((TagHost::Opening(id), crate::editor::bodies::hull(pts)));
        }
        Ok(Arc::new(out))
    };
    m.read_cached("tag_through", level, 0, read).unwrap_or_default()
}

/// Opening, else wall, of a lower level drawn at the point.
fn through_at(ed: &Editor, p: V2, r: f64) -> Option<TagHost> {
    let shapes = through_shapes(ed);
    let hit = |o: &[V2]| {
        o.len() >= 3 && crate::selection::inside_poly(p, o)
            || (0..o.len()).any(|i| (crate::snap::closest_on_segment(p, o[i], o[(i + 1) % o.len()]).0 - p).len() <= r)
    };
    let of = |opening: bool| shapes.iter().find(|s| matches!(s.0, TagHost::Opening(_)) == opening && hit(&s.1)).map(|s| s.0);
    of(true).or_else(|| of(false))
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

/// "D12 also on 2 doors": `mark` of `host` is used by another element of its group.
pub(crate) fn dup_warning(ed: &Editor, host: TagHost, mark: &str) -> Option<String> {
    let n = ed.model.other_marks(host, mark).ok()?;
    if n == 0 {
        return None;
    }
    let key = match host {
        TagHost::Room(_) => "tags.dup_room",
        TagHost::Opening(id) => match ed.openings.iter().find(|o| o.id == id).map(|o| o.kind) {
            Some(crate::opening_tool::Kind::Window) => "tags.dup_window",
            _ => "tags.dup_door",
        },
        _ => return None,
    };
    Some(crate::tr(key, &[("mark", mark.trim()), ("n", &n.to_string())]))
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
        dup_warning(ed, self.host, &self.mark)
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
            Err(e) => AnnOut::Error(crate::tr("tags.failed", &[("e", &e.in_words())])),
        }
    }
}

/// How a typed tag writes numbers on screen: the project's units, the interface's decimal mark.
fn screen_fmt() -> TagFmt {
    let word = |k: &str| crate::tr(k, &[]);
    TagFmt {
        imperial: crate::units::active_units() == crate::units::Units::Imperial,
        decimal: match crate::units::ui_decimal_mark() {
            crate::units::DecimalMark::Comma => ",",
            crate::units::DecimalMark::Point => ".",
        }
        .into(),
        mm: word("dlg.dw.unit.mm"),
        cm: word("dlg.dw.unit.cm"),
        m: word("dlg.dw.unit.m"),
    }
}

/// Tag labels: the lines of its type, else the built-in ones (first is number/mark, "?" when empty).
pub fn tag_lines(t: &Tag) -> Vec<String> {
    if t.text.rows.is_some() {
        let mut text = t.text.clone();
        // a finish of the catalogue has a name, one typed by hand is its own
        if let Some(f) = &mut text.finish {
            let key = format!("dset.finish.{f}");
            let name = crate::tr(&key, &[]);
            if name != key {
                *f = name;
            }
        }
        if let Some(l) = text.typed_lines(&screen_fmt()) {
            return l;
        }
    }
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

/// `px` of the usual tag brought to the text height of the tag's own style.
fn own_px(px: f32, t: &Tag) -> f32 {
    /// Height the usual tag size stands for, mm on paper.
    const USUAL_MM: f64 = 2.5;
    t.text.height_mm.map_or(px, |h| (px * (h / USUAL_MM) as f32).max(ddc_ui::theme::type_size::CAPTION))
}

/// Whether `q` lies on the head of `t`, turned as it is drawn, `k` times its size at 1:100 and grown
/// by `pad`, m.
pub(crate) fn on_head(t: &Tag, k: f64, q: V2, pad: f64) -> bool {
    let (w, h) = ddc_model::tag_size(t.cat, &t.text);
    let l = ddc_geom::turned_box::local(v2(t.head.0, t.head.1), t.angle, q);
    l.x.abs() <= w * k / 2.0 + pad && l.y.abs() <= h * k / 2.0 + pad
}

/// Tag under a plan point: head extent in metres (as in the model layout) plus the pick margin.
pub fn tag_at(ed: &Editor, p: V2, r: f64) -> Option<Tag> {
    ed.tags
        .iter()
        .find(|t| on_head(t, 1.0, p, r))
        .cloned()
}

/// Tool preview: the host under the cursor and what the click will affect.
pub fn draw_ann(
    p: &egui::Painter,
    ed: &Editor,
    a: &AnnTool,
    to_s: &dyn Fn(V2) -> Pos2,
    r: f64,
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
    if a.target(ed, a.cursor, r).is_none() {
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
    let usual = tag_px(to_s);
    for tag in tags {
        let px = own_px(usual, tag);
        let font = egui::FontId::proportional(px);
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
                // square as on the sheets
                p.rect_filled(r, 0.0, t.paper);
                p.rect_stroke(r, 0.0, st, egui::StrokeKind::Inside);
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
                if tag.text.rows.is_none() && tag_lines(tag).len() > 1 {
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
            AnnMode::Tag => match host_at(ed, p, r) {
                // a room is only what lies under the lines
                h @ (None | Some(TagHost::Room(_))) => through_at(ed, p, r).or(h),
                h => h,
            },
            AnnMode::Number => host_at(ed, p, r),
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
                    Err(e) => AnnOut::Error(crate::tr("sketch_edit.tag_fail", &[("e", &e.in_words())])),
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
                        let mut said = crate::tr("sketch_edit.num_ok", &[("s", &s), ("next", &self.next)]);
                        if let Some(w) = dup_warning(ed, h, &s) {
                            said = format!("{said} \u{b7} {w}");
                        }
                        AnnOut::Done(said)
                    }
                    Err(e) => AnnOut::Error(crate::tr("sketch_edit.num_fail", &[("e", &e.in_words())])),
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
            Err(e) => AnnOut::Error(e.in_words()),
        }
    }

    pub fn delete(&mut self, ed: &mut Editor, id: i64) -> AnnOut {
        match ed.run_op(OpFn(Arc::new(move |m| m.delete_tag(id)))) {
            Ok(()) => AnnOut::Done(crate::tr("sketch_edit.tag_deleted", &[])),
            Err(e) => AnnOut::Error(e.in_words()),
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
    /// The view to tag; None: the plan of the current level.
    pub view: Option<ViewKey>,
    /// What was selected when the window opened, and whether only that is tagged.
    pub picked: Vec<TagHost>,
    pub only: bool,
    /// The ticks before "only selected" was switched on.
    pub ticks: Vec<bool>,
    /// Count of untagged elements per category and the (revision, view, only) it was computed for.
    pub counts: Vec<usize>,
    pub counted: Option<(u64, ViewKey, bool)>,
}

impl Default for TagAllDlg {
    fn default() -> Self {
        Self {
            cats: vec![
                (TagCat::Door, true),
                (TagCat::Window, true),
                (TagCat::Room, true),
                (TagCat::Wall, false),
                (TagCat::Comp, false),
            ],
            leader: false,
            view: None,
            picked: vec![],
            only: false,
            ticks: vec![],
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
    pub fn target(&self, ed: &Editor) -> ViewKey {
        self.view.unwrap_or(ViewKey::Plan(ed.level))
    }

    /// Recount untagged elements only after a model edit or a change of view (not every frame:
    /// a section is drawn for its count).
    pub fn refresh(&mut self, ed: &Editor) {
        let view = self.target(ed);
        let key = (ed.revision, view, self.only);
        if self.counted != Some(key) {
            let cats: Vec<TagCat> = self.cats.iter().map(|c| c.0).collect();
            self.counts = if self.only {
                let count = |c: &TagCat| self.hosts(&ed.model, view, &[*c]).map_or(0, |v| v.len());
                cats.iter().map(count).collect()
            } else {
                let found = ed.model.untagged_counts(view, &cats).unwrap_or_default();
                cats.iter().map(|c| found.get(c).copied().unwrap_or(0)).collect()
            };
            self.counted = Some(key);
        }
    }

    /// Takes the selection for "only selected"; the family of a door or window stands for its opening.
    pub fn pick(&mut self, ed: &Editor) {
        let fills = ed.model.opening_fills().unwrap_or_default();
        let host = |s: &Sel| match *s {
            Sel::Wall(id) => Some(TagHost::Wall(id)),
            Sel::Opening(id) => Some(TagHost::Opening(id)),
            Sel::Room(id) => Some(TagHost::Room(id)),
            Sel::Comp(id) => Some(fills.get(&id).map_or(TagHost::Comp(id), |o| TagHost::Opening(*o))),
            _ => None,
        };
        self.picked = ed.selection.iter().filter_map(host).collect();
    }

    /// Switches to the selected elements, whose categories are ticked, or back to the ticks before.
    pub fn set_only(&mut self, ed: &Editor, on: bool) {
        if on && !self.only {
            self.ticks = self.cats.iter().map(|c| c.1).collect();
        }
        self.only = on;
        self.refresh(ed);
        if on {
            for (c, n) in self.cats.iter_mut().zip(&self.counts) {
                c.1 = *n > 0;
            }
        } else {
            for (c, was) in self.cats.iter_mut().zip(self.ticks.drain(..)) {
                c.1 = was;
            }
        }
    }

    /// The elements to tag: what the view shows without a tag, of `cats` and of the selection.
    fn hosts(&self, m: &ddc_model::Model, view: ViewKey, cats: &[TagCat]) -> Result<Vec<TagHost>, ddc_model::Error> {
        let mut v = m.untagged_in(view, cats)?;
        v.retain(|h| !self.only || self.picked.contains(h));
        Ok(v)
    }

    pub fn chosen(&self) -> Vec<TagCat> {
        self.cats.iter().filter(|c| c.1).map(|c| c.0).collect()
    }

    /// The labels of the level not placed by hand, set clear of each other and of the plan.
    pub fn arrange(&self, ed: &mut Editor) -> AnnOut {
        // offered for plans only
        let ViewKey::Plan(lv) = self.target(ed) else {
            return AnnOut::Done(crate::tr("sketch_edit.arranged", &[("n", "0")]));
        };
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let moved = n.clone();
        let f = OpFn(Arc::new(move |m| m.arrange_labels(lv).map(|k| moved.store(k, std::sync::atomic::Ordering::Relaxed))));
        match ed.run_op(f) {
            Ok(()) => {
                let n = n.load(std::sync::atomic::Ordering::Relaxed);
                AnnOut::Done(crate::tr("sketch_edit.arranged", &[("n", &n.to_string())]))
            }
            Err(e) => AnnOut::Error(crate::tr("sketch_edit.tag_all_fail", &[("e", &e.in_words())])),
        }
    }

    pub fn commit(&self, ed: &mut Editor) -> AnnOut {
        let (view, cats, leader) = (self.target(ed), self.chosen(), self.leader);
        let hosts = match self.hosts(&ed.model, view, &cats) {
            Ok(v) => v,
            Err(e) => return AnnOut::Error(crate::tr("sketch_edit.tag_all_fail", &[("e", &e.in_words())])),
        };
        let n = hosts.len();
        if n == 0 {
            return AnnOut::Done(crate::tr("sketch_edit.tag_all_done", &[]));
        }
        let only = self.only;
        let f = OpFn(Arc::new(move |m| {
            let made = if only { m.tag_hosts_in(view, &hosts, leader) } else { m.tag_all_in(view, &cats, leader) };
            made.map(|_| ())
        }));
        match ed.run_op(f) {
            Ok(()) => AnnOut::Done(crate::tr("sketch_edit.tag_all_ok", &[("n", &n.to_string())])),
            Err(e) => AnnOut::Error(crate::tr("sketch_edit.tag_all_fail", &[("e", &e.in_words())])),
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
        OpFn(Arc::new(move |m| m.dimension_level(lv).map(|_| ())))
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
        Err(e) => AnnOut::Error(crate::tr("sketch_edit.dims_fail", &[("e", &e.in_words())])),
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
    fn a_turned_tag_is_picked_where_it_is_drawn() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (_, d) = room(&mut ed);
        let (lv, h) = (ed.level, TagHost::Opening(d));
        ed.run_op(OpFn(Arc::new(move |m| m.set_mark(h, "D-100-200")))).unwrap();
        ed.run_op(OpFn(Arc::new(move |m| m.tag_element(lv, h, false).map(|_| ())))).unwrap();
        let mut t = ed.tags[0].clone();
        let (w, hh) = ddc_model::tag_size(t.cat, &t.text);
        assert!(w > 3.0 * hh);
        let head = v2(t.head.0, t.head.1);
        for angle in [std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_6, -std::f64::consts::FRAC_PI_6] {
            t.angle = angle;
            let along = v2(angle.cos(), angle.sin()) * (w * 0.45);
            let across = v2(-angle.sin(), angle.cos()) * (w * 0.45);
            assert!(on_head(&t, 1.0, head + along, 0.0) && !on_head(&t, 1.0, head + across, 0.0), "{angle}");
            ed.tags[0] = t.clone();
            assert!(tag_at(&ed, head + along, 0.0).is_some() && tag_at(&ed, head + across, 0.0).is_none(), "{angle}");
        }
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

    /// Furniture in a room is what the click means, not the room behind it.
    #[test]
    fn a_click_on_furniture_tags_the_furniture() {
        let mut ed = Editor::new_in_memory().unwrap();
        room(&mut ed);
        crate::tools::room::place_all(&mut ed).unwrap();
        let f = ed.model.load_library_family("Chair").unwrap();
        let ty = ed.model.comp_types(f).unwrap()[0].0;
        let c = ed.model.add_component(&ddc_model::CompSpec::at(ed.level, ty, 3.0, 2.0)).unwrap();
        ed.reload().unwrap();
        assert_eq!(host_at(&ed, v2(3.0, 2.0), 0.1), Some(TagHost::Comp(c)));
        assert!(matches!(host_at(&ed, v2(1.0, 3.0), 0.1), Some(TagHost::Room(_))), "beside it the room");
        let mut t = AnnTool::new(AnnMode::Tag);
        assert!(matches!(t.click(&mut ed, v2(3.0, 2.0), 0.1), AnnOut::Done(_)));
        assert_eq!(ed.model.tags(ed.level).unwrap()[0].spec.host, TagHost::Comp(c));
    }

    /// A table is tagged by a click anywhere on it, and leaves the wall it stands at to the wall.
    #[test]
    fn furniture_is_picked_by_its_drawn_outline() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (wall, _) = room(&mut ed);
        let f = ed.model.load_library_family("Table").unwrap();
        let ty = ed.model.comp_types(f).unwrap().into_iter().find(|t| t.1 == "1600x800").unwrap().0;
        let c = ed.model.add_component(&ddc_model::CompSpec::at(ed.level, ty, 3.5, 2.0)).unwrap();
        ed.reload().unwrap();
        let comp = Some(TagHost::Comp(c));
        assert_eq!(host_at(&ed, v2(4.2, 2.3), 0.05), comp, "0.7 m from the insertion point");
        assert_ne!(host_at(&ed, v2(4.5, 2.0), 0.05), comp, "past its edge");
        // moved to the wall: a click on the wall stays the wall's
        ed.model.move_elements(&[ddc_model::Target::Component(c)], (0.0, -1.5)).unwrap();
        ed.reload().unwrap();
        assert_eq!(host_at(&ed, v2(4.2, 0.6), 0.05), comp);
        assert_eq!(host_at(&ed, v2(4.2, 0.02), 0.05), Some(TagHost::Wall(wall)));
    }

    /// A door drawn from the level below takes a tag of the plan it is clicked on.
    #[test]
    fn a_door_of_the_level_below_is_tagged_where_it_is_drawn() {
        let mut ed = Editor::new_in_memory().unwrap();
        let low = ed.level;
        let ls = [ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 }];
        let wall_type = ed.model.add_wall_type("Two storeys", &ls).unwrap();
        let w = ddc_model::WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: low, base_offset: 0.0, height: 6.0, wall_type, offset0: None };
        let w = ed.model.add_wall(&w).unwrap();
        let hole = ddc_model::OpeningSpec { along: 2.0, width: 1.0, sill: 3.0, height: 2.1, kind: "door".into() };
        let door = ed.model.add_opening(w, &hole).unwrap();
        let up = ed.model.add_level("Upper", 3.0).unwrap();
        ed.reload().unwrap();
        ed.set_level(up);
        let mut t = AnnTool::new(AnnMode::Tag);
        assert_eq!(t.target(&ed, v2(5.0, 0.0), 0.05), Some(TagHost::Wall(w)));
        assert!(matches!(t.click(&mut ed, v2(2.5, 0.0), 0.05), AnnOut::Done(_)));
        let host = |ed: &Editor| ed.tags.iter().map(|t| (t.spec.host, t.spec.level)).collect::<Vec<_>>();
        assert_eq!(host(&ed), [(TagHost::Opening(door), up)]);
        assert!(matches!(t.click(&mut ed, v2(2.5, 0.0), 0.05), AnnOut::Error(_)), "tagged here already");
        ed.set_level(low);
        assert!(host(&ed).is_empty(), "the tag stays on its plan");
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

    /// Of four walls the two selected get a tag each, in one step; the door is left alone.
    #[test]
    fn the_selected_elements_are_tagged_at_once() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, d) = room(&mut ed);
        let other = ed.walls[1].id;
        ed.selection = vec![Sel::Wall(s), Sel::Wall(other)];
        let mut dlg = TagAllDlg::default();
        dlg.pick(&ed);
        dlg.refresh(&ed);
        let count = |dlg: &TagAllDlg, c| dlg.cats.iter().zip(&dlg.counts).find(|x| x.0 .0 == c).map(|x| *x.1);
        assert_eq!((count(&dlg, TagCat::Wall), count(&dlg, TagCat::Door)), (Some(4), Some(1)));
        dlg.set_only(&ed, true);
        assert_eq!((count(&dlg, TagCat::Wall), count(&dlg, TagCat::Door)), (Some(2), Some(0)));
        assert_eq!(dlg.chosen(), vec![TagCat::Wall]);
        let steps = ed.undo_len();
        assert!(matches!(dlg.commit(&mut ed), AnnOut::Done(_)));
        assert_eq!(ed.undo_len(), steps + 1);
        let hosts = |ed: &Editor| {
            let mut v: Vec<TagHost> = ed.model.tags(ed.level).unwrap().iter().map(|t| t.spec.host).collect();
            v.sort();
            v
        };
        let mut want = vec![TagHost::Wall(s), TagHost::Wall(other)];
        want.sort();
        assert_eq!(hosts(&ed), want);
        assert!(!hosts(&ed).contains(&TagHost::Opening(d)));
    }

    /// "Only selected" switched on and off again leaves the categories as they were ticked.
    #[test]
    fn switching_only_selected_off_brings_the_ticks_back() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, _) = room(&mut ed);
        ed.selection = vec![Sel::Wall(s)];
        let mut dlg = TagAllDlg::default();
        dlg.pick(&ed);
        dlg.cats[1].1 = false;
        let before = dlg.chosen();
        dlg.set_only(&ed, true);
        assert_eq!(dlg.chosen(), vec![TagCat::Wall]);
        dlg.set_only(&ed, false);
        assert_eq!(dlg.chosen(), before);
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
    fn a_room_number_used_twice_is_said_by_the_field_and_the_numbering_tool() {
        let mut ed = Editor::new_in_memory().unwrap();
        room(&mut ed);
        let mut add = |number: &str, x: f64| {
            let (level, name) = (ed.level, "R".to_string());
            let spec = ddc_model::RoomSpec { level, name, number: number.into(), point: (x, 2.0), height: 2.7 };
            ed.model.add_room(&spec).unwrap()
        };
        let (_, b) = (add("7", 2.0), add("8", 4.0));
        ed.reload().unwrap();
        let twice = crate::tr("tags.dup_room", &[("mark", "7"), ("n", "1")]);
        ed.edit_room(b, |s| s.number = "7".into());
        assert!(ed.status.as_deref().is_some_and(|s| s.contains(&twice)), "{:?}", ed.status);
        let mut t = AnnTool::new(AnnMode::Number);
        t.cat = NumCat::Room;
        t.next = "7".into();
        match t.click(&mut ed, v2(3.0, 2.0), 0.1) {
            AnnOut::Done(s) => assert!(s.contains(&twice), "{s}"),
            _ => panic!("numbered"),
        }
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
