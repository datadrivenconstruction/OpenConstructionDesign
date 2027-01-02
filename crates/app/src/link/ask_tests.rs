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
    while Instant::now() < end || (panel::busy(a) && !panel::choosing(a)) || panel::closing(a) {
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
    wait(&mut a);
    assert!(erp.state().requests.iter().any(|q| q.method == "DELETE" && q.path.contains("/lock")));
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

/// A drawing placed a moment ago is in the file that is sent, without a Save or an autosave first.
#[test]
fn a_drawing_just_placed_is_saved_with_the_send() {
    let (_erp, _d, mut a) = linked_app("drawing");
    let doc = ddc_io::drawing_model::fixture::sample_plan(0);
    a.plan.drawings.add(&doc, "d1", None, 1, None, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
    panel::send(&mut a);
    let f = a.ed.project.path().expect("sending saves the project").to_path_buf();
    assert_eq!(ddc_model::saved_underlays(&f).unwrap().0, 1);
    assert!(!a.ed.is_dirty());
    wait(&mut a);
}

/// The ERP took the revision but its answer was lost: sending again finds it, never makes a second.
#[test]
fn a_lost_answer_and_a_second_send_make_one_revision() {
    let (erp, _d, mut a) = linked_app("lost");
    *panel::message(&mut a) = "first".into();
    erp.state().lose_reply = true;
    panel::send(&mut a);
    wait(&mut a);
    assert_eq!(erp.state().revisions.len(), 1, "the ERP has it");
    assert!(a.erp.session.as_ref().unwrap().revision.is_none(), "nobody here knows it yet");
    panel::send(&mut a);
    wait(&mut a);
    let st = erp.state();
    assert_eq!(st.revisions.len(), 1, "no second revision");
    assert_eq!(st.requests.iter().filter(|q| q.method == "POST" && q.path.ends_with("/revisions")).count(), 1, "sent once");
    drop(st);
    let s = a.erp.session.as_ref().unwrap();
    assert_eq!(s.revision.as_ref().map(|r| r.number), Some(1));
    assert!(super::queue::list(&s.work).is_empty() && panel::message(&mut a).is_empty());
}

/// The ERP kept the revision, but a proxy answered with a page of its own.
#[test]
fn an_unclear_answer_and_a_second_send_make_one_revision() {
    for status in [502, 201] {
        let (erp, _d, mut a) = linked_app(&format!("proxy{status}"));
        erp.state().proxy_reply = Some(status);
        panel::send(&mut a);
        wait(&mut a);
        assert_eq!(erp.state().revisions.len(), 1, "the ERP has it");
        panel::send(&mut a);
        wait(&mut a);
        assert_eq!(erp.state().revisions.len(), 1, "{status}: no second revision");
        let s = a.erp.session.as_ref().unwrap();
        assert_eq!(s.revision.as_ref().map(|r| r.number), Some(1), "{status}");
        assert!(super::queue::list(&s.work).is_empty());
    }
}

/// A published revision with the person's version of it in the work folder, asked for again from a
/// new project: the question between the two is open. With the app, the file, its bytes and the
/// project that was open before the link file.
pub(crate) fn asked(name: &str) -> (MockErp, EditorApp, std::path::PathBuf, Vec<u8>, u64) {
    let (erp, mut a) = foldered(name);
    panel::send(&mut a);
    wait(&mut a);
    let (work, id) = {
        let s = a.erp.session.as_ref().unwrap();
        (s.work.clone(), s.revision.as_ref().unwrap().revision_id.clone())
    };
    let mine = work.join("R1.ddc");
    a.ed.save_project_as(&mine).unwrap();
    a.ed.try_add_level("Roof", 19.5).unwrap();
    a.ed.save_project().unwrap();
    let saved = std::fs::read(&mine).unwrap();
    // the window goes to a new project, the link file asks for revision 1
    a.ed.new_project().unwrap();
    wait(&mut a);
    let before = a.ed.project_id();
    let f = work.join("open.ddclink");
    std::fs::write(&f, erp.link_file("open", Some(&id))).unwrap();
    opened(&mut a, &f);
    ask::answer(&mut a, true);
    wait(&mut a);
    (erp, a, mine, saved, before)
}

/// The person's version of a revision or a fresh copy: each button opens its own file, and
/// Cancel leaves the open project as it is.
#[test]
fn the_person_picks_the_own_version_or_a_fresh_one() {
    for pick in [Some(panel::Pick::Mine), Some(panel::Pick::Again), None] {
        let (_erp, mut a, mine, saved, before) = asked(&format!("own{pick:?}"));
        assert!(panel::choosing(&a) && !panel::linked(&a), "{pick:?}: the person is asked");
        assert_eq!(a.ed.project_id(), before, "nothing opened yet");
        panel::choose(&mut a, pick);
        let ctx = egui::Context::default();
        let end = Instant::now() + Duration::from_secs(60);
        while pick.is_some() && !panel::linked(&a) {
            assert!(Instant::now() < end, "{pick:?}: the project never opened: {:?}", panel::said(&a));
            let _ = ctx.run(egui::RawInput::default(), |ctx| crate::project_ui::frame(&mut a, ctx));
            panel::frame_work(&mut a, &ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        wait(&mut a);
        let open = a.ed.project.path().map(Path::to_path_buf);
        match pick {
            Some(panel::Pick::Mine) => assert_eq!(open.as_deref(), Some(mine.as_path())),
            Some(panel::Pick::Again) => assert_eq!(open, Some(mine.with_file_name("R1 (2).ddc"))),
            None => assert_eq!(a.ed.project_id(), before),
        }
        assert_eq!(panel::linked(&a), pick.is_some());
        assert!(std::fs::read(&mine).unwrap() == saved, "{pick:?}: the saved changes are whole");
    }
}

/// The ERP does not take the lock back: the person hears of it once.
#[test]
fn a_project_the_erp_did_not_get_back_is_named() {
    let (erp, _d, mut a) = linked_app("keeps");
    erp.state().keep_lock = true;
    panel::disconnect(&mut a);
    wait(&mut a);
    let t = a.sh.cat.t("erp_tab.release_failed");
    let said = |a: &EditorApp| a.sh.toasts.history.iter().filter(|x| x.1 == t).count();
    assert_eq!(said(&a), 1);
    wait(&mut a);
    assert_eq!(said(&a), 1, "once");
}

/// Another ERP refuses its own link: the key of the open project stays.
#[test]
fn a_refused_link_file_leaves_the_key_of_the_open_project() {
    let (_first, mut a) = foldered("twokeys");
    let store = a.erp.tokens.0.clone();
    let mine = a.erp.session.as_ref().unwrap().linked.store_id();
    let (other, d) = (MockErp::start(), folder("twokeys_b"));
    other.state().refuse_tokens = true;
    let f = link(&other, &d);
    opened(&mut a, &f);
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(!panel::linked(&a));
    let theirs = store_id(&ErpUrl::parse(&other.url).unwrap(), &other.project_id);
    assert!(store.get(&theirs).unwrap().is_none(), "the refused key goes");
    assert!(store.get(&mine).unwrap().is_some(), "the other one stays");
}

/// A 401 while reading revisions or work status, or to the heartbeat, ends the saved key too.
#[test]
fn a_key_refused_anywhere_leaves_the_key_store() {
    for way in ["revisions", "status", "heartbeat"] {
        let (erp, mut a) = foldered(&format!("refused_{way}"));
        a.erp_revs.keys = Some(a.erp.tokens.0.clone());
        let store = a.erp.tokens.0.clone();
        let id = a.erp.session.as_ref().unwrap().linked.store_id();
        erp.state().refuse_tokens = true;
        match way {
            "revisions" => crate::erp_revisions::ask(&mut a),
            "status" => crate::erp_progress::ask(&mut a),
            _ => a.erp.session.as_mut().unwrap().beat_every(Duration::from_millis(20)),
        }
        let end = Instant::now() + Duration::from_secs(30);
        while store.get(&id).unwrap().is_some() {
            assert!(Instant::now() < end, "{way}: the key stays");
            reads(&mut a);
        }
    }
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

/// The same project again: its old lock goes back before the new one is taken, never after.
#[test]
fn connecting_again_keeps_the_new_lock() {
    let (erp, _d, mut a) = linked_app("again");
    let work = a.erp.session.as_ref().unwrap().work.clone();
    let p = work.join("model.ddc");
    a.ed.save_project_as(&p).unwrap();
    panel::frame_work(&mut a, &egui::Context::default());
    panel::disconnect(&mut a);
    assert!(!panel::linked(&a));
    panel::ask_resume(&mut a, work);
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(panel::blocked(&a).is_none(), "{:?}", panel::blocked(&a));
    let st = erp.state();
    let locks: Vec<&str> = st.requests.iter().filter(|q| q.path.ends_with("/lock")).map(|q| q.method.as_str()).collect();
    assert_eq!(locks, ["POST", "DELETE", "POST"]);
}

/// A lost project is asked for on the worker, and the page can send again.
#[test]
fn a_lost_project_is_taken_again_without_the_window_waiting() {
    let (_erp, _d, mut a) = linked_app("relock");
    a.erp.session.as_mut().unwrap().lock_lost();
    assert!(panel::blocked(&a).is_some());
    panel::relock(&mut a);
    assert!(panel::busy(&a), "asked on the worker");
    wait(&mut a);
    assert!(panel::blocked(&a).is_none(), "{:?}", panel::blocked(&a));
}

/// The linked project with its file in the work folder: revisions and work status can be read.
pub(crate) fn foldered(name: &str) -> (MockErp, EditorApp) {
    let (erp, _d, mut a) = linked_app(name);
    let work = a.erp.session.as_ref().unwrap().work.clone();
    a.ed.save_project_as(&work.join("model.ddc")).unwrap();
    a.erp_progress.keys = Some(a.erp.tokens.0.clone());
    reads(&mut a);
    (erp, a)
}

/// Frames until nothing is read any more.
fn reads(a: &mut EditorApp) {
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(60);
    for i in 0.. {
        panel::frame_work(a, &ctx);
        crate::erp_revisions::frame(a, &ctx);
        crate::erp_progress::frame(a, &ctx);
        if i > 2 && crate::erp_progress::view(a).is_none() && crate::erp_revisions::view(a).is_none() {
            return;
        }
        assert!(Instant::now() < end, "the reading does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn status_asks(erp: &MockErp) -> usize {
    erp.state().requests.iter().filter(|q| q.path.contains("/element-status")).count()
}

/// An ERP without work status is asked once; after that the button is off and says why. While
/// connected, its address is not asked about a second time.
#[test]
fn an_erp_without_work_status_is_asked_once() {
    let (erp, mut a) = foldered("nostatus");
    erp.state().no_status = true;
    assert_eq!(crate::erp_progress::ask_off(&a), None);
    crate::erp_progress::ask(&mut a);
    assert_eq!(ask::asked(&a), None, "the person said yes to this address already");
    reads(&mut a);
    assert_eq!(status_asks(&erp), 1);
    assert_eq!(crate::erp_progress::ask_off(&a), Some("erp_status.no_route"));
    crate::erp_progress::ask(&mut a);
    reads(&mut a);
    assert_eq!(status_asks(&erp), 1, "not asked again");
}

/// Cancel lets go of a reading at once; the next one works.
#[test]
fn cancel_stops_reading_the_work_status_at_once() {
    let (erp, mut a) = foldered("stopread");
    crate::erp_progress::ask(&mut a);
    panel::frame_work(&mut a, &egui::Context::default());
    assert!(crate::shell::tasks_ui::running(&a), "the task card shows it");
    crate::shell::tasks_ui::cancel(&mut a);
    assert!(crate::erp_progress::view(&a).is_none() && a.erp_progress.book.is_none());
    crate::erp_progress::ask(&mut a);
    reads(&mut a);
    assert!(a.erp_progress.book.is_some());
    assert!(status_asks(&erp) >= 1);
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
    crate::erp_panel::review(&mut a);
    assert!(a.erp_page.checking() && !a.erp_page.review, "the press starts the check");
    crate::erp_panel::review(&mut a);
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

/// The ERP tab through a whole connection: on, project lost, off, and on again.
#[test]
fn the_erp_tab_follows_the_connection() {
    use crate::erp_tab::{self, tests::{on_tab, shown}, At};
    let (_erp, mut a) = foldered("tab");
    let name = a.erp.session.as_ref().unwrap().ctx.project.name.clone();
    on_tab(&mut a);
    assert_eq!(erp_tab::at(&a), At::Connected);
    let left: Vec<&str> = erp_tab::COMMANDS.into_iter().filter(|id| !shown(&a).contains(id)).collect();
    assert_eq!(left, [erp_tab::CMD_CONNECT, erp_tab::CMD_GET]);
    assert!(a.sh.ribbon.note.as_ref().unwrap().1.contains(&name), "the project is named");
    for id in [erp_tab::CMD_REVIEW, erp_tab::CMD_LAST, erp_tab::CMD_REVISIONS, erp_tab::CMD_OPEN, erp_tab::CMD_DISCONNECT] {
        assert_eq!(a.sh.ribbon.blocked.get(id), None, "{id}");
    }
    a.erp.session.as_mut().unwrap().lock_lost();
    on_tab(&mut a);
    let why = a.sh.ribbon.blocked.get(erp_tab::CMD_REVIEW).cloned().expect("a lost project cannot be sent to");
    assert!(why.contains(' ') && !why.contains("erp."), "{why}");
    assert!(a.run(erp_tab::CMD_DISCONNECT));
    wait(&mut a);
    on_tab(&mut a);
    assert_eq!(erp_tab::at(&a), At::Known);
    assert!(shown(&a).contains(erp_tab::CMD_CONNECT) && !shown(&a).contains(erp_tab::CMD_DISCONNECT));
    // no link file is needed, and the address is asked as always
    assert!(a.run(erp_tab::CMD_CONNECT));
    wait(&mut a);
    assert!(ask::asked(&a).is_some());
    ask::answer(&mut a, true);
    wait(&mut a);
    assert_eq!(erp_tab::at(&a), At::Connected);
}

/// A key store that keeps what it should delete.
struct Stuck(MemoryTokens);

impl ddc_link::TokenStore for Stuck {
    fn get(&self, id: &str) -> Result<Option<Secret>, ddc_link::LinkError> {
        self.0.get(id)
    }
    fn set(&self, id: &str, token: &Secret) -> Result<(), ddc_link::LinkError> {
        self.0.set(id, token)
    }
    fn remove(&self, _: &str) -> Result<(), ddc_link::LinkError> {
        Err(ddc_link::LinkError::Store("refused".into()))
    }
}

/// The saved key goes on a press, and a store that refuses is named without the key.
#[test]
fn the_saved_access_key_can_be_removed() {
    let (_erp, mut a) = foldered("dropkey");
    let id = a.erp.session.as_ref().unwrap().linked.store_id();
    let store = a.erp.tokens.0.clone();
    let key = store.get(&id).unwrap().expect("kept for the next connection");
    panel::hang_up(&mut a);
    wait(&mut a);
    assert!(store.get(&id).unwrap().is_some(), "Disconnect keeps it");
    panel::drop_key(&mut a);
    assert!(store.get(&id).unwrap().is_none());
    let stuck = Stuck(MemoryTokens::new());
    ddc_link::TokenStore::set(&stuck, &id, &key).unwrap();
    a.erp.tokens = panel::Tokens(Arc::new(stuck));
    panel::drop_key(&mut a);
    assert_eq!(panel::said(&a), Some(a.sh.cat.t("erp_tab.key.kept").as_str()));
    let work = a.ed.project.path().unwrap().parent().unwrap().to_path_buf();
    std::fs::write(work.join("link.json"), "{").unwrap();
    panel::drop_key(&mut a);
    assert!(panel::said(&a).unwrap().contains("link.json"), "{:?}", panel::said(&a));
}

/// Without its key the known project needs a new link file: Connect asks for one.
#[test]
fn connect_without_a_key_takes_a_new_link_file() {
    let (erp, mut a) = foldered("nokey");
    let d = folder("nokey_link");
    panel::hang_up(&mut a);
    wait(&mut a);
    panel::drop_key(&mut a);
    crate::file_pick::script_picks(vec![link(&erp, &d)]);
    panel::connect_known(&mut a);
    crate::file_pick::clear_script();
    assert_eq!(ask::asked(&a), Some(erp.url.as_str()));
    ask::answer(&mut a, true);
    wait(&mut a);
    assert!(panel::linked(&a), "{:?}", panel::said(&a));
}

/// After a send the check compares with what was sent: nothing first, then the new walls.
#[test]
fn the_check_after_a_send_shows_what_is_new() {
    let (erp, mut a) = foldered("since");
    let room = |a: &mut EditorApp, x: f64| {
        a.ed.set_mode(crate::wall_tool::Mode::Rect);
        a.ed.handle(crate::wall_tool::Event::Press(ddc_geom::v2(x, 0.0)));
        a.ed.handle(crate::wall_tool::Event::Release(ddc_geom::v2(x + 4.0, 3.0)));
        a.ed.set_mode(crate::wall_tool::Mode::Select);
    };
    let check = |a: &mut EditorApp| {
        crate::erp_panel::start_check(a);
        let (ctx, end) = (egui::Context::default(), Instant::now() + Duration::from_secs(60));
        while a.erp_page.checking() {
            assert!(Instant::now() < end, "the check does not finish");
            std::thread::sleep(Duration::from_millis(5));
            crate::erp_panel::frame(a, &ctx);
        }
        a.erp_page.changed.clone().expect("the sent package is kept")
    };
    room(&mut a, 0.0);
    panel::send(&mut a);
    wait(&mut a);
    assert_eq!(erp.state().revisions.len(), 1, "{:?}", panel::said(&a));
    assert!(panel::said(&a).unwrap_or_default().contains("element"), "{:?}", panel::said(&a));
    assert_eq!(check(&mut a).counts, [0; 3], "the same model");
    room(&mut a, 10.0);
    let c = check(&mut a);
    assert!(c.counts[0] >= 4 && c.counts[2] == 0, "{:?}", c.counts);
    assert!(c.rows.iter().any(|r| r.el.is_some() && !r.facts.is_empty()), "{:?}", c.rows);
    assert!(!c.totals.is_empty());
}
