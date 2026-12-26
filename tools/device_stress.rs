// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway: devices opened and dropped by four threads, as the tests of this crate do.
//! STRESS_PHASE: `create` opens at once and drops one by one, `drop` the other way round, `cross`
//! opens one by one while others drop, `free` does both at any time.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Barrier, Mutex};
use std::time::{Duration, Instant};

fn pane() -> Scene {
    Scene::new(vec![SceneMesh {
        element: 1,
        tag: crate::scene::TAG_GLASS,
        positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    }])
}

#[test]
fn device_stress() {
    let phase = std::env::var("STRESS_PHASE").unwrap();
    assert!(["free", "create", "cross", "drop"].contains(&phase.as_str()));
    let (start, opened) = (Instant::now(), AtomicU32::new(0));
    let (one, step) = (Mutex::new(()), Barrier::new(4));
    let together = phase == "create" || phase == "drop";
    let rounds = AtomicU32::new(0);
    std::thread::scope(|s| {
        for t in 0..4 {
            let (phase, opened, one, step, rounds) = (phase.as_str(), &opened, &one, &step, &rounds);
            s.spawn(move || {
                let scene = pane();
                let mut round = 0;
                loop {
                    if together {
                        // one thread decides for all, or the others would wait for ever
                        if t == 0 && start.elapsed() < Duration::from_secs(120) {
                            rounds.fetch_add(1, Ordering::SeqCst);
                        }
                        step.wait();
                        round += 1;
                        if rounds.load(Ordering::SeqCst) < round {
                            break;
                        }
                    } else if start.elapsed() >= Duration::from_secs(120) {
                        break;
                    }
                    let g = (phase == "drop" || phase == "cross").then(|| one.lock().unwrap());
                    let v = Views::new(&scene, 1, (32, 32)).unwrap();
                    drop(g);
                    let n = opened.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 20 == 0 {
                        println!("STRESS {n} devices, phase {phase}, {:.1} s", start.elapsed().as_secs_f32());
                    }
                    if together {
                        step.wait();
                    }
                    let g = (phase == "create").then(|| one.lock().unwrap());
                    drop(v);
                    drop(g);
                    if together {
                        step.wait();
                    }
                }
            });
        }
    });
    println!("STRESS {} devices in all, phase {phase}", opened.into_inner());
}
