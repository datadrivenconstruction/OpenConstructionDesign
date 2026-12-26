// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Scale budget: the same deterministic office model at 100k and 250k elements (storeys of
//! `big_model::storey` until the count is reached), measured once per run. One `SCALE-LINE` JSON
//! line per size (also appended to `DDC_SCALE_OUT`); `tools/perf_budget.py` keeps the ledger and
//! fails on a regression against the baseline. `DDC_SCALE_N` sets the size, `DDC_SCALE_REPS` the
//! samples per metric (median).

use super::big_model::{count, ms, storey, types, Bench, NX, NY};
use crate::editor::{Editor, Sel};
use crate::selection::{in_box, BoxMode};
use crate::shell::EditorApp;
use crate::wall_tool::{Event, Mode};
use ddc_geom::v2;
use ddc_model::Model;
use serde_json::{json, Value};
use web_time::Instant;

pub(crate) const SCHEMA: &str = "ddc-scale-budget/1";

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Progress line on stderr: a slow phase shows where the run is.
fn phase(name: &str, t0: Instant) {
    eprintln!("SCALE-PHASE {name} at {:.1} s", t0.elapsed().as_secs_f64());
}

/// Processor time of this process, all threads, user and kernel.
#[cfg(windows)]
fn cpu_ms() -> f64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(h: isize, made: *mut u64, end: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }
    let (mut a, mut b, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: four writable FILETIME sized values.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
    assert!(ok != 0);
    (k + u) as f64 / 1e4
}

#[cfg(not(windows))]
fn cpu_ms() -> f64 {
    0.0
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The editor alone, or inside the application window (frames need no GPU).
enum Host {
    Plain(Box<Editor>),
    App(Box<Bench>),
}

impl Host {
    fn ed(&mut self) -> &mut Editor {
        match self {
            Host::Plain(e) => e,
            Host::App(b) => &mut b.a.ed,
        }
    }
}

/// Builds, saves, reopens and measures a model of at least `target` elements, storeys of
/// `nx` x `ny` rooms. `ui` also runs the window frames (sets process-wide state: ignored tests only).
fn measure(target: usize, nx: usize, ny: usize, reps: usize, ui: bool) -> Value {
    let dir = std::env::temp_dir().join(format!("ddc_scale_budget_{}_{target}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let t = Instant::now();
    let t0 = t;
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut levels = vec![];
    while count(&m) < target as i64 {
        let lv = m.add_level(&format!("L{}", levels.len()), levels.len() as f64 * 3.5).unwrap();
        storey(&mut m, lv, ty, nx, ny);
        levels.push(lv);
    }
    let elements = count(&m);
    let build_ms = ms(t);
    phase("build", t0);

    let file = dir.join("scale.ddc");
    let (c, t) = (cpu_ms(), Instant::now());
    m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
    let (save_ms, save_cpu) = (ms(t), cpu_ms() - c);
    let saved = std::fs::metadata(&file).unwrap().len();
    // the same model once more, whole and to a file of its own: saving scatters most of all
    let (mut walls, mut cpus) = (vec![save_ms], vec![save_cpu]);
    let n: usize = std::env::var("DDC_SCALE_SAVES").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    for i in 1..n {
        let again = dir.join(format!("scale_again_{i}.ddc"));
        let (c, t) = (cpu_ms(), Instant::now());
        m.save_project_to(&again, &mut |_, _| Ok(())).unwrap();
        walls.push(ms(t));
        cpus.push(cpu_ms() - c);
        assert_eq!(std::fs::metadata(&again).unwrap().len(), saved, "a later save wrote another file");
        std::fs::remove_file(&again).unwrap();
    }
    let save2_ms = walls[1];
    let r = |v: &[f64]| v.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(",");
    eprintln!("SAVES wall {} cpu {}", r(&walls), r(&cpus));
    phase("save", t0);
    let file_mb = saved as f64 / 1e6;
    drop(m);

    let path = file.to_str().unwrap();
    let mut opened = None;
    let open: Vec<f64> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            opened = Some(Model::open(path).unwrap());
            ms(t)
        })
        .collect();
    let m = opened.unwrap();
    phase("open", t0);
    assert_eq!(count(&m), elements, "reopened model differs");

    let mut host = if ui {
        std::env::set_var("APPDATA", &dir);
        std::env::set_var("XDG_DATA_HOME", &dir);
        crate::update::set_freq(crate::update::Freq::Never);
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "bench".into());
        a.ed.bg = true;
        a.view3d = false;
        Host::App(Box::new(Bench { a, ctx: egui::Context::default(), t: 0.0 }))
    } else {
        Host::Plain(Box::new(Editor::new_in_memory().unwrap()))
    };
    if let Host::App(b) = &mut host {
        for _ in 0..3 {
            b.frame();
        }
    }
    let t = Instant::now();
    host.ed().replace_model(m).unwrap();
    let open_plan_ms = ms(t);
    phase("plan open", t0);
    let first_frame_ms = match &mut host {
        Host::App(b) => Some(b.frame().0),
        Host::Plain(_) => None,
    };

    let ed = host.ed();
    ed.level = levels[levels.len() / 2];
    ed.set_mode(Mode::Select);
    // plan regeneration: the middle storey re-read and rebuilt
    let regen: Vec<f64> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            ed.reload().unwrap();
            ms(t)
        })
        .collect();
    phase("regen", t0);
    // selection latency: a click on a wall, and a crossing box over a quarter of the storey
    let step = (ed.walls.len() / 20).max(1);
    let points: Vec<_> = ed
        .walls
        .iter()
        .step_by(step)
        .take(20)
        .map(|w| v2((w.a.x + w.b.x) / 2.0, (w.a.y + w.b.y) / 2.0))
        .collect();
    let click: Vec<f64> = points
        .iter()
        .map(|p| {
            ed.selection.clear();
            let t = Instant::now();
            ed.handle(Event::Click(*p));
            let d = ms(t);
            assert!(!ed.selection.is_empty(), "click at {:?} selected nothing", (p.x, p.y));
            d
        })
        .collect();
    let (a, b) = (v2(-1.0, -1.0), v2(NX as f64 * 3.0, NY as f64 * 2.5));
    let boxed: Vec<f64> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            let got: Vec<Sel> = in_box(ed, a, b, BoxMode::Crossing, |_| true);
            let d = ms(t);
            assert!(!got.is_empty(), "box selected nothing");
            d
        })
        .collect();

    phase("select", t0);
    // IFC export of the whole model, streamed to a file
    let ifc = dir.join("scale.ifc");
    let t = Instant::now();
    ddc_io::ifc::export_ifc_file(&ed.model, &ifc, "scale.ifc", None).unwrap();
    let ifc_export_ms = ms(t);
    phase("ifc", t0);
    let ifc_mb = std::fs::metadata(&ifc).unwrap().len() as f64 / 1e6;
    assert!(ifc_mb > 0.0, "empty IFC");

    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
    json!({
        "schema": SCHEMA, "target": target, "elements": elements, "levels": levels.len(),
        "reps": reps, "ui": ui,
        "build_ms": r2(build_ms), "save_ms": r2(save_ms), "save2_ms": r2(save2_ms), "file_mb": r2(file_mb),
        "open_ms": r2(median(open)), "open_plan_ms": r2(open_plan_ms),
        "first_frame_ms": first_frame_ms.map(r2),
        "plan_regen_ms": r2(median(regen)),
        "select_click_ms": r2(median(click)), "select_box_ms": r2(median(boxed)),
        "ifc_export_ms": r2(ifc_export_ms), "ifc_mb": r2(ifc_mb),
        "peak_memory_bytes": crate::headless_file::peak_memory(),
        "calib_secs": super::budget::calib_secs(),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

fn emit(line: &Value) {
    println!("SCALE-LINE {line}");
    if let Ok(p) = std::env::var("DDC_SCALE_OUT") {
        crate::perf_bench::append(&p, line).unwrap();
    }
}

/// Release, by `tools/perf_budget.py` (perf.yml): `DDC_SCALE_N=100000|250000`.
#[test]
#[ignore = "heavy, release: perf.yml scale budget"]
fn scale_budget_line() {
    let n: usize = std::env::var("DDC_SCALE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let reps: usize = std::env::var("DDC_SCALE_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    let line = measure(n, NX, NY, reps, true);
    assert!(line["elements"].as_u64().unwrap() >= n as u64);
    emit(&line);
}

#[test]
fn scale_line_has_every_metric_on_a_small_model() {
    let line = measure(1_500, 5, 4, 2, false);
    for k in [
        "build_ms", "save_ms", "save2_ms", "open_ms", "open_plan_ms", "plan_regen_ms", "select_click_ms", "select_box_ms",
        "ifc_export_ms", "ifc_mb", "calib_secs",
    ] {
        assert!(line[k].as_f64().is_some_and(|v| v >= 0.0), "{k} missing in {line}");
    }
    assert!(line["elements"].as_u64().unwrap() >= 1_500);
    assert_eq!(line["schema"], SCHEMA);
}

#[test]
fn the_model_is_the_same_every_time() {
    let build = |nx, ny| {
        let mut m = Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        storey(&mut m, lv, ty, nx, ny);
        count(&m)
    };
    assert_eq!(build(5, 4), build(5, 4));
    assert!(build(6, 4) > build(5, 4));
}
