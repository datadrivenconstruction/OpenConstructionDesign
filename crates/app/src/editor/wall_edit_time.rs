// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: phases of one edit on storeys of 200 and 1,000 joined walls.

use super::{Editor, OpFn};
use crate::edit3d::scene3d::{compose_with, Cache};
use ddc_model::{Edit, LayerSpec, Model, OpeningSpec, RoofKind, RoofSpec, WallSpec};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

/// Resident and peak memory of the process, MB (Linux; elsewhere zeros).
fn memory() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of = |k: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse::<f64>().ok())
            .unwrap_or(0.0)
            / 1024.0
    };
    (of("VmRSS:"), of("VmHWM:"))
}

/// Houses of four outer walls and a partition, three layers each, a window per long wall and two per
/// gable wall; with `gable` a gable roof on each. Returns a window with its spec and a partition.
fn storey(houses: usize, gable: bool) -> (Editor, i64, i64, WallSpec) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    let wall_type = ed.model.add_wall_type("W3", &[layer("Plaster", 0.02), layer("Brick", 0.3), layer("Board", 0.02)]).unwrap();
    let slab_type = ed.model.add_slab_type("R", &[layer("Rafters", 0.2)]).unwrap();
    let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: if gable { 5.0 } else { 3.0 }, wall_type, offset0: None };
    let mut specs = vec![];
    let mut rings = vec![];
    for k in 0..houses {
        let (x, y) = (7.0 * (k % 20) as f64, 12.0 * (k / 20) as f64);
        let ring = vec![(x, y), (x + 6.0, y), (x + 6.0, y + 10.0), (x, y + 10.0)];
        for i in 0..4 {
            specs.push(wall(ring[i], ring[(i + 1) % 4]));
        }
        specs.push(wall((x, y + 4.0), (x + 6.0, y + 4.0)));
        rings.push(ring);
    }
    let ids = ed.model.add_walls(&specs).unwrap();
    let win = |along| OpeningSpec { along, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() };
    let mut items = vec![];
    for (i, &w) in ids.iter().enumerate() {
        match i % 5 {
            0 | 2 => items.extend([(w, win(1.8)), (w, win(3.3))]),
            1 | 3 => items.push((w, win(1.5))),
            _ => {}
        }
    }
    let mut window = 0;
    for (w, o) in &items {
        window = ed.model.add_opening(*w, o).unwrap();
    }
    if gable {
        for ring in rings {
            let kind = RoofKind::Footprint { ring, slopes: vec![None, Some(45.0), None, Some(45.0)], mansard: None };
            ed.model.add_roof(&RoofSpec { level, slab_type, offset: 1.2, overhang: 0.3, fascia: 0.0, kind }).unwrap();
        }
    }
    ed.reload().unwrap();
    (ed, window, ids[4], specs[4].clone())
}

#[test]
#[ignore]
fn joint_frame_time_of_wall_edits() {
    let cases = [(40, false), (40, true), (200, false), (200, true)];
    for ((houses, gable), on) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        let t = Instant::now();
        let (mut ed, window, part, spec) = storey(houses, gable);
        let mut store = crate::wall_cuts::WallCuts::default();
        store.on = on;
        ed.wall_cuts = Arc::new(store);
        let tops = ed.walls.iter().filter(|w| w.top.is_some()).count();
        let name = format!("{} walls{}", ed.walls.len(), if gable { ", gable roofs" } else { "" }) + if on { ", store on" } else { ", store off" };
        println!("JOINT == {name}: tops {tops}, built in {:.0} ms, memory {:?} MB", t.elapsed().as_secs_f64() * 1e3, memory());
        let mut cache = Cache::default();
        let t = Instant::now();
        let _ = compose_with(&mut ed, &mut cache);
        println!("JOINT {name}: first scene {:.1} ms, memory {:?} MB", t.elapsed().as_secs_f64() * 1e3, memory());
        let store = |ed: &Editor| ed.wall_cuts.sizes().map(|w| (w as f64 * 8.0 / 1e5).round() / 10.0);
        println!("JOINT {name}: store (storeys, pieces, voids) {:?} MB after the first scene", store(&ed));
        const N: usize = 9;
        for what in ["window moved", "partition moved", "nothing"] {
            let (mut edits, mut scenes, mut sum) = (vec![], vec![], BTreeMap::<&str, (f64, u64)>::new());
            for n in 1..=N {
                let d = 0.01 * n as f64;
                let t = Instant::now();
                let (_, mut ph) = ddc_model::perf::scoped(|| match what {
                    "window moved" => ed
                        .run_op(OpFn(Arc::new(move |m: &mut Model| {
                            m.update_opening(window, &OpeningSpec { along: 1.5 + d, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() })
                        })))
                        .unwrap(),
                    "partition moved" => {
                        let mut s = spec.clone();
                        (s.a.1, s.b.1) = (s.a.1 + d, s.b.1 + d);
                        ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.apply_edits(&[Edit::Wall { id: part, spec: s.clone(), bulge: 0.0 }])))).unwrap()
                    }
                    _ => {}
                });
                edits.push(t.elapsed().as_secs_f64() * 1e3);
                let t = Instant::now();
                let (_, p2) = ddc_model::perf::scoped(|| std::hint::black_box(compose_with(&mut ed, &mut cache)));
                scenes.push(t.elapsed().as_secs_f64() * 1e3);
                ph.extend(p2);
                for p in ph {
                    let e = sum.entry(p.name).or_default();
                    *e = (e.0 + p.ms, e.1 + p.calls);
                }
            }
            ed.wall_cuts.take_built();
            let _ = ed.scene();
            println!("JOINT {name}, {what}: {} walls built by an unchanged scene", ed.wall_cuts.take_built().len());
            edits.sort_by(f64::total_cmp);
            scenes.sort_by(f64::total_cmp);
            println!("JOINT {name}, {what}: edit {:.1} ms, scene {:.1} ms (medians of {N}), memory {:?} MB", edits[N / 2], scenes[N / 2], memory());
            let mut v: Vec<_> = sum.into_iter().filter(|p| p.1 .0 / N as f64 > 0.2).collect();
            v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
            for (k, (ms, calls)) in v {
                println!("JOINT     {k}: {:.2} ms, {} calls", ms / N as f64, calls / N as u64);
            }
        }
        println!("JOINT {name}: store (storeys, pieces, voids) {:?} MB after all edits", store(&ed));
    }
}
