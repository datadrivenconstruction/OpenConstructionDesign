// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Properties at their least width in the whole window: a value typed into the field under
//! its name changes the wall, one undo takes it back.
use super::EditorApp;
use crate::editor::{Editor, Sel};
use crate::ui_kit::{key_log_id, probed, KeyRow};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

fn frame(a: &mut EditorApp, ctx: &egui::Context, events: Vec<Event>, modifiers: Modifiers) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        modifiers,
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |c| {
        c.data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
        a.ui(c, None);
    });
}

fn key(a: &mut EditorApp, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        frame(a, ctx, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
    }
}

#[test]
fn a_value_is_edited_in_the_narrowest_properties() {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
    ed.set_mode(crate::wall_tool::Mode::Select);
    let mut a = EditorApp::new(ed, None, "test".into());
    a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
    a.chrome.start.open = false;
    a.chrome.onboard.quiet = true;
    a.prefs.props_open = true;
    a.prefs.compact_default = true;
    a.prefs.props_width = a.prefs.props_min_w();
    a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
    let ctx = egui::Context::default();
    let none = Modifiers::NONE;
    for _ in 0..6 {
        frame(&mut a, &ctx, vec![], none);
    }
    let was = a.ed.walls[0].height;
    let names: Vec<KeyRow> = ctx.data(|d| d.get_temp(key_log_id())).unwrap_or_default();
    let name = names.iter().find(|r| r.0 == "Height").expect("the name is drawn").1;
    let field = probed(&ctx, "Height").expect("the field is drawn");
    assert!(field.top() >= name.bottom() - 0.5, "the field {field:?} stands under its name {name:?}");
    let pos = field.center();
    let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: none };
    for events in [vec![Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![], vec![]] {
        frame(&mut a, &ctx, events, none);
    }
    key(&mut a, &ctx, Key::A, Modifiers::COMMAND);
    frame(&mut a, &ctx, vec![Event::Text("3500".into())], none);
    key(&mut a, &ctx, Key::Enter, none);
    for _ in 0..3 {
        frame(&mut a, &ctx, vec![], none);
    }
    assert_eq!(a.ed.walls[0].height, 3.5);
    a.ed.undo();
    assert_eq!(a.ed.walls[0].height, was, "one undo takes it back");
}
