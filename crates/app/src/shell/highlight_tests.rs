// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The highlight from the project browser in the whole window with real presses: on by a click on
//! a type row, over the plan and in 3D, off by Esc, with the project as it was.
use super::panels::browser;
use super::{highlight, EditorApp};
use crate::editor::Editor;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    /// Texts of the last frame and their middles.
    texts: Vec<(String, Pos2)>,
}

fn texts(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
    match s {
        egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2())),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

impl Win {
    /// Two walls of one type, its row found in the open browser.
    fn new() -> (Self, String) {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        ed.set_mode(crate::wall_tool::Mode::Select);
        let name: String = ed
            .model
            .sql()
            .query_row("SELECT t.name FROM wall_type t JOIN wall w ON w.wtype=t.id", [], |r| r.get(0))
            .unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        a.prefs.browser_open = true;
        a.prefs.compact_default = true;
        highlight::clear();
        browser::with(|s| s.query = name.clone());
        let mut w = Win { a, ctx: egui::Context::default(), t: 0.0, texts: vec![] };
        w.idle();
        (w, name)
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let out = self.ctx.run(input, |c| a.ui(c, None));
        self.texts.clear();
        out.shapes.iter().for_each(|c| texts(&c.shape, &mut self.texts));
    }

    fn idle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }

    /// A tap as a touch screen sends it: the finger and the pointer it stands for.
    fn tap(&mut self, pos: Pos2) {
        let finger = |phase| Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(1),
            phase,
            pos,
            force: None,
        };
        let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![finger(egui::TouchPhase::Start), Event::PointerMoved(pos), press(true)]);
        self.frame(vec![finger(egui::TouchPhase::End), press(false), Event::PointerGone]);
        self.idle();
    }

    /// The button of the header line that reads `text`.
    fn button(&self, text: &str) -> Pos2 {
        let line = self.text("on this level").expect("the header line").y;
        let at = self.texts.iter().find(|t| t.0 == text && (t.1.y - line).abs() < 12.0);
        at.unwrap_or_else(|| panic!("no {text}: {:?}", self.texts)).1
    }

    /// One more wall of the type on a level above, which is not shown.
    fn wall_above(&mut self) {
        let m = &mut self.a.ed.model;
        let wall_type: i64 = m.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        let level = m.add_level("Above", 3.0).unwrap();
        let (a, b) = ((0.0, 0.0), (4.0, 0.0));
        m.add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
        self.a.ed.reload().unwrap();
        self.idle();
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }

    /// The lowest text of the browser that reads `text`: the row, not the search field above it.
    fn row(&self, text: &str) -> Pos2 {
        let edge = self.a.prefs.browser_width;
        let rows = self.texts.iter().filter(|t| t.0 == text && t.1.x < edge);
        rows.map(|t| t.1).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or_else(|| panic!("no {text}: {:?}", self.texts))
    }

    fn text(&self, has: &str) -> Option<Pos2> {
        self.texts.iter().find(|t| t.0.contains(has)).map(|t| t.1)
    }

    fn state(&self) -> (u64, u64, usize) {
        (self.a.ed.revision, self.a.ed.model.change_head(), self.a.ed.undo_depth())
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        highlight::clear();
        browser::with(|s| s.query.clear());
    }
}

#[test]
fn a_click_on_a_type_row_marks_its_walls_until_esc() {
    let (mut w, name) = Win::new();
    let was = w.state();
    w.click(w.row(&name));
    assert!(highlight::active());
    assert!(w.text("elements 2, on this level 2").is_some(), "the header line: {:?}", w.texts);
    assert!(w.a.ed.selection.is_empty(), "a highlight is not a selection");
    w.key(Key::Escape);
    assert!(!highlight::active(), "Esc ends it");
    assert!(w.text("on this level").is_none());
    assert_eq!(w.state(), was, "neither the project nor its undo history changed");
}

#[test]
fn select_all_takes_the_marked_walls_and_the_cross_ends_the_highlight() {
    let (mut w, name) = Win::new();
    w.click(w.row(&name));
    w.click(w.button(&crate::tr("cmd.edit.select_all.short", &[])));
    assert_eq!(w.a.ed.selection.len(), 2);
    assert!(highlight::active(), "the highlight goes on with its own selection");
    w.click(w.text("\u{d7} Esc").expect("the close button"));
    assert!(!highlight::active());
}

#[test]
fn the_3d_view_shows_the_highlight_and_lets_go_of_it() {
    let (mut w, name) = Win::new();
    w.a.view3d = true;
    w.idle();
    w.click(w.row(&name));
    let look = w.a.view.dim.clone().expect("the 3D view has the look");
    for wall in &w.a.ed.walls {
        let r = w.a.ed.element_range(crate::editor::Sel::Wall(wall.id)).unwrap();
        assert!(look.marked.ranges.iter().any(|m| m.0 <= r.0 && r.1 <= m.1), "{r:?} in {:?}", look.marked.ranges);
    }
    w.idle();
    let still = w.a.view.dim.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&look.marked, &still.marked), "idle frames make nothing new");
    w.key(Key::Escape);
    assert!(w.a.view.dim.is_none());
}

#[test]
fn zoom_brings_the_marked_walls_into_the_plan() {
    let (mut w, name) = Win::new();
    w.click(w.row(&name));
    w.a.plan.center = ddc_geom::v2(500.0, 500.0);
    w.idle();
    w.click(w.button(&crate::tr("browser.highlight.zoom", &[])));
    let c = w.a.plan.center;
    assert!((c.x - 2.0).abs() < 0.5 && (c.y - 1.0).abs() < 0.5, "the middle of the walls: {c:?}");
    assert!(highlight::active() && w.a.ed.selection.is_empty());
}

#[test]
fn zoom_goes_to_the_level_of_the_marked_walls() {
    let (mut w, name) = Win::new();
    let below = w.a.ed.level;
    let empty = w.a.ed.model.add_level("Empty", 6.0).unwrap();
    w.a.ed.reload().unwrap();
    w.a.ed.set_level(empty);
    w.a.plan.center = ddc_geom::v2(500.0, 500.0);
    w.idle();
    w.click(w.row(&name));
    w.click(w.button(&crate::tr("browser.highlight.zoom", &[])));
    assert_eq!(w.a.ed.level, below);
    assert!((w.a.plan.center - ddc_geom::v2(2.0, 1.0)).len() < 0.5);
}

#[test]
fn zoom_in_3d_frames_the_marked_walls() {
    let (mut w, name) = Win::new();
    w.a.view3d = true;
    w.idle();
    w.click(w.row(&name));
    w.a.view.camera.target += ddc_render::glam::Vec3::splat(400.0);
    w.idle();
    w.click(w.button(&crate::tr("browser.highlight.zoom", &[])));
    for _ in 0..5 {
        w.idle();
    }
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0 * w.a.view.nav.aspect, 700.0));
    let cam = crate::edit3d::math::Cam::new(&w.a.view.camera, rect);
    for x in [0.0, 4.0] {
        for y in [0.0, 2.0] {
            let at = cam.to_screen(ddc_render::glam::Vec3::new(x, y, 1.0)).expect("in front of the camera");
            assert!(rect.expand(1.0).contains(at), "{at:?} in {rect:?}");
        }
    }
}

#[test]
fn a_right_click_selects_all_in_the_view_or_in_the_project() {
    let (mut w, name) = Win::new();
    w.wall_above();
    for (item, n) in [("browser.menu.in_view", 2), ("browser.menu.in_project", 3)] {
        let pos = w.row(&name);
        w.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            w.frame(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
        }
        w.idle();
        let sub = w.text(&crate::tr("browser.menu.select_all", &[])).expect("the menu");
        // the submenu opens under a resting pointer
        w.frame(vec![Event::PointerMoved(sub)]);
        w.idle();
        let label = crate::tr(item, &[]);
        let at = w.texts.iter().rev().find(|t| t.0 == label).unwrap_or_else(|| panic!("{:?}", w.texts)).1;
        w.click(at);
        assert_eq!(w.a.ed.selection.len(), n, "{item}");
    }
}

#[test]
fn a_finger_turns_the_highlight_on_and_off() {
    let (mut w, name) = Win::new();
    w.tap(w.row(&name));
    assert!(highlight::active(), "a tap on the name marks the walls");
    let esc = "\u{d7} Esc";
    w.tap(w.button(esc));
    assert!(!highlight::active());
}

#[test]
fn only_these_says_that_the_rest_is_hidden_and_one_click_shows_it() {
    let (mut w, name) = Win::new();
    w.wall_above();
    w.a.view3d = true;
    w.idle();
    let said = crate::tr("browser.highlight.hidden", &[]);
    w.click(w.row(&name));
    assert!(w.text(&said).is_none(), "nothing is hidden yet");
    w.click(w.button(&crate::tr("cmd.mod.isolate.short", &[])));
    assert!(w.a.plan.b.vis.isolating());
    assert!(w.text(&said).is_some(), "the line says so: {:?}", w.texts);
    w.click(w.button(&crate::tr("iso.show_all", &[])));
    assert!(!w.a.plan.b.vis.isolating(), "everything is back");
    assert!(w.text(&said).is_none());
    assert!(highlight::active(), "the highlight goes on");
}

#[test]
fn only_these_gives_back_what_was_hidden_before() {
    let (mut w, name) = Win::new();
    let wall = crate::editor::Sel::Wall(w.a.ed.walls[0].id);
    w.a.plan.b.vis.hide(&[wall]);
    let before = w.a.plan.b.vis.temp_mode();
    let only = crate::tr("cmd.mod.isolate.short", &[]);
    w.click(w.row(&name));
    w.click(w.button(&only));
    assert!(w.a.plan.b.vis.visible(&w.a.ed, wall), "one of these");
    w.click(w.button(&crate::tr("iso.show_all", &[])));
    assert_eq!(w.a.plan.b.vis.temp_mode(), before, "by the button");
    assert!(highlight::active());
    w.click(w.button(&only));
    assert!(w.a.plan.b.vis.isolating());
    w.key(Key::Escape);
    assert!(!highlight::active());
    assert_eq!(w.a.plan.b.vis.temp_mode(), before, "by Esc");
    assert!(!w.a.plan.b.vis.visible(&w.a.ed, wall));
}

#[test]
fn deleting_the_last_of_only_these_gives_back_what_was_hidden_before() {
    let (mut w, _) = Win::new();
    let hidden = crate::editor::Sel::Wall(w.a.ed.walls[0].id);
    let (level, name) = (w.a.ed.level, "Lone 200");
    let m = &mut w.a.ed.model;
    let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = m.add_wall_type(name, &[layer]).unwrap();
    let (a, b) = ((0.0, 4.0), (4.0, 4.0));
    let lone = m.add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    w.a.ed.reload().unwrap();
    browser::with(|s| s.query = name.into());
    w.a.plan.b.vis.hide(&[hidden]);
    w.idle();
    let before = w.a.plan.b.vis.temp_mode();
    w.click(w.row(name));
    w.click(w.button(&crate::tr("cmd.mod.isolate.short", &[])));
    w.click(w.button(&crate::tr("cmd.edit.select_all.short", &[])));
    assert_eq!(w.a.ed.selection, [crate::editor::Sel::Wall(lone)]);
    assert!(w.a.plan.b.vis.isolating() && highlight::active());
    assert!(w.a.run("mod.delete"));
    w.idle();
    assert!(w.a.ed.walls.iter().all(|x| x.id != lone) && !highlight::active());
    assert_eq!(w.a.plan.b.vis.temp_mode(), before);
    assert!(!w.a.plan.b.vis.visible(&w.a.ed, hidden), "still hidden, as before");
}

#[test]
fn a_new_wall_with_the_number_of_a_hidden_one_is_seen_after_only_these() {
    use crate::fam_params_ui::try_run;
    let (mut w, name) = Win::new();
    let last = w.a.ed.walls.iter().map(|x| x.id).max().unwrap();
    let sel = crate::editor::Sel::Wall(last);
    let (level, wall_type) = (w.a.ed.level, w.a.ed.walls[0].wall_type);
    w.a.plan.b.vis.hide(&[sel]);
    w.click(w.row(&name));
    w.click(w.button(&crate::tr("cmd.mod.isolate.short", &[])));
    try_run(&mut w.a.ed, move |m| m.delete_wall(last)).unwrap();
    w.idle();
    assert!(highlight::active() && w.a.plan.b.vis.isolating(), "the other wall is left");
    let spec = ddc_model::WallSpec { a: (0.0, 8.0), b: (4.0, 8.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    try_run(&mut w.a.ed, move |m| m.add_wall(&spec).map(|_| ())).unwrap();
    w.idle();
    assert!(w.a.ed.walls.iter().any(|x| x.id == last), "the number is taken again");
    w.click(w.button(&crate::tr("iso.show_all", &[])));
    assert!(!w.a.plan.b.vis.isolating());
    assert!(w.a.plan.b.vis.visible(&w.a.ed, sel), "a new wall is not hidden");
}
