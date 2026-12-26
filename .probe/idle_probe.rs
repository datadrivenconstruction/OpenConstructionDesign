// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! PROBE, not for merge: what an idle frame runs, how long it takes, whether it asks for more.
use ddc_app::editor::{Editor, Sel};
use ddc_app::shell::xlsx_win::XlsxPreview;
use ddc_app::shell::EditorApp;
use ddc_app::update::{self, Freq};
use ddc_model::{query_count, WallSpec};
use std::time::Instant;

fn seeded(k: usize) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wt) = (ed.level, ed.types[0].id);
    let mut ws = Vec::new();
    for i in 0..=k {
        let c = i as f64 * 6.0;
        for j in 0..k {
            let (a, b) = (j as f64 * 6.0, (j + 1) as f64 * 6.0);
            for (p, q) in [((a, c), (b, c)), ((c, a), (c, b))] {
                ws.push(WallSpec { a: p, b: q, level, base_offset: 0.0, height: 3.5, wall_type: wt, offset0: None });
            }
        }
    }
    ed.model.add_walls(&ws).unwrap();
    ed.reload().unwrap();
    ed
}

fn frame(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64, events: Vec<egui::Event>) -> (u64, f64, f64) {
    *t += 0.016;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(*t),
        events,
        ..Default::default()
    };
    query_count::take_log();
    let before = query_count::count();
    let at = Instant::now();
    let out = ctx.run(input, |c| a.ui(c, None));
    let ms = at.elapsed().as_secs_f64() * 1e3;
    let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay.as_secs_f64();
    (query_count::count() - before, ms, delay)
}

#[test]
fn probe() {
    let dir = std::env::temp_dir().join(format!("ddc_idle_probe_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    update::set_freq(Freq::Never);
    for (name, ai, selected) in [("ai panel, nothing selected", true, false), ("ai panel, wall selected", true, true), ("no ai panel", false, false)] {
        let mut a = EditorApp::new(seeded(3), None, "test".into());
        a.prefs.browser_open = true;
        a.prefs.props_open = true;
        a.prefs.ai_panel_open = ai;
        a.chrome.start.open = false;
        if selected {
            a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        }
        let ctx = egui::Context::default();
        let mut t = 0.0;
        // does the window keep asking for frames: at frame 10, 100, 400 and after 30 s
        for i in 1..=401 {
            if i == 401 {
                t += 30.0;
            }
            let (n, _, d) = frame(&mut a, &ctx, &mut t, vec![]);
            if [2, 10, 100, 400, 401].contains(&i) {
                println!("REPAINT {name}: frame {i} sql {n}, next in {d:.3e} s, causes {:?}", ctx.repaint_causes());
            }
        }
        if !ai || selected {
            println!("BACKTRACES {name}");
            std::env::set_var("SQLBT", "1");
            frame(&mut a, &ctx, &mut t, vec![]);
            std::env::remove_var("SQLBT");
        }
    }
}
