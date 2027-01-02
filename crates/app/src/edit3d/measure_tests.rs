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
        ed.commit_walls(
            walls
                .iter()
                .map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1)))
                .collect(),
        );
        ed.selection.clear();
        let mut view = Viewport::new();
        view.camera.target = Vec3::new(3.0, 2.0, 1.0);
        view.camera.distance = 25.0;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig {
            ctx,
            view,
            scene: Scene::default(),
            ed,
            shapes: vec![],
        };
        r.view.e3.set_tool(Tool::Measure);
        r.view.e3.ms.mode = mode;
        r.compose();
        r
    }

    pub fn compose(&mut self) {
        let (scene, t) = super::scene3d::compose(&mut self.ed);
        // the categories the view attaches to its scene: the visibility rules go by them
        let cats = crate::view3d::scene::categories(&self.ed, &scene);
        self.scene = scene.with_cats(cats);
        self.view.e3.set_ext(t);
        self.frame(vec![]);
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 1000.0),
            )),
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
        let s = ad
            .project_at(v3(p[0], p[1], p[2]))
            .expect("in front of the camera");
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

    pub fn texts(&self) -> String {
        fn walk(s: &egui::Shape, out: &mut String) {
            match s {
                egui::Shape::Text(t) => {
                    out.push_str(t.galley.text());
                    out.push('\n');
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = String::new();
        self.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    pub fn saved(&self) -> Vec<MeasureInfo> {
        self.ed.model.measures_in_view(ViewKey::ThreeD).unwrap()
    }

    /// Height and half thickness of the walls drawn.
    pub fn wall_size(&self) -> (f64, f64) {
        let h: f64 = self
            .ed
            .model
            .sql()
            .query_row("SELECT height FROM wall LIMIT 1", [], |r| r.get(0))
            .unwrap();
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
pub(super) const PAIR: [((f64, f64), (f64, f64)); 2] =
    [((0.0, 0.0), (6.0, 0.0)), ((0.0, 4.0), (6.0, 4.0))];

/// A hidden or see-through category gives neither a hover nor a snap.
#[test]
fn hidden_and_see_through_walls_are_not_measured() {
    for (visible, transparency) in [(false, 0), (true, 80)] {
        let mut r = Rig::new(&PAIR, Mode::Distance);
        let (h, t) = r.wall_size();
        r.view.nav.rules.insert(
            "wall".into(),
            crate::view3d::CatRule {
                visible,
                transparency,
            },
        );
        r.hover([0.0, t, h]);
        assert!(r.view.e3.hover.is_none(), "{visible} {transparency}");
        let s = r.view.e3.snap.map(|s| s.kind);
        assert!(
            matches!(s, None | Some(super::snap::SnapKind::Plane)),
            "{s:?}"
        );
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

/// A body of more than `FEATURE_TRIS` triangles snaps to corners it has, not to its box.
#[test]
fn a_big_body_snaps_to_the_hit_triangle_not_to_its_box() {
    use super::pick::{Bodies, Body, Cat, Target};
    // one large triangle in front and a heap of tiny ones that widens the box to (10, 10, 0)
    let mut pos = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(0.0, 4.0, 0.0),
    ];
    pos.extend([
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(10.0, 9.999, 0.0),
        Vec3::new(9.999, 10.0, 0.0),
    ]);
    let mut tris = vec![[0, 1, 2]];
    tris.resize(super::pick::FEATURE_TRIS + 2, [3, 4, 5]);
    let mut b = Bodies::from_list(vec![Body::own(Target::new(Cat::Mesh, 1), pos, tris, 0)]);
    let scene = Scene::default();
    let mut camera = ddc_render::OrbitCamera::default();
    camera.target = Vec3::new(5.0, 5.0, 0.0);
    camera.distance = 30.0;
    camera.pitch = std::f32::consts::FRAC_PI_2 - 0.01;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0));
    let cam = super::math::Cam::new(&camera, rect);
    let mut at = |p: Vec3| {
        let pos = cam.to_screen(p).unwrap();
        let inp = super::snap::Input {
            cam: &cam,
            pos,
            plane: None,
            step: 0.0,
            radius: super::snap::RADIUS,
            mask: super::snap::Mask::default(),
            grids: &[],
            exclude: &[],
            hits: None,
            query: super::pick::ALL,
            shapes: &[],
            from: None,
        };
        super::snap::candidates(&mut b, &scene, &inp)
    };
    let has = |c: &[super::snap::Snap], p: Vec3| {
        c.iter()
            .any(|s| s.kind == super::snap::SnapKind::Vertex && s.p.distance(p) < 1e-4)
    };
    // the box corner (10, 0, 0) is no point of the body
    let box_corner = Vec3::new(10.0, 0.0, 0.0);
    assert!(!has(&at(box_corner), box_corner));
    // just inside the large triangle, by its corner
    assert!(has(
        &at(Vec3::new(3.95, 0.02, 0.0)),
        Vec3::new(4.0, 0.0, 0.0)
    ));
}

/// A shared view link: the face modes show the value and save nothing, with no error.
#[test]
fn read_only_model_measures_faces_in_3d() {
    let mut r = Rig::new(&PAIR, Mode::Clear);
    let (h, t) = r.wall_size();
    r.ed.model.set_query_only(true).unwrap();
    // the tops of the two walls: parallel faces
    r.click([3.0, 0.0, h]);
    r.click([3.0, 4.0, h]);
    let said = r.ed.status.clone().unwrap_or_default();
    let want = crate::units::display_length(4.0 - 2.0 * t, r.ed.tool.units);
    assert!(said.contains(&want), "{said} / {want}");
    assert!(r.saved().is_empty());
}

/// A body with no wall, slab or mass features is measured by its flat faces, and says why
/// when it cannot be.
#[test]
fn any_body_is_measured_by_its_faces_or_says_why() {
    use super::measure_tool::{face_click, Surface};
    use ddc_render::glam::DVec3;
    let mut ed = Editor::new_in_memory().unwrap();
    let v: [DVec3; 8] = std::array::from_fn(|i| {
        DVec3::new(
            f64::from((i & 1) as u8) * 2.0,
            f64::from((i >> 1 & 1) as u8) * 3.0,
            f64::from((i >> 2) as u8),
        )
    });
    let box_tris: Vec<[DVec3; 3]> = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]])
    .collect();
    let top = || {
        Some(Surface {
            tris: box_tris.clone(),
            at: DVec3::new(1.0, 1.0, 1.0),
            normal: DVec3::Z,
            cut: vec![],
        })
    };
    let mut picks = super::measure_saved::Picks::default();
    face_click(&mut ed, &mut picks, Mode::Area, None, top()).unwrap();
    let saved = ed.model.measures_in_view(ViewKey::ThreeD).unwrap();
    assert!((value(&saved[0]) - 6.0).abs() < 1e-6);
    face_click(&mut ed, &mut picks, Mode::Volume, None, top()).unwrap();
    assert!(
        ed.status.clone().unwrap_or_default().contains("6.00"),
        "{:?}",
        ed.status
    );
    let open = Some(Surface {
        tris: box_tris[2..].to_vec(),
        at: DVec3::new(1.0, 1.0, 1.0),
        normal: DVec3::Z,
        cut: vec![],
    });
    face_click(&mut ed, &mut picks, Mode::Volume, None, open).unwrap();
    assert_eq!(
        ed.status.clone().unwrap_or_default(),
        crate::tr("measure.open_body", &[])
    );
}

/// A click on a value picks the measurement: Delete removes it and one undo brings it back.
#[test]
fn a_saved_measurement_is_picked_by_its_value_and_deleted() {
    let mut r = Rig::new(&PAIR, Mode::Distance);
    let (h, t) = r.wall_size();
    let (a, b) = ([0.0, t, h], [6.0, t, h]);
    r.click(a);
    r.click(b);
    assert_eq!(r.saved().len(), 1);
    r.click([3.0, t, h]);
    assert_eq!(r.view.e3.ms.selected, Some(r.saved()[0].id));
    // a second click there starts the next measurement on the middle point; Escape drops it
    r.click([3.0, t, h]);
    assert_eq!(r.view.e3.ms.selected, None);
    assert!(!r.view.e3.ms.picks.is_empty());
    r.view.e3.ms.picks = Default::default();
    r.click([3.0, t, h]);
    assert_eq!(r.view.e3.ms.selected, Some(r.saved()[0].id));
    let walls =
        r.ed.model
            .sql()
            .query_row("SELECT COUNT(*) FROM wall", [], |x| x.get::<_, i64>(0))
            .unwrap();
    // what `pre_input` makes of the Delete key
    r.view.e3.keys.push(super::Key3::Delete);
    r.frame(vec![]);
    assert!(r.saved().is_empty());
    assert_eq!(
        r.ed.model
            .sql()
            .query_row("SELECT COUNT(*) FROM wall", [], |x| x.get::<_, i64>(0))
            .unwrap(),
        walls
    );
    r.ed.undo();
    assert_eq!(r.saved().len(), 1);
}

/// The tool says its mode, and its hint names the keys of the quick value and of leaving.
#[test]
fn the_tool_shows_its_mode_and_keys() {
    let mut r = Rig::new(&PAIR, Mode::Slope);
    r.frame(vec![]);
    let texts = r.texts();
    assert!(
        texts.contains(&crate::tools::measure::mode_name(Mode::Slope)),
        "{texts}"
    );
    assert!(
        texts.contains(&crate::tr("measure.hint.3d", &[])),
        "{texts}"
    );
    let hint = crate::tr_lang(false, "measure.hint.3d", &[]);
    assert!(hint.contains(" Q") && hint.contains("Esc"), "{hint}");
}

/// The point mode says where the snapped point is and how high above level zero.
#[test]
fn a_point_reads_its_coordinates() {
    let mut r = Rig::new(&PAIR, Mode::Point);
    let (h, t) = r.wall_size();
    r.click([6.0, t, h]);
    let said = r.ed.status.clone().unwrap_or_default();
    let want = crate::units::display_length(h, r.ed.tool.units);
    assert!(
        said.contains(&want) && said.contains(&crate::tr("measure.level_zero", &[])),
        "{said}"
    );
    assert!(r.saved().is_empty());
}

/// The scene's zero is the model point 1000;500: what is measured and said is of the model, and
/// the saved value is drawn between the clicked points.
#[test]
fn a_measurement_stands_right_with_the_scene_away_from_zero() {
    fn at(s: &egui::Shape, text: &str, out: &mut Vec<egui::Pos2>) {
        match s {
            egui::Shape::Text(t) if t.galley.text().contains(text) => out.push(t.pos),
            egui::Shape::Vec(v) => v.iter().for_each(|s| at(s, text, out)),
            _ => {}
        }
    }
    let far = PAIR.map(|(a, b)| ((a.0 + 1000.0, a.1 + 500.0), (b.0 + 1000.0, b.1 + 500.0)));
    let mut r = Rig::new(&far, Mode::Distance);
    r.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    r.ed.reload().unwrap();
    r.compose();
    let (h, t) = r.wall_size();
    // the points of the rig are those of the scene
    let (a, b) = ([0.0, t, h], [6.0, 4.0 - t, h]);
    r.click(a);
    r.click(b);
    let saved = r.saved();
    assert_eq!(saved.len(), 1, "{:?}", r.ed.status);
    for (got, want) in saved[0].points.iter().zip([a, b]) {
        let off = (got[0] - want[0] - 1000.0).hypot(got[1] - want[1] - 500.0).hypot(got[2] - want[2]);
        assert!(off < 1e-2, "{got:?} for {want:?}");
    }
    r.frame(vec![]);
    let text = crate::tools::measure::label_text(&r.ed, &saved[0]);
    let mut found = vec![];
    r.shapes.iter().for_each(|s| at(&s.shape, &text, &mut found));
    let mid = r.screen([3.0, 2.0, h]);
    assert!(found.iter().any(|p| (*p - mid).length() < 150.0), "{text} at {found:?}, not near {mid}");

    r.view.e3.ms.mode = Mode::Point;
    r.click(b);
    let said = r.ed.status.clone().unwrap_or_default();
    let x = crate::units::display_length(1006.0, r.ed.tool.units);
    assert!(said.contains(&x), "{said} without {x}");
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

/// A distance picked on wall corners follows the wall; one on the middle of a face stays and
/// its label says so.
#[test]
fn a_distance_follows_its_corners_or_says_it_does_not() {
    use crate::tools::measure::label_text;
    let fixed = crate::tr("measure.fixed", &[]);
    for (end, tied) in [(0.0, true), (2.0, false)] {
        let mut r = Rig::new(&PAIR, Mode::Distance);
        let (h, t) = r.wall_size();
        r.click([end, t, h]);
        r.click([end, 4.0 - t, h]);
        let before = r.saved()[0].clone();
        assert_eq!(before.spec.follows(), tied, "{before:?}");
        assert_eq!(label_text(&r.ed, &before).contains(&fixed), !tied);
        let wall: i64 =
            r.ed.model
                .sql()
                .query_row("SELECT MAX(id) FROM wall", [], |x| x.get(0))
                .unwrap();
        r.ed.model
            .move_elements(&[ddc_model::Target::Wall(wall)], (0.0, 1.0))
            .unwrap();
        let moved = value(&r.saved()[0]) - value(&before);
        assert_eq!((moved - 1.0).abs() < 0.02, tied, "{moved}");
    }
}

/// A flat grid of a million triangles from (0, 0) to (10, 10).
fn million() -> (super::pick::Bodies, super::math::Cam) {
    use super::pick::{Bodies, Body, Cat, Target};
    let (nx, ny) = (500u32, 1000u32);
    let pos = (0..=ny)
        .flat_map(|j| (0..=nx).map(move |i| Vec3::new(i as f32 * 0.02, j as f32 * 0.01, 0.0)))
        .collect();
    let tris = (0..ny)
        .flat_map(|j| {
            (0..nx).flat_map(move |i| {
                let a = j * (nx + 1) + i;
                let c = a + nx + 1;
                [[a, a + 1, c + 1], [a, c + 1, c]]
            })
        })
        .collect();
    let b = Bodies::from_list(vec![Body::own(Target::new(Cat::Mesh, 1), pos, tris, 0)]);
    let mut camera = ddc_render::OrbitCamera::default();
    camera.target = Vec3::new(5.0, 5.0, 0.0);
    camera.distance = 30.0;
    camera.pitch = 1.2;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0));
    (b, super::math::Cam::new(&camera, rect))
}

/// Moving the cursor over a large mesh walks its triangles once per camera, not every frame.
#[test]
fn a_moving_cursor_does_not_walk_a_large_mesh_again() {
    let (mut b, cam) = million();
    let scene = Scene::default();
    for k in 0..5u8 {
        let at = cam
            .to_screen(Vec3::new(3.0 + f32::from(k) * 0.5, 4.0, 0.0))
            .unwrap();
        let cover = b.cover(
            &scene,
            &cam,
            at,
            super::snap::RADIUS,
            &super::pick::ALL,
            &[],
        );
        let near = cover[0].tris.len();
        assert!(near > 0 && near < 50_000, "{near}");
    }
    assert_eq!(b.cover_walked, 1_000_000);
}

fn snaps_at(
    b: &mut super::pick::Bodies,
    cam: &super::math::Cam,
    p: Vec3,
    query: super::pick::Query<'_>,
    shapes: &[super::exact::Shape3],
) -> Vec<super::snap::Snap> {
    let inp = super::snap::Input {
        cam,
        pos: cam.to_screen(p).unwrap(),
        plane: None,
        step: 0.0,
        radius: super::snap::RADIUS,
        mask: super::snap::Mask::default(),
        grids: &[],
        exclude: &[],
        hits: None,
        query,
        shapes,
        from: None,
    };
    super::snap::candidates(b, &Scene::default(), &inp)
}

fn above(target: Vec3) -> super::math::Cam {
    let mut camera = ddc_render::OrbitCamera::default();
    camera.target = target;
    camera.distance = 30.0;
    camera.pitch = 1.2;
    camera.yaw = 0.7;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0));
    super::math::Cam::new(&camera, rect)
}

/// A body cut by the section box shows a section face: what is inside it is not offered.
#[test]
fn points_inside_a_cut_body_are_not_snapped() {
    use super::pick::{tests::cube, Bodies, Cat, Query, Target};
    let mut b = Bodies::from_list(vec![cube(Target::new(Cat::Column, 1), Vec3::ZERO, 4.0)]);
    let cam = above(Vec3::new(0.0, 0.0, 2.0));
    // the low corner farthest from the eye: the ray to it goes through the cut face
    let corner = [(-2.0, -2.0), (2.0, -2.0), (-2.0, 2.0), (2.0, 2.0)]
        .map(|(x, y)| Vec3::new(x, y, 0.0))
        .into_iter()
        .max_by(|a, c| a.distance(cam.eye).total_cmp(&c.distance(cam.eye)))
        .unwrap();
    let cut = Query {
        clip: Some(ddc_render::Aabb {
            min: Vec3::splat(-10.0),
            max: Vec3::new(10.0, 10.0, 2.0),
        })
        .into(),
        ..super::pick::ALL
    };
    let got = snaps_at(&mut b, &cam, corner, cut, &[]);
    assert!(got.iter().all(|s| s.p.distance(corner) > 1e-3), "{got:?}");
}

/// The axis of a round part lies inside it and still snaps.
#[test]
fn an_axis_inside_its_own_body_still_snaps() {
    use super::pick::{tests::cube, Bodies, Cat, Target};
    let t = Target::new(Cat::Column, 7);
    let mut b = Bodies::from_list(vec![cube(t, Vec3::ZERO, 2.0)]);
    let cam = above(Vec3::new(0.0, 0.0, 1.0));
    let d = |x: f64, y: f64, z: f64| ddc_geom::v3(x, y, z);
    let circle =
        ddc_geom::nurbs::Curve::circle(d(0.0, 0.0, 1.0), d(1.0, 0.0, 0.0), d(0.0, 1.0, 0.0), 0.3)
            .unwrap();
    let shapes = [super::exact::Shape3::new(t, vec![circle], None)];
    let got = snaps_at(
        &mut b,
        &cam,
        Vec3::new(0.3, 0.0, 1.0),
        super::pick::ALL,
        &shapes,
    );
    assert!(
        got.iter().any(|s| s.kind == super::snap::SnapKind::Curve),
        "{got:?}"
    );
}

/// Boxes 4 by 4 around the origin, one per (bottom, top), as one body.
fn layers(z: &[(f32, f32)]) -> super::pick::Bodies {
    use super::pick::{Bodies, Body, Cat, Target};
    let (mut pos, mut tris) = (vec![], vec![]);
    for &(z0, z1) in z {
        let o = pos.len() as u32;
        pos.extend((0..8u32).map(|i| {
            Vec3::new(
                if i & 1 == 0 { -2.0 } else { 2.0 },
                if i & 2 == 0 { -2.0 } else { 2.0 },
                if i & 4 == 0 { z0 } else { z1 },
            )
        }));
        for q in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            tris.push([o + q[0], o + q[1], o + q[2]]);
            tris.push([o + q[0], o + q[2], o + q[3]]);
        }
    }
    Bodies::from_list(vec![Body::own(Target::new(Cat::Column, 1), pos, tris, 0)])
}

fn below(z: f32) -> super::pick::Query<'static> {
    super::pick::Query {
        clip: Some(ddc_render::Aabb {
            min: Vec3::splat(-10.0),
            max: Vec3::new(10.0, 10.0, z),
        })
        .into(),
        ..super::pick::ALL
    }
}

/// The low corner farthest from the eye.
fn far_corner(cam: &super::math::Cam) -> Vec3 {
    [(-2.0, -2.0), (2.0, -2.0), (-2.0, 2.0), (2.0, 2.0)]
        .map(|(x, y)| Vec3::new(x, y, 0.0))
        .into_iter()
        .max_by(|a, c| a.distance(cam.eye).total_cmp(&c.distance(cam.eye)))
        .unwrap()
}

/// The meeting faces of two layers are two crossings: cut inside the lower one, its inside
/// stays hidden.
#[test]
fn a_cut_through_layers_keeps_its_cap() {
    let mut b = layers(&[(0.0, 1.0), (1.0, 2.0)]);
    let cam = above(Vec3::new(0.0, 0.0, 1.0));
    let corner = far_corner(&cam);
    let got = snaps_at(&mut b, &cam, corner, below(0.5), &[]);
    assert!(got.iter().all(|s| s.p.distance(corner) > 1e-3), "{got:?}");
}

/// An open sheet above the section box covers nothing below it.
#[test]
fn an_open_sheet_above_the_cut_hides_nothing() {
    use super::pick::{tests::cube, Bodies, Body, Cat, Target};
    let pos = vec![
        Vec3::new(-20.0, -20.0, 6.0),
        Vec3::new(20.0, -20.0, 6.0),
        Vec3::new(20.0, 20.0, 6.0),
        Vec3::new(-20.0, 20.0, 6.0),
    ];
    let sheet = Body::own(
        Target::new(Cat::Mesh, 2),
        pos,
        vec![[0, 1, 2], [0, 2, 3]],
        0,
    );
    let mut b = Bodies::from_list(vec![
        cube(Target::new(Cat::Column, 1), Vec3::ZERO, 2.0),
        sheet,
    ]);
    let cam = above(Vec3::new(0.0, 0.0, 1.0));
    let top = Vec3::new(1.0, 1.0, 2.0);
    let got = snaps_at(&mut b, &cam, top, below(4.0), &[]);
    assert!(got.iter().any(|s| s.p.distance(top) < 1e-3), "{got:?}");
}

/// A curve on the far side of its own body is hidden by it.
#[test]
fn a_back_edge_of_its_own_body_does_not_snap() {
    use super::pick::{tests::cube, Bodies, Cat, Target};
    let t = Target::new(Cat::Column, 7);
    let mut b = Bodies::from_list(vec![cube(t, Vec3::ZERO, 2.0)]);
    let cam = above(Vec3::new(0.0, 0.0, 1.0));
    let d = |x: f64, y: f64, z: f64| ddc_geom::v3(x, y, z);
    let circle =
        ddc_geom::nurbs::Curve::circle(d(0.0, 0.0, 0.0), d(1.0, 0.0, 0.0), d(0.0, 1.0, 0.0), 0.3)
            .unwrap();
    let shapes = [super::exact::Shape3::new(t, vec![circle], None)];
    let got = snaps_at(
        &mut b,
        &cam,
        Vec3::new(0.3, 0.0, 0.0),
        super::pick::ALL,
        &shapes,
    );
    assert!(
        got.iter().all(|s| s.kind != super::snap::SnapKind::Curve),
        "{got:?}"
    );
}

/// The section fill is a sheet across the body: it must not open the body, and a click on it
/// measures the cut.
#[test]
fn a_cut_wall_gives_its_volume_and_the_area_of_its_cut_face() {
    let r = Rig::new(&[((0.0, 0.0), (6.0, 0.0))], Mode::Volume);
    let width = 2.0 * r.wall_size().1;
    cut_wall(r, 1, width);
}

/// Each layer has its own fill: the cut face is all of them.
#[test]
fn a_cut_layered_wall_gives_the_whole_cut_face() {
    let mut r = Rig::new(&[((0.0, 0.0), (6.0, 0.0))], Mode::Volume);
    let layer = |material: &str, thickness| ddc_model::LayerSpec {
        material: material.into(),
        thickness,
    };
    let layers = [layer("brick", 0.2), layer("insulation", 0.1)];
    let wt = r.ed.model.add_wall_type("W two layers", &layers).unwrap();
    r.ed.model.sql().execute("UPDATE wall SET wtype=?1", [wt]).unwrap();
    r.ed.reload().unwrap();
    r.compose();
    cut_wall(r, 2, 0.3);
}

fn cut_wall(mut r: Rig, layers: usize, width: f64) {
    use super::measure_tool::{face_click, Surface};
    use super::pick::{Bodies, Query};
    use ddc_render::caps;
    let budget = caps::Budget { deadline: None, cancel: None };
    let plane = caps::Plane::axis(2, 1.2);
    let fills: Vec<_> = r
        .scene
        .meshes
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let cap = caps::plane_cap(m, &plane, ddc_render::style::TAG_CAP, 1e-3, &budget).ok()?.0?;
            Some((i, std::sync::Arc::new(cap)))
        })
        .collect();
    assert_eq!(fills.len(), layers, "one fill per layer");
    let n = fills[0].1.positions.len() as f32;
    let mid = fills[0].1.positions.iter().fold(Vec3::ZERO, |a, p| a + Vec3::from(*p) / n);
    let cats = vec![0; r.scene.meshes.len() + r.scene.instanced.len()];
    let scene = crate::view3d::scene::build(&r.scene, &cats, &|_| false, &fills);
    let q = Query {
        clip: Some(ddc_render::Aabb {
            min: Vec3::splat(-100.0),
            max: Vec3::new(100.0, 100.0, 1.2),
        })
        .into(),
        ..super::pick::ALL
    };
    let ray = ddc_render::Ray {
        origin: Vec3::new(mid.x, mid.y, 10.0),
        dir: Vec3::NEG_Z,
    };
    let mut bodies = Bodies::build(&r.ed, &scene);
    let hit = bodies.hits_in(&scene, &ray, &q)[0];
    let surface = || Some(Surface::of(&bodies, &scene, &hit, Default::default()));
    let full = crate::measure_api::volume(&surface().unwrap().tris).expect("a closed wall").value;
    let mut picks = super::measure_saved::Picks::default();
    face_click(&mut r.ed, &mut picks, Mode::Volume, None, surface()).unwrap();
    assert_ne!(r.ed.status.clone().unwrap_or_default(), crate::tr("measure.open_body", &[]));
    face_click(&mut r.ed, &mut picks, Mode::Area, None, surface()).unwrap();
    let height = r.wall_size().0;
    let area = value(&r.saved()[0]);
    assert!((area - 6.0 * width).abs() < 0.05, "{area}");
    assert!((area * height - full).abs() < 0.05, "{area} x {height} vs {full}");
}

/// A fill is strips that meet at T-junctions: the whole L is measured, not one strip.
#[test]
fn a_concave_cut_face_is_measured_whole() {
    use super::measure_tool::{face_click, Surface};
    use ddc_render::glam::DVec3;
    let strip = |x0: f64, x1: f64, y1: f64| {
        let p = |x, y| DVec3::new(x, y, 1.0);
        [
            [p(x0, 0.0), p(x1, 0.0), p(x1, y1)],
            [p(x0, 0.0), p(x1, y1), p(x0, y1)],
        ]
    };
    let l: Vec<[DVec3; 3]> = strip(0.0, 1.0, 2.0).into_iter().chain(strip(1.0, 3.0, 1.0)).collect();
    let surface = || {
        Some(Surface {
            tris: vec![],
            at: DVec3::new(0.5, 0.5, 1.0),
            normal: DVec3::Z,
            cut: l.clone(),
        })
    };
    let mut ed = Editor::new_in_memory().unwrap();
    let mut picks = super::measure_saved::Picks::default();
    face_click(&mut ed, &mut picks, Mode::Area, None, surface()).unwrap();
    face_click(&mut ed, &mut picks, Mode::Perimeter, None, surface()).unwrap();
    let saved = ed.model.measures_in_view(ViewKey::ThreeD).unwrap();
    assert_eq!(saved.len(), 2, "{:?}", ed.status);
    assert!((value(&saved[0]) - 4.0).abs() < 1e-4, "{}", value(&saved[0]));
    assert!((value(&saved[1]) - 10.0).abs() < 1e-4, "{}", value(&saved[1]));
}

/// After the first click the point is marked and the hint asks for the next one.
#[test]
fn the_first_pick_is_marked_and_the_next_one_asked_for() {
    fn rings(s: &egui::Shape) -> usize {
        match s {
            egui::Shape::Circle(c) if c.radius == crate::tools::measure::PICK_RING => 1,
            egui::Shape::Vec(v) => v.iter().map(rings).sum(),
            _ => 0,
        }
    }
    let mut r = Rig::new(&PAIR, Mode::Distance);
    let (h, t) = r.wall_size();
    r.click([0.0, t, h]);
    assert_eq!(r.shapes.iter().map(|s| rings(&s.shape)).sum::<usize>(), 1);
    assert!(r.texts().contains(&crate::tr("measure.hint.next", &[])), "{}", r.texts());
    r.click([6.0, 4.0 - t, h]);
    assert_eq!(r.shapes.iter().map(|s| rings(&s.shape)).sum::<usize>(), 0);
}

/// Points on a section face are picked by clicking: its corners, the joint between two layers
/// and any place inside it, all on the cut plane.
#[test]
fn a_cut_wall_is_measured_by_clicking_on_its_cut_face() {
    use super::snap::SnapKind;
    const Z: f32 = 1.2;
    let cut_wall = || {
        let mut r = Rig::new(&[((0.0, 0.0), (6.0, 0.0))], Mode::Distance);
        let layer = |material: &str, thickness| ddc_model::LayerSpec {
            material: material.into(),
            thickness,
        };
        let layers = [layer("brick", 0.4), layer("insulation", 0.2)];
        let wt = r.ed.model.add_wall_type("W cut", &layers).unwrap();
        r.ed.model.sql().execute("UPDATE wall SET wtype=?1", [wt]).unwrap();
        r.ed.reload().unwrap();
        r.view.camera.target = Vec3::new(3.0, 0.0, Z);
        r.view.camera.distance = 8.0;
        r.compose();
        let budget = ddc_render::caps::Budget { deadline: None, cancel: None };
        let plane = ddc_render::caps::Plane::axis(2, Z);
        let fills: Vec<_> = r
            .scene
            .meshes
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                let tag = ddc_render::style::TAG_CAP;
                let cap = ddc_render::caps::plane_cap(m, &plane, tag, 1e-3, &budget).ok()?.0?;
                Some((i, std::sync::Arc::new(cap)))
            })
            .collect();
        // contour corners, what a click snaps to: the fill's triangles also break the straight ends
        let mut ys: Vec<f64> = fills
            .iter()
            .flat_map(|f| ddc_render::caps::outline(&f.1.positions, &f.1.triangles))
            .flatten()
            .map(|p| (f64::from(p[1]) * 1e4).round() / 1e4)
            .collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        assert_eq!(ys.len(), 3, "two layers: {ys:?}");
        let cats = crate::view3d::scene::categories(&r.ed, &r.scene);
        r.scene = crate::view3d::scene::build(&r.scene, &cats, &|_| false, &fills);
        r.view.section_box = Some(ddc_render::Aabb {
            min: Vec3::splat(-100.0),
            max: Vec3::new(100.0, 100.0, Z),
        });
        r.frame(vec![]);
        (r, ys)
    };
    // y of the two faces of the wall and of the joint
    let ys = cut_wall().1;
    let (lo, joint, hi) = (ys[0], ys[1], ys[2]);
    let thick = if joint - lo > hi - joint { (lo + joint) / 2.0 } else { (joint + hi) / 2.0 };
    let z = f64::from(Z);
    for (a, b, kind, want) in [
        // corner to corner: the whole wall, then one layer
        ([0.0, lo, z], [0.0, hi, z], SnapKind::Vertex, hi - lo),
        ([0.0, lo, z], [0.0, joint, z], SnapKind::Vertex, joint - lo),
        // face to face through the cut, and from a face to the joint
        ([3.0, lo, z], [3.0, hi, z], SnapKind::Mid, hi - lo),
        ([3.0, joint, z], [3.0, hi, z], SnapKind::Mid, hi - joint),
        // two places inside the cut face
        ([2.0, thick, z], [4.0, thick, z], SnapKind::Face, 2.0),
    ] {
        let mut r = cut_wall().0;
        for p in [a, b] {
            r.hover(p);
            let s = r.view.e3.snap.expect("a snap on the cut face");
            assert_eq!(s.kind, kind, "{p:?}");
            assert!((s.p.z - Z).abs() < 1e-3, "on the cut plane: {s:?}");
            r.click(p);
        }
        let got = value(r.saved().last().expect("saved"));
        assert!((got - want).abs() < 0.02, "{a:?} {b:?}: {got} vs {want}");
    }
}
