// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The buttons of the 3D view pressed from the plan and in 3D, in the whole window: what they need
//! of the scene is there when they run, and nothing hidden or switched on goes unseen.
use super::EditorApp;
use crate::editor::{Editor, Sel};
use crate::modify_tools::tests::walls;
use crate::wall_tool::Mode;
use ddc_model::ViewKey;
use ddc_render::Aabb;
use egui::{Event, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
}

impl Win {
    /// Two walls 4 m long, at y = 0 and y = 2; the plan is shown and 3D was not yet.
    fn new() -> Self {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        Self::of(ed)
    }

    fn of(mut ed: Editor) -> Self {
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        ed.set_mode(Mode::Select);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        let mut w = Win { a, ctx: egui::Context::default(), t: 0.0 };
        w.settle();
        w
    }

    fn in_3d() -> Self {
        let mut w = Self::new();
        assert!(w.a.run("view.3d"));
        w.settle();
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    /// Frames until the waiting command ran and the camera stands.
    fn settle(&mut self) {
        for _ in 0..400 {
            self.frame(vec![]);
            if !self.a.view.nav.late.waiting() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..25 {
            self.frame(vec![]);
        }
        assert!(!self.a.view.nav.late.waiting(), "the command never ran");
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        self.frame(vec![]);
    }

    fn pick(&mut self, i: usize) -> Sel {
        let s = Sel::Wall(self.a.ed.walls[i].id);
        self.a.ed.selection = vec![s];
        s
    }

    fn cut(&self) -> Aabb {
        self.a.view.section_box.expect("a section box")
    }
}

#[test]
fn a_section_box_from_the_plan_goes_round_the_selection() {
    for cmd in ["view.section_box", "view.section_box_fit"] {
        let mut w = Win::new();
        let s = w.pick(0);
        assert!(w.a.run(cmd));
        assert!(w.a.view3d, "{cmd}: 3D is shown at once");
        w.settle();
        let b = w.cut();
        assert!(b.max.y < 1.5 && b.max.x > 3.9, "{cmd}: round the wall at y = 0, not {b:?}");
        assert_eq!(w.a.ed.selection, vec![s], "{cmd}: the selection stays");
    }
}

#[test]
fn zoom_to_selection_from_the_plan_ends_where_it_does_in_3d() {
    let mut w = Win::in_3d();
    let whole = w.a.view.camera.clone();
    w.pick(0);
    assert!(w.a.run("view.zoom_sel_3d"));
    w.settle();
    let want = w.a.view.camera.clone();
    assert!((want.target - whole.target).length() > 0.3, "the wall is not the whole model");
    let mut w = Win::new();
    w.pick(0);
    assert!(w.a.run("view.zoom_sel_3d"));
    w.settle();
    let c = &w.a.view.camera;
    let same = (c.target - want.target).length() < 0.05 && (c.distance / want.distance - 1.0).abs() < 0.02;
    assert!(w.a.view3d && same, "{c:?}, in 3D {want:?}");
}

#[test]
fn zoom_to_what_was_drawn_after_3d_was_last_shown_finds_it() {
    let mut w = Win::in_3d();
    w.a.view3d = false;
    w.settle();
    walls(&mut w.a.ed, &[((20.0, 0.0), (24.0, 0.0))]);
    let last = w.a.ed.walls.len() - 1;
    w.pick(last);
    assert!(w.a.run("view.zoom_sel_3d"));
    w.settle();
    let t = w.a.view.camera.target;
    assert!(w.a.view3d && t.x > 18.0, "on the new wall, not {t}");
}

/// A wall is drawn at x = 20..24 and selected; 3D was last composed before it.
fn drawn_since(w: &mut Win) {
    walls(&mut w.a.ed, &[((20.0, 0.0), (24.0, 0.0))]);
    let last = w.a.ed.walls.len() - 1;
    w.pick(last);
}

/// A column 3 m high on the active level.
fn column(w: &mut Win, at: (f64, f64)) -> Sel {
    let m = &mut w.a.ed.model;
    let member_type = m.add_catalog_member_type("R 400x400").unwrap();
    let c = ddc_model::ColumnSpec {
        level: w.a.ed.level,
        top_level: None,
        member_type,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let id = w.a.ed.model.add_column(&c).unwrap();
    w.a.ed.reload().unwrap();
    Sel::Body(crate::editor::bodies::BodyKind::Column, id)
}

#[test]
fn a_box_round_a_wall_and_a_column_holds_them_both() {
    let mut w = Win::in_3d();
    let col = column(&mut w, (20.0, 1.0));
    w.settle();
    let wall = w.pick(0);
    w.a.ed.selection = vec![wall, col];
    w.settle();
    let both = |b: Aabb| b.min.x < 0.1 && b.max.x > 20.0;
    let own = crate::view3d::boxdrag::selected_bounds(&w.a.view, &w.a.scene).expect("a selection");
    assert!(both(own), "the button by the cube: {own:?}");
    for cmd in ["view.section_box", "view.section_box_fit"] {
        w.a.view.section_box = None;
        assert!(w.a.run(cmd));
        w.settle();
        assert!(both(w.cut()), "{cmd}: {:?}", w.cut());
    }
}

/// One looks into the room: the cut runs under its ceiling, or under its own height without one.
#[test]
fn a_box_from_a_room_ends_just_under_its_ceiling() {
    for ceiling in [None, Some(2.5)] {
        let mut ed = Editor::new_in_memory().unwrap();
        let ring = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let sides: Vec<_> = (0..4).map(|i| (ring[i], ring[(i + 1) % 4])).collect();
        walls(&mut ed, &sides);
        let level = ed.level;
        let room = ddc_model::RoomSpec { level, name: "R".into(), number: "1".into(), point: (2.0, 2.0), height: 2.8 };
        let room = ed.model.add_room(&room).unwrap();
        if let Some(height) = ceiling {
            let layer = ddc_model::LayerSpec { material: "c".into(), thickness: 0.05 };
            let slab_type = ed.model.add_slab_type("Ceiling R", &[layer]).unwrap();
            ed.model.add_ceiling(&ddc_model::CeilingSpec { level, slab_type, height, outer: ring.to_vec(), holes: vec![] }).unwrap();
        }
        ed.reload().unwrap();
        let top = ceiling.unwrap_or(2.8) as f32;
        let mut w = Win::of(ed);
        assert!(w.a.run("view.3d"));
        w.a.ed.selection = vec![Sel::Room(room)];
        w.settle();
        let own = crate::view3d::boxdrag::selected_bounds(&w.a.view, &w.a.scene).expect("a selection");
        for cmd in ["view.section_box", "view.section_box_fit", "cube"] {
            w.a.view.section_box = None;
            if cmd == "cube" {
                w.a.view.toggle_section_box(Some(own));
            } else {
                assert!(w.a.run(cmd));
            }
            w.settle();
            let b = w.cut();
            assert!(b.max.z < top && b.max.z > top - 0.2, "{cmd}: under {top}, not {b:?}");
            assert!(b.min.z < -0.2 && b.max.x > 4.0, "{cmd}: the floor and the walls stay: {b:?}");
        }
    }
}

/// Columns have no range in the scene: 3D knows them by its own selection, taken over when it draws.
#[test]
fn a_column_selected_on_the_plan_is_the_one_framed_and_cut() {
    let mut w = Win::new();
    let member_type = w.a.ed.model.add_catalog_member_type("R 400x400").unwrap();
    let level = w.a.ed.level;
    let [near, far] = [2.0, 20.0].map(|x| {
        let c = ddc_model::ColumnSpec {
            level,
            top_level: None,
            member_type,
            structural: true,
            at: (x, 1.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        };
        Sel::Body(crate::editor::bodies::BodyKind::Column, w.a.ed.model.add_column(&c).unwrap())
    });
    w.a.ed.reload().unwrap();
    for cmd in ["view.zoom_sel_3d", "view.section_box"] {
        w.a.ed.selection = vec![near];
        assert!(w.a.run("view.3d"));
        w.settle();
        w.a.view3d = false;
        w.settle();
        w.a.ed.selection = vec![far];
        assert!(w.a.run(cmd));
        w.settle();
        let x = match cmd {
            "view.section_box" => w.cut().min.x,
            _ => w.a.view.camera.target.x,
        };
        assert!(w.a.view3d && x > 18.0, "{cmd}: the column at x = 20, not {x}");
    }
}

#[test]
fn a_waiting_command_goes_with_esc_or_another_selection() {
    let esc = Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    for by_esc in [true, false] {
        let mut w = Win::in_3d();
        w.a.view3d = false;
        w.settle();
        drawn_since(&mut w);
        assert!(w.a.run("view.section_box"));
        assert!(w.a.view.nav.late.waiting());
        if by_esc {
            w.frame(vec![esc.clone()]);
        } else {
            w.pick(0);
        }
        w.settle();
        assert_eq!(w.a.view.section_box, None, "Esc: {by_esc}");
    }
}

/// With nothing selected the selection cannot tell that another project came or a step went back.
#[test]
fn a_waiting_command_does_not_outlive_the_project_or_another_command() {
    type Then = fn(&mut EditorApp);
    let then: [(&str, Then); 3] = [
        ("another project", |a| crate::project_ui::after_swap(a)),
        ("undo", |a| assert!(a.run("edit.undo"))),
        ("a command with nothing to do", |a| assert!(a.run("ai.reject"))),
    ];
    for (what, then) in then {
        let mut w = Win::in_3d();
        w.a.view3d = false;
        w.settle();
        drawn_since(&mut w);
        w.a.ed.selection.clear();
        assert!(w.a.run("view.section_box"));
        assert!(w.a.view.nav.late.waiting(), "{what}");
        then(&mut w.a);
        assert!(!w.a.view.nav.late.waiting(), "{what}");
        w.settle();
        assert_eq!(w.a.view.section_box, None, "{what}");
    }
}

#[test]
fn a_section_box_goes_round_what_was_drawn_since_the_last_frame() {
    let mut w = Win::in_3d();
    drawn_since(&mut w);
    assert!(w.a.run("view.section_box"));
    w.settle();
    assert!(w.cut().min.x > 18.0, "round the new wall, not {:?}", w.cut());
}

#[test]
fn the_assistants_section_box_is_cut_from_the_model_as_it_is() {
    use crate::ai::{view_state::apply, view_tools::ViewCmd};
    let mut w = Win::in_3d();
    w.a.view3d = false;
    w.settle();
    drawn_since(&mut w);
    let ask = |on| ViewCmd::ThreeD { fit: false, section_box: Some(on) };
    apply(&mut w.a, &ask(true));
    assert!(w.a.view3d, "3D is shown at once");
    w.settle();
    assert!(w.cut().min.x > 18.0, "round the new wall, not {:?}", w.cut());
    // asked off from the plan, with a selection: off, not moved to the selection
    w.a.view3d = false;
    w.settle();
    w.pick(0);
    apply(&mut w.a, &ask(false));
    w.settle();
    assert!(w.a.view3d && w.a.view.section_box.is_none());
}

#[test]
fn a_level_view_and_a_section_plane_from_the_plan_cut_the_model() {
    for cmd in ["view.level_3d", "view.section_plane"] {
        let mut w = Win::new();
        assert!(w.a.run(cmd));
        w.settle();
        assert!(w.a.view3d && w.a.view.section_box.is_some(), "{cmd}");
        assert_eq!(w.a.view.nav.level_view.is_some(), cmd == "view.level_3d");
    }
}

#[test]
fn zoom_to_nothing_leaves_the_plan() {
    let mut w = Win::new();
    w.a.ed.status = None;
    assert!(w.a.run("view.zoom_sel_3d"));
    assert!(w.a.ed.status.is_some(), "it says why");
    w.settle();
    assert!(!w.a.view3d);
}

/// A box left on in 3D is not switched off by a press on the plan, where nobody sees it.
#[test]
fn a_box_out_of_sight_is_shown_and_not_switched_off() {
    let mut w = Win::in_3d();
    assert!(w.a.run("view.section_box"));
    w.settle();
    let whole = w.cut();
    w.a.view3d = false;
    w.settle();
    assert!(w.a.run("view.section_box"));
    w.settle();
    assert!(w.a.view3d);
    assert_eq!(w.cut(), whole, "the same box");
    w.a.view3d = false;
    w.settle();
    w.pick(0);
    assert!(w.a.run("view.section_box"));
    w.settle();
    assert!(w.cut().max.y < 1.5, "round the selection");
    assert!(w.a.run("view.section_box"));
    assert_eq!(w.a.view.section_box, None, "in sight it goes off");
}

#[test]
fn a_mode_out_of_sight_is_shown_first_and_goes_off_with_the_next_press() {
    type On = fn(&EditorApp) -> bool;
    let modes: [(&str, On); 6] = [
        ("view.walk", |a| a.view.nav.walk.is_some()),
        ("view.orbit_auto", |a| a.view.nav.auto_orbit),
        ("view.section_plane", |a| a.view.section_plane.is_some()),
        ("view.section_face", |a| a.view.face_pick),
        ("view.vg_3d", |a| a.view.nav.vg_open),
        ("view.services_3d", |a| crate::view3d::focus::is_on(&a.view.nav)),
    ];
    for (id, on) in modes {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::mep3d::demo(&mut ed).unwrap();
        let mut w = Win::of(ed);
        assert!(w.a.run("view.3d"));
        w.settle();
        assert!(w.a.run(id));
        assert!(on(&w.a), "{id} is on");
        w.a.view3d = false;
        assert!(w.a.run(id));
        assert!(w.a.view3d && on(&w.a), "{id}: shown, still on");
        assert!(w.a.run(id));
        assert!(!on(&w.a), "{id}: off in sight");
    }
}

/// A walk needs perspective; whatever ends it gives the parallel view back.
#[test]
fn every_way_out_of_a_walk_gives_the_parallel_view_back() {
    for cmd in ["view.zoom_fit", "view.zoom_sel_3d", "view.level_3d", "view.walk"] {
        let mut w = Win::in_3d();
        w.pick(0);
        w.a.view.camera.ortho = true;
        assert!(w.a.run("view.walk"));
        w.settle();
        assert!(w.a.view.nav.walk.is_some() && !w.a.view.camera.ortho);
        assert!(w.a.run(cmd));
        w.settle();
        assert!(w.a.view.nav.walk.is_none() && w.a.view.camera.ortho, "{cmd}");
    }
}

#[test]
fn show_all_brings_back_what_the_3d_view_keeps_hidden() {
    let mut w = Win::in_3d();
    let s = w.pick(0);
    w.a.plan.b.vis.hide(&[s]);
    w.a.plan.b.vis.keep_in_view(&mut w.a.ed, ViewKey::ThreeD);
    w.settle();
    let kept = |w: &Win| w.a.ed.model.view_hidden(ViewKey::ThreeD).unwrap().len();
    assert_eq!(kept(&w), 1);
    hide_walls(&mut w);
    assert!(w.a.run("view.reveal_3d"));
    assert_eq!(kept(&w), 0, "the element");
    assert_eq!(w.a.view.nav.rule_hidden(), ["wall"], "a switch without undo stays");
    let said = w.a.ed.status.clone().unwrap_or_default();
    let key = "view.vg_3d";
    assert!(said.contains(&w.a.label(key)), "and it says where: {said}");
}

/// A selection from the table can be hidden in 3D: no box round the whole model, and it says where to look.
#[test]
fn a_hidden_selection_is_named_with_the_way_back() {
    type Hide = fn(&mut Win, Sel);
    let ways: [(&str, Hide); 3] = [
        ("view.reveal_3d", |w, s| w.a.plan.b.vis.hide(&[s])),
        ("view.reveal_3d", |w, s| {
            w.a.plan.b.vis.hide(&[s]);
            w.a.plan.b.vis.keep_in_view(&mut w.a.ed, ViewKey::ThreeD);
        }),
        ("view.vg_3d", |w, _| hide_walls(w)),
    ];
    for (back, hide) in ways {
        for cmd in ["view.section_box", "view.section_box_fit", "view.section_plane", "view.zoom_sel_3d", "view.zoom_sel"] {
            let mut w = Win::in_3d();
            let s = w.pick(0);
            hide(&mut w, s);
            // hiding in the view lets the selection go on the next frame; the table selects it after that
            w.settle();
            w.a.ed.selection = vec![s];
            w.settle();
            assert_eq!(w.a.ed.selection, vec![s], "{cmd}, way back {back}: the hidden wall stays selected");
            let camera = w.a.view.camera.target;
            w.a.ed.status = None;
            assert!(w.a.run(cmd));
            let said = w.a.ed.status.clone().unwrap_or_default();
            let seen = w.a.selection_hidden_3d();
            assert!(said.contains(&w.a.label(back)), "{cmd}, way back {back}: said {said:?}, hidden {seen:?}");
            w.settle();
            assert!(w.a.view.section_box.is_none() && w.a.view.section_plane.is_none(), "{cmd}: nothing is cut");
            assert!((w.a.view.camera.target - camera).length() < 1e-3, "{cmd}: the camera stays");
        }
    }
    // with something of it in sight the command does its work, and a box that is on goes off
    let mut w = Win::in_3d();
    let s = w.pick(0);
    w.a.plan.b.vis.hide(&[s]);
    let seen = w.pick(1);
    w.a.ed.selection = vec![s, seen];
    w.settle();
    assert!(w.a.run("view.section_box"));
    w.settle();
    assert!(w.cut().min.y > 1.0, "round the wall in sight, not {:?}", w.cut());
    w.a.ed.selection = vec![s];
    w.settle();
    assert!(w.a.run("view.section_box"));
    assert_eq!(w.a.view.section_box, None);
}

fn hide_walls(w: &mut Win) {
    let off = crate::view3d::CatRule { visible: false, ..Default::default() };
    w.a.view.nav.rules.insert("wall".into(), off);
    w.settle();
}

/// A category switched off in the graphics window is named over the view; a click shows it again.
#[test]
fn a_hidden_category_is_named_over_3d_with_the_way_back() {
    let mark = egui::Id::new("layout.v3d_kept");
    let mut w = Win::in_3d();
    assert!(w.ctx.data(|d| d.get_temp::<Rect>(mark)).is_none(), "nothing is hidden");
    hide_walls(&mut w);
    let at = w.ctx.data(|d| d.get_temp::<Rect>(mark)).expect("the mark").center();
    w.click(at);
    assert!(w.a.view.nav.rule_hidden().is_empty(), "the click shows the walls");
    w.ctx.data_mut(|d| d.remove::<Rect>(mark));
    w.settle();
    assert!(w.ctx.data(|d| d.get_temp::<Rect>(mark)).is_none(), "the mark is gone");
}

#[test]
fn hiding_a_category_from_the_plan_shows_it_in_3d() {
    for cmd in ["view.hide_cat_3d", "view.isolate_cat_3d"] {
        let mut w = Win::new();
        w.pick(0);
        assert!(w.a.run(cmd));
        assert!(w.a.view3d && w.a.view.nav.temp.is_some(), "{cmd}");
    }
}

#[test]
fn the_mark_of_hidden_elements_stands_clear_of_the_box_panel() {
    let mut w = Win::in_3d();
    let s = w.pick(0);
    w.a.plan.b.vis.hide(&[s]);
    w.a.plan.b.vis.keep_in_view(&mut w.a.ed, ViewKey::ThreeD);
    w.a.ed.selection.clear();
    assert!(w.a.run("view.section_box"));
    w.settle();
    let id = egui::Id::new(("ddc.hidden_in_view", ViewKey::ThreeD.parts()));
    let mark = w.ctx.memory(|m| m.area_rect(id)).expect("the mark");
    let panel = w.ctx.data(|d| d.get_temp::<Option<Rect>>(egui::Id::new("layout.v3d_box"))).flatten().expect("the panel");
    assert!(!mark.intersects(panel), "{mark:?} over {panel:?}");
}
