// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_render::{graphics::FrameFx, synth, Quality, VisualStyle};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |k: usize| a[k].parse::<u32>().unwrap();
    // name elements samples edges width height frames
    let spec = synth::SynthSpec { elements: n(2) as usize, tris_per_element: 100, ..Default::default() };
    let scene = synth::generate(&spec);
    let fx = FrameFx { samples: n(3), edges: n(4) != 0, ..FrameFx::from_quality(Quality::High) };
    let r = synth::bench_fx(&scene, (n(5), n(6)), n(7), VisualStyle::default(), fx).unwrap();
    println!(
        "FRAMES {} n={} samples={} edges={} {}x{} moving={:.1} still={:.1} cpu={:.1} draws={} tris={} | {}",
        a[1], a[2], a[3], a[4], a[5], a[6], r.moving.p50_ms, r.still.p50_ms, r.moving.cpu_p50_ms, r.moving.last.draws, r.moving.last.triangles, r.adapter
    );
}
