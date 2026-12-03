// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway probe: warnings in the frame against warnings on a worker, doors by walk against by id.
mod speed_common;
use ddc_app::editor::Sel;
use ddc_app::shell::EditorApp;
use speed_common::*;

fn five(name: &str, mut f: impl FnMut() -> f64) {
    let mut v: Vec<f64> = (0..5).map(|_| f()).collect();
    v.sort_by(f64::total_cmp);
    println!("ROW {name} n=5 median={:.3} min={:.3} max={:.3}", v[2], v[0], v[4]);
}

#[test]
#[ignore = "speed probe"]
fn speed_two() {
    let dir = std::env::temp_dir().join(format!("speed_two_{}", std::process::id()));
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
    five("doors_by_id", || timed(|| a.ed.opening_symbols().len()));
    five("doors_by_walk", || {
        timed(|| {
            let e = &a.ed;
            e.openings.iter().filter(|o| e.walls.iter().any(|w| w.id == o.wall)).count()
        })
    });
    five("copy_of_the_model", || timed(|| a.ed.model.worker_copy().map(|_| ()).unwrap()));
    for (tag, bg) in [("in_frame", false), ("on_worker", true)] {
        a.ed.bg = bg;
        frame(&mut a);
        five(&format!("{tag}_edit_then_frame"), || {
            a.ed.selection = vec![];
            frame(&mut a);
            a.ed.revision += 1;
            frame(&mut a)
        });
        // the longest frame from an edit until the check has surely landed
        five(&format!("{tag}_longest_frame_after_edit"), || {
            a.ed.revision += 1;
            let t0 = std::time::Instant::now();
            let mut worst: f64 = 0.0;
            while ms(t0) < 10_000.0 {
                worst = worst.max(frame(&mut a));
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            worst
        });
        five(&format!("{tag}_quiet_frame"), || frame(&mut a));
        five(&format!("{tag}_first_select_frame"), || {
            a.ed.selection = vec![];
            a.ed.revision += 1;
            frame(&mut a);
            a.ed.selection = vec![Sel::Wall(wall)];
            frame(&mut a)
        });
    }
}
