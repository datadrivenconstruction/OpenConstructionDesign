// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Form rows: the one primitive behind every «label — field — unit» line of the app (Properties,
//! option bars, canvas bars, dialogs, AI tabs). A row has one fixed height; label, field, value
//! and unit sit on the row's centre line, numbers are right-aligned in tabular digits, units are
//! muted, and a read-only value is plain text where an editable one is a framed field.
use super::text::elide;
use crate::theme::{layout, space, Role};
use crate::Theme;
use egui::{pos2, vec2, Align, Color32, Galley, Layout, Rect, Response, Sense, Ui, UiBuilder};
use std::sync::Arc;

/// Height of every form row: the density control height and `space::XXS` of air above and
/// below, so two rows of fields never touch.
pub fn row_h(th: &Theme) -> f32 {
    th.d().control + 2.0 * space::XXS
}

/// Single-line width of `text` in the label font.
pub fn text_w(ui: &Ui, th: &Theme, text: &str) -> f32 {
    let font = th.font(Role::Body);
    ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER).size().x)
}

/// Label column of a panel or dialog: as wide as its widest label, within the Properties
/// limits, so every field of the panel starts at one x.
pub fn label_col_w(ui: &Ui, th: &Theme, labels: &[&str]) -> f32 {
    let widest = labels.iter().map(|l| text_w(ui, th, l)).fold(0.0, f32::max);
    widest.ceil().clamp(layout::PROP_KEY_MIN, layout::PROP_KEY_MAX)
}

/// Layout of a form row: it runs from the side the lines of the window start from.
pub fn row_layout(ui: &Ui) -> Layout {
    match ui.layout().prefer_right_to_left() {
        true => Layout::right_to_left(Align::Center),
        false => Layout::left_to_right(Align::Center),
    }
}

fn near_side(ui: &Ui) -> Align {
    if ui.layout().prefer_right_to_left() { Align::Max } else { Align::Min }
}

/// A fixed-height row laid out in reading order; every item is centred on the row's centre line.
/// Items keep their own width, so the row takes only what they need.
pub fn inline<R>(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    let h = row_h(th);
    let w = ui.available_width();
    let w = if w.is_finite() { w } else { 0.0 };
    ui.allocate_ui_with_layout(vec2(w, h), row_layout(ui), |ui| {
        ui.set_min_height(h);
        ui.set_max_height(h);
        ui.spacing_mut().interact_size.y = th.d().control;
        add(ui)
    })
    .inner
}

/// Paints `g` in a slot `w` wide and one control high, centred on the slot's centre line.
fn slot(ui: &mut Ui, th: &Theme, g: Arc<Galley>, w: f32, align: Align, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, th.d().control), Sense::hover());
    paint_line(ui, rect, g, align, color);
    resp
}

/// Paints one laid-out line inside `rect`, centred vertically and placed by `align`.
fn paint_line(ui: &Ui, rect: Rect, g: Arc<Galley>, align: Align, color: Color32) {
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - g.size().x / 2.0,
        Align::Max => rect.right() - g.size().x,
    };
    ui.painter().galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
}

/// Field label: secondary ink in the field font, one line, never wrapped. Wider than `max_w`
/// it ends with «…» and shows the whole text on hover.
pub fn label(ui: &mut Ui, th: &Theme, text: &str, max_w: f32) -> Response {
    let col = th.sem().text_secondary;
    let g = elide(ui, text, th.font(Role::Body), col, max_w);
    let cut = g.elided;
    let w = g.size().x;
    let resp = slot(ui, th, g, w, Align::Min, col);
    if cut {
        resp.on_hover_text(text)
    } else {
        resp
    }
}

/// Muted unit after a field or a value («mm», «m²»).
pub fn unit(ui: &mut Ui, th: &Theme, unit: &str) -> Response {
    let col = th.sem().text_secondary;
    let g = ui.painter().layout_no_wrap(unit.to_owned(), th.font(Role::Body), col);
    let w = g.size().x;
    slot(ui, th, g, w, Align::Min, col)
}

/// Read-only value: primary ink in tabular digits. Given a width `w` it is right-aligned where
/// an editable field of that width puts its text, but with no frame and no fill, so it never
/// reads as an input. One line always; a value wider than its slot ends with «…» and shows
/// whole on hover.
pub fn value(ui: &mut Ui, th: &Theme, text: &str, w: Option<f32>) -> Response {
    let col = th.sem().text_primary;
    let pad = th.d().pad_x;
    let max = w.map_or(f32::INFINITY, |w| (w - pad).max(1.0));
    let g = elide(ui, text, th.font(Role::Numeric), col, max);
    let cut = g.elided;
    let slot_w = w.unwrap_or(g.size().x);
    let (rect, resp) = ui.allocate_exact_size(vec2(slot_w, th.d().control), Sense::hover());
    let inner = if w.is_some() { rect.shrink2(vec2(pad, 0.0)) } else { rect };
    paint_line(ui, inner, g, Align::Max, col);
    if cut {
        resp.on_hover_text(text)
    } else {
        resp
    }
}

/// Paints a label on one line inside `rect` (centred vertically, at the near side), elided to its width;
/// the response carries the full text as tooltip when it was cut.
pub fn label_in(ui: &mut Ui, th: &Theme, rect: Rect, id: egui::Id, text: &str) -> Response {
    let col = th.sem().text_secondary;
    let g = elide(ui, text, th.font(Role::Body), col, rect.width());
    let cut = g.elided;
    paint_line(ui, rect, g, near_side(ui), col);
    let resp = ui.interact(rect, id, Sense::hover());
    if cut {
        resp.on_hover_text(text)
    } else {
        resp
    }
}

/// A form row's label in its column `rect`: one line on the row's centre line; a label wider
/// than the column breaks over lines downwards, its first line on the centre line, so it reads
/// whole. Returns its id and the rect it takes.
fn column_label(ui: &mut Ui, th: &Theme, rect: Rect, id: egui::Id, text: &str) -> (egui::Id, Rect) {
    let col = th.sem().text_secondary;
    let font = th.font(Role::Body);
    let one = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), col);
    if one.size().x <= rect.width() || rect.width() <= 0.0 {
        return (label_in(ui, th, rect, id, text).id, rect);
    }
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, col, rect.width());
    job.halign = near_side(ui);
    let x = if job.halign == Align::Max { rect.right() } else { rect.left() };
    let g = ui.fonts(|f| f.layout_job(job));
    let at = pos2(x, rect.center().y - one.size().y / 2.0);
    let used = g.rect.translate(at.to_vec2()).union(rect);
    ui.painter().galley(at, g, col);
    (ui.interact(used, id, Sense::hover()).id, used)
}

/// One form row across the available width: the label in a column of `label_w`, the fields
/// after it in reading order (read right to left the label stands at the right), everything on the row's centre line. `add` gets the field area and
/// the label's id (for `labelled_by`). Content taller than a row (a wrapped note) grows the
/// row downwards and keeps the label on the first line.
pub fn field_row<R>(
    ui: &mut Ui,
    th: &Theme,
    text: &str,
    label_w: f32,
    add: impl FnOnce(&mut Ui, egui::Id) -> R,
) -> R {
    let h = row_h(th);
    let w = ui.available_width();
    let w = if w.is_finite() { w } else { label_w + space::SM };
    let turned = ui.layout().prefer_right_to_left();
    let room = ui.available_rect_before_wrap();
    let left = if turned { room.right() - w } else { room.left() };
    let rect = Rect::from_min_size(pos2(left, room.top()), vec2(w, h));
    let lw = label_w.min(w).max(0.0);
    let (mut lrect, mut frect) = (rect, rect);
    if turned {
        lrect.min.x = rect.right() - lw;
        frect.max.x = (lrect.left() - space::SM).max(rect.left());
    } else {
        lrect.max.x = rect.left() + lw;
        frect.min.x = (lrect.right() + space::SM).min(rect.right());
    }
    let id = ui.id().with(("ddc.form.label", text));
    let (lid, shown) = column_label(ui, th, lrect, id, text);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(frect)
            .layout(row_layout(ui)),
    );
    child.spacing_mut().interact_size.y = th.d().control;
    let out = super::field::in_row_named(text, || add(&mut child, lid));
    // the row takes what it shows, so an auto-sized window does not grow to its limit
    ui.advance_cursor_after_rect(shown.union(child.min_rect()));
    out
}

/// Widest field of a form; a wider dialog leaves the rest empty on the right.
pub const FIELD_MAX_W: f32 = 240.0;

/// The columns of one form: labels in a column as wide as the widest label (on the 8 point
/// grid), every field at one x with one width, units in a column after the fields. Every row
/// of the form shares them, so the field edges line up whatever the label or the control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub label_w: f32,
    pub field_w: f32,
    pub unit_w: f32,
}

impl Form {
    /// Columns for `labels` and `units` in the width `ui` has left; the field takes what the
    /// label and unit columns leave, within `FIELD_MAX_W`.
    pub fn new(ui: &Ui, th: &Theme, labels: &[&str], units: &[&str]) -> Self {
        let step = space::SM;
        let label_w = (label_col_w(ui, th, labels) / step).ceil() * step;
        let unit = units.iter().map(|u| text_w(ui, th, u)).fold(0.0, f32::max);
        let unit_w = if unit > 0.0 { (unit / space::XS).ceil() * space::XS } else { 0.0 };
        let avail = ui.available_width();
        let avail = if avail.is_finite() { avail } else { label_w + FIELD_MAX_W * 2.0 };
        let room = avail - label_w - space::SM - unit_gap(unit_w);
        let field_w = room.clamp(crate::theme::control::FIELD_MIN_W, FIELD_MAX_W).floor();
        Self { label_w, field_w, unit_w }
    }

    /// One row: the label in its column, then `add` in the field column. `add` gets the
    /// label id (for `labelled_by`) and the field width.
    pub fn row<R>(
        &self,
        ui: &mut Ui,
        th: &Theme,
        label: &str,
        add: impl FnOnce(&mut Ui, egui::Id, f32) -> R,
    ) -> R {
        let w = self.field_w;
        field_row(ui, th, label, self.label_w, |ui, lid| {
            ui.spacing_mut().item_spacing.x = space::XS;
            add(ui, lid, w)
        })
    }

    /// The unit after a field: muted, in the form's unit column.
    pub fn unit(&self, ui: &mut Ui, th: &Theme, unit: &str) -> Response {
        let col = th.sem().text_secondary;
        let g = ui.painter().layout_no_wrap(unit.to_owned(), th.font(Role::Body), col);
        slot(ui, th, g, self.unit_w, near_side(ui), col)
    }
}

fn unit_gap(unit_w: f32) -> f32 {
    if unit_w > 0.0 {
        unit_w + space::XS
    } else {
        0.0
    }
}

/// True for text that is a number with at most a short unit («3 600», «18,00 m²», «−0,5 °»):
/// such text must never break over lines.
pub fn is_numeric_text(s: &str) -> bool {
    const MARKS: &str = " .,+-\u{2212}\u{a0}\u{202f}\u{d7}\u{b7}/:%\u{b0}'\"\u{b2}\u{b3}";
    let num = |c: char| c.is_ascii_digit() || MARKS.contains(c);
    let letters = s.chars().filter(|c| !num(*c)).count();
    s.chars().any(|c| c.is_ascii_digit()) && letters <= 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Density, Mode};

    fn run(add: impl FnOnce(&mut Ui)) {
        let ctx = crate::theme::headless_ctx();
        let mut add = Some(add);
        let _ = ctx.run(Default::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                if let Some(f) = add.take() {
                    f(ui);
                }
            });
        });
    }

    #[test]
    fn row_height_is_the_control_and_air_in_each_density() {
        for d in [Density::Compact, Density::Comfortable] {
            let th = Theme::new(Mode::Light, d);
            assert_eq!(row_h(&th), th.d().control + 4.0);
        }
    }

    #[test]
    fn label_field_value_and_unit_share_the_centre_line() {
        for d in [Density::Compact, Density::Comfortable] {
            let th = Theme::new(Mode::Dark, d);
            let mut rects = vec![];
            run(|ui| {
                inline(ui, &th, |ui| {
                    rects.push(label(ui, &th, "Height", 200.0).rect);
                    let mut s = "3 000".to_string();
                    let f = super::super::TextField::new(&mut s).width(80.0).show(ui, &th);
                    rects.push(f.response.rect);
                    rects.push(unit(ui, &th, "mm").rect);
                    rects.push(value(ui, &th, "6 000", Some(80.0)).rect);
                });
            });
            let c0 = rects[0].center().y;
            for r in &rects {
                assert!((r.center().y - c0).abs() <= 0.5, "{d:?}: {rects:?}");
            }
        }
    }

    #[test]
    fn field_row_puts_the_field_after_the_label_column() {
        let th = Theme::new(Mode::Light, Density::Compact);
        let mut got = None;
        run(|ui| {
            let top = ui.cursor().top();
            let r = field_row(ui, &th, "Offset", 120.0, |ui, _| {
                let mut s = "0".to_string();
                super::super::TextField::new(&mut s).width(80.0).show(ui, &th).response.rect
            });
            got = Some((top, r, ui.cursor().top()));
        });
        let (top, r, next) = got.unwrap();
        assert!(r.left() >= 120.0 + space::SM, "{r:?}");
        assert!((r.center().y - (top + row_h(&th) / 2.0)).abs() <= 0.5, "{r:?}");
        assert!(next >= top + row_h(&th), "{top} {next}");
    }

    /// Read right to left: the label at the right edge, the field left of it, the unit left of
    /// the field; a long label breaks in its column and moves nothing.
    #[test]
    fn a_row_read_right_to_left_starts_at_the_right() {
        let th = Theme::new(Mode::Light, Density::Compact);
        let ctx = crate::theme::headless_ctx();
        let mut got = vec![];
        let mut right = 0.0;
        let out = ctx.run(Default::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                    right = ui.max_rect().right();
                    for text in ["Offset", "Responsible department of the project"] {
                        got.push(field_row(ui, &th, text, 60.0, |ui, _| {
                            let mut s = "0".to_string();
                            let f = super::super::TextField::new(&mut s).width(80.0).show(ui, &th).response.rect;
                            (f, super::unit(ui, &th, "mm").rect)
                        }));
                    }
                });
            });
        });
        let labels: Vec<Rect> = (out.shapes.iter())
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().len() > 3 => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        for (l, (f, u)) in labels.iter().zip(&got) {
            assert!((right - l.right()).abs() < 2.0, "label {l:?}, edge {right}");
            assert!(l.left() >= right - 60.5 && (f.right() - (right - 60.0 - space::SM)).abs() <= 0.5, "{l:?} {f:?}");
            assert!(u.right() <= f.left(), "unit {u:?}, field {f:?}");
        }
    }

    #[test]
    fn a_label_wider_than_its_column_breaks_over_lines_and_keeps_the_field_in_place() {
        let th = Theme::new(Mode::Light, Density::Compact);
        let ctx = crate::theme::headless_ctx();
        let mut got = vec![];
        let out = ctx.run(Default::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                for text in ["Offset", "Responsible department of the project"] {
                    let top = ui.cursor().top();
                    let r = field_row(ui, &th, text, 60.0, |ui, _| {
                        let mut s = "0".to_string();
                        super::super::TextField::new(&mut s).width(80.0).show(ui, &th).response.rect
                    });
                    got.push((top, r, ui.cursor().top()));
                }
            });
        });
        let texts: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().all(|t| !t.galley.elided), "a label was cut");
        let long = texts.iter().find(|t| t.galley.text().starts_with("Responsible")).unwrap();
        let short = texts.iter().find(|t| t.galley.text() == "Offset").unwrap();
        assert!(long.galley.rows.len() > 1, "the long label stayed on one line");
        let ((t0, short_f, _), (t1, long_f, next)) = (got[0], got[1]);
        assert_eq!(short_f.left(), long_f.left(), "the field moved with the label");
        // the first line sits where a one-line label would: on the field's centre line
        assert!(((long.pos.y - t1) - (short.pos.y - t0)).abs() <= 0.5);
        assert!(next >= long.pos.y + long.galley.size().y, "the next row overlaps the label");
    }

    /// A text field, a list and a number with a unit under labels of different widths: one
    /// field x and width, labels before the fields, the unit after its field, rows on the grid.
    #[test]
    fn form_rows_share_one_field_column() {
        for d in [Density::Compact, Density::Comfortable] {
            let th = Theme::new(Mode::Light, d);
            let mut rects = vec![];
            let mut unit = egui::Rect::NOTHING;
            let mut form = None;
            run(|ui| {
                let labels = ["Name", "Drawing language", "Floor height"];
                let f = Form::new(ui, &th, &labels, &["m"]);
                let (mut a, mut sel, mut v) = ("x".to_string(), 0, 3.0);
                rects.push(f.row(ui, &th, labels[0], |ui, _, w| {
                    super::super::TextField::new(&mut a).width(w).show(ui, &th).rect
                }));
                rects.push(f.row(ui, &th, labels[1], |ui, _, w| {
                    super::super::dropdown(ui, &th, "f.list", &mut sel, &["a", "b"], Some(w)).rect
                }));
                rects.push(f.row(ui, &th, labels[2], |ui, _, w| {
                    let nf = super::super::NumberFormat::EN;
                    let r = super::super::NumberField::new("f.num", &mut v, nf).width(w).show(ui, &th).rect;
                    unit = f.unit(ui, &th, "m").rect;
                    r
                }));
                form = Some(f);
            });
            let f = form.unwrap();
            assert_eq!(f.label_w % space::SM, 0.0, "{d:?}: {f:?}");
            for r in &rects {
                assert!((r.left() - rects[0].left()).abs() <= 0.5, "{d:?}: {rects:?}");
                assert!((r.width() - f.field_w).abs() <= 0.5, "{d:?}: {rects:?}");
                assert!(r.left() >= f.label_w + space::SM - 0.5, "{d:?}: {r:?}");
            }
            assert!(unit.left() >= rects[2].right(), "{d:?}: unit {unit:?}");
            let gaps: Vec<f32> = rects.windows(2).map(|w| w[1].top() - w[0].top()).collect();
            assert!(gaps.iter().all(|g| (g - gaps[0]).abs() <= 0.5), "{d:?}: rows {gaps:?}");
        }
    }

    #[test]
    fn numbers_with_short_units_are_numeric_and_words_are_not() {
        let nums = ["3 600", "3,600 \u{43c}\u{b3}", "18,00 m\u{b2}", "6 000 mm \u{b7} 0,0\u{b0}"];
        for s in nums.into_iter().chain(["-0.5"]) {
            assert!(is_numeric_text(s), "{s}");
        }
        for s in ["Level 1", "\u{42d}\u{442}\u{430}\u{436} 1", "Walls", ""] {
            assert!(!is_numeric_text(s), "{s}");
        }
    }
}
