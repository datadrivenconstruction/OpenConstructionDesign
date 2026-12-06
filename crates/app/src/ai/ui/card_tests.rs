// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The floating card: where it stands, what it covers, what it keeps between runs.

use std::cell::Cell;

use egui::{pos2, vec2, Rect};

use super::card::*;
use super::steps::Step;
use super::{Entry, PanelUi};

const WINDOWS: [(f32, f32); 3] = [(1024.0, 720.0), (1280.0, 720.0), (1920.0, 720.0)];

/// The views of a window `w` by `h`: under the ribbon, beside the rail, above the status bar.
fn views(w: f32, h: f32) -> Rect {
    Rect::from_min_max(pos2(36.0, 96.0), pos2(w, h - 28.0))
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn the_default_card_sits_in_the_reading_end_corner_inside_the_window() {
    for (w, h) in WINDOWS {
        let win = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
        let v = views(w, h);
        for rtl in [false, true] {
            for content in [0.0, 300.0, 500.0, 5000.0] {
                let r = rect_for(v, &Place::default(), content, rtl);
                let tag = format!("{w}x{h} rtl={rtl} content={content}");
                assert!(win.contains_rect(r), "{tag}: {r:?} outside the window");
                assert!(v.contains_rect(r), "{tag}: {r:?} outside the views");
                assert!(r.width() >= MIN_W && r.width() <= WIDEST, "{tag}: width {}", r.width());
                assert!(r.height() >= MIN_H, "{tag}: height {}", r.height());
                assert!(r.height() <= v.height() - 2.0 * GAP + 0.01, "{tag}: taller than the views");
                assert!(near(r.bottom(), v.bottom() - GAP), "{tag}: not on the bottom gap");
                if rtl {
                    assert!(near(r.left(), v.left() + GAP), "{tag}: not at the left end");
                } else {
                    assert!(near(r.right(), v.right() - GAP), "{tag}: not at the right end");
                }
            }
        }
    }
}

#[test]
fn height_follows_the_content_up_to_the_views() {
    let v = views(1280.0, 720.0);
    let p = Place::default();
    assert!(near(rect_for(v, &p, 300.0, false).height(), 300.0));
    assert!(near(rect_for(v, &p, 100.0, false).height(), MIN_H));
    assert!(near(rect_for(v, &p, 9000.0, false).height(), v.height() - 2.0 * GAP));
    let limited = Place { h_max: 400.0, ..p };
    assert!(near(rect_for(v, &limited, 9000.0, false).height(), 400.0));
}

#[test]
fn no_place_puts_the_card_out_of_the_views() {
    for (w, h) in WINDOWS {
        let v = views(w, h);
        for end in [false, true] {
            for bottom in [false, true] {
                for d in [-50.0, 0.0, 12.0, 400.0, 5000.0] {
                    for content in [0.0, 600.0, 9000.0] {
                        let p = Place { end, dx: d, dy: d, bottom, w: 4000.0, h_max: 0.0 };
                        for rtl in [false, true] {
                            let r = rect_for(v, &p, content, rtl);
                            assert!(v.contains_rect(r), "{w}x{h} {p:?} rtl={rtl}: {r:?}");
                            let b = button_rect(v, &p, rtl);
                            assert!(v.contains_rect(b), "{w}x{h} {p:?} rtl={rtl}: button {b:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn width_stays_a_share_of_the_views() {
    let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 600.0));
    assert!(width_for(narrow, 560.0) <= 700.0 * 0.45 + 0.01 || width_for(narrow, 560.0) <= MIN_W);
    let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0));
    assert!(width_for(tiny, 376.0) <= tiny.width() - 2.0 * GAP + 0.01);
    let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(3000.0, 600.0));
    assert!(near(width_for(wide, 9999.0), WIDEST));
}

#[test]
fn a_right_to_left_card_stands_at_the_left_and_a_drop_there_stays_at_the_reading_end() {
    let v = views(1280.0, 720.0);
    let ltr = rect_for(v, &Place::default(), 400.0, false);
    let rtl = rect_for(v, &Place::default(), 400.0, true);
    assert!(ltr.center().x > v.center().x);
    assert!(rtl.center().x < v.center().x);
    assert!(near(ltr.width(), rtl.width()));
    // dropped at the left in a right-to-left window it is still "at the end"
    let (p, _, _) = place_from(v, &Place::default(), rtl, true);
    assert!(p.end && !on_right(&p, true));
    let (p, _, _) = place_from(v, &Place::default(), ltr, false);
    assert!(p.end && on_right(&p, false));
}

#[test]
fn a_drop_near_a_side_snaps_and_a_drop_in_the_middle_keeps_its_offset() {
    let v = views(1280.0, 720.0);
    let base = Place::default();
    let card = Rect::from_min_size(pos2(v.right() - 20.0 - 376.0, v.bottom() - 18.0 - 300.0), vec2(376.0, 300.0));
    let (p, sx, sy) = place_from(v, &base, card, false);
    assert!(sx && sy && near(p.dx, GAP) && near(p.dy, GAP) && p.bottom && p.end);
    let free = Rect::from_min_size(pos2(v.left() + 300.0, v.top() + 40.0), vec2(376.0, 200.0));
    let (p, sx, sy) = place_from(v, &base, free, false);
    assert!(!sx && !sy);
    assert!(!p.bottom, "the upper half takes the top anchor");
    assert!(near(p.dy, 40.0));
    // and the place gives the same card back
    let back = rect_for(v, &p, 200.0, false);
    assert!(near(back.top(), free.top()));
}

#[test]
fn a_dragged_card_is_held_inside_the_views() {
    let v = views(1280.0, 720.0);
    let out = Rect::from_min_size(pos2(-100.0, v.bottom() - 50.0), vec2(376.0, 300.0));
    let r = clamp_into(v, out);
    assert!(v.contains_rect(r));
    assert!(near(r.width(), 376.0) && near(r.height(), 300.0));
}

#[test]
fn the_free_part_is_the_biggest_strip_the_card_leaves() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let card = Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0));
    let free = free_of(pane, card);
    assert!(near(free.left(), 0.0) && near(free.right(), 600.0));
    assert!(!free.intersects(card));
    // too little room on every side: the whole pane, the card stays over it
    let small = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
    assert_eq!(free_of(small, Rect::from_min_size(pos2(20.0, 20.0), vec2(360.0, 260.0))), small);
    // a card off the pane covers nothing
    assert_eq!(free_of(pane, Rect::from_min_size(pos2(2000.0, 0.0), vec2(100.0, 100.0))), pane);
}

#[test]
fn fit_goes_to_the_free_part_and_back_to_all_of_it() {
    use ddc_render::glam::Vec3;
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let aspect = pane.width() / pane.height();
    let b = ddc_render::Aabb { min: Vec3::new(-5.0, -4.0, 0.0), max: Vec3::new(5.0, 4.0, 6.0) };
    let mid = (b.min + b.max) * 0.5;
    let at = |cam: &ddc_render::OrbitCamera| {
        let n = cam.project(mid, aspect);
        pos2(pane.left() + (n.x * 0.5 + 0.5) * pane.width(), pane.top() + (0.5 - n.y * 0.5) * pane.height())
    };
    for card in [
        Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0)),
        Rect::from_min_size(pos2(12.0, 300.0), vec2(976.0, 288.0)),
    ] {
        set_cover(Some(card));
        let free = free_part(pane);
        assert_ne!(free, pane);
        let mut cam = ddc_render::OrbitCamera::default();
        fit_camera(&mut cam, &b, aspect, Some(pane));
        let p = at(&cam);
        assert!((p.x - free.center().x).abs() < 1.5 && (p.y - free.center().y).abs() < 1.5, "{p:?} vs {free:?}");
    }
    set_cover(None);
    let mut cam = ddc_render::OrbitCamera::default();
    fit_camera(&mut cam, &b, aspect, Some(pane));
    let p = at(&cam);
    assert!((p.x - pane.center().x).abs() < 1.5 && (p.y - pane.center().y).abs() < 1.5);
}

#[test]
fn the_plan_view_moves_what_was_centred_to_the_free_part() {
    let mut pv = crate::plan_view::PlanView::default();
    pv.center = ddc_geom::v2(3.0, 2.0);
    pv.scale = 40.0;
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let free = Rect::from_min_size(pos2(0.0, 0.0), vec2(588.0, 288.0));
    let before = pv.center;
    pv.shift_into(pane, free);
    let at = |p: ddc_geom::V2| {
        pos2(
            pane.center().x + ((p.x - pv.center.x) * pv.scale) as f32,
            pane.center().y - ((p.y - pv.center.y) * pv.scale) as f32,
        )
    };
    let s = at(before);
    assert!((s.x - free.center().x).abs() < 0.01 && (s.y - free.center().y).abs() < 0.01, "{s:?}");
}

// ---- hit testing --------------------------------------------------------------------------

fn step_frames(
    ctx: &egui::Context,
    screen: Rect,
    events: Vec<egui::Event>,
    time: f64,
    ui: impl FnMut(&egui::Context),
) {
    let input = egui::RawInput {
        screen_rect: Some(screen),
        events,
        time: Some(time),
        ..Default::default()
    };
    let _ = ctx.run(input, ui);
}

/// Presses and releases the primary button at `at`; true when the drawing under the card saw a click.
fn click_reaches_the_drawing(at: egui::Pos2, card: Rect) -> bool {
    let th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
    let ctx = egui::Context::default();
    let clicks = Cell::new(0u32);
    let draw = |ctx: &egui::Context| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let r = ui.allocate_rect(ui.max_rect(), egui::Sense::click_and_drag());
            if r.clicked() {
                clicks.set(clicks.get() + 1);
            }
        });
        shell(ctx, egui::Id::new("test.card"), &th, card, |_| {});
    };
    let btn = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    step_frames(&ctx, screen, vec![], 0.0, draw);
    step_frames(&ctx, screen, vec![egui::Event::PointerMoved(at)], 0.1, draw);
    step_frames(&ctx, screen, vec![btn(true)], 0.2, draw);
    step_frames(&ctx, screen, vec![btn(false)], 0.3, draw);
    step_frames(&ctx, screen, vec![], 0.4, draw);
    clicks.get() > 0
}

#[test]
fn a_click_on_the_card_never_reaches_the_drawing_and_one_beside_it_does() {
    let card = Rect::from_min_size(pos2(880.0, 300.0), vec2(376.0, 380.0));
    assert!(covers(card, card.center()));
    assert!(!click_reaches_the_drawing(card.center(), card), "a click on the card went through");
    assert!(!click_reaches_the_drawing(card.left_top() + vec2(2.0, 2.0), card));
    assert!(click_reaches_the_drawing(pos2(300.0, 300.0), card), "a click beside the card was lost");
    assert!(click_reaches_the_drawing(card.left_top() - vec2(3.0, 3.0), card));
    assert!(!covers(card, card.left_top() - vec2(3.0, 3.0)));
}

// ---- what is kept -------------------------------------------------------------------------

#[test]
fn the_card_settings_round_trip_through_text_and_a_file() {
    let p = CardPrefs {
        mode: Mode::Collapsed,
        place: Place { end: false, dx: 40.0, dy: 96.0, bottom: false, w: 444.0, h_max: 520.0 },
        dock: Dock::Left,
    };
    assert_eq!(CardPrefs::parse(&p.text()), p);
    for mode in [Mode::Card, Mode::Pinned] {
        let q = CardPrefs { mode, ..p };
        assert_eq!(CardPrefs::parse(&q.text()), q);
    }
    for dock in [Dock::End, Dock::Right] {
        let q = CardPrefs { dock, ..p };
        assert_eq!(CardPrefs::parse(&q.text()), q);
    }
    let dir = std::env::temp_dir().join(format!("ddc_card_prefs_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = CardPrefs::file_for(&dir.join("prefs.txt"));
    assert_eq!(file.file_name().unwrap(), "ai_card.prefs");
    p.write(&file);
    assert_eq!(CardPrefs::read(&file), Some(p));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_card_settings_fall_back_to_the_card_in_its_corner() {
    assert_eq!(CardPrefs::parse(""), CardPrefs::fresh());
    assert_eq!(CardPrefs::fresh().mode, Mode::Card);
    let c = CardPrefs::parse("ai_chat_mode=sideways\nai_card_dx=NaN\nai_card_dy=-5\nai_card_w=3\nai_card_h_max=inf\nnoise\n");
    assert_eq!(c.mode, Mode::Card);
    assert_eq!(c.place.dx, GAP);
    assert_eq!(c.place.dy, 0.0);
    assert_eq!(c.place.w, MIN_W);
    assert_eq!(c.place.h_max, 0.0);
}

#[test]
fn a_bare_panel_stays_pinned_so_the_side_panel_is_what_older_code_sees() {
    let st = PanelUi::default();
    assert!(st.card.pinned() && !st.card.floating());
}

#[test]
fn folding_and_unfolding_keeps_the_unsent_text_and_the_running_turn() {
    let mut st = PanelUi::default();
    st.card.prefs = CardPrefs::fresh();
    st.input = "an unsent draft".into();
    st.starting = true;
    st.log.push(Entry::User("go".into()));
    let mut done = Step::start("a", 10);
    done.finish(true, None, 20);
    st.log.push(Entry::Tool(done));
    st.log.push(Entry::Tool(Step::start("b", 30)));
    let before = progress(&st.log, true);
    assert_eq!(before.running.as_ref().map(|r| r.0), Some(1));
    let n = st.log.len();
    st.card.apply(Cmd::Collapse, n);
    assert_eq!(st.card.prefs.mode, Mode::Collapsed);
    st.card.apply(Cmd::Expand, n);
    assert_eq!(st.card.prefs.mode, Mode::Card);
    assert_eq!(st.input, "an unsent draft");
    assert!(st.starting);
    assert_eq!(st.log.len(), n);
    assert_eq!(progress(&st.log, true), before);
    // pin and unpin come back to the card
    st.card.apply(Cmd::Pin, n);
    assert!(st.card.pinned());
    st.card.apply(Cmd::Unpin, n);
    assert_eq!(st.card.prefs.mode, Mode::Card);
}

#[test]
fn reset_puts_the_card_back_where_it_started() {
    let mut c = CardUi::default();
    c.prefs = CardPrefs { mode: Mode::Card, place: Place { dx: 300.0, dy: 200.0, bottom: false, w: 500.0, ..Place::default() }, dock: Dock::End };
    c.apply(Cmd::Reset, 0);
    assert_eq!(c.prefs.place, Place::default());
}

// ---- progress -----------------------------------------------------------------------------

fn ok(name: &str) -> Entry {
    let mut s = Step::start(name, 1);
    s.finish(true, None, 2);
    Entry::Tool(s)
}

#[test]
fn the_line_has_a_segment_per_step_and_a_failed_one_is_marked() {
    let mut bad = Step::start("c", 3);
    bad.finish(false, Some("refused"), 4);
    let log = vec![
        Entry::User("old request".into()),
        ok("old"),
        Entry::User("new request".into()),
        ok("a"),
        Entry::Tool(bad),
        Entry::Tool(Step::start("d", 5)),
    ];
    let p = progress(&log, true);
    assert_eq!(p.segs, vec![Seg::Done, Seg::Failed, Seg::Run]);
    assert!(p.failed() && p.busy);
    assert_eq!(p.running, Some((2, "d".to_string())));
    assert!((p.share() - 1.0 / 3.0).abs() < 1e-6);
    // nothing runs any more: the step that was running was stopped
    let q = progress(&log, false);
    assert_eq!(q.segs, vec![Seg::Done, Seg::Failed, Seg::Stopped]);
    assert!(q.running.is_none());
    // waiting for the model: no steps, no share
    let w = progress(&[Entry::User("hi".into())], true);
    assert!(w.segs.is_empty() && w.share() == 0.0 && w.busy);
}

#[test]
fn unread_counts_answers_since_the_fold_and_an_open_question_as_one() {
    let log = vec![
        Entry::User("q".into()),
        Entry::Assistant("one".into()),
        ok("t"),
        Entry::Assistant("two".into()),
    ];
    assert_eq!(unread(&log, 0, false), 2);
    assert_eq!(unread(&log, 2, false), 1);
    assert_eq!(unread(&log, 4, false), 0);
    assert_eq!(unread(&log, 4, true), 1);
    assert_eq!(unread(&log, 0, true), 2);
}

// ---- jump to latest, markers, grouped steps -------------------------------------------------

#[test]
fn the_pill_shows_only_when_the_talk_is_scrolled_well_above_its_end() {
    assert_eq!(away_from_end(0.0, 300.0, 300.0), 0.0);
    assert_eq!(away_from_end(700.0, 300.0, 1000.0), 0.0);
    assert!(away_from_end(600.0, 300.0, 1000.0) > JUMP_AWAY);
    assert!(away_from_end(660.0, 300.0, 1000.0) <= JUMP_AWAY);
    assert_eq!(away_from_end(2000.0, 300.0, 1000.0), 0.0, "an overscroll is not away");
}

#[test]
fn elements_under_the_card_get_a_tag_at_the_free_edge_and_close_ones_merge() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let card = Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0));
    let free = free_of(pane, card);
    let w = [0.0; 3];
    let under = [(pos2(700.0, 300.0), w), (pos2(705.0, 310.0), w), (pos2(900.0, 500.0), w)];
    set_cover(Some(card));
    let t = tags(pane, free, under);
    assert!(!t.is_empty() && t.iter().map(|t| t.n).sum::<usize>() == 3, "{t:?}");
    for tag in &t {
        assert!(free.contains(tag.at), "{tag:?} not inside the free part");
    }
    assert!(t.len() < 3, "two near ones merge: {t:?}");
    // a visible element needs no tag; one off the pane does
    assert!(tags(pane, free, [(pos2(100.0, 100.0), w)]).is_empty());
    let off = tags(pane, free, [(pos2(-50.0, 10.0), w)]);
    assert!(off.len() == 1 && free.contains(off[0].at), "{off:?}");
    // nothing is covered when the whole pane is free
    set_cover(None);
    assert!(tags(pane, pane, under).is_empty());
}

#[test]
fn a_run_of_the_same_finished_step_is_one_line_and_a_failure_stands_alone() {
    let a = || {
        let mut s = Step::start("place_wall", 1);
        s.finish(true, None, 2);
        s
    };
    let mut bad = Step::start("place_wall", 3);
    bad.finish(false, Some("refused"), 4);
    let other = {
        let mut s = Step::start("place_door", 5);
        s.finish(true, None, 6);
        s
    };
    let run = [a(), a(), a(), bad, a(), other, Step::start("place_door", 7)];
    let refs: Vec<&Step> = run.iter().collect();
    assert_eq!(super::steps::grouped(&refs), vec![(0, 3), (3, 1), (4, 1), (5, 1), (6, 1)]);
    assert_eq!(super::steps::grouped(&[]), vec![]);
}

#[test]
fn a_tag_remembers_where_its_first_element_is() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let free = free_of(pane, Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0)));
    set_cover(Some(Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0))));
    let t = tags(pane, free, [(pos2(700.0, 300.0), [1.0, 2.0, 3.0]), (pos2(702.0, 302.0), [9.0, 9.0, 9.0])]);
    assert_eq!((t.len(), t[0].n, t[0].to), (1, 2, [1.0, 2.0, 3.0]));
}

#[test]
fn answers_walk_with_the_arrows_and_stop_at_the_ends() {
    assert_eq!(next_option(3, 0, true), 1);
    assert_eq!(next_option(3, 2, true), 2);
    assert_eq!(next_option(3, 1, false), 0);
    assert_eq!(next_option(3, 0, false), 0);
    assert_eq!(next_option(0, 0, true), 0);
}

#[test]
fn ctrl_j_opens_then_focuses_then_folds() {
    assert_eq!(ctrl_j(false, false, false), JKey::Open);
    assert_eq!(ctrl_j(false, true, true), JKey::Open);
    assert_eq!(ctrl_j(true, true, false), JKey::Expand);
    assert_eq!(ctrl_j(true, false, false), JKey::FocusInput);
    assert_eq!(ctrl_j(true, false, true), JKey::Collapse);
}

#[test]
fn esc_closes_the_menu_then_the_preview_then_stops_then_leaves_and_never_clears_or_folds() {
    use Esc::*;
    assert_eq!(esc_step(true, true, true, true), CloseMenu);
    assert_eq!(esc_step(false, true, true, true), ClosePreview);
    assert_eq!(esc_step(false, false, true, true), Stop);
    assert_eq!(esc_step(false, false, false, true), Blur);
    assert_eq!(esc_step(false, false, false, false), Nothing);
    // the card stays open and the draft stays: Esc only ever changes focus or stops a turn
    let mut st = PanelUi::default();
    st.card.prefs = CardPrefs::fresh();
    st.input = "keep me".into();
    let mode = st.card.prefs.mode;
    let _ = esc_step(false, false, false, true);
    assert_eq!((st.input.as_str(), st.card.prefs.mode), ("keep me", mode));
}

#[test]
fn the_card_fill_is_solid_and_text_on_it_passes_aa_over_any_line() {
    use ddc_ui::theme::{contrast, over_rgba};
    for mode in [ddc_ui::Mode::Light, ddc_ui::Mode::Dark] {
        let th = ddc_ui::Theme::new(mode, ddc_ui::Density::Compact);
        let fill = solid_fill(&th);
        assert_eq!(fill.a(), 255);
        for fg in ["text.primary", "text.secondary", "error", "ai.accent"] {
            let r = contrast(over_rgba(th.c(fg), fill), fill);
            assert!(r >= 4.5, "{mode:?} {fg} on the solid fill: {r:.2}");
        }
    }
    // the translucent overlay over a white line was below AA in the dark theme
    let th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    let white = egui::Color32::WHITE;
    let thin = over_rgba(th.c("bg.overlay"), white);
    assert!(contrast(over_rgba(th.c("error"), thin), thin) < 4.5);
}

// ---- marker clicks stay off the drawing -----------------------------------------------------

/// One press and release at `at` over a drawing of the given kind with one tag at (300, 300).
/// Returns (clicks the drawing saw, the point the tag asked for).
fn press_over_tag(at: egui::Pos2, in_central_panel: bool) -> (u32, Option<[f32; 3]>) {
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let _ = ctx.run(Default::default(), |_| {});
    let clicks = Cell::new(0u32);
    let tag = Tag { at: pos2(300.0, 300.0), dir: vec2(1.0, 0.0), n: 1, to: [1.0, 2.0, 3.0], rest: vec![] };
    let draw = |ctx: &egui::Context| {
        let canvas = |ui: &mut egui::Ui| {
            let r = ui.allocate_rect(ui.max_rect(), egui::Sense::click_and_drag());
            if r.clicked() {
                clicks.set(clicks.get() + 1);
            }
        };
        if in_central_panel {
            egui::CentralPanel::default().show(ctx, canvas);
        } else {
            egui::Area::new(egui::Id::new("test.viewport"))
                .order(egui::Order::Background)
                .fixed_pos(pos2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_clip_rect(screen);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(screen), canvas)
                });
        }
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("test.tags")));
        paint_tags(&p, std::slice::from_ref(&tag), egui::Color32::RED, egui::Color32::WHITE);
    };
    let btn = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = take_goto();
    step_frames(&ctx, screen, vec![], 0.0, draw);
    step_frames(&ctx, screen, vec![egui::Event::PointerMoved(at)], 0.1, draw);
    step_frames(&ctx, screen, vec![btn(true)], 0.2, draw);
    step_frames(&ctx, screen, vec![btn(false)], 0.3, draw);
    step_frames(&ctx, screen, vec![], 0.4, draw);
    (clicks.get(), take_goto())
}

#[test]
fn a_click_on_a_marker_moves_the_camera_and_never_reaches_a_plan_like_canvas() {
    assert_eq!(press_over_tag(pos2(300.0, 300.0), true), (0, Some([1.0, 2.0, 3.0])));
    assert_eq!(press_over_tag(pos2(100.0, 100.0), true), (1, None));
}

#[test]
fn a_click_on_a_marker_moves_the_camera_and_never_reaches_a_viewport_like_canvas() {
    assert_eq!(press_over_tag(pos2(300.0, 300.0), false), (0, Some([1.0, 2.0, 3.0])));
    assert_eq!(press_over_tag(pos2(100.0, 100.0), false), (1, None));
}

// ---- Ctrl+J and Esc through real input ------------------------------------------------------

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// A key pressed and let go: without the release egui calls the next press a held key.
fn press(k: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    let up = egui::Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers };
    vec![key(k, modifiers), up]
}

fn font_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let _ = ctx.run(Default::default(), |_| {});
    ctx
}

/// One frame of the whole window, so the shortcut table, the card and the views all run.
fn window_frame(ctx: &egui::Context, a: &mut crate::shell::EditorApp, t: &mut f64, events: Vec<egui::Event>, m: egui::Modifiers) -> egui::FullOutput {
    window_frame_at(720.0, ctx, a, t, events, m)
}

fn window_frame_at(
    h: f32,
    ctx: &egui::Context,
    a: &mut crate::shell::EditorApp,
    t: &mut f64,
    events: Vec<egui::Event>,
    m: egui::Modifiers,
) -> egui::FullOutput {
    *t += 0.1;
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, h))),
        events,
        modifiers: m,
        time: Some(*t),
        ..Default::default()
    };
    ctx.run(raw, |c| a.ui(c, None))
}

/// A model that says nothing until it is let go.
struct Held(std::sync::Arc<ddc_ai::fake::ScriptedProvider>, std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl ddc_ai::Provider for Held {
    fn stream(
        &self,
        req: &ddc_ai::ChatRequest<'_>,
        sink: &mut dyn FnMut(ddc_ai::StreamEvent) -> ddc_ai::Flow,
    ) -> Result<(), ddc_ai::ProviderError> {
        // also let go when the test ends early
        let _ = self.1.lock().unwrap().recv_timeout(std::time::Duration::from_secs(60));
        self.0.stream(req, sink)
    }
    fn list_models(&self) -> Result<Vec<String>, ddc_ai::ProviderError> {
        self.0.list_models()
    }
}

#[test]
fn ctrl_j_in_the_window_focuses_then_folds_then_reopens_with_the_text_and_the_turn_kept() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    let cmd = egui::Modifiers::COMMAND;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| st.profiles = vec![ddc_ai::fake::profile()]);
    let ctrl_j = |ctx: &egui::Context, a: &mut crate::shell::EditorApp, t: &mut f64| {
        window_frame(ctx, a, t, press(egui::Key::J, cmd), cmd);
        for _ in 0..3 {
            window_frame(ctx, a, t, vec![], none);
        }
    };
    // until the input has the keyboard: open, then focus
    for _ in 0..3 {
        if super::with(|st| st.card.floating() && st.open && st.composer_focused && !st.card.folded_now) {
            break;
        }
        ctrl_j(&ctx, &mut a, &mut t);
    }
    assert!(super::with(|st| st.composer_focused && !st.card.folded_now), "the card is open with the input focused");
    assert_eq!(ctx.memory(|m| m.focused()), Some(super::chat::composer_id()));
    assert!(holds_focus(&ctx), "Ctrl+J passes from the input");
    window_frame(&ctx, &mut a, &mut t, vec![egui::Event::Text("an unsent draft".into())], none);
    window_frame(&ctx, &mut a, &mut t, vec![], none);
    assert_eq!(super::with(|st| st.input.clone()), "an unsent draft");
    // a real turn whose reply waits until the end of the test
    let (reply, gate) = std::sync::mpsc::channel();
    let script = ddc_ai::fake::ScriptedProvider::new(vec![vec![ddc_ai::fake::Script::Text("the whole reply".into())]]);
    let held = std::sync::Arc::new(Held(script, std::sync::Mutex::new(gate)));
    super::demo::start(&mut a, "fold", "go", held, ddc_ai::Mode::ReadOnly, true).unwrap();
    let busy = || crate::ai::with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()));
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    assert!(busy(), "the turn runs");
    assert!(super::with(|st| st.composer_focused), "the input kept the keyboard");
    // from the input: fold
    ctrl_j(&ctx, &mut a, &mut t);
    assert_eq!(super::with(|st| st.card.prefs.mode), Mode::Collapsed);
    assert!(cover().is_none(), "a folded card covers nothing");
    assert!(busy(), "folding leaves the turn running");
    // and open again, input focused, nothing lost
    ctrl_j(&ctx, &mut a, &mut t);
    super::with(|st| {
        assert_eq!(st.card.prefs.mode, Mode::Card);
        assert_eq!(st.input, "an unsent draft");
    });
    assert!(cover().is_some());
    assert!(busy(), "the running turn goes on");
    reply.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while busy() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    window_frame(&ctx, &mut a, &mut t, vec![], none);
    super::with(|st| {
        assert!(st.log.iter().any(|e| matches!(e, Entry::Assistant(s) if s.contains("the whole reply"))), "the reply arrives");
        assert_eq!(st.input, "an unsent draft");
    });
}

#[test]
fn with_no_connection_ctrl_j_still_opens_and_folds_the_card() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    let cmd = egui::Modifiers::COMMAND;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles.clear();
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
        // left over from an input that is no longer drawn
        st.composer_focused = true;
    });
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        assert!(!st.active_ready(), "no connection in this test");
        assert!(!st.composer_focused, "an input that is not drawn has no focus");
    });
    for want in [Mode::Collapsed, Mode::Card, Mode::Collapsed] {
        window_frame(&ctx, &mut a, &mut t, press(egui::Key::J, cmd), cmd);
        for _ in 0..3 {
            window_frame(&ctx, &mut a, &mut t, vec![], none);
        }
        assert_eq!(super::with(|st| st.card.prefs.mode), want);
    }
}

#[test]
fn the_card_and_its_button_stay_below_the_view_tabs() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
        // as tall as it gets, at the top
        st.card.prefs.place.bottom = false;
        st.card.prefs.place.dy = 0.0;
    });
    for _ in 0..6 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    let pane = a.plan.drawn_rect().expect("the plan is drawn");
    let card = cover().expect("the card is open");
    assert!(card.top() >= pane.top() - 0.5, "card {card:?} under the tabs of {pane:?}");
    // folded: the button alone lifts the chips it stands on
    super::with(|st| {
        st.card.prefs = CardPrefs::fresh();
        st.card.prefs.mode = Mode::Collapsed;
        st.card.prefs.place.bottom = true;
    });
    for _ in 0..6 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    assert!(cover().is_none());
    assert!(hud_lift(a.plan.drawn_rect().unwrap()) > 0.0, "the scale bar stands above the button");
}

#[test]
fn the_failure_mark_waits_until_the_turn_ends() {
    let mut p = Progress { segs: vec![Seg::Failed, Seg::Run], busy: true, ..Progress::default() };
    assert!(!folded_bad(&p, true));
    p.busy = false;
    assert!(folded_bad(&p, true));
    assert!(!folded_bad(&Progress::default(), false));
}

fn drawn(s: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
    match s {
        egui::Shape::Text(t) => {
            out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()), clip));
        }
        egui::Shape::Vec(v) => v.iter().for_each(|x| drawn(x, clip, out)),
        _ => {}
    }
}

#[test]
fn the_cost_stop_card_shows_its_title_and_numbers_whole() {
    // the shot's low floating panel is the case: at 640 the chat has room for less than the card
    for (lang, h) in [(ddc_ui::Lang::En, 900.0), (ddc_ui::Lang::De, 900.0), (ddc_ui::Lang::De, 640.0)] {
        let ctx = font_ctx();
        let mut a = crate::layout_contract::app_in(lang);
        let mut t = 0.0;
        let none = egui::Modifiers::NONE;
        for _ in 0..3 {
            window_frame_at(h, &ctx, &mut a, &mut t, vec![], none);
        }
        super::demo::seed(&mut a, "cost-stop").unwrap();
        // as soon as the shot takes it: the card is read from its first frames
        for _ in 0..3 {
            window_frame_at(h, &ctx, &mut a, &mut t, vec![], none);
        }
        let mut texts = vec![];
        for s in window_frame_at(h, &ctx, &mut a, &mut t, vec![], none).shapes {
            drawn(&s.shape, s.clip_rect, &mut texts);
        }
        let title = a.sh.cat.t("ai.cost_limit.stop_title");
        let (_, r, clip) = texts.iter().find(|(s, ..)| *s == title).unwrap_or_else(|| panic!("{lang:?} {h}: no stop card"));
        assert!(clip.contains_rect(*r), "{lang:?} {h}: the stop title is scrolled away {r:?} in {clip:?}");
        let stop = super::with(|st| st.cost_stop).expect("the question was held back");
        let want = super::cost_stop::stop_text(&a.sh.cat, &stop);
        let all: Vec<&String> = texts.iter().map(|x| &x.0).collect();
        let body = texts.iter().find(|(s, ..)| *s == want).unwrap_or_else(|| panic!("{lang:?} {h}: no {want:?} in {all:?}"));
        assert!(body.2.contains_rect(body.1), "{lang:?} {h}: the stop numbers are cut {:?} in {:?}", body.1, body.2);
    }
}

#[test]
fn an_empty_card_shows_all_its_examples_whole() {
    use ddc_ui::Lang::{De, En, Es};
    for lang in [En, De, Es] {
        examples_whole(lang);
    }
}

fn examples_whole(lang: ddc_ui::Lang) {
    let ctx = font_ctx();
    let mut a = crate::layout_contract::app_in(lang);
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
    });
    for _ in 0..12 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    let tall = cover().expect("the card is open").height();
    let mut texts = vec![];
    for s in window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none).shapes {
        drawn(&s.shape, s.clip_rect, &mut texts);
    }
    let boxes: Vec<_> = ["ai.start.ex1", "ai.start.ex2", "ai.suggest.check"]
        .iter()
        .map(|k| {
            let want = a.sh.cat.t(k);
            texts.iter().find(|(s, ..)| *s == want).unwrap_or_else(|| panic!("{k} is not drawn"))
        })
        .collect();
    for (s, r, clip) in boxes {
        // with the frame of the row around the text
        let row = r.expand2(vec2(0.0, super::kit::space::SM - 1.0));
        assert!(clip.contains_rect(row), "{lang:?} cut: {s} {row:?} in {clip:?}");
    }
    for _ in 0..12 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    assert!((cover().unwrap().height() - tall).abs() < 1.0, "the height settles");
}

/// The card has no height for a row of levels: the level stands beside the composer's buttons,
/// under the examples, and its menu holds the others.
#[test]
fn the_card_keeps_the_ask_level_beside_the_composer() {
    use crate::ai::ask_level::AskLevel;
    let ctx = font_ctx();
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
    });
    for _ in 0..12 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    let mut texts = vec![];
    for s in window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none).shapes {
        drawn(&s.shape, s.clip_rect, &mut texts);
    }
    let find = |k: &str| {
        let want = a.sh.cat.t(k);
        texts.iter().find(|(s, ..)| *s == want).map(|(_, r, clip)| (*r, *clip))
    };
    let level = super::with(|st| st.ask_user);
    let (at, clip) = find(level.label_key()).expect("the level is drawn");
    assert!(clip.contains_rect(at), "the level is whole: {at:?} in {clip:?}");
    for other in AskLevel::ALL.into_iter().filter(|l| *l != level) {
        assert!(find(other.label_key()).is_none(), "{other:?} waits in the menu, not in a row");
    }
    let (ex, _) = find("ai.suggest.check").expect("the last example is drawn");
    assert!(at.top() > ex.bottom(), "the level is on the composer's line: {at:?} under {ex:?}");
}

#[test]
fn the_jump_pill_shows_over_a_talk_and_never_over_an_open_question() {
    for question in [false, true] {
        let mut p = Pane::new();
        for i in 0..40 {
            p.st.log.push(Entry::User(format!("message {i}")));
            p.st.log.push(Entry::Assistant(format!("answer {i}")));
        }
        if question {
            let ask = "Which one?\n```choices\n? How detailed?\n- Simple\n- Detailed\n```";
            p.st.log.push(Entry::Assistant(ask.into()));
        }
        assert_eq!(super::asks::waiting(&p.st.log).len(), usize::from(question));
        p.settle();
        let at = pos2(200.0, 200.0);
        for _ in 0..8 {
            let _ = p.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, 200.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        p.settle();
        let jump = ddc_ui::Catalog::new(ddc_ui::Lang::En).t("ai.card.jump");
        assert_eq!(p.drawn.iter().any(|t| t.0 == jump), !question, "question open: {question}");
    }
}

#[test]
fn another_tab_of_the_card_has_no_focused_input() {
    for tab in [1, 2] {
        let mut p = Pane::new();
        p.settle();
        p.st.focus_input = true;
        p.settle();
        assert!(p.st.composer_focused, "the input has the keyboard");
        p.st.tab = tab;
        p.settle();
        assert!(!p.st.composer_focused, "tab {tab} draws no input");
    }
}

fn ready_line() -> Line {
    let button = |label: &str| LineButton { label: label.into(), tip: format!("{label} on hover") };
    Line {
        tone: ddc_ui::widgets::Tone::Warning,
        text: "Ready for ERP: 12 of 14".into(),
        buttons: vec![button("Show the 2"), button("Let the AI fill them")],
    }
}

#[test]
fn a_line_of_another_panel_stands_in_the_card_only_while_it_is_offered() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    let run = |a: &mut crate::shell::EditorApp, t: &mut f64, offer: bool, events: Vec<egui::Event>| {
        if offer {
            offer_line("test", ready_line());
            offer_line("later", Line { text: "second".into(), ..ready_line() });
        }
        window_frame(&ctx, a, t, events, none)
    };
    let settle = |a: &mut crate::shell::EditorApp, t: &mut f64, offer: bool| {
        (0..12).for_each(|_| drop(run(a, t, offer, vec![])));
        let mut texts = vec![];
        run(a, t, offer, vec![]).shapes.iter().for_each(|s| drawn(&s.shape, s.clip_rect, &mut texts));
        (texts, cover().expect("the card is open").height())
    };
    (0..3).for_each(|_| drop(run(&mut a, &mut t, false, vec![])));
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
        st.card.prefs.place.w = MIN_W;
        st.log.push(Entry::User("a short talk".into()));
    });
    let has = |texts: &[(String, Rect, Rect)], want: &str| texts.iter().any(|(s, r, c)| s == want && c.contains_rect(*r));
    let (texts, low) = settle(&mut a, &mut t, false);
    assert!(!has(&texts, "Ready for ERP: 12 of 14"));
    let (texts, tall) = settle(&mut a, &mut t, true);
    for want in ["Ready for ERP: 12 of 14", "Show the 2", "Let the AI fill them"] {
        assert!(has(&texts, want), "{want} whole at the least width: {texts:?}");
    }
    assert!(!has(&texts, "second"), "the first offer of a frame wins");
    assert!(tall > low, "its height is the card's: {low} then {tall}");
    // a press reaches its owner, once
    let at = texts.iter().find(|t| t.0 == "Let the AI fill them").unwrap().1.center();
    let btn = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: none,
    };
    for e in [egui::Event::PointerMoved(at), btn(true), btn(false)] {
        run(&mut a, &mut t, true, vec![e]);
    }
    assert_eq!(line_pressed("later"), None);
    assert_eq!(line_pressed("test"), Some(1));
    assert_eq!(line_pressed("test"), None);
    let (texts, again) = settle(&mut a, &mut t, false);
    assert!(!has(&texts, "Ready for ERP: 12 of 14"), "no offer, no line");
    assert!((again - low).abs() < 1.0, "and no room: {low} then {again}");
}

#[test]
fn tab_reaches_the_lines_buttons_before_the_input() {
    let mut p = Pane::new();
    p.st.card.line = Some(("test", ready_line()));
    p.settle();
    let mut order: Vec<Rect> = vec![];
    let mut input = None;
    for _ in 0..24 {
        let _ = p.frame(press(egui::Key::Tab, egui::Modifiers::NONE));
        let _ = p.frame(vec![]);
        let Some(r) = p.ctx.memory(|m| m.focused()).and_then(|id| p.ctx.read_response(id)) else {
            continue;
        };
        if p.ctx.memory(|m| m.focused()) == Some(super::chat::composer_id()) {
            input.get_or_insert(order.len());
            break;
        }
        order.push(r.rect);
    }
    let at = |label: &str| {
        let text = p.drawn.iter().find(|t| t.0 == label).expect("the button is drawn").1;
        // the button itself, not the window of this test around it
        order.iter().position(|r| r.height() < 60.0 && r.contains(text.center())).unwrap_or_else(|| panic!("{label} is not reached: {order:?}"))
    };
    let (show, fill) = (at("Show the 2"), at("Let the AI fill them"));
    assert!(show < fill && input.is_some_and(|i| fill < i), "{show} {fill} {input:?}");
}

/// The panel alone in a card-mode window with real key and pointer events.
struct Pane {
    ctx: egui::Context,
    st: PanelUi,
    ed: crate::editor::Editor,
    t: f64,
    /// What the last frame wrote, and where.
    drawn: Vec<(String, Rect, Rect)>,
    /// An Esc the card left to the drawing.
    esc_left: bool,
    w: f32,
    h: f32,
    lang: ddc_ui::Lang,
}

impl Pane {
    fn new() -> Pane {
        let mut st = PanelUi::default();
        st.card.prefs = CardPrefs::fresh();
        // with no connection there is no input to type in
        st.profiles = vec![ddc_ai::fake::profile()];
        Pane { ctx: font_ctx(), st, ed: crate::editor::Editor::new_in_memory().unwrap(), t: 0.0, drawn: vec![], esc_left: false, w: 400.0, h: 600.0, lang: ddc_ui::Lang::En }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<super::Action> {
        self.t += 0.1;
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(self.lang);
        let (w, h) = (self.w, self.h);
        let (mut acts, mut hot, mut icons) = (vec![], None, ddc_ui::icons::IconCache::default());
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))),
            events,
            time: Some(self.t),
            ..Default::default()
        };
        let mut esc_left = false;
        let (st, ed) = (&mut self.st, &self.ed);
        let out = self.ctx.run(raw, |ctx| {
            let _ = th.clone().apply(ctx);
            let cx = super::Cx { th: &th, cat: &cat, ed, view3d: false, palette_open: false };
            st.card.in_card = true;
            super::tests_states::host(ctx, "ai.card.test", vec2(w, h), |ui| {
                super::chat::panel(ui, st, &cx, &mut icons, &super::Facts::default(), &mut acts, &mut hot);
            });
            st.card.in_card = false;
            esc_left = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        });
        self.esc_left = esc_left;
        let mut texts = vec![];
        out.shapes.iter().for_each(|s| drawn(&s.shape, s.clip_rect, &mut texts));
        self.drawn = texts;
        acts
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let _ = self.frame(vec![]);
        }
    }
}

#[test]
fn esc_in_the_card_hands_focus_back_and_keeps_the_text_and_the_card() {
    let mut p = Pane::new();
    p.settle();
    p.st.input = "keep me".into();
    p.st.focus_input = true;
    p.settle();
    assert_eq!(p.ctx.memory(|m| m.focused()), Some(super::chat::composer_id()), "the input has the keyboard");
    // Esc in the text field: it lets go, the text stays
    let acts = p.frame(press(egui::Key::Escape, egui::Modifiers::NONE));
    let esc_left = p.esc_left;
    p.settle();
    assert!(!esc_left, "the drawing does not get this Esc");
    assert!(acts.iter().all(|a| !matches!(a, super::Action::Cancel)));
    assert_eq!(p.st.input, "keep me");
    assert!(p.ctx.memory(|m| m.focused()).is_none(), "the input let go");
    // Tab to a button of the card: not a text field
    let mut found = false;
    for _ in 0..16 {
        let _ = p.frame(press(egui::Key::Tab, egui::Modifiers::NONE));
        if p.ctx.memory(|m| m.focused()).is_some_and(|id| id != super::chat::composer_id()) {
            found = true;
            break;
        }
    }
    assert!(found, "Tab reaches a button of the card");
    p.settle();
    let acts = p.frame(press(egui::Key::Escape, egui::Modifiers::NONE));
    let esc_left = p.esc_left;
    p.settle();
    assert!(p.ctx.memory(|m| m.focused()).is_none(), "focus went back to the drawing");
    assert!(acts.iter().all(|a| !matches!(a, super::Action::Cancel | super::Action::ClosePanel)));
    assert!(!esc_left, "nor this one");
    assert_eq!(p.st.input, "keep me", "Esc never clears the text");
    assert_eq!(p.st.card.prefs.mode, Mode::Card, "Esc never folds the card");
}

#[test]
fn the_card_is_at_least_280_high_and_the_stop_pill_lifts_the_chips() {
    assert_eq!(MIN_H, 280.0);
    let free = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    set_pill(None);
    assert_eq!(hud_lift(free), 0.0);
    set_pill(Some(Rect::from_min_size(pos2(20.0, 540.0), vec2(300.0, 36.0))));
    assert_eq!(hud_lift(free), 50.0);
    set_pill(Some(Rect::from_min_size(pos2(20.0, 300.0), vec2(300.0, 36.0))));
    assert_eq!(hud_lift(free), 0.0);
    set_pill(None);
}

#[test]
fn an_element_in_another_strip_beside_the_card_gets_no_tag() {
    // bottom-right card; the free part is the strip to the left, the element is above the card
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0));
    let card = Rect::from_min_size(pos2(612.0, 300.0), vec2(376.0, 388.0));
    let free = free_of(pane, card);
    assert_eq!(free.right(), card.left() - GAP);
    let above = pos2(800.0, 100.0);
    assert!(!free.contains(above) && !card.contains(above));
    set_cover(Some(card));
    assert!(tags(pane, free, [(above, [0.0; 3])]).is_empty());
    assert_eq!(tags(pane, free, [(pos2(800.0, 500.0), [0.0; 3])]).len(), 1);
    set_cover(None);
}

#[test]
fn free_strips_count_only_from_160_by_160() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 400.0));
    // left strip 159 wide, nothing else big enough: all of the pane
    let card = Rect::from_min_size(pos2(159.0 + GAP, 0.0), vec2(500.0, 400.0));
    assert_eq!(free_of(pane, card), pane);
    // left strip exactly 160 wide counts
    let card = Rect::from_min_size(pos2(160.0 + GAP, 0.0), vec2(500.0, 400.0));
    assert_eq!(free_of(pane, card), Rect::from_min_max(pane.min, pos2(160.0, 400.0)));
    // 160 wide but 159 high does not
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 159.0));
    let card = Rect::from_min_size(pos2(160.0 + GAP, 0.0), vec2(500.0, 159.0));
    assert_eq!(free_of(pane, card), pane);
}

// ---- marker clicks on the real views --------------------------------------------------------

/// The whole window with one selected wall under the card, its tag clicked. Checks that the wall
/// ends in the middle of the free part, and that neither the selection nor the zoom changed.
fn click_the_tag_of_a_selected_wall(in_3d: bool) {
    use crate::editor::Sel;
    use ddc_render::glam::Vec3;
    let ctx = font_ctx();
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(4.0, 0.0))]);
    let mut a = crate::shell::EditorApp::new(ed, None, "test".into());
    a.view3d = in_3d;
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    let run = |a: &mut crate::shell::EditorApp, t: &mut f64, n: usize| {
        for _ in 0..n {
            window_frame(&ctx, a, t, vec![], none);
        }
    };
    run(&mut a, &mut t, 4);
    for _ in 0..3 {
        if super::with(|st| st.card.floating() && st.open && !st.card.folded_now) {
            break;
        }
        window_frame(&ctx, &mut a, &mut t, press(egui::Key::J, egui::Modifiers::COMMAND), egui::Modifiers::COMMAND);
        run(&mut a, &mut t, 4);
    }
    let wall = Sel::Wall(a.ed.walls[0].id);
    a.ed.selection = vec![wall];
    // a new selection may frame itself: let it finish before the camera is set
    run(&mut a, &mut t, 20);
    let card = cover().expect("the card is open over the view");
    let pane = if in_3d { a.view.frame_rect() } else { a.plan.drawn_rect() }.expect("the view is drawn");
    let mid = ddc_geom::v2(2.0, 0.0);
    let box3 = |a: &crate::shell::EditorApp| crate::view_cmds::selection_box(a).map(|b| (b.min + b.max) * 0.5);
    let at = |a: &crate::shell::EditorApp| {
        if in_3d {
            a.view.screen_of(box3(a).expect("the wall is in the scene")).expect("in front of the camera")
        } else {
            a.plan.screen_of(mid).unwrap()
        }
    };
    if in_3d {
        for _ in 0..4 {
            let d = card.center() - at(&a);
            a.view.camera.pan(d.x, d.y, pane.height());
            run(&mut a, &mut t, 1);
        }
    } else {
        let d = card.center() - pane.center();
        a.plan.center = ddc_geom::v2(mid.x - f64::from(d.x) / a.plan.scale, mid.y + f64::from(d.y) / a.plan.scale);
    }
    run(&mut a, &mut t, 3);
    assert!(card.contains(at(&a)), "the wall is under the card: {:?} in {card:?}", at(&a));
    let view = TagView { pane, in_3d, selected: true };
    let tag = ctx.memory(|m| m.area_rect(tag_id(Some(view), 0))).expect("the covered wall has a tag").center();
    let free = free_part(pane);
    assert!(free.contains(tag) && !card.contains(tag), "{tag:?}");
    let zoom = |a: &crate::shell::EditorApp| if in_3d { f64::from(a.view.camera.distance) } else { a.plan.scale };
    let before = zoom(&a);
    let eye: Vec3 = a.view.camera.target;
    let btn = |pressed| egui::Event::PointerButton { pos: tag, button: egui::PointerButton::Primary, pressed, modifiers: none };
    window_frame(&ctx, &mut a, &mut t, vec![egui::Event::PointerMoved(tag)], none);
    window_frame(&ctx, &mut a, &mut t, vec![btn(true)], none);
    window_frame(&ctx, &mut a, &mut t, vec![btn(false)], none);
    run(&mut a, &mut t, 20);
    assert_eq!(a.ed.selection, vec![wall], "the click did not reach the drawing");
    let got = at(&a);
    let want = free.center();
    assert!((got - want).length() < 4.0, "the wall is at {got:?}, the middle of the free part is {want:?}");
    assert!((zoom(&a) - before).abs() < 1e-3 * before.max(1.0), "no zoom: {before} -> {}", zoom(&a));
    if in_3d {
        assert!((a.view.camera.target - eye).length() > 0.01, "the 3D camera moved");
    } else {
        assert_eq!(a.view.camera.target, eye, "the 3D camera stays when the plan's tag is clicked");
    }
}

#[test]
fn a_tag_click_on_the_real_plan_brings_the_wall_into_the_free_part() {
    click_the_tag_of_a_selected_wall(false);
}

#[test]
fn a_tag_click_on_the_real_3d_view_brings_the_wall_into_the_free_part() {
    click_the_tag_of_a_selected_wall(true);
}

#[test]
fn with_no_strip_big_enough_a_covered_element_gets_a_tag_at_the_card_edge() {
    // 150 points left of the card, less elsewhere: the whole pane counts as free
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(540.0, 420.0));
    let card = Rect::from_min_size(pos2(152.0, 12.0), vec2(376.0, 396.0));
    let free = free_of(pane, card);
    assert_eq!(free, pane);
    set_cover(Some(card));
    let t = tags(pane, free, [(pos2(200.0, 200.0), [0.0; 3])]);
    set_cover(None);
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(pane.contains(t[0].at) && !card.expand(TAG / 2.0).contains(t[0].at), "{t:?}");
    assert_eq!(t[0].dir, vec2(1.0, 0.0), "the arrow points at the card");
}

#[test]
fn the_plan_and_the_3d_view_never_share_a_tag() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(540.0, 420.0));
    let v = |in_3d, selected| Some(TagView { pane, in_3d, selected });
    let ids = [tag_id(v(false, false), 0), tag_id(v(true, false), 0), tag_id(v(false, true), 0), tag_id(v(true, true), 0)];
    for (i, a) in ids.iter().enumerate() {
        assert!(ids[i + 1..].iter().all(|b| a != b));
    }
}

#[test]
fn the_recent_commands_bar_keeps_clear_of_the_card_and_its_button() {
    let v = views(1280.0, 800.0);
    let left = Rect::from_min_max(pos2(v.left() + GAP, v.bottom() - 400.0), pos2(v.left() + GAP + DEFAULT_W, v.bottom() - GAP));
    set_pill(None);
    set_cover(Some(left));
    let r = recent_area(v);
    assert!(!r.intersects(left) && v.contains_rect(r), "open card at the left: {r:?}");
    set_cover(None);
    assert_eq!(recent_area(v), v, "nothing on the views");
    let button = |x: f32| Rect::from_min_size(pos2(x, v.bottom() - GAP - 44.0), vec2(44.0, 44.0));
    set_pill(Some(button(v.left() + GAP)));
    assert!(recent_area(v).bottom() <= v.bottom() - 50.0, "button at the left");
    set_pill(Some(button(v.right() - GAP - 44.0)));
    assert_eq!(recent_area(v), v, "a button at the right leaves the bar where it was");
    set_pill(None);
}

#[test]
fn ctrl_j_passes_only_with_the_keyboard_in_the_assistant() {
    for (layer, want) in [("ddc.ai.card", true), ("ddc.ai.card.button", true), ("another.window", false)] {
        let ctx = font_ctx();
        let id = egui::Id::new("b");
        for _ in 0..3 {
            let _ = ctx.run(Default::default(), |c| {
                egui::Area::new(egui::Id::new(layer)).fixed_pos(pos2(10.0, 10.0)).show(c, |ui| {
                    ui.interact(Rect::from_min_size(pos2(10.0, 10.0), vec2(40.0, 20.0)), id, egui::Sense::click());
                    ui.memory_mut(|m| m.request_focus(id));
                });
            });
        }
        assert_eq!(holds_focus(&ctx), want, "{layer}");
    }
}

#[test]
fn a_card_opened_for_the_first_time_has_the_keyboard() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
        st.focus_input = true;
    });
    for _ in 0..4 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    assert!(cover().is_some(), "the card is open");
    assert_eq!(ctx.memory(|m| m.focused()), Some(super::chat::composer_id()), "the input has the keyboard");
}

#[test]
fn in_a_very_low_window_tab_brings_every_example_into_sight() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
        st.focus_input = true;
    });
    for _ in 0..12 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    let mut left: Vec<String> = ["ai.start.ex1", "ai.start.ex2", "ai.suggest.check"].iter().map(|k| a.sh.cat.t(k)).collect();
    assert_eq!(ctx.memory(|m| m.focused()), Some(super::chat::composer_id()), "Tab starts in the input");
    let mut way = vec![];
    for _ in 0..40 {
        window_frame(&ctx, &mut a, &mut t, press(egui::Key::Tab, none), none);
        for _ in 0..8 {
            window_frame(&ctx, &mut a, &mut t, vec![], none);
        }
        let Some(r) = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)) else {
            continue;
        };
        let mut texts = vec![];
        for s in window_frame(&ctx, &mut a, &mut t, vec![], none).shapes {
            drawn(&s.shape, s.clip_rect, &mut texts);
        }
        way.push(format!("{:?} {:?}", r.layer_id.id, r.rect));
        left.retain(|want| !texts.iter().any(|(s, at, clip)| s == want && r.rect.contains_rect(*at) && clip.contains_rect(*at)));
    }
    assert!(left.is_empty(), "never whole under the keyboard: {left:?}, card {:?}, {way:#?}", cover());
}

#[test]
fn no_element_is_left_out_however_many_there_are() {
    let pane = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
    let card = Rect::from_min_size(pos2(612.0, 200.0), vec2(376.0, 388.0));
    set_cover(Some(card));
    let spread = |i: usize| {
        let a = i as f32 * 0.37;
        (pos2(500.0 + 3000.0 * a.cos(), 300.0 + 3000.0 * a.sin()), [i as f32, 0.0, 0.0])
    };
    for free in [free_of(pane, card), pane] {
        let t = tags(pane, free, (0..5000).map(spread));
        let mut all: Vec<usize> =
            t.iter().flat_map(|t| std::iter::once(&t.to).chain(&t.rest)).map(|p| p[0] as usize).collect();
        all.sort_unstable();
        assert_eq!(all, (0..5000).collect::<Vec<_>>());
        assert!(t.iter().all(|t| t.n == 1 + t.rest.len()));
        assert!(t.iter().all(|t| !card.contains(t.at)), "a tag on the card");
    }
    set_cover(None);
}

#[test]
fn the_keyboard_opens_the_list_of_a_tag_and_reaches_its_last_element() {
    let ctx = font_ctx();
    let rest: Vec<[f32; 3]> = (1..40).map(|i| [i as f32, 0.0, 0.0]).collect();
    let tag = Tag { at: pos2(300.0, 300.0), dir: vec2(1.0, 0.0), n: 40, to: [0.0; 3], rest };
    let mut t = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        t += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0))),
            events,
            time: Some(t),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("test.tags")));
            paint_tags(&p, std::slice::from_ref(&tag), egui::Color32::RED, egui::Color32::WHITE);
        });
    };
    let none = egui::Modifiers::NONE;
    let _ = take_goto();
    frame(vec![]);
    frame(vec![]);
    // onto the tag, and open it
    for _ in 0..8 {
        frame(press(egui::Key::Tab, none));
        frame(vec![]);
        let on_tag = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| r.rect.contains(tag.at));
        if on_tag {
            break;
        }
    }
    frame(press(egui::Key::Enter, none));
    (0..3).for_each(|_| frame(vec![]));
    assert!(egui::Popup::is_any_open(&ctx), "Enter opens the list");
    assert_eq!(take_goto(), None, "a tag of many goes nowhere by itself");
    // down to the last row: each focused row scrolls into sight
    let mut rows = vec![];
    for _ in 0..80 {
        frame(press(egui::Key::Tab, none));
        (0..4).for_each(|_| frame(vec![]));
        let row = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).filter(|r| r.rect.height() == 24.0 && r.rect.width() > 100.0);
        if let Some(r) = row {
            if !rows.contains(&r.id) {
                rows.push(r.id);
            }
        }
        if rows.len() == 40 {
            break;
        }
    }
    assert_eq!(rows.len(), 40, "Tab reaches every row");
    frame(press(egui::Key::Enter, none));
    (0..3).for_each(|_| frame(vec![]));
    assert_eq!(take_goto(), Some([39.0, 0.0, 0.0]));
    assert!(!egui::Popup::is_any_open(&ctx), "the list closes");
}

#[test]
fn the_cards_surface_and_its_handles_are_no_tab_stops() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame(&ctx, &mut a, &mut t, vec![], none);
    }
    let card = egui::Id::new("ddc.ai.card");
    let button = egui::Id::new("ddc.ai.card.button");
    for (mode, unseen) in [
        (Mode::Card, vec![card.with("move"), card.with("head"), card.with("edge.w"), card.with("edge.h")]),
        (Mode::Collapsed, vec![button.with("move")]),
    ] {
        super::with(|st| {
            st.profiles = vec![ddc_ai::fake::profile()];
            st.open = true;
            st.card.prefs = CardPrefs { mode, ..CardPrefs::fresh() };
        });
        for _ in 0..12 {
            window_frame(&ctx, &mut a, &mut t, vec![], none);
        }
        let found: Vec<_> = unseen.iter().map(|id| ctx.read_response(*id).unwrap_or_else(|| panic!("{mode:?}: {id:?} is not there"))).collect();
        for r in &found {
            assert!(!r.sense.is_focusable(), "{mode:?}: Tab stops on the unseen {:?} {:?}", r.id, r.rect);
        }
        for r in &found {
            assert!(r.sense.senses_click(), "{mode:?}: {:?} keeps the pointer from the drawing", r.id);
        }
    }
}

#[test]
fn the_way_to_the_end_of_the_talk_never_lies_on_text() {
    use ddc_ui::Lang::{Ar, En};
    for (w, h, lang) in [(320.0, 600.0, En), (376.0, 600.0, En), (320.0, 600.0, Ar), (376.0, 600.0, Ar), (320.0, 340.0, En), (376.0, 340.0, Ar)] {
        let mut p = Pane::new();
        (p.w, p.h, p.lang) = (w, h, lang);
        for i in 0..40 {
            p.st.log.push(Entry::User(format!("message {i} with enough words to run over more than one line of a narrow card")));
            p.st.log.push(Entry::Assistant(format!("answer {i} with enough words to run over more than one line of a narrow card")));
        }
        p.settle();
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 37.0),
            modifiers: egui::Modifiers::NONE,
        };
        let label = ddc_ui::Catalog::new(lang).t("ai.card.jump");
        let label = ddc_ui::rtl::display(&label).into_owned();
        let mut shown = 0;
        // at many places of the talk: a gap between two lines would hide the fault
        for _ in 0..24 {
            let over = p.drawn.iter().map(|(_, at, clip)| at.intersect(*clip)).filter(|r| r.is_positive());
            let on = p.drawn.iter().filter(|t| t.0.contains("enough words")).map(|(_, at, clip)| at.intersect(*clip)).find(|r| r.is_positive());
            let on = on.unwrap_or_else(|| panic!("{w} {h} {lang:?}: no text of the talk in sight, {:?}", over.collect::<Vec<_>>()));
            let _ = p.frame(vec![egui::Event::PointerMoved(on.center()), wheel.clone()]);
            p.settle();
            let Some(pill) = p.drawn.iter().find(|t| t.0 == label) else { continue };
            shown += 1;
            assert!(pill.2.contains_rect(pill.1), "{w} {h} {lang:?}: the button is whole");
            let room = pill.1.expand2(vec2(6.0, 2.0));
            for (text, at, clip) in p.drawn.iter().filter(|t| t.0 != label) {
                let seen = at.intersect(*clip);
                assert!(!seen.is_positive() || !seen.intersects(room), "{w} {h} {lang:?}: over {text:?}");
            }
        }
        assert!(shown >= 8, "{w} {h} {lang:?}: the button stood {shown} times");
    }
}

/// Scrolls the talk up, with the pointer at `on`, until the row with the way back stands.
fn scroll_up(p: &mut Pane, on: egui::Pos2) {
    for _ in 0..12 {
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 60.0), modifiers: egui::Modifiers::NONE };
        let _ = p.frame(vec![egui::Event::PointerMoved(on), wheel]);
        p.settle();
    }
}

/// A place in the talk where `words` are in sight.
fn in_talk(p: &Pane, words: &str) -> egui::Pos2 {
    let on = p.drawn.iter().filter(|t| t.0.contains(words)).map(|(_, at, clip)| at.intersect(*clip)).find(|r| r.is_positive());
    on.expect("text of the talk in sight").center()
}

#[test]
fn the_way_to_the_end_takes_no_focus_from_the_talk() {
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let (jump, chip) = (cat.t("ai.card.jump"), cat.t("ai.next.sources"));
    let row = |p: &Pane| p.drawn.iter().any(|t| t.0 == jump);
    let mut p = Pane::new();
    for i in 0..12 {
        p.st.log.push(Entry::Assistant(format!("answer {i} with enough words to run over more than one line of a narrow card")));
    }
    p.settle();
    assert!(!row(&p), "at its end the talk needs no way to it");
    let mut on_chip = None;
    for _ in 0..150 {
        let _ = p.frame(press(egui::Key::Tab, egui::Modifiers::NONE));
        p.settle();
        let Some(id) = p.ctx.memory(|m| m.focused()) else { continue };
        let Some(r) = p.ctx.read_response(id) else { continue };
        if p.drawn.iter().any(|t| t.0 == chip && r.rect.contains_rect(t.1)) && r.rect.height() < 60.0 {
            on_chip = Some(id);
            break;
        }
    }
    let on_chip = on_chip.expect("Tab reaches the chip under the answer");
    let on = in_talk(&p, "enough words");
    scroll_up(&mut p, on);
    assert!(row(&p), "the talk is scrolled up");
    assert_eq!(p.ctx.memory(|m| m.focused()), Some(on_chip), "the keyboard stays where it was");
}

#[test]
fn an_empty_low_card_has_no_way_to_the_end() {
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let mut p = Pane::new();
    p.h = 340.0;
    for _ in 0..4 {
        p.settle();
    }
    assert!(p.drawn.iter().any(|t| t.0 == cat.t("ai.state.idle")), "the examples stand");
    let jump = cat.t("ai.card.jump");
    assert!(!p.drawn.iter().any(|t| t.0 == jump), "no way to the end of a talk that has not begun");
}

#[test]
fn the_number_of_new_messages_takes_its_plural() {
    use ddc_ui::Lang::{De, En, Es};
    for (lang, one, two) in [(En, "1 new", "2 new"), (De, "1 neu", "2 neu"), (Es, "1 nuevo", "2 nuevos")] {
        let mut p = Pane::new();
        p.lang = lang;
        for i in 0..40 {
            p.st.log.push(Entry::Assistant(format!("answer {i} with enough words to run over more than one line of a narrow card")));
        }
        p.settle();
        let on = in_talk(&p, "enough words");
        scroll_up(&mut p, on);
        for label in [one, two] {
            p.st.log.push(Entry::Assistant("one more".into()));
            p.settle();
            let texts: Vec<_> = p.drawn.iter().map(|t| t.0.as_str()).collect();
            assert!(texts.contains(&label), "{lang:?}: no {label:?} in {texts:?}");
        }
    }
}

fn applied((op_seq, stamp): (i64, i64)) -> super::receipt::Receipt {
    super::receipt::Receipt {
        op_seq,
        stamp,
        n: 5,
        cats: vec![("wall".into(), 4), ("slab".into(), 1)],
        ids: vec![("wall".into(), 1), ("slab".into(), 2)],
        undone: false,
        drafts: vec![],
        keep: vec![],
    }
}

/// `s` as a label draws it, whichever language another test has the process in.
fn as_drawn(s: &str) -> [String; 2] {
    [true, false].map(|base| ddc_ui::rtl::display_for(s, base).into_owned())
}

#[test]
fn an_arabic_receipt_is_shaped_in_every_line() {
    let mut p = Pane::new();
    p.lang = ddc_ui::Lang::Ar;
    p.st.log.push(Entry::Applied(applied((7, 7))));
    p.settle();
    let cat = ddc_ui::Catalog::new(p.lang);
    let list = as_drawn(&cat.t("ai.receipt.list"));
    let find = |p: &Pane, want: &[String; 2], what: &str| {
        let hit = p.drawn.iter().find(|t| want.contains(&t.0)).map(|t| t.1.center());
        hit.unwrap_or_else(|| panic!("no {what} {want:?} in {:?}", p.drawn.iter().map(|t| &t.0).collect::<Vec<_>>()))
    };
    find(&p, &as_drawn(&cat.plural("ai.receipt.title", 5)), "title");
    let at = find(&p, &list, "list heading");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let _ = p.frame(vec![egui::Event::PointerMoved(at), button(true)]);
    let _ = p.frame(vec![button(false)]);
    for _ in 0..6 {
        p.settle();
    }
    let row = format!("{} #1", super::ctx_chips::cat_name(&cat, "wall"));
    find(&p, &as_drawn(&row), "element");
}

#[test]
fn undo_of_the_last_change_stays_in_sight_in_a_low_card() {
    use ddc_ui::Lang::{Ar, De, En, Es};
    for (w, lang) in [(320.0, En), (376.0, En), (320.0, De), (320.0, Es), (320.0, Ar)] {
        let mut p = Pane::new();
        (p.w, p.h, p.lang) = (w, 340.0, lang);
        let name = "L9";
        let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.add_level(name, 3.0).map(|_| ())));
        p.ed.run_op(op).unwrap();
        let head = super::receipt::undo_head(&p.ed).expect("the change is the top of Undo");
        p.st.log.push(Entry::User("build".into()));
        p.st.log.push(Entry::Applied(applied(head)));
        for i in 0..30 {
            p.st.log.push(Entry::Assistant(format!("answer {i} with enough words to run over more than one line of a narrow card")));
        }
        for _ in 0..3 {
            p.settle();
        }
        let label = as_drawn(&ddc_ui::Catalog::new(lang).t("ai.receipt.undo"));
        let whole = |p: &Pane| p.drawn.iter().find(|t| label.contains(&t.0) && t.2.contains_rect(t.1)).map(|t| t.1.center());
        let at = whole(&p).unwrap_or_else(|| panic!("{w} {lang:?}: no Undo in sight"));
        // beside the way to the end too, and both whole
        // the talk ends right above the row, whatever of it is in sight there
        scroll_up(&mut p, at - vec2(0.0, 26.0));
        let jump = as_drawn(&ddc_ui::Catalog::new(lang).t("ai.card.jump"));
        assert!(p.drawn.iter().any(|t| jump.contains(&t.0) && t.2.contains_rect(t.1)), "{w} {lang:?}: no way to the end");
        assert!(whole(&p).is_some(), "{w} {lang:?}: no Undo beside the way to the end");
        let at = whole(&p).unwrap();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let _ = p.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        let acts = p.frame(vec![button(false)]);
        let seq = head.0;
        assert!(acts.iter().any(|a| matches!(a, super::Action::UndoApplied(s) if *s == seq)), "{w} {lang:?}: the click undoes");
        // the next task of the person takes the offer away
        p.st.log.push(Entry::User("next task".into()));
        p.settle();
        assert!(whole(&p).is_none(), "{w} {lang:?}: Undo of an older task still offered");
    }
}

#[test]
fn pop_up_messages_keep_off_the_open_card() {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    let none = egui::Modifiers::NONE;
    for _ in 0..3 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
    });
    for _ in 0..12 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    for text in ["The plan was applied. Ctrl+Z undoes it.", "Changes applied"] {
        a.sh.toasts.push(ddc_ui::notify::Level::Info, text, Some("Undo".into()));
    }
    for _ in 0..8 {
        window_frame_at(800.0, &ctx, &mut a, &mut t, vec![], none);
    }
    let card = cover().expect("the card is open");
    let shown = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.toasts"))).expect("the messages stand");
    assert!(shown.height() > 60.0, "both messages: {shown:?}");
    assert!(!shown.intersects(card), "messages {shown:?} lie on the card {card:?}");
}

fn new_app() -> (egui::Context, crate::shell::EditorApp, f64) {
    let ctx = font_ctx();
    let mut a = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
    let mut t = 0.0;
    (0..3).for_each(|_| drop(window_frame(&ctx, &mut a, &mut t, vec![], egui::Modifiers::NONE)));
    super::with(|st| {
        st.profiles = vec![ddc_ai::fake::profile()];
        st.open = true;
        st.card.prefs = CardPrefs::fresh();
    });
    (ctx, a, t)
}

fn says(log: &[Entry], words: &str) -> bool {
    log.iter().any(|e| matches!(e, Entry::User(t) if t == words))
}

#[test]
fn a_new_conversation_keeps_the_old_one_and_it_comes_back_after_a_reopen_too() {
    let (_ctx, mut a, _) = new_app();
    super::with(|st| {
        st.init(&mut a);
        st.watch_project(&a);
        st.log.push(Entry::User("the old talk".into()));
        st.run(&mut a, super::Action::Leave(super::Leave::New));
        assert!(st.log.is_empty() && st.leaving.is_none(), "nothing runs: nothing is asked");
        st.log.push(Entry::User("the new talk".into()));
        st.chat_dirty = true;
        st.save_chat(&a);
    });
    // another start of the app with the same project
    let mut st = PanelUi::default();
    st.watch_project(&a);
    assert!(says(&st.log, "the new talk") && !says(&st.log, "the old talk"));
    st.run(&mut a, super::Action::Leave(super::Leave::Previous));
    assert!(says(&st.log, "the old talk"), "the old talk is back");
    st.run(&mut a, super::Action::Leave(super::Leave::Previous));
    assert!(says(&st.log, "the new talk"), "and the new one is kept as well");
}

#[test]
fn leaving_a_running_answer_is_asked_first() {
    let (ctx, mut a, mut t) = new_app();
    let none = egui::Modifiers::NONE;
    let (_reply, gate) = std::sync::mpsc::channel();
    let script = ddc_ai::fake::ScriptedProvider::new(vec![vec![ddc_ai::fake::Script::Text("the reply".into())]]);
    let held = std::sync::Arc::new(Held(script, std::sync::Mutex::new(gate)));
    super::demo::start(&mut a, "leave", "go", held, ddc_ai::Mode::ReadOnly, true).unwrap();
    (0..3).for_each(|_| drop(window_frame(&ctx, &mut a, &mut t, vec![], none)));
    let busy = || crate::ai::with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()));
    assert!(busy());
    super::act(&mut a, super::Action::Leave(super::Leave::New));
    assert!(busy(), "the answer still runs");
    assert!(super::with(|st| !st.log.is_empty() && st.leaving.is_some()));
    let question = as_drawn(&a.sh.cat.t("ai.card.leave_yes"));
    let mut texts = vec![];
    for _ in 0..12 {
        texts.clear();
        window_frame(&ctx, &mut a, &mut t, vec![], none).shapes.iter().for_each(|s| drawn(&s.shape, s.clip_rect, &mut texts));
    }
    let shown = texts.iter().any(|x| question.contains(&x.0) && x.2.contains_rect(x.1));
    let state = super::with(|st| (st.open, st.card.folded_now, st.tab, st.leaving, st.modes.cur.is_some()));
    assert!(shown, "the question is drawn: {state:?} {:?} {texts:?}", cover());
    super::act(&mut a, super::Action::LeaveAnswer(false));
    assert!(busy() && super::with(|st| st.leaving.is_none()), "stayed");
    super::act(&mut a, super::Action::Leave(super::Leave::New));
    super::act(&mut a, super::Action::LeaveAnswer(true));
    assert!(!busy() && super::with(|st| st.log.is_empty() && st.past.len() == 1));
}

#[test]
fn the_arabic_question_before_leaving_starts_on_its_first_line() {
    let mut p = Pane::new();
    p.lang = ddc_ui::Lang::Ar;
    p.st.log.push(Entry::User("go".into()));
    p.st.leaving = Some(super::Leave::New);
    p.settle();
    let text = ddc_ui::Catalog::new(p.lang).t("ai.card.leave");
    let words: Vec<String> = text.split_whitespace().map(|w| ddc_ui::rtl::display_for(w, true).into_owned()).collect();
    let shown: Vec<&String> = p.drawn.iter().map(|t| &t.0).collect();
    let block = shown.iter().find(|t| t.contains(&words[0]) && t.contains(&words[1])).unwrap_or_else(|| panic!("no question in {shown:?}"));
    let lines: Vec<&str> = block.lines().collect();
    assert!(lines.len() > 1, "wrapped before it is turned: {block:?}");
    assert!(lines[0].contains(&words[0]), "the first word is on the first line: {lines:?}");
}

#[test]
fn the_assistant_opens_in_narrow_views_when_it_is_asked_for() {
    let (ctx, mut a, mut t) = new_app();
    let mut frame = |a: &mut crate::shell::EditorApp| {
        t += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(620.0, 720.0))),
            time: Some(t),
            ..Default::default()
        };
        drop(ctx.run(raw, |c| a.ui(c, None)));
    };
    (0..4).for_each(|_| frame(&mut a));
    assert!(super::with(|st| st.card.folded_now), "too narrow: folded by itself");
    super::open_panel(&mut a);
    (0..4).for_each(|_| frame(&mut a));
    assert!(super::with(|st| !st.card.folded_now), "asked for: open");
    assert!(cover().is_some());
}

#[test]
fn a_digit_meant_for_a_drawing_tool_answers_no_question() {
    let (ctx, mut a, mut t) = new_app();
    let none = egui::Modifiers::NONE;
    let reply = "Sure.\n\n```choices\n? How detailed?\n- Simple\n- Normal\n? Roof?\n- Gable\n```";
    super::with(|st| {
        st.log.push(Entry::User("a house".into()));
        st.log.push(Entry::Assistant(reply.into()));
    });
    (0..8).for_each(|_| drop(window_frame(&ctx, &mut a, &mut t, vec![], none)));
    let at = cover().expect("the card is open").center();
    let mut digit = |a: &mut crate::shell::EditorApp| {
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        window_frame(&ctx, a, &mut t, vec![egui::Event::PointerMoved(at)], none);
        window_frame(&ctx, a, &mut t, press(egui::Key::Num2, none), none);
        super::with(|st| st.asks.answers.first().cloned().unwrap_or_default())
    };
    a.run("arch.wall");
    assert!(a.ed.is_busy(), "the wall tool waits for a length");
    assert_eq!(digit(&mut a), "", "the digit is the tool's");
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    assert!(!a.ed.is_busy());
    assert_eq!(digit(&mut a), "Normal", "no tool: the digit answers");
}

// ---- M6, W6: beside the views, out of a tool's way ------------------------------------------

#[test]
fn the_dock_side_is_the_chosen_one_and_by_default_the_reading_end() {
    use egui::panel::Side;
    assert_eq!(dock_side(Dock::End, false), Side::Right);
    assert_eq!(dock_side(Dock::End, true), Side::Left);
    for rtl in [false, true] {
        assert_eq!(dock_side(Dock::Left, rtl), Side::Left);
        assert_eq!(dock_side(Dock::Right, rtl), Side::Right);
    }
    let mut c = CardUi::default();
    c.prefs = CardPrefs::fresh();
    c.apply(Cmd::Dock(Dock::Left), 0);
    assert_eq!((c.prefs.mode, c.prefs.dock), (Mode::Pinned, Dock::Left));
    assert_eq!(CardPrefs::parse("ai_dock_side=sideways\n").dock, Dock::End);
}

/// M6: docked left or right, the assistant stands beside the plan: no card over it, the
/// middle of the plan takes the clicks, and the panel ends where the plan begins (or the reverse).
#[test]
fn the_docked_panel_stands_beside_the_plan_on_the_chosen_side() {
    let (ctx, mut a, mut t) = new_app();
    let none = egui::Modifiers::NONE;
    let ai = egui::Id::new("ddc.panel.ai");
    for dock in [Dock::Left, Dock::Right] {
        super::with(|st| st.card.apply(Cmd::Dock(dock), st.log.len()));
        for _ in 0..6 {
            window_frame(&ctx, &mut a, &mut t, vec![], none);
        }
        let panel = egui::containers::panel::PanelState::load(&ctx, ai).expect("the docked panel is drawn").rect;
        let pane = a.plan.drawn_rect().expect("the plan is drawn");
        assert!(cover().is_none(), "{dock:?}: a card over the views");
        assert!(!panel.shrink(0.5).intersects(pane), "{dock:?}: panel {panel:?} over the plan {pane:?}");
        match dock {
            Dock::Left => assert!(panel.right() <= pane.left() + 0.5, "{dock:?}: {panel:?} not left of {pane:?}"),
            _ => assert!(panel.left() >= pane.right() - 0.5, "{dock:?}: {panel:?} not right of {pane:?}"),
        }
        let layer = ctx.layer_id_at(pane.center()).map(|l| l.id);
        assert_ne!(layer, Some(egui::Id::new("ddc.ai.card")), "{dock:?}: the card takes the plan's clicks");
    }
}

/// W6: a drawing tool that starts while the card is open folds it, so a click where the card
/// stood reaches the tool; the end of the tool brings it back; a card opened by hand stays.
#[test]
fn a_drawing_tool_folds_the_open_card_and_its_end_brings_it_back() {
    let (ctx, mut a, mut t) = new_app();
    let none = egui::Modifiers::NONE;
    let card_id = egui::Id::new("ddc.ai.card");
    let mut settle = |a: &mut crate::shell::EditorApp| {
        for _ in 0..6 {
            window_frame(&ctx, a, &mut t, vec![], none);
        }
    };
    settle(&mut a);
    let card = cover().expect("the card is open");
    let pane = a.plan.drawn_rect().expect("the plan is drawn");
    assert!(card.intersects(pane), "the card {card:?} stands over the plan {pane:?}");
    assert_eq!(ctx.layer_id_at(card.center()).map(|l| l.id), Some(card_id), "the card takes its own clicks");
    assert!(a.run("arch.wall"));
    settle(&mut a);
    assert!(cover().is_none(), "the wall tool started under an open card");
    assert_ne!(ctx.layer_id_at(card.center()).map(|l| l.id), Some(card_id), "a click there goes to the card");
    assert_eq!(super::with(|st| st.card.prefs.mode), Mode::Card, "not the person's own fold");
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    settle(&mut a);
    assert!(cover().is_some(), "the tool ended: the card is back");
    assert!(a.run("arch.wall"));
    settle(&mut a);
    super::with(|st| st.card.apply(Cmd::Expand, st.log.len()));
    settle(&mut a);
    assert!(cover().is_some(), "opened by hand during the tool: it stays");
}
