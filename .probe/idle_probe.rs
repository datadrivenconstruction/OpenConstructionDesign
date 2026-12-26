// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! PROBE, not for merge: what an idle frame runs, how long it takes, whether it asks for more.
use ddc_app::editor::{Editor, Sel};
use ddc_app::shell::xlsx_win::XlsxPreview;
use ddc_app::shell::EditorApp;
use ddc_app::update::{self, Freq};
use ddc_model::{query_count, WallSpec};
use std::collections::BTreeMap;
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

fn idle(tag: &str, a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) {
    for _ in 0..5 {
        frame(a, ctx, t, vec![]);
    }
    let (mut ms, mut counts, mut delay) = (Vec::new(), Vec::new(), 0.0);
    let mut sql: BTreeMap<String, u32> = BTreeMap::new();
    for i in 0..30 {
        let (n, m, d) = frame(a, ctx, t, vec![]);
        ms.push(m);
        counts.push(n);
        delay = d;
        if i == 29 {
            for s in query_count::take_log() {
                *sql.entry(s.split_whitespace().collect::<Vec<_>>().join(" ")).or_default() += 1;
            }
        }
    }
    ms.sort_by(f64::total_cmp);
    counts.sort_unstable();
    println!("IDLE {tag}: sql/frame min {} max {}; frame ms median {:.2} max {:.2}; next repaint in {delay:.3e} s", counts[0], counts[29], ms[15], ms[29]);
    for (s, n) in sql {
        println!("SQL {tag}: {n}x {s}");
    }
}

#[test]
fn probe() {
    let dir = std::env::temp_dir().join(format!("ddc_idle_probe_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    update::set_freq(Freq::Never);
    for k in [3usize, 70, 157] {
        let mut ed = Some(seeded(k));
        // the panels as the test sets them, then one thing off at a time
        for (name, ai, xlsx) in [("all", true, true), ("no-xlsx", true, false), ("no-ai", false, true), ("plain", false, false)] {
            let mut a = EditorApp::new(ed.take().unwrap_or_else(|| seeded(k)), None, "test".into());
            a.prefs.browser_open = true;
            a.prefs.props_open = true;
            a.prefs.ai_panel_open = ai;
            a.chrome.start.open = false;
            if xlsx {
                let mut pv = XlsxPreview::linked(std::path::Path::new("frame_budget.xlsx"), false);
                pv.synced = false;
                a.xlsx = Some(pv);
            }
            let walls = a.ed.walls.len();
            let wall = a.ed.walls[0].id;
            let ctx = egui::Context::default();
            let mut t = 0.0;
            let tag = format!("{walls} walls, {name}");
            idle(&format!("{tag}, nothing selected"), &mut a, &ctx, &mut t);
            a.ed.selection = vec![Sel::Wall(wall)];
            idle(&format!("{tag}, wall selected"), &mut a, &ctx, &mut t);
            frame(&mut a, &ctx, &mut t, vec![egui::Event::PointerMoved(egui::pos2(800.0, 500.0))]);
            idle(&format!("{tag}, hover"), &mut a, &ctx, &mut t);
            if k == 3 && name == "all" {
                std::env::set_var("SQLBT", "1");
                println!("BACKTRACES {tag}");
                frame(&mut a, &ctx, &mut t, vec![]);
                std::env::remove_var("SQLBT");
            }
            if k > 70 && name == "all" {
                break;
            }
        }
    }
}
