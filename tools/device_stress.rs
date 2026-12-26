// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway: devices opened and dropped by four threads at once, as the tests of this crate do.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

#[test]
fn device_stress() {
    let quad = SceneMesh {
        element: 1,
        tag: crate::scene::TAG_GLASS,
        positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    };
    let scene = Scene::new(vec![quad]);
    let (start, opened) = (Instant::now(), AtomicU32::new(0));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while start.elapsed() < Duration::from_secs(120) {
                    drop(Views::new(&scene, 1, (32, 32)).unwrap());
                    let n = opened.fetch_add(1, Ordering::Relaxed) + 1;
                    if n.is_power_of_two() {
                        println!("STRESS {n} devices after {:.1} s", start.elapsed().as_secs_f32());
                    }
                }
            });
        }
    });
    println!("STRESS {} devices in all", opened.into_inner());
}
