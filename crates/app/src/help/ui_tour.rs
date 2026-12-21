// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Interface tour: eight short steps over the real screen (ribbon, browser, canvas, properties,
//! assistant, help, density). Opens once after the first-start setup, skippable at any step
//! (Esc or "Skip"), again from the help window. Finished or skipped it never returns on its own
//! (`Prefs::ui_tour_done`). A step whose panel is not on screen shows its card in the middle.
use crate::prefs::Prefs;
use crate::shell::EditorApp;
use ddc_ui::theme::{space, stroke, Role};
use ddc_ui::widgets::Button;
use egui::{Pos2, Rect, Vec2};
use std::cell::RefCell;

/// Card width including margins.
pub const CARD_W: f32 = 360.0;

/// One step: its text keys are `ui_tour.<key>.title` / `.body`; `region` is the help-context key
/// of the highlighted part of the screen (`tour.ribbon` is the union of the ribbon buttons).
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub key: &'static str,
    pub region: Option<&'static str>,
}

pub const RIBBON: &str = "tour.ribbon";

pub const STEPS: [Step; 8] = [
    Step { key: "welcome", region: None },
    Step { key: "ribbon", region: Some(RIBBON) },
    Step { key: "browser", region: Some("panel.browser") },
    Step { key: "canvas", region: Some("tour.canvas") },
    Step { key: "props", region: Some("panel.properties") },
    Step { key: "ai", region: Some("ai.panel") },
    Step { key: "help", region: None },
    Step { key: "density", region: None },
];

/// What a click did to the tour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    None,
    /// Walked past the last step or skipped: remember it.
    End,
}

#[derive(Clone, Debug, Default)]
pub struct Tour {
    pub open: bool,
    pub step: usize,
    /// The step whose Next button already took the keyboard focus.
    pub focused: Option<usize>,
}

impl Tour {
    pub fn start(&mut self) {
        self.open = true;
        self.step = 0;
        self.focused = None;
    }
    pub fn next(&mut self) -> Out {
        if self.step + 1 >= STEPS.len() {
            return self.skip();
        }
        self.step += 1;
        Out::None
    }
    pub fn back(&mut self) {
        self.step = self.step.saturating_sub(1);
    }
    pub fn skip(&mut self) -> Out {
        self.open = false;
        Out::End
    }
    pub fn last(&self) -> bool {
        self.step + 1 >= STEPS.len()
    }
}

thread_local! {
    static TOUR: RefCell<Tour> = RefCell::new(Tour::default());
}

/// Start the tour from its first step (help window).
pub fn start() {
    TOUR.with(|t| t.borrow_mut().start());
}

/// Open on step `n` (0-based, clamped): picture scripts.
pub fn open_at(n: usize) {
    TOUR.with(|t| {
        let mut t = t.borrow_mut();
        t.start();
        t.step = n.min(STEPS.len() - 1);
    });
}

pub fn is_open() -> bool {
    TOUR.with(|t| t.borrow().open)
}

/// Offered on its own once: after the setup, never finished or skipped before, and not to
/// someone who has used the editor for a while (recent projects or files; a settings file of an
/// older version already counts as done when it is read).
pub fn wanted(p: &Prefs) -> bool {
    p.onboarded && !p.ui_tour_done && p.recent_projects.is_empty() && p.recent.is_empty()
}

/// Where the card goes: beside the highlighted region on the side with more room, below a wide
/// bar at the top, in the middle of a wide area or when there is no region. Always inside `screen`.
pub fn card_pos(screen: Rect, region: Option<Rect>, card: Vec2) -> Pos2 {
    let m = space::LG;
    let centre = screen.center() - card / 2.0;
    let raw = match region {
        None => centre,
        Some(r) if r.width() > screen.width() * 0.6 => {
            if r.top() < screen.top() + screen.height() * 0.3 && r.height() < screen.height() * 0.4 {
                Pos2::new(r.left() + m, r.bottom() + space::SM)
            } else {
                r.center() - card / 2.0
            }
        }
        Some(r) => {
            let room_right = screen.right() - r.right();
            let room_left = r.left() - screen.left();
            let y = r.top() + m;
            if room_right >= room_left {
                Pos2::new(r.right() + m, y)
            } else {
                Pos2::new(r.left() - m - card.x, y)
            }
        }
    };
    let max = Pos2::new(
        (screen.right() - card.x - m).max(screen.left()),
        (screen.bottom() - card.y - m).max(screen.top()),
    );
    // a window smaller than the card keeps the card's top-left corner on screen
    Pos2::new(
        raw.x.max(screen.left() + m).min(max.x),
        raw.y.max(screen.top() + m).min(max.y),
    )
}

/// Union of the ribbon buttons drawn now.
fn ribbon_rect(app: &EditorApp, ctx: &egui::Context) -> Option<Rect> {
    app.sh
        .reg
        .all()
        .iter()
        .filter_map(|c| ddc_ui::widgets::ribbon::button_rect(ctx, &c.id))
        .reduce(|a, b| a.union(b))
}

fn region(app: &EditorApp, ctx: &egui::Context, s: &Step) -> Option<Rect> {
    match s.region? {
        RIBBON => ribbon_rect(app, ctx),
        k => ddc_ui::help_ctx::rect_of(ctx, k),
    }
}

/// The tour per frame: starts itself once after the setup, draws the card, saves the end.
/// `busy`: another guide or the help window is open, so the tour does not start on its own.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context, busy: bool) {
    let mut tour = TOUR.with(|t| t.borrow().clone());
    if !tour.open {
        let quiet = !busy && !app.chrome.onboard.open && app.prefs.path.is_some();
        if quiet && wanted(&app.prefs) {
            tour.start();
        } else {
            return;
        }
    }
    let step = STEPS[tour.step.min(STEPS.len() - 1)];
    let area = region(app, ctx, &step);
    let c = &app.sh.cat;
    let title = c.t(&format!("ui_tour.{}.title", step.key));
    let body = c.t(&format!("ui_tour.{}.body", step.key));
    let (n, total) = ((tour.step + 1).to_string(), STEPS.len().to_string());
    let count = c.tf("ui_tour.count", &[("n", n.as_str()), ("total", total.as_str())]);
    let (next, done, back, skip) = (c.t("ui_tour.next"), c.t("ui_tour.done"), c.t("ui_tour.back"), c.t("ui_tour.skip"));
    let th = ddc_ui::theme::of(ctx);
    let s = th.sem();
    if let Some(r) = area {
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("ddc.ui_tour.hl")))
            .rect_stroke(r.expand(space::XS), th.radius("md"), egui::Stroke::new(stroke::FOCUS, s.accent), egui::StrokeKind::Outside);
    }
    let size = Vec2::new(CARD_W, ctx.data(|d| d.get_temp::<f32>(egui::Id::new("ddc.ui_tour.h"))).unwrap_or(180.0));
    let pos = card_pos(ctx.screen_rect(), area, size);
    let want_focus = tour.focused != Some(tour.step);
    tour.focused = Some(tour.step);
    let (mut go_next, mut go_back, mut go_skip) = (false, false, false);
    let out = egui::Area::new(egui::Id::new("ddc.ui_tour.card"))
        .order(ddc_ui::z::Z::Modal.order())
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(s.bg_elevated)
                .stroke(egui::Stroke::new(stroke::HAIRLINE, s.border_overlay))
                .corner_radius(th.radius("lg"))
                .shadow(th.shadow(3))
                .inner_margin(egui::Margin::same(space::MD as i8))
                .show(ui, |ui| {
                    ui.set_width(CARD_W - 2.0 * space::MD);
                    ui.label(th.rich(Role::BodyStrong, &title).color(s.text_primary));
                    ui.add_space(space::XS);
                    ui.label(th.rich(Role::Body, &body).color(s.text_secondary));
                    ui.add_space(space::MD);
                    ui.horizontal(|ui| {
                        ui.label(th.rich(Role::Caption, &count).color(s.text_secondary));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if tour.last() { &done } else { &next };
                            let b = Button::primary(label).small().show(ui, &th);
                            // Enter or Space moves on: the button takes the focus once per step
                            if want_focus {
                                b.request_focus();
                            }
                            go_next = b.clicked();
                            if tour.step > 0 {
                                go_back = Button::secondary(&back).small().show(ui, &th).clicked();
                            }
                            if !tour.last() {
                                go_skip = Button::quiet(&skip).small().show(ui, &th).clicked();
                            }
                        });
                    });
                });
        });
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ddc.ui_tour.h"), out.response.rect.height()));
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        go_skip = true;
    }
    let mut end = Out::None;
    if go_skip {
        end = tour.skip();
    } else if go_back {
        tour.back();
    } else if go_next {
        end = tour.next();
    }
    if end == Out::End {
        app.prefs.ui_tour_done = true;
        app.prefs.save();
    }
    TOUR.with(|t| *t.borrow_mut() = tour);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn six_to_eight_steps_walk_forward_and_end_once() {
        assert!((6..=8).contains(&STEPS.len()));
        let mut t = Tour::default();
        t.start();
        for i in 1..STEPS.len() {
            assert_eq!(t.next(), Out::None);
            assert_eq!(t.step, i);
        }
        assert!(t.last());
        assert_eq!(t.next(), Out::End);
        assert!(!t.open);
    }

    #[test]
    fn back_stops_at_the_first_step_and_skip_ends_anywhere() {
        let mut t = Tour::default();
        t.start();
        t.back();
        assert_eq!(t.step, 0);
        t.next();
        t.next();
        t.back();
        assert_eq!(t.step, 1);
        assert_eq!(t.skip(), Out::End);
        assert!(!t.open);
    }

    #[test]
    fn it_is_offered_after_the_setup_and_never_after_the_end() {
        let mut p = Prefs::default();
        assert!(!wanted(&p), "the setup comes first");
        p.onboarded = true;
        assert!(wanted(&p));
        p.ui_tour_done = true;
        assert!(!wanted(&p));
    }

    #[test]
    fn long_time_users_do_not_get_it() {
        let mut p = Prefs::default();
        p.onboarded = true;
        p.recent_projects = vec!["C:/a.ddc".into()];
        assert!(!wanted(&p), "recent projects");
        p.recent_projects.clear();
        p.recent = vec!["C:/a.ifc".into()];
        assert!(!wanted(&p), "recent files");
        // a settings file written before the tour existed, already set up
        assert!(Prefs::parse("onboarded=1\nlang=en\n").ui_tour_done);
        assert!(!wanted(&Prefs::parse("onboarded=1\nlang=en\n")));
        // one written by this version just after the setup is a new user
        let mut fresh = Prefs::default();
        fresh.onboarded = true;
        let back = Prefs::parse(&fresh.text());
        assert!(wanted(&back));
        assert!(!Prefs::parse("lang=en\n").ui_tour_done, "setup not done yet");
    }

    #[test]
    fn the_end_is_remembered_on_disk() {
        let mut p = Prefs::default();
        p.ui_tour_done = true;
        assert!(Prefs::parse(&p.text()).ui_tour_done);
        assert!(!Prefs::parse(&Prefs::default().text()).ui_tour_done);
    }

    #[test]
    fn the_card_stays_on_screen_next_to_its_region() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let card = vec2(CARD_W, 200.0);
        let left = Rect::from_min_size(pos2(0.0, 100.0), vec2(300.0, 600.0));
        let right = Rect::from_min_size(pos2(980.0, 100.0), vec2(300.0, 600.0));
        let bar = Rect::from_min_size(pos2(0.0, 40.0), vec2(1280.0, 90.0));
        let p = card_pos(screen, Some(left), card);
        assert!(p.x >= left.right(), "right of a left panel: {p:?}");
        let p = card_pos(screen, Some(right), card);
        assert!(p.x + card.x <= right.left(), "left of a right panel: {p:?}");
        let p = card_pos(screen, Some(bar), card);
        assert!(p.y >= bar.bottom(), "below the ribbon: {p:?}");
        for r in [None, Some(left), Some(right), Some(bar), Some(screen)] {
            let p = card_pos(screen, r, card);
            assert!(screen.contains_rect(Rect::from_min_size(p, card)), "{r:?} -> {p:?}");
        }
    }

    #[test]
    fn a_tiny_window_still_gets_a_card_position() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 200.0));
        let p = card_pos(screen, None, vec2(CARD_W, 240.0));
        assert!(p.x.is_finite() && p.y.is_finite() && p.x >= 0.0 && p.y >= 0.0);
    }
}
