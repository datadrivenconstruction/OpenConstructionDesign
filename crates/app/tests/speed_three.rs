// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway probe: time and memory of the model copy a check of the warnings works on.
mod speed_common;
use ddc_app::shell::EditorApp;
use speed_common::*;
use std::hint::black_box;

fn put(name: &str, v: f64) {
    println!("ROW {name} {v:.3}");
}

/// Private bytes of this process, MB.
fn mem() -> f64 {
    let cmd = format!("(Get-Process -Id {}).PrivateMemorySize64", std::process::id());
    let o = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &cmd]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().unwrap() / 1e6
}

#[test]
#[ignore = "speed probe"]
fn speed_three() {
    let dir = std::env::temp_dir().join(format!("speed_three_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);
    let ed = model(env("SPEED_FILE", 0) == 1);
    let wall = ed.walls[10].id;
    let one = |sql: &str| ed.model.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    let size = one("PRAGMA page_count") * one("PRAGMA page_size");
    put("model_mb", size as f64 / 1e6);
    let name: String = ed.model.sql().query_row("SELECT file FROM pragma_database_list WHERE name='main'", [], |r| r.get(0)).unwrap();
    println!("INFO on_disk={}", !name.is_empty());
    for _ in 0..5 {
        put("copy_ms", timed(|| black_box(ed.model.worker_copy().unwrap())));
    }
    let m0 = mem();
    put("mem_before_mb", m0);
    let copy = ed.model.worker_copy().unwrap();
    put("mem_copy_adds_mb", mem() - m0);
    let opened = copy.open().unwrap();
    black_box(opened.wall_warnings().unwrap().len());
    black_box(opened.level_totals().unwrap().len());
    put("mem_copy_and_check_adds_mb", mem() - m0);
    drop(opened);
    put("mem_after_drop_adds_mb", mem() - m0);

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
    let t0 = std::time::Instant::now();
    while ms(t0) < 10_000.0 {
        frame(&mut a);
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    for i in 0..5 {
        put("quiet_frame_ms", frame(&mut a));
        a.ed.edit_wall(wall, None, None, Some(3.1 + 0.01 * i as f64));
        frame(&mut a);
        frame(&mut a);
        // the copy is made 250 ms after the edit: the longest frame around it
        let t1 = std::time::Instant::now();
        let mut worst: f64 = 0.0;
        while ms(t1) < 600.0 {
            worst = worst.max(frame(&mut a));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        put("longest_frame_around_copy_ms", worst);
        let t1 = std::time::Instant::now();
        while ms(t1) < 9_000.0 {
            frame(&mut a);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
}
