// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Move, Rotate, Mirror, Array and Scale in the 3D view by clicks and typed values: the measure
//! stands at the pointer, and the model gets the numbers of the plan.

use super::*;
use crate::interact::sessions::modify;
use crate::modify_tools::{ModTool, Op};

/// Axes of all walls, sorted, millimetres.
fn axes(ed: &Editor) -> Vec<[i64; 4]> {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let mut v: Vec<_> = ed.walls.iter().map(|w| [mm(w.a.x), mm(w.a.y), mm(w.b.x), mm(w.b.y)]).collect();
    v.sort_unstable();
    v
}

const WALL: [((f64, f64), (f64, f64)); 1] = [((0.0, 0.0), (4.0, 0.0))];

fn begun(cmd: &str) -> Rig {
    let mut r = Rig::new(&WALL);
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    assert!(r.a.run(cmd), "{cmd}");
    r.settle();
    r
}

/// Whether a line of the last frame ends within `reach` pixels of `p`.
fn line_end_near(r: &Rig, p: Pos2, reach: f32) -> bool {
    fn ends(s: &egui::Shape, out: &mut Vec<Pos2>) {
        match s {
            egui::Shape::LineSegment { points, .. } => out.extend(points),
            egui::Shape::Vec(v) => v.iter().for_each(|s| ends(s, out)),
            _ => {}
        }
    }
    let mut drawn = vec![];
    r.shapes.iter().for_each(|s| ends(&s.shape, &mut drawn));
    drawn.iter().any(|q| (*q - p).length() < reach)
}

#[test]
fn typed_values_give_in_3d_what_they_give_on_the_plan() {
    let table = [
        ("mod.move", Op::Move, "1500<90"),
        ("mod.copy", Op::Copy, "1500<90"),
        ("mod.rotate", Op::Rotate, "30"),
        ("mod.array", Op::Array, "3;1500"),
        ("mod.scale", Op::Scale, "1.5"),
    ];
    for (cmd, op, text) in table {
        let mut r = begun(cmd);
        let at = r.screen([2.0, 3.0, 0.0]);
        r.frame(vec![Event::PointerMoved(at)]);
        r.typed(text);
        r.frame(vec![]);
        // the plan tool on the same wall, with the cursor where the 3D one stands
        let mut other = Rig::new(&WALL);
        let plan = &mut other.a.ed;
        let mut t = ModTool::new(op, &[Sel::Wall(plan.walls[0].id)]);
        t.cursor = modify::tool(&r.a.ed).expect("the tool runs").cursor;
        text.chars().for_each(|c| t.char(c));
        t.enter(plan);
        r.key(Key::Enter);
        assert_ne!(axes(plan), vec![[0, 0, 4000, 0]], "{cmd}: nothing done on the plan");
        assert_eq!(axes(&r.a.ed), axes(plan), "{cmd} {text}: {}", r.status());
    }
}

#[test]
fn the_measure_of_a_running_tool_stands_at_the_pointer_in_3d() {
    for cmd in ["mod.array", "mod.rotate", "mod.scale"] {
        let mut r = begun(cmd);
        if cmd == "mod.scale" {
            r.lone_click([0.0, 2.0, 0.0]);
        }
        r.lone_click([1.0, 2.0, 0.0]);
        let at = r.screen([1.0, 3.5, 0.0]);
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![]);
        let said = modify::tool(&r.a.ed).unwrap().measure(&r.a.ed).unwrap_or_else(|| panic!("{cmd}: no measure"));
        let p = r.text_at(&said);
        assert!((p - at).length() < 160.0, "{cmd}: {said} at {p:?}, pointer {at:?}");
    }
}

/// The copies shown in 3D are the ones the click makes.
#[test]
fn an_array_shown_in_3d_is_the_array_made() {
    let mut r = begun("mod.array");
    r.lone_click([1.0, 2.0, 0.0]);
    let at = r.screen([1.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let (ts, fs) = plan_route::placements(&r.a.ed).expect("the copies are shown");
    assert_eq!((ts.len(), fs.len()), (1, 3));
    let shown: Vec<_> = fs.iter().map(|f| f(v2(0.0, 0.0))).collect();
    r.lone_click([1.0, 3.0, 0.0]);
    assert_eq!(r.walls().len(), 4, "{}", r.status());
    for p in shown {
        assert!(r.a.ed.walls.iter().any(|w| (w.a - p).len() < 1e-6), "no copy at {p:?}: {:?}", axes(&r.a.ed));
    }
}

/// The lines of a group at the pointer are drawn in 3D where the click puts the group.
#[test]
fn a_group_to_place_is_drawn_in_3d_where_the_click_puts_it() {
    let mut r = Rig::new(&WALL);
    let w = r.walls()[0];
    let (group, _) = r.a.ed.model.group_create("G", &[("wall", w)]).unwrap();
    r.a.ed.reload().unwrap();
    crate::clip_tools::arm_place(&mut r.a, group);
    r.settle();
    let at = r.screen([2.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let lines = crate::clip_tools::ghost_lines();
    assert_eq!(lines.len(), 1, "one wall");
    let (a, b) = lines[0];
    assert!((a.y - 3.0).abs() < 0.05 && ((b - a).len() - 4.0).abs() < 1e-6, "{a:?} {b:?}");
    let p = r.screen([a.x, a.y, 0.0]);
    assert!(line_end_near(&r, p, 1.5), "no line from {p:?}");
    r.lone_click([2.0, 3.0, 0.0]);
    assert_eq!(r.walls().len(), 2, "{}", r.status());
    assert!(r.a.ed.walls.iter().any(|w| (w.a - a).len() < 0.05), "{:?}", axes(&r.a.ed));
}

/// Shift is an axis for the time it is held, in 3D as in the plan.
#[test]
fn shift_keeps_a_move_in_3d_to_an_axis() {
    let mut r = begun("mod.move");
    r.lone_click([1.0, 2.0, 0.0]);
    let at = r.screen([1.3, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame_with(egui::Modifiers::SHIFT, vec![]);
    for pressed in [true, false] {
        r.frame_with(egui::Modifiers::SHIFT, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::SHIFT }]);
    }
    let w = &r.a.ed.walls[0];
    assert!(w.a.x.abs() < 1e-6 && (w.a.y - 1.0).abs() < 0.05, "{:?}: {}", w.a, r.status());
}

/// The scene starts at (1000, 500) of the model, as it does for a project far from zero; the
/// points of the rig are those of the scene. The wall runs from the start of the scene.
fn begun_away(cmd: &str) -> Rig {
    let mut r = Rig::new(&[((1000.0, 500.0), (1004.0, 500.0))]);
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    r.a.ed.reload().unwrap();
    r.settle();
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    assert!(cmd.is_empty() || r.a.run(cmd), "{cmd}");
    r.settle();
    r
}

/// Whether a wall starts at the model point `p`.
fn starts_at(r: &Rig, p: (f64, f64)) -> bool {
    r.a.ed.walls.iter().any(|w| (w.a - v2(p.0, p.1)).len() < 0.05)
}

/// A shift is the same from any start of the scene: this holds the two together, and is no proof
/// of the way between scene and model. The turned copy, paste and the previews below are.
#[test]
fn move_and_copy_in_3d_go_as_far_with_the_scene_away_from_zero() {
    for (cmd, count) in [("mod.move", 1), ("mod.copy", 2)] {
        let mut r = begun_away(cmd);
        r.lone_click([1.0, 2.0, 0.0]);
        r.lone_click([1.0, 3.5, 0.0]);
        assert_eq!(r.walls().len(), count, "{cmd}: {}", r.status());
        assert!(starts_at(&r, (1000.0, 501.5)), "{cmd}: {:?}", axes(&r.a.ed));
    }
    // the arrows of the selection write through the same step
    for copy in [false, true] {
        let mut r = begun_away("");
        r.a.view.e3.commit_xform(&mut r.a.ed, Xform::Move(Vec3::new(0.0, 1.5, 0.0)), copy);
        assert_eq!(r.walls().len(), 1 + usize::from(copy), "{}", r.status());
        assert!(starts_at(&r, (1000.0, 501.5)), "copy {copy}: {:?}", axes(&r.a.ed));
    }
}

/// A turned copy has its axis in the scene.
#[test]
fn a_turned_copy_in_3d_stands_right_with_the_scene_away_from_zero() {
    let mut r = begun_away("");
    let turn = Xform::Rotate { pivot: Vec3::ZERO, axis: Vec3::Z, angle: std::f32::consts::FRAC_PI_2 };
    r.a.view.e3.commit_xform(&mut r.a.ed, turn, true);
    let ends = |w: &crate::editor::Wall| (w.b - v2(1000.0, 504.0)).len().min((w.a - v2(1000.0, 504.0)).len());
    assert!(r.a.ed.walls.iter().any(|w| ends(w) < 1e-3), "{:?}: {}", axes(&r.a.ed), r.status());
}

#[test]
fn a_paste_in_3d_stands_at_the_cursor_with_the_scene_away_from_zero() {
    let mut r = begun_away("edit.copy");
    let at = r.screen([2.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.settle();
    assert!(r.a.run("edit.paste"));
    r.settle();
    assert_eq!(r.walls().len(), 2, "{}", r.status());
    assert!(starts_at(&r, (1000.0, 503.0)), "{:?}: {}", axes(&r.a.ed), r.status());
}

/// What is shown before the click stands in the scene, not at the numbers of the model.
#[test]
fn copies_to_come_are_drawn_in_3d_with_the_scene_away_from_zero() {
    let mut r = begun_away("mod.array");
    let top = r.a.ed.walls[0].height;
    r.lone_click([1.0, 2.0, 0.0]);
    let last = r.screen([0.0, 3.0, top]);
    assert!(!line_end_near(&r, last, 15.0), "nothing is shown yet");
    let at = r.screen([1.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    assert!(line_end_near(&r, last, 15.0), "the third copy is not drawn at {last:?}");

    let mut r = begun_away("");
    let w = r.walls()[0];
    let (group, _) = r.a.ed.model.group_create("G", &[("wall", w)]).unwrap();
    r.a.ed.reload().unwrap();
    crate::clip_tools::arm_place(&mut r.a, group);
    r.settle();
    let at = r.screen([2.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let p = r.screen([0.0, 3.0, 0.0]);
    assert!(line_end_near(&r, p, 3.0), "no line from {p:?}");
    r.lone_click([2.0, 3.0, 0.0]);
    assert!(starts_at(&r, (1000.0, 503.0)), "{:?}: {}", axes(&r.a.ed), r.status());
}

/// Extend by its button in 3D: the edge, then the wall that goes to it; one undo step, and a wall
/// that cannot reach the edge is refused.
#[test]
fn extend_works_by_two_clicks_in_3d() {
    let mut r = Rig::new(&[((0.0, 0.0), (2.0, 0.0)), ((4.0, -1.0), (4.0, 3.0)), ((0.0, 3.0), (0.0, 5.0))]);
    r.a.ed.selection.clear();
    let (was, steps, h) = (axes(&r.a.ed), r.a.ed.undo_len(), r.a.ed.walls[0].height);
    assert!(r.a.run("mod.extend"));
    r.settle();
    r.lone_click([4.0, 2.0, h]);
    // parallel to the edge: nothing to reach
    r.lone_click([0.0, 4.0, h]);
    assert_eq!((axes(&r.a.ed), r.a.ed.undo_len()), (was.clone(), steps));
    assert!(!r.status().is_empty(), "the refusal is said");
    r.lone_click([1.0, 0.0, h]);
    assert!(axes(&r.a.ed).contains(&[0, 0, 4000, 0]), "{:?}: {}", axes(&r.a.ed), r.status());
    assert_eq!(r.a.ed.undo_len(), steps + 1);
    r.a.ed.undo();
    assert_eq!(axes(&r.a.ed), was);
}

/// Axis of wall `id`, m, whatever level is active.
fn axis(r: &Rig, id: i64) -> [f64; 4] {
    let sql = "SELECT ax,ay,bx,by FROM wall WHERE id=?1";
    r.a.ed.model.sql().query_row(sql, [id], |q| Ok([q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?])).unwrap()
}

/// An element of another storey: the click makes its level active, and Move and Copy act there.
#[test]
fn move_and_copy_in_3d_act_on_a_wall_of_another_storey() {
    for copy in [false, true] {
        let mut r = Rig::new(&WALL);
        let (low, own) = (r.walls()[0], r.a.ed.level);
        let z = r.a.ed.elevation + 3.0;
        let above = |r: &Rig| r.a.ed.levels().iter().find(|l| (l.2 - z).abs() < 1e-6).map(|l| l.0);
        if above(&r).is_none() {
            r.a.ed.add_level("Up", z);
        }
        let up = above(&r).expect("the level above");
        r.a.ed.set_level(up);
        r.a.ed.commit_walls(vec![(v2(0.0, 2.0), v2(4.0, 2.0))]);
        let (high, top) = (r.walls()[0], 3.0 + r.a.ed.walls[0].height);
        r.a.ed.set_level(own);
        r.settle();
        r.look();
        r.click([2.0, 2.0, top]);
        for _ in 0..10 {
            r.settle();
        }
        assert_eq!((r.a.ed.level, r.a.ed.selection.clone()), (up, vec![Sel::Wall(high)]), "{}", r.status());
        let steps = r.a.ed.undo_len();
        assert!(r.a.run(if copy { "mod.copy" } else { "mod.move" }));
        r.settle();
        // clear of the wall, whose top hides the floor right behind it
        r.lone_click([1.0, 4.0, 3.0]);
        r.lone_click([1.0, 5.5, 3.0]);
        assert_eq!((r.a.ed.level, r.a.ed.undo_len()), (up, steps + 1), "{}", r.status());
        assert_eq!(axis(&r, low), [0.0, 0.0, 4.0, 0.0], "the wall below stays");
        assert_eq!(r.walls().len(), 1 + usize::from(copy));
        assert_eq!((axis(&r, high)[1] - 2.0).abs() < 1e-9, copy, "{:?}", axis(&r, high));
        assert!(r.a.ed.walls.iter().any(|w| (w.a.y - 3.5).abs() < 0.05), "{:?}", axes(&r.a.ed));
    }
}

/// An element of a linked model is not this project's: no edit button changes anything by it, and
/// a running tool does not take it for its own.
#[test]
fn edit_buttons_leave_a_linked_element_alone_in_3d() {
    let top = 6.0;
    for cmd in ["mod.move", "mod.copy", "mod.rotate", "mod.array", "mod.pin", "mod.delete", "edit.cut"] {
        let mut r = Rig::new(&WALL);
        crate::links_ui::link_walls(&mut r.a, &r.ctx, &[((0.0, 2.0), (4.0, 2.0))], top - 3.0);
        r.settle();
        let (was, steps) = (axes(&r.a.ed), r.a.ed.undo_len());
        r.click([2.0, 2.0, top]);
        crate::links_ui::frame(&mut r.a, &r.ctx);
        r.settle();
        assert!(r.a.ed.link_pick.is_some() && r.a.ed.selection.is_empty(), "{cmd}: the linked wall is picked");
        assert!(r.a.run(cmd), "{cmd}");
        r.settle();
        for p in [[2.0, 2.0, top], [1.0, 3.0, 0.0], [1.0, 4.0, 0.0]] {
            r.lone_click(p);
        }
        assert!(r.a.ed.selection.is_empty(), "{cmd}: {:?}", r.a.ed.selection);
        assert!(modify::tool(&r.a.ed).is_none_or(|t| t.targets.is_empty()), "{cmd} took the linked wall");
        assert_eq!((axes(&r.a.ed), r.a.ed.undo_len()), (was, steps), "{cmd}: {}", r.status());
    }
}

/// The result of the second click is drawn in 3D before it, as in the plan.
#[test]
fn the_wall_to_be_extended_is_drawn_in_3d_as_it_will_stand() {
    let mut r = Rig::new(&[((0.0, 0.0), (2.0, 0.0)), ((4.0, -1.0), (4.0, 3.0))]);
    r.a.ed.selection.clear();
    let h = r.a.ed.walls[0].height;
    assert!(r.a.run("mod.extend"));
    r.settle();
    // a loaded machine must not turn the preview off
    modify::tool_mut(&mut r.a.ed).unwrap().trial.slack = 60.0;
    r.lone_click([4.0, 2.0, h]);
    let shown = |r: &Rig| plan_route::result_lines(&r.a.ed, r.ctx.cumulative_pass_nr());
    assert!(shown(&r).is_empty());
    let at = r.screen([1.0, 0.0, h]);
    r.frame(vec![Event::PointerMoved(at)]);
    for _ in 0..40 {
        r.frame(vec![]);
    }
    let lines = shown(&r);
    assert!(lines.len() == 1 && (lines[0].1 - v2(4.0, 0.0)).len() < 1e-6, "{lines:?}: {}", r.status());
    let end = r.screen([4.0, 0.0, h]);
    assert!(line_end_near(&r, end, 15.0), "nothing is drawn to {end:?}");
    r.lone_click([1.0, 0.0, h]);
    assert!(axes(&r.a.ed).contains(&[0, 0, 4000, 0]), "{:?}: {}", axes(&r.a.ed), r.status());
}

/// The second point of a free mirror axis may be a corner; the first click picks a wall or line.
#[test]
fn a_free_mirror_axis_in_3d_ends_on_corners() {
    let mut r = begun("mod.mirror");
    assert!(!plan_route::takes_corners(&r.a.ed));
    r.lone_click([1.0, 2.5, 0.0]);
    assert_eq!(plan_route::points(&r.a.ed), 1, "{}", r.status());
    assert!(plan_route::takes_corners(&r.a.ed));
    r.lone_click([3.0, 2.5, 0.0]);
    assert_eq!(r.walls().len(), 2, "{}", r.status());
    assert!(r.a.ed.walls.iter().any(|w| (w.a.y - 5.0).abs() < 0.05), "{:?}", axes(&r.a.ed));
}
