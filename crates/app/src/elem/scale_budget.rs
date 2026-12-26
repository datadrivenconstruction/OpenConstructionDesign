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

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Peak private memory of this process (committed, never shared with a file), bytes; `None` where it
/// cannot be asked. Stands here: the pair copies this file alone into the tree of an older release.
#[cfg(windows)]
struct PrivatePeak;

#[cfg(windows)]
impl PrivatePeak {
    fn start() -> Self {
        Self
    }

    fn bytes(self) -> Option<u64> {
        /// PROCESS_MEMORY_COUNTERS: `rest[5]` is PeakPagefileUsage. Same fields as in headless_file.rs.
        #[repr(C)]
        struct Counters {
            cb: u32,
            page_faults: u32,
            peak_working_set: usize,
            working_set: usize,
            rest: [usize; 6],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters {
            cb: std::mem::size_of::<Counters>() as u32,
            page_faults: 0,
            peak_working_set: 0,
            working_set: 0,
            rest: [0; 6],
        };
        // SAFETY: `c` is a properly sized, writable PROCESS_MEMORY_COUNTERS.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (ok != 0 && c.rest[5] > 0).then_some(c.rest[5] as u64)
    }
}

/// Linux keeps no such peak: a thread reads the current value every 20 ms.
#[cfg(not(windows))]
struct PrivatePeak {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<Option<u64>>,
}

#[cfg(not(windows))]
impl PrivatePeak {
    fn now() -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = |l: &str| l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        s.lines().filter(|l| l.starts_with("RssAnon:") || l.starts_with("VmSwap:")).map(kb).sum::<u64>() * 1024
    }

    fn start() -> Self {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let work = move || {
            let mut top = Self::now();
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                stopped.recv_timeout(std::time::Duration::from_millis(20))
            {
                top = top.max(Self::now());
            }
            top.max(Self::now())
        };
        let thread = crate::jobs::spawn_guarded("private-peak", work, |_| ()).unwrap();
        Self { stop, thread }
    }

    fn bytes(self) -> Option<u64> {
        let _ = self.stop.send(());
        self.thread.join().ok().flatten().filter(|b| *b > 0)
    }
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

/// Saves after the first one; `LATER_SAVES` of tools/perf_budget.py asks for the same number.
const LATER_SAVES: usize = if cfg!(windows) { 32 } else { 1 };

/// Builds, saves, reopens and measures a model of at least `target` elements, storeys of
/// `nx` x `ny` rooms. `ui` also runs the window frames (sets process-wide state: ignored tests only).
fn measure(target: usize, nx: usize, ny: usize, reps: usize, ui: bool) -> Value {
    let dir = std::env::temp_dir().join(format!("ddc_scale_budget_{}_{target}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let private = PrivatePeak::start();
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
    let t = Instant::now();
    m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
    let save_ms = ms(t);
    let saved = std::fs::metadata(&file).unwrap().len();
    // the same model again, whole and each time to a new file: saving scatters most of all
    let later_saves: Vec<f64> = (0..LATER_SAVES)
        .map(|i| {
            let again = dir.join(format!("scale_again_{i}.ddc"));
            let t = Instant::now();
            m.save_project_to(&again, &mut |_, _| Ok(())).unwrap();
            let took = r2(ms(t));
            assert_eq!(std::fs::metadata(&again).unwrap().len(), saved, "a later save wrote another file");
            std::fs::remove_file(&again).unwrap();
            took
        })
        .collect();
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

    let peak_private = private.bytes();
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
    json!({
        "schema": SCHEMA, "target": target, "elements": elements, "levels": levels.len(),
        "reps": reps, "ui": ui,
        "build_ms": r2(build_ms), "save_ms": r2(save_ms), "later_saves_ms": later_saves, "file_mb": r2(file_mb),
        "open_ms": r2(median(open)), "open_plan_ms": r2(open_plan_ms),
        "first_frame_ms": first_frame_ms.map(r2),
        "plan_regen_ms": r2(median(regen)),
        "select_click_ms": r2(median(click)), "select_box_ms": r2(median(boxed)),
        "ifc_export_ms": r2(ifc_export_ms), "ifc_mb": r2(ifc_mb),
        "peak_memory_bytes": crate::headless_file::peak_memory(),
        "peak_private_bytes": peak_private,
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
        "build_ms", "save_ms", "open_ms", "open_plan_ms", "plan_regen_ms", "select_click_ms", "select_box_ms",
        "ifc_export_ms", "ifc_mb", "calib_secs",
    ] {
        assert!(line[k].as_f64().is_some_and(|v| v >= 0.0), "{k} missing in {line}");
    }
    let later = line["later_saves_ms"].as_array().unwrap();
    assert!(later.len() == LATER_SAVES && later.iter().all(|v| v.as_f64().is_some_and(|v| v > 0.0)), "{line}");
    assert!(line["elements"].as_u64().unwrap() >= 1_500);
    assert_eq!(line["schema"], SCHEMA);
    if cfg!(any(windows, target_os = "linux")) {
        // a model of this size holds well over 1 MB; a wrong field or unit would be far outside
        let mb = line["peak_private_bytes"].as_u64().expect("private memory not measured") / 1_048_576;
        assert!((1..100_000).contains(&mb), "{mb} MB");
    }
}

#[test]
fn private_memory_that_was_freed_again_stays_in_the_peak() {
    if cfg!(any(windows, target_os = "linux")) {
        const MB: u64 = 1_048_576;
        let p = PrivatePeak::start();
        let v = std::hint::black_box(vec![1u8; 300 * MB as usize]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(v);
        assert!(p.bytes().unwrap() >= 300 * MB);
    }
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
