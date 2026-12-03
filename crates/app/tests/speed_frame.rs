// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway speed probe: the processor part of whole window frames, no graphics card.
mod speed_common;
use ddc_app::editor::Sel;
use ddc_app::shell::EditorApp;
use speed_common::*;

fn frame(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) -> f64 {
    *t += 0.016;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(*t),
        ..Default::default()
    };
    timed(|| ctx.run(input, |c| a.ui(c, None)))
}

#[test]
#[ignore = "speed probe"]
fn speed_frame() {
    let dir = std::env::temp_dir().join(format!("speed_frame_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);
    let ed = model(false);
    let (c, wall) = (env("SPEED_K", 22) as f64 * CELL / 2.0, ed.walls[0].id);
    let mut a = EditorApp::new(ed, None, "test".into());
    a.prefs.browser_open = true;
    a.prefs.props_open = true;
    a.chrome.start.open = false;
    let ctx = egui::Context::default();
    let mut t = 0.0;
    for _ in 0..3 {
        frame(&mut a, &ctx, &mut t);
    }
    a.plan.center = ddc_geom::v2(c, c);
    a.plan.scale = 100.0;
    frame(&mut a, &ctx, &mut t);
    row("frame_still_zoomed_in", |_| frame(&mut a, &ctx, &mut t));
    row("frame_pan_zoomed_in", |_| {
        a.plan.center.x += 0.5;
        frame(&mut a, &ctx, &mut t)
    });
    a.plan.scale = 400.0 / (2.0 * c);
    frame(&mut a, &ctx, &mut t);
    row("frame_still_whole_plan", |_| frame(&mut a, &ctx, &mut t));
    row("frame_pan_whole_plan", |_| {
        a.plan.center.x += 0.5;
        frame(&mut a, &ctx, &mut t)
    });
    row("frame_select_one", |i| {
        a.ed.selection = if i % 2 == 0 { vec![Sel::Wall(wall)] } else { vec![] };
        frame(&mut a, &ctx, &mut t)
    });
    let all: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
    row("frame_select_all_first", |_| {
        a.ed.selection = vec![];
        frame(&mut a, &ctx, &mut t);
        a.ed.selection = all.clone();
        frame(&mut a, &ctx, &mut t)
    });
    row("frame_select_all_still", |_| frame(&mut a, &ctx, &mut t));
}
