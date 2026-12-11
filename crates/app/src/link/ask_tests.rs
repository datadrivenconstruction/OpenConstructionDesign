// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Nothing reaches an ERP before the user said yes to its address, whatever the way in.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ddc_link::mock::MockErp;
use ddc_link::{store_id, ErpUrl, MemoryTokens, Secret};
use ddc_ui::Lang;

use super::{ask, panel};
use crate::shell::EditorApp;

fn app(on: bool) -> EditorApp {
    crate::layout_contract::own_folder();
    let mut a = crate::layout_contract::app_in(Lang::En);
    a.prefs.erp_link = on;
    a.erp.tokens = panel::Tokens(Arc::new(MemoryTokens::new()));
    a
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_ask_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn link(erp: &MockErp, dir: &Path) -> PathBuf {
    let f = dir.join("project.ddclink");
    std::fs::write(&f, erp.link_file("new", None)).unwrap();
    f
}

/// Connections and requests that reached the server.
fn asks(erp: &MockErp) -> usize {
    let st = erp.state();
    st.connections + st.requests.len()
}

/// Frames for a while: a worker started by mistake gets its time.
pub(crate) fn wait(a: &mut EditorApp) {
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_millis(600);
    while Instant::now() < end || panel::busy(a) {
        assert!(end.elapsed() < Duration::from_secs(60), "the worker never came back");
        panel::frame_work(a, &ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn opened(a: &mut EditorApp, f: &Path) {
    assert!(panel::take_links(a, vec![f.to_path_buf()]).is_empty());
}

#[test]
fn a_link_file_contacts_nobody_before_yes_and_after_no() {
    for on in [false, true] {
        let (erp, d) = (MockErp::start(), folder(&format!("no{on}")));
        let f = link(&erp, &d);
        let mut a = app(on);
        opened(&mut a, &f);
        wait(&mut a);
        assert_eq!(asks(&erp), 0, "setting {on}: nothing before the answer");
        assert_eq!(ask::asked(&a), Some(erp.url.as_str()), "setting {on}: the address is shown");
        ask::answer(&mut a, false);
        wait(&mut a);
        assert_eq!(asks(&erp), 0, "setting {on}: nothing after a no");
        assert!(!panel::linked(&a) && ask::asked(&a).is_none());
        assert!(f.is_file(), "the link stays for later");
        assert_eq!(a.prefs.erp_link, on);
        // the same counter sees a yes
        opened(&mut a, &f);
        ask::answer(&mut a, true);
        wait(&mut a);
        assert!(asks(&erp) > 0 && panel::linked(&a), "setting {on}: yes connects");
        assert!(a.prefs.erp_link);
        let st = erp.state();
        assert!(st.uploads.is_empty(), "no model data before Send");
        for q in &st.requests {
            let p = q.path.split('?').next().unwrap_or_default();
            assert!(["/exchange", "/context", "/lock"].iter().any(|e| p.ends_with(e)), "{} {p}", q.method);
        }
    }
}

#[test]
fn a_changed_link_file_asks_again_and_no_server_is_contacted() {
    let (one, two, d) = (MockErp::start(), MockErp::start(), folder("changed"));
    let f = link(&one, &d);
    let mut a = app(true);
    opened(&mut a, &f);
    link(&two, &d);
    ask::answer(&mut a, true);
    wait(&mut a);
    assert_eq!((asks(&one), asks(&two)), (0, 0));
    assert_eq!(ask::asked(&a), Some(two.url.as_str()), "the new address is asked");
    ask::answer(&mut a, true);
    wait(&mut a);
    assert_eq!(asks(&one), 0);
    assert!(asks(&two) > 0);
}

#[test]
fn connecting_a_known_folder_asks_too() {
    let (erp, other, d) = (MockErp::start(), MockErp::start(), folder("resume"));
    let f = link(&erp, &d);
    let mut a = app(true);
    opened(&mut a, &f);
    ask::answer(&mut a, true);
    wait(&mut a);
    let work = a.erp.session.take().expect("connected").work.clone();
    let before = asks(&erp);
    assert!(before > 0);
    panel::ask_resume(&mut a, work.clone());
    wait(&mut a);
    assert_eq!(asks(&erp), before, "nothing before the answer");
    assert_eq!(ask::asked(&a), Some(erp.url.as_str()));
    ask::answer(&mut a, false);
    wait(&mut a);
    assert_eq!(asks(&erp), before, "nothing after a no");
    // a key for the other server lies in the store: only the question stands before it
    let id = store_id(&ErpUrl::parse(&other.url).unwrap(), &other.project_id);
    a.erp.tokens.0.set(&id, &Secret::new("test")).unwrap();
    // the folder names another server while the question is open
    panel::ask_resume(&mut a, work.clone());
    let p = work.join("link.json");
    let kept = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, kept.replace(&erp.url, &other.url)).unwrap();
    ask::answer(&mut a, true);
    wait(&mut a);
    assert_eq!((asks(&erp), asks(&other)), (before, 0));
    assert_eq!(ask::asked(&a), Some(other.url.as_str()), "the new address is asked");
    ask::answer(&mut a, false);
    std::fs::write(&p, kept).unwrap();
    panel::ask_resume(&mut a, work);
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(asks(&erp) > before && panel::linked(&a), "yes connects");
    assert_eq!(asks(&other), 0);
}

#[test]
fn an_open_question_is_never_replaced() {
    let mut a = app(true);
    assert!(ask::before_connect(&mut a, "https://one.example", "erp_ask.resume", |a| a.prefs.erp_link = false));
    assert!(!ask::before_connect(&mut a, "https://two.example", "erp_ask.resume", |_| panic!("not asked")));
    assert_eq!(ask::asked(&a), Some("https://one.example"));
    ask::answer(&mut a, true);
    assert!(!a.prefs.erp_link, "the first one ran");
    ask::answer(&mut a, true);
}

#[test]
fn enter_does_not_answer_and_esc_is_a_no() {
    let mut a = app(true);
    ask::before_connect(&mut a, "https://one.example", "erp_ask.resume", |_| panic!("no yes was given"));
    let (ctx, mut th) = crate::layout_contract::driven_ctx();
    let id = egui::Id::new(("ddc.modal", "erp.consent"));
    let mut frame = |key: Option<egui::Key>| {
        let press = |k| {
            let e = |pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            vec![e(true), e(false)]
        };
        let events = key.map(press).unwrap_or_default();
        crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |c| ask::window(&mut a, c));
        ask::asked(&a).is_some()
    };
    for k in [None, None, Some(egui::Key::Enter), None] {
        assert!(frame(k), "Enter leaves the question open");
    }
    frame(Some(egui::Key::Escape));
    assert!(!frame(None), "Esc closes it");
}

#[test]
fn the_window_shows_the_whole_address_in_every_language() {
    for lang in [Lang::Ar, Lang::De, Lang::En, Lang::Es, Lang::Ja] {
        let mut a = crate::layout_contract::app_in(lang);
        let p = panel::consent_layout_probe(&mut a);
        assert!(p.text.iter().any(|t| t.contains("https://erp.example.org:8443/design")), "{lang:?}: {:?}", p.text);
        assert!(p.elided.is_empty(), "{lang:?}: {:?}", p.elided);
    }
}

/// Cancel keeps the user's own project: it must never be sent as the ERP project.
#[test]
fn unsaved_work_that_stays_open_is_not_linked() {
    for discard in [false, true] {
        let (erp, d) = (MockErp::start(), folder(&format!("kept{discard}")));
        let f = link(&erp, &d);
        let mut a = app(true);
        let op = crate::editor::OpFn(Arc::new(|m: &mut ddc_model::Model| m.add_level("mine", 9.0).map(|_| ())));
        a.ed.run_op(op).unwrap();
        assert!(a.ed.is_dirty(), "unsaved work");
        opened(&mut a, &f);
        ask::answer(&mut a, true);
        let ctx = egui::Context::default();
        let end = Instant::now() + Duration::from_secs(60);
        while !a.project_ui.modal() {
            assert!(Instant::now() < end, "the unsaved work was never asked about");
            panel::frame_work(&mut a, &ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        panel::frame_work(&mut a, &ctx);
        assert!(!panel::linked(&a) && panel::blocked(&a).is_some(), "no sending while undecided");
        crate::project_ui::answer_prompt(&mut a, discard);
        wait(&mut a);
        assert_eq!(panel::linked(&a), discard);
        assert_eq!(panel::blocked(&a).is_none(), discard);
        let freed = erp.state().requests.iter().any(|q| q.method == "DELETE" && q.path.contains("/lock"));
        assert_eq!(freed, !discard, "the project is released when it did not open");
    }
}

pub(crate) fn linked_app(name: &str) -> (MockErp, PathBuf, EditorApp) {
    let (erp, d) = (MockErp::start(), folder(name));
    let f = link(&erp, &d);
    let mut a = app(true);
    opened(&mut a, &f);
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(panel::blocked(&a).is_none(), "{:?}", panel::blocked(&a));
    (erp, d, a)
}

/// Another project in the window: Send is refused at once, then the link is gone.
fn left_by(name: &str, change: impl FnOnce(&mut EditorApp, &Path)) {
    let (erp, d, mut a) = linked_app(name);
    change(&mut a, &d);
    assert!(panel::blocked(&a).is_some(), "the button is blocked before the next frame");
    panel::send(&mut a);
    wait(&mut a);
    assert!(erp.state().uploads.is_empty(), "nothing is uploaded");
    assert!(!panel::linked(&a), "the link has ended");
    let st = erp.state();
    assert!(st.requests.iter().any(|q| q.method == "DELETE" && q.path.contains("/lock")), "released");
}

fn other_file(d: &Path) -> PathBuf {
    let p = d.join("other.ddc");
    crate::editor::Editor::new_in_memory().unwrap().save_project_as(&p).unwrap();
    p
}

#[test]
fn a_new_project_ends_the_link() {
    left_by("new", |a, _| a.ed.new_project().unwrap());
}

#[test]
fn an_opened_project_ends_the_link() {
    left_by("open", |a, d| a.ed.open_project(&other_file(d)).unwrap());
}

#[test]
fn an_import_as_a_new_project_ends_the_link() {
    left_by("import", |a, _| {
        let m = crate::editor::Editor::new_in_memory().unwrap().model;
        a.ed.adopt_untitled(m, None).unwrap();
    });
}

#[test]
fn a_restored_snapshot_ends_the_link() {
    left_by("restore", |a, _| {
        let m = crate::editor::Editor::new_in_memory().unwrap().model;
        a.ed.replace_model(m).unwrap();
    });
}

#[test]
fn a_copy_of_the_linked_file_is_not_linked() {
    left_by("copied", |a, d| {
        let (p, c) = (d.join("mine.ddc"), d.join("copy.ddc"));
        a.ed.save_project_as(&p).unwrap();
        panel::frame_work(a, &egui::Context::default());
        std::fs::copy(&p, &c).unwrap();
        a.ed.open_project(&c).unwrap();
    });
}

#[test]
fn save_as_makes_a_copy_without_a_link() {
    left_by("saveas", |a, d| {
        a.ed.save_project_as(&d.join("mine.ddc")).unwrap();
        panel::frame_work(a, &egui::Context::default());
        assert!(panel::blocked(a).is_none(), "the first save keeps the link");
        a.ed.save_project_as(&d.join("copy.ddc")).unwrap();
    });
}

#[test]
fn a_link_file_of_another_project_ends_the_first_link() {
    let (erp, d, mut a) = linked_app("second");
    let two = MockErp::start();
    opened(&mut a, &link(&two, &d));
    ask::answer(&mut a, true);
    assert!(!panel::linked(&a), "ended before the next connection");
    assert!(erp.state().requests.iter().any(|q| q.method == "DELETE" && q.path.contains("/lock")));
    wait(&mut a);
    assert!(panel::linked(&a));
    assert!(erp.state().uploads.is_empty() && two.state().uploads.is_empty());
}

#[test]
fn a_project_opened_under_the_question_is_not_connected() {
    let (erp, d, mut a) = linked_app("resumed");
    let work = a.erp.session.take().unwrap().work.clone();
    let before = asks(&erp);
    panel::ask_resume(&mut a, work);
    a.ed.open_project(&other_file(&d)).unwrap();
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(!panel::linked(&a));
    assert_eq!(asks(&erp), before);
}

/// The last check stands at the upload, past every button.
#[test]
fn the_upload_takes_only_the_linked_project() {
    let (erp, d, a) = linked_app("upload");
    let uid = super::erp::project_uid(a.ed.model.sql()).expect("a project has its number");
    let s = a.erp.session.as_ref().unwrap();
    let r = s.publish_job(&other_file(&d), None).unwrap().only(uid).run(&mut |_| {});
    assert!(matches!(r, Err(super::erp::Fail::WrongProject)), "{r:?}");
    assert!(erp.state().uploads.is_empty());
}

#[test]
fn the_linked_project_is_sent() {
    let (erp, _d, mut a) = linked_app("sent");
    panel::send(&mut a);
    wait(&mut a);
    assert_eq!(erp.state().uploads.len(), 1, "the counter sees an upload");
    assert!(panel::linked(&a) && panel::blocked(&a).is_none());
}

#[test]
fn a_project_from_the_recent_list_ends_the_link() {
    left_by("recent", |a, d| {
        let p = other_file(d);
        // what a press on a row of the list sets
        a.project_ui.open_request = Some(p.clone());
        let ctx = egui::Context::default();
        let end = Instant::now() + Duration::from_secs(60);
        while a.ed.project.path() != Some(p.as_path()) {
            assert!(Instant::now() < end, "the project never opened");
            let _ = ctx.run(egui::RawInput::default(), |ctx| crate::project_ui::frame(a, ctx));
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

#[test]
fn another_model_in_the_folder_is_not_connected() {
    let (erp, _d, mut a) = linked_app("foreign");
    let work = a.erp.session.take().unwrap().work.clone();
    let p = other_file(&work);
    a.ed.open_project(&p).unwrap();
    let before = asks(&erp);
    panel::ask_resume(&mut a, work);
    assert_eq!(ask::asked(&a), None, "refused without a question");
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(!panel::linked(&a));
    assert_eq!(asks(&erp), before);
}

/// "Check status" reads what the ERP decided about the last package; nothing goes up, the lock stays.
#[test]
fn check_status_shows_the_decision_of_the_erp_and_sends_nothing() {
    let (erp, _d, mut a) = linked_app("status");
    panel::send(&mut a);
    wait(&mut a);
    let s = a.erp.session.as_ref().unwrap();
    let rid = s.revision.as_ref().unwrap().revision_id.clone();
    let l = panel::last_of(s).unwrap();
    assert_eq!((l.status.as_str(), l.sent_at.is_some()), ("shared", true), "{l:?}");
    erp.accept(&rid);
    let uploads = erp.state().uploads.len();
    panel::check_status(&mut a);
    assert!(panel::busy(&a), "the ERP is read on the worker");
    wait(&mut a);
    let l = panel::last_of(a.erp.session.as_ref().unwrap()).unwrap();
    assert_eq!(l.status, "published", "{l:?}");
    assert_eq!(erp.state().uploads.len(), uploads, "nothing is uploaded");
    assert!(panel::blocked(&a).is_none(), "the lock is still ours");
    erp.reject(&rid);
    panel::check_status(&mut a);
    wait(&mut a);
    assert_eq!(panel::last_of(a.erp.session.as_ref().unwrap()).unwrap().status, "rejected");
}

/// Review before any check: one press checks, and the list of what goes opens by itself.
#[test]
fn review_checks_first_and_then_opens_the_list_by_itself() {
    let (_erp, _d, mut a) = linked_app("review");
    a.ed.set_mode(crate::wall_tool::Mode::Rect);
    a.ed.handle(crate::wall_tool::Event::Press(ddc_geom::v2(0.0, 0.0)));
    a.ed.handle(crate::wall_tool::Event::Release(ddc_geom::v2(4.0, 3.0)));
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    assert!(a.erp_page.report.is_none());
    crate::erp_panel::press_review(&mut a);
    assert!(a.erp_page.checking() && !a.erp_page.review, "the press starts the check");
    crate::erp_panel::press_review(&mut a);
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(60);
    while a.erp_page.checking() {
        assert!(Instant::now() < end, "the check does not finish");
        std::thread::sleep(Duration::from_millis(5));
        crate::erp_panel::frame(&mut a, &ctx);
    }
    assert!(a.erp_page.review, "the list opened when the check ended: {:?}", crate::erp_panel::send_reason(&a));
    assert!(!panel::busy(&a), "opening the list sends nothing");
}
