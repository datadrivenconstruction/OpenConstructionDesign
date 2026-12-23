// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Big imported IFC files, one file per process, run by `tools/big_bench.py`.
//! `DDC_IMPORT_PHASE=import` reads `DDC_IMPORT_IFC` into the project `DDC_IMPORT_DDC`;
//! `=view` opens that project in a new process (its own memory peak) and drives it.
//! Results are `IMPORT-BENCH key value` lines. Window frames without a GPU are the
//! application's own share; `gpu_*` figures are from whatever adapter the machine has.

use crate::editor::Editor;
use crate::jobs::Progress;
use crate::open::build::build_ifc;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

#[path = "import_bench_view.rs"]
mod view_phase;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

pub(super) fn out(key: &str, value: impl std::fmt::Display) {
    println!("IMPORT-BENCH {key} {value}");
}

pub(super) fn num(key: &str, value: f64) {
    out(key, format_args!("{value:.2}"));
}

pub(super) fn peak() -> u64 {
    crate::headless_file::peak_memory().unwrap_or(0)
}

/// Time in each stage the open job names, polled: stages shorter than a poll are not seen.
/// With it the process memory peak as it stood when the stage was last seen ending.
fn stage_times(ctl: &Progress, done: &AtomicBool) -> Vec<(&'static str, f64, u64)> {
    let mut spent: Vec<(&'static str, f64, u64)> = vec![];
    let mut at = Instant::now();
    let mut before = "start";
    loop {
        let last = done.load(Ordering::Relaxed);
        let stage = ctl.stage().rsplit('.').next().unwrap_or("start");
        let now = ms(at);
        at = Instant::now();
        match spent.iter_mut().find(|s| s.0 == stage) {
            Some(s) => s.1 += now,
            None => spent.push((stage, now, 0)),
        }
        if before != stage || last {
            let high = peak();
            for s in spent.iter_mut().filter(|s| s.0 == before || (last && s.0 == stage)) {
                s.2 = high;
            }
            before = stage;
        }
        if last {
            return spent;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The app's own open of an IFC file (`open::build::build_ifc`: working file, commit, tidy,
/// mesh cache, summary, import cache entry), then the save of the project.
fn import(ifc: &str, ddc: &Path) {
    let ctl = Progress::new();
    let done = Arc::new(AtomicBool::new(false));
    let watch = {
        let (ctl, done) = (ctl.clone(), done.clone());
        crate::jobs::spawn_guarded("bench-stages", move || stage_times(&ctl, &done), |_| {}).unwrap()
    };
    let t = Instant::now();
    let mut built = build_ifc(PathBuf::from(ifc), Arc::default(), &ctl).unwrap();
    num("import_ms", ms(t));
    done.store(true, Ordering::Relaxed);
    for (stage, spent, high) in watch.join().unwrap().unwrap() {
        num(&format!("import_{stage}_ms"), spent);
        out(&format!("import_{stage}_peak_bytes"), high);
    }
    assert!(!built.cached, "the import came from a cache");
    let m = &mut built.model;
    let t = Instant::now();
    m.save_project_to(ddc, &mut |_, _| Ok(())).unwrap();
    num("save_ms", ms(t));
    out("file_bytes", std::fs::metadata(ddc).unwrap().len());
    let elements: i64 = m
        .sql()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM wall) + (SELECT COUNT(*) FROM slab) \
             + (SELECT COUNT(*) FROM comp) + (SELECT COUNT(*) FROM mesh)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    out("elements", elements);
    let walls: i64 = m
        .sql()
        .query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0))
        .unwrap();
    out("walls", walls);
    let (meshes, protos, world, unique) = m.mesh_cache_totals().unwrap();
    out("meshes", meshes);
    out("protos", protos);
    out("triangles_cached", world);
    out("triangles_unique", unique);
    out("import_peak_memory_bytes", peak());
}

#[test]
#[ignore = "heavy, release: tools/big_bench.py"]
fn imported_file() {
    let dir = std::env::temp_dir().join(format!("ddc_import_bench_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("APPDATA", &dir);
    std::env::set_var("XDG_DATA_HOME", &dir);
    std::env::remove_var("DDC_WORK_DIR");
    std::env::remove_var("DDC_NO_IMPORT_CACHE");
    let ddc = PathBuf::from(std::env::var("DDC_IMPORT_DDC").expect("DDC_IMPORT_DDC"));
    match std::env::var("DDC_IMPORT_PHASE")
        .expect("DDC_IMPORT_PHASE")
        .as_str()
    {
        "import" => import(
            &std::env::var("DDC_IMPORT_IFC").expect("DDC_IMPORT_IFC"),
            &ddc,
        ),
        "view" => view_phase::view(&ddc),
        other => panic!("phase {other}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
