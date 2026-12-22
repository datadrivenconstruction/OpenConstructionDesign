// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: the plant code before the change beside the changed one, bit by bit.
//! It always fails at the end, so that the log shows the report.
#![allow(dead_code)]
use ddc_geom::component::{plant as new, plant_of, Family, Lod};
use ddc_geom::math::{V2, V3};
use std::{hint::black_box, sync::Arc};
use web_time::Instant;
#[path = "probe/old.rs"]
mod old;
#[path = "probe/next.rs"]
mod next;

fn bits(pos: &[V3], tris: &[[u32; 3]], vol: f64, plan: &[(V2, V2)]) -> Vec<u64> {
    let mut b = vec![pos.len() as u64, tris.len() as u64, plan.len() as u64, vol.to_bits()];
    b.extend(pos.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]));
    b.extend(tris.iter().flatten().map(|i| *i as u64));
    b.extend(plan.iter().flat_map(|(p, q)| [p.x.to_bits(), p.y.to_bits(), q.x.to_bits(), q.y.to_bits()]));
    b
}
macro_rules! spec {
    ($m:ident, $s:expr) => {
        $m::Spec { form: $m::Form::from_code($s.form.code()).unwrap(), height: $s.height, crown: $s.crown, trunk: $s.trunk, clear: $s.clear, leaf: $s.leaf, seed: $s.seed }
    };
}
macro_rules! organs {
    ($m:ident) => {
        [$m::Organ::Wood, $m::Organ::Foliage, $m::Organ::Shade, $m::Organ::Light, $m::Organ::Streak]
    };
}

#[test]
fn old_and_new_plants_are_the_same_bits() {
    let lib = include_str!("../../model/data/library.ddcf").replace("\r\n", "\n");
    let f = Family::parse(lib.split("\n---\n").find(|s| s.contains("\nfamily Tree\n")).unwrap()).unwrap();
    let mut specs: Vec<new::Spec> = f.types.iter().map(|t| plant_of(&f, &f.resolve(&t.values, &[]).unwrap()).unwrap()).collect();
    let types = specs.len();
    let mut out = String::new();
    let mut ms = [f64::MAX; 3];
    for _ in 0..5 {
        let (ga, gb) = (Arc::new(new::Grove::default()), Arc::new(next::Grove::default()));
        let t = Instant::now();
        for s in &specs { for o in organs!(old) { black_box(old::grow(&spec!(old, s), o, Lod::Medium)); } }
        ms[0] = ms[0].min(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        for s in &specs { for o in organs!(new) { black_box(ga.within(|| new::grow(s, o, Lod::Medium))); } }
        ms[1] = ms[1].min(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        for s in &specs { for o in organs!(next) { black_box(gb.within(|| next::grow(&spec!(next, s), o, Lod::Medium))); } }
        ms[2] = ms[2].min(t.elapsed().as_secs_f64() * 1e3);
    }
    out += &format!("PROBE grow all types, medium, one thread: old {:.0} new {:.0} next {:.0} ms\n", ms[0], ms[1], ms[2]);
    for form in 0..8 { for leaf in [0.0, 0.04, 0.1, 0.25, 0.6, 1.0] { for (height, crown, trunk, clear) in [(1.5, 1.2, 0.05, 0.1), (3.9, 3.0, 0.1, 1.0), (4.0, 2.5, 0.2, 0.0), (14.0, 11.0, 0.6, 3.5), (30.0, 6.0, 0.9, 20.0)] { for seed in [0, 7, 12345] {
        specs.push(new::Spec { form: new::Form::from_code(form as f64).unwrap(), height, crown, trunk, clear, leaf, seed });
    } } } }
    let grove = Arc::new(new::Grove::default());
    let (mut n, mut bad) = (0, [0; 3]);
    for s in &specs { for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] { for k in 0..5 {
        let a = old::grow(&spec!(old, s), organs!(old)[k], lod);
        let a = bits(&a.pos, &a.tris, a.volume, &a.plan);
        let b = new::grow(s, organs!(new)[k], lod);
        let c = grove.within(|| new::grow(s, organs!(new)[k], lod));
        let d = next::grow(&spec!(next, s), organs!(next)[k], lod);
        n += 1;
        bad[0] += (a != bits(&b.pos, &b.tris, b.volume, &b.plan)) as u32;
        bad[1] += (a != bits(&c.pos, &c.tris, c.volume, &c.plan)) as u32;
        bad[2] += (a != bits(&d.pos, &d.tris, d.volume, &d.plan)) as u32;
    } } }
    out += &format!("PROBE {types} types + {} made specs, {n} organs: differ new {} in grove {} next {}\n", specs.len() - types, bad[0], bad[1], bad[2]);
    panic!("report\n{out}");
}
