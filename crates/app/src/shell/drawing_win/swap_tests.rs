// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Exchange for a newer version" driven by the pointer, with the file read on its worker.
use super::*;
use crate::layout_contract::{app_in, driven_ctx, own_folder, pass_on, Probe};
use ddc_io::pdf::{export_pdf, Item, Sheet, SheetLayer};
use egui::{Event, Modifiers, PointerButton};
use std::time::{Duration, Instant};

struct Hand {
    a: EditorApp,
    ctx: egui::Context,
    th: ddc_ui::Theme,
    dir: PathBuf,
}

impl Drop for Hand {
    fn drop(&mut self) {
        crate::file_pick::clear_script();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Hand {
    fn new(name: &str) -> Hand {
        own_folder();
        let dir = std::env::temp_dir().join(format!("ddc_swap_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ctx, th) = driven_ctx();
        Hand { a: app_in(ddc_ui::Lang::En), ctx, th, dir }
    }

    /// A PDF with a page for each length (mm): one line of it.
    fn pdf(&self, name: &str, lines: &[f64]) -> PathBuf {
        self.pdf_rows(name, lines, 1)
    }

    /// As [`Self::pdf`], with `rows` such lines on a page, one above the other.
    fn pdf_rows(&self, name: &str, lines: &[f64], rows: usize) -> PathBuf {
        let line = |mm: f64, k: usize| {
            let y = 50.0 + 20.0 * k as f64;
            Item::Polyline {
                pts: vec![[50.0, y], [50.0 + mm, y]],
                closed: false,
                weight_mm: 0.35,
                rgb: [0, 0, 0],
                layer: 0,
            }
        };
        let page = |mm: &f64| Sheet {
            width_mm: 420.0,
            height_mm: 297.0,
            layers: vec![SheetLayer { name: "0".into(), visible: true }],
            items: (0..rows).map(|k| line(*mm, k)).collect(),
        };
        let p = self.dir.join(name);
        std::fs::write(&p, export_pdf(&lines.iter().map(page).collect::<Vec<_>>()).unwrap()).unwrap();
        p
    }

    /// `p` placed at 1:100 from its page `page` (from 0), and its layers window opened.
    fn place(&mut self, p: PathBuf, page: usize) {
        let level = LevelPick::Existing(self.a.ed.level);
        crate::open::build::start_underlay(&mut self.a, vec![(p, level)], None, 100.0, page);
        self.wait();
        assert_eq!(self.a.plan.drawings.list.len(), 1, "{:?}", self.a.ed.status);
        self.a.plan.drawings.layers_open = true;
        self.settle();
    }

    fn wait(&mut self) {
        let t = Instant::now();
        let ctx = ddc_ui::theme::headless_ctx();
        while self.a.big.busy() {
            assert!(t.elapsed() < Duration::from_secs(60), "the read never ended");
            let _ = ctx.run(egui::RawInput::default(), |c| crate::bigfile::frame(&mut self.a, c));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> Probe {
        let id = egui::Id::new(("ddc.dialog", "drawing_layers"));
        let a = &mut self.a;
        pass_on(&self.ctx, &mut self.th, id, (1600.0, 1000.0), events, &mut |c: &egui::Context| a.drawing_windows(c))
    }

    fn settle(&mut self) -> Probe {
        for _ in 0..5 {
            self.frame(vec![]);
        }
        self.frame(vec![])
    }

    fn click(&mut self, key: &str) {
        let label = crate::tr(key, &[]);
        // its middle is on screen: a button half below the edge of the window takes no click there
        let found = |p: &Probe| {
            let at = p.controls.iter().zip(&p.covered).find(|(c, hid)| c.label == label && !c.clipped_out && !**hid);
            at.map(|(c, _)| c.rect.center())
        };
        let mut p = self.settle();
        let over = p.controls.iter().find(|c| !c.clipped_out).map(|c| c.rect.center());
        // the window scrolls: what is below its edge is brought up first
        for _ in 0..30 {
            if found(&p).is_some() {
                break;
            }
            let wheel = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -80.0),
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(over.unwrap_or_default()), wheel]);
            p = self.settle();
        }
        let pos = found(&p).unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text));
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
    }

    /// The button with `p` picked in its file window.
    fn exchange(&mut self, p: PathBuf) {
        crate::file_pick::script_picks(vec![p]);
        self.click("dwg_edit.swap");
        crate::file_pick::clear_script();
        assert!(self.a.big.busy(), "the file is read on a worker");
    }

    /// Name and width (m) of the one drawing.
    fn shown(&self) -> (String, f64) {
        let d = &self.a.plan.drawings.list[0];
        let (lo, hi) = d.bbox().unwrap();
        (d.name.clone(), ((hi.x - lo.x) * 100.0).round() / 100.0)
    }

    fn said(&self) -> String {
        self.a.ed.status.clone().unwrap_or_default()
    }
}

#[test]
fn the_button_exchanges_a_pdf_at_the_page_it_came_from() {
    let mut h = Hand::new("page");
    let old = h.pdf("set.pdf", &[100.0, 200.0]);
    h.place(old, 1);
    // page 2 is 200 mm at 1:100
    assert_eq!(h.shown(), ("set.pdf".into(), 20.0));
    // the form is at page 1 again, as for another file
    h.a.drawing_form.pdf_page = 1.0;
    let new = h.pdf("set b.pdf", &[100.0, 300.0, 50.0]);
    h.exchange(new);
    h.wait();
    assert_eq!(h.shown(), ("set b.pdf".into(), 30.0), "{}", h.said());
    assert!(h.said().contains("page 2 of 3"), "{}", h.said());
}

#[test]
fn a_cancelled_exchange_and_an_unreadable_file_leave_the_drawing() {
    let mut h = Hand::new("cancel");
    let old = h.pdf("set.pdf", &[100.0]);
    h.place(old, 0);
    let (u, version) = (h.a.plan.drawings.list[0].u.clone(), h.a.plan.drawings.version);
    let new = h.pdf("set b.pdf", &[300.0]);
    h.exchange(new);
    // the worker may be through: what it read is not taken any more
    h.a.big.cancel_job();
    h.wait();
    assert_eq!(h.shown(), ("set.pdf".into(), 10.0));
    assert_eq!(h.said(), h.a.sh.cat.t("job.cancelled"));
    let bad = h.dir.join("broken.pdf");
    std::fs::write(&bad, b"%PDF-1.4\nno pages in here").unwrap();
    h.exchange(bad);
    h.wait();
    assert_eq!(h.shown(), ("set.pdf".into(), 10.0));
    assert!(h.said().contains("broken.pdf"), "the refusal names the file: {}", h.said());
    assert_eq!(h.a.plan.drawings.list[0].u, u);
    assert_eq!(h.a.plan.drawings.version, version, "nothing was touched");
}

#[test]
fn a_lost_hand_edit_is_asked_in_the_window() {
    let mut h = Hand::new("ask");
    // one line of three is moved: with the only line the whole drawing would be, and go along
    let old = h.pdf_rows("set.pdf", &[100.0], 3);
    h.place(old, 0);
    let ds = &mut h.a.plan.drawings;
    ds.pick = Some((0, ddc_io::drawing_model::Pick { lines: vec![0], ..Default::default() }));
    ds.xf = (0.0, 0.5, 0.0);
    ds.apply_xf(false, false);
    let new = h.pdf_rows("set b.pdf", &[300.0], 3);
    h.exchange(new.clone());
    h.wait();
    let want = crate::tr("dwg_edit.swap_lost", &[("n", "1")]);
    // a long text is cut into rows: its start is enough
    let head: String = want.chars().take(24).collect();
    let text = h.settle().text;
    assert!(text.iter().any(|t| t.contains(&head)), "{text:?}");
    assert_eq!(h.shown(), ("set.pdf".into(), 10.0), "asked before, not told after");
    h.click("dlg.cancel");
    assert!(h.a.plan.drawings.swap_asks().is_none());
    assert_eq!(h.shown(), ("set.pdf".into(), 10.0));
    h.exchange(new);
    h.wait();
    h.click("dwg_edit.swap_do");
    assert_eq!(h.shown(), ("set b.pdf".into(), 30.0));
}

#[test]
fn the_exchanged_version_is_compared_and_shown_place_by_place() {
    let mut h = Hand::new("compare");
    let old = h.pdf("set.pdf", &[200.0]);
    h.place(old, 0);
    let new = h.pdf("set b.pdf", &[300.0]);
    h.exchange(new);
    h.wait();
    h.click("dwg_edit.cmp");
    let t = Instant::now();
    while h.a.plan.drawings.compared().is_none() {
        assert!(t.elapsed() < Duration::from_secs(60), "the comparison never ended: {}", h.said());
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
    // the line of 20 m is gone, the one of 30 m is new
    assert_eq!(h.a.plan.drawings.compared().unwrap().count, [1, 1, 0]);
    let text = h.settle().text;
    let want = crate::tr("dwg_edit.cmp_new", &[("n", "1")]);
    assert!(text.contains(&want), "{text:?}");
    h.click("dwg_edit.cmp_next");
    let ((lo, hi), level) = h.a.plan.drawings.jump.take().expect("a place to show");
    assert!((hi.x - lo.x - 30.0).abs() < 0.01 && level == h.a.ed.level, "{lo:?} {hi:?} level {level} of {}", h.a.ed.level);
    h.click("dwg_edit.cmp_clear");
    assert!(h.a.plan.drawings.compared().is_none());
}
