// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Markups drawn in a level plan, a section, a drafting view or the 3D view. One tool is armed
//! from the issues window; the first click fixes the place, every point after it stays there.
//! The shape joins the picked issue or makes a new one: one undo step (`remarks`).

use std::cell::{Cell, RefCell};

use ddc_geom::{v2, V2};
use ddc_model::{AnnoView, Markup, MarkupKind, MarkupQuery, MarkupSpace, Topic};
use egui::{Color32, Pos2, Rect, Stroke};

use crate::editor::Editor;
use crate::remarks::{self, Cmd};
use crate::shell::level_win::parse_elevation_lang;
use crate::status::Severity;
use crate::units::{format_length, DecimalMark, Units};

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
    /// Frames begun since a view that can draw the sketch was on screen.
    static UNSEEN: Cell<u8> = const { Cell::new(0) };
}

fn t(key: &str) -> String {
    crate::tr_in(crate::ui_lang(), key, &[])
}

/// Arms `kind`; the next clicks in a plan, a section, a drafting view or the 3D view place it.
pub fn arm(ed: &mut Editor, kind: MarkupKind, text: &str, issue: Option<i64>) {
    ARM.with(|a| *a.borrow_mut() = Some(Sketch { kind, space: None, pts: vec![], text: text.trim().to_string(), issue }));
    UNSEEN.set(0);
    ed.status = Some(t("markup.view.hint"));
}

pub fn armed() -> bool {
    ARM.with(|a| a.borrow().is_some())
}

/// Armed and on screen: a sketch waits, with its points, while no view shows it, and leaves the
/// keys and clicks to the views in front.
pub fn live() -> bool {
    armed() && UNSEEN.get() < 2
}

/// A frame begins.
pub fn next_frame() {
    UNSEEN.set(UNSEEN.get().saturating_add(1));
}

/// The sketch can take its next point in `space`; the view of it calls this in every frame.
fn shown_in(space: MarkupSpace) -> bool {
    let mine = ARM.with(|a| a.borrow().as_ref().is_some_and(|d| d.space.is_none_or(|s| s == space)));
    if mine {
        UNSEEN.set(0);
    }
    mine
}

pub fn cancel(ed: &mut Editor) {
    end();
    ed.status = None;
}

/// Another tool was started: the status line is that tool's.
pub fn end() {
    ARM.with(|a| a.borrow_mut().take());
}

/// Takes back the last point of the markup being drawn; false when it has none.
pub fn back() -> bool {
    ARM.with(|a| {
        let mut a = a.borrow_mut();
        let Some(d) = a.as_mut() else { return false };
        let took = d.pts.pop().is_some();
        if d.pts.is_empty() {
            d.space = None;
        }
        took
    })
}

/// Backspace takes back a point; Esc too, and with none left it ends the tool. The key is
/// consumed: a plan and a 3D view may stand side by side.
fn point_keys(ui: &egui::Ui, ed: &mut Editor) {
    let hit = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    if hit(egui::Key::Backspace) {
        back();
    }
    if hit(egui::Key::Escape) && !back() {
        cancel(ed);
    }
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

/// The length a dimension check states in its words, m: read as every typed length is (units,
/// feet and inches, the decimal mark). The reading with the most digits wins (`W1 = 3000`).
pub(crate) fn stated_len(text: &str, u: Units, mark: DecimalMark) -> Option<f64> {
    let text = &text.replace(['\u{2032}', '\u{2019}'], "'").replace(['\u{2033}', '\u{201d}'], "\"");
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).count();
    let mut best: Option<(usize, f64)> = None;
    let mut done = 0;
    // a hyphen after feet joins the inches; anywhere else it is a range or a mark, never a minus
    let dash = |c: char| matches!(c, '-' | '\u{2013}' | '\u{2212}');
    let feet = |s: &str| s.trim_end().ends_with('\'') || s.trim_end().ends_with("ft");
    for (i, c) in text.char_indices() {
        let signed = c == '+' && text[i + 1..].starts_with(|d: char| d.is_ascii_digit());
        if i < done || !(c.is_ascii_digit() || signed) {
            continue;
        }
        // the longest piece from here that reads
        let ends = text[i..].char_indices().map(|(k, d)| i + k + d.len_utf8()).collect::<Vec<_>>();
        let read = ends.iter().rev().find_map(|&j| {
            let piece = text[i..j].trim_end_matches(['.', ',', ' ']);
            if piece.char_indices().any(|(k, c)| dash(c) && !feet(&piece[..k])) {
                return None;
            }
            // `3000/3200` is two lengths, not a division; a fraction belongs to inches
            let inches = u == Units::Imperial || piece.contains(['\'', '"']) || piece.contains("in") || piece.contains("ft");
            if piece.contains('/') && !inches {
                return None;
            }
            parse_elevation_lang(piece, u, mark).filter(|v| *v > 0.0).map(|v| (i + piece.len(), digits(piece), v))
        });
        if let Some((j, n, v)) = read {
            // a number read only in part (`2,5` where the mark is a point) is another number
            let mut rest = text[j..].chars();
            if rest.next().is_some_and(|c| ".,/".contains(c)) && rest.next().is_some_and(|c| c.is_ascii_digit()) {
                let run = text[i..].trim_start_matches(|d: char| d.is_ascii_digit() || ".,/".contains(d));
                done = text.len() - run.len();
                continue;
            }
            done = j;
            // `3000-3200` states no single length; `W1 - 3000` is a mark and its length
            let second = text[j..].trim_start().strip_prefix(|c: char| dash(c) || c == '/').map(str::trim_start);
            let second = second.filter(|r| r.starts_with(|d: char| d.is_ascii_digit()));
            if let Some(r) = second.filter(|_| !text[..i].ends_with(char::is_alphabetic) && !feet(&text[..j])) {
                done = text.len() - r.trim_start_matches(|d: char| d.is_ascii_digit() || ".,'\"".contains(d)).len();
                continue;
            }
            if best.is_none_or(|b| n >= b.0) {
                best = Some((n, v));
            }
        }
    }
    best.map(|b| b.1)
}

/// The words of a markup with its lengths in the project units (a sheet's are paper mm, those of
/// a dimension check over a view are real).
pub(crate) fn label(m: &Markup, u: Units) -> String {
    let on_sheet = matches!(m.space, MarkupSpace::Sheet(_));
    if let Some(k) = m.real_unit() {
        return m.label(|v| format_length(v * k, u));
    }
    m.label(|v| match (on_sheet, u) {
        (true, Units::Metric) => format!("{v:.1}"),
        (true, Units::Imperial) => format_length(v / 1000.0, u),
        (false, _) => format_length(v, u),
    })
}

/// The checked shape of a sketch; the reason in words when it cannot be one.
pub(crate) fn shape(d: &Sketch, space: MarkupSpace, author: &str, u: Units) -> Result<Markup, String> {
    let mut m = Markup::new(d.kind, space, d.pts.clone());
    m.text = d.text.clone();
    m.author = author.to_string();
    if d.kind == MarkupKind::DimCheck {
        m.stated = stated_len(&d.text, u, crate::units::ui_decimal_mark());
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
    let res = shape(&d, space, &author, ed.tool.units).and_then(|m| keep(ed, m, d.issue));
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
    let u = ed.tool.units;
    for r in open_in(ed, space) {
        paint2(painter, &s2, &r, u);
    }
    if !shown_in(space) {
        return;
    }
    // the inverse of the view transform: Y up, the same scale on both axes
    let (o, ex) = (to_s(v2(0.0, 0.0)), to_s(v2(1.0, 0.0)));
    let ppm = f64::from((ex - o).length()).max(1e-9);
    let to_m = |p: Pos2| [f64::from(p.x - o.x) / ppm, f64::from(o.y - p.y) / ppm, 0.0];
    let resp = ui.interact(rect, ui.id().with("markup_tool"), egui::Sense::click());
    let keys = !crate::shell::pane_focus::keys_taken(ui.ctx());
    if keys {
        point_keys(ui, ed);
        if !armed() {
            return;
        }
    }
    let enter = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let click = if resp.double_clicked() { None } else { resp.clicked().then(|| resp.interact_pointer_pos()).flatten() };
    if click.is_some() || enter || resp.double_clicked() {
        step(ed, space, click.map(to_m), enter || resp.double_clicked());
    }
    if let Some(m) = preview(space, resp.hover_pos().map(to_m), u) {
        paint2(painter, &s2, &m, u);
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
    let u = ed.tool.units;
    for r in open_in(ed, MarkupSpace::Model) {
        paint3(painter, to_s, &r, u);
    }
    if !shown_in(MarkupSpace::Model) {
        return false;
    }
    let keys = !crate::shell::pane_focus::keys_taken(ui.ctx());
    if keys {
        point_keys(ui, ed);
        if !armed() {
            return true;
        }
    }
    let enter = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if (click && p.is_some()) || enter {
        step(ed, MarkupSpace::Model, if click { p } else { None }, enter);
    }
    if let Some(m) = preview(MarkupSpace::Model, p, u) {
        paint3(painter, to_s, &m, u);
    }
    true
}

/// The sketch as it would be with `at` as its next point, when it is drawn in `space`.
fn preview(space: MarkupSpace, at: Option<[f64; 3]>, u: Units) -> Option<Markup> {
    let mut d = ARM.with(|a| a.borrow().clone())?;
    if d.space.is_some_and(|s| s != space) {
        return None;
    }
    d.pts.extend(at);
    shape(&d, space, "", u).ok()
}

fn open_in(ed: &Editor, space: MarkupSpace) -> Vec<Markup> {
    let at = hash_of(&space);
    let read = || -> Result<_, ddc_model::Error> {
        let q = MarkupQuery { space: Some(space), ..Default::default() };
        let rows = ed.model.markup_find(&q)?;
        Ok(rows.into_iter().filter(|r| !matches!(r.status.as_str(), "resolved" | "closed")).map(|r| r.markup).collect::<Vec<Markup>>())
    };
    ed.model.read_cached("open_markups", at, 0, read).unwrap_or_default()
}

fn hash_of(v: &impl std::hash::Hash) -> i64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish() as i64
}

fn colour(m: &Markup) -> Color32 {
    Color32::from_rgb(m.rgb[0], m.rgb[1], m.rgb[2])
}

/// A 2D markup: strokes and words in the plane of its view.
fn paint2(painter: &egui::Painter, to_s: &dyn Fn([f64; 2]) -> Pos2, m: &Markup, u: Units) {
    crate::sheet_view::redline::paint(painter, to_s, m, 1.5, u);
}

/// A model markup: its segments and words at the first point.
fn paint3(painter: &egui::Painter, to_s: &dyn Fn([f64; 3]) -> Option<Pos2>, m: &Markup, u: Units) {
    let col = colour(m);
    for (a, b) in m.lines3d() {
        if let (Some(a), Some(b)) = (to_s(a), to_s(b)) {
            painter.line_segment([a, b], Stroke::new(2.0, col));
        }
    }
    let w = label(m, u);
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

    /// Backspace and Esc take back one point; with none left Esc ends the tool, Backspace does not.
    #[test]
    fn a_point_of_a_markup_is_taken_back() {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let view = AnnoView::Plan(level);
        let ctx = egui::Context::default();
        let press = |ed: &mut Editor, key| {
            let ev = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let raw = egui::RawInput { events: vec![ev], ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (rect, painter) = (ui.max_rect(), ui.painter().clone());
                    let to_s = |p: V2| Pos2::new(p.x as f32 * 50.0, -p.y as f32 * 50.0);
                    view_frame(ui, &painter, rect, ed, &to_s, view);
                });
            });
        };
        let left = || ARM.with(|a| a.borrow().as_ref().map(|d| (d.pts.len(), d.space.is_some())));
        arm(&mut ed, MarkupKind::Cloud, "", None);
        for x in [0.0, 1.0, 2.0] {
            step(&mut ed, MarkupSpace::Plan(level), Some([x, 0.0, 0.0]), false);
        }
        press(&mut ed, egui::Key::Backspace);
        assert_eq!(left(), Some((2, true)));
        press(&mut ed, egui::Key::Escape);
        assert_eq!(left(), Some((1, true)));
        press(&mut ed, egui::Key::Backspace);
        assert_eq!(left(), Some((0, false)), "no point left: any view may take the first one");
        press(&mut ed, egui::Key::Backspace);
        assert_eq!(left(), Some((0, false)));
        press(&mut ed, egui::Key::Escape);
        assert_eq!(left(), None);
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

#[cfg(test)]
mod stated_tests {
    use super::*;

    /// A check's words state a length in the project units, on a plan and on a sheet alike.
    #[test]
    fn a_check_reads_feet_units_and_the_decimal_mark() {
        let ft = 0.3048;
        let at = |t: &str, u, mark| stated_len(t, u, mark).map(|v| (v * 1e6).round() / 1e6);
        let (point, comma) = (DecimalMark::Point, DecimalMark::Comma);
        assert_eq!(at("12'6\"", Units::Imperial, point), Some((12.5_f64 * ft * 1e6).round() / 1e6));
        assert_eq!(at("should be 12 ft 6 in.", Units::Imperial, point), Some((12.5_f64 * ft * 1e6).round() / 1e6));
        assert_eq!(at("W1 = 3000", Units::Metric, point), Some(3.0));
        assert_eq!(at("wall 3000 mm", Units::Metric, point), Some(3.0));
        assert_eq!(at("2,5 m", Units::Metric, comma), Some(2.5));
        assert_eq!(at("check this", Units::Metric, point), None);
        assert_eq!(at("W-2500", Units::Metric, point), Some(2.5));
        assert_eq!(at("-2500", Units::Metric, point), Some(2.5));
        assert_eq!(at("3000-3200", Units::Metric, point), None);
        assert_eq!(at("3000 mm - 3200 mm", Units::Metric, point), None);
        assert_eq!(at("axis 1-2: 6000", Units::Metric, point), Some(6.0));
        assert_eq!(at("W1 - 3000", Units::Metric, point), Some(3.0));
    }

    /// Every writing of feet and inches states the same length, whatever the project units.
    #[test]
    fn every_writing_of_feet_and_inches_is_read() {
        let inch = 0.0254;
        for u in [Units::Imperial, Units::Metric] {
            for mark in [DecimalMark::Point, DecimalMark::Comma] {
                for (t, want) in [
                    ("12'6\"", 150.0),
                    ("12'-6\"", 150.0),
                    ("12' - 6\"", 150.0),
                    ("12\u{2032}6\u{2033}", 150.0),
                    ("12' 6 1/2\"", 150.5),
                    ("12'-6 1/2\"", 150.5),
                    ("6 1/2\"", 6.5),
                    ("must be 12' 6 1/2\"!", 150.5),
                ] {
                    let got = stated_len(t, u, mark).unwrap_or(f64::NAN);
                    assert!((got - want * inch).abs() < 1e-9, "{t} {u:?} {mark:?}: {got}");
                }
            }
        }
        for (t, mark, want) in [
            ("2500,5", DecimalMark::Comma, Some(2.5005)),
            ("2500.5", DecimalMark::Point, Some(2.5005)),
            ("2.5 m", DecimalMark::Point, Some(2.5)),
            ("2,5 m", DecimalMark::Comma, Some(2.5)),
            // a number that cannot be read whole states nothing
            ("2,5 m", DecimalMark::Point, None),
            ("3000/3200", DecimalMark::Point, None),
            ("3000 / 3200", DecimalMark::Point, None),
            // a date or a position number beside the length does not hide it
            ("12.05.2026: 3000", DecimalMark::Point, Some(3.0)),
            ("12.05.2026: 3000", DecimalMark::Comma, Some(3.0)),
            ("12.05.2026 3000", DecimalMark::Point, Some(3.0)),
            ("pos 1.2.3 = 3000", DecimalMark::Point, Some(3.0)),
            ("axis 1,2: 6000", DecimalMark::Point, Some(6.0)),
        ] {
            let got = stated_len(t, Units::Metric, mark);
            assert!(got.zip(want).map_or(got == want, |(a, b)| (a - b).abs() < 1e-9), "{t} {mark:?}: {got:?}");
        }
    }
}
