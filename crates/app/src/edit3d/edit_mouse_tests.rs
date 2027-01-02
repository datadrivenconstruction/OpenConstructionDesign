// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing and changing in the 3D view by pointer and keys alone: what is written stands where
//! the cursor was, whatever lies behind it.

use super::*;

impl Rig {
    pub(super) fn flat_look(&mut self) {
        self.a.view.camera.pitch = 0.45;
        self.settle();
    }

    pub(super) fn drag(&mut self, from: Pos2, to: Pos2) {
        self.frame(vec![Event::PointerMoved(from)]);
        self.mouse(from, true);
        for k in 1..=8 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))]);
        }
        self.mouse(to, false);
        self.settle();
    }

    /// A click past the double-click time of the last one.
    pub(super) fn lone_click(&mut self, p: [f64; 3]) {
        for _ in 0..30 {
            self.frame(vec![]);
        }
        self.click(p);
    }

    pub(super) fn slab(&mut self, offset: f64) {
        let level = self.a.ed.level;
        let m = &mut self.a.ed.model;
        let slab_type = m.default_slab_type().unwrap().0;
        let outer = vec![(-6.0, -6.0), (10.0, -6.0), (10.0, 10.0), (-6.0, 10.0)];
        m.add_slab(&SlabSpec { level, slab_type, offset, outer, holes: vec![] }).unwrap();
        self.a.ed.reload().unwrap();
        self.settle();
    }

    pub(super) fn raised(&mut self, z: f32, tool: Tool) {
        let (level, elev) = (self.a.ed.level, self.a.ed.scene_elevation());
        let e = &mut self.a.view.e3;
        (e.plane, e.plane_user, e.plane_elev) = (WorkPlane::level(level, z), true, elev);
        e.set_tool(tool);
        self.settle();
    }

    pub(super) fn ctrl_z(&mut self) {
        let modifiers = egui::Modifiers::COMMAND;
        self.frame(vec![Event::Key { key: Key::Z, physical_key: Some(Key::Z), pressed: true, repeat: false, modifiers }]);
        self.settle();
    }

    pub(super) fn half(&self) -> f64 {
        self.a.ed.current_type().unwrap().thickness() / 2.0
    }
}

pub(super) fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn the_height_arrow_follows_the_cursor_over_a_floor_behind_it() {
    for floor in [false, true] {
        let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
        if floor {
            r.slab(0.0);
        }
        r.flat_look();
        r.a.view.e3.gizmo = false;
        let w = r.walls()[0];
        r.pick(Target::new(Cat::Wall, w));
        let h = r.a.ed.walls[0].height;
        let (from, to) = (r.screen([2.0, 0.0, h]), r.screen([2.0, 0.0, h + 1.0]));
        r.drag(from, to);
        let s = &r.a.ed.walls[0];
        assert!(near(s.height, h + 1.0, 0.11), "floor {floor}: {} for {}, {}", s.height, h + 1.0, r.status());
        assert!(near(s.a.x, 0.0, 1e-6) && near(s.b.x, 4.0, 1e-6), "the wall stays in plan");
    }
}

#[test]
fn the_up_arrow_of_the_gizmo_lifts_by_the_path_of_the_cursor() {
    let mut r = Rig::new(&[]);
    r.slab(0.0);
    let c = r.column((2.0, 2.0));
    r.flat_look();
    r.a.view.e3.gizmo = true;
    r.pick(Target::new(Cat::Column, c));
    let o = {
        let e = &r.a.view.e3;
        e.gizmo_origin(e.bodies.as_ref().expect("bodies")).expect("a gizmo")
    };
    let rect = r.a.view.e3.rect.unwrap();
    let tip = gizmo::Shape::new(&Cam::new(&r.a.view.camera, rect), o).axis_end(2);
    let z = f64::from(o.z + (tip.z - o.z) * 0.8);
    let at = |z: f64| [f64::from(o.x), f64::from(o.y), z];
    let (from, to) = (r.screen(at(z)), r.screen(at(z + 1.0)));
    r.drag(from, to);
    let s = r.a.ed.model.column(c).unwrap();
    assert!(near(s.base_offset, 1.0, 0.11) && near(s.top_offset, 4.0, 0.11), "{} {} {}", s.base_offset, s.top_offset, r.status());
    assert_eq!(s.at, (2.0, 2.0), "straight up");
}

/// A wall started on the top corner of another wall starts on that wall, not metres behind it.
#[test]
fn a_wall_started_on_a_wall_corner_seen_in_3d_starts_there() {
    for tool in ["arch.wall", "e3d.wall"] {
        let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
        r.flat_look();
        let (h, t) = (r.a.ed.walls[0].height, r.half());
        assert!(r.a.run(tool));
        r.settle();
        r.lone_click([4.0, -t, h]);
        r.lone_click([4.0, -4.0, 0.0]);
        r.key(Key::Escape);
        let w = r.a.ed.walls.last().unwrap();
        assert_eq!(r.a.ed.walls.len(), 2, "{tool}: {}", r.status());
        let start = if w.a.y > w.b.y { w.a } else { w.b };
        assert!(near(start.x, 4.0, t + 1e-3) && near(start.y, 0.0, t + 1e-3), "{tool}: starts at {start:?}");
    }
}

#[test]
fn moving_by_a_far_corner_lands_on_that_corner() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0)), ((0.0, 4.0), (4.0, 4.0))]);
    // the corners differ in height, so one plane cannot serve both points
    let (far, high) = (r.walls()[1], 4.2);
    r.a.ed
        .run_op(OpFn(Arc::new(move |m: &mut ddc_model::Model| {
            crate::elem::api::set(m, "wall", far, "height", "4.2", &ddc_model::TypeScope::Auto)
        })))
        .unwrap();
    r.flat_look();
    let (h, t) = (r.a.ed.walls[0].height, r.half());
    let c = r.column((1.0, -3.0));
    r.a.ed.selection = vec![column_sel(c)];
    r.settle();
    assert!(crate::interact::sessions::modify::start(&mut r.a.ed, crate::modify_tools::Op::Move));
    r.settle();
    // from the top corner of one wall to that of the other: 4 m along y
    r.lone_click([4.0, -t, h]);
    r.lone_click([4.0, 4.0 - t, high]);
    let at = r.a.ed.model.column(c).unwrap().at;
    assert!(near(at.0, 1.0, 0.02) && near(at.1, 1.0, 0.02), "{at:?} {}", r.status());
}

#[test]
fn a_point_on_a_raised_plane_is_under_the_cursor_with_a_floor_behind() {
    let mut r = Rig::new(&[]);
    r.slab(0.0);
    r.flat_look();
    r.raised(3.0, Tool::Create(create::Kind::Column));
    r.lone_click([2.0, 1.0, 3.0]);
    let id: i64 = r.a.ed.model.sql().query_row("SELECT max(id) FROM col", [], |q| q.get(0)).expect("a column");
    let s = r.a.ed.model.column(id).unwrap();
    assert!(near(s.at.0, 2.0, 0.06) && near(s.at.1, 1.0, 0.06), "{:?}", s.at);
}

#[test]
fn a_column_is_the_same_element_on_the_level_and_on_a_raised_plane() {
    let mut r = Rig::new(&[]);
    assert!(r.a.run("e3d.column"));
    r.settle();
    r.lone_click([0.0, 0.0, 0.0]);
    r.key(Key::Escape);
    r.key(Key::Escape);
    r.raised(1.0, Tool::Create(create::Kind::Column));
    r.lone_click([3.0, 3.0, 1.0]);
    let ids: Vec<i64> = {
        let m = &r.a.ed.model;
        let mut st = m.sql().prepare("SELECT id FROM col ORDER BY id").unwrap();
        let v = st.query_map([], |q| q.get(0)).unwrap().flatten().collect();
        v
    };
    let c: Vec<_> = ids.iter().map(|i| r.a.ed.model.column(*i).unwrap()).collect();
    assert_eq!(c.len(), 2, "{}", r.status());
    assert_eq!((c[0].member_type, c[0].structural), (c[1].member_type, c[1].structural));
}

#[test]
fn points_of_a_raised_floor_are_taken_back_one_by_one() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    r.raised(1.0, Tool::Create(create::Kind::Floor));
    let n = |r: &Rig| r.a.view.e3.create.as_ref().map_or(0, |c| c.pts.len());
    for p in [[0.0, 1.0, 1.0], [4.0, 1.0, 1.0], [4.0, 3.0, 1.0], [2.0, 3.0, 1.0]] {
        r.lone_click(p);
    }
    assert_eq!(n(&r), 4);
    r.key(Key::Backspace);
    assert_eq!(n(&r), 3, "Backspace takes one point");
    let undo = r.a.ed.undo_len();
    r.ctrl_z();
    assert_eq!((n(&r), r.a.ed.undo_len()), (2, undo), "Ctrl+Z takes one point and no step of the model");
    r.lone_click([4.0, 3.0, 1.0]);
    let at = r.screen([1.0, 3.0, 1.0]);
    assert!(!r.right_click_opens_menu(at), "the right button closed the outline and nothing else");
    assert_eq!(r.count("slab"), 1, "{}", r.status());
}

#[test]
fn trim_reads_both_walls_at_the_height_they_are_clicked() {
    let mut r = Rig::new(&[((0.0, 0.0), (3.0, 0.0)), ((4.0, -1.0), (4.0, -5.0))]);
    r.flat_look();
    let (h, t) = (r.a.ed.walls[0].height, r.half());
    r.a.ed.selection.clear();
    assert!(crate::interact::sessions::modify::start(&mut r.a.ed, crate::modify_tools::Op::Trim));
    r.settle();
    r.lone_click([1.5, -t, 0.3]);
    r.lone_click([4.0, -3.0, h]);
    let (a, b) = (&r.a.ed.walls[0], &r.a.ed.walls[1]);
    let ends = [a.a, a.b, b.a, b.b];
    assert_eq!(ends.iter().filter(|p| near(p.x, 4.0, 1e-3) && near(p.y, 0.0, 1e-3)).count(), 2, "{ends:?} {}", r.status());
}

/// Every drawing command of the ribbon, pressed in 3D and clicked through: it writes something or
/// says why not, and never leaves the click without an answer.
#[test]
fn every_drawing_command_answers_in_3d() {
    let tools = [
        "arch.wall", "arch.wall_room", "arch.curtain_wall", "arch.door", "arch.window", "arch.opening", "arch.room", "arch.room_sep",
        "arch.column", "arch.floor", "arch.ceiling", "arch.roof", "arch.stair", "arch.ramp", "arch.railing", "arch.shaft", "arch.component",
        "arch.grid", "arch.refplane", "arch.solid_extrusion", "str.column", "str.beam", "str.slab", "str.footing", "str.strip_footing",
        "str.raft", "str.brace", "str.truss", "str.beam_system", "e3d.wall", "e3d.floor", "e3d.column", "e3d.beam", "e3d.roof",
        "e3d.duct", "e3d.pipe", "e3d.tray",
    ];
    let mut silent = vec![];
    for tool in tools {
        let mut r = Rig::new(&BOX);
        r.a.ed.status = None;
        if !r.a.run(tool) {
            silent.push(format!("{tool}: not run"));
            continue;
        }
        r.settle();
        // the hint of the start is no answer to the clicks
        r.a.ed.status = None;
        let pushes = r.a.ed.pushes;
        for p in [[1.0, 1.0, 0.0], [3.0, 1.0, 0.0], [3.0, 3.0, 0.0], [1.0, 3.0, 0.0]] {
            r.lone_click(p);
        }
        r.key(Key::Enter);
        if r.a.ed.pushes == pushes && r.a.ed.status.is_none() {
            silent.push(format!("{tool}: nothing written or said, 3D {}", r.a.view3d));
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

#[test]
fn a_door_goes_into_the_curved_wall_clicked_in_3d() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    r.a.ed.model.set_wall_bulge(w, 0.3).unwrap();
    r.a.ed.reload().unwrap();
    r.flat_look();
    let e = r.a.view.e3.bodies.as_ref().and_then(|b| b.of(Target::new(Cat::Wall, w)).map(|i| b.list[i].aabb)).expect("the wall body");
    // the crown of the arc, on the side it bows to
    let y = if e.max.y > -e.min.y { e.max.y } else { e.min.y };
    assert!(r.a.run("arch.door"));
    r.settle();
    r.lone_click([2.0, f64::from(y), 2.9]);
    assert_eq!(r.count("opening"), 1, "{}", r.status());
}

/// The same clicks give the same rows in the plan and in 3D.
#[test]
fn a_chain_drawn_in_3d_is_the_chain_drawn_in_the_plan() {
    let pts = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (1.0, 3.0)];
    let rows = |r: &Rig| -> Vec<[f64; 4]> { r.a.ed.walls.iter().map(|w| [w.a.x, w.a.y, w.b.x, w.b.y]).collect() };
    let mut d3 = Rig::new(&[]);
    assert!(d3.a.run("arch.wall"));
    d3.settle();
    for (x, y) in pts {
        d3.lone_click([x, y, 0.0]);
    }
    d3.key(Key::Escape);
    let mut plan = Rig::new(&[]);
    assert!(plan.a.run("arch.wall"));
    for (x, y) in pts {
        plan.a.ed.handle(crate::wall_tool::Event::Click(v2(x, y)));
    }
    plan.a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Escape));
    let (a, b) = (rows(&d3), rows(&plan));
    assert_eq!(a.len(), 3, "{}", d3.status());
    assert!(a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| near(*x, *y, 0.02)), "{a:?} {b:?}");
}

pub(super) fn body_box(r: &Rig, t: Target) -> Aabb {
    let b = r.a.view.e3.bodies.as_ref().expect("bodies");
    b.list[b.of(t).expect("a body")].aabb
}

/// A height typed in the panel shows in the next frame, and one undo brings model and body back.
#[test]
fn a_changed_height_shows_at_once_and_undo_brings_it_back() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = Target::new(Cat::Wall, r.walls()[0]);
    let (h, top) = (r.a.ed.walls[0].height, body_box(&r, w).max.z);
    let id = w.id;
    let set = OpFn(Arc::new(move |m: &mut ddc_model::Model| {
        crate::elem::api::set(m, "wall", id, "height", "4.5", &ddc_model::TypeScope::Auto)
    }));
    r.a.ed.run_op(set).unwrap();
    r.settle();
    let grown = f64::from(body_box(&r, w).max.z - top);
    assert!(near(grown, 4.5 - h, 1e-3), "the body grew by {grown}");
    r.a.ed.undo();
    r.settle();
    assert!(near(f64::from(body_box(&r, w).max.z), f64::from(top), 1e-3) && near(r.a.ed.walls[0].height, h, 1e-9));
}

/// Two walls that cross are joined and parted by two clicks each, one undo step a time.
#[test]
fn join_and_unjoin_work_by_two_clicks() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0)), ((2.0, -2.0), (2.0, 2.0))]);
    let h = r.a.ed.walls[0].height;
    let joins = |r: &Rig| r.a.ed.model.joins().unwrap().len();
    let before = joins(&r);
    for (tool, more) in [("e3d.join", 1), ("e3d.unjoin", 0)] {
        assert!(r.a.run(tool));
        r.settle();
        let pushes = r.a.ed.pushes;
        r.lone_click([0.8, 0.0, h]);
        r.lone_click([2.0, 1.4, h]);
        assert_eq!((joins(&r), r.a.ed.pushes - pushes), (before + more, 1), "{tool}: {}", r.status());
        r.key(Key::Escape);
        r.key(Key::Escape);
    }
}

#[test]
fn undo_with_a_measured_chain_on_screen_undoes_the_model() {
    let mut r = Rig::new(&BOX);
    r.a.view.e3.set_tool(Tool::Measure);
    r.a.view.e3.ms.mode = measure_saved::Mode::Chain;
    r.settle();
    r.lone_click([0.0, 1.0, 0.0]);
    r.lone_click([3.0, 1.0, 0.0]);
    let n = r.a.view.e3.measure.pts.len();
    assert_eq!(n, 2);
    // the key is left to the program's undo: the view takes neither it nor a point
    r.ctrl_z();
    assert_eq!(r.a.view.e3.measure.pts.len(), n);
    r.key(Key::Backspace);
    assert_eq!(r.a.view.e3.measure.pts.len(), n - 1);
}

/// The corner holds the cursor from outside the silhouette too, where the ray passes the wall.
#[test]
fn a_corner_is_taken_from_just_outside_the_wall() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    r.flat_look();
    let (h, t) = (r.a.ed.walls[0].height, r.half());
    r.a.view.e3.set_tool(Tool::Measure);
    r.settle();
    let corner = r.screen([4.0, -t, h]);
    let next = r.screen([0.0, -t, h]);
    let out = (corner - next).normalized() * 5.0;
    r.frame(vec![Event::PointerMoved(corner + out)]);
    r.frame(vec![Event::PointerMoved(corner + out)]);
    let s = r.a.view.e3.snap.expect("a snap");
    assert_eq!(s.kind, SnapKind::Vertex, "{s:?}");
    assert!((s.p.x - 4.0).abs() < 1e-3 && near(f64::from(s.p.z), h, 1e-3), "{s:?}");
}

/// A chain goes on over a change of level: its first point stays where it was clicked.
#[test]
fn a_chain_measured_over_two_levels_has_the_height_between_them() {
    let mut r = Rig::new(&[]);
    let up = r.a.ed.model.add_level("Up", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.view.e3.set_tool(Tool::Measure);
    r.a.view.e3.ms.mode = measure_saved::Mode::Chain;
    r.settle();
    r.lone_click([1.0, 1.0, 0.0]);
    assert_eq!(r.a.view.e3.measure.pts.len(), 1);
    r.a.ed.set_level(up);
    r.settle();
    r.lone_click([1.0, 1.0, 3.0]);
    let p = r.a.view.e3.measure.pts.clone();
    assert_eq!(p.len(), 2, "{p:?}");
    let s = ddc_view::chain::seg(p[0], p[1]);
    assert!((s.d.z - 3.0).abs() < 1e-3 && s.len >= 2.999, "{s:?}");
}

/// The corners of a floor on a raised plane stay on that plane.
#[test]
fn points_on_a_raised_plane_keep_their_height_over_a_change_of_level() {
    let mut r = Rig::new(&[]);
    let up = r.a.ed.model.add_level("Up", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.raised(1.0, Tool::Create(create::Kind::Floor));
    r.lone_click([0.0, 0.0, 1.0]);
    let z = |r: &Rig| r.a.view.e3.create.as_ref().and_then(|c| c.pts.first()).map(|p| p.z);
    assert!(z(&r).is_some_and(|z| (z - 1.0).abs() < 1e-3), "{:?}", z(&r));
    r.a.ed.set_level(up);
    r.settle();
    assert!((r.a.view.e3.plane.origin.z + 2.0).abs() < 1e-3);
    assert!(z(&r).is_some_and(|z| (z + 2.0).abs() < 1e-3), "{:?}", z(&r));
}

/// 3D: a double click on a wall opens its group, the height arrow changes the wall, Finish changes
/// the other place.
#[test]
fn a_double_click_in_3d_opens_the_group_and_finish_updates_the_other_place() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let (w, level) = (r.walls()[0], r.a.ed.level);
    let (group, inst) = r.a.ed.model.group_create("Bay", &[("wall", w)]).unwrap();
    r.a.ed.model.group_place(group, level, 2.0, 6.0).unwrap();
    r.a.ed.model.guard_groups(true);
    r.a.ed.reload().unwrap();
    r.settle();
    r.flat_look();
    let h = r.a.ed.walls[0].height;
    let at = r.screen([1.0, 0.0, h]);
    r.frame(vec![Event::PointerMoved(at)]);
    for _ in 0..2 {
        r.mouse(at, true);
        r.mouse(at, false);
    }
    assert_eq!(r.a.ed.selection, vec![Sel::Wall(w)]);
    let cmd = crate::edit_here::take(&r.ctx);
    assert_eq!(cmd, Some("mod.group_edit"));
    assert!(r.a.run(cmd.unwrap()));
    assert_eq!(r.a.ed.model.edited_group(), Some(inst));
    for _ in 0..30 {
        r.frame(vec![]);
    }
    r.a.view.e3.gizmo = false;
    r.pick(Target::new(Cat::Wall, w));
    let (from, to) = (r.screen([2.0, 0.0, h]), r.screen([2.0, 0.0, h + 1.0]));
    r.drag(from, to);
    let heights = |r: &Rig| -> Vec<f64> { r.a.ed.walls.iter().map(|w| w.height).collect() };
    let now = heights(&r);
    assert!(near(now[0], h + 1.0, 0.11) && near(now[1], h, 1e-9), "{now:?} {}", r.status());
    assert!(r.a.run("mod.group_finish"));
    let now = heights(&r);
    assert!(near(now[0], h + 1.0, 0.11) && near(now[1], now[0], 1e-9), "{now:?} {}", r.status());
    // a click on the ground opens nothing
    let empty = r.screen([-6.0, -6.0, 0.0]);
    r.frame(vec![Event::PointerMoved(empty)]);
    for _ in 0..2 {
        r.mouse(empty, true);
        r.mouse(empty, false);
    }
    assert_eq!(crate::edit_here::take(&r.ctx), None);
}
