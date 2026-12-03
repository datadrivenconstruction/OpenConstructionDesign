// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway speed probe: a grid of joined rooms, one door in every fourth wall.
#![allow(dead_code)]

use ddc_app::editor::Editor;
use ddc_model::{OpeningSpec, Swing, WallSpec};
use std::time::Instant;

pub const CELL: f64 = 6.0;

pub fn env(name: &str, d: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

pub fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// `SPEED_K` rooms a side on each of `SPEED_LEVELS` storeys; `file`: on a working file.
pub fn model(file: bool) -> Editor {
    let (k, levels) = (env("SPEED_K", 22), env("SPEED_LEVELS", 1));
    let t = Instant::now();
    let mut ed = Editor::new_in_memory().unwrap();
    if file {
        ed.new_project().unwrap();
    }
    let wt = ed.types[0].id;
    let mut lv = vec![ed.level];
    for i in 1..levels {
        lv.push(ed.model.add_level(&format!("P{i}"), 4.0 * i as f64 + 20.0).unwrap());
    }
    let mut ids = vec![];
    for level in lv {
        let w = |a: (f64, f64), b: (f64, f64)| WallSpec {
            a,
            b,
            level,
            base_offset: 0.0,
            height: 3.5,
            wall_type: wt,
            offset0: None,
        };
        let mut ws = vec![];
        for i in 0..=k {
            let c = i as f64 * CELL;
            for j in 0..k {
                let (a, b) = (j as f64 * CELL, (j + 1) as f64 * CELL);
                ws.push(w((a, c), (b, c)));
                ws.push(w((c, a), (c, b)));
            }
        }
        ids.extend(ed.model.add_walls(&ws).unwrap());
    }
    println!("ROW build_walls n=1 median={:.1} min=0 max=0 walls={}", ms(t), ids.len());
    let t = Instant::now();
    let os: Vec<_> = ids
        .iter()
        .step_by(4)
        .map(|&w| {
            let o = OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            (w, o, Swing::default())
        })
        .collect();
    ed.model.add_openings_with(&os).unwrap();
    println!("ROW build_doors n=1 median={:.1} min=0 max=0 doors={}", ms(t), os.len());
    ed.reload().unwrap();
    println!("INFO walls_on_level={} doors_on_level={}", ed.walls.len(), ed.openings.len());
    ed
}

/// Up to 7 samples; stops after 90 s so one slow row cannot eat the job. `n` says how many ran.
pub fn row(name: &str, mut f: impl FnMut(usize) -> f64) {
    let t0 = Instant::now();
    let mut v = vec![];
    for i in 0..7 {
        v.push(f(i));
        if t0.elapsed().as_secs() > 90 {
            break;
        }
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    println!("ROW {name} n={n} median={:.3} min={:.3} max={:.3}", v[n / 2], v[0], v[n - 1]);
}

pub fn timed<T>(f: impl FnOnce() -> T) -> f64 {
    let t = Instant::now();
    let r = f();
    let d = ms(t);
    drop(r);
    d
}
