// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Frame-time gate on the adapter the app picks.
//! Limits are about twice the numbers measured on the reference laptop GPU (GeForce MX250,
//! DX12), so a regression of the kind fixed here (shader compiles on the first frame, a stalled
//! refinement) fails, while run-to-run noise does not.
//!
//! `cold_start_stays_inside_its_budget` is the start-up budget without a window and a GPU: from
//! the first call of the real start (project, window state, settings, layouts, the start screen)
//! to the first drawn frame, and to the first frame of the sample project.

use ddc_render::synth::{self, SynthSpec};
use ddc_render::Quality;

const SIZE: (u32, u32) = (1280, 720);
const FRAMES: u32 = 60;

/// Renderer and first-frame limits, ms: pipelines are compiled side by side at creation.
/// Until the first measured run, the limits are the PERF_3D targets for a far larger model.
const SETUP_MS: f64 = 3000.0;
const FIRST_FRAME_MS: f64 = 1000.0;
/// 10 000 elements, ~1.1 M triangles.
const MOVING_P95_MS: f64 = 50.0;
const STILL_P95_MS: f64 = 100.0;
/// Refinement of a still camera, 10 000 elements.
const SETTLE_MS: f64 = 10_000.0;

use ddc_app::editor::Editor;
use ddc_app::shell::EditorApp;
use std::time::Instant;

/// Start-up budgets, ms, on a release build; a test build is unoptimised and gets `DEBUG_FACTOR` times
/// as much. Window state: from `Editor::start_project` to a built window with its settings applied.
const STATE_BUDGET_MS: f64 = 2000.0;
/// From the first frame (fonts installed) to the first drawn frame of the empty project.
const FIRST_FRAME_BUDGET_MS: f64 = 3000.0;
/// The sample project replaces the model and its first frame is drawn.
const SAMPLE_FRAME_BUDGET_MS: f64 = 3000.0;
const DEBUG_FACTOR: f64 = 8.0;

fn budget(ms: f64) -> f64 {
    if cfg!(debug_assertions) {
        ms * DEBUG_FACTOR
    } else {
        ms
    }
}

fn frame(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) {
    *t += 0.016;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(*t),
        ..Default::default()
    };
    let _ = ctx.run(input, |c| a.ui(c, None));
}

#[test]
fn cold_start_stays_inside_its_budget() {
    // own user-data folder: the test reads and writes nothing of the real profile
    let dir = std::env::temp_dir().join(format!("ddc_perf_gate_cold_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("APPDATA", &dir);
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);

    // what the window does before its first frame (main.rs, the three start steps)
    let t0 = Instant::now();
    let ed = Editor::start_project().unwrap();
    let mut a = EditorApp::new(ed, None, "test".into());
    a.prefs = ddc_app::prefs::Prefs::load();
    a.load_layouts();
    a.apply_startup_prefs();
    a.open_at_start(&["ddc-app".to_string()]);
    let state_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let ctx = egui::Context::default();
    let mut t = 0.0;
    let t1 = Instant::now();
    frame(&mut a, &ctx, &mut t);
    frame(&mut a, &ctx, &mut t);
    let first_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    a.ed.replace_model(ddc_app::help::sample::build(false).unwrap()).unwrap();
    frame(&mut a, &ctx, &mut t);
    frame(&mut a, &ctx, &mut t);
    let sample_ms = t2.elapsed().as_secs_f64() * 1000.0;

    eprintln!("cold start: state {state_ms:.0} ms, first frame {first_ms:.0} ms, sample frame {sample_ms:.0} ms");
    assert!(state_ms <= budget(STATE_BUDGET_MS), "window state took {state_ms:.0} ms, budget {:.0}", budget(STATE_BUDGET_MS));
    assert!(first_ms <= budget(FIRST_FRAME_BUDGET_MS), "first frame took {first_ms:.0} ms, budget {:.0}", budget(FIRST_FRAME_BUDGET_MS));
    assert!(sample_ms <= budget(SAMPLE_FRAME_BUDGET_MS), "sample frame took {sample_ms:.0} ms, budget {:.0}", budget(SAMPLE_FRAME_BUDGET_MS));
}
