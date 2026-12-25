// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The popup of a newer version: at every start from the stored answer, until it is closed or
//! used. Whole windows without a graphics device, a sandbox as the user's folder. Each test
//! that expects no popup first sees it with the same data but for the one difference.

use ddc_app::editor::Editor;
use ddc_app::shell::EditorApp;
use ddc_app::update::{self, Freq, Release, Settings};
use ddc_ui::Lang;
use egui::{Event, Id, Rect};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

const NEWER: &str = "99.0.0";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The stored files and the state of the run are one per process.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("ddc_update_popup_{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for k in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "HOME", "USERPROFILE"] {
        std::env::set_var(k, &root);
    }
    let _ = std::fs::remove_dir_all(folder());
    std::fs::create_dir_all(folder()).unwrap();
    g
}

fn folder() -> PathBuf {
    ddc_app::gfx::data_dir().unwrap()
}

/// What an earlier run left behind.
fn stored(version: &str, freq: Freq, skip: &str) {
    let s = Settings { freq, last: 0, seen: String::new(), skip: skip.into(), ran: CURRENT.into() };
    std::fs::write(folder().join("update.txt"), s.text()).unwrap();
    let r = Release {
        version: version.into(),
        date: "2026-12-01".into(),
        summary: "- Faster sections\n- Fixes".into(),
        url: String::new(),
    };
    std::fs::write(folder().join("update_notes.json"), update::release_text(&r)).unwrap();
}

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    size: egui::Vec2,
}

impl Win {
    /// The program starts: nothing of the last run is left but its files.
    fn start(start_screen: bool) -> Win {
        Self::start_as(start_screen, Lang::En, 1.0)
    }

    fn start_as(start_screen: bool, lang: Lang, scale: f32) -> Win {
        update::restart();
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.set_lang(lang);
        a.prefs.onboarded = true;
        a.prefs.first_run_done = true;
        if start_screen {
            a.open_start();
        } else {
            a.chrome.start.open = false;
        }
        let ctx = ddc_ui::theme::headless_ctx();
        ctx.set_pixels_per_point(scale);
        let mut w = Win { a, ctx, t: 1.0, size: egui::vec2(1600.0, 1000.0) / scale };
        w.frame(vec![]);
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let _ = self.ctx.clone().run(input, |c| self.a.ui(c, None));
    }

    fn frames(&mut self, n: usize) {
        (0..n).for_each(|_| self.frame(vec![]));
    }

    fn shown(&self) -> bool {
        self.a.sh.toasts.live.iter().any(update::is_popup)
    }

    fn click(&mut self, r: Rect) {
        let pos = r.center();
        let press = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![press(true)]);
        self.frame(vec![press(false)]);
        self.frames(2);
    }

    fn click_cross(&mut self) {
        let r = self.ctx.read_response(Id::new(("ddc.toast.close", 0usize))).expect("a cross").rect;
        self.click(r);
    }

    fn click_whats_new(&mut self) {
        let id = Id::new(("ddc.toast.button", 0usize, update::CMD_NEWS));
        let r = self.ctx.data(|d| d.get_temp::<Rect>(id)).expect("a button");
        self.click(r);
    }
}

#[test]
fn update_popup_stands_from_the_first_frame_without_a_request() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    let files = std::fs::read_to_string(folder().join("update.txt")).unwrap();
    for start_screen in [false, true] {
        let mut w = Win::start(start_screen);
        assert!(w.shown(), "start screen {start_screen}: not in the first frame");
        // far past the life of any other message
        for _ in 0..30 {
            w.t += 10.0;
            w.frame(vec![]);
        }
        assert!(w.shown(), "start screen {start_screen}: it went by itself");
        assert_eq!(w.ctx.memory(|m| m.focused()), None, "it took the keyboard");
        assert!(!update::checking(), "a request went out");
        let told = w.a.sh.toasts.history.iter().filter(|(_, t)| t.contains(NEWER)).count();
        assert_eq!(told, 1, "one line in the messages: {:?}", w.a.sh.toasts.history);
    }
    assert_eq!(std::fs::read_to_string(folder().join("update.txt")).unwrap(), files);
}

#[test]
fn update_popup_closed_stays_away_until_the_next_start() {
    let _g = alone();
    stored(NEWER, Freq::Daily, "");
    for start_screen in [false, true] {
        let mut w = Win::start(start_screen);
        w.frames(10);
        assert!(w.shown());
        w.click_cross();
        assert!(!w.shown(), "start screen {start_screen}: the cross closes it");
        w.frames(10);
        assert!(!w.shown(), "start screen {start_screen}: it came back in the same run");
        assert_eq!(update::pending_version().as_deref(), Some(NEWER), "the mark stays");
        assert!(Win::start(start_screen).shown(), "the next start shows it again");
    }
}

#[test]
fn update_popup_opens_the_dialog_and_is_used_up() {
    let _g = alone();
    stored(NEWER, Freq::Daily, "");
    for start_screen in [false, true] {
        let mut w = Win::start(start_screen);
        w.frames(10);
        assert!(w.shown());
        w.click_whats_new();
        assert!(update::dialog_open(), "start screen {start_screen}: no dialog");
        assert!(!w.shown(), "start screen {start_screen}: popup over the dialog");
        assert_eq!(w.a.chrome.start.open, start_screen);
        w.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        w.frames(2);
        assert!(!update::dialog_open(), "start screen {start_screen}: Escape closes the dialog");
        assert_eq!(w.a.chrome.start.open, start_screen, "Escape closed more than the dialog");
        assert!(!w.shown());
    }
}

#[test]
fn update_popup_is_not_for_skipped_same_older_or_never() {
    let _g = alone();
    for (version, freq, skip, why) in [
        (NEWER, Freq::Startup, NEWER, "skipped"),
        (CURRENT, Freq::Startup, "", "the same version"),
        ("0.0.1", Freq::Startup, "", "an older version"),
        (NEWER, Freq::Never, "", "checks are off"),
    ] {
        for start_screen in [false, true] {
            stored(NEWER, Freq::Startup, "0.0.1");
            assert!(Win::start(start_screen).shown(), "{why}: the counterpart must show");
            stored(version, freq, skip);
            let mut w = Win::start(start_screen);
            w.frames(10);
            assert!(!w.shown(), "{why}, start screen {start_screen}");
        }
    }
}

#[test]
fn update_popup_steps_aside_for_a_tool() {
    let _g = alone();
    stored(NEWER, Freq::Daily, "");
    let mut w = Win::start(false);
    w.frames(5);
    assert!(w.shown());
    w.a.run("arch.wall");
    w.frames(3);
    assert!(w.a.active_command().is_some(), "the wall tool is on");
    assert!(!w.shown(), "popup over the tool in use");
    for _ in 0..4 {
        w.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    w.frames(3);
    assert!(w.a.active_command().is_none(), "the tool has ended");
    assert!(w.shown(), "stepping aside is not closing");
}

#[test]
fn update_popup_stands_inside_the_window_above_the_status_bar() {
    let _g = alone();
    stored(NEWER, Freq::Daily, "");
    for start_screen in [false, true] {
        for lang in [Lang::En, Lang::Ar] {
            for scale in [1.0, 1.5] {
                let mut w = Win::start_as(start_screen, lang, scale);
                w.frames(20);
                let at = format!("start screen {start_screen}, {lang:?}, scale {scale}");
                assert!(w.shown(), "{at}");
                let r = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
                let screen = Rect::from_min_size(egui::Pos2::ZERO, w.size);
                assert!(screen.contains_rect(r), "{at}: {r:?} in {screen:?}");
                assert!(r.bottom() <= screen.bottom() - w.a.sh.theme.d().row, "{at}: {r:?} on the status bar");
                assert!(r.top() > screen.center().y, "{at}: {r:?} is not at the bottom");
            }
        }
    }
}
