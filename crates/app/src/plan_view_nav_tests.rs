// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The plan under the mouse schemes, with real pointer events: the left button selects and
//! frames, the middle button or Space + left pans, a double middle click fits, and a pan by
//! key never reaches a running drawing tool.
use super::PlanView;
use crate::editor::Editor;
use crate::nav_scheme::{self, Scheme};
use egui::{Event, Key, PointerButton, Pos2};

const SIZE: (f32, f32) = (1200.0, 800.0);

struct Rig {
    ctx: egui::Context,
    pv: PlanView,
    ed: Editor,
}

impl Rig {
    fn new() -> Rig {
        nav_scheme::set(Scheme::Pro);
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        let mut pv = PlanView::default();
        pv.fit_in(&ed, egui::vec2(SIZE.0, SIZE.1));
        let mut r = Rig { ctx: ddc_ui::theme::headless_ctx(), pv, ed };
        for _ in 0..3 {
            r.frame(vec![]);
        }
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1))),
            events,
            ..Default::default()
        };
        let t = crate::ui_kit::light();
        let (pv, ed) = (&mut self.pv, &mut self.ed);
        let _ = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| pv.show(ui, ed, &t));
        });
    }

    fn at(&self, x: f64, y: f64) -> Pos2 {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1));
        self.pv.screen_at(rect, ddc_geom::v2(x, y))
    }

    fn drag(&mut self, button: PointerButton, space: bool, a: Pos2, b: Pos2) {
        let btn = |pos, pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let key = |pressed| Event::Key {
            key: Key::Space,
            physical_key: Some(Key::Space),
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        self.frame(vec![Event::PointerMoved(a)]);
        if space {
            self.frame(vec![key(true)]);
        }
        self.frame(vec![btn(a, true)]);
        for k in 1..=6 {
            self.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
        }
        self.frame(vec![btn(b, false)]);
        if space {
            self.frame(vec![key(false)]);
        }
        self.frame(vec![]);
    }
}

/// The left drag frames the walls (a selection), leaves the view where it is; the middle drag
/// and Space + left pan and select nothing.
#[test]
fn the_left_drag_frames_and_the_middle_drag_or_space_pans() {
    let mut r = Rig::new();
    let c0 = r.pv.center;
    let (p, q) = (r.at(-1.0, -1.0), r.at(5.0, 3.0));
    r.drag(PointerButton::Primary, false, p, q);
    assert_eq!(r.pv.center, c0, "the left drag moved the plan");
    assert_eq!(r.ed.selection.len(), 2, "the frame did not select both walls");
    r.ed.selection.clear();
    r.drag(PointerButton::Middle, false, p, q);
    assert!((r.pv.center - c0).len() > 0.1 && r.ed.selection.is_empty(), "middle drag: pan only");
    let c1 = r.pv.center;
    let (p, q) = (r.at(-1.0, -1.0), r.at(5.0, 3.0));
    r.drag(PointerButton::Primary, true, p, q);
    assert!((r.pv.center - c1).len() > 0.1, "Space + left did not pan");
    assert!(r.ed.selection.is_empty(), "Space + left also framed: {:?}", r.ed.selection);
}

#[test]
fn a_double_middle_click_fits_the_level() {
    let mut r = Rig::new();
    let fitted = r.pv.center;
    let (p, q) = (r.at(0.0, 0.0), r.at(3.0, 2.0));
    r.drag(PointerButton::Middle, false, p, q);
    assert!((r.pv.center - fitted).len() > 0.1);
    let at = r.at(2.0, 1.0);
    let btn = |pressed| Event::PointerButton { pos: at, button: PointerButton::Middle, pressed, modifiers: Default::default() };
    r.frame(vec![Event::PointerMoved(at)]);
    for _ in 0..2 {
        r.frame(vec![btn(true)]);
        r.frame(vec![btn(false)]);
    }
    r.frame(vec![]);
    assert!((r.pv.center - fitted).len() < 0.5, "{:?} is not the fit {:?}", r.pv.center, fitted);
}

/// A wall tool is running: Space + drag pans and draws nothing, and the tool's chain is untouched.
#[test]
fn space_and_drag_does_not_reach_a_running_wall_tool() {
    let mut r = Rig::new();
    r.ed.set_mode(crate::wall_tool::Mode::Polyline);
    assert!(r.ed.tool_armed());
    let walls = r.ed.walls.len();
    let c0 = r.pv.center;
    let (p, q) = (r.at(6.0, 5.0), r.at(8.0, 6.0));
    r.drag(PointerButton::Primary, true, p, q);
    assert!((r.pv.center - c0).len() > 0.1, "Space + left did not pan under the tool");
    assert!(r.ed.chain().is_empty(), "the tool took a point: {:?}", r.ed.chain());
    assert_eq!(r.ed.walls.len(), walls, "the tool drew a wall");
}

/// The texts painted while the pointer rests at `p`.
fn hover_texts(r: &mut Rig, p: Pos2) -> Vec<String> {
    let t = crate::ui_kit::light();
    let mut texts = vec![];
    for _ in 0..3 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1))),
            events: vec![Event::PointerMoved(p)],
            ..Default::default()
        };
        let (pv, ed) = (&mut r.pv, &mut r.ed);
        let out = r.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| pv.show(ui, ed, &t));
        });
        texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(x) => Some(x.galley.text().to_string()),
                _ => None,
            })
            .collect();
    }
    texts
}

#[test]
fn alignment_hints_show_only_while_something_is_placed() {
    let mut r = Rig::new();
    // between the walls, in line with their right ends
    let p = r.at(4.0, 1.0);
    let selecting = hover_texts(&mut r, p);
    assert!(r.ed.tool.snap().is_some_and(|s| s.kind.is_align()), "the probe point is not an alignment");
    assert!(!selecting.iter().any(|x| x.contains("Aligned")), "{selecting:?}");
    r.ed.set_mode(crate::wall_tool::Mode::Polyline);
    let drawing = hover_texts(&mut r, p);
    assert!(drawing.iter().any(|x| x.contains("Aligned")), "{drawing:?}");
}

#[test]
fn the_first_view_of_a_model_shows_what_stands_around_the_building() {
    let mut r = Rig::new();
    let family = r.ed.model.load_library_family("Table").unwrap();
    let ctype = r.ed.model.comp_types(family).unwrap()[0].0;
    r.ed.model.add_component(&ddc_model::CompSpec::at(r.ed.level, ctype, 40.0, 30.0)).unwrap();
    r.ed.reload().unwrap();
    let canvas = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1));
    r.pv.fit(&r.ed);
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(!canvas.contains(r.at(40.0, 30.0)), "the probe stands inside the building's own frame");
    r.pv.fit_site(&r.ed);
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(canvas.contains(r.at(40.0, 30.0)), "{:?}", r.at(40.0, 30.0));
    assert!(canvas.contains(r.at(0.0, 0.0)), "{:?}", r.at(0.0, 0.0));
}
