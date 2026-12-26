// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Markups drawn in a level plan, a section, a drafting view or the 3D view. One tool is armed
//! from the issues window; the first click fixes the place, every point after it stays there.
//! The shape joins the picked issue or makes a new one: one undo step (`remarks`).

use std::cell::RefCell;

use ddc_geom::{v2, V2};
use ddc_model::{AnnoView, Markup, MarkupKind, MarkupQuery, MarkupSpace, Topic};
use egui::{Color32, Pos2, Rect, Stroke};

use crate::editor::Editor;
use crate::remarks::{self, Cmd};
use crate::status::Severity;

/// A markup being drawn outside the sheets.
#[derive(Clone, Debug, PartialEq)]
pub struct Sketch {
    pub kind: MarkupKind,
    /// Fixed by the first click.
    pub space: Option<MarkupSpace>,
    pub pts: Vec<[f64; 3]>,
    pub text: String,
    pub issue: Option<i64>,
}

thread_local! {
    static ARM: RefCell<Option<Sketch>> = const { RefCell::new(None) };
}

fn t(key: &str) -> String {
    crate::tr_in(crate::ui_lang(), key, &[])
}

/// Arms `kind`; the next clicks in a plan, a section, a drafting view or the 3D view place it.
pub fn arm(ed: &mut Editor, kind: MarkupKind, text: &str, issue: Option<i64>) {
    ARM.with(|a| *a.borrow_mut() = Some(Sketch { kind, space: None, pts: vec![], text: text.trim().to_string(), issue }));
    ed.status = Some(t("markup.view.hint"));
}

pub fn armed() -> bool {
    ARM.with(|a| a.borrow().is_some())
}

pub fn cancel(ed: &mut Editor) {
    ARM.with(|a| a.borrow_mut().take());
    ed.status = None;
}

/// The markup place of an annotation view; a legend takes none.
pub fn space_of(v: AnnoView) -> Option<MarkupSpace> {
    match v {
        AnnoView::Plan(l) => Some(MarkupSpace::Plan(l)),
        AnnoView::Section(i) => Some(MarkupSpace::View(i)),
        AnnoView::Drafting(i) => Some(MarkupSpace::Drafting(i)),
        AnnoView::Legend(_) => None,
    }
}

/// Points before a kind is placed by itself; None: Enter or a double click places it.
fn auto_count(k: MarkupKind) -> Option<usize> {
    match k {
        MarkupKind::Text | MarkupKind::Stamp => Some(1),
        MarkupKind::Arrow | MarkupKind::DimCheck => Some(2),
        MarkupKind::Cloud | MarkupKind::Freehand => None,
    }
}

/// The value a dimension check states, read from its words with the decimal mark of the UI.
pub(crate) fn stated(text: &str) -> Option<f64> {
    let s: String = text.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect();
    let mark = ddc_ui::numparse::DecimalMark::for_lang(crate::ui_lang());
    ddc_ui::numparse::parse(s.trim_matches(|c| c == '.' || c == ','), mark).ok()
}

/// The checked shape of a sketch; the reason in words when it cannot be one.
pub(crate) fn shape(d: &Sketch, space: MarkupSpace, author: &str) -> Result<Markup, String> {
    let mut m = Markup::new(d.kind, space, d.pts.clone());
    m.text = d.text.clone();
    m.author = author.to_string();
    if d.kind == MarkupKind::DimCheck {
        m.stated = stated(&d.text);
    }
    m.checked().map_err(|_| {
        if matches!(d.kind, MarkupKind::Text | MarkupKind::Stamp) && d.text.trim().is_empty() {
            t("sheets.redline.need_text")
        } else {
            t("sheets.redline.few")
        }
    })
}

/// Keeps `m`: on issue `issue` when it still exists, else on a new issue named after it.
pub(crate) fn keep(ed: &mut Editor, m: Markup, issue: Option<i64>) -> Result<i64, String> {
    let id = match issue.filter(|id| ed.model.topic_exists(*id)) {
        Some(id) => {
            let mut all = ed.model.topic_get(id).map_err(|e| e.to_string())?.markups;
            all.push(m);
            remarks::apply(ed, Cmd::Markups { id, shapes: all })?
        }
        None => {
            let title = if m.text.trim().is_empty() { t(&format!("issues.mark.kind.{}", m.kind.word())) } else { m.text.clone() };
            let mut tp = Topic::new(&title);
            tp.author = m.author.clone();
            tp.source = "markup".into();
            tp.markups = vec![m];
            remarks::apply(ed, Cmd::Add(Box::new(tp)))?
        }
    };
    crate::issues_ui::mark_dirty();
    Ok(id)
}

/// One point at `p` in `space`; `done` places the shape (Enter, a double click). True when
/// the click belonged to the tool.
pub(crate) fn step(ed: &mut Editor, space: MarkupSpace, p: Option<[f64; 3]>, done: bool) -> bool {
    let Some(mut d) = ARM.with(|a| a.borrow().clone()) else { return false };
    if d.space.is_some_and(|s| s != space) {
        return false;
    }
    if let Some(p) = p {
        d.space = Some(space);
        d.pts.push(p);
    }
    let finish = done || auto_count(d.kind).is_some_and(|n| d.pts.len() >= n);
    if !finish {
        ARM.with(|a| *a.borrow_mut() = Some(d));
        return true;
    }
    let author = crate::issues_ui::author();
    let res = shape(&d, space, &author).and_then(|m| keep(ed, m, d.issue));
    match res {
        Ok(_) => {
            ARM.with(|a| a.borrow_mut().take());
            ed.status = None;
        }
        Err(e) => {
            ed.say(Severity::Error, e);
            // a shape short of points keeps drawing; a refused one starts again
            if auto_count(d.kind).is_some() {
                d.pts.clear();
                d.space = None;
            }
            ARM.with(|a| *a.borrow_mut() = Some(d));
        }
    }
    true
}

/// Open markups of `space` and the shape being drawn there, in a 2D view; with the tool armed
/// it takes the clicks of the view.
#[allow(clippy::too_many_arguments)]
pub fn view_frame(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    ed: &mut Editor,
    to_s: &dyn Fn(V2) -> Pos2,
    view: AnnoView,
) {
    let Some(space) = space_of(view) else { return };
    let s2 = |p: [f64; 2]| to_s(v2(p[0], p[1]));
    for r in open_in(ed, space) {
        paint2(painter, &s2, &r);
    }
    if !armed() {
        return;
    }
    // the inverse of the view transform: Y up, the same scale on both axes
    let (o, ex) = (to_s(v2(0.0, 0.0)), to_s(v2(1.0, 0.0)));
    let ppm = f64::from((ex - o).length()).max(1e-9);
    let to_m = |p: Pos2| [f64::from(p.x - o.x) / ppm, f64::from(o.y - p.y) / ppm, 0.0];
    let resp = ui.interact(rect, ui.id().with("markup_tool"), egui::Sense::click());
    let keys = !ui.ctx().wants_keyboard_input();
    if keys && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel(ed);
        return;
    }
    let enter = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let click = if resp.double_clicked() { None } else { resp.clicked().then(|| resp.interact_pointer_pos()).flatten() };
    if click.is_some() || enter || resp.double_clicked() {
        step(ed, space, click.map(to_m), enter || resp.double_clicked());
    }
    if let Some(m) = preview(space, resp.hover_pos().map(to_m)) {
        paint2(painter, &s2, &m);
    }
}

/// The 3D view: open model markups, the shape being drawn, and with the tool armed the click
/// at `p` (the surface under the pointer, else the level plane). True when the tool took it.
pub fn frame3d(
    ui: &egui::Ui,
    painter: &egui::Painter,
    ed: &mut Editor,
    click: bool,
    p: Option<[f64; 3]>,
    to_s: &dyn Fn([f64; 3]) -> Option<Pos2>,
) -> bool {
    for r in open_in(ed, MarkupSpace::Model) {
        paint3(painter, to_s, &r);
    }
    if !armed() {
        return false;
    }
    let keys = !ui.ctx().wants_keyboard_input();
    if keys && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel(ed);
        return true;
    }
    let enter = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if (click && p.is_some()) || enter {
        step(ed, MarkupSpace::Model, if click { p } else { None }, enter);
    }
    if let Some(m) = preview(MarkupSpace::Model, p) {
        paint3(painter, to_s, &m);
    }
    true
}

/// The sketch as it would be with `at` as its next point, when it is drawn in `space`.
fn preview(space: MarkupSpace, at: Option<[f64; 3]>) -> Option<Markup> {
    let mut d = ARM.with(|a| a.borrow().clone())?;
    if d.space.is_some_and(|s| s != space) {
        return None;
    }
    d.pts.extend(at);
    shape(&d, space, "").ok()
}

fn open_in(ed: &Editor, space: MarkupSpace) -> Vec<Markup> {
    let at = hash_of(&space);
    ed.model.read_cached("open_markups", at, 0, || Ok(open_rows(ed, space))).unwrap_or_default()
}

fn hash_of(v: &impl std::hash::Hash) -> i64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish() as i64
}

fn open_rows(ed: &Editor, space: MarkupSpace) -> Vec<Markup> {
    let q = MarkupQuery { space: Some(space), ..Default::default() };
    ed.model
        .markup_find(&q)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| !matches!(r.status.as_str(), "resolved" | "closed"))
        .map(|r| r.markup)
        .collect()
}

fn colour(m: &Markup) -> Color32 {
    Color32::from_rgb(m.rgb[0], m.rgb[1], m.rgb[2])
}

fn words(m: &Markup) -> String {
    m.label(|v| format!("{v:.3}"))
}

/// A 2D markup: strokes and words in the plane of its view.
fn paint2(painter: &egui::Painter, to_s: &dyn Fn([f64; 2]) -> Pos2, m: &Markup) {
    crate::sheet_view::redline::paint(painter, to_s, m, 1.5);
}

/// A model markup: its segments and words at the first point.
fn paint3(painter: &egui::Painter, to_s: &dyn Fn([f64; 3]) -> Option<Pos2>, m: &Markup) {
    let col = colour(m);
    for (a, b) in m.lines3d() {
        if let (Some(a), Some(b)) = (to_s(a), to_s(b)) {
            painter.line_segment([a, b], Stroke::new(2.0, col));
        }
    }
    let w = words(m);
    if let (false, Some(p)) = (w.is_empty(), m.pts.first().and_then(|p| to_s(*p))) {
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::BODY);
        painter.text(p, egui::Align2::LEFT_BOTTOM, w, font, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_click_fixes_the_place_and_the_shape_lands_on_one_issue() {
        let mut ed = Editor::new_in_memory().unwrap();
        arm(&mut ed, MarkupKind::Arrow, "", None);
        assert!(step(&mut ed, MarkupSpace::Plan(1), Some([0.0, 0.0, 0.0]), false));
        assert!(!step(&mut ed, MarkupSpace::Model, Some([1.0, 0.0, 0.0]), false), "another view does not take it");
        assert!(step(&mut ed, MarkupSpace::Plan(1), Some([2.0, 0.0, 0.0]), false));
        assert!(!armed(), "an arrow is placed by its second point");
        let rows = ed.model.markup_find(&MarkupQuery::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].markup.space, MarkupSpace::Plan(1));
        let id = rows[0].issue;

        // a 3D cloud on the same issue: points until Enter
        arm(&mut ed, MarkupKind::Cloud, "", Some(id));
        for p in [[0.0, 0.0, 3.0], [4.0, 0.0, 3.0], [4.0, 2.0, 3.0]] {
            step(&mut ed, MarkupSpace::Model, Some(p), false);
        }
        assert!(armed());
        step(&mut ed, MarkupSpace::Model, None, true);
        let t = ed.model.topic_get(id).unwrap();
        assert_eq!(t.markups.len(), 2);
        assert!(t.markups[1].lines3d().len() > 3, "a level ring in the model gets its arcs");
        ed.undo();
        assert_eq!(ed.model.topic_get(id).unwrap().markups.len(), 1, "one undo step");
    }

    #[test]
    fn a_short_shape_keeps_drawing_and_a_bare_stamp_says_why() {
        let mut ed = Editor::new_in_memory().unwrap();
        arm(&mut ed, MarkupKind::Freehand, "", None);
        step(&mut ed, MarkupSpace::Drafting(2), Some([0.0, 0.0, 0.0]), false);
        step(&mut ed, MarkupSpace::Drafting(2), None, true);
        assert!(armed(), "one point is not a stroke: still drawing");
        cancel(&mut ed);
        arm(&mut ed, MarkupKind::Stamp, " ", None);
        step(&mut ed, MarkupSpace::View(5), Some([1.0, 1.0, 0.0]), false);
        assert!(armed(), "refused, ready to start again");
        assert!(ed.model.markup_find(&MarkupQuery::default()).unwrap().is_empty());
        cancel(&mut ed);
    }
}
