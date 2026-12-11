// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The short first project from the start screen: four steps from walls to 3D, each counted by
//! the model (`tutorial::done`), each skippable, the whole guide closable at any time. Esc stays
//! with the tools: it never closes the card.

use super::tutorial::{self, Check, Field, Snap};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button};
use ddc_ui::{Catalog, Theme};

pub struct Step {
    pub check: Check,
    /// The tool "Show me" starts; text key `first.<n>` from 1.
    pub cmd: &'static str,
}

pub const STEPS: [Step; 4] = [
    Step { check: Check::More(Field::Walls, 4), cmd: "arch.wall_room" },
    Step { check: Check::More(Field::Doors, 1), cmd: "arch.door" },
    Step { check: Check::More(Field::Windows, 1), cmd: "arch.window" },
    Step { check: Check::View3d(true), cmd: "view.3d" },
];

#[derive(Default)]
pub struct First {
    pub open: bool,
    pub step: usize,
    base: Option<Snap>,
}

/// What the card asks the host to do after the frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    None,
    Run(&'static str),
}

impl First {
    pub fn start(&mut self) {
        *self = First { open: true, ..First::default() };
    }
    pub fn finished(&self) -> bool {
        self.step >= STEPS.len()
    }
    pub fn skip(&mut self) {
        self.step = (self.step + 1).min(STEPS.len());
        self.base = None;
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    /// Counts the current step against the state at its start; true when it counted.
    pub fn tick(&mut self, now: &Snap) -> bool {
        let Some(st) = STEPS.get(self.step) else { return false };
        let base = self.base.get_or_insert_with(|| now.clone());
        // a 3D view already open before the step does not count: it waits for a new switch
        let fresh = !matches!(st.check, Check::View3d(_)) || !tutorial::done(st.check, base, base);
        if fresh && tutorial::done(st.check, base, now) {
            self.skip();
            return true;
        }
        if !fresh && !tutorial::done(st.check, base, now) {
            self.base = Some(now.clone());
        }
        false
    }
}

/// The step texts in order, for the card and for the tests.
pub fn texts(c: &Catalog, f: &First) -> (String, String) {
    let head = c.tf("first.step", &[("n", &(f.step + 1).min(STEPS.len()).to_string()), ("m", &STEPS.len().to_string())]);
    let body = if f.finished() { c.t("first.done") } else { c.t(&format!("first.{}", f.step + 1)) };
    (head, body)
}

/// The card at the bottom of the window; it never takes the keyboard from the canvas.
pub fn show(ctx: &egui::Context, f: &mut First, c: &Catalog, th: &Theme) -> Out {
    let mut out = Out::None;
    if !f.open {
        return out;
    }
    let (head, body) = texts(c, f);
    egui::Area::new(egui::Id::new("ddc.first_project"))
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            widgets::card(ui, th, |ui| {
                ui.set_max_width(420.0);
                let title = c.t("first.title");
                ui.horizontal(|ui| {
                    ui.label(th.rich(Role::BodyStrong, &title).color(th.c("text.primary")));
                    if !f.finished() {
                        ui.label(th.rich(Role::Caption, &head).color(th.c("text.secondary")));
                    }
                });
                ui.add_space(space::XS);
                ui.add(egui::Label::new(th.rich(Role::Body, &body).color(th.c("text.primary"))).wrap());
                ui.add_space(space::SM);
                ui.horizontal_wrapped(|ui| {
                    if let Some(st) = STEPS.get(f.step) {
                        let (show, tip) = (c.t("first.show"), c.t("first.show_tip"));
                        if Button::primary(&show).tooltip(&tip, "").show(ui, th).clicked() {
                            out = Out::Run(st.cmd);
                        }
                        let (skip, skip_tip) = (c.t("first.skip"), c.t("first.skip_tip"));
                        if Button::quiet(&skip).tooltip(&skip_tip, "").show(ui, th).clicked() {
                            f.skip();
                        }
                    }
                    let (close, close_tip) = (c.t("first.close"), c.t("first.close_tip"));
                    if Button::quiet(&close).tooltip(&close_tip, "").show(ui, th).clicked() {
                        f.close();
                    }
                });
            });
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn snap(walls: i64, doors: i64, windows: i64, view3d: bool) -> Snap {
        let mut s = Snap { view3d, ..Snap::default() };
        s.set(Field::Walls, walls);
        s.set(Field::Doors, doors);
        s.set(Field::Windows, windows);
        s
    }

    #[test]
    fn the_steps_count_by_the_model_in_order_and_end_in_3d() {
        let mut f = First::default();
        f.start();
        assert!(!f.tick(&snap(0, 0, 0, false)), "the first frame only takes the base");
        assert!(!f.tick(&snap(3, 0, 0, false)), "three walls are not a room");
        assert!(f.tick(&snap(4, 0, 0, false)));
        assert_eq!(f.step, 1);
        assert!(!f.tick(&snap(4, 0, 0, false)));
        assert!(f.tick(&snap(4, 1, 0, false)));
        assert!(!f.tick(&snap(4, 1, 0, false)));
        assert!(f.tick(&snap(4, 1, 1, false)));
        assert!(!f.tick(&snap(4, 1, 1, false)));
        assert!(f.tick(&snap(4, 1, 1, true)));
        assert!(f.finished() && f.open, "the end stays on screen until closed");
        assert!(!f.tick(&snap(9, 9, 9, true)));
    }

    #[test]
    fn a_3d_view_open_before_the_step_waits_for_a_new_switch() {
        let mut f = First { open: true, step: 3, base: None };
        assert!(!f.tick(&snap(4, 1, 1, true)));
        assert!(!f.tick(&snap(4, 1, 1, true)), "already in 3D: not counted");
        assert!(!f.tick(&snap(4, 1, 1, false)));
        assert!(f.tick(&snap(4, 1, 1, true)));
    }

    #[test]
    fn every_step_can_be_skipped_and_the_guide_closed_at_any_time() {
        let mut f = First::default();
        f.start();
        for _ in 0..10 {
            f.skip();
        }
        assert!(f.finished() && f.step == STEPS.len());
        f.close();
        assert!(!f.open);
        f.start();
        assert!(f.open && f.step == 0, "starts again from the first step");
    }

    #[test]
    fn every_step_has_its_text_in_every_language() {
        for lang in [Lang::En, Lang::Ar, Lang::De, Lang::Es, Lang::Ja] {
            let c = Catalog::new(lang);
            let mut f = First::default();
            f.start();
            for i in 0..=STEPS.len() {
                let (head, body) = texts(&c, &f);
                assert!(!body.starts_with("first.") && !head.contains("{n}"), "{lang:?} {i}: {body}");
                if i < STEPS.len() {
                    assert!(head.contains(&(i + 1).to_string()), "{lang:?}: {head}");
                }
                f.skip();
            }
            for k in ["first.title", "first.show", "first.show_tip", "first.skip", "first.skip_tip", "first.close", "first.close_tip"] {
                assert_ne!(c.t(k), k, "{lang:?}");
            }
        }
    }

    #[test]
    fn the_page_about_2_0_is_in_every_help_language_with_its_title() {
        for lang in [Lang::En, Lang::Ar, Lang::De, Lang::Es, Lang::Ja, Lang::Ru] {
            let lib = ddc_ui::help::Library::builtin(lang);
            let t = lib.topics.iter().find(|t| t.id == "whats_new_2").unwrap_or_else(|| panic!("{lang:?}: no page"));
            assert!(t.title.contains("2.0"), "{lang:?}: {}", t.title);
        }
    }
}
