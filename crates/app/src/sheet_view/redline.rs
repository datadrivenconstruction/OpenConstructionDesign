// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Markups drawn on the open sheet: clicks give the points in sheet mm, the shape is kept on an
//! issue (a new one, or the issue picked in the issues window) as one undo step. Open markups
//! of the sheet are drawn over it in their own colour.

use super::*;
use crate::units::Units;
use ddc_model::{Markup, MarkupKind, MarkupQuery, MarkupSpace};

/// A markup being drawn on the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub kind: MarkupKind,
    pub pts: Vec<[f64; 2]>,
    /// Words of a text, a stamp or a dimension check (the value it should read).
    pub text: String,
    /// Issue that takes the shape; None makes a new issue.
    pub issue: Option<i64>,
}

/// Starts drawing `kind` on the open sheet; false when no sheet is open.
pub fn arm(ed: &mut Editor, ru: bool, kind: MarkupKind, text: &str, issue: Option<i64>) -> bool {
    let on = with(|s| {
        if s.active.is_none() {
            return false;
        }
        s.cloud = None;
        s.redline = Some(Draft { kind, pts: vec![], text: text.trim().to_string(), issue });
        s.sel.clear();
        s.active_vp = None;
        true
    });
    if on {
        ed.status = Some(msg(ru, "sheets.redline.hint", &[]));
    }
    on
}

/// Points a kind takes before it is placed by itself; None: Enter or a double click places it.
fn auto_count(k: MarkupKind) -> Option<usize> {
    match k {
        MarkupKind::Text | MarkupKind::Stamp => Some(1),
        MarkupKind::Arrow | MarkupKind::DimCheck => Some(2),
        MarkupKind::Cloud | MarkupKind::Freehand => None,
    }
}

/// The value a dimension check states, paper mm.
fn stated(text: &str, u: Units, ru: bool) -> Option<f64> {
    let m = crate::markup_tool::stated_len(text, u, crate::units::flag_mark(ru))?;
    Some((m * 1e9).round() / 1e6)
}

/// Scale of the view the points of a dimension check lie on: the topmost one holding most of
/// them; None on bare paper.
fn scale_under(placed: &[io::Placed], pts: &[[f64; 2]]) -> Option<f64> {
    let held = |r: &[f64; 4]| pts.iter().filter(|p| p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3]).count();
    placed
        .iter()
        .filter(|p| matches!(p.kind, PlacedKind::Viewport(_)) && p.scale > 0.0)
        .map(|p| (held(&p.rect), p.scale))
        .filter(|x| x.0 > 0)
        .max_by_key(|x| x.0)
        .map(|x| x.1)
}

/// The words state the real size; on the sheet it is compared at the scale of the view.
fn at_scale(mut m: Markup, scale: Option<f64>) -> Markup {
    if m.kind == MarkupKind::DimCheck {
        m.scale = scale;
        m.stated = m.stated.map(|s| s / scale.unwrap_or(1.0));
    }
    m
}

/// The shape of a finished draft on sheet `sheet`, checked; the reason when it cannot be one.
pub(super) fn shape(ru: bool, sheet: i64, d: &Draft, author: &str, u: Units) -> Result<Markup, String> {
    let mut m = Markup::new(d.kind, MarkupSpace::Sheet(sheet), d.pts.iter().map(|p| [p[0], p[1], 0.0]).collect());
    m.text = d.text.clone();
    m.author = author.to_string();
    if d.kind == MarkupKind::DimCheck {
        m.stated = stated(&d.text, u, ru);
    }
    m.checked().map_err(|_| {
        if matches!(d.kind, MarkupKind::Text | MarkupKind::Stamp) && d.text.trim().is_empty() {
            msg(ru, "sheets.redline.need_text", &[])
        } else {
            msg(ru, "sheets.redline.few", &[])
        }
    })
}

/// Keeps the shape: on the picked issue, or on a new issue named after it.
fn finish(ed: &mut Editor, ru: bool, sheet: i64, d: &Draft) -> Result<(), String> {
    finish_at(ed, ru, sheet, d, None)
}

/// [`finish`] over a view drawn at 1:`scale`.
fn finish_at(ed: &mut Editor, ru: bool, sheet: i64, d: &Draft, scale: Option<f64>) -> Result<(), String> {
    let author = crate::issues_ui::author();
    let m = at_scale(shape(ru, sheet, d, &author, ed.tool.units)?, scale);
    match d.issue.filter(|id| ed.model.topic_exists(*id)) {
        Some(id) => {
            let mut all = ed.model.topic_get(id).map_err(|e| e.in_words())?.markups;
            all.push(m);
            crate::remarks::apply(ed, crate::remarks::Cmd::Markups { id, shapes: all })?;
        }
        None => {
            let title = if d.text.trim().is_empty() { msg(ru, &format!("issues.mark.kind.{}", d.kind.word()), &[]) } else { d.text.clone() };
            let mut t = ddc_model::Topic::new(&title);
            t.author = author;
            t.source = "markup".into();
            t.markups = vec![m];
            crate::remarks::apply(ed, crate::remarks::Cmd::Add(Box::new(t)))?;
        }
    }
    crate::issues_ui::mark_dirty();
    Ok(())
}

/// Clicks add points; the shape is placed when it has its points, or by Enter or a double
/// click; Backspace and Escape take back a point, Escape with none left ends the tool.
#[allow(clippy::too_many_arguments)]
pub(super) fn canvas(
    ui: &egui::Ui,
    ed: &mut Editor,
    st: &mut Sheets,
    sheet: i64,
    placed: &[io::Placed],
    resp: &egui::Response,
    to_m: &dyn Fn(Pos2) -> [f64; 2],
    to_s: &dyn Fn([f64; 2]) -> Pos2,
    painter: &egui::Painter,
    ru: bool,
) {
    let Some(d) = st.redline.as_mut() else { return };
    let keys = !crate::shell::pane_focus::keys_taken(ui.ctx());
    if keys && ui.input(|i| i.key_pressed(egui::Key::Backspace)) {
        d.pts.pop();
    }
    if keys && ui.input(|i| i.key_pressed(egui::Key::Escape)) && d.pts.pop().is_none() {
        st.redline = None;
        ed.status = None;
        return;
    }
    let mut done = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if resp.double_clicked() {
        done = true;
    } else if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            d.pts.push(to_m(p));
        }
    }
    if auto_count(d.kind).is_some_and(|n| d.pts.len() >= n) {
        done = true;
    }
    // the shape as it would be with the pointer as the next point
    let mut preview = d.clone();
    if let Some(h) = resp.hover_pos().filter(|_| !done) {
        preview.pts.push(to_m(h));
    }
    if let Ok(m) = shape(ru, sheet, &preview, "", ed.tool.units) {
        let m = at_scale(m, scale_under(placed, &preview.pts));
        paint(painter, to_s, &m, 1.0, ed.tool.units);
    }
    if done {
        let d = st.redline.take().unwrap_or_else(|| preview.clone());
        match finish_at(ed, ru, sheet, &d, scale_under(placed, &d.pts)) {
            Ok(()) => ed.status = None,
            Err(e) => {
                ed.say(Severity::Error, e);
                // a shape short of points keeps drawing; a refused one starts again
                st.redline = Some(Draft { pts: if auto_count(d.kind).is_some() { vec![] } else { d.pts.clone() }, ..d });
            }
        }
    }
}

/// Every open markup of sheet `sheet` over the drawing.
pub(super) fn draw_open(ed: &Editor, sheet: i64, to_s: &dyn Fn([f64; 2]) -> Pos2, painter: &egui::Painter) {
    let q = MarkupQuery { space: Some(MarkupSpace::Sheet(sheet)), ..Default::default() };
    for r in ed.model.markup_find(&q).unwrap_or_default() {
        if !matches!(r.status.as_str(), "resolved" | "closed") {
            paint(painter, to_s, &r.markup, 1.0, ed.tool.units);
        }
    }
}

/// Paints one markup; `px_per_mm` comes from the transform.
pub(crate) fn paint(painter: &egui::Painter, to_s: &dyn Fn([f64; 2]) -> Pos2, m: &Markup, width: f32, u: Units) {
    let col = Color32::from_rgb(m.rgb[0], m.rgb[1], m.rgb[2]);
    let px = (to_s([m.size, 0.0]).x - to_s([0.0, 0.0]).x).abs().max(1.0);
    for s in m.strokes() {
        let mut pts: Vec<Pos2> = s.pts.iter().map(|p| to_s(*p)).collect();
        if s.closed && pts.len() > 2 {
            pts.push(pts[0]);
        }
        painter.add(egui::Shape::line(pts, Stroke::new(width.max(px * 0.05), col)));
    }
    let label = crate::markup_tool::label(m, u);
    if label.is_empty() {
        return;
    }
    let (anchor, align, h) = match m.kind {
        MarkupKind::Stamp | MarkupKind::Text => (m.pts[0], egui::Align2::CENTER_CENTER, px),
        MarkupKind::DimCheck => {
            let (a, b) = (m.pts[0], m.pts[1]);
            ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, 0.0], egui::Align2::CENTER_BOTTOM, px * 0.5)
        }
        MarkupKind::Freehand => (m.pts[m.pts.len() - 1], egui::Align2::LEFT_BOTTOM, px * 0.5),
        MarkupKind::Arrow | MarkupKind::Cloud => (m.pts[0], egui::Align2::LEFT_BOTTOM, px * 0.5),
    };
    painter.text(to_s([anchor[0], anchor[1]]), align, label, egui::FontId::proportional(h.clamp(6.0, 96.0)), col);
}

/// One markup of every kind spread over the sheet, as a user draws them; with `drawing` an
/// arrow is left half drawn. Gives the issue of the first.
pub(super) fn demo(ed: &mut Editor, ru: bool, sheet: i64, drawing: bool) -> Result<Option<i64>, String> {
    let (w, h) = ddc_io::sheets::sheet_size(&ed.model, sheet).map_err(|e| e.0)?;
    let at = |fx: f64, fy: f64| [w * fx, h * fy];
    let word = |k: MarkupKind| msg(ru, &format!("issues.mark.kind.{}", k.word()), &[]);
    let drafts = [
        (MarkupKind::Cloud, vec![at(0.30, 0.35), at(0.55, 0.65)], String::new()),
        (MarkupKind::Arrow, vec![at(0.62, 0.80), at(0.52, 0.62)], word(MarkupKind::Arrow)),
        (MarkupKind::Text, vec![at(0.66, 0.82)], word(MarkupKind::Text)),
        (MarkupKind::Freehand, vec![at(0.12, 0.20), at(0.16, 0.26), at(0.22, 0.22), at(0.27, 0.28)], String::new()),
        (MarkupKind::DimCheck, vec![at(0.30, 0.25), at(0.55, 0.25)], String::new()),
        (MarkupKind::Stamp, vec![at(0.80, 0.18)], word(MarkupKind::Stamp)),
    ];
    let mut first = None;
    for (kind, pts, text) in drafts {
        let d = Draft { kind, pts, text, issue: first };
        finish(ed, ru, sheet, &d)?;
        if first.is_none() {
            first = ed.model.markup_find(&MarkupQuery::default()).map_err(|e| e.to_string())?.first().map(|r| r.issue);
        }
    }
    if drawing {
        with(|s| s.redline = Some(Draft { kind: MarkupKind::Arrow, pts: vec![at(0.75, 0.55)], text: String::new(), issue: first }));
    }
    Ok(first)
}

/// Markups in the plan of the sheet's level and in the model around the drawn part, and an
/// arrow half drawn in 3D: the pictures of the view tools.
pub(super) fn demo_views(ed: &mut Editor, sheet: i64) -> Result<(), String> {
    let vps = ed.model.viewports(sheet).map_err(|e| e.to_string())?;
    let Some((_, def)) = vps.into_iter().find(|v| matches!(v.1.view, ViewRef::Plan { .. })) else {
        return Ok(());
    };
    let ViewRef::Plan { level, .. } = def.view else { return Ok(()) };
    let e = io::view_drawing(&ed.model, &def).map(|d| io::extent(&d)).map_err(|e| e.to_string())?;
    let (w, h) = (e[2] - e[0], e[3] - e[1]);
    let at = |fx: f64, fy: f64, z: f64| [e[0] + w * fx, e[1] + h * fy, z];
    let plan = MarkupSpace::Plan(level);
    let mut cloud = Markup::new(MarkupKind::Cloud, plan, vec![at(0.3, 0.3, 0.0), at(0.7, 0.7, 0.0)]);
    cloud.size = (w.min(h) * 0.06).max(0.05);
    let mut dim = Markup::new(MarkupKind::DimCheck, plan, vec![at(0.3, 0.2, 0.0), at(0.7, 0.2, 0.0)]);
    dim.size = cloud.size;
    let z = ed.model.level_list().map_err(|e| e.to_string())?.iter().find(|l| l.0 == level).map_or(0.0, |l| l.2) + 1.5;
    let ring = Markup::new(MarkupKind::Cloud, MarkupSpace::Model, vec![at(0.2, 0.2, z), at(0.8, 0.2, z), at(0.8, 0.8, z), at(0.2, 0.8, z)]);
    let author = crate::issues_ui::author();
    let mut first = None;
    for m in [cloud, dim, ring] {
        let m = Markup { author: author.clone(), ..m }.checked().map_err(|e| e.to_string())?;
        first = Some(crate::markup_tool::keep(ed, m, first)?);
    }
    crate::markup_tool::arm(ed, MarkupKind::Arrow, "", first);
    crate::markup_tool::step(ed, MarkupSpace::Model, Some(at(0.5, 0.5, z + 1.0)), false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(kind: MarkupKind, pts: &[[f64; 2]], text: &str) -> Draft {
        Draft { kind, pts: pts.to_vec(), text: text.into(), issue: None }
    }

    #[test]
    fn a_drawn_shape_is_checked_and_says_why_not() {
        let ok = shape(false, 4, &draft(MarkupKind::Arrow, &[[0.0, 0.0], [10.0, 0.0]], ""), "Ann", Units::Metric).unwrap();
        assert_eq!((ok.space, ok.author.as_str()), (MarkupSpace::Sheet(4), "Ann"));
        let few = shape(false, 4, &draft(MarkupKind::Arrow, &[[0.0, 0.0]], ""), "", Units::Metric).unwrap_err();
        assert_eq!(few, msg(false, "sheets.redline.few", &[]));
        let bare = shape(false, 4, &draft(MarkupKind::Stamp, &[[1.0, 1.0]], " "), "", Units::Metric).unwrap_err();
        assert_eq!(bare, msg(false, "sheets.redline.need_text", &[]));
        let d = shape(false, 4, &draft(MarkupKind::DimCheck, &[[0.0, 0.0], [30.0, 40.0]], "should be 49.5"), "", Units::Metric).unwrap();
        assert_eq!((d.measured(), d.stated), (Some(50.0), Some(49.5)));
    }

    #[test]
    fn a_point_on_a_sheet_is_taken_back() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let mut st = Sheets { redline: Some(draft(MarkupKind::Cloud, &[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0]], "")), ..Default::default() };
        let ctx = egui::Context::default();
        let mut left = |key| {
            let ev = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let _ = ctx.run(egui::RawInput { events: vec![ev], ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = ui.interact(ui.max_rect(), egui::Id::new("sheet"), egui::Sense::click());
                    let painter = ui.painter().clone();
                    let to_m = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
                    let to_s = |p: [f64; 2]| Pos2::new(p[0] as f32, p[1] as f32);
                    canvas(ui, &mut ed, &mut st, sheet, &[], &resp, &to_m, &to_s, &painter, false);
                });
            });
            st.redline.as_ref().map(|d| d.pts.len())
        };
        assert_eq!(left(egui::Key::Backspace), Some(2));
        assert_eq!(left(egui::Key::Escape), Some(1));
        assert_eq!(left(egui::Key::Backspace), Some(0));
        assert_eq!(left(egui::Key::Backspace), Some(0));
        assert_eq!(left(egui::Key::Escape), None);
    }

    /// 30 mm on a view at 1:100 are the 3000 the drawing should read, and the note says so.
    #[test]
    fn a_dimension_check_compares_the_real_size_at_the_scale_of_its_view() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let view = |x: f64, scale: f64| io::Placed { kind: PlacedKind::Viewport(1), rect: [x, 0.0, 100.0, 100.0], model_c: [0.0; 2], scale };
        let placed = [view(0.0, 100.0), view(200.0, 50.0)];
        let d = draft(MarkupKind::DimCheck, &[[10.0, 10.0], [40.0, 10.0]], "3000");
        assert_eq!(scale_under(&placed, &d.pts), Some(100.0));
        assert_eq!(scale_under(&placed, &[[250.0, 10.0], [260.0, 10.0]]), Some(50.0));
        assert_eq!(scale_under(&placed, &[[150.0, 10.0], [160.0, 10.0]]), None, "bare paper");
        finish_at(&mut ed, false, sheet, &d, Some(100.0)).unwrap();
        let m = ed.model.markup_find(&MarkupQuery::default()).unwrap().remove(0).markup;
        assert_eq!(m.dim_ok(1e-6), Some(true), "{:?} {:?}", m.measured(), m.stated);
        let real = crate::units::format_length(3.0, Units::Metric);
        assert_eq!(crate::markup_tool::label(&m, Units::Metric), format!("3000 ({real} = {real})"));
        // the words are read once: other project units change the writing, not the lengths
        let feet = crate::units::format_length(3.0, Units::Imperial);
        assert_eq!(crate::markup_tool::label(&m, Units::Imperial), format!("3000 ({feet} = {feet})"));
    }

    #[test]
    fn a_sheet_markup_is_one_undo_step_on_a_new_or_the_picked_issue() {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        finish(&mut ed, false, a, &draft(MarkupKind::Stamp, &[[50.0, 50.0]], "approved")).unwrap();
        let rows = ed.model.markup_find(&MarkupQuery::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "approved");
        let id = rows[0].issue;
        let d = Draft { issue: Some(id), ..draft(MarkupKind::Cloud, &[[0.0, 0.0], [20.0, 20.0]], "") };
        finish(&mut ed, false, a, &d).unwrap();
        assert_eq!(ed.model.topic_get(id).unwrap().markups.len(), 2, "added to the picked issue");
        ed.undo();
        assert_eq!(ed.model.topic_get(id).unwrap().markups.len(), 1, "one undo step takes the shape back");
        ed.redo();
        let back = ed.model.topic_get(id).unwrap().markups;
        assert_eq!(back.len(), 2);
        assert!(!back[1].guid.is_empty());
    }
}
