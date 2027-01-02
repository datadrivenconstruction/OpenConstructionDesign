// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The legend of a DIN 277 area plan: the categories in their fill colours with the storey's
//! areas, NRF, KGF and BGF under them. A click on a category gives it to the selected rooms.
use crate::editor::Editor;
use crate::ui_kit::Tokens;
use ddc_model::Din277;
use egui::{Color32, Sense};

pub(crate) const SWATCH: f32 = 12.0;
pub const CARD_W: f32 = 300.0;
/// Room kept for the area at the end of a row; a longer name wraps.
const VALUE_W: f32 = 88.0;
pub(crate) const EDGE: f32 = 10.0;

/// The part of the plan's free `rect` beside the legend's column (right, or left in RTL): a fit
/// frames the model there, so the legend covers no room.
pub fn beside_legend(rect: egui::Rect, rtl: bool) -> egui::Rect {
    let w = (CARD_W + 2.0 * EDGE).min(rect.width() * 0.5);
    if rtl {
        egui::Rect::from_min_max(egui::pos2(rect.min.x + w, rect.min.y), rect.max)
    } else {
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x - w, rect.max.y))
    }
}

/// Top-left corner of a legend of `size` in `pane`: the top right (top left in RTL), moved down
/// below the floating bars in `taken` (the one over the selection) but never sideways: the
/// column beside the model is the legend's, so it never lands on a room.
pub fn anchor(pane: egui::Rect, size: egui::Vec2, rtl: bool, taken: &[egui::Rect]) -> egui::Pos2 {
    let inner = pane.shrink(EDGE);
    let x = if rtl { inner.min.x } else { inner.max.x - size.x };
    let column = egui::Rect::from_min_max(egui::pos2(x, inner.min.y), egui::pos2(x + size.x, inner.max.y));
    let y = taken
        .iter()
        .filter(|t| t.intersects(column))
        .map(|t| t.bottom() + EDGE)
        .fold(inner.min.y, f32::max);
    egui::pos2(x, y.min(inner.max.y - MIN_H))
}

/// `pane` without the view's bottom row (view name, scale bar), which must not push the legend down.
pub(crate) fn above_row(ctx: &egui::Context, pane: egui::Rect) -> egui::Rect {
    let low = crate::keep_clear::floor(ctx, pane);
    if low < pane.bottom() { pane.with_max_y(low - 1.0) } else { pane }
}

/// Least height the legend keeps below the bars; a shorter space scrolls it.
pub(crate) const MIN_H: f32 = 120.0;

/// Draws the legend at the top right of `rect` while the level is an area plan.
pub fn legend(ui: &egui::Ui, ed: &mut Editor, rect: egui::Rect, t: &Tokens) {
    let Some(a) = ed.area_plan.clone() else {
        return;
    };
    let id = ui.id().with("area_plan.legend");
    let size = ui.ctx().data(|d| d.get_temp::<egui::Vec2>(id.with("size"))).unwrap_or(egui::vec2(CARD_W, 360.0));
    let rect = above_row(ui.ctx(), rect);
    let marks = crate::keep_clear::marks(ui.ctx());
    let taken = crate::keep_clear::of(&marks, &[crate::keep_clear::Mark::Row], rect);
    let at = anchor(rect, size, ddc_ui::i18n::rtl(), &taken);
    let units = ed.tool.units;
    let area = |v: f64| crate::units::fmt_area_in(v, units);
    let picked = ed.selected_rooms().len();
    let mut give: Option<Option<Din277>> = None;
    let mut draw = false;
    let mut choice = None;
    let mut show = None;
    let shown = egui::Area::new(id)
        .order(ddc_ui::z::Z::Canvas.order())
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(CARD_W);
                // pushed down below a bar, the card scrolls rather than run past the plan
                let room = (rect.bottom() - EDGE - at.y - 2.0 * ui.spacing().item_spacing.y - 16.0).max(MIN_H / 2.0);
                egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                choice = crate::area_scheme_ui::chooser(ui, ed);
                let hint = if picked == 0 {
                    crate::tr("area_plan.pick_rooms", &[])
                } else {
                    crate::tr("area_plan.give_hint", &[("n", &picked.to_string())])
                };
                ui.label(egui::RichText::new(hint).color(t.text_dim).small());
                ui.add_space(ddc_ui::sem::space::XS);
                for c in Din277::ALL {
                    let v = a.totals.by_cat[c.index()];
                    let row = ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(SWATCH, SWATCH), Sense::hover());
                        let [cr, cg, cb] = c.rgb();
                        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(cr, cg, cb));
                        name(ui, crate::tr(&c.label_key(), &[]));
                        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                            ui.label(area(v));
                        });
                    });
                    let resp = ui.interact(row.response.rect, ui.id().with(c.key()), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, picked > 0, crate::tr(&c.label_key(), &[]))
                    });
                    if resp.hovered() && picked > 0 {
                        ui.painter().rect_stroke(row.response.rect, 2.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
                    }
                    if resp.clicked() {
                        give = Some(Some(c));
                    }
                }
                if picked > 0 && ddc_ui::widgets::Button::quiet(&crate::tr("area_plan.clear", &[])).small().show(ui, &ddc_ui::theme::of(ui.ctx())).clicked() {
                    give = Some(None);
                }
                // a room separator on an area plan: what it cuts off becomes an area of its own
                if ddc_ui::widgets::Button::quiet(&crate::tr("area_plan.boundary", &[])).small().show(ui, &ddc_ui::theme::of(ui.ctx())).clicked() {
                    draw = true;
                }
                ui.separator();
                let l = &a.totals;
                for (k, v) in [
                    ("area_plan.sum.nuf", Some(l.nuf())),
                    ("area_plan.sum.nrf", Some(l.nrf())),
                    ("area_plan.sum.kgf", l.kgf()),
                    ("area_plan.sum.bgf", l.bgf),
                ] {
                    ui.horizontal(|ui| {
                        name(ui, crate::tr(k, &[]));
                        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                            ui.label(v.map(area).unwrap_or_else(|| "-".into()));
                        });
                    });
                }
                show = not_counted(ui, &a.not_counted, &area);
                if l.guessed > 0 {
                    let n = l.guessed.to_string();
                    ui.label(egui::RichText::new(crate::tr("area_plan.guessed", &[("n", &n)])).color(t.text_dim).small());
                }
                });
            });
        });
    ui.ctx().data_mut(|d| d.insert_temp(id.with("size"), shown.response.rect.size()));
    if let Some(c) = choice {
        crate::area_scheme_ui::choose(ed, c);
        return;
    }
    if let Some(room) = show {
        ed.selection = vec![crate::editor::Sel::Room(room)];
    }
    if draw {
        crate::tools::arm(ed, crate::tools::Kind::RoomSep, ddc_ui::i18n::current());
    }
    if let Some(cat) = give {
        if let Err(e) = ed.set_area_category(cat) {
            ed.status = Some(crate::said(&e));
        }
    }
}

/// "Not counted: N, x m²" and the rooms, each a button; returns the one pressed.
pub(crate) fn not_counted(ui: &mut egui::Ui, rooms: &[ddc_model::NotCounted], area: &dyn Fn(f64) -> String) -> Option<i64> {
    if rooms.is_empty() {
        return None;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let total = area(rooms.iter().map(|r| r.area).sum());
    crate::ui_kit::warn_note(ui, format!("{}: {}, {total}", crate::tr("area_scheme.not_counted", &[]), rooms.len()));
    let mut hit = None;
    for r in rooms {
        let label = format!("{} {}: {}", r.number, r.name, area(r.area));
        if ddc_ui::widgets::Button::quiet(label.trim()).small().show(ui, &th).clicked() {
            hit = Some(r.room);
        }
    }
    hit
}

/// A row's name in the room the area leaves, wrapped onto a second line when longer.
pub(crate) fn name(ui: &mut egui::Ui, text: String) {
    let w = (ui.available_width() - VALUE_W).max(SWATCH);
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(egui::vec2(w, h), egui::Layout::top_down(crate::ui_kit::text_side(ui)), |ui| {
        ui.set_width(w);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// "NUF2" as "NUF 2": the code DIN 277 prints, the same in every language.
fn code(c: Din277) -> String {
    let k = c.key();
    match k.find(|ch: char| ch.is_ascii_digit()) {
        Some(i) => format!("{} {}", &k[..i], &k[i..]),
        None => k.to_string(),
    }
}

/// The room's DIN 277 category in its Properties: a dropdown of the codes, "-" for none; a pick
/// is the legend's `set` op on this room, one undo step.
pub fn room_category(ui: &mut egui::Ui, ed: &mut Editor, room: i64) {
    let cur = ed.model.area_category(room).ok().flatten();
    let mut items = vec!["-".to_string()];
    items.extend(Din277::ALL.iter().map(|c| code(*c)));
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut sel = cur.map_or(0, |c| c.index() + 1);
    crate::ui_kit::group_title(ui, &crate::tr("area_plan.title", &[]));
    let mut changed = false;
    crate::ui_kit::props(ui, "room_din277", |ui| {
        let label = crate::tr("area_plan.col.category", &[]);
        changed = crate::ui_kit::kv_dropdown(ui, &label, ("room_din277", room), &mut sel, &refs).changed();
    });
    if changed {
        let cat = sel.checked_sub(1).and_then(|i| Din277::ALL.get(i).copied());
        if cat != cur {
            if let Err(e) = ed.set_rooms_category(&[room], cat) {
                ed.status = Some(crate::said(&e));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Rect};

    const PANE: Rect = Rect { min: egui::Pos2 { x: 0.0, y: 0.0 }, max: egui::Pos2 { x: 1000.0, y: 700.0 } };

    #[test]
    fn the_legend_steps_out_from_under_the_selection_bar() {
        let size = vec2(CARD_W, 300.0);
        let bar = Rect::from_min_max(pos2(450.0, 8.0), pos2(900.0, 56.0));
        let at = anchor(PANE, size, false, &[bar]);
        let r = Rect::from_min_size(at, size);
        assert!(!r.intersects(bar), "{r:?} under the bar {bar:?}");
        assert!(PANE.contains_rect(r), "{r:?}");
        let free = anchor(PANE, size, false, &[]);
        assert!((free.x + CARD_W - (PANE.max.x - EDGE)).abs() < 0.5 && (free.y - EDGE).abs() < 0.5, "{free:?}");
    }

    #[test]
    fn the_scale_bar_below_does_not_push_the_legend_down() {
        use crate::keep_clear::{marks, note, of, Mark};
        let size = vec2(CARD_W, 300.0);
        let scale = Rect::from_min_max(pos2(820.0, 660.0), pos2(990.0, 690.0));
        let bar = Rect::from_min_max(pos2(450.0, 8.0), pos2(900.0, 56.0));
        let ctx = egui::Context::default();
        for (above, y) in [(None, EDGE), (Some(bar), bar.bottom() + EDGE)] {
            let _ = ctx.run(Default::default(), |c| {
                note(c, Mark::Row, scale);
                if let Some(b) = above {
                    note(c, Mark::Row, b);
                }
            });
            let pane = above_row(&ctx, PANE);
            let at = anchor(pane, size, false, &of(&marks(&ctx), &[Mark::Row], pane));
            assert!((at.y - y).abs() < 0.5 && pane.bottom() <= scale.top(), "{at:?} in {pane:?}");
        }
    }

    /// A tall legend under a selection bar moves down in its own column, never sideways onto
    /// the rooms beside it.
    #[test]
    fn a_tall_legend_moves_down_in_its_column_not_onto_the_rooms() {
        let size = vec2(CARD_W, 640.0);
        let bar = Rect::from_min_max(pos2(150.0, 8.0), pos2(720.0, 60.0));
        for rtl in [false, true] {
            let at = anchor(PANE, size, rtl, &[bar]);
            let x = if rtl { EDGE } else { PANE.max.x - EDGE - CARD_W };
            assert!((at.x - x).abs() < 0.5, "rtl={rtl}: moved sideways to {at:?}");
            let top = Rect::from_min_size(at, vec2(CARD_W, 1.0));
            assert!(!top.intersects(bar) && at.y <= PANE.max.y - EDGE - MIN_H, "rtl={rtl}: {at:?}");
        }
    }

    #[test]
    fn in_rtl_the_legend_and_its_column_are_on_the_left() {
        let size = vec2(CARD_W, 300.0);
        assert!((anchor(PANE, size, true, &[]).x - EDGE).abs() < 0.5);
        let b = beside_legend(PANE, true);
        assert!(b.min.x >= CARD_W + EDGE && b.max.x == PANE.max.x, "{b:?}");
        let b = beside_legend(PANE, false);
        assert!(b.max.x <= PANE.max.x - CARD_W - EDGE && b.min.x == 0.0, "{b:?}");
    }

    /// A fit on an area plan leaves the legend's column free: no room under the legend.
    #[test]
    fn a_fit_on_an_area_plan_keeps_the_model_beside_the_legend() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        ed.toggle_area_plan().unwrap();
        let mut pv = crate::plan_view::PlanView::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0));
        assert!(pv.fit_visible(&ed, rect));
        let right = pv.screen_at(rect, ddc_geom::v2(6.0, 4.0)).x;
        assert!(right <= rect.max.x - CARD_W - EDGE, "the model reaches x={right} under the legend");
    }

    fn elided(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) if t.galley.elided => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|x| elided(x, out)),
            _ => {}
        }
    }

    /// Every category name shows whole in the legend: a long one wraps instead of being cut.
    #[test]
    fn no_category_name_is_cut_in_the_legend() {
        for ru in [false, true] {
            crate::with_test_lang(ru, || {
                let (mut ed, _) = crate::editor::area_plan::tests::boxed();
                ed.toggle_area_plan().unwrap();
                let ctx = ddc_ui::theme::headless_ctx();
                let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
                let tok = crate::shell::tokens(&th);
                let mut cut = vec![];
                for _ in 0..3 {
                    let out = ctx.run(Default::default(), |ctx| {
                        let _ = th.apply(ctx);
                        egui::CentralPanel::default().show(ctx, |ui| legend(ui, &mut ed, ui.max_rect(), &tok));
                    });
                    cut.clear();
                    out.shapes.iter().for_each(|c| elided(&c.shape, &mut cut));
                }
                assert!(cut.is_empty(), "ru={ru}: cut {cut:?}");
            });
        }
    }

    /// The room's Properties give its category with the same op as the legend, one undo step.
    #[test]
    fn the_room_properties_give_the_category_in_one_undo_step() {
        // per thread: a process-wide link would reach the unlinked-executor test in the same binary
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let (mut ed, room) = crate::editor::area_plan::tests::boxed();
        let undo0 = ed.undo_depth();
        ed.set_rooms_category(&[room], Some(Din277::Tf)).unwrap();
        assert_eq!(ed.model.area_category(room).unwrap(), Some(Din277::Tf));
        assert_eq!(ed.undo_depth(), undo0 + 1);
        ed.undo();
        assert_eq!(ed.model.area_category(room).unwrap(), None);
        assert_eq!(code(Din277::Nuf3), "NUF 3");
        assert_eq!(code(Din277::Vf), "VF");
    }
}
