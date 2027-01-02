// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D overlays over the viewport: view bar (style, projection, saved views, graphics),
//! numeric section-box bounds, walk-mode hint, temporary-categories badge,
//! category visibility/transparency window, orbit pivot marker.

use crate::off_why::Why as _;
use crate::ui_kit::GridExt as _;
use super::{Action, CatRule, TempCats, CATS};
use crate::ui_kit as kit;
use crate::ui_kit::length_drag;
use crate::viewport::Viewport;
use ddc_render::{Aabb, Scene, VisualStyle};
use ddc_ui::theme::{radius, space, stroke};
use egui::{self, Pos2, Stroke};

pub(super) fn frame(dark: bool) -> egui::Frame {
    let ov = crate::overlay::pal(dark);
    let (fill, line) = (ov.plate, ov.plate_border);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(stroke::HAIRLINE, line))
        .corner_radius(radius::MD)
        .inner_margin(egui::Margin::same(space::XS as i8))
}

/// One icon control of the view bar after the style switcher.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarItem {
    pub icon: &'static str,
    /// Drawn in the active (filled, accent) state.
    pub on: bool,
    /// i18n key of the tooltip; never empty.
    pub tip: &'static str,
}

/// The one projection switch (view bar and the cube's menu): orthographic ends a walk.
pub fn set_ortho(v: &mut crate::viewport::Viewport, scene: &Scene, on: bool) {
    v.set_parallel(scene, on);
}

/// The view turns by itself, or no more. It turns in perspective and nobody walks then.
pub fn switch_auto_orbit(v: &mut crate::viewport::Viewport, scene: &Scene) {
    v.nav.auto_orbit = !v.nav.auto_orbit;
    if v.nav.auto_orbit {
        v.nav.walk = None;
        set_ortho(v, scene, false);
    }
}

/// Projection toggle, saved-views dropdown and graphics toggle, in bar order.
pub fn bar_items(ortho: bool, vg_open: bool) -> [BarItem; 3] {
    [
        BarItem {
            icon: if ortho { "ortho" } else { "3d-view" },
            on: ortho,
            tip: if ortho {
                "v3d.proj.to_persp"
            } else {
                "v3d.proj.to_ortho"
            },
        },
        BarItem {
            icon: "view-save",
            on: false,
            tip: "v3d.views",
        },
        BarItem {
            icon: "layers",
            on: vg_open,
            tip: "v3d.vg.title",
        },
    ]
}

/// Walk speed for the HUD: number in the model's unit system (locale decimals) and the i18n key
/// of its unit.
pub fn walk_text(speed_mps: f32, units: crate::units::Units, ru: bool) -> (String, &'static str) {
    let (v, key) = match units {
        crate::units::Units::Metric => (f64::from(speed_mps), "v3d.walk.unit.m"),
        crate::units::Units::Imperial => {
            (f64::from(speed_mps) / crate::units::FOOT, "v3d.walk.unit.ft")
        }
    };
    let n = crate::units::fmt_num_lang(v, 1, crate::units::lang_of(ru));
    (n, key)
}

/// Esc drops the temporary hide/isolate while the canvas owns the keys and walk mode (which
/// takes Esc first) is off.
pub fn esc_clears_temp(has_temp: bool, walking: bool, esc: bool, canvas_keys: bool) -> bool {
    has_temp && !walking && esc && canvas_keys
}

/// Draws the overlays; true — the cursor is over them (the click does not go to model picking).
pub fn show(
    v: &mut Viewport,
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    aspect: f32,
    elevation: f64,
) -> bool {
    let ctx = ui.ctx().clone();
    let mut rects: Vec<egui::Rect> = vec![];
    let id = ui.id();
    rects.extend(super::perf_overlay::show(v, ui, rect));

    // view bar: style, projection, saved views, graphics
    let r = egui::Area::new(id.with("v3d_bar"))
        .order(ddc_ui::z::Z::Canvas.order())
        .fixed_pos(rect.left_top() + egui::vec2(space::SM, space::SM))
        .show(&ctx, |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            frame(v.dark).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS;
                    for s in VisualStyle::ALL {
                        let tip = v
                            .nav
                            .t(&format!("v3d.style.tip.{}", s.key()))
                            .to_owned();
                        let icon = crate::gfx_ui::style_icon(s);
                        let on = v.nav.style == s;
                        let b = ddc_ui::widgets::icon_button(
                            ui,
                            &mut v.gfx.icons,
                            &th,
                            icon,
                            on,
                            &tip,
                        );
                        if b.clicked() {
                            super::focus::leave(v);
                            v.nav.style = s;
                        }
                    }
                    ui.add_space(space::SM);
                    let [proj, views, graphics] = bar_items(v.camera.ortho, v.nav.vg_open);
                    let tip = v.nav.t(proj.tip).to_owned();
                    let b = ddc_ui::widgets::icon_button(
                        ui,
                        &mut v.gfx.icons,
                        &th,
                        proj.icon,
                        proj.on,
                        &tip,
                    );
                    if b.clicked() {
                        set_ortho(v, scene, !v.camera.ortho);
                    }
                    let tip = v.nav.t(views.tip).to_owned();
                    let b = ddc_ui::widgets::icon_button(
                        ui,
                        &mut v.gfx.icons,
                        &th,
                        views.icon,
                        views.on,
                        &tip,
                    );
                    views_menu(v, &b, &th);
                    let tip = v.nav.t(graphics.tip).to_owned();
                    let b = ddc_ui::widgets::icon_button(
                        ui,
                        &mut v.gfx.icons,
                        &th,
                        graphics.icon,
                        graphics.on,
                        &tip,
                    );
                    if b.clicked() {
                        v.nav.vg_open = !v.nav.vg_open;
                    }
                    let tip = v.nav.t("cmd.view.section_face").to_owned();
                    let on = v.face_pick || v.free.is_some();
                    if ddc_ui::widgets::icon_button(ui, &mut v.gfx.icons, &th, "section", on, &tip).clicked() {
                        super::free_plane::press(v);
                    }
                    if v.nav.style == VisualStyle::Realistic {
                        let tip = v.nav.t("v3d.render.title").to_owned();
                        let b = ddc_ui::widgets::icon_button(ui, &mut v.gfx.icons, &th, RENDER_ICON, false, &tip);
                        render_menu(v, &b, &th);
                    }
                });
            });
        });
    rects.push(r.response.rect);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_bar"), r.response.rect));
    // the edit HUD stacks below the view bar in the same corner
    crate::quick::hud::reserve_corner(&ctx, r.response.rect);

    let bar_rect = r.response.rect;
    let mut box_rect = None;
    if v.section_box.is_some() || v.free.is_some() {
        let r = egui::Area::new(id.with("v3d_box"))
            .order(ddc_ui::z::Z::Canvas.order())
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(rect.left_bottom() + egui::vec2(8.0, -8.0))
            .show(&ctx, |ui| {
                frame(v.dark).show(ui, |ui| {
                    box_panel(v, ui, scene, elevation);
                    free_panel(v, ui);
                })
            });
        rects.push(r.response.rect);
        box_rect = Some(r.response.rect);
        // the strip of recent commands stands above the panel, not under it
        crate::foot::note_rect(&ctx, r.response.rect);
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_box"), box_rect));

    // a press ends the hint; an arrow under that press must not slide away from it
    let mut strip = v.nav.strip.filter(|_| ui.input(|i| i.pointer.any_down()));
    if v.face_pick {
        let text = v.nav.t("v3d.cut.pick_hint").to_owned();
        let at = rect.center_bottom() + egui::vec2(0.0, -space::MD);
        let r = ddc_ui::z::on_view(&ctx, id.with("v3d_face_pick"), egui::Align2::CENTER_BOTTOM, at, rect, |ui| {
            frame(v.dark).show(ui, |ui| ui.label(text));
        });
        // the strip of recent commands stands above the hint, not on it
        crate::foot::note_rect(&ctx, r);
        strip = Some(r);
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_face_pick"), r));
    }

    if let Some(w) = v.nav.walk {
        let key = if w.fly { "v3d.fly.hud" } else { "v3d.walk.hud" };
        let speed = v.nav.walk_speed(scene.bounds.as_ref());
        let ru = v.nav.labels_lang == Some(ddc_ui::Lang::Ru);
        let (num, unit_key) = walk_text(speed, v.nav.units, ru);
        let text = format!("{} · {}", v.nav.t(key), v.nav.t("v3d.walk.speed"));
        let unit = v.nav.t(unit_key).to_owned();
        let stand = (!w.fly).then(|| v.nav.t("v3d.walk.stand").to_owned());
        let at = rect.center_bottom() + egui::vec2(0.0, -space::MD);
        ddc_ui::z::on_view(&ctx, id.with("v3d_walk"), egui::Align2::CENTER_BOTTOM, at, rect, |ui| {
            frame(v.dark).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS;
                    ui.label(text);
                    ui.strong(num);
                    ui.weak(unit);
                });
                if let Some(t) = stand {
                    ui.weak(t);
                }
            });
        });
        // crosshair
        let c = rect.center();
        let col = crate::overlay::pal(v.dark).selection;
        let p = ui.painter_at(rect);
        p.line_segment(
            [c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)],
            Stroke::new(1.2, col),
        );
        p.line_segment(
            [c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)],
            Stroke::new(1.2, col),
        );
    }

    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_clears_temp(
        v.nav.temp.is_some(),
        v.nav.walk.is_some(),
        esc,
        crate::ui_kit::canvas_owns_keys(&ctx),
    ) {
        super::focus::clear_temp(v);
    }
    rects.extend(super::focus::show(v, &ctx, id.with("v3d_focus"), rect, scene));
    if let Some(t) = v.nav.temp.clone().filter(|t| !matches!(t, TempCats::Focus(_))) {
        let (key, set) = match &t {
            TempCats::Hide(s) => ("v3d.temp.hide", s),
            TempCats::Isolate(s) | TempCats::Focus(s) => ("v3d.temp.isolate", s),
        };
        let names: Vec<String> = set
            .iter()
            .map(|c| v.nav.t(&super::cat_key(c)).to_owned())
            .collect();
        let text = format!("{}: {}", v.nav.t(key), names.join(", "));
        let show_all = v.nav.t("v3d.temp.show_all").to_owned();
        let r = egui::Area::new(id.with("v3d_temp"))
            .order(ddc_ui::z::Z::Canvas.order())
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(rect.center_top() + egui::vec2(0.0, space::SM))
            .show(&ctx, |ui| {
                frame(v.dark).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(text);
                        if ddc_ui::widgets::close_button(ui, &show_all).clicked() {
                            v.nav.temp = None;
                        }
                    })
                })
            });
        rects.push(r.response.rect);
    } else if v.nav.temp.is_none() && !v.nav.vg_open {
        rects.extend(kept_mark(v, &ctx, id.with("v3d_kept"), rect));
    }

    if v.nav.vg_open {
        let first = rect.left_top() + egui::vec2(8.0, 48.0);
        rects.extend(vg_window(&ctx, v, id.with("v3d_vg"), first));
    }

    let empty = super::empty::show(v, ui, rect, scene);
    rects.extend(empty);

    // navigation hint: until the first action in this view (an armed tool is one)
    v.nav.hint_used |= v.modelling;
    v.nav.hint_waits = false;
    // the note of the section box waits for this one (`hint_due`); this one waits for the click
    // "section on a face" asks for, as both stand at the bottom of the view
    if !v.nav.hint_used && empty.is_none() && v.free.is_none() && !v.face_pick && !crate::help::ui_tour::is_open() {
        let acted = ui.rect_contains_pointer(rect)
            && ui.input(|i| i.pointer.any_pressed() || i.smooth_scroll_delta.y != 0.0);
        let seen = hint_seen(&ctx);
        v.nav.hint_used = acted || seen >= HINT_S;
        if !v.nav.hint_used && v.nav.walk.is_none() && crate::nav_scheme::seen() {
            let text = v.nav.t(crate::nav_scheme::hint_key()).to_owned();
            let keys = (crate::nav_scheme::current() != crate::nav_scheme::Scheme::Classic)
                .then(|| v.nav.t("v3d.hint.nav_keys").to_owned());
            let hint_id = id.with("v3d_hint");
            let base = hint_bottom(rect.bottom() - crate::ai::ui::card::bar_lift(rect), ddc_ui::theme::of(&ctx).d().control);
            // the one-line size is kept here: a strip not drawn for a pass forgets its own
            let size_id = hint_id.with(("size", text.as_str()));
            let size = ctx.data(|d| d.get_temp::<egui::Vec2>(size_id));
            let sel = crate::ui_kit::free_spot::selection(&ctx);
            // the toolbar, the card of the selection and the buttons for the hand, as drawn last
            let cards: Vec<egui::Rect> = [crate::click_edit::BAR_AREA, "ddc.quick.hud"]
                .into_iter()
                .filter_map(|name| {
                    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new(name));
                    ctx.memory(|m| m.areas().is_visible(&layer).then(|| m.area_rect(layer.id)).flatten())
                })
                .chain(ddc_ui::z::on_view_rect(&ctx, id.with("v3d_nav")))
                .collect();
            // the strip never lies on the selected element or what floats by it: with no free spot it waits
            if let Some(at) = hint_spot(rect, size, base, box_rect, bar_rect, sel, &cards) {
                let r = ddc_ui::z::on_view(&ctx, hint_id, egui::Align2::CENTER_BOTTOM, at, rect, |ui| {
                    frame(v.dark).show(ui, |ui| {
                        ui.label(text);
                        if let Some(k) = keys {
                            ui.weak(k);
                        }
                    });
                });
                // the cards of the bottom corners (recent commands, messages) stand above the strip
                crate::foot::note_rect(&ctx, r);
                hint_drawn(&ctx, seen);
                strip = Some(r);
                ctx.data_mut(|d| {
                    d.insert_temp(size_id, r.size());
                    d.insert_temp(egui::Id::new("layout.v3d_hint"), Some(r));
                });
            } else if let Some((lines, plate)) = v.nav.labels_lang.and_then(|lang| {
                let logical = crate::tr_in(lang, crate::nav_scheme::hint_key(), &[]);
                hint_wrapped(&ctx, &logical, lang.is_rtl(), rect, base, box_rect, bar_rect, sel, &cards)
            }) {
                // an area of its own: the one-line size stays known for the next frame
                let at = egui::pos2(plate.center().x, plate.bottom());
                let align = if v.nav.labels_lang.is_some_and(|l| l.is_rtl()) { egui::Align::Max } else { egui::Align::Min };
                let r = ddc_ui::z::on_view(&ctx, hint_id.with("wrapped"), egui::Align2::CENTER_BOTTOM, at, rect, |ui| {
                    frame(v.dark).show(ui, |ui| {
                        ui.add(egui::Label::new(lines).extend().halign(align));
                    });
                });
                crate::foot::note_rect(&ctx, r);
                hint_drawn(&ctx, seen);
                strip = Some(r);
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_hint"), Some(r)));
            } else {
                v.nav.hint_waits = true;
                // the status line says it meanwhile: that is time on screen too
                hint_drawn(&ctx, seen);
                let why = format!("view {rect:?} size {size:?} bottom {base} panel {box_rect:?} bar {bar_rect:?} sel {sel:?} cards {cards:?}");
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_hint_why"), why));
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_hint"), None::<egui::Rect>));
            }
        }
    }

    v.nav.strip = strip;

    // orbit pivot
    if let Some(pv) = v.nav.pivot {
        let n = v.camera.project(pv, aspect);
        if n.z > 0.0 && n.z < 1.0 {
            let s = Pos2::new(
                rect.min.x + (n.x + 1.0) * 0.5 * rect.width(),
                rect.min.y + (1.0 - n.y) * 0.5 * rect.height(),
            );
            let ov = crate::overlay::pal(v.dark);
            let p = ui.painter_at(rect);
            p.circle(s, 4.0, ov.plate, Stroke::new(1.6, ov.selection));
        }
    }

    // buttons for a touchpad or a mouse without a middle button; the card about the schemes
    let buttons = super::nav_ui::controls(&ctx, id, v, rect);
    crate::star::view_3d(&ctx, rect, buttons);
    rects.extend(buttons);
    let acted = ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.any_pressed() || i.smooth_scroll_delta.y != 0.0);
    rects.extend(super::nav_ui::card(&ctx, id, v, rect, acted));

    rects.extend(stale_line(v, &ctx, id.with("v3d_stale"), rect));
    let hover = ctx.pointer_hover_pos();
    hover.is_some_and(|h| rects.iter().any(|r| r.contains(h)))
}

/// How long the navigation hint is on screen when nothing is done in the view, s. It asks for no
/// frame of its own, so an idle window stays asleep: the hint goes at the first frame after that.
const HINT_S: f64 = 20.0;

/// The navigation hint is on screen or about to be: the note of the section box waits, so that
/// one hint shows at a time.
pub(super) fn hint_due(v: &Viewport) -> bool {
    let n = &v.nav;
    !(n.hint_used || n.hint_waits || v.modelling) && n.walk.is_none() && v.free.is_none() && crate::nav_scheme::seen()
}

fn hint_key() -> egui::Id {
    egui::Id::new("ddc.v3d.hint.shown")
}

/// Seconds the hint has been on screen, over the view or in the status line. Time in which it was
/// suppressed does not count.
fn hint_seen(ctx: &egui::Context) -> f64 {
    let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    ctx.data(|d| d.get_temp::<(f64, f64, u64)>(hint_key()))
        .map_or(0.0, |(shown, at, last)| if last + 1 == pass { shown + now - at } else { shown })
}

/// Call in each pass that shows the hint, with what [`hint_seen`] said in it.
fn hint_drawn(ctx: &egui::Context, seen: f64) {
    let at = (seen, ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    ctx.data_mut(|d| d.insert_temp(hint_key(), at));
}

/// The lasting line of a picture that no longer matches the model, under the view bar.
fn stale_line(v: &mut Viewport, ctx: &egui::Context, id: egui::Id, rect: egui::Rect) -> Option<egui::Rect> {
    v.nav.stale_button = None;
    let can = v.nav.stale?;
    let dark = v.dark;
    let r = egui::Area::new(id)
        .order(ddc_ui::z::Z::Canvas.order())
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(rect.center_top() + egui::vec2(0.0, 48.0))
        .show(ctx, |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            frame(dark).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(v.nav.t("v3d.stale.line").to_owned()).extend());
                    if can {
                        let label = v.nav.t("v3d.stale.rebuild").to_owned();
                        let b = ddc_ui::widgets::Button::secondary(&label).show(ui, &th);
                        v.nav.stale_button = Some(b.rect);
                        v.nav.rebuild |= b.clicked();
                    }
                });
            });
        });
    Some(r.response.rect)
}

/// Bottom edge of the navigation hint: above the recent-commands bar that sits in the canvas
/// corner (its bottom margin, frame margins and one control row), with a small gap.
pub(crate) fn hint_bottom(canvas_bottom: f32, control: f32) -> f32 {
    canvas_bottom - (space::SM + 2.0 * space::XS + control + space::XS)
}

/// Bottom centre of the navigation hint, clear of the selection, its toolbar and card: the middle of the view (above
/// the section box panel when they would cross), else beside that panel, along the top, in the
/// side corners, or just above or below either. None when they leave no spot.
pub(crate) fn hint_spot(
    view: egui::Rect,
    size: Option<egui::Vec2>,
    bottom: f32,
    panel: Option<egui::Rect>,
    bar: egui::Rect,
    sel: Option<egui::Rect>,
    cards: &[egui::Rect],
) -> Option<egui::Pos2> {
    let cx = view.center().x;
    let first = egui::pos2(cx, hint_clear(bottom, cx, size, panel));
    let Some(s) = size else { return Some(first) };
    let plate = |at: egui::Pos2| egui::Rect::from_min_max(egui::pos2(at.x - s.x / 2.0, at.y - s.y), egui::pos2(at.x + s.x / 2.0, at.y));
    let taken = |p: egui::Rect| sel.is_some_and(|r| p.intersects(r)) || cards.iter().any(|c| p.intersects(c.expand(space::XS * 0.5)));
    if !taken(plate(first)) {
        return Some(first);
    }
    let beside = panel.map(|p| egui::pos2(cx.max(p.right() + space::XS + s.x / 2.0), bottom));
    let top = egui::pos2(cx.min(bar.left() - space::XS - s.x / 2.0), view.top() + space::SM + s.y);
    let under_bar = bar.bottom() + space::XS + s.y;
    let left = view.left() + space::SM + s.x / 2.0;
    let right = view.right() - space::SM - s.x / 2.0;
    let mut more = vec![top, egui::pos2(cx, under_bar), egui::pos2(right, bottom), egui::pos2(left, bottom)];
    for x in [left, right] {
        more.push(egui::pos2(x, view.top() + space::SM + s.y));
        more.push(egui::pos2(x, under_bar));
    }
    for r in sel.into_iter().chain(cards.iter().copied()) {
        for x in [cx, left, right] {
            more.push(egui::pos2(x, r.top() - space::XS));
            more.push(egui::pos2(x, r.bottom() + space::XS + s.y));
        }
    }
    beside.into_iter().chain(more).find(|&at| {
        let p = plate(at);
        view.expand(0.5).contains_rect(p)
            && !panel.is_some_and(|b| p.intersects(b))
            && !p.intersects(bar)
            && !p.intersects(super::cube::zone(view))
            && !taken(p)
    })
}

/// Least width worth wrapping the hint into.
const HINT_WRAP_MIN: f32 = 200.0;

/// The hint wrapped into the bottom corner right of the selection, for when no one-line plate
/// fits: the lines to draw and the plate they take. With nothing selected it wraps between what
/// stands at the sides of a low view. The line about other buttons is left out.
#[allow(clippy::too_many_arguments)]
fn hint_wrapped(
    ctx: &egui::Context,
    logical: &str,
    rtl: bool,
    view: egui::Rect,
    bottom: f32,
    panel: Option<egui::Rect>,
    bar: egui::Rect,
    sel: Option<egui::Rect>,
    cards: &[egui::Rect],
) -> Option<(String, egui::Rect)> {
    let edge = space::XS + stroke::HAIRLINE;
    let (mut left, mut right) = (view.left() + space::SM, view.right() - space::SM);
    if let Some(s) = sel {
        left = s.right() + space::XS;
    } else {
        for c in cards.iter().chain(&panel) {
            if c.center().x > view.center().x {
                right = right.min(c.left() - space::XS);
            } else {
                left = left.max(c.right() + space::XS);
            }
        }
    }
    let room = right - left;
    if room < HINT_WRAP_MIN {
        return None;
    }
    let font = ddc_ui::theme::of(ctx).font(ddc_ui::theme::Role::Body);
    let size_of = |t: &str| ctx.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), egui::Color32::PLACEHOLDER).size());
    let text = ddc_ui::rtl::display_wrapped(logical, rtl, room - 2.0 * edge, |t| size_of(t).x);
    let size = size_of(&text) + egui::Vec2::splat(2.0 * edge);
    let corner = egui::pos2(if sel.is_some() { right } else { (left + right + size.x) / 2.0 }, bottom);
    let plate = egui::Rect::from_min_max(corner - size, corner);
    let free = view.contains_rect(plate)
        && plate.width() <= room + 0.5
        && !panel.is_some_and(|b| plate.intersects(b))
        && !plate.intersects(bar)
        && !plate.intersects(super::cube::zone(view))
        && !sel.is_some_and(|s| plate.intersects(s))
        && !cards.iter().any(|c| plate.intersects(*c));
    free.then_some((text, plate))
}

/// Bottom edge of the navigation hint, lifted above the section box panel when its plate
/// (centred on `cx`, `size` as last drawn) would cross it.
pub(crate) fn hint_clear(bottom: f32, cx: f32, size: Option<egui::Vec2>, panel: Option<egui::Rect>) -> f32 {
    let (Some(s), Some(p)) = (size, panel) else { return bottom };
    let hint = egui::Rect::from_min_max(egui::pos2(cx - s.x / 2.0, bottom - s.y), egui::pos2(cx + s.x / 2.0, bottom));
    if hint.intersects(p.expand(space::XS)) {
        bottom.min(p.top() - space::XS)
    } else {
        bottom
    }
}

/// Saved-views dropdown under the bar's views button: save field, then one row per view
/// (open, quiet Update, quiet remove). Delete is undoable through the status toast.
/// Icon of the render settings button (realistic style only).
pub const RENDER_ICON: &str = "light";

/// Sky presets of the render menu in order, `None` first: the window's own background.
pub const SKY_CHOICES: [Option<ddc_render::SkyPreset>; 5] = [
    None,
    Some(ddc_render::SkyPreset::Morning),
    Some(ddc_render::SkyPreset::Noon),
    Some(ddc_render::SkyPreset::Evening),
    Some(ddc_render::SkyPreset::Overcast),
];

/// i18n key of a sky choice.
pub fn sky_key(p: Option<ddc_render::SkyPreset>) -> String {
    format!("v3d.render.sky.{}", p.map_or("studio", |p| p.key()))
}

fn render_menu(v: &mut Viewport, anchor: &egui::Response, th: &ddc_ui::Theme) {
    egui::Popup::menu(anchor).gap(space::XS).show(|ui| render_body(v, ui, th));
}

/// Sky preset, glow and quality of the realistic style.
fn render_body(v: &mut Viewport, ui: &mut egui::Ui, th: &ddc_ui::Theme) {
    use ddc_ui::widgets::{menu_divider, menu_item_icon, MenuTone};
    ui.set_min_width(th.d().control * 8.0);
    ui.spacing_mut().item_spacing.y = space::XXS;
    ui.weak(v.nav.t("v3d.render.sky").to_owned());
    for p in SKY_CHOICES {
        let label = v.nav.t(&sky_key(p)).to_owned();
        let mark = (v.sky == p).then_some("check");
        if menu_item_icon(ui, th, mark, &label, "", MenuTone::Normal, true).clicked() {
            v.sky = p;
        }
    }
    menu_divider(ui, th);
    let mut glow = !v.render.bloom_off;
    let label = v.nav.t("v3d.render.bloom").to_owned();
    if ddc_ui::widgets::checkbox(ui, th, &mut glow, &label).changed() {
        v.render.bloom_off = !glow;
    }
    menu_divider(ui, th);
    ui.weak(v.nav.t("v3d.render.quality").to_owned());
    let items = [v.nav.t("v3d.render.fast").to_owned(), v.nav.t("v3d.render.high").to_owned()];
    let names: Vec<&str> = items.iter().map(String::as_str).collect();
    if let Some(k) = ddc_ui::widgets::segmented(ui, th, &names, usize::from(!v.render.fast)) {
        v.render.fast = k == 0;
    }
}

fn views_menu(v: &mut Viewport, anchor: &egui::Response, th: &ddc_ui::Theme) {
    // a name is typed in here: only a row's own action or a click outside closes the list
    let open = egui::Popup::menu(anchor)
        .gap(space::XS)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| views_body(v, ui, th));
    if open.is_none() {
        v.nav.renaming = None;
    }
}

fn views_body(v: &mut Viewport, ui: &mut egui::Ui, th: &ddc_ui::Theme) {
    let hint = v.nav.t("v3d.views.name").to_owned();
    let save = v.nav.t("v3d.views.save").to_owned();
    let none = v.nav.t("v3d.views.none").to_owned();
    let (ren, upd, del) = (
        v.nav.t("browser.rename").to_owned(),
        v.nav.t("v3d.views.update").to_owned(),
        v.nav.t("v3d.views.delete").to_owned(),
    );
    {
        ui.spacing_mut().item_spacing.y = space::XXS;
        ui.horizontal(|ui| {
            // an empty field shows the name the view gets then
            let auto = super::next_view_name(&v.nav.saved, v.nav.t("v3d.view_name"));
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut v.nav.save_name)
                        .id(egui::Id::new(SAVE_NAME))
                        .hint_text(auto.as_str())
                        .desired_width(th.d().control * 6.0),
                )
                .on_hover_text(hint);
            let enter = crate::ui_kit::enter_left(ui, &r);
            let b = ddc_ui::widgets::Button::secondary(&save).small().show(ui, th);
            if b.clicked() || enter {
                let n = std::mem::take(&mut v.nav.save_name);
                let n = Some(n.trim()).filter(|n| !n.is_empty()).unwrap_or(&auto).to_string();
                v.nav.pending.push(Action::Save(n));
                ui.close();
            }
        });
        ddc_ui::widgets::menu_divider(ui, th);
        if v.nav.saved.is_empty() {
            ui.weak(none);
        }
        // the buttons keep their whole words in any language, the name takes the rest
        let c = th.d().control;
        let word = |s: &str| ddc_ui::widgets::Button::quiet(s).small().width(ui, th);
        let tools = word(&ren) + word(&upd) + c + 4.0 * ui.spacing().item_spacing.x;
        ui.set_min_width(tools + c * 6.0);
        for (vid, name) in v.nav.saved.clone() {
            if v.nav.renaming.as_ref().is_some_and(|r| r.0 == vid) {
                rename_row(v, ui, vid, &name);
                continue;
            }
            ui.horizontal(|ui| {
                let cur = v.nav.current == Some(vid);
                let name_w = (ui.available_width() - tools).max(c * 4.0);
                if view_row(ui, th, cur, &name, name_w).clicked() {
                    v.nav.pending.push(Action::Restore(vid));
                    ui.close();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ddc_ui::widgets::close_button(ui, &del).clicked() {
                        v.nav.pending.push(Action::Delete(vid));
                        ui.close();
                    }
                    let b = ddc_ui::widgets::Button::quiet(&upd).small().show(ui, th);
                    if b.clicked() {
                        v.nav.pending.push(Action::Overwrite(vid));
                        ui.close();
                    }
                    if ddc_ui::widgets::Button::quiet(&ren).small().show(ui, th).clicked() {
                        v.nav.renaming = Some((vid, name.clone()));
                    }
                });
            });
        }
    }
}

/// The field for the name of a new view.
const SAVE_NAME: &str = "v3d_save_name";

/// The name of a saved view as a field: Enter or a click elsewhere keeps the new name, Esc the old one.
fn rename_row(v: &mut Viewport, ui: &mut egui::Ui, vid: i64, old: &str) {
    let Some((_, text)) = &mut v.nav.renaming else { return };
    let id = ui.id().with(("v3d_rename", vid));
    let all = text.chars().count();
    let r = ui.add(egui::TextEdit::singleline(text).id(id).desired_width(f32::INFINITY));
    if r.lost_focus() {
        // taken here: the first Esc ends the field, the list stays for the next one
        let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let name = text.trim().to_string();
        if !esc && !name.is_empty() && name != old {
            v.nav.pending.push(Action::Rename(vid, name));
        }
        v.nav.renaming = None;
    } else if !r.has_focus() {
        r.request_focus();
        // the old name is selected: typing replaces it
        let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let c = egui::text::CCursor::new;
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(c(0), c(all))));
        st.store(ui.ctx(), id);
    }
}

/// One saved-view row: name elided to `w` (full name on hover), accent fill when current.
fn view_row(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    cur: bool,
    name: &str,
    w: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, th.d().row), egui::Sense::click());
    let on = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, on, cur, name));
    let s = th.sem();
    if cur {
        ui.painter().rect_filled(rect, th.radius("sm"), s.selection_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, th.radius("sm"), th.hover_fill());
    }
    let role = if cur { ddc_ui::theme::Role::BodyStrong } else { ddc_ui::theme::Role::Body };
    let inner = rect.shrink2(egui::vec2(space::SM, 0.0));
    let cut = ddc_ui::widgets::text::paint_in(
        ui,
        inner,
        name,
        th.font(role),
        s.text_primary,
        egui::Align::Min,
    );
    if cut {
        crate::ui_kit::user_text_tip(resp, name, name)
    } else {
        resp
    }
}

/// A coordinate of the cut as its field shows it: what a pull or a float leaves behind the
/// millimetre is no value anybody set.
fn in_field(x: f64, u: crate::units::Units) -> f64 {
    let per_m = if u == crate::units::Units::Metric { 1e3 } else { 1e4 };
    (x * per_m).round() / per_m
}

/// Section-box bounds as numbers (z are absolute elevations), fill, fit to selection, turn off.
fn box_panel(v: &mut Viewport, ui: &mut egui::Ui, scene: &Scene, elevation: f64) {
    let Some(mut b) = v.section_box else {
        return;
    };
    let before = super::boxdrag::CutState::of(v);
    let mut typing = false;
    let u = v.nav.units;
    let lim = 1.0e5;
    let th = ddc_ui::theme::of(ui.ctx());
    let ctl = th.d().control;
    let plane = super::section_plane::active(v);
    let title = match plane {
        Some(_) => "cmd.view.section_plane",
        None => "v3d.box.title",
    };
    ddc_ui::widgets::shell_kit::section_title(ui, &th, &v.nav.t(title).to_owned());
    if let Some(face) = plane {
        // a plane has one number: where it stands on its axis
        let off = if face.axis == 2 { elevation } else { 0.0 };
        let mut x = in_field(face.value(&b) as f64 + off, u);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            ui.label(v.nav.t("v3d.cut.offset").to_owned());
            let drag = length_drag(&mut x, u, -lim, lim);
            let r = ui.add_sized([ctl * 3.0, ctl], drag);
            typing |= r.has_focus() || r.dragged();
            if r.changed() {
                let p = if face.hi { &mut b.max } else { &mut b.min };
                p[face.axis] = (x - off) as f32;
            }
            let tip = v.nav.t("cmd.view.section_flip").to_owned();
            if ddc_ui::widgets::icon_button(ui, &mut v.gfx.icons, &th, "flip-facing", false, &tip)
                .clicked()
            {
                let bounds = v.nav.deco.base_bounds.or(scene.bounds);
                super::section_plane::flip(v, bounds);
                if let Some(now) = v.section_box {
                    b = now;
                }
            }
        });
    } else {
    egui::Grid::new("v3d_box_grid")
        .num_columns(4)
        .spacing([space::SM, space::XXS])
        .show_sided(ui, "v3d_box_grid", |ui| {
            for (key, hi) in [("v3d.box.min", false), ("v3d.box.max", true)] {
                ui.label(v.nav.t(key).to_owned());
                for k in 0..3 {
                    let p = if hi { &mut b.max } else { &mut b.min };
                    let off = if k == 2 { elevation } else { 0.0 };
                    let mut x = in_field(p[k] as f64 + off, u);
                    let drag = length_drag(&mut x, u, -lim, lim);
                    let r = ui.add_sized([ctl * 3.0, ctl], drag);
                    typing |= r.has_focus() || r.dragged();
                    if r.changed() {
                        p[k] = (x - off) as f32;
                    }
                }
                ui.end_row();
            }
        });
    }
    if plane.is_none() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            ui.label(v.nav.t("v3d.cut.turn").to_owned());
            let mut deg = f64::from(v.turn.to_degrees());
            let drag = crate::ui_kit::angle_drag(&mut deg, 180.0);
            let r = ui.add_sized([ctl * 3.0, ctl], drag);
            ui.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_turn"), r.rect));
            typing |= r.has_focus() || r.dragged();
            if r.changed() {
                v.turn = (deg as f32).to_radians();
                v.nav.level_view = None;
            }
        });
    }
    for k in 0..3 {
        if b.max[k] < b.min[k] + 0.05 {
            b.max[k] = b.min[k] + 0.05;
        }
    }
    v.section_box = Some(b);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let caps = v.nav.t("v3d.box.caps").to_owned();
        ddc_ui::widgets::checkbox(ui, &th, &mut v.nav.caps, &caps);
        let sel_tip = v.nav.t("v3d.box.sel").to_owned();
        let pick = ddc_ui::widgets::icon_button(
            ui,
            &mut v.gfx.icons,
            &th,
            "select",
            false,
            &sel_tip,
        );
        #[cfg(test)]
        ui.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_fit"), pick.rect));
        if pick.clicked() {
            let sel = super::boxdrag::selected_bounds(v, scene);
            if let Some(s) = sel.or(scene.bounds) {
                let pad = ddc_render::glam::Vec3::splat(super::boxdrag::PAD);
                v.turn = 0.0;
                v.section_box = Some(Aabb {
                    min: s.min - pad,
                    max: s.max + pad,
                });
                v.nav.level_view = None;
            }
        }
        if let Some((_, cut)) = v.nav.level_view {
            let mut c = cut;
            ui.label(v.nav.t("v3d.box.level").to_owned());
            let r = ui.add_sized([ctl * 3.0, ctl], length_drag(&mut c, u, 0.05, 100.0));
            typing |= r.has_focus() || r.dragged();
            if r.changed() {
                raise_cut(v, c);
            }
        }
        let off_tip = v.nav.t("v3d.box.off").to_owned();
        let off = ddc_ui::widgets::icon_button_danger(
            ui,
            &mut v.gfx.icons,
            &th,
            "delete",
            &off_tip,
        );
        #[cfg(test)]
        ui.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_box_off"), off.rect));
        if off.clicked() {
            v.switch_box(None, scene.focus.or(scene.bounds));
        }
    });
    v.boxed.hold |= typing;
    v.boxed.record(before, super::boxdrag::CutState::of(v));
}

/// Cut height of the storey's 3D view. The box moves by the difference: another storey than the
/// one the view was made for may be the current one, and scene z is measured from that.
fn raise_cut(v: &mut Viewport, to: f64) {
    let Some((level, was)) = v.nav.level_view else { return };
    let to = to.max(0.05);
    if let Some(bx) = &mut v.section_box {
        bx.max.z += (to - was) as f32;
    }
    v.nav.level_view = Some((level, to));
}

/// What this view keeps hidden, by the graphics window or a saved view, with the way back.
fn kept_mark(v: &mut Viewport, ctx: &egui::Context, id: egui::Id, rect: egui::Rect) -> Option<egui::Rect> {
    let (cats, n) = (v.nav.rule_hidden(), v.nav.view_hidden.len());
    if cats.is_empty() && n == 0 {
        return None;
    }
    let mut what: Vec<String> = cats.iter().take(3).map(|c| v.nav.t(&super::cat_key(c)).to_owned()).collect();
    if cats.len() > 3 {
        what.push("\u{2026}".into());
    }
    if n > 0 {
        what.push(n.to_string());
    }
    let text = crate::tr("iso.hidden_count", &[("n", &what.join(", "))]);
    let r = egui::Area::new(id)
        .order(ddc_ui::z::Z::Canvas.order())
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(rect.center_top() + egui::vec2(0.0, space::SM))
        .show(ctx, |ui| {
            frame(v.dark).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(text);
                    let all = ddc_ui::widgets::close_button(ui, &crate::tr("iso.show_all", &[]));
                    #[cfg(test)]
                    ui.data_mut(|d| d.insert_temp(egui::Id::new("layout.v3d_kept"), all.rect));
                    if all.clicked() {
                        v.nav.show_rule_cats();
                        v.nav.set_view_hidden(Default::default());
                    }
                })
            });
        });
    Some(r.response.rect)
}

/// The free section plane as numbers: offset, angle about the vertical, flip and remove.
fn free_panel(v: &mut Viewport, ui: &mut egui::Ui) {
    let Some(mut p) = v.free else {
        return;
    };
    let before = super::boxdrag::CutState::of(v);
    let mut typing = false;
    let mut keep = true;
    let u = v.nav.units;
    let th = ddc_ui::theme::of(ui.ctx());
    let ctl = th.d().control;
    let title = v.nav.t("cmd.view.section_face").to_owned();
    ddc_ui::widgets::shell_kit::section_title(ui, &th, &title);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        ui.label(v.nav.t("v3d.cut.offset").to_owned());
        let mut x = f64::from(p.offset);
        let r = ui.add_sized([ctl * 3.0, ctl], length_drag(&mut x, u, -1.0e5, 1.0e5));
        typing |= r.has_focus() || r.dragged();
        if r.changed() {
            p.offset = x as f32;
        }
        if p.turns() {
            ui.label(v.nav.t("v3d.cut.angle").to_owned());
            let mut deg = f64::from(p.angle());
            let drag = crate::ui_kit::angle_drag(&mut deg, 360.0);
            let r = ui.add_sized([ctl * 3.0, ctl], drag);
            typing |= r.has_focus() || r.dragged();
            if r.changed() {
                p = p.turned(deg as f32);
            }
        }
        let tip = v.nav.t("cmd.view.section_flip").to_owned();
        if ddc_ui::widgets::icon_button(ui, &mut v.gfx.icons, &th, "flip-facing", false, &tip).clicked() {
            p = p.flipped();
        }
        let tip = v.nav.t("v3d.cut.remove").to_owned();
        if ddc_ui::widgets::icon_button_danger(ui, &mut v.gfx.icons, &th, "delete", &tip).clicked() {
            keep = false;
        }
    });
    v.free = keep.then_some(p);
    v.boxed.hold |= typing;
    v.boxed.record(before, super::boxdrag::CutState::of(v));
}

/// The category visibility window of the 3D view; closing it clears `vg_open`.
fn vg_window(
    ctx: &egui::Context,
    v: &mut Viewport,
    id: egui::Id,
    first_pos: Pos2,
) -> Option<egui::Rect> {
    let mut open = true;
    let r = kit::Dialog::new(
        "view3d_graphics",
        v.nav.t("v3d.vg.title").to_owned(),
        kit::DialogSize::Hud,
    )
    .id(id)
    .first_pos(first_pos)
    .open(&mut open)
    .show(ctx, |ui| vg_panel(v, ui));
    v.nav.vg_open = open;
    r.map(|r| r.response.rect)
}

/// The window drawn headless with the labels of `cat`: the layout probe.
#[cfg(test)]
pub(crate) fn layout_probe(cat: &ddc_ui::Catalog) -> crate::layout_contract::Probe {
    let mut v = Viewport::new();
    v.nav.labels = super::Labels::load(cat);
    v.nav.vg_open = true;
    // two categories carry a rule so that the active slider row is drawn too
    v.nav.rules.insert(CATS[0].to_string(), CatRule { visible: true, transparency: 40 });
    let id = egui::Id::new("layout.v3d_vg");
    crate::layout_contract::probe_id(id, |ctx| {
        vg_window(ctx, &mut v, id, Pos2::new(40.0, 60.0));
    })
}

/// Which 3D panel `panel_probe` draws.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PanelKind {
    Box,
    Views,
    Graphics,
    Focus,
}

/// One panel of the 3D view drawn headless in light or dark; `views` are the saved views.
#[cfg(test)]
pub(crate) fn panel_probe(
    cat: &ddc_ui::Catalog,
    kind: PanelKind,
    light: bool,
    views: &[&str],
) -> crate::layout_contract::Probe {
    use ddc_ui::{Density, Mode, Theme};
    let mut v = Viewport::new();
    v.nav.labels = super::Labels::load(cat);
    v.dark = !light;
    v.section_box = Some(Aabb {
        min: ddc_render::glam::Vec3::ZERO,
        max: ddc_render::glam::Vec3::splat(5.0),
    });
    v.nav.level_view = Some((1, 3.0));
    v.nav.saved = views.iter().enumerate().map(|(i, n)| (i as i64 + 1, n.to_string())).collect();
    v.nav.current = Some(1);
    for c in CATS {
        v.nav.rules.insert(c.to_string(), CatRule { visible: false, transparency: 30 });
    }
    let scene = Scene::default();
    let (ctx, _) = crate::layout_contract::driven_ctx();
    let mode = if light { Mode::Light } else { Mode::Dark };
    let mut th = Theme::new(mode, Density::Compact);
    let id = egui::Id::new("layout.v3d_panel");
    let mut last = Default::default();
    for _ in 0..4 {
        last = crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut |ctx| {
            // the category window is a dialog of its own, as the view opens it
            if kind == PanelKind::Graphics {
                vg_window(ctx, &mut v, id, Pos2::new(40.0, 60.0));
                return;
            }
            egui::Area::new(id).fixed_pos(Pos2::new(40.0, 60.0)).show(ctx, |ui| {
                let t = ddc_ui::theme::of(ui.ctx());
                match kind {
                    // on its plate, as the view draws it
                    PanelKind::Box => {
                        let dark = v.dark;
                        frame(dark).show(ui, |ui| box_panel(&mut v, ui, &scene, 0.0));
                    }
                    // in the menu frame the view's drop-down gives it
                    PanelKind::Views => {
                        egui::Frame::menu(ui.style()).show(ui, |ui| views_body(&mut v, ui, &t));
                    }
                    PanelKind::Graphics => {}
                    PanelKind::Focus => {
                        v.nav.focus_info.legend = vec![
                            ([0, 112, 192], cat.t("mep.kind.supply_air")),
                            ([192, 0, 0], cat.t("mep.kind.heating")),
                        ];
                        v.nav.focus_info.storeys = super::focus::storeys(
                            views.iter().enumerate().map(|(i, n)| (i as i64, n.to_string(), i as f64 * 3.0)).collect(),
                        );
                        let dark = v.dark;
                        frame(dark).show(ui, |ui| super::focus::body(&mut v, ui, &scene));
                    }
                }
            });
        });
    }
    // the box is a bare area on a plate, not a window: its room is the plate less its margin
    if matches!(kind, PanelKind::Box | PanelKind::Focus) {
        last.inner = egui::AreaState::load(&ctx, id).map(|a| a.rect().shrink(space::XS));
    }
    // the views list is a menu: its room is the menu frame less the menu margin
    if kind == PanelKind::Views {
        let m = ctx.style().spacing.menu_margin;
        last.inner = egui::AreaState::load(&ctx, id).map(|a| {
            let r = a.rect();
            egui::Rect::from_min_max(
                r.min + egui::vec2(f32::from(m.left), f32::from(m.top)),
                r.max - egui::vec2(f32::from(m.right), f32::from(m.bottom)),
            )
        });
    }
    last
}

/// Category visibility and transparency in this 3D view.
fn vg_panel(v: &mut Viewport, ui: &mut egui::Ui) {
    let (vis, tr) = (
        v.nav.t("v3d.vg.visible").to_owned(),
        v.nav.t("v3d.vg.transparency").to_owned(),
    );
    let th = ddc_ui::theme::of(ui.ctx());
    let ctl = th.d().control;
    // a grid cell offers the width its column had last frame and the checkbox shrinks to it,
    // so the column starts as wide as the longest category name, or that name stays cut
    let font = th.font(ddc_ui::theme::Role::Body);
    let widest = CATS
        .iter()
        .map(|c| {
            let name = v.nav.t(&super::cat_key(c)).to_owned();
            ui.painter().layout_no_wrap(name, font.clone(), egui::Color32::PLACEHOLDER).size().x
        })
        .fold(0.0f32, f32::max);
    let check_w = ddc_ui::theme::control::CHECK + space::SM + widest.ceil();
    egui::Grid::new("v3d_vg_grid")
        .num_columns(2)
        .spacing([space::MD, space::XXS])
        .min_col_width((ctl * 5.0).max(check_w))
        .show_sided(ui, "v3d_vg_grid", |ui| {
            ddc_ui::widgets::shell_kit::section_title(ui, &th, &vis);
            ddc_ui::widgets::shell_kit::section_title(ui, &th, &tr);
            ui.end_row();
            for c in CATS {
                let name = v.nav.t(&super::cat_key(c)).to_owned();
                let mut r = v.nav.rules.get(c).copied().unwrap_or_default();
                // the category name is the checkbox label, so it carries an accessible name
                let shown = ddc_ui::widgets::checkbox(ui, &th, &mut r.visible, &name);
                let mut t = r.transparency as u32;
                ui.horizontal(|ui| {
                    // the slider and its number are two controls: each is read with its category
                    let slider = egui::Slider::new(&mut t, 0..=90).show_value(false);
                    let s = ui.add_enabled(r.visible, slider).labelled_by(shown.id);
                    s.widget_info(|| egui::WidgetInfo::slider(r.visible, f64::from(t), &name));
                    let number = egui::DragValue::new(&mut t).range(0..=90).suffix(" %").update_while_editing(false); // design-lint: widget
                    let n = ui.add_enabled(r.visible, number).labelled_by(shown.id);
                    n.widget_info(|| {
                        let mut info = egui::WidgetInfo::drag_value(r.visible, f64::from(t));
                        info.label = Some(name.clone());
                        info
                    });
                    n.why_off("option");
                    s.why_off("option");
                });
                r.transparency = t as u8;
                if r == CatRule::default() {
                    v.nav.rules.remove(c);
                } else {
                    v.nav.rules.insert(c.to_string(), r);
                }
                ui.end_row();
            }
        });
    ui.add_space(space::XS);
    let (ports, tip) = (v.nav.t("v3d.vg.ports").to_owned(), v.nav.t("v3d.vg.ports.tip").to_owned());
    let mark = v.nav.ports.then_some("check");
    if ddc_ui::widgets::menu_item_icon(ui, &th, mark, &ports, "", ddc_ui::widgets::MenuTone::Normal, true).on_hover_text(tip).clicked() {
        v.nav.ports = !v.nav.ports;
    }
    ui.add_space(space::XS);
    let reset = v.nav.t("v3d.vg.reset").to_owned();
    if ddc_ui::widgets::Button::secondary(&reset).small().show(ui, &th).clicked() {
        v.nav.rules.clear();
        v.nav.ports = true;
    }
}

#[cfg(test)]
mod tests {
    /// A turned box put round the selection by the panel button holds all of it.
    #[test]
    fn the_fit_button_of_the_box_panel_takes_the_turn_back() {
        use ddc_render::{glam::Vec3, Aabb, Scene, SceneMesh};
        let ends = [Vec3::ZERO, Vec3::new(10.0, 0.2, 3.0)];
        let scene = Scene::new(vec![SceneMesh {
            element: 0,
            tag: 0,
            positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.2, 3.0]],
            triangles: vec![[0, 1, 2]],
        }]);
        let mut v = crate::viewport::Viewport::new();
        v.nav.labels = crate::view3d::Labels::load(&ddc_ui::Catalog::new(ddc_ui::Lang::En));
        v.section_box = Some(Aabb { min: Vec3::splat(-1.0), max: Vec3::splat(2.0) });
        v.turn = 0.7;
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let id = egui::Id::new("fit.probe");
        let mut pass = |v: &mut crate::viewport::Viewport, events: Vec<egui::Event>| {
            crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |ctx| {
                egui::Area::new(id).fixed_pos(egui::pos2(40.0, 60.0)).show(ctx, |ui| super::box_panel(v, ui, &scene, 0.0));
            });
        };
        for _ in 0..3 {
            pass(&mut v, vec![]);
        }
        let pos = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("layout.v3d_fit"))).expect("the button is drawn").center();
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        pass(&mut v, vec![egui::Event::PointerMoved(pos)]);
        pass(&mut v, vec![button(true)]);
        pass(&mut v, vec![button(false)]);
        let b = v.section_box.unwrap();
        assert!((b.min.x + 0.3).abs() < 1e-4 && (b.max.x - 10.3).abs() < 1e-4, "{b:?}");
        assert_eq!(v.turn, 0.0);
        assert!(ends.iter().all(|p| v.clip().keeps(*p)), "the ends of the selection are cut");
    }

    /// Box and plane fields show whole millimetres, whatever a pull has left.
    #[test]
    fn the_cut_fields_show_no_fractions_of_a_millimetre() {
        use ddc_render::{glam::Vec3, Aabb, Scene};
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        for plane in [false, true] {
            let mut v = crate::viewport::Viewport::new();
            v.nav.units = crate::units::Units::Metric;
            let frame = Aabb { min: Vec3::ZERO, max: Vec3::new(18.299_999, 9.100_83, 3.0) };
            v.section_box = Some(frame);
            v.section_plane = plane.then_some(crate::view3d::section_plane::Cut {
                face: crate::view3d::boxdrag::Face { axis: 1, hi: true },
                frame,
                saved: None,
                saved_turn: 0.0,
            });
            assert_eq!(crate::view3d::section_plane::active(&v).is_some(), plane);
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let mut texts = vec![];
            for _ in 0..3 {
                texts.clear();
                let out = ctx.run(Default::default(), |c| {
                    egui::CentralPanel::default().show(c, |ui| super::box_panel(&mut v, ui, &Scene::default(), 0.0));
                });
                out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
            }
            let u = v.nav.units;
            let want: &[f64] = if plane { &[9.101] } else { &[18.3, 9.101, 3.0] };
            for x in want {
                let text = crate::units::edit_length(*x, u);
                assert!(texts.iter().any(|t| t.contains(&text)), "{plane}: {text} in {texts:?}");
            }
            let now = v.section_box.unwrap();
            assert_eq!(now, frame, "looking at the numbers moves nothing");
        }
    }

    /// The off button of the panel keeps a pulled box and lets one round everything go.
    #[test]
    fn the_off_button_of_the_panel_remembers_only_a_box_that_cuts() {
        use ddc_render::{glam::Vec3, Aabb, Scene};
        let model = |x: f32| Some(Aabb { min: Vec3::ZERO, max: Vec3::new(x, 6.0, 3.0) });
        for (top, again) in [(3.3, 20.3), (1.2, 10.3)] {
            let mut scene = Scene::new(vec![]);
            scene.bounds = model(10.0);
            let mut v = crate::viewport::Viewport::new();
            v.section_box = Some(Aabb { min: Vec3::splat(-0.3), max: Vec3::new(10.3, 6.3, top) });
            let (ctx, mut th) = crate::layout_contract::driven_ctx();
            let id = egui::Id::new("off.probe");
            let mut pass = |v: &mut crate::viewport::Viewport, events: Vec<egui::Event>| {
                crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |ctx| {
                    egui::Area::new(id).fixed_pos(egui::pos2(40.0, 60.0)).show(ctx, |ui| super::box_panel(v, ui, &scene, 0.0));
                });
            };
            for _ in 0..3 {
                pass(&mut v, vec![]);
            }
            let pos = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("layout.v3d_box_off"))).expect("the button is drawn").center();
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            pass(&mut v, vec![egui::Event::PointerMoved(pos)]);
            pass(&mut v, vec![button(true)]);
            pass(&mut v, vec![button(false)]);
            assert_eq!(v.section_box, None, "off");
            v.switch_box(None, model(20.0));
            let b = v.section_box.expect("on again");
            assert!((b.max.x - again).abs() < 1e-4, "{top}: {b:?}");
        }
    }

    #[test]
    fn a_storey_cut_is_raised_from_another_storey_by_the_difference_only() {
        use ddc_render::glam::Vec3;
        let mut v = super::Viewport::new();
        v.rebase(0.0);
        v.section_box = Some(super::Aabb { min: Vec3::new(0.0, 0.0, -0.3), max: Vec3::new(9.0, 6.0, 1.2) });
        v.nav.level_view = Some((1, 1.2));
        // a storey 6 m higher becomes the current one
        v.rebase(6.0);
        super::raise_cut(&mut v, 1.5);
        let top = v.section_box.unwrap().max.z;
        assert!((top + 4.5).abs() < 1e-4, "1.5 m above the view's own storey, not above the current one: {top}");
        assert_eq!(v.nav.level_view, Some((1, 1.5)));
    }

    #[test]
    fn the_hint_gives_way_to_the_selection_card() {
        use egui::{pos2, vec2, Rect};
        for view in [Rect::from_min_size(pos2(30.0, 190.0), vec2(940.0, 420.0)), Rect::from_min_size(pos2(30.0, 190.0), vec2(1580.0, 780.0))] {
            let bar = Rect::from_min_size(view.min + vec2(16.0, 8.0), vec2(360.0, 34.0));
            // one and two lines of a long translation
            for size in [vec2(620.0, 26.0), vec2(880.0, 44.0)] {
                let bottom = view.bottom() - 40.0;
                let plate = |at: egui::Pos2| Rect::from_min_max(pos2(at.x - size.x / 2.0, at.y - size.y), pos2(at.x + size.x / 2.0, at.y));
                // the card where the strip would stand: low, then high with the selection low
                let low = Rect::from_min_size(pos2(view.left() + 40.0, bottom - 30.0), vec2(430.0, 40.0));
                let high = Rect::from_min_size(view.min + vec2(22.0, 50.0), vec2(430.0, 40.0));
                let sel = Rect::from_min_max(pos2(view.left() + 100.0, view.top() + 150.0), pos2(view.right() - 100.0, view.bottom()));
                for (sel, card) in [(None, low), (Some(sel), high)] {
                    if let Some(at) = super::hint_spot(view, Some(size), bottom, None, bar, sel, &[card]) {
                        let p = plate(at);
                        assert!(!p.intersects(card), "{view:?} {size:?}: hint {p:?} on the card {card:?}");
                        assert!(!sel.is_some_and(|s| p.intersects(s)), "{view:?} {size:?}: hint {p:?} on the selection");
                    }
                }
                let moved = super::hint_spot(view, Some(size), bottom, None, bar, None, &[low]);
                assert!(moved.is_some(), "{view:?} {size:?}: there is room above the card");
            }
        }
    }

    use super::*;
    use crate::units::Units;
    use crate::view3d::{Labels, LABEL_KEYS};

    const TIPS: [&str; 5] = [
        "v3d.proj.to_ortho",
        "v3d.proj.to_persp",
        "v3d.views",
        "v3d.vg.title",
        "v3d.temp.show_all",
    ];

    #[test]
    fn panels_use_kit_widgets_only() {
        let src = include_str!("overlay.rs");
        let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
        let raws = [".checkbox(", ".small_button(", ".selectable_label(", ".button("];
        for raw in raws {
            assert!(!prod.contains(raw), "raw widget {raw} in view3d/overlay.rs");
        }
    }

    #[test]
    fn panels_pass_the_layout_contract_in_both_themes_and_languages() {
        use super::{panel_probe, PanelKind};
        let long = "A very long saved view name that must be elided and never push the buttons out";
        let ru = "\u{41e}\u{447}\u{435}\u{43d}\u{44c} \u{434}\u{43b}\u{438}\u{43d}\u{43d}\u{43e}\
                  \u{435} \u{438}\u{43c}\u{44f} \u{441}\u{43e}\u{445}\u{440}\u{430}\u{43d}\u{451}\
                  \u{43d}\u{43d}\u{43e}\u{433}\u{43e} \u{432}\u{438}\u{434}\u{430} \u{434}\u{43b}\
                  \u{44f} \u{43f}\u{440}\u{43e}\u{432}\u{435}\u{440}\u{43a}\u{438}";
        let views = [long, ru, "N", "Plan"];
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            for kind in [PanelKind::Box, PanelKind::Views, PanelKind::Graphics, PanelKind::Focus] {
                for light in [false, true] {
                    let p = panel_probe(&cat, kind, light, &views);
                    let tag = format!("{kind:?} {lang:?} light={light}");
                    crate::layout_contract::assert_contract(&tag, &p, false);
                    assert!(!p.controls.is_empty(), "{tag}: nothing drawn");
                    if kind == PanelKind::Graphics {
                        let boxes = p
                            .controls
                            .iter()
                            .filter(|c| c.role == egui::accesskit::Role::CheckBox)
                            .count();
                        assert_eq!(boxes, CATS.len(), "{tag}: one named checkbox per category");
                        assert!(p
                            .controls
                            .iter()
                            .filter(|c| c.role == egui::accesskit::Role::CheckBox)
                            .all(|c| !c.label.is_empty()), "{tag}: unnamed checkbox");
                    }
                    if kind == PanelKind::Views {
                        assert!(p.elided.iter().any(|t| t == long), "{tag}: long name not elided");
                    }
                }
            }
        }
    }

    #[test]
    fn projection_item_follows_camera_and_graphics_follows_panel() {
        let [p, vw, g] = bar_items(false, false);
        assert!(!p.on && !g.on && !vw.on);
        assert_eq!(p.tip, "v3d.proj.to_ortho");
        let [p, _, g] = bar_items(true, true);
        assert!(p.on && g.on);
        assert_eq!(p.tip, "v3d.proj.to_persp");
        assert_ne!(bar_items(true, false)[0].icon, bar_items(false, false)[0].icon);
    }

    #[test]
    fn render_menu_has_an_icon_and_a_text_for_every_choice() {
        assert!(ddc_ui::icons::source(RENDER_ICON).is_some(), "{RENDER_ICON}");
        let keys: Vec<String> = SKY_CHOICES.iter().map(|p| sky_key(*p)).collect();
        assert_eq!(keys[0], "v3d.render.sky.studio");
        for k in keys.iter().map(String::as_str).chain([
            "v3d.render.title",
            "v3d.render.sky",
            "v3d.render.bloom",
            "v3d.render.quality",
            "v3d.render.fast",
            "v3d.render.high",
        ]) {
            for code in ["en", "de", "es", "ar", "ja"] {
                let lang = ddc_ui::i18n::Lang::from_code(code);
                assert!(ddc_ui::i18n::Catalog::new(lang).table(lang).contains_key(k), "{code}: {k}");
            }
        }
    }

    #[test]
    fn fast_render_gathers_fewer_samples_without_reflections() {
        let fx = ddc_render::graphics::FrameFx { accum: 64, bloom: true, reflections: true, ..ddc_render::graphics::FrameFx::from_quality(ddc_render::Quality::High) };
        let fast = crate::viewport::RenderLook { fast: true, bloom_off: true }.apply(fx);
        assert_eq!(fast.accum, crate::viewport::FAST_SAMPLES);
        assert!(!fast.reflections && !fast.bloom);
        assert_eq!(crate::viewport::RenderLook::default().apply(fx), fx);
    }

    #[test]
    fn bar_items_use_embedded_icons_and_distinct_glyphs() {
        for (o, g) in [(false, false), (true, true)] {
            let items = bar_items(o, g);
            for it in items {
                assert!(ddc_ui::icons::source(it.icon).is_some(), "{}", it.icon);
            }
            assert!(items[0].icon != items[1].icon && items[1].icon != items[2].icon);
        }
    }

    #[test]
    fn tips_are_nonempty_in_both_languages() {
        for t in TIPS {
            assert!(LABEL_KEYS.contains(&t), "{t} missing from LABEL_KEYS");
        }
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let l = Labels::load(&ddc_ui::Catalog::new(lang));
            for o in [false, true] {
                for it in bar_items(o, false) {
                    assert_ne!(l.get(it.tip), it.tip, "{lang:?} {}", it.tip);
                    assert!(!l.get(it.tip).trim().is_empty());
                }
            }
            for k in ["v3d.temp.show_all", "v3d.walk.unit.m", "v3d.walk.unit.ft"] {
                assert_ne!(l.get(k), k, "{lang:?} {k}");
            }
            assert!(l.get("v3d.temp.show_all").contains("Esc"));
        }
    }

    #[test]
    fn walk_text_metric_has_unit_key_and_one_decimal() {
        let (n, k) = walk_text(1.5, Units::Metric, false);
        assert_eq!((n.as_str(), k), ("1.5", "v3d.walk.unit.m"));
    }

    #[test]
    fn walk_text_imperial_converts_and_uses_feet_key() {
        let (n, k) = walk_text(3.048, Units::Imperial, false);
        assert_eq!((n.as_str(), k), ("10.0", "v3d.walk.unit.ft"));
    }

    #[test]
    fn walk_text_russian_uses_decimal_comma() {
        let (n, _) = walk_text(1.5, Units::Metric, true);
        assert_eq!(n, "1,5");
    }

    #[test]
    fn walk_unit_labels_differ_per_language() {
        let en = Labels::load(&ddc_ui::Catalog::new(ddc_ui::Lang::En));
        let ru = Labels::load(&ddc_ui::Catalog::new(ddc_ui::Lang::Ru));
        for k in ["v3d.walk.unit.m", "v3d.walk.unit.ft"] {
            assert_ne!(en.get(k), ru.get(k), "{k}");
        }
    }

    /// Enter in the name field saves the view, without a name under the next free number.
    #[test]
    fn enter_saves_a_view_with_or_without_a_name() {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut v = Viewport::new();
        v.nav.labels = Labels::load(&ddc_ui::Catalog::new(ddc_ui::Lang::En));
        // of three views the first is deleted: "3D view 3" is still there
        v.nav.saved = vec![(2, "3D view 2".into()), (3, "3D view 3".into())];
        let mut save = |typed: &str| {
            let key = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let text = (!typed.is_empty()).then(|| egui::Event::Text(typed.to_owned()));
            for events in [vec![], text.into_iter().collect(), vec![key]] {
                let input = egui::RawInput { events, ..Default::default() };
                let _ = ctx.run(input, |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        let th = ddc_ui::theme::of(ui.ctx());
                        views_body(&mut v, ui, &th);
                    });
                });
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(SAVE_NAME)));
            }
            std::mem::take(&mut v.nav.pending)
        };
        assert_eq!(save(" Court "), [Action::Save("Court".into())]);
        assert_eq!(save(""), [Action::Save("3D view 4".into())]);
    }

    #[test]
    fn deleted_view_message_names_the_view_in_both_languages() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let c = ddc_ui::Catalog::new(lang);
            let s = c.tf("v3d.msg.deleted_named", &[("name", "North")]);
            assert!(s.contains("North") && !s.contains('{'), "{lang:?}: {s}");
        }
    }

    #[test]
    fn esc_drops_temp_only_when_canvas_owns_keys_and_not_walking() {
        assert!(esc_clears_temp(true, false, true, true));
        assert!(!esc_clears_temp(false, false, true, true));
        assert!(!esc_clears_temp(true, true, true, true));
        assert!(!esc_clears_temp(true, false, false, true));
        assert!(!esc_clears_temp(true, false, true, false));
    }
}

#[cfg(test)]
mod hint_tests {
    use super::*;

    #[test]
    fn the_navigation_hint_sits_above_the_recent_bar_at_every_density() {
        for control in [24.0_f32, 28.0, 32.0, 36.0] {
            let canvas_bottom = 700.0;
            // the bar: SM above the canvas bottom, two frame margins and a control row tall
            let bar_top = canvas_bottom - space::SM - (2.0 * space::XS + control);
            let hint = hint_bottom(canvas_bottom, control);
            assert!(hint < bar_top, "control {control}: hint bottom {hint} reaches the bar top {bar_top}");
            // the old resting place (a fixed gap over the canvas bottom) was inside the bar
            assert!(canvas_bottom - space::MD > bar_top, "control {control}");
        }
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    /// The row with the name field: a frame to take the focus, one to type `text` over the old name,
    /// one with `key`, which nobody after the row may see again when it is Esc.
    fn typed(text: &str, key: egui::Key) -> Viewport {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut v = Viewport::new();
        v.nav.renaming = Some((7, "Old".into()));
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        for ev in [vec![], vec![], vec![egui::Event::Text(text.into())], vec![press(key)], vec![]] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
                events: ev,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    if v.nav.renaming.is_some() {
                        rename_row(&mut v, ui, 7, "Old");
                    }
                    assert!(!ui.input(|i| i.key_pressed(egui::Key::Escape)), "Esc would close the list as well");
                });
            });
        }
        v
    }

    #[test]
    fn enter_renames_a_saved_view_and_escape_keeps_the_name() {
        let v = typed("Lobby ", egui::Key::Enter);
        assert_eq!(v.nav.pending, vec![Action::Rename(7, "Lobby".into())]);
        assert!(v.nav.renaming.is_none(), "the field closes");
        for (text, key) in [("Lobby", egui::Key::Escape), ("  ", egui::Key::Enter), ("Old", egui::Key::Enter)] {
            let v = typed(text, key);
            assert!(v.nav.pending.is_empty(), "{text:?} {key:?}: {:?}", v.nav.pending);
            assert!(v.nav.renaming.is_none());
        }
    }
}
