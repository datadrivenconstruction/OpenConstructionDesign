// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The "Show" button of a message: selects what the message is about and brings it into view.

use crate::editor::Sel;
use crate::shell::EditorApp;
use std::cell::RefCell;

pub const CMD: &str = "elem.show_subject";

thread_local! {
    static OFFERED: RefCell<Vec<Sel>> = const { RefCell::new(Vec::new()) };
    static SUBJECT: RefCell<Vec<Sel>> = const { RefCell::new(Vec::new()) };
}

/// The next status message is about `els`.
pub fn offer(els: &[Sel]) {
    if !els.is_empty() {
        OFFERED.with(|c| *c.borrow_mut() = els.to_vec());
    }
}

/// Once per offer: true when the message gets the button.
pub fn take_offer() -> bool {
    let els = OFFERED.with(|c| c.take());
    let some = !els.is_empty();
    if some {
        SUBJECT.with(|c| *c.borrow_mut() = els);
    }
    some
}

fn show(a: &mut EditorApp) {
    let els = SUBJECT.with(|c| c.borrow().clone());
    if !els.is_empty() {
        a.ed.selection = els;
        crate::open::summary::frame_selection(a);
    }
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, show);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    #[test]
    fn what_a_delete_left_in_place_can_be_shown() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let cw = ed.curtains[0].id;
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 10.0), (4.0, 10.0))]);
        let wall = ed.walls[0].id;
        ed.selection = vec![Sel::Panel(cw, 2), Sel::Wall(wall)];
        let _ = take_offer();
        ed.delete_selection();
        assert!(take_offer());
        assert!(!take_offer(), "offered once");
        let mut app = EditorApp::new(ed, None, "test".into());
        app.ed.selection.clear();
        app.run(CMD);
        assert_eq!(app.ed.selection, vec![Sel::Panel(cw, 2)]);
    }

    #[test]
    fn only_the_newest_message_keeps_the_button() {
        use ddc_ui::notify::{Level, Toasts};
        let mut q = Toasts::default();
        q.push(Level::Warning, "First", None);
        q.also("Show", CMD);
        q.push(Level::Warning, "Second", None);
        q.also("Show", CMD);
        let with: Vec<_> = q.live.iter().filter(|t| t.also.is_some()).map(|t| t.text.as_str()).collect();
        assert_eq!(with, ["Second"]);
    }
}
