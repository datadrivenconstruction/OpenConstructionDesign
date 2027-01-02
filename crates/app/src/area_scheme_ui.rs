// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own area schemes on the plan: the coloured areas and the card that chooses a scheme, lists its
//! areas with what the user counts of them, and starts drawing one.
use crate::fault::Said as _;
use crate::area_plan_ui::{anchor, name, CARD_W, EDGE, MIN_H, SWATCH};
use crate::editor::{Editor, OpFn};
use crate::tr;
use crate::ui_kit::{self, Tokens};
use ddc_geom::{v2, V2};
use ddc_model::Model;
use ddc_ui::widgets::Button;
use egui::{Color32, Pos2, Sense, Stroke};
use std::sync::Arc;

/// What the plan of the level is to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Scheme(String),
    New,
    Din,
    Floor,
}

/// Dropdown of the project's schemes, the DIN 277 plan and the plain floor plan, with "New".
pub fn chooser(ui: &mut egui::Ui, ed: &Editor) -> Option<Choice> {
    let th = ddc_ui::theme::of(ui.ctx());
    let schemes = ed.model.area_schemes().unwrap_or_default();
    let now = ed.area_scheme.as_ref().and_then(|s| schemes.iter().position(|n| *n == s.scheme));
    let mut choices: Vec<Choice> = schemes.iter().cloned().map(Choice::Scheme).collect();
    choices.extend([Choice::Din, Choice::Floor]);
    let (din, floor) = (tr("area_plan.title", &[]), tr("help_sample.floor_plan", &[]));
    let mut items: Vec<&str> = schemes.iter().map(String::as_str).collect();
    items.extend([din.as_str(), floor.as_str()]);
    let was = now.unwrap_or(schemes.len());
    let mut sel = was;
    ddc_ui::widgets::field::in_row_named(&tr("area_scheme.title", &[]), || ddc_ui::widgets::field::dropdown(ui, &th, "area_scheme.choose", &mut sel, &items, Some(CARD_W - 2.0 * EDGE)));
    if Button::quiet(&tr("area_scheme.new", &[])).small().show(ui, &th).clicked() {
        return Some(Choice::New);
    }
    (sel != was).then(|| choices.swap_remove(sel))
}

pub fn choose(ed: &mut Editor, c: Choice) {
    let level = ed.level;
    let r = match c {
        Choice::Scheme(s) => ed.show_area_scheme(&s),
        Choice::New => ed.new_area_scheme(),
        Choice::Din => ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.set_area_plan(level, true)))),
        Choice::Floor => ed.show_floor_plan(),
    };
    if let Err(e) = r {
        ed.status = Some(crate::said(&e));
    }
}

/// The shown scheme's areas under the walls; the picked one outlined.
pub fn paint(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2, picked: Stroke) {
    let Some(s) = &ed.area_scheme else { return };
    for a in &s.areas {
        let rings: Vec<Vec<V2>> = a.rings.iter().map(|r| r.iter().map(|q| v2(q.0, q.1)).collect()).collect();
        let [r, g, b] = a.rgb;
        if let Some(sh) = crate::plan_view::region_fill(&rings, &[], to_s, Color32::from_rgba_unmultiplied(r, g, b, 150)) {
            p.add(sh);
        }
        let line = if ed.scheme_area == Some(a.id) { picked } else { Stroke::new(1.0, Color32::from_rgb(r / 2, g / 2, b / 2)) };
        for r in &rings {
            p.add(egui::Shape::closed_line(r.iter().map(|q| to_s(*q)).collect(), line));
        }
    }
}

/// A text field that gives its text once, when it is left with another one.
fn text(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, now: &str, width: f32) -> Option<String> {
    let id = ui.id().with(("area_scheme.text", salt));
    let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| now.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id.with("edit")).desired_width(width));
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let given_up = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let t = buf.trim();
        return (!given_up && !t.is_empty() && t != now).then(|| t.to_string());
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf));
    }
    None
}

enum Act {
    Choose(Choice),
    /// Select a room that is not counted.
    Show(i64),
    Rename(String),
    DeleteScheme,
    Pick(Option<i64>),
    Set(i64, String, f64),
    Delete(i64),
    Draw,
}

/// Draws the card at the top right of `rect` while the plan shows an own scheme.
pub fn legend(ui: &egui::Ui, ed: &mut Editor, rect: egui::Rect, t: &Tokens) {
    let Some(s) = ed.area_scheme.clone() else { return };
    let id = ui.id().with("area_scheme.legend");
    let size = ui.ctx().data(|d| d.get_temp::<egui::Vec2>(id.with("size"))).unwrap_or(egui::vec2(CARD_W, 240.0));
    let rect = crate::area_plan_ui::above_row(ui.ctx(), rect);
    let marks = crate::keep_clear::marks(ui.ctx());
    let taken = crate::keep_clear::of(&marks, &[crate::keep_clear::Mark::Row], rect);
    let at = anchor(rect, size, ddc_ui::i18n::rtl(), &taken);
    let mut act: Option<Act> = None;
    let shown = egui::Area::new(id).order(ddc_ui::z::Z::Canvas.order()).fixed_pos(at).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(CARD_W);
            let room = (rect.bottom() - EDGE - at.y - 2.0 * ui.spacing().item_spacing.y - 16.0).max(MIN_H / 2.0);
            egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| body(ui, ed, &s, t, &mut act));
        });
    });
    ui.ctx().data_mut(|d| d.insert_temp(id.with("size"), shown.response.rect.size()));
    if let Some(a) = act {
        run(ed, &s.scheme, a);
    }
}

/// The question before a scheme goes.
fn ask_id() -> egui::Id {
    egui::Id::new("area_scheme.ask_delete")
}

/// The question of the shown scheme, as its Delete button asks it; for pictures.
pub(crate) fn ask_shown(ctx: &egui::Context, ed: &Editor) {
    if let Some(s) = &ed.area_scheme {
        ui_kit::asking(ctx, ask_id(), &s.scheme, true);
    }
}

/// The scheme has an area on some level, or that cannot be read.
fn holds_areas(m: &Model, scheme: &str) -> bool {
    let empty = |level: i64| matches!(m.scheme_areas(scheme, level), Ok(a) if a.is_empty());
    m.level_list().map_or(true, |levels| levels.iter().any(|l| !empty(l.0)))
}

fn body(ui: &mut egui::Ui, ed: &Editor, s: &crate::editor::area_scheme::Shown, t: &Tokens, act: &mut Option<Act>) {
    let th = ddc_ui::theme::of(ui.ctx());
    let units = ed.tool.units;
    let area = |v: f64| crate::units::fmt_area_in(v, units);
    let ask = ask_id();
    if let Some(c) = chooser(ui, ed) {
        ui_kit::asked::<String>(ui.ctx(), ask);
        *act = Some(Act::Choose(c));
    }
    let mut pressed = false;
    ui.horizontal(|ui| {
        if let Some(n) = text(ui, &s.scheme, &s.scheme, 180.0) {
            *act = Some(Act::Rename(n));
        }
        if Button::quiet(&tr("drafting_view.delete", &[])).small().show(ui, &th).clicked() {
            if holds_areas(&ed.model, &s.scheme) {
                pressed = true;
            } else {
                *act = Some(Act::DeleteScheme);
            }
        }
    });
    if ui_kit::asking(ui.ctx(), ask, &s.scheme, pressed) {
        ui_kit::warn_note(ui, tr("area_scheme.delete_ask", &[("name", s.scheme.as_str())]));
        let answers = ui.horizontal_wrapped(|ui| {
            let yes = ui_kit::confirm_danger_button(ui, tr("drafting_view.delete", &[]), true).clicked();
            let no = Button::quiet(&tr("sheet_tools.keep", &[])).show(ui, &th).clicked();
            if yes {
                *act = Some(Act::DeleteScheme);
            }
            if yes || no {
                ui_kit::asked::<String>(ui.ctx(), ask);
            }
        });
        if pressed {
            answers.response.scroll_to_me(None);
        }
    }
    ui.add_space(ddc_ui::sem::space::XS);
    if s.areas.is_empty() {
        ui_kit::quiet_note(ui, tr("area_scheme.empty", &[]));
    }
    for a in &s.areas {
        let picked = ed.scheme_area == Some(a.id);
        let row = ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(SWATCH, SWATCH), Sense::hover());
            ui.painter().rect_filled(r, 2.0, Color32::from_rgb(a.rgb[0], a.rgb[1], a.rgb[2]));
            name(ui, a.name.clone());
            ui.with_layout(ui_kit::from_far_end(ui), |ui| ui.label(area(a.area())));
        });
        let resp = ui.interact(row.response.rect, ui.id().with(("scheme_area", a.id)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, picked, &a.name));
        if picked || resp.hovered() {
            ui.painter().rect_stroke(row.response.rect, 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
        }
        if resp.clicked() {
            *act = Some(Act::Pick((!picked).then_some(a.id)));
        }
        if !picked {
            continue;
        }
        if let Some(n) = text(ui, (a.id, &a.name), &a.name, 180.0) {
            *act = Some(Act::Set(a.id, n, a.share));
        }
        let mut share = a.share;
        let salt = egui::Id::new(("area_scheme.share", &s.scheme, a.id));
        ui_kit::props(ui, "scheme_area", |ui| {
            if ui_kit::kv_field(ui, salt, &tr("area_scheme.share", &[]), &mut share, ui_kit::NumKind::PCT, 0.0, 1000.0, "%") {
                *act = Some(Act::Set(a.id, a.name.clone(), share));
            }
        });
        if Button::quiet(&tr("drafting_view.delete", &[])).small().show(ui, &th).clicked() {
            *act = Some(Act::Delete(a.id));
        }
    }
    if Button::quiet(&tr("area_scheme.draw", &[])).small().show(ui, &th).clicked() {
        *act = Some(Act::Draw);
    }
    ui.separator();
    for (k, v) in [
        ("area_scheme.drawn", s.areas.iter().map(|a| a.area()).sum::<f64>()),
        ("area_scheme.counted", s.areas.iter().map(|a| a.counted()).sum::<f64>()),
    ] {
        ui.horizontal(|ui| {
            name(ui, tr(k, &[]));
            ui.with_layout(ui_kit::from_far_end(ui), |ui| ui.label(area(v)));
        });
    }
    if let Some(room) = crate::area_plan_ui::not_counted(ui, &s.not_counted, &area) {
        *act = Some(Act::Show(room));
    }
}

fn run(ed: &mut Editor, scheme: &str, act: Act) {
    let (level, s) = (ed.level, scheme.to_string());
    let op: Arc<dyn Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync> = match act {
        Act::Choose(c) => return choose(ed, c),
        Act::Draw => return crate::tools::scheme_area::start(ed, scheme),
        Act::Pick(id) => {
            ed.scheme_area = id;
            return;
        }
        Act::Show(room) => {
            ed.selection = vec![crate::editor::Sel::Room(room)];
            return;
        }
        Act::Rename(to) => Arc::new(move |m: &mut Model| m.rename_area_scheme(&s, &to)),
        Act::DeleteScheme => Arc::new(move |m: &mut Model| m.delete_area_scheme(&s)),
        Act::Set(id, name, share) => Arc::new(move |m: &mut Model| m.set_scheme_area(&s, level, id, &name, share)),
        Act::Delete(id) => Arc::new(move |m: &mut Model| m.delete_scheme_area(&s, level, id)),
    };
    // a tool drawing into the old name or a deleted scheme would only be refused
    if ed.model_tool().is_some_and(|a| a.opts.scheme.is_some()) {
        crate::interact::sessions::model_tool::stop(ed);
    }
    if let Err(e) = ed.run_op(OpFn(op)) {
        ed.status = Some(tr("geom.not_changed", &[("e", e.in_words().as_str())]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(ed: &mut Editor) {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let tok = crate::shell::tokens(&th);
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |ctx| {
                let _ = th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| legend(ui, ed, ui.max_rect(), &tok));
            });
        }
    }

    #[test]
    fn the_question_before_a_scheme_goes_closes_when_the_card_is_left() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        ed.toggle_area_scheme().unwrap();
        let shown = ed.area_scheme.clone().unwrap();
        let ctx = ddc_ui::theme::headless_ctx();
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let tok = crate::shell::tokens(&th);
        let ask = tr("area_scheme.delete_ask", &[("name", shown.scheme.as_str())]);
        let mut frame = |ed: &mut Editor| {
            let o = ctx.run(Default::default(), |ctx| {
                let _ = th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| legend(ui, ed, ui.max_rect(), &tok));
            });
            o.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == ask))
        };
        frame(&mut ed);
        assert!(!frame(&mut ed));
        ui_kit::asking(&ctx, ask_id(), &shown.scheme, true);
        frame(&mut ed);
        assert!(frame(&mut ed) && frame(&mut ed), "it stays while the card is shown");
        ed.area_scheme = None;
        frame(&mut ed);
        frame(&mut ed);
        ed.area_scheme = Some(shown);
        frame(&mut ed);
        assert!(!frame(&mut ed), "the card opened again asks nothing");
    }

    #[test]
    fn an_empty_scheme_says_in_its_card_what_to_do() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        ed.toggle_area_scheme().unwrap();
        assert!(ed.area_scheme.as_ref().unwrap().areas.is_empty());
        let ctx = ddc_ui::theme::headless_ctx();
        let tok = crate::ui_kit::light();
        let mut seen = false;
        for _ in 0..3 {
            let o = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| legend(ui, &mut ed, ui.max_rect(), &tok));
            });
            let empty = tr("area_scheme.empty", &[]);
            seen = o.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == empty));
        }
        assert!(seen);
    }

    #[test]
    fn only_a_scheme_with_areas_on_some_level_asks_before_it_goes() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        let s = ed.model.add_area_scheme("Rent").unwrap();
        assert!(!holds_areas(&ed.model, &s));
        let other = ed.model.add_level("Upper", 3000.0).unwrap();
        ed.model.add_scheme_area(&s, other, "One", 100.0, vec![vec![(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)]]).unwrap();
        assert!(other != ed.level && holds_areas(&ed.model, &s), "the areas of another level count");
    }

    #[test]
    fn the_card_edits_the_scheme_one_undo_step_each_and_drawing_it_changes_nothing() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        ed.toggle_area_scheme().unwrap();
        let s = ed.area_scheme.clone().unwrap().scheme;
        let level = ed.level;
        ed.model.add_scheme_area(&s, level, "One", 100.0, vec![vec![(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)]]).unwrap();
        ed.reload().unwrap();
        run(&mut ed, &s, Act::Pick(Some(1)));
        let undo0 = ed.undo_depth();
        draw(&mut ed);
        assert_eq!(ed.undo_depth(), undo0, "showing the card writes nothing");
        run(&mut ed, &s, Act::Set(1, "Balcony".into(), 25.0));
        let a = ed.area_scheme.clone().unwrap().areas;
        assert_eq!((a[0].name.as_str(), a[0].counted()), ("Balcony", 1.5));
        run(&mut ed, &s, Act::Rename("Rent".into()));
        assert_eq!(ed.area_scheme.clone().unwrap().scheme, "Rent");
        assert_eq!(ed.area_scheme.clone().unwrap().areas.len(), 1);
        run(&mut ed, "Rent", Act::Delete(1));
        assert!(ed.area_scheme.clone().unwrap().areas.is_empty());
        run(&mut ed, "Rent", Act::DeleteScheme);
        assert!(ed.area_scheme.is_none());
        assert_eq!(ed.undo_depth(), undo0 + 4);
        for _ in 0..4 {
            ed.undo();
        }
        assert_eq!(ed.area_scheme.clone().unwrap().areas[0].name, "One");
    }
}
