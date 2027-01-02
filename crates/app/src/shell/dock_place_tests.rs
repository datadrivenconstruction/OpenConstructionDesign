// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Panels at the places the person chose: what the drawing area is left with, and that a
//! floating panel is a window that takes none of it.
use super::dock_place::Spot;
use super::EditorApp;
use crate::editor::Editor;
use egui::{pos2, vec2, Rect};

fn run(a: &mut EditorApp, ctx: &egui::Context, w: f32, h: f32, frames: u32) {
    for _ in 0..frames {
        // the clock goes on from the context's last pass: a second call must not turn it back
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))),
            time: Some(ctx.input(|i| i.time) + 0.1),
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
                    ui.allocate_space(egui::vec2(10.0, 10.0));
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

#[test]
fn a_narrow_window_rails_the_browser_and_narrows_properties_only_by_default() {
    use super::dock_ui::{BROWSER_W, RAIL_W};
    let (c, mut a, ctx) = canvas(1366.0, 768.0, |_| {});
    assert!((c.left() - RAIL_W).abs() < 2.0, "{c:?}");
    assert!((1366.0 - c.right() - super::fold::PROPS_COMPACT_W).abs() < 2.0, "{c:?}");
    assert_eq!((a.prefs.browser_width, a.prefs.props_width), (BROWSER_W, crate::ui_kit::PROPS_W), "no setting is written");
    // one click on the rail opens the browser over the canvas, which keeps its size
    let at = pos2(RAIL_W / 2.0, c.center().y);
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0))),
            events: vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |x| a.ui(x, None));
    }
    run(&mut a, &ctx, 1366.0, 768.0, 12);
    assert!(a.chrome.dock.floats[0].is_some(), "the browser floats");
    let after = a.chrome.fold.canvas.expect("canvas");
    assert!((after.width() - c.width()).abs() < 1.0, "{c:?} -> {after:?}");

    // widths the person set stand, also when they equal the defaults
    for (b, p) in [(300.0, 320.0), (BROWSER_W, crate::ui_kit::PROPS_W)] {
        let (own, ..) = canvas(1366.0, 768.0, |a| {
            (a.prefs.browser_width, a.prefs.props_width) = (b, p);
            (a.prefs.browser_own, a.prefs.props_own) = (true, true);
        });
        assert!((own.left() - b).abs() < 2.0 && (1366.0 - own.right() - p).abs() < 2.0, "{own:?}");
    }
}

/// One frame with the pointer at `at`; `button` presses or releases there.
fn point(a: &mut EditorApp, ctx: &egui::Context, at: egui::Pos2, button: Option<bool>) {
    let mut events = vec![egui::Event::PointerMoved(at)];
    if let Some(pressed) = button {
        let button = egui::PointerButton::Primary;
        events.push(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() });
    }
    let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0)));
    let _ = ctx.run(egui::RawInput { screen_rect, events, ..Default::default() }, |x| a.ui(x, None));
}

fn drag(a: &mut EditorApp, ctx: &egui::Context, from: egui::Pos2, by: egui::Vec2) {
    point(a, ctx, from, None);
    point(a, ctx, from, Some(true));
    for k in 1..=4 {
        point(a, ctx, from + by * (k as f32 / 4.0), None);
    }
    point(a, ctx, from + by, Some(false));
    run(a, ctx, 1366.0, 768.0, 12);
}

#[test]
fn an_update_keeps_the_window_and_a_layout_reset_takes_the_small_one() {
    use super::dock_ui::{BROWSER_W, RAIL_W};
    let (c, mut a, ctx) = canvas(1366.0, 768.0, |a| a.prefs.compact_default = false);
    assert!((c.left() - BROWSER_W).abs() < 2.0 && (1366.0 - c.right() - crate::ui_kit::PROPS_W).abs() < 2.0, "{c:?}");
    a.panels_reset(&ctx);
    run(&mut a, &ctx, 1366.0, 768.0, 12);
    let c = a.chrome.fold.canvas.expect("canvas");
    assert!((c.left() - RAIL_W).abs() < 2.0, "{c:?}");
}

#[test]
fn a_released_drag_of_narrow_properties_keeps_its_width() {
    let (c, mut a, ctx) = canvas(1366.0, 768.0, |_| {});
    // the handle reaches both sides of the edge; on the edge itself the view area is under it too
    drag(&mut a, &ctx, pos2(c.right() + 2.0, c.center().y), vec2(-20.0, 0.0));
    let w = a.prefs.props_width;
    let own = a.prefs.props_own;
    assert!(own && w > 241.0 && w < 279.0, "{w} own={own} canvas {c:?} -> {:?}", a.chrome.fold.canvas);
    let after = a.chrome.fold.canvas.expect("canvas");
    assert!((1366.0 - after.right() - w).abs() < 2.0, "{w}: {after:?}");
}

#[test]
fn dragging_the_browser_opened_over_the_canvas_keeps_it_a_rail() {
    use super::dock_ui::RAIL_W;
    let (c, mut a, ctx) = canvas(1366.0, 768.0, |_| {});
    let rail = pos2(RAIL_W / 2.0, c.center().y);
    point(&mut a, &ctx, rail, Some(true));
    point(&mut a, &ctx, rail, Some(false));
    run(&mut a, &ctx, 1366.0, 768.0, 12);
    let win = a.chrome.dock.floats[0].expect("the browser floats");
    drag(&mut a, &ctx, win.min + vec2(60.0, 12.0), vec2(200.0, 80.0));
    assert!(a.prefs.browser_place.is_empty() && !a.prefs.browser_own, "{:?}", a.prefs.browser_place);
    let after = a.chrome.fold.canvas.expect("canvas");
    assert!((after.left() - RAIL_W).abs() < 2.0, "{after:?}");
}

/// The bar over a selection: size, share of the canvas, and whether it lies over the selection,
/// for every kind with a demo at both window sizes and both scales. Printed for the record.
fn measure_bar(mode: &str, demo: &str, w: f32, h: f32, scale: f32) -> (Rect, Rect, Option<Rect>) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    a.prefs.ctx_bar = mode.into();
    a.sh.theme.set_scale(scale);
    crate::click_edit::demo(&mut a.ed, demo).unwrap();
    a.plan.fit(&a.ed);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    run(&mut a, &ctx, w / scale, h / scale, 14);
    let bar = ctx
        .memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA)))
        .unwrap_or_else(|| panic!("no bar for {demo}"));
    (bar, a.chrome.fold.canvas.expect("canvas"), a.selection_screen())
}

#[test]
fn the_slim_bar_is_one_small_strip() {
    for demo in ["wall", "roof", "walls", "mixed", "stair", "door", "solid"] {
        for (w, h) in [(1366.0, 768.0), (1920.0, 1080.0)] {
            for scale in [1.0, 1.25] {
                for mode in ["full", "slim"] {
                    let (bar, canvas, sel) = measure_bar(mode, demo, w, h, scale);
                    let share = bar.width() * bar.height() / (canvas.width() * canvas.height());
                    let over = sel.is_some_and(|s| s.intersects(bar));
                    println!("bar {mode} {demo} {w}x{h}@{scale}: {:.0}x{:.0} share {:.3} over selection {over}", bar.width(), bar.height(), share);
                    let inside = bar.min.x >= canvas.min.x - 1.0 && bar.min.y >= canvas.min.y - 1.0 && bar.max.x <= canvas.max.x + 1.0 && bar.max.y <= canvas.max.y + 1.0;
                    assert!(inside, "{mode} {demo} {w}@{scale}: {bar:?} leaves {canvas:?}");
                    if let (Some(s), "slim") = (sel, mode) {
                        let room = (s.top() - canvas.top()).max(canvas.bottom() - s.bottom());
                        if room >= bar.height() + 16.0 {
                            assert!(!s.intersects(bar), "{demo} {w}@{scale}: the bar {bar:?} lies on the selection {s:?}");
                        }
                    }
                    if mode == "slim" {
                        assert!(bar.height() <= 64.0, "{demo} {w}@{scale}: {bar:?}");
                        assert!(share < 0.08, "{demo} {w}@{scale}: {share}");
                    }
                }
            }
        }
    }
}

/// A greyed tool of the bottom dock says why when it is pressed, and does not start.
#[test]
fn a_greyed_tool_of_the_dock_says_why() {
    let (_, mut a, ctx) = canvas(1366.0, 768.0, |a| {
        a.prefs.ui_mode = "minimal".into();
        a.sh.ribbon.available.as_mut().expect("the handlers are known").remove("arch.wall");
    });
    let tool = ctx.read_response(egui::Id::new(("dock", "arch.wall"))).expect("the dock shows the wall").rect;
    point(&mut a, &ctx, tool.center(), Some(true));
    point(&mut a, &ctx, tool.center(), Some(false));
    run(&mut a, &ctx, 1366.0, 768.0, 2);
    assert_eq!(a.ed.status, Some(a.sh.cat.t("ribbon.soon_tip")));
    assert_ne!(a.active_command(), Some("arch.wall"));
}

/// The same on the side strip of the window without a ribbon: on its own buttons and on the tiles
/// of a section, which stays open.
#[test]
fn a_greyed_button_and_tile_of_the_side_strip_say_why() {
    use super::ui_mode::{flyout, rail_cmds, SECTIONS};
    let reg = ddc_ui::Registry::builtin();
    let own = rail_cmds(&reg)[0].clone();
    let section = SECTIONS.iter().position(|s| flyout(&reg, s).iter().any(|g| g.1.iter().any(|c| c == "arch.wall")));
    // the strip's button may stand for another command: that one has no handler either
    let runs = reg.resolve(&own).to_string();
    let (_, mut a, ctx) = canvas(1366.0, 768.0, |a| {
        a.prefs.ui_mode = "rail".into();
        let known = a.sh.ribbon.available.as_mut().expect("the handlers are known");
        known.remove("arch.wall");
        known.remove(&own);
        known.remove(&runs);
    });
    let press = |a: &mut EditorApp, at: egui::Pos2| {
        a.ed.status = None;
        point(a, &ctx, at, Some(true));
        point(a, &ctx, at, Some(false));
        run(a, &ctx, 1366.0, 768.0, 2);
    };
    let why = a.sh.cat.t("ribbon.soon_tip");
    let button = ctx.read_response(egui::Id::new(("rail.t", own.as_str()))).expect("the strip shows its button").rect;
    press(&mut a, button.center());
    assert_eq!(a.ed.status.as_ref(), Some(&why), "{own}");

    let i = section.expect("a section with the wall");
    let head = ctx.read_response(egui::Id::new(("rail.s", i))).expect("the strip shows the section").rect;
    press(&mut a, head.center());
    assert_eq!(a.chrome.rail.open, Some(i));
    run(&mut a, &ctx, 1366.0, 768.0, 4);
    let name = a.sh.cat.t("cmd.arch.wall");
    let area = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.rail.flyout"))).expect("the tiles are drawn");
    let tile = named(&mut a, &ctx, &name).into_iter().find(|r| area.contains(r.center())).expect("the wall has a tile");
    press(&mut a, tile.center());
    assert_eq!(a.ed.status.as_ref(), Some(&why), "tile");
    assert_ne!(a.active_command(), Some("arch.wall"));
    assert_eq!(a.chrome.rail.open, Some(i), "the tiles stay open");
}

/// Places of the controls a screen reader reads as `name`.
fn named(a: &mut EditorApp, ctx: &egui::Context, name: &str) -> Vec<Rect> {
    ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0))),
        ..Default::default()
    };
    let nodes = ctx.run(input, |c| a.ui(c, None)).platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
    nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(name))
        .filter_map(|(_, n)| n.bounds())
        .map(|b| Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
        .collect()
}

/// Long words on a narrow canvas: the bar takes a second row, not a place outside.
#[test]
fn the_slim_bar_wraps_on_a_narrow_canvas() {
    use ddc_ui::i18n::Lang;
    for lang in [Lang::De, Lang::Ar] {
        for demo in ["wall", "roof", "door"] {
            crate::set_ui_lang(lang);
            let mut a = crate::layout_contract::app_in(lang);
            a.prefs.path = None;
            a.chrome.start.open = false;
            a.welcome_closed = true;
            a.chrome.onboard.quiet = true;
            a.prefs.ctx_bar = "slim".into();
            a.prefs.browser_open = false;
            a.prefs.props_open = false;
            crate::click_edit::demo(&mut a.ed, demo).unwrap();
            a.plan.fit(&a.ed);
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            run(&mut a, &ctx, 400.0, 700.0, 14);
            let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("bar");
            let canvas = a.chrome.fold.canvas.expect("canvas");
            assert!(bar.left() >= canvas.left() - 1.0 && bar.right() <= canvas.right() + 1.0, "{lang:?} {demo}: {bar:?} leaves {canvas:?}");
        }
    }
    crate::set_ui_lang(Lang::En);
}

#[test]
fn a_pinned_bar_stands_at_its_edge_and_the_choice_is_kept() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    a.prefs.ctx_bar = "slim;pin=bottom;dx=0".into();
    crate::click_edit::demo(&mut a.ed, "wall").unwrap();
    a.plan.fit(&a.ed);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    run(&mut a, &ctx, 1366.0, 768.0, 14);
    let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("bar");
    let canvas = a.chrome.fold.canvas.expect("canvas");
    assert!(bar.bottom() > canvas.center().y && bar.bottom() <= canvas.bottom() + 1.0, "{bar:?} in {canvas:?}");
    assert!((bar.center().x - canvas.center().x).abs() < canvas.width() * 0.2, "{bar:?}");
    let back = crate::prefs::Prefs::parse(&a.prefs.text());
    assert_eq!(back.ctx_bar, "slim;pin=bottom;dx=0");
}

#[test]
fn an_armed_plan_dimension_hides_the_bar_on_the_plan_only() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    crate::click_edit::demo(&mut a.ed, "wall").unwrap();
    a.plan.fit(&a.ed);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let bar = |ctx: &egui::Context| {
        let l = egui::LayerId::new(egui::Order::Middle, egui::Id::new(crate::click_edit::BAR_AREA));
        ctx.memory(|m| m.areas().is_visible(&l))
    };
    run(&mut a, &ctx, 1366.0, 768.0, 14);
    assert!(bar(&ctx), "no bar over the selected wall");
    let sel = a.ed.selection.clone();
    a.run("ann.dim");
    a.ed.selection = sel.clone();
    run(&mut a, &ctx, 1366.0, 768.0, 4);
    assert!(a.plan.b.dim.is_some() && !bar(&ctx), "the bar stands where the dimension takes points");
    a.run("view.3d");
    a.ed.selection = sel;
    run(&mut a, &ctx, 1366.0, 768.0, 14);
    assert!(a.view3d && bar(&ctx), "no bar in the 3D view");
}

/// Everything that stands over the canvas without being asked, at the first start and with a
/// selection: its place and its share of the canvas, printed for the record.
#[test]
fn what_opens_by_itself_over_the_canvas() {
    for (w, h) in [(1366.0, 768.0), (1920.0, 1080.0)] {
        for demo in ["", "wall", "roof", "stair", "door", "solid"] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            a.chrome.start.open = false;
            if !demo.is_empty() {
                crate::click_edit::demo(&mut a.ed, demo).unwrap();
                a.plan.fit(&a.ed);
            }
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            run(&mut a, &ctx, w, h, 14);
            let canvas = a.chrome.fold.canvas.expect("canvas");
            let sel = a.selection_screen();
            let mut total = 0.0;
            let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
            for l in layers {
                if !matches!(l.order, egui::Order::Middle | egui::Order::Foreground) {
                    continue;
                }
                let Some(r) = ctx.memory(|m| m.area_rect(l.id)) else { continue };
                let part = r.intersect(canvas);
                if part.width() < 8.0 || part.height() < 8.0 || r.width() >= w - 1.0 {
                    continue;
                }
                let share = part.width() * part.height() / (canvas.width() * canvas.height());
                total += share;
                println!(
                    "over canvas {w}x{h} [{}]: {:?} {:.0}x{:.0} share {:.3} on selection {}",
                    if demo.is_empty() { "first start" } else { demo },
                    l.id,
                    r.width(),
                    r.height(),
                    share,
                    sel.is_some_and(|s| s.intersects(r))
                );
            }
            println!("over canvas {w}x{h} [{demo}] total share {total:.3}");
        }
    }
}

#[test]
fn the_chat_can_be_set_to_a_side_or_closed_without_a_restart() {
    use crate::ai::ui::ChatDock;
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    a.set_chat_dock(ChatDock::Left);
    assert!(a.prefs.ai_panel_open);
    run(&mut a, &ctx, 1366.0, 768.0, 6);
    let panel = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("ddc.panel.ai")).expect("the chat is a panel").rect;
    assert!(panel.left() < 200.0, "docked at the left: {panel:?}");
    a.set_chat_dock(ChatDock::Right);
    run(&mut a, &ctx, 1366.0, 768.0, 6);
    let panel = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("ddc.panel.ai")).expect("the chat is a panel").rect;
    assert!(panel.right() > 1366.0 - 200.0, "docked at the right: {panel:?}");
    a.set_chat_dock(ChatDock::Closed);
    assert!(!a.prefs.ai_panel_open);
}

/// The guided-tip card is one line at the edge until opened, and neither it nor the 3D mouse
/// hint strip lies on the selected element.
#[test]
fn the_tip_card_and_the_hint_strip_stay_off_the_model() {
    for (w, h) in [(960.0, 600.0), (1366.0, 768.0), (1920.0, 1080.0)] {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.chrome.start.open = false;
        crate::click_edit::demo(&mut a.ed, "wall").unwrap();
        a.plan.fit(&a.ed);
        crate::help::first_card::offer(&a);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        run(&mut a, &ctx, w, h, 12);
        let canvas = a.chrome.fold.canvas.expect("canvas");
        let card = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.help.first_card"))).expect("the tip card is offered");
        let share = card.width() * card.height() / (canvas.width() * canvas.height());
        println!("tip card {w}x{h}: {:.0}x{:.0} share {share:.3}", card.width(), card.height());
        assert!(card.height() <= 110.0, "one short block until opened: {card:?}");
        if let Some(sel) = a.selection_screen() {
            // a card that would cover the selection moves to free room, when the canvas has any
            let room = (sel.left() - canvas.left()).max(canvas.right() - sel.right()).max(sel.top() - canvas.top()).max(canvas.bottom() - sel.bottom());
            if room >= card.width().min(card.height()) + 16.0 {
                assert!(!sel.intersects(card), "the tip card lies on the selection: {card:?} {sel:?}");
            }
        }
        a.run("view.3d");
        run(&mut a, &ctx, w, h, 12);
        let hint: Option<Option<Rect>> = ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_hint")));
        if let (Some(Some(hint)), Some(sel)) = (hint, a.selection_screen()) {
            println!("hint strip {w}x{h}: {:.0}x{:.0}", hint.width(), hint.height());
            assert!(!sel.intersects(hint), "the hint strip lies on the selection: {hint:?} {sel:?}");
        }
    }
}

/// The recent commands stand above the 3D mouse hint, in every language and window size.
#[test]
fn the_recent_commands_never_lie_on_the_mouse_hint() {
    use ddc_ui::i18n::Lang;
    let mut shared = 0;
    for lang in [Lang::En, Lang::Ru, Lang::De, Lang::Ar] {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
            crate::set_ui_lang(lang);
            let mut a = crate::layout_contract::app_in(lang);
            a.prefs.path = None;
            a.chrome.start.open = false;
            crate::click_edit::demo(&mut a.ed, "wall").unwrap();
            // with a selection the strip moves off it; here it stays at the bottom, where the bar is
            a.ed.selection.clear();
            a.run("view.3d");
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            run(&mut a, &ctx, w, h, 2);
            // the strip shows for a few seconds after a use it has not seen yet
            ddc_ui::frecency::note("view.style_realistic");
            run(&mut a, &ctx, w, h, 10);
            let hint: Option<Option<Rect>> = ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_hint")));
            let hint = hint.flatten().expect("the mouse hint is drawn");
            let bar = a.sbar.recent.rect().expect("the recent commands are drawn");
            assert!(!bar.intersects(hint), "{lang:?} {w}x{h}: recent commands {bar:?} on the hint {hint:?}");
            shared += usize::from(bar.right() > hint.left() && bar.left() < hint.right());
        }
    }
    assert!(shared > 0, "no window puts the bar and the hint in one column");
    crate::set_ui_lang(Lang::En);
}

/// The buttons for the hand and the zoom stand clear of the cube, its ring and arrows, also in a
/// view too low to have them at the middle of its edge.
#[test]
fn the_3d_buttons_never_lie_on_the_compass_ring() {
    use ddc_ui::i18n::Lang;
    let mut moved = 0;
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1366.0, 620.0), (1000.0, 560.0)] {
            crate::set_ui_lang(lang);
            let mut a = crate::layout_contract::app_in(lang);
            a.prefs.path = None;
            a.chrome.start.open = false;
            crate::click_edit::demo(&mut a.ed, "wall").unwrap();
            a.ed.selection.clear();
            a.run("view.3d");
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            run(&mut a, &ctx, w, h, 6);
            let (view, buttons): (Rect, Rect) =
                ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_nav"))).expect("the buttons are drawn");
            let cube = crate::view3d::cube::taken(view, ddc_ui::theme::of(&ctx).d().control);
            assert!(!buttons.intersects(cube), "{lang:?} {w}x{h}: buttons {buttons:?} on the cube {cube:?}");
            assert!(view.contains_rect(buttons), "{lang:?} {w}x{h}: buttons {buttons:?} outside {view:?}");
            let hint: Option<Option<Rect>> = ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_hint")));
            let hit = hint.flatten().filter(|r| r.intersects(buttons));
            assert!(hit.is_none(), "{lang:?} {w}x{h}: buttons {buttons:?} on the mouse hint {hit:?}");
            moved += usize::from((buttons.center().y - view.center().y).abs() > 1.0 || (view.right() - buttons.right() > 40.0 && lang != Lang::Ar));
        }
    }
    assert!(moved > 0, "no view is low enough to need the other place");
    crate::set_ui_lang(Lang::En);
}

/// The 3D mouse hint gives way to the card of the selection, in every language and window size.
#[test]
fn the_mouse_hint_never_lies_on_the_selection_card() {
    use ddc_ui::i18n::Lang;
    let mut drawn = 0;
    for lang in [Lang::En, Lang::Ru, Lang::De] {
        for (w, h) in [(1280.0, 800.0), (1920.0, 1080.0)] {
            crate::set_ui_lang(lang);
            let mut a = crate::layout_contract::app_in(lang);
            a.prefs.path = None;
            a.chrome.start.open = false;
            a.welcome_closed = true;
            a.chrome.onboard.quiet = true;
            // the card of the selection stands where the bar over it is hidden
            a.prefs.ctx_bar = "hidden".into();
            let made = ddc_io::sheets::dset_fixture::build_unmarked_into(&mut a.ed.model, 2).unwrap();
            a.ed.reload().unwrap();
            a.ed.set_level(made.levels[0]);
            a.plan.fit(&a.ed);
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            run(&mut a, &ctx, w, h, 2);
            crate::loads_ui::demo(&mut a.ed, "").unwrap();
            a.run("view.3d");
            a.run("view.zoom_fit");
            run(&mut a, &ctx, w, h, 12);
            let card = a.quick.hud.rect.expect("the card of the selection is drawn");
            let hint: Option<Option<Rect>> = ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_hint")));
            let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA)));
            if let Some(hint) = hint.flatten() {
                drawn += 1;
                assert!(!hint.intersects(card), "{lang:?} {w}x{h}: hint {hint:?} on the card {card:?}");
                assert!(!bar.is_some_and(|b| hint.intersects(b)), "{lang:?} {w}x{h}: hint {hint:?} on the toolbar {bar:?}");
            }
        }
    }
    assert!(drawn > 0, "the hint found room in no window");
    crate::set_ui_lang(Lang::En);
}

/// The 3D mouse hint is timed by what was seen of it: a minute in which it is suppressed costs
/// nothing, then it stands for twenty seconds and is gone at the next frame.
#[test]
fn the_mouse_hint_is_timed_only_while_it_is_on_screen() {
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    a.prefs.path = None;
    a.chrome.start.open = false;
    a.welcome_closed = true;
    a.chrome.onboard.quiet = true;
    let made = ddc_io::sheets::dset_fixture::build_unmarked_into(&mut a.ed.model, 2).unwrap();
    a.ed.reload().unwrap();
    a.ed.set_level(made.levels[0]);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    run(&mut a, &ctx, 1600.0, 1000.0, 2);
    a.run("view.3d");
    // walking suppresses the hint
    a.view.nav.walk = Some(crate::view3d::Walk { fly: false, mult: 1.0 });
    let second = |a: &mut EditorApp, seconds: u32| {
        for _ in 0..seconds {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0))),
                time: Some(ctx.input(|i| i.time) + 1.0),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        }
    };
    second(&mut a, 60);
    assert!(a.view.nav.walk.is_some() && !a.view.nav.hint_used, "used up while suppressed");
    a.view.nav.walk = None;
    second(&mut a, 15);
    let drawn: Option<Option<Rect>> = ctx.data(|d| d.get_temp(egui::Id::new("layout.v3d_hint")));
    assert!(drawn.flatten().is_some() && !a.view.nav.hint_used, "not on screen after the wait");
    second(&mut a, 12);
    assert!(a.view.nav.hint_used, "the hint stayed past its time");
}

/// With no room over the view the hint stands in the status line, and leaves it after its time.
#[test]
fn the_mouse_hint_leaves_the_status_line_after_its_time() {
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    a.prefs.path = None;
    a.chrome.start.open = false;
    a.welcome_closed = true;
    a.chrome.onboard.quiet = true;
    crate::click_edit::demo(&mut a.ed, "wall").unwrap();
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    run(&mut a, &ctx, 1280.0, 800.0, 2);
    a.run("view.3d");
    run(&mut a, &ctx, 1280.0, 800.0, 4);
    // close before the selected wall: it covers the whole view
    let second = |a: &mut EditorApp, seconds: u32| {
        for _ in 0..seconds {
            let c = &mut a.view.camera;
            c.target = ddc_render::glam::Vec3::new(5.0, 0.0, 1.5);
            (c.yaw, c.pitch, c.distance) = (-std::f32::consts::FRAC_PI_2, 0.0, 3.0);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))),
                time: Some(ctx.input(|i| i.time) + 1.0),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        }
    };
    second(&mut a, 5);
    assert!(a.view.nav.hint_waits && !a.view.nav.hint_used, "the hint found room over the view");
    second(&mut a, 25);
    assert!(a.view.nav.hint_used && !a.view.nav.hint_waits, "the status line keeps the hint for ever");
}

/// The command "zoom to fit" ends a walk, also over a camera that was remembered.
#[test]
fn zoom_to_fit_ends_a_walk() {
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    a.prefs.path = None;
    a.view.keep_camera();
    a.view.nav.toggle_walk(&mut a.view.camera);
    a.run("view.zoom_fit");
    assert!(a.view.nav.walk.is_none() && a.view.needs_fit());
}
