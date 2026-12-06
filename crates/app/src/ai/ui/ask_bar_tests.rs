// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layout probe of the ask level row: a 1366 x 768 window, the panel docked at its default and
//! its narrowest width, in German and Arabic; and the clicks it turns into actions.

use super::super::PANEL_W;
use super::*;
use ddc_ui::Lang;

type Texts = Vec<(String, egui::Rect)>;

fn collect(s: &egui::Shape, out: &mut Texts) {
    match s {
        egui::Shape::Text(t) => {
            let text = t.galley.text().to_string();
            if !text.trim().is_empty() {
                out.push((text, t.galley.rect.translate(t.pos.to_vec2())));
            }
        }
        egui::Shape::Vec(v) => v.iter().for_each(|x| collect(x, out)),
        _ => {}
    }
}

struct Probe {
    ctx: egui::Context,
    th: ddc_ui::Theme,
    cat: ddc_ui::Catalog,
    icons: IconCache,
    lang: Lang,
    panel_w: f32,
    project: Option<AskLevel>,
    /// The panel's rectangle and what the last frame drew.
    panel: egui::Rect,
    texts: Texts,
    t: f64,
}

impl Probe {
    fn new(lang: Lang, panel_w: f32, mode: ddc_ui::Mode) -> Probe {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        Probe {
            ctx,
            th: ddc_ui::Theme::new(mode, ddc_ui::Density::Compact),
            cat: ddc_ui::Catalog::new(lang),
            icons: IconCache::default(),
            lang,
            panel_w,
            project: None,
            panel: egui::Rect::NOTHING,
            texts: vec![],
            t: 1.0,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<Action> {
        self.t += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let mut acts = vec![];
        let rtl = self.lang.is_rtl();
        let side = if rtl { egui::panel::Side::Left } else { egui::panel::Side::Right };
        let (th, cat, icons, w, project) = (&mut self.th, &self.cat, &mut self.icons, self.panel_w, self.project);
        let mut panel = egui::Rect::NOTHING;
        let out = self.ctx.run(raw, |ctx| {
            let _ = th.apply(ctx);
            let r = egui::SidePanel::new(side, "probe.ai")
                .exact_width(w)
                .resizable(false)
                .show(ctx, |ui| row_in(ui, th, cat, icons, AskLevel::Balanced, project, &mut acts, rtl));
            panel = r.response.rect;
        });
        self.panel = panel;
        self.texts.clear();
        for c in &out.shapes {
            collect(&c.shape, &mut self.texts);
        }
        acts
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let _ = self.frame(vec![]);
        }
    }

    fn drawn(&self, text: &str) -> Option<egui::Rect> {
        let shown = ddc_ui::rtl::display_for(text, self.lang.is_rtl()).into_owned();
        self.texts.iter().find(|t| t.0 == text || t.0 == shown).map(|t| t.1)
    }

    fn click(&mut self, at: egui::Pos2) -> Vec<Action> {
        let b = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = self.frame(vec![egui::Event::PointerMoved(at)]);
        let mut a = self.frame(vec![b(true)]);
        a.extend(self.frame(vec![b(false)]));
        a
    }
}

/// At the default width every level is a whole pill inside the panel, in reading order, and
/// the hint of a pill says what changes; at the narrowest width nothing leaves the panel.
#[test]
fn the_ask_row_fits_the_panel_at_1366_in_german_and_arabic() {
    for lang in [Lang::De, Lang::Ar, Lang::Es] {
        for mode in [ddc_ui::Mode::Light, ddc_ui::Mode::Dark] {
            let mut p = Probe::new(lang, 360.0, mode);
            p.settle();
            let tag = format!("{lang:?} {mode:?} 360");
            let names: Vec<String> = AskLevel::ALL.iter().map(|l| p.cat.t(l.label_key())).collect();
            let rects: Vec<egui::Rect> = names
                .iter()
                .map(|n| p.drawn(n).unwrap_or_else(|| panic!("{tag}: no pill {n:?} in {:?}", p.texts)))
                .collect();
            for (n, r) in names.iter().zip(&rects) {
                assert!(!n.starts_with("ai.ask."), "{tag}: missing translation {n}");
                assert!(p.panel.contains_rect(*r), "{tag}: {n:?} {r:?} leaves the panel {:?}", p.panel);
            }
            let pin = PIN_AT.with(std::cell::Cell::get);
            assert!(p.panel.contains_rect(pin), "{tag}: the pin {pin:?} leaves the panel {:?}", p.panel);
            for w in rects.windows(2) {
                let ordered = if lang.is_rtl() { w[1].right() <= w[0].left() } else { w[0].right() <= w[1].left() };
                assert!(ordered, "{tag}: pills out of reading order or overlapping {rects:?}");
            }
            let tip = p.cat.t(AskLevel::AskMore.tip_key());
            let _ = p.frame(vec![egui::Event::PointerMoved(rects[2].center())]);
            for _ in 0..8 {
                let _ = p.frame(vec![]);
            }
            if lang.is_rtl() {
                // each line of the hint is ordered on its own, the lines stand flush right
                let lines = hint_lines(&p.ctx, &tip, true);
                let at: Vec<egui::Rect> = lines
                    .lines()
                    .map(|l| p.texts.iter().find(|t| t.0 == l).unwrap_or_else(|| panic!("{tag}: no hint line {l:?}")).1)
                    .collect();
                assert!(at.len() > 1, "{tag}: a long hint is one line");
                assert!(at.iter().all(|r| (r.right() - at[0].right()).abs() < 1.0), "{tag}: hint lines {at:?}");
            } else {
                assert!(p.drawn(&tip).is_some(), "{tag}: no hint on hover");
            }
        }
        let mut p = Probe::new(lang, PANEL_W.0, ddc_ui::Mode::Light);
        p.settle();
        assert!(!p.texts.is_empty(), "{lang:?}: nothing drawn at {}", PANEL_W.0);
        for (t, r) in &p.texts {
            assert!(p.panel.expand(0.5).contains_rect(*r), "{lang:?} {}: {t:?} {r:?} leaves {:?}", PANEL_W.0, p.panel);
        }
        let pin = PIN_AT.with(std::cell::Cell::get);
        assert!(p.panel.expand(0.5).contains_rect(pin), "{lang:?} {}: the pin {pin:?} leaves {:?}", PANEL_W.0, p.panel);
    }
}

/// A click on a pill picks that level; the pin keeps the level for this project only, and
/// unpins while the project has its own.
#[test]
fn a_click_picks_a_level_and_the_pin_keeps_it_for_the_project() {
    let mut p = Probe::new(Lang::En, 360.0, ddc_ui::Mode::Light);
    p.settle();
    let at = p.drawn(&p.cat.t(AskLevel::JustDo.label_key())).expect("pill").center();
    let acts = p.click(at);
    assert!(acts.iter().any(|a| matches!(a, Action::AskLevel(AskLevel::JustDo))), "{} actions", acts.len());
    let pin = PIN_AT.with(std::cell::Cell::get).center();
    let last = p.drawn(&p.cat.t(AskLevel::AskMore.label_key())).expect("pill");
    assert!(pin.x > last.right(), "the pin ends the row: {pin:?} {last:?}");
    let acts = p.click(pin);
    assert!(acts.iter().any(|a| matches!(a, Action::AskProject(true))), "pin at {pin:?}");
    p.project = Some(AskLevel::AskMore);
    p.settle();
    let acts = p.click(pin);
    assert!(acts.iter().any(|a| matches!(a, Action::AskProject(false))), "unpin at {pin:?}");
}
