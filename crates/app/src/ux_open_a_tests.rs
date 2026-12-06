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
