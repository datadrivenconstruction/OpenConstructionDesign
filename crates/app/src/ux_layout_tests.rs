// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Views and layouts: the views keep their share of the window beside the table, the table
//! button hides what it showed, the way back returns, a fit frames the visible part.

use crate::shell::chrome::LAYOUT_BACK;
use crate::shell::EditorApp;
use ddc_ui::workspace::PRESET_IDS;
use ddc_ui::Lang;

const SIZES: [(f32, f32); 2] = [(1440.0, 900.0), (1280.0, 720.0)];

fn app() -> EditorApp {
    crate::shot_press::set_screenshot_mode(true);
    let mut a = crate::layout_contract::app_in(Lang::En);
    a.prefs.path = None;
    a.ed.set_mode(crate::wall_tool::Mode::Polyline);
    crate::schedule::test_room(&mut a.ed);
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    a
}

fn frames(a: &mut EditorApp, ctx: &egui::Context, (w, h): (f32, f32), n: usize) {
    for i in 0..n {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
            time: Some(i as f64 * 0.3),
            ..Default::default()
        };
        let _ = ctx.run(input, |c| a.ui(c, None));
    }
}

fn hidden_toast(a: &EditorApp) -> bool {
    let want = a.sh.cat.t("ux_layout.table_hidden");
    a.sh.toasts.live.iter().any(|t| t.text == want)
}

#[test]
fn every_layout_leaves_the_views_forty_percent_of_the_window() {
    let mut bad = vec![];
    for id in PRESET_IDS {
        for size in SIZES {
            // a stored table height from an earlier drag, and none
            for stored in [0.0, 5000.0] {
                let mut a = app();
                a.prefs.table_height = stored;
                a.set_layout(id);
                let ctx = egui::Context::default();
                frames(&mut a, &ctx, size, 4);
                let h = a.chrome.tasks.canvas.map_or(0.0, |r| r.height());
                if h < 0.4 * size.1 - 0.5 {
                    bad.push(format!("{id} {size:?} stored {stored}: view {h} px"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "views under 40 % of the window: {bad:#?}");
}

#[test]
fn the_table_button_pressed_again_hides_the_table_and_keeps_its_height() {
    let mut a = app();
    assert!(a.run("data.table"));
    assert!(a.table_shown());
    a.prefs.table_height = 310.0;
    assert!(a.run("data.table"));
    assert!(!a.table_shown(), "the same button hides the table");
    assert_eq!(a.layout, "classic", "back to the layout before the table");
    assert!(hidden_toast(&a), "a word on how it comes back");
    assert_eq!(a.prefs.table_height, 310.0, "its height is kept");
    assert!(a.run("view.schedule"));
    assert!(a.table_shown(), "and shows it again");
}

#[test]
fn back_returns_to_the_layout_before_and_the_table_layout_stays_usable() {
    let mut a = app();
    assert!(a.run("data.table"));
    a.set_layout("split");
    assert!(a.run(LAYOUT_BACK));
    assert_eq!(a.layout, "data", "back is the layout used just before");
    let ctx = egui::Context::default();
    frames(&mut a, &ctx, SIZES[0], 4);
    let h = a.chrome.tasks.canvas.map_or(0.0, |r| r.height());
    assert!(h >= 0.4 * SIZES[0].1 - 0.5, "the table layout it returns to shows the view: {h}");
}

#[test]
fn zoom_fit_frames_the_model_in_the_visible_part_of_the_view() {
    let mut bad = vec![];
    for id in ["classic", "data"] {
        for size in SIZES {
            let mut a = app();
            a.set_layout(id);
            let ctx = egui::Context::default();
            frames(&mut a, &ctx, size, 3);
            a.plan.center = ddc_geom::v2(40.0, -25.0);
            a.plan.scale = 3.0;
            assert!(a.run("view.zoom_fit"));
            frames(&mut a, &ctx, size, 1);
            let rect = a.plan.drawn_rect().expect("the plan is drawn");
            let free = crate::plan_view::visible_part(rect);
            let (lo, hi) = a.plan.content_bounds(&a.ed).expect("a room");
            let (p, q) = (a.plan.screen_at(rect, lo), a.plan.screen_at(rect, hi));
            let shown = egui::Rect::from_two_pos(p, q);
            let fill = (shown.width() / free.width()).max(shown.height() / free.height());
            if !free.expand(0.5).contains_rect(shown) || !(0.85..=0.95).contains(&fill) {
                bad.push(format!("{id} {size:?}: model {shown:?} in {free:?}, fill {fill:.2}"));
            }
        }
    }
    assert!(bad.is_empty(), "fit misses the visible part: {bad:#?}");
}

#[test]
fn the_table_never_takes_the_views_share() {
    use crate::shell::panels::{table_max_h, VIEW_MIN_SHARE};
    assert_eq!(VIEW_MIN_SHARE, 0.4);
    // 900 px window, 780 px under the bars: the table stops at 420
    assert_eq!(table_max_h(780.0, 900.0, 96.0), 420.0);
    // a window too low for both: the table keeps its own minimum
    assert_eq!(table_max_h(300.0, 600.0, 96.0), 96.0);
}
