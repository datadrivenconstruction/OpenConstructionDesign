// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: times of the Tree check without its limit on 2 and 4 cores of the runner.
//! It always fails at the end, so that the log shows the report.
use ddc_geom::component::validate::{validate, Limits};
use web_time::Instant;

fn tree() -> String {
    let lib = include_str!("../../model/data/library.ddcf").replace("\r\n", "\n");
    lib.split("\n---\n").find(|s| s.contains("\nfamily Tree\n")).unwrap().to_string()
}

#[test]
#[ignore]
fn child() {
    let text = tree();
    let lim = Limits { eval_ms: 600_000, ..Limits::default() };
    let cores = std::thread::available_parallelism().unwrap().get();
    for runs in [1, 2] {
        let mut ms: Vec<u64> = (0..20)
            .map(|_| {
                let t = Instant::now();
                std::thread::scope(|s| (0..runs).for_each(|_| { s.spawn(|| assert!(validate(&text, &lim).ok)); }));
                t.elapsed().as_millis() as u64
            })
            .collect();
        ms.sort();
        println!("PROBE {cores} cores, {runs} at once: min {} median {} slowest {} of 20, ms", ms[0], ms[9], ms[19]);
    }
}

#[test]
fn times() {
    let me = std::env::current_exe().unwrap();
    let mut all = String::new();
    for cpus in ["0", "0,1", "0-3"] {
        let o = std::process::Command::new("taskset").args(["-c", cpus]).arg(&me).args(["--ignored", "--exact", "child", "--nocapture"]).output().unwrap();
        all += &String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.contains("PROBE")).map(|l| format!("{l}\n")).collect::<String>();
    }
    panic!("report\n{all}");
}
