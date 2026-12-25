// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the openings that follow their stairs cost one edit, in a model with many stairs.
use std::sync::atomic::Ordering;

use ddc_model::{LayerSpec, Model, SlabSpec, StairSpec, Target, WallSpec};

const STOREYS: usize = 10;

/// `n` stairs with their openings on ten storeys, twenty in a row: (model, first stair, a wall, a level).
fn tower(n: usize) -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let layer = |name: &str, t: f64| LayerSpec { material: name.into(), thickness: t };
    let lv: Vec<i64> = (0..=STOREYS).map(|k| m.add_level(&format!("L{k}"), 3.0 * k as f64).unwrap()).collect();
    let st = m.add_slab_type("S", &[layer("Concrete", 0.2)]).unwrap();
    let wt = m.add_wall_type("W", &[layer("Brick", 0.2)]).unwrap();
    let per = n / STOREYS;
    let (w, d) = (20.0 * 8.0 + 2.0, per.div_ceil(20) as f64 * 3.0 + 4.0);
    for l in &lv[1..] {
        let outer = vec![(-2.0, -2.0), (w, -2.0), (w, d), (-2.0, d)];
        m.add_slab(&SlabSpec { level: *l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    }
    let mut first = 0;
    for k in 0..STOREYS {
        for i in 0..per {
            let at = ((i % 20) as f64 * 8.0, (i / 20) as f64 * 3.0);
            let s = m.add_stair(&StairSpec::straight(lv[k], lv[k + 1], at, 0.0)).unwrap();
            assert_eq!(m.cut_stair_well(s, 0.05).unwrap().len(), 1);
            if first == 0 {
                first = s;
            }
        }
    }
    let wall = m
        .add_wall(&WallSpec { a: (0.0, d + 5.0), b: (6.0, d + 5.0), level: lv[0], base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    (m, first, wall, lv[STOREYS])
}

/// Median of five, each undone; the first alone when `once`.
fn ms(m: &mut Model, once: bool, edit: impl Fn(&mut Model)) -> f64 {
    let mut t = vec![];
    for _ in 0..if once { 1 } else { 5 } {
        let at = web_time::Instant::now();
        edit(m);
        t.push(at.elapsed().as_secs_f64() * 1e3);
        m.undo().unwrap();
    }
    t.sort_by(f64::total_cmp);
    t[t.len() / 2]
}

#[test]
#[ignore]
fn family_drag_frame_time_of_stair_openings() {
    for n in [50, 200, 1000] {
        let (mut m, stair, wall, top) = tower(n);
        // the first edit of a file from before the marks and headrooms were stored reads them all
        let older = |m: &Model| {
            m.sql().execute("DELETE FROM prop WHERE kind='well_stair' OR kind='stair_well' AND key='span'", []).unwrap();
        };
        let step = |m: &mut Model| m.move_elements(&[Target::Stair(stair)], (0.3, 0.1)).unwrap();
        for off in [true, false] {
            ddc_model::WELL_PASS_OFF.store(off, Ordering::Relaxed);
            let name = if off { "off" } else { "on" };
            let one = ms(&mut m, false, step);
            let beside = ms(&mut m, false, |m| m.move_elements(&[Target::Wall(wall)], (0.3, 0.1)).unwrap());
            let level = ms(&mut m, false, |m| m.update_level(top, "Top", 3.0 * STOREYS as f64 + 0.3).unwrap());
            println!("FAMDRAG stairs {n} pass {name}: a stair moved {one:.1} ms, a wall moved {beside:.1} ms, a storey raised {level:.1} ms");
        }
        older(&m);
        for off in [true, false] {
            ddc_model::WELL_PASS_OFF.store(off, Ordering::Relaxed);
            let first = ms(&mut m, true, step);
            println!("FAMDRAG stairs {n} pass {}: first edit of an older file {first:.1} ms", if off { "off" } else { "on" });
        }
        assert_eq!(m.shaft_ids().unwrap().len(), n);
    }
}
