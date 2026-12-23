// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: time and memory of replacing old figures on a large project.

use std::io::Write;

use ddc_model::{LayerSpec, Model, WallSpec};

fn mb(key: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb: u64 = s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0);
    kb / 1024
}

/// Writes past the capture of the test runner, so a run cut short still says what it reached.
fn step<T>(n: usize, name: &str, f: impl FnOnce() -> T) -> T {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let before = mb("VmRSS:");
    let t = std::time::Instant::now();
    let out = f();
    let _ = writeln!(
        std::io::stderr(),
        "MEASURE walls={n} step={name} secs={:.2} rss_before_mb={before} peak_mb={} rss_after_mb={}",
        t.elapsed().as_secs_f64(),
        mb("VmHWM:"),
        mb("VmRSS:"),
    );
    out
}

fn run(n: usize) {
    let bytes = {
        let mut m = Model::open(":memory:").unwrap();
        let levels: Vec<i64> = (0..10).map(|i| m.add_level(&format!("L{i}"), 3.0 * i as f64).unwrap()).collect();
        let layer = |t| LayerSpec { material: "Concrete".into(), thickness: t };
        let wall_type = m.add_wall_type("W", &[layer(0.2), layer(0.05)]).unwrap();
        let walls: Vec<WallSpec> = (0..n)
            .map(|i| {
                let (x, y) = ((i / 10 % 100) as f64 * 10.0, (i / 1000) as f64 * 10.0);
                WallSpec { a: (x, y), b: (x + 6.0, y), level: levels[i % 10], base_offset: 0.0, height: 3.0, wall_type, offset0: None }
            })
            .collect();
        step(n, "build", || m.add_walls(&walls).unwrap());
        m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
        m.to_bytes().unwrap()
    };
    let _ = writeln!(std::io::stderr(), "MEASURE walls={n} file_mb={}", bytes.len() >> 20);
    let mut m = step(n, "open", || Model::from_bytes(&bytes).unwrap());
    assert!(m.old_figures());
    step(n, "recalculate_old", || m.recalculate().unwrap());
    assert!(!m.old_figures() && m.take_refigured().is_some());
    let grown = m.to_bytes().unwrap().len();
    let _ = writeln!(std::io::stderr(), "MEASURE walls={n} file_after_mb={}", grown >> 20);
    step(n, "recalculate_current", || m.recalculate().unwrap());
    m.undo().unwrap();
    step(n, "undo_to_old", || m.undo().unwrap());
    assert!(m.old_figures());
    // an edit while the old figures are being checked: partial, no snapshot
    let mut m = Model::from_bytes(&bytes).unwrap();
    m.derived_checking();
    step(n, "edit_during_check", || m.set_wall_axis(1, (0.0, 0.0), (5.0, 0.0)).unwrap());
    step(n, "second_edit_during_check", || m.set_wall_axis(1, (0.0, 0.0), (4.0, 0.0)).unwrap());
    // the same with the index the check's worker builds first
    let mut m = Model::from_bytes(&bytes).unwrap();
    m.derived_checking();
    let copy = m.worker_copy().unwrap();
    let mut warm = None;
    let t = std::time::Instant::now();
    step(n, "check", || {
        copy.derived_current(&mut || true, &mut |w| {
            let _ = writeln!(std::io::stderr(), "MEASURE walls={n} index_ready_secs={:.2}", t.elapsed().as_secs_f64());
            warm = Some(w);
        })
        .unwrap()
    });
    step(n, "adopt_warm", || m.adopt_warm(warm.take().unwrap()));
    step(n, "edit_after_warm", || m.set_wall_axis(1, (0.0, 0.0), (5.0, 0.0)).unwrap());
}

#[test]
fn measure_old_figures() {
    run(10_000);
    run(100_000);
}
