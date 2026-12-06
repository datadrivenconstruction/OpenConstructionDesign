// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The first picture of the window. The window used to appear only after the whole editor was
//! built, so a slow start looked like nothing happening. Start-up is now a list of steps; the
//! window shows the product name, a bar and the name of the step that runs next, and runs one
//! step per frame, so every label is on screen before its work blocks the thread.

use std::collections::VecDeque;

/// Where the start is: `done` steps of `total` have run, `label_key` names the next one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub label_key: &'static str,
}

impl Progress {
    /// Bar fill, 0..1: never empty once the first label shows, never full before the end.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 1.0;
        }
        ((self.done as f32 + 0.5) / self.total as f32).clamp(0.0, 1.0)
    }
}

/// What a frame of the window does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Draw the splash for this progress.
    Splash(Progress),
    /// Every step has run: draw the editor.
    Ready,
}

type Step<T> = Box<dyn FnOnce(&mut Option<T>)>;

/// Start-up steps that build a `T` one frame at a time.
pub struct Steps<T> {
    todo: VecDeque<(&'static str, Step<T>)>,
    total: usize,
    value: Option<T>,
    frames: usize,
}

impl<T> Default for Steps<T> {
    fn default() -> Self {
        Steps { todo: VecDeque::new(), total: 0, value: None, frames: 0 }
    }
}

impl<T> Steps<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a step; `label_key` is the catalog key of its name.
    pub fn add(&mut self, label_key: &'static str, f: impl FnOnce(&mut Option<T>) + 'static) {
        self.todo.push_back((label_key, Box::new(f)));
        self.total += 1;
    }

    /// Call once per window frame. The first call runs nothing, so the splash is painted before
    /// any work starts; each later call runs the step whose label the previous frame showed.
    pub fn tick(&mut self) -> Phase {
        self.frames += 1;
        if self.frames > 1 {
            if let Some((_, f)) = self.todo.pop_front() {
                f(&mut self.value);
            }
        }
        match self.todo.front() {
            Some((key, _)) => Phase::Splash(Progress {
                done: self.total - self.todo.len(),
                total: self.total,
                label_key: key,
            }),
            None => Phase::Ready,
        }
    }

    pub fn value(&mut self) -> Option<&mut T> {
        self.value.as_mut()
    }
}

/// Draws the splash. Returns false on a pass that only installed the fonts: nothing was drawn and
/// egui repeats the pass (the label may be in a script the first fonts do not cover).
pub fn paint(ctx: &egui::Context, p: &Progress, dark: bool) -> bool {
    if !ddc_ui::theme::install_fonts(ctx) {
        return false;
    }
    let (bg, ink, dim, track, fill) = if dark {
        (rgb(0x16, 0x18, 0x1c), rgb(0xee, 0xf0, 0xf3), rgb(0x9a, 0xa1, 0xab), rgb(0x2b, 0x2f, 0x36), rgb(0x4d, 0x9b, 0xff))
    } else {
        (rgb(0xf6, 0xf7, 0xf9), rgb(0x1b, 0x1e, 0x23), rgb(0x5d, 0x65, 0x70), rgb(0xdd, 0xe1, 0xe6), rgb(0x0b, 0x5c, 0xd5))
    };
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ctx, |ui| {
        let c = ui.max_rect().center();
        let painter = ui.painter();
        painter.text(
            c - egui::vec2(0.0, 28.0),
            egui::Align2::CENTER_CENTER,
            crate::brand::PRODUCT,
            egui::FontId::proportional(ddc_ui::sem::type_size::HEADING + 10.0),
            ink,
        );
        let bar = egui::Rect::from_center_size(c + egui::vec2(0.0, 14.0), egui::vec2(260.0, 4.0));
        painter.rect_filled(bar, 2.0, track);
        let full = egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * p.fraction(), bar.height()));
        painter.rect_filled(full, 2.0, fill);
        let label = ddc_ui::rtl::display(&crate::tr(p.label_key, &[])).into_owned();
        painter.text(
            c + egui::vec2(0.0, 38.0),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(ddc_ui::sem::type_size::TITLE),
            dim,
        );
    });
    true
}

fn rgb(r: u8, g: u8, b: u8) -> egui::Color32 {
    egui::Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn steps(log: &Rc<RefCell<Vec<&'static str>>>) -> Steps<Vec<&'static str>> {
        let mut s = Steps::new();
        for name in ["a", "b", "c"] {
            let log = log.clone();
            s.add(
                match name {
                    "a" => "splash.step.window",
                    "b" => "splash.step.settings",
                    _ => "splash.step.project",
                },
                move |v| {
                    log.borrow_mut().push(name);
                    v.get_or_insert_with(Vec::new).push(name);
                },
            );
        }
        s
    }

    #[test]
    fn the_first_frame_runs_nothing_and_each_later_frame_one_step() {
        let log = Rc::new(RefCell::new(vec![]));
        let mut s = steps(&log);
        let first = s.tick();
        assert!(log.borrow().is_empty(), "work ran before the splash was painted");
        assert_eq!(first, Phase::Splash(Progress { done: 0, total: 3, label_key: "splash.step.window" }));
        let second = s.tick();
        assert_eq!(*log.borrow(), ["a"]);
        assert_eq!(second, Phase::Splash(Progress { done: 1, total: 3, label_key: "splash.step.settings" }));
        let third = s.tick();
        assert_eq!(*log.borrow(), ["a", "b"]);
        assert_eq!(third, Phase::Splash(Progress { done: 2, total: 3, label_key: "splash.step.project" }));
        // the last step runs on the frame that then shows the editor
        assert_eq!(s.tick(), Phase::Ready);
        assert_eq!(*log.borrow(), ["a", "b", "c"]);
        assert_eq!(s.value().unwrap().len(), 3);
        assert_eq!(s.tick(), Phase::Ready, "ready stays ready");
        assert_eq!(log.borrow().len(), 3, "no step runs twice");
    }

    #[test]
    fn the_bar_grows_and_stays_inside_its_track() {
        let f = |done| Progress { done, total: 3, label_key: "x" }.fraction();
        assert!(f(0) > 0.0 && f(0) < f(1) && f(1) < f(2) && f(2) < 1.0);
        assert_eq!(Progress { done: 0, total: 0, label_key: "x" }.fraction(), 1.0);
    }

    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        let mut out = vec![];
        for s in shapes {
            if let egui::epaint::Shape::Text(t) = &s.shape {
                out.push(t.galley.text().to_string());
            }
        }
        out
    }

    fn shown(dark: bool, key: &'static str) -> (Vec<String>, egui::Color32) {
        let ctx = ddc_ui::theme::headless_ctx();
        let p = Progress { done: 1, total: 3, label_key: key };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |c| assert!(paint(c, &p, dark)));
        let bg = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Rect(r) if r.rect.width() >= 899.0 => Some(r.fill),
                _ => None,
            })
            .expect("the splash fills the window");
        (texts(&out.shapes), bg)
    }

    #[test]
    fn the_splash_names_the_product_and_the_step_in_both_themes() {
        for dark in [true, false] {
            let (t, bg) = shown(dark, "splash.step.settings");
            assert!(t.iter().any(|s| s == crate::brand::PRODUCT), "{t:?}");
            assert!(t.iter().any(|s| *s == crate::tr("splash.step.settings", &[])), "{t:?}");
            let lum = |c: egui::Color32| c.r() as u32 + c.g() as u32 + c.b() as u32;
            assert_eq!(lum(bg) < 384, dark, "{bg:?}");
        }
    }

    #[test]
    fn every_step_label_has_a_text_in_the_main_languages() {
        for key in ["splash.step.window", "splash.step.settings", "splash.step.project"] {
            for lang in ["en", "de", "es", "ar", "ja", "ru"] {
                let t = crate::tr_locale(lang, key, &[]);
                assert!(!t.is_empty() && t != key, "{lang} {key}");
                if lang != "en" {
                    assert_ne!(t, crate::tr_locale("en", key, &[]), "{lang} {key} is still English");
                }
            }
        }
    }
}
