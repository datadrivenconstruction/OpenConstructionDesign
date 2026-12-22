// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The measure tool driven through frames of the 3D view: clicks at model points.
use super::measure_saved::Mode;
use super::plane::WorkPlane;
use super::{adapter, show, Tool};
use crate::editor::Editor;
use crate::interact::ViewAdapter;
use crate::viewport::Viewport;
use ddc_geom::{v2, v3};
use ddc_model::{MeasureInfo, MeasureValue, ViewKey};
use ddc_render::glam::Vec3;
use ddc_render::Scene;

pub(super) struct Rig {
    pub ctx: egui::Context,
    pub view: Viewport,
    pub scene: Scene,
    pub ed: Editor,
    pub shapes: Vec<egui::epaint::ClippedShape>,
}

impl Rig {
    /// The walls as drawn, the measure tool in `mode`, the scene composed.
    pub fn new(walls: &[((f64, f64), (f64, f64))], mode: Mode) -> Rig {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        ed.commit_walls(walls.iter().map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1))).collect());
        ed.selection.clear();
        let mut view = Viewport::new();
        view.camera.target = Vec3::new(3.0, 2.0, 1.0);
        view.camera.distance = 25.0;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { ctx, view, scene: Scene::default(), ed, shapes: vec![] };
        r.view.e3.set_tool(Tool::Measure);
        r.view.e3.ms.mode = mode;
        r.compose();
        r
    }

    pub fn compose(&mut self) {
        let (scene, t) = super::scene3d::compose(&mut self.ed);
        self.scene = scene;
        self.view.e3.set_ext(t);
        self.frame(vec![]);
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let (view, scene, ed) = (&mut self.view, &self.scene, &mut self.ed);
        self.shapes = self
            .ctx
            .run(input, |c| {
                egui::CentralPanel::default().show(c, |ui| show(ui, view, scene, ed));
            })
            .shapes;
    }

    /// Screen position of a model point.
    pub fn screen(&self, p: [f64; 3]) -> egui::Pos2 {
        let rect = self.view.e3.rect.expect("a frame was drawn");
        let wp = WorkPlane::level(self.ed.level, 0.0);
        let ad = adapter(&self.view.camera, rect, self.ed.elevation, &wp);
        let s = ad.project_at(v3(p[0], p[1], p[2])).expect("in front of the camera");
        egui::pos2(s[0] as f32, s[1] as f32)
    }

    pub fn hover(&mut self, p: [f64; 3]) {
        let at = self.screen(p);
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![]);
    }

    pub fn click_at(&mut self, at: egui::Pos2) {
        let btn = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.frame(vec![]);
    }

    pub fn click(&mut self, p: [f64; 3]) {
        let at = self.screen(p);
        self.click_at(at);
    }

    pub fn saved(&self) -> Vec<MeasureInfo> {
        self.ed.model.measures_in_view(ViewKey::ThreeD).unwrap()
    }

    /// Height and half thickness of the walls drawn.
    pub fn wall_size(&self) -> (f64, f64) {
        let h: f64 = self.ed.model.sql().query_row("SELECT height FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
        (h, self.ed.current_type().unwrap().thickness() / 2.0)
    }
}

pub(super) fn value(i: &MeasureInfo) -> f64 {
    match i.value {
        MeasureValue::Ok(v) => v,
        o => panic!("{o:?}"),
    }
}

/// Two walls 4 m apart, drawn along x.
pub(super) const PAIR: [((f64, f64), (f64, f64)); 2] = [((0.0, 0.0), (6.0, 0.0)), ((0.0, 4.0), (6.0, 4.0))];

/// A hidden or see-through category gives neither a hover nor a snap.
#[test]
fn hidden_and_see_through_walls_are_not_measured() {
    for (visible, transparency) in [(false, 0), (true, 80)] {
        let mut r = Rig::new(&PAIR, Mode::Distance);
        let (h, t) = r.wall_size();
        r.view.nav.rules.insert("wall".into(), crate::view3d::CatRule { visible, transparency });
        r.hover([0.0, t, h]);
        assert!(r.view.e3.hover.is_none(), "{visible} {transparency}");
        let s = r.view.e3.snap.map(|s| s.kind);
        assert!(matches!(s, None | Some(super::snap::SnapKind::Plane)), "{s:?}");
    }
}

/// A corner behind the face under the cursor is not snapped, however close to it on screen.
#[test]
fn corners_behind_a_face_are_not_snapped() {
    // a second wall 3 cm behind the first one's far face: within 2 % of the camera distance
    let mut r = Rig::new(&[((0.0, 0.0), (6.0, 0.0))], Mode::Distance);
    let (h, t) = r.wall_size();
    r.ed.commit_walls(vec![(v2(1.0, 2.0 * t + 0.03), v2(5.0, 2.0 * t + 0.03))]);
    r.ed.selection.clear();
    r.view.camera.yaw = -std::f32::consts::FRAC_PI_2;
    r.view.camera.pitch = 0.0;
    r.compose();
    // the low corner of the wall behind, seen through the front wall
    let hidden = [1.0, t + 0.03, 0.0];
    r.hover([hidden[0], -t, 0.02]);
    let got = r.view.e3.snap.expect("a snap on the front face");
    assert!(f64::from(got.p.y) < -t + 0.01, "{got:?} (wall height {h})");
}

#[test]
fn distance_is_between_the_clicked_points() {
    let mut r = Rig::new(&PAIR, Mode::Distance);
    let (h, t) = r.wall_size();
    // two top corners of the near faces
    let (a, b) = ([0.0, t, h], [6.0, 4.0 - t, h]);
    r.click(a);
    r.click(b);
    let want = (36.0 + (4.0 - 2.0 * t).powi(2)).sqrt();
    let got = value(&r.saved()[0]);
    assert!((got - want).abs() < 0.02, "{got} vs {want}");
}
