// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_geom::component::{Family, Lod};
use egui::{pos2, Event, PointerButton};

const DOOR: &str = "ddcf 4
family Door
category door
host wall
extrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)
joint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)
";

fn door(saved: Vec<(String, f64)>) -> JointPreview {
    let f = Family::parse(DOOR).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let mut p = JointPreview::default();
    p.follow("door", || Some(Source { motion: f.motion(&r).unwrap(), drawn: f.build_shown(&r, Lod::Medium).unwrap(), saved }));
    p
}

/// Seen from above, 200 points to a metre.
fn project(p: V3) -> Option<(Pos2, f32)> {
    Some((pos2(200.0 + 200.0 * p.x as f32, 400.0 - 200.0 * p.y as f32), -p.z as f32))
}

struct View {
    ctx: egui::Context,
    jp: JointPreview,
    time: f64,
    /// 3D panes side by side, each 600 points wide and showing the same top view.
    panes: usize,
    pick: bool,
}

impl View {
    fn frame(&mut self, events: Vec<Event>) {
        let screen = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0 * self.panes as f32, 600.0));
        self.time += 0.1;
        let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(self.time), ..Default::default() };
        let (jp, panes, pick) = (&mut self.jp, self.panes, self.pick);
        let _ = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                jp.tick(ui);
                for i in 0..panes {
                    let dx = 600.0 * i as f32;
                    let clip = Rect::from_min_max(pos2(dx, 0.0), pos2(dx + 600.0, 600.0));
                    let shifted = |p: V3| project(p).map(|(q, z)| (pos2(q.x + dx, q.y), z));
                    jp.handle_if(pick, ui, egui::Id::new("t"), clip, &shifted, Units::Metric);
                    jp.esc(ui);
                }
            });
        });
    }

    fn new() -> View {
        View::with(1)
    }

    fn with(panes: usize) -> View {
        let mut v = View { ctx: egui::Context::default(), jp: door(vec![]), time: 0.0, panes, pick: true };
        v.frame(vec![]);
        v.frame(vec![]);
        v
    }

    fn at(&self, degrees: f64) -> Pos2 {
        let anchor = self.jp.anchor(0).unwrap();
        let path = self.jp.path(0, anchor);
        let v = degrees.to_radians();
        project(path.iter().min_by(|a, b| (a.0 - v).abs().total_cmp(&(b.0 - v).abs())).unwrap().1).unwrap().0
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    }

    fn pull_to(&mut self, degrees: f64) {
        let mut d = 0.0;
        while d < degrees {
            d = (d + 15.0f64).min(degrees);
            let to = self.at(d);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![]);
        }
    }

    fn degrees(&self) -> f64 {
        self.jp.value(0).to_degrees()
    }
}

#[test]
fn a_pull_along_the_arc_moves_the_preview_and_saves_nothing() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.pull_to(45.0);
    assert!((v.degrees() - 45.0).abs() < 1e-6, "{}", v.degrees());
    let to = v.at(45.0);
    v.button(to, false);
    assert!(v.jp.active.is_none() && v.jp.changed());
    assert_eq!(v.jp.unsaved().len(), 1);
    assert!(v.jp.posed().is_some());
    v.jp.reset();
    assert!(!v.jp.changed() && v.jp.posed().is_none());
}

#[test]
fn esc_puts_back_and_a_pull_ends_outside_the_view() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.pull_to(30.0);
    v.key(Key::Escape);
    assert!(v.jp.active.is_none() && !v.jp.changed(), "{}", v.degrees());
    v.button(knob, false);
    v.button(knob, true);
    v.pull_to(30.0);
    v.frame(vec![Event::PointerMoved(pos2(900.0, 900.0))]);
    assert!(v.jp.active.is_none());
    assert!((v.degrees() - 30.0).abs() < 1e-6, "{}", v.degrees());
}

#[test]
fn arrow_keys_step_a_focused_handle() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.button(knob, false);
    assert!(v.jp.takes_keys());
    v.key(Key::ArrowUp);
    v.key(Key::ArrowUp);
    assert!((v.degrees() - 10.0).abs() < 1e-6, "{}", v.degrees());
}

#[test]
fn play_goes_between_the_limits_and_a_press_stops_it() {
    let mut v = View::new();
    v.jp.toggle_play(v.time);
    let mut seen = vec![];
    for _ in 0..45 {
        v.frame(vec![]);
        seen.push(v.degrees());
    }
    let top = seen.iter().copied().fold(0.0, f64::max);
    assert!(top > 80.0 && seen.last().unwrap() < &top, "{seen:?}");
    v.button(pos2(10.0, 10.0), true);
    let stopped = v.degrees();
    v.frame(vec![]);
    assert!(!v.jp.playing() && v.degrees() == stopped);
}

#[test]
fn a_neighbour_is_marked_only_from_a_check_of_the_shown_position() {
    let mut p = door(vec![]);
    let wall = ("wall".to_string(), 7);
    let found = SwingContacts { whole: true, ways: vec![("Swing".into(), 0.0, wall.clone(), 60f64.to_radians(), 90f64.to_radians())] };
    assert_eq!(p.meeting(Some(&found)), Meet::Drawn);
    p.set_value(0, 30f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::Clear);
    assert_eq!(p.meeting(None), Meet::Unchecked);
    p.set_value(0, 70f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::At(vec![(wall, 60f64.to_radians())]));
    // a check that did not follow every way says nothing where it met nothing
    p.set_value(0, 30f64.to_radians());
    assert_eq!(p.meeting(Some(&SwingContacts { whole: false, ..found })), Meet::Unchecked);
}

#[test]
fn the_preview_starts_at_the_saved_position() {
    let p = door(vec![("Swing".into(), 45f64.to_radians())]);
    assert!((p.value(0) - 45f64.to_radians()).abs() < 1e-9 && !p.changed());
}

#[test]
fn a_second_pane_neither_ends_a_pull_nor_takes_the_keys() {
    let mut v = View::with(2);
    let knob = v.at(0.0);
    v.button(knob, true);
    v.pull_to(45.0);
    v.frame(vec![]);
    v.frame(vec![]);
    assert!(v.jp.active.is_some(), "the other pane ended the pull");
    assert!((v.degrees() - 45.0).abs() < 1e-6, "{}", v.degrees());
    let to = v.at(45.0);
    v.button(to, false);
    v.frame(vec![]);
    assert!(v.jp.takes_keys(), "the pane drawn last took the focus away");
}

#[test]
fn delete_with_the_knob_focused_does_not_reach_the_part() {
    for focus in [true, false] {
        let mut v = View::with(2);
        if focus {
            let knob = v.at(0.0);
            v.button(knob, true);
            v.button(knob, false);
            v.frame(vec![]);
        }
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let family = ed.model.load_family("family Rod\nextrude Rod circle(0, 0, 2mm) z(0, 2000mm)\ntype \"Standard\"\n").unwrap();
        let ctype = ed.model.comp_types(family).unwrap()[0].0;
        let id = ed.model.add_component(&ddc_model::CompSpec::at(ed.level, ctype, 1.0, 1.0)).unwrap();
        ed.revision += 1;
        ed.selection = vec![crate::editor::Sel::Comp(id)];
        let mut a = crate::shell::EditorApp::new(ed, None, "test".into());
        a.view3d = true;
        assert_eq!(v.jp.takes_keys(), focus, "after both panes are drawn");
        a.ed.joint_view = std::mem::take(&mut v.jp);
        let delete = Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let input = egui::RawInput { events: vec![delete], ..Default::default() };
        let _ = v.ctx.run(input, |c| crate::edit3d::pre_input(&mut a, c));
        assert_eq!(a.ed.model.component(id).is_ok(), focus, "focus {focus}");
    }
}

#[test]
fn a_contact_at_the_drawn_position_is_said_only_for_the_way_that_goes_into_it() {
    let mut p = door(vec![]);
    let text = DOOR.replace("range(0deg, 90deg)", "range(-90deg, 90deg)");
    let f = Family::parse(&text).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    p.follow("both", || Some(Source { motion: f.motion(&r).unwrap(), drawn: f.build_shown(&r, Lod::Medium).unwrap(), saved: vec![] }));
    let wall = ("wall".to_string(), 7);
    let found = SwingContacts { whole: true, ways: vec![("Swing".into(), 0.0, wall.clone(), 0.0, 90f64.to_radians())] };
    p.set_value(0, 30f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::At(vec![(wall, 0.0)]));
    p.set_value(0, -30f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::Clear);
}

#[test]
fn the_knob_takes_the_pointer_only_under_the_select_tool() {
    let mut v = View::new();
    let knob = v.at(0.0);
    assert!(v.jp.over(knob));
    v.pick = false;
    v.frame(vec![]);
    assert!(!v.jp.over(knob));
    v.button(knob, true);
    assert!(v.jp.active.is_none() && !v.jp.takes_keys());
}

#[test]
fn a_click_on_the_moved_body_is_on_the_part() {
    let mut v = View::new();
    v.jp.hold(0.5).unwrap();
    v.frame(vec![]);
    let (b, _) = v.jp.posed().unwrap();
    let centre = b
        .mesh
        .triangles
        .iter()
        .find_map(|t| {
            let [a, b, c] = t.map(|i| project(b.mesh.positions[i as usize]).unwrap().0);
            let area = ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs();
            (area > 100.0).then(|| pos2((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0))
        })
        .unwrap();
    assert!(v.jp.over_body(centre));
    assert!(!v.jp.over_body(pos2(590.0, 590.0)));
    v.jp.reset();
    v.frame(vec![]);
    assert!(!v.jp.over_body(centre), "the scene holds the part again");
}

fn rows_frame(ctx: &egui::Context, jp: &mut JointPreview, events: Vec<Event>) {
    let screen = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 600.0));
    let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
    ctx.set_fonts(ddc_ui::theme::font_definitions());
    let _ = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            jp.rows(ui, Units::Metric, false);
        });
    });
}

#[test]
fn esc_with_a_focused_slider_puts_back() {
    let (ctx, mut jp) = (egui::Context::default(), door(vec![]));
    jp.hold(0.5).unwrap();
    rows_frame(&ctx, &mut jp, vec![]);
    let slider = jp.sliders[0];
    ctx.memory_mut(|m| m.request_focus(slider));
    rows_frame(&ctx, &mut jp, vec![]);
    rows_frame(&ctx, &mut jp, vec![]);
    let esc = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    rows_frame(&ctx, &mut jp, vec![esc]);
    assert!(!jp.changed(), "{}", jp.value(0).to_degrees());
}

#[test]
fn play_ends_when_its_sliders_are_gone() {
    let (ctx, mut jp) = (egui::Context::default(), door(vec![]));
    jp.toggle_play(0.0);
    rows_frame(&ctx, &mut jp, vec![]);
    let _ = ctx.run(Default::default(), |c| jp.settle(c.cumulative_pass_nr()));
    assert!(jp.playing(), "one frame behind is the order of panels and view");
    let _ = ctx.run(Default::default(), |c| jp.settle(c.cumulative_pass_nr()));
    assert!(!jp.playing());
}

/// Presses the knob in the second pane and pulls it to `degrees`, the button still down.
fn pull_in_second_pane(v: &mut View, degrees: f64) {
    let dx = egui::vec2(600.0, 0.0);
    let knob = v.at(v.degrees()) + dx;
    v.button(knob, true);
    let mut d = v.degrees();
    while d < degrees {
        d = (d + 15.0f64).min(degrees);
        let to = v.at(d) + dx;
        v.frame(vec![Event::PointerMoved(to)]);
        v.frame(vec![]);
    }
}

#[test]
fn a_pull_whose_pane_closed_is_dropped() {
    let mut v = View::with(2);
    pull_in_second_pane(&mut v, 45.0);
    assert!(v.jp.active.is_some());
    v.panes = 1;
    for _ in 0..3 {
        v.frame(vec![]);
    }
    assert!(v.jp.active.is_none());
}

#[test]
fn esc_in_a_pull_returns_to_where_it_started_from_any_pane() {
    let mut v = View::with(2);
    v.jp.hold(1.0 / 3.0).unwrap();
    v.frame(vec![]);
    pull_in_second_pane(&mut v, 60.0);
    assert!((v.degrees() - 60.0).abs() < 1e-6, "{}", v.degrees());
    // without the focus the first pane is free to hear Esc before the owner does
    v.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    v.key(Key::Escape);
    assert!((v.degrees() - 30.0).abs() < 1e-6, "{}", v.degrees());
}

/// A face of the moved body that is seen as a face, not edge on.
fn face_seen(jp: &JointPreview) -> [Pos2; 3] {
    let area = |t: &[Pos2; 3]| ((t[1] - t[0]).x * (t[2] - t[0]).y - (t[1] - t[0]).y * (t[2] - t[0]).x).abs();
    jp.bodies[0].faces.iter().map(|f| f.0).find(|t| area(t) > 400.0).unwrap()
}

#[test]
fn knob_and_body_end_at_the_edge_of_their_pane() {
    let mut v = View::new();
    v.jp.hold(0.5).unwrap();
    v.frame(vec![]);
    let hit = v.jp.knobs[0].1;
    v.jp.knobs[0].0.max.x = hit.center().x;
    assert!(v.jp.over(hit.center() - egui::vec2(5.0, 0.0)));
    assert!(!v.jp.over(hit.center() + egui::vec2(5.0, 0.0)));
    let face = face_seen(&v.jp);
    let centre = pos2((face[0].x + face[1].x + face[2].x) / 3.0, (face[0].y + face[1].y + face[2].y) / 3.0);
    assert!(v.jp.over_body(centre));
    v.jp.bodies[0].clip.max.x = centre.x - 1.0;
    assert!(!v.jp.over_body(centre));
}

#[test]
fn a_face_wider_than_the_pane_is_still_on_the_part() {
    let mut v = View::new();
    v.jp.hold(0.5).unwrap();
    // a pane inside the leaf, which stands at 45 degrees: no corner of a face falls in it
    let (s, c) = 45f64.to_radians().sin_cos();
    let centre = project(v3(0.45 * c - 0.02 * s, 0.45 * s + 0.02 * c, 0.0)).unwrap().0;
    let clip = Rect::from_center_size(centre, egui::vec2(4.0, 4.0));
    v.jp.bodies.clear();
    let jp = &mut v.jp;
    let _ = v.ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| jp.handle(ui, egui::Id::new("t"), clip, &project, Units::Metric));
    });
    assert!(v.jp.over_body(centre));
}

#[test]
fn what_is_in_front_of_the_moved_part_stays_pickable() {
    let mut v = View::new();
    v.jp.hold(0.5).unwrap();
    v.frame(vec![]);
    let face = face_seen(&v.jp);
    let centre = pos2((face[0].x + face[1].x + face[2].x) / 3.0, (face[0].y + face[1].y + face[2].y) / 3.0);
    // seen from above: the top of the leaf is 2.1 m up, depth -2.1
    assert!(!v.jp.hides(centre, -3.0), "above the door");
    assert!(v.jp.hides(centre, 0.0), "the floor under it");
}

#[test]
fn a_face_seen_at_a_grazing_angle_in_perspective_has_its_true_depth() {
    let mut v = View::new();
    // eye at the origin looking along y; a floor half a metre below it, from 1 m to 21 m away
    let seen = |x: f32, y: f32| pos2(300.0 + 500.0 * x / y, 300.0 + 500.0 * 0.5 / y);
    let face = ([seen(-1.0, 1.0), seen(1.0, 1.0), seen(0.0, 21.0)], [1.0, 1.0, 21.0]);
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 600.0));
    let pass = v.ctx.cumulative_pass_nr();
    v.jp.bodies = vec![Body { clip, faces: vec![face], pass, eye: Some(0.0) }];
    // this point of the screen is on the floor 5 m away
    let p = pos2(300.0, 350.0);
    assert!(!v.jp.hides(p, 4.95), "50 mm in front of the floor");
    assert!(v.jp.hides(p, 5.05), "50 mm behind it");
}

#[test]
fn a_face_with_a_corner_behind_the_camera_still_hides_and_takes_the_click() {
    let mut v = View::new();
    v.jp.hold(0.5).unwrap();
    v.jp.bodies.clear();
    // an eye at (0.4, 0.3, 1) looking along y: the hinge end of the leaf is behind it
    let close = |p: V3| {
        let w = p.y - 0.3;
        (w > 0.01).then(|| (pos2((300.0 + 500.0 * (p.x - 0.4) / w) as f32, (300.0 - 500.0 * (p.z - 1.0) / w) as f32), p.y as f32))
    };
    v.jp.look_from(Some(0.3));
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 600.0));
    let jp = &mut v.jp;
    let _ = v.ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| jp.handle(ui, egui::Id::new("t"), clip, &close, Units::Metric));
    });
    // the leaf crosses this pixel half a metre along y
    let p = pos2(544.0, 300.0);
    assert!(v.jp.over_body(p));
    assert!(v.jp.hides(p, 0.7), "behind the leaf");
    assert!(!v.jp.hides(p, 0.4), "in front of it");
}
