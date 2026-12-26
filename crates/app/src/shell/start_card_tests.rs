// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The start card over an empty plan and a drawing tool the user picks: whole frames, real events.
use super::EditorApp;
use crate::editor::Editor;
use ddc_ui::widgets::palette::Item;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect};

const SIZES: [(f32, f32); 3] = [(1024.0, 768.0), (1280.0, 800.0), (1920.0, 1080.0)];

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    size: egui::Vec2,
    t: f64,
    named: Vec<(String, Rect)>,
    /// The accessible words of the labels.
    words: Vec<String>,
    shapes: Vec<egui::Shape>,
}

impl Win {
    fn new(size: (f32, f32)) -> Self {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut w = Win { a, ctx, size: vec2(size.0, size.1), t: 0.0, named: vec![], words: vec![], shapes: vec![] };
        w.idle();
        assert!(w.a.plan.welcome, "{size:?}: the card is drawn on an empty plan");
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let out = self.ctx.run(input, |c| a.ui(c, None));
        self.shapes = out.shapes.into_iter().map(|c| c.shape).collect();
        if let Some(u) = out.platform_output.accesskit_update {
            let named = u.nodes.iter().filter_map(|(_, n)| {
                if !matches!(n.role(), egui::accesskit::Role::Button | egui::accesskit::Role::Link) {
                    return None;
                }
                let b = n.bounds()?;
                let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                Some((n.label()?.to_string(), r))
            });
            self.named = named.collect();
            let labels = u.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Label);
            self.words = labels.filter_map(|(_, n)| n.value().or(n.label()).map(String::from)).collect();
        }
    }

    fn idle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, at: Pos2) {
        let b = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![b(true)]);
        self.frame(vec![b(false)]);
        self.idle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, text: Option<&str>) {
        let e = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
        let mut ev = vec![e(true)];
        ev.extend(text.map(|t| Event::Text(t.into())));
        ev.push(e(false));
        self.frame(ev);
        self.frame(vec![]);
    }

    fn find(&self, label: &str) -> Option<Rect> {
        self.named.iter().find(|(l, _)| l == label || l.starts_with(&format!("{label} ("))).map(|(_, r)| *r)
    }

    /// The wall tool is on, but nobody picked it.
    fn armed(&mut self) {
        self.a.ed.set_mode(crate::wall_tool::Mode::Polyline);
        self.idle();
        assert_eq!(self.a.active_command(), Some("arch.wall"), "{:?}", self.size);
        assert!(self.a.plan.welcome, "{:?}: the card stays", self.size);
    }

    /// The centres of every place `text` is painted.
    fn painted(&self, text: &str) -> Vec<Pos2> {
        fn walk(s: &egui::Shape, text: &str) -> Option<Rect> {
            match s {
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, text)),
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
                _ => None,
            }
        }
        self.shapes.iter().filter_map(|s| walk(s, text)).map(|r| r.center()).collect()
    }

    /// The centre of a text painted inside the start card.
    fn on_card_text(&self, text: &str) -> Option<Pos2> {
        let card = self.card();
        // Arabic is painted shaped and in visual order
        let shown = ddc_ui::rtl::display_for(text, self.a.sh.cat.lang.is_rtl());
        self.painted(&shown).into_iter().find(|c| card.contains(*c))
    }

    /// Clicks the card drawn by itself over `area`; returns the commands it asked for.
    fn click_card_alone(&mut self, at: Pos2, area: Rect) -> Vec<String> {
        let mut fired = vec![];
        let b = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [vec![], vec![Event::PointerMoved(at)], vec![b(true)], vec![b(false)], vec![]] {
            self.t += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let a = &mut self.a;
            let _ = self.ctx.run(input, |c| a.welcome(c, area, &mut fired));
        }
        fired
    }

    fn card(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(egui::Id::new("ddc.welcome"))).expect("the card was drawn")
    }

    /// The lower edge of the card: inside it, on none of its buttons.
    fn on_card(&self) -> Pos2 {
        let card = self.card();
        pos2(card.center().x, card.bottom() - 6.0)
    }

    fn assert_draws(&mut self, how: &str) {
        let size = self.size;
        assert_eq!(self.a.active_command(), Some("arch.wall"), "{size:?} {how}: the wall tool is on");
        assert!(!self.a.plan.welcome, "{size:?} {how}: the card hides");
        let at = self.on_card();
        self.click(at);
        assert!(!self.a.ed.chain().is_empty(), "{size:?} {how}: the click at {at:?} starts a wall");
        assert!(!self.a.welcome_closed, "{size:?} {how}: the card only waits");
    }
}

#[test]
fn the_first_run_chooser_counts_with_no_plan_drawn() {
    let mut w = Win::new(SIZES[1]);
    w.a.force_chooser = true;
    w.a.view3d = true;
    w.idle();
    assert!(w.a.plan.welcome, "the chooser is up over a 3D view alone");
    w.a.force_chooser = false;
    w.idle();
    assert!(!w.a.plan.welcome, "neither the chooser nor the card is up");
}

#[test]
fn a_click_on_the_card_is_not_a_click_on_the_plan() {
    for size in SIZES {
        let mut w = Win::new(size);
        w.armed();
        let at = w.on_card();
        w.click(at);
        assert!(w.a.plan.welcome && w.a.ed.chain().is_empty(), "{size:?}: no tool was picked");
    }
}

#[test]
fn a_wall_tool_picked_by_command_hides_the_card() {
    for size in SIZES {
        let mut w = Win::new(size);
        // the tool is already on: picking it again counts
        w.armed();
        assert!(w.a.run("arch.wall"));
        w.idle();
        w.assert_draws("command");
    }
}

#[test]
fn a_wall_tool_picked_by_key_hides_the_card() {
    for size in SIZES {
        let mut w = Win::new(size);
        w.key(Key::W, Modifiers::NONE, Some("w"));
        w.key(Key::A, Modifiers::NONE, Some("a"));
        w.idle();
        w.assert_draws("key");
    }
}

#[test]
fn a_wall_tool_picked_in_the_search_hides_the_card() {
    for size in SIZES {
        let mut w = Win::new(size);
        w.key(Key::K, Modifiers { ctrl: true, command: true, ..Modifiers::NONE }, None);
        w.idle();
        let name = w.a.sh.cat.t("cmd.arch.wall");
        w.frame(vec![Event::Text(name)]);
        w.idle();
        // family types may stand above the command: go down to its row
        let rows = w.a.sh.palette.items(&w.a.sh.reg, &w.a.sh.cat);
        println!("{size:?} {rows:?} {:?}", w.a.sh.palette.extras);
        let row = rows.iter().position(|i| *i == Item::Cmd("arch.wall".into())).expect("the wall row");
        for _ in 0..row {
            w.key(Key::ArrowDown, Modifiers::NONE, None);
        }
        w.key(Key::Enter, Modifiers::NONE, None);
        w.idle();
        w.assert_draws("search");
    }
}

#[test]
fn a_wall_tool_picked_with_the_pointer_hides_the_card() {
    for size in SIZES {
        let mut w = Win::new(size);
        let wall = w.a.sh.cat.t("cmd.arch.wall");
        // by command id; a folded panel reports its drop-down, whose menu then lists the tool
        let panel = w.a.sh.cat.t(&format!("rgroup.{}", ddc_ui::widgets::ribbon::group_of("arch.wall")));
        let r = ddc_ui::widgets::ribbon::button_rect(&w.ctx, "arch.wall")
            .or_else(|| w.find(&panel))
            .unwrap_or_else(|| panic!("{size:?}: no wall button in {:?}", w.named));
        w.click(r.center());
        if w.a.active_command() != Some("arch.wall") {
            let r = w.find(&wall).unwrap_or_else(|| panic!("{size:?}: no {wall} in {:?}", w.named));
            w.click(r.center());
        }
        w.assert_draws("toolbar or menu");
    }
}

#[test]
fn the_draw_wall_button_of_the_empty_panel_hides_the_card() {
    // at 1024 wide the properties panel is folded away: the card is the way in there
    for size in [SIZES[1], SIZES[2]] {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ar] {
            let mut w = Win::new(size);
            w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
            w.idle();
            // the panel speaks the thread's language, which a test never turns right to left
            let label = crate::tr("empty.props.action", &[]);
            let r = w.find(&label).unwrap_or_else(|| panic!("{size:?} {lang:?}: no {label} in {:?}", w.named));
            // whole above the status bar: a half-hidden button is not clicked
            assert!(r.bottom() < size.1 - 30.0, "{size:?} {lang:?}: {r:?} is below the panel");
            w.click(r.center());
            assert_eq!(w.a.active_command(), Some("arch.wall"), "{size:?} {lang:?}: clicked {r:?}, on {:?}", w.ctx.layer_id_at(r.center()));
            w.assert_draws("draw wall button");
        }
    }
}

#[test]
fn the_view_rows_stand_below_the_start_button_only_on_an_empty_model() {
    let mut w = Win::new((1920.0, 1400.0));
    let row = crate::tr("view_props.scale", &[]);
    // the button's rect and the height of the view's scale row in the same panel
    let order = |w: &Win, key: &str| {
        let label = w.a.sh.cat.t(key);
        let button = w.find(&label).unwrap_or_else(|| panic!("no {label} in {:?}", w.named));
        let found = w.painted(&row);
        let at = found.iter().find(|p| (p.x - button.center().x).abs() < 250.0 && p.y < w.size.y - 30.0);
        (button, at.unwrap_or_else(|| panic!("no {row} by {button:?}: {found:?}")).y)
    };
    let (button, scale) = order(&w, "empty.props.action");
    assert!(scale > button.bottom(), "empty model: the row at {scale} is above {button:?}");
    let ed = &mut w.a.ed;
    let wall = ddc_model::WallSpec {
        a: (0.0, 0.0),
        b: (4.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    ed.model.add_walls(&[wall]).unwrap();
    ed.reload().unwrap();
    w.idle();
    let (button, scale) = order(&w, "empty.props_model.action");
    assert!(scale < button.top(), "with a wall: the row at {scale} is below {button:?}");
}

#[test]
fn the_start_card_reads_from_the_right_in_arabic() {
    for (lang, rtl) in [(ddc_ui::Lang::En, false), (ddc_ui::Lang::Ar, true)] {
        let mut w = Win::new((1280.0, 800.0));
        w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
        w.idle();
        let x = |key: &str| {
            let text = w.a.sh.cat.t(key);
            w.on_card_text(&text).unwrap_or_else(|| panic!("{lang:?}: no {text:?} on the card")).x
        };
        let order = [x("start.new"), x("start.open"), x("welcome.import")];
        assert!(order.windows(2).all(|p| (p[0] > p[1]) == rtl), "{lang:?} tiles: {order:?}");
        let links = (x("welcome.tutorial"), x("welcome.wall"));
        assert_eq!(links.0 > links.1, rtl, "{lang:?} links: {links:?}");
        let title = w.on_card_text(crate::brand::PRODUCT).expect("the title").x;
        assert_eq!(title > w.card().center().x, rtl, "{lang:?}: title at {title}");
    }
}

#[test]
fn the_card_links_and_lines_are_named_by_the_words_as_written() {
    for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ar, ddc_ui::Lang::He] {
        let mut w = Win::new((1280.0, 800.0));
        w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
        w.idle();
        for key in ["welcome.tutorial", "welcome.wall"] {
            let plain = w.a.sh.cat.t(key);
            assert!(w.named.iter().any(|(n, _)| *n == plain), "{lang:?}: no {plain:?} in {:?}", w.named);
        }
        for key in ["welcome.lead", "welcome.recent", "welcome.recent_empty"] {
            let plain = w.a.sh.cat.t(key);
            assert!(w.words.contains(&plain), "{lang:?}: no {plain:?} in {:?}", w.words);
        }
    }
}

#[test]
fn the_search_hint_is_never_clipped_at_1024() {
    let mut w = Win::new((1024.0, 768.0));
    w.idle();
    let full = w.a.sh.cat.t("app.search");
    let starts = full.split(' ').next().unwrap_or_default().to_string();
    let found = w.shapes.iter().find_map(|s| match s {
        egui::Shape::Text(t) if t.galley.text().starts_with(&starts) && t.pos.y < 40.0 => {
            Some(t.galley.text().to_string())
        }
        _ => None,
    });
    let found = found.expect("the hint is painted");
    assert!(found == full || found.ends_with('\u{2026}'), "cut inside: {found:?}");
    let kept = found.trim_end_matches('\u{2026}');
    assert!(found == full || full[kept.len()..].starts_with(' '), "cut inside a word: {found:?}");
}

/// Every button of the start card is on top in the real window and takes its click.
#[test]
fn every_button_of_the_start_card_is_on_top_and_clickable() {
    let card = egui::Id::new("ddc.welcome");
    let keys = ["start.new", "start.open", "welcome.import", "welcome.tutorial", "welcome.wall", "Short.ifc"];
    for size in SIZES {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ar] {
            for key in keys {
                let mut w = Win::new(size);
                w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
                w.a.prefs.recent = vec![["p", "Short.ifc"].join(std::path::MAIN_SEPARATOR_STR)];
                w.idle();
                // the last one is a recent file row, named by its file
                let text = if key.ends_with(".ifc") { key.to_string() } else { w.a.sh.cat.t(key) };
                let at = w.on_card_text(&text).unwrap_or_else(|| panic!("{size:?} {lang:?}: no {text:?} on the card"));
                let top = w.ctx.layer_id_at(at).map(|l| l.id);
                assert_eq!(top, Some(card), "{size:?} {lang:?} {key}: covered at {at:?}");
                // the card's own frame, with what it asks to run: no file dialog opens here
                let area = crate::view_cmds::shown_rects().0.expect("the plan was drawn");
                let fired = w.click_card_alone(at, area);
                assert!(w.a.welcome_closed && fired.len() == 1, "{size:?} {lang:?} {key}: {at:?} fired {fired:?}");
            }
        }
    }
}

/// Longer words make the view rows taller: the button must still stand inside the panel.
#[test]
fn the_draw_wall_button_is_above_the_fold_in_longer_languages() {
    for lang in [ddc_ui::Lang::De, ddc_ui::Lang::Ru] {
        let mut w = Win::new((1280.0, 800.0));
        w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
        crate::with_test_locale(lang, || w.idle());
        let label = w.a.sh.cat.t("empty.props.action");
        let r = w.find(&label).unwrap_or_else(|| panic!("{lang:?}: no {label} in {:?}", w.named));
        let panel = egui::containers::panel::PanelState::load(&w.ctx, egui::Id::new("ddc-props")).expect("the dock").rect;
        assert!(r.bottom() <= panel.bottom(), "{lang:?}: {r:?} is below {panel:?}");
    }
}

#[test]
fn the_card_comes_back_when_the_picked_tool_is_left() {
    for size in SIZES {
        let mut w = Win::new(size);
        assert!(w.a.run("arch.wall"));
        w.idle();
        assert!(!w.a.plan.welcome, "{size:?}: hidden");
        w.key(Key::Escape, Modifiers::NONE, None);
        w.idle();
        assert_ne!(w.a.active_command(), Some("arch.wall"), "{size:?}: Esc leaves the tool");
        assert!(w.a.plan.welcome && !w.a.welcome_closed, "{size:?}: the card is back");
    }
}

/// A caption of two lines must not make the card cover more of the plan.
#[test]
fn the_card_is_no_taller_in_any_language() {
    let mut tall = vec![];
    for size in [SIZES[0], SIZES[1]] {
        let mut w = Win::new(size);
        for &lang in ddc_ui::Lang::ALL {
            w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
            w.idle();
            let h = w.card().height();
            if h > 336.0 {
                tall.push((size, lang, h));
            }
        }
    }
    assert!(tall.is_empty(), "{tall:?}");
}

/// The hint box that stands while the card is hidden: every line stays inside it.
#[test]
fn the_hint_box_holds_its_lines_in_every_language() {
    use egui::Shape;
    for size in SIZES {
        let mut w = Win::new(size);
        assert!(w.a.run("arch.wall"));
        let mut drawn = std::collections::BTreeSet::new();
        for &lang in ddc_ui::Lang::ALL {
            w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
            crate::with_test_locale(lang, || w.idle());
            // the box is the frame painted right before its title and five lines
            let found = w.shapes.windows(7).find_map(|s| match &s[0] {
                Shape::Rect(r) if r.rect.width() > 400.0 && s[1..].iter().all(|x| matches!(x, Shape::Text(_))) => {
                    Some((r.rect, &s[1..]))
                }
                _ => None,
            });
            let (card, lines) = found.unwrap_or_else(|| panic!("{size:?} {lang:?}: no hint box"));
            for s in lines {
                if let Shape::Text(t) = s {
                    let r = t.visual_bounding_rect();
                    drawn.insert(t.galley.text().to_string());
                    assert!(card.shrink(8.0).contains_rect(r), "{size:?} {lang:?}: {:?} {r:?} {card:?}", t.galley.text());
                }
            }
        }
        // every language was really drawn, not English again and again
        assert!(drawn.len() > 6 * 30, "{size:?}: {} texts drawn", drawn.len());
    }
}
