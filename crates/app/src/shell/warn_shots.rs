// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway pictures: the warnings window and the totals, settled and while a check runs.
use super::EditorApp;
use crate::editor::Sel;
use ddc_ui::{Catalog, Lang};
use eframe::egui;

#[test]
#[ignore = "needs a graphics adapter"]
fn shots_warnings() {
    let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {}).expect("graphics adapter");
    let rs = crate::shot::render_state(pick).unwrap();
    let dir = std::path::PathBuf::from(std::env::var("DDC_SHOT_DIR").unwrap());
    for (lang, dark) in [(Lang::En, false), (Lang::De, true), (Lang::Ar, false)] {
        for state in ["settled", "checking", "opening", "wall"] {
            let ed = crate::query::demo_scene();
            for i in 0..3 {
                ed.model.sql().execute("INSERT INTO zone(name) VALUES(?1)", [format!("Empty {i}")]).unwrap();
            }
            let wall = ed.walls[0].id;
            let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
            crate::set_ui_lang(lang);
            app.sh.cat = Catalog::new(lang);
            app.prefs.theme = if dark { "dark" } else { "light" }.into();
            app.prefs.props_open = true;
            app.chrome.start.open = false;
            app.plan.fit(&app.ed);
            if state != "opening" {
                app.refresh_warnings();
            }
            app.warnings_open = state != "wall";
            app.ed.selection = vec![];
            if state == "wall" {
                app.warnings.1.push(ddc_model::ElementWarning {
                    table: "wall",
                    id: wall,
                    message: "overlaps wall 2: corner join skipped, butt ends used".into(),
                });
                app.ed.selection = vec![Sel::Wall(wall)];
            }
            app.warn_bg.large = 0;
            app.ed.bg = true;
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let ui = |c: &egui::Context, _: usize| {
                if state == "settled" {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                } else {
                    app.ed.revision += 1;
                }
                app.ui(c, Some(&rs))
            };
            let px = crate::shot::frame_ev(&rs, &ctx, (1600, 900), 1.0, 20, |_, _| vec![], ui);
            let name = format!("{lang:?}_{state}.png").to_lowercase();
            crate::shot::save_png(&dir.join(name), (1600, 900), &px).unwrap();
        }
    }
}
