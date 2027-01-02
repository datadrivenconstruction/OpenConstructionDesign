// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The drawing buttons in the 3D view: the aids of the plan, exact places, hints before the click.

use super::*;
use ddc_geom::v2;

/// Shift turns the orthogonal lock over at once, without a move of the mouse.
#[test]
fn shift_frees_the_lock_of_a_ribbon_wall_in_3d() {
    let mut r = Rig::new("arch.wall");
    // the switches of the status bar: it sets those of the tool on every frame
    (r.a.sbar.ortho, r.a.prefs.plan_grid) = (true, false);
    r.settle();
    r.click(0.0, 0.0);
    r.hover(3.2, 1.4, 0.0);
    let p = r.a.ed.wall_snapped();
    assert!((p - v2(3.2, 0.0)).len() < 1e-2, "locked on the axis: {p:?}");
    r.mods.shift = true;
    r.settle();
    let p = r.a.ed.wall_snapped();
    assert!((p - v2(3.2, 1.4)).len() < 1e-2, "Shift: the point is the pointer's: {p:?}");
}

/// Alt turns every snap off.
#[test]
fn alt_turns_the_snaps_off_in_3d() {
    let mut r = Rig::new("arch.wall");
    r.a.ed.tool.grid_on = true;
    r.hover(1.05, 1.0, 0.0);
    let p = r.a.ed.wall_snapped();
    assert!((p - v2(1.0, 1.0)).len() < 1e-6, "on the grid: {p:?}");
    r.mods.alt = true;
    r.settle();
    let p = r.a.ed.wall_snapped();
    assert!((p - v2(1.05, 1.0)).len() < 1e-2, "Alt: the point is the pointer's: {p:?}");
}

/// A plan zoomed far out leaves a wide snap radius and a coarse grid; they are not those of 3D.
#[test]
fn the_zoom_of_the_plan_does_not_move_a_point_drawn_in_3d() {
    let mut r = Rig::new("arch.wall");
    (r.a.ed.tool.radius, r.a.ed.tool.grid) = (20.0, 10.0);
    r.click(2.0, 1.0);
    r.click(5.0, 1.0);
    r.key(Key::Escape);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[2.0, 1.0, 5.0, 1.0]);
}

/// The floor button in its "by walls" mode takes the wall whose face is clicked in 3D.
#[test]
fn a_ribbon_floor_takes_the_wall_face_clicked_in_3d() {
    let mut r = Rig::new("arch.wall");
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    r.key(Key::Escape);
    r.key(Key::Escape);
    let up = r.a.ed.walls[0].height * 0.5;
    assert!(r.a.run("arch.floor"));
    r.settle();
    {
        let a = r.a.ed.model_tool_mut().expect("the floor tool");
        (a.opts.walls, a.opts.pick) = (true, false);
    }
    r.click_up(1.3, 0.0, up);
    let picked = r.a.ed.model_tool().map(|a| a.picked.clone());
    assert_eq!(picked, Some(vec![r.a.ed.walls[0].id]), "{:?}", r.a.ed.status);
}

/// Seen from outside and from inside, on a face and close to the corner, the wall clicked in 3D
/// is the one taken.
#[test]
fn a_floor_by_walls_takes_inner_and_outer_faces_and_the_right_wall_at_a_corner() {
    use std::f32::consts::PI;
    let mut r = Rig::new("arch.wall");
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)] {
        r.click(x, y);
    }
    r.key(Key::Escape);
    r.key(Key::Escape);
    assert_eq!(r.a.ed.walls.len(), 2, "{:?}", r.a.ed.status);
    let (along, across) = if (r.a.ed.walls[0].a.y - r.a.ed.walls[0].b.y).abs() < 1e-6 { (0, 1) } else { (1, 0) };
    let (along, across) = (r.a.ed.walls[along].id, r.a.ed.walls[across].id);
    let w = &r.a.ed.walls[0];
    let (up, h) = (w.height * 0.5, r.a.ed.type_by_id(w.wall_type).unwrap().thickness() / 2.0);
    // the walls run along y = 0 and x = 4; the room is on the side of (0, 3)
    for (yaw, x, y, want) in [
        (-0.25 * PI, 1.3, -h, along),
        (-0.25 * PI, 4.0 + h, 2.0, across),
        (-0.25 * PI, 3.95, -h, along),
        (-0.25 * PI, 4.0 + h, 0.05, across),
        (0.75 * PI, 1.3, h, along),
        (0.75 * PI, 4.0 - h, 2.0, across),
    ] {
        r.a.view.camera.yaw = yaw;
        assert!(r.a.run("arch.floor"));
        r.settle();
        {
            let a = r.a.ed.model_tool_mut().expect("the floor tool");
            (a.opts.walls, a.opts.pick) = (true, false);
        }
        r.click_up(x, y, up);
        let picked = r.a.ed.model_tool().map(|a| a.picked.clone());
        assert_eq!(picked, Some(vec![want]), "at {x};{y}: {:?}", r.a.ed.status);
    }
}

/// A click with a mistyped length on a raised plane says so and keeps the text.
#[test]
fn a_click_on_a_raised_plane_does_not_drop_a_mistyped_length() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.click_up(0.0, 0.0, 0.5);
    r.frame(vec![Event::Text("3..5".into())]);
    r.click_up(4.0, 0.0, 0.5);
    assert!(r.rows(WALLS).is_empty(), "no wall to the cursor instead");
    assert_eq!(r.a.ed.value_text(), Some("3..5"));
}

/// A wall, floor or column over an upright work plane is refused at the cursor, before the click.
#[test]
fn an_upright_work_plane_is_refused_before_the_click() {
    let mut r = Rig::new("");
    let why = tr(r.a.view.e3.ru, "e3d.err.horizontal");
    let elev = r.a.ed.scene_elevation();
    let e = &mut r.a.view.e3;
    (e.plane, e.plane_user, e.plane_elev) = (WorkPlane::vertical(1, (0.0, 0.0), (1.0, 0.0)).unwrap(), true, elev);
    r.settle();
    let said = |r: &Rig| r.texts.iter().any(|t| t.contains(&why));
    for (command, refused) in [("e3d.wall", true), ("e3d.floor", true), ("e3d.column", true), ("e3d.beam", false)] {
        assert!(r.a.run(command), "{command}");
        r.settle();
        r.hover(1.0, 0.0, 1.0);
        assert_eq!(said(&r), refused, "{command}: {:?}", r.texts);
        r.leave();
    }
}

/// A wall on a raised plane is shown with its thickness and height before the click.
#[test]
fn a_wall_over_a_raised_plane_is_previewed_as_a_body() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.settle();
    let ghost = crate::overlay::pal(r.a.view.dark).ghost_fill();
    r.click_up(0.0, 0.0, 0.5);
    r.hover(3.0, 0.0, 0.5);
    assert!(r.fills.contains(&ghost), "the body of the wall: {:?}", r.fills);
    let bands = r.a.ed.preview_prims().0.into_iter().filter_map(|p| match p {
        crate::interact::Prim::Band { axis, height, width, .. } => Some((axis, height, width)),
        _ => None,
    });
    let (axis, height, width) = bands.last().expect("no body");
    assert!((axis[0].z - r.a.ed.elevation - 0.5).abs() < 1e-6, "{axis:?}");
    assert!((height - r.a.ed.height).abs() < 1e-9 && width > 0.0);
}

/// A drawing tool armed on a plane 0.5 above the level, with its first point clicked.
fn raised(command: &str, first: (f64, f64)) -> Rig {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run(command), "{command}");
    r.settle();
    r.click_up(first.0, first.1, 0.5);
    r
}

/// The point the next wall starts from.
fn start(r: &Rig) -> (f64, f64) {
    let p = r.a.ed.wall_draft().points[0];
    (p.x, p.y)
}

fn enters(r: &mut Rig, text: &str) {
    r.frame(vec![Event::Text(text.into())]);
    r.key(Key::Enter);
}

/// The last wall, to a tenth of a millimetre.
fn last_wall(r: &Rig, want: [f64; 4]) {
    let w = r.rows(WALLS).pop().unwrap_or_else(|| panic!("no wall: {:?}", r.a.ed.status));
    assert!(w[1..].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{w:?} for {want:?}; {}", state(r));
}

/// Every value between the typed text and the stored wall, for the message of a failed test.
fn state(r: &Rig) -> String {
    let (ed, e) = (&r.a.ed, &r.a.view.e3);
    let dr = ed.wall_draft();
    format!(
        "walls {:?}, typed {:?} read as {:?}, draft {:?}, mode {:?}, lift {:?}, origin {:?}, 3D tool {:?} by the plan {:?}, its text {:?} and points {:?}, plane {:?}, status {:?}",
        r.rows(WALLS),
        dr.typed(),
        ed.tool.read_typed(dr),
        dr.points,
        ed.wall_mode(),
        ed.tool.plane,
        ed.plan_origin,
        e.tool,
        e.plan_tool,
        e.typing,
        e.create.as_ref().map(|c| c.pts.clone()),
        e.plane,
        ed.status
    )
}

#[test]
fn a_raised_wall_takes_length_and_angle_and_a_pair() {
    let mut r = raised("e3d.wall", (1.0, 1.0));
    let (x, y) = start(&r);
    // the pointer lies elsewhere: the typed direction counts
    r.hover(3.0, 1.0, 0.5);
    enters(&mut r, "2000<90");
    last_wall(&r, [x, y, x, y + 2.0]);
    enters(&mut r, "3000;-1500");
    last_wall(&r, [x, y + 2.0, x + 3.0, y + 0.5]);
    assert_eq!(r.rows(WALLS).len(), 2);
}

/// `<30` holds the direction for the length typed next; Esc lets it go before it takes the point.
#[test]
fn a_direction_typed_alone_is_held_on_a_raised_plane() {
    let mut r = raised("e3d.wall", (0.0, 0.0));
    r.hover(3.0, 0.0, 0.5);
    enters(&mut r, "<30");
    assert!(r.rows(WALLS).is_empty(), "a direction is not a wall");
    let held = |r: &Rig| (r.a.ed.wall_draft().lock_angle, r.a.ed.wall_draft().points.len());
    assert_eq!(held(&r), (Some(30.0), 1));
    let (x, y) = start(&r);
    enters(&mut r, "4000");
    last_wall(&r, [x, y, x + 3.464_101_6, y + 2.0]);
    assert_eq!(held(&r), (None, 1), "free for the next one");
    enters(&mut r, "<45");
    r.key(Key::Escape);
    assert_eq!(held(&r), (None, 1), "the direction first");
    r.key(Key::Escape);
    assert_eq!(held(&r), (None, 0), "then the point");
}

/// `x;y` places the first point in plan coordinates; a length alone has nothing to start from.
#[test]
fn the_first_point_of_a_raised_wall_is_typed() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.hover(3.0, 3.0, 0.5);
    enters(&mut r, "2000");
    assert_eq!(r.a.ed.status.as_deref(), Some(crate::tr("edit_panels.wt.first_pt", &[]).as_str()));
    for _ in 0..4 {
        r.key(Key::Backspace);
    }
    enters(&mut r, "2000;1000");
    enters(&mut r, "1500<0");
    last_wall(&r, [2.0, 1.0, 3.5, 1.0]);
}

/// On a plane 0.5 above the level with a base offset of 0.25: a wall, an arc on from it and the
/// side home all stand 0.75 above the level. From (3, 0) along +x to (3, 2) is half a circle.
#[test]
fn a_chain_on_a_raised_plane_goes_through_an_arc_and_keeps_the_base_offset() {
    let mut r = Rig::new("");
    r.raise(0.5);
    r.a.ed.wall_base = 0.25;
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.click_up(0.0, 0.0, 0.5);
    r.click_up(3.0, 0.0, 0.5);
    r.frame(vec![Event::Text("a".into())]);
    r.settle();
    assert!(r.a.ed.tool.arc, "A turns to arcs");
    r.click_up(3.0, 2.0, 0.5);
    r.frame(vec![Event::Text("c".into())]);
    r.settle();
    let w = r.rows("SELECT base_offset, bulge, height, level FROM wall ORDER BY id");
    assert_eq!(w.len(), 3, "{:?}", r.a.ed.status);
    for (w, bulge) in w.iter().zip([0.0, 1.0, 0.0]) {
        assert!((w[0] - 0.75).abs() < 1e-6 && (w[1] - bulge).abs() < 0.02, "{w:?}");
        assert_eq!((w[2], w[3] as i64), (r.a.ed.height, r.level));
    }
    r.leave();
    // the plan does not inherit the plane
    assert!(r.a.run("arch.wall"));
    r.settle();
    assert_eq!(r.a.ed.wall_look().map(|l| l.base), Some(0.25));
}

/// The values beside the length are typed in 3D with the same keys: 4 m straight up in plan,
/// 2.5 m high, and W takes another type for the next wall.
#[test]
fn tab_goes_through_the_values_of_a_wall_in_3d() {
    let mut r = Rig::new("arch.wall");
    r.click(0.0, 0.0);
    for part in ["4000", "90", "2500"] {
        r.frame(vec![Event::Text(part.into())]);
        if part != "2500" {
            r.key(Key::Tab);
        }
    }
    r.settle();
    let tall = r.a.ed.preview_bodies().0.into_iter().find_map(|p| match p {
        crate::interact::Prim::Prism { z0, z1, .. } => Some(z1 - z0),
        _ => None,
    });
    assert!(tall.is_some_and(|h| (h - 2.5).abs() < 1e-9), "the draft has the typed height: {tall:?}");
    r.key(Key::Enter);
    r.key(Key::Enter);
    let w = r.rows("SELECT bx - ax, by - ay, height FROM wall");
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    assert!(w[0].iter().zip([0.0, 4.0, 2.5]).all(|(a, b)| (a - b).abs() < 1e-6), "{w:?}");
    let was = r.a.ed.current_type;
    r.frame(vec![Event::Text("W".into())]);
    r.settle();
    assert_ne!(r.a.ed.current_type, was);
}

/// The option bar of a raised column: its type and turn are those of the column built.
#[test]
fn a_raised_column_takes_the_type_and_turn_of_its_bar() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.column"));
    r.settle();
    r.hover(1.0, 1.0, 0.5);
    let cat = crate::lang_catalog(crate::ui_lang());
    assert!(r.texts.contains(&cat.t("opt.type")), "the bar: {:?}", r.texts);
    let own = r.a.view.e3.own.as_mut().expect("the options");
    own.a.opts.ty = own.a.types.iter().position(|t| t.ends_with("600\u{d7}400")).expect("a column 600 by 400");
    r.key(Key::Space);
    r.hover(1.1, 1.0, 0.5);
    let c = r.a.view.e3.create.as_ref().unwrap();
    let (x, y, _) = c.post.expect("previewed");
    assert!((x - 0.3).abs() < 1e-6 && (y - 0.2).abs() < 1e-6, "{x} {y}");
    // turned a quarter: 400 along x, 600 along y
    let foot = c.preview(Vec3::ZERO);
    let max = foot[..5].iter().fold(Vec3::ZERO, |m, p| m.max(*p));
    assert!((max.x - 0.2).abs() < 1e-5 && (max.y - 0.3).abs() < 1e-5, "{foot:?}");
    r.click_up(1.0, 1.0, 0.5);
    let id = r.rows("SELECT id FROM col")[0][0] as i64;
    let col = r.a.ed.model.column(id).unwrap();
    assert!((col.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{col:?}");
    let ty = r.a.ed.model.member_types().unwrap().into_iter().find(|t| t.0 == col.member_type).unwrap();
    assert!(ty.1.ends_with("600\u{d7}400"), "{}", ty.1);
}

/// Beams run on from the last end while the bar says so, walls too.
#[test]
fn the_chain_of_the_bar_counts_on_a_raised_plane() {
    for (chain, beams) in [(true, 2), (false, 1)] {
        let mut r = Rig::new("");
        r.raise(0.5);
        assert!(r.a.run("e3d.beam"));
        r.settle();
        r.a.view.e3.own.as_mut().expect("the options").a.opts.chain = chain;
        for (x, y) in [(0.0, 0.0), (3.0, 0.0), (3.0, 2.0)] {
            r.click_up(x, y, 0.5);
        }
        assert_eq!(r.rows("SELECT id FROM beam").len(), beams, "chain {chain}: {:?}", r.a.ed.status);
    }
    let mut r = Rig::new("");
    r.raise(0.5);
    r.a.ed.tool.chain = false;
    assert!(r.a.run("e3d.wall"));
    r.settle();
    for (x, y) in [(0.0, 0.0), (3.0, 0.0), (3.0, 2.0)] {
        r.click_up(x, y, 0.5);
    }
    assert_eq!(r.rows(WALLS).len(), 1, "one wall and a new start");
    r.hover(1.0, 1.0, 0.5);
    // the plan tool draws it: its options are in the row under the ribbon, as in the plan
    assert!(r.a.row_has_wall_options(), "the row of a wall: {:?}", r.a.ed.wall_mode());
}

/// A project far from its zero: the scene starts at a plan point of its own, and what is drawn in
/// 3D stands in the model where the cursor is, on the level and on a raised plane.
#[test]
fn elements_drawn_in_3d_stand_right_with_the_scene_away_from_zero() {
    let mut r = Rig::new("");
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    r.a.ed.reload().unwrap();
    r.settle();
    // the points of the rig are those of the scene
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    // on the level a chain is written when it ends
    r.key(Key::Escape);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[1000.0, 500.0, 1004.0, 500.0]);
    r.leave();
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.hover(3.0, 3.0, 0.5);
    // millimetres in the plan of the model, not of the scene
    enters(&mut r, "1001000;502000");
    let p = r.a.ed.wall_draft().points.first().copied();
    assert!(p.is_some_and(|p| (p - v2(1001.0, 502.0)).len() < 1e-6), "the typed point {p:?}; {}", state(&r));
    enters(&mut r, "2000<90");
    last_wall(&r, [1001.0, 502.0, 1001.0, 504.0]);
    r.leave();
    assert!(r.a.run("e3d.column"));
    r.settle();
    r.click_up(4.0, 3.0, 0.5);
    let c = r.rows(COLS);
    assert_eq!(c.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&c[0], &[1004.0, 503.0]);
}

/// A beam on a raised plane is drawn by the 3D view itself, not by the plan tool: its first point
/// too may be typed more than 1000 m from zero.
#[test]
fn a_raised_beam_takes_a_first_point_typed_far_from_zero() {
    let mut r = Rig::new("");
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    r.a.ed.reload().unwrap();
    r.settle();
    r.raise(0.5);
    assert!(r.a.run("e3d.beam"));
    r.settle();
    r.hover(3.0, 3.0, 0.5);
    enters(&mut r, "1001000;502000");
    enters(&mut r, "2000<90");
    let b = r.rows("SELECT level, ax, ay, bx, by FROM beam ORDER BY id");
    assert_eq!(b.len(), 1, "{}", state(&r));
    r.on_level(&b[0], &[1001.0, 502.0, 1001.0, 504.0]);
}

/// The user's work plane keeps its place in the model when the zero of the scene moves.
#[test]
fn a_work_plane_stays_in_the_model_when_the_scene_moves() {
    use ddc_render::glam::DVec3;
    let mut r = Rig::new("");
    let w = super::super::plane::World { origin: DVec3::new(1001.0, 502.0, 4.0), u: DVec3::X, n: DVec3::Y };
    let elev = r.a.ed.scene_elevation();
    r.a.view.e3.set_world_plane(&w, super::super::plane::Source::Face, elev);
    r.settle();
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    r.settle();
    let o = r.a.view.e3.plane.origin;
    assert!((o - Vec3::new(1.0, 2.0, 1.0)).length() < 1e-3, "in the scene: {o}");
    let back = r.a.view.e3.world_plane().expect("still the user's");
    assert!((back.origin - w.origin).length() < 1e-3, "{back:?}");
}

/// The scene's zero is at x = 500000: a grid line at 500010 mirrors a wall at 500012 to 500008,
/// two points do the same, and the ring turns about the selection itself.
#[test]
fn a_mirror_and_a_turn_stand_right_with_the_scene_far_from_zero() {
    const X0: f64 = 500_000.0;
    let mut r = Rig::new("");
    let ty = r.a.ed.current_type().expect("a wall type").id;
    let (a, b) = ((X0 + 12.0, 0.0), (X0 + 12.0, 4.0));
    let spec = ddc_model::WallSpec { a, b, level: r.level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
    let id = r.a.ed.model.add_wall(&spec).unwrap();
    r.a.ed.model.add_grid(&ddc_model::GridSpec::line("A", (X0 + 10.0, -3.0), (X0 + 10.0, 8.0))).unwrap();
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: X0, y: 0.0, z: 0.0 };
    r.a.ed.reload().unwrap();
    r.a.view.camera.target = Vec3::new(9.0, 2.0, 1.0);
    r.settle();
    for by_grid in [true, false] {
        r.a.ed.selection = vec![crate::editor::Sel::Wall(id)];
        r.settle();
        super::super::mirror_array::start(&mut r.a, Tool::Mirror);
        assert_eq!(r.a.view.e3.tool, Tool::Mirror, "{:?}", r.a.ed.status);
        r.a.view.e3.ma.keep = true;
        r.settle();
        if by_grid {
            r.click(10.0, 1.0);
        } else {
            r.click(9.0, -1.0);
            r.click(9.0, 5.0);
        }
        let xs: Vec<f64> = r.rows(WALLS).iter().skip(1).map(|w| w[1]).collect();
        assert_eq!(xs.len(), 1, "{:?}", r.a.ed.status);
        let want = X0 + if by_grid { 8.0 } else { 6.0 };
        assert!((xs[0] - want).abs() < 2e-2, "grid {by_grid}: {xs:?}");
        r.a.ed.undo();
        r.settle();
    }
    r.a.ed.selection = vec![crate::editor::Sel::Wall(id)];
    r.settle();
    let turn = Xform::Rotate { pivot: Vec3::new(12.0, 2.0, 0.0), axis: Vec3::Z, angle: std::f32::consts::FRAC_PI_2 };
    r.a.view.e3.commit_xform(&mut r.a.ed, turn, false);
    let w = r.a.ed.walls.iter().find(|w| w.id == id).expect("the wall").clone();
    let (lo, hi) = (w.a.x.min(w.b.x), w.a.x.max(w.b.x));
    assert!((lo - X0 - 10.0).abs() < 1e-3 && (hi - X0 - 14.0).abs() < 1e-3, "{:?} {:?}", w.a, w.b);
    assert!((w.a.y - 2.0).abs() < 1e-3 && (w.b.y - 2.0).abs() < 1e-3);
}

/// The light round the elements an Apply wrote stands on them, on an upper level and with the
/// scene away from zero.
#[test]
fn applied_elements_glow_where_they_stand() {
    let mut r = Rig::new("");
    r.a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 1000.0, y: 500.0, z: 0.0 };
    let ty = r.a.ed.current_type().expect("a wall type").id;
    let (a, b) = ((1000.0, 500.0), (1004.0, 500.0));
    let spec = ddc_model::WallSpec { a, b, level: r.level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
    let id = r.a.ed.model.add_wall(&spec).unwrap();
    r.a.ed.reload().unwrap();
    r.settle();
    crate::ai::applied_glow::start(&[("wall".into(), id)]);
    let got = crate::ai::applied_glow::boxes(&r.a);
    assert_eq!(got.len(), 1, "one element");
    let (lo, hi) = (got[0].min, got[0].max);
    assert!((lo.x - 1000.0).abs() < 0.3 && (hi.x - 1004.0).abs() < 0.3, "{lo} {hi}");
    assert!((lo.y - 500.0).abs() < 0.5 && (lo.z - 3.0).abs() < 1e-3 && (hi.z - 6.0).abs() < 1e-3, "{lo} {hi}");
}

fn press_at(r: &mut Rig, at: Pos2) {
    r.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        r.frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
    }
    r.settle();
}

fn outlines(ed: &Editor) -> (usize, usize) {
    use crate::interact::Prim;
    let p = ed.preview_prims().0;
    let n = |f: fn(&Prim) -> bool| p.iter().filter(|x| f(x)).count();
    (n(|x| matches!(x, Prim::Polyline { .. })), n(|x| matches!(x, Prim::Band { .. })))
}

/// A boundary sketch open in 3D shows its lines and is finished or cancelled there by its buttons.
#[test]
fn a_boundary_sketch_is_finished_and_cancelled_in_3d() {
    let mut r = Rig::new("arch.floor");
    let name = r.a.ed.model_tool().expect("the floor tool").type_name().to_string();
    for finish in [true, false] {
        r.a.ed.set_mode(crate::wall_tool::Mode::Select);
        let slab = crate::sketch_mode::NewSlab { level: r.level, type_name: name.as_str().into(), offset: 0.0, slope: None };
        crate::sketch_mode::begin_slab(&mut r.a.ed, slab);
        crate::interact::Interaction::refresh(&mut r.a.ed);
        r.settle();
        for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0), (0.0, 0.0)] {
            r.click(x, y);
        }
        assert_eq!(outlines(&r.a.ed), (4, 0), "four sides, no wall");
        for k in ["sketch_hints.sk_finish", "sketch_hints.sk_cancel"] {
            let label = crate::tr(k, &[]);
            assert!(r.texts.iter().any(|t| *t == label), "{label}: {:?}", r.texts);
        }
        let room = bar_room(&r.ctx, r.a.view.e3.rect.unwrap());
        let (done, cancel) = crate::sketch_mode::bar_button_rects(room);
        press_at(&mut r, if finish { done } else { cancel }.center());
        assert!(r.a.ed.sketch.is_none(), "{:?}", r.a.ed.status);
        assert!(!plan_route::live(&r.a.ed), "the view is free again");
        assert_eq!(r.rows("SELECT level FROM slab").len(), 1, "{:?}", r.a.ed.status);
    }
}

/// A solid drawn in 3D has the options of the plan at hand, and its profile is lines, not walls.
#[test]
fn a_solid_drawn_in_3d_has_its_options_and_outline() {
    let mut r = Rig::new("arch.solid_extrusion");
    for k in ["solid.base", "solid.end", "hint.solid.profile"] {
        let label = r.a.sh.cat.t(k);
        assert!(r.texts.iter().any(|t| t.contains(&label)), "{label}: {:?}", r.texts);
    }
    let steps = r.a.ed.undo_len();
    for (x, y) in [(0.0, 0.0), (3.0, 0.0), (3.0, 2.0)] {
        r.click(x, y);
    }
    r.hover(0.0, 2.0, 0.0);
    let (lines, walls) = outlines(&r.a.ed);
    assert!(lines > 0 && walls == 0, "{lines} lines, {walls} walls");
    r.key(Key::Enter);
    assert_eq!(r.a.ed.undo_len(), steps + 1, "{:?}", r.a.ed.status);
}

/// A massing form is drawn and measured in 3D as in the plan, and the view stays.
#[test]
fn a_form_is_drawn_in_3d_with_typed_sides() {
    let mut r = Rig::new("mass.extrude");
    assert!(r.a.view3d, "the 3D view stays");
    r.a.ed.tool.grid_on = false;
    r.click(0.0, 0.0);
    r.hover(6.0, 0.0, 0.0);
    r.frame(vec![Event::Text("4000".into())]);
    r.settle();
    let (lines, walls) = outlines(&r.a.ed);
    assert!(lines > 0 && walls == 0, "{lines} lines, {walls} walls");
    r.key(Key::Enter);
    r.click(4.0, 3.0);
    let pts = r.a.ed.chain();
    assert!(pts.len() == 3 && ((pts[1] - pts[0]).len() - 4.0).abs() < 1e-6, "{pts:?}");
    r.frame(vec![Event::Text("2000".into())]);
    r.key(Key::Enter);
    let ids = r.a.ed.model.masses().unwrap();
    assert_eq!(ids.len(), 1, "{:?}", r.a.ed.status);
    let v = r.a.ed.model.mass_body(ids[0]).unwrap().volume();
    assert!((v - 12.0).abs() < 0.05, "{v}");
}

/// The side of a solid's profile takes a length, and a text that is none stays.
#[test]
fn a_side_of_a_solid_takes_a_typed_length() {
    use crate::wall_tool::{Event as E, Key as K};
    let mut r = Rig::new("arch.solid_extrusion");
    let ed = &mut r.a.ed;
    ed.tool.grid_on = false;
    ed.handle(E::Click(v2(0.0, 0.0)));
    ed.handle(E::Move(v2(7.0, 0.0)));
    "3000".chars().for_each(|c| ed.handle(E::Char(c)));
    assert_eq!(ed.typed_text(), Some(("3000", false)));
    ed.handle(E::Key(K::Enter));
    let pts = ed.chain();
    assert!(pts.len() == 2 && (pts[1] - v2(3.0, 0.0)).len() < 1e-9, "{pts:?}");
    "12qq".chars().for_each(|c| ed.handle(E::Char(c)));
    ed.handle(E::Key(K::Enter));
    assert_eq!((ed.chain().len(), ed.typed_text()), (2, Some(("12qq", true))), "a refused text stays");
    ed.handle(E::Key(K::Escape));
    assert_eq!((ed.chain().len(), ed.typed_text()), (2, None));
}

/// A separator drawn in 3D stays in sight while separators or rooms are placed, and only then.
#[test]
fn a_room_separator_drawn_in_3d_is_seen_there() {
    let mut r = Rig::new("arch.room_sep");
    let seen = |r: &Rig| r.lines.iter().filter(|c| **c == super::super::room3d::SEP_LINE).count();
    assert_eq!(seen(&r), 0);
    r.click(0.0, 0.0);
    r.click(3.0, 0.0);
    assert_eq!(r.rows("SELECT level FROM room_sep").len(), 1, "{:?}", r.a.ed.status);
    assert_eq!(seen(&r), 1);
    assert!(r.a.run("arch.room"));
    r.settle();
    assert_eq!((r.a.view3d, seen(&r)), (true, 1), "a room is placed by them");
    r.a.ed.set_mode(crate::wall_tool::Mode::Select);
    r.settle();
    assert_eq!(seen(&r), 0);
    assert!(r.a.run("arch.wall"));
    r.settle();
    assert_eq!(seen(&r), 0, "a wall takes no notice of them");
}
