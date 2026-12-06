// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open items of review sections 0-6: L2 pipe panel values reach the run.
use crate::editor::Editor;
use crate::tools::{arm, Kind};
use crate::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_ui::i18n::Lang;

fn click(e: &mut Editor, x: f64, y: f64) {
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

/// L2: size, material, system, offset and slope set in the pipe panel are what the run gets, and
/// the corner gets an elbow by itself (guard: already worked).
#[test]
fn the_pipe_panel_values_reach_the_run() {
    let mut e = Editor::new_in_memory().unwrap();
    arm(&mut e, Kind::Pipe, Lang::En);
    {
        let o = &mut e.model_tool_mut().unwrap().opts;
        o.pipe_mat = 1;
        o.dn = 25;
        o.z = 2.5;
        o.slope = 2.0;
    }
    click(&mut e, 0.0, 0.0);
    click(&mut e, 4.0, 0.0);
    click(&mut e, 4.0, 3.0);
    e.handle(Event::Key(Key::Enter));
    let ids = e.model.mep_runs(None).unwrap();
    assert_eq!(ids.len(), 1, "one run");
    let r = e.model.mep_run(ids[0]).unwrap();
    assert_eq!(r.material, Some(ddc_model::PipeMaterial::Copper));
    assert_eq!(r.dn, Some(25));
    assert!((r.points[0].2 - 2.5).abs() < 1e-6, "offset: {:?}", r.points);
    assert!(r.points.last().unwrap().2 < r.points[0].2 - 0.1, "slope falls along the run: {:?}", r.points);
    let sys = e.model.mep_systems().unwrap();
    assert!(sys.iter().any(|s| s.id == r.system), "a system holds the run");
    let net = e.model.mep_network(None).unwrap();
    assert!(net.pieces.len() >= 3, "two straights and an elbow at the corner: {}", net.pieces.len());
}

/// C5: the location line of the wall tool puts the axis on the centre or on a face.
#[test]
fn the_wall_location_line_puts_the_axis_on_a_face_or_the_centre() {
    use crate::editor::WallLine;
    use crate::wall_tool::Mode;
    let mut span = vec![];
    for line in WallLine::ALL {
        let mut e = Editor::new_in_memory().unwrap();
        e.wall_line = line;
        e.set_mode(Mode::Polyline);
        click(&mut e, 0.0, 0.0);
        click(&mut e, 5.0, 0.0);
        e.handle(Event::Key(Key::Escape));
        assert_eq!(e.walls.len(), 1, "{line:?}: one wall");
        let ys: Vec<f64> = e.plan[0].iter().flatten().flatten().map(|p| p.y).collect();
        let (lo, hi) = ys.iter().fold((f64::MAX, f64::MIN), |a, y| (a.0.min(*y), a.1.max(*y)));
        assert!(hi - lo > 0.05, "{line:?}: the wall has a thickness");
        span.push((lo, hi));
    }
    let eps = 1e-6;
    // Left face on the axis: the body lies to the right (y < 0 for a wall drawn along +x)
    assert!(span[0].1.abs() < eps && span[0].0 < -0.05, "left face: {:?}", span[0]);
    assert!((span[1].0 + span[1].1).abs() < eps, "centre: {:?}", span[1]);
    assert!(span[2].0.abs() < eps && span[2].1 > 0.05, "right face: {:?}", span[2]);
}

/// C5: a sideways offset moves the body, and with the chain off one click pair is one wall.
#[test]
fn the_wall_offset_shifts_the_body_and_chain_off_ends_each_wall() {
    use crate::wall_tool::Mode;
    let mut e = Editor::new_in_memory().unwrap();
    e.wall_offset = 1.0;
    e.set_mode(Mode::Polyline);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    e.handle(Event::Key(Key::Escape));
    let ys: Vec<f64> = e.plan[0].iter().flatten().flatten().map(|p| p.y).collect();
    let mid = (ys.iter().cloned().fold(f64::MAX, f64::min) + ys.iter().cloned().fold(f64::MIN, f64::max)) / 2.0;
    assert!((mid - 1.0).abs() < 1e-6, "centre line shifted 1 m to the left: {mid}");

    let mut e = Editor::new_in_memory().unwrap();
    e.tool.chain = false;
    e.set_mode(Mode::Polyline);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    click(&mut e, 5.0, 4.0);
    click(&mut e, 0.0, 4.0);
    assert_eq!(e.walls.len(), 2, "two separate walls, not a chain of three");
}
