// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change with words" through the window: the two entries, no key, cancel, one undo, the chip.

use super::tests_modes::Shell;
use super::{connect, demo, with, Action};
use crate::ai::ask_level::AskLevel;
use crate::ai::session::with_session;
use crate::editor::Sel;
use crate::wall_tool::{Event, Mode};
use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_geom::v2;
use ddc_ui::{Catalog, Lang};
use serde_json::json;
use std::time::{Duration, Instant};

const SIZE: (f32, f32) = (1600.0, 900.0);

/// A window with a room drawn and one wall selected: its id.
fn window() -> (Shell, i64) {
    let mut sh = Shell::new(Lang::En, SIZE);
    let ed = &mut sh.app.ed;
    ed.set_mode(Mode::Rect);
    ed.handle(Event::Press(v2(0.0, 0.0)));
    ed.handle(Event::Release(v2(4.0, 3.0)));
    ed.set_mode(Mode::Select);
    let id = ed.walls[0].id;
    ed.selection = vec![Sel::Wall(id)];
    sh.app.welcome_closed = true;
    sh.app.chrome.start.open = false;
    sh.app.chrome.onboard.quiet = true;
    sh.settle();
    (sh, id)
}

fn open() -> bool {
    with(|st| st.words.is_some())
}

fn key(k: egui::Key) -> egui::Event {
    egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
}

/// The controls named `label`, nearest to `to` first.
fn nearest(sh: &mut Shell, label: &str, to: egui::Pos2) -> egui::Pos2 {
    let p = sh.settle();
    p.controls
        .iter()
        .filter(|c| c.label.starts_with(label) && c.rect.top() > 120.0)
        .map(|c| c.rect.center())
        .min_by(|a, b| a.distance(to).total_cmp(&b.distance(to)))
        .unwrap_or_else(|| panic!("no «{label}»"))
}

#[test]
fn the_button_of_the_selection_bar_opens_the_field() {
    let (mut sh, _) = window();
    let at = nearest(&mut sh, &Catalog::new(Lang::En).t("cmd.ai.ask"), egui::pos2(800.0, 450.0));
    sh.click(at);
    assert!(open(), "the field is open");
}

#[test]
fn the_context_menu_opens_the_field() {
    let (mut sh, _) = window();
    // the bar is hidden: the row in the menu is the only «Ask AI» near it
    sh.app.prefs.ctx_bar = "hidden".into();
    let at = egui::pos2(700.0, 300.0);
    sh.app.quick.menu = Some(at);
    sh.app.quick.menu_fresh = true;
    let row = nearest(&mut sh, &Catalog::new(Lang::En).t("cmd.ai.ask"), at);
    sh.click(row);
    assert!(open(), "the field is open");
}

#[test]
fn with_no_key_the_field_says_so_and_cancel_keeps_the_selection() {
    let (mut sh, id) = window();
    with(|st| st.profiles.clear());
    super::edit_words_open(&mut sh.app, egui::pos2(500.0, 300.0));
    let cat = Catalog::new(Lang::En);
    let p = sh.settle();
    assert!(p.text.iter().any(|t| t.contains(&cat.t("ai.sel_edit.no_key"))));
    let at = nearest(&mut sh, &cat.t("ai.sel_edit.cancel"), egui::pos2(500.0, 340.0));
    sh.click(at);
    assert!(!open());
    assert_eq!(sh.app.ed.selection, vec![Sel::Wall(id)]);
    assert!(with(|st| st.scope.is_none() && st.log.is_empty()), "nothing was sent");
}

#[test]
fn a_selection_without_an_element_is_left_to_the_assistant() {
    let (mut sh, _) = window();
    sh.app.ed.selection = vec![Sel::Anno(1)];
    assert!(!super::edit_words_open(&mut sh.app, egui::pos2(500.0, 300.0)));
    assert!(!open());
}

/// Frames until `done`, a minute at most.
fn until(sh: &mut Shell, what: &str, done: impl Fn(&mut Shell) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(sh) {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
        sh.pass(vec![]);
    }
}

fn height(sh: &Shell, id: i64) -> f64 {
    sh.app.ed.model.sql().query_row("SELECT height FROM wall WHERE id=?1", [id], |r| r.get(0)).unwrap()
}

#[test]
fn what_is_typed_changes_the_selection_is_one_undo_and_lifts_the_limit() {
    typed_change(AskLevel::AskMore);
}

/// The default level applies a small change by itself: the limit goes with it just the same.
#[test]
fn a_change_applied_by_itself_is_one_undo_and_lifts_the_limit() {
    typed_change(AskLevel::Balanced);
}

fn typed_change(level: AskLevel) {
    let (mut sh, id) = window();
    let before = height(&sh, id);
    let set = json!({"title": "Higher", "target": {"refs": [format!("wall:{id}")]}, "set": {"height": before + 0.4}});
    let provider = ScriptedProvider::new(vec![
        vec![Script::Text("hello".into())],
        vec![Script::Tool { name: "update_elements".into(), args: set }],
        vec![Script::Text("done".into())],
    ]);
    demo::start(&mut sh.app, "words", "hi", provider.clone(), ddc_ai::Mode::Propose, false).unwrap();
    let host = match connect::gate(&sh.app.ed.model, Some(&fake::profile()), None) {
        connect::Gate::Ready { host } => host,
        connect::Gate::NeedConsent { host } => Some(host),
        _ => panic!("the fake connection is not usable"),
    };
    with(|st| {
        st.session_host = host.clone();
        st.once_host = host;
        // after the panel's own first-frame setup, which reads the saved level
        st.ask_user = level;
    });
    sh.settle();
    sh.app.ed.selection = vec![Sel::Wall(id)];
    super::edit_words_open(&mut sh.app, egui::pos2(500.0, 300.0));
    sh.settle();
    sh.pass(vec![egui::Event::Text("higher".into())]);
    let top = sh.app.ed.model.op_top().unwrap();
    sh.pass(vec![key(egui::Key::Enter)]);
    assert!(!open(), "sent");
    assert_eq!(with(|st| st.scope.clone()), Some(vec![("wall".to_string(), id)]));
    if level == AskLevel::Balanced {
        until(&mut sh, "not applied", |sh| (height(sh, id) - before - 0.4).abs() < 1e-9);
    } else {
        let planned = || with_session(|s| s.as_ref().is_some_and(|u| !u.is_busy() && u.plan().is_some_and(|p| !p.items.is_empty())));
        let end = Instant::now() + Duration::from_secs(60);
        while !planned() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            sh.pass(vec![]);
        }
        // what the model was answered says why nothing was drafted
        let state = with_session(|s| s.as_ref().map(|u| (u.is_busy(), u.plan().map(|p| p.items.len()))));
        let now = height(&sh, id);
        let log = with(|st| format!("{:?} {:?}", st.error, st.scope));
        let asked = provider.requests().len();
        assert!(planned(), "no plan item: busy and items {state:?}, height {before} -> {now}, {asked} requests, {log}");
        let chip = Catalog::new(Lang::En).t("ai.sel_edit.only").replace("{only}", "");
        let p = sh.settle();
        let shown = p.text.iter().filter(|t| t.contains(chip.trim())).count();
        assert_eq!(shown, 1, "the limit is shown once: {:?}", p.text);
        with_session(|s| {
            let u = s.as_mut().unwrap();
            u.review(Some(u.plan_rev()));
        });
        until(&mut sh, "not ready to apply", |_| with_session(|s| s.as_ref().is_some_and(|u| u.can_apply())));
        with(|st| {
            st.shown_rev = with_session(|s| s.as_ref().map_or(0, |u| u.plan_rev()));
            st.run(&mut sh.app, Action::Apply);
        });
        until(&mut sh, "not applied", |sh| (height(sh, id) - before - 0.4).abs() < 1e-9);
    }
    until(&mut sh, "the limit stayed", |_| with(|st| st.scope.is_none()));
    assert!(sh.app.run("edit.undo"));
    sh.settle();
    assert!((height(&sh, id) - before).abs() < 1e-9, "one undo takes it all back");
    assert_eq!(sh.app.ed.model.op_top().unwrap(), top);
}
