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

fn key_frame(a: &mut EditorApp, ctx: &egui::Context, (w, h): (f32, f32), key: egui::Key) {
    let ev = |pressed| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
        time: Some(30.0),
        events: vec![ev(true), ev(false)],
        ..Default::default()
    };
    let _ = ctx.run(input, |c| a.ui(c, None));
}

/// A restart as `main` does it: the saved prefs, then the layout they name.
fn restarted(a: &EditorApp) -> EditorApp {
    let mut b = app();
    b.prefs = crate::prefs::Prefs::parse(&a.prefs.text());
    b.prefs.path = None;
    b.start_layout(&[]);
    b
}

#[test]
fn auszug_esc_returns_to_the_plan_and_does_not_survive_restart() {
    let mut a = app();
    let ctx = egui::Context::default();
    frames(&mut a, &ctx, SIZES[0], 2);
    let level = a.ed.level;
    assert!(a.run("view.schedule"));
    frames(&mut a, &ctx, SIZES[0], 2);
    assert!(a.table_shown());
    assert!(restarted(&a).table_shown(), "an open table is part of the saved layout");
    key_frame(&mut a, &ctx, SIZES[0], egui::Key::Escape);
    frames(&mut a, &ctx, SIZES[0], 1);
    assert!(!a.table_shown(), "Esc closes the table");
    assert_eq!(a.layout, "classic", "the layout before the table");
    assert!(!a.view3d && a.section.is_none() && a.ed.level == level, "the plan before is active");
    assert!(hidden_toast(&a), "a word on how it comes back");
    assert!(!restarted(&a).table_shown(), "a closed table stays closed after a restart");
}

#[test]
fn esc_with_a_selection_clears_it_and_keeps_the_table() {
    let mut a = app();
    let ctx = egui::Context::default();
    assert!(a.run("view.schedule"));
    frames(&mut a, &ctx, SIZES[0], 2);
    let w = a.ed.walls.first().map(|w| w.id).expect("a wall");
    a.ed.selection = vec![crate::editor::Sel::Wall(w)];
    key_frame(&mut a, &ctx, SIZES[0], egui::Key::Escape);
    assert!(a.table_shown(), "the first Esc belongs to the selection");
}

/// Esc in the table goes one step at a time: the edit, the marked rows, then the table. What was
/// entered stays, what is still being typed is given up without a trace.
#[test]
fn esc_ends_the_edit_and_the_marks_before_it_leaves_the_table() {
    let mut a = app();
    let ctx = egui::Context::default();
    let size = SIZES[0];
    a.table.cat = crate::schedule::Cat::Walls;
    assert!(a.run("view.schedule"));
    frames(&mut a, &ctx, size, 2);
    a.ed.selection.clear();
    let steps = a.ed.undo_len();

    a.table.edit_first(Some("h"), "3.3");
    frames(&mut a, &ctx, size, 2);
    key_frame(&mut a, &ctx, size, egui::Key::Enter);
    frames(&mut a, &ctx, size, 2);
    assert_eq!(a.ed.undo_len(), steps + 1, "Enter writes the typed height");
    let entered = a.ed.model.content_hash().unwrap();
    a.ed.selection.clear();

    for key in [Some("h"), None] {
        // Esc before the cell was drawn at all, and after it
        for drawn in [0, 2] {
            a.table.edit_first(key, "9.9");
            frames(&mut a, &ctx, size, drawn);
            key_frame(&mut a, &ctx, size, egui::Key::Escape);
            frames(&mut a, &ctx, size, 1);
            assert!(!a.table.editing(), "{key:?} {drawn}: Esc ends the edit");
            assert!(a.table_shown(), "{key:?} {drawn}: and the table stays");
            assert_eq!(a.ed.model.content_hash().unwrap(), entered, "{key:?} {drawn}: nothing half typed is written");
        }
    }

    a.table.mark_first();
    key_frame(&mut a, &ctx, size, egui::Key::Escape);
    assert!(a.table_shown(), "the marked rows come first");
    assert!(!a.table.clear_marked(), "and are cleared");

    key_frame(&mut a, &ctx, size, egui::Key::Escape);
    frames(&mut a, &ctx, size, 1);
    assert!(!a.table_shown() && hidden_toast(&a), "then Esc leaves the table and says how it comes back");
    assert_eq!(a.ed.model.content_hash().unwrap(), entered, "the entered height is kept");
}

/// With the table open an Esc that ends a tool or a window leaves the table; the next one closes it.
#[test]
fn esc_ends_what_runs_before_it_closes_the_table() {
    let size = SIZES[0];
    for id in ["arch.wall", "arch.floor", "arch.door", "ann.text", "ann.dim", "mod.move", "ann.measure_gap", "data.query"] {
        let mut a = app();
        let ctx = egui::Context::default();
        assert!(a.run("view.schedule"));
        frames(&mut a, &ctx, size, 2);
        if id == "mod.move" {
            a.ed.selection = vec![crate::editor::Sel::Wall(a.ed.walls[0].id)];
        }
        assert!(a.run(id));
        frames(&mut a, &ctx, size, 2);
        let runs = |a: &EditorApp| a.active_command().is_some() || crate::ui_kit::modal_up() || !a.ed.selection.is_empty();
        assert!(runs(&a), "{id} runs");
        for n in 0..4 {
            let ran = runs(&a);
            key_frame(&mut a, &ctx, size, egui::Key::Escape);
            frames(&mut a, &ctx, size, 1);
            assert_eq!(a.table_shown(), ran, "{id}: Esc {n}, running before it: {ran}");
            if !ran {
                break;
            }
        }
        assert!(!a.table_shown() && hidden_toast(&a), "{id}: then Esc leaves the table and says how it comes back");
    }
}

/// Frames whose clock goes on from the last one: egui refuses a pointer whose time runs back.
fn steps(a: &mut EditorApp, ctx: &egui::Context, (w, h): (f32, f32), each: Vec<Vec<egui::Event>>) {
    for events in each {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
            time: Some(ctx.input(|i| i.time) + 0.3),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |c| a.ui(c, None));
    }
}

fn press(key: egui::Key) -> Vec<egui::Event> {
    let ev = |pressed| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    vec![ev(true), ev(false)]
}

/// A click on the plan beside every window, with nothing selected after it.
fn click_plan(a: &mut EditorApp, ctx: &egui::Context, size: (f32, f32)) {
    let free: Vec<egui::Pos2> = (0..size.1 as i32)
        .map(|y| egui::pos2(size.0 / 2.0, y as f32))
        .filter(|p| {
            let canvas = a.chrome.tasks.canvas.is_some_and(|r| r.contains(*p));
            canvas && ctx.layer_id_at(*p).is_none_or(|l| l.order == egui::Order::Background)
        })
        .collect();
    let at = *free.get(free.len() / 2).expect("a free place of the plan");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    steps(a, ctx, size, vec![vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![egui::Event::PointerGone]]);
    a.ed.selection.clear();
    steps(a, ctx, size, vec![vec![]]);
}

/// A panel afloat, or a window the person has clicked away from, does not hold the table open.
#[test]
fn a_floating_panel_does_not_keep_esc_from_the_table() {
    let size = SIZES[0];
    for float in [true, false] {
        let mut a = app();
        let ctx = egui::Context::default();
        if float {
            a.prefs.props_place = "float".into();
        }
        assert!(a.run("view.schedule"));
        steps(&mut a, &ctx, size, vec![vec![]; 2]);
        if !float {
            assert!(a.run("data.query"));
        }
        steps(&mut a, &ctx, size, vec![vec![]; 2]);
        assert!(crate::ui_kit::modal_up(), "float {float}: the window is on screen");
        click_plan(&mut a, &ctx, size);
        steps(&mut a, &ctx, size, vec![press(egui::Key::Escape), vec![]]);
        assert!(!a.table_shown() && hidden_toast(&a), "float {float}: Esc leaves the table");
    }
}

/// Esc for a window or menu that came over a cell closes that alone: what is typed stays, and so
/// does the table, however long the window has been open. The next Esc is the table's.
#[test]
fn esc_for_a_window_over_a_cell_keeps_what_is_typed() {
    let size = SIZES[0];
    let cases = [("mgr.object_styles", 1), ("mgr.object_styles", 4), ("data.query", 1), ("data.query", 4), ("edit.find_replace", 1), ("edit.find_replace", 4), ("menu", 1), ("menu", 4)];
    for (over, wait) in cases {
        let at = format!("{over} after {wait} frames");
        let mut a = app();
        let ctx = egui::Context::default();
        a.table.cat = crate::schedule::Cat::Walls;
        assert!(a.run("view.schedule"));
        steps(&mut a, &ctx, size, vec![vec![]; 2]);
        a.ed.selection.clear();
        let before = a.ed.model.content_hash().unwrap();
        a.table.edit_first(Some("h"), "9.9");
        steps(&mut a, &ctx, size, vec![vec![]]);
        assert!(a.table.editing(), "{at}: the cell is typed in");
        let menu = over == "menu";
        if menu {
            a.quick.menu = Some(egui::pos2(size.0 / 2.0, size.1 / 3.0));
        } else {
            assert!(a.run(over));
        }
        let up = |a: &EditorApp| if menu { a.quick.menu.is_some() } else { crate::ui_kit::modal_up() };
        steps(&mut a, &ctx, size, vec![vec![]; wait + 1]);
        assert!(up(&a), "{at}: it is on screen");
        // a window with the cursor in a field of its own: the first Esc leaves that field
        let mut n = 0;
        while up(&a) && n < 2 {
            steps(&mut a, &ctx, size, vec![press(egui::Key::Escape), vec![], vec![]]);
            assert!(a.table_shown(), "{at}: Esc {n} leaves the table");
            n += 1;
        }
        assert!(!up(&a), "{at}: Esc closes it");
        assert!(!matches!(over, "mgr.object_styles" | "menu") || n == 1, "{at}: no field of its own, the first Esc closes it");
        if a.table.editing() {
            steps(&mut a, &ctx, size, vec![press(egui::Key::Enter), vec![]]);
        }
        assert_ne!(a.ed.model.content_hash().unwrap(), before, "{at}: the typed height is not lost");
        a.ed.selection.clear();
        steps(&mut a, &ctx, size, vec![press(egui::Key::Escape), vec![]]);
        assert!(!a.table_shown() && hidden_toast(&a), "{at}: the next Esc leaves the table");
    }
}

/// With a panel afloat the Esc order is the same: the cell first, then the table.
#[test]
fn esc_ends_a_cell_before_the_table_beside_a_floating_panel() {
    let size = SIZES[0];
    for place in ["", "float"] {
        let mut a = app();
        let ctx = egui::Context::default();
        a.prefs.props_place = place.into();
        a.table.cat = crate::schedule::Cat::Walls;
        assert!(a.run("view.schedule"));
        steps(&mut a, &ctx, size, vec![vec![]; 2]);
        click_plan(&mut a, &ctx, size);
        a.table.edit_first(Some("h"), "9.9");
        steps(&mut a, &ctx, size, vec![vec![]; 3]);
        assert!(a.table.editing(), "{place:?}: the cell is typed in");
        steps(&mut a, &ctx, size, vec![press(egui::Key::Escape), vec![]]);
        assert!(!a.table.editing() && a.table_shown(), "{place:?}: the first Esc ends the cell only");
        a.ed.selection.clear();
        steps(&mut a, &ctx, size, vec![press(egui::Key::Escape), vec![]]);
        assert!(!a.table_shown() && hidden_toast(&a), "{place:?}: the next Esc leaves the table");
    }
}

#[test]
fn close_table_is_a_window_command_and_says_when_there_is_none() {
    let mut a = app();
    let c = a.sh.reg.get("view.schedule.close").expect("in the registry");
    assert_eq!((c.tab.as_deref(), c.group.as_deref()), (Some("view"), Some("windows")));
    assert!(c.on("R"), "in the Window menu of the ribbon");
    assert!(a.run("view.schedule"));
    assert!(a.run("view.schedule.close"));
    assert!(!a.table_shown());
    assert_eq!(a.layout, "classic");
    assert!(hidden_toast(&a));
    a.sh.toasts.live.clear();
    assert!(a.run("view.schedule.close"));
    let none = a.sh.cat.t("ux_layout.no_table");
    assert!(a.sh.toasts.live.iter().any(|t| t.text == none), "with no table it says so");
}

#[test]
fn mode_layout_reset_brings_back_the_whole_default_layout() {
    use crate::shell::mode_layout::Layout;
    let mut a = app();
    let ctx = egui::Context::default();
    assert!(a.run("view.schedule"));
    a.prefs.browser_open = false;
    a.prefs.props_width = 480.0;
    a.prefs.ai_panel_open = true;
    a.prefs.ribbon_small = true;
    a.prefs.table_height = 340.0;
    frames(&mut a, &ctx, SIZES[0], 2);
    assert!(crate::ai::ui::panel_open(), "the assistant is on screen before the reset");
    assert!(a.run("ui.layout.mode.reset"));
    frames(&mut a, &ctx, SIZES[0], 2);
    assert!(!crate::ai::ui::panel_open(), "the assistant on screen goes with the reset");
    assert!(!a.table_shown(), "the table goes with the reset");
    assert_eq!(a.layout, crate::prefs::Prefs::default().layout);
    assert_eq!(Layout::capture(&a.prefs), Layout::default(), "panels, ribbon, bars and assistant");
    let done = a.sh.cat.t("ux_layout.reset_done");
    assert!(a.sh.toasts.live.iter().any(|t| t.text == done), "the reset says what it did");
    let b = restarted(&a);
    assert!(!b.table_shown() && Layout::capture(&b.prefs) == Layout::default(), "and stays after a restart");
}

#[test]
fn the_window_menu_has_a_layout_submenu() {
    let a = app();
    let reg = &a.sh.reg;
    let menu = reg.get("view.ui").expect("the layout entry");
    assert_eq!((menu.tab.as_deref(), menu.group.as_deref()), (Some("view"), Some("windows")));
    let want = [
        "ui.layout.mode.save_as",
        "ui.layout.mode.export",
        "ui.layout.mode.import",
        "ui.layout.set.1",
        "ui.layout.set.3",
        "ui.layout.set.4",
        "ui.layout.next",
        "ui.layout.back",
        "ui.layout.mode.reset",
    ];
    for id in want {
        assert!(menu.variants.iter().any(|v| v == id), "{id}: not under Window > Layout");
        assert!(a.handlers.contains_key(id) || crate::shell::WIRED.contains(&id), "{id}: no handler");
    }
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let cat = ddc_ui::Catalog::new(lang);
        for k in ["cmd.view.ui", "cmd.view.ui.desc", "cmd.view.schedule.close", "cmd.view.schedule.close.desc"] {
            assert_ne!(cat.t(k), k, "{lang:?}: {k}");
        }
    }
    assert_eq!(ddc_ui::Catalog::new(Lang::De).t("cmd.view.schedule.close"), "Auszug schließen");
}
