// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Weighted-blended order-independent transparency (McGuire and Bavoil 2013), glass faces. Appended
// to mesh.wgsl: the pane is `glass_pane` as in the ordered path; two passes, one target each (no
// per-target blend states: WebGL2 has none). Sums and products commute, so the draw order is free.

// Depth weight (the paper's eq. 9, capped lower so a few dozen layers stay inside half floats).
fn oit_weight(dist: f32, a: f32) -> f32 {
    return a * clamp(0.03 / (1e-5 + pow(dist / 200.0, 4.0)), 0.01, 300.0);
}

// Pass 1, added: (colour * w, w).
@fragment
fn fs_oit_accum(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    let g = glass_pane(i, false);
    let w = oit_weight(eye_len(i.world), g.a);
    return vec4<f32>(g.rgb * w, w);
}

// Pass 2, multiplied into 1.0: the light that passes every pane.
@fragment
fn fs_oit_reveal(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    let g = glass_pane(i, false);
    return vec4<f32>(g.a);
}
