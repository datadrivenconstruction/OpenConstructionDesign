// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The question about the marked runs is asked in the Properties, though several are selected.

use super::EditorApp;
use crate::editor::Editor;
use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
use egui::{Pos2, Rect};

fn says(shape: &egui::Shape, words: &str) -> bool {
    match shape {
        egui::Shape::Text(t) => t.galley.text().contains(words),
        egui::Shape::Vec(v) => v.iter().any(|s| says(s, words)),
        _ => false,
    }
}

#[test]
fn the_question_shows_for_a_selection_of_several_runs() {
    let mut ed = Editor::new_in_memory().unwrap();
    let sys = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut duct = |d: f64, x: f64| {
        let shape = Shape::Round { d };
        let section = Section { domain: Domain::Duct, shape, wall: 0.001, insulation: 0.0, lining: 0.0 };
        let points = vec![(x, 0.0, 3.0), (x + 4.0, 0.0, 3.0)];
        ed.model.add_mep_run(&ddc_model::RunSpec::new(sys, ed.level, section, points)).unwrap()
    };
    let (wide, narrow) = (duct(0.5, 0.0), duct(0.3, 4.0));
    ed.reload().unwrap();
    let mut a = EditorApp::new(ed, None, "test".into());
    a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
    a.chrome.start.open = false;
    a.chrome.onboard.quiet = true;
    a.prefs.props_open = true;
    let ctx = egui::Context::default();
    crate::mep_panel::mark(&ctx, &mut a.ed, wide, vec![wide, narrow], None);
    let mut shown = false;
    for _ in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |c| a.ui(c, None));
        shown = out.shapes.iter().any(|s| says(&s.shape, "Marked: 2 runs"));
    }
    assert!(shown);
    assert_eq!(a.ed.selection.len(), 2);
}
