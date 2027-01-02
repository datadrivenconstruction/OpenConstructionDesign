// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ERP page: its states, its fixes, its keys, its place on screen, and that looking sends nothing.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use ddc_geom::v2;
use ddc_model::checks::{Finding, Fix, Severity};
use ddc_model::ElKey;
use ddc_ui::{Catalog, Lang};

use super::page::{self, Act};
use super::ready::{self, Lack, LackRow, Mark, Report};
use super::*;
use crate::editor::{Editor, Sel};
use crate::wall_tool::{Event, Mode};

const LANGS: [Lang; 4] = [Lang::Ar, Lang::De, Lang::En, Lang::Es];
const WIDTHS: [f32; 3] = [1024.0, 1280.0, 1920.0];

fn app_in(lang: Lang) -> EditorApp {
    crate::layout_contract::own_folder();
    crate::layout_contract::app_in(lang)
}

fn rect(a: &mut EditorApp, x: f64) {
    a.ed.set_mode(Mode::Rect);
    a.ed.handle(Event::Press(v2(x, 0.0)));
    a.ed.handle(Event::Release(v2(x + 4.0, 3.0)));
    a.ed.set_mode(Mode::Select);
    assert!(a.ed.walls.len() >= 4, "the sample has walls");
}

fn house(lang: Lang) -> EditorApp {
    let mut a = app_in(lang);
    rect(&mut a, 0.0);
    a
}

/// Runs the check to its end.
fn settle(a: &mut EditorApp) {
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(60);
    while a.erp_page.checking() {
        assert!(Instant::now() < end, "the check does not finish");
        std::thread::sleep(Duration::from_millis(5));
        frame(a, &ctx);
    }
    assert_eq!(a.erp_page.failed, None);
}

fn checked(lang: Lang) -> EditorApp {
    let mut a = house(lang);
    start_check(&mut a);
    settle(&mut a);
    a
}

struct Seen {
    /// Text, rectangle, is a button.
    items: Vec<(String, egui::Rect, bool)>,
    /// What the docks leave to the views.
    view: egui::Rect,
    windows: usize,
}

impl Seen {
    fn has(&self, text: &str) -> bool {
        self.items.iter().any(|(t, ..)| t == text)
    }
}

fn press(k: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers })
        .to_vec()
}

struct Screen {
    ctx: egui::Context,
    size: egui::Vec2,
}

impl Screen {
    fn new(w: f32) -> Self {
        let ctx = crate::layout_contract::font_ctx();
        ctx.enable_accesskit();
        Screen { ctx, size: egui::vec2(w, 1080.0) }
    }

    fn step(&self, a: &mut EditorApp, events: Vec<egui::Event>) -> Seen {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        let mut view = egui::Rect::NOTHING;
        let out = self.ctx.run(raw, |c| {
            a.ui(c, None);
            view = c.available_rect();
        });
        let mut items = vec![];
        for (_, n) in out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default() {
            let Some(b) = n.bounds() else { continue };
            let r = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
            let text = n.label().or_else(|| n.value()).unwrap_or_default().to_string();
            if !text.is_empty() && r.is_positive() {
                items.push((text, r, n.role() == egui::accesskit::Role::Button));
            }
        }
        let windows = self.ctx.memory(|m| {
            m.areas().visible_layer_ids().iter().filter(|l| l.order == egui::Order::Middle).count()
        });
        Seen { items, view, windows }
    }

    fn settle(&self, a: &mut EditorApp) -> Seen {
        for _ in 0..4 {
            self.step(a, vec![]);
        }
        self.step(a, vec![])
    }
}

fn walls(a: &EditorApp) -> Vec<ElKey> {
    a.ed.walls.iter().map(|w| ("wall".to_string(), w.id)).collect()
}

/// A finding with a real fix: the wall may be deleted.
fn fixable(el: ElKey) -> Finding {
    Finding {
        rule: "integrity",
        severity: Severity::Error,
        elements: vec![el.clone()],
        at: None,
        measure: None,
        msg_key: "ai.check.integrity",
        args: vec![("table", el.0.clone()), ("problem", "x".into())],
        fix: Fix::Delete(vec![el]),
    }
}

#[test]
fn the_report_counts_the_rows_of_the_package() {
    let a = checked(Lang::En);
    let r = a.erp_page.report.clone().unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    ed.replace_model(ddc_model::Model::from_bytes(&a.ed.model.to_bytes().unwrap()).unwrap()).unwrap();
    let (_, rows) = crate::link::parts::parts(&mut ed, &mut vec![], &mut vec![], &mut |_| {}).unwrap();
    assert!(r.total >= 4);
    assert_eq!(r.total, rows.len(), "the page and the package hold the same elements");
    assert_eq!(r.ready + r.lacks.len(), r.total, "no error here: ready or with a lack, never both");
    for w in walls(&a) {
        assert!(r.mark(&w).is_some(), "every wall has a mark: {w:?}");
    }
    assert_eq!(r.mark(&("wall".into(), -1)), None, "an element outside the package has none");
}

/// The gate, the rows of a model and `publish` of a file refuse, and each names the element.
#[test]
fn an_infinite_number_reaches_no_package_and_the_element_is_named() {
    let a = house(Lang::En);
    let id = walls(&a)[0].1;
    let named = format!("wall {id} holds an infinite number");
    let d = std::env::temp_dir().join(format!("ddc-erp-inf-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let (file, out) = (d.join("p.ddc"), d.join("p.ddcrev"));
    a.ed.model.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
    // in place: the seal holds, so the scan of the file runs after it has opened
    rusqlite::Connection::open(&file).unwrap().execute("UPDATE wall SET bx = 9e999 WHERE id = ?1", [id]).unwrap();
    let args = crate::link::publish::PublishArgs { file, out: out.clone(), ..Default::default() };
    let e = crate::link::publish::publish(&args, &mut |_| {}).err().expect("publish must refuse");
    assert!(e.msg.contains(&named), "{}", e.msg);
    assert!(!out.exists());

    a.ed.model.sql().execute("UPDATE wall SET bx = 9e999 WHERE id = ?1", [id]).unwrap();
    let bytes = a.ed.model.to_bytes().unwrap();
    let e = ready::check(&bytes).err().expect("the check must refuse");
    assert!(e.contains(&named), "{e}");
    let e = crate::link::publish::rows_of_model(&bytes).err().expect("and so must the rows of a model");
    assert!(e.msg.contains(&named), "{}", e.msg);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_parent_model_of_a_newer_format_gives_no_rows() {
    let m = ddc_model::Model::open(":memory:").unwrap();
    assert!(crate::link::publish::rows_of_model(&m.to_bytes().unwrap()).is_ok());
    let next = crate::collab::claim_newer(m.sql());
    let e = crate::link::publish::rows_of_model(&m.to_bytes().unwrap()).err().expect("refused");
    assert!(e.msg.contains(&crate::collab::newer_words(next)), "{}", e.msg);
}

#[test]
fn the_check_leaves_the_open_model_alone() {
    let mut a = house(Lang::En);
    let (mark, undo) = (a.ed.content_snap(), a.ed.undo_depth());
    assert!(mark.is_some());
    start_check(&mut a);
    settle(&mut a);
    assert_eq!(a.ed.content_snap(), mark, "no key is written into the open model");
    assert_eq!(a.ed.undo_depth(), undo);
    assert!(a.erp_page.report.is_some() && !a.erp_page.stale());
}

#[test]
fn a_lack_is_named_only_where_the_model_could_hold_the_fact() {
    let a = checked(Lang::En);
    let mut ed = Editor::new_in_memory().unwrap();
    ed.replace_model(ddc_model::Model::from_bytes(&a.ed.model.to_bytes().unwrap()).unwrap()).unwrap();
    let (_, rows) = crate::link::parts::parts(&mut ed, &mut vec![], &mut vec![], &mut |_| {}).unwrap();
    let mut r = rows.into_iter().find(|r| r.ifc_class == "IfcWall").expect("a wall row");
    (r.length_m, r.area_m2, r.area_gross_m2, r.volume_m3, r.volume_gross_m3) = (None, None, None, None, None);
    (r.material, r.props) = (None, None);
    assert_eq!(ready::lacks_of(&r, "wall", false), [Lack::Quantity, Lack::Material]);
    assert_eq!(ready::lacks_of(&r, "wall", true), [Lack::Quantity, Lack::Material, Lack::Code]);
    // counted by the piece
    assert_eq!(ready::lacks_of(&r, "comp", false), [Lack::Material]);
    r.volume_m3 = Some(1.0);
    r.material = Some("Brick".into());
    assert!(ready::lacks_of(&r, "wall", false).is_empty());
    r.ifc_class = "IfcDoor".into();
    r.material = None;
    assert!(ready::lacks_of(&r, "opening", false).is_empty(), "a door row reads no material");
    r.ifc_class = "IfcSpace".into();
    r.volume_m3 = None;
    assert!(ready::lacks_of(&r, "room", true).is_empty());
}

#[test]
fn an_edit_makes_the_report_old_and_undo_makes_it_true_again() {
    let mut a = checked(Lang::En);
    let ctx = egui::Context::default();
    assert!(card_line(&a).is_some());
    rect(&mut a, 20.0);
    frame(&mut a, &ctx);
    assert!(a.erp_page.stale());
    assert!(card_line(&a).is_none(), "the card shows no old counts");
    assert!(page::send_block(&a).is_some(), "nothing goes from an old check");
    while a.ed.walls.len() > 4 && a.ed.can_undo() {
        a.run("edit.undo");
    }
    frame(&mut a, &ctx);
    assert!(!a.erp_page.stale(), "the same model again: the report holds");
}

#[test]
fn a_redone_or_another_edit_keeps_the_report_old_and_another_model_never_matches() {
    let mut a = checked(Lang::En);
    let n = a.ed.walls.len();
    let ctx = egui::Context::default();
    rect(&mut a, 20.0);
    while a.ed.walls.len() > n && a.ed.can_undo() {
        a.run("edit.undo");
    }
    a.run("edit.redo");
    rect(&mut a, 40.0);
    frame(&mut a, &ctx);
    assert!(a.erp_page.stale(), "other content");
    let other = house(Lang::En);
    assert_ne!(crate::project::stand(&a.ed.model), crate::project::stand(&other.ed.model));
}

#[test]
fn every_text_of_the_page_goes_through_right_to_left_drawing() {
    for src in [include_str!("page.rs"), include_str!("mark.rs")] {
        for (n, l) in src.lines().enumerate() {
            let raw = l.contains("ui.label(c.") || l.contains("RichText::new(c.") || l.contains("ui.label(&");
            assert!(!raw, "line {}: {l}", n + 1);
        }
    }
}

#[test]
fn a_fix_is_one_undo_step_and_checks_again() {
    let mut a = checked(Lang::En);
    let el = walls(&a)[0].clone();
    a.erp_page.report.as_mut().unwrap().stops = vec![fixable(el.clone())];
    let (before, n) = (a.ed.undo_depth(), a.ed.walls.len());
    page::run(&mut a, Act::Fix(0));
    assert_eq!(a.ed.undo_depth(), before + 1, "one press, one step");
    assert_eq!(a.ed.walls.len(), n - 1);
    assert!(a.erp_page.checking(), "the check runs again by itself");
    settle(&mut a);
    assert!(a.erp_page.report.as_ref().unwrap().stops.is_empty());
    a.run("edit.undo");
    assert_eq!(a.ed.walls.len(), n, "one undo brings it back");
}

#[test]
fn an_old_report_fixes_nothing() {
    let mut a = checked(Lang::En);
    let el = walls(&a)[0].clone();
    a.erp_page.report.as_mut().unwrap().stops = vec![fixable(el)];
    rect(&mut a, 20.0);
    let (before, n) = (a.ed.undo_depth(), a.ed.walls.len());
    page::run(&mut a, Act::Fix(0));
    assert_eq!((a.ed.undo_depth(), a.ed.walls.len()), (before, n));
    page::run(&mut a, Act::Fix(99));
    assert_eq!(a.ed.undo_depth(), before);
}

#[test]
fn show_selects_exactly_the_listed_elements() {
    let mut a = checked(Lang::En);
    let el = walls(&a)[1].clone();
    page::run(&mut a, Act::Show(vec![el.clone()]));
    assert_eq!(a.ed.selection, [Sel::Wall(el.1)]);
    assert_eq!(key_of(Sel::Wall(el.1)), Some(el));
    let before = a.ed.selection.clone();
    page::run(&mut a, Act::Show(vec![("nothing".into(), 1)]));
    assert_eq!(a.ed.selection, before, "an unknown kind is left out");
}

#[test]
fn the_key_opens_the_page_and_goes_back_to_properties() {
    let mut a = app_in(Lang::En);
    let s = Screen::new(1280.0);
    s.settle(&mut a);
    let keys = || press(egui::Key::E, egui::Modifiers { alt: true, ctrl: true, command: true, ..Default::default() });
    s.step(&mut a, keys());
    let open = s.settle(&mut a);
    assert!(a.erp_page.shown, "Ctrl+Alt+E opens the page");
    assert!(open.has(&a.sh.cat.t("erp_panel.check")) || open.has(&a.sh.cat.t("erp_panel.check_again")));
    s.step(&mut a, keys());
    s.settle(&mut a);
    assert!(!a.erp_page.shown, "the same key goes back");
}

#[test]
fn the_page_opens_from_a_fold_and_from_the_clean_screen() {
    let mut a = app_in(Lang::En);
    let s = Screen::new(1280.0);
    s.settle(&mut a);
    a.fold_props();
    assert!(!a.props_expanded());
    assert!(a.run(CMD_PANEL));
    assert!(a.erp_page.shown && a.props_expanded(), "one press shows the page, not a rail");
    let seen = s.settle(&mut a);
    assert!(seen.has(&a.sh.cat.t("erp_panel.hello.close")));
}

#[test]
fn the_first_note_closes_for_good_and_settings_can_bring_it_back() {
    let mut a = app_in(Lang::En);
    let s = Screen::new(1280.0);
    show(&mut a);
    let close = a.sh.cat.t("erp_panel.hello.close");
    assert!(s.settle(&mut a).has(&close));
    page::run(&mut a, Act::HelloClose);
    assert!(a.prefs.erp_hello_closed);
    assert!(!s.settle(&mut a).has(&close));
    a.prefs.erp_hello_closed = false;
    assert!(s.settle(&mut a).has(&close));
}

/// Every state the page can be in without a connection.
const STATES: [(&str, fn(Lang) -> EditorApp); 8] = [
    ("empty model", app_in),
    ("not checked", house),
    ("ready", checked),
    ("checking", checking),
    ("stopped", stopped),
    ("ten thousand", ten_thousand),
    ("changed after the check", changed),
    ("failed", failed),
];

fn checking(lang: Lang) -> EditorApp {
    let mut a = house(lang);
    // a check that never ends while the page is drawn
    let (tx, rx) = channel::<()>();
    std::mem::forget(tx);
    a.erp_page.job = Some(crate::jobs::Job::spawn(super::TITLE, move |_| {
        let _ = rx.recv();
        Err(crate::jobs::CANCELLED.into())
    }));
    a
}

fn stopped(lang: Lang) -> EditorApp {
    let mut a = checked(lang);
    let el = walls(&a)[0].clone();
    a.erp_page.report.as_mut().unwrap().stops = vec![fixable(el)];
    a
}

fn ten_thousand(lang: Lang) -> EditorApp {
    let mut a = checked(lang);
    let name = "A very long element name that nobody would give but an import may ".repeat(4);
    let row = |i: i64| LackRow { el: ("wall".into(), i), name: name.clone(), lacks: vec![Lack::Quantity, Lack::Material, Lack::Code] };
    let r = a.erp_page.report.as_mut().unwrap();
    (r.lacks, r.total) = ((1..=10_000).map(row).collect(), 10_000);
    a
}

fn changed(lang: Lang) -> EditorApp {
    let mut a = checked(lang);
    rect(&mut a, 20.0);
    a
}

fn failed(lang: Lang) -> EditorApp {
    let mut a = house(lang);
    a.erp_page.failed = Some("a long reason without any room to break it".repeat(3));
    a
}

/// One state with the page shown. Boxed and made one at a time: an `EditorApp` is too large to
/// hold several on a test thread's stack.
fn state(lang: Lang, make: fn(Lang) -> EditorApp) -> Box<EditorApp> {
    let mut a = Box::new(make(lang));
    a.erp_page.auto_done = true;
    show(&mut a);
    a
}

#[test]
fn no_state_covers_a_neighbour_or_itself() {
    for lang in LANGS {
        for (what, make) in STATES {
            let mut a = state(lang, make);
            for w in WIDTHS {
                for dark in [false, true] {
                    a.prefs.theme = if dark { "dark" } else { "light" }.into();
                    let s = Screen::new(w);
                    a.erp_page.shown = false;
                    // the fold slide is over at once: each state is measured settled
                    a.sh.theme.reduced_motion = true;
                    let before = s.settle(&mut a);
                    show(&mut a);
                    let seen = s.settle(&mut a);
                    let tag = format!("{what}, {lang:?}, {w}, dark {dark}");
                    assert_eq!(seen.windows, before.windows, "{tag}: the page opens no window");
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, s.size);
                    let check = [a.sh.cat.t("erp_panel.check"), a.sh.cat.t("erp_panel.check_again")];
                    let own: Vec<_> = seen
                        .items
                        .iter()
                        .filter(|(t, r, _)| r.top() > 100.0 && (check.contains(t) || *t == a.sh.cat.t("erp_panel.hello.close")))
                        .collect();
                    assert!(!own.is_empty() || what == "checking", "{tag}: the page is on screen");
                    for (t, r, _) in own {
                        assert!(
                            r.right() <= seen.view.left() + 1.0 || r.left() >= seen.view.right() - 1.0,
                            "{tag}: {t:?} {r:?} lies over the views {:?}",
                            seen.view
                        );
                        assert!(r.left() >= screen.left() && r.right() <= screen.right(), "{tag}: {t:?} leaves the screen");
                    }
                    let dock = |r: &egui::Rect| r.right() <= seen.view.left() + 1.0 || r.left() >= seen.view.right() - 1.0;
                    let buttons: Vec<_> = seen
                        .items
                        .iter()
                        .filter(|(_, r, b)| *b && dock(r) && r.top() > seen.view.top() && r.bottom() < seen.view.bottom())
                        .collect();
                    for (i, (t, r, _)) in buttons.iter().enumerate() {
                        for (u, q, _) in &buttons[i + 1..] {
                            let x = r.intersect(*q);
                            assert!(x.width() <= 1.0 || x.height() <= 1.0, "{tag}: {t:?} {r:?} and {u:?} {q:?} overlap");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_long_list_shows_fifty_rows_and_grows_on_a_press() {
    let mut a = state(Lang::En, ten_thousand);
    let s = Screen::new(1280.0);
    let show = a.sh.cat.t("erp_panel.show");
    let rows = |x: &Seen| x.items.iter().filter(|(t, ..)| *t == show).count();
    assert_eq!(rows(&s.settle(&mut a)), page::ROWS);
    page::run(&mut a, Act::More);
    assert_eq!(rows(&s.settle(&mut a)), 2 * page::ROWS);
    // a press on the mark of a late element shows its row
    show_at(&mut a, ("wall".into(), 180));
    assert_eq!(rows(&s.settle(&mut a)), 4 * page::ROWS);
}

#[test]
fn looking_checking_and_one_press_send_nothing() {
    let mut a = house(Lang::En);
    let s = Screen::new(1280.0);
    show(&mut a);
    s.settle(&mut a);
    settle(&mut a);
    for act in [Act::Send, Act::Review, Act::Send, Act::Back, Act::Send] {
        page::run(&mut a, act);
        s.settle(&mut a);
        assert!(!a.erp_page.review, "without a connection the list does not open");
        #[cfg(feature = "link")]
        assert!(!crate::link::panel::busy(&a), "nothing is on its way");
    }
    assert!(page::send_block(&a).is_some());
}

#[test]
fn a_small_model_is_checked_once_when_the_page_opens_and_never_while_it_is_closed() {
    let mut a = house(Lang::En);
    let s = Screen::new(1280.0);
    s.settle(&mut a);
    assert!(a.erp_page.report.is_none() && !a.erp_page.checking(), "a closed page works nothing out");
    show(&mut a);
    s.step(&mut a, vec![]);
    s.step(&mut a, vec![]);
    settle(&mut a);
    assert!(a.erp_page.report.is_some());
    rect(&mut a, 20.0);
    s.settle(&mut a);
    assert!(a.erp_page.stale() && !a.erp_page.checking(), "after an edit the person decides");
}

#[test]
fn properties_show_the_mark_of_one_checked_element_only() {
    let mut a = checked(Lang::En);
    let el = walls(&a)[0].clone();
    a.ed.selection = vec![Sel::Wall(el.1)];
    let r = a.erp_page.report.as_ref().unwrap();
    let want = match r.mark(&el).unwrap() {
        Mark::Ready => "erp_panel.mark.ready",
        Mark::Without(_) => "erp_panel.mark.without",
        Mark::Stops => "erp_panel.mark.stops",
    };
    assert_eq!(mark::view(&a).unwrap().text, a.sh.cat.t(want));
    a.erp_page.report.as_mut().unwrap().stops = vec![fixable(el.clone())];
    assert_eq!(mark::view(&a).unwrap().text, a.sh.cat.t("erp_panel.mark.stops"));
    a.ed.selection = walls(&a).iter().take(2).map(|e| Sel::Wall(e.1)).collect();
    assert!(mark::view(&a).is_none(), "several elements have no one mark");
    a.ed.selection = vec![Sel::Wall(el.1)];
    a.erp_page.report = None;
    assert!(mark::view(&a).is_none(), "no check, no mark");
}

#[test]
fn another_module_adds_a_section_and_a_badge() {
    fn draw(ui: &mut egui::Ui, _: &mut EditorApp) {
        ui.label("SECTION OF ANOTHER MODULE");
    }
    fn badge(_: &EditorApp, el: &ElKey) -> Option<Badge> {
        (el.0 == "wall").then(|| Badge { sign: "+", text: "BADGE".into(), rgb: [1, 2, 3] })
    }
    let mut a = house(Lang::En);
    a.prefs.erp_hello_closed = true;
    let ids = |a: &EditorApp| a.erp_page.sections.iter().map(|s| s.id).collect::<Vec<_>>();
    let (mut want, badges) = (ids(&a), a.erp_page.badges.len());
    want.push("test");
    add_section(&mut a, Section { id: "test", draw });
    add_badge(&mut a, badge);
    a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
    assert_eq!(mark::view(&a).unwrap().badges[0].text, "BADGE");
    show(&mut a);
    assert!(Screen::new(1280.0).settle(&mut a).has("SECTION OF ANOTHER MODULE"));
    a.erp_page.forget(None);
    assert_eq!((ids(&a), a.erp_page.badges.len()), (want, badges + 1), "another project keeps them");
    assert!(mark::view(&a).unwrap().badges.iter().any(|b| b.text == "BADGE"), "the badge of this module");
    show(&mut a);
    assert!(Screen::new(1280.0).settle(&mut a).has("SECTION OF ANOTHER MODULE"), "the section is drawn again");
}

#[test]
fn the_card_line_counts_and_shows_the_ones_that_are_not_ready() {
    let mut a = checked(Lang::En);
    let el = walls(&a)[2].clone();
    let r: &mut Report = a.erp_page.report.as_mut().unwrap();
    (r.stops, r.lacks) = (vec![fixable(el.clone())], vec![]);
    r.ready = r.total - 1;
    let (ready, total) = (r.ready.to_string(), r.total.to_string());
    let line = card_line(&a).unwrap();
    assert_eq!(line.text, a.sh.cat.tf("erp_panel.card", &[("ready", &ready), ("total", &total)]));
    assert_eq!(line.tone, ddc_ui::widgets::Tone::Danger);
    assert!(line.show.is_some() && line.fill.is_none(), "no button without a way to do it");
    card_act(&mut a, CardAct::Show);
    assert_eq!(a.ed.selection, [Sel::Wall(el.1)]);
    a.erp_page.report.as_mut().unwrap().stops.clear();
    assert!(card_line(&a).unwrap().show.is_none());
}

#[test]
fn every_language_of_the_page_says_the_same_things() {
    let keys = [
        "erp_panel.hello.one", "erp_panel.link.off", "erp_panel.prices", "erp_panel.review", "erp_panel.ready",
        "erp_panel.stale", "erp_panel.mark.ready", "cmd.erp.panel", "cmd.erp.check", "rgroup.erp",
    ];
    for l in LANGS.into_iter().chain([Lang::Ja]) {
        let c = Catalog::new(l);
        for k in keys {
            let t = c.t(k);
            assert_ne!(t, k, "{l:?} has no {k}");
            assert!(l == Lang::En || k == "rgroup.erp" || t != Catalog::new(Lang::En).t(k), "{l:?} {k} is English");
        }
        for n in [1, 2, 5, 11, 100] {
            for k in ["erp_panel.stops", "erp_panel.lacks", "erp_panel.hidden"] {
                assert!(!c.plural(k, n).contains("erp_panel"), "{l:?} {k} {n}");
            }
        }
    }
}

#[test]
fn the_source_of_the_page_holds_no_words_for_people() {
    let shown = ["ui.label(\"", "Button::quiet(\"", "Button::secondary(\"", "heading(ui, \""];
    for src in [include_str!("page.rs"), include_str!("mark.rs"), include_str!("mod.rs")] {
        for s in shown {
            assert!(!src.contains(s), "text outside the language files: {s}");
        }
    }
}

/// The ERP check (the estimate's readiness) is back at once and shows in the task card; a Cancel
/// drops its result and leaves the model and the page as they were.
#[test]
fn the_erp_check_returns_at_once_and_a_cancel_leaves_everything_as_it_was() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::Arc;
    let mut a = house(Lang::En);
    let before = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
    let go = Arc::new(AtomicBool::new(false));
    crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    let t = Instant::now();
    start_check(&mut a);
    // the worker is held until `go`: the check is still running when the call returns
    assert!(a.erp_page.checking(), "the UI thread ran the check");
    assert_eq!((a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len()), before);
    let v = crate::shell::tasks_ui::current(&a).expect("the card shows the check");
    assert_eq!((v.title, v.cancellable), (TITLE, true));
    crate::shell::tasks_ui::cancel(&mut a);
    go.store(true, Relaxed);
    let ctx = egui::Context::default();
    while a.erp_page.checking() {
        assert!(t.elapsed() < Duration::from_secs(60), "the check never ended");
        std::thread::sleep(Duration::from_millis(2));
        frame(&mut a, &ctx);
    }
    assert!(a.erp_page.report.is_none() && a.erp_page.failed.is_none(), "a cancel reports nothing");
    let after = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
    assert_eq!(after, before, "a cancel leaves the model as it was");
}

/// The model is serialised for the check on the worker, never on the UI thread.
#[test]
fn the_erp_check_serialises_the_model_off_the_ui_thread() {
    let a = checked(Lang::En);
    let on = a.erp_page.serialised_on.expect("the check said where it serialised");
    assert_ne!(on, std::thread::current().id(), "the UI thread serialised the model");
}
