// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What stands around the arrows of a selected component in the whole window.

use std::time::{Duration, Instant};

use ddc_ui::Lang;
use egui::{Color32, Pos2, Rect};

use crate::keep_clear::{self, Mark};
use crate::layout_contract::app_in;
use crate::shell::EditorApp;

fn frame(ctx: &egui::Context, app: &mut EditorApp, screen: (f32, f32)) -> egui::FullOutput {
    let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(screen.0, screen.1)));
    ctx.run(egui::RawInput { screen_rect, ..Default::default() }, |c| app.ui(c, None))
}

/// The demo cabinet selected in 3D, framed until its arrows are there and the bars settled.
fn placed(lang: Lang, screen: (f32, f32)) -> (egui::Context, EditorApp) {
    crate::nav_scheme::set_notice(true, false);
    let ctx = ddc_ui::theme::headless_ctx();
    let mut app = app_in(lang);
    app.view3d = true;
    super::demo(&mut app, "model").unwrap();
    let t = Instant::now();
    while app.view.needs_fit() {
        assert!(t.elapsed() < Duration::from_secs(60), "the 3D view is never framed");
        frame(&ctx, &mut app, screen);
    }
    // close enough for every arrow of the cabinet, as `frame-comps` takes its picture
    let cam = &mut app.view.camera;
    cam.target = ddc_render::glam::Vec3::new(1.0, 0.2, 0.4);
    cam.distance = 1.45 / (cam.fov_y / 2.0).tan() * 1.25;
    while !keep_clear::marks(&ctx).iter().any(|m| m.0 == Mark::Dim) {
        assert!(t.elapsed() < Duration::from_secs(60), "no arrows over the view");
        frame(&ctx, &mut app, screen);
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        frame(&ctx, &mut app, screen);
    }
    (ctx, app)
}

#[test]
fn the_selection_toolbar_stands_clear_of_the_dimension_labels_and_grips() {
    for lang in [Lang::En, Lang::De] {
        for screen in [(1366.0, 768.0), (1920.0, 1080.0)] {
            let (ctx, _app) = placed(lang, screen);
            let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("the toolbar");
            let dims = keep_clear::of(&keep_clear::marks(&ctx), &[Mark::Dim], ctx.screen_rect());
            assert!(!dims.is_empty());
            for d in dims {
                assert!(!bar.intersects(d), "{lang:?} {screen:?}: toolbar {bar:?} on {d:?}");
            }
        }
    }
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let l = egui::Rgba::from(c);
        0.2126 * l.r() + 0.7152 * l.g() + 0.0722 * l.b()
    };
    let (a, b) = (lum(a) + 0.05, lum(b) + 0.05);
    a.max(b) / a.min(b)
}

#[test]
fn while_a_size_is_pulled_the_hint_waits_and_the_other_labels_stay_readable() {
    for screen in [(1366.0, 768.0), (1920.0, 1080.0)] {
        let (ctx, mut app) = placed(Lang::En, screen);
        let hint = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<Option<Rect>>(egui::Id::new("layout.v3d_hint"))).flatten();
        assert!(hint(&ctx).is_some(), "{screen:?}: the hint is up at rest");
        super::demo(&mut app, "hold model Width 900").unwrap();
        for _ in 0..3 {
            frame(&ctx, &mut app, screen);
        }
        let out = frame(&ctx, &mut app, screen);
        assert!(hint(&ctx).is_none(), "{screen:?}: the hint lies under the pulled body");
        let paper = ddc_ui::theme::of(&ctx).c("canvas.paper");
        let mut seen = 0;
        for s in &out.shapes {
            let egui::Shape::Text(t) = &s.shape else { continue };
            let text = t.galley.text();
            if text.starts_with("Depth ") || text.starts_with("Height ") {
                let ink = t.galley.job.sections[0].format.color;
                assert!(ink.a() == 255 && contrast(ink, paper) >= 4.5, "{screen:?}: {text}: {ink:?} on {paper:?}");
                seen += 1;
            }
        }
        assert_eq!(seen, 2, "{screen:?}: both other labels are drawn");
    }
}

#[test]
fn the_small_demo_places_a_body() {
    let mut app = app_in(Lang::En);
    super::demo(&mut app, "small").unwrap();
}
