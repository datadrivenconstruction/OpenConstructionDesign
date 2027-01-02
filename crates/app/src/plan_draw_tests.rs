// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing in the plan as the user does it: moves, clicks and typed characters go in through the
//! editor, and the placed point is compared with the shown one.
use crate::editor::Editor;
use crate::opening_tool::OpeningType;
use crate::snap::SnapKind;
use crate::tools::{arm, Kind};
use crate::units::{DecimalMark, Units};
use crate::wall_tool::{Event, Key, Mode};
use ddc_geom::{v2, V2};
use ddc_ui::i18n::Lang;

fn editor(walls: &[((f64, f64), (f64, f64))]) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(&mut ed, walls);
    ed.tool.grid_on = false;
    ed.tool.mark = DecimalMark::Point;
    ed.set_mode(Mode::Select);
    ed
}

/// A stair needs a level to go up to.
fn with_upper_level(ed: &mut Editor) {
    ed.model.add_level("Up", 3.0).unwrap();
    ed.reload().unwrap();
}

fn hover(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    hover(ed, x, y);
    ed.handle(Event::Click(v2(x, y)));
}

fn text(ed: &mut Editor, s: &str) {
    s.chars().for_each(|c| ed.handle(Event::Char(c)));
}

fn enter(ed: &mut Editor) {
    ed.handle(Event::Key(Key::Enter));
}

fn close(a: V2, b: V2) -> bool {
    (a - b).len() < 1e-6
}

fn grid_line(ed: &mut Editor, a: (f64, f64), b: (f64, f64)) {
    arm(ed, Kind::Grid, Lang::En);
    click(ed, a.0, a.1);
    click(ed, b.0, b.1);
    ed.set_mode(Mode::Select);
}

#[test]
fn the_first_point_of_a_grid_takes_a_typed_spacing_from_the_nearest_grid() {
    let mut ed = editor(&[((5.0, 3.0), (5.0, 12.0))]);
    grid_line(&mut ed, (0.0, 0.0), (0.0, 10.0));
    arm(&mut ed, Kind::Grid, Lang::En);
    hover(&mut ed, 5.7, 1.3);
    text(&mut ed, "6000");
    enter(&mut ed);
    let pts = ed.model_tool().unwrap().pts.clone();
    assert!(pts.len() == 1 && close(pts[0], v2(6.0, 1.3)), "{pts:?}");
}

/// No typed character is dropped on the way: what is left out would make another number.
#[test]
fn model_tools_take_pairs_units_and_feet() {
    for (s, u, want) in [
        ("@4000;500", Units::Metric, v2(4.0, 0.5)),
        ("300cm", Units::Metric, v2(3.0, 0.0)),
        ("3 000", Units::Metric, v2(3.0, 0.0)),
        ("2*(1000+500)", Units::Metric, v2(3.0, 0.0)),
        ("12'6\"", Units::Imperial, v2(3.81, 0.0)),
    ] {
        for kind in [Kind::Floor, Kind::Railing] {
            let mut ed = editor(&[]);
            ed.tool.units = u;
            arm(&mut ed, kind, Lang::En);
            click(&mut ed, 0.0, 0.0);
            hover(&mut ed, 2.0, 0.0);
            text(&mut ed, s);
            let a = ed.model_tool().unwrap();
            assert!(close(crate::tools::shown(&ed, a), want), "{s}: the preview goes to {:?}", crate::tools::shown(&ed, a));
            enter(&mut ed);
            let pts = ed.model_tool().unwrap().pts.clone();
            assert!(pts.len() == 2 && close(pts[1], want), "{s}: {pts:?}");
        }
    }
}

/// Alt and the snap switch free a point next to a grid line for the model tools too.
#[test]
fn model_tools_obey_alt_and_the_snap_switch() {
    let mut ed = editor(&[]);
    grid_line(&mut ed, (0.0, 5.0), (10.0, 5.0));
    arm(&mut ed, Kind::Column, Lang::En);
    let cur = |ed: &Editor| ed.model_tool().unwrap().cur;
    hover(&mut ed, 3.03, 5.1);
    assert!((cur(&ed).y - 5.0).abs() < 1e-9, "on the grid line: {:?}", cur(&ed));
    ed.tool.no_snap = true;
    hover(&mut ed, 3.03, 5.1);
    assert!(close(cur(&ed), v2(3.03, 5.1)), "Alt: {:?}", cur(&ed));
    ed.tool.no_snap = false;
    ed.tool.snap_on = false;
    hover(&mut ed, 3.03, 5.1);
    assert!(close(cur(&ed), v2(3.03, 5.1)), "snaps off: {:?}", cur(&ed));
}

/// A structural column keeps going to grid lines and to reference planes.
#[test]
fn a_structural_column_snaps_to_a_reference_plane() {
    let mut ed = editor(&[]);
    arm(&mut ed, Kind::RefPlane, Lang::En);
    click(&mut ed, 0.0, 5.0);
    click(&mut ed, 10.0, 5.0);
    ed.set_mode(Mode::Select);
    arm(&mut ed, Kind::StructColumn, Lang::En);
    hover(&mut ed, 3.03, 5.1);
    assert!((ed.model_tool().unwrap().cur.y - 5.0).abs() < 1e-9);
}

/// The held axis stops on the axis of an arc wall: a half circle of radius 2 round (2, 0).
#[test]
fn the_lock_stops_on_an_arc_wall() {
    let mut ed = editor(&[]);
    ed.commit_arc_wall(v2(0.0, 0.0), v2(4.0, 0.0), 1.0);
    ed.set_mode(Mode::Polyline);
    ed.tool.ortho = true;
    let hits = [1.0, -1.0]
        .into_iter()
        .filter(|y| {
            let on = v2(2.0 + 3f64.sqrt(), *y);
            ed.wall_draft_mut().points = vec![v2(8.0, *y)];
            hover(&mut ed, on.x + 0.01, on.y);
            close(ed.wall_snapped(), on)
        })
        .count();
    assert_eq!(hits, 1);
}

/// Under the orthogonal lock a segment stops where its axis crosses a wall, on both of them.
#[test]
fn the_lock_stops_on_the_crossing_with_an_oblique_wall() {
    for kind in [None, Some(Kind::Beam)] {
        let mut ed = editor(&[((2.0, -2.0), (7.0, 3.0))]);
        match kind {
            Some(k) => arm(&mut ed, k, Lang::En),
            None => ed.set_mode(Mode::Polyline),
        }
        ed.tool.ortho = true;
        click(&mut ed, 0.0, 0.0);
        hover(&mut ed, 4.02, 0.02);
        let at = kind.map_or_else(|| ed.wall_snapped(), |_| ed.model_tool().unwrap().cur);
        assert!(close(at, v2(4.0, 0.0)), "{kind:?}: {at:?}");
    }
}

/// Crossing walls answer with their crossing in the wall tool.
#[test]
fn the_wall_tool_snaps_to_the_crossing_of_two_walls() {
    let mut ed = editor(&[((0.0, 0.0), (6.0, 0.0)), ((2.0, -3.0), (2.0, 2.0))]);
    ed.set_mode(Mode::Polyline);
    hover(&mut ed, 2.04, 0.03);
    assert_eq!(ed.tool.snap().map(|s| s.kind), Some(SnapKind::Intersection));
    assert!(close(ed.wall_snapped(), v2(2.0, 0.0)));
}

/// The chord of an arc wall is empty space; the middle of the arc is a target.
#[test]
fn drawing_snaps_to_the_arc_not_to_its_chord() {
    for kind in [None, Some(Kind::Beam)] {
        let mut ed = editor(&[]);
        ed.commit_arc_wall(v2(0.0, 0.0), v2(4.0, 0.0), 0.5);
        assert_eq!(ed.walls.len(), 1);
        match kind {
            Some(k) => arm(&mut ed, k, Lang::En),
            None => ed.set_mode(Mode::Polyline),
        }
        for x in [1.0, 2.0] {
            hover(&mut ed, x, 0.04);
            let on = ed.tool.snap().map(|s| s.kind);
            let wall = [SnapKind::WallAxis, SnapKind::WallFace, SnapKind::Midpoint].iter().any(|k| on == Some(*k));
            assert!(!wall, "{kind:?}: {on:?} on the chord");
        }
        let hits = [1.0, -1.0]
            .into_iter()
            .filter(|y| {
                hover(&mut ed, 2.03, y * 1.02);
                close(ed.wall_snapped(), v2(2.0, *y))
            })
            .count();
        assert_eq!(hits, 1, "{kind:?}: the top of the arc");
        hover(&mut ed, 0.02, 0.03);
        assert_eq!(ed.tool.snap().map(|s| s.kind), Some(SnapKind::Endpoint));
    }
}

/// With a typed angle the mark is where the click goes: on the ray and on the wall it crosses.
#[test]
fn a_typed_angle_meets_the_wall_where_the_mark_is() {
    let mut ed = editor(&[((3.0, -4.0), (3.0, 5.0))]);
    ed.set_mode(Mode::Polyline);
    click(&mut ed, 0.0, 0.0);
    text(&mut ed, "<30");
    enter(&mut ed);
    let y = 3.0 * 30f64.to_radians().tan();
    hover(&mut ed, 3.01, y + 0.06);
    let s = ed.tool.snap().expect("a mark");
    assert!(close(s.p, ed.wall_snapped()), "{s:?} against {:?}", ed.wall_snapped());
    assert!(close(s.p, v2(3.0, y)), "{s:?}");
}

/// A typed pair is previewed, and a click places what the preview shows.
#[test]
fn a_typed_pair_is_previewed_and_clicked() {
    let mut ed = editor(&[]);
    ed.set_mode(Mode::Polyline);
    click(&mut ed, 0.0, 0.0);
    hover(&mut ed, 7.0, 0.0);
    text(&mut ed, "3000;4000");
    assert!(ed.draft_preview().last().is_some_and(|s| close(s.1, v2(3.0, 4.0))), "{:?}", ed.draft_preview());
    click(&mut ed, 7.0, 0.0);
    assert!(ed.chain().last().is_some_and(|p| close(*p, v2(3.0, 4.0))), "{:?}", ed.chain());
    assert!(ed.wall_draft().input.is_empty());
    // a rectangle: the size goes to the side the cursor is on
    ed.set_mode(Mode::Select);
    ed.set_mode(Mode::Rect);
    click(&mut ed, 10.0, 10.0);
    hover(&mut ed, 8.0, 12.0);
    text(&mut ed, "6000;4000");
    assert!(ed.draft_preview().iter().any(|s| close(s.0, v2(4.0, 14.0))), "{:?}", ed.draft_preview());
}

/// Doors read an offset in the language of the program, with spaces, and show it before Enter.
#[test]
fn a_door_offset_is_read_like_every_length_and_previewed() {
    for (s, mark, u, want) in [
        ("1200,5", DecimalMark::Comma, Units::Metric, 1.2005),
        ("1 500", DecimalMark::Point, Units::Metric, 1.5),
        ("40 1/2\"", DecimalMark::Point, Units::Imperial, 1.0287),
    ] {
        let mut ed = editor(&[((0.0, 0.0), (8.0, 0.0))]);
        ed.tool.mark = mark;
        ed.otool.units = u;
        ed.start_opening(OpeningType::door());
        hover(&mut ed, 3.0, 0.05);
        let side = ed.otool.flip;
        text(&mut ed, s);
        assert_eq!(ed.otool.flip, side, "{s}: a space in a value flips nothing");
        let shown = ed.otool.preview.as_ref().map(|p| p.along);
        assert!(shown.is_some_and(|a| (a - want).abs() < 1e-9), "{s}: shown at {shown:?}");
        enter(&mut ed);
        assert_eq!(ed.openings.len(), 1, "{s}: {:?}", ed.status);
        assert!((ed.openings[0].along - want).abs() < 1e-6, "{s}: {:?}", ed.openings[0]);
    }
}

/// A dragged end and a distance next to a selected wall read what every other length field reads.
#[test]
fn grips_and_distances_read_the_language_and_units() {
    let mut ed = editor(&[((0.0, 0.0), (5.0, 0.0)), ((0.0, 3.0), (5.0, 3.0))]);
    ed.tool.mark = DecimalMark::Comma;
    ed.selection = vec![crate::editor::Sel::Wall(ed.walls[0].id)];
    assert!(crate::grips::handle(&mut ed, Event::Press(v2(5.0, 0.0))));
    for c in "2*(1000,5+500)".chars() {
        assert!(crate::grips::handle(&mut ed, Event::Char(c)));
    }
    assert!(crate::grips::handle(&mut ed, Event::Key(Key::Enter)));
    let w = &ed.walls[0];
    assert!(((w.b - w.a).len() - 3.001).abs() < 1e-6, "{:?}", ed.status);
    // the other wall shows its own distances at once, not those of the dragged end
    ed.selection = vec![crate::editor::Sel::Wall(ed.walls[1].id)];
    let at = crate::sel_dims::for_selection(&ed).first().expect("distances of the selected wall").mid();
    assert!(crate::sel_dims::handle(&mut ed, &Event::Click(at)));
    for c in "1000,5".chars() {
        assert!(crate::sel_dims::handle(&mut ed, &Event::Char(c)));
    }
    assert!(crate::sel_dims::handle(&mut ed, &Event::Key(Key::Enter)));
    let gap = ed.walls[1].a.y - ed.walls[0].a.y;
    assert!((gap - 1.0005).abs() < 1e-6, "{:?}", ed.status);
}

/// Corners at every angle and with different thicknesses: no gap in either wall, nothing twice.
#[test]
fn wall_corners_are_clean_at_every_angle_and_thickness() {
    let mut bad = vec![];
    for (ta, tb) in [(0.2, 0.2), (0.1, 0.4), (0.4, 0.1)] {
        for deg in (30..=330).step_by(15).filter(|d| *d != 180) {
            let mut ed = Editor::new_in_memory().unwrap();
            let d = v2(f64::from(deg).to_radians().cos(), f64::from(deg).to_radians().sin());
            let mut ids = vec![];
            for (t, b) in [(ta, v2(4.0, 0.0)), (tb, d * 4.0)] {
                let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: t }];
                let wall_type = ed.model.add_wall_type(&format!("T{t}-{}", ids.len()), &layer).unwrap();
                let spec = ddc_model::WallSpec {
                    a: (0.0, 0.0),
                    b: (b.x, b.y),
                    level: ed.level,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type,
                    offset0: None,
                };
                ids.push(ed.model.add_wall(&spec).unwrap());
            }
            ed.reload().unwrap();
            let dirs = [(v2(1.0, 0.0), ta / 2.0), (d, tb / 2.0)];
            let (mut gap, mut twice) = (0, 0);
            for i in -60..=60 {
                for j in -60..=60 {
                    let p = v2(f64::from(i) * 0.0137 + 0.0011, f64::from(j) * 0.0137 + 0.0017);
                    let near = |q: V2, a: V2, b: V2| (crate::snap::closest_on_segment(q, a, b).0 - q).len();
                    // points on an edge belong to neither side
                    if ed.plan.iter().flatten().any(|r| (0..r.len()).any(|k| near(p, r[k], r[(k + 1) % r.len()]) < 1e-4)) {
                        continue;
                    }
                    let n = ed.plan.iter().filter(|rings| ddc_geom::poly::contains(rings, p)).count();
                    // a corner ends at the outer faces: the square end of a thick wall does not
                    // stand out behind a thin one
                    let side = |t: V2| p.x * t.y - p.y * t.x;
                    let body = [(0, 1), (1, 0)].iter().any(|&(k, o)| {
                        let ((t, h), (u, g)) = (dirs[k], dirs[o]);
                        let out = -(t.x * u.y - t.y * u.x).signum();
                        p.dot(t) > 0.0 && side(t).abs() < h - 1e-4 && side(u) * out < g - 1e-4
                    });
                    gap += usize::from(body && n == 0);
                    twice += usize::from(n > 1);
                }
            }
            if gap + twice > 0 {
                bad.push(format!("{ta}/{tb} at {deg}: {gap} points in a gap, {twice} in both walls"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Forms and terrain heights read a unit; a bare number is in the unit of the project.
#[test]
fn forms_and_terrain_read_units() {
    use crate::mass_tools::{arm as form, Cmd};
    for (s, want) in [("300mm", 0.3), ("3000", 3.0), ("2*(1000+500)", 3.0), ("9'10 1/8\"", 118.125 * 0.0254)] {
        let mut ed = editor(&[]);
        form(&mut ed, Cmd::Extrude, Lang::En);
        for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)] {
            click(&mut ed, x, y);
        }
        text(&mut ed, s);
        assert_eq!(ed.typed_text(), Some((s, false)));
        enter(&mut ed);
        let ids = ed.model.masses().unwrap();
        assert_eq!(ids.len(), 1, "{s}: {:?}", ed.status);
        let v = ed.model.mass_body(ids[0]).unwrap().volume();
        assert!((v - 2.0 * want).abs() < 1e-9, "{s}: {v}");

        let mut ed = editor(&[]);
        crate::topo::arm(&mut ed, crate::topo::Tool::Points, Lang::En);
        text(&mut ed, s);
        enter(&mut ed);
        assert!((ed.topo.opts.elevation - want).abs() < 1e-9, "{s}: {}", ed.topo.opts.elevation);
    }
}

/// A text that cannot be read stays on screen, marked, with the reason, and nothing is made.
#[test]
fn a_refused_text_stays_in_every_tool() {
    let check = |ed: &mut Editor, what: &str| {
        text(ed, "12qq");
        ed.status = None;
        enter(ed);
        assert_eq!(ed.typed_text(), Some(("12qq", true)), "{what}");
        assert!(ed.status.is_some(), "{what}: no reason");
        ed.handle(Event::Key(Key::Escape));
        assert_eq!(ed.typed_text(), None, "{what}: Esc clears the text first");
    };
    let mut ed = editor(&[((0.0, 0.0), (8.0, 0.0))]);
    with_upper_level(&mut ed);
    ed.set_mode(Mode::Polyline);
    click(&mut ed, 0.0, 3.0);
    check(&mut ed, "wall");
    assert_eq!(ed.chain().len(), 1);
    for kind in [Kind::Beam, Kind::Floor, Kind::Grid, Kind::Railing, Kind::Stair] {
        arm(&mut ed, kind, Lang::En);
        click(&mut ed, 1.0, 3.0);
        check(&mut ed, &format!("{kind:?}"));
        assert_eq!(ed.chain().len(), 1, "{kind:?}: Esc keeps the point");
    }
    ed.start_opening(OpeningType::door());
    hover(&mut ed, 3.0, 0.05);
    check(&mut ed, "door");
    crate::mass_tools::arm(&mut ed, crate::mass_tools::Cmd::Extrude, Lang::En);
    for (x, y) in [(0.0, 5.0), (2.0, 5.0), (2.0, 6.0)] {
        click(&mut ed, x, y);
    }
    text(&mut ed, "12qq");
    enter(&mut ed);
    assert_eq!(ed.typed_text(), Some(("12qq", true)));
    assert!(ed.model.masses().unwrap().is_empty() && ed.status.is_some());
}

/// `<30` holds the direction of the next segment in every straight tool, as in the wall tool.
#[test]
fn a_typed_angle_holds_in_every_straight_tool() {
    let d = v2(30f64.to_radians().cos(), 0.5);
    for kind in [Kind::Beam, Kind::Grid, Kind::RefPlane, Kind::Railing, Kind::Floor, Kind::Stair] {
        let mut ed = editor(&[]);
        with_upper_level(&mut ed);
        arm(&mut ed, kind, Lang::En);
        click(&mut ed, 0.0, 0.0);
        // where the free cursor goes here (the pull of a right angle may take it)
        hover(&mut ed, 5.0, 0.7);
        let free = ed.model_tool().unwrap().cur;
        assert!((free.x * d.y - free.y * d.x).abs() > 0.1, "{kind:?}: {free:?}");
        hover(&mut ed, 4.0, 1.0);
        text(&mut ed, "<30");
        enter(&mut ed);
        hover(&mut ed, 5.0, 0.7);
        let cur = ed.model_tool().unwrap().cur;
        assert!((cur.x * d.y - cur.y * d.x).abs() < 1e-9 && cur.x > 1.0, "{kind:?}: {cur:?}");
        text(&mut ed, "3000");
        let a = ed.model_tool().unwrap();
        assert!(close(crate::tools::shown(&ed, a), d * 3.0), "{kind:?}");
        // Esc step by step: the text, the angle; the point stays
        ed.handle(Event::Key(Key::Escape));
        assert!(ed.typed_text().is_none() && ed.wall_draft().lock_angle.is_some(), "{kind:?}");
        ed.handle(Event::Key(Key::Escape));
        assert!(ed.wall_draft().lock_angle.is_none() && ed.chain().len() == 1, "{kind:?}");
        hover(&mut ed, 5.0, 0.7);
        let cur = ed.model_tool().unwrap().cur;
        assert!(close(cur, free), "{kind:?}: {cur:?} for {free:?}");
    }
}

/// The options of a tool are there when it is started again, below zero too.
#[test]
fn tool_options_survive_a_new_start() {
    use crate::quick::defaults::{restore, track};
    let mut app = crate::shell::EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    arm(&mut app.ed, Kind::Beam, Lang::En);
    track(&mut app);
    let o = &mut app.ed.model_tool_mut().unwrap().opts;
    (o.z, o.chain) = (-0.25, !o.chain);
    let chain = o.chain;
    track(&mut app);
    app.ed.set_mode(Mode::Select);
    track(&mut app);
    arm(&mut app.ed, Kind::Beam, Lang::En);
    restore(&mut app.ed, &app.quick.ux);
    let o = &app.ed.model_tool().unwrap().opts;
    assert_eq!((o.z, o.chain), (-0.25, chain));
}

/// Esc takes back one point of an outline or a path, never the whole of it.
#[test]
fn esc_takes_back_one_point() {
    for kind in [Kind::Roof, Kind::Ceiling, Kind::Railing, Kind::Shaft, Kind::Floor, Kind::Duct] {
        let mut ed = editor(&[]);
        arm(&mut ed, kind, Lang::En);
        // drawn by points, not by a click inside a wall loop
        ed.model_tool_mut().unwrap().opts.pick = false;
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0)] {
            click(&mut ed, x, y);
        }
        assert_eq!(ed.chain().len(), 3, "{kind:?}: {:?}", ed.status);
        for left in [2, 1, 0] {
            ed.handle(Event::Key(Key::Escape));
            assert_eq!(ed.chain().len(), left, "{kind:?}");
        }
        ed.handle(Event::Key(Key::Escape));
        assert!(ed.model_tool().is_none(), "{kind:?}: the last Esc ends the tool");
    }
}

/// Enter after two points of a curved wall says what is missing and keeps them.
#[test]
fn a_curved_wall_keeps_its_two_points() {
    let mut ed = editor(&[]);
    ed.set_mode(Mode::Polyline);
    ed.tool.spline = true;
    click(&mut ed, 0.0, 0.0);
    click(&mut ed, 3.0, 1.0);
    enter(&mut ed);
    assert_eq!(ed.chain().len(), 2);
    assert!(ed.status.is_some());
}

fn esc(ed: &mut Editor) {
    ed.handle(Event::Key(Key::Escape));
}

/// W and A pressed in one frame, after a digit if asked for.
fn press(app: &mut crate::shell::EditorApp, digit: bool) {
    let key = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut events = vec![key(egui::Key::W), key(egui::Key::A)];
    if digit {
        events.insert(0, egui::Event::Text("3".into()));
    }
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| app.shortcuts(c));
}

/// Each Esc takes back one thing: the text, the held angle, one point at a time, then the tool.
#[test]
fn each_esc_takes_back_one_thing() {
    use crate::annot_text::{arm as annotate, armed, drawn, Kind as Note};
    for kind in [Kind::Floor, Kind::Railing] {
        let mut ed = editor(&[]);
        arm(&mut ed, kind, Lang::En);
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0)] {
            click(&mut ed, x, y);
        }
        text(&mut ed, "<30");
        enter(&mut ed);
        text(&mut ed, "25");
        esc(&mut ed);
        assert!(ed.typed_text().is_none() && ed.wall_draft().lock_angle.is_some(), "{kind:?}");
        esc(&mut ed);
        assert!(ed.wall_draft().lock_angle.is_none() && ed.chain().len() == 3, "{kind:?}");
        for left in [2, 1, 0] {
            esc(&mut ed);
            assert_eq!(ed.chain().len(), left, "{kind:?}");
        }
        assert!(ed.model_tool().is_some(), "{kind:?}: the tool is left last");
        esc(&mut ed);
        assert!(ed.model_tool().is_none(), "{kind:?}");
    }
    for note in [Note::DetailLine, Note::Region] {
        let mut ed = editor(&[]);
        annotate(&mut ed, note, Lang::En);
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0)] {
            click(&mut ed, x, y);
        }
        text(&mut ed, "<30");
        enter(&mut ed);
        text(&mut ed, "25");
        esc(&mut ed);
        assert!(ed.typed_text().is_none() && ed.wall_draft().lock_angle.is_some(), "{note:?}");
        esc(&mut ed);
        assert!(ed.wall_draft().lock_angle.is_none() && drawn(), "{note:?}");
        for left in [2, 1, 0] {
            esc(&mut ed);
            assert_eq!(drawn(), left > 0, "{note:?}: {left} left");
        }
        assert!(armed(), "{note:?}: the tool is left last");
        esc(&mut ed);
        assert!(!armed(), "{note:?}");
    }
    // a wall: the text, the angle, then the chain ends and its walls stay
    let mut ed = editor(&[]);
    ed.set_mode(Mode::Polyline);
    click(&mut ed, 0.0, 0.0);
    click(&mut ed, 5.0, 0.0);
    text(&mut ed, "<90");
    enter(&mut ed);
    text(&mut ed, "25");
    esc(&mut ed);
    assert!(ed.typed_text().is_none() && ed.wall_draft().lock_angle.is_some());
    esc(&mut ed);
    assert!(ed.wall_draft().lock_angle.is_none() && ed.chain().len() == 2);
    esc(&mut ed);
    assert_eq!(ed.walls.len(), 1);
    assert_eq!(ed.wall_mode(), Mode::Polyline, "the tool is left by an Esc of its own");
}

/// Selecting something else, as the browser does, ends a half-typed distance: the letters are
/// commands again and the other element does not get the value.
#[test]
fn another_selection_ends_a_half_typed_distance() {
    let mut app = crate::shell::EditorApp::new(editor(&[((0.0, 0.0), (5.0, 0.0)), ((0.0, 3.0), (5.0, 3.0))]), None, "test".into());
    for next in [vec![], vec![crate::editor::Sel::Wall(app.ed.walls[1].id)]] {
        app.ed.set_mode(Mode::Select);
        app.ed.selection = vec![crate::editor::Sel::Wall(app.ed.walls[0].id)];
        let at = crate::sel_dims::for_selection(&app.ed)[0].mid();
        assert!(crate::sel_dims::handle(&mut app.ed, &Event::Click(at)));
        assert!(crate::sel_dims::handle(&mut app.ed, &Event::Char('3')));
        press(&mut app, false);
        assert!(app.ed.typing_value() && app.ed.wall_mode() == Mode::Select, "a value is being typed");
        app.ed.selection = next;
        press(&mut app, false);
        assert!(crate::sel_dims::typing().is_none());
        assert_eq!(app.ed.wall_mode(), Mode::Polyline, "the letters are the command again");
    }
}

/// A floor from picked walls: each Esc takes back the last wall, then the tool ends.
#[test]
fn esc_takes_back_one_picked_wall() {
    let mut ed = editor(&[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0))]);
    arm(&mut ed, Kind::Floor, Lang::En);
    ed.model_tool_mut().unwrap().opts.walls = true;
    for (x, y) in [(3.0, 0.0), (6.0, 2.0), (3.0, 4.0)] {
        click(&mut ed, x, y);
    }
    let all = ed.model_tool().unwrap().picked.clone();
    assert_eq!(all.len(), 3);
    for left in [2, 1, 0] {
        esc(&mut ed);
        assert_eq!(ed.model_tool().unwrap().picked, all[..left]);
    }
    esc(&mut ed);
    assert!(ed.model_tool().is_none());
}

/// A thin wall beside a thick one: a click inside the thick body takes the thick wall, though the
/// axis of the thin one is nearer; a click in the thin body takes the thin one.
#[test]
fn a_floor_takes_the_wall_whose_body_is_clicked() {
    let mut ed = editor(&[]);
    let (level, mut ids) = (ed.level, vec![]);
    for (name, thickness, y) in [("Thick", 0.6, 0.0), ("Thin", 0.1, 0.35)] {
        let layer = [ddc_model::LayerSpec { material: "c".into(), thickness }];
        let wall_type = ed.model.add_wall_type(name, &layer).unwrap();
        let (a, b) = ((0.0, y), (6.0, y));
        let spec = ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        ids.push(ed.model.add_wall(&spec).unwrap());
    }
    ed.reload().unwrap();
    ed.tool.radius = 0.2;
    arm(&mut ed, Kind::Floor, Lang::En);
    ed.model_tool_mut().unwrap().opts.walls = true;
    // 0.25 from the axis of the thick wall, 0.1 from that of the thin one
    click(&mut ed, 3.0, 0.25);
    assert_eq!(ed.model_tool().unwrap().picked, ids[..1]);
    click(&mut ed, 3.0, 0.38);
    assert_eq!(ed.model_tool().unwrap().picked, ids);
}

/// A form and a terrain outline keep their points while a text is taken back.
#[test]
fn esc_keeps_the_outline_of_forms_and_terrain() {
    let mut ed = editor(&[]);
    crate::mass_tools::arm(&mut ed, crate::mass_tools::Cmd::Extrude, Lang::En);
    for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)] {
        click(&mut ed, x, y);
    }
    text(&mut ed, "12qq");
    for left in [3, 2, 1, 0] {
        esc(&mut ed);
        assert!(ed.typed_text().is_none() && ed.mass.is_some());
        assert_eq!(ed.chain().len(), left);
    }
    esc(&mut ed);
    assert!(ed.mass.is_none());

    crate::topo::arm(&mut ed, crate::topo::Tool::Points, Lang::En);
    for (x, y) in [(0.0, 0.0), (9.0, 0.0), (9.0, 9.0)] {
        click(&mut ed, x, y);
    }
    text(&mut ed, "2.5");
    for left in [3, 2, 1, 0] {
        esc(&mut ed);
        assert!(ed.typed_text().is_none() && ed.topo.tool.is_some());
        assert_eq!(ed.topo.pts.len(), left);
    }
    esc(&mut ed);
    assert!(ed.topo.tool.is_none());
}

/// The space of `10' 6"` and `3 m` belongs to the value; it does not finish a form.
#[test]
fn a_space_stays_inside_a_typed_value() {
    for (s, u, want) in [("10' 6\"", Units::Imperial, 3.2004), ("3 m", Units::Metric, 3.0)] {
        let mut ed = editor(&[]);
        ed.tool.units = u;
        crate::mass_tools::arm(&mut ed, crate::mass_tools::Cmd::Extrude, Lang::En);
        for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)] {
            click(&mut ed, x, y);
        }
        text(&mut ed, s);
        assert_eq!(ed.typed_text(), Some((s, false)), "{:?}", ed.status);
        enter(&mut ed);
        let ids = ed.model.masses().unwrap();
        assert_eq!(ids.len(), 1, "{s}: {:?}", ed.status);
        let v = ed.model.mass_body(ids[0]).unwrap().volume();
        assert!((v - 2.0 * want).abs() < 1e-9, "{s}: {v}");
    }
}

/// The held angle ends with the outline it was typed for.
#[test]
fn a_held_angle_ends_with_its_outline() {
    let mut ed = editor(&[]);
    crate::annot_text::arm(&mut ed, crate::annot_text::Kind::DetailLine, Lang::En);
    click(&mut ed, 0.0, 0.0);
    click(&mut ed, 4.0, 0.0);
    text(&mut ed, "<30");
    enter(&mut ed);
    assert!(ed.wall_draft().lock_angle.is_some());
    enter(&mut ed);
    assert!(!crate::annot_text::drawn() && ed.wall_draft().lock_angle.is_none());
}

/// Letters typed in a value start no command, also when they come in one frame with the digits.
#[test]
fn the_letters_of_a_value_start_no_command() {
    let mut app = crate::shell::EditorApp::new(editor(&[]), None, "test".into());
    press(&mut app, false);
    assert_eq!(app.ed.wall_mode(), Mode::Polyline, "with no value the letters are the command");
    for typed in ["300", ""] {
        crate::mass_tools::arm(&mut app.ed, crate::mass_tools::Cmd::Extrude, Lang::En);
        text(&mut app.ed, typed);
        press(&mut app, typed.is_empty());
        let id = format!("{:?}", app.ed.ix.session_id());
        assert!(app.ed.mass.is_some() && !id.contains("arch.wall"), "typed {typed:?}: {id}");
    }
}

/// The same for a distance typed in Move, and for the elevation of a level in a section.
#[test]
fn the_letters_of_a_move_or_a_level_start_no_command() {
    let mut app = crate::shell::EditorApp::new(editor(&[((0.0, 0.0), (5.0, 0.0))]), None, "test".into());
    app.ed.selection = vec![crate::editor::Sel::Wall(app.ed.walls[0].id)];
    assert!(app.run("mod.move"));
    click(&mut app.ed, 0.0, 0.0);
    hover(&mut app.ed, 0.0, 2.0);
    text(&mut app.ed, "300");
    press(&mut app, false);
    assert!(crate::interact::sessions::modify::running(&app.ed), "the move goes on");
    text(&mut app.ed, "cm");
    enter(&mut app.ed);
    assert!((app.ed.walls[0].a.y - 3.0).abs() < 1e-9, "{:?} {:?}", app.ed.walls[0].a, app.ed.status);

    app.ed.set_mode(Mode::Select);
    app.section = Some(7);
    assert!(app.run("arch.level"));
    app.sview.level_text = "300".into();
    press(&mut app, false);
    assert!(app.sview.level_tool && app.ed.wall_mode() == Mode::Select, "the level tool goes on");
    app.sview.level_text.clear();
    press(&mut app, true);
    assert!(app.sview.level_tool && app.ed.wall_mode() == Mode::Select, "also in one frame");
}

/// Esc in Move, Copy and a turn: the typed number, then each point, then the tool, as in the wall.
#[test]
fn esc_in_move_and_copy_takes_back_one_thing() {
    use crate::interact::sessions::modify;
    for (id, pts) in [("mod.move", 1), ("mod.copy", 1), ("mod.scale", 2)] {
        let mut app = crate::shell::EditorApp::new(editor(&[((0.0, 0.0), (5.0, 0.0))]), None, "test".into());
        app.ed.selection = vec![crate::editor::Sel::Wall(app.ed.walls[0].id)];
        assert!(app.run(id));
        for k in 0..pts {
            click(&mut app.ed, 2.0 * f64::from(k), 3.0);
        }
        text(&mut app.ed, "300");
        let state = |app: &crate::shell::EditorApp| modify::tool(&app.ed).map(|t| (t.input.clone(), t.pts.len()));
        assert_eq!(state(&app), Some(("300".into(), pts as usize)), "{id}");
        for left in (0..=pts as usize).rev() {
            esc(&mut app.ed);
            assert_eq!(state(&app), Some((String::new(), left)), "{id}");
        }
        esc(&mut app.ed);
        assert!(!modify::running(&app.ed), "{id}: the last Esc leaves the tool");
        assert_eq!(app.ed.walls.len(), 1);
    }
}

/// Ctrl+Z and Backspace take back the last picked wall; the project loses no step.
#[test]
fn ctrl_z_and_backspace_take_back_one_picked_wall() {
    for kind in [Kind::Floor, Kind::Roof] {
        let mut ed = editor(&[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0))]);
        // a step of the project to take back at the end
        let level = ed.level;
        ed.add_level("Up", 3.0).unwrap();
        ed.set_level(level);
        arm(&mut ed, kind, Lang::En);
        ed.model_tool_mut().unwrap().opts.walls = true;
        for (x, y) in [(3.0, 0.0), (6.0, 2.0), (3.0, 4.0)] {
            click(&mut ed, x, y);
        }
        let all = ed.model_tool().unwrap().picked.clone();
        assert_eq!(all.len(), 3, "{kind:?}");
        let steps = ed.undo_depth();
        ed.undo();
        assert_eq!(ed.model_tool().unwrap().picked, all[..2], "{kind:?}");
        ed.handle(Event::Key(Key::Backspace));
        assert_eq!(ed.model_tool().unwrap().picked, all[..1], "{kind:?}");
        ed.undo();
        assert!(ed.model_tool().unwrap().picked.is_empty(), "{kind:?}");
        assert_eq!((ed.walls.len(), ed.undo_depth()), (3, steps), "{kind:?}");
        ed.undo();
        assert_eq!(ed.undo_depth(), steps - 1, "{kind:?}: with nothing picked it is the project's");
    }
}

/// Ctrl+Z after the first click of a two-click tool gives the pick up, as Esc does.
#[test]
fn ctrl_z_takes_back_the_first_pick_of_trim_extend_align_and_split() {
    use crate::interact::sessions::modify;
    use crate::modify_tools::Op;
    for op in [Op::Trim, Op::Extend, Op::Align, Op::Split] {
        let mut ed = editor(&[((10.0, 0.0), (10.0, 6.0))]);
        arm(&mut ed, Kind::Floor, Lang::En);
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)] {
            click(&mut ed, x, y);
        }
        enter(&mut ed);
        ed.set_mode(Mode::Select);
        assert_eq!(ed.slabs.len(), 1);
        let steps = ed.undo_depth();
        assert!(modify::start(&mut ed, op));
        let first = modify::tool(&ed).unwrap().step();
        let (x, y) = if op == Op::Split { (2.0, 1.0) } else { (10.0, 2.0) };
        click(&mut ed, x, y);
        assert!(modify::tool(&ed).unwrap().esc_takes(), "{op:?}: picked");
        ed.undo();
        let t = modify::tool(&ed).expect("the tool stays");
        assert!(!t.esc_takes() && t.pts.is_empty(), "{op:?}");
        assert_eq!((t.step(), ed.undo_depth(), ed.slabs.len()), (first, steps, 1), "{op:?}");
    }
}

/// The boundary of Extend serves several walls: Ctrl+Z first takes back the wall written last.
#[test]
fn ctrl_z_in_extend_takes_back_the_wall_before_its_boundary() {
    use crate::interact::sessions::modify;
    let mut ed = editor(&[((6.0, -1.0), (6.0, 9.0)), ((0.0, 0.0), (4.0, 0.0))]);
    let steps = ed.undo_depth();
    assert!(modify::start(&mut ed, crate::modify_tools::Op::Extend));
    click(&mut ed, 6.0, 4.0);
    click(&mut ed, 2.0, 0.0);
    assert_eq!(ed.undo_depth(), steps + 1);
    ed.undo();
    assert_eq!(ed.undo_depth(), steps);
    assert_eq!(modify::tool(&ed).unwrap().step(), "target", "the boundary stays");
    ed.undo();
    assert_eq!((modify::tool(&ed).unwrap().step(), ed.undo_depth()), ("boundary", steps));
}
