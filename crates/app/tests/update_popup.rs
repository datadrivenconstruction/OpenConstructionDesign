// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The popup of a newer version: at every start from the stored answer, until it is closed or
//! used. Whole windows without a graphics device, a sandbox as the user's folder. Each test
//! that expects no popup first sees it with the same data but for the one difference.

use ddc_app::editor::Editor;
use ddc_app::shell::settings_win::PAGE_ABOUT;
use ddc_app::shell::EditorApp;
use ddc_app::update::{self, Freq, Outcome, Release, Settings, Status};
use ddc_ui::theme::space;
use ddc_ui::Lang;
use egui::{Event, Id, Rect, Shape};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};

const NEWER: &str = "99.0.0";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The next start is a person's: new users are told, requests start but never leave.
static PERSON: AtomicBool = AtomicBool::new(false);

/// The stored files and the state of the run are one per process.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("ddc_update_popup_{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for k in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "HOME", "USERPROFILE"] {
        std::env::set_var(k, &root);
    }
    PERSON.store(false, SeqCst);
    let _ = std::fs::remove_dir_all(folder());
    std::fs::create_dir_all(folder()).unwrap();
    g
}

fn folder() -> PathBuf {
    ddc_app::gfx::data_dir().unwrap()
}

fn release(version: &str) -> Release {
    Release {
        version: version.into(),
        date: "2026-12-01".into(),
        summary: "- Faster sections\n- Fixes".into(),
        url: String::new(),
    }
}

/// What an earlier run left behind; the user chose `freq`.
fn stored(version: &str, freq: Freq, skip: &str) {
    let s = Settings { freq, last: 0, seen: String::new(), skip: skip.into(), ran: CURRENT.into() };
    std::fs::write(folder().join("update.txt"), s.text()).unwrap();
    std::fs::write(folder().join("update_ask.txt"), "1\n").unwrap();
    std::fs::write(folder().join("update_notes.json"), update::release_text(&release(version))).unwrap();
}

fn texts(s: &Shape, out: &mut Vec<String>) {
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        Shape::Text(t) if t.galley.elided => out.push(format!("{}…", t.galley.rows.iter().map(|r| r.text()).collect::<String>())),
        Shape::Text(t) => out.push(t.galley.text().to_owned()),
        _ => {}
    }
}

/// What an opened file brings.
fn house(a: &mut EditorApp) {
    use ddc_io::sheets::dset_samples::{sample_into, Sample};
    sample_into(&mut a.ed.model, Sample::parse("house").unwrap()).unwrap();
    a.ed.reload().unwrap();
}

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    size: egui::Vec2,
    /// Texts drawn in the last frame; one that was cut ends with "…".
    texts: Vec<String>,
    /// Where each can be seen, and whether that is all of it.
    seen: Vec<(String, Rect, bool)>,
    /// The same texts whole, clip and shortening: a plain text needs no air as a button's does.
    plain: Vec<(String, Rect, Rect, bool)>,
}

impl Win {
    /// The program starts: nothing of the last run is left but its files.
    fn start(start_screen: bool) -> Win {
        Self::start_as(start_screen, Lang::En, 1.0)
    }

    fn start_as(start_screen: bool, lang: Lang, scale: f32) -> Win {
        update::restart();
        if PERSON.load(SeqCst) {
            update::rehearse();
        }
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.set_lang(lang);
        a.prefs.onboarded = true;
        a.prefs.first_run_done = true;
        if start_screen {
            a.open_start();
        } else {
            a.chrome.start.open = false;
            if PERSON.load(SeqCst) {
                house(&mut a);
            }
        }
        let ctx = ddc_ui::theme::headless_ctx();
        ctx.set_pixels_per_point(scale);
        let mut w = Win { a, ctx, t: 1.0, size: egui::vec2(1600.0, 1000.0) / scale, texts: vec![], seen: vec![], plain: vec![] };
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
        let out = self.ctx.clone().run(input, |c| self.a.ui(c, None));
        self.texts.clear();
        self.seen.clear();
        self.plain.clear();
        for s in &out.shapes {
            texts(&s.shape, &mut self.texts);
            if let Shape::Text(t) = &s.shape {
                let r = s.shape.visual_bounding_rect();
                let whole = !t.galley.elided && s.clip_rect.contains_rect(r.expand(4.0));
                self.seen.push((t.galley.text().to_owned(), r.intersect(s.clip_rect), whole));
                self.plain.push((t.galley.text().to_owned(), r, s.clip_rect, t.galley.elided));
            }
        }
    }

    fn frames(&mut self, n: usize) {
        (0..n).for_each(|_| self.frame(vec![]));
    }

    fn shown(&self) -> bool {
        self.a.sh.toasts.live.iter().any(update::is_popup)
    }

    /// The card of a newer version on the start screen.
    fn card(&self) -> bool {
        let hide = self.a.sh.cat.t("update_check.card.hide");
        self.texts.iter().any(|t| *t == hide)
    }

    /// To the editor and back to the start screen.
    fn away_and_back(&mut self) {
        self.a.chrome.start.open = false;
        self.frames(5);
        self.a.open_start();
        self.frames(5);
        assert!(self.a.chrome.start.open);
    }

    fn escape(&mut self) {
        self.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        self.frames(2);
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
        self.click_choice(update::CMD_NEWS);
    }

    fn click_choice(&mut self, cmd: &str) {
        let id = Id::new(("ddc.toast.button", 0usize, cmd));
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

#[test]
fn update_card_is_not_shown_beside_or_after_the_popup() {
    let _g = alone();
    // the card can be drawn and found: from the first frame and after the way back
    let mut w = Win::start(true);
    update::demo(&mut w.a, "card").unwrap();
    w.frame(vec![]);
    assert!(w.card() && !w.shown(), "the counterpart must show: {:?}", w.texts);
    w.away_and_back();
    assert!(w.card() && !w.shown(), "the counterpart must show again");
    update::demo_reset();

    stored(NEWER, Freq::Daily, "");
    let mut w = Win::start(true);
    assert!(w.shown() && !w.card(), "first frame");
    w.frames(10);
    assert!(w.shown() && !w.card(), "later");
    w.away_and_back();
    assert!(w.shown() && !w.card(), "after the editor");
    w.click_cross();
    assert!(!w.shown() && !w.card(), "after the cross");
    w.away_and_back();
    assert!(!w.shown() && !w.card(), "closed, after the editor");
    // the popup steps aside for a dialog: no card in the gap, none afterwards
    let mut w = Win::start(true);
    w.frames(5);
    w.click_whats_new();
    assert!(update::dialog_open() && !w.shown() && !w.card(), "under the dialog");
    w.escape();
    assert!(!update::dialog_open() && !w.shown() && !w.card(), "after the dialog");
    // hidden for good: neither
    stored(NEWER, Freq::Daily, NEWER);
    let mut w = Win::start(true);
    w.frames(5);
    assert!(!w.shown() && !w.card(), "skipped");
}

#[test]
fn update_found_in_the_session_is_told_once() {
    let _g = alone();
    let newer = || Outcome { status: Status::Newer(release(NEWER)), unfit_below: None };
    // an automatic check: the popup
    stored(CURRENT, Freq::Daily, "");
    let mut w = Win::start(false);
    assert!(!w.shown());
    update::finish(newer(), false);
    w.frames(3);
    assert!(w.shown(), "found by the automatic check");
    w.away_and_back();
    assert!(w.shown() && !w.card(), "the popup, not the card");
    // a manual check while checks are off: its dialog, then the card
    stored(CURRENT, Freq::Never, "");
    let mut w = Win::start(false);
    update::finish(newer(), true);
    w.frames(3);
    assert!(update::dialog_open() && !w.shown(), "the dialog tells it");
    w.escape();
    assert!(!update::dialog_open());
    w.away_and_back();
    assert!(w.card() && !w.shown(), "the card, no popup");
    // the next start: checks are off, nothing is told
    let mut w = Win::start(true);
    w.frames(5);
    assert!(!w.card() && !w.shown());
}

/// `update.txt` and the mark of a choice as an earlier version left them.
fn left(freq: Option<Freq>, chosen: bool) {
    stored(NEWER, freq.unwrap_or(Freq::Never), "");
    if freq.is_none() {
        std::fs::remove_file(folder().join("update.txt")).unwrap();
    }
    if !chosen {
        std::fs::remove_file(folder().join("update_ask.txt")).unwrap();
    }
}

#[test]
fn update_check_is_on_until_switched_off() {
    let _g = alone();
    // never asked: a new user, and one whose "never" is only the default of an older version
    for freq in [None, Some(Freq::Never)] {
        left(freq, false);
        for _ in 0..2 {
            let w = Win::start(true);
            assert_eq!(update::freq(), Freq::Startup, "stored {freq:?}, no choice");
            assert!(w.shown(), "stored {freq:?}, no choice");
            assert!(!folder().join("update_ask.txt").exists(), "the default is not a choice");
        }
    }
    // a recorded "No" stays, also after the start has written the file
    left(Some(Freq::Never), true);
    for _ in 0..2 {
        let mut w = Win::start(true);
        w.frames(5);
        assert_eq!(update::freq(), Freq::Never, "a recorded No");
        assert!(!w.shown() && !w.card(), "a recorded No");
    }
    // switched off now: off from the next start on
    left(None, false);
    drop(Win::start(false));
    update::set_freq(Freq::Never);
    drop(Win::start(false));
    assert_eq!(update::freq(), Freq::Never, "switched off in the settings");
    // a chosen interval is what it was, with the mark or (older versions) without
    for freq in [Freq::Startup, Freq::Daily, Freq::Weekly] {
        for chosen in [true, false] {
            left(Some(freq), chosen);
            drop(Win::start(true));
            assert_eq!(update::freq(), freq, "chosen {chosen}");
        }
    }
}

#[test]
fn update_check_never_leaves_an_automated_run() {
    let _g = alone();
    update::restart();
    let ci = std::env::var("CI").ok();
    std::env::remove_var("CI");
    assert!(!update::sends(), "no program window was opened");
    update::window_opened();
    assert!(update::sends(), "the counterpart: a person's window");
    std::env::set_var("CI", "true");
    assert!(!update::sends(), "a window on a build server");
    match ci {
        Some(v) => std::env::set_var("CI", v),
        None => std::env::remove_var("CI"),
    }
    update::restart();
    // only the program's own window opens the way, past every scripted path
    let main = include_str!("../src/main.rs");
    let at = |s: &str| main.find(s).unwrap_or_else(|| panic!("{s}"));
    let open = at("update::window_opened()");
    assert_eq!(main.matches("window_opened").count(), 1);
    for path in ["headless_file::run(", "gfx_bench::run(", "ui_shot::run(", "screenshot(&a, a.screenshot"] {
        assert!(at(path) < open, "{path}");
        let rest = &main[at(path)..open];
        assert!(rest.contains("return"), "{path} goes on to the window");
    }
}

#[test]
fn update_popup_says_how_to_switch_the_check_off() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    // two full lines of news leave the least room
    let mut long = release(NEWER);
    long.summary = format!("- {}", "Wide sections of large models ".repeat(4));
    std::fs::write(folder().join("update_notes.json"), update::release_text(&long)).unwrap();
    for lang in [Lang::En, Lang::De, Lang::Es] {
        let mut w = Win::start_as(false, lang, 1.0);
        w.frames(5);
        assert!(w.shown());
        let how = w.a.sh.cat.t("update_check.toast.off");
        assert!(how != "update_check.toast.off");
        assert!(w.texts.iter().any(|t| t.replace('\n', " ").contains(&how)), "{lang:?}: {how:?} in {:?}", w.texts);
    }
    for start_screen in [false, true] {
        let mut w = Win::start(start_screen);
        w.frames(5);
        assert_ne!(w.a.settings_page, PAGE_ABOUT);
        w.click_choice(update::CMD_SETTINGS);
        assert_eq!(w.a.settings_page, PAGE_ABOUT, "start screen {start_screen}");
        let title = w.a.sh.cat.t("settings.title");
        assert!(w.texts.contains(&title), "start screen {start_screen}: no settings in {:?}", w.texts);
        assert!(!w.shown(), "start screen {start_screen}: popup over the settings");
    }
}

#[test]
fn update_popup_comes_at_every_start_of_the_day_and_offline() {
    let _g = alone();
    let answer = |status| Outcome { status, unfit_below: None };
    stored(CURRENT, Freq::Startup, "");
    let mut w = Win::start(false);
    assert!(!w.shown());
    // the one request of the day finds it
    update::finish(answer(Status::Newer(release(NEWER))), false);
    w.frames(2);
    assert!(w.shown());
    for start in ["second", "third"] {
        for start_screen in [false, true] {
            let mut w = Win::start(start_screen);
            w.frames(10);
            assert!(w.shown(), "{start} start of the day, start screen {start_screen}");
            w.click_cross();
            assert!(!w.shown());
        }
    }
    // no network: the stored answer still tells, nothing else is said
    for _ in 0..2 {
        let mut w = Win::start(false);
        let messages = w.a.sh.toasts.live.len();
        update::finish(answer(Status::Unknown("no network".into())), false);
        w.frames(5);
        assert!(w.shown(), "offline");
        assert_eq!(w.a.sh.toasts.live.len(), messages, "offline: a message about it");
        assert!(!update::dialog_open());
    }
    // updated: the stored version is the installed one
    let last = Settings { freq: Freq::Startup, last: 0, seen: NEWER.into(), skip: String::new(), ran: "0.0.1".into() };
    std::fs::write(folder().join("update.txt"), last.text()).unwrap();
    std::fs::write(folder().join("update_notes.json"), update::release_text(&release(CURRENT))).unwrap();
    for start_screen in [false, true] {
        let mut w = Win::start(start_screen);
        w.frames(5);
        assert!(!w.shown() && !w.card(), "after updating, start screen {start_screen}");
    }
}

/// The button that opens the sample is whole on the start page, and clear of the popup.
fn sample_in_sight(w: &Win, at: &str) {
    assert!(w.shown(), "{at}");
    let popup = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
    let label = w.a.sh.cat.t("empty.start_recent.action");
    let shown = ddc_ui::rtl::display(&label).into_owned();
    let sample: Vec<_> = w.seen.iter().filter(|(t, ..)| *t == label || *t == shown).collect();
    assert!(sample.iter().any(|(_, _, whole)| *whole), "{at}: no whole button, {sample:?}, popup {popup:?}");
    for (_, r, _) in sample.iter().filter(|(_, r, _)| r.is_positive()) {
        assert!(!r.expand(space::SM).intersects(popup), "{at}: {r:?} under {popup:?}");
    }
}

#[test]
fn update_popup_never_covers_the_sample_button() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let sizes = [(1600.0, 1000.0), (1366.0, 768.0), (1280.0, 720.0)];
        for (px, scale) in sizes.into_iter().flat_map(|px| [(px, 1.5), (px, 1.0)]) {
            let mut w = Win::start_as(true, lang, scale);
            w.size = egui::vec2(px.0, px.1) / scale;
            w.frames(20);
            sample_in_sight(&w, &format!("{lang:?}, {px:?}, scale {scale}"));
        }
    }
}

#[test]
fn update_popup_leaves_the_sample_button_in_sight_in_every_language() {
    let _g = alone();
    let low = ddc_app::win_geom::MIN;
    // the page also carries the line for a new user, which takes room above the button
    for new_user in [false, true] {
        for (size, scale) in [(egui::vec2(1366.0, 768.0) / 1.5, 1.5), (egui::vec2(low.0, low.1), 1.0)] {
            left(Some(Freq::Startup), !new_user);
            let _ = std::fs::remove_file(folder().join("update_told.txt"));
            PERSON.store(true, SeqCst);
            let mut w = Win::start_as(true, Lang::En, scale);
            PERSON.store(false, SeqCst);
            w.size = size;
            for lang in Lang::ALL {
                w.a.set_lang(*lang);
                w.frames(6);
                sample_in_sight(&w, &format!("{lang:?}, {size:?}, scale {scale}, new user {new_user}"));
                // a right-to-left line is drawn in another order
                assert!(lang.is_rtl() || told(&w) == new_user, "{lang:?}, {size:?}");
            }
        }
    }
}

/// Everything a click can reach that lies under the popup.
fn under_popup(w: &Win) -> Vec<Rect> {
    let id = Id::new("ddc.toasts");
    let popup = w.ctx.memory(|m| m.area_rect(id)).expect("messages");
    w.ctx.viewport(|v| {
        let below = v.prev_pass.widgets.layers().filter(|(l, _)| l.id != id).flat_map(|(_, r)| r);
        let live = below.filter(|r| r.enabled && r.sense.senses_click());
        live.map(|r| r.interact_rect).filter(|r| r.is_positive() && r.intersects(popup.shrink(0.5))).collect()
    })
}

/// The column beside the popup is drawn, and can be clicked, below the popup's top edge.
fn beside_popup(w: &Win) -> bool {
    let id = Id::new("ddc.toasts");
    let popup = w.ctx.memory(|m| m.area_rect(id)).expect("messages");
    let beside = |r: &Rect| r.is_positive() && r.right() < popup.left() && r.bottom() > popup.top() + space::SM;
    let click = w.ctx.viewport(|v| {
        let page = v.prev_pass.widgets.layers().filter(|(l, _)| l.id != id).flat_map(|(_, r)| r);
        page.filter(|r| r.enabled && r.sense.senses_click()).any(|r| beside(&r.interact_rect))
    });
    click && w.seen.iter().any(|(_, r, whole)| *whole && beside(r))
}

/// Labels of the start page that are whole in the window now.
fn whole_labels(w: &Win, keys: &[&'static str]) -> Vec<&'static str> {
    let found = |key: &&str| {
        let label = w.a.sh.cat.t(key);
        let shown = ddc_ui::rtl::display(&label).into_owned();
        w.seen.iter().any(|(t, _, whole)| *whole && (*t == label || *t == shown))
    };
    keys.iter().copied().filter(found).collect()
}

/// Only the column over the popup ends above it; both scroll to their last entry.
#[test]
fn update_popup_cuts_only_the_column_it_stands_under() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    let low = ddc_app::win_geom::MIN;
    let sizes = [(egui::vec2(1366.0, 768.0) / 1.5, 1.5), (egui::vec2(low.0, low.1), 1.0), (egui::vec2(1366.0, 768.0), 1.0)];
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for ((size, scale), recent) in sizes.into_iter().flat_map(|s| [(s, 0), (s, 9)]) {
            let at = format!("{lang:?}, {size:?}, scale {scale}, {recent} recent");
            let mut w = Win::start_as(true, lang, scale);
            w.size = size;
            w.a.prefs.recent_projects = (0..recent).map(|i| format!("no_such_folder/plan{i}.ddc")).collect();
            w.a.open_start();
            w.frames(8);
            assert!(w.shown(), "{at}: no popup");
            assert_eq!(whole_labels(&w, &["start.open"]), ["start.open"], "{at}: not in sight");
            assert_eq!(under_popup(&w), [], "{at}: under the popup");
            let keys = ["start.new", "start.open", "start.tutorial", "first.start", "start.drop", "start.news_all", "brand.family.academy"];
            let mut met = std::collections::BTreeSet::new();
            let mut beside = beside_popup(&w);
            assert!(beside || scale == 1.0, "{at}: the column beside the popup is cut too");
            w.frame(vec![Event::PointerMoved(egui::pos2(150.0, 200.0))]);
            for _ in 0..80 {
                met.extend(whole_labels(&w, &keys));
                w.frame(vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -20.0),
                    modifiers: egui::Modifiers::NONE,
                }]);
                assert_eq!(under_popup(&w), [], "{at}: under the popup while scrolling");
                beside |= beside_popup(&w);
            }
            let missed: Vec<_> = keys.iter().filter(|k| !met.contains(*k)).collect();
            assert!(beside, "{at}: the column beside the popup is cut too");
            assert!(missed.is_empty(), "{at}: never in sight {missed:?}");
            // at the end of the page the news end above the popup
            let news = |r: &Rect| r.left() > 320.0 && r.is_positive() && r.bottom() > size.y / 2.0;
            let popup = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
            let cut: Vec<_> = w.seen.iter().filter(|(_, r, whole)| !*whole && news(r) && !popup.contains_rect(*r)).collect();
            assert!(cut.is_empty(), "{at}: cut at the end {cut:?}");
        }
    }
    // the keyboard brings the last project clear of the popup
    let mut w = Win::start_as(true, Lang::En, 1.5);
    w.size = egui::vec2(1366.0, 768.0) / 1.5;
    w.a.prefs.recent_projects = (0..9).map(|i| format!("no_such_folder/plan{i}.ddc")).collect();
    w.a.open_start();
    w.frames(8);
    w.frame(vec![Event::Key {
        key: egui::Key::End,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    w.frames(40);
    let last = w.ctx.memory(|m| m.focused()).and_then(|id| w.ctx.read_response(id)).expect("a focused project");
    assert!(last.interact_rect.contains_rect(last.rect.shrink(1.0)), "{:?} of {:?}", last.interact_rect, last.rect);
    assert!(under_popup(&w).is_empty());
}

/// The family list follows the actions of its column, whatever stands in the other one, and is
/// whole without scrolling where the window has the room.
#[test]
fn update_popup_leaves_no_gap_above_the_family_list() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    let mut bad = vec![];
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for recent in [0, 9] {
            let mut w = Win::start_as(true, lang, 1.0);
            w.size = egui::vec2(1366.0, 1000.0);
            w.a.prefs.recent_projects = (0..recent).map(|i| format!("no_such_folder/plan{i}.ddc")).collect();
            w.a.open_start();
            w.frames(8);
            assert!(w.shown(), "{lang:?}: no popup");
            let title = ddc_ui::rtl::display(&w.a.sh.cat.t("brand.family.title")).into_owned();
            let Some(top) = w.plain.iter().find(|(t, ..)| *t == title).map(|(_, r, ..)| r.top()) else {
                bad.push(format!("{lang:?}, {recent} recent: no family list"));
                continue;
            };
            let above = w.plain.iter().filter(|(_, r, ..)| r.left() < 420.0 && r.bottom() <= top).map(|(_, r, ..)| r.bottom());
            let gap = top - above.fold(0.0, f32::max);
            let whole = whole_labels(&w, &["brand.family.erp", "brand.family.design", "brand.family.academy"]).len();
            if gap > 60.0 || whole != 3 {
                bad.push(format!("{lang:?}, {recent} recent: gap {gap}, {whole} of 3 whole"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// The card of an empty model: New, Open, Import and its two links, whole and clear of the popup.
fn card_in_sight(w: &Win, at: &str) {
    assert!(w.shown(), "{at}: no popup");
    let rect = |id: &str| w.ctx.memory(|m| m.area_rect(Id::new(id.to_owned())));
    let (popup, card) = (rect("ddc.toasts").expect("messages"), rect("ddc.welcome").expect("a card"));
    assert!(!card.intersects(popup), "{at}: card {card:?} under {popup:?}");
    for key in ["start.new", "start.open", "welcome.import", "welcome.tutorial", "welcome.wall"] {
        let label = w.a.sh.cat.t(key);
        let shown = ddc_ui::rtl::display(&label).into_owned();
        let found: Vec<_> = w.seen.iter().filter(|(t, r, _)| (*t == label || *t == shown) && card.contains_rect(*r)).collect();
        assert!(found.iter().any(|(_, _, whole)| *whole), "{at}: {key} not whole, {found:?}, card {card:?}, popup {popup:?}");
    }
}

#[test]
fn update_popup_never_covers_an_open_panel() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    for (size, scale) in [((1366.0, 768.0), 1.0), ((1600.0, 1000.0), 1.0), ((1920.0, 1080.0), 1.25)] {
        for (lang, model) in [(Lang::En, false), (Lang::En, true), (Lang::De, false), (Lang::Ar, false), (Lang::Ar, true)] {
            let mut w = Win::start_as(false, lang, scale);
            w.size = egui::Vec2::from(size) / scale;
            if model {
                house(&mut w.a);
            }
            w.frames(8);
            let at = format!("{lang:?}, {size:?}, scale {scale}, model {model}");
            assert!(w.shown(), "{at}: no popup");
            let popup = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
            let plan = w.a.chrome.fold.canvas.expect("a plan");
            // the panel mirrors with the language; a folded one is a strip of 40 points
            let (left, right) = (plan.left(), w.size.x - plan.right());
            assert!(left.max(right) > 200.0, "{at}: no open panel, plan {plan:?}");
            assert!(right < 60.0 || popup.right() <= plan.right(), "{at}: popup {popup:?} beyond the plan {plan:?}");
            assert!(left < 60.0 || popup.left() >= plan.left(), "{at}: popup {popup:?} beyond the plan {plan:?}");
            if !model {
                card_in_sight(&w, &at);
                let label = w.a.sh.cat.t("empty.props.action");
                let shown = ddc_ui::rtl::display(&label).into_owned();
                let free = |r: &Rect| !popup.intersects(r.expand(8.0));
                let found = w.seen.iter().any(|(t, r, whole)| (*t == label || *t == shown) && *whole && free(r));
                assert!(found, "{at}: {label} not free, popup {popup:?}");
            }
        }
    }
}

/// The card of the assistant takes the corner of the plan: the popup clears it and the panel.
#[test]
fn update_popup_clears_the_assistant_and_an_open_panel() {
    use ddc_app::ai::ui::card;
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    for size in [egui::vec2(1600.0, 1000.0), egui::vec2(1920.0, 1080.0)] {
        let mut w = Win::start(false);
        w.size = size;
        house(&mut w.a);
        w.a.prefs.ai_panel_open = true;
        w.frames(12);
        assert!(w.shown(), "{size:?}: no popup");
        let popup = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
        let plan = w.a.chrome.fold.canvas.expect("a plan");
        let cover = card::cover().expect("the card of the assistant");
        assert!(size.x - plan.right() > 200.0, "{size:?}: no open panel, plan {plan:?}");
        assert!(popup.right() <= plan.right(), "{size:?}: popup {popup:?} beyond the plan {plan:?}");
        assert!(!popup.intersects(cover), "{size:?}: popup {popup:?} on the card {cover:?}");
    }
    // where nothing fits beside or above, the popup still stays in its room
    let room = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1085.0, 768.0));
    let input = Rect::from_min_max(egui::pos2(240.0, 60.0), egui::pos2(1060.0, 700.0));
    let at = ddc_ui::widgets::toasts::corner(room, 50.0, egui::vec2(406.0, 100.0), &[input]);
    assert!(at.x <= room.right() && at.y <= room.bottom(), "{at:?}");
}

/// At 1366 x 768 with the panel open the popup covers nothing of the assistant, wherever that
/// stands; in the middle of the plan only the title fits, and it still opens and closes.
#[test]
fn update_popup_is_one_line_where_the_assistant_leaves_no_room() {
    use ddc_app::ai::ui::{card, demo};
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for (place, line) in [("at12", false), ("at354", true), ("pinned", false), ("collapsed", false)] {
            let mut w = Win::start_as(false, lang, 1.0);
            w.size = egui::vec2(1366.0, 768.0);
            house(&mut w.a);
            demo::seed(&mut w.a, &format!("{place}:empty")).expect("a conversation");
            w.frames(12);
            let at = format!("{lang:?}, {place}");
            assert!(w.shown(), "{at}: no popup");
            let popup = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
            let plan = w.a.chrome.fold.canvas.expect("a plan");
            let right = if w.size.x - plan.right() < 60.0 { w.size.x } else { plan.right() };
            assert!(popup.left() >= plan.left() && popup.right() <= right, "{at}: popup {popup:?} beyond the plan {plan:?}");
            let keep = card::toast_keep();
            assert!(place == "pinned" || !keep.is_empty(), "{at}: no assistant");
            for k in keep {
                assert!(!popup.intersects(k), "{at}: popup {popup:?} on {k:?}");
            }
            assert_eq!(popup.width() < 300.0, line, "{at}: popup {popup:?}");
            if line {
                w.click_whats_new();
                assert!(update::dialog_open() && !w.shown(), "{at}: the title does not open the news");
                w.escape();
                let mut w = Win::start_as(false, lang, 1.0);
                w.size = egui::vec2(1366.0, 768.0);
                house(&mut w.a);
                demo::seed(&mut w.a, "at354:empty").expect("a conversation");
                w.frames(12);
                w.click_cross();
                assert!(!w.shown(), "{at}: the cross does not close it");
            }
        }
    }
}

/// New, Open and Import are whole and under no message.
fn buttons_free(w: &Win, at: &str) {
    assert!(w.shown() && w.a.sh.toasts.live.len() == 2, "{at}: the popup and a message");
    let rect = |id: &str| w.ctx.memory(|m| m.area_rect(Id::new(id.to_owned())));
    let (stack, card) = (rect("ddc.toasts").expect("messages"), rect("ddc.welcome").expect("a card"));
    for key in ["start.new", "start.open", "welcome.import"] {
        let label = w.a.sh.cat.t(key);
        let shown = ddc_ui::rtl::display(&label).into_owned();
        let free = |r: &Rect| card.contains_rect(*r) && !stack.intersects(r.expand(8.0));
        let found = w.seen.iter().any(|(t, r, whole)| (*t == label || *t == shown) && *whole && free(r));
        assert!(found, "{at}: {key} not free, card {card:?}, messages {stack:?}");
    }
}

#[test]
fn update_popup_never_covers_the_card_of_an_empty_model() {
    let _g = alone();
    stored(NEWER, Freq::Startup, "");
    let low = ddc_app::win_geom::MIN;
    let some: &[Lang] = &[Lang::En, Lang::De, Lang::Ar];
    for (size, scale, langs) in [
        (egui::vec2(1366.0, 768.0) / 1.5, 1.5, Lang::ALL),
        (egui::vec2(low.0, low.1), 1.0, Lang::ALL),
        (egui::vec2(1280.0, 720.0) / 1.5, 1.5, some),
        (egui::vec2(1600.0, 1000.0) / 1.5, 1.5, some),
        (egui::vec2(1366.0, 768.0), 1.0, some),
        (egui::vec2(1600.0, 1000.0), 1.0, some),
    ] {
        let mut w = Win::start_as(false, Lang::En, scale);
        w.size = size;
        for lang in langs {
            w.a.set_lang(*lang);
            w.frames(6);
            card_in_sight(&w, &format!("{lang:?}, {size:?}, scale {scale}"));
        }
        // a passing message over the popup leaves the three buttons free too
        for lang in some {
            w.a.set_lang(*lang);
            w.frames(6);
            w.a.sh.toasts.push(ddc_ui::notify::Level::Info, "Saved", None);
            w.frames(6);
            buttons_free(&w, &format!("{lang:?}, {size:?}, scale {scale}, with a message"));
            w.a.sh.toasts.live.retain(update::is_popup);
        }
        // closing the popup is not a click beside the card
        w.a.set_lang(Lang::En);
        w.frames(6);
        w.click_cross();
        w.frames(6);
        assert!(!w.shown() && w.a.plan.welcome, "{size:?}: the card stays");
    }
}

/// The line about the check at start, on the page or in the corner.
fn told(w: &Win) -> bool {
    let line = w.a.sh.cat.t("update_check.start_line");
    assert!(line.contains("GitHub") && line.contains(&w.a.sh.cat.t("update_check.toast.off")));
    w.texts.iter().any(|t| *t == line)
}

fn note(w: &Win) -> bool {
    w.a.sh.toasts.live.iter().any(update::is_note)
}

/// A start in a person's window whose requests never leave; no newer version is known.
fn person(start_screen: bool) -> Win {
    let _ = std::fs::remove_file(folder().join("update_notes.json"));
    PERSON.store(true, SeqCst);
    let w = Win::start(start_screen);
    PERSON.store(false, SeqCst);
    w
}

/// Whether a request starts once the delay is over; never before that.
fn asks_now(w: &mut Win) -> bool {
    w.frames(3);
    w.t += update::AUTO_DELAY_SECS as f64 - 5.0;
    w.frames(3);
    assert!(!update::checking(), "asked before the delay was over");
    w.t += 5.0;
    w.frames(3);
    update::checking()
}

#[test]
fn update_first_request_waits_for_the_line_on_the_start_screen() {
    let _g = alone();
    // a new user, and one whom this version switched on although an older one checked by hand
    for old in [false, true] {
        left(old.then_some(Freq::Never), false);
        let _ = std::fs::remove_file(folder().join("update_told.txt"));
        let mut w = person(true);
        w.frames(3);
        assert!(told(&w) && !note(&w), "old {old}: {:?}", w.texts);
        assert!(!update::checking());
        w.a.chrome.start.open = false;
        assert!(asks_now(&mut w), "old {old}: told, now it may ask");
        assert!(!told(&w) && !note(&w), "old {old}: once is enough");
        update::finish(Outcome { status: Status::Current, unfit_below: None }, false);
        w.away_and_back();
        assert!(!told(&w), "old {old}: after the first check");
        // the second start says nothing and asks when it is due
        std::fs::remove_file(folder().join("update_net.txt")).unwrap();
        left(None, false);
        let mut w = person(true);
        w.frames(3);
        assert!(!told(&w), "old {old}: second start");
        w.a.chrome.start.open = false;
        assert!(asks_now(&mut w) && !note(&w), "old {old}: second start");
    }
}

#[test]
fn update_first_request_waits_for_the_line_after_a_start_with_a_file() {
    let _g = alone();
    left(None, false);
    let mut w = person(false);
    assert!(note(&w), "in the corner");
    assert!(!update::checking(), "asked before the line was seen");
    assert!(asks_now(&mut w), "told, now it may ask");
    assert!(told(&w) && note(&w), "it stays until it is closed: {:?}", w.texts);
    assert_eq!(w.ctx.memory(|m| m.focused()), None, "it took the keyboard");
    w.frames(10);
    w.click_cross();
    w.frames(5);
    assert!(!told(&w) && !note(&w), "closed");
    w.away_and_back();
    assert!(!told(&w), "closed, then the start screen");
    // the second start
    left(None, false);
    let mut w = person(false);
    assert!(!note(&w) && !told(&w), "second start");
    assert!(asks_now(&mut w), "second start");
    // a tool in use: the line waits, and the request with it
    std::fs::remove_file(folder().join("update_told.txt")).unwrap();
    left(None, false);
    let mut w = person(true);
    std::fs::remove_file(folder().join("update_told.txt")).unwrap();
    update::restart();
    update::rehearse();
    w.a.chrome.start.open = false;
    house(&mut w.a);
    w.a.run("arch.wall");
    assert!(!asks_now(&mut w) && !note(&w), "during a tool");
    (0..4).for_each(|_| w.escape());
    assert!(note(&w), "after the tool");
    assert!(!update::checking(), "the delay counts from the telling");
    assert!(asks_now(&mut w), "after the tool");
    // its button leads to the settings
    w.frames(10);
    w.click_choice(update::CMD_NOTE);
    assert_eq!(w.a.settings_page, PAGE_ABOUT);
    assert!(!note(&w));
}

#[test]
fn update_line_waits_for_the_card_of_an_empty_model() {
    let _g = alone();
    let card = |w: &Win| {
        let lead = w.a.sh.cat.t("welcome.lead");
        w.texts.iter().any(|t| *t == lead)
    };
    // two runs in which only the card is used: not told, and nothing is asked
    for run in 0..2 {
        let mut w = card_only();
        assert!(card(&w), "run {run}: {:?}", w.texts);
        assert!(!asks_now(&mut w) && !note(&w) && !told(&w), "run {run}");
        assert!(!folder().join("update_told.txt").exists(), "run {run}: it counts as told");
    }
    // the same run goes on with a model: now it is told, and then it asks
    let mut w = card_only();
    assert!(!asks_now(&mut w));
    house(&mut w.a);
    w.frames(3);
    assert!(!card(&w) && note(&w) && told(&w), "{:?}", w.texts);
    assert!(!update::checking(), "the delay counts from the telling");
    assert!(asks_now(&mut w));
    // or the next start opens a file
    let _ = card_only();
    let mut w = person(false);
    w.frames(3);
    assert!(note(&w) && told(&w), "{:?}", w.texts);
}

/// A new user who was never told starts with an empty model and no start screen.
fn card_only() -> Win {
    left(None, false);
    let mut w = person(true);
    let _ = std::fs::remove_file(folder().join("update_told.txt"));
    update::restart();
    update::rehearse();
    w.a.chrome.start.open = false;
    w.frames(3);
    w
}

/// The editor paints a picture for the assistant, in a window whose clock stands at `t`.
fn picture(t: f64) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "picture".into());
    a.prefs.onboarded = true;
    a.prefs.first_run_done = true;
    a.chrome.start.open = false;
    house(&mut a);
    let ctx = ddc_ui::theme::headless_ctx();
    ddc_app::ai::render_off::as_captured(|| {
        for i in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                time: Some(t + 0.05 * i as f64),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        }
    });
}

#[test]
fn update_delay_ignores_the_clock_of_a_picture() {
    let _g = alone();
    // a picture whose clock is far ahead does not end the delay
    left(None, false);
    let mut w = person(false);
    w.frames(3);
    assert!(told(&w));
    picture(1.0e6);
    assert!(!update::checking(), "a picture asked");
    assert!(asks_now(&mut w));
    // and one before the first frame of the window does not begin it
    left(None, false);
    let mut w = person(false);
    update::restart();
    update::rehearse();
    picture(0.0);
    w.t = 5000.0;
    assert!(asks_now(&mut w));
}

#[test]
fn update_line_is_not_for_whoever_chose() {
    let _g = alone();
    for start_screen in [false, true] {
        for freq in [Freq::Startup, Freq::Weekly, Freq::Never] {
            left(Some(freq), true);
            let mut w = person(start_screen);
            w.frames(3);
            assert!(!told(&w) && !note(&w), "{freq:?} was chosen, start screen {start_screen}");
            w.a.chrome.start.open = false;
            assert_eq!(asks_now(&mut w), freq != Freq::Never, "{freq:?}, start screen {start_screen}");
            assert!(!folder().join("update_told.txt").exists());
        }
    }
}

#[test]
fn update_line_stands_in_the_first_start_steps() {
    let _g = alone();
    left(None, false);
    let mut w = person(true);
    let _ = std::fs::remove_file(folder().join("update_told.txt"));
    update::restart();
    update::rehearse();
    w.a.open_onboarding(ddc_app::shell::onboard::STEP_FOCUS);
    w.frames(20);
    assert!(!folder().join("update_told.txt").exists(), "the page behind the steps is not seen");
    w.a.open_onboarding(ddc_app::shell::onboard::STEP_MENU);
    w.frames(20);
    assert!(told(&w), "{:?}", w.texts);
    assert!(folder().join("update_told.txt").exists());
    update::set_freq(Freq::Never);
    w.frames(3);
    assert!(!told(&w), "checks are off");
}

#[test]
fn update_line_fits_the_corner_in_long_languages() {
    let _g = alone();
    for lang in [Lang::En, Lang::De, Lang::Fr, Lang::It, Lang::El, Lang::Fil] {
        left(None, false);
        let _ = std::fs::remove_file(folder().join("update_told.txt"));
        let _ = std::fs::remove_file(folder().join("update_notes.json"));
        PERSON.store(true, SeqCst);
        let mut w = Win::start_as(false, lang, 1.5);
        PERSON.store(false, SeqCst);
        w.frames(5);
        assert!(note(&w) && told(&w), "{lang:?}: cut in {:?}", w.texts);
    }
}

/// The note keeps to the plan as the popup does: the buttons of an open panel stay free.
#[test]
fn update_note_never_covers_an_open_panel() {
    use ddc_app::ai::ui::{card, demo};
    let _g = alone();
    let mut bad: Vec<String> = vec![];
    let mut need = |ok: bool, why: String| {
        if !ok {
            bad.push(why);
        }
    };
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for place in ["", "at354"] {
            let at = format!("{lang:?}, assistant {place:?}");
            left(None, false);
            for f in ["update_told.txt", "update_notes.json"] {
                let _ = std::fs::remove_file(folder().join(f));
            }
            PERSON.store(true, SeqCst);
            let mut w = Win::start_as(false, lang, 1.0);
            PERSON.store(false, SeqCst);
            w.size = egui::vec2(1366.0, 768.0);
            if !place.is_empty() {
                demo::seed(&mut w.a, &format!("{place}:empty")).expect("a conversation");
            }
            w.frames(12);
            assert!(note(&w), "{at}: no note");
            let r = w.ctx.memory(|m| m.area_rect(Id::new("ddc.toasts"))).expect("messages");
            let plan = w.a.chrome.fold.canvas.expect("a plan");
            let (left, right) = (plan.left(), w.size.x - plan.right());
            need(left.max(right) > 200.0, format!("{at}: no open panel, plan {plan:?}"));
            need(right < 60.0 || r.right() <= plan.right(), format!("{at}: note {r:?} beyond the plan {plan:?}"));
            need(left < 60.0 || r.left() >= plan.left(), format!("{at}: note {r:?} beyond the plan {plan:?}"));
            for key in ["view_props.template", "view_props.scale"] {
                let name = w.a.sh.cat.t(key);
                let shown = ddc_ui::rtl::display(&name).into_owned();
                let rows: Vec<_> = w.plain.iter().filter(|(t, ..)| *t == name || *t == shown).collect();
                let whole = |(_, t, clip, elided): &&(String, Rect, Rect, bool)| {
                    !*elided && clip.expand(0.5).contains_rect(*t) && !r.intersects(t.expand(8.0))
                };
                need(rows.iter().any(whole), format!("{at}: {name} not whole and free, (text, rect, clip, elided) {rows:?}, note {r:?}"));
            }
            for key in ["view_props.fit_label", "empty.props_model.action"] {
                let label = w.a.sh.cat.t(key);
                let shown = ddc_ui::rtl::display(&label).into_owned();
                let free = |t: &Rect| !r.intersects(t.expand(8.0));
                let found: Vec<_> = w.seen.iter().filter(|(t, ..)| *t == label || *t == shown).collect();
                need(found.iter().any(|(_, t, whole)| *whole && free(t)), format!("{at}: {key} not free, {found:?}, note {r:?}"));
            }
            if place.is_empty() {
                continue;
            }
            for k in card::toast_keep() {
                need(!r.intersects(k), format!("{at}: note {r:?} on {k:?}"));
            }
            // narrow, and still every word of it and its button
            need(r.width() < 300.0, format!("{at}: note {r:?}"));
            need(lang.is_rtl() || told(&w), format!("{at}: cut in {:?}", w.texts));
            w.click_choice(update::CMD_NOTE);
            need(w.a.settings_page == PAGE_ABOUT, format!("{at}: the button opens page {}", w.a.settings_page));
        }
    }
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}
