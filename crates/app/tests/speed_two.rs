// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway probe, the same source in both builds: real edits, first selection, doors.
mod speed_common;
use ddc_app::editor::Sel;
use ddc_app::shell::EditorApp;
use speed_common::*;
use std::hint::black_box;

fn put(name: &str, v: f64) {
    println!("ROW {name} {v:.3}");
}

#[test]
#[ignore = "speed probe"]
fn speed_two() {
    let dir = std::env::temp_dir().join(format!("speed_two_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);
    let ed = model(false);
    let walls: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    let mut a = EditorApp::new(ed, None, "test".into());
    a.prefs.browser_open = true;
    a.prefs.props_open = true;
    a.chrome.start.open = false;
    a.ed.bg = true;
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
    let settle_ms = env("SPEED_SETTLE", 10_000) as f64;
    // the longest frame until the check has surely landed
    let mut settle = |a: &mut EditorApp, frame: &mut dyn FnMut(&mut EditorApp) -> f64, limit: f64| {
        let t0 = std::time::Instant::now();
        let mut worst: f64 = 0.0;
        while ms(t0) < limit {
            worst = worst.max(frame(a));
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        worst
    };
    for _ in 0..3 {
        put("direct_wall_warnings", timed(|| black_box(a.ed.model.wall_warnings().unwrap().len())));
        put("direct_all_wall_flags", timed(|| black_box(ddc_io::ifc::wall_flags(&a.ed.model).unwrap().len())));
        put("direct_regions_of_one_level", timed(|| black_box(a.ed.model.wall_regions(a.ed.level).unwrap().len())));
    }
    settle(&mut a, &mut frame, settle_ms);
    for i in 0..5 {
        put("doors", timed(|| black_box(a.ed.opening_symbols()).len()));
        let _ = i;
    }
    // as a click after opening: nothing selected before
    a.ed.selection = vec![Sel::Wall(walls[3])];
    put("first_select_after_opening", frame(&mut a));
    a.ed.selection = vec![Sel::Wall(walls[4])];
    put("second_select", frame(&mut a));
    let mut h = 3.2;
    for i in 0..env("SPEED_REPS", 2) {
        let mut edit = |a: &mut EditorApp, w: i64| {
            h += 0.01;
            let rev = a.ed.revision;
            let d = timed(|| a.ed.edit_wall(w, None, None, Some(h)));
            assert!(a.ed.revision > rev, "the edit was not made");
            d
        };
        let (w, s) = (walls[10 + 7 * i], walls[200 + 11 * i]);
        a.ed.selection = vec![];
        frame(&mut a);
        put("edit_itself", edit(&mut a, w));
        let first = frame(&mut a);
        put("frame_after_edit", first);
        put("longest_frame_after_edit", settle(&mut a, &mut frame, settle_ms).max(first));
        put("quiet_frame", frame(&mut a));
        a.ed.selection = vec![Sel::Wall(s)];
        put("first_select_settled", frame(&mut a));
        // the wall stays selected while it is edited, as from the Properties panel
        put("edit_itself_selected", edit(&mut a, s));
        put("frame_after_edit_selected", frame(&mut a));
        a.ed.selection = vec![];
        settle(&mut a, &mut frame, settle_ms);
        // a click at once after the frame of an edit
        edit(&mut a, w);
        frame(&mut a);
        a.ed.selection = vec![Sel::Wall(s)];
        put("select_right_after_edit", frame(&mut a));
        a.ed.selection = vec![];
        settle(&mut a, &mut frame, settle_ms);
        // a click while the check runs (it starts 250 ms after the edit)
        edit(&mut a, w);
        settle(&mut a, &mut frame, 500.0);
        a.ed.selection = vec![Sel::Wall(s)];
        put("select_while_checking", frame(&mut a));
        a.ed.selection = vec![];
        settle(&mut a, &mut frame, settle_ms);
    }
}
