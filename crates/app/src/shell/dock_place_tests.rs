// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Panels at the places the person chose: what the drawing area is left with, and that a
//! floating panel is a window that takes none of it.
use super::dock_place::Spot;
use super::EditorApp;
use crate::editor::Editor;
use egui::{pos2, vec2, Rect};

fn run(a: &mut EditorApp, ctx: &egui::Context, w: f32, h: f32, frames: u32) {
    for i in 0..frames {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))),
            time: Some(1.0 + f64::from(i) * 0.1),
            ..Default::default()
        };
        let _ = ctx.run(input, |c| a.ui(c, None));
    }
}

fn canvas(w: f32, h: f32, setup: impl FnOnce(&mut EditorApp)) -> (Rect, EditorApp, egui::Context) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    a.prefs.browser_open = true;
    a.prefs.props_open = true;
    setup(&mut a);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    run(&mut a, &ctx, w, h, 12);
    (a.chrome.fold.canvas.expect("a view area is drawn"), a, ctx)
}

const SIZES: [(f32, f32); 3] = [(1366.0, 768.0), (1920.0, 1080.0), (1400.0, 700.0)];

#[test]
fn props_afloat_leave_the_whole_width_to_the_drawing() {
    for (w, h) in SIZES {
        let (docked, ..) = canvas(w, h, |_| {});
        let (afloat, a, ctx) = canvas(w, h, |a| a.prefs.props_place = "float".into());
        assert!(afloat.width() > docked.width() + 200.0, "{w}: {docked:?} -> {afloat:?}");
        assert!(afloat.right() > w - 2.0, "{w}: {afloat:?}");
        let key = egui::Id::new(("ddc.dialog", "dock.props"));
        let win = ctx.memory(|m| m.area_rect(key)).expect("the floating window is drawn");
        assert!(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h)).intersects(win));
        assert!(a.chrome.dock.floats[1].is_some());
    }
}

#[test]
fn props_at_the_bottom_take_height_not_width() {
    for (w, h) in SIZES {
        let (docked, ..) = canvas(w, h, |_| {});
        let (bottom, ..) = canvas(w, h, |a| a.prefs.props_place = "bottom".into());
        assert!(bottom.right() > w - 2.0, "{w}: {bottom:?}");
        assert!(bottom.height() < docked.height() - 100.0, "{h}: {docked:?} -> {bottom:?}");
    }
}

#[test]
fn the_browser_can_stand_at_the_right_edge() {
    let (docked, ..) = canvas(1920.0, 1080.0, |_| {});
    assert!(docked.left() > 100.0, "{docked:?}");
    let (moved, ..) = canvas(1920.0, 1080.0, |a| a.prefs.browser_place = "right".into());
    assert!(moved.left() < 10.0, "{moved:?}");
    assert!(moved.right() < docked.right() + 1.0 && moved.width() < docked.width() + 1.0, "{moved:?}");
}

#[test]
fn places_are_kept_and_reset() {
    let (_, mut a, ctx) = canvas(1366.0, 768.0, |a| {
        a.prefs.props_place = "bottom;h=300".into();
        a.prefs.browser_place = "float".into();
    });
    let text = a.prefs.text();
    let back = crate::prefs::Prefs::parse(&text);
    assert_eq!((back.props_place.as_str(), back.browser_place.as_str()), ("bottom;h=300", "float"));
    assert_eq!(a.place(super::dock_place::Which::Props).spot, Spot::Bottom);
    a.chrome.settings.reset_panels = true;
    run(&mut a, &ctx, 1366.0, 768.0, 3);
    assert!(a.prefs.props_place.is_empty() && a.prefs.browser_place.is_empty());
    assert_eq!(a.place(super::dock_place::Which::Browser).spot, Spot::Left);
}

#[test]
fn a_dialog_opens_beside_the_selection() {
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0));
    let sel = Rect::from_center_size(screen.center(), vec2(300.0, 200.0));
    let mut got = None;
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let _ = ctx.run(input, |c| {
            crate::ui_kit::free_spot::set_zone(c, Some(screen), Some(sel));
            let mut open = true;
            got = crate::ui_kit::Dialog::new("t.beside", "T", crate::ui_kit::DialogSize::Form)
                .open(&mut open)
                .show(c, |ui| {
                    ui.label("x");
                })
                .map(|r| r.response.rect);
        });
    }
    let r = got.expect("the dialog is shown");
    assert!(!r.intersects(sel), "{r:?} stands on {sel:?}");
    assert!(screen.contains_rect(r), "{r:?}");
}

/// Canvas share of the window at the two reference sizes, printed for the record.
#[test]
fn canvas_share_of_the_default_layout() {
    for (w, h) in [(1366.0, 768.0), (1920.0, 1080.0)] {
        let (c, ..) = canvas(w, h, |_| {});
        let share = c.width() * c.height() / (w * h);
        println!("canvas share {w}x{h}: {:.3} ({:?})", share, c);
        assert!(share > 0.55, "{w}x{h}: {share}");
    }
}
