// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The first-start screen and the four ways of working: whole frames, real pointer and key events.
use super::work_style::{Style, COMMANDS, KEYS};
use super::EditorApp;
use crate::editor::Editor;
use crate::prefs::Prefs;
use ddc_ui::Lang;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    size: egui::Vec2,
    t: f64,
    named: Vec<(String, Rect)>,
    shapes: Vec<egui::Shape>,
}

fn temp_prefs(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ddc-wstyle-{name}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("prefs.txt");
    let _ = std::fs::remove_file(&p);
    p
}

impl Win {
    /// A first start: a settings file that does not exist yet.
    fn new(name: &str, size: (f32, f32), lang: Lang) -> Self {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
        a.prefs.path = Some(temp_prefs(name));
        a.prefs.onboarded = false;
        a.prefs.first_run_done = false;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut w = Win { a, ctx, size: vec2(size.0, size.1), t: 0.0, named: vec![], shapes: vec![] };
        w.idle();
        assert!(w.a.chrome.onboard.style_first, "{name}: the first start asks for the way of working");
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
                if n.role() != egui::accesskit::Role::Button {
                    return None;
                }
                let b = n.bounds()?;
                let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                Some((n.label()?.to_string(), r))
            });
            self.named = named.collect();
        }
    }

    fn idle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, at: Pos2) {
        let b = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![b(true)]);
        self.frame(vec![b(false)]);
        self.idle();
    }

    fn key(&mut self, key: Key) {
        let e = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![e(true), e(false)]);
        self.idle();
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.into())]);
        self.idle();
    }

    fn button(&self, key: &str) -> Rect {
        let label = self.a.sh.cat.t(key);
        self.named
            .iter()
            .find(|(l, _)| *l == label || l.starts_with(&format!("{label} (")))
            .unwrap_or_else(|| panic!("no button {label:?} among {:?}", self.named.iter().map(|n| &n.0).collect::<Vec<_>>()))
            .1
    }

    fn press(&mut self, key: &str) {
        let r = self.button(key);
        self.click(r.center());
    }
}

/// What a style sets, as plain values: the sizes of the panels follow the window, not the style.
type Shape = (bool, bool, super::fold::RibbonMode, bool, bool, crate::nav_scheme::Scheme, bool);

fn shape(b: &super::work_style::Bundle) -> Shape {
    let l = &b.layout;
    (l.browser_open, l.props_open, l.ribbon, l.ribbon_small, l.ai_panel_open, b.nav, b.tips)
}

fn name_key(s: Style) -> &'static str {
    match s {
        Style::Ai => "wstyle.ai.send",
        Style::Bim => "wstyle.bim",
        Style::Simple3d => "wstyle.simple3d",
        Style::Draft2d => "wstyle.draft2d",
    }
}

#[test]
fn each_style_by_one_click_gives_exactly_its_bundle() {
    for s in Style::ALL {
        let mut w = Win::new(s.key(), (1024.0, 700.0), Lang::En);
        w.press(name_key(s));
        let a = &w.a;
        assert_eq!(a.work_style(), Some(s), "{s:?}");
        assert_eq!(shape(&a.style_now()), shape(&s.bundle()), "{s:?}: the bundle");
        assert!(a.prefs.onboarded && !a.chrome.onboard.open && !a.chrome.onboard.style_first, "{s:?}: the first start is over");
        let back = Prefs::load_from(a.prefs.path.clone());
        assert_eq!(back.work_style, s.key(), "{s:?}: kept for the next start");
        assert_eq!(back.ui_mode, "ribbon", "{s:?}: nothing floats over the canvas");
    }
}

#[test]
fn the_bundles_differ_where_the_styles_do() {
    let b: Vec<_> = Style::ALL.iter().map(|s| s.bundle()).collect();
    assert!(b[0].chat && !b[1].chat && !b[2].chat && !b[3].chat, "only the AI style docks the chat");
    assert!(b[0].layout.ai_panel_open && !b[1].layout.ai_panel_open);
    assert!(b[1].layout.browser_open && b[1].layout.props_open, "BIM by hand: tree and properties");
    assert!(!b[2].layout.browser_open && !b[2].layout.props_open, "simple 3D: a large view");
    assert_eq!(b[2].nav, crate::nav_scheme::Scheme::Game);
    assert_eq!(b[1].nav, crate::nav_scheme::Scheme::Pro);
    for (i, x) in b.iter().enumerate() {
        assert_eq!(super::work_style::Bundle::parse(&x.text()).as_ref(), Some(x), "{i}: text round trip");
    }
}

#[test]
fn the_digit_keys_choose_and_enter_on_a_focused_card_chooses() {
    for (k, s) in [(Key::Num2, Style::Bim), (Key::Num3, Style::Simple3d), (Key::Num4, Style::Draft2d)] {
        let mut w = Win::new(s.key(), (1024.0, 700.0), Lang::En);
        // the field has the keyboard on entry: Down leaves it for the first card
        w.key(Key::ArrowDown);
        w.key(k);
        assert_eq!(w.a.work_style(), Some(s), "{k:?}");
    }
    let mut w = Win::new("arrows", (1024.0, 700.0), Lang::En);
    w.key(Key::ArrowDown);
    w.key(Key::ArrowRight);
    w.key(Key::Enter);
    assert_eq!(w.a.work_style(), Some(Style::Simple3d), "Down, Right, Enter: the second small card");
}

#[test]
fn skip_and_escape_choose_the_default() {
    let mut w = Win::new("skip", (1024.0, 700.0), Lang::En);
    w.press("wstyle.skip");
    assert_eq!(w.a.work_style(), Some(Style::DEFAULT));
    assert!(w.a.prefs.onboarded);
    let mut w = Win::new("esc", (1024.0, 700.0), Lang::En);
    w.key(Key::Escape);
    assert_eq!(w.a.work_style(), Some(Style::Bim));
    assert!(w.a.prefs.onboarded && !w.a.chrome.onboard.open);
}

#[test]
fn a_typed_description_reaches_the_assistant_and_survives_a_missing_connection() {
    let mut w = Win::new("prompt", (1024.0, 700.0), Lang::En);
    let line = "A two-storey house, 10 by 8 m";
    w.type_text(line);
    assert_eq!(w.a.chrome.onboard.pick.prompt, line, "typed into the field");
    // no connection: one line says so, one button connects
    let none = w.a.sh.cat.t("wstyle.ai.none");
    assert!(w.shapes_text().iter().any(|t| t.contains(&none)), "the missing connection is said");
    let connect = "wstyle.ai.connect";
    let _ = w.button(connect);
    w.key(Key::Enter);
    assert_eq!(w.a.work_style(), Some(Style::Ai));
    assert_eq!(crate::ai::ui::start_ai::last_request().as_deref(), Some(line), "the request is in the chat");
    assert!(crate::ai::ui::start_ai::waiting(), "and waits for a connection");
}

#[test]
fn a_chip_fills_the_field_and_sends_nothing() {
    let mut w = Win::new("chip", (1024.0, 700.0), Lang::En);
    let chip = w.a.sh.cat.t("wstyle.ai.chip1");
    w.press("wstyle.ai.chip1");
    assert_eq!(w.a.chrome.onboard.pick.prompt, chip);
    assert!(w.a.chrome.onboard.style_first && w.a.work_style().is_none(), "still asking");
}

#[test]
fn switching_live_keeps_the_project_the_undo_and_the_own_changes() {
    let mut w = Win::new("live", (1024.0, 700.0), Lang::En);
    w.press("wstyle.bim");
    w.a.ed.add_level("L2", 3.0).expect("a level");
    let (rev, depth) = (w.a.ed.revision, w.a.ed.undo_depth());
    assert!(depth > 0);
    // an own change in the BIM style: the properties are closed
    w.a.prefs.props_open = false;
    assert!(w.a.run("ui.style.simple3d"));
    w.idle();
    assert_eq!(w.a.work_style(), Some(Style::Simple3d));
    assert_eq!((w.a.ed.revision, w.a.ed.undo_depth()), (rev, depth), "the project and its undo are untouched");
    assert_eq!(shape(&w.a.style_now()), shape(&Style::Simple3d.bundle()));
    assert!(w.a.run("ui.style.ai"));
    w.idle();
    assert!(w.a.prefs.ai_panel_open, "the assistant docked");
    assert!(w.a.run("ui.style.bim"));
    w.idle();
    assert!(!w.a.prefs.props_open, "the own change of the style came back");
    assert!(w.a.run("ui.style.reset"));
    w.idle();
    assert_eq!(shape(&w.a.style_now()), shape(&Style::Bim.bundle()), "reset brings the bundle back");
    assert!(!w.a.prefs.work_saved.contains_key("bim"));
    assert_eq!((w.a.ed.revision, w.a.ed.undo_depth()), (rev, depth));
    w.a.ed.undo();
    assert_eq!(w.a.ed.undo_depth(), depth - 1, "undo still works");
    let back = Prefs::parse(&w.a.prefs.text());
    assert_eq!(back.work_style, "bim");
    assert!(back.work_saved.contains_key("ai") && back.work_saved.contains_key("simple3d"));
}

#[test]
fn old_prefs_are_not_asked_and_not_changed() {
    let mut old = Prefs::default();
    old.onboarded = true;
    old.first_run_done = true;
    old.look = "night".into();
    old.props_open = false;
    let text = old.text();
    assert!(!text.contains("work."), "no new line for a file that never chose a style");
    let parsed = Prefs::parse(&text);
    assert!(parsed.work_style.is_empty() && parsed.work_saved.is_empty());
    assert_eq!(parsed.text(), text, "read and written back unchanged");
    let mut w = Win::new("old", (1024.0, 700.0), Lang::En);
    w.a.chrome.onboard.open = false;
    w.a.chrome.onboard.style_first = false;
    w.a.prefs = Prefs { path: w.a.prefs.path.clone(), ..parsed };
    w.idle();
    assert!(!w.a.chrome.onboard.open && !w.a.chrome.onboard.style_first, "not asked again");
    assert!(w.a.work_style().is_none());
    assert!(!w.a.prefs.props_open && w.a.prefs.look == "night", "nothing of theirs changed");
    // the first switch keeps what they had
    assert!(w.a.run("ui.style.ai"));
    assert!(w.a.prefs.work_saved.contains_key(super::work_style::OWN));
}

#[test]
fn the_screen_fits_a_small_window_in_german_and_arabic() {
    for lang in [Lang::En, Lang::De, Lang::Ar, Lang::Es, Lang::Ja] {
        let mut w = Win::new("fit", (1024.0, 700.0), lang);
        w.idle();
        let screen = Rect::from_min_size(Pos2::ZERO, w.size);
        let mut texts = 0;
        for s in &w.shapes {
            visit(s, &mut |t: &egui::epaint::TextShape| {
                if t.galley.text().is_empty() {
                    return; // draws nothing and has no bounds
                }
                texts += 1;
                assert!(!t.galley.elided, "{lang:?}: a cut text {:?}", t.galley.text());
                let r = t.visual_bounding_rect();
                assert!(screen.expand(1.0).contains_rect(r), "{lang:?}: {:?} leaves the window: {r:?}", t.galley.text());
            });
        }
        assert!(texts > 8, "{lang:?}: the screen was drawn");
        for (_, key, _) in [("", "wstyle.bim", ""), ("", "wstyle.simple3d", ""), ("", "wstyle.draft2d", "")] {
            let r = w.button(key);
            assert!(screen.contains_rect(r), "{lang:?}: {key} is on screen: {r:?}");
        }
    }
}

fn visit(s: &egui::Shape, f: &mut dyn FnMut(&egui::epaint::TextShape)) {
    match s {
        egui::Shape::Text(t) => f(t),
        egui::Shape::Vec(v) => v.iter().for_each(|x| visit(x, f)),
        _ => {}
    }
}

impl Win {
    fn shapes_text(&self) -> Vec<String> {
        let mut out = vec![];
        for s in &self.shapes {
            visit(s, &mut |t| out.push(t.galley.text().to_string()));
        }
        out
    }
}

#[test]
fn every_text_of_the_screen_exists_in_the_languages_of_this_change() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let c = ddc_ui::i18n::Catalog::new(lang);
        for k in KEYS {
            assert_ne!(c.t(k), *k, "{lang:?}: {k}");
        }
        for id in COMMANDS {
            assert_ne!(c.t(&format!("cmd.{id}")), format!("cmd.{id}"), "{lang:?}: {id}");
        }
    }
}

fn text_rect(w: &Win, text: &str) -> Option<Rect> {
    let mut out = None;
    for s in &w.shapes {
        visit(s, &mut |t| {
            if t.galley.text() == text {
                out = Some(t.galley.rect.translate(t.pos.to_vec2()));
            }
        });
    }
    out
}

fn bar_item(w: &Win, salt: &str) -> Option<Rect> {
    w.ctx.read_response(egui::Id::new(("ddc.sb", salt))).map(|r| r.rect).filter(|r| r.width() > 4.0)
}

#[test]
fn the_status_bar_switches_the_way_with_the_pointer() {
    let mut w = Win::new("bar", (1024.0, 700.0), Lang::En);
    w.press("wstyle.bim");
    w.a.ed.add_level("L2", 3.0).expect("a level");
    // the edit changes the save label beside the switch: read its place after that
    w.idle();
    let chip = bar_item(&w, "way").expect("the switch is on the status bar at 1024x700");
    assert!(Rect::from_min_size(Pos2::ZERO, w.size).contains_rect(chip), "{chip:?}");
    let depth = w.a.ed.undo_depth();
    w.click(chip.center());
    let ai = w.a.sh.cat.t("wstyle.ai");
    let row = text_rect(&w, &ai).expect("the menu lists the four ways");
    w.click(row.center());
    assert_eq!(w.a.work_style(), Some(Style::Ai));
    assert!(w.a.prefs.ai_panel_open, "the assistant docked");
    assert_eq!(w.a.ed.undo_depth(), depth, "the project and its undo are kept");
}

#[test]
fn a_closed_assistant_has_a_visible_button_in_the_three_other_styles() {
    for s in [Style::Bim, Style::Simple3d, Style::Draft2d] {
        let mut w = Win::new(s.key(), (1024.0, 700.0), Lang::En);
        w.press(name_key(s));
        assert!(!w.a.prefs.ai_panel_open, "{s:?}: the chat is closed");
        let b = bar_item(&w, "chat").unwrap_or_else(|| panic!("{s:?}: no button for the assistant"));
        assert!(Rect::from_min_size(Pos2::ZERO, w.size).contains_rect(b), "{s:?}: {b:?}");
        w.click(b.center());
        assert!(w.a.prefs.ai_panel_open, "{s:?}: one click opens it");
    }
}

#[test]
fn my_setup_comes_back_and_each_way_keeps_its_changes() {
    let mut w = Win::new("own", (1024.0, 700.0), Lang::En);
    w.a.chrome.onboard.open = false;
    w.a.chrome.onboard.style_first = false;
    w.a.prefs.onboarded = true;
    // a setup of their own: no project tree, the narrow rail
    w.a.prefs.browser_open = false;
    w.a.prefs.ui_mode = "rail".into();
    w.idle();
    let mine = w.a.style_now();
    assert!(w.a.run("ui.style.ai"));
    w.idle();
    assert!(w.a.prefs.ai_panel_open && w.a.prefs.ui_mode == "ribbon");
    assert!(w.a.run("ui.style.own"));
    w.idle();
    assert!(w.a.work_style().is_none());
    assert_eq!(shape(&w.a.style_now()), shape(&mine));
    assert_eq!(w.a.prefs.ui_mode, "rail");
    // a change made in it is still there after a round through another way
    w.a.prefs.props_open = false;
    assert!(w.a.run("ui.style.bim"));
    w.idle();
    assert!(w.a.run("ui.style.own"));
    w.idle();
    assert!(!w.a.prefs.props_open && !w.a.prefs.browser_open);
    let back = Prefs::parse(&w.a.prefs.text());
    assert!(back.work_style.is_empty() && back.work_saved.contains_key("own"));
}

#[test]
fn my_setup_keeps_the_layout_of_every_mode() {
    use super::mode_layout::{Layout, WorkMode};
    let mut w = Win::new("modes", (1440.0, 900.0), Lang::En);
    w.a.chrome.onboard.open = false;
    w.a.chrome.onboard.style_first = false;
    w.a.prefs.onboarded = true;
    w.idle();
    let base = Layout::capture(&w.a.prefs);
    let three = [(WorkMode::Model, 300.0), (WorkMode::Drawings, 340.0), (WorkMode::Data, 380.0)];
    for (m, width) in three {
        w.a.prefs.mode_layouts.modes.insert(m, Layout { props_width: width, ..base.clone() });
    }
    w.a.prefs.props_width = 300.0;
    w.idle();
    assert!(w.a.run("ui.style.ai"));
    w.idle();
    assert!(w.a.run("ui.style.own"));
    w.idle();
    for (m, width) in three {
        assert_eq!(w.a.prefs.mode_layouts.modes.get(&m).map(|l| l.props_width), Some(width), "{m:?}");
    }
}

#[test]
fn my_setup_puts_an_open_assistant_back_where_it_was() {
    use crate::ai::ui::{chat_place, ChatDock};
    for left in [false, true] {
        let mut w = Win::new(if left { "chat-left" } else { "chat-float" }, (1440.0, 900.0), Lang::En);
        w.a.chrome.onboard.open = false;
        w.a.chrome.onboard.style_first = false;
        w.a.prefs.onboarded = true;
        w.a.prefs.ai_panel_open = true;
        w.idle();
        if left {
            w.a.set_chat_dock(ChatDock::Left);
            w.idle();
        }
        let mine = chat_place();
        assert!(w.a.run("ui.style.ai"));
        w.idle();
        assert_ne!(chat_place(), mine, "the way of working pins it at its own side");
        assert!(w.a.run("ui.style.own"));
        w.idle();
        assert!(w.a.prefs.ai_panel_open);
        assert_eq!(chat_place(), mine);
    }
}

#[test]
fn a_first_start_keeps_no_setup_of_its_own() {
    let mut w = Win::new("none", (1024.0, 700.0), Lang::En);
    w.press("wstyle.bim");
    assert!(!w.a.prefs.work_saved.contains_key("own"));
}

/// No way of working changes the icon style: the Solid icons a new person starts with stay.
#[test]
fn a_way_of_working_keeps_the_solid_icons() {
    let mut w = Win::new("icons", (1024.0, 700.0), Lang::En);
    w.a.chrome.onboard.open = false;
    w.a.chrome.onboard.style_first = false;
    assert_eq!(w.a.prefs.icon_set, "solid");
    for s in Style::ALL {
        w.a.run(&format!("ui.style.{}", s.key()));
        w.idle();
        assert_eq!(w.a.prefs.icon_set, "solid", "{s:?}");
    }
}
