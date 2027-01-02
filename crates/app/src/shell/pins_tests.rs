// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A pinned row of a real wall in the whole window: pinned by a click, edited with its section
//! closed, taken back by one undo; the same for two walls.
use super::EditorApp;
use crate::editor::{Editor, Sel};
use crate::ui_kit::{key_log_id, probed, KeyRow};
use crate::wall_tool::Mode;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
}

impl Win {
    fn new() -> Self {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        ed.set_mode(Mode::Select);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        a.prefs.props_open = true;
        a.prefs.props_pins.clear();
        Win { a, ctx: egui::Context::default(), t: 0.0 }
    }

    fn select(&mut self, n: usize) {
        self.a.ed.selection = self.a.ed.walls.iter().take(n).map(|w| Sel::Wall(w.id)).collect();
        self.idle();
    }

    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            modifiers,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| {
            c.data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            a.ui(c, None);
        });
    }

    fn idle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![], Modifiers::NONE);
        }
    }

    fn names(&self, k: &str) -> Vec<Rect> {
        let log: Vec<KeyRow> = self.ctx.data(|d| d.get_temp(key_log_id())).unwrap_or_default();
        log.iter().filter(|r| r.0 == k).map(|r| r.1).collect()
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.frame(vec![], Modifiers::NONE);
        for pressed in [true, false] {
            let e = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![e], Modifiers::NONE);
        }
        self.idle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
        }
        self.idle();
    }

    fn write(&mut self, k: &str, text: &str) {
        let at = probed(&self.ctx, k).expect("the field is drawn").center();
        self.click(at);
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
        self.key(Key::Enter, Modifiers::NONE);
    }

    fn heights(&self) -> Vec<f64> {
        self.a.ed.walls.iter().map(|w| w.height).collect()
    }
}

#[test]
fn a_pinned_wall_height_edits_and_undoes_with_its_section_closed() {
    let mut w = Win::new();
    w.select(1);
    let was = w.heights();
    let row = w.names("Height")[0];
    w.click(Pos2::new(row.left() - 3.0, row.center().y));
    assert_eq!(w.a.prefs.props_pins.len(), 1, "{:?}", w.a.prefs.props_pins);
    assert!(w.a.prefs.props_pins[0].ends_with(">props.height"), "{:?}", w.a.prefs.props_pins);
    let key = super::prop_head::section_key("wall", "props.instance");
    super::prop_head::set_section_open(&w.ctx, &key, false);
    w.idle();
    assert!(w.names("Height")[0].top() < row.top(), "at the top of the panel");
    w.write("Height", "3500");
    assert_eq!(w.heights(), [3.5, was[1]]);
    w.a.ed.undo();
    w.idle();
    assert_eq!(w.heights(), was, "one undo takes it back");

    w.select(2);
    assert_eq!(w.names("Height").len(), 1, "pinned for two walls too");
    w.write("Height", "2800");
    assert_eq!(w.heights(), [2.8, 2.8]);
    w.a.ed.undo();
    assert_eq!(w.heights(), was, "one undo for both");
}

/// The pin and the edge that sizes the panel share the margin beside the rows, on either side of
/// the window and in both reading directions.
#[test]
fn the_pin_and_the_edge_of_the_panel_keep_apart() {
    use super::dock_place::{panel_id, Spot, Which};
    use ddc_ui::Lang;
    for lang in [Lang::En, Lang::Ar] {
        for spot in [Spot::Left, Spot::Right] {
            let at = format!("{lang:?} {spot:?}");
            let mut w = Win::new();
            w.a.prefs.path = None;
            w.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
            w.a.prefs.props_place = spot.key().into();
            w.select(1);
            let id = egui::Id::new(panel_id(Which::Props, spot));
            let panel = |w: &Win| egui::panel::PanelState::load(&w.ctx, id).expect("the panel is drawn").rect;
            let was = panel(&w);
            let y = w.names(&w.a.sh.cat.t("props.height"))[0].center().y;
            let grab = w.ctx.style().interaction.resize_grab_radius_side;

            w.click(Pos2::new(was.left() + grab + 0.5, y));
            assert_eq!(w.a.prefs.props_pins.len(), 1, "{at}: pinned at the outer edge of the button");
            assert_eq!(panel(&w), was, "{at}: the width stays");
            w.a.prefs.props_pins.clear();
            w.idle();

            let (edge, inward) = if spot == Spot::Left { (was.right(), -1.0) } else { (was.left(), 1.0) };
            let from = Pos2::new(edge + inward * (grab - 0.5), y);
            let to = Pos2::new(edge - inward * 60.0, y);
            w.frame(vec![Event::PointerMoved(from)], Modifiers::NONE);
            w.frame(vec![], Modifiers::NONE);
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            w.frame(vec![button(from, true)], Modifiers::NONE);
            w.frame(vec![Event::PointerMoved(to)], Modifiers::NONE);
            w.frame(vec![], Modifiers::NONE);
            w.frame(vec![button(to, false)], Modifiers::NONE);
            w.idle();
            assert!((panel(&w).width() - was.width() - 60.0).abs() < 2.0, "{at}: {} from {}", panel(&w).width(), was.width());
            assert!(w.a.prefs.props_pins.is_empty(), "{at}: nothing is pinned by the edge");
        }
    }
    crate::set_ui_lang(Lang::En);
}
