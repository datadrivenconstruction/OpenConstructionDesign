// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Strips over the view: recent commands, first-run tips. Undo after a command is a regular
//! toast tied to its history entry (`quick::track_runs`).
use crate::shell::EditorApp;
use ddc_ui::frecency;

pub const BAR_MAX: usize = 6;

/// How long recent commands stay above the status bar after a command runs.
pub const RECENT_SECS: f64 = 4.0;
/// The strip waits this long for the pointer that left its button, s.
const LINGER_SECS: f64 = 1.0;

/// Recent commands strip: shown for a while after a command and while hovered, never resting
/// over the drawing.
#[derive(Clone, Debug, Default)]
pub struct Recent {
    seq: Option<u64>,
    at: Option<f64>,
    /// The status bar's recent button is hovered or focused this frame.
    pub hold: bool,
    /// Where the strip was drawn last: hovering it keeps it.
    rect: Option<egui::Rect>,
}

impl Recent {
    /// Usage number this frame; a new one (a command ran) starts the timer. The first one seen
    /// is the stored history, not a run.
    pub fn note(&mut self, seq: u64, now: f64) {
        if self.seq.is_some_and(|s| s != seq) {
            self.at = Some(now);
        }
        self.seq = Some(seq);
    }

    pub fn visible(&self, now: f64, hovered: bool) -> bool {
        hovered || self.hold || self.at.is_some_and(|t| now - t < RECENT_SECS)
    }

    /// Where the strip stands this frame.
    pub fn rect(&self) -> Option<egui::Rect> {
        self.rect
    }

    /// The way from the status bar's button up to the strip: it stays a moment longer.
    pub fn linger(&mut self, now: f64) {
        let at = now - RECENT_SECS + LINGER_SECS;
        self.at = Some(self.at.map_or(at, |t| t.max(at)));
    }

    /// Seconds until the timer hides the strip.
    pub fn left(&self, now: f64) -> Option<f64> {
        self.at
            .map(|t| RECENT_SECS - (now - t))
            .filter(|s| *s > 0.0)
    }
}

/// Recent commands right above the status bar: a click runs one, the one Enter repeats carries
/// its key. Hidden while a tool or a window owns the input.
pub fn recent_bar(
    app: &mut EditorApp,
    ctx: &egui::Context,
    area: egui::Rect,
    fire: &mut Vec<String>,
) {
    use ddc_ui::theme::{space, stroke, Role};
    use ddc_ui::widgets;
    // beside the assistant card and above its folded button
    let area = crate::ai::ui::card::recent_area(area);
    let now = ctx.input(|i| i.time);
    let seq = frecency::with(|u| u.seq);
    let r = &mut app.sbar.recent;
    r.note(seq, now);
    let hold = std::mem::take(&mut r.hold);
    if hold {
        r.linger(now);
    }
    let hovered = r
        .rect
        .zip(ctx.pointer_hover_pos())
        .is_some_and(|(rect, p)| rect.expand(space::SM).contains(p));
    let wanted = (hold || r.visible(now, hovered)) && (hold || !app.quick.ux.bar_off);
    let ids: Vec<String> = frecency::with(|u| u.recent(BAR_MAX))
        .into_iter()
        .filter(|i| app.sh.reg.get(i).is_some())
        .collect();
    let show = wanted && super::idle(app) && !ids.is_empty();
    let fade = ctx.animate_bool_with_time(
        egui::Id::new("ddc.quick.bar.fade"),
        show,
        ddc_ui::theme::MOTION_FAST_S,
    );
    if let Some(s) = app.sbar.recent.left(now).filter(|_| show) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(s));
    }
    if fade <= 0.0 || ids.is_empty() {
        app.sbar.recent.rect = None;
        return;
    }
    let repeat = frecency::with(|u| u.last_repeatable(&app.sh.reg).map(String::from));
    let enter = super::keys_text(app, "app.repeat");
    // (id, chip label, tooltip title, tooltip keys, repeated by Enter)
    let mut seen: Vec<String> = Vec::new();
    let rows: Vec<(String, String, String, String, bool)> = ids
        .iter()
        .filter_map(|id| {
            let name = super::label(app, id);
            // the ribbon's short caption tells apart what a long shared prefix would cut off
            let chip = chip_label(&app.sh.cat, app.sh.reg.get(id), &name);
            if seen.contains(&chip) {
                return None;
            }
            seen.push(chip.clone());
            let rep = repeat.as_deref() == Some(id.as_str());
            let (tip, keys) = if rep {
                let t = app.sh.cat.tf("quick.bar.repeat_tip", &[("cmd", &name)]);
                (t, enter.clone())
            } else {
                (name.clone(), super::keys_text(app, id))
            };
            Some((id.clone(), chip, tip, keys, rep))
        })
        .collect();
    let th = &app.sh.theme;
    let head = app.sh.cat.t("quick.bar.recent");
    // above the view's own chips, which stand in the same corner
    let last = app.sbar.recent.rect.map_or(egui::vec2(space::XXL, space::XXL), |r| r.size());
    // the row of view chips is kept free even before the view has reported it
    let row = crate::plan_hud::HUD_MARGIN + crate::plan_hud::CHIP_H;
    let at = area.left_bottom() + egui::vec2(space::SM, -row - space::SM);
    let want = egui::Rect::from_min_size(at - egui::vec2(0.0, last.y), last);
    let mut taken = crate::foot::rects(ctx);
    taken.extend(crate::top_stack::foot_cards(ctx, area));
    let bottom = crate::foot::bottom_for(want, &taken);
    // no clear place in a small view: the strip waits, it never stands on anything
    let size = egui::vec2(last.x.max(360.0), last.y.max(34.0));
    let spot = egui::Rect::from_min_size(egui::pos2(at.x, bottom - size.y), size);
    let tags = ddc_ui::widgets::toasts::loose_areas(ctx, &["ddc.quick.bar"], 2500.0);
    if tags.iter().any(|t| t.intersects(area)) || spot.top() < area.center().y || taken.iter().any(|t| t.intersects(spot)) {
        app.sbar.recent.rect = None;
        return;
    }
    let out = egui::Area::new(egui::Id::new("ddc.quick.bar"))
        .order(egui::Order::Middle)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(egui::pos2(at.x, bottom))
        .show(ctx, |ui| {
            ui.set_opacity(fade);
            egui::Frame::new()
                .fill(th.c("bg.elevated"))
                .stroke(egui::Stroke::new(stroke::HAIRLINE, th.c("border.subtle")))
                .corner_radius(th.radius("md"))
                .shadow(th.shadow(1))
                .inner_margin(egui::Margin::same(space::XS as i8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::XXS;
                        ui.add_space(space::XS);
                        ui.label(
                            egui::RichText::new(ddc_ui::rtl::display(&head))
                                .font(th.font(Role::Caption))
                                .color(th.c("text.secondary")),
                        );
                        ui.add_space(space::XS);
                        for (id, name, tip, keys, rep) in &rows {
                            let g = ui.painter().layout_no_wrap(
                                ddc_ui::rtl::display(name).into_owned(),
                                th.font(Role::Body),
                                th.c("text.primary"),
                            );
                            let kw = if *rep {
                                space::XS + keycaps_w(ui, th, &enter)
                            } else {
                                0.0
                            };
                            let w = space::SM + g.size().x + kw + space::SM;
                            let (r, resp) = ui.allocate_exact_size(
                                egui::vec2(w, space::XL),
                                egui::Sense::click(),
                            );
                            let fg = widgets::paint_state(ui, th, r, &resp, false);
                            let fg = if *rep { th.c("text.primary") } else { fg };
                            let cy = r.center().y;
                            let gy = cy - g.size().y / 2.0;
                            ui.painter()
                                .galley(egui::pos2(r.left() + space::SM, gy), g, fg);
                            if *rep {
                                let right = egui::pos2(r.right() - space::SM, cy);
                                widgets::paint_keycaps(ui.painter(), th, right, &enter);
                            }
                            let resp = widgets::rich_tooltip(resp, th, tip, "", keys);
                            if resp.clicked() {
                                fire.push(id.clone());
                            }
                        }
                    });
                });
        });
    app.sbar.recent.rect = Some(out.response.rect);
}

/// Width `paint_keycaps` takes for `keys`.
fn keycaps_w(ui: &egui::Ui, th: &ddc_ui::Theme, keys: &str) -> f32 {
    use ddc_ui::theme::{control, space, Role};
    let caps: Vec<f32> = keys
        .split(['+', ' '])
        .filter(|k| !k.is_empty())
        .map(|k| {
            let g = ui.painter().layout_no_wrap(
                k.to_string(),
                th.font(Role::Caption),
                th.c("text.secondary"),
            );
            (g.size().x + space::MD).max(control::KEYCAP_H)
        })
        .collect();
    caps.iter().sum::<f32>() + space::XS * caps.len().saturating_sub(1) as f32
}

/// Chip caption of a recent command: its ribbon short label, else its name, cut to the chip.
fn chip_label(cat: &ddc_ui::Catalog, cmd: Option<&ddc_ui::Command>, name: &str) -> String {
    let full = cmd.map_or_else(|| name.to_string(), |c| ddc_ui::widgets::ribbon::short_label(cat, c));
    short(&full, 24)
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n - 1).collect();
        format!("{t}…")
    }
}

/// Tips deck: shown after the first-run welcome, until the "Don't show again" option is chosen.
pub fn tips(app: &mut EditorApp, ctx: &egui::Context, area: egui::Rect) {
    // not on top of a tool, the palette, or recovery/warning windows
    if !app.quick.tips.open || !app.prefs.first_run_done || !super::idle(app) {
        return;
    }
    let c = &app.sh.cat;
    let k = app.quick.tips.key();
    let n = ddc_ui::tips::TIPS.len();
    let title = c.t(&format!("tip.{k}.title"));
    let text = c.t(&format!("tip.{k}.text"));
    let count = c.tf(
        "quick.tips.count",
        &[
            ("i", &(app.quick.tips.idx + 1).to_string()),
            ("n", &n.to_string()),
        ],
    );
    let (prev, next, done, head) = (
        c.t("quick.tips.prev"),
        if app.quick.tips.idx + 1 >= n {
            c.t("quick.tips.finish")
        } else {
            c.t("quick.tips.next")
        },
        c.t("quick.tips.never"),
        c.t("quick.tips.head"),
    );
    let mut act = 0;
    let deck = egui::Id::new("ddc.quick.tips");
    let size = ctx.memory(|m| m.area_rect(deck)).map_or(egui::vec2(336.0, 150.0), |r| r.size());
    // no room: the deck comes back when the view is larger or the messages are gone
    let Some(at) = crate::top_stack::free_spot(ctx, area, size, 12.0) else {
        return;
    };
    egui::Area::new(deck)
        .order(ddc_ui::z::Z::Canvas.order())
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_max_width(310.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(head).weak().small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(count).weak().small());
                        });
                    });
                    ui.label(egui::RichText::new(title).strong());
                    ui.label(text);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.small_button(done).clicked() {
                            act = 3;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(next).clicked() {
                                act = 2;
                            }
                            if app.quick.tips.idx > 0 && ui.button(prev).clicked() {
                                act = 1;
                            }
                        });
                    });
                });
        });
    let t = &mut app.quick.tips;
    match act {
        1 => t.prev(),
        2 => t.next(),
        3 => t.finish(),
        _ => return,
    }
    if t.done {
        app.quick.ux.tips_done = true;
        app.quick.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn style_chips_differ_in_every_language() {
        let reg = ddc_ui::Registry::builtin();
        for lang in ddc_ui::Lang::ALL {
            let cat = ddc_ui::Catalog::new(*lang);
            let mut seen = std::collections::HashSet::new();
            for id in ["view.style_xray", "view.style_realistic", "view.style_hidden", "view.style_wireframe"] {
                let name = cat.t(&format!("cmd.{id}"));
                let chip = super::chip_label(&cat, reg.get(id), &name);
                assert!(seen.insert(chip.clone()), "{lang:?}: '{chip}' repeats");
                assert!(!chip.ends_with('…'), "{lang:?}: '{chip}' is cut");
            }
        }
    }

    /// The strip is drawn clear of the zoom and fit chips of the plan below it.
    #[test]
    fn recent_strip_leaves_the_view_chips_free() {
        use crate::plan_hud as hud;
        let mut app = crate::layout_contract::app_in(ddc_ui::Lang::De);
        ddc_ui::frecency::note("mgr.scope");
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(980.0, 700.0));
        let ctx = crate::layout_contract::font_ctx();
        for _ in 0..3 {
            app.sbar.recent.hold = true;
            let _ = ctx.run(Default::default(), |ctx| super::recent_bar(&mut app, ctx, area, &mut vec![]));
        }
        let strip = app.sbar.recent.rect.expect("the strip is drawn");
        let w = hud::HudIn { name_w: 90.0, scale_w: 80.0, fit_w: 50.0, bar_px: 120.0, bar_label_w: 50.0 };
        let h = hud::layout(area, w);
        for chip in [h.name, h.scale, h.fit] {
            assert!(hud::shown(chip) && !strip.intersects(chip), "{strip:?} over {chip:?}");
        }
    }

    /// A name up to the limit shows whole, a longer one is cut to it.
    #[test]
    fn recent_names_keep_24_characters() {
        let reg = ddc_ui::Registry::builtin();
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::De);
        let name = cat.t("cmd.mgr.scope");
        let chip = super::chip_label(&cat, reg.get("mgr.scope"), &name);
        assert!(!chip.ends_with('\u{2026}'), "{chip}");
        assert_eq!(super::chip_label(&cat, None, &"W".repeat(24)), "W".repeat(24));
        let long = super::chip_label(&cat, None, &"W".repeat(25));
        assert_eq!(long, format!("{}\u{2026}", "W".repeat(23)));
    }

    #[test]
    fn short_labels() {
        assert_eq!(super::short("Wall", 18), "Wall");
        assert_eq!(
            super::short("A very long command name", 10),
            "A very lo\u{2026}"
        );
    }
}
