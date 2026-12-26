// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layout of the update notices. The reading direction and the notice are one per process, so
//! this is one test in a process of its own, with a sandbox as the user's folder.

use ddc_app::editor::Editor;
use ddc_app::shell::EditorApp;
use ddc_app::update;
use ddc_ui::theme::{headless_ctx, icon_size, space};
use ddc_ui::widgets::Tone;
use ddc_ui::{Catalog, Density, Lang, Mode, Theme};
use egui::{Rect, Shape};

const WIDTHS: [f32; 2] = [1000.0, 1600.0];
const SCALES: [f32; 2] = [1.0, 1.5];

/// Shapes of the last of several passes on a window of `px` pixels at `scale`.
fn draw(px: (f32, f32), scale: f32, mut f: impl FnMut(&egui::Context, &Theme)) -> Vec<Shape> {
    let ctx = headless_ctx();
    ctx.set_pixels_per_point(scale);
    let mut th = Theme::new(Mode::Light, Density::Compact);
    let mut out = vec![];
    // half a second: a dialog fades in
    for _ in 0..30 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(px.0 / scale, px.1 / scale))),
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        out = ctx
            .run(raw, |c| {
                th.apply(c);
                f(c, &th);
            })
            .shapes;
    }
    assert_eq!(ctx.pixels_per_point(), scale);
    let mut flat = vec![];
    for s in out {
        flatten(s.shape, &mut flat);
    }
    flat
}

fn flatten(s: Shape, out: &mut Vec<Shape>) {
    match s {
        Shape::Vec(v) => v.into_iter().for_each(|s| flatten(s, out)),
        s => out.push(s),
    }
}

fn texts(shapes: &[Shape]) -> Vec<Rect> {
    let text = |s: &Shape| matches!(s, Shape::Text(t) if !t.galley.text().trim().is_empty());
    shapes.iter().filter(|s| text(s)).map(Shape::visual_bounding_rect).collect()
}

/// The start-window card `ask` or `card`: its rect and the texts in it.
fn card(ask: bool, lang: Lang, px: (f32, f32), scale: f32) -> (Rect, Vec<Rect>) {
    let cat = Catalog::new(lang);
    let mut rect = Rect::NOTHING;
    let shapes = draw(px, scale, |c, th| {
        egui::CentralPanel::default().show(c, |ui| {
            let card = ui.scope(|ui| {
                if ask {
                    update::ask_card(ui, th, &cat);
                } else {
                    update::card(ui, th, &cat);
                }
            });
            rect = card.response.rect;
        });
    });
    (rect, texts(&shapes))
}

fn cards_are_as_tall_as_their_content(lang: Lang) {
    for ask in [true, false] {
        for w in WIDTHS {
            for scale in SCALES {
                let at = format!("ask {ask}, {lang:?}, {w} px, scale {scale}");
                let (low, t) = card(ask, lang, (w, 1000.0), scale);
                let (high, _) = card(ask, lang, (w, 2000.0), scale);
                assert!(t.len() >= 4, "{at}: the title, a text and two buttons: {t:?}");
                assert!((low.height() - high.height()).abs() < 1.0, "{at}: {low:?} in a low window, {high:?} in a high one");
                // under the last text: the padding of its button and the margin of the card
                let last = t.iter().fold(f32::MIN, |y, r| y.max(r.bottom()));
                let under = low.bottom() - last;
                assert!((0.0..=space::MD + space::LG).contains(&under), "{at}: {under} under the buttons, {low:?}");
            }
        }
    }
}

fn the_warning_text_stands_beside_its_icon(app: &mut EditorApp, lang: Lang) {
    for w in WIDTHS {
        for scale in SCALES {
            let at = format!("{lang:?}, {w} px, scale {scale}");
            let mut fill = egui::Color32::TRANSPARENT;
            let shapes = draw((w, 1000.0), scale, |c, th| {
                fill = Tone::Warning.background(th.sem());
                update::frame(app, c);
            });
            let bar = shapes.iter().find_map(|s| match s {
                Shape::Rect(r) if r.fill == fill && r.rect.width() > 200.0 => Some(r.rect),
                _ => None,
            });
            let bar = bar.unwrap_or_else(|| panic!("{at}: no warning bar"));
            let inside: Vec<Rect> = texts(&shapes).into_iter().filter(|t| bar.contains(t.center())).collect();
            assert_eq!(inside.len(), 1, "{at}: {inside:?} in {bar:?}");
            let icon_end = bar.left() + space::MD + icon_size::SM as f32;
            assert!(inside[0].left() >= icon_end - 0.5, "{at}: text {:?} over the icon, which ends at {icon_end}", inside[0]);
            assert!(inside[0].right() <= bar.right(), "{at}: text {:?} past {bar:?}", inside[0]);
        }
    }
}

#[test]
fn update_notices_take_the_room_of_their_content() {
    let dir = std::env::temp_dir().join(format!("ddc_update_cards_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for k in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "HOME", "USERPROFILE"] {
        std::env::set_var(k, &dir);
    }
    let mut app = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let mut faults = vec![];
    for lang in [Lang::En, Lang::Ar] {
        app.set_lang(lang);
        ddc_ui::i18n::set_current(lang);
        assert_eq!(ddc_ui::i18n::rtl(), lang == Lang::Ar);
        // the notice needs the scene; the question draws the same in any
        update::demo(&mut app, "card").unwrap();
        faults.push(std::panic::catch_unwind(|| cards_are_as_tall_as_their_content(lang)).is_err());
        update::demo(&mut app, "dialog").unwrap();
        let dialog = std::panic::AssertUnwindSafe(|| the_warning_text_stands_beside_its_icon(&mut app, lang));
        faults.push(std::panic::catch_unwind(dialog).is_err());
        update::demo_reset();
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(faults, [false; 4], "cards and dialog in English, cards and dialog in Arabic");
}
