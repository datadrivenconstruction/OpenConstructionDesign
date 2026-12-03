// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway probe: the same model with and without the index opening(wall), five samples each.
mod speed_common;
use ddc_app::editor::Sel;
use ddc_app::shell::EditorApp;
use ddc_model::checks::{run_all, CheckScope};
use speed_common::*;

fn five(name: &str, mut f: impl FnMut() -> f64) {
    let mut v: Vec<f64> = (0..5).map(|_| f()).collect();
    v.sort_by(f64::total_cmp);
    println!("ROW {name} n=5 median={:.3} min={:.3} max={:.3}", v[2], v[0], v[4]);
}

#[test]
#[ignore = "speed probe"]
fn speed_index() {
    let dir = std::env::temp_dir().join(format!("speed_index_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);
    let ed = model(false);
    let wall = ed.walls[0].id;
    let mut a = EditorApp::new(ed, None, "test".into());
    a.prefs.browser_open = true;
    a.prefs.props_open = true;
    a.chrome.start.open = false;
    let ctx = egui::Context::default();
    let mut t = 0.0;
    let mut frame = |a: &mut EditorApp| {
        t += 0.016;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(t),
            ..Default::default()
        };
        timed(|| ctx.run(input, |c| a.ui(c, None)))
    };
    for (tag, sql) in [
        ("with", "CREATE INDEX IF NOT EXISTS opening_wall ON opening(wall)"),
        ("without", "DROP INDEX opening_wall"),
    ] {
        a.ed.model.sql().execute_batch(sql).unwrap();
        five(&format!("{tag}_wall_warnings"), || timed(|| a.ed.model.wall_warnings().unwrap().len()));
        five(&format!("{tag}_cut_warnings"), || timed(|| a.ed.model.cut_warnings().unwrap().len()));
        five(&format!("{tag}_level_totals"), || timed(|| a.ed.model.level_totals().unwrap().len()));
        five(&format!("{tag}_checks_all"), || {
            timed(|| run_all(&a.ed.model, None, &CheckScope::All, 1000).unwrap().len())
        });
        five(&format!("{tag}_export_ifc"), || timed(|| ddc_io::ifc::export_ifc(&a.ed.model).unwrap().len()));
        five(&format!("{tag}_edit_then_frame"), || {
            a.ed.selection = vec![];
            frame(&mut a);
            a.ed.revision += 1;
            frame(&mut a)
        });
        five(&format!("{tag}_first_select_frame"), || {
            a.ed.selection = vec![];
            a.ed.revision += 1;
            frame(&mut a);
            a.ed.selection = vec![Sel::Wall(wall)];
            frame(&mut a)
        });
    }
}
