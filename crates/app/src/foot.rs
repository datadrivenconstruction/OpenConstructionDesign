// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The bottom row of a drawing (view chips, scale bar) reports where it stands; the cards of the
//! bottom corners (key hints, recent commands, messages) stand above it, not on it.
use crate::plan_hud::{shown, Hud};
use egui::{self, Rect, Vec2};

/// Gap between two cards of one corner.
pub const STEP: f32 = ddc_ui::theme::space::SM;

fn id() -> egui::Id {
    egui::Id::new("ddc.canvas.foot")
}

/// The chips (as one block) and the scale bar of a view drawn this frame.
pub fn note(ctx: &egui::Context, hud: &Hud) {
    let pass = ctx.cumulative_pass_nr();
    let chips = [hud.name, hud.scale, hud.fit].into_iter().filter(|r| shown(*r)).reduce(Rect::union);
    let bar = Some(hud.bar).filter(|r| shown(*r));
    ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_default::<(u64, Vec<(Rect, bool)>)>(id());
        if v.0 != pass {
            *v = (pass, vec![]);
        }
        v.1.extend(chips.map(|r| (r, true)).into_iter().chain(bar.map(|r| (r, false))));
    });
}

/// A bar of the window (the tool options) stands where cards of the bottom corners would: they clear it.
pub fn note_rect(ctx: &egui::Context, r: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_default::<(u64, Vec<(Rect, bool)>)>(id());
        if v.0 != pass {
            *v = (pass, vec![]);
        }
        v.1.push((r, true));
    });
}

/// What was reported this frame or the last one; nothing once no such view is drawn.
pub fn rects(ctx: &egui::Context) -> Vec<Rect> {
    noted(ctx).into_iter().map(|(r, _)| r).collect()
}

/// Of these, what can be clicked: all but the scale bars.
pub fn clickable(ctx: &egui::Context) -> Vec<Rect> {
    noted(ctx).into_iter().filter(|(_, click)| *click).map(|(r, _)| r).collect()
}

fn noted(ctx: &egui::Context) -> Vec<(Rect, bool)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, Vec<(Rect, bool)>)>(id()))
        .filter(|(p, _)| *p + 1 >= pass)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

/// Bottom edge of a card that wants to stand at `want`: there, or just above what it would touch.
pub fn bottom_for(want: Rect, taken: &[Rect]) -> f32 {
    let mut r = want;
    for _ in 0..=taken.len() {
        let hit = taken.iter().filter(|t| t.expand(STEP - 0.5).intersects(r)).map(|t| t.top()).reduce(f32::min);
        match hit {
            Some(top) => r = r.translate(Vec2::new(0.0, top - STEP - r.bottom())),
            None => break,
        }
    }
    r.bottom()
}

/// Room below the message stack, from the screen's bottom edge: `base`, and clear of the command
/// line under `canvas` and of `taken`. `size` is the stack as drawn last.
pub fn toast_base(screen: Rect, canvas: Rect, base: f32, size: Vec2, taken: &[Rect]) -> f32 {
    let gap = STEP;
    let under = screen.bottom() - canvas.bottom();
    // a tall table under the views: the messages stay at the edge, over it
    let base = if under < screen.height() / 3.0 { base.max(under) } else { base };
    let corner = screen.right_bottom() - Vec2::new(ddc_ui::theme::space::MD, base + gap);
    let want = Rect::from_min_max(corner - size, corner);
    screen.bottom() - gap - bottom_for(want, taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::shell::EditorApp;
    use ddc_ui::notify::Level;
    use egui::{pos2, vec2};

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn a_free_card_stays_and_a_covered_one_steps_up() {
        let foot = [r(12.0, 700.0, 200.0, 24.0), r(900.0, 700.0, 110.0, 24.0)];
        let free = r(400.0, 650.0, 200.0, 60.0);
        assert_eq!(bottom_for(free, &foot), 710.0);
        assert_eq!(bottom_for(r(12.0, 650.0, 100.0, 60.0), &foot), 700.0 - STEP);
        // a second card in the same corner: above both
        let two = [foot[0], r(12.0, 660.0, 120.0, 32.0)];
        assert_eq!(bottom_for(r(12.0, 620.0, 100.0, 90.0), &two), 660.0 - STEP);
    }

    #[test]
    fn messages_clear_the_command_line_and_the_scale_bar() {
        let screen = r(0.0, 0.0, 1600.0, 1000.0);
        let canvas = r(320.0, 244.0, 980.0, 700.0);
        let bar = r(1128.0, 908.0, 160.0, 24.0);
        let size = vec2(420.0, 48.0);
        let base = toast_base(screen, canvas, 28.0, size, &[bar]);
        assert!(screen.bottom() - base - STEP <= bar.top() - STEP);
        // nothing in the way: the command line alone
        assert_eq!(toast_base(screen, canvas, 28.0, size, &[]), 56.0);
        // the task card is higher than all of it
        assert_eq!(toast_base(screen, canvas, 300.0, size, &[bar]), 300.0);
        // a tall table below the views
        let low = r(320.0, 244.0, 980.0, 200.0);
        assert_eq!(toast_base(screen, low, 28.0, size, &[]), 28.0);
    }

    #[test]
    fn the_recent_strip_waits_for_the_pointer_on_its_way_up() {
        let mut r = crate::quick::overlay::Recent::default();
        r.note(5, 0.0);
        assert!(!r.visible(50.0, false));
        r.linger(50.0);
        assert!(r.visible(50.9, false));
        assert!(!r.visible(51.1, false));
        // a fresh command keeps its longer time
        r.note(6, 60.0);
        r.linger(60.0);
        assert!(r.visible(60.0 + crate::quick::overlay::RECENT_SECS - 0.1, false));
    }

    fn app() -> EditorApp {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.welcome_closed = true;
        a.prefs.hint_card = true;
        a
    }

    fn run(a: &mut EditorApp, ctx: &egui::Context, size: egui::Vec2, t0: f64) -> f64 {
        let mut t = t0;
        for _ in 0..6 {
            t += 0.3;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(t),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        }
        t
    }

    fn area_of(ctx: &egui::Context, id: &str) -> Rect {
        ctx.memory(|m| m.area_rect(egui::Id::new(id))).unwrap_or_else(|| panic!("{id} is not drawn"))
    }

    fn assert_clear(ctx: &egui::Context, a: &EditorApp, id: &str, card: Rect) {
        let canvas = a.chrome.tasks.canvas.expect("views are drawn");
        assert!(card.bottom() <= canvas.bottom() + 0.5, "{id} {card:?} over the command line, canvas {canvas:?}");
        let foot = rects(ctx);
        assert!(!foot.is_empty(), "the plan reports its bottom row");
        for f in foot {
            assert!(!card.intersects(f), "{id} {card:?} covers {f:?}");
        }
    }

    #[test]
    fn the_key_hints_stand_in_the_view_above_its_bottom_row() {
        for size in [vec2(1024.0, 768.0), vec2(1280.0, 800.0), vec2(1920.0, 1080.0)] {
            let mut a = app();
            let ctx = egui::Context::default();
            run(&mut a, &ctx, size, 0.0);
            assert!(a.run("arch.wall"));
            run(&mut a, &ctx, size, 2.0);
            let card = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).expect("the card is drawn");
            let canvas = a.chrome.tasks.canvas.unwrap();
            assert!(card.left() >= canvas.left(), "{card:?} beside the view {canvas:?}");
            assert_clear(&ctx, &a, "ix_hint_card", card);
        }
    }

    #[test]
    fn a_message_covers_neither_the_command_line_nor_the_scale_bar() {
        for size in [vec2(1024.0, 768.0), vec2(1280.0, 800.0), vec2(1920.0, 1080.0)] {
            let mut a = app();
            let ctx = egui::Context::default();
            run(&mut a, &ctx, size, 0.0);
            a.sh.toasts.push(Level::Info, "Wall #1 changed", None);
            run(&mut a, &ctx, size, 2.0);
            assert_clear(&ctx, &a, "ddc.toasts", area_of(&ctx, "ddc.toasts"));
        }
    }

    /// Sizes in points with the window's scale: 150 % leaves fewer points for the same cards.
    #[test]
    fn a_message_covers_no_part_of_the_first_steps_card_or_the_key_hints() {
        for (size, ppp, chat) in [
            (vec2(1024.0, 768.0), 1.0, false),
            (vec2(1366.0, 768.0), 1.0, false),
            (vec2(1920.0, 1080.0), 1.0, false),
            (vec2(1920.0, 1080.0), 1.0, true),
            (vec2(1024.0, 768.0), 1.5, false),
            (vec2(1280.0, 720.0), 1.5, false),
        ] {
            let mut a = app();
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            let t = run(&mut a, &ctx, size, 0.0);
            if chat {
                assert!(a.run("ai.ask"));
            }
            assert!(a.run("help.tutorial"));
            assert!(a.run("arch.wall"));
            let t = run(&mut a, &ctx, size, t);
            a.sh.toasts.push(Level::Info, "Sample opened: a two-storey house", None);
            a.sh.toasts.push(Level::Info, "Already in the plan view", None);
            run(&mut a, &ctx, size, t);
            let card = crate::help::tutorial::shown(&ctx).expect("the card is drawn");
            let hints = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).expect("the hints are drawn");
            let toasts = area_of(&ctx, "ddc.toasts");
            assert!(!toasts.intersects(card), "{size:?} {ppp}: {toasts:?} over the lesson {card:?}");
            assert!(!toasts.intersects(hints), "{size:?} {ppp}: {toasts:?} over the key hints {hints:?}");
        }
    }

    #[test]
    fn the_recent_row_and_the_key_hints_stand_clear_of_the_exercise_card() {
        for size in [vec2(1280.0, 800.0), vec2(1920.0, 1080.0)] {
            let mut a = app();
            let ctx = egui::Context::default();
            let t = run(&mut a, &ctx, size, 0.0);
            crate::help::first_card::offer(&a);
            a.ed.set_mode(crate::wall_tool::Mode::Select);
            ddc_ui::frecency::note("view.zoom_fit");
            let t = run(&mut a, &ctx, size, t);
            let card = crate::help::first_card::shown(&ctx).expect("the exercise card is drawn");
            let recent = area_of(&ctx, "ddc.quick.bar");
            assert!(!recent.intersects(card), "{size:?}: {recent:?} over {card:?}");
            assert!(a.run("arch.wall"));
            run(&mut a, &ctx, size, t);
            let card = crate::help::first_card::shown(&ctx).expect("the exercise card is drawn");
            let hints = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).expect("the hints are drawn");
            assert!(!hints.intersects(card), "{size:?}: {hints:?} over {card:?}");
        }
    }

    #[test]
    fn recent_commands_leave_the_chips_free() {
        let mut a = app();
        let ctx = egui::Context::default();
        let size = vec2(1280.0, 800.0);
        let t = run(&mut a, &ctx, size, 0.0);
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        ddc_ui::frecency::note("view.zoom_fit");
        run(&mut a, &ctx, size, t);
        assert_clear(&ctx, &a, "ddc.quick.bar", area_of(&ctx, "ddc.quick.bar"));
    }

    /// T2.4: a bar of the window reported with `note_rect` keeps the recent-commands card off it.
    #[test]
    fn a_noted_bar_moves_the_card_above_it() {
        let ctx = egui::Context::default();
        note_rect(&ctx, Rect::from_min_max(egui::pos2(0.0, 560.0), egui::pos2(800.0, 600.0)));
        let want = Rect::from_min_size(egui::pos2(10.0, 540.0), egui::vec2(200.0, 40.0));
        assert!(rects(&ctx).iter().any(|r| r.intersects(want)));
        assert!(bottom_for(want, &rects(&ctx)) <= 560.0 - STEP + 0.01);
    }
}
